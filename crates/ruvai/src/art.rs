//! Game art for the bold home styles: blurred backdrops (decoded and blurred
//! off the UI thread, then cached as textures), cover-fit painting, gradients
//! and the glowing Play button.

use crate::theme::Palette;
use egui::{Color32, ColorImage, Pos2, Rect, Shape, TextureHandle, Ui, Vec2, epaint::Mesh};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::LazyLock;

enum Slot {
    Loading,
    Decoded(ColorImage),
    Ready(TextureHandle),
    Failed,
}

static BLUR: LazyLock<Mutex<HashMap<String, Slot>>> = LazyLock::new(Default::default);

/// A soft, blurred copy of the image at `url` (None until it's ready).
pub fn blurred(ctx: &egui::Context, url: &str) -> Option<TextureHandle> {
    let mut map = BLUR.lock();
    match map.get(url) {
        Some(Slot::Ready(t)) => return Some(t.clone()),
        Some(Slot::Loading | Slot::Failed) => return None,
        Some(Slot::Decoded(_)) => {
            let Some(Slot::Decoded(img)) = map.remove(url) else { return None };
            let tex = ctx.load_texture(format!("blur:{url}"), img, egui::TextureOptions::LINEAR);
            map.insert(url.to_string(), Slot::Ready(tex.clone()));
            return Some(tex);
        }
        None => {}
    }
    map.insert(url.to_string(), Slot::Loading);
    let (key, ctx) = (url.to_string(), ctx.clone());
    crate::rt::spawn(async move {
        let img = async {
            let bytes = ruvai_core::http::CLIENT.get(&key).send().await.ok()?.bytes().await.ok()?;
            tokio::task::spawn_blocking(move || {
                let img = image::load_from_memory(&bytes).ok()?;
                // Small first: blurring 160 px is instant and scales up softly.
                let small = img.resize(160, 160, image::imageops::FilterType::Triangle).to_rgba8();
                let soft = image::imageops::blur(&small, 5.0);
                let size = [soft.width() as usize, soft.height() as usize];
                Some(ColorImage::from_rgba_unmultiplied(size, soft.as_raw()))
            })
            .await
            .ok()
            .flatten()
        }
        .await;
        BLUR.lock().insert(key, img.map(Slot::Decoded).unwrap_or(Slot::Failed));
        ctx.request_repaint();
    });
    None
}

/// UV rect that crops an image of `aspect` (w/h) to cover `rect`.
pub fn cover_uv(aspect: f32, rect: Rect) -> Rect {
    let want = rect.width() / rect.height().max(1.0);
    if want > aspect {
        let h = aspect / want;
        Rect::from_min_max(egui::pos2(0.0, (1.0 - h) / 2.0), egui::pos2(1.0, (1.0 + h) / 2.0))
    } else {
        let w = want / aspect;
        Rect::from_min_max(egui::pos2((1.0 - w) / 2.0, 0.0), egui::pos2((1.0 + w) / 2.0, 1.0))
    }
}

/// Paint a texture so it covers `rect`.
pub fn paint_cover(ui: &Ui, tex: &TextureHandle, rect: Rect, radius: impl Into<egui::CornerRadius>, tint: Color32) {
    let s = tex.resolution_vec2();
    let uv = cover_uv(s.x / s.y.max(1.0), rect);
    egui::Image::new((tex.id(), s)).uv(uv).corner_radius(radius).tint(tint).paint_at(ui, rect);
}

/// Paint a URL image (16:9 banner by default) so it covers `rect`.
pub fn paint_url_cover(ui: &Ui, url: &str, aspect: f32, rect: Rect, radius: u8) {
    egui::Image::new(url.to_string()).uv(cover_uv(aspect, rect)).corner_radius(radius).paint_at(ui, rect);
}

/// A linear gradient across `rect` (left→right, or top→bottom).
pub fn gradient(ui: &Ui, rect: Rect, from: Color32, to: Color32, vertical: bool) {
    let mut m = Mesh::default();
    let (a, b) = (from, to);
    let (tl, tr, bl, br) = if vertical { (a, a, b, b) } else { (a, b, a, b) };
    m.colored_vertex(rect.left_top(), tl);
    m.colored_vertex(rect.right_top(), tr);
    m.colored_vertex(rect.left_bottom(), bl);
    m.colored_vertex(rect.right_bottom(), br);
    m.add_triangle(0, 1, 2);
    m.add_triangle(1, 3, 2);
    ui.painter().add(Shape::mesh(m));
}

/// A soft elliptical glow (stacked translucent ellipses).
pub fn glow(ui: &Ui, center: Pos2, radius: Vec2, color: Color32) {
    for i in 0..10 {
        let t = i as f32 / 10.0;
        let r = radius * (1.0 - t * 0.8);
        ui.painter().add(Shape::ellipse_filled(center, r, color.gamma_multiply(0.06 + t * 0.03)));
    }
}

/// Seconds since start, for gentle looping motion (asks for ~30 fps).
pub fn anim_time(ui: &Ui) -> f32 {
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    ui.input(|i| i.time) as f32
}

/// The big glowing PLAY button. While a game starts it fades to a
/// "STARTING" state and back, instead of snapping.
pub fn play_button(ui: &mut Ui, p: &Palette, label: &str, size: Vec2, enabled: bool) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(size, if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let ctx = ui.ctx().clone();
    let hov = enabled && resp.hovered();
    let lift = ctx.animate_bool_with_time(resp.id, hov, 0.15);
    // Springy: grows on hover, squashes while pressed, pops back.
    let press = ctx.animate_bool_with_time(resp.id.with("press"), enabled && resp.is_pointer_button_down_on(), 0.08);
    // Ready ↔ busy (starting a game) cross-fades instead of snapping.
    let on = ctx.animate_bool_with_time(resp.id.with("on"), enabled, 0.3);
    let r = r.translate(Vec2::new(0.0, -2.0 * lift + press * 1.5)).expand(lift * 2.0 - press * 3.0);
    if enabled && resp.clicked() {
        crate::motion::burst(&ctx, r, p.hi);
        crate::sound::play(crate::sound::Cue::Launch);
    } else if hov && resp.hovered() && !ctx.data(|d| d.get_temp::<bool>(resp.id.with("was-hov"))).unwrap_or(false) {
        crate::sound::play(crate::sound::Cue::Hover);
    }
    ctx.data_mut(|d| d.insert_temp(resp.id.with("was-hov"), hov));
    let radius = 14u8;
    // A steady soft glow, a little stronger on hover.
    if on > 0.0 {
        let glow = p.hi.gamma_multiply((0.35 + 0.2 * lift) * on);
        ui.painter().add(egui::Shadow { offset: [0, 0], blur: (22.0 + 8.0 * lift) as u8, spread: 2, color: glow }.as_shape(r, radius));
    }
    let fill = p.raise.lerp_to_gamma(p.hi, on);
    ui.painter().rect_filled(r, radius, fill);
    let c = p.mute.lerp_to_gamma(p.hi_fg, on);
    let icon = size.y * 0.34;
    if on > 0.02 {
        let g = ui.painter().layout_no_wrap(label.to_string(), crate::widgets::font_semibold(size.y * 0.36), c.gamma_multiply(on));
        let total = icon + 10.0 + g.size().x;
        let x = r.center().x - total / 2.0;
        let tri = Rect::from_min_size(egui::pos2(x, r.center().y - icon / 2.0), Vec2::splat(icon));
        ui.painter().add(Shape::convex_polygon(vec![tri.left_top(), tri.left_bottom(), egui::pos2(tri.right(), tri.center().y)], c.gamma_multiply(on), egui::Stroke::NONE));
        ui.painter().galley(egui::pos2(x + icon + 10.0, r.center().y - g.size().y / 2.0), g, c);
    }
    if on < 0.98 {
        // Busy: a spinner and "STARTING".
        let k = 1.0 - on;
        let g = ui.painter().layout_no_wrap("STARTING".into(), crate::widgets::font_semibold(size.y * 0.3), p.dim.gamma_multiply(k));
        let sp = size.y * 0.3;
        let total = sp + 10.0 + g.size().x;
        let x = r.center().x - total / 2.0;
        let c0 = egui::pos2(x + sp / 2.0, r.center().y);
        let a0 = anim_time(ui) * 5.0;
        let pts: Vec<egui::Pos2> = (0..=20).map(|i| a0 + i as f32 / 20.0 * 4.4).map(|a| c0 + Vec2::angled(a) * sp / 2.0).collect();
        ui.painter().add(Shape::line(pts, egui::Stroke::new(2.0, p.dim.gamma_multiply(k))));
        ui.painter().galley(egui::pos2(x + sp + 10.0, r.center().y - g.size().y / 2.0), g, p.dim);
        ctx.request_repaint();
    }
    resp.on_hover_cursor(if enabled { egui::CursorIcon::PointingHand } else { egui::CursorIcon::Default })
}

/// A translucent "ghost" button for use over art.
pub fn ghost_button(ui: &mut Ui, p: &Palette, icon: Option<&str>, label: &str, h: f32) -> egui::Response {
    let g = ui.painter().layout_no_wrap(label.to_string(), crate::widgets::font_medium(13.0), Color32::PLACEHOLDER);
    let iw = if icon.is_some() { 22.0 } else { 0.0 };
    let w = if label.is_empty() { h } else { g.size().x + 28.0 + iw };
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, h), egui::Sense::click());
    let hov = resp.hovered();
    let base = if p.light { Color32::from_black_alpha(if hov { 40 } else { 22 }) } else { Color32::from_white_alpha(if hov { 34 } else { 18 }) };
    ui.painter().rect(r, 12, base, egui::Stroke::new(1.0, if p.light { Color32::from_black_alpha(30) } else { Color32::from_white_alpha(34) }), egui::StrokeKind::Inside);
    let mut x = r.left() + if label.is_empty() { r.width() / 2.0 } else { 14.0 };
    if let Some(i) = icon {
        let ic_x = if label.is_empty() { x } else { x + 8.0 };
        crate::widgets::paint_icon(ui, Rect::from_center_size(egui::pos2(ic_x, r.center().y), Vec2::splat(16.0)), i, 15.0, p.fg);
        x += iw;
    }
    if !label.is_empty() {
        ui.painter().galley(egui::pos2(x, r.center().y - g.size().y / 2.0), g, p.fg);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

static RAMPS: LazyLock<Mutex<HashMap<String, TextureHandle>>> = LazyLock::new(Default::default);

/// A 1-D gradient texture of `color` with alpha at the given stops (0..1),
/// so it can be painted with rounded corners.
pub fn ramp(ctx: &egui::Context, color: Color32, stops: &[(f32, f32)], vertical: bool) -> TextureHandle {
    let key = format!("{color:?}{stops:?}{vertical}");
    if let Some(t) = RAMPS.lock().get(&key) {
        return t.clone();
    }
    let n = 128usize;
    let px: Vec<Color32> = (0..n)
        .map(|i| {
            let x = i as f32 / (n - 1) as f32;
            let mut a = stops[0].1;
            for w in stops.windows(2) {
                if x >= w[0].0 && x <= w[1].0 {
                    let t = (x - w[0].0) / (w[1].0 - w[0].0).max(1e-4);
                    a = w[0].1 + (w[1].1 - w[0].1) * t;
                }
            }
            if x > stops[stops.len() - 1].0 {
                a = stops[stops.len() - 1].1;
            }
            Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), (a.clamp(0.0, 1.0) * 255.0) as u8)
        })
        .collect();
    let size = if vertical { [1, n] } else { [n, 1] };
    let img = ColorImage::new(size, px);
    let t = ctx.load_texture(format!("ramp:{key}"), img, egui::TextureOptions::LINEAR);
    RAMPS.lock().insert(key, t.clone());
    t
}

/// Paint a gradient ramp over `rect` with rounded corners.
pub fn paint_ramp(ui: &Ui, tex: &TextureHandle, rect: Rect, radius: impl Into<egui::CornerRadius>) {
    egui::Image::new((tex.id(), tex.resolution_vec2())).corner_radius(radius).paint_at(ui, rect);
}
