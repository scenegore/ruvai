//! M3: start the engine the way the Android app does.
//!
//! The Roblox app is built on Google's GameActivity. Java makes a handful of
//! calls into the engine, then `initializeNativeCode` starts the engine's own
//! `android_main` thread, and from there the engine drives start-up and calls
//! back into Java. The order below was read from the app's Java code
//! (2.750.2046); see docs/runtime-plan.md, M3.
//!
//! Deliberately left out: `nativeInitCrashpad` (it uploads crash reports to
//! Roblox) and the deep-link protocols (`JNIBaseUrlProtocol`,
//! `JNIWebLoginProtocol`): a link to open is published on the message bus
//! once the home page is up, as the app does for a link it's started with.

use crate::jni::{self, new_class, new_instance, new_object_array, new_string, Value};
use crate::loader::Library;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Folders the app would get from Android.
#[derive(Clone, Debug)]
pub struct Dirs {
    /// `Context.getFilesDir()`.
    pub files: PathBuf,
    /// `Context.getCacheDir()`.
    pub cache: PathBuf,
    /// `getObbDir()` and `getExternalFilesDirs(null)[0]`.
    pub external: PathBuf,
    /// The unpacked APK `assets/` folder (holding `content/`, `android/`,
    /// `ExtraContent/`, ...).
    pub assets: PathBuf,
}

/// How far start-up got.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    /// Java→engine calls made, in order, with anything notable.
    pub steps: Vec<String>,
    /// Engine→Java callbacks that mark start-up stages, in order.
    pub milestones: Vec<String>,
}

/// The app version these calls were read from; reported only if the APK's
/// own version can't be read.
pub const FALLBACK_APP_VERSION: &str = "2.750.2046";
const BASE_URL: &str = "https://www.roblox.com/";
const API_URL: &str = "https://api.roblox.com/";
const ACTIVITY: &str = "com/roblox/client/startup/MainGameActivity";
const HELPER: &str = "com/roblox/client/startup/NativeHelper";

/// The screen the engine is told about: what Android reports for a phone
/// driving a desktop monitor (with keyboard and mouse): the window's
/// 1280x720 pixels at "mdpi" density (160 dpi, scale 1.0), so 1280x720 dp,
/// the size `android::Config` reports. A phone screen's 1.5–3x scale made
/// the UI huge here.
pub(crate) const SCREEN_PX: (i64, i64) = (1280, 720);
pub(crate) const DENSITY_DPI: i64 = 160;
pub(crate) const DENSITY: f64 = 1.0;
/// `Build.VERSION.RELEASE` for the API level we report (34).
pub(crate) const ANDROID_RELEASE: &str = "14";
/// The test window's starting size, in pixels.
const WINDOW_PX: (i32, i32) = (1280, 720);
/// `PixelFormat.RGBA_8888`, what a SurfaceView reports.
const PIXEL_FORMAT_RGBA_8888: u64 = 1;
/// A 24" 16:9 monitor, for the engine's physical-size questions.
const SCREEN_MM: (i64, i64) = (531, 299);

/// `Context.getFilesDir()`, for disk-space questions.
static FILES_DIR: OnceLock<PathBuf> = OnceLock::new();

/// Free bytes where the app keeps its files (`StorageManager.getAllocatableBytes`).
fn allocatable_bytes() -> i64 {
    let Some(dir) = FILES_DIR.get() else { return 0 };
    let Ok(c) = std::ffi::CString::new(dir.to_string_lossy().as_bytes()) else { return 0 };
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return 0;
    }
    (st.f_bavail as i64).saturating_mul(st.f_frsize as i64)
}

/// Local flag overrides, as `nativePreloadFlagOverrides` JSON: the object in
/// `RUVAI_FLAG_OVERRIDES`, if set (the runtime needs none of its own).
pub fn flag_overrides() -> Option<String> {
    let v = std::env::var("RUVAI_FLAG_OVERRIDES").ok()?;
    let m = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&v).ok()?;
    (!m.is_empty()).then(|| serde_json::Value::Object(m).to_string())
}

/// `<assets>/content/`, as given to `nativeSetAssetPath` and PlatformParams.
static ASSET_PATH: OnceLock<String> = OnceLock::new();

/// Set by `onFlagsLoaded` (engine thread); the main thread then runs the
/// app's post-flags step, which Android posts to the UI thread.
static FLAGS_STEP_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The engine, as a plain address (`Library` holds raw pointers).
static LIB: OnceLock<usize> = OnceLock::new();

fn lib() -> Option<&'static Library> {
    LIB.get().map(|p| unsafe { &*(*p as *const Library) })
}

/// Where the engine is loaded, for a debugger (`p RUVAI_ENGINE_BASE`):
/// engine addresses from `objdump` are this plus their offset.
#[unsafe(no_mangle)]
pub static RUVAI_ENGINE_BASE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn progress() -> &'static Mutex<Progress> {
    static P: OnceLock<Mutex<Progress>> = OnceLock::new();
    P.get_or_init(Default::default)
}

fn step(s: String) {
    if std::env::var_os("RUVAI_TRACE_STARTUP").is_some() {
        eprintln!("[startup] {s}");
    }
    progress().lock().unwrap().steps.push(s);
}

pub(crate) fn milestone(s: &str) {
    progress().lock().unwrap().milestones.push(s.to_string());
}

/// A snapshot of how far start-up has got.
pub fn status() -> Progress {
    progress().lock().unwrap().clone()
}

/// Call one of the engine's `Java_…` entry points. `args` follow `env` and
/// the class/`this`; integers and handles only (no Java float arguments
/// are needed here). Extra zero arguments are harmless in the SysV ABI.
pub(crate) fn call(class: &str, method: &str, this: Value, args: &[u64]) -> Option<u64> {
    let sym = format!("Java_{}_{}", class.replace('_', "_1").replace('/', "_"), method);
    // Exported `Java_…` symbol, or a method registered with RegisterNatives
    // (GameActivity registers its lifecycle calls that way).
    let Some(f) = lib().and_then(|l| l.sym(&sym)).or_else(|| jni::registered_native(class, method)) else {
        step(format!("{class}.{method}: not in the engine"));
        return None;
    };
    let mut a = [0u64; 8];
    a[0] = jni::env() as u64;
    a[1] = this.as_ptr() as u64;
    a[2..2 + args.len()].copy_from_slice(args);
    type F = extern "C" fn(u64, u64, u64, u64, u64, u64, u64, u64) -> u64;
    let f: F = unsafe { std::mem::transmute(f as usize) };
    if std::env::var_os("RUVAI_TRACE_STARTUP").is_some() {
        eprintln!("[startup] calling {class}.{method}");
    }
    let r = f(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7]);
    step(format!("{class}.{method}"));
    Some(r)
}

/// The mouse position last passed to the engine, in dp (`zj.q`'s n/o).
static MOUSE_DP: Mutex<(f32, f32)> = Mutex::new((0.0, 0.0));

/// Whether GameActivity has been told the input method is showing.
static IME_SHOWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The focused TextBox, while one is (see [`crate::text`]).
static EDITOR: Mutex<Option<crate::text::Editor>> = Mutex::new(None);

/// Send the editor's text to the engine (`nativePassText`).
fn pass_text(e: &crate::text::Editor, enter: bool) {
    type PassText = extern "C" fn(u64, u64, i64, u64, u8, i32);
    if let Some(f) = input_native::<PassText>(GL_INTERFACE, "nativePassText") {
        let text = jni::new_string(&e.text());
        f(jni::env() as u64, new_class(GL_INTERFACE).as_ptr() as u64, e.text_box, text.as_ptr() as u64, enter as u8, e.cursor_utf16());
    }
}

/// `syncTextboxTextAndCursorPosition2(text, cursor)`: the app's field
/// reports its state after each change and when it opens; this sets the
/// box's text (taken only while the input method is up).
fn sync_text(e: &crate::text::Editor) {
    type Sync = extern "C" fn(u64, u64, u64, i32);
    if let Some(f) = input_native::<Sync>(GL_INTERFACE, "syncTextboxTextAndCursorPosition2") {
        let text = jni::new_string(&e.text());
        f(jni::env() as u64, new_class(GL_INTERFACE).as_ptr() as u64, text.as_ptr() as u64, e.cursor_utf16());
    }
}

/// `nativeReturnPressedFromOnScreenKeyboard` / `nativeReleaseFocus`.
fn text_box_call(method: &'static str, text_box: i64) {
    type Call = extern "C" fn(u64, u64, i64);
    if let Some(f) = input_native::<Call>(GL_INTERFACE, method) {
        f(jni::env() as u64, new_class(GL_INTERFACE).as_ptr() as u64, text_box);
    }
}

/// A key press while a TextBox has focus, done as the app's `RbxKeyboard`
/// field would. Returns false when no box is focused.
fn edit_text(keycode: i32, unicode: i32, meta: i32) -> bool {
    use crate::text::Edit;
    // Decide under the lock, call the engine after it: the engine may call
    // straight back into showKeyboard/hideKeyboard.
    let (edit, snapshot) = {
        let mut guard = EDITOR.lock().unwrap();
        let Some(e) = guard.as_mut() else { return false };
        let edit = e.key(keycode, unicode, meta);
        let snapshot = e.clone();
        if matches!(edit, Edit::Release) || (matches!(edit, Edit::Return) && !e.manual_release) {
            *guard = None;
        }
        (edit, snapshot)
    };
    if std::env::var_os("RUVAI_TRACE_INPUT").is_some() && edit != Edit::None {
        eprintln!("[input] text box {}: {edit:?}, {} chars, cursor {}", snapshot.text_box, snapshot.text().chars().count(), snapshot.cursor_utf16());
    }
    match edit {
        Edit::None => {}
        // The app's TextWatcher runs after the edit: sync the new state (the
        // box's text), then nativePassText(…, false), which the engine
        // ignores today but the app sends. (With enter=true the engine
        // commits and releases focus, like the IME's Done.)
        Edit::Changed => {
            sync_text(&snapshot);
            pass_text(&snapshot, false);
        }
        Edit::Return => {
            sync_text(&snapshot);
            text_box_call("nativeReturnPressedFromOnScreenKeyboard", snapshot.text_box);
            if !snapshot.manual_release {
                pass_text(&snapshot, true);
            }
        }
        Edit::Release => text_box_call("nativeReleaseFocus", snapshot.text_box),
    }
    true
}

const GL_INTERFACE: &str = "com/roblox/engine/jni/NativeGLInterface";

/// A Roblox input native, typed (the float arguments go in SSE registers).
fn input_native<T: Copy>(class: &'static str, method: &'static str) -> Option<T> {
    // Looked up once each: input and the per-frame polls use these a lot.
    static CACHE: Mutex<Vec<(&str, &str, usize)>> = Mutex::new(Vec::new());
    let mut cache = CACHE.lock().unwrap();
    let f = match cache.iter().find(|(c, m, _)| *c == class && *m == method) {
        Some(&(_, _, f)) => f,
        None => {
            let sym = format!("Java_{}_{}", class.replace('_', "_1").replace('/', "_"), method);
            let f = lib().and_then(|l| l.sym(&sym)).map(|f| f as usize).unwrap_or(0);
            cache.push((class, method, f));
            f
        }
    };
    (f != 0).then(|| unsafe { std::mem::transmute_copy(&f) })
}

// ── Enter on the Leave prompt ───────────────────────────────────────────────
//
// Esc opens Roblox's "leave the game?" prompt with Leave selected, but the
// prompt only takes Enter when it was opened with its L shortcut (as Esc,
// L, Enter on a PC). So Enter right after Esc is sent as L, then Enter a
// moment later, once the page has bound it.

/// Esc was the last key pressed (no click or other key since).
static AFTER_ESCAPE: AtomicBool = AtomicBool::new(false);
/// An Enter held back until the L shortcut has taken effect: when, scancode.
static HELD_ENTER: Mutex<Option<(Instant, i32)>> = Mutex::new(None);

const KEYCODE_ENTER: i32 = 66;
const KEYCODE_ESCAPE: i32 = 111;
const KEYCODE_L: i32 = 40;
const SCANCODE_L: i32 = 38;

fn pass_key(down: bool, scancode: i32, keycode: i32) {
    let class = new_class(GL_INTERFACE).as_ptr() as u64;
    type Key = extern "C" fn(u64, u64, u8, i32, i32, u8);
    if let Some(f) = input_native::<Key>(GL_INTERFACE, "nativePassKeyEvent") {
        f(jni::env() as u64, class, down as u8, scancode, keycode, 0);
    }
}

/// Send a held-back Enter once its time comes.
fn send_held_enter() {
    let mut held = HELD_ENTER.lock().unwrap();
    if let Some((at, scancode)) = *held {
        if Instant::now() >= at {
            *held = None;
            drop(held);
            pass_key(true, scancode, KEYCODE_ENTER);
            pass_key(false, scancode, KEYCODE_ENTER);
        }
    }
}

/// Hand one input event to the engine the way the app's `zj.q` does:
/// mouse events (source `SOURCE_MOUSE`) go to `NativeInputInterface`'s
/// mouse calls in dp, and with a hardware keyboard (our Configuration says
/// QWERTY, not hidden) keys go to `NativeGLInterface.nativePassKeyEvent`.
fn send_input(input: &crate::window::Input) {
    use crate::window::{Input, ACTION_BUTTON_PRESS, ACTION_BUTTON_RELEASE, ACTION_HOVER_MOVE, ACTION_MOVE, ACTION_SCROLL};
    const INPUT: &str = "com/roblox/engine/jni/NativeInputInterface";
    const GL: &str = GL_INTERFACE;
    let env = jni::env() as u64;
    let trace = std::env::var_os("RUVAI_TRACE_INPUT").is_some();
    match *input {
        Input::Pointer { action, x, y, action_button, vscroll, .. } => {
            if action == ACTION_BUTTON_PRESS {
                AFTER_ESCAPE.store(false, Ordering::Relaxed); // a click may have closed the prompt
            }
            let class = new_class(INPUT).as_ptr() as u64;
            let (xd, yd) = (x / DENSITY as f32, y / DENSITY as f32);
            let mut last = MOUSE_DP.lock().unwrap();
            match action {
                ACTION_HOVER_MOVE | ACTION_MOVE => {
                    let (dx, dy) = (xd - last.0, yd - last.1);
                    *last = (xd, yd);
                    type Move = extern "C" fn(u64, u64, f32, f32, f32, f32);
                    if let Some(f) = input_native::<Move>(INPUT, "nativePassMouseMove") {
                        f(env, class, xd, yd, dx, dy);
                    }
                }
                ACTION_BUTTON_PRESS | ACTION_BUTTON_RELEASE => {
                    let down = action == ACTION_BUTTON_PRESS;
                    // The app passes getActionButton() - 1 as is.
                    let button = action_button - 1;
                    type Button = extern "C" fn(u64, u64, f32, f32, u8, i32);
                    if let Some(f) = input_native::<Button>(INPUT, "nativePassMouseButton") {
                        f(env, class, last.0, last.1, down as u8, button);
                    }
                    if trace {
                        eprintln!("[input] mouse button {button} down={down} at {:.0},{:.0} dp", last.0, last.1);
                    }
                }
                ACTION_SCROLL => {
                    type Wheel = extern "C" fn(u64, u64, f32, f32, f32);
                    if let Some(f) = input_native::<Wheel>(INPUT, "nativePassMouseWheel") {
                        f(env, class, last.0.max(0.0), last.1.max(0.0), vscroll);
                    }
                }
                _ => {} // ACTION_DOWN / ACTION_UP: the app consumes them silently.
            }
        }
        // Pointer capture (zj.i): the last position, and the relative axes in dp.
        Input::Relative { dx, dy } => {
            let class = new_class(INPUT).as_ptr() as u64;
            let last = MOUSE_DP.lock().unwrap();
            type Move = extern "C" fn(u64, u64, f32, f32, f32, f32);
            if let Some(f) = input_native::<Move>(INPUT, "nativePassMouseMove") {
                f(env, class, last.0, last.1, dx / DENSITY as f32, dy / DENSITY as f32);
            }
        }
        // The text field's paste.
        Input::Paste(ref text) => {
            let (edit, snapshot) = {
                let mut guard = EDITOR.lock().unwrap();
                let Some(e) = guard.as_mut() else { return };
                (e.insert(text), e.clone())
            };
            if edit == crate::text::Edit::Changed {
                sync_text(&snapshot);
                pass_text(&snapshot, false);
            }
        }
        Input::Key { down, keycode, scancode, meta, unicode, .. } => {
            // A focused TextBox takes the keys, as the app's text field does.
            if EDITOR.lock().unwrap().is_some() {
                // Ctrl+V / Shift+Insert: paste.
                const KEYCODE_V: i32 = 50;
                const KEYCODE_INSERT: i32 = 124;
                const CTRL: i32 = 0x1000;
                const SHIFT: i32 = 0x1;
                if (keycode == KEYCODE_V && meta & CTRL != 0) || (keycode == KEYCODE_INSERT && meta & SHIFT != 0) {
                    if down {
                        crate::window::request_paste();
                    }
                    return;
                }
                if down {
                    edit_text(keycode, unicode, meta);
                }
                return;
            }
            if keycode == KEYCODE_ENTER && AFTER_ESCAPE.load(Ordering::Relaxed) {
                // Enter on the prompt Esc opened: L, then Enter (see above).
                if down {
                    AFTER_ESCAPE.store(false, Ordering::Relaxed);
                    pass_key(true, SCANCODE_L, KEYCODE_L);
                    pass_key(false, SCANCODE_L, KEYCODE_L);
                    *HELD_ENTER.lock().unwrap() = Some((Instant::now() + Duration::from_millis(250), scancode));
                }
                return;
            }
            if down {
                AFTER_ESCAPE.store(keycode == KEYCODE_ESCAPE, Ordering::Relaxed);
            }
            if HELD_ENTER.lock().unwrap().is_some() && keycode == KEYCODE_ENTER {
                return; // its release; the held one is sent whole
            }
            let class = new_class(GL).as_ptr() as u64;
            type Key = extern "C" fn(u64, u64, u8, i32, i32, u8);
            if let Some(f) = input_native::<Key>(GL, "nativePassKeyEvent") {
                f(env, class, down as u8, scancode, keycode, 0);
            }
            if trace {
                eprintln!("[input] key {keycode} (scan {scancode}) down={down}");
            }
        }
    }
}

pub(crate) fn s(v: &str) -> u64 {
    new_string(v).as_ptr() as u64
}

fn path(p: &std::path::Path) -> u64 {
    s(&p.to_string_lossy())
}

fn total_memory_mb() -> i64 {
    let mut i: libc::sysinfo = unsafe { std::mem::zeroed() };
    unsafe { libc::sysinfo(&mut i) };
    (i.totalram as i64 * i.mem_unit as i64) >> 20
}

/// What `ph.s(context).b()` reports. Honest: a 64-bit Linux PC.
fn device_params() -> Value {
    let mem = total_memory_mb();
    new_instance(
        "com/roblox/engine/jni/model/DeviceParams",
        &[
            ("appBuildVariant", new_string("release")),
            ("appVersion", new_string(&crate::jni::java::app_version())),
            ("country", new_string("US")),
            ("cpu64Bit", Value::Int(1)),
            ("deviceName", new_string("Ruvai")),
            ("deviceSku", new_string("ruvai-linux")),
            ("deviceTotalMemoryMB", Value::Int(mem)),
            ("displayPhysicalWidthPixels", Value::Int(SCREEN_PX.0)),
            ("displayPhysicalHeightPixels", Value::Int(SCREEN_PX.1)),
            ("displayResolution", new_string(&format!("{}x{}", SCREEN_PX.0, SCREEN_PX.1))),
            ("isChrome", Value::Int(0)),
            ("isLowRamDevice", Value::Int(0)),
            // Only some Android versions report these; 0 means unknown.
            ("lowMemoryKillerBackgroundAppThreshold", Value::Int(0)),
            ("lowMemoryKillerForegroundAppThreshold", Value::Int(0)),
            ("memoryClass", Value::Int(512)),
            ("largeMemoryClass", Value::Int(1024)),
            ("manufacturer", new_string("Ruvai")),
            ("networkType", new_string("none")),
            ("osVersion", new_string("34")), // Build.VERSION.SDK_INT (Android 14), as the app sends it
            ("socModel", new_string(std::env::consts::ARCH)),
            ("testDeviceName", new_string("")),
        ],
    )
}

/// `ph.s.a()`'s PlatformParams: a PC with keyboard and mouse, no touch.
fn platform_params() -> Value {
    new_instance(
        "com/roblox/engine/jni/model/PlatformParams",
        &[
            ("assetFolderPath", new_string(ASSET_PATH.get().map(String::as_str).unwrap_or(""))),
            ("dpiScale", Value::Float(DENSITY)),
            ("isKeyboardDevice", Value::Int(1)),
            ("isMouseDevice", Value::Int(1)),
            ("isTouchDevice", Value::Int(0)),
            ("viewportWidthMm", Value::Int(SCREEN_MM.0)),
            ("viewportHeightMm", Value::Int(SCREEN_MM.1)),
        ],
    )
}

/// `android.content.res.Configuration` for a landscape PC screen with a
/// keyboard, no touch, dark mode, en-US. Values are Android's constants.
fn configuration() -> Value {
    new_instance(
        "android/content/res/Configuration",
        &[
            ("colorMode", Value::Int(0x5)),            // HDR_NO | WIDE_COLOR_GAMUT_NO
            ("densityDpi", Value::Int(DENSITY_DPI)),
            ("fontScale", Value::Float(1.0)),
            ("fontWeightAdjustment", Value::Int(0)),
            ("hardKeyboardHidden", Value::Int(1)),     // NO: a keyboard is there
            ("keyboard", Value::Int(2)),               // QWERTY
            ("keyboardHidden", Value::Int(1)),         // NO
            ("mcc", Value::Int(0)),
            ("mnc", Value::Int(0)),
            ("navigation", Value::Int(1)),             // NONAV
            ("navigationHidden", Value::Int(2)),       // YES
            ("orientation", Value::Int(2)),            // LANDSCAPE
            ("screenWidthDp", Value::Int((SCREEN_PX.0 as f64 / DENSITY) as i64)),
            ("screenHeightDp", Value::Int((SCREEN_PX.1 as f64 / DENSITY) as i64)),
            ("smallestScreenWidthDp", Value::Int((SCREEN_PX.1 as f64 / DENSITY) as i64)),
            ("screenLayout", Value::Int(0x4 | 0x10 | 0x40)), // XLARGE | LONG_NO | LTR
            ("touchscreen", Value::Int(1)),            // NOTOUCH
            ("uiMode", Value::Int(0x1 | 0x20)),        // TYPE_NORMAL | NIGHT_YES
        ],
    )
}

fn display_metrics() -> Value {
    new_instance(
        "android/util/DisplayMetrics",
        &[
            ("widthPixels", Value::Int(SCREEN_PX.0)),
            ("heightPixels", Value::Int(SCREEN_PX.1)),
            ("density", Value::Float(DENSITY)),
            ("scaledDensity", Value::Float(DENSITY)),
            ("densityDpi", Value::Int(DENSITY_DPI)),
            ("xdpi", Value::Float(SCREEN_PX.0 as f64 / (SCREEN_MM.0 as f64 / 25.4))),
            ("ydpi", Value::Float(SCREEN_PX.1 as f64 / (SCREEN_MM.1 as f64 / 25.4))),
        ],
    )
}

/// `MainGameActivity.Y()`: what Java does once the engine asks it to bootstrap.
fn bootstrap(_: &jni::Call) -> Value {
    milestone("bootstrapTheApp");
    let dev = device_params();
    call("com/roblox/engine/jni/NativeSettingsInterface", "nativeSetDeviceInfo", new_class("com/roblox/engine/jni/NativeSettingsInterface"), &[dev.as_ptr() as u64]);
    let init = new_instance(
        "com/roblox/engine/jni/autovalue/AutoValue_InitParams",
        &[
            ("baseURL", new_string(BASE_URL)),
            ("userAgent", new_string(&format!("Mozilla/5.0 (Linux; Android 14) ROBLOX Android App {} Phone Hybrid()", crate::jni::java::app_version()))),
            ("buildVariant", Value::null()),
            ("deviceParams", dev),
            ("platformParams", platform_params()),
            // InitParams' "isPotato" is the app's leanback (Android TV)
            // check: on, the engine uses Roblox's console interface.
            ("isPotato", Value::Int(console_ui() as _)),
            ("isTablet", Value::Int(0)),
            ("isVrDevice", Value::Int(0)),
            ("pioneerPlaceId", Value::Int(0)),
            ("vrContext", Value::null()),
        ],
    );
    call(ACTIVITY, "nativeAppBridgeSetInitParams", new_class(ACTIVITY), &[init.as_ptr() as u64]);
    Value::Void
}

/// `NativeHelper.gameActivity_onFlagsLoaded`: initialise the Java-side flags
/// (we have none of our own) and pass the connectivity switch back.
fn flags_loaded(_: &jni::Call) -> Value {
    milestone("onFlagsLoaded");
    let keys = new_object_array("java/lang/String", vec![]);
    call("com/roblox/client/flags/FlagJniInterface", "nativeInitializeNativeFlags", new_class("com/roblox/client/flags/FlagJniInterface"), &[keys.as_ptr() as u64]);
    call("com/roblox/engine/jni/NativeAppBridgeInterface", "setEnableConnectivityV2ForAndroid", new_class("com/roblox/engine/jni/NativeAppBridgeInterface"), &[0]);
    FLAGS_STEP_PENDING.store(true, std::sync::atomic::Ordering::SeqCst);
    Value::Void
}

/// `cf.i` case 11: the UI-thread work after flags load. Left out: FMOD's
/// Java side (audio, later), the app hang monitor, analytics, and the
/// dev-branch hook. No previous exits to report on a fresh install.
fn after_flags() {
    milestone("afterFlagsLoaded");
    const GL: &str = GL_INTERFACE;
    const SETTINGS: &str = "com/roblox/engine/jni/NativeSettingsInterface";
    let exits = new_instance("java/util/ArrayList", &[]);
    call(GL, "nativeSetAppPreviousExitReasons", new_class(GL), &[exits.as_ptr() as u64]);
    // og.k0.r(): no proxy (Java's http.proxyHost/Port are unset).
    call(SETTINGS, "nativeSetHttpClientProxy", new_class(SETTINGS), &[s(""), 0]);
    call(SETTINGS, "nativeSetPreferencesFile", new_class(SETTINGS), &[s("prefs")]);
    crate::webview::register();
}

fn register_java() {
    use jni::java::register;
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    crate::audio::register();
    register(ACTIVITY, "getResources", "()Landroid/content/res/Resources;", |_| new_instance("android/content/res/Resources", &[]));
    register("android/content/res/Resources", "getDisplayMetrics", "()Landroid/util/DisplayMetrics;", |_| display_metrics());
    register("android/content/res/Resources", "getConfiguration", "()Landroid/content/res/Configuration;", |_| configuration());
    // An empty list (previous exit reasons).
    for list in ["java/util/List", "java/util/ArrayList"] {
        register(list, "size", "()I", |_| Value::Int(0));
        register(list, "isEmpty", "()Z", |_| Value::Int(1));
    }
    // Kotlin singletons the engine reads straight from the static field.
    const DIALOGS: &str = "com/roblox/protocols/systemdialog/PlatformSystemDialogHandler";
    jni::set_static(DIALOGS, "INSTANCE", new_instance(DIALOGS, &[]));
    const AGE: &str = "com/roblox/universalapp/facialageestimation/FacialAgeEstimationProtocol";
    jni::set_static(AGE, "INSTANCE", new_instance(AGE, &[]));
    register(AGE, "setListener", "(J)V", |_| Value::Void);
    register("com/roblox/client/LocalStorageManager", "getAllocatableBytes", "()J", |_| Value::Int(allocatable_bytes()));
    // android.os.Build: what this "device" is. Honest and generic, like
    // DeviceParams: Ruvai on a Linux PC, not any real phone.
    for (name, v) in [
        ("BOARD", "ruvai"),
        ("BOOTLOADER", "unknown"),
        ("BRAND", "Ruvai"),
        ("DEVICE", "ruvai"),
        ("FINGERPRINT", "Ruvai/ruvai/ruvai:14/RUVAI/1:user/release-keys"),
        ("HARDWARE", "linux"),
        ("MANUFACTURER", "Ruvai"),
        ("MODEL", "Ruvai"),
        ("PRODUCT", "ruvai"),
        ("TAGS", "release-keys"),
        ("USER", "ruvai"),
    ] {
        jni::set_static("android/os/Build", name, new_string(v));
    }
    register("android/os/Debug", "isDebuggerConnected", "()Z", |_| Value::Int(0));
    register(HELPER, "gameActivity_setBrowserTrackerId", "(J)V", |c| {
        milestone(&format!("browserTrackerId {}", c.args.first().map(|a| a.as_i64()).unwrap_or(0)));
        Value::Void
    });
    register("com/roblox/platform/util/DeviceUtils", "getScreenPhysicalSizeInMillimeters", "(Landroid/content/Context;)Landroid/graphics/Point;", |_| {
        new_instance("android/graphics/Point", &[("x", Value::Int(SCREEN_MM.0)), ("y", Value::Int(SCREEN_MM.1))])
    });
    // Over-the-air Lua patches: the engine reports one loaded; nothing to do.
    register("com/roblox/client/scheduledwork/OtaConfigHandler", "onPatchLoadedFromNative", "(Ljava/lang/String;JJ)V", |_| Value::Void);
    // No pending in-app upgrade; cookies live in the engine (no WebView).
    register(ACTIVITY, "getAppUpgradeKey", "()Ljava/lang/String;", |_| new_string(""));
    // The engine's cookies changed: the app copies them to its cookie store
    // on the UI thread (here: the main loop).
    register(ACTIVITY, "syncCookiesFromEngine", "()V", |_| {
        COOKIE_SYNC.store(true, std::sync::atomic::Ordering::SeqCst);
        Value::Void
    });
    register(HELPER, "gameActivity_onGameLoaded", "(J)V", |c| {
        let place = c.args.first().map(|a| a.as_i64()).unwrap_or(0);
        milestone(&format!("onGameLoaded {place}"));
        // Started for a game: leaving it closes the window, as the desktop
        // player does (teleports go straight from place to place).
        GAME_CURSOR_PENDING.store(true, std::sync::atomic::Ordering::SeqCst);
        if place != 0 {
            IN_GAME.store(true, std::sync::atomic::Ordering::SeqCst);
        } else if IN_GAME.swap(false, std::sync::atomic::Ordering::SeqCst) && CLOSE_ON_LEAVE.load(std::sync::atomic::Ordering::SeqCst) {
            milestone("left the game");
            QUIT.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        Value::Void
    });
    register(HELPER, "gameActivity_onScreenOrientationChanged", "(IZ)V", |_| Value::Void);
    // A TextBox gained focus: (textBox, showNativeInput, UTF-8 text, info).
    register(HELPER, "gameActivity_showKeyboard", "(JZ[BLcom/roblox/engine/jni/model/NativeTextBoxInfo;)V", |c| {
        let a = |i: usize| c.args.get(i).copied().unwrap_or(Value::null());
        let text = jni::prim_bytes(a(2)).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let info = |name: &str| jni::field(a(3), name).map(|v| v.as_i64() != 0).unwrap_or(false);
        let editor = crate::text::Editor::new(a(0).as_i64(), &text, info("multiline"), info("manualFocusRelease"));
        if std::env::var_os("RUVAI_TRACE_INPUT").is_some() {
            eprintln!("[input] showKeyboard box {} native={} multiline={} manualRelease={} type={:?}", editor.text_box, a(1).as_i64(), editor.multiline, editor.manual_release, jni::field(a(3), "textInputType"));
        }
        sync_text(&editor);
        *EDITOR.lock().unwrap() = Some(editor);
        *TEXT_BOX.lock().unwrap() = Some(box_info(a(3)));
        Value::Void
    });
    register(HELPER, "gameActivity_hideKeyboard", "()V", |_| {
        *EDITOR.lock().unwrap() = None;
        *TEXT_BOX.lock().unwrap() = None;
        Value::Void
    });
    // Lua set the focused box's text: the field takes it, cursor at the end.
    register(HELPER, "gameActivity_onLuaTextBoxChanged", "(Ljava/lang/String;)V", |c| {
        let text = c.args.first().and_then(|v| v.as_str()).unwrap_or_default();
        let mut guard = EDITOR.lock().unwrap();
        if let Some(e) = guard.as_mut() {
            *e = crate::text::Editor::new(e.text_box, &text, e.multiline, e.manual_release);
        }
        Value::Void
    });
    // The Lua app's home page is up: the time to hand over a pending link.
    register(HELPER, "gameActivity_onHomePageInteractive", "()V", |_| {
        HOME_READY.store(true, std::sync::atomic::Ordering::SeqCst);
        milestone("homePageInteractive");
        Value::Void
    });
    // The box moved or changed: the app reads it again (nativeGetTextBoxInfo)
    // on the UI thread.
    register(HELPER, "gameActivity_onLuaTextBoxPropertyChanged", "()V", |_| {
        TEXT_BOX_CHANGED.store(true, std::sync::atomic::Ordering::SeqCst);
        Value::Void
    });
    // The engine's verdict on this app version against Roblox's minimum.
    register(HELPER, "gameActivity_setAppUpgradeStatus", "(IILjava/lang/String;Ljava/lang/String;)V", |c| {
        let a = |i: usize| c.args.get(i).map(|v| v.as_i64()).unwrap_or(-1);
        milestone(&format!("appUpgradeStatus result={} status={}", a(0), a(1)));
        Value::Void
    });
    register(ACTIVITY, "bootstrapTheApp", "()V", bootstrap);
    register(ACTIVITY, "getNativeHelper", "()Lcom/roblox/client/startup/NativeHelper;", |_| helper());
    register(HELPER, "gameActivity_getShellFlagKeys", "()[Ljava/lang/String;", |_| {
        milestone("getShellFlagKeys");
        new_object_array("java/lang/String", vec![])
    });
    register(HELPER, "gameActivity_onFlagsLoaded", "(Ljava/nio/ByteBuffer;)V", flags_loaded);
    register(HELPER, "gameActivity_onFlagsFailed", "()V", |_| {
        milestone("onFlagsFailed");
        Value::Void
    });
    register(HELPER, "gameActivity_onEngineInitialized", "()V", |_| {
        milestone("onEngineInitialized");
        peek_engine();
        Value::Void
    });
    register(HELPER, "gameActivity_onAppReady", "(Ljava/lang/String;)V", |_| {
        milestone("onAppReady");
        let _ = APP_READY_AT.set(std::time::Instant::now());
        Value::Void
    });
    register(HELPER, "gameActivity_onLandingPageMount", "()V", |_| {
        milestone("onLandingPageMount");
        Value::Void
    });
    register(HELPER, "gameActivity_onHomePageLoaded", "()V", |_| {
        milestone("onHomePageLoaded");
        Value::Void
    });
}

fn helper() -> Value {
    static H: OnceLock<usize> = OnceLock::new();
    Value::Obj(*H.get_or_init(|| new_instance(HELPER, &[]).as_ptr() as usize))
}

/// Steps 1–4 of the start-up order, then wait up to `wait` for the engine's
/// own thread to report back. `lib` must have had its constructors and
/// `JNI_OnLoad` run already. Never logs in. With `window`, an X11 window
/// stands in for the activity's surface (M4) and the run lasts until it's
/// closed or `wait` is up.
pub fn run(lib: &'static Library, dirs: &Dirs, wait: Duration, window: bool) -> Progress {
    let _ = LIB.set(lib as *const Library as usize);
    RUVAI_ENGINE_BASE.store(lib.base(), std::sync::atomic::Ordering::Relaxed);
    let _ = FILES_DIR.set(dirs.files.clone());
    register_java();
    for d in [&dirs.files, &dirs.cache, &dirs.external] {
        let _ = std::fs::create_dir_all(d);
    }
    let assets = new_instance("android/content/res/AssetManager", &[]);
    let am = assets.as_ptr() as u64;

    // 1. RobloxApplication.onCreate
    call("com/roblox/client/JNIAAssetManagerSetup", "initNative", new_class("com/roblox/client/JNIAAssetManagerSetup"), &[am]);
    call("com/roblox/client/LocalStorageManager", "initStorageManagerNativeV3", new_instance("com/roblox/client/LocalStorageManager", &[]), &[am, path(&dirs.files), path(&dirs.cache)]);

    // 2. og.k0.s(), from MainGameActivity.onCreate (Crashpad left out).
    const SETTINGS: &str = "com/roblox/engine/jni/NativeSettingsInterface";
    let c = new_class(SETTINGS);
    call(SETTINGS, "nativeSetExceptionReasonFilename", c, &[s("exception_reason.txt")]);
    call(SETTINGS, "nativeSetBaseUrl", c, &[s(BASE_URL), s(API_URL)]);
    call(SETTINGS, "nativeSetRobloxChannel", c, &[s("")]);
    call(SETTINGS, "nativeOverrideChannelPlatformName", c, &[s("GoogleAndroidApp")]);
    call(SETTINGS, "nativeSetCacheDirectory", c, &[path(&dirs.cache)]);
    call(SETTINGS, "nativeSetFilesDirectory", c, &[path(&dirs.files)]);
    call(SETTINGS, "nativeInitFastLog", c, &[]);
    call(SETTINGS, "nativeSetRobloxVersion", c, &[s(&crate::jni::java::app_version())]);
    // The cookies kept from last time (og.k0: CookieManager → engine).
    let saved = crate::cookies::header(&crate::cookies::load(&dirs.files));
    call(SETTINGS, "nativeSetMultipleCookies", c, &[s(crate::cookies::URL), s(&saved)]);

    // 3. Still MainGameActivity.onCreate.
    // The app passes `<assets>/content/` (trailing slash included); the engine
    // finds `android/`, `ExtraContent/` and the rest next to `content/`.
    let asset_path = ASSET_PATH.get_or_init(|| format!("{}/", dirs.assets.join("content").display()));
    call(ACTIVITY, "nativeSetAssetPath", new_class(ACTIVITY), &[s(asset_path)]);
    call(ACTIVITY, "nativeEnableVersionBFlagCache", new_class(ACTIVITY), &[0]);
    // Local flag overrides, read when the flags load (step 7).
    if let Some(overrides) = flag_overrides() {
        call(ACTIVITY, "nativePreloadFlagOverrides", new_class(ACTIVITY), &[s(&overrides)]);
        milestone(&format!("flagOverrides {overrides}"));
    }

    // 4. GameActivity.onCreate, on the UI thread (which has a looper on
    // Android: GameActivity hangs its message pipe off it).
    crate::android::prepare_main_looper();
    const GA: &str = "com/google/androidgamesdk/GameActivity";
    let activity = new_instance(ACTIVITY, &[]);
    let config = configuration();
    let handle = call(GA, "initializeNativeCode", activity, &[path(&dirs.files), path(&dirs.external), path(&dirs.external), am, 0, config.as_ptr() as u64]).unwrap_or(0);
    step(format!("initializeNativeCode returned {handle:#x}"));
    if handle != 0 {
        let input = new_instance("com/google/androidgamesdk/gametextinput/InputConnection", &[]);
        call(GA, "setInputConnectionNative", activity, &[handle, input.as_ptr() as u64]);
        call(GA, "onStartNative", activity, &[handle]);
        call(GA, "onResumeNative", activity, &[handle]);
    }

    // 4b. The activity's SurfaceView: surfaceCreated, surfaceChanged, focus.
    let mut surface = None;
    let (mut last_rates_check, mut last_rates) = (Instant::now(), None::<(f32, Vec<f32>)>);
    let (mut fps_window, mut fps_frames) = (Instant::now(), 0u64);
    if window && handle != 0 {
        match crate::window::create(&TITLE.lock().unwrap().clone().unwrap_or_else(|| "Ruvai runtime (test)".into()), WINDOW_PX.0, WINDOW_PX.1) {
            Ok(w) => {
                // Before the engine makes its swapchain.
                unlock_if_capped_above(crate::window::refresh_rates().map(|r| r.0));
                let sf = new_instance("android/view/Surface", &[]).as_ptr() as u64;
                call(GA, "onSurfaceCreatedNative", activity, &[handle, sf]);
                let (wd, ht) = w.size();
                call(GA, "onSurfaceChangedNative", activity, &[handle, sf, PIXEL_FORMAT_RGBA_8888, wd as u64, ht as u64]);
                call(GA, "onWindowFocusChangedNative", activity, &[handle, 1]);
                milestone("windowShown");
                // Wake the UI loop as soon as input arrives.
                if let Some(fd) = crate::window::connection_fd() {
                    crate::android::watch_main_fd(fd);
                }
                surface = Some(sf);
            }
            Err(e) => step(format!("window: {e}")),
        }
    }

    // 5. The engine takes over; wait for it to report back.
    let end = Instant::now() + wait;
    while Instant::now() < end {
        if let Some(sf) = surface {
            let ev = crate::window::pump();
            for i in &ev.input {
                send_input(i);
            }
            send_held_enter();
            for e in crate::gamepad::poll() {
                send_pad(&e);
            }
            // zj.j / zj.i: capture the pointer while the engine locks the
            // mouse to the middle (first person, shift lock).
            let lock = mouse_locked_center();
            if lock != crate::window::mouse_locked() {
                milestone(if lock { "mouse locked" } else { "mouse freed" });
            }
            crate::window::set_mouse_lock(lock);
            if GAME_CURSOR_PENDING.swap(false, std::sync::atomic::Ordering::SeqCst) {
                crate::window::use_game_cursor(IN_GAME.load(std::sync::atomic::Ordering::SeqCst));
            }
            // The monitor's refresh rates, as the app passes them from its
            // display listener: the engine caps frames to the display.
            if last_rates_check.elapsed() >= Duration::from_secs(2) && status().milestones.iter().any(|m| m == "onEngineInitialized") {
                last_rates_check = Instant::now();
                if let Some(rates) = crate::window::refresh_rates() {
                    if last_rates.as_ref() != Some(&rates) {
                        unlock_if_capped_above(Some(rates.0));
                        pass_refresh_rates(&rates);
                        last_rates = Some(rates);
                    }
                }
            }
            // Frames per second, to the run's log every 10 s.
            if fps_window.elapsed() >= Duration::from_secs(10) {
                let frames = crate::vulkan::frames();
                let fps = (frames - fps_frames) as f64 / fps_window.elapsed().as_secs_f64();
                (fps_window, fps_frames) = (Instant::now(), frames);
                if fps > 0.5 {
                    FPS_PEAK.fetch_max(fps as u64, std::sync::atomic::Ordering::Relaxed);
                    eprintln!("ruvai-droid: {fps:.0} fps ({})", crate::vulkan::present_mode_name(crate::vulkan::PRESENT_MODE.load(std::sync::atomic::Ordering::SeqCst)));
                }
            }
            if let Some((wd, ht)) = ev.resized {
                // The screen in dp, for AConfiguration readers, then the surface.
                let mut cfg = crate::android::current_config();
                (cfg.width_dp, cfg.height_dp) = ((wd as f64 / DENSITY) as i32, (ht as f64 / DENSITY) as i32);
                crate::android::set_config(cfg);
                call(GA, "onSurfaceChangedNative", activity, &[handle, sf, PIXEL_FORMAT_RGBA_8888, wd as u64, ht as u64]);
            }
            if ev.closed {
                milestone("windowClosed");
                break;
            }
            if QUIT.load(std::sync::atomic::Ordering::SeqCst) {
                milestone("asked to quit");
                break;
            }
        }
        if surface.is_none() && status().milestones.iter().any(|m| m == "onFlagsFailed" || m == "onEngineInitialized") {
            // Give it a moment to get further, then stop watching.
            std::thread::sleep(Duration::from_secs(2));
            break;
        }
        // The UI thread's jobs meanwhile: what Java posts to it, and its looper.
        if FLAGS_STEP_PENDING.swap(false, std::sync::atomic::Ordering::SeqCst) {
            after_flags();
        }
        // The app's text field brings up the input method when a TextBox
        // takes focus and hides it after; GameActivity hears of that through
        // its insets listener. The engine reads typed text only while the
        // input method is up.
        let want = EDITOR.lock().unwrap().is_some();
        if want != IME_SHOWN.swap(want, std::sync::atomic::Ordering::SeqCst) {
            call(GA, "onSoftwareKeyboardVisibilityChangedNative", activity, &[handle, want as u64]);
        }
        if surface.is_some() {
            sync_overlay(crate::window::take_exposed());
        }
        // Web pages the app opens (the sign-in challenge): our browser window.
        for r in crate::webview::take_requests() {
            use crate::webview::Request;
            match r {
                Request::Open { url, title, visible, window_type } => {
                    let ok = crate::browser::open(&url, &title, visible);
                    milestone(&format!("webview open {window_type:?} {} → {ok}", url.split('?').next().unwrap_or("")));
                }
                Request::Mutate { visible: Some(v) } => crate::browser::set_visible(v),
                Request::Mutate { visible: None } => {}
                Request::Close => {
                    crate::browser::close();
                    milestone("webview close");
                }
            }
        }
        if link_due() {
            if let Some(l) = LINK.lock().unwrap().take() {
                open_link(&l);
            }
        }
        if COOKIE_SYNC.swap(false, std::sync::atomic::Ordering::SeqCst) {
            sync_cookies();
        }
        crate::browser::pump();
        // X input also wakes it (its socket is watched); the cap covers events
        // Xlib has already queued from another thread.
        crate::android::poll_main(if crate::browser::is_open() { 10 } else if surface.is_some() { 16 } else { 100 });
    }
    sync_cookies();
    status()
}

/// Where the focused TextBox is, for the text overlay.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
static TEXT_BOX: Mutex<Option<crate::overlay::BoxInfo>> = Mutex::new(None);
static TEXT_BOX_CHANGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A `NativeTextBoxInfo` object as the overlay's [`crate::overlay::BoxInfo`].
fn box_info(info: Value) -> crate::overlay::BoxInfo {
    let f = |n: &str| jni::field(info, n).map(|v| v.as_f64() as f32).unwrap_or(0.0);
    let i = |n: &str| jni::field(info, n).map(|v| v.as_i64()).unwrap_or(0);
    crate::overlay::BoxInfo {
        x: f("x"),
        y: f("y"),
        width: f("width"),
        height: f("height"),
        font_size: f("fontSize"),
        x_alignment: i("xAlignment") as i32,
        y_alignment: i("yAlignment") as i32,
        text_color: i("textColor") as u32,
        padding: [f("paddingLeft"), f("paddingTop"), f("paddingRight"), f("paddingBottom")],
        multiline: i("multiline") != 0,
        password: crate::overlay::is_password(i("textInputType") as i32),
    }
}

/// Draw (or hide) the text being typed over its box.
fn sync_overlay(exposed: bool) {
    if TEXT_BOX_CHANGED.swap(false, std::sync::atomic::Ordering::SeqCst) {
        let info = call(GL_INTERFACE, "nativeGetTextBoxInfo", new_class(GL_INTERFACE), &[]).filter(|p| *p != 0);
        if let Some(p) = info {
            let mut tb = TEXT_BOX.lock().unwrap();
            if tb.is_some() {
                *tb = Some(box_info(Value::obj(p as jni::JObj)));
            }
        }
    }
    let state = {
        let ed = EDITOR.lock().unwrap();
        let tb = TEXT_BOX.lock().unwrap();
        ed.as_ref().zip(tb.clone()).map(|(e, b)| (b, e.text(), e.cursor(), e.selection()))
    };
    crate::overlay::sync(state.as_ref().map(|(b, t, c, s)| (b, t.as_str(), *c, *s)), exposed);
}

/// A gamepad event, the app's way (see [`crate::gamepad`]). Buttons and
/// sticks only reach the engine while the window has focus, as on Android.
/// Roblox's console (TV) interface (`RUVAI_CONSOLE_UI=1`, from Ruvai's
/// settings).
fn console_ui() -> bool {
    std::env::var("RUVAI_CONSOLE_UI").is_ok_and(|v| v == "1")
}

/// The best 10-second frame rate of the run.
pub static FPS_PEAK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Ruvai's frame rate cap (`RUVAI_FPS_CAP`; 9999 = unlimited), which the
/// engine also gets as `DFIntTaskSchedulerTargetFps`. Above the display's
/// rate, vsync would hold it back, so presentation switches to mailbox.
fn unlock_if_capped_above(display_hz: Option<f32>) {
    let cap: f32 = std::env::var("RUVAI_FPS_CAP").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let unlock = cap > display_hz.unwrap_or(60.0) + 0.5;
    crate::vulkan::set_unlocked(unlock);
}

/// `NativeGLInterface.nativePassCurrentDisplayRefreshRate` and
/// `nativePassSupportedRefreshRates`, from the window's monitor.
fn pass_refresh_rates((current, all): &(f32, Vec<f32>)) {
    // A float argument travels in xmm0, so this one is called by its type.
    type Rate = extern "C" fn(u64, u64, f32);
    if let Some(f) = input_native::<Rate>(GL_INTERFACE, "nativePassCurrentDisplayRefreshRate") {
        f(jni::env() as u64, new_class(GL_INTERFACE).as_ptr() as u64, *current);
    }
    let arr = jni::new_float_array(all);
    call(GL_INTERFACE, "nativePassSupportedRefreshRates", new_class(GL_INTERFACE), &[arr.as_ptr() as u64]);
    milestone(&format!("display {current:.0} Hz (offers {})", all.iter().map(|r| format!("{r:.0}")).collect::<Vec<_>>().join("/")));
}

fn send_pad(e: &crate::gamepad::PadEvent) {
    use crate::gamepad::{PadEvent, AXES, AXES_PRESENT, SUPPORTED_KEYS};
    const INPUT: &str = "com/roblox/engine/jni/NativeInputInterface";
    let env = jni::env() as u64;
    let input = new_class(INPUT).as_ptr() as u64;
    match e {
        PadEvent::Connected { id, kind, name } => {
            type Key = extern "C" fn(u64, u64, i32, i32, u8, i32);
            type Motion = extern "C" fn(u64, u64, i32, i32, i32, u8, i32);
            type Connect = extern "C" fn(u64, u64, i32, i32);
            if let Some(f) = input_native::<Key>(INPUT, "nativeSetGamepadSupportedKeyWithGamepadType") {
                for k in SUPPORTED_KEYS {
                    f(env, input, *id, k, 1, *kind);
                }
            }
            if let Some(f) = input_native::<Motion>(INPUT, "nativeSetGamepadSupportedMotionWithGamepadType") {
                for a in AXES {
                    let has = AXES_PRESENT.contains(&a) as u8;
                    f(env, input, *id, a, -1, has, *kind);
                    if a == 15 || a == 16 {
                        f(env, input, *id, a, 1, has, *kind);
                    }
                }
            }
            if let Some(f) = input_native::<Connect>(INPUT, "nativeGamepadConnectEventWithGamepadType") {
                f(env, input, *id, *kind);
            }
            milestone(&format!("gamepad connected: {name} (type {kind})"));
        }
        PadEvent::Disconnected { id } => {
            type Disconnect = extern "C" fn(u64, u64, i32);
            if let Some(f) = input_native::<Disconnect>(INPUT, "nativeGamepadDisconnectEvent") {
                f(env, input, *id);
            }
            milestone("gamepad disconnected");
        }
        _ if !crate::window::focused() => {}
        PadEvent::Button { id, keycode, down, .. } => {
            // zj.h, the game view's key listener, takes controller keys before
            // the activity sees them: (device, keycode, 1 = down / 0 = up).
            type Button = extern "C" fn(u64, u64, i32, i32, i32);
            if let Some(f) = input_native::<Button>(INPUT, "nativeGamepadButtonEvent") {
                f(env, input, *id, *keycode, *down as i32);
            }
        }
        PadEvent::Axis { id, axis, x, y, z } => {
            type Axis = extern "C" fn(u64, u64, i32, i32, f32, f32, f32);
            if let Some(f) = input_native::<Axis>(INPUT, "nativeGamepadAxisEvent") {
                f(env, input, *id, *axis, *x, *y, *z);
            }
        }
    }
}

/// `NativeInputInterface.nativeGetMainWindowIsMouseLockedCenter()`.
fn mouse_locked_center() -> bool {
    const INPUT: &str = "com/roblox/engine/jni/NativeInputInterface";
    type Get = extern "C" fn(u64, u64) -> u8;
    let class = new_class(INPUT).as_ptr() as u64;
    input_native::<Get>(INPUT, "nativeGetMainWindowIsMouseLockedCenter").is_some_and(|f| f(jni::env() as u64, class) != 0)
}

/// SIGTERM / SIGINT arrived: leave the loop (saving the session) and exit.
static QUIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn on_quit(_: libc::c_int) {
    QUIT.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// Quit cleanly on SIGTERM (how the launcher stops a client) and SIGINT.
pub fn quit_on_signals() {
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = on_quit as *const () as usize;
        for sig in [libc::SIGTERM, libc::SIGINT] {
            libc::sigaction(sig, &sa, std::ptr::null_mut());
        }
    }
}

/// The window's title (tests keep the default).
static TITLE: Mutex<Option<String>> = Mutex::new(None);

pub fn set_title(title: &str) {
    *TITLE.lock().unwrap() = Some(title.to_string());
}

/// The game changed: the main loop updates the cursor (X calls belong there).
static GAME_CURSOR_PENDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Debugging: `RUVAI_PEEK=0x73d7e18,…` prints the 32-bit values at those
/// offsets into the engine (flag values, for one) once it has started.
fn peek_engine() {
    let Ok(list) = std::env::var("RUVAI_PEEK") else { return };
    let base = RUVAI_ENGINE_BASE.load(std::sync::atomic::Ordering::Relaxed);
    for off in list.split(',').filter_map(|o| u64::from_str_radix(o.trim().trim_start_matches("0x"), 16).ok()) {
        let v = unsafe { std::ptr::read_volatile((base as u64 + off) as *const i32) };
        eprintln!("ruvai-droid: peek {off:#x} = {v}");
    }
}

/// In a game now / close the window when it's left.
static IN_GAME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static CLOSE_ON_LEAVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Close the window when the player leaves the game (launches for a game).
pub fn close_on_leave(on: bool) {
    CLOSE_ON_LEAVE.store(on, std::sync::atomic::Ordering::SeqCst);
}

/// A deep link to hand the app once its home page is up.
static LINK: Mutex<Option<String>> = Mutex::new(None);
static HOME_READY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// When the app first said it was ready.
static APP_READY_AT: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
/// How long after the app is ready to wait for its home page before opening
/// a pending link anyway: some versions (2.749) never report the home page.
const HOME_PAGE_WAIT: std::time::Duration = std::time::Duration::from_secs(10);

/// Whether a pending link can be handed over: the home page is up, or the
/// app has been ready long enough that it isn't going to say so.
fn link_due() -> bool {
    HOME_READY.load(std::sync::atomic::Ordering::SeqCst) || APP_READY_AT.get().is_some_and(|t| t.elapsed() >= HOME_PAGE_WAIT)
}

/// Open `link` (a `roblox://` deep link) once the app is ready, as Android
/// does with the intent that started it.
pub fn open_link_when_ready(link: &str) {
    *LINK.lock().unwrap() = Some(link.to_string());
}

/// `LinkingProtocol.f()`: publish `{url}` on the message bus under
/// `getDetectURLId()` for the Lua app's link handling.
fn open_link(link: &str) {
    const LINKING: &str = "com/roblox/universalapp/linking/JNILinkingProtocol";
    const BUS: &str = "com/roblox/universalapp/messagebus/MessageBus";
    let get = |m: &str| crate::webview::string_of(call(LINKING, m, new_class(LINKING), &[]));
    // getDetectURLId() is already the bus's message id (the app publishes to it).
    let (id, key) = (get("getDetectURLId"), get("getUrlKey"));
    let json = serde_json::json!({ key: link }).to_string();
    call(BUS, "publishRaw", new_instance(BUS, &[]), &[s(&id), s(&json)]);
    milestone(&format!("opened link {link}"));
}

/// Set when the engine calls `syncCookiesFromEngine`.
static COOKIE_SYNC: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Copy the engine's `roblox.com` cookies to the store (`oj.a0`).
fn sync_cookies() {
    const SETTINGS: &str = "com/roblox/engine/jni/NativeSettingsInterface";
    let Some(dir) = FILES_DIR.get() else { return };
    let Some(r) = call(SETTINGS, "nativeGetCookiesInNetscapeFormat", new_class(SETTINGS), &[s(crate::cookies::URL)]) else { return };
    let list = Value::obj(r as jni::JObj).as_str().unwrap_or_default();
    let cookies = crate::cookies::from_netscape(&list);
    match crate::cookies::save(dir, &cookies) {
        Ok(()) => milestone(&format!("cookies saved ({})", cookies.len())),
        Err(e) => milestone(&format!("cookies not saved: {e}")),
    }
}
