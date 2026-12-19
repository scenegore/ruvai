//! Mod generator: recolours Roblox's white/grey UI icons (top bar, menus,
//! buttons) with one colour or a vertical gradient. Coloured artwork and big
//! images are left alone. Output is cached per Roblox version + settings and
//! applied through the normal mod layer, so turning it off restores stock.

use crate::{paths, settings::ModGeneratorPrefs};
use sha1::{Digest, Sha1};
use std::path::{Path, PathBuf};

const MAX_SIDE: u32 = 512; // anything bigger is artwork, not an icon

fn parse_hex(c: &str) -> [f32; 3] {
    let n = u32::from_str_radix(c.trim().trim_start_matches('#'), 16).unwrap_or(0xffffff);
    [((n >> 16) & 255) as f32, ((n >> 8) & 255) as f32, (n & 255) as f32]
}

/// Recolour one PNG. Returns None for images that aren't UI icons.
pub fn recolour(png: &[u8], prefs: &ModGeneratorPrefs) -> Option<Vec<u8>> {
    let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?;
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return None;
    }
    let mut px = img.to_rgba8();
    let c1 = parse_hex(&prefs.color1);
    let c2 = if prefs.mode == "gradient" { parse_hex(&prefs.color2) } else { c1 };
    let (mut changed, mut opaque) = (0u32, 0u32);
    for y in 0..h {
        let t = if h > 1 { y as f32 / (h - 1) as f32 } else { 0.0 };
        let tint = [c1[0] + (c2[0] - c1[0]) * t, c1[1] + (c2[1] - c1[1]) * t, c1[2] + (c2[2] - c1[2]) * t];
        for x in 0..w {
            let p = px.get_pixel_mut(x, y);
            let [r, g, b, a] = p.0;
            if a < 8 {
                continue;
            }
            opaque += 1;
            let (r, g, b) = (r as f32, g as f32, b as f32);
            let max = r.max(g).max(b);
            let min = r.min(g).min(b);
            let sat = if max == 0.0 { 0.0 } else { (max - min) / max };
            // Only light, colourless pixels: that's what UI icons are made of.
            if sat > 0.18 || max < 70.0 {
                continue;
            }
            let l = (0.299 * r + 0.587 * g + 0.114 * b) / 255.0;
            p.0 = [(tint[0] * l).round() as u8, (tint[1] * l).round() as u8, (tint[2] * l).round() as u8, a];
            changed += 1;
        }
    }
    if changed == 0 || (changed as f32) < opaque as f32 * 0.4 {
        return None;
    }
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(px).write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

fn cache_root() -> PathBuf {
    paths::root().join("GeneratedMods")
}

pub fn settings_key(prefs: &ModGeneratorPrefs, version: &str) -> String {
    let mut p = prefs.clone();
    p.enabled = true;
    let json = serde_json::json!({ "p": p, "version": version, "v": 1 });
    let d = Sha1::digest(json.to_string().as_bytes());
    d.iter().take(6).map(|b| format!("{b:02x}")).collect()
}

/// The cached icon set for these settings, if it has been generated.
pub fn cached(version: &str, prefs: &ModGeneratorPrefs) -> Option<PathBuf> {
    let dir = cache_root().join(settings_key(prefs, version));
    dir.join(".files.json").exists().then_some(dir)
}

fn sources(prefs: &ModGeneratorPrefs) -> Vec<&'static str> {
    let mut v = vec!["content/textures/ui/"];
    if prefs.include_menus {
        v.push("ExtraContent/textures/ui/");
    }
    v
}

fn generate(version: &str, prefs: &ModGeneratorPrefs, files: impl Iterator<Item = (String, Vec<u8>)>) -> std::io::Result<PathBuf> {
    let key = settings_key(prefs, version);
    let dir = cache_root().join(&key);
    if let Ok(rd) = std::fs::read_dir(cache_root()) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy() != key {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    let mut written = vec![];
    for (rel, data) in files {
        if let Some(out) = recolour(&data, prefs) {
            let target = dir.join(&rel);
            std::fs::create_dir_all(target.parent().unwrap())?;
            std::fs::write(target, out)?;
            written.push(rel);
        }
    }
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(".files.json"), serde_json::to_vec(&written)?)?;
    Ok(dir)
}

/// Generate from an installed content root (Windows / macOS player).
pub fn generate_from_dir(root: &Path, version: &str, prefs: &ModGeneratorPrefs) -> std::io::Result<PathBuf> {
    if let Some(d) = cached(version, prefs) {
        return Ok(d);
    }
    let mut list = vec![];
    for src in sources(prefs) {
        for rel in super::mods::walk(&root.join(src)) {
            let rel = format!("{src}{}", super::mods::rel_str(&rel));
            if !rel.to_ascii_lowercase().ends_with(".png") {
                continue;
            }
            // Prefer the stock backup if Ruvai already replaced this file.
            let backup = root.join(".ruvai-original").join(&rel);
            let p = if backup.exists() { backup } else { root.join(&rel) };
            list.push((rel, p));
        }
    }
    generate(version, prefs, list.into_iter().filter_map(|(r, p)| Some((r, std::fs::read(p).ok()?))))
}

/// Generate from an Android APK (Sober), reading assets/<path>.
pub fn generate_from_apk(apk: &Path, version: &str, prefs: &ModGeneratorPrefs) -> std::io::Result<PathBuf> {
    if let Some(d) = cached(version, prefs) {
        return Ok(d);
    }
    let f = std::fs::File::open(apk)?;
    let mut z = zip::ZipArchive::new(f).map_err(std::io::Error::other)?;
    let srcs = sources(prefs);
    let names: Vec<String> = z
        .file_names()
        .filter_map(|n| n.ok().map(|c| c.into_owned()))
        .filter(|n| n.to_ascii_lowercase().ends_with(".png"))
        .filter(|n| srcs.iter().any(|s| n.strip_prefix("assets/").is_some_and(|r| r.starts_with(s))))
        .collect();
    let mut list = vec![];
    for n in names {
        let mut e = z.by_name(&n).map_err(std::io::Error::other)?;
        let mut buf = vec![];
        std::io::Read::read_to_end(&mut e, &mut buf)?;
        list.push((n["assets/".len()..].to_string(), buf));
    }
    generate(version, prefs, list.into_iter())
}

/// A few recoloured sample icons (PNG bytes) for the live preview.
pub fn preview(samples: &[Vec<u8>], prefs: &ModGeneratorPrefs) -> Vec<Vec<u8>> {
    samples.iter().filter_map(|s| recolour(s, prefs)).take(8).collect()
}
