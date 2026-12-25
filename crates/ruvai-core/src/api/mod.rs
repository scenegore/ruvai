//! Roblox web APIs used by Ruvai's pages. Calls that need an account use the
//! active account (or an explicit one where it matters, e.g. account health).

pub mod avatar;
pub mod economy;
pub mod games;
pub mod social;

use crate::accounts::ACCOUNTS;
use crate::http;
use anyhow::{Result, anyhow};
use parking_lot::Mutex;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::LazyLock;

pub static SESSION_ID: LazyLock<String> = LazyLock::new(|| uuid::Uuid::new_v4().to_string());

tokio::task_local! {
    static ACTING: u64;
}

/// Run something as an account other than the active one.
pub async fn as_user<F: Future>(user_id: u64, f: F) -> F::Output {
    ACTING.scope(user_id, f).await
}

/// The active account: (user id, cookie).
pub fn active() -> Result<(u64, String)> {
    let uid = ACTING.try_with(|u| *u).ok().or(crate::settings::state().active_user_id).ok_or_else(|| anyhow!("Add or pick an account first."))?;
    let cookie = ACCOUNTS.cookie_for(uid).ok_or_else(|| anyhow!("Add or pick an account first."))?;
    Ok((uid, cookie))
}

pub fn active_cookie() -> Option<String> {
    active().ok().map(|(_, c)| c)
}

pub fn set_active(user_id: u64) {
    crate::settings::STATE.update(|s| s.active_user_id = Some(user_id));
}

// ── Small JSON helpers ──────────────────────────────────────────────────────

pub fn u(v: &Value) -> u64 {
    v.as_u64().or_else(|| v.as_f64().map(|f| f as u64)).or_else(|| v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0)
}
pub fn i(v: &Value) -> i64 {
    v.as_i64().or_else(|| v.as_f64().map(|f| f as i64)).unwrap_or(0)
}
pub fn s(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_string()
}
pub fn opt_s(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}
pub fn opt_u(v: &Value) -> Option<u64> {
    (!v.is_null()).then(|| u(v)).filter(|n| *n > 0)
}
pub fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

pub fn ids_csv(ids: &[u64]) -> String {
    ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
}

// ── Thumbnails ──────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Thumb {
    GameIcon,
    Headshot,
    Avatar,
    Asset,
    Outfit,
    GroupIcon,
    Bundle,
    PlaceIcon,
}

fn thumb_path(kind: Thumb, ids: &str, size: &str) -> String {
    let q = "format=Webp&isCircular=false";
    match kind {
        Thumb::GroupIcon => format!("/v1/groups/icons?groupIds={ids}&size={size}&{q}"),
        Thumb::Bundle => format!("/v1/bundles/thumbnails?bundleIds={ids}&size={size}&{q}"),
        Thumb::GameIcon => format!("/v1/games/icons?universeIds={ids}&size={size}&{q}"),
        Thumb::PlaceIcon => format!("/v1/places/gameicons?placeIds={ids}&size={size}&{q}"),
        Thumb::Headshot => format!("/v1/users/avatar-headshot?userIds={ids}&size={size}&{q}"),
        Thumb::Avatar => format!("/v1/users/avatar?userIds={ids}&size={size}&{q}"),
        Thumb::Asset => format!("/v1/assets?assetIds={ids}&size={size}&{q}"),
        Thumb::Outfit => format!("/v1/users/outfits?userOutfitIds={ids}&size={size}&{q}"),
    }
}

static THUMB_CACHE: LazyLock<Mutex<HashMap<(Thumb, String, u64), String>>> = LazyLock::new(Default::default);

/// Image URLs for ids. Roblox renders some on demand ("Pending"), so it
/// retries a few times.
pub async fn thumbnails(kind: Thumb, ids: &[u64], size: &str) -> HashMap<u64, String> {
    let mut out = HashMap::new();
    let mut missing = vec![];
    {
        let cache = THUMB_CACHE.lock();
        for id in ids {
            match cache.get(&(kind, size.to_string(), *id)) {
                Some(url) => {
                    out.insert(*id, url.clone());
                }
                None if !missing.contains(id) && *id > 0 => missing.push(*id),
                None => {}
            }
        }
    }
    let (tries, wait) = if kind == Thumb::Avatar { (20, 500) } else { (4, 1200) };
    for group in missing.chunks(100) {
        let mut group = group.to_vec();
        for _ in 0..tries {
            let url = format!("https://thumbnails.roblox.com{}", thumb_path(kind, &ids_csv(&group), size));
            let (res, throttled) = match http::get::<Value>(&url, None).await {
                Ok(v) => (v, false),
                Err(e) => (Value::Null, http::status_of(&e) == Some(429)),
            };
            let mut pending = throttled;
            for t in arr(&res["data"]) {
                let id = u(&t["targetId"]);
                match (t["state"].as_str(), t["imageUrl"].as_str()) {
                    (Some("Completed"), Some(img)) => {
                        out.insert(id, img.to_string());
                        if kind != Thumb::Avatar {
                            THUMB_CACHE.lock().insert((kind, size.to_string(), id), img.to_string());
                        }
                    }
                    (Some("Pending"), _) => pending = true,
                    _ => {}
                }
            }
            if !pending {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(wait)).await;
            group.retain(|id| !out.contains_key(id));
            if group.is_empty() {
                break;
            }
        }
    }
    out
}

pub async fn thumb(kind: Thumb, id: u64, size: &str) -> Option<String> {
    thumbnails(kind, &[id], size).await.remove(&id)
}

// ── Users ───────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Default)]
pub struct UserName {
    pub name: String,
    pub display_name: String,
}

pub async fn user_names(ids: &[u64]) -> HashMap<u64, UserName> {
    let mut map = HashMap::new();
    for group in ids.chunks(100) {
        let body = serde_json::json!({ "userIds": group, "excludeBannedUsers": false });
        if let Ok(v) = http::post::<Value>("https://users.roblox.com/v1/users", None, body).await {
            for x in arr(&v["data"]) {
                map.insert(u(&x["id"]), UserName { name: s(&x["name"]), display_name: s(&x["displayName"]) });
            }
        }
    }
    map
}

#[derive(Clone, Debug, Default)]
pub struct UserRef {
    pub user_id: u64,
    pub username: String,
    pub display_name: String,
}

pub async fn lookup_user(username: &str) -> Result<UserRef> {
    let v: Value = http::post(
        "https://users.roblox.com/v1/usernames/users",
        None,
        serde_json::json!({ "usernames": [username.trim()], "excludeBannedUsers": true }),
    )
    .await?;
    let x = v["data"].get(0).ok_or_else(|| anyhow!("No Roblox user named \"{}\".", username.trim()))?;
    Ok(UserRef { user_id: u(&x["id"]), username: s(&x["name"]), display_name: s(&x["displayName"]) })
}
