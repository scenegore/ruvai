//! Recolour the icon font Roblox's Android UI downloads.
//!
//! The top bar and most menus draw their icons with the BuilderIcons font,
//! which the Android app downloads by asset id (the copy in the APK is older
//! and unused) and keeps in the profile's content cache
//! (`cache/rbx-storage/<xx>/<hash>`). Before each launch the cached copies
//! are replaced with colour versions (see `colorfont`), and put back as
//! downloaded when the recolour is off.
//!
//! A cache entry is `RBXH`, a version, the key length (u32 at 8), the key and
//! a NUL at 0xc, then status, header length, a reserved word, body length and
//! the body's checksum (u32s), a reserved word, the headers and the body. The
//! checksum is xxHash32 with the engine's seed; a wrong one makes the engine
//! download the asset again.

use crate::settings::ModGeneratorPrefs;
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 4] = b"RBXH";
/// The seed the engine checksums cache bodies with.
const SEED: u32 = 0x00c4_e564;
/// The font's family name, as the `name` table stores it (UTF-16BE).
const FAMILY: &[u8] = b"\0B\0u\0i\0l\0d\0e\0r\0I\0c\0o\0n\0s";
/// Entries bigger than this aren't the icon font.
const MAX_FONT: u64 = 4 << 20;

pub fn xxh32(d: &[u8], seed: u32) -> u32 {
    const P1: u32 = 2654435761;
    const P2: u32 = 2246822519;
    const P3: u32 = 3266489917;
    const P4: u32 = 668265263;
    const P5: u32 = 374761393;
    let word = |i: usize| u32::from_le_bytes(d[i..i + 4].try_into().unwrap());
    let round = |acc: u32, w: u32| acc.wrapping_add(w.wrapping_mul(P2)).rotate_left(13).wrapping_mul(P1);
    let n = d.len();
    let mut i = 0;
    let mut h = if n >= 16 {
        let mut v = [seed.wrapping_add(P1).wrapping_add(P2), seed.wrapping_add(P2), seed, seed.wrapping_sub(P1)];
        while i + 16 <= n {
            for (k, acc) in v.iter_mut().enumerate() {
                *acc = round(*acc, word(i + 4 * k));
            }
            i += 16;
        }
        v[0].rotate_left(1).wrapping_add(v[1].rotate_left(7)).wrapping_add(v[2].rotate_left(12)).wrapping_add(v[3].rotate_left(18))
    } else {
        seed.wrapping_add(P5)
    };
    h = h.wrapping_add(n as u32);
    while i + 4 <= n {
        h = h.wrapping_add(word(i).wrapping_mul(P3)).rotate_left(17).wrapping_mul(P4);
        i += 4;
    }
    while i < n {
        h = h.wrapping_add((d[i] as u32).wrapping_mul(P5)).rotate_left(11).wrapping_mul(P1);
        i += 1;
    }
    h ^= h >> 15;
    h = h.wrapping_mul(P2);
    h ^= h >> 13;
    h = h.wrapping_mul(P3);
    h ^ (h >> 16)
}

/// A cache entry split into its header (everything before the body) and body.
struct Entry {
    head: Vec<u8>,
    body: Vec<u8>,
}

/// Where the 24-byte status block starts, for a key of `key_len` bytes.
fn block(key_len: usize) -> usize {
    0xd + key_len
}

impl Entry {
    fn parse(b: &[u8]) -> Result<Entry> {
        if b.len() < 0x25 || &b[..4] != MAGIC {
            bail!("not a cache entry");
        }
        let u32_at = |o: usize| -> Result<usize> { Ok(u32::from_le_bytes(b.get(o..o + 4).context("entry is cut short")?.try_into()?) as usize) };
        let key = u32_at(8)?;
        let s = block(key);
        let (hdrs, body) = (u32_at(s + 4)?, u32_at(s + 12)?);
        let start = 0x25 + key + hdrs;
        if start + body != b.len() {
            bail!("entry sizes don't add up");
        }
        Ok(Entry { head: b[..start].to_vec(), body: b[start..].to_vec() })
    }

    fn key_len(&self) -> usize {
        u32::from_le_bytes(self.head[8..12].try_into().unwrap()) as usize
    }

    /// The entry with `body` in place of its own, length and checksum set.
    fn with_body(&self, body: &[u8]) -> Vec<u8> {
        let mut head = self.head.clone();
        let s = block(self.key_len());
        head[s + 12..s + 16].copy_from_slice(&(body.len() as u32).to_le_bytes());
        head[s + 16..s + 20].copy_from_slice(&xxh32(body, SEED).to_le_bytes());
        let mut out = head;
        out.extend_from_slice(body);
        out
    }

    fn checksum_ok(&self) -> bool {
        let s = block(self.key_len());
        u32::from_le_bytes(self.head[s + 16..s + 20].try_into().unwrap()) == xxh32(&self.body, SEED)
    }
}

fn is_icon_font(body: &[u8]) -> bool {
    body.starts_with(&[0, 1, 0, 0]) && body.windows(FAMILY.len()).any(|w| w == FAMILY)
}

fn has_colour(body: &[u8]) -> bool {
    // The table directory: 12 bytes, then 16 per table (tag first).
    let n = body.get(4..6).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]) as usize);
    (0..n).any(|i| body.get(12 + 16 * i..16 + 16 * i) == Some(b"COLR"))
}

/// The cached icon-font entries in a profile.
fn entries(cache: &Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let Ok(dirs) = std::fs::read_dir(cache) else { return out };
    for d in dirs.flatten() {
        let Ok(files) = std::fs::read_dir(d.path()) else { continue };
        for f in files.flatten() {
            let p = f.path();
            let Ok(meta) = f.metadata() else { continue };
            if !meta.is_file() || meta.len() < 0x40 || meta.len() > MAX_FONT {
                continue;
            }
            // Cheap check first: the body of a key-less entry starts at 0x25.
            let mut head = [0u8; 0x29];
            let ok = std::fs::File::open(&p).and_then(|mut fh| std::io::Read::read_exact(&mut fh, &mut head)).is_ok();
            if !ok || &head[..4] != MAGIC {
                continue;
            }
            let keyless = head[8..12] == [0, 0, 0, 0];
            if keyless && head[0x25..0x29] != [0, 1, 0, 0] {
                continue;
            }
            if let Ok(b) = std::fs::read(&p) {
                if Entry::parse(&b).is_ok_and(|e| is_icon_font(&e.body)) {
                    out.push(p);
                }
            }
        }
    }
    out
}

/// Where the downloaded fonts are kept, to recolour from and to restore.
fn originals(home: &Path) -> PathBuf {
    home.join("ruvai-icon-fonts")
}

fn write_atomic(p: &Path, data: &[u8]) -> Result<()> {
    let tmp = p.with_extension("ruvai-tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, p)?;
    Ok(())
}

/// Recolour (or, with `prefs` off, restore) the icon fonts cached in the
/// profile at `home`. Returns how many entries were changed. Run it only
/// while the profile's game isn't running.
pub fn apply(home: &Path, prefs: &ModGeneratorPrefs, recolour: impl Fn(&[u8]) -> Option<Vec<u8>>) -> Result<usize> {
    let cache = home.join("cache/rbx-storage");
    let keep = originals(home);
    let mut changed = 0;
    for p in entries(&cache) {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let entry = Entry::parse(&std::fs::read(&p)?)?;
        let saved = keep.join(format!("{name}.ttf"));
        // A font without colour glyphs is as downloaded (Roblox may have
        // fetched a new one): keep it. A coloured one is ours: work from
        // the saved download.
        let original = if has_colour(&entry.body) {
            match std::fs::read(&saved) {
                Ok(b) => b,
                Err(_) => {
                    // Ours, but the download is gone: let Roblox fetch it again.
                    let _ = std::fs::remove_file(&p);
                    changed += 1;
                    continue;
                }
            }
        } else {
            if !entry.checksum_ok() {
                continue;
            }
            std::fs::create_dir_all(&keep)?;
            if std::fs::read(&saved).ok().as_deref() != Some(entry.body.as_slice()) {
                write_atomic(&saved, &entry.body)?;
            }
            entry.body.clone()
        };
        let want = if prefs.enabled { recolour(&original) } else { None }.unwrap_or(original);
        if want != entry.body {
            write_atomic(&p, &entry.with_body(&want))?;
            changed += 1;
        }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xxh32_matches_reference() {
        // Reference values (xxHash32, seed 0).
        assert_eq!(xxh32(b"", 0), 0x02cc5d05);
        assert_eq!(xxh32(b"abc", 0), 0x32d153ff);
        assert_eq!(xxh32(b"Nobody inspects the spammish repetition", 0), 0xe2293b2f);
    }

    fn entry(body: &[u8]) -> Vec<u8> {
        let mut b = MAGIC.to_vec();
        b.extend(2u32.to_le_bytes());
        b.extend(0u32.to_le_bytes()); // key length
        b.push(0);
        for v in [200, 0, 0, body.len() as u32, xxh32(body, SEED), 0] {
            b.extend((v as u32).to_le_bytes());
        }
        b.extend(body);
        b
    }

    #[test]
    fn rewrites_body_and_checksum() {
        let e = Entry::parse(&entry(b"hello world, this is a body")).unwrap();
        assert!(e.checksum_ok());
        let out = Entry::parse(&e.with_body(b"a longer replacement body than before")).unwrap();
        assert!(out.checksum_ok());
        assert_eq!(out.body, b"a longer replacement body than before");
    }

    #[test]
    fn recolours_and_restores() {
        let dir = std::env::temp_dir().join(format!("ruvai-icon-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let slot = dir.join("cache/rbx-storage/ab");
        std::fs::create_dir_all(&slot).unwrap();
        // A stand-in "font": TrueType magic, no tables, the family name.
        let mut font = vec![0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        font.extend(FAMILY);
        let p = slot.join("ab12");
        std::fs::write(&p, entry(&font)).unwrap();
        let coloured = |f: &[u8]| {
            let mut c = f.to_vec();
            // Pretend colour: one table record tagged COLR.
            c[4..6].copy_from_slice(&1u16.to_be_bytes());
            c.splice(12..12, *b"COLR\0\0\0\0\0\0\0\0\0\0\0\0");
            Some(c)
        };
        let on = ModGeneratorPrefs { enabled: true, ..Default::default() };
        assert_eq!(apply(&dir, &on, coloured).unwrap(), 1);
        let e = Entry::parse(&std::fs::read(&p).unwrap()).unwrap();
        assert!(e.checksum_ok() && has_colour(&e.body));
        // Again: nothing to do.
        assert_eq!(apply(&dir, &on, coloured).unwrap(), 0);
        // Off: the download is back.
        let off = ModGeneratorPrefs { enabled: false, ..Default::default() };
        assert_eq!(apply(&dir, &off, coloured).unwrap(), 1);
        assert_eq!(std::fs::read(&p).unwrap(), entry(&font));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod live_tests {
    /// `RUVAI_ICON_HOME=<droid profile>`: recolour that profile's cached
    /// icon fonts with the user's current settings.
    #[test]
    fn apply_to_profile() {
        let Some(home) = std::env::var_os("RUVAI_ICON_HOME") else { return };
        let prefs = crate::settings::settings().mod_generator;
        let n = super::apply(std::path::Path::new(&home), &prefs, |f| crate::engine::modgen::recolour_font(f, &prefs)).unwrap();
        eprintln!("{prefs:?}: {n} entries changed");
    }
}
