//! The app's `WebViewProtocol`: web pages the Lua app opens in a native
//! window, such as the sign-in challenge.
//!
//! On a phone, `com.roblox.protocols.webview.WebViewProtocol` (Java) answers
//! the protocol's `isAvailable` request and subscribes to its `openWindow`,
//! `mutateWindow` and `closeWindow` messages on the app's message bus; it
//! shows the URL in an Android WebView whose pages reach the app through a
//! `__globalRobloxAndroidBridge__.executeRoblox(json)` JavaScript object, and
//! hands those calls to the engine with `signalJavascriptCallback(json)`.
//! When the person closes the window it publishes `handleWindowClose`.
//!
//! Here the protocol side talks to the engine the same way; the window is
//! [`crate::browser`].

use std::sync::{Mutex, OnceLock};

use crate::jni::{self, new_class, new_instance, new_string, Value};
use crate::startup::{call, s};

const PROTOCOL: &str = "com/roblox/protocols/webview/WebViewProtocol";
const BUS: &str = "com/roblox/universalapp/messagebus/MessageBus";
const RAW_CALLBACK: &str = "com/roblox/universalapp/messagebus/RawCallback";
const REQUEST_HANDLER: &str = "com/roblox/universalapp/messagebus/RequestHandlerRaw";

/// The protocol's names and JSON keys, as the engine defines them.
#[derive(Debug, Clone)]
pub struct Names {
    pub protocol: String,
    pub open_window: String,
    pub mutate_window: String,
    pub close_window: String,
    pub handle_window_close: String,
    pub is_available: String,
    pub available_key: String,
    pub url_key: String,
    pub title_key: String,
    pub is_visible_key: String,
    pub window_type_key: String,
}

static NAMES: OnceLock<Names> = OnceLock::new();

/// What the engine asked for, in order, for the main loop to act on.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    Open { url: String, title: String, visible: bool, window_type: String },
    Mutate { visible: Option<bool> },
    Close,
}

static REQUESTS: Mutex<Vec<Request>> = Mutex::new(Vec::new());

/// Requests waiting for the main loop.
pub fn take_requests() -> Vec<Request> {
    std::mem::take(&mut *REQUESTS.lock().unwrap())
}

pub(crate) fn string_of(r: Option<u64>) -> String {
    r.and_then(|p| Value::obj(p as jni::JObj).as_str()).unwrap_or_default()
}

fn name(method: &str) -> String {
    string_of(call(PROTOCOL, method, new_class(PROTOCOL), &[]))
}

fn message_id(protocol: &str, method: &str) -> String {
    string_of(call(BUS, "getMessageId", new_class(BUS), &[s(protocol), s(method)]))
}

/// A request, from a message's JSON, given the protocol's keys.
pub fn parse(names: &Names, tag: &str, json: &str) -> Option<Request> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let str_of = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_owned);
    let bool_of = |k: &str| v.get(k).and_then(|x| x.as_bool());
    match tag {
        "open" => Some(Request::Open {
            url: str_of(&names.url_key)?,
            title: str_of(&names.title_key).unwrap_or_default(),
            visible: bool_of(&names.is_visible_key).unwrap_or(true),
            window_type: str_of(&names.window_type_key).unwrap_or_default(),
        }),
        "mutate" => Some(Request::Mutate { visible: bool_of(&names.is_visible_key) }),
        "close" => Some(Request::Close),
        _ => None,
    }
}

/// Set the protocol up as the app does when it starts (after the engine
/// has initialised its message bus).
pub fn register() {
    if NAMES.get().is_some() {
        return;
    }
    let names = Names {
        protocol: name("getProtocolName"),
        open_window: name("getOpenWindowId"),
        mutate_window: name("getMutateWindowId"),
        close_window: name("getCloseWindowId"),
        handle_window_close: name("getHandleWindowCloseId"),
        is_available: name("getIsAvailableId"),
        available_key: name("getAvailableKey"),
        url_key: name("getUrlKey"),
        title_key: name("getTitleKey"),
        is_visible_key: name("getIsVisibleKey"),
        window_type_key: name("getWindowTypeKey"),
    };
    if names.protocol.is_empty() {
        crate::startup::milestone("webview protocol: engine gave no names");
        return;
    }
    if std::env::var_os("RUVAI_TRACE_WEBVIEW").is_some() {
        eprintln!("[webview] {names:?}");
    }
    let _ = NAMES.set(names.clone());

    // The handles subscriptions return (`messagebus.Connection`,
    // `memstorage.Connection`): kept, never used.
    for class in ["com/roblox/universalapp/messagebus/Connection", "com/roblox/engine/jni/memstorage/Connection"] {
        jni::java::register(class, "<init>", "(J)V", |c| {
            if let Some(this) = c.this {
                jni::set_field(this, "ref", c.args.first().copied().unwrap_or(Value::Int(0)));
            }
            Value::Void
        });
    }

    jni::java::register(RAW_CALLBACK, "run", "(Ljava/lang/String;)V", |c| {
        let tag = c.this.and_then(|t| jni::field(t, "tag")).and_then(|v| v.as_str()).unwrap_or_default();
        let json = c.args.first().and_then(|v| v.as_str()).unwrap_or_default();
        if std::env::var_os("RUVAI_TRACE_WEBVIEW").is_some() {
            eprintln!("[webview] {tag}: {json}");
        }
        if let Some(r) = NAMES.get().and_then(|n| parse(n, &tag, &json)) {
            REQUESTS.lock().unwrap().push(r);
        }
        Value::Void
    });
    jni::java::register(REQUEST_HANDLER, "run", "(Ljava/lang/String;)Ljava/lang/String;", |_| {
        // isAvailable: yes, when a window can be shown.
        let key = NAMES.get().map(|n| n.available_key.clone()).unwrap_or_default();
        let ok = crate::browser::available();
        new_string(&serde_json::json!({ key: ok }).to_string())
    });

    let bus = new_instance(BUS, &[]);
    let handler = new_instance(REQUEST_HANDLER, &[("tag", new_string("available"))]);
    call(BUS, "setRequestHandlerRaw", bus, &[s(&names.protocol), s(&names.is_available), handler.as_ptr() as u64]);
    for (tag, method) in [("open", &names.open_window), ("mutate", &names.mutate_window), ("close", &names.close_window)] {
        let cb = new_instance(RAW_CALLBACK, &[("tag", new_string(tag))]);
        let id = message_id(&names.protocol, method);
        call(BUS, "doSubscribeRaw", bus, &[s(&id), cb.as_ptr() as u64, 0]);
    }
    call(PROTOCOL, "initializeAndroidWebViewProtocol", new_class(PROTOCOL), &[]);

    // JavaScript the engine wants run in the page (`zh.b.d()`).
    const MEM: &str = "com/roblox/engine/jni/memstorage/MemStorage";
    const MEM_CALLBACK: &str = "com/roblox/engine/jni/memstorage/Callback";
    jni::java::register(MEM_CALLBACK, "onItemSet", "(Ljava/lang/String;)V", |c| {
        if let Some(js) = c.args.first().and_then(|v| v.as_str()) {
            crate::browser::execute(&js);
        }
        Value::Void
    });
    let cb = new_instance(MEM_CALLBACK, &[]);
    call(MEM, "bind", new_class(MEM), &[s("BrowserService.ExecuteJavaScript"), cb.as_ptr() as u64]);
    crate::startup::milestone("webview protocol registered");
}

/// Whether the engine trusts `target` (navigated to from `context`): the
/// app's `DomainAllowListChecker.isKnownTrustedDomain`.
pub fn is_trusted(target: &str, context: &str) -> bool {
    const CHECKER: &str = "com/roblox/protocols/webview/DomainAllowListChecker";
    call(CHECKER, "isKnownTrustedDomain", new_instance(CHECKER, &[]), &[s(target), s(context)]).map(|r| r & 0xff != 0).unwrap_or(false)
}

/// A page called `__globalRobloxAndroidBridge__.executeRoblox(json)`.
pub fn javascript_callback(json: &str) {
    call(PROTOCOL, "signalJavascriptCallback", new_class(PROTOCOL), &[s(json)]);
}

/// The person closed the window (`WebViewProtocol.n()`).
pub fn window_closed() {
    let Some(n) = NAMES.get() else { return };
    let id = message_id(&n.protocol, &n.handle_window_close);
    call(BUS, "publishRaw", new_instance(BUS, &[]), &[s(&id), s("{}")]);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names() -> Names {
        let k = |s: &str| s.to_string();
        Names {
            protocol: k("WebView"),
            open_window: k("openWindow"),
            mutate_window: k("mutateWindow"),
            close_window: k("closeWindow"),
            handle_window_close: k("handleWindowClose"),
            is_available: k("isAvailable"),
            available_key: k("available"),
            url_key: k("url"),
            title_key: k("title"),
            is_visible_key: k("isVisible"),
            window_type_key: k("windowType"),
        }
    }

    #[test]
    fn messages_become_requests() {
        let n = names();
        assert_eq!(
            parse(&n, "open", r#"{"url":"https://www.roblox.com/x","title":"T","isVisible":false,"windowType":"Challenge"}"#),
            Some(Request::Open { url: "https://www.roblox.com/x".into(), title: "T".into(), visible: false, window_type: "Challenge".into() })
        );
        assert_eq!(parse(&n, "open", r#"{"title":"no url"}"#), None);
        assert_eq!(parse(&n, "mutate", r#"{"isVisible":true}"#), Some(Request::Mutate { visible: Some(true) }));
        assert_eq!(parse(&n, "close", "{}"), Some(Request::Close));
    }
}
