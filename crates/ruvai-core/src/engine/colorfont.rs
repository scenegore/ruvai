//! Recolour an icon font: give it COLR/CPAL (version 0) tables so every glyph
//! is drawn in fixed colours instead of the text colour. Roblox's renderer
//! draws COLR v0 glyphs in their own colours (its emoji font is one), so this
//! recolours the BuilderIcons icon font the UI draws most icons with.
//!
//! COLR v0 layers are solid. A gradient is made of bands: each glyph's
//! outline is cut into horizontal strips (curves flattened), and each strip is
//! a layer in its own colour.

use anyhow::{Context, Result, bail};

fn u16_at(b: &[u8], o: usize) -> Result<u16> {
    Ok(u16::from_be_bytes(b.get(o..o + 2).context("font is cut short")?.try_into()?))
}
fn i16_at(b: &[u8], o: usize) -> Result<i16> {
    Ok(u16_at(b, o)? as i16)
}
fn u32_at(b: &[u8], o: usize) -> Result<u32> {
    Ok(u32::from_be_bytes(b.get(o..o + 4).context("font is cut short")?.try_into()?))
}

struct Font {
    sfnt_version: u32,
    tables: Vec<([u8; 4], Vec<u8>)>,
}

impl Font {
    fn parse(b: &[u8]) -> Result<Font> {
        let sfnt_version = u32_at(b, 0)?;
        if sfnt_version != 0x0001_0000 && &b[..4] != b"true" {
            bail!("not a TrueType font");
        }
        let n = u16_at(b, 4)? as usize;
        let mut tables = vec![];
        for i in 0..n {
            let r = 12 + 16 * i;
            let tag: [u8; 4] = b.get(r..r + 4).context("font is cut short")?.try_into()?;
            let (off, len) = (u32_at(b, r + 8)? as usize, u32_at(b, r + 12)? as usize);
            tables.push((tag, b.get(off..off + len).context("table past the end of the font")?.to_vec()));
        }
        Ok(Font { sfnt_version, tables })
    }

    fn table(&self, tag: &[u8; 4]) -> Option<&[u8]> {
        self.tables.iter().find(|(t, _)| t == tag).map(|(_, d)| d.as_slice())
    }

    fn set(&mut self, tag: [u8; 4], data: Vec<u8>) {
        match self.tables.iter_mut().find(|(t, _)| *t == tag) {
            Some(t) => t.1 = data,
            None => self.tables.push((tag, data)),
        }
    }

    fn write(mut self) -> Vec<u8> {
        self.tables.sort_by(|a, b| a.0.cmp(&b.0));
        fn checksum(d: &[u8]) -> u32 {
            d.chunks(4).fold(0u32, |s, c| {
                let mut w = [0u8; 4];
                w[..c.len()].copy_from_slice(c);
                s.wrapping_add(u32::from_be_bytes(w))
            })
        }
        // head.checkSumAdjustment is computed with itself zeroed.
        if let Some((_, head)) = self.tables.iter_mut().find(|(t, _)| t == b"head") {
            if head.len() >= 12 {
                head[8..12].fill(0);
            }
        }
        let n = self.tables.len() as u16;
        let pow = 1u16 << (15 - n.leading_zeros() as u16).min(15);
        let mut out = vec![];
        out.extend(self.sfnt_version.to_be_bytes());
        out.extend(n.to_be_bytes());
        out.extend((pow * 16).to_be_bytes());
        out.extend((pow.trailing_zeros() as u16).to_be_bytes());
        out.extend((n * 16 - pow * 16).to_be_bytes());
        let mut off = 12 + 16 * self.tables.len();
        let mut head_at = None;
        for (tag, d) in &self.tables {
            out.extend(tag);
            out.extend(checksum(d).to_be_bytes());
            out.extend((off as u32).to_be_bytes());
            out.extend((d.len() as u32).to_be_bytes());
            off += d.len().div_ceil(4) * 4;
        }
        for (tag, d) in &self.tables {
            if tag == b"head" {
                head_at = Some(out.len());
            }
            out.extend(d);
            out.resize(out.len().div_ceil(4) * 4, 0);
        }
        if let Some(h) = head_at {
            let adj = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
            out[h + 8..h + 12].copy_from_slice(&adj.to_be_bytes());
        }
        out
    }
}

/// One glyph outline: contours of on/off-curve points (TrueType quadratics).
type Contour = Vec<(f32, f32, bool)>;

/// The simple glyph's contours, or None for an empty or composite glyph.
fn outline(g: &[u8]) -> Result<Option<Vec<Contour>>> {
    if g.len() < 10 {
        return Ok(None);
    }
    let n_contours = i16_at(g, 0)?;
    if n_contours <= 0 {
        return Ok(None);
    }
    let n_contours = n_contours as usize;
    let mut ends = vec![];
    for i in 0..n_contours {
        ends.push(u16_at(g, 10 + 2 * i)? as usize);
    }
    let n_points = ends.last().map_or(0, |e| e + 1);
    let mut p = 10 + 2 * n_contours;
    let ins = u16_at(g, p)? as usize;
    p += 2 + ins;
    let mut flags = Vec::with_capacity(n_points);
    while flags.len() < n_points {
        let f = *g.get(p).context("glyph is cut short")?;
        p += 1;
        flags.push(f);
        if f & 8 != 0 {
            let r = *g.get(p).context("glyph is cut short")?;
            p += 1;
            for _ in 0..r {
                flags.push(f);
            }
        }
    }
    flags.truncate(n_points);
    let mut coord = |short: u8, same: u8| -> Result<Vec<f32>> {
        let mut v = Vec::with_capacity(n_points);
        let mut at = 0i32;
        for &f in &flags {
            if f & short != 0 {
                let d = *g.get(p).context("glyph is cut short")? as i32;
                p += 1;
                at += if f & same != 0 { d } else { -d };
            } else if f & same == 0 {
                at += i16_at(g, p)? as i32;
                p += 2;
            }
            v.push(at as f32);
        }
        Ok(v)
    };
    let xs = coord(2, 16)?;
    let ys = coord(4, 32)?;
    let mut out = vec![];
    let mut start = 0;
    for e in ends {
        out.push((start..=e).map(|i| (xs[i], ys[i], flags[i] & 1 != 0)).collect());
        start = e + 1;
    }
    Ok(Some(out))
}

/// A contour as a polygon: quadratic curves flattened.
fn flatten(c: &Contour) -> Vec<(f32, f32)> {
    let n = c.len();
    if n == 0 {
        return vec![];
    }
    // Start on an on-curve point (or the midpoint of two off-curve ones).
    let first_on = c.iter().position(|p| p.2);
    let (start, pts): ((f32, f32), Vec<(f32, f32, bool)>) = match first_on {
        Some(i) => ((c[i].0, c[i].1), (1..=n).map(|k| c[(i + k) % n]).collect()),
        None => {
            let m = ((c[0].0 + c[1 % n].0) / 2.0, (c[0].1 + c[1 % n].1) / 2.0);
            (m, (1..=n).map(|k| c[k % n]).chain(std::iter::once((m.0, m.1, true))).collect())
        }
    };
    let mut out = vec![start];
    let mut cur = start;
    let mut ctrl: Option<(f32, f32)> = None;
    let curve = |from: (f32, f32), q: (f32, f32), to: (f32, f32), out: &mut Vec<(f32, f32)>| {
        const STEPS: usize = 6;
        for s in 1..=STEPS {
            let t = s as f32 / STEPS as f32;
            let u = 1.0 - t;
            out.push((u * u * from.0 + 2.0 * u * t * q.0 + t * t * to.0, u * u * from.1 + 2.0 * u * t * q.1 + t * t * to.1));
        }
    };
    for &(x, y, on) in &pts {
        match (on, ctrl) {
            (true, None) => {
                out.push((x, y));
                cur = (x, y);
            }
            (true, Some(q)) => {
                curve(cur, q, (x, y), &mut out);
                cur = (x, y);
                ctrl = None;
            }
            (false, None) => ctrl = Some((x, y)),
            (false, Some(q)) => {
                let m = ((q.0 + x) / 2.0, (q.1 + y) / 2.0);
                curve(cur, q, m, &mut out);
                cur = m;
                ctrl = Some((x, y));
            }
        }
    }
    if let Some(q) = ctrl {
        curve(cur, q, start, &mut out);
    }
    out.pop(); // back at the start
    out
}

/// Clip a polygon to `lo <= y <= hi` (Sutherland–Hodgman against two edges;
/// the strip is convex, so each contour clips on its own and the fill rule
/// still holds).
fn clip(poly: &[(f32, f32)], lo: f32, hi: f32) -> Vec<(f32, f32)> {
    let edge = |poly: &[(f32, f32)], inside: &dyn Fn(f32) -> bool, at: f32| -> Vec<(f32, f32)> {
        let mut out = vec![];
        for i in 0..poly.len() {
            let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
            let (ia, ib) = (inside(a.1), inside(b.1));
            if ia {
                out.push(a);
            }
            if ia != ib {
                let t = (at - a.1) / (b.1 - a.1);
                out.push((a.0 + (b.0 - a.0) * t, at));
            }
        }
        out
    };
    let p = edge(poly, &|y| y >= lo, lo);
    edge(&p, &|y| y <= hi, hi)
}

/// A simple glyph from polygons (all points on-curve, absolute → deltas).
fn encode(polys: &[Vec<(f32, f32)>]) -> Vec<u8> {
    let polys: Vec<Vec<(i32, i32)>> = polys
        .iter()
        .map(|p| {
            let mut v: Vec<(i32, i32)> = p.iter().map(|&(x, y)| (x.round() as i32, y.round() as i32)).collect();
            v.dedup();
            while v.len() > 1 && v.first() == v.last() {
                v.pop();
            }
            v
        })
        .filter(|p| p.len() >= 3)
        .collect();
    if polys.is_empty() {
        return vec![];
    }
    let all: Vec<(i32, i32)> = polys.iter().flatten().copied().collect();
    let (x0, x1) = (all.iter().map(|p| p.0).min().unwrap(), all.iter().map(|p| p.0).max().unwrap());
    let (y0, y1) = (all.iter().map(|p| p.1).min().unwrap(), all.iter().map(|p| p.1).max().unwrap());
    let mut g = vec![];
    g.extend((polys.len() as i16).to_be_bytes());
    for v in [x0, y0, x1, y1] {
        g.extend((v as i16).to_be_bytes());
    }
    let mut end = 0usize;
    for p in &polys {
        end += p.len();
        g.extend(((end - 1) as u16).to_be_bytes());
    }
    g.extend(0u16.to_be_bytes()); // no instructions
    let (mut flags, mut xs, mut ys) = (vec![], vec![], vec![]);
    let mut prev = (0i32, 0i32);
    for &(x, y) in &all {
        let (dx, dy) = (x - prev.0, y - prev.1);
        prev = (x, y);
        let mut f = 1u8;
        let mut put = |d: i32, short: u8, same: u8, out: &mut Vec<u8>| {
            if d == 0 {
                f |= same;
            } else if d.abs() < 256 {
                f |= short;
                if d > 0 {
                    f |= same;
                }
                out.push(d.unsigned_abs() as u8);
            } else {
                out.extend((d as i16).to_be_bytes());
            }
        };
        put(dx, 2, 16, &mut xs);
        put(dy, 4, 32, &mut ys);
        flags.push(f);
    }
    g.extend(flags);
    g.extend(xs);
    g.extend(ys);
    g.resize(g.len().div_ceil(2) * 2, 0);
    g
}

/// The font with every glyph drawn in `colors`: one colour solid, more as a
/// top-to-bottom gradient of that many bands (over the font's ascent to
/// descent, so every icon shades the same way).
pub fn recolour(ttf: &[u8], colors: &[[u8; 3]]) -> Result<Vec<u8>> {
    if colors.is_empty() {
        bail!("no colours");
    }
    let mut font = Font::parse(ttf)?;
    if font.table(b"COLR").is_some() {
        bail!("the font already has colour glyphs");
    }
    let head = font.table(b"head").context("no head table")?.to_vec();
    let long_loca = i16_at(&head, 50)? == 1;
    let em = u16_at(&head, 18)? as f32;
    let maxp = font.table(b"maxp").context("no maxp table")?.to_vec();
    let n_glyphs = u16_at(&maxp, 4)? as usize;
    let hhea = font.table(b"hhea").context("no hhea table")?.to_vec();
    let (ascent, descent) = (i16_at(&hhea, 4)? as f32, i16_at(&hhea, 6)? as f32);
    let loca = font.table(b"loca").context("no loca table")?.to_vec();
    let glyf = font.table(b"glyf").context("no glyf table")?.to_vec();
    let offset = |i: usize| -> Result<usize> { Ok(if long_loca { u32_at(&loca, 4 * i)? as usize } else { u16_at(&loca, 2 * i)? as usize * 2 }) };
    let mut glyphs: Vec<Vec<u8>> = (0..n_glyphs).map(|i| Ok(glyf.get(offset(i)?..offset(i + 1)?).context("glyph past the end")?.to_vec())).collect::<Result<_>>()?;

    // Layers: (base glyph, [(layer glyph, palette index)]).
    let mut bases: Vec<(u16, Vec<(u16, u16)>)> = vec![];
    let bands = colors.len();
    for gid in 1..n_glyphs {
        let Some(contours) = outline(&glyphs[gid])? else { continue };
        if bands == 1 {
            bases.push((gid as u16, vec![(gid as u16, 0)]));
            continue;
        }
        let polys: Vec<Vec<(f32, f32)>> = contours.iter().map(flatten).collect();
        let mut layers = vec![];
        for b in 0..bands {
            // Band 0 at the top. The outer bands reach past the font's
            // ascent/descent so nothing is cut off. Each band reaches up
            // into the one above (drawn before it), so anti-aliasing leaves
            // no seam where they meet.
            let span = (ascent - descent) / bands as f32;
            let hi = if b == 0 { f32::MAX } else { ascent - span * b as f32 + em / 24.0 };
            let lo = if b == bands - 1 { f32::MIN } else { ascent - span * (b + 1) as f32 };
            let clipped: Vec<Vec<(f32, f32)>> = polys.iter().map(|p| clip(p, lo, hi)).filter(|p| p.len() >= 3).collect();
            let g = encode(&clipped);
            if g.is_empty() {
                continue;
            }
            if glyphs.len() >= u16::MAX as usize {
                bail!("too many glyphs for a {bands}-band gradient");
            }
            glyphs.push(g);
            layers.push(((glyphs.len() - 1) as u16, b as u16));
        }
        if !layers.is_empty() {
            bases.push((gid as u16, layers));
        }
    }

    // glyf + loca (long offsets), hmtx for the new glyphs (zero advance).
    let mut new_glyf = vec![];
    let mut new_loca = vec![];
    for g in &glyphs {
        new_loca.extend((new_glyf.len() as u32).to_be_bytes());
        new_glyf.extend(g);
        new_glyf.resize(new_glyf.len().div_ceil(4) * 4, 0);
    }
    new_loca.extend((new_glyf.len() as u32).to_be_bytes());
    let n_new = glyphs.len();
    if n_new > n_glyphs {
        let n_hm = u16_at(&hhea, 34)? as usize;
        let mut hmtx = font.table(b"hmtx").context("no hmtx table")?.to_vec();
        // Expand to full longHorMetrics so the new glyphs get their own.
        let last_adv = u16_at(&hmtx, 4 * (n_hm - 1))?;
        let mut full = hmtx[..4 * n_hm].to_vec();
        for i in n_hm..n_glyphs {
            full.extend(last_adv.to_be_bytes());
            full.extend(hmtx.get(4 * n_hm + 2 * (i - n_hm)..4 * n_hm + 2 * (i - n_hm) + 2).context("hmtx is cut short")?);
        }
        // Advance 0; the side bearing must be the outline's xMin, or
        // renderers shift the layer to make them agree.
        for g in &glyphs[n_glyphs..] {
            full.extend(0u16.to_be_bytes());
            full.extend(g[2..4].iter());
        }
        hmtx = full;
        font.set(*b"hmtx", hmtx);
        let mut hhea = hhea.clone();
        hhea[34..36].copy_from_slice(&(n_new as u16).to_be_bytes());
        font.set(*b"hhea", hhea);
        let mut maxp = maxp.clone();
        maxp[4..6].copy_from_slice(&(n_new as u16).to_be_bytes());
        // Version 1 maxp: the band glyphs can have more points/contours.
        if maxp.len() >= 10 {
            let (mut pts, mut cts) = (u16_at(&maxp, 6)?, u16_at(&maxp, 8)?);
            for g in &glyphs[n_glyphs..] {
                let c = i16_at(g, 0)?.max(0) as u16;
                let p = u16_at(g, 10 + 2 * (c as usize - 1))? + 1;
                pts = pts.max(p);
                cts = cts.max(c);
            }
            maxp[6..8].copy_from_slice(&pts.to_be_bytes());
            maxp[8..10].copy_from_slice(&cts.to_be_bytes());
        }
        font.set(*b"maxp", maxp);
    }
    let mut head = head;
    head[50..52].copy_from_slice(&1i16.to_be_bytes());
    font.set(*b"head", head);
    font.set(*b"glyf", new_glyf);
    font.set(*b"loca", new_loca);

    // COLR v0.
    let n_layers: usize = bases.iter().map(|b| b.1.len()).sum();
    let mut colr = vec![];
    colr.extend(0u16.to_be_bytes());
    colr.extend((bases.len() as u16).to_be_bytes());
    colr.extend(14u32.to_be_bytes());
    colr.extend((14 + 6 * bases.len() as u32).to_be_bytes());
    colr.extend((n_layers as u16).to_be_bytes());
    let mut first = 0u16;
    for (gid, layers) in &bases {
        colr.extend(gid.to_be_bytes());
        colr.extend(first.to_be_bytes());
        colr.extend((layers.len() as u16).to_be_bytes());
        first += layers.len() as u16;
    }
    for (_, layers) in &bases {
        for (g, pal) in layers {
            colr.extend(g.to_be_bytes());
            colr.extend(pal.to_be_bytes());
        }
    }
    font.set(*b"COLR", colr);

    // CPAL v0: one palette.
    let mut cpal = vec![];
    cpal.extend(0u16.to_be_bytes());
    cpal.extend((colors.len() as u16).to_be_bytes());
    cpal.extend(1u16.to_be_bytes());
    cpal.extend((colors.len() as u16).to_be_bytes());
    cpal.extend(14u32.to_be_bytes());
    cpal.extend(0u16.to_be_bytes());
    for c in colors {
        cpal.extend([c[2], c[1], c[0], 255]);
    }
    font.set(*b"CPAL", cpal);
    Ok(font.write())
}

/// The colours for a font recolour: the solid colour, or a gradient in
/// `bands` steps from colour 1 (top) to colour 2 (bottom).
pub fn colors(c1: [f32; 3], c2: [f32; 3], bands: usize) -> Vec<[u8; 3]> {
    (0..bands)
        .map(|b| {
            let t = if bands > 1 { b as f32 / (bands - 1) as f32 } else { 0.0 };
            std::array::from_fn(|i| (c1[i] + (c2[i] - c1[i]) * t).round().clamp(0.0, 255.0) as u8)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn square_clips_into_bands() {
        let sq = vec![(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        let mid = clip(&sq, 25.0, 75.0);
        assert_eq!(mid.len(), 4);
        assert!(mid.iter().all(|p| (25.0..=75.0).contains(&p.1)));
        assert!(clip(&sq, 200.0, 300.0).len() < 3);
    }

    #[test]
    fn glyph_roundtrips() {
        let polys = vec![vec![(0.0, 0.0), (300.0, 0.0), (300.0, -20.0), (0.0, 400.0)]];
        let g = encode(&polys);
        let back = outline(&g).unwrap().unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].iter().map(|p| (p.0, p.1)).collect::<Vec<_>>(), polys[0]);
    }

    /// `RUVAI_TEST_FONT=<ttf>`: recolour a real font and read it back.
    #[test]
    fn real_font() {
        let Some(p) = std::env::var_os("RUVAI_TEST_FONT") else { return };
        let ttf = std::fs::read(&p).unwrap();
        let red = std::env::var_os("RUVAI_TEST_FONT_RED").is_some();
        for bands in [1, 6] {
            let (c1, c2) = if red { ([255.0, 0.0, 0.0], [255.0, 0.0, 0.0]) } else { ([232.0, 246.0, 255.0], [90.0, 169.0, 255.0]) };
            let out = recolour(&ttf, &colors(c1, c2, bands)).unwrap();
            let f = Font::parse(&out).unwrap();
            assert!(f.table(b"COLR").is_some() && f.table(b"CPAL").is_some());
            eprintln!("{bands} bands: {} → {} bytes", ttf.len(), out.len());
            if let Some(dir) = std::env::var_os("RUVAI_TEST_FONT_OUT") {
                std::fs::write(std::path::Path::new(&dir).join(format!("bands{bands}.ttf")), &out).unwrap();
            }
        }
    }
}
