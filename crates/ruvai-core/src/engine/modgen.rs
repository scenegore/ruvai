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

/// Roblox's icon sprite sheets (the in-game top bar, menus, chat…).
const SHEETS: &str = "ExtraContent/LuaPackages/Packages/_Index/FoundationImages/FoundationImages/SpriteSheets/";

/// The icon font most of the current UI draws its icons with (top bar,
/// menus): recoloured by giving it colour glyphs.
const ICON_FONT: &str = "ExtraContent/LuaPackages/Packages/_Index/BuilderIcons/BuilderIcons/Font/";
/// Bands in a gradient icon font: smooth at icon sizes, and each band is a
/// copy of the outlines (the font grows about 5x).
const FONT_BANDS: usize = 6;

/// Files the generator reads: PNGs from the image folders, and the icon font.
fn wanted(rel: &str, srcs: &[&str]) -> bool {
    let lower = rel.to_ascii_lowercase();
    (lower.ends_with(".png") && srcs.iter().any(|s| rel.starts_with(s))) || (rel.starts_with(ICON_FONT) && lower.ends_with(".ttf"))
}

pub fn recolour_font(ttf: &[u8], prefs: &ModGeneratorPrefs) -> Option<Vec<u8>> {
    let c1 = parse_hex(&prefs.color1);
    let colors = if prefs.mode == "gradient" { super::colorfont::colors(c1, parse_hex(&prefs.color2), FONT_BANDS) } else { super::colorfont::colors(c1, c1, 1) };
    match super::colorfont::recolour(ttf, &colors) {
        Ok(f) => Some(f),
        Err(e) => {
            tracing::warn!("couldn't recolour the icon font: {e:#}");
            None
        }
    }
}

fn is_sheet(rel: &str) -> bool {
    rel.starts_with(SHEETS)
}

/// Recolour the icons on a sprite sheet, one shape at a time. A sheet mixes
/// flat white icons (logo, chat, menu glyphs) with artwork (avatars, Robux,
/// gradients); only shapes that are flat near-white get tinted.
/// The pixel scale of a sheet from its name (`img_set_2x_5.png` → 2).
pub fn sheet_scale(rel: &str) -> u32 {
    rel.rsplit('/').next().and_then(|n| n.strip_prefix("img_set_")).and_then(|n| n.split('x').next()).and_then(|n| n.parse().ok()).unwrap_or(1)
}

pub fn recolour_sheet(png: &[u8], scale: u32, prefs: &ModGeneratorPrefs) -> Option<Vec<u8>> {
    let mut px = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?.to_rgba8();
    let (w, h) = px.dimensions();
    let c1 = parse_hex(&prefs.color1);
    let c2 = if prefs.mode == "gradient" { parse_hex(&prefs.color2) } else { c1 };
    let idx = |x: u32, y: u32| (y * w + x) as usize;
    let mut seen = vec![false; (w * h) as usize];
    let mut stack = vec![];
    let mut changed = 0usize;
    for sy in 0..h {
        for sx in 0..w {
            if seen[idx(sx, sy)] || px.get_pixel(sx, sy)[3] < 8 {
                continue;
            }
            // Flood-fill one shape (8-connected).
            let mut shape = vec![];
            seen[idx(sx, sy)] = true;
            stack.push((sx, sy));
            while let Some((x, y)) = stack.pop() {
                shape.push((x, y));
                for (dx, dy) in [(-1i32, -1i32), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                    let (nx, ny) = (x as i32 + dx, y as i32 + dy);
                    if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                        continue;
                    }
                    let (nx, ny) = (nx as u32, ny as u32);
                    if !seen[idx(nx, ny)] && px.get_pixel(nx, ny)[3] >= 8 {
                        seen[idx(nx, ny)] = true;
                        stack.push((nx, ny));
                    }
                }
            }
            // Is it a flat white icon? Judge by its solid pixels.
            let (mut solid, mut white) = (0usize, 0usize);
            let (mut sum, mut sum2) = (0f64, 0f64);
            let (mut y0, mut y1) = (u32::MAX, 0);
            let (mut x0, mut x1) = (u32::MAX, 0);
            for &(x, y) in &shape {
                let [r, g, b, a] = px.get_pixel(x, y).0;
                y0 = y0.min(y);
                y1 = y1.max(y);
                x0 = x0.min(x);
                x1 = x1.max(x);
                if a < 200 {
                    continue;
                }
                solid += 1;
                let (r, g, b) = (r as f32, g as f32, b as f32);
                let max = r.max(g).max(b);
                let sat = if max == 0.0 { 0.0 } else { (max - r.min(g).min(b)) / max };
                if max >= 225.0 && sat < 0.1 {
                    white += 1;
                }
                let l = (0.299 * r + 0.587 * g + 0.114 * b) as f64;
                sum += l;
                sum2 += l * l;
            }
            if solid < 4 {
                continue;
            }
            let mean = sum / solid as f64;
            let sd = (sum2 / solid as f64 - mean * mean).max(0.0).sqrt();
            if (white as f64) < solid as f64 * 0.85 || sd > 12.0 {
                continue;
            }
            // Big filled shapes are backdrops, panels and masks, not icons:
            // tinting them colours whole menus (and bands soft gradients).
            let (bw, bh) = (x1 - x0 + 1, y1 - y0 + 1);
            let fill = shape.len() as f32 / (bw * bh) as f32;
            if bw > w / 8 && bh > w / 8 && fill > 0.5 {
                continue;
            }
            // Solid pieces bigger than an icon (~40pt) are slices of button
            // and panel backgrounds, which Roblox tints itself at runtime.
            let big = 40 * scale;
            if bw > big && bh > big && fill > 0.6 {
                continue;
            }
            let span = (y1 - y0).max(1) as f32;
            for &(x, y) in &shape {
                let p = px.get_pixel_mut(x, y);
                let [r, g, b, a] = p.0;
                let t = (y - y0) as f32 / span;
                let tint = [0, 1, 2].map(|i| c1[i] + (c2[i] - c1[i]) * t);
                let l = (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0;
                p.0 = [(tint[0] * l).round() as u8, (tint[1] * l).round() as u8, (tint[2] * l).round() as u8, a];
            }
            changed += 1;
        }
    }
    if changed == 0 {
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
    let json = serde_json::json!({ "p": p, "version": version, "v": 4 });
    let d = Sha1::digest(json.to_string().as_bytes());
    d.iter().take(6).map(|b| format!("{b:02x}")).collect()
}

/// The cached icon set for these settings, if it has been generated.
pub fn cached(version: &str, prefs: &ModGeneratorPrefs) -> Option<PathBuf> {
    let dir = cache_root().join(settings_key(prefs, version));
    dir.join(".files.json").exists().then_some(dir)
}

fn sources(prefs: &ModGeneratorPrefs) -> Vec<&'static str> {
    let mut v = vec!["content/textures/ui/", SHEETS];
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
        let out = if rel.starts_with(ICON_FONT) {
            recolour_font(&data, prefs)
        } else if is_sheet(&rel) {
            recolour_sheet(&data, sheet_scale(&rel), prefs)
        } else {
            recolour(&data, prefs)
        };
        if let Some(out) = out {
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
    let srcs = sources(prefs);
    for src in srcs.iter().copied().chain([ICON_FONT]) {
        for rel in super::mods::walk(&root.join(src)) {
            let rel = format!("{src}{}", super::mods::rel_str(&rel));
            if !wanted(&rel, &srcs) {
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

/// Generate from Roblox's Android APK, reading assets/<path>.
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
        .filter(|n| n.strip_prefix("assets/").is_some_and(|r| wanted(r, &srcs)))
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

#[cfg(test)]
mod tests {
    /// Recolour a real sprite sheet to PNG (visual check): SHEET_IN, SHEET_OUT.
    #[test]
    #[ignore]
    fn sheet_png() {
        let prefs = crate::settings::ModGeneratorPrefs { enabled: true, mode: "solid".into(), color1: "#ff3d6e".into(), color2: "#7a7a7a".into(), include_menus: true };
        let src = std::fs::read(std::env::var("SHEET_IN").unwrap()).unwrap();
        std::fs::write(std::env::var("SHEET_OUT").unwrap(), super::recolour_sheet(&src, super::sheet_scale(&std::env::var("SHEET_IN").unwrap()), &prefs).unwrap()).unwrap();
    }
}
