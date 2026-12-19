//! Linux: run the game through Sober (org.vinegarhq.Sober), the runtime for
//! the Android build of Roblox. Ruvai drives it from the outside:
//!
//! * Alts: Sober accepts the same roblox-player: URIs (with a one-time auth
//!   ticket) as the Windows player, so every account signs in on launch.
//! * Multi-instance: each account gets its own Sober profile. Flatpak puts an
//!   app's data under $HOME/.var/app/<id>, so running Sober with HOME set to
//!   a per-account folder gives it separate cookies, settings and logs. The
//!   large shared files (APK, extracted assets) are hard-linked from the main
//!   Sober install so nothing is downloaded twice. A private D-Bus session per
//!   instance stops a second Sober from handing its link to the first window.
//! * FastFlags: written to each profile's config/sober/config.json "fflags".
//! * Mods: written to each profile's data/sober/asset_overlay.

use super::{Progress, ProgressFn, mods};
use crate::{paths, settings};
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use tokio::process::Command;

pub const APP_ID: &str = "org.vinegarhq.Sober";

/// Build a command that runs on the host (through flatpak-spawn when Ruvai
/// itself is a Flatpak).
pub fn host_command(program: &str, envs: &[(&str, String)]) -> Command {
    if paths::in_flatpak() {
        let mut c = Command::new("flatpak-spawn");
        c.arg("--host").arg("--watch-bus");
        for (k, v) in envs {
            c.arg(format!("--env={k}={v}"));
        }
        c.arg(program);
        c
    } else {
        let mut c = Command::new(program);
        for (k, v) in envs {
            c.env(k, v);
        }
        c
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SoberStatus {
    Installed { version: String },
    NotInstalled,
    NoFlatpak,
}

pub async fn status() -> SoberStatus {
    let out = host_command("flatpak", &[]).arg("info").arg(APP_ID).output().await;
    match out {
        Err(_) => SoberStatus::NoFlatpak,
        Ok(o) if !o.status.success() => SoberStatus::NotInstalled,
        Ok(o) => {
            let text = String::from_utf8_lossy(&o.stdout);
            let version = text
                .lines()
                .find_map(|l| l.trim().strip_prefix("Version:").map(|v| v.trim().to_string()))
                .unwrap_or_else(|| "installed".into());
            SoberStatus::Installed { version }
        }
    }
}

/// Install Sober from Flathub (user installation, no root needed).
pub async fn install(progress: &ProgressFn) -> Result<()> {
    progress(Progress::downloading("Sober", 0, 1, "Installing Sober from Flathub".into()));
    let st = host_command("flatpak", &[])
        .args(["install", "--user", "-y", "--noninteractive", "flathub", APP_ID])
        .status()
        .await
        .context("couldn't run flatpak")?;
    if !st.success() {
        // Flathub might not be configured for the user installation yet.
        let _ = host_command("flatpak", &[])
            .args(["remote-add", "--user", "--if-not-exists", "flathub", "https://dl.flathub.org/repo/flathub.flatpakrepo"])
            .status()
            .await;
        let st = host_command("flatpak", &[])
            .args(["install", "--user", "-y", "--noninteractive", "flathub", APP_ID])
            .status()
            .await?;
        if !st.success() {
            bail!("Installing Sober failed. Run: flatpak install flathub {APP_ID}");
        }
    }
    progress(Progress::ready("Sober", "Sober installed"));
    Ok(())
}

/// The main (non-isolated) Sober data folder.
pub fn main_app_dir() -> PathBuf {
    paths::host_home().join(".var/app").join(APP_ID)
}

/// The $HOME a given account's Sober instance runs with.
pub fn profile_home(user_id: Option<u64>) -> PathBuf {
    let s = settings::settings();
    if !s.sober_isolate_profiles {
        return paths::host_home();
    }
    let name = user_id.map(|u| u.to_string()).unwrap_or_else(|| "browser".into());
    paths::sober_profiles().join(name)
}

pub fn app_dir(home: &Path) -> PathBuf {
    home.join(".var/app").join(APP_ID)
}
pub fn data_dir(home: &Path) -> PathBuf {
    app_dir(home).join("data/sober")
}
pub fn config_file(home: &Path) -> PathBuf {
    app_dir(home).join("config/sober/config.json")
}
pub fn log_dir(home: &Path) -> PathBuf {
    data_dir(home).join("sober_logs")
}

/// The Roblox APK Sober runs (for fonts and icon recolouring).
pub fn find_apk(home: &Path) -> Option<PathBuf> {
    for d in [data_dir(home), data_dir(&paths::host_home())] {
        let p = d.join("packages/x86_64/com.roblox.client/base.apk");
        if p.exists() {
            return Some(p);
        }
    }
    None
}

/// A version key for the installed APK (changes when Sober updates Roblox).
pub fn apk_version(apk: &Path) -> String {
    let m = std::fs::metadata(apk).ok();
    let size = m.as_ref().map(|m| m.len()).unwrap_or(0);
    let mtime = m
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("sober-{size:x}-{mtime:x}")
}

/// Mirror `src` into `dst` with hard links (copy if linking fails), only
/// touching files whose size or mtime differ.
fn link_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    if !src.exists() {
        return Ok(());
    }
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)?.flatten() {
        let (s, d) = (e.path(), dst.join(e.file_name()));
        let ft = e.file_type()?;
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            link_tree(&s, &d)?;
            continue;
        }
        let sm = e.metadata()?;
        if let Ok(dm) = std::fs::metadata(&d) {
            if dm.len() == sm.len() && dm.modified().ok() == sm.modified().ok() {
                continue;
            }
            std::fs::remove_file(&d)?;
        }
        if std::fs::hard_link(&s, &d).is_err() {
            std::fs::copy(&s, &d)?;
        }
    }
    Ok(())
}

/// Every Roblox APK in the main install must be in the profile, same size.
fn check_packages(main: &Path, profile: &Path) -> Result<()> {
    for f in mods::walk(main) {
        if f.extension().and_then(|e| e.to_str()) != Some("apk") {
            continue;
        }
        let Ok(rel) = f.strip_prefix(main) else { continue };
        let want = std::fs::metadata(&f).map(|m| m.len()).unwrap_or(0);
        let have = std::fs::metadata(profile.join(rel)).map(|m| m.len()).ok();
        if have != Some(want) {
            bail!("This account's Sober profile is missing Roblox's game files ({}). Open Sober once on its own so it finishes installing, then try again.", rel.display());
        }
    }
    Ok(())
}

/// Create / refresh an isolated profile from the main Sober install.
fn prepare_profile(home: &Path) -> Result<()> {
    if home == paths::host_home() {
        return Ok(());
    }
    let main = data_dir(&paths::host_home());
    let data = data_dir(home);
    std::fs::create_dir_all(&data)?;
    std::fs::create_dir_all(config_file(home).parent().unwrap())?;
    // Big, account-independent files: shared through hard links.
    for sub in ["packages", "assets", "exe"] {
        link_tree(&main.join(sub), &data.join(sub)).with_context(|| format!("linking Sober {sub}"))?;
    }
    // Never start Sober on a half-made profile: missing game files make it
    // crash while its window opens, which has taken GNOME Shell down with it.
    check_packages(&main.join("packages"), &data.join("packages"))?;
    // Graphics/quality settings: copied once so new profiles feel the same.
    let main_app = main.join("appData");
    if let Ok(rd) = std::fs::read_dir(&main_app) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.starts_with("GlobalBasicSettings") && n.ends_with(".xml") {
                let d = data.join("appData").join(&n);
                if !d.exists() {
                    std::fs::create_dir_all(d.parent().unwrap())?;
                    let _ = std::fs::copy(e.path(), d);
                }
            }
        }
    }
    seed_state(&main.join("state"), &data.join("state"))?;
    // Sober's own settings (renderer, etc.), minus flags which Ruvai writes.
    let cfg = config_file(home);
    if !cfg.exists() {
        if let Ok(text) = std::fs::read_to_string(config_file(&paths::host_home())) {
            let _ = std::fs::write(&cfg, text);
        }
    }
    Ok(())
}

/// Sober decides from `data/sober/state` whether this is a first run: with no
/// state it shows its own setup screens and downloads Roblox again. Give each
/// profile the main install's state (minus the signed-in user) so it starts
/// straight into the game.
fn seed_state(main: &Path, profile: &Path) -> Result<()> {
    let main_state: serde_json::Map<String, serde_json::Value> =
        std::fs::read_to_string(main).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| {
            serde_json::json!({
                "v1": { "fullscreen": false },
                "v4": { "migrate__ensure_discord_rpc_disabled_by_default": true, "tag__onboarding_home_impression": 8 }
            })
            .as_object()
            .cloned()
            .unwrap_or_default()
        });
    let mut state: serde_json::Map<String, serde_json::Value> =
        std::fs::read_to_string(profile).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let before = state.clone();
    for (k, v) in main_state {
        if k == "v6" {
            continue; // last signed-in user: per profile
        }
        // Keep the install-related sections in step with the main install
        // (app_version must match the shared packages or Sober reinstalls).
        if k == "v1" || !state.contains_key(&k) {
            state.insert(k, v);
        }
    }
    if state != before || !profile.exists() {
        crate::store::write_atomic(profile, &serde_json::to_vec(&state)?)?;
    }
    Ok(())
}

/// Sober's config.json starts with `//` comment lines; read it as JSON.
fn read_config(path: &Path) -> serde_json::Map<String, serde_json::Value> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let json: String = text.lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    serde_json::from_str(&json).unwrap_or_default()
}

/// Merge Ruvai's FastFlags and renderer choice into Sober's config.json,
/// keeping every other Sober setting as it is.
fn write_config(home: &Path) -> Result<()> {
    let s = settings::settings();
    let path = config_file(home);
    std::fs::create_dir_all(path.parent().unwrap())?;
    let mut cfg = read_config(&path);
    if cfg.is_empty() {
        cfg = read_config(&config_file(&paths::host_home()));
    }
    let flags: serde_json::Map<String, serde_json::Value> = settings::effective_flags(&s).into_iter().collect();
    cfg.insert("fflags".into(), flags.into());
    cfg.insert("use_opengl".into(), s.sober_use_opengl.into());
    crate::store::write_atomic(&path, &serde_json::to_vec_pretty(&cfg)?)?;
    Ok(())
}

fn apply_mods(home: &Path) -> Result<()> {
    let s = settings::settings();
    let apk = find_apk(home);
    let generated = match (&apk, s.mod_generator.enabled) {
        (Some(apk), true) => {
            let v = apk_version(apk);
            match super::modgen::cached(&v, &s.mod_generator) {
                Some(d) => Some(d),
                None => super::modgen::generate_from_apk(apk, &v, &s.mod_generator).ok(),
            }
        }
        _ => None,
    };
    let fonts = apk.as_deref().map(mods::FontSource::Apk).unwrap_or(mods::FontSource::None);
    let set = mods::collect(&s, generated.as_deref(), fonts);
    mods::apply_to_overlay(&data_dir(home).join("asset_overlay"), &set)?;
    Ok(())
}

/// Everything that must be in place before Sober starts for an account.
pub async fn prepare(user_id: Option<u64>, progress: &ProgressFn) -> Result<PathBuf> {
    match status().await {
        SoberStatus::Installed { .. } => {}
        SoberStatus::NotInstalled => install(progress).await?,
        SoberStatus::NoFlatpak => bail!("Flatpak isn't installed. Install it from your distro, then Sober from Flathub."),
    }
    let home = profile_home(user_id);
    progress(Progress::extracting("Sober", 0, 0, "Preparing Sober profile".into()));
    let h = home.clone();
    tokio::task::spawn_blocking(move || -> Result<()> {
        prepare_profile(&h)?;
        write_config(&h)?;
        apply_mods(&h)
    })
    .await??;
    Ok(home)
}

/// Start Sober for one URI. Returns the running child process.
pub fn spawn(home: &Path, uri: Option<&str>) -> Result<tokio::process::Child> {
    let s = settings::settings();
    let real_home = paths::host_home();
    let mut envs = vec![];
    if home != real_home {
        envs.push(("HOME", home.display().to_string()));
        // Keep flatpak finding user-installed apps under the real home.
        let xdg_data = std::env::var("XDG_DATA_HOME")
            .ok()
            .filter(|_| !paths::in_flatpak())
            .unwrap_or_else(|| real_home.join(".local/share").display().to_string());
        envs.push(("XDG_DATA_HOME", xdg_data));
    }
    let private_bus = s.sober_private_bus && home != real_home && which("dbus-run-session");
    let mut cmd = if private_bus {
        let mut c = host_command("dbus-run-session", &envs);
        c.arg("--").arg("flatpak");
        c
    } else {
        host_command("flatpak", &envs)
    };
    cmd.args(["run", APP_ID]);
    if let Some(u) = uri {
        cmd.arg("--").arg(u);
    }
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(unix)]
    cmd.process_group(0);
    cmd.kill_on_drop(false);
    cmd.spawn().context("couldn't start Sober")
}

fn which(program: &str) -> bool {
    if paths::in_flatpak() {
        return true; // checked on the host at run time; dbus-run-session ships with dbus
    }
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
        .unwrap_or(false)
}

/// Sober log files are named like 2026-12-19_12-55-49.log.
pub fn is_log_file(name: &str) -> bool {
    name.ends_with(".log") && name != "latest.log" && name.as_bytes().first().is_some_and(u8::is_ascii_digit)
}
