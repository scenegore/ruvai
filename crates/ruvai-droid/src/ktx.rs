//! Sky textures the GPU can draw.
//!
//! The Android app's skies (`android/textures/sky/*.tex`) are KTX 1.1 files
//! of ETC1-compressed cube faces. Desktop GPUs have no ETC1, and while the
//! engine copes for ordinary textures, a cube sky made of ETC1 faces comes
//! out black (Murder Mystery 2's lobby, for one). Ruvai hands the engine
//! those faces as uncompressed RGBA8 KTX instead, decoded here, so the
//! default sky and every sky mod show as they should.

/// KTX 1.1's file identifier.
const MAGIC: [u8; 12] = [0xAB, 0x4B, 0x54, 0x58, 0x20, 0x31, 0x31, 0xBB, 0x0D, 0x0A, 0x1A, 0x0A];
const GL_ETC1_RGB8_OES: u32 = 0x8D64;
const GL_UNSIGNED_BYTE: u32 = 0x1401;
const GL_RGBA: u32 = 0x1908;
const GL_RGBA8: u32 = 0x8058;

/// Is `rel` (a path under `assets/`) one of the sky faces?
pub fn is_sky(rel: &str) -> bool {
    rel.starts_with("android/textures/sky/") && rel.ends_with(".tex")
}

/// An ETC1 KTX turned into an RGBA8 KTX with a full mip chain; `None` when
/// `data` isn't an ETC1 KTX (already uncompressed, say), so it's used as is.
pub fn etc1_to_rgba(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 64 || data[..12] != MAGIC {
        return None;
    }
    let word = |i: usize| u32::from_le_bytes(data[12 + i * 4..16 + i * 4].try_into().unwrap());
    if word(0) != 0x0403_0201 || word(4) != GL_ETC1_RGB8_OES {
        return None;
    }
    let (w, h) = (word(6) as usize, word(7) as usize);
    let kv = word(12) as usize;
    let start = 64 + kv + 4;
    let need = w.div_ceil(4) * h.div_ceil(4) * 8;
    if w == 0 || h == 0 || data.len() < start + need {
        return None;
    }
    Some(rgba_ktx(w, h, decode_etc1(&data[start..start + need], w, h)))
}

/// RGBA pixels of an ETC1 image (blocks in rows, each block big-endian).
fn decode_etc1(blocks: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut px = vec![255u8; w * h * 4];
    let bw = w.div_ceil(4);
    for (i, b) in blocks.chunks_exact(8).enumerate() {
        let (bx, by) = (i % bw * 4, i / bw * 4);
        let block = decode_block(u64::from_be_bytes(b.try_into().unwrap()));
        for (j, rgb) in block.iter().enumerate() {
            let (x, y) = (bx + j % 4, by + j / 4);
            if x < w && y < h {
                px[(y * w + x) * 4..(y * w + x) * 4 + 3].copy_from_slice(rgb);
            }
        }
    }
    px
}

const TABLES: [[i32; 2]; 8] = [[2, 8], [5, 17], [9, 29], [13, 42], [18, 60], [24, 80], [33, 106], [47, 183]];

/// One ETC1 block's 4×4 RGB pixels, in rows.
fn decode_block(block: u64) -> [[u8; 3]; 16] {
    let hi = (block >> 32) as u32;
    let lo = block as u32;
    let flip = hi & 1;
    let base = if hi & 2 == 0 {
        let b4 = |s: u32| ((hi >> s) & 15) as i32 * 17;
        [[b4(28), b4(20), b4(12)], [b4(24), b4(16), b4(8)]]
    } else {
        // Differential: a 5-bit colour and a signed 3-bit delta.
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
            // Pixel indices run down columns.
            let i = x * 4 + y;
            let half = if flip == 0 { (x >= 2) as usize } else { (y >= 2) as usize };
            let k = (((lo >> (16 + i)) & 1) << 1 | ((lo >> i) & 1)) as usize;
            let t = TABLES[tab[half]];
            let m = [t[0], t[1], -t[0], -t[1]][k];
            out[y * 4 + x] = [0, 1, 2].map(|c| (base[half][c] + m).clamp(0, 255) as u8);
        }
    }
    out
}

/// An RGBA8 KTX of `px` with every mip level (2×2 box filter).
fn rgba_ktx(w: usize, h: usize, px: Vec<u8>) -> Vec<u8> {
    let levels = usize::BITS - w.max(h).leading_zeros();
    let mut out = Vec::with_capacity(px.len() * 4 / 3 + 128);
    out.extend_from_slice(&MAGIC);
    for v in [0x0403_0201, GL_UNSIGNED_BYTE, 1, GL_RGBA, GL_RGBA8, GL_RGBA, w as u32, h as u32, 0, 0, 1, levels, 0] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    let (mut lw, mut lh, mut level) = (w, h, px);
    loop {
        out.extend_from_slice(&(level.len() as u32).to_le_bytes());
        out.extend_from_slice(&level);
        if lw == 1 && lh == 1 {
            break;
        }
        let (nw, nh) = ((lw / 2).max(1), (lh / 2).max(1));
        let mut next = vec![0u8; nw * nh * 4];
        for y in 0..nh {
            for x in 0..nw {
                for c in 0..4 {
                    let at = |dx: usize, dy: usize| level[((y * 2 + dy).min(lh - 1) * lw + (x * 2 + dx).min(lw - 1)) * 4 + c] as u32;
                    next[(y * nw + x) * 4 + c] = ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8;
                }
            }
        }
        (lw, lh, level) = (nw, nh, next);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn etc1_ktx(w: u32, h: u32, block: u64) -> Vec<u8> {
        let mut v = MAGIC.to_vec();
        for x in [0x0403_0201u32, 0, 1, 0, GL_ETC1_RGB8_OES, 0x1907, w, h, 0, 0, 1, 1, 0] {
            v.extend_from_slice(&x.to_le_bytes());
        }
        let n = (w.div_ceil(4) * h.div_ceil(4)) as usize;
        v.extend_from_slice(&((n * 8) as u32).to_le_bytes());
        for _ in 0..n {
            v.extend_from_slice(&block.to_be_bytes());
        }
        v
    }

    #[test]
    fn flat_block_decodes_to_its_colour() {
        // Individual mode, both halves base 8 (136), table 0, every pixel +2.
        let hi: u64 = 0x8 << 28 | 0x8 << 24 | 0x8 << 20 | 0x8 << 16 | 0x8 << 12 | 0x8 << 8;
        let px = decode_block(hi << 32);
        assert!(px.iter().all(|p| *p == [138, 138, 138]));
        // Pixel 0's index 3 (msb + lsb set): -8.
        assert_eq!(decode_block(hi << 32 | 1 << 16 | 1)[0], [128, 128, 128]);
    }

    #[test]
    fn etc1_ktx_becomes_rgba_with_mips() {
        let hi: u64 = 0x4 << 28 | 0x4 << 24 | 0x4 << 20 | 0x4 << 16 | 0xC << 12 | 0xC << 8;
        let out = etc1_to_rgba(&etc1_ktx(8, 8, hi << 32)).unwrap();
        let word = |i: usize| u32::from_le_bytes(out[12 + i * 4..16 + i * 4].try_into().unwrap());
        assert_eq!((word(1), word(3), word(4), word(6), word(7), word(11)), (GL_UNSIGNED_BYTE, GL_RGBA, GL_RGBA8, 8, 8, 4));
        // Level 0: 8×8 RGBA, first pixel (68+2, 68+2, 204+2, 255).
        assert_eq!(u32::from_le_bytes(out[64..68].try_into().unwrap()), 256);
        assert_eq!(&out[68..72], &[70, 70, 206, 255]);
        // 256 + 64 + 16 + 4 bytes of levels, each with its size.
        assert_eq!(out.len(), 64 + 4 * 4 + 256 + 64 + 16 + 4);
        // Not ETC1: left alone.
        assert!(etc1_to_rgba(&out).is_none());
        assert!(is_sky("android/textures/sky/sky512_up.tex") && !is_sky("content/sky/sun.jpg"));
    }
}
