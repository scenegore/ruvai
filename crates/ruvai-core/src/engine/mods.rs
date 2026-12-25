//! Mods: the files that replace or add to Roblox's content. The same list is
//! used by every engine; each engine decides where the files go (the Windows
//! / macOS install folder, or a Ruvai Droid profile's asset overlay).
//!
//! Order matters: generated recolours first, then presets, then the custom
//! font, then your own Mods folder (which wins over everything).

use crate::{paths, settings::Settings};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Relative path (forward slashes, from the content root) → file bytes.
pub type ModSet = BTreeMap<String, Vec<u8>>;

pub fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p).into_iter().map(|r| Path::new(&e.file_name()).join(r)));
        } else {
            out.push(PathBuf::from(e.file_name()));
        }
    }
    out
}

pub fn rel_str(p: &Path) -> String {
    p.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

pub fn cursor_presets() -> Vec<String> {
    let dir = paths::resources().join("mods/Cursor");
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().into()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

fn preset_files(s: &Settings) -> Vec<(String, PathBuf)> {
    let p = paths::resources().join("mods");
    let m = &s.mods;
    let mut files = vec![];
    if let Some(c) = &m.cursor {
        let cdir = p.join("Cursor").join(c);
        for f in ["ArrowCursor.png", "ArrowFarCursor.png", "ArrowCursorDecalDrag.png", "IBeamCursor.png"] {
            if cdir.join(f).exists() {
                files.push((format!("content/textures/Cursors/KeyboardMouse/{f}"), cdir.join(f)));
            }
        }
    }
    // Classic sounds and the muted landing are off for now: the Android app
    // downloads its sounds (it has no content/sounds), so replacing those
    // files did nothing. The settings stay so they can come back.
    if m.old_avatar_background {
        files.push(("ExtraContent/places/Mobile.rbxl".into(), p.join("OldAvatarBackground.rbxl")));
    }
    files
}

/// Where to read stock font family files from, for the custom-font mod.
pub enum FontSource<'a> {
    Dir(&'a Path),
    Apk(&'a Path),
    None,
}

fn font_families(src: FontSource) -> Vec<(String, Vec<u8>)> {
    match src {
        FontSource::Dir(root) => {
            let dir = root.join("content/fonts/families");
            std::fs::read_dir(dir)
                .map(|rd| {
                    rd.flatten()
                        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                        .filter_map(|e| Some((e.file_name().to_string_lossy().into(), std::fs::read(e.path()).ok()?)))
                        .collect()
                })
                .unwrap_or_default()
        }
        FontSource::Apk(apk) => {
            let Ok(f) = std::fs::File::open(apk) else { return vec![] };
            let Ok(mut z) = zip::ZipArchive::new(f) else { return vec![] };
            let names: Vec<String> = z
                .file_names()
                .filter_map(|n| n.ok().map(|c| c.into_owned()))
                .filter(|n| n.starts_with("assets/content/fonts/families/") && n.ends_with(".json"))
                .collect();
            let mut out = vec![];
            for n in names {
                if let Ok(mut e) = z.by_name(&n) {
                    let mut buf = vec![];
                    if std::io::Read::read_to_end(&mut e, &mut buf).is_ok() {
                        out.push((n.rsplit('/').next().unwrap_or(&n).to_string(), buf));
                    }
                }
            }
            out
        }
        FontSource::None => vec![],
    }
}

/// Build the full set of mod files for a launch.
pub fn collect(s: &Settings, generated: Option<&Path>, fonts: FontSource) -> ModSet {
    let mut set = ModSet::new();
    if let Some(gen_dir) = generated {
        // Skip the generator's own index (.files.json).
        for rel in walk(gen_dir).into_iter().filter(|r| !rel_str(r).starts_with('.')) {
            if let Ok(b) = std::fs::read(gen_dir.join(&rel)) {
                set.insert(rel_str(&rel), b);
            }
        }
    }
    for (rel, src) in preset_files(s) {
        if let Ok(b) = std::fs::read(&src) {
            set.insert(rel, b);
        }
    }
    if let Some(name) = &s.mods.sky {
        let desktop = matches!(fonts, FontSource::Dir(_));
        for f in super::sky::FACES {
            if desktop {
                match super::sky::desktop_face(name, f) {
                    Ok(b) => drop(set.insert(super::sky::desktop_path(f), b)),
                    Err(e) => tracing::warn!("sky {name}: {e:#}"),
                }
            } else if let Ok(b) = std::fs::read(super::sky::dir(name).join(format!("sky512_{f}.tex"))) {
                set.insert(super::sky::overlay_path(f), b);
            }
        }
    }
    if let Some(font) = s.mods.emoji.as_deref().and_then(super::emoji::chosen) {
        set.insert(super::emoji::TARGET.into(), font);
    }
    if s.mods.custom_font.is_some() {
        if let Ok(font) = std::fs::read(paths::custom_font()) {
            set.insert("content/fonts/CustomFont.ttf".into(), font);
            for (name, json) in font_families(fonts) {
                let Ok(mut v) = serde_json::from_slice::<serde_json::Value>(&json) else { continue };
                if let Some(faces) = v["faces"].as_array_mut() {
                    for f in faces {
                        f["assetId"] = "rbxasset://fonts/CustomFont.ttf".into();
                    }
                }
                if let Ok(b) = serde_json::to_vec(&v) {
                    set.insert(format!("content/fonts/families/{name}"), b);
                }
            }
        }
    }
    let user = paths::mods();
    for rel in walk(&user) {
        if let Ok(b) = std::fs::read(user.join(&rel)) {
            set.insert(rel_str(&rel), b);
        }
    }
    set
}

/// The mod files for Roblox's Android app at `apk` (Ruvai Droid): icon
/// recolours generated for this version (cached per version), font families
/// read from this APK, and everything else as usual.
pub fn collect_for_apk(s: &Settings, apk: &Path, version: &str) -> ModSet {
    let generated = if s.mod_generator.enabled {
        let key = format!("android-{version}");
        super::modgen::cached(&key, &s.mod_generator).or_else(|| super::modgen::generate_from_apk(apk, &key, &s.mod_generator).ok())
    } else {
        None
    };
    collect(s, generated.as_deref(), FontSource::Apk(apk))
}

/// Files a mod set adds on purpose (nothing in Roblox to replace).
const ADDITIONS: [&str; 1] = ["content/fonts/CustomFont.ttf"];

/// The asset paths (relative to `assets/`) in a set of APKs.
pub fn apk_assets(apks: &[PathBuf]) -> std::io::Result<std::collections::HashSet<String>> {
    let mut out = std::collections::HashSet::new();
    for apk in apks {
        let z = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(apk)?)).map_err(std::io::Error::other)?;
        out.extend(z.file_names().filter_map(|n| n.ok()?.strip_prefix("assets/").map(str::to_string)));
    }
    Ok(out)
}

/// How a mod set lands on one version's assets.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ModCheck {
    /// Mod files that replace one of Roblox's files.
    pub replaced: usize,
    /// Mod files with nothing to replace in this version (Ruvai's own
    /// additions aside): misnamed, or made for another version.
    pub unmatched: Vec<String>,
}

pub fn check(set: &ModSet, assets: &std::collections::HashSet<String>) -> ModCheck {
    let mut c = ModCheck::default();
    for rel in set.keys() {
        if assets.contains(rel) {
            c.replaced += 1;
        } else if !ADDITIONS.contains(&rel.as_str()) {
            c.unmatched.push(rel.clone());
        }
    }
    c
}

// ── Applying to an install folder (Windows / macOS player) ──────────────────
// Every launch starts from the stock install: files Ruvai replaced are backed
// up once under .ruvai-original and restored before mods are applied again,
// and files Ruvai added are removed. Turning a mod off really turns it off.

const BACKUP: &str = ".ruvai-original";
const ADDED: &str = "added.json";

fn restore_stock(root: &Path) {
    let backup = root.join(BACKUP);
    if !backup.exists() {
        return;
    }
    if let Ok(text) = std::fs::read_to_string(backup.join(ADDED)) {
        for rel in serde_json::from_str::<Vec<String>>(&text).unwrap_or_default() {
            let _ = std::fs::remove_file(root.join(&rel));
        }
    }
    for rel in walk(&backup) {
        if rel_str(&rel) == ADDED {
            continue;
        }
        let target = root.join(&rel);
        if let Some(d) = target.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::copy(backup.join(&rel), &target);
    }
    let _ = std::fs::remove_dir_all(&backup);
}

pub fn apply_to_install(root: &Path, set: &ModSet) -> std::io::Result<()> {
    restore_stock(root);
    let backup = root.join(BACKUP);
    let mut added = vec![];
    for (rel, data) in set {
        if rel.contains("..") {
            continue;
        }
        let target = root.join(rel);
        if target.exists() {
            let saved = backup.join(rel);
            if !saved.exists() {
                std::fs::create_dir_all(saved.parent().unwrap())?;
                std::fs::copy(&target, &saved)?;
            }
        } else {
            added.push(rel.clone());
        }
        std::fs::create_dir_all(target.parent().unwrap())?;
        std::fs::write(&target, data)?;
    }
    if !added.is_empty() || backup.exists() {
        std::fs::create_dir_all(&backup)?;
        std::fs::write(backup.join(ADDED), serde_json::to_vec(&added)?)?;
    }
    Ok(())
}

// ── Applying to an overlay folder (Ruvai Droid) ───────────────────────────────────
// The overlay only ever holds mod files, so it is rebuilt from scratch, but
// only files Ruvai wrote last time are removed (a list is kept), so files a
// user placed there by hand survive.

const OVERLAY_LIST: &str = ".ruvai-overlay.json";

pub fn apply_to_overlay(overlay: &Path, set: &ModSet) -> std::io::Result<()> {
    std::fs::create_dir_all(overlay)?;
    let list_path = overlay.join(OVERLAY_LIST);
    if let Ok(text) = std::fs::read_to_string(&list_path) {
        for rel in serde_json::from_str::<Vec<String>>(&text).unwrap_or_default() {
            if !set.contains_key(&rel) {
                let _ = std::fs::remove_file(overlay.join(&rel));
            }
        }
    }
    for (rel, data) in set {
        if rel.contains("..") {
            continue;
        }
        let target = overlay.join(rel);
        std::fs::create_dir_all(target.parent().unwrap())?;
        if std::fs::read(&target).ok().as_deref() != Some(data.as_slice()) {
            std::fs::write(&target, data)?;
        }
    }
    std::fs::write(list_path, serde_json::to_vec(&set.keys().collect::<Vec<_>>())?)
}

/// Where a pack's files start: the folder holding content/ or PlatformContent/
/// (packs are often zipped with an extra top folder).
fn pack_root(rel: &str) -> Option<usize> {
    let parts: Vec<&str> = rel.split('/').collect();
    parts.iter().position(|p| matches!(p.to_ascii_lowercase().as_str(), "content" | "platformcontent" | "extracontent" | "shaders"))
}

/// Copy a mod pack folder into the Mods folder. Returns how many files were added.
pub fn import_pack_folder(dir: &Path) -> std::io::Result<usize> {
    let dest = crate::paths::mods();
    let mut n = 0;
    for f in walk(dir) {
        let Ok(rel) = f.strip_prefix(dir) else { continue };
        let rel = rel_str(rel);
        let Some(i) = pack_root(&rel) else { continue };
        let rel: Vec<&str> = rel.split('/').skip(i).collect();
        let out = dest.join(rel.join("/"));
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p)?;
        }
        std::fs::copy(&f, &out)?;
        n += 1;
    }
    Ok(n)
}

/// Extract a mod pack .zip into the Mods folder. Returns how many files were added.
pub fn import_pack_zip(zip_path: &Path) -> std::io::Result<usize> {
    let dest = crate::paths::mods();
    let f = std::fs::File::open(zip_path)?;
    let mut z = zip::ZipArchive::new(f).map_err(std::io::Error::other)?;
    let mut n = 0;
    for i in 0..z.len() {
        let mut e = z.by_index(i).map_err(std::io::Error::other)?;
        if e.is_dir() {
            continue;
        }
        let Some(name) = e.enclosed_name() else { continue };
        let rel = rel_str(&name);
        let Some(i) = pack_root(&rel) else { continue };
        let rel: Vec<&str> = rel.split('/').skip(i).collect();
        let out = dest.join(rel.join("/"));
        if let Some(p) = out.parent() {
            std::fs::create_dir_all(p)?;
        }
        let mut w = std::fs::File::create(&out)?;
        std::io::copy(&mut e, &mut w)?;
        n += 1;
    }
    Ok(n)
}

/// Empty the Mods folder.
pub fn clear_mods() -> std::io::Result<()> {
    let d = crate::paths::mods();
    if d.exists() {
        std::fs::remove_dir_all(&d)?;
    }
    std::fs::create_dir_all(d)
}

#[cfg(test)]
mod check_tests {
    use super::*;

    #[test]
    fn check_sorts_mod_files() {
        let mut set = ModSet::new();
        for rel in ["content/sounds/ouch.ogg", "content/fonts/CustomFont.ttf", "content/textures/gone.png"] {
            set.insert(rel.into(), vec![1]);
        }
        let assets = ["content/sounds/ouch.ogg", "content/textures/other.png"].map(String::from).into_iter().collect();
        let c = check(&set, &assets);
        assert_eq!(c.replaced, 1);
        assert_eq!(c.unmatched, vec!["content/textures/gone.png".to_string()]);
    }
}
