//! Ruvai Droid: Roblox's Android app run by Ruvai's own runtime
//! (`ruvai-droid`, a program shipped next to Ruvai).
//!
//! * The app is Ruvai's own verified copy ([`super::roblox_apk`]); the
//!   runtime unpacks it once per version into the cache.
//! * Each account has its own profile folder. A launch redeems the account's
//!   one-time ticket into a session of the profile's own (as the desktop
//!   player does), so the account's saved session in Ruvai is never shared.
//! * The runtime turns the launch URI into the app's deep link.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use reqwest::Method;

use crate::http::{self, Req};
use crate::{paths, settings};

use super::mods;

/// Profiles live under Ruvai's data folder: `DroidProfiles/<user id>`, or
/// `DroidProfiles/browser` for links from the browser.
pub fn profile(user_id: Option<u64>) -> PathBuf {
    paths::droid_profiles().join(user_id.map(|u| u.to_string()).unwrap_or_else(|| "browser".into()))
}

/// Where the runtime unpacks the APK.
pub fn unpack_cache() -> PathBuf {
    paths::cache().join("droid")
}

/// Roblox's log files for a profile (`*_Player_*.log`).
pub fn log_dir(home: &Path) -> PathBuf {
    home.join("files/appData/logs")
}

/// The runtime program: next to Ruvai's own executable (or `RUVAI_DROID`,
/// for development).
/// The runtime's exit code when the X server went away (Xwayland crashed,
/// the session ended) rather than the game crashing.
pub const DISPLAY_LOST: i32 = 75;

pub fn program() -> Result<PathBuf> {
    if let Some(p) = std::env::var_os("RUVAI_DROID").map(PathBuf::from).filter(|p| p.is_file()) {
        return Ok(p);
    }
    let exe = std::env::current_exe().context("can't find Ruvai's own program")?;
    let p = exe.with_file_name("ruvai-droid");
    if p.is_file() {
        return Ok(p);
    }
    bail!("The Ruvai Droid runtime isn't installed (expected {}).", p.display())
}

/// The account the profile belongs to, for the app's records.
#[derive(Clone, Debug)]
pub struct Who {
    pub user_id: u64,
    pub username: String,
    pub display_name: String,
}

/// The one-time ticket in a launch URI (`gameinfo:<ticket>`).
pub fn ticket_in(uri: &str) -> Option<&str> {
    if !uri.to_ascii_lowercase().starts_with("roblox-player:") {
        return None;
    }
    uri.split('+').find_map(|p| p.strip_prefix("gameinfo:")).filter(|t| !t.is_empty())
}

/// Redeem a launch ticket into a new session, as the Roblox client does.
async fn redeem(ticket: &str) -> Result<String> {
    let res = http::request(
        Method::POST,
        "https://auth.roblox.com/v1/authentication-ticket/redeem",
        Req::anon()
            .json(serde_json::json!({ "authenticationTicket": ticket }))
            .header("Referer", "https://www.roblox.com/")
            .header("Origin", "https://www.roblox.com")
            .header("RBXAuthenticationNegotiation", "1"),
    )
    .await?;
    match res.roblosecurity() {
        Some(c) => Ok(c),
        None => bail!("Roblox didn't accept the launch ticket (status {}).", res.status.as_u16()),
    }
}

/// Sign the profile in with the URI's ticket, keeping its other cookies.
pub async fn sign_in(home: &Path, uri: &str) -> Result<()> {
    let Some(ticket) = ticket_in(uri) else { return Ok(()) };
    let session = redeem(ticket).await?;
    let files = home.join("files");
    std::fs::create_dir_all(&files)?;
    let mut cookies = ruvai_droid::cookies::load(&files);
    cookies.retain(|(n, _)| n != ".ROBLOSECURITY");
    cookies.push((".ROBLOSECURITY".into(), session));
    ruvai_droid::cookies::save(&files, &cookies).context("couldn't save the profile's session")?;
    Ok(())
}

/// The profile's mod files (laid over the app's assets by the runtime).
pub fn overlay(home: &Path) -> PathBuf {
    home.join("asset_overlay")
}

/// Write Ruvai's mods for this APK into the profile's asset overlay (paths
/// as under the APK's `assets/`).
pub fn apply_mods(home: &Path, apk: &Path, version: &str) -> Result<()> {
    let s = settings::settings();
    let set = mods::collect_for_apk(&s, apk, version);
    mods::apply_to_overlay(&overlay(home), &set)?;
    // The icon font the UI downloads: recoloured in the profile's cache
    // (a font Roblox fetches for the first time is done at the next launch).
    let prefs = s.mod_generator.clone();
    match super::icon_cache::apply(home, &prefs, |f| super::modgen::recolour_font(f, &prefs)) {
        Ok(0) => {}
        Ok(n) => tracing::info!("icon font: {n} cached copies updated"),
        Err(e) => tracing::warn!("couldn't recolour the icon font: {e:#}"),
    }
    Ok(())
}

/// Ruvai's FastFlags, as the runtime's local overrides (JSON object).
fn flags_json() -> Option<String> {
    let s = crate::settings::settings();
    let flags: serde_json::Map<String, serde_json::Value> = crate::settings::effective_flags(&s).into_iter().collect();
    (!flags.is_empty()).then(|| serde_json::Value::Object(flags).to_string())
}

/// Start the runtime for a profile. The runtime turns `uri` into a deep link.
pub fn spawn(home: &Path, apk: &Path, who: Option<&Who>, uri: Option<&str>) -> Result<tokio::process::Child> {
    std::fs::create_dir_all(home)?;
    let cache = unpack_cache();
    std::fs::create_dir_all(&cache)?;
    let mut cmd = tokio::process::Command::new(program()?);
    cmd.arg("--apk").arg(apk).arg("--home").arg(home).arg("--cache").arg(&cache).arg("--overlay").arg(overlay(home));
    match flags_json() {
        Some(f) => cmd.env("RUVAI_FLAG_OVERRIDES", f),
        None => cmd.env_remove("RUVAI_FLAG_OVERRIDES"),
    };
    let s = crate::settings::settings();
    cmd.env("RUVAI_FPS_CAP", s.fps_cap.to_string());
    super::fx::adopt();
    cmd.envs(super::fx::environment(&crate::settings::settings().fx));
    cmd.env("RUVAI_CONSOLE_UI", if s.console_ui { "1" } else { "0" });
    cmd.env("RUVAI_WINDOW_MODE", &s.window_mode);
    cmd.env("RUVAI_DISPLAY", &s.game_display);
    if let Some(w) = who {
        cmd.arg("--user-id").arg(w.user_id.to_string()).arg("--username").arg(&w.username).arg("--display-name").arg(&w.display_name);
    }
    if let Some(u) = uri {
        cmd.arg(u);
    }
    // The runtime's own output (start-up problems, a crash) for diagnosis.
    let out = std::fs::OpenOptions::new().create(true).write(true).truncate(true).open(home.join("ruvai-droid.log"))?;
    cmd.stdin(std::process::Stdio::null()).stdout(out.try_clone()?).stderr(out);
    #[cfg(unix)]
    cmd.process_group(0);
    cmd.kill_on_drop(false);
    cmd.spawn().context("couldn't start Ruvai Droid")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_ticket() {
        assert_eq!(ticket_in("roblox-player:1+launchmode:play+gameinfo:ABC+launchtime:1"), Some("ABC"));
        assert_eq!(ticket_in("roblox-player:1+launchmode:play+gameinfo:+launchtime:1"), None);
        assert_eq!(ticket_in("roblox://experiences/start?placeId=1"), None);
    }
}
