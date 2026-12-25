//! Where Ruvai keeps its files.
//!
//! Linux:   ~/.local/share/ruvai   (inside the Flatpak: ~/.var/app/<id>/data/ruvai)
//! Windows: %APPDATA%\Ruvai
//! macOS:   ~/Library/Application Support/Ruvai

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

static ROOT: OnceLock<PathBuf> = OnceLock::new();

/// Override the data folder (tests, portable mode). Must run before first use.
pub fn set_root(path: PathBuf) {
    let _ = ROOT.set(path);
}

pub fn root() -> &'static Path {
    ROOT.get_or_init(|| {
        if let Ok(p) = std::env::var("RUVAI_HOME") {
            return PathBuf::from(p);
        }
        directories::ProjectDirs::from("org", "Ruvai", "Ruvai")
            .map(|d| d.data_dir().to_path_buf())
            .unwrap_or_else(|| std::env::temp_dir().join("ruvai"))
    })
}

pub fn versions() -> PathBuf {
    root().join("Versions")
}
pub fn mods() -> PathBuf {
    root().join("Mods")
}
pub fn downloads() -> PathBuf {
    root().join("Downloads")
}
pub fn cache() -> PathBuf {
    root().join("Cache")
}
pub fn accounts() -> PathBuf {
    root().join("accounts.dat")
}
pub fn settings() -> PathBuf {
    root().join("settings.json")
}
pub fn state() -> PathBuf {
    root().join("state.json")
}
pub fn playtime() -> PathBuf {
    root().join("playtime.json")
}
pub fn custom_font() -> PathBuf {
    root().join("CustomFont.ttf")
}
/// Per-account Ruvai Droid profiles (each the app's files, cache and session).
pub fn droid_profiles() -> PathBuf {
    root().join("DroidProfiles")
}
/// Per-account prefixes of Ruvai Mac.
pub fn mac_profiles() -> PathBuf {
    root().join("MacProfiles")
}
pub fn screenshots() -> PathBuf {
    root().join("Screenshots")
}

/// Bundled resources (mod presets, datacenter table). Looks next to the
/// executable, in the Flatpak's /app/share, then in the source tree.
pub fn resources() -> PathBuf {
    let mut candidates = Vec::new();
    if let Ok(p) = std::env::var("RUVAI_RESOURCES") {
        candidates.push(PathBuf::from(p));
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("resources"));
            candidates.push(dir.join("../share/ruvai/resources"));
            candidates.push(dir.join("../Resources/resources")); // macOS .app
        }
    }
    candidates.push(PathBuf::from("/app/share/ruvai/resources"));
    candidates.push(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../resources")));
    candidates
        .into_iter()
        .find(|p| p.join("roblox_datacenters.json").exists())
        .unwrap_or_else(|| PathBuf::from("resources"))
}

pub fn ensure_dirs() -> std::io::Result<()> {
    for d in [root().to_path_buf(), versions(), mods(), downloads(), cache()] {
        std::fs::create_dir_all(d)?;
    }
    Ok(())
}

pub fn home() -> PathBuf {
    dirs_home().unwrap_or_else(|| PathBuf::from("/"))
}

fn dirs_home() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf())
}

/// True when Ruvai itself runs inside a Flatpak sandbox.
pub fn in_flatpak() -> bool {
    cfg!(target_os = "linux") && Path::new("/.flatpak-info").exists()
}

/// The real host home folder, even inside the Flatpak (where $HOME is the host
/// home too, but ~/.var/app of other apps is only reachable with permission).
pub fn host_home() -> PathBuf {
    home()
}
