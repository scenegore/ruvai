//! Skybox mods.
//!
//! The Android client (what Ruvai Droid runs) reads its default sky from
//! `android/textures/sky/sky512_{bk,dn,ft,lf,rt,up}.tex`: KTX 1.1 files with
//! ETC1-compressed RGB and a full mip chain. Ruvai writes the same, either
//! from its own generated skies (presets, so no third-party art ships with
//! the app) or from six images the user picks. Results are cached under
//! `<data>/Skybox/<name>/` and copied into the mod set at launch.
//!
//! The desktop client (Windows, macOS and Ruvai Mac) reads
//! `PlatformContent/pc/textures/sky/` instead: DDS files with DXT1. Those are
//! made from the built sky the first time they're needed ([`desktop_face`]).
//!
//! Games that place their own Sky object keep theirs; this replaces the
//! default sky only.

use crate::paths;
use anyhow::{Context, Result, bail};
use image::{RgbaImage, imageops::FilterType};
use std::path::{Path, PathBuf};

pub const FACES: [&str; 6] = ["bk", "dn", "ft", "lf", "rt", "up"];

/// Where the client looks, relative to the asset overlay.
pub fn overlay_path(face: &str) -> String {
    format!("android/textures/sky/sky512_{face}.tex")
}

/// Where the desktop client looks, relative to its content folder.
pub fn desktop_path(face: &str) -> String {
    format!("PlatformContent/pc/textures/sky/sky512_{face}.tex")
}

pub fn root() -> PathBuf {
    paths::root().join("Skybox")
}

pub fn dir(name: &str) -> PathBuf {
    root().join(name)
}

/// True when all six faces are built for `name`.
pub fn ready(name: &str) -> bool {
    FACES.iter().all(|f| dir(name).join(format!("sky512_{f}.tex")).exists())
}

// ── Presets ─────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, Debug)]
pub struct Preset {
    pub id: &'static str,
    pub label: &'static str,
    pub zenith: [u8; 3],
    pub horizon: [u8; 3],
    pub ground: [u8; 3],
    /// Star density, 0 for none.
    pub stars: f32,
}

pub const PRESETS: &[Preset] = &[
    Preset { id: "night", label: "Starry night", zenith: [4, 7, 22], horizon: [28, 34, 72], ground: [6, 6, 12], stars: 0.0025 },
    Preset { id: "space", label: "Deep space", zenith: [2, 2, 6], horizon: [40, 14, 60], ground: [2, 2, 6], stars: 0.006 },
    Preset { id: "sunset", label: "Sunset", zenith: [44, 52, 126], horizon: [255, 138, 76], ground: [46, 26, 34], stars: 0.0 },
    Preset { id: "pastel", label: "Pastel", zenith: [140, 172, 255], horizon: [255, 200, 228], ground: [196, 186, 230], stars: 0.0 },
    Preset { id: "overcast", label: "Overcast", zenith: [120, 126, 134], horizon: [178, 182, 188], ground: [92, 94, 98], stars: 0.0 },
    Preset { id: "void", label: "Void (black)", zenith: [0, 0, 0], horizon: [0, 0, 0], ground: [0, 0, 0], stars: 0.0 },
];

pub fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

/// Colour for a direction's elevation (sin of the angle above the horizon).
fn sky_colour(p: &Preset, s: f32) -> [f32; 3] {
    let mix = |a: [u8; 3], b: [u8; 3], t: f32| -> [f32; 3] { [0, 1, 2].map(|i| a[i] as f32 + (b[i] as f32 - a[i] as f32) * t) };
    if s >= 0.0 { mix(p.horizon, p.zenith, s.powf(0.55)) } else { mix(p.horizon, p.ground, (-s).powf(0.4)) }
}

fn hash(a: u32, b: u32, c: u32) -> f32 {
    let mut h = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA77) ^ c.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h & 0xFFFF) as f32 / 65535.0
}

/// One face of a preset sky. Colour depends only on elevation, so faces meet
/// without seams whichever way the client orients them.
fn preset_face(p: &Preset, face: usize, size: u32) -> RgbaImage {
    let mut img = RgbaImage::new(size, size);
    let f = FACES[face];
    for y in 0..size {
        for x in 0..size {
            let u = (x as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            let v = (y as f32 + 0.5) / size as f32 * 2.0 - 1.0;
            // Elevation: sides go from +45° (top row) to -45°; up/down peak in the middle.
            let s = match f {
                "up" => 1.0 / (1.0 + u * u + v * v).sqrt(),
                "dn" => -1.0 / (1.0 + u * u + v * v).sqrt(),
                _ => -v / (1.0 + u * u + v * v).sqrt(),
            };
            let mut c = sky_colour(p, s);
            if p.stars > 0.0 && s > -0.05 {
                let r = hash(x, y, face as u32 + 1);
                if r < p.stars {
                    let b = 0.5 + 0.5 * hash(y, x, 99) * (s + 0.05).min(1.0).sqrt();
                    c = c.map(|ch| ch + (255.0 - ch) * b);
                }
            }
            img.put_pixel(x, y, image::Rgba([c[0] as u8, c[1] as u8, c[2] as u8, 255]));
        }
    }
    img
}

/// Build a preset's six faces (once; it's cached).
pub fn build_preset(id: &str) -> Result<()> {
    let p = preset(id).context("unknown sky preset")?;
    if ready(id) {
        return Ok(());
    }
    let faces: Vec<RgbaImage> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..6).map(|i| sc.spawn(move || preset_face(p, i, 512))).collect();
        hs.into_iter().map(|h| h.join().unwrap()).collect()
    });
    write_faces(&dir(id), &faces)
}

// ── Custom skies ────────────────────────────────────────────────────────────

/// Which face a file is, from its name (`sky_bk.png`, `back.jpg`, `top.png`…).
fn face_of(stem: &str) -> Option<usize> {
    let s = stem.to_lowercase();
    let names: [(&str, &str); 14] = [
        ("bottom", "dn"),
        ("front", "ft"),
        ("right", "rt"),
        ("back", "bk"),
        ("down", "dn"),
        ("left", "lf"),
        ("top", "up"),
        ("bk", "bk"),
        ("dn", "dn"),
        ("ft", "ft"),
        ("lf", "lf"),
        ("rt", "rt"),
        ("up", "up"),
        ("", ""),
    ];
    // Longest names first, so "left" isn't read as "ft". Short codes need
    // to stand alone or follow a separator (sky512_bk, sky-up).
    names.iter().filter(|(n, _)| !n.is_empty()).find(|(n, _)| {
        s == *n || [b'_', b'-', b' ', b'.'].iter().any(|sep| s.ends_with(&format!("{}{n}", *sep as char))) || (n.len() >= 4 && s.ends_with(n))
    }).map(|(_, f)| FACES.iter().position(|x| x == f).unwrap())
}

/// Import a folder holding six face images (or six ready `.tex` files) as the
/// custom sky. Returns how many faces were found.
pub fn import_folder(src: &Path) -> Result<()> {
    let mut images: [Option<PathBuf>; 6] = Default::default();
    let mut texes: [Option<PathBuf>; 6] = Default::default();
    for e in std::fs::read_dir(src)?.flatten() {
        let path = e.path();
        let Some(stem) = path.file_stem().map(|s| s.to_string_lossy().into_owned()) else { continue };
        let ext = path.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
        let Some(i) = face_of(&stem) else { continue };
        match ext.as_str() {
            "tex" => texes[i] = Some(path),
            "png" | "jpg" | "jpeg" | "webp" => images[i] = Some(path),
            _ => {}
        }
    }
    let out = dir("custom");
    if texes.iter().all(Option::is_some) {
        std::fs::create_dir_all(&out)?;
        for (i, t) in texes.iter().enumerate() {
            std::fs::copy(t.as_ref().unwrap(), out.join(format!("sky512_{}.tex", FACES[i])))?;
        }
        return Ok(());
    }
    let missing: Vec<&str> = (0..6).filter(|i| images[*i].is_none()).map(|i| FACES[i]).collect();
    if !missing.is_empty() {
        bail!("Missing faces: {}. Name the images bk, dn, ft, lf, rt, up (or back, down, front, left, right, top).", missing.join(", "));
    }
    let mut faces = vec![];
    for p in images.iter().flatten() {
        let img = image::open(p).with_context(|| format!("couldn't read {}", p.display()))?.to_rgba8();
        faces.push(if img.width() == 1024 && img.height() == 1024 { img } else { image::imageops::resize(&img, 1024, 1024, FilterType::Triangle) });
    }
    write_faces(&out, &faces)
}

fn write_faces(out: &Path, faces: &[RgbaImage]) -> Result<()> {
    let tmp = out.with_extension("building");
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp)?;
    // One thread per face.
    let encoded: Vec<Vec<u8>> = std::thread::scope(|sc| {
        let hs: Vec<_> = faces.iter().map(|f| sc.spawn(move || ktx_etc1(f))).collect();
        hs.into_iter().map(|h| h.join().unwrap_or_default()).collect()
    });
    for (i, k) in encoded.iter().enumerate() {
        std::fs::write(tmp.join(format!("sky512_{}.tex", FACES[i])), k)?;
    }
    let _ = std::fs::remove_dir_all(out);
    std::fs::rename(&tmp, out)?;
    Ok(())
}

// ── KTX 1.1 + ETC1 ──────────────────────────────────────────────────────────

/// A KTX 1.1 file: ETC1 RGB, full mip chain (as the client's own skies).
pub fn ktx_etc1(img: &RgbaImage) -> Vec<u8> {
    let (w, h) = img.dimensions();
    let levels = 32 - w.max(h).leading_zeros();
    let mut out = Vec::with_capacity((w * h) as usize * 2 / 3 + 1024);
    out.extend_from_slice(&[0xAB, 0x4B, 0x54, 0x58, 0x20, 0x31, 0x31, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A]);
    for v in [0x0403_0201u32, 0, 1, 0, 0x8D64 /* ETC1_RGB8_OES */, 0x1907 /* RGB */, w, h, 0, 0, 1, levels, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    let mut level = img.clone();
    for _ in 0..levels {
        let data = etc1_image(&level);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&data);
        let (lw, lh) = level.dimensions();
        if lw == 1 && lh == 1 {
            break;
        }
        level = image::imageops::resize(&level, (lw / 2).max(1), (lh / 2).max(1), FilterType::Triangle);
    }
    out
}

fn etc1_image(img: &RgbaImage) -> Vec<u8> {
    let (w, h) = img.dimensions();
    let (bw, bh) = (w.div_ceil(4), h.div_ceil(4));
    let mut out = Vec::with_capacity((bw * bh * 8) as usize);
    for by in 0..bh {
        for bx in 0..bw {
            let mut px = [[0u8; 3]; 16];
            for y in 0..4 {
                for x in 0..4 {
                    let p = img.get_pixel((bx * 4 + x).min(w - 1), (by * 4 + y).min(h - 1));
                    px[(y * 4 + x) as usize] = [p[0], p[1], p[2]];
                }
            }
            out.extend_from_slice(&etc1_block(&px).to_be_bytes());
        }
    }
    out
}

const TABLES: [[i32; 2]; 8] = [[2, 8], [5, 17], [9, 29], [13, 42], [18, 60], [24, 80], [33, 106], [47, 183]];

fn expand4(c: i32) -> i32 {
    c * 17
}
fn expand5(c: i32) -> i32 {
    (c << 3) | (c >> 2)
}

/// Best table and per-pixel modifiers for one half-block, trying each of
/// the candidate base codes (`expand` turns a code into 8-bit).
/// Returns (error, code, table, [(pixel, modifier)]).
fn fit_half(pixels: &[(usize, [u8; 3])], candidates: &[[i32; 3]], expand: fn(i32) -> i32) -> (u32, [i32; 3], u8, Vec<(usize, u8)>) {
    let mut best = (u32::MAX, [0; 3], 0u8, vec![]);
    for code in candidates {
        let base = code.map(expand);
        for (t, tab) in TABLES.iter().enumerate() {
            let mods = [tab[0], tab[1], -tab[0], -tab[1]];
            let mut err = 0u32;
            let mut idx = Vec::with_capacity(pixels.len());
            for (i, p) in pixels {
                let mut be = u32::MAX;
                let mut bi = 0u8;
                for (k, m) in mods.iter().enumerate() {
                    let e: u32 = (0..3)
                        .map(|c| {
                            let v = (base[c] + m).clamp(0, 255) - p[c] as i32;
                            (v * v) as u32
                        })
                        .sum();
                    if e < be {
                        be = e;
                        bi = k as u8;
                    }
                }
                err += be;
                idx.push((*i, bi));
                if err >= best.0 {
                    break;
                }
            }
            if err < best.0 {
                best = (err, *code, t as u8, idx);
            }
        }
    }
    best
}

/// Base codes near a half-block's average, at `levels` steps per channel.
fn near_codes(pixels: &[(usize, [u8; 3])], levels: i32) -> Vec<[i32; 3]> {
    let n = pixels.len() as f32;
    let step = 255.0 / (levels - 1) as f32;
    let avg = [0, 1, 2].map(|c| pixels.iter().map(|(_, p)| p[c] as f32).sum::<f32>() / n);
    let near = avg.map(|a| (a / step).round() as i32);
    [0, -1, 1].iter().map(|d| near.map(|c| (c + d).clamp(0, levels - 1))).collect()
}

fn etc1_block(px: &[[u8; 3]; 16]) -> u64 {
    let mut best: Option<(u32, u64)> = None;
    for flip in [0u64, 1] {
        // Pixel i (= x*4 + y in ETC's column order) belongs to half 0 or 1.
        let half = |x: usize, y: usize| if flip == 0 { (x >= 2) as usize } else { (y >= 2) as usize };
        let mut groups: [Vec<(usize, [u8; 3])>; 2] = [vec![], vec![]];
        for y in 0..4 {
            for x in 0..4 {
                groups[half(x, y)].push((x * 4 + y, px[y * 4 + x]));
            }
        }
        let mut consider = |err: u32, hi: u64, a: &[(usize, u8)], b: &[(usize, u8)]| {
            if best.is_some_and(|(e, _)| e <= err) {
                return;
            }
            let mut lo: u64 = 0;
            for (i, k) in a.iter().chain(b.iter()) {
                // Modifier order +a, +b, -a, -b  →  (msb, lsb) = (k >> 1, k & 1).
                lo |= ((*k as u64 >> 1) & 1) << (16 + i);
                lo |= (*k as u64 & 1) << i;
            }
            best = Some((err, hi << 32 | lo));
        };
        // Individual mode: two 4-bit colours.
        let a = fit_half(&groups[0], &near_codes(&groups[0], 16), expand4);
        let b = fit_half(&groups[1], &near_codes(&groups[1], 16), expand4);
        let c = |v: i32| v as u64;
        let hi = c(a.1[0]) << 28 | c(b.1[0]) << 24 | c(a.1[1]) << 20 | c(b.1[1]) << 16 | c(a.1[2]) << 12 | c(b.1[2]) << 8 | (a.2 as u64) << 5 | (b.2 as u64) << 2 | flip;
        consider(a.0.saturating_add(b.0), hi, &a.3, &b.3);
        // Differential mode: a 5-bit colour and a second within -4..=3 of it
        // (finer steps, which is what smooth skies need).
        let a = fit_half(&groups[0], &near_codes(&groups[0], 32), expand5);
        let want = near_codes(&groups[1], 32);
        let cands: Vec<[i32; 3]> = want.iter().map(|w| [0, 1, 2].map(|i| (w[i] - a.1[i]).clamp(-4, 3) + a.1[i])).collect();
        let b = fit_half(&groups[1], &cands, expand5);
        let d = [0, 1, 2].map(|i| ((b.1[i] - a.1[i]) & 7) as u64);
        let hi = c(a.1[0]) << 27 | d[0] << 24 | c(a.1[1]) << 19 | d[1] << 16 | c(a.1[2]) << 11 | d[2] << 8 | (a.2 as u64) << 5 | (b.2 as u64) << 2 | 2 | flip;
        consider(a.0.saturating_add(b.0), hi, &a.3, &b.3);
    }
    best.unwrap().1
}

/// Decode one ETC1 block back to RGB.
fn etc1_decode(block: u64) -> [[u8; 3]; 16] {
    let hi = (block >> 32) as u32;
    let lo = block as u32;
    let flip = hi & 1;
    let b4 = |s: u32| ((hi >> s) & 15) as i32 * 17;
    let base = if hi & 2 == 0 {
        [[b4(28), b4(20), b4(12)], [b4(24), b4(16), b4(8)]]
    } else {
        // Differential: 5-bit base + signed 3-bit delta.
        let c5 = |s: u32| ((hi >> s) & 31) as i32;
        let d3 = |s: u32| (((hi >> s) & 7) as i32 ^ 4) - 4;
        let x = |c: i32| (c << 3) | (c >> 2);
        let a = [c5(27), c5(19), c5(11)];
        let b = [a[0] + d3(24), a[1] + d3(16), a[2] + d3(8)];
        [a.map(x), b.map(x)]
    };
    let tab = [((hi >> 5) & 7) as usize, ((hi >> 2) & 7) as usize];
    let mut out = [[0u8; 3]; 16];
    for x in 0..4 {
        for y in 0..4 {
            let i = x * 4 + y;
            let h = if flip == 0 { (x >= 2) as usize } else { (y >= 2) as usize };
            let k = (((lo >> (16 + i)) & 1) << 1 | ((lo >> i) & 1)) as usize;
            let t = TABLES[tab[h]];
            let m = [t[0], t[1], -t[0], -t[1]][k];
            out[y * 4 + x] = [0, 1, 2].map(|c| (base[h][c] + m).clamp(0, 255) as u8);
        }
    }
    out
}

// ── Desktop: DDS + DXT1 ─────────────────────────────────────────────────────

/// A built face for the desktop client, converted once and cached.
pub fn desktop_face(name: &str, face: &str) -> Result<Vec<u8>> {
    let src = dir(name).join(format!("sky512_{face}.tex"));
    let data = std::fs::read(&src)?;
    // A desktop sky the user imported is already right.
    if data.starts_with(b"DDS ") {
        return Ok(data);
    }
    let cached = dir(name).join(format!("sky512_{face}.dds"));
    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if modified(&cached).is_some_and(|c| modified(&src).is_some_and(|s| c >= s)) {
        return Ok(std::fs::read(cached)?);
    }
    let dds = dds_dxt1(&ktx_image(&data)?);
    std::fs::write(&cached, &dds)?;
    Ok(dds)
}

/// The full-size image in an ETC1 KTX file.
fn ktx_image(k: &[u8]) -> Result<RgbaImage> {
    let u = |o: usize| k.get(o..o + 4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).context("the sky file is cut short");
    if !k.starts_with(&[0xAB, 0x4B, 0x54, 0x58]) || u(28)? != 0x8D64 {
        bail!("not an ETC1 sky file");
    }
    let (w, h, start) = (u(36)?, u(40)?, 68 + u(60)? as usize);
    if w == 0 || h == 0 || w > 4096 || h > 4096 {
        bail!("the sky file has an odd size");
    }
    let bw = w.div_ceil(4);
    let blocks = (bw * h.div_ceil(4)) as usize;
    let data = k.get(start..start.saturating_add(blocks * 8)).context("the sky file is cut short")?;
    let mut img = RgbaImage::new(w, h);
    for (b, raw) in data.chunks_exact(8).enumerate() {
        let (bx, by) = (b as u32 % bw * 4, b as u32 / bw * 4);
        for (i, p) in etc1_decode(u64::from_be_bytes(raw.try_into().unwrap())).iter().enumerate() {
            let (x, y) = (bx + i as u32 % 4, by + i as u32 / 4);
            if x < w && y < h {
                img.put_pixel(x, y, image::Rgba([p[0], p[1], p[2], 255]));
            }
        }
    }
    Ok(img)
}

/// A DDS file: DXT1 with a full mip chain, laid out like the client's own.
fn dds_dxt1(img: &RgbaImage) -> Vec<u8> {
    let (w, h) = img.dimensions();
    let levels = 32 - w.max(h).leading_zeros();
    let mut head = [0u32; 31];
    head[0] = 124;
    head[1] = 0x000A_1007; // caps, size, pixel format, mip count, linear size
    head[2] = h;
    head[3] = w;
    head[4] = w.div_ceil(4) * h.div_ceil(4) * 8;
    head[6] = levels;
    head[18] = 32;
    head[19] = 4; // has a four-letter code
    head[20] = u32::from_le_bytes(*b"DXT1");
    head[26] = 0x0040_1008; // texture with mips
    let mut out = b"DDS ".to_vec();
    out.extend(head.iter().flat_map(|v| v.to_le_bytes()));
    let mut level = img.clone();
    loop {
        let (lw, lh) = level.dimensions();
        for by in 0..lh.div_ceil(4) {
            for bx in 0..lw.div_ceil(4) {
                let px: [[u8; 3]; 16] = std::array::from_fn(|i| {
                    let p = level.get_pixel((bx * 4 + i as u32 % 4).min(lw - 1), (by * 4 + i as u32 / 4).min(lh - 1));
                    [p[0], p[1], p[2]]
                });
                out.extend_from_slice(&dxt1_block(&px));
            }
        }
        if lw == 1 && lh == 1 {
            return out;
        }
        level = image::imageops::resize(&level, (lw / 2).max(1), (lh / 2).max(1), FilterType::Triangle);
    }
}

fn to565(c: [u8; 3]) -> u16 {
    let q = |v: u8, max: u32| ((v as u32 * max + 127) / 255) as u16;
    q(c[0], 31) << 11 | q(c[1], 63) << 5 | q(c[2], 31)
}

fn from565(c: u16) -> [i32; 3] {
    let (r, g, b) = ((c >> 11) as i32, (c >> 5 & 63) as i32, (c & 31) as i32);
    [r << 3 | r >> 2, g << 2 | g >> 4, b << 3 | b >> 2]
}

/// The four colours a block can use (always the opaque, four-colour mode).
fn dxt1_palette(c0: u16, c1: u16) -> [[i32; 3]; 4] {
    let (a, b) = (from565(c0), from565(c1));
    [a, b, std::array::from_fn(|i| (2 * a[i] + b[i]) / 3), std::array::from_fn(|i| (a[i] + 2 * b[i]) / 3)]
}

fn dxt1_block(px: &[[u8; 3]; 16]) -> [u8; 8] {
    // The two pixels furthest apart are the ends of the colour line.
    let dist = |a: [i32; 3], b: [i32; 3]| (0..3).map(|i| (a[i] - b[i]).pow(2)).sum::<i32>();
    let wide = |p: [u8; 3]| p.map(i32::from);
    let mut ends = (px[0], px[0], -1);
    for i in 0..16 {
        for j in i + 1..16 {
            let d = dist(wide(px[i]), wide(px[j]));
            if d > ends.2 {
                ends = (px[i], px[j], d);
            }
        }
    }
    let (x, y) = (to565(ends.0), to565(ends.1));
    // First end larger = four-colour mode; equal ends only ever use index 0.
    let (c0, c1) = (x.max(y), x.min(y));
    let pal = dxt1_palette(c0, c1);
    let mut bits = 0u32;
    if c0 != c1 {
        for (i, p) in px.iter().enumerate() {
            let k = (0..4).min_by_key(|k| dist(pal[*k], wide(*p))).unwrap();
            bits |= (k as u32) << (2 * i);
        }
    }
    let mut out = [0; 8];
    out[..2].copy_from_slice(&c0.to_le_bytes());
    out[2..4].copy_from_slice(&c1.to_le_bytes());
    out[4..].copy_from_slice(&bits.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn etc1_roundtrip_is_close() {
        let mut px = [[0u8; 3]; 16];
        // A sky-like gradient across the block.
        for (i, p) in px.iter_mut().enumerate() {
            let (x, y) = (i % 4, i / 4);
            *p = [(60 + y * 6) as u8, (80 + y * 5 + x) as u8, (200 - y * 4) as u8];
        }
        let d = etc1_decode(etc1_block(&px));
        let err: i32 = px.iter().zip(d.iter()).flat_map(|(a, b)| (0..3).map(move |c| (a[c] as i32 - b[c] as i32).abs())).max().unwrap();
        assert!(err <= 12, "max channel error {err}");
        // A flat colour that 4-bit bases plus a modifier can hit closely.
        let flat = [[17 * 5 + 2, 17 * 9 - 2, 17 * 12 + 2]; 16];
        let d = etc1_decode(etc1_block(&flat));
        assert!(d.iter().all(|p| (0..3).all(|c| (p[c] as i32 - flat[0][c] as i32).abs() <= 3)), "{:?}", d[0]);
    }

    #[test]
    fn ktx_layout_matches_client() {
        let img = RgbaImage::from_pixel(64, 64, image::Rgba([10, 20, 30, 255]));
        let k = ktx_etc1(&img);
        assert_eq!(&k[..12], &[0xAB, 0x4B, 0x54, 0x58, 0x20, 0x31, 0x31, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A]);
        let u = |o: usize| u32::from_le_bytes(k[o..o + 4].try_into().unwrap());
        assert_eq!(u(28), 0x8D64);
        assert_eq!(u(56), 7); // 64 → 1: 7 levels
        assert_eq!(u(64), 64 * 64 / 2); // first level, 4 bits per pixel
        // 64,32,16,8,4 → full blocks; 2 and 1 → one block each.
        let total: usize = [64usize, 32, 16, 8, 4, 2, 1].iter().map(|s| s.div_ceil(4).pow(2) * 8 + 4).sum();
        assert_eq!(k.len(), 64 + total);
    }

    /// Decode a real client sky face to PNG (checks the bit layout by eye).
    #[test]
    #[ignore]
    fn decode_real_face() {
        let path = std::env::var("SKY_TEX").unwrap();
        let k = std::fs::read(path).unwrap();
        let u = |o: usize| u32::from_le_bytes(k[o..o + 4].try_into().unwrap());
        let (w, h) = (u(36), u(40));
        let data = &k[68..];
        let mut img = RgbaImage::new(w, h);
        let bw = w / 4;
        for b in 0..(w / 4 * h / 4) {
            let block = u64::from_be_bytes(data[b as usize * 8..b as usize * 8 + 8].try_into().unwrap());
            let px = etc1_decode(block);
            for (i, p) in px.iter().enumerate() {
                img.put_pixel((b % bw) * 4 + i as u32 % 4, (b / bw) * 4 + i as u32 / 4, image::Rgba([p[0], p[1], p[2], 255]));
            }
        }
        img.save(std::env::var("SKY_OUT").unwrap()).unwrap();
    }

    /// Encode a preset face and decode it back to PNG (visual check).
    #[test]
    #[ignore]
    fn preset_roundtrip_png() {
        let out = std::env::var("SKY_OUT").unwrap();
        for id in ["sunset", "night"] {
            let face = preset_face(preset(id).unwrap(), 0, 256);
            let k = ktx_etc1(&face);
            let dir = std::env::temp_dir().join(format!("sky-{id}.tex"));
            std::fs::write(&dir, &k).unwrap();
            let mut img = RgbaImage::new(256, 256);
            let data = &k[68..];
            for b in 0..(64 * 64) {
                let px = etc1_decode(u64::from_be_bytes(data[b * 8..b * 8 + 8].try_into().unwrap()));
                for (i, p) in px.iter().enumerate() {
                    img.put_pixel((b as u32 % 64) * 4 + i as u32 % 4, (b as u32 / 64) * 4 + i as u32 / 4, image::Rgba([p[0], p[1], p[2], 255]));
                }
            }
            img.save(format!("{out}/{id}.png")).unwrap();
        }
    }

    #[test]
    fn desktop_sky_keeps_its_colours() {
        let face = preset_face(preset("sunset").unwrap(), 0, 64);
        let back = ktx_image(&ktx_etc1(&face)).unwrap();
        let d = dds_dxt1(&back);
        let mut worst = 0;
        for (b, raw) in d[128..128 + 16 * 16 * 8].chunks_exact(8).enumerate() {
            let pal = dxt1_palette(u16::from_le_bytes([raw[0], raw[1]]), u16::from_le_bytes([raw[2], raw[3]]));
            let bits = u32::from_le_bytes(raw[4..].try_into().unwrap());
            for i in 0..16 {
                let want = face.get_pixel((b as u32 % 16) * 4 + i % 4, (b as u32 / 16) * 4 + i / 4);
                let got = pal[(bits >> (2 * i) & 3) as usize];
                worst = (0..3).map(|c| (got[c] - want[c] as i32).abs()).max().unwrap().max(worst);
            }
        }
        assert!(worst <= 20, "max channel error {worst}");
    }

    #[test]
    fn desktop_layout_matches_client() {
        // The header of the client's own 1024x1024 sky512_ft.tex.
        let d = dds_dxt1(&RgbaImage::from_pixel(1024, 1024, image::Rgba([1, 2, 3, 255])));
        let u = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
        assert_eq!(d.len(), 699_192);
        assert_eq!([u(0), u(4), u(8), u(12), u(16), u(20), u(28)], [0x2053_4444, 124, 0xA1007, 1024, 1024, 0x80000, 11]);
        assert_eq!([u(76), u(80), u(84), u(108)], [32, 4, 0x3154_5844, 0x401008]);
    }

    #[test]
    fn damaged_sky_files_are_refused() {
        let k = ktx_etc1(&RgbaImage::new(16, 16));
        assert!(ktx_image(&k).is_ok());
        assert!(ktx_image(&k[..80]).is_err());
        assert!(ktx_image(b"nonsense").is_err());
    }

    #[test]
    fn face_names() {
        assert_eq!(face_of("sky512_bk"), Some(0));
        assert_eq!(face_of("Top"), Some(5));
        assert_eq!(face_of("my-sky-left"), Some(3));
        assert_eq!(face_of("readme"), None);
    }
}

#[cfg(test)]
mod timing {
    #[test]
    #[ignore]
    fn time_preset_face() {
        let t = std::time::Instant::now();
        let f = super::preset_face(super::preset("sunset").unwrap(), 0, 512);
        let k = super::ktx_etc1(&f);
        eprintln!("one 512 face: {:?} ({} bytes)", t.elapsed(), k.len());
    }
}
