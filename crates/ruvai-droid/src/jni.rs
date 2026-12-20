//! Milestone 3: a JNI environment with no JVM behind it.
//!
//! Android starts the engine by calling `JNI_OnLoad(JavaVM*, void*)`. From
//! then on the engine looks up Java classes, calls Java methods and reads
//! Java fields. Here [`env`] hands out a real `JNIEnv` function table that
//! works on simple Rust-side objects, and every Java method call is routed to
//! [`java`], a registry of Rust handlers keyed by class, name and signature.
//!
//! Calls nobody handles still return a safe default (an empty string for
//! `String`, otherwise 0 / null) and are recorded in [`trace`], so a run shows
//! exactly which parts of the Java side the engine needs next.

use std::collections::{BTreeMap, HashMap};
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::{Mutex, OnceLock};

pub type JInt = i32;
type Env = *mut *const usize;
pub type JObj = *mut c_void;

/// The JNIEnv function table, in the JNI specification's order (233 slots).
pub fn slot_names() -> &'static [String] {
    static N: OnceLock<Vec<String>> = OnceLock::new();
    N.get_or_init(|| {
        let types = ["Object", "Boolean", "Byte", "Char", "Short", "Int", "Long", "Float", "Double", "Void"];
        let fields = &types[..9];
        let prims = ["Boolean", "Byte", "Char", "Short", "Int", "Long", "Float", "Double"];
        let mut v: Vec<String> = ["reserved0", "reserved1", "reserved2", "reserved3", "GetVersion", "DefineClass", "FindClass", "FromReflectedMethod", "FromReflectedField", "ToReflectedMethod", "GetSuperclass", "IsAssignableFrom", "ToReflectedField", "Throw", "ThrowNew", "ExceptionOccurred", "ExceptionDescribe", "ExceptionClear", "FatalError", "PushLocalFrame", "PopLocalFrame", "NewGlobalRef", "DeleteGlobalRef", "DeleteLocalRef", "IsSameObject", "NewLocalRef", "EnsureLocalCapacity", "AllocObject", "NewObject", "NewObjectV", "NewObjectA", "GetObjectClass", "IsInstanceOf", "GetMethodID"].iter().map(|s| s.to_string()).collect();
        for pre in ["Call", "CallNonvirtual"] {
            for t in types {
                for suf in ["", "V", "A"] {
                    v.push(format!("{pre}{t}Method{suf}"));
                }
            }
        }
        v.push("GetFieldID".into());
        v.extend(fields.iter().map(|t| format!("Get{t}Field")));
        v.extend(fields.iter().map(|t| format!("Set{t}Field")));
        v.push("GetStaticMethodID".into());
        for t in types {
            for suf in ["", "V", "A"] {
                v.push(format!("CallStatic{t}Method{suf}"));
            }
        }
        v.push("GetStaticFieldID".into());
        v.extend(fields.iter().map(|t| format!("GetStatic{t}Field")));
        v.extend(fields.iter().map(|t| format!("SetStatic{t}Field")));
        v.extend(["NewString", "GetStringLength", "GetStringChars", "ReleaseStringChars", "NewStringUTF", "GetStringUTFLength", "GetStringUTFChars", "ReleaseStringUTFChars", "GetArrayLength", "NewObjectArray", "GetObjectArrayElement", "SetObjectArrayElement"].iter().map(|s| s.to_string()));
        for op in ["New{}Array", "Get{}ArrayElements", "Release{}ArrayElements", "Get{}ArrayRegion", "Set{}ArrayRegion"] {
            v.extend(prims.iter().map(|t| op.replace("{}", t)));
        }
        v.extend(["RegisterNatives", "UnregisterNatives", "MonitorEnter", "MonitorExit", "GetJavaVM", "GetStringRegion", "GetStringUTFRegion", "GetPrimitiveArrayCritical", "ReleasePrimitiveArrayCritical", "GetStringCritical", "ReleaseStringCritical", "NewWeakGlobalRef", "DeleteWeakGlobalRef", "ExceptionCheck", "NewDirectByteBuffer", "GetDirectBufferAddress", "GetDirectBufferCapacity", "GetObjectRefType"].iter().map(|s| s.to_string()));
        v
    })
}

fn slot(name: &str) -> usize {
    slot_names().iter().position(|n| n == name).unwrap_or_else(|| panic!("no JNI slot {name}"))
}

// ── Values and objects ──────────────────────────────────────────────────────

/// A Java value as the engine passes or receives it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Value {
    Void,
    Int(i64),
    Float(f64),
    Obj(usize),
}

impl Value {
    pub fn obj(p: JObj) -> Value {
        Value::Obj(p as usize)
    }
    pub fn null() -> Value {
        Value::Obj(0)
    }
    pub fn as_ptr(self) -> JObj {
        match self {
            Value::Obj(p) => p as JObj,
            _ => std::ptr::null_mut(),
        }
    }
    pub fn as_i64(self) -> i64 {
        match self {
            Value::Int(i) => i,
            Value::Float(f) => f as i64,
            Value::Obj(p) => p as i64,
            Value::Void => 0,
        }
    }
    pub fn as_f64(self) -> f64 {
        match self {
            Value::Float(f) => f,
            v => v.as_i64() as f64,
        }
    }
    /// The string inside, if this is one of our `String` objects.
    pub fn as_str(self) -> Option<String> {
        match unsafe { obj(self.as_ptr()) } {
            Some(Obj::Str(s)) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        }
    }
}

/// What a jobject handle points at.
#[derive(Debug)]
pub enum Obj {
    Class(String),
    Str(CString),
    Instance { class: String, fields: Mutex<HashMap<String, Value>> },
    /// An object array.
    Array { elem: String, items: Mutex<Vec<Value>> },
    /// A primitive array, kept as raw little-endian bytes.
    Prim { size: usize, bytes: Mutex<Vec<u8>> },
    /// A `java.nio.ByteBuffer` over the engine's own memory
    /// (`NewDirectByteBuffer`); nothing is copied.
    Direct { addr: usize, cap: i64 },
}

/// A jmethodID / jfieldID.
#[derive(Debug)]
pub struct Member {
    pub class: String,
    pub name: String,
    pub sig: String,
    pub is_static: bool,
    pub is_field: bool,
    /// Its handler, once found (handlers are only ever added).
    handler: OnceLock<Handler>,
}

/// Objects live as long as the process (the engine keeps global refs
/// forever, and local refs are cheap here).
pub fn new_obj(o: Obj) -> JObj {
    Box::into_raw(Box::new(o)) as JObj
}

pub fn new_string(s: &str) -> Value {
    Value::obj(new_obj(Obj::Str(CString::new(s.replace('\0', "")).unwrap_or_default())))
}

pub fn new_class(name: &str) -> Value {
    Value::obj(new_obj(Obj::Class(name.to_string())))
}

pub fn new_instance(class: &str, fields: &[(&str, Value)]) -> Value {
    let f = fields.iter().map(|(k, v)| (k.to_string(), *v)).collect();
    Value::obj(new_obj(Obj::Instance { class: class.to_string(), fields: Mutex::new(f) }))
}

pub fn new_object_array(elem: &str, items: Vec<Value>) -> Value {
    Value::obj(new_obj(Obj::Array { elem: elem.to_string(), items: Mutex::new(items) }))
}

/// Read a handle we created (null-safe).
///
/// # Safety
/// `p` must be null or a handle from this module.
pub unsafe fn obj<'a>(p: JObj) -> Option<&'a Obj> {
    (!p.is_null()).then(|| unsafe { &*(p as *const Obj) })
}

fn class_of(p: JObj) -> String {
    match unsafe { obj(p) } {
        Some(Obj::Class(n)) => n.clone(),
        Some(Obj::Instance { class, .. }) => class.clone(),
        Some(Obj::Str(_)) => "java/lang/String".into(),
        Some(Obj::Array { elem, .. }) => format!("[L{elem};"),
        Some(Obj::Prim { .. }) => "[B".into(),
        Some(Obj::Direct { .. }) => "java/nio/DirectByteBuffer".into(),
        None => "null".into(),
    }
}

fn member<'a>(id: *mut c_void) -> Option<&'a Member> {
    (!id.is_null()).then(|| unsafe { &*(id as *const Member) })
}

fn cstr(p: *const c_char) -> String {
    if p.is_null() { "null".into() } else { unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned() }
}

// ── Trace ───────────────────────────────────────────────────────────────────

#[derive(Default)]
pub struct Trace {
    /// Every call, in order (capped).
    pub calls: Vec<String>,
    /// Native methods the engine registered, by Java class.
    pub natives: BTreeMap<String, Vec<(String, String)>>,
    /// Java methods called with no handler, and how often.
    pub unhandled: BTreeMap<String, usize>,
    /// Fields read that nobody set.
    pub unset_fields: BTreeMap<String, usize>,
    /// JNI functions hit that aren't implemented.
    pub missing: BTreeMap<String, usize>,
}

pub fn trace() -> &'static Mutex<Trace> {
    static T: OnceLock<Mutex<Trace>> = OnceLock::new();
    T.get_or_init(Default::default)
}

/// Calls kept in the trace; past this, logging costs nothing.
const TRACE_CAP: usize = 20_000;
static TRACED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Note a call in the trace, formatting it only while there's room.
fn log(s: impl FnOnce() -> String) {
    use std::sync::atomic::Ordering;
    if TRACED.load(Ordering::Relaxed) >= TRACE_CAP {
        return;
    }
    let s = s();
    let mut t = trace().lock().unwrap();
    if t.calls.len() < TRACE_CAP {
        t.calls.push(s);
    }
    TRACED.store(t.calls.len(), Ordering::Relaxed);
}

// ── The Java side: handlers for Java methods ────────────────────────────────

/// One call into "Java".
pub struct Call<'a> {
    pub this: Option<Value>,
    pub args: &'a [Value],
    pub member: &'a Member,
}

pub type Handler = fn(&Call) -> Value;

/// Rust implementations of Java methods, keyed `"class.name(sig)ret"`.
pub mod java {
    use super::*;

    fn registry() -> &'static Mutex<HashMap<String, Handler>> {
        static R: OnceLock<Mutex<HashMap<String, Handler>>> = OnceLock::new();
        R.get_or_init(|| Mutex::new(defaults()))
    }

    pub fn key(class: &str, name: &str, sig: &str) -> String {
        format!("{class}.{name}{sig}")
    }

    /// Add or replace a method.
    pub fn register(class: &str, name: &str, sig: &str, h: Handler) {
        registry().lock().unwrap().insert(key(class, name, sig), h);
    }

    pub(super) fn find(m: &Member) -> Option<Handler> {
        if let Some(h) = m.handler.get() {
            return Some(*h);
        }
        let h = registry().lock().unwrap().get(&key(&m.class, &m.name, &m.sig)).copied()?;
        Some(*m.handler.get_or_init(|| h))
    }

    fn started() -> std::time::Instant {
        static S: OnceLock<std::time::Instant> = OnceLock::new();
        *S.get_or_init(std::time::Instant::now)
    }

    /// The Android-side answers a fresh, signed-out device gives.
    fn defaults() -> HashMap<String, Handler> {
        started();
        let mut m: HashMap<String, Handler> = HashMap::new();
        let mut add = |c: &str, n: &str, s: &str, h: Handler| {
            m.insert(key(c, n, s), h);
        };
        const LOCALE: &str = "com/roblox/engine/jni/locale/NativeLocaleJavaInterface";
        add(LOCALE, "getLocale", "()Ljava/lang/String;", |_| new_string("en-US"));
        add(LOCALE, "getRobloxLocale", "()Ljava/lang/String;", |_| new_string("en_us"));
        add(LOCALE, "getGameLocale", "()Ljava/lang/String;", |_| new_string("en_us"));
        // Signed out: no user. (Logins come much later, deliberately.)
        const USER: &str = "com/roblox/engine/jni/user/NativeUserJavaInterface";
        add(USER, "getUserId", "()J", |_| Value::Int(0));
        add(USER, "getIsUnder13", "()Z", |_| Value::Int(0));
        add(USER, "getPlatformName", "()Ljava/lang/String;", |_| new_string("Android"));
        add(USER, "getMembershipType", "()I", |_| Value::Int(0));
        add(USER, "getTheme", "()Ljava/lang/String;", |_| new_string("dark"));
        add(USER, "getUsername", "()Ljava/lang/String;", |_| new_string(""));
        add(USER, "getDisplayName", "()Ljava/lang/String;", |_| new_string(""));
        add(USER, "getAlternateName", "()Ljava/lang/String;", |_| new_string(""));
        add(USER, "getHasRobloxSubscription", "()Z", |_| Value::Int(0));
        // Locales: one, en-US (matches NativeLocaleJavaInterface above).
        add("android/content/res/Configuration", "getLocales", "()Landroid/os/LocaleList;", |_| new_instance("android/os/LocaleList", &[]));
        add("android/os/LocaleList", "size", "()I", |_| Value::Int(1));
        add("android/os/LocaleList", "get", "(I)Ljava/util/Locale;", |_| new_instance("java/util/Locale", &[]));
        add("java/util/Locale", "toLanguageTag", "()Ljava/lang/String;", |_| new_string("en-US"));
        add("java/util/Locale", "toString", "()Ljava/lang/String;", |_| new_string("en_US"));
        add("java/util/Locale", "getLanguage", "()Ljava/lang/String;", |_| new_string("en"));
        add("java/util/Locale", "getCountry", "()Ljava/lang/String;", |_| new_string("US"));
        add("java/util/Locale", "getScript", "()Ljava/lang/String;", |_| new_string(""));
        add("java/util/Locale", "getVariant", "()Ljava/lang/String;", |_| new_string(""));
        // Stable per object, like the JVM's: the handle itself.
        add("java/lang/System", "identityHashCode", "(Ljava/lang/Object;)I", |c| Value::Int(c.args.first().map(|a| (a.as_i64() as u64 >> 3) as u32 as i32 as i64).unwrap_or(0)));
        // No system light/dark theme hook on this "device".
        add("com/roblox/universalapp/systemtheme/SystemThemeProtocol", "isSystemThemeAvailable", "()Z", |_| Value::Int(0));
        add("com/roblox/engine/jni/video/MediaCodecInfoUtils", "hevcHardwareEncodingSupported", "(III)Z", |_| Value::Int(0));
        // MotionEvent, one pointer (the mouse). Fields: x, y, toolType,
        // vscroll, hscroll, eventTime. Axes: X 0, Y 1, VSCROLL 9, HSCROLL 10.
        const MOTION: &str = "android/view/MotionEvent";
        add(MOTION, "getPointerId", "(I)I", |_| Value::Int(0));
        add(MOTION, "getToolType", "(I)I", |c| field_or(c.this, "toolType", Value::Int(0)));
        add(MOTION, "getRawX", "(I)F", |c| field_or(c.this, "x", Value::Float(0.0)));
        add(MOTION, "getRawY", "(I)F", |c| field_or(c.this, "y", Value::Float(0.0)));
        add(MOTION, "getAxisValue", "(II)F", |c| motion_axis(c, c.args.first().map(|a| a.as_i64()).unwrap_or(-1)));
        add(MOTION, "getHistoricalAxisValue", "(III)F", |c| motion_axis(c, c.args.first().map(|a| a.as_i64()).unwrap_or(-1)));
        add(MOTION, "getHistoricalEventTime", "(I)J", |c| field_or(c.this, "eventTime", Value::Int(0)));
        // KeyEvent's getters are its fields (see `getter_field`); this one
        // takes a meta state.
        add("android/view/KeyEvent", "getUnicodeChar", "(I)I", |c| field_or(c.this, "getUnicodeChar", Value::Int(0)));
        // GameActivity's text input setup: nothing to set without a keyboard UI.
        add("com/google/androidgamesdk/GameActivity", "setImeEditorInfoFields", "(III)V", |_| Value::Void);
        // Strings are kept as UTF-8, which is the only charset the engine asks for.
        add("java/lang/String", "getBytes", "(Ljava/lang/String;)[B", |c| {
            let text = c.this.and_then(|v| v.as_str()).unwrap_or_default();
            new_byte_array(text.as_bytes())
        });
        add("java/lang/String", "getBytes", "()[B", |c| {
            let text = c.this.and_then(|v| v.as_str()).unwrap_or_default();
            new_byte_array(text.as_bytes())
        });
        // The engine describes a focused TextBox; keep the fields the
        // text editor uses (the rest is layout for an on-screen field).
        const TEXT_BOX_INFO: &str = "com/roblox/engine/jni/model/NativeTextBoxInfo";
        fn text_box_info(c: &Call) -> Value {
            if let Some(this) = c.this {
                let a = |i: usize| c.args.get(i).copied().unwrap_or(Value::Int(0));
                const NAMES: [&str; 19] = [
                    "x", "y", "width", "height", "fontSize", "multiline", "xAlignment", "yAlignment", "textColor", "font",
                    "textInputType", "returnKeyType", "manualFocusRelease", "textWrapped", "editable",
                    "paddingLeft", "paddingTop", "paddingRight", "paddingBottom",
                ];
                for (i, name) in NAMES.iter().enumerate().take(c.args.len()) {
                    set_field(this, name, a(i));
                }
            }
            Value::Void
        }
        add(TEXT_BOX_INFO, "<init>", "(FFFFFZIIIIIIZZZ)V", text_box_info);
        add(TEXT_BOX_INFO, "<init>", "(FFFFFZIIIIIIZZZFFFF)V", text_box_info);
        // What nativeInitializeNativeFlags hands back: the provider id, plus
        // Java-side booleans it caches (we have no Java flags of our own).
        const FLAGS_RESULT: &str = "com/roblox/client/flags/NativeFlagsInitResult";
        add(FLAGS_RESULT, "<init>", "(I)V", |c| {
            if let Some(this) = c.this {
                set_field(this, "nativeFlagProviderId", c.args.first().copied().unwrap_or(Value::Int(0)));
            }
            Value::Void
        });
        add(FLAGS_RESULT, "addBoolean", "(Ljava/lang/String;ZZ)V", |_| Value::Void);
        add("com/roblox/universalapp/logging/LoggingProtocol", "getProcessTimestamp", "()J", |_| {
            Value::Int(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0) - started().elapsed().as_millis() as i64)
        });
        // Class loading: classes are just names here.
        add("java/lang/Class", "getClassLoader", "()Ljava/lang/ClassLoader;", |_| new_instance("java/lang/ClassLoader", &[]));
        add("java/lang/ClassLoader", "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;", load_class);
        add("java/lang/ClassLoader", "findClass", "(Ljava/lang/String;)Ljava/lang/Class;", load_class);
        // What the device is. Honest and generic: it's a 64-bit Linux PC.
        add("com/roblox/engine/jni/NativeGLJavaInterface", "getDeviceStaticParams", "()Lcom/roblox/engine/jni/model/DeviceStaticParams;", |_| {
            new_instance(
                "com/roblox/engine/jni/model/DeviceStaticParams",
                &[
                    ("appBuildVariant", new_string("release")),
                    ("appVersion", new_string(&app_version())),
                    ("cpu64Bit", Value::Int(1)),
                    ("deviceName", new_string("Ruvai")),
                    ("deviceSku", new_string("ruvai-linux")),
                    ("manufacturer", new_string("Ruvai")),
                    ("osVersion", new_string("34")), // Build.VERSION.SDK_INT (Android 14), as the app sends it
                    ("socModel", new_string(std::env::consts::ARCH)),
                ],
            )
        });
        const REPORTER: &str = "com/roblox/engine/jni/reporter/SessionReporterJavaInterface";
        add(REPORTER, "getFilesDir", "()Ljava/lang/String;", |_| new_string(&files_dir()));
        add(REPORTER, "getAppVersion", "()Ljava/lang/String;", |_| new_string(&app_version()));
        add("com/roblox/engine/jni/video/MediaCodecInfoUtils", "getVideoCodecs", "()[Lcom/roblox/engine/jni/video/VideoCodecCapability;", |_| new_object_array("com/roblox/engine/jni/video/VideoCodecCapability", vec![]));
        m
    }

    fn load_class(c: &Call) -> Value {
        let name = c.args.first().and_then(|a| a.as_str()).unwrap_or_default().replace('.', "/");
        new_class(&name)
    }

    /// Where the engine may write (the working directory of the run).
    pub fn files_dir() -> String {
        std::env::var("RUVAI_DROID_FILES").unwrap_or_else(|_| std::env::current_dir().map(|p| p.display().to_string()).unwrap_or_else(|_| "/tmp".into()))
    }

    /// The running APK's version (`set_app_version`), or `RUVAI_DROID_VERSION`.
    pub fn app_version() -> String {
        if let Ok(v) = std::env::var("RUVAI_DROID_VERSION") {
            return v;
        }
        APP_VERSION.get().cloned().unwrap_or_else(|| crate::startup::FALLBACK_APP_VERSION.into())
    }

    static APP_VERSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();

    /// Report this version to the engine and Roblox's servers (read from the
    /// APK's manifest at start).
    pub fn set_app_version(v: &str) {
        let _ = APP_VERSION.set(v.to_string());
    }
}

/// The type letters of a method signature's parameters, and its return type.
pub fn parse_sig(sig: &str) -> (Vec<char>, String) {
    let b = sig.as_bytes();
    let mut params = vec![];
    let mut i = 1;
    while i < b.len() && b[i] != b')' {
        let start = i;
        while b[i] == b'[' {
            i += 1;
        }
        if b[i] == b'L' {
            while b[i] != b';' {
                i += 1;
            }
        }
        i += 1;
        params.push(if b[start] == b'[' { 'L' } else { b[start] as char });
    }
    (params, sig.get(i + 1..).unwrap_or("V").to_string())
}

/// x86_64 System V `va_list`.
#[repr(C)]
pub struct VaList {
    gp_offset: u32,
    fp_offset: u32,
    overflow: *mut u64,
    reg_save: *mut u8,
}

/// Decode a `va_list` the way C's `va_arg` would, using the signature.
unsafe fn args_from_va(sig: &str, va: *mut VaList) -> Vec<Value> {
    let (params, _) = parse_sig(sig);
    let va = unsafe { &mut *va };
    params
        .into_iter()
        .map(|t| unsafe {
            if t == 'F' || t == 'D' {
                // float is promoted to double in varargs.
                let f = if va.fp_offset < 176 {
                    let v = *(va.reg_save.add(va.fp_offset as usize) as *const f64);
                    va.fp_offset += 16;
                    v
                } else {
                    let v = f64::from_bits(*va.overflow);
                    va.overflow = va.overflow.add(1);
                    v
                };
                Value::Float(f)
            } else {
                let raw = if va.gp_offset < 48 {
                    let v = *(va.reg_save.add(va.gp_offset as usize) as *const u64);
                    va.gp_offset += 8;
                    v
                } else {
                    let v = *va.overflow;
                    va.overflow = va.overflow.add(1);
                    v
                };
                int_value(t, raw)
            }
        })
        .collect()
}

fn int_value(t: char, raw: u64) -> Value {
    match t {
        'Z' => Value::Int((raw & 0xff) as i64),
        'B' => Value::Int(raw as u8 as i8 as i64),
        'C' => Value::Int(raw as u16 as i64),
        'S' => Value::Int(raw as u16 as i16 as i64),
        'I' => Value::Int(raw as u32 as i32 as i64),
        'J' => Value::Int(raw as i64),
        _ => Value::Obj(raw as usize),
    }
}

/// Decode a `jvalue[]`.
unsafe fn args_from_array(sig: &str, a: *const u64) -> Vec<Value> {
    let (params, _) = parse_sig(sig);
    params
        .into_iter()
        .enumerate()
        .map(|(i, t)| {
            let raw = if a.is_null() { 0 } else { unsafe { *a.add(i) } };
            match t {
                'F' => Value::Float(f32::from_bits(raw as u32) as f64),
                'D' => Value::Float(f64::from_bits(raw)),
                _ => int_value(t, raw),
            }
        })
        .collect()
}

fn dispatch(this: Option<JObj>, id: *mut c_void, args: Vec<Value>) -> Value {
    let Some(m) = member(id) else { return Value::Void };
    let call = Call { this: this.map(Value::obj), args: &args, member: m };
    let desc = || format!("{}.{}{}", m.class, m.name, m.sig);
    match java::find(m) {
        Some(h) => {
            let v = h(&call);
            log(|| format!("call {} → {}", desc(), show(v)));
            v
        }
        // AutoValue-style getter: `name()` on one of our instances returns
        // its field `name`, which is all those generated classes do.
        None if m.sig.starts_with("()") && !m.sig.ends_with('V') && getter_field(this, &m.name).is_some() => {
            let v = getter_field(this, &m.name).unwrap();
            log(|| format!("call {} → {} (field)", desc(), show(v)));
            v
        }
        None => {
            let v = default_for(&parse_sig(&m.sig).1);
            log(|| format!("call {} (no handler → {})", desc(), show(v)));
            *trace().lock().unwrap().unhandled.entry(desc()).or_default() += 1;
            v
        }
    }
}

fn field_or(this: Option<Value>, name: &str, default: Value) -> Value {
    getter_field(this.map(|v| v.as_ptr()), name).unwrap_or(default)
}

fn motion_axis(c: &Call, axis: i64) -> Value {
    let name = match axis {
        0 => "x",
        1 => "y",
        9 => "vscroll",
        10 => "hscroll",
        _ => return Value::Float(0.0),
    };
    field_or(c.this, name, Value::Float(0.0))
}

/// A field of one of our instances.
pub fn field(this: Value, name: &str) -> Option<Value> {
    getter_field(Some(this.as_ptr()), name)
}

fn getter_field(this: Option<JObj>, name: &str) -> Option<Value> {
    match unsafe { obj(this?) } {
        Some(Obj::Instance { fields, .. }) => fields.lock().unwrap().get(name).copied(),
        _ => None,
    }
}

fn show(v: Value) -> String {
    match v {
        Value::Obj(0) => "null".into(),
        Value::Obj(_) => v.as_str().map(|s| format!("{s:?}")).unwrap_or_else(|| class_of(v.as_ptr())),
        v => format!("{v:?}"),
    }
}

/// What an unhandled call or unset field gives back.
fn default_for(ty: &str) -> Value {
    match ty {
        "V" => Value::Void,
        "F" | "D" => Value::Float(0.0),
        "Ljava/lang/String;" => new_string(""),
        t if t.starts_with('L') || t.starts_with('[') => Value::null(),
        _ => Value::Int(0),
    }
}

// Method-call entry points. The `…MethodV` / `…MethodA` forms are here; the
// variadic `…Method(...)` forms are in crate::shim and forward to the V forms.
macro_rules! call_fns {
    ($v:ident, $a:ident, $sv:ident, $sa:ident, $nv:ident, $na:ident, $ret:ty, $conv:expr) => {
        extern "C" fn $v(_e: Env, o: JObj, id: *mut c_void, va: *mut VaList) -> $ret {
            let args = unsafe { args_from_va(&member(id).map(|m| m.sig.clone()).unwrap_or_default(), va) };
            $conv(dispatch(Some(o), id, args))
        }
        extern "C" fn $a(_e: Env, o: JObj, id: *mut c_void, a: *const u64) -> $ret {
            let args = unsafe { args_from_array(&member(id).map(|m| m.sig.clone()).unwrap_or_default(), a) };
            $conv(dispatch(Some(o), id, args))
        }
        extern "C" fn $sv(_e: Env, _c: JObj, id: *mut c_void, va: *mut VaList) -> $ret {
            let args = unsafe { args_from_va(&member(id).map(|m| m.sig.clone()).unwrap_or_default(), va) };
            $conv(dispatch(None, id, args))
        }
        extern "C" fn $sa(_e: Env, _c: JObj, id: *mut c_void, a: *const u64) -> $ret {
            let args = unsafe { args_from_array(&member(id).map(|m| m.sig.clone()).unwrap_or_default(), a) };
            $conv(dispatch(None, id, args))
        }
        extern "C" fn $nv(_e: Env, o: JObj, _c: JObj, id: *mut c_void, va: *mut VaList) -> $ret {
            let args = unsafe { args_from_va(&member(id).map(|m| m.sig.clone()).unwrap_or_default(), va) };
            $conv(dispatch(Some(o), id, args))
        }
        extern "C" fn $na(_e: Env, o: JObj, _c: JObj, id: *mut c_void, a: *const u64) -> $ret {
            let args = unsafe { args_from_array(&member(id).map(|m| m.sig.clone()).unwrap_or_default(), a) };
            $conv(dispatch(Some(o), id, args))
        }
    };
}
call_fns!(call_int_v, call_int_a, scall_int_v, scall_int_a, ncall_int_v, ncall_int_a, u64, |v: Value| v.as_i64() as u64);
call_fns!(call_f32_v, call_f32_a, scall_f32_v, scall_f32_a, ncall_f32_v, ncall_f32_a, f32, |v: Value| v.as_f64() as f32);
call_fns!(call_f64_v, call_f64_a, scall_f64_v, scall_f64_a, ncall_f64_v, ncall_f64_a, f64, |v: Value| v.as_f64());
call_fns!(call_void_v, call_void_a, scall_void_v, scall_void_a, ncall_void_v, ncall_void_a, (), |_v: Value| ());

extern "C" fn new_object_v(_e: Env, c: JObj, id: *mut c_void, va: *mut VaList) -> JObj {
    let o = new_instance(&class_of(c), &[]).as_ptr();
    let args = unsafe { args_from_va(&member(id).map(|m| m.sig.clone()).unwrap_or_default(), va) };
    dispatch(Some(o), id, args);
    o
}
extern "C" fn new_object_a(_e: Env, c: JObj, id: *mut c_void, a: *const u64) -> JObj {
    let o = new_instance(&class_of(c), &[]).as_ptr();
    let args = unsafe { args_from_array(&member(id).map(|m| m.sig.clone()).unwrap_or_default(), a) };
    dispatch(Some(o), id, args);
    o
}
extern "C" fn alloc_object(_e: Env, c: JObj) -> JObj {
    new_instance(&class_of(c), &[]).as_ptr()
}

// ── Fields ──────────────────────────────────────────────────────────────────

fn statics() -> &'static Mutex<HashMap<String, Value>> {
    static S: OnceLock<Mutex<HashMap<String, Value>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

fn field_get(o: Option<JObj>, id: *mut c_void) -> Value {
    let Some(m) = member(id) else { return Value::Int(0) };
    let found = match o {
        Some(o) => match unsafe { obj(o) } {
            Some(Obj::Instance { fields, .. }) => fields.lock().unwrap().get(&m.name).copied(),
            _ => None,
        },
        None => statics().lock().unwrap().get(&format!("{}.{}", m.class, m.name)).copied(),
    };
    found.unwrap_or_else(|| {
        let v = default_for(&m.sig);
        *trace().lock().unwrap().unset_fields.entry(format!("{}.{} {}", m.class, m.name, m.sig)).or_default() += 1;
        // Remember it so the same object keeps giving the same answer.
        field_set(o, id, v);
        v
    })
}

fn field_set(o: Option<JObj>, id: *mut c_void, v: Value) {
    let Some(m) = member(id) else { return };
    match o {
        Some(o) => {
            if let Some(Obj::Instance { fields, .. }) = unsafe { obj(o) } {
                fields.lock().unwrap().insert(m.name.clone(), v);
            }
        }
        None => {
            statics().lock().unwrap().insert(format!("{}.{}", m.class, m.name), v);
        }
    }
}

/// Set a static field, such as a Kotlin object's `INSTANCE`.
pub fn set_static(class: &str, name: &str, v: Value) {
    statics().lock().unwrap().insert(format!("{class}.{name}"), v);
}

/// Set a field on one of our instances by name (for Java-side handlers).
pub fn set_field(o: Value, name: &str, v: Value) {
    if let Some(Obj::Instance { fields, .. }) = unsafe { obj(o.as_ptr()) } {
        fields.lock().unwrap().insert(name.to_string(), v);
    }
}

extern "C" fn get_int_field(_e: Env, o: JObj, id: *mut c_void) -> u64 {
    field_get(Some(o), id).as_i64() as u64
}
extern "C" fn get_f32_field(_e: Env, o: JObj, id: *mut c_void) -> f32 {
    field_get(Some(o), id).as_f64() as f32
}
extern "C" fn get_f64_field(_e: Env, o: JObj, id: *mut c_void) -> f64 {
    field_get(Some(o), id).as_f64()
}
extern "C" fn set_int_field(_e: Env, o: JObj, id: *mut c_void, v: u64) {
    let t = member(id).map(|m| parse_sig(&format!("({})V", m.sig)).0.first().copied().unwrap_or('J')).unwrap_or('J');
    field_set(Some(o), id, int_value(t, v));
}
extern "C" fn set_f32_field(_e: Env, o: JObj, id: *mut c_void, v: f32) {
    field_set(Some(o), id, Value::Float(v as f64));
}
extern "C" fn set_f64_field(_e: Env, o: JObj, id: *mut c_void, v: f64) {
    field_set(Some(o), id, Value::Float(v));
}
extern "C" fn get_static_int_field(_e: Env, _c: JObj, id: *mut c_void) -> u64 {
    field_get(None, id).as_i64() as u64
}
extern "C" fn get_static_f32_field(_e: Env, _c: JObj, id: *mut c_void) -> f32 {
    field_get(None, id).as_f64() as f32
}
extern "C" fn get_static_f64_field(_e: Env, _c: JObj, id: *mut c_void) -> f64 {
    field_get(None, id).as_f64()
}
extern "C" fn set_static_int_field(_e: Env, _c: JObj, id: *mut c_void, v: u64) {
    let t = member(id).map(|m| parse_sig(&format!("({})V", m.sig)).0.first().copied().unwrap_or('J')).unwrap_or('J');
    field_set(None, id, int_value(t, v));
}
extern "C" fn set_static_f32_field(_e: Env, _c: JObj, id: *mut c_void, v: f32) {
    field_set(None, id, Value::Float(v as f64));
}
extern "C" fn set_static_f64_field(_e: Env, _c: JObj, id: *mut c_void, v: f64) {
    field_set(None, id, Value::Float(v));
}

// ── Classes, refs, strings ──────────────────────────────────────────────────

extern "C" fn get_version(_e: Env) -> JInt {
    0x0001_0006
}
extern "C" fn find_class(_e: Env, name: *const c_char) -> JObj {
    let n = cstr(name);
    log(|| format!("FindClass {n}"));
    new_class(&n).as_ptr()
}
extern "C" fn null_ret(_e: Env) -> JObj {
    std::ptr::null_mut()
}
extern "C" fn noop(_e: Env) {}
extern "C" fn zero_int(_e: Env) -> JInt {
    0
}
extern "C" fn true_int(_e: Env) -> u8 {
    1
}
extern "C" fn pop_local_frame(_e: Env, r: JObj) -> JObj {
    r
}
extern "C" fn same_ref(_e: Env, o: JObj) -> JObj {
    o
}
extern "C" fn delete_ref(_e: Env, _o: JObj) {}
extern "C" fn is_same(_e: Env, a: JObj, b: JObj) -> u8 {
    (a == b || class_of(a) == class_of(b) && matches!(unsafe { obj(a) }, Some(Obj::Class(_)))) as u8
}
extern "C" fn get_object_class(_e: Env, o: JObj) -> JObj {
    let n = match unsafe { obj(o) } {
        Some(Obj::Class(_)) => "java/lang/Class".into(),
        _ => class_of(o),
    };
    new_class(&n).as_ptr()
}
extern "C" fn is_instance_of(_e: Env, o: JObj, c: JObj) -> u8 {
    (class_of(o) == class_of(c) || class_of(c) == "java/lang/Object") as u8
}
fn new_member(cls: JObj, name: *const c_char, sig: *const c_char, is_static: bool, is_field: bool) -> *mut c_void {
    let m = Member { class: class_of(cls), name: cstr(name), sig: cstr(sig), is_static, is_field, handler: OnceLock::new() };
    log(|| format!("{}{} {}.{} {}", if is_static { "static " } else { "" }, if is_field { "field" } else { "method" }, m.class, m.name, m.sig));
    Box::into_raw(Box::new(m)) as *mut c_void
}
extern "C" fn get_method_id(_e: Env, c: JObj, n: *const c_char, s: *const c_char) -> *mut c_void {
    new_member(c, n, s, false, false)
}
extern "C" fn get_static_method_id(_e: Env, c: JObj, n: *const c_char, s: *const c_char) -> *mut c_void {
    new_member(c, n, s, true, false)
}
extern "C" fn get_field_id(_e: Env, c: JObj, n: *const c_char, s: *const c_char) -> *mut c_void {
    new_member(c, n, s, false, true)
}
extern "C" fn get_static_field_id(_e: Env, c: JObj, n: *const c_char, s: *const c_char) -> *mut c_void {
    new_member(c, n, s, true, true)
}
extern "C" fn new_string_utf(_e: Env, s: *const c_char) -> JObj {
    let v = if s.is_null() { CString::default() } else { unsafe { CStr::from_ptr(s) }.to_owned() };
    new_obj(Obj::Str(v))
}
extern "C" fn get_string_utf_chars(_e: Env, s: JObj, is_copy: *mut u8) -> *const c_char {
    if !is_copy.is_null() {
        unsafe { *is_copy = 0 };
    }
    match unsafe { obj(s) } {
        Some(Obj::Str(c)) => c.as_ptr(),
        _ => c"".as_ptr(),
    }
}
extern "C" fn get_string_utf_length(_e: Env, s: JObj) -> JInt {
    match unsafe { obj(s) } {
        Some(Obj::Str(c)) => c.as_bytes().len() as JInt,
        _ => 0,
    }
}
extern "C" fn get_string_length(_e: Env, s: JObj) -> JInt {
    match unsafe { obj(s) } {
        Some(Obj::Str(c)) => c.to_string_lossy().encode_utf16().count() as JInt,
        _ => 0,
    }
}
extern "C" fn get_string_utf_region(_e: Env, s: JObj, start: JInt, len: JInt, buf: *mut c_char) {
    if let Some(Obj::Str(c)) = unsafe { obj(s) } {
        let st = c.to_string_lossy();
        let part: String = st.chars().skip(start.max(0) as usize).take(len.max(0) as usize).collect();
        unsafe {
            std::ptr::copy_nonoverlapping(part.as_ptr() as *const c_char, buf, part.len());
            *buf.add(part.len()) = 0;
        }
    }
}
extern "C" fn release_string_utf_chars(_e: Env, _s: JObj, _c: *const c_char) {}

// ── Arrays ──────────────────────────────────────────────────────────────────

extern "C" fn get_array_length(_e: Env, a: JObj) -> JInt {
    match unsafe { obj(a) } {
        Some(Obj::Array { items, .. }) => items.lock().unwrap().len() as JInt,
        Some(Obj::Prim { size, bytes }) => (bytes.lock().unwrap().len() / size) as JInt,
        _ => 0,
    }
}
extern "C" fn new_object_array_fn(_e: Env, n: JInt, c: JObj, init: JObj) -> JObj {
    new_object_array(&class_of(c), vec![Value::obj(init); n.max(0) as usize]).as_ptr()
}
extern "C" fn get_object_array_element(_e: Env, a: JObj, i: JInt) -> JObj {
    match unsafe { obj(a) } {
        Some(Obj::Array { items, .. }) => items.lock().unwrap().get(i as usize).map(|v| v.as_ptr()).unwrap_or(std::ptr::null_mut()),
        _ => std::ptr::null_mut(),
    }
}
extern "C" fn set_object_array_element(_e: Env, a: JObj, i: JInt, v: JObj) {
    if let Some(Obj::Array { items, .. }) = unsafe { obj(a) } {
        if let Some(slot) = items.lock().unwrap().get_mut(i as usize) {
            *slot = Value::obj(v);
        }
    }
}
fn prim_size(name: &str) -> usize {
    match name {
        n if n.contains("Boolean") || n.contains("Byte") => 1,
        n if n.contains("Char") || n.contains("Short") => 2,
        n if n.contains("Int") || n.contains("Float") => 4,
        _ => 8,
    }
}
/// `New<T>Array`: `size` is baked into one function per element width.
extern "C" fn new_prim_array<const SIZE: usize>(_e: Env, n: JInt) -> JObj {
    new_obj(Obj::Prim { size: SIZE, bytes: Mutex::new(vec![0; n.max(0) as usize * SIZE]) })
}
/// `Get<T>ArrayElements` / `GetPrimitiveArrayCritical`: the storage itself.
extern "C" fn get_prim_elements(_e: Env, a: JObj, is_copy: *mut u8) -> *mut u8 {
    if !is_copy.is_null() {
        unsafe { *is_copy = 0 };
    }
    match unsafe { obj(a) } {
        Some(Obj::Prim { bytes, .. }) => bytes.lock().unwrap().as_mut_ptr(),
        _ => std::ptr::null_mut(),
    }
}
extern "C" fn release_prim_elements(_e: Env, _a: JObj, _p: *mut u8, _mode: JInt) {}
extern "C" fn get_prim_region(_e: Env, a: JObj, start: JInt, len: JInt, buf: *mut u8) {
    if let Some(Obj::Prim { size, bytes }) = unsafe { obj(a) } {
        let b = bytes.lock().unwrap();
        let (s, l) = (start.max(0) as usize * size, len.max(0) as usize * size);
        if s + l <= b.len() {
            unsafe { std::ptr::copy_nonoverlapping(b.as_ptr().add(s), buf, l) };
        }
    }
}
extern "C" fn set_prim_region(_e: Env, a: JObj, start: JInt, len: JInt, buf: *const u8) {
    if let Some(Obj::Prim { size, bytes }) = unsafe { obj(a) } {
        let mut b = bytes.lock().unwrap();
        let (s, l) = (start.max(0) as usize * size, len.max(0) as usize * size);
        if s + l <= b.len() {
            unsafe { std::ptr::copy_nonoverlapping(buf, b.as_mut_ptr().add(s), l) };
        }
    }
}

/// The bytes of a primitive array (a `byte[]` the engine made).
pub fn prim_bytes(v: Value) -> Option<Vec<u8>> {
    match unsafe { obj(v.as_ptr()) } {
        Some(Obj::Prim { bytes, .. }) => Some(bytes.lock().unwrap().clone()),
        _ => None,
    }
}

/// A Java `float[]` holding `data`.
pub fn new_float_array(data: &[f32]) -> Value {
    let bytes = data.iter().flat_map(|f| f.to_le_bytes()).collect();
    Value::obj(new_obj(Obj::Prim { size: 4, bytes: Mutex::new(bytes) }))
}

/// A Java `byte[]` holding `data` (for Java-side handlers).
pub fn new_byte_array(data: &[u8]) -> Value {
    Value::obj(new_obj(Obj::Prim { size: 1, bytes: Mutex::new(data.to_vec()) }))
}

// ── Natives, VM ─────────────────────────────────────────────────────────────

#[repr(C)]
struct NativeMethod {
    name: *const c_char,
    sig: *const c_char,
    func: *mut c_void,
}

fn natives() -> &'static Mutex<HashMap<String, usize>> {
    static N: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();
    N.get_or_init(Default::default)
}

/// A native method the engine registered with `RegisterNatives`
/// (`class` in slash form, e.g. `com/google/androidgamesdk/GameActivity`).
pub fn registered_native(class: &str, name: &str) -> Option<u64> {
    natives().lock().unwrap().get(&format!("{class}.{name}")).map(|p| *p as u64)
}

extern "C" fn register_natives(_e: Env, cls: JObj, m: *const NativeMethod, n: JInt) -> JInt {
    let c = class_of(cls);
    let mut list = vec![];
    for i in 0..n.max(0) as usize {
        let nm = unsafe { &*m.add(i) };
        list.push((cstr(nm.name), cstr(nm.sig)));
        natives().lock().unwrap().insert(format!("{c}.{}", cstr(nm.name)), nm.func as usize);
    }
    log(|| format!("RegisterNatives {c}: {} methods", list.len()));
    trace().lock().unwrap().natives.entry(c).or_default().extend(list);
    0
}

extern "C" fn get_java_vm(_e: Env, out: *mut JObj) -> JInt {
    unsafe { *out = vm() };
    0
}

extern "C" fn new_direct_byte_buffer(_e: Env, addr: *mut c_void, cap: i64) -> JObj {
    new_obj(Obj::Direct { addr: addr as usize, cap })
}

extern "C" fn get_direct_buffer_address(_e: Env, o: JObj) -> *mut c_void {
    match unsafe { obj(o) } {
        Some(Obj::Direct { addr, .. }) => *addr as *mut c_void,
        _ => std::ptr::null_mut(),
    }
}

extern "C" fn get_direct_buffer_capacity(_e: Env, o: JObj) -> i64 {
    match unsafe { obj(o) } {
        Some(Obj::Direct { cap, .. }) => *cap,
        _ => -1,
    }
}

/// The bytes of a direct buffer (for Java-side handlers).
pub fn direct_bytes(v: Value) -> Option<&'static [u8]> {
    match unsafe { obj(v.as_ptr()) } {
        Some(Obj::Direct { addr, cap }) if *addr != 0 && *cap >= 0 => Some(unsafe { std::slice::from_raw_parts(*addr as *const u8, *cap as usize) }),
        _ => None,
    }
}

extern "C" fn missing_slot(index: u32) -> u64 {
    let name = slot_names().get(index as usize).cloned().unwrap_or_else(|| format!("#{index}"));
    log(|| format!("{name} (not implemented → 0)"));
    *trace().lock().unwrap().missing.entry(name).or_default() += 1;
    0
}

/// Executable trampolines: `mov edi, index; movabs rax, missing_slot; jmp rax`.
fn trampolines(n: usize) -> Vec<usize> {
    const SZ: usize = 32;
    let len = (n * SZ).next_multiple_of(4096);
    let base = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANONYMOUS, -1, 0) } as *mut u8;
    assert!(base as isize != -1, "mmap for JNI trampolines");
    for i in 0..n {
        let mut code = [0xCCu8; SZ];
        code[0] = 0xBF;
        code[1..5].copy_from_slice(&(i as u32).to_le_bytes());
        code[5] = 0x48;
        code[6] = 0xB8;
        code[7..15].copy_from_slice(&(missing_slot as *const () as usize as u64).to_le_bytes());
        code[15] = 0xFF;
        code[16] = 0xE0;
        unsafe { std::ptr::copy_nonoverlapping(code.as_ptr(), base.add(i * SZ), SZ) };
    }
    unsafe { libc::mprotect(base as *mut c_void, len, libc::PROT_READ | libc::PROT_EXEC) };
    (0..n).map(|i| base as usize + i * SZ).collect()
}

struct Ptr(*mut c_void);
unsafe impl Send for Ptr {}
unsafe impl Sync for Ptr {}

/// This thread's `JNIEnv*`. Like Android, each thread gets its own JNIEnv
/// (all sharing one function table): the engine wraps a thread's env by
/// swapping in a patched copy of the table, and its hooks then call the
/// "real" function through another thread's env. One env for the whole
/// process made those hooks call themselves forever.
pub fn env() -> *mut c_void {
    thread_local! {
        static ENV: *mut c_void = Box::leak(Box::new(table())) as *mut *const usize as *mut c_void;
    }
    ENV.with(|e| *e)
}

/// The JNI function table every env starts out with.
fn table() -> *const usize {
    static E: OnceLock<Ptr> = OnceLock::new();
    E.get_or_init(|| {
        let names = slot_names();
        let mut table: Vec<usize> = trampolines(names.len());
        let f = |p: *const ()| p as usize;
        let mut set: Vec<(String, usize)> = [
            ("GetVersion", f(get_version as *const ())),
            ("FindClass", f(find_class as *const ())),
            ("GetSuperclass", f(null_ret as *const ())),
            ("IsAssignableFrom", f(true_int as *const ())),
            ("ExceptionOccurred", f(null_ret as *const ())),
            ("ExceptionDescribe", f(noop as *const ())),
            ("ExceptionClear", f(noop as *const ())),
            ("ExceptionCheck", f(zero_int as *const ())),
            ("PushLocalFrame", f(zero_int as *const ())),
            ("PopLocalFrame", f(pop_local_frame as *const ())),
            ("NewGlobalRef", f(same_ref as *const ())),
            ("NewLocalRef", f(same_ref as *const ())),
            ("NewWeakGlobalRef", f(same_ref as *const ())),
            ("DeleteGlobalRef", f(delete_ref as *const ())),
            ("DeleteLocalRef", f(delete_ref as *const ())),
            ("DeleteWeakGlobalRef", f(delete_ref as *const ())),
            ("IsSameObject", f(is_same as *const ())),
            ("EnsureLocalCapacity", f(zero_int as *const ())),
            ("MonitorEnter", f(zero_int as *const ())),
            ("MonitorExit", f(zero_int as *const ())),
            ("AllocObject", f(alloc_object as *const ())),
            ("NewObjectV", f(new_object_v as *const ())),
            ("NewObjectA", f(new_object_a as *const ())),
            ("GetObjectClass", f(get_object_class as *const ())),
            ("IsInstanceOf", f(is_instance_of as *const ())),
            ("GetMethodID", f(get_method_id as *const ())),
            ("GetStaticMethodID", f(get_static_method_id as *const ())),
            ("GetFieldID", f(get_field_id as *const ())),
            ("GetStaticFieldID", f(get_static_field_id as *const ())),
            ("NewStringUTF", f(new_string_utf as *const ())),
            ("GetStringUTFChars", f(get_string_utf_chars as *const ())),
            ("GetStringUTFLength", f(get_string_utf_length as *const ())),
            ("GetStringLength", f(get_string_length as *const ())),
            ("GetStringUTFRegion", f(get_string_utf_region as *const ())),
            ("ReleaseStringUTFChars", f(release_string_utf_chars as *const ())),
            ("GetArrayLength", f(get_array_length as *const ())),
            ("NewObjectArray", f(new_object_array_fn as *const ())),
            ("GetObjectArrayElement", f(get_object_array_element as *const ())),
            ("SetObjectArrayElement", f(set_object_array_element as *const ())),
            ("GetPrimitiveArrayCritical", f(get_prim_elements as *const ())),
            ("ReleasePrimitiveArrayCritical", f(release_prim_elements as *const ())),
            ("RegisterNatives", f(register_natives as *const ())),
            ("UnregisterNatives", f(zero_int as *const ())),
            ("GetJavaVM", f(get_java_vm as *const ())),
            ("NewDirectByteBuffer", f(new_direct_byte_buffer as *const ())),
            ("GetDirectBufferAddress", f(get_direct_buffer_address as *const ())),
            ("GetDirectBufferCapacity", f(get_direct_buffer_capacity as *const ())),
        ]
        .into_iter()
        .map(|(n, p)| (n.to_string(), p))
        .collect();
        // Method calls, by return kind.
        let types = ["Object", "Boolean", "Byte", "Char", "Short", "Int", "Long", "Float", "Double", "Void"];
        for t in types {
            let (v, a, sv, sa, nv, na) = match t {
                "Float" => (call_f32_v as *const (), call_f32_a as *const (), scall_f32_v as *const (), scall_f32_a as *const (), ncall_f32_v as *const (), ncall_f32_a as *const ()),
                "Double" => (call_f64_v as *const (), call_f64_a as *const (), scall_f64_v as *const (), scall_f64_a as *const (), ncall_f64_v as *const (), ncall_f64_a as *const ()),
                "Void" => (call_void_v as *const (), call_void_a as *const (), scall_void_v as *const (), scall_void_a as *const (), ncall_void_v as *const (), ncall_void_a as *const ()),
                _ => (call_int_v as *const (), call_int_a as *const (), scall_int_v as *const (), scall_int_a as *const (), ncall_int_v as *const (), ncall_int_a as *const ()),
            };
            set.push((format!("Call{t}MethodV"), f(v)));
            set.push((format!("Call{t}MethodA"), f(a)));
            set.push((format!("CallStatic{t}MethodV"), f(sv)));
            set.push((format!("CallStatic{t}MethodA"), f(sa)));
            set.push((format!("CallNonvirtual{t}MethodV"), f(nv)));
            set.push((format!("CallNonvirtual{t}MethodA"), f(na)));
        }
        // Fields, by kind.
        for t in &types[..9] {
            let (g, s, gs, ss) = match *t {
                "Float" => (get_f32_field as *const (), set_f32_field as *const (), get_static_f32_field as *const (), set_static_f32_field as *const ()),
                "Double" => (get_f64_field as *const (), set_f64_field as *const (), get_static_f64_field as *const (), set_static_f64_field as *const ()),
                _ => (get_int_field as *const (), set_int_field as *const (), get_static_int_field as *const (), set_static_int_field as *const ()),
            };
            set.push((format!("Get{t}Field"), f(g)));
            set.push((format!("Set{t}Field"), f(s)));
            set.push((format!("GetStatic{t}Field"), f(gs)));
            set.push((format!("SetStatic{t}Field"), f(ss)));
        }
        // Primitive arrays.
        for t in ["Boolean", "Byte", "Char", "Short", "Int", "Long", "Float", "Double"] {
            let new = match prim_size(t) {
                1 => new_prim_array::<1> as *const (),
                2 => new_prim_array::<2> as *const (),
                4 => new_prim_array::<4> as *const (),
                _ => new_prim_array::<8> as *const (),
            };
            set.push((format!("New{t}Array"), f(new)));
            set.push((format!("Get{t}ArrayElements"), f(get_prim_elements as *const ())));
            set.push((format!("Release{t}ArrayElements"), f(release_prim_elements as *const ())));
            set.push((format!("Get{t}ArrayRegion"), f(get_prim_region as *const ())));
            set.push((format!("Set{t}ArrayRegion"), f(set_prim_region as *const ())));
        }
        for (n, p) in set {
            table[slot(&n)] = p;
        }
        // Variadic forms: trampolines that forward each to slot + 1 (its V form).
        for (i, p) in crate::shim::jni_variadics() {
            if i < table.len() {
                table[i] = p;
            }
        }
        let table: &'static [usize] = Box::leak(table.into_boxed_slice());
        Ptr(table.as_ptr() as *mut c_void)
    })
    .0 as *const usize
}

extern "C" fn vm_get_env(_vm: *mut c_void, out: *mut JObj, version: JInt) -> JInt {
    log(|| format!("JavaVM::GetEnv version {version:#x}"));
    unsafe { *out = env() };
    0
}
extern "C" fn vm_attach(_vm: *mut c_void, out: *mut JObj, _args: *mut c_void) -> JInt {
    log(|| "JavaVM::AttachCurrentThread".into());
    unsafe { *out = env() };
    0
}
extern "C" fn vm_zero(_vm: *mut c_void) -> JInt {
    0
}

/// The process-wide `JavaVM*`.
pub fn vm() -> *mut c_void {
    static V: OnceLock<Ptr> = OnceLock::new();
    V.get_or_init(|| {
        let f = |p: *const ()| p as usize;
        let table: &'static [usize; 8] = Box::leak(Box::new([0, 0, 0, f(vm_zero as *const ()), f(vm_attach as *const ()), f(vm_zero as *const ()), f(vm_get_env as *const ()), f(vm_attach as *const ())]));
        let vm: &'static mut *const usize = Box::leak(Box::new(table.as_ptr()));
        Ptr(vm as *mut *const usize as *mut c_void)
    })
    .0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fnp<T>(i: usize) -> T {
        let e = env() as *mut *const usize;
        unsafe { std::mem::transmute_copy(&*(*e).add(i)) }
    }

    #[test]
    fn table_matches_the_spec() {
        let n = slot_names();
        assert_eq!(n.len(), 233);
        assert_eq!(n[6], "FindClass");
        assert_eq!(n[33], "GetMethodID");
        assert_eq!(n[63], "CallVoidMethodA");
        assert_eq!(n[94], "GetFieldID");
        assert_eq!(n[113], "GetStaticMethodID");
        assert_eq!(n[144], "GetStaticFieldID");
        assert_eq!(n[167], "NewStringUTF");
        assert_eq!(n[215], "RegisterNatives");
        assert_eq!(n[219], "GetJavaVM");
        assert_eq!(n[228], "ExceptionCheck");
        assert_eq!(n[232], "GetObjectRefType");
    }

    #[test]
    fn signatures_parse() {
        assert_eq!(parse_sig("()V"), (vec![], "V".into()));
        assert_eq!(parse_sig("(JZ[BLcom/x/Y;)V"), (vec!['J', 'Z', 'L', 'L'], "V".into()));
        assert_eq!(parse_sig("(IF[[ID)Ljava/lang/String;"), (vec!['I', 'F', 'L', 'D'], "Ljava/lang/String;".into()));
    }

    #[test]
    fn env_works_like_jni() {
        let e = env() as Env;
        let find: extern "C" fn(Env, *const c_char) -> JObj = fnp(6);
        let c = find(e, c"com/roblox/engine/jni/locale/NativeLocaleJavaInterface".as_ptr());
        assert_eq!(class_of(c), "com/roblox/engine/jni/locale/NativeLocaleJavaInterface");
        // Static String method through the variadic entry (C → V form → handler).
        let mid: extern "C" fn(Env, JObj, *const c_char, *const c_char) -> *mut c_void = fnp(113);
        let id = mid(e, c, c"getRobloxLocale".as_ptr(), c"()Ljava/lang/String;".as_ptr());
        let call_static_obj: unsafe extern "C" fn(Env, JObj, *mut c_void, ...) -> JObj = fnp(slot("CallStaticObjectMethod"));
        let s = unsafe { call_static_obj(e, c, id) };
        assert_eq!(Value::obj(s).as_str().as_deref(), Some("en_us"));
        // Arguments survive the variadic hop: a handler that adds them up.
        java::register("t/T", "add", "(IJDF)D", |c| Value::Float(c.args.iter().map(|a| a.as_f64()).sum()));
        let t = find(e, c"t/T".as_ptr());
        let id = mid(e, t, c"add".as_ptr(), c"(IJDF)D".as_ptr());
        let call_static_d: unsafe extern "C" fn(Env, JObj, *mut c_void, ...) -> f64 = fnp(slot("CallStaticDoubleMethod"));
        assert_eq!(unsafe { call_static_d(e, t, id, 2i32, 40i64, 0.5f64, 0.25f64) }, 42.75);
        // Fields remember what was set.
        let o = new_instance("t/T", &[]).as_ptr();
        let fid: extern "C" fn(Env, JObj, *const c_char, *const c_char) -> *mut c_void = fnp(94);
        let id = fid(e, t, c"count".as_ptr(), c"I".as_ptr());
        let set_int: extern "C" fn(Env, JObj, *mut c_void, i32) = fnp(slot("SetIntField"));
        let get_int: extern "C" fn(Env, JObj, *mut c_void) -> i32 = fnp(slot("GetIntField"));
        set_int(e, o, id, -7);
        assert_eq!(get_int(e, o, id), -7);
        // Byte arrays round-trip.
        let new_bytes: extern "C" fn(Env, JInt) -> JObj = fnp(slot("NewByteArray"));
        let set_region: extern "C" fn(Env, JObj, JInt, JInt, *const u8) = fnp(slot("SetByteArrayRegion"));
        let len: extern "C" fn(Env, JObj) -> JInt = fnp(slot("GetArrayLength"));
        let a = new_bytes(e, 4);
        set_region(e, a, 1, 2, [9u8, 8].as_ptr());
        assert_eq!(len(e, a), 4);
        let mut out = [0u8; 4];
        let get_region: extern "C" fn(Env, JObj, JInt, JInt, *mut u8) = fnp(slot("GetByteArrayRegion"));
        get_region(e, a, 0, 4, out.as_mut_ptr());
        assert_eq!(out, [0, 9, 8, 0]);
        // JavaVM::GetEnv hands back the same env.
        let v = vm() as *mut *const usize;
        let get_env: extern "C" fn(*mut c_void, *mut JObj, JInt) -> JInt = unsafe { std::mem::transmute(*(*v).add(6)) };
        let mut out = std::ptr::null_mut();
        assert_eq!(get_env(v as *mut c_void, &mut out, 0x10006), 0);
        assert_eq!(out, env());
    }
}
