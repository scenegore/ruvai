//! Motion: staggered reveals, page transitions, PLAY sparks and shimmering
//! loading placeholders. egui repaints on demand, so everything here asks for
//! frames only while it is moving.

use egui::{Color32, Id, LayerId, Order, Pos2, Rect, Ui, Vec2};

fn now(ctx: &egui::Context) -> f64 {
    ctx.input(|i| i.time)
}

/// Ease-out cubic.
pub fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t).powi(3)
}

/// Progress 0→1 of something that started when `key` was first seen (or
/// last reset), delayed by `delay` seconds, lasting `dur`.
pub fn since_first_seen(ctx: &egui::Context, key: Id, delay: f32, dur: f32) -> f32 {
    let t = now(ctx);
    let start = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(key.with("seen"), || t));
    let p = ((t - start) as f32 - delay) / dur;
    if p < 1.0 {
        ctx.request_repaint();
    }
    ease(p)
}

/// Fade an item in (staggered by its index) the first time it appears:
/// call after painting it; it draws a fading veil of `bg` on top.
pub fn reveal(ui: &Ui, id: Id, index: usize, rect: Rect, bg: Color32, radius: f32) {
    let t = since_first_seen(ui.ctx(), id, (index.min(12)) as f32 * 0.045, 0.32);
    if t < 1.0 {
        ui.painter().rect_filled(rect.expand(2.0), radius, bg.gamma_multiply(1.0 - t));
    }
}

/// Kept for call sites that run before painting (reveal-on-first-sight).
pub fn stagger(ui: &Ui, id: Id, index: usize, _rect: Rect) {
    let _ = since_first_seen(ui.ctx(), id, (index.min(12)) as f32 * 0.045, 0.32);
}

/// Page transition: 0→1 over ~0.3 s after `page` changes.
pub fn page_enter(ctx: &egui::Context, page: &str) -> f32 {
    let id = Id::unique("page-enter");
    let t = now(ctx);
    let (last, since) = ctx.data(|d| d.get_temp::<(String, f64)>(id)).unwrap_or((page.to_string(), t - 1.0));
    let since = if last != page { t } else { since };
    ctx.data_mut(|d| d.insert_temp(id, (page.to_string(), since)));
    let p = ((t - since) / 0.3) as f32;
    if p < 1.0 {
        ctx.request_repaint();
    }
    ease(p)
}

// ── Sparks ──────────────────────────────────────────────────────────────────

#[derive(Clone)]
struct Spark {
    pos: Pos2,
    vel: Vec2,
    born: f64,
    life: f32,
    color: Color32,
    size: f32,
}

/// A burst of sparks from `rect` (PLAY was pressed).
pub fn burst(ctx: &egui::Context, rect: Rect, color: Color32) {
    let t = now(ctx);
    let mut seed = (t * 1000.0) as u64 ^ 0x9E37_79B9_7F4A_7C15;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % 10_000) as f32 / 10_000.0
    };
    let mut new: Vec<Spark> = (0..42)
        .map(|_| {
            let a = rnd() * std::f32::consts::TAU;
            let speed = 140.0 + rnd() * 260.0;
            let start = rect.center() + Vec2::new((rnd() - 0.5) * rect.width(), (rnd() - 0.5) * rect.height());
            let white = rnd() < 0.3;
            Spark {
                pos: start,
                vel: Vec2::new(a.cos(), a.sin() - 0.6) * speed,
                born: t,
                life: 0.55 + rnd() * 0.5,
                color: if white { Color32::WHITE } else { color },
                size: 1.5 + rnd() * 2.5,
            }
        })
        .collect();
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Vec<Spark>>(Id::unique("sparks")).append(&mut new));
    ctx.request_repaint();
}

/// Draw live sparks above everything (call once per frame).
pub fn draw_sparks(ctx: &egui::Context) {
    let t = now(ctx);
    let list = ctx.data_mut(|d| {
        let v = d.get_temp_mut_or_default::<Vec<Spark>>(Id::unique("sparks"));
        v.retain(|s| ((t - s.born) as f32) < s.life);
        v.clone()
    });
    if list.is_empty() {
        return;
    }
    let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("sparks-layer")));
    for s in &list {
        let age = (t - s.born) as f32;
        let k = age / s.life;
        // Gravity pulls them down; they fade and shrink.
        let pos = s.pos + s.vel * age + Vec2::new(0.0, 380.0 * age * age);
        let c = s.color.gamma_multiply((1.0 - k).powf(1.5));
        let tail = pos - (s.vel + Vec2::new(0.0, 760.0 * age)) * 0.018;
        painter.line_segment([tail, pos], egui::Stroke::new(s.size * (1.0 - k * 0.6), c));
        painter.circle_filled(pos, s.size * 0.6 * (1.0 - k), c);
    }
    ctx.request_repaint();
}

// ── Shimmer ─────────────────────────────────────────────────────────────────

/// A loading placeholder: a block with a light band sweeping across it.
pub fn shimmer(ui: &Ui, rect: Rect, radius: f32, base: Color32, light: Color32) {
    ui.painter().rect_filled(rect, radius, base);
    let t = (now(ui.ctx()) % 1.4) as f32 / 1.4;
    let band = rect.width().max(120.0) * 0.45;
    let x = rect.left() - band + (rect.width() + band * 2.0) * t;
    let clip = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
    let r = Rect::from_min_max(egui::pos2(x, rect.top()), egui::pos2(x + band, rect.bottom()));
    let mut m = egui::epaint::Mesh::default();
    let (a, b) = (Color32::TRANSPARENT, light);
    for (p, c) in [(r.left_top(), a), (egui::pos2(r.center().x, r.top()), b), (r.right_top(), a), (r.left_bottom(), a), (egui::pos2(r.center().x, r.bottom()), b), (r.right_bottom(), a)] {
        m.colored_vertex(p, c);
    }
    m.add_triangle(0, 1, 3);
    m.add_triangle(1, 4, 3);
    m.add_triangle(1, 2, 4);
    m.add_triangle(2, 5, 4);
    clip.add(egui::Shape::mesh(m));
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(16));
}
