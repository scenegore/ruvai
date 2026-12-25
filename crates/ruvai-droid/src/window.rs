//! M4: the window.
//!
//! On Android the engine gets an `ANativeWindow*` from the Java `Surface`
//! and hands it to EGL (or Vulkan). Here an `ANativeWindow` is a small
//! struct around an X11 window (Wayland desktops run it through XWayland),
//! and the EGL entry points that take Android types are translated to the
//! host's EGL on the X11 platform. Everything else in EGL/GLES goes straight
//! to the host driver.
//!
//! libX11 and libEGL are opened at run time, so building needs neither.
//! Vulkan's Android surface is translated in [`crate::vulkan`].

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, CStr, CString};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

type Display = c_void;
type XWindow = c_ulong;
type Atom = c_ulong;

/// The libX11 calls we use.
struct X11 {
    open_display: extern "C" fn(*const c_char) -> *mut Display,
    set_io_error_handler: extern "C" fn(Option<extern "C" fn(*mut Display) -> c_int>) -> *mut c_void,
    default_root_window: extern "C" fn(*mut Display) -> XWindow,
    create_simple_window: extern "C" fn(*mut Display, XWindow, c_int, c_int, c_uint, c_uint, c_uint, c_ulong, c_ulong) -> XWindow,
    store_name: extern "C" fn(*mut Display, XWindow, *const c_char) -> c_int,
    select_input: extern "C" fn(*mut Display, XWindow, c_long) -> c_int,
    map_window: extern "C" fn(*mut Display, XWindow) -> c_int,
    flush: extern "C" fn(*mut Display) -> c_int,
    pending: extern "C" fn(*mut Display) -> c_int,
    next_event: extern "C" fn(*mut Display, *mut XEvent) -> c_int,
    intern_atom: extern "C" fn(*mut Display, *const c_char, c_int) -> Atom,
    set_wm_protocols: extern "C" fn(*mut Display, XWindow, *mut Atom, c_int) -> c_int,
    change_property: extern "C" fn(*mut Display, XWindow, Atom, Atom, c_int, c_int, *const u8, c_int) -> c_int,
    lookup_string: extern "C" fn(*mut XEvent, *mut c_char, c_int, *mut c_ulong, *mut c_void) -> c_int,
    warp_pointer: extern "C" fn(*mut Display, XWindow, XWindow, c_int, c_int, c_uint, c_uint, c_int, c_int) -> c_int,
    grab_pointer: extern "C" fn(*mut Display, XWindow, c_int, c_uint, c_int, c_int, XWindow, c_ulong, c_ulong) -> c_int,
    ungrab_pointer: extern "C" fn(*mut Display, c_ulong) -> c_int,
    connection_number: extern "C" fn(*mut Display) -> c_int,
    convert_selection: extern "C" fn(*mut Display, Atom, Atom, Atom, XWindow, c_ulong) -> c_int,
    get_window_property: extern "C" fn(*mut Display, XWindow, Atom, c_long, c_long, c_int, Atom, *mut Atom, *mut c_int, *mut c_ulong, *mut c_ulong, *mut *mut u8) -> c_int,
    free: extern "C" fn(*mut c_void) -> c_int,
    create_bitmap_from_data: extern "C" fn(*mut Display, XWindow, *const c_char, c_uint, c_uint) -> c_ulong,
    create_pixmap_cursor: extern "C" fn(*mut Display, c_ulong, c_ulong, *const XColor, *const XColor, c_uint, c_uint) -> c_ulong,
    define_cursor: extern "C" fn(*mut Display, XWindow, c_ulong) -> c_int,
    undefine_cursor: extern "C" fn(*mut Display, XWindow) -> c_int,
    send_event: extern "C" fn(*mut Display, XWindow, c_int, c_long, *mut XEvent) -> c_int,
}

/// Xlib's `XColor`.
#[repr(C)]
struct XColor {
    pixel: c_ulong,
    red: u16,
    green: u16,
    blue: u16,
    flags: c_char,
    pad: c_char,
}

/// An `XEvent` (a union of 24 longs).
#[repr(C)]
pub struct XEvent {
    pub raw: [c_long; 24],
}

impl XEvent {
    fn kind(&self) -> c_int {
        self.raw[0] as c_int
    }
    /// Two `int`s packed in one long, as Xlib lays out x/y and width/height.
    fn ints(&self, i: usize) -> (i32, i32) {
        let v = self.raw[i] as u64;
        (v as u32 as i32, (v >> 32) as u32 as i32)
    }
}

const KEY_PRESS: c_int = 2;
const KEY_RELEASE: c_int = 3;
const BUTTON_PRESS: c_int = 4;
const BUTTON_RELEASE: c_int = 5;
const MOTION_NOTIFY: c_int = 6;
const FOCUS_IN: c_int = 9;
const EXPOSE: c_int = 12;
const FOCUS_OUT: c_int = 10;
const CONFIGURE_NOTIFY: c_int = 22;
const MAP_NOTIFY: c_int = 19;
const SELECTION_NOTIFY: c_int = 31;
const CLIENT_MESSAGE: c_int = 33;
const INPUT_MASK: c_long = 1 | 2 | 4 | 8 | 64; // key press/release, button press/release, pointer motion
const STRUCTURE_NOTIFY_MASK: c_long = 1 << 17;
const EXPOSURE_MASK: c_long = 1 << 15;
const FOCUS_CHANGE_MASK: c_long = 1 << 21;

fn sym<T>(lib: *mut c_void, name: &str) -> Option<T> {
    let c = CString::new(name).ok()?;
    let p = unsafe { libc::dlsym(lib, c.as_ptr()) };
    (!p.is_null()).then(|| unsafe { std::mem::transmute_copy(&p) })
}

fn open(name: &str) -> *mut c_void {
    let c = CString::new(name).unwrap();
    unsafe { libc::dlopen(c.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) }
}

fn x11() -> Option<&'static X11> {
    static X: OnceLock<Option<X11>> = OnceLock::new();
    X.get_or_init(|| {
        let l = open("libX11.so.6");
        if l.is_null() {
            return None;
        }
        // The engine renders from its own threads.
        if let Some(init) = sym::<extern "C" fn() -> c_int>(l, "XInitThreads") {
            init();
        }
        Some(X11 {
            open_display: sym(l, "XOpenDisplay")?,
            set_io_error_handler: sym(l, "XSetIOErrorHandler")?,
            default_root_window: sym(l, "XDefaultRootWindow")?,
            create_simple_window: sym(l, "XCreateSimpleWindow")?,
            store_name: sym(l, "XStoreName")?,
            select_input: sym(l, "XSelectInput")?,
            map_window: sym(l, "XMapWindow")?,
            flush: sym(l, "XFlush")?,
            pending: sym(l, "XPending")?,
            next_event: sym(l, "XNextEvent")?,
            intern_atom: sym(l, "XInternAtom")?,
            set_wm_protocols: sym(l, "XSetWMProtocols")?,
            change_property: sym(l, "XChangeProperty")?,
            lookup_string: sym(l, "XLookupString")?,
            warp_pointer: sym(l, "XWarpPointer")?,
            grab_pointer: sym(l, "XGrabPointer")?,
            ungrab_pointer: sym(l, "XUngrabPointer")?,
            connection_number: sym(l, "XConnectionNumber")?,
            convert_selection: sym(l, "XConvertSelection")?,
            get_window_property: sym(l, "XGetWindowProperty")?,
            free: sym(l, "XFree")?,
            create_bitmap_from_data: sym(l, "XCreateBitmapFromData")?,
            create_pixmap_cursor: sym(l, "XCreatePixmapCursor")?,
            define_cursor: sym(l, "XDefineCursor")?,
            undefine_cursor: sym(l, "XUndefineCursor")?,
            send_event: sym(l, "XSendEvent")?,
        })
    })
    .as_ref()
}

/// The X connection, opened on first use (EGL may ask before the window
/// exists).
fn display() -> *mut Display {
    static D: OnceLock<usize> = OnceLock::new();
    *D.get_or_init(|| {
        x11()
            .map(|x| {
                (x.set_io_error_handler)(Some(display_lost));
                (x.open_display)(std::ptr::null()) as usize
            })
            .unwrap_or(0)
    }) as *mut Display
}

/// Make the game window invisible at once (fully transparent), from any
/// thread: for leaving, so nothing drawn after that shows. The window stays
/// mapped, so presenting to it carries on as before.
pub fn hide_now() {
    let (Some(x), p) = (x11(), WINDOW.load(Ordering::SeqCst)) else { return };
    let d = display();
    if p == 0 || d.is_null() {
        return;
    }
    let w = unsafe { &*(p as *const NativeWindow) };
    const XA_CARDINAL: Atom = 6;
    let opacity: [c_long; 1] = [0];
    let a = (x.intern_atom)(d, c"_NET_WM_WINDOW_OPACITY".as_ptr(), 0);
    (x.change_property)(d, w.xwin, a, XA_CARDINAL, 32, 0, opacity.as_ptr() as *const u8, 1);
    (x.flush)(d);
}

/// The exit code when the X server went away (Xwayland crashed, the session
/// ended): not the game crashing, so the launcher doesn't rejoin.
/// `ruvai_core::engine::droid::DISPLAY_LOST` is the same number.
pub const DISPLAY_LOST: i32 = 75;

/// Xlib's fatal I/O error handler: the connection to the X server is gone.
extern "C" fn display_lost(_d: *mut Display) -> c_int {
    eprintln!("ruvai-droid: lost the connection to the display (the X server went away)");
    std::process::exit(DISPLAY_LOST)
}

/// What the engine holds as `ANativeWindow*`.
#[repr(C)]
pub struct NativeWindow {
    magic: u64,
    pub xwin: XWindow,
    width: AtomicI32,
    height: AtomicI32,
    refs: AtomicI32,
}

const MAGIC: u64 = u64::from_le_bytes(*b"RUVAIWIN");

static WINDOW: AtomicUsize = AtomicUsize::new(0);
static WM_DELETE: AtomicUsize = AtomicUsize::new(0);

fn ours(w: *mut NativeWindow) -> Option<&'static NativeWindow> {
    let p = WINDOW.load(Ordering::SeqCst);
    (p != 0 && w as usize == p).then(|| unsafe { &*(p as *const NativeWindow) }).filter(|w| w.magic == MAGIC)
}

/// The X window behind an `ANativeWindow*` of ours.
pub fn x_window_of(w: *mut c_void) -> Option<c_ulong> {
    ours(w as *mut NativeWindow).map(|w| w.xwin)
}

/// The X connection (null without one), for Vulkan's Xlib surfaces.
pub fn x_display() -> *mut c_void {
    display()
}

/// The window, if one has been created.
pub fn window() -> Option<&'static NativeWindow> {
    let p = WINDOW.load(Ordering::SeqCst);
    (p != 0).then(|| unsafe { &*(p as *const NativeWindow) })
}

impl NativeWindow {
    pub fn size(&self) -> (i32, i32) {
        (self.width.load(Ordering::SeqCst), self.height.load(Ordering::SeqCst))
    }
    pub fn as_ptr(&self) -> *mut c_void {
        self as *const _ as *mut c_void
    }
}

/// Open the window (once). Fails without an X server (`DISPLAY`).
pub fn create(title: &str, width: i32, height: i32) -> Result<&'static NativeWindow, String> {
    if let Some(w) = window() {
        return Ok(w);
    }
    let x = x11().ok_or("libX11.so.6 not found")?;
    let d = display();
    if d.is_null() {
        return Err("can't open the X display (is DISPLAY set?)".into());
    }
    let root = (x.default_root_window)(d);
    // RUVAI_WINDOW_MODE (from the launcher's settings): "fullscreen" asks
    // the window manager for full screen from the start; "borderless" is an
    // undecorated window the size of the monitor (stays an ordinary window).
    let mode = std::env::var("RUVAI_WINDOW_MODE").unwrap_or_default();
    let (mut px, mut py, mut width, mut height) = (0, 0, width, height);
    let target = target_monitor();
    if let Some(m) = &target {
        if mode == "windowed" || mode.is_empty() {
            // Centred on the chosen display.
            px = m.x + (m.width - width).max(0) / 2;
            py = m.y + (m.height - height).max(0) / 2;
        } else {
            // Borderless and full screen: the whole display.
            (px, py, width, height) = (m.x, m.y, m.width, m.height);
        }
    }
    let xwin = (x.create_simple_window)(d, root, px, py, width as c_uint, height as c_uint, 0, 0, 0);
    let long_prop = |name: &std::ffi::CStr, ty: Atom, vals: &[c_long]| {
        let a = (x.intern_atom)(d, name.as_ptr(), 0);
        (x.change_property)(d, xwin, a, ty, 32, 0, vals.as_ptr() as *const u8, vals.len() as c_int);
    };
    // Ask the window manager to keep that position (it places new windows
    // itself otherwise). WM_NORMAL_HINTS: flags USPosition | USSize.
    if target.is_some() {
        const XA_WM_NORMAL_HINTS: Atom = 40;
        const XA_WM_SIZE_HINTS: Atom = 41;
        let mut hints = [0 as c_long; 18];
        hints[0] = 1 | 2;
        hints[1] = px as c_long;
        hints[2] = py as c_long;
        hints[3] = width as c_long;
        hints[4] = height as c_long;
        (x.change_property)(d, xwin, XA_WM_NORMAL_HINTS, XA_WM_SIZE_HINTS, 32, 0, hints.as_ptr() as *const u8, 18);
    }
    match mode.as_str() {
        // Both are full-screen windows, so they cover the top bar. Full
        // screen lets the compositor hand the screen straight to the game
        // (bypass = 1); borderless keeps it compositing (2), which keeps
        // Alt+Tab, notifications and screen recording smooth.
        "fullscreen" | "borderless" => {
            const XA_ATOM: Atom = 4;
            const XA_CARDINAL: Atom = 6;
            let fs = (x.intern_atom)(d, c"_NET_WM_STATE_FULLSCREEN".as_ptr(), 0);
            long_prop(c"_NET_WM_STATE", XA_ATOM, &[fs as c_long]);
            long_prop(c"_NET_WM_BYPASS_COMPOSITOR", XA_CARDINAL, &[if mode == "fullscreen" { 1 } else { 2 }]);
            // Motif hints: flags = decorations, decorations = none.
            let motif = (x.intern_atom)(d, c"_MOTIF_WM_HINTS".as_ptr(), 0);
            long_prop(c"_MOTIF_WM_HINTS", motif, &[2, 0, 0, 0, 0]);
            // Mutter can ignore the state set before mapping, so ask again
            // once the window is on screen (see MAP_NOTIFY in pump).
            WANT_FULLSCREEN.store(true, Ordering::SeqCst);
        }
        _ => {}
    }
    let t = CString::new(title).unwrap_or_default();
    (x.store_name)(d, xwin, t.as_ptr());
    // WM_NAME is Latin-1; window managers show _NET_WM_NAME (UTF-8) instead.
    let net_name = (x.intern_atom)(d, c"_NET_WM_NAME".as_ptr(), 0);
    let utf8 = (x.intern_atom)(d, c"UTF8_STRING".as_ptr(), 0);
    (x.change_property)(d, xwin, net_name, utf8, 8, 0, title.as_ptr(), title.len() as c_int);
    (x.select_input)(d, xwin, STRUCTURE_NOTIFY_MASK | EXPOSURE_MASK | INPUT_MASK | FOCUS_CHANGE_MASK);
    let mut del = (x.intern_atom)(d, c"WM_DELETE_WINDOW".as_ptr(), 0);
    (x.set_wm_protocols)(d, xwin, &mut del, 1);
    WM_DELETE.store(del as usize, Ordering::SeqCst);
    (x.map_window)(d, xwin);
    (x.flush)(d);
    let w = Box::leak(Box::new(NativeWindow { magic: MAGIC, xwin, width: AtomicI32::new(width), height: AtomicI32::new(height), refs: AtomicI32::new(1) }));
    WINDOW.store(w as *const _ as usize, Ordering::SeqCst);
    Ok(w)
}

/// What happened to the window since the last [`pump`].
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Events {
    /// New size, if it changed.
    pub resized: Option<(i32, i32)>,
    /// The user closed it.
    pub closed: bool,
    /// Input, already in Android's terms, oldest first.
    pub input: Vec<Input>,
}

/// One Android input event.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// A mouse `MotionEvent` (`SOURCE_MOUSE`, tool type mouse).
    Pointer {
        /// `MotionEvent.ACTION_*`.
        action: i32,
        x: f32,
        y: f32,
        /// `MotionEvent.BUTTON_*` held after this event.
        buttons: i32,
        /// The button this press/release is about (0 otherwise).
        action_button: i32,
        /// `AXIS_VSCROLL` / `AXIS_HSCROLL` for `ACTION_SCROLL`.
        vscroll: f32,
        hscroll: f32,
        meta: i32,
        /// Milliseconds on `CLOCK_MONOTONIC` (Android's uptime clock).
        time_ms: i64,
    },
    /// Mouse motion while the engine has the mouse locked (Android's
    /// pointer capture: `AXIS_RELATIVE_X` / `_Y`), in pixels.
    Relative { dx: f32, dy: f32 },
    /// Text from the clipboard, asked for with [`request_paste`].
    Paste(String),
    /// A `KeyEvent`.
    Key { down: bool, keycode: i32, scancode: i32, meta: i32, unicode: i32, time_ms: i64 },
}

// MotionEvent constants.
pub const ACTION_DOWN: i32 = 0;
pub const ACTION_UP: i32 = 1;
pub const ACTION_MOVE: i32 = 2;
pub const ACTION_HOVER_MOVE: i32 = 7;
pub const ACTION_SCROLL: i32 = 8;
pub const ACTION_BUTTON_PRESS: i32 = 11;
pub const ACTION_BUTTON_RELEASE: i32 = 12;

fn now_ms() -> i64 {
    let mut t: libc::timespec = unsafe { std::mem::zeroed() };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
    t.tv_sec * 1000 + t.tv_nsec / 1_000_000
}

/// X modifier state to Android `KeyEvent.META_*`.
fn meta_state(x: u32) -> i32 {
    let mut m = 0;
    if x & 1 != 0 { m |= 0x1 | 0x40 } // Shift: SHIFT_ON | SHIFT_LEFT_ON
    if x & 2 != 0 { m |= 0x100000 } // Lock: CAPS_LOCK_ON
    if x & 4 != 0 { m |= 0x1000 | 0x2000 } // Control: CTRL_ON | CTRL_LEFT_ON
    if x & 8 != 0 { m |= 0x2 | 0x10 } // Mod1 (Alt): ALT_ON | ALT_LEFT_ON
    if x & 0x40 != 0 { m |= 0x10000 | 0x20000 } // Mod4 (Super): META_ON | META_LEFT_ON
    m
}

/// X button number to `MotionEvent.BUTTON_*` (wheel buttons 4–7 are scroll).
fn android_button(b: u32) -> i32 {
    match b {
        1 => 1, // PRIMARY
        2 => 4, // TERTIARY (middle)
        3 => 2, // SECONDARY
        8 => 8, // BACK
        9 => 16, // FORWARD
        _ => 0,
    }
}

/// Linux evdev key code (X keycode − 8) to Android's `KEYCODE_*`, as in
/// Android's Generic.kl.
pub fn android_keycode(evdev: u32) -> i32 {
    const LETTERS: [(u32, i32); 26] = [
        (30, 29), (48, 30), (46, 31), (32, 32), (18, 33), (33, 34), (34, 35), (35, 36), (23, 37), (36, 38), (37, 39), (38, 40), (50, 41),
        (49, 42), (24, 43), (25, 44), (16, 45), (19, 46), (31, 47), (20, 48), (22, 49), (47, 50), (17, 51), (45, 52), (21, 53), (44, 54),
    ];
    if let Some((_, k)) = LETTERS.iter().find(|(e, _)| *e == evdev) {
        return *k;
    }
    match evdev {
        2..=10 => 8 + (evdev as i32 - 2), // 1–9
        11 => 7,                          // 0
        59..=68 => 131 + (evdev as i32 - 59), // F1–F10
        1 => 111, 12 => 69, 13 => 70, 14 => 67, 15 => 61, 26 => 71, 27 => 72, 28 => 66, 29 => 113,
        39 => 74, 40 => 75, 41 => 68, 42 => 59, 43 => 73, 51 => 55, 52 => 56, 53 => 76, 54 => 60,
        55 => 155, 56 => 57, 57 => 62, 58 => 115, 69 => 143, 70 => 116,
        71 => 151, 72 => 152, 73 => 153, 74 => 156, 75 => 148, 76 => 149, 77 => 150, 78 => 157,
        79 => 145, 80 => 146, 81 => 147, 82 => 144, 83 => 158, 87 => 141, 88 => 142,
        96 => 160, 97 => 114, 98 => 154, 99 => 120, 100 => 58, 102 => 122, 103 => 19, 104 => 92,
        105 => 21, 106 => 22, 107 => 123, 108 => 20, 109 => 93, 110 => 124, 111 => 112, 119 => 121,
        125 => 117, 126 => 118, 127 => 82,
        _ => 0, // KEYCODE_UNKNOWN
    }
}

/// Buttons held, as `MotionEvent.BUTTON_*` bits.
static BUTTONS: AtomicI32 = AtomicI32::new(0);

// ── Mouse lock (Android's pointer capture) ──────────────────────────────────
//
// When a game locks the mouse (first person, shift lock) the app captures the
// pointer and passes relative motion. Here the cursor is hidden, confined to
// the window while it has focus, and put back in the middle whenever it
// strays; motion is measured from the last position, and the event our own
// warp causes is skipped. (XWayland turns hide + warp into a real pointer
// lock with relative motion.)

static LOCKED: AtomicBool = AtomicBool::new(false);
static FOCUSED: AtomicBool = AtomicBool::new(false);
/// Pointer capture is in effect (locked, focused, grabbed).
static CAPTURED: AtomicBool = AtomicBool::new(false);
/// The last pointer position seen while captured.
static LAST: Mutex<(i32, i32)> = Mutex::new((0, 0));
/// Right button held to turn the camera: the cursor is hidden and kept at
/// this point, and movement goes to the engine as deltas (desktop Roblox's
/// `LockCurrentPosition`, which the Android build leaves to the platform).
static PINNED: Mutex<Option<(i32, i32)>> = Mutex::new(None);

fn pinned() -> Option<(i32, i32)> {
    *PINNED.lock().unwrap()
}

/// Right button down: pin the cursor where it is.
fn start_pin(px: i32, py: i32) {
    if LOCKED.load(Ordering::SeqCst) {
        return; // already captured at the middle
    }
    *PINNED.lock().unwrap() = Some((px, py));
    *LAST.lock().unwrap() = (px, py);
    update_capture();
}

/// Right button up: let the cursor go, where it was pinned.
fn end_pin() {
    let Some(at) = PINNED.lock().unwrap().take() else { return };
    update_capture();
    if let (Some(x), Some(w)) = (x11(), window()) {
        if !CAPTURED.load(Ordering::SeqCst) {
            (x.warp_pointer)(display(), 0, w.xwin, 0, 0, 0, 0, at.0, at.1);
            (x.flush)(display());
        }
    }
}
/// A warp to the middle is on its way.
static WARPING: AtomicBool = AtomicBool::new(false);

/// libXfixes, to hide the cursor.
struct Xfixes {
    hide: extern "C" fn(*mut Display, XWindow),
    show: extern "C" fn(*mut Display, XWindow),
}

fn xfixes() -> Option<&'static Xfixes> {
    static X: OnceLock<Option<Xfixes>> = OnceLock::new();
    X.get_or_init(|| {
        let l = open("libXfixes.so.3");
        if l.is_null() {
            return None;
        }
        Some(Xfixes { hide: sym(l, "XFixesHideCursor")?, show: sym(l, "XFixesShowCursor")? })
    })
    .as_ref()
}

/// Lock or free the mouse (the engine's `MouseBehavior.LockCenter`).
pub fn set_mouse_lock(on: bool) {
    if LOCKED.swap(on, Ordering::SeqCst) != on {
        update_capture();
    }
}

/// The window has keyboard focus.
pub fn focused() -> bool {
    FOCUSED.load(Ordering::SeqCst)
}

pub fn mouse_locked() -> bool {
    LOCKED.load(Ordering::SeqCst)
}

fn update_capture() {
    let (Some(x), Some(w)) = (x11(), window()) else { return };
    let d = display();
    let focused = FOCUSED.load(Ordering::SeqCst);
    let want = focused && (LOCKED.load(Ordering::SeqCst) || pinned().is_some());
    if CAPTURED.swap(want, Ordering::SeqCst) == want {
        return;
    }
    if want {
        // Button press/release and motion; async; confined to the window.
        const MASK: c_uint = 4 | 8 | 64;
        let status = (x.grab_pointer)(d, w.xwin, 1, MASK, 1, 1, w.xwin, 0, 0);
        if status != 0 {
            // AlreadyGrabbed / NotViewable / Frozen: try again from pump().
            CAPTURED.store(false, Ordering::SeqCst);
            GRAB_FAILURES.fetch_add(1, Ordering::SeqCst);
            return;
        }
        // Both: XFixes hides it everywhere it's honoured, and a blank cursor
        // hides it where it isn't. XWayland turns a grab with a hidden
        // cursor plus warps into a real pointer lock.
        (x.define_cursor)(d, w.xwin, blank_cursor(x, w));
        if let Some(f) = xfixes() {
            (f.hide)(d, w.xwin);
        }
        warp_to_anchor(x, w);
    } else {
        (x.ungrab_pointer)(d, 0);
        if !GAME_CURSOR.load(Ordering::SeqCst) {
            (x.undefine_cursor)(d, w.xwin);
        }
        if let Some(f) = xfixes() {
            (f.show)(d, w.xwin);
        }
        WARPING.store(false, Ordering::SeqCst);
    }
    (x.flush)(d);
}

/// In a game the engine draws Roblox's own cursor: the system one is hidden
/// over the window so there's only one.
static GAME_CURSOR: AtomicBool = AtomicBool::new(false);

pub fn use_game_cursor(on: bool) {
    if GAME_CURSOR.swap(on, Ordering::SeqCst) == on {
        return;
    }
    let (Some(x), Some(w)) = (x11(), window()) else { return };
    let d = display();
    if on {
        (x.define_cursor)(d, w.xwin, blank_cursor(x, w));
    } else if !CAPTURED.load(Ordering::SeqCst) {
        (x.undefine_cursor)(d, w.xwin);
    }
    (x.flush)(d);
}

/// Times the pointer grab was refused (for the run's report).
pub static GRAB_FAILURES: AtomicUsize = AtomicUsize::new(0);

/// A fully transparent 1x1 cursor.
fn blank_cursor(x: &X11, w: &NativeWindow) -> c_ulong {
    static C: OnceLock<c_ulong> = OnceLock::new();
    *C.get_or_init(|| {
        let d = display();
        let bits = [0 as c_char; 8];
        let pix = (x.create_bitmap_from_data)(d, w.xwin, bits.as_ptr(), 1, 1);
        let black = XColor { pixel: 0, red: 0, green: 0, blue: 0, flags: 0, pad: 0 };
        (x.create_pixmap_cursor)(d, pix, pix, &black, &black, 0, 0)
    })
}

/// Asked for full screen at start; sent again when the window maps.
static WANT_FULLSCREEN: AtomicBool = AtomicBool::new(false);

/// Full screen on or off (F11), through the window manager.
fn toggle_fullscreen(x: &X11, w: &NativeWindow) {
    set_fullscreen(x, w, 2);
}

/// `_NET_WM_STATE` request: 0 remove, 1 add, 2 toggle full screen.
fn set_fullscreen(x: &X11, w: &NativeWindow, action: c_long) {
    let d = display();
    let mut e = XEvent { raw: [0; 24] };
    e.raw[0] = 33; // ClientMessage
    e.raw[2] = 1; // send_event
    e.raw[4] = w.xwin as c_long;
    e.raw[5] = (x.intern_atom)(d, c"_NET_WM_STATE".as_ptr(), 0) as c_long;
    e.raw[6] = 32; // format
    e.raw[7] = action;
    e.raw[8] = (x.intern_atom)(d, c"_NET_WM_STATE_FULLSCREEN".as_ptr(), 0) as c_long;
    e.raw[10] = 1; // from a normal application
    const SUBSTRUCTURE_NOTIFY: c_long = 1 << 19;
    const SUBSTRUCTURE_REDIRECT: c_long = 1 << 20;
    (x.send_event)(d, (x.default_root_window)(d), 0, SUBSTRUCTURE_NOTIFY | SUBSTRUCTURE_REDIRECT, &mut e);
    (x.flush)(d);
}

fn middle(w: &NativeWindow) -> (i32, i32) {
    let (wd, ht) = w.size();
    (wd / 2, ht / 2)
}

/// Where a captured pointer is held: the middle when the game locks the
/// mouse, else where the right button went down.
fn anchor(w: &NativeWindow) -> (i32, i32) {
    match pinned() {
        Some(p) if !LOCKED.load(Ordering::SeqCst) => p,
        _ => middle(w),
    }
}

fn warp_to_anchor(x: &X11, w: &NativeWindow) {
    let (cx, cy) = anchor(w);
    (x.warp_pointer)(display(), 0, w.xwin, 0, 0, 0, 0, cx, cy);
    WARPING.store(true, Ordering::SeqCst);
}

/// Relative motion for a pointer position while captured; warps back to
/// the middle once the pointer is a quarter of the window away.
fn captured_motion(x: &X11, w: &NativeWindow, px: i32, py: i32) -> Option<(f32, f32)> {
    let mid = anchor(w);
    let mut last = LAST.lock().unwrap();
    if WARPING.load(Ordering::SeqCst) && (px, py) == mid {
        WARPING.store(false, Ordering::SeqCst);
        *last = mid;
        return None;
    }
    let (dx, dy) = (px - last.0, py - last.1);
    *last = (px, py);
    // Back to the anchor before the confined pointer can reach an edge.
    let (wd, ht) = w.size();
    let (rx, ry) = if pinned().is_some() && !LOCKED.load(Ordering::SeqCst) { (32, 32) } else { (wd / 4, ht / 4) };
    if (px - mid.0).abs() > rx || (py - mid.1).abs() > ry {
        warp_to_anchor(x, w);
        (x.flush)(display());
    }
    (dx != 0 || dy != 0).then_some((dx as f32, dy as f32))
}

// ── Clipboard ───────────────────────────────────────────────────────────────

fn atom(name: &CStr) -> Atom {
    x11().map(|x| (x.intern_atom)(display(), name.as_ptr(), 0)).unwrap_or(0)
}

/// Ask for the clipboard's text; it arrives as [`Input::Paste`] from a
/// later [`pump`]. (XWayland bridges the Wayland clipboard.)
pub fn request_paste() {
    let (Some(x), Some(w)) = (x11(), window()) else { return };
    (x.convert_selection)(display(), atom(c"CLIPBOARD"), atom(c"UTF8_STRING"), atom(c"RUVAI_PASTE"), w.xwin, 0);
    (x.flush)(display());
}

/// The text a `SelectionNotify` delivered to our property (UTF-8, or
/// Latin-1 for plain `STRING`).
fn read_paste(x: &X11, w: &NativeWindow, property: Atom) -> Option<String> {
    if property == 0 {
        return None; // no owner, or no text
    }
    let (mut ty, mut format, mut items, mut after, mut data) = (0, 0, 0, 0, std::ptr::null_mut());
    // Up to 1 MiB (the length is in 32-bit units); delete it once read.
    (x.get_window_property)(display(), w.xwin, property, 0, 1 << 18, 1, 0, &mut ty, &mut format, &mut items, &mut after, &mut data);
    if data.is_null() {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(data, items as usize * (format.max(8) as usize / 8)) }.to_vec();
    (x.free)(data as *mut c_void);
    if format != 8 {
        return None; // INCR transfers (huge pastes) aren't supported
    }
    Some(if ty == atom(c"UTF8_STRING") { String::from_utf8_lossy(&bytes).into_owned() } else { bytes.iter().map(|&b| b as char).collect() })
}

/// A child window (the text overlay) needs redrawing.
static EXPOSED: AtomicBool = AtomicBool::new(false);

pub fn take_exposed() -> bool {
    EXPOSED.swap(false, Ordering::SeqCst)
}

/// The X connection's socket, to wake a loop when events arrive.
pub fn connection_fd() -> Option<i32> {
    let x = x11()?;
    let d = display();
    (!d.is_null()).then(|| (x.connection_number)(d))
}

/// Handle pending window events (call from the main thread's loop).
pub fn pump() -> Events {
    let mut ev = Events::default();
    let (Some(xl), Some(w)) = (x11(), window()) else { return ev };
    let x = xl;
    let d = display();
    // A refused grab (the window wasn't ready yet): try again.
    if LOCKED.load(Ordering::SeqCst) && FOCUSED.load(Ordering::SeqCst) && !CAPTURED.load(Ordering::SeqCst) {
        update_capture();
    }
    while (x.pending)(d) > 0 {
        let mut e = XEvent { raw: [0; 24] };
        (x.next_event)(d, &mut e);
        match e.kind() {
            CONFIGURE_NOTIFY => {
                // XConfigureEvent: x,y in raw[6], width,height in raw[7].
                let (wd, ht) = e.ints(7);
                if (wd, ht) != w.size() && wd > 0 && ht > 0 {
                    w.width.store(wd, Ordering::SeqCst);
                    w.height.store(ht, Ordering::SeqCst);
                    ev.resized = Some((wd, ht));
                }
            }
            MAP_NOTIFY if e.raw[4] as XWindow == w.xwin => {
                if WANT_FULLSCREEN.swap(false, Ordering::SeqCst) {
                    set_fullscreen(x, w, 1);
                }
            }
            // XExposeEvent: window in raw[4]. Another window is the overlay.
            EXPOSE if e.raw[4] as XWindow != w.xwin => EXPOSED.store(true, Ordering::SeqCst),
            // XSelectionEvent: property in raw[7].
            SELECTION_NOTIFY => {
                if let Some(t) = read_paste(x, w, e.raw[7] as Atom) {
                    ev.input.push(Input::Paste(t));
                }
            }
            FOCUS_IN | FOCUS_OUT => {
                FOCUSED.store(e.kind() == FOCUS_IN, Ordering::SeqCst);
                if e.kind() == FOCUS_OUT {
                    PINNED.lock().unwrap().take();
                }
                update_capture();
            }
            // XClientMessageEvent: data.l[0] in raw[7].
            CLIENT_MESSAGE if e.raw[7] as usize == WM_DELETE.load(Ordering::SeqCst) => ev.closed = true,
            // XButtonEvent / XMotionEvent / XKeyEvent: x,y in raw[8];
            // state (low) and button / keycode (high) in raw[10].
            BUTTON_PRESS | BUTTON_RELEASE | MOTION_NOTIFY => {
                let (px, py) = e.ints(8);
                let (state, detail) = e.ints(10);
                let (x, y) = (px as f32, py as f32);
                let meta = meta_state(state as u32);
                let t = now_ms();
                let pointer = |action, buttons, action_button, v: f32, h: f32| Input::Pointer { action, x, y, buttons, action_button, vscroll: v, hscroll: h, meta, time_ms: t };
                let held = BUTTONS.load(Ordering::SeqCst);
                if e.kind() == MOTION_NOTIFY && CAPTURED.load(Ordering::SeqCst) {
                    if let Some((dx, dy)) = captured_motion(xl, w, px, py) {
                        if !crate::fxmenu::moved_by(dx, dy, w.size()) {
                            ev.input.push(Input::Relative { dx, dy });
                        }
                    }
                    continue;
                }
                // The shader menu, when it's open, has the mouse.
                let taken = match e.kind() {
                    MOTION_NOTIFY => crate::fxmenu::moved(x, y, w.size()),
                    kind => crate::fxmenu::button(detail as u32, kind == BUTTON_PRESS),
                };
                if taken {
                    continue;
                }
                match (e.kind(), detail as u32) {
                    (MOTION_NOTIFY, _) => ev.input.push(pointer(if held != 0 { ACTION_MOVE } else { ACTION_HOVER_MOVE }, held, 0, 0.0, 0.0)),
                    // Wheel: X sends press/release pairs for 4–7; use the press.
                    (BUTTON_PRESS, 4) => ev.input.push(pointer(ACTION_SCROLL, held, 0, 1.0, 0.0)),
                    (BUTTON_PRESS, 5) => ev.input.push(pointer(ACTION_SCROLL, held, 0, -1.0, 0.0)),
                    (BUTTON_PRESS, 6) => ev.input.push(pointer(ACTION_SCROLL, held, 0, 0.0, -1.0)),
                    (BUTTON_PRESS, 7) => ev.input.push(pointer(ACTION_SCROLL, held, 0, 0.0, 1.0)),
                    (BUTTON_RELEASE, 4..=7) => {}
                    // Android: the first button down is ACTION_DOWN then
                    // BUTTON_PRESS; the last one up is BUTTON_RELEASE then UP.
                    (BUTTON_PRESS, b) => {
                        if b == 3 {
                            start_pin(px, py);
                        }
                        let bit = android_button(b);
                        let now = held | bit;
                        BUTTONS.store(now, Ordering::SeqCst);
                        if held == 0 {
                            ev.input.push(pointer(ACTION_DOWN, now, 0, 0.0, 0.0));
                        }
                        ev.input.push(pointer(ACTION_BUTTON_PRESS, now, bit, 0.0, 0.0));
                    }
                    (BUTTON_RELEASE, b) => {
                        if b == 3 {
                            end_pin();
                        }
                        let bit = android_button(b);
                        let now = held & !bit;
                        BUTTONS.store(now, Ordering::SeqCst);
                        ev.input.push(pointer(ACTION_BUTTON_RELEASE, now, bit, 0.0, 0.0));
                        if now == 0 && held != 0 {
                            ev.input.push(pointer(ACTION_UP, 0, 0, 0.0, 0.0));
                        }
                    }
                    _ => {}
                }
            }
            KEY_PRESS | KEY_RELEASE => {
                let (state, keycode) = e.ints(10);
                let evdev = (keycode as u32).saturating_sub(8);
                let mut buf = [0 as c_char; 8];
                let mut keysym: c_ulong = 0;
                let n = (x.lookup_string)(&mut e, buf.as_mut_ptr(), buf.len() as c_int, &mut keysym, std::ptr::null_mut());
                let text = if n > 0 { String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, n as usize) }).into_owned() } else { String::new() };
                // Printable characters only (no control codes).
                let unicode = text.chars().next().filter(|c| !c.is_control()).map(|c| c as i32).unwrap_or(0);
                if crate::fxmenu::key(evdev, e.kind() == KEY_PRESS, state as u32, char::from_u32(unicode as u32).filter(|c| *c != '\0')) {
                    continue;
                }
                // F11: full screen (ours, not the app's).
                const KEY_F11: u32 = 87;
                if evdev == KEY_F11 {
                    if e.kind() == KEY_PRESS {
                        if let Some(w) = window() {
                            toggle_fullscreen(xl, w);
                        }
                    }
                    continue;
                }
                ev.input.push(Input::Key { down: e.kind() == KEY_PRESS, keycode: android_keycode(evdev), scancode: evdev as i32, meta: meta_state(state as u32), unicode, time_ms: now_ms() });
            }
            _ => {}
        }
    }
    ev
}

// ── libandroid: ANativeWindow ───────────────────────────────────────────────

/// There's one Surface, so every Surface is our window.
extern "C" fn native_window_from_surface(_env: *mut c_void, surface: *mut c_void) -> *mut NativeWindow {
    match (surface.is_null(), window()) {
        (false, Some(w)) => {
            w.refs.fetch_add(1, Ordering::SeqCst);
            w as *const _ as *mut NativeWindow
        }
        _ => std::ptr::null_mut(),
    }
}

extern "C" fn native_window_acquire(w: *mut NativeWindow) {
    if let Some(w) = ours(w) {
        w.refs.fetch_add(1, Ordering::SeqCst);
    }
}

extern "C" fn native_window_release(w: *mut NativeWindow) {
    // The window lives as long as the process.
    if let Some(w) = ours(w) {
        w.refs.fetch_sub(1, Ordering::SeqCst);
    }
}

extern "C" fn native_window_get_width(w: *mut NativeWindow) -> i32 {
    ours(w).map(|w| w.size().0).unwrap_or(-22) // -EINVAL
}

extern "C" fn native_window_get_height(w: *mut NativeWindow) -> i32 {
    ours(w).map(|w| w.size().1).unwrap_or(-22)
}

// ── EGL: Android types to X11 ───────────────────────────────────────────────

const EGL_PLATFORM_X11_KHR: u32 = 0x31D5;
const EGL_NONE: i32 = 0x3038;
/// Android-only config attributes the host's EGL rejects.
const ANDROID_ONLY: [i32; 2] = [0x3142 /* RECORDABLE_ANDROID */, 0x3147 /* FRAMEBUFFER_TARGET_ANDROID */];

struct Egl {
    get_display: extern "C" fn(*mut c_void) -> *mut c_void,
    get_platform_display: Option<extern "C" fn(u32, *mut c_void, *const isize) -> *mut c_void>,
    create_window_surface: extern "C" fn(*mut c_void, *mut c_void, usize, *const i32) -> *mut c_void,
    choose_config: extern "C" fn(*mut c_void, *const i32, *mut *mut c_void, i32, *mut i32) -> u32,
    get_proc_address: extern "C" fn(*const c_char) -> *mut c_void,
}

fn egl() -> Option<&'static Egl> {
    static E: OnceLock<Option<Egl>> = OnceLock::new();
    E.get_or_init(|| {
        let l = open("libEGL.so.1");
        if l.is_null() {
            return None;
        }
        Some(Egl {
            get_display: sym(l, "eglGetDisplay")?,
            get_platform_display: sym(l, "eglGetPlatformDisplay"),
            create_window_surface: sym(l, "eglCreateWindowSurface")?,
            choose_config: sym(l, "eglChooseConfig")?,
            get_proc_address: sym(l, "eglGetProcAddress")?,
        })
    })
    .as_ref()
}

/// `EGL_DEFAULT_DISPLAY` means Android's display; here, the X display.
extern "C" fn egl_get_display(native: *mut c_void) -> *mut c_void {
    let Some(e) = egl() else { return std::ptr::null_mut() };
    let d = display();
    if !native.is_null() || d.is_null() {
        return (e.get_display)(native);
    }
    match e.get_platform_display {
        Some(gpd) => gpd(EGL_PLATFORM_X11_KHR, d, std::ptr::null()),
        None => (e.get_display)(d),
    }
}

/// An `ANativeWindow*` becomes the X window id.
extern "C" fn egl_create_window_surface(dpy: *mut c_void, cfg: *mut c_void, win: *mut c_void, attrs: *const i32) -> *mut c_void {
    let Some(e) = egl() else { return std::ptr::null_mut() };
    let native = ours(win as *mut NativeWindow).map(|w| w.xwin as usize).unwrap_or(win as usize);
    (e.create_window_surface)(dpy, cfg, native, attrs)
}

/// Drop attribute pairs only Android's EGL knows.
extern "C" fn egl_choose_config(dpy: *mut c_void, attrs: *const i32, cfgs: *mut *mut c_void, size: i32, n: *mut i32) -> u32 {
    let Some(e) = egl() else { return 0 };
    let mut list = Vec::new();
    if !attrs.is_null() {
        let mut i = 0;
        loop {
            let k = unsafe { *attrs.add(i) };
            if k == EGL_NONE {
                break;
            }
            let v = unsafe { *attrs.add(i + 1) };
            if !ANDROID_ONLY.contains(&k) {
                list.extend([k, v]);
            }
            i += 2;
        }
    }
    list.push(EGL_NONE);
    (e.choose_config)(dpy, list.as_ptr(), cfgs, size, n)
}

/// Our versions for the names above; the host's for everything else.
extern "C" fn egl_get_proc_address(name: *const c_char) -> *mut c_void {
    if !name.is_null() {
        let n = unsafe { CStr::from_ptr(name) }.to_string_lossy();
        if let Some(a) = symbols().get(n.as_ref()) {
            return *a as *mut c_void;
        }
    }
    egl().map(|e| (e.get_proc_address)(name)).unwrap_or(std::ptr::null_mut())
}

/// Names this module provides, for the loader's symbol table.
pub fn symbols() -> &'static HashMap<&'static str, u64> {
    static S: OnceLock<HashMap<&'static str, u64>> = OnceLock::new();
    S.get_or_init(|| {
        let f = |p: *const ()| p as u64;
        HashMap::from([
            ("ANativeWindow_fromSurface", f(native_window_from_surface as *const ())),
            ("ANativeWindow_acquire", f(native_window_acquire as *const ())),
            ("ANativeWindow_release", f(native_window_release as *const ())),
            ("ANativeWindow_getWidth", f(native_window_get_width as *const ())),
            ("ANativeWindow_getHeight", f(native_window_get_height as *const ())),
            ("eglGetDisplay", f(egl_get_display as *const ())),
            ("eglCreateWindowSurface", f(egl_create_window_surface as *const ())),
            ("eglChooseConfig", f(egl_choose_config as *const ())),
            ("eglGetProcAddress", f(egl_get_proc_address as *const ())),
        ])
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_fields_unpack() {
        let mut e = XEvent { raw: [0; 24] };
        e.raw[0] = CONFIGURE_NOTIFY as c_long;
        e.raw[7] = ((720u64 << 32) | 1280) as c_long;
        assert_eq!(e.kind(), CONFIGURE_NOTIFY);
        assert_eq!(e.ints(7), (1280, 720));
    }

    #[test]
    fn keys_map_like_generic_kl() {
        assert_eq!(android_keycode(30), 29); // A
        assert_eq!(android_keycode(17), 51); // W
        assert_eq!(android_keycode(57), 62); // space
        assert_eq!(android_keycode(28), 66); // enter
        assert_eq!(android_keycode(1), 111); // escape
        assert_eq!(android_keycode(11), 7); // 0
        assert_eq!(android_keycode(103), 19); // up
        assert_eq!(android_keycode(88), 142); // F12
    }

    #[test]
    fn modifiers_and_buttons() {
        assert_eq!(meta_state(1 | 4), 0x1 | 0x40 | 0x1000 | 0x2000);
        assert_eq!(android_button(1), 1);
        assert_eq!(android_button(3), 2);
        assert_eq!(android_button(2), 4);
    }

    #[test]
    fn unknown_windows_are_refused() {
        let fake = 0x1000 as *mut NativeWindow;
        assert_eq!(native_window_get_width(fake), -22);
        assert!(ours(fake).is_none());
    }

    #[test]
    fn egl_names_are_ours() {
        for n in ["eglGetDisplay", "eglCreateWindowSurface", "eglChooseConfig", "ANativeWindow_fromSurface"] {
            assert!(symbols().contains_key(n), "{n}");
        }
    }
}

// ── Display refresh rates ───────────────────────────────────────────────────

/// libXrandr's `XRRScreenResources`.
#[repr(C)]
struct XrrResources {
    timestamp: c_ulong,
    config_timestamp: c_ulong,
    ncrtc: c_int,
    crtcs: *const c_ulong,
    noutput: c_int,
    outputs: *const c_ulong,
    nmode: c_int,
    modes: *const XrrModeInfo,
}

/// `XRRModeInfo`.
#[repr(C)]
struct XrrModeInfo {
    id: c_ulong,
    width: c_uint,
    height: c_uint,
    dot_clock: c_ulong,
    h_sync_start: c_uint,
    h_sync_end: c_uint,
    h_total: c_uint,
    h_skew: c_uint,
    v_sync_start: c_uint,
    v_sync_end: c_uint,
    v_total: c_uint,
    name: *const c_char,
    name_length: c_uint,
    mode_flags: c_ulong,
}

/// `XRRCrtcInfo` (the fields we read come first).
#[repr(C)]
struct XrrCrtcInfo {
    timestamp: c_ulong,
    x: c_int,
    y: c_int,
    width: c_uint,
    height: c_uint,
    mode: c_ulong,
}

/// `XRROutputInfo` (the fields we read come first).
#[repr(C)]
struct XrrOutputInfo {
    timestamp: c_ulong,
    crtc: c_ulong,
    name: *const c_char,
    name_len: c_int,
}

type GetOutputProperty = extern "C" fn(
    *mut Display, c_ulong, Atom, c_long, c_long, c_int, c_int, Atom, *mut Atom, *mut c_int, *mut c_ulong, *mut c_ulong, *mut *mut u8,
) -> c_int;

struct Xrandr {
    output_property: GetOutputProperty,
    output_info: extern "C" fn(*mut Display, *mut XrrResources, c_ulong) -> *mut XrrOutputInfo,
    free_output: extern "C" fn(*mut XrrOutputInfo),
    primary: extern "C" fn(*mut Display, XWindow) -> c_ulong,
    resources: extern "C" fn(*mut Display, XWindow) -> *mut XrrResources,
    free_resources: extern "C" fn(*mut XrrResources),
    crtc_info: extern "C" fn(*mut Display, *mut XrrResources, c_ulong) -> *mut XrrCrtcInfo,
    free_crtc: extern "C" fn(*mut XrrCrtcInfo),
    translate: extern "C" fn(*mut Display, XWindow, XWindow, c_int, c_int, *mut c_int, *mut c_int, *mut XWindow) -> c_int,
}

fn xrandr() -> Option<&'static Xrandr> {
    static X: OnceLock<Option<Xrandr>> = OnceLock::new();
    X.get_or_init(|| {
        let l = open("libXrandr.so.2");
        let x11 = open("libX11.so.6");
        if l.is_null() || x11.is_null() {
            return None;
        }
        Some(Xrandr {
            output_property: sym(l, "XRRGetOutputProperty")?,
            output_info: sym(l, "XRRGetOutputInfo")?,
            free_output: sym(l, "XRRFreeOutputInfo")?,
            primary: sym(l, "XRRGetOutputPrimary")?,
            resources: sym(l, "XRRGetScreenResourcesCurrent")?,
            free_resources: sym(l, "XRRFreeScreenResources")?,
            crtc_info: sym(l, "XRRGetCrtcInfo")?,
            free_crtc: sym(l, "XRRFreeCrtcInfo")?,
            translate: sym(x11, "XTranslateCoordinates")?,
        })
    })
    .as_ref()
}

fn mode_rate(m: &XrrModeInfo) -> f32 {
    const INTERLACE: c_ulong = 0x10;
    const DOUBLE_SCAN: c_ulong = 0x20;
    let mut v = m.v_total as f64;
    if m.mode_flags & DOUBLE_SCAN != 0 {
        v *= 2.0;
    }
    if m.mode_flags & INTERLACE != 0 {
        v /= 2.0;
    }
    if m.h_total == 0 || v == 0.0 {
        return 0.0;
    }
    (m.dot_clock as f64 / (m.h_total as f64 * v)) as f32
}

/// A lit display: its output name (e.g. "DP-5"), place on the desktop and
/// size, refresh rate, and whether it's the primary one (GNOME's top bar).
#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    pub name: String,
    /// The model, from the monitor's EDID ("DELL S2422HG"), if it says.
    pub model: Option<String>,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub hz: f32,
    pub primary: bool,
}

/// Every lit display, primary first.
pub fn monitors() -> Vec<Monitor> {
    let (Some(x), Some(r)) = (x11(), xrandr()) else { return vec![] };
    let d = display();
    if d.is_null() {
        return vec![];
    }
    let root = (x.default_root_window)(d);
    let res = (r.resources)(d, root);
    if res.is_null() {
        return vec![];
    }
    let primary = (r.primary)(d, root);
    let mut out = vec![];
    unsafe {
        let rs = &*res;
        let modes = std::slice::from_raw_parts(rs.modes, rs.nmode.max(0) as usize);
        for &o in std::slice::from_raw_parts(rs.outputs, rs.noutput.max(0) as usize) {
            let info = (r.output_info)(d, res, o);
            if info.is_null() {
                continue;
            }
            let oi = &*info;
            if oi.crtc != 0 {
                let c = (r.crtc_info)(d, res, oi.crtc);
                if !c.is_null() {
                    let ci = &*c;
                    if ci.mode != 0 {
                        let name = String::from_utf8_lossy(std::slice::from_raw_parts(oi.name as *const u8, oi.name_len.max(0) as usize)).into_owned();
                        let hz = modes.iter().find(|m| m.id == ci.mode).map(mode_rate).unwrap_or(0.0);
                        // Xwayland has no EDID property; the kernel has the
                        // same connector by name.
                        let model = edid(d, r, o).or_else(|| sys_edid(&name)).as_deref().and_then(edid_model);
                        out.push(Monitor { name, model, x: ci.x, y: ci.y, width: ci.width as i32, height: ci.height as i32, hz, primary: o == primary });
                    }
                    (r.free_crtc)(c);
                }
            }
            (r.free_output)(info);
        }
    }
    (r.free_resources)(res);
    out.sort_by_key(|m| (!m.primary, m.x, m.y));
    out
}

/// An output's EDID block.
fn edid(d: *mut Display, r: &Xrandr, output: c_ulong) -> Option<Vec<u8>> {
    let x = x11()?;
    let prop = atom(c"EDID");
    let (mut ty, mut fmt, mut n, mut after, mut data) = (0, 0, 0, 0, std::ptr::null_mut());
    const ANY_PROPERTY_TYPE: Atom = 0;
    if (r.output_property)(d, output, prop, 0, 64, 0, 0, ANY_PROPERTY_TYPE, &mut ty, &mut fmt, &mut n, &mut after, &mut data) != 0 || data.is_null() {
        return None;
    }
    let v = (fmt == 8).then(|| unsafe { std::slice::from_raw_parts(data, n as usize) }.to_vec());
    (x.free)(data.cast());
    v
}

/// A connector's EDID from the kernel (`/sys/class/drm/card1-DP-5/edid`).
fn sys_edid(connector: &str) -> Option<Vec<u8>> {
    std::fs::read_dir("/sys/class/drm").ok()?.flatten().find_map(|e| {
        let n = e.file_name().into_string().ok()?;
        (n.starts_with("card") && n.split_once('-').is_some_and(|(_, c)| c == connector)).then(|| std::fs::read(e.path().join("edid")).ok()).flatten().filter(|v| !v.is_empty())
    })
}

/// The monitor's name from an EDID block: its name descriptor (tag 0xFC),
/// else maker and size ("Lenovo 24″"), as GNOME's display settings put it.
fn edid_model(e: &[u8]) -> Option<String> {
    edid_name(e).or_else(|| {
        if e.len() < 23 {
            return None;
        }
        let id = u16::from_be_bytes([e[8], e[9]]);
        let pnp: String = [10, 5, 0].iter().map(|s| (((id >> s) & 31) as u8 + 64) as char).collect();
        const MAKERS: [(&str, &str); 24] = [
            ("LEN", "Lenovo"), ("DEL", "Dell"), ("SAM", "Samsung"), ("GSM", "LG"), ("ACR", "Acer"), ("AUS", "ASUS"),
            ("BNQ", "BenQ"), ("HWP", "HP"), ("HPN", "HP"), ("AOC", "AOC"), ("MSI", "MSI"), ("VSC", "ViewSonic"),
            ("PHL", "Philips"), ("APP", "Apple"), ("SNY", "Sony"), ("BOE", "BOE"), ("AUO", "AU Optronics"), ("SHP", "Sharp"),
            ("IVM", "iiyama"), ("NEC", "NEC"), ("EIZ", "EIZO"), ("GBT", "Gigabyte"), ("HKC", "HKC"), ("XMI", "Xiaomi"),
        ];
        let maker = MAKERS.iter().find(|(k, _)| *k == pnp).map(|(_, v)| v.to_string()).unwrap_or(pnp);
        let (w, h) = (e[21] as f32, e[22] as f32);
        Some(if w > 0.0 && h > 0.0 { format!("{maker} {:.0}″", (w * w + h * h).sqrt() / 2.54) } else { maker })
    })
}

fn edid_name(e: &[u8]) -> Option<String> {
    (0..4).map(|i| 54 + 18 * i).filter(|&o| o + 18 <= e.len()).find_map(|o| {
        let d = &e[o..o + 18];
        (d[..3] == [0, 0, 0] && d[3] == 0xfc).then(|| {
            let s: String = d[5..].iter().take_while(|&&b| b != b'\n').map(|&b| b as char).collect();
            s.trim().to_string()
        })
    }).filter(|s| !s.is_empty())
}

/// The display the game opens on: `RUVAI_DISPLAY` (an output name, from
/// Ruvai's settings) if it's lit, else the primary one.
fn target_monitor() -> Option<Monitor> {
    pick_monitor(&monitors(), &std::env::var("RUVAI_DISPLAY").unwrap_or_default()).cloned()
}

/// The display called `want` if it's lit, else the primary one, which
/// [`monitors`] puts first.
pub fn pick_monitor<'a>(all: &'a [Monitor], want: &str) -> Option<&'a Monitor> {
    all.iter().find(|m| !want.is_empty() && m.name == want).or(all.first())
}

/// The refresh rate of the monitor the window is on, and the rates that
/// monitor offers at its current resolution (Android's
/// `Display.getRefreshRate()` / `getSupportedRefreshRates()`).
pub fn refresh_rates() -> Option<(f32, Vec<f32>)> {
    let (x, r, w) = (x11()?, xrandr()?, window()?);
    let d = display();
    let root = (x.default_root_window)(d);
    let (wd, ht) = w.size();
    let (mut cx, mut cy, mut child) = (0, 0, 0);
    (r.translate)(d, w.xwin, root, wd / 2, ht / 2, &mut cx, &mut cy, &mut child);
    let res = (r.resources)(d, root);
    if res.is_null() {
        return None;
    }
    let out = unsafe {
        let rs = &*res;
        let modes = std::slice::from_raw_parts(rs.modes, rs.nmode.max(0) as usize);
        let crtcs = std::slice::from_raw_parts(rs.crtcs, rs.ncrtc.max(0) as usize);
        // (contains the window's middle, mode) for each lit CRTC.
        let mut lit = vec![];
        for &c in crtcs {
            let info = (r.crtc_info)(d, res, c);
            if info.is_null() {
                continue;
            }
            let i = &*info;
            if i.mode != 0 {
                let inside = cx >= i.x && cy >= i.y && cx < i.x + i.width as i32 && cy < i.y + i.height as i32;
                lit.push((inside, i.mode));
            }
            (r.free_crtc)(info);
        }
        let pick = lit.iter().find(|(inside, _)| *inside).or(lit.first()).map(|(_, m)| *m);
        pick.and_then(|id| modes.iter().find(|m| m.id == id)).map(|cur| {
            let mut all: Vec<f32> = modes.iter().filter(|m| m.width == cur.width && m.height == cur.height).map(mode_rate).filter(|r| *r > 1.0).collect();
            all.sort_by(|a, b| a.partial_cmp(b).unwrap());
            all.dedup_by(|a, b| (*a - *b).abs() < 0.5);
            (mode_rate(cur), all)
        })
    };
    (r.free_resources)(res);
    out
}
