//! Roblox web API client with the X-CSRF-TOKEN handshake.

use anyhow::Result;
use parking_lot::Mutex;
use reqwest::{Method, StatusCode, header::HeaderMap};
use serde::de::DeserializeOwned;
use std::collections::HashMap;
use std::sync::LazyLock;

pub const UA: &str = concat!("Ruvai/", env!("CARGO_PKG_VERSION"), " (+Roblox client)");

pub static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .user_agent(UA)
        .redirect(reqwest::redirect::Policy::none())
        .pool_idle_timeout(std::time::Duration::from_secs(90))
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .expect("http client")
});

/// Client for large downloads (no overall timeout).
pub static DOWNLOAD: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .user_agent(UA)
        .connect_timeout(std::time::Duration::from_secs(15))
        .build()
        .expect("http client")
});

static CSRF: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct RobloxError {
    pub message: String,
    pub status: u16,
    pub body: String,
}

#[derive(Default, Clone)]
pub struct Req<'a> {
    pub cookie: Option<&'a str>,
    pub body: Option<serde_json::Value>,
    pub headers: Vec<(&'static str, String)>,
}

impl<'a> Req<'a> {
    pub fn cookie(c: &'a str) -> Self {
        Self { cookie: Some(c), ..Default::default() }
    }
    pub fn anon() -> Self {
        Self::default()
    }
    pub fn json(mut self, v: serde_json::Value) -> Self {
        self.body = Some(v);
        self
    }
    pub fn header(mut self, k: &'static str, v: impl Into<String>) -> Self {
        self.headers.push((k, v.into()));
        self
    }
}

pub struct Response {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub text: String,
}

impl Response {
    pub fn ok(&self) -> bool {
        self.status.is_success()
    }
    pub fn header(&self, name: &str) -> Option<String> {
        self.headers.get(name).and_then(|v| v.to_str().ok()).map(str::to_string)
    }
    pub fn json<T: DeserializeOwned>(&self) -> Result<T> {
        Ok(serde_json::from_str(if self.text.is_empty() { "{}" } else { &self.text })?)
    }
    /// The .ROBLOSECURITY value from Set-Cookie, if any.
    pub fn roblosecurity(&self) -> Option<String> {
        self.headers.get_all("set-cookie").iter().find_map(|h| {
            let s = h.to_str().ok()?;
            let rest = s.strip_prefix(".ROBLOSECURITY=")?;
            let v = rest.split(';').next()?;
            (!v.is_empty()).then(|| v.to_string())
        })
    }
}

/// Send a request. Non-GET requests retry once with the CSRF token Roblox
/// returns on the first 403.
pub async fn request(method: Method, url: &str, req: Req<'_>) -> Result<Response> {
    let key = req.cookie.unwrap_or("").to_string();
    for attempt in 0..2 {
        let mut b = CLIENT.request(method.clone(), url).header("Accept", "application/json");
        if let Some(c) = req.cookie {
            b = b.header("Cookie", format!(".ROBLOSECURITY={c}"));
        }
        for (k, v) in &req.headers {
            b = b.header(*k, v);
        }
        if method != Method::GET {
            if let Some(t) = CSRF.lock().get(&key) {
                b = b.header("X-CSRF-TOKEN", t);
            }
        }
        if let Some(body) = &req.body {
            b = b.json(body);
        } else if method != Method::GET {
            b = b.header("Content-Length", "0");
        }
        let res = b.send().await?;
        let status = res.status();
        let headers = res.headers().clone();
        if method != Method::GET && status == StatusCode::FORBIDDEN && attempt == 0 {
            if let Some(t) = headers.get("x-csrf-token").and_then(|v| v.to_str().ok()) {
                CSRF.lock().insert(key.clone(), t.to_string());
                continue;
            }
        }
        let text = res.text().await.unwrap_or_default();
        return Ok(Response { status, headers, text });
    }
    unreachable!()
}

fn error_of(res: &Response) -> RobloxError {
    let mut message = format!("Roblox returned {}", res.status.as_u16());
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(&res.text) {
        if let Some(m) = v["errors"][0]["message"].as_str().filter(|m| !m.is_empty()) {
            message = m.to_string();
        }
    }
    if res.status == StatusCode::UNAUTHORIZED {
        message = "This account was signed out. Sign it in again.".into();
    } else if res.status == StatusCode::TOO_MANY_REQUESTS {
        message = "Roblox is rate limiting requests. Wait a moment and try again.".into();
    }
    RobloxError { message, status: res.status.as_u16(), body: res.text.clone() }
}

pub async fn json<T: DeserializeOwned>(method: Method, url: &str, req: Req<'_>) -> Result<T> {
    let res = request(method, url, req).await?;
    if !res.ok() {
        return Err(error_of(&res).into());
    }
    res.json()
}

pub async fn get<T: DeserializeOwned>(url: impl Into<String>, cookie: Option<&str>) -> Result<T> {
    let url: String = url.into();
    json(Method::GET, &url, Req { cookie, ..Default::default() }).await
}

pub async fn post<T: DeserializeOwned>(url: impl Into<String>, cookie: Option<&str>, body: serde_json::Value) -> Result<T> {
    let url: String = url.into();
    json(Method::POST, &url, Req { cookie, body: Some(body), ..Default::default() }).await
}

/// POST and only check the status.
pub async fn post_ok(url: &str, cookie: Option<&str>, body: Option<serde_json::Value>) -> Result<()> {
    let res = request(Method::POST, url, Req { cookie, body, ..Default::default() }).await?;
    if !res.ok() {
        return Err(error_of(&res).into());
    }
    Ok(())
}

pub fn status_of(err: &anyhow::Error) -> Option<u16> {
    err.downcast_ref::<RobloxError>().map(|e| e.status)
}

/// Accepts a raw cookie, a "Cookie:" header or a pasted Set-Cookie line.
pub fn normalize_cookie(input: &str) -> String {
    let mut v = input.trim().trim_matches('"').to_string();
    if let Some(i) = v.find(".ROBLOSECURITY=") {
        v = v[i + ".ROBLOSECURITY=".len()..].split([';', ' ', '\n', '\t']).next().unwrap_or("").to_string();
    }
    v.trim().to_string()
}

pub fn enc(s: &str) -> String {
    url::form_urlencoded::byte_serialize(s.as_bytes()).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn cookie_forms() {
        assert_eq!(super::normalize_cookie(" abc "), "abc");
        assert_eq!(super::normalize_cookie(".ROBLOSECURITY=_|WARN|xyz; path=/"), "_|WARN|xyz");
        assert_eq!(super::normalize_cookie("Cookie: a=b; .ROBLOSECURITY=tok"), "tok");
    }
}
