//! What to join, and the roblox-player: URI that tells the client to join it.

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Target {
    pub place_id: u64,
    pub job_id: Option<String>,
    pub link_code: Option<String>,
    pub access_code: Option<String>,
    pub follow_user_id: Option<u64>,
}

impl Target {
    pub fn place(place_id: u64) -> Self {
        Self { place_id, ..Default::default() }
    }
    pub fn server(place_id: u64, job_id: impl Into<String>) -> Self {
        Self { place_id, job_id: Some(job_id.into()), ..Default::default() }
    }
    pub fn follow(user_id: u64) -> Self {
        Self { follow_user_id: Some(user_id), ..Default::default() }
    }
}

/// A share link (roblox.com/share?code=...&type=Server) that must be resolved first.
pub fn share_code(text: &str) -> Option<String> {
    let re = regex::Regex::new(r"(?i)roblox\.com/share\?[^ ]*code=([^&\s]+)").unwrap();
    let c = re.captures(text)?;
    text.to_ascii_lowercase().contains("type=server").then(|| c[1].to_string())
}

/// Accepts a place id or a roblox.com game / private-server link.
pub fn parse_target(text: &str, job_id: Option<&str>) -> Result<Target> {
    let text = text.trim();
    if !text.is_empty() && text.chars().all(|c| c.is_ascii_digit()) {
        return Ok(Target { place_id: text.parse()?, job_id: job_id.map(str::to_string), ..Default::default() });
    }
    let with_scheme = if text.starts_with("http") { text.to_string() } else { format!("https://{text}") };
    let Ok(url) = url::Url::parse(&with_scheme) else {
        bail!("Enter a place ID or a Roblox game link.");
    };
    let q = |k: &str| url.query_pairs().find(|(n, _)| n.eq_ignore_ascii_case(k)).map(|(_, v)| v.to_string());
    let re = regex::Regex::new(r"/games/(\d+)").unwrap();
    let place_id = re
        .captures(url.path())
        .and_then(|c| c[1].parse().ok())
        .or_else(|| q("placeId").and_then(|p| p.parse().ok()))
        .unwrap_or(0);
    if place_id == 0 {
        bail!("That link doesn't point to a Roblox game.");
    }
    Ok(Target {
        place_id,
        job_id: job_id.map(str::to_string).or_else(|| q("gameInstanceId")).or_else(|| q("jobId")),
        link_code: q("privateServerLinkCode"),
        ..Default::default()
    })
}

pub fn browser_tracker_id() -> String {
    if let Some(id) = crate::settings::state().browser_tracker_id {
        return id;
    }
    let id = format!("{}{}", rand::random_range(100000..999999u32), rand::random_range(100000..999999u32));
    crate::settings::STATE.update(|s| s.browser_tracker_id = Some(id.clone()));
    id
}

pub fn place_launcher_url(t: &Target, tracker: &str) -> String {
    let base = "https://assetgame.roblox.com/game/PlaceLauncher.ashx";
    let attempt = format!("&joinAttemptId={}&joinAttemptOrigin=PlayButton", uuid::Uuid::new_v4());
    let enc = crate::http::enc;
    if let Some(u) = t.follow_user_id {
        return format!("{base}?request=RequestFollowUser&userId={u}{attempt}");
    }
    if let Some(a) = &t.access_code {
        return format!("{base}?request=RequestPrivateGame&placeId={}&accessCode={}{attempt}", t.place_id, enc(a));
    }
    if let Some(l) = &t.link_code {
        return format!("{base}?request=RequestPrivateGame&placeId={}&linkCode={}{attempt}", t.place_id, enc(l));
    }
    if let Some(j) = &t.job_id {
        return format!(
            "{base}?request=RequestGameJob&browserTrackerId={tracker}&placeId={}&gameId={}&isPlayTogetherGame=false{attempt}",
            t.place_id,
            enc(j)
        );
    }
    format!("{base}?request=RequestGame&browserTrackerId={tracker}&placeId={}&isPlayTogetherGame=false{attempt}", t.place_id)
}

/// The URI the Roblox player (and Sober) accept to sign in and join.
pub fn player_uri(ticket: &str, target: Option<&Target>, channel: &str) -> String {
    let tracker = browser_tracker_id();
    let now = chrono::Utc::now().timestamp_millis();
    let channel = if channel.eq_ignore_ascii_case("live") { "" } else { channel };
    let mut parts = vec!["roblox-player:1".to_string()];
    match target {
        Some(t) => {
            parts.push("launchmode:play".into());
            parts.push(format!("gameinfo:{ticket}"));
            parts.push(format!("launchtime:{now}"));
            parts.push(format!("placelauncherurl:{}", crate::http::enc(&place_launcher_url(t, &tracker))));
        }
        None => {
            // Just open the app (home screen), signed in.
            parts.push("launchmode:app".into());
            parts.push(format!("gameinfo:{ticket}"));
            parts.push(format!("launchtime:{now}"));
        }
    }
    parts.push(format!("browsertrackerid:{tracker}"));
    parts.push("robloxLocale:en_us".into());
    parts.push("gameLocale:en_us".into());
    parts.push(format!("channel:{channel}"));
    parts.push("LaunchExp:InApp".into());
    parts.join("+")
}

/// Pull a place id out of a raw roblox:/roblox-player: URI.
pub fn place_from_uri(uri: &str) -> Option<u64> {
    let re = regex::Regex::new(r"(?i)placeId(?:%3D|=)(\d+)").unwrap();
    re.captures(uri).and_then(|c| c[1].parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_links() {
        assert_eq!(parse_target("1818", None).unwrap().place_id, 1818);
        let t = parse_target("https://www.roblox.com/games/606849621/Jailbreak?privateServerLinkCode=abc", None).unwrap();
        assert_eq!(t.place_id, 606849621);
        assert_eq!(t.link_code.as_deref(), Some("abc"));
        let t = parse_target("roblox.com/games/start?placeId=5&gameInstanceId=xyz", None).unwrap();
        assert_eq!((t.place_id, t.job_id.as_deref()), (5, Some("xyz")));
        assert!(parse_target("hello", None).is_err());
        assert!(share_code("https://www.roblox.com/share?code=abc123&type=Server").is_some());
    }
}
