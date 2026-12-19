//! Signing accounts in, and the one-time launch tickets the client redeems.

use crate::http::{self, Req, normalize_cookie};
use anyhow::{Result, anyhow, bail};
use reqwest::Method;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RobloxUser {
    pub user_id: u64,
    pub username: String,
    pub display_name: String,
}

/// Check a cookie and return the account it belongs to.
pub async fn validate_cookie(raw: &str) -> Result<RobloxUser> {
    let cookie = normalize_cookie(raw);
    if cookie.is_empty() {
        bail!("That cookie is empty.");
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Me {
        id: u64,
        name: String,
        display_name: String,
    }
    let me: Me = http::get("https://users.roblox.com/v1/users/authenticated", Some(&cookie))
        .await
        .map_err(|e| if http::status_of(&e) == Some(401) { anyhow!("That cookie is expired or invalid.") } else { e })?;
    Ok(RobloxUser { user_id: me.id, username: me.name, display_name: me.display_name })
}

/// Validate a cookie and save it as an account.
pub async fn add_account(raw: &str) -> Result<(crate::accounts::Account, bool)> {
    let cookie = normalize_cookie(raw);
    let user = validate_cookie(&cookie).await?;
    Ok(crate::accounts::ACCOUNTS.upsert(user.user_id, &user.username, &user.display_name, &cookie))
}

// ── Quick Login ─────────────────────────────────────────────────────────────
// Roblox's official cross-device sign-in:
//  1. auth-token-service/v1/login/create → short code + private key
//  2. the user enters the code on a signed-in device and confirms
//  3. login/status goes Created → UserLinked → Validated
//  4. auth.roblox.com/v2/login with ctype "AuthToken" returns the cookie
// If Roblox asks for a challenge (captcha etc.) at step 4, Ruvai stops and
// tells the user; it never tries to solve or bypass it.

#[derive(Clone, Debug)]
pub struct QuickLogin {
    pub code: String,
    private_key: String,
    pub expires_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum QuickLoginStatus {
    Pending,
    Linked(Option<String>),
    Validated,
    Cancelled,
    Expired,
}

pub async fn quick_login_create() -> Result<QuickLogin> {
    let res = http::request(
        Method::POST,
        "https://apis.roblox.com/auth-token-service/v1/login/create",
        Req::anon().json(serde_json::json!({})),
    )
    .await?;
    if !res.ok() {
        bail!("Roblox couldn't start Quick Login (status {}).", res.status.as_u16());
    }
    let v: serde_json::Value = res.json()?;
    let code = v["code"].as_str().ok_or_else(|| anyhow!("Unexpected Quick Login answer from Roblox."))?;
    let key = v["privateKey"].as_str().ok_or_else(|| anyhow!("Unexpected Quick Login answer from Roblox."))?;
    Ok(QuickLogin {
        code: code.into(),
        private_key: key.into(),
        expires_at: v["expirationTime"].as_str().map(str::to_string),
    })
}

pub async fn quick_login_status(s: &QuickLogin) -> Result<QuickLoginStatus> {
    let res = http::request(
        Method::POST,
        "https://apis.roblox.com/auth-token-service/v1/login/status",
        Req::anon().json(serde_json::json!({ "code": s.code, "privateKey": s.private_key })),
    )
    .await?;
    if res.status.as_u16() == 400 {
        return Ok(QuickLoginStatus::Expired);
    }
    if !res.ok() {
        bail!("Roblox returned status {} while checking Quick Login.", res.status.as_u16());
    }
    let v: serde_json::Value = res.json().unwrap_or_default();
    Ok(match v["status"].as_str().unwrap_or("") {
        "Validated" => QuickLoginStatus::Validated,
        "UserLinked" => QuickLoginStatus::Linked(
            v["accountName"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string),
        ),
        "Cancelled" => QuickLoginStatus::Cancelled,
        "CodeInvalid" | "Expired" => QuickLoginStatus::Expired,
        _ => QuickLoginStatus::Pending,
    })
}

pub async fn quick_login_redeem(s: &QuickLogin) -> Result<String> {
    let res = http::request(
        Method::POST,
        "https://auth.roblox.com/v2/login",
        Req::anon().json(serde_json::json!({ "ctype": "AuthToken", "cvalue": s.code, "password": s.private_key })),
    )
    .await?;
    if let Some(c) = res.roblosecurity() {
        return Ok(c);
    }
    if res.header("rblx-challenge-id").is_some() || res.header("rblx-challenge-type").is_some() {
        bail!(
            "Roblox asked for an extra check (like a CAPTCHA) to finish this sign-in. \
             Sign in on roblox.com in your browser and paste the cookie instead."
        );
    }
    bail!("Roblox didn't finish the sign-in (status {}). Get a new code and try again.", res.status.as_u16())
}

// ── Launch ticket ───────────────────────────────────────────────────────────

/// One-time ticket the Roblox client redeems to sign in.
pub async fn auth_ticket(cookie: &str) -> Result<String> {
    let res = http::request(
        Method::POST,
        "https://auth.roblox.com/v1/authentication-ticket/",
        Req::cookie(cookie)
            .json(serde_json::json!({}))
            .header("Referer", "https://www.roblox.com/")
            .header("Origin", "https://www.roblox.com")
            .header("RBXAuthenticationNegotiation", "1"),
    )
    .await?;
    match res.header("rbx-authentication-ticket") {
        Some(t) => Ok(t),
        None if res.status.as_u16() == 401 => bail!("This account was signed out. Sign it in again."),
        None => bail!("Couldn't get a launch ticket from Roblox (status {}).", res.status.as_u16()),
    }
}

/// Is a saved session still signed in? None = couldn't tell (offline).
pub async fn session_valid(cookie: &str) -> Option<bool> {
    match http::request(Method::GET, "https://users.roblox.com/v1/users/authenticated", Req::cookie(cookie)).await {
        Ok(r) if r.ok() => Some(true),
        Ok(r) if r.status.as_u16() == 401 => Some(false),
        _ => None,
    }
}

/// Sign out every other session of an account and swap in the fresh cookie
/// Roblox returns ("refresh cookie").
pub async fn refresh_cookie(cookie: &str) -> Result<String> {
    let res = http::request(
        Method::POST,
        "https://auth.roblox.com/v2/logoutfromallsessionsandreauthenticate",
        Req::cookie(cookie).json(serde_json::json!({})),
    )
    .await?;
    res.roblosecurity().ok_or_else(|| anyhow!("Roblox didn't return a new session (status {}).", res.status.as_u16()))
}
