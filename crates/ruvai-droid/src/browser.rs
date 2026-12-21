//! A browser window for [`crate::webview`] pages (the sign-in challenge and
//! other web pages the app opens), from the host's WebKitGTK (4.1, GTK 3),
//! opened at run time like libX11.
//!
//! It stands in for the app's Android WebView (`zh.b` / `gk.d`):
//! - pages get `window.__globalRobloxAndroidBridge__.executeRoblox(json)` in
//!   every frame, as `addJavascriptInterface` gives them; calls go to the
//!   engine (`WebViewProtocol.signalJavascriptCallback`);
//! - JavaScript the engine sends (`MemStorage` key
//!   `BrowserService.ExecuteJavaScript`) runs in the page, held back until
//!   the page has loaded, as the app does;
//! - the user agent is the app's own format (`og.k0.e`), with the same
//!   honest device details the runtime reports elsewhere;
//! - links are followed only to domains the engine's
//!   `DomainAllowListChecker.isKnownTrustedDomain` trusts;
//! - closing the window tells the engine (`handleWindowClose`).
//!
//! The person sees and answers whatever the page asks; nothing here fills in
//! or skips a challenge.
//!
//! GTK runs on the runtime's main thread: [`pump`] is called from its loop.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::sync::{Mutex, OnceLock};

type P = *mut c_void;

macro_rules! api {
    ($($name:ident : fn($($a:ty),*) $(-> $r:ty)?;)*) => {
        #[allow(non_snake_case)]
        struct Api { $($name: unsafe extern "C" fn($($a),*) $(-> $r)?,)* }
        fn load(handles: &[P]) -> Option<Api> {
            Some(Api { $($name: unsafe {
                let sym = CString::new(stringify!($name)).ok()?;
                let p = handles.iter().map(|h| libc::dlsym(*h, sym.as_ptr())).find(|p| !p.is_null())?;
                std::mem::transmute::<P, unsafe extern "C" fn($($a),*) $(-> $r)?>(p)
            },)* })
        }
    };
}

api! {
    gtk_init_check: fn(*mut c_int, *mut *mut *mut c_char) -> c_int;
    gtk_window_new: fn(c_int) -> P;
    gtk_window_set_title: fn(P, *const c_char);
    gtk_window_set_default_size: fn(P, c_int, c_int);
    gtk_container_add: fn(P, P);
    gtk_widget_show_all: fn(P);
    gtk_widget_hide: fn(P);
    gtk_widget_destroy: fn(P);
    g_signal_connect_data: fn(P, *const c_char, P, P, P, c_int) -> u64;
    g_main_context_iteration: fn(P, c_int) -> c_int;
    g_free: fn(P);
    webkit_user_content_manager_new: fn() -> P;
    webkit_user_content_manager_register_script_message_handler: fn(P, *const c_char) -> c_int;
    webkit_user_content_manager_add_script: fn(P, P);
    webkit_user_script_new: fn(*const c_char, c_int, c_int, P, P) -> P;
    webkit_web_view_new_with_user_content_manager: fn(P) -> P;
    webkit_web_view_get_settings: fn(P) -> P;
    webkit_settings_set_user_agent: fn(P, *const c_char);
    webkit_web_view_load_uri: fn(P, *const c_char);
    webkit_web_view_get_uri: fn(P) -> *const c_char;
    webkit_web_view_evaluate_javascript: fn(P, *const c_char, isize, *const c_char, *const c_char, P, P, P);
    webkit_javascript_result_get_js_value: fn(P) -> P;
    jsc_value_to_string: fn(P) -> *mut c_char;
    webkit_navigation_policy_decision_get_navigation_action: fn(P) -> P;
    webkit_navigation_action_get_request: fn(P) -> P;
    webkit_uri_request_get_uri: fn(P) -> *const c_char;
    webkit_policy_decision_ignore: fn(P);
    webkit_policy_decision_use: fn(P);
}

fn api() -> Option<&'static Api> {
    static A: OnceLock<Option<Api>> = OnceLock::new();
    A.get_or_init(|| {
        let libs = [c"libwebkit2gtk-4.1.so.0", c"libjavascriptcoregtk-4.1.so.0", c"libgtk-3.so.0", c"libgobject-2.0.so.0", c"libglib-2.0.so.0"];
        let handles: Vec<P> = libs.iter().map(|l| unsafe { libc::dlopen(l.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) }).collect();
        if handles.iter().any(|h| h.is_null()) {
            return None;
        }
        load(&handles)
    })
    .as_ref()
}

/// Whether a browser window can be shown (WebKitGTK is installed).
pub fn available() -> bool {
    api().is_some()
}

/// The open window. GTK objects belong to the main thread; the pointers are
/// only touched there.
struct Window {
    window: usize,
    view: usize,
    loaded: bool,
}

static WINDOW: Mutex<Option<Window>> = Mutex::new(None);
/// Whether GTK has been set up (the first window opened).
static GTK_READY: OnceLock<bool> = OnceLock::new();
/// JavaScript from the engine, waiting for the page (or the main thread).
static PENDING_JS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The bridge pages expect, as `addJavascriptInterface` would provide it.
const BRIDGE: &CStr = c"window.__globalRobloxAndroidBridge__ = { executeRoblox: function (s) { window.webkit.messageHandlers.ruvaiBridge.postMessage(String(s)); } };";

fn trace() -> bool {
    std::env::var_os("RUVAI_TRACE_WEBVIEW").is_some()
}

/// The app's web user agent (`og.k0.e`), with the runtime's device details.
pub fn user_agent() -> String {
    let (w, h) = crate::startup::SCREEN_PX;
    let dpi = crate::startup::DENSITY_DPI;
    let d = crate::startup::DENSITY;
    let mb = unsafe { libc::sysconf(libc::_SC_PHYS_PAGES) as i64 * libc::sysconf(libc::_SC_PAGESIZE) as i64 / (1 << 20) };
    let v = crate::jni::java::app_version();
    format!(
        "Mozilla/5.0 ({mb}MB; {w}x{h}; {dpi}x{dpi}; {}x{}; Ruvai; {}) AppleWebKit/537.36 (KHTML, like Gecko)  ROBLOX Android App {v} Phone Hybrid()  GooglePlayStore RobloxApp/{v} (GlobalDist; GooglePlayStore)",
        (w as f64 / d) as i32,
        (h as f64 / d) as i32,
        crate::startup::ANDROID_RELEASE,
    )
}

unsafe extern "C" fn on_script_message(_ucm: P, result: P, _ud: P) {
    let Some(a) = api() else { return };
    let value = unsafe { (a.webkit_javascript_result_get_js_value)(result) };
    let s = unsafe { (a.jsc_value_to_string)(value) };
    if s.is_null() {
        return;
    }
    let json = unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned();
    unsafe { (a.g_free)(s as P) };
    if trace() {
        eprintln!("[browser] page → engine: {json}");
    }
    crate::webview::javascript_callback(&json);
}

/// WebKitLoadEvent: WEBKIT_LOAD_FINISHED.
const LOAD_FINISHED: c_int = 3;

unsafe extern "C" fn on_load_changed(_view: P, event: c_int, _ud: P) {
    if event == LOAD_FINISHED {
        if let Some(w) = WINDOW.lock().unwrap().as_mut() {
            w.loaded = true;
        }
    }
}

/// WebKitPolicyDecisionType.
const NAVIGATION_ACTION: c_int = 0;
const NEW_WINDOW_ACTION: c_int = 1;

unsafe extern "C" fn on_decide_policy(view: P, decision: P, kind: c_int, _ud: P) -> c_int {
    let Some(a) = api() else { return 0 };
    if kind != NAVIGATION_ACTION && kind != NEW_WINDOW_ACTION {
        return 0; // responses: WebKit's default
    }
    let target = unsafe {
        let action = (a.webkit_navigation_policy_decision_get_navigation_action)(decision);
        let req = (a.webkit_navigation_action_get_request)(action);
        let u = (a.webkit_uri_request_get_uri)(req);
        if u.is_null() { String::new() } else { CStr::from_ptr(u).to_string_lossy().into_owned() }
    };
    let context = unsafe {
        let u = (a.webkit_web_view_get_uri)(view);
        if u.is_null() { String::new() } else { CStr::from_ptr(u).to_string_lossy().into_owned() }
    };
    let trusted = target.starts_with("about:") || target.starts_with("data:") || crate::webview::is_trusted(&target, &context);
    if trace() {
        eprintln!("[browser] {} {target} (from {context}): {}", if kind == NEW_WINDOW_ACTION { "new window" } else { "navigate" }, if trusted { "allowed" } else { "blocked" });
    }
    unsafe {
        if trusted && kind == NAVIGATION_ACTION {
            (a.webkit_policy_decision_use)(decision);
        } else {
            (a.webkit_policy_decision_ignore)(decision);
        }
    }
    1
}

unsafe extern "C" fn on_delete(_win: P, _event: P, _ud: P) -> c_int {
    // Closed by the person: tell the engine; it answers with closeWindow.
    if let Some(a) = api() {
        if let Some(w) = WINDOW.lock().unwrap().take() {
            unsafe { (a.gtk_widget_destroy)(w.window as P) };
        }
    }
    crate::webview::window_closed();
    1
}

fn connect(a: &Api, obj: P, signal: &CStr, f: usize) {
    unsafe { (a.g_signal_connect_data)(obj, signal.as_ptr(), f as P, std::ptr::null_mut(), std::ptr::null_mut(), 0) };
}

/// Open a window on `url` (replacing any open one).
pub fn open(url: &str, title: &str, visible: bool) -> bool {
    let Some(a) = api() else { return false };
    if !*GTK_READY.get_or_init(|| unsafe { (a.gtk_init_check)(std::ptr::null_mut(), std::ptr::null_mut()) != 0 }) {
        return false;
    }
    close();
    let (Ok(url_c), Ok(title_c), Ok(ua)) = (CString::new(url), CString::new(if title.is_empty() { "Roblox" } else { title }), CString::new(user_agent())) else { return false };
    unsafe {
        let ucm = (a.webkit_user_content_manager_new)();
        (a.webkit_user_content_manager_register_script_message_handler)(ucm, c"ruvaiBridge".as_ptr());
        connect(a, ucm, c"script-message-received::ruvaiBridge", on_script_message as *const () as usize);
        // All frames, at document start (WEBKIT_USER_CONTENT_INJECT_ALL_FRAMES,
        // WEBKIT_USER_SCRIPT_INJECT_AT_DOCUMENT_START).
        let script = (a.webkit_user_script_new)(BRIDGE.as_ptr(), 0, 0, std::ptr::null_mut(), std::ptr::null_mut());
        (a.webkit_user_content_manager_add_script)(ucm, script);
        let view = (a.webkit_web_view_new_with_user_content_manager)(ucm);
        (a.webkit_settings_set_user_agent)((a.webkit_web_view_get_settings)(view), ua.as_ptr());
        connect(a, view, c"load-changed", on_load_changed as *const () as usize);
        connect(a, view, c"decide-policy", on_decide_policy as *const () as usize);
        let window = (a.gtk_window_new)(0);
        (a.gtk_window_set_title)(window, title_c.as_ptr());
        (a.gtk_window_set_default_size)(window, 480, 720);
        (a.gtk_container_add)(window, view);
        connect(a, window, c"delete-event", on_delete as *const () as usize);
        (a.webkit_web_view_load_uri)(view, url_c.as_ptr());
        if visible {
            (a.gtk_widget_show_all)(window);
        }
        *WINDOW.lock().unwrap() = Some(Window { window: window as usize, view: view as usize, loaded: false });
    }
    true
}

/// Show or hide the window (`mutateWindow`).
pub fn set_visible(visible: bool) {
    let Some(a) = api() else { return };
    if let Some(w) = WINDOW.lock().unwrap().as_ref() {
        unsafe {
            if visible { (a.gtk_widget_show_all)(w.window as P) } else { (a.gtk_widget_hide)(w.window as P) }
        }
    }
}

/// Close the window, if open (`closeWindow`). Whether one was open.
pub fn close() -> bool {
    let Some(a) = api() else { return false };
    let closed = WINDOW.lock().unwrap().take();
    if let Some(w) = &closed {
        unsafe { (a.gtk_widget_destroy)(w.window as P) };
    }
    PENDING_JS.lock().unwrap().clear();
    closed.is_some()
}

/// JavaScript for the page (from any thread).
pub fn execute(js: &str) {
    PENDING_JS.lock().unwrap().push(js.to_owned());
}

pub fn is_open() -> bool {
    WINDOW.lock().unwrap().is_some()
}

/// Run GTK's pending work and deliver the engine's JavaScript; main thread.
/// GTK keeps running once set up, with no window open too: a destroyed
/// window only leaves the screen when GTK gets to process it.
pub fn pump() {
    let Some(a) = api() else { return };
    if GTK_READY.get() != Some(&true) {
        return;
    }
    let open = WINDOW.lock().unwrap().as_ref().map(|w| (w.view, w.loaded));
    if let Some((view, true)) = open {
        let scripts = std::mem::take(&mut *PENDING_JS.lock().unwrap());
        for js in scripts {
            if trace() {
                eprintln!("[browser] engine → page: {}", js.chars().take(300).collect::<String>());
            }
            if let Ok(c) = CString::new(js) {
                unsafe { (a.webkit_web_view_evaluate_javascript)(view as P, c.as_ptr(), -1, std::ptr::null(), std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) };
            }
        }
    }
    for _ in 0..50 {
        if unsafe { (a.g_main_context_iteration)(std::ptr::null_mut(), 0) } == 0 {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn user_agent_is_the_apps_format_with_our_device() {
        let ua = super::user_agent();
        assert!(ua.starts_with("Mozilla/5.0 ("), "{ua}");
        assert!(ua.contains("; Ruvai; "), "{ua}");
        assert!(ua.contains(" ROBLOX Android App ") && ua.contains(" Phone Hybrid() "), "{ua}");
    }
}
