//! Avatar: outfits and avatar type. (Full editor port still to do.)

use super::{Thumb, active, arr, s, thumbnails, u};
use crate::http;
use anyhow::Result;
use serde_json::{Value, json};

#[derive(Clone, Debug, Default)]
pub struct Outfit {
    pub id: u64,
    pub name: String,
    pub thumbnail: Option<String>,
}

pub async fn outfits() -> Result<Vec<Outfit>> {
    let (uid, cookie) = active()?;
    let v: Value = http::get(format!("https://avatar.roblox.com/v2/avatar/users/{uid}/outfits?page=1&itemsPerPage=50&isEditable=true"), Some(&cookie)).await?;
    let ids: Vec<u64> = arr(&v["data"]).iter().map(|o| u(&o["id"])).collect();
    let thumbs = thumbnails(Thumb::Outfit, &ids, "150x150").await;
    Ok(arr(&v["data"]).iter().map(|o| { let id = u(&o["id"]); Outfit { id, name: s(&o["name"]), thumbnail: thumbs.get(&id).cloned() } }).collect())
}

async fn redraw(cookie: &str) {
    let _ = http::post_ok("https://avatar.roblox.com/v1/avatar/redraw-thumbnail", Some(cookie), Some(json!({}))).await;
}

pub async fn set_avatar_type(r15: bool) -> Result<()> {
    let (_, cookie) = active()?;
    http::post_ok("https://avatar.roblox.com/v1/avatar/set-player-avatar-type", Some(&cookie), Some(json!({ "playerAvatarType": if r15 { "R15" } else { "R6" } }))).await?;
    redraw(&cookie).await;
    Ok(())
}

pub async fn wear_outfit(outfit_id: u64) -> Result<()> {
    let (_, cookie) = active()?;
    let d: Value = http::get(format!("https://avatar.roblox.com/v1/outfits/{outfit_id}/details"), Some(&cookie)).await?;
    if let Some(t) = d["playerAvatarType"].as_str() {
        let _ = set_avatar_type(t == "R15").await;
    }
    let assets: Vec<Value> = arr(&d["assets"]).iter().map(|a| if a["meta"].is_null() { json!({ "id": a["id"] }) } else { json!({ "id": a["id"], "meta": a["meta"] }) }).collect();
    http::post_ok("https://avatar.roblox.com/v2/avatar/set-wearing-assets", Some(&cookie), Some(json!({ "assets": assets }))).await?;
    redraw(&cookie).await;
    Ok(())
}
