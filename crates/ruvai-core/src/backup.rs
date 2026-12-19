//! Backups: one file with settings, playtime, the Mods folder and custom
//! font, plus (only when asked) accounts encrypted with a password.
//! The format is Kuro's `.kuro` file, so Kuro backups restore into Ruvai and
//! Ruvai backups restore into Kuro.

use crate::accounts::{ACCOUNTS, StoredAccount};
use crate::engine::mods::{rel_str, walk};
use crate::settings::{SETTINGS, STATE, Settings};
use crate::{paths, playtime, vault};
use anyhow::{Context, Result, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use std::path::Path;

const MAX_MODS_BYTES: u64 = 150 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModFile {
    rel: String,
    b64: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct BackupFile {
    kuro: u32,
    app_version: String,
    created: String,
    settings: serde_json::Value,
    active_user_id: Option<u64>,
    playtime: Option<String>,
    mods: Vec<ModFile>,
    custom_font: Option<String>,
    accounts: Option<vault::PasswordBox>,
}

pub fn export(path: &Path, include_accounts: bool, password: Option<&str>) -> Result<()> {
    if include_accounts && password.is_none_or(|p| p.chars().count() < 6) {
        bail!("Pick a password of at least 6 characters to protect your accounts.");
    }
    let mut size = 0u64;
    let mut mods = vec![];
    for rel in walk(&paths::mods()) {
        let data = std::fs::read(paths::mods().join(&rel))?;
        size += data.len() as u64;
        if size > MAX_MODS_BYTES {
            bail!("Your Mods folder is over 150 MB, too big for one backup file. Copy it separately.");
        }
        mods.push(ModFile { rel: rel_str(&rel), b64: B64.encode(data) });
    }
    let accounts = if include_accounts {
        let json = serde_json::to_vec(&ACCOUNTS.export_all())?;
        Some(vault::password_seal(&json, password.unwrap())?)
    } else {
        None
    };
    let file = BackupFile {
        kuro: 1,
        app_version: format!("ruvai-{}", env!("CARGO_PKG_VERSION")),
        created: chrono::Utc::now().to_rfc3339(),
        settings: serde_json::to_value(SETTINGS.get())?,
        active_user_id: STATE.get().active_user_id,
        playtime: playtime::raw_json(),
        mods,
        custom_font: std::fs::read(paths::custom_font()).ok().map(|b| B64.encode(b)),
        accounts,
    };
    std::fs::write(path, serde_json::to_vec(&file)?)?;
    Ok(())
}

#[derive(Clone, Debug)]
pub struct BackupInfo {
    pub created: String,
    pub from: String,
    pub has_accounts: bool,
    pub mods: usize,
}

fn read(path: &Path) -> Result<BackupFile> {
    let text = std::fs::read_to_string(path).context("reading backup")?;
    let f: BackupFile = serde_json::from_str(&text).context("That isn't a Kuro or Ruvai backup.")?;
    if f.kuro != 1 {
        bail!("That backup was made by a newer version.");
    }
    Ok(f)
}

pub fn inspect(path: &Path) -> Result<BackupInfo> {
    let f = read(path)?;
    Ok(BackupInfo {
        created: f.created,
        from: if f.app_version.starts_with("ruvai") { "Ruvai".into() } else { format!("Kuro {}", f.app_version) },
        has_accounts: f.accounts.is_some(),
        mods: f.mods.len(),
    })
}

#[derive(Clone, Debug, Default)]
pub struct RestoreSummary {
    pub accounts: usize,
    pub mods: usize,
    pub playtime: bool,
}

pub fn restore(path: &Path, password: Option<&str>) -> Result<RestoreSummary> {
    let f = read(path)?;
    let mut out = RestoreSummary::default();
    if let (Some(b), Some(pw)) = (&f.accounts, password) {
        let plain = vault::password_open(b, pw)?;
        let list: Vec<StoredAccount> = serde_json::from_slice(&plain).context("account list in backup")?;
        out.accounts = ACCOUNTS.import_all(list);
    }
    // Settings: Kuro's keys map 1:1; Ruvai-only keys keep their current values.
    let mut current = serde_json::to_value(SETTINGS.get())?;
    if let (Some(cur), Some(incoming)) = (current.as_object_mut(), f.settings.as_object()) {
        for (k, v) in incoming {
            if k != "browserLaunch" {
                cur.insert(k.clone(), v.clone());
            }
        }
    }
    let merged: Settings = serde_json::from_value(current).unwrap_or_else(|_| SETTINGS.get());
    SETTINGS.set(merged);
    if let Some(uid) = f.active_user_id.filter(|u| ACCOUNTS.has(*u)) {
        STATE.update(|s| s.active_user_id = Some(uid));
    }
    if let Some(p) = &f.playtime {
        out.playtime = playtime::replace_from_json(p);
    }
    for m in &f.mods {
        if m.rel.contains("..") {
            continue;
        }
        let target = paths::mods().join(&m.rel);
        if let Some(d) = target.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(target, B64.decode(&m.b64)?)?;
        out.mods += 1;
    }
    if let Some(font) = &f.custom_font {
        std::fs::write(paths::custom_font(), B64.decode(font)?)?;
    }
    Ok(out)
}

/// Where Kuro keeps its data, to offer importing straight from it.
pub fn kuro_data_dir() -> Option<std::path::PathBuf> {
    let base = directories::BaseDirs::new()?;
    let d = base.config_dir().join("kuro");
    d.exists().then_some(d)
}

/// Import FastFlags straight from an existing Kuro install (no backup needed;
/// Kuro's accounts are locked to Kuro's own key store, so those need a backup).
pub fn import_kuro_settings() -> Result<usize> {
    let dir = kuro_data_dir().context("Kuro's data folder wasn't found on this computer.")?;
    let text = std::fs::read_to_string(dir.join("settings.json")).context("Kuro has no settings yet.")?;
    let incoming: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    let mut current = serde_json::to_value(SETTINGS.get())?;
    if let (Some(cur), Some(inc)) = (current.as_object_mut(), incoming.as_object()) {
        for (k, v) in inc {
            cur.insert(k.clone(), v.clone());
        }
    }
    let s: Settings = serde_json::from_value(current)?;
    let n = s.fast_flags.len();
    SETTINGS.set(s);
    Ok(n)
}

/// FastFlags from a Bloxstrap-family install (Bloxstrap, Fishstrap, Voidstrap).
pub fn strap_sources() -> Vec<(String, std::path::PathBuf)> {
    let mut out = vec![];
    let Some(base) = directories::BaseDirs::new() else { return out };
    for name in ["Bloxstrap", "Fishstrap", "Voidstrap"] {
        let p = base.data_local_dir().join(name).join("Modifications/ClientSettings/ClientAppSettings.json");
        if p.exists() {
            out.push((name.to_string(), p));
        }
    }
    out
}

pub fn import_flags_file(path: &Path) -> Result<usize> {
    let text = std::fs::read_to_string(path)?;
    let flags: serde_json::Map<String, serde_json::Value> = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    let n = flags.len();
    SETTINGS.update(|s| s.fast_flags.extend(flags));
    Ok(n)
}

#[cfg(test)]
mod tests {
    #[test]
    fn roundtrip_backup_file() {
        let dir = std::env::temp_dir().join(format!("ruvai-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        crate::paths::set_root(dir.clone());
        let f = dir.join("b.kuro");
        super::export(&f, false, None).unwrap();
        let info = super::inspect(&f).unwrap();
        assert!(!info.has_accounts);
        super::restore(&f, None).unwrap();
    }
}
