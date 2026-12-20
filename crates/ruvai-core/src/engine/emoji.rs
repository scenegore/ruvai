//! Emoji sets: a colour font put in place of Roblox's TwemojiMozilla.ttf.
//!
//! Roblox draws colour fonts of one kind only: COLR version 0 (layers of
//! solid-colour glyphs, like its own Twemoji). COLR v1 fonts show nothing and
//! bitmap ones (CBDT, sbix) show nothing either, so fonts are checked before
//! they're used.

use crate::paths;
use anyhow::{Context, Result, bail};
use std::path::PathBuf;

/// Where the emoji font goes (the Roblox player's and the Android app's).
pub const TARGET: &str = "content/fonts/TwemojiMozilla.ttf";

pub struct Preset {
    pub id: &'static str,
    pub name: &'static str,
    pub credit: &'static str,
    url: &'static str,
}

pub const PRESETS: &[Preset] = &[Preset {
    id: "openmoji",
    name: "OpenMoji",
    credit: "OpenMoji by HfG Schwäbisch Gmünd, CC BY-SA 4.0",
    url: "https://raw.githubusercontent.com/hfg-gmuend/openmoji/master/font/OpenMoji-color-glyf_colr_0/OpenMoji-color-glyf_colr_0.ttf",
}, Preset {
    id: "catmoji",
    name: "Catmoji",
    credit: "Catmoji, a cat take on Twemoji (Twemoji graphics CC BY 4.0), from niksavc/rbxcustom-fontemojis",
    url: "https://raw.githubusercontent.com/niksavc/rbxcustom-fontemojis/main/Catmoji.ttf",
}];

/// The id the user's own font is kept under.
pub const CUSTOM: &str = "custom";

pub fn path(id: &str) -> PathBuf {
    paths::root().join("Emoji").join(format!("{id}.ttf"))
}

pub fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

/// Whether Roblox can draw this font's emoji in colour.
pub fn check(b: &[u8]) -> Result<()> {
    let u16_at = |o: usize| -> Option<usize> { b.get(o..o + 2).map(|x| u16::from_be_bytes([x[0], x[1]]) as usize) };
    let u32_at = |o: usize| -> Option<usize> { b.get(o..o + 4).map(|x| u32::from_be_bytes([x[0], x[1], x[2], x[3]]) as usize) };
    match b.get(..4) {
        Some([0, 1, 0, 0]) | Some(b"true") => {}
        Some(b"OTTO") => bail!("this is a CFF (OpenType) font: Roblox draws colour emoji only from TrueType fonts"),
        Some(b"wOFF") | Some(b"wOF2") => bail!("this is a web font (WOFF): pick the .ttf version"),
        _ => bail!("this isn't a font file"),
    }
    let n = u16_at(4).context("the font is cut short")?;
    let tables: Vec<(&[u8], usize)> = (0..n).filter_map(|i| Some((b.get(12 + 16 * i..16 + 16 * i)?, u32_at(12 + 16 * i + 8)?))).collect();
    let find = |tag: &[u8]| tables.iter().find(|(t, _)| *t == tag).map(|(_, off)| *off);
    let Some(colr) = find(b"COLR") else {
        if find(b"CBDT").is_some() || find(b"sbix").is_some() {
            bail!("this is a bitmap emoji font (CBDT/sbix), which Roblox can't draw: it needs a COLR v0 font");
        }
        if find(b"SVG ").is_some() {
            bail!("this is an SVG emoji font, which Roblox can't draw: it needs a COLR v0 font");
        }
        bail!("this font has no colour emoji: Roblox needs a COLR v0 font");
    };
    if u16_at(colr) != Some(0) {
        bail!("this is a COLR v1 emoji font, which Roblox can't draw: it needs COLR v0 (e.g. OpenMoji's \"glyf_colr_0\" build)");
    }
    if find(b"CPAL").is_none() || find(b"glyf").is_none() {
        bail!("this colour font is incomplete (no CPAL or glyf table)");
    }
    Ok(())
}

/// Download a preset (if it isn't already) and return its file.
pub async fn fetch(id: &str) -> Result<PathBuf> {
    let p = preset(id).with_context(|| format!("no emoji set called {id}"))?;
    let dest = path(id);
    if dest.is_file() {
        return Ok(dest);
    }
    let bytes = crate::http::CLIENT.get(p.url).send().await?.error_for_status()?.bytes().await?;
    check(&bytes).with_context(|| format!("the {} download isn't usable", p.name))?;
    std::fs::create_dir_all(dest.parent().unwrap())?;
    let tmp = dest.with_extension("part");
    std::fs::write(&tmp, &bytes)?;
    std::fs::rename(&tmp, &dest)?;
    Ok(dest)
}

/// Use the user's own font file.
pub fn import(file: &std::path::Path) -> Result<()> {
    let b = std::fs::read(file)?;
    check(&b)?;
    let dest = path(CUSTOM);
    std::fs::create_dir_all(dest.parent().unwrap())?;
    std::fs::write(dest, b)?;
    Ok(())
}

/// The emoji font the game uses now: the chosen set, else Roblox's own
/// (read from the installed app). For showing the same emoji in Ruvai.
pub fn in_game_font() -> Option<Vec<u8>> {
    use std::io::Read;
    if let Some(b) = crate::settings::settings().mods.emoji.as_deref().and_then(chosen) {
        return Some(b);
    }
    for apk in super::roblox_apk::installed()?.apks() {
        let Ok(file) = std::fs::File::open(&apk) else { continue };
        let Ok(mut z) = zip::ZipArchive::new(std::io::BufReader::new(file)) else { continue };
        if let Ok(mut f) = z.by_name(&format!("assets/{TARGET}")) {
            let mut v = vec![];
            if f.read_to_end(&mut v).is_ok() {
                return Some(v);
            }
        }
    }
    None
}

/// The font for the chosen set, if it's in place.
pub fn chosen(id: &str) -> Option<Vec<u8>> {
    std::fs::read(path(id)).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn font(tags: &[&[u8; 4]], colr_version: u16) -> Vec<u8> {
        let mut b = vec![0, 1, 0, 0];
        b.extend((tags.len() as u16).to_be_bytes());
        b.extend([0; 6]);
        let data_at = 12 + 16 * tags.len();
        for (i, t) in tags.iter().enumerate() {
            b.extend(*t);
            b.extend([0; 4]);
            b.extend(((data_at + 4 * i) as u32).to_be_bytes());
            b.extend(4u32.to_be_bytes());
        }
        for t in tags {
            if *t == b"COLR" {
                b.extend(colr_version.to_be_bytes());
                b.extend([0, 0]);
            } else {
                b.extend([0; 4]);
            }
        }
        b
    }

    #[test]
    fn checks_formats() {
        assert!(check(&font(&[b"COLR", b"CPAL", b"glyf"], 0)).is_ok());
        assert!(check(&font(&[b"COLR", b"CPAL", b"glyf"], 1)).unwrap_err().to_string().contains("COLR v1"));
        assert!(check(&font(&[b"CBDT", b"CBLC", b"glyf"], 0)).unwrap_err().to_string().contains("bitmap"));
        assert!(check(&font(&[b"glyf"], 0)).is_err());
        assert!(check(b"wOF2....").is_err());
    }

    /// `RUVAI_TEST_EMOJI=<ttf>`: check a real font.
    #[test]
    fn real_font() {
        let Some(p) = std::env::var_os("RUVAI_TEST_EMOJI") else { return };
        for f in std::env::split_paths(&p) {
            eprintln!("{}: {:?}", f.display(), check(&std::fs::read(&f).unwrap()).map_err(|e| e.to_string()));
        }
    }
}

#[cfg(test)]
mod live_tests {
    /// `RUVAI_EMOJI_ROOT=<data folder whose settings pick an emoji set>`:
    /// download it and write the mod overlay to `<folder>/overlay`.
    #[tokio::test(flavor = "multi_thread")]
    async fn fetch_and_apply() {
        let Some(root) = std::env::var_os("RUVAI_EMOJI_ROOT") else { return };
        let root = std::path::PathBuf::from(root);
        crate::paths::set_root(root.clone());
        let s = crate::settings::settings();
        let id = s.mods.emoji.clone().expect("settings pick no emoji set");
        let f = super::fetch(&id).await.unwrap();
        eprintln!("fetched {}", f.display());
        let set = super::super::mods::collect(&s, None, super::super::mods::FontSource::None);
        assert!(set.contains_key(super::TARGET));
        super::super::mods::apply_to_overlay(&root.join("overlay"), &set).unwrap();
    }
}
