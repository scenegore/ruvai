//! Avatar editor: what you're wearing, inventory, body colours and scales,
//! accessory adjustments, outfits and the render. Same Roblox calls as Kuro.

use super::{Thumb, active, arr, s, thumbnails, u};
use crate::http;
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::BTreeMap;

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

/// One worn or owned item. `meta` (position/rotation/scale/order) is kept as
/// Roblox sends it so adjustments survive a save untouched.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AvatarAsset {
    pub id: u64,
    pub name: String,
    pub asset_type: String,
    pub thumbnail: Option<String>,
    pub meta: Option<Value>,
}

impl AvatarAsset {
    /// Layered clothing has a layer order.
    pub fn layer(&self) -> Option<f64> {
        self.meta.as_ref().and_then(|m| m["order"].as_f64())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scales {
    pub height: f64,
    pub width: f64,
    pub head: f64,
    pub depth: f64,
    pub proportion: f64,
    pub body_type: f64,
}

pub const BODY_PARTS: [&str; 6] = ["headColor3", "torsoColor3", "rightArmColor3", "leftArmColor3", "rightLegColor3", "leftLegColor3"];

#[derive(Clone, Debug, Default)]
pub struct AvatarState {
    pub render: Option<String>,
    pub r15: bool,
    pub wearing: Vec<AvatarAsset>,
    pub scales: Scales,
    /// Hex without '#', keyed like Roblox (headColor3, torsoColor3, …).
    pub colors: BTreeMap<String, String>,
}

pub async fn avatar() -> Result<AvatarState> {
    let (uid, cookie) = active()?;
    let (me, render) = tokio::join!(http::get::<Value>("https://avatar.roblox.com/v2/avatar/avatar", Some(&cookie)), render(None));
    let me = me?;
    let ids: Vec<u64> = arr(&me["assets"]).iter().map(|a| u(&a["id"])).collect();
    let thumbs = thumbnails(Thumb::Asset, &ids, "150x150").await;
    let sc = &me["scales"];
    let f = |k: &str| sc[k].as_f64().unwrap_or(1.0);
    let _ = uid;
    Ok(AvatarState {
        render,
        r15: me["playerAvatarType"].as_str() == Some("R15"),
        wearing: arr(&me["assets"])
            .iter()
            .map(|a| {
                let id = u(&a["id"]);
                AvatarAsset { id, name: s(&a["name"]), asset_type: s(&a["assetType"]["name"]), thumbnail: thumbs.get(&id).cloned(), meta: a.get("meta").filter(|m| !m.is_null()).cloned() }
            })
            .collect(),
        scales: Scales { height: f("height"), width: f("width"), head: f("head"), depth: f("depth"), proportion: sc["proportion"].as_f64().unwrap_or(0.0), body_type: sc["bodyType"].as_f64().unwrap_or(0.0) },
        colors: BODY_PARTS.iter().map(|k| (k.to_string(), me["bodyColor3s"][*k].as_str().unwrap_or("ffffff").trim_start_matches('#').to_lowercase())).collect(),
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Range {
    pub min: f64,
    pub max: f64,
    pub step: f64,
}

/// Adjustment bounds for one accessory type: [position, rotation, scale] × [x, y, z].
#[derive(Clone, Debug, Default)]
pub struct Bounds {
    pub min: [[f64; 3]; 3],
    pub max: [[f64; 3]; 3],
}

#[derive(Clone, Debug, Default)]
pub struct Rules {
    /// height, width, head, proportion, bodyType
    pub scales: BTreeMap<String, Range>,
    pub adjust: BTreeMap<String, Bounds>,
    pub skin_tones: Vec<String>,
}

pub async fn rules() -> Result<Rules> {
    let r: Value = http::get("https://avatar.roblox.com/v1/avatar-rules", None).await?;
    let mut out = Rules::default();
    if let Some(m) = r["scales"].as_object() {
        for (k, v) in m {
            out.scales.insert(k.clone(), Range { min: v["min"].as_f64().unwrap_or(0.0), max: v["max"].as_f64().unwrap_or(1.0), step: v["increment"].as_f64().unwrap_or(0.01) });
        }
    }
    let b = |v: &Value| -> [[f64; 3]; 3] {
        let g = |o: &str, k: [&str; 3]| [v[o][k[0]].as_f64().unwrap_or(0.0), v[o][k[1]].as_f64().unwrap_or(0.0), v[o][k[2]].as_f64().unwrap_or(0.0)];
        [g("position", ["xPosition", "yPosition", "zPosition"]), g("rotation", ["xRotation", "yRotation", "zRotation"]), g("scale", ["xScale", "yScale", "zScale"])]
    };
    if let Some(lo) = r["accessoryRefinementLowerBounds"].as_object() {
        for (t, l) in lo {
            let h = &r["accessoryRefinementUpperBounds"][t];
            if !h.is_null() {
                out.adjust.insert(t.clone(), Bounds { min: b(l), max: b(h) });
            }
        }
    }
    out.skin_tones = arr(&r["bodyColorsPalette"]).iter().filter_map(|c| c["hexColor"].as_str()).map(|c| c.trim_start_matches('#').to_lowercase()).take(64).collect();
    Ok(out)
}

/// Avatar backgrounds you own (for behind the render).
pub async fn backgrounds() -> Result<Vec<(u64, String, Option<String>)>> {
    let (uid, cookie) = active()?;
    let v: Value = http::get(format!("https://inventory.roblox.com/v2/users/{uid}/inventory?assetTypes=AvatarBackground&limit=50&sortOrder=Desc"), Some(&cookie)).await?;
    let ids: Vec<u64> = arr(&v["data"]).iter().map(|a| u(&a["assetId"])).collect();
    let thumbs = thumbnails(Thumb::Asset, &ids, "768x432").await;
    Ok(arr(&v["data"]).iter().map(|a| (u(&a["assetId"]), s(&a["name"]), thumbs.get(&u(&a["assetId"])).cloned())).collect())
}

pub async fn set_scales(sc: Scales) -> Result<()> {
    let (_, cookie) = active()?;
    let body = json!({ "height": sc.height, "width": sc.width, "head": sc.head, "depth": sc.depth, "proportion": sc.proportion, "bodyType": sc.body_type });
    http::post_ok("https://avatar.roblox.com/v1/avatar/set-scales", Some(&cookie), Some(body)).await?;
    redraw(&cookie).await;
    Ok(())
}

/// One skin colour for every body part (hex, no '#').
pub async fn set_skin(hex: String) -> Result<()> {
    let (_, cookie) = active()?;
    let c = hex.trim_start_matches('#').to_uppercase();
    let body: serde_json::Map<String, Value> = BODY_PARTS.iter().map(|k| (k.to_string(), Value::String(c.clone()))).collect();
    http::post_ok("https://avatar.roblox.com/v2/avatar/set-body-colors", Some(&cookie), Some(Value::Object(body))).await?;
    redraw(&cookie).await;
    Ok(())
}

/// The avatar render. After a change, waits (up to ~10 s) for a render that
/// differs from `previous`.
pub async fn render(previous: Option<String>) -> Option<String> {
    let (uid, _) = active().ok()?;
    let mut latest = None;
    for i in 0..20 {
        let v: Option<Value> = http::get(format!("https://thumbnails.roblox.com/v1/users/avatar?userIds={uid}&size=420x420&format=Png&isCircular=false"), None).await.ok();
        let t = v.as_ref().map(|v| &v["data"][0]);
        if let Some(t) = t {
            if t["state"].as_str() == Some("Completed") {
                if let Some(url) = t["imageUrl"].as_str() {
                    latest = Some(url.to_string());
                    if previous.is_none() || previous.as_deref() != Some(url) || i >= 3 {
                        return latest;
                    }
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    latest
}

/// Inventory categories, as in Kuro's editor.
pub fn category_types(cat: &str) -> &'static [&'static str] {
    match cat {
        "Hats" => &["Hat"],
        "Hair" => &["HairAccessory"],
        "Face" => &["FaceAccessory", "Face"],
        "Neck" => &["NeckAccessory", "ShoulderAccessory", "FrontAccessory", "BackAccessory", "WaistAccessory"],
        "Tops" => &["Shirt", "TShirt", "TShirtAccessory", "ShirtAccessory", "JacketAccessory", "SweaterAccessory"],
        "Bottoms" => &["Pants", "PantsAccessory", "ShortsAccessory", "DressSkirtAccessory"],
        "Shoes" => &["LeftShoeAccessory", "RightShoeAccessory"],
        "Body" => &["Head", "Torso", "LeftArm", "RightArm", "LeftLeg", "RightLeg", "DynamicHead"],
        "Animations" => &["IdleAnimation", "WalkAnimation", "RunAnimation", "JumpAnimation", "FallAnimation", "ClimbAnimation", "SwimAnimation"],
        _ => &[],
    }
}

pub async fn inventory(cat: String, cursor: Option<String>) -> Result<(Vec<AvatarAsset>, Option<String>)> {
    let (uid, cookie) = active()?;
    let types = category_types(&cat);
    anyhow::ensure!(!types.is_empty(), "Unknown category.");
    let mut url = format!("https://inventory.roblox.com/v2/users/{uid}/inventory?assetTypes={}&limit=100&sortOrder=Desc", types.join(","));
    if let Some(c) = &cursor {
        url.push_str(&format!("&cursor={}", http::enc(c)));
    }
    let v: Value = http::get(url, Some(&cookie)).await?;
    let ids: Vec<u64> = arr(&v["data"]).iter().map(|a| u(&a["assetId"])).collect();
    let thumbs = thumbnails(Thumb::Asset, &ids, "150x150").await;
    let items = arr(&v["data"])
        .iter()
        .map(|a| {
            let id = u(&a["assetId"]);
            AvatarAsset { id, name: s(&a["assetName"]), asset_type: s(&a["assetType"]), thumbnail: thumbs.get(&id).cloned(), meta: None }
        })
        .collect();
    Ok((items, v["nextPageCursor"].as_str().map(String::from)))
}

/// Wear exactly these items, each with its own adjustment / layer order.
pub async fn set_wearing(list: Vec<(u64, Option<Value>)>) -> Result<()> {
    let (_, cookie) = active()?;
    let assets: Vec<Value> = list.into_iter().map(|(id, m)| match m { Some(m) => json!({ "id": id, "meta": m }), None => json!({ "id": id }) }).collect();
    http::post_ok("https://avatar.roblox.com/v2/avatar/set-wearing-assets", Some(&cookie), Some(json!({ "assets": assets }))).await?;
    redraw(&cookie).await;
    Ok(())
}
