//! Server regions: ask Roblox's join endpoint where a server is hosted (the
//! same request the client makes before joining, without joining), then map
//! the IP to a city with Roblox's datacenter ranges, or a public IP lookup
//! (only the Roblox server's IP is sent). Approach and table from Voidstrap (MIT).

use crate::http::{self, Req};
use anyhow::Result;
use parking_lot::Mutex;
use reqwest::Method;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Location {
    pub city: String,
    pub country: String,
}

impl Location {
    pub fn label(&self) -> String {
        if self.country.is_empty() { self.city.clone() } else { format!("{}, {}", self.city, self.country) }
    }
}

struct Dc {
    net: u32,
    mask: u32,
    loc: Location,
}

static TABLE: LazyLock<Vec<Dc>> = LazyLock::new(|| {
    #[derive(Deserialize)]
    struct Raw {
        cidr: String,
        city: String,
        country: String,
    }
    let path = crate::paths::resources().join("roblox_datacenters.json");
    let raw: Vec<Raw> = crate::store::read_json(&path).unwrap_or_default();
    raw.into_iter()
        .filter_map(|r| {
            let (ip, bits) = r.cidr.split_once('/')?;
            let bits: u32 = bits.parse().ok()?;
            let mask = if bits == 0 { 0 } else { u32::MAX << (32 - bits) };
            Some(Dc { net: ip_to_int(ip)? & mask, mask, loc: Location { city: r.city, country: r.country } })
        })
        .collect()
});

fn ip_to_int(ip: &str) -> Option<u32> {
    ip.parse::<std::net::Ipv4Addr>().ok().map(u32::from)
}

pub fn is_private_ip(ip: &str) -> bool {
    ip.parse::<std::net::Ipv4Addr>().map(|a| a.is_private() || a.is_loopback()).unwrap_or(true)
}

/// Look up an IP in the bundled datacenter table (most specific range wins).
pub fn locate_ip(ip: &str) -> Option<Location> {
    let n = ip_to_int(ip)?;
    TABLE.iter().filter(|d| n & d.mask == d.net).max_by_key(|d| d.mask).map(|d| d.loc.clone())
}

static GEO: LazyLock<Mutex<HashMap<String, Location>>> = LazyLock::new(Default::default);

fn country_name(code: &str) -> String {
    match code {
        "GB" => "United Kingdom",
        "US" => "United States",
        "DE" => "Germany",
        "NL" => "Netherlands",
        "FR" => "France",
        "PL" => "Poland",
        "JP" => "Japan",
        "SG" => "Singapore",
        "AU" => "Australia",
        "IN" => "India",
        "BR" => "Brazil",
        "HK" => "Hong Kong",
        "KR" => "South Korea",
        other => other,
    }
    .to_string()
}

pub async fn geolocate(ip: &str) -> Option<Location> {
    let block = ip.rsplit_once('.').map(|(a, _)| a.to_string()).unwrap_or_default();
    if let Some(l) = GEO.lock().get(&block) {
        return Some(l.clone());
    }
    let mut loc = None;
    if let Ok(v) = http::get::<serde_json::Value>(&format!("https://ipinfo.io/{ip}/json"), None).await {
        if let Some(city) = v["city"].as_str() {
            loc = Some(Location { city: city.into(), country: country_name(v["country"].as_str().unwrap_or("")) });
        }
    }
    if loc.is_none() {
        if let Ok(v) = http::get::<serde_json::Value>(&format!("https://ipwho.is/{ip}?fields=success,city,country"), None).await {
            if v["success"].as_bool() == Some(true) {
                if let Some(city) = v["city"].as_str() {
                    loc = Some(Location { city: city.into(), country: v["country"].as_str().unwrap_or("").into() });
                }
            }
        }
    }
    if let Some(l) = &loc {
        GEO.lock().insert(block, l.clone());
    }
    loc
}

/// Live lookup first (Roblox reassigns blocks), then the bundled table.
pub async fn location_for(ip: &str) -> Option<Location> {
    match geolocate(ip).await {
        Some(l) => Some(l),
        None => locate_ip(ip),
    }
}

/// The public address of a running server, without joining it.
pub async fn server_address(place_id: u64, job_id: &str, cookie: &str) -> Result<Option<String>> {
    let res = http::request(
        Method::POST,
        "https://gamejoin.roblox.com/v1/join-game-instance",
        Req::cookie(cookie)
            .header("Referer", "https://www.roblox.com/")
            .header("User-Agent", "Roblox/WinInet")
            .json(serde_json::json!({
                "placeId": place_id, "gameId": job_id,
                "gameJoinAttemptId": uuid::Uuid::new_v4().to_string(), "isTeleport": false
            })),
    )
    .await?;
    if res.status.as_u16() == 429 {
        anyhow::bail!(http::RobloxError { message: "rate limited".into(), status: 429, body: String::new() });
    }
    let v: serde_json::Value = res.json().unwrap_or_default();
    let js = &v["joinScript"];
    Ok(js["UdmuxEndpoints"][0]["Address"].as_str().or_else(|| js["MachineAddress"].as_str()).map(str::to_string))
}

/// Does this server still accept joins?
pub async fn server_joinable(place_id: u64, job_id: &str, cookie: &str) -> bool {
    matches!(server_address(place_id, job_id, cookie).await, Ok(Some(_)))
}

static REGION_CACHE: LazyLock<Mutex<HashMap<String, Option<Location>>>> = LazyLock::new(Default::default);

/// The region of a server that was looked up before.
pub fn known(job_id: &str) -> Option<Location> {
    REGION_CACHE.lock().get(job_id).cloned().flatten()
}

/// Region of one server (cached per job id).
pub async fn region_of(place_id: u64, job_id: &str, cookie: &str) -> Result<Option<Location>> {
    if let Some(l) = REGION_CACHE.lock().get(job_id) {
        return Ok(l.clone());
    }
    let loc = match server_address(place_id, job_id, cookie).await? {
        Some(ip) => location_for(&ip).await,
        None => None,
    };
    REGION_CACHE.lock().insert(job_id.to_string(), loc.clone());
    Ok(loc)
}
