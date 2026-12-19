//! Screenshot library: lists Roblox screenshots and matches each to the game
//! you were playing (from playtime sessions), like Kuro's.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Shot {
    pub path: PathBuf,
    pub taken_at: i64,
    pub size: u64,
    pub game: Option<String>,
    pub place_id: Option<u64>,
}

/// Folders Roblox (or Sober) saves screenshots to, existing ones only.
pub fn dirs() -> Vec<PathBuf> {
    let home = crate::paths::host_home();
    let pictures = std::env::var("XDG_PICTURES_DIR").map(PathBuf::from).unwrap_or_else(|_| home.join("Pictures"));
    let mut c = vec![pictures.join("Roblox"), crate::paths::screenshots()];
    let sober = home.join(".var/app/org.vinegarhq.Sober");
    c.push(sober.join("data/sober/appData/Screenshots"));
    c.push(sober.join("Pictures/Roblox"));
    if let Ok(rd) = std::fs::read_dir(crate::paths::sober_profiles()) {
        for e in rd.flatten() {
            c.push(e.path().join("Pictures/Roblox"));
            c.push(e.path().join(".var/app/org.vinegarhq.Sober/data/sober/appData/Screenshots"));
        }
    }
    c.into_iter().filter(|d| d.is_dir()).collect()
}

/// Where "Open folder" goes: the first folder that exists, else Pictures/Roblox.
pub fn main_dir() -> PathBuf {
    dirs().into_iter().next().unwrap_or_else(|| crate::paths::host_home().join("Pictures/Roblox"))
}

fn is_image(p: &Path) -> bool {
    matches!(p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(), Some("png" | "jpg" | "jpeg" | "webp"))
}

/// Newest first, at most 1000.
pub fn list() -> Vec<Shot> {
    let mut files: Vec<Shot> = vec![];
    for d in dirs() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if !is_image(&p) {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            let t = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0);
            files.push(Shot { path: p, taken_at: t, size: m.len(), game: None, place_id: None });
        }
    }
    files.sort_by_key(|f| std::cmp::Reverse(f.taken_at));
    files.truncate(1000);
    let sessions = crate::playtime::sessions();
    for f in &mut files {
        if let Some(s) = sessions.iter().find(|s| f.taken_at >= s.start - 30_000 && f.taken_at <= s.end + 30_000) {
            f.place_id = Some(s.place_id);
            f.game = crate::playtime::game_meta(s.place_id).map(|m| m.name);
        }
    }
    files
}

/// Move a file to the desktop's trash (falls back to deleting it).
pub fn trash(path: &Path) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        if std::process::Command::new("gio").arg("trash").arg(path).status().is_ok_and(|s| s.success()) {
            return Ok(());
        }
    }
    #[cfg(target_os = "macos")]
    {
        let script = format!("tell application \"Finder\" to delete POSIX file {:?}", path.display().to_string());
        if std::process::Command::new("osascript").args(["-e", &script]).status().is_ok_and(|s| s.success()) {
            return Ok(());
        }
    }
    std::fs::remove_file(path)
}
