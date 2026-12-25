//! Shared widgets, drawn to match Kuro's components (ui.tsx, GameTile.tsx),
//! and formatting helpers.

use crate::icon_codes as ic;
use crate::theme::{self, Palette, MEDIUM, SEMIBOLD};
use egui::{Align2, Color32, CornerRadius, FontFamily, FontId, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetText};
use ruvai_core::api::games::GameCard;
use ruvai_core::api::social::Presence;

pub fn pal(_ui: &Ui) -> Palette {
    palette()
}

pub fn palette() -> Palette {
    theme::current()
}

// ── Text ────────────────────────────────────────────────────────────────────

pub fn font(size: f32) -> FontId {
    FontId::proportional(size)
}
pub fn font_medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(MEDIUM.into()))
}
pub fn font_semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMIBOLD.into()))
}
pub fn font_icon(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(theme::ICONS.into()))
}

/// Text in Inter Medium.
pub fn medium(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text.into()).font(font_medium(size))
}
/// Text in Inter SemiBold.
pub fn semibold(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text.into()).font(font_semibold(size))
}
/// A Lucide icon as text.
pub fn icon_text(icon: &str, size: f32) -> RichText {
    RichText::new(icon).font(font_icon(size))
}

/// Paint an icon centred in `rect`.
/// Paint an icon centred on its visible shape (not its text line), so
/// lopsided glyphs like the pin sit in the middle of their button.
pub fn paint_icon(ui: &Ui, rect: Rect, icon: &str, size: f32, color: Color32) {
    let g = ui.painter().layout_no_wrap(icon.to_string(), font_icon(size), color);
    let b = g.mesh_bounds;
    let pos = if b.is_positive() { rect.center() - b.center().to_vec2() } else { rect.center() - g.size() / 2.0 };
    ui.painter().galley(pos, g, color);
}

pub fn icon(ui: &mut Ui, icon: &str, size: f32, color: Color32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size + 2.0), Sense::hover());
    paint_icon(ui, rect, icon, size, color);
    resp
}

/// Page title (18px semibold) with optional subtitle and right-hand actions.
pub fn page_header(ui: &mut Ui, title: &str, subtitle: Option<&str>, actions: impl FnOnce(&mut Ui)) {
    let p = pal(ui);
    // Actions first (right-aligned), so the title and subtitle get the room
    // left over and wrap instead of running under the buttons.
    let top = ui.cursor().min;
    let full_w = ui.available_width();
    let mut right = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(Rect::from_min_size(top + Vec2::new(0.0, 2.0), Vec2::new(full_w, 40.0)))
            .layout(egui::Layout::right_to_left(egui::Align::Min)),
    );
    right.spacing_mut().item_spacing.x = 8.0;
    actions(&mut right);
    let used = right.min_rect();
    let used_w = if used.width() > 1.0 { used.width() + 16.0 } else { 0.0 };
    ui.scope(|ui| {
        ui.set_max_width((full_w - used_w).max(160.0));
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(egui::Label::new(semibold(title, 18.0).color(p.fg)).truncate());
            if let Some(s) = subtitle {
                ui.add(egui::Label::new(RichText::new(s).size(12.0).color(p.mute)).wrap());
            }
        });
    });
    let gap = used.bottom() - ui.cursor().top();
    if gap > 0.0 {
        ui.add_space(gap);
    }
    ui.add_space(10.0);
}

pub fn heading(ui: &mut Ui, text: &str) {
    page_header(ui, text, None, |_| {});
}

/// Section title: 13px semibold.
pub fn section(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(semibold(text, 13.0).color(pal(ui).fg));
    ui.add_space(2.0);
}

pub fn muted(ui: &mut Ui, text: impl Into<String>) {
    let p = pal(ui);
    ui.label(RichText::new(text.into()).size(12.0).color(p.mute));
}

pub fn small(ui: &mut Ui, text: impl Into<String>) {
    let p = pal(ui);
    ui.label(RichText::new(text.into()).size(11.0).color(p.mute));
}

pub fn dim(ui: &mut Ui, text: impl Into<String>) {
    let p = pal(ui);
    ui.label(RichText::new(text.into()).size(12.5).color(p.dim));
}

// ── Surfaces ────────────────────────────────────────────────────────────────

/// Kuro's Card: rounded-xl, 1px line border, panel fill, 16px padding.
pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    card_with(ui, 16, add)
}

pub fn card_with<R>(ui: &mut Ui, pad: i8, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = pal(ui);
    egui::Frame::new()
        .fill(p.panel)
        .stroke(Stroke::new(1.0, p.line))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(pad)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// A card that sizes to its content instead of filling the row.
pub fn card_fit<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = pal(ui);
    egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.line)).corner_radius(CornerRadius::same(12)).inner_margin(16).show(ui, add).inner
}

/// Grey inset box (bg-raise, border-line, rounded-lg).
pub fn inset<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = pal(ui);
    egui::Frame::new().fill(p.raise).stroke(Stroke::new(1.0, p.line)).corner_radius(CornerRadius::same(8)).inner_margin(egui::Margin::symmetric(12, 10)).show(ui, add).inner
}

/// Info or error line, like Kuro's Notice.
pub fn notice(ui: &mut Ui, text: impl Into<String>, error: bool) {
    let p = pal(ui);
    let (fill, stroke, color) = if error { (p.fg, p.fg, p.ink) } else { (p.raise, p.line_strong, p.dim) };
    egui::Frame::new().fill(fill).stroke(Stroke::new(1.0, stroke)).corner_radius(8).inner_margin(egui::Margin::symmetric(12, 6)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(text.into()).size(12.5).color(color));
    });
}

/// A note that a setting doesn't do all it says with the client in use.
pub fn warning(ui: &mut Ui, text: &str) {
    const AMBER: Color32 = Color32::from_rgb(0xf5, 0xa5, 0x24);
    egui::Frame::new().fill(AMBER.gamma_multiply(0.10)).stroke(Stroke::new(1.0, AMBER.gamma_multiply(0.45))).corner_radius(8).inner_margin(egui::Margin::symmetric(12, 7)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            icon(ui, ic::CIRCLE_ALERT, 14.0, AMBER);
            ui.add(egui::Label::new(RichText::new(text).size(12.0).color(pal(ui).fg)).wrap());
        });
    });
}

/// Divider line.
pub fn line(ui: &mut Ui) {
    let p = pal(ui);
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0.0, p.line);
}

// ── Buttons ─────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
pub enum Variant {
    Primary,
    Secondary,
    Ghost,
    Danger,
}

/// Kuro's Button: h-8, rounded-lg, px-3, 12.5px medium, optional icon.
pub fn btn(ui: &mut Ui, v: Variant, icon: Option<&str>, text: &str) -> egui::Response {
    btn_ex(ui, v, icon, text, true)
}

pub fn btn_ex(ui: &mut Ui, v: Variant, icon: Option<&str>, text: &str, enabled: bool) -> egui::Response {
    let p = pal(ui);
    let f = font_medium(12.5);
    let galley = ui.painter().layout_no_wrap(text.to_string(), f.clone(), Color32::PLACEHOLDER);
    let icon_w = if icon.is_some() { 14.0 + if text.is_empty() { 0.0 } else { 6.0 } } else { 0.0 };
    let pad = if text.is_empty() { 9.0 } else { 12.0 };
    let size = Vec2::new(galley.size().x + icon_w + pad * 2.0, 32.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    if ui.is_rect_visible(rect) {
        let hov = enabled && resp.hovered();
        let (fill, stroke, color) = match v {
            Variant::Primary => (if hov { p.hi.gamma_multiply(0.85) } else { p.hi }, None, p.hi_fg),
            Variant::Secondary => (if hov { p.hover } else { p.raise }, Some(p.line_strong), p.fg),
            Variant::Ghost => (if hov { p.hover } else { Color32::TRANSPARENT }, None, if hov { p.fg } else { p.dim }),
            Variant::Danger => (if hov { p.hover } else { p.raise }, Some(theme::BAD.gamma_multiply(0.6)), theme::BAD),
        };
        let a = if enabled { 1.0 } else { 0.4 };
        let painter = ui.painter();
        if v == Variant::Primary && enabled {
            painter.add(egui::Shadow { offset: [0, 0], blur: 14, spread: 1, color: p.fg.gamma_multiply(0.18) }.as_shape(rect, 8));
        }
        painter.rect(rect, 8, fill.gamma_multiply(a), stroke.map(|c| Stroke::new(1.0, c.gamma_multiply(a))).unwrap_or(Stroke::NONE), StrokeKind::Inside);
        let mut x = rect.left() + pad;
        if let Some(i) = icon {
            let c = egui::pos2(x + 7.0, rect.center().y);
            if i == ic::PLAY {
                // Kuro fills its Play icon.
                let s = 5.0;
                let pts = vec![egui::pos2(c.x - s * 0.8, c.y - s), egui::pos2(c.x - s * 0.8, c.y + s), egui::pos2(c.x + s, c.y)];
                painter.add(egui::Shape::convex_polygon(pts, color.gamma_multiply(a), Stroke::NONE));
            } else {
                painter.text(c, Align2::CENTER_CENTER, i, font_icon(14.0), color.gamma_multiply(a));
            }
            x += icon_w;
        }
        painter.text(egui::pos2(x, rect.center().y), Align2::LEFT_CENTER, text, f, color.gamma_multiply(a));
    }
    if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp }
}

pub fn primary(ui: &mut Ui, text: &str) -> egui::Response {
    btn(ui, Variant::Primary, None, text)
}
pub fn secondary(ui: &mut Ui, text: &str) -> egui::Response {
    btn(ui, Variant::Secondary, None, text)
}
pub fn ghost(ui: &mut Ui, text: &str) -> egui::Response {
    btn(ui, Variant::Ghost, None, text)
}
pub fn danger(ui: &mut Ui, text: &str) -> egui::Response {
    btn(ui, Variant::Danger, None, text)
}

/// Square ghost icon button (hover background), `size` px wide.
pub fn icon_button(ui: &mut Ui, icon: &str, size: f32, tip: &str) -> egui::Response {
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let hov = resp.hovered();
    if hov {
        ui.painter().rect_filled(rect, 8, p.hover);
    }
    paint_icon(ui, rect, icon, (size * 0.5).clamp(12.0, 18.0), if hov { p.fg } else { p.dim });
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if tip.is_empty() { resp } else { resp.on_hover_text(tip) }
}

/// Round accent button with a play triangle (the tile / row Play button).
pub fn play_button(ui: &mut Ui, size: f32) -> egui::Response {
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    paint_play(ui, rect, &p, resp.hovered());
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn paint_play(ui: &Ui, rect: Rect, p: &Palette, hov: bool) {
    let c = rect.center();
    ui.painter().circle_filled(c, rect.width() / 2.0 + if hov { 1.5 } else { 0.0 }, p.hi);
    let s = rect.width() * 0.2;
    let pts = vec![egui::pos2(c.x - s * 0.7, c.y - s), egui::pos2(c.x - s * 0.7, c.y + s), egui::pos2(c.x + s, c.y)];
    ui.painter().add(egui::Shape::convex_polygon(pts, p.hi_fg, Stroke::NONE));
}

/// Kuro's switch: 36×20, fg when on.
pub fn toggle(ui: &mut Ui, on: &mut bool) -> egui::Response {
    let p = pal(ui);
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(36.0, 20.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.22);
    // Springy: overshoots a little, and the knob stretches while moving.
    let spring = if *on { t + (t * std::f32::consts::PI).sin() * 0.12 } else { t - (t * std::f32::consts::PI).sin() * 0.12 };
    let fill = p.raise.lerp_to_gamma(p.hi, t);
    let stroke = p.line_strong.lerp_to_gamma(p.hi, t);
    if t > 0.0 && t < 1.0 {
        ui.painter().add(egui::Shadow { offset: [0, 0], blur: 10, spread: 0, color: p.hi.gamma_multiply(0.4 * t) }.as_shape(rect, 10));
    }
    ui.painter().rect(rect, 10, fill, Stroke::new(1.0, stroke), StrokeKind::Inside);
    let x = egui::lerp(rect.left() + 9.0..=rect.right() - 9.0, spring.clamp(-0.05, 1.05));
    let stretch = (t * std::f32::consts::PI).sin() * 4.0;
    let knob = Rect::from_center_size(egui::pos2(x, rect.center().y), Vec2::new(14.0 + stretch, 14.0));
    ui.painter().rect_filled(knob, 7, p.mute.lerp_to_gamma(p.hi_fg, t));
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A settings row: label + description on the left, switch on the right.
pub fn toggle_row(ui: &mut Ui, label: &str, desc: &str, on: &mut bool) -> bool {
    let p = pal(ui);
    let mut changed = false;
    ui.horizontal(|ui| {
        let w = ui.available_width() - 48.0;
        ui.vertical(|ui| {
            ui.set_width(w);
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(medium(label, 13.0).color(p.fg));
            if !desc.is_empty() {
                ui.add(egui::Label::new(RichText::new(desc).size(11.5).color(p.mute)).wrap());
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            changed = toggle(ui, on).changed();
        });
    });
    changed
}

/// Underlined tabs (Kuro's HubTabs). Returns the clicked index.
pub fn tabs(ui: &mut Ui, labels: &[&str], selected: usize) -> Option<usize> {
    tabs_ex(ui, labels, selected).0
}

/// Tabs with a sliding underline. Also returns each tab's rect (for menus).
pub fn tabs_ex(ui: &mut Ui, labels: &[&str], selected: usize) -> (Option<usize>, Vec<Rect>) {
    let p = pal(ui);
    let mut out = None;
    let mut rects = vec![];
    let top = ui.cursor().top();
    let left = ui.cursor().left();
    let full = ui.available_width();
    let id = ui.scope_id().with("tabs-underline");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        for (i, l) in labels.iter().enumerate() {
            let on = i == selected;
            let f = if on { font_medium(13.0) } else { font(13.0) };
            // A trailing ▾ is drawn as a chevron icon (the text font lacks it).
            let (text, menu) = match l.strip_suffix(" \u{25BE}") {
                Some(t) => (t, true),
                None => (*l, false),
            };
            let g = ui.painter().layout_no_wrap(text.to_string(), f, Color32::PLACEHOLDER);
            let extra = if menu { 16.0 } else { 0.0 };
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 24.0 + extra, 30.0), Sense::click());
            let hov = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.12);
            let color = if on { p.fg } else { p.mute.lerp_to_gamma(p.fg, hov) };
            let gw = g.size().x;
            ui.painter().galley(egui::pos2(rect.left() + 12.0, rect.top() + 4.0 - hov), g, color);
            if menu {
                paint_icon(ui, Rect::from_center_size(egui::pos2(rect.left() + 12.0 + gw + 10.0, rect.top() + 12.0 - hov + hov * 2.0), Vec2::splat(12.0)), ic::CHEVRON_DOWN, 12.0, color);
            }
            rects.push(rect);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                out = Some(i);
            }
        }
    });
    let y = top + 30.0;
    // Over Home's art the full-width baseline reads as a black line; skip it there.
    if !ui.ctx().data(|d| d.get_temp::<bool>(egui::Id::unique("tabs-no-baseline"))).unwrap_or(false) {
        ui.painter().hline(left..=left + full, y - 0.5, Stroke::new(1.0, p.line));
    }
    // The underline slides (with a little overshoot) to the selected tab.
    if let Some(r) = rects.get(selected) {
        let t = 0.28;
        let x0 = ui.ctx().animate_value_with_time(id.with(0), r.left() - left, t) + left;
        let x1 = ui.ctx().animate_value_with_time(id.with(1), r.right() - left, t * 1.25) + left;
        let bar = Rect::from_min_max(egui::pos2(x0.min(x1), y - 2.5), egui::pos2(x1.max(x0), y));
        ui.painter().add(egui::Shadow { offset: [0, 0], blur: 10, spread: 0, color: p.hi.gamma_multiply(0.7) }.as_shape(bar, 2));
        ui.painter().rect_filled(bar, 2, p.hi);
    }
    ui.add_space(14.0);
    (out, rects)
}

/// Pill segmented control (filters). Returns true when the selection changed.
pub fn segmented(ui: &mut Ui, labels: &[&str], selected: &mut usize) -> bool {
    let p = pal(ui);
    let mut changed = false;
    egui::Frame::new().fill(p.raise).stroke(Stroke::new(1.0, p.line)).corner_radius(8).inner_margin(2).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (i, l) in labels.iter().enumerate() {
                let on = i == *selected;
                let g = ui.painter().layout_no_wrap(l.to_string(), font_medium(12.0), Color32::PLACEHOLDER);
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 20.0, 26.0), Sense::click());
                if on {
                    ui.painter().rect_filled(rect, 6, p.fg);
                } else if resp.hovered() {
                    ui.painter().rect_filled(rect, 6, p.hover);
                }
                let c = if on { p.ink } else if resp.hovered() { p.fg } else { p.dim };
                ui.painter().galley(rect.center() - g.size() / 2.0, g, c);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !on {
                    *selected = i;
                    changed = true;
                }
            }
        });
    });
    changed
}

/// Small rounded tag (bg-raise, border, 11px).
pub fn badge(ui: &mut Ui, text: &str) -> egui::Response {
    let p = pal(ui);
    egui::Frame::new()
        .fill(p.raise)
        .stroke(Stroke::new(1.0, p.line_strong))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| ui.label(RichText::new(text).size(10.5).color(p.dim)))
        .response
}

/// Inverted tag (fg background), for "in game", "Active".
pub fn badge_strong(ui: &mut Ui, text: &str) -> egui::Response {
    let p = pal(ui);
    egui::Frame::new()
        .fill(p.fg)
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(6, 1))
        .show(ui, |ui| ui.label(medium(text, 10.5).color(p.ink)))
        .response
}

/// Single-line input styled like Kuro's Input.
pub fn input(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> egui::Response {
    let p = pal(ui);
    ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(RichText::new(hint).color(p.mute))
            .desired_width(width)
            .margin(egui::Margin::symmetric(10, 7))
            .font(font(12.5)),
    )
}

/// Search box with a magnifier icon. Returns the TextEdit response.
pub fn search(ui: &mut Ui, text: &mut String, hint: &str, width: f32) -> egui::Response {
    let p = pal(ui);
    let resp = ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(RichText::new(hint).color(p.mute))
            .desired_width(width)
            .margin(egui::Margin { left: 30, right: 10, top: 7, bottom: 7 })
            .font(font(12.5)),
    );
    let r = Rect::from_min_size(resp.rect.min + Vec2::new(8.0, 0.0), Vec2::new(16.0, resp.rect.height()));
    paint_icon(ui, r, ic::SEARCH, 13.0, p.mute);
    resp
}

/// A centred dialog over a dark scrim, like Kuro's Modal. Returns false when
/// the user closed it (Escape or clicking outside).
pub fn modal(ctx: &egui::Context, id: &str, title: &str, wide: bool, add: impl FnOnce(&mut Ui)) -> bool {
    let p = palette();
    let m = egui::Modal::new(egui::Id::unique(id))
        .backdrop_color(Color32::from_black_alpha(200))
        .frame(egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.line_strong)).corner_radius(16).inner_margin(24))
        .show(ctx, |ui| {
            ui.set_width(if wide { 712.0 } else { 392.0 });
            ui.label(semibold(title, 16.0).color(p.fg));
            ui.add_space(8.0);
            let max = (ctx.content_rect().height() * 0.88 - 90.0).max(64.0);
            // The area only offers last frame's height, so without a minimum a
            // dialog whose content grows would stay small and scroll instead.
            egui::ScrollArea::vertical().max_height(max).min_scrolled_height(max).auto_shrink([false, true]).show(ui, add);
        });
    !m.should_close()
}

/// A dialog's button row, right-aligned. It has a fixed height because a bare
/// `with_layout` centers in, and so takes up, all the height a modal may use.
pub fn actions(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 32.0), egui::Layout::right_to_left(egui::Align::Center), add);
}

// ── Images ──────────────────────────────────────────────────────────────────

/// An image from a URL (or a raised box while there is none).
pub fn image(ui: &mut Ui, url: Option<&str>, size: Vec2, radius: u8) -> egui::Response {
    let p = pal(ui);
    match url.filter(|u| !u.is_empty()) {
        Some(u) => {
            let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
            ui.painter().rect_filled(rect, radius, p.raise);
            egui::Image::new(u.to_string()).corner_radius(radius).paint_at(ui, rect);
            resp
        }
        None => {
            let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
            ui.painter().rect_filled(rect, radius, p.raise);
            resp
        }
    }
}

/// Round headshot with a line border; shows `fallback` (an initial) without an image.
pub fn avatar(ui: &mut Ui, url: Option<&str>, size: f32) -> egui::Response {
    avatar_initial(ui, url, size, "")
}

pub fn avatar_initial(ui: &mut Ui, url: Option<&str>, size: f32, fallback: &str) -> egui::Response {
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    ui.painter().circle_filled(rect.center(), size / 2.0, p.raise);
    match url.filter(|u| !u.is_empty()) {
        Some(u) => {
            egui::Image::new(u.to_string()).corner_radius((size / 2.0) as u8).paint_at(ui, rect);
        }
        None if !fallback.is_empty() => {
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, fallback, font_semibold(size * 0.4), p.fg);
        }
        None => {}
    }
    ui.painter().circle_stroke(rect.center(), size / 2.0 - 0.5, Stroke::new(1.0, p.line_strong));
    resp
}

/// A small presence dot on the bottom-right of an avatar rect.
pub fn presence_badge(ui: &Ui, rect: Rect, presence: Presence) {
    if matches!(presence, Presence::Offline) {
        return;
    }
    let p = pal(ui);
    let c = rect.right_bottom() - Vec2::splat(rect.width() * 0.14);
    let r = (rect.width() * 0.13).max(3.5);
    ui.painter().circle_filled(c, r + 2.0, p.ink);
    ui.painter().circle_filled(c, r, presence_color(presence));
}

pub fn presence_color(p: Presence) -> Color32 {
    match p {
        Presence::InGame => theme::GOOD,
        Presence::InStudio => theme::WARN,
        Presence::Online => Color32::from_rgb(96, 165, 250),
        _ => Color32::from_gray(90),
    }
}

pub fn presence_label(p: Presence) -> &'static str {
    match p {
        Presence::InGame => "In game",
        Presence::InStudio => "In Studio",
        Presence::Online => "Online",
        _ => "Offline",
    }
}

pub fn dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.5, color);
}

// ── Games ───────────────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
pub enum TileAction {
    Open,
    Play,
    Servers,
}

/// Kuro's GameTile: square icon with hover Play and server buttons, name,
/// rating and players.
pub fn game_tile(ui: &mut Ui, g: &GameCard, width: f32) -> Option<TileAction> {
    let p = pal(ui);
    let mut act = None;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, width + 40.0), Sense::click());
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let img = Rect::from_min_size(rect.min, Vec2::splat(width));
    let hovered = ui.rect_contains_pointer(rect);
    ui.painter().rect_filled(img, 8, p.raise);
    match g.icon.as_deref() {
        Some(u) => {
            egui::Image::new(u.to_string()).corner_radius(8).paint_at(ui, img);
        }
        None => {
            ui.painter().text(img.center(), Align2::CENTER_CENTER, "No image", font(11.0), p.mute);
        }
    }
    ui.painter().rect_stroke(img, 8, Stroke::new(1.0, p.line), StrokeKind::Inside);
    if hovered {
        let play = Rect::from_min_size(img.right_bottom() - Vec2::new(44.0, 44.0), Vec2::splat(36.0));
        let srv = play.translate(Vec2::new(-40.0, 0.0));
        let pr = ui.interact(play, resp.id.with("play"), Sense::click());
        let sr = ui.interact(srv, resp.id.with("srv"), Sense::click());
        paint_play(ui, play, &p, pr.hovered());
        ui.painter().circle(srv.center(), 18.0, p.panel.gamma_multiply(0.92), Stroke::new(1.0, p.line_strong));
        paint_icon(ui, srv, ic::SERVER, 14.0, p.fg);
        if pr.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!("Play {}", g.name)).clicked() {
            act = Some(TileAction::Play);
        }
        if sr.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Pick a server").clicked() {
            act = Some(TileAction::Servers);
        }
    }
    let name_pos = egui::pos2(rect.left(), img.bottom() + 8.0);
    let name = ui.painter().layout(g.name.clone(), font_medium(13.0), p.fg, width);
    let name = if name.rows.len() > 1 {
        let mut job = egui::text::LayoutJob::simple_singleline(g.name.clone(), font_medium(13.0), p.fg);
        job.wrap = egui::text::TextWrapping::truncate_at_width(width);
        ui.painter().layout_job(job)
    } else {
        name
    };
    ui.painter().galley(name_pos, name, p.fg);
    let mut x = rect.left();
    let y = img.bottom() + 31.0;
    let mut meta = |icon: &str, text: String| {
        ui.painter().text(egui::pos2(x + 5.0, y), Align2::CENTER_CENTER, icon, font_icon(11.0), p.mute);
        let r = ui.painter().text(egui::pos2(x + 14.0, y), Align2::LEFT_CENTER, text, font(11.0), p.mute);
        x = r.right() + 12.0;
    };
    if let Some(r) = g.rating() {
        meta(ic::THUMBS_UP, format!("{r}%"));
    }
    if let Some(n) = g.player_count {
        meta(ic::USERS, num(n as i64));
    }
    if act.is_none() && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        act = Some(TileAction::Open);
    }
    act
}

/// Grid of tiles at least `min` wide, filling the row (auto-fill grid).
pub fn game_grid(ui: &mut Ui, games: &[GameCard], min: f32) -> (Option<GameCard>, Option<GameCard>) {
    let (mut open, mut play) = (None, None);
    let gap = 16.0;
    let w = ui.available_width();
    let cols = ((w + gap) / (min + gap)).floor().max(1.0) as usize;
    let tile = (w - gap * (cols as f32 - 1.0)) / cols as f32;
    for row in games.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for g in row {
                match game_tile(ui, g, tile) {
                    Some(TileAction::Play) => play = Some(g.clone()),
                    Some(_) => open = Some(g.clone()),
                    None => {}
                }
            }
        });
        ui.add_space(gap - ui.spacing().item_spacing.y);
    }
    (open, play)
}

/// Kuro's GameRow: a titled auto-fill grid of 132px+ tiles.
pub fn game_row(ui: &mut Ui, _id: &str, games: &[GameCard]) -> (Option<GameCard>, Option<GameCard>) {
    game_grid(ui, games, 132.0)
}

// ── States ──────────────────────────────────────────────────────────────────

pub fn loading(ui: &mut Ui) {
    let p = pal(ui);
    ui.horizontal(|ui| {
        ui.add(egui::Spinner::new().size(14.0).color(p.mute));
        ui.label(RichText::new("Loading…").size(12.0).color(p.mute));
    });
}

/// An error line with a Retry button. Returns true if Retry was pressed.
pub fn error(ui: &mut Ui, msg: &str) -> bool {
    let p = pal(ui);
    let mut retry = false;
    egui::Frame::new().fill(p.raise).stroke(Stroke::new(1.0, p.line_strong)).corner_radius(8).inner_margin(egui::Margin::symmetric(12, 6)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(RichText::new(msg).size(12.5).color(p.dim)).wrap());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                retry = btn(ui, Variant::Ghost, Some(ic::REFRESH_CW), "Retry").clicked();
            });
        });
    });
    retry
}

/// Dashed empty-state box, like Kuro's empty lists.
pub fn empty(ui: &mut Ui, msg: &str) {
    let p = pal(ui);
    let w = ui.available_width();
    let galley = ui.painter().layout(msg.to_string(), font(12.5), p.mute, w - 40.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, galley.size().y + 48.0), Sense::hover());
    dashed_rect(ui, rect, p.line_strong);
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, p.mute);
}

pub fn dashed_rect(ui: &Ui, rect: Rect, color: Color32) {
    let r = rect.shrink(0.5);
    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    ui.painter().extend(egui::Shape::dashed_line(&pts, Stroke::new(1.0, color), 4.0, 3.0));
}

/// A small stat card: label above a big number.
pub fn stat(ui: &mut Ui, label: &str, value: String) {
    let p = pal(ui);
    card_fit(ui, |ui| {
        ui.set_min_width(140.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(RichText::new(label).size(11.0).color(p.mute));
            ui.label(semibold(value, 20.0).color(p.fg));
        });
    });
}

/// Hover tooltip text that wraps.
pub fn tip(resp: egui::Response, text: impl Into<WidgetText>) -> egui::Response {
    resp.on_hover_text(text)
}

// ── Formatting ──────────────────────────────────────────────────────────────

pub fn num(n: i64) -> String {
    let a = n.unsigned_abs() as f64;
    let sign = if n < 0 { "-" } else { "" };
    let trim = |s: String| s.trim_end_matches(".0").to_string();
    if a >= 1e9 {
        format!("{sign}{}B", trim(format!("{:.1}", a / 1e9)))
    } else if a >= 1e6 {
        format!("{sign}{}M", trim(format!("{:.1}", a / 1e6)))
    } else if a >= 1e3 {
        format!("{sign}{}K", trim(format!("{:.1}", a / 1e3)))
    } else {
        format!("{n}")
    }
}

pub fn commas(n: i64) -> String {
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

pub fn robux(n: i64) -> String {
    format!("R$ {}", commas(n))
}

pub fn duration(ms: i64) -> String {
    let m = ms / 60_000;
    if m < 1 {
        format!("{}s", ms / 1000)
    } else if m < 60 {
        format!("{m}m")
    } else {
        format!("{}h {}m", m / 60, m % 60)
    }
}

pub fn ago_ms(ts: i64) -> String {
    let d = ruvai_core::accounts::now_ms() - ts;
    if d < 60_000 {
        "just now".into()
    } else if d < 3_600_000 {
        format!("{}m ago", d / 60_000)
    } else if d < 86_400_000 {
        format!("{}h ago", d / 3_600_000)
    } else {
        format!("{}d ago", d / 86_400_000)
    }
}

/// Short age: now, 5m, 3h, 2d.
pub fn ago_short(ts: i64) -> String {
    let m = (ruvai_core::accounts::now_ms() - ts) / 60_000;
    if m < 1 {
        "now".into()
    } else if m < 60 {
        format!("{m}m")
    } else if m < 1440 {
        format!("{}h", m / 60)
    } else {
        format!("{}d", m / 1440)
    }
}

pub fn ago_iso(iso: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(iso).map(|d| ago_ms(d.timestamp_millis())).unwrap_or_default()
}

pub fn date(iso: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(iso).map(|d| d.format("%b %e, %Y").to_string()).unwrap_or_else(|_| iso.chars().take(10).collect())
}

/// Kuro's Home row: title, count, optional extra buttons and scroll arrows,
/// then one horizontally scrolling line of 124px tiles. `below` draws under
/// each tile. Returns the tile clicked and what was clicked on it.
pub fn game_strip(
    ui: &mut Ui,
    id: &str,
    title: &str,
    games: &[GameCard],
    extra: impl FnOnce(&mut Ui),
    below: Option<&dyn Fn(&mut Ui, &GameCard)>,
) -> Option<(GameCard, TileAction)> {
    if games.is_empty() {
        return None;
    }
    let p = pal(ui);
    let key = egui::Id::unique(("strip", id));
    let (offset, width): (f32, f32) = ui.data(|d| d.get_temp(key)).unwrap_or((0.0, 600.0));
    let mut scroll_to = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if !title.is_empty() {
            ui.label(semibold(title, 12.5));
        }
        ui.label(RichText::new(games.len().to_string()).size(11.0).color(p.mute));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            if small_icon(ui, ic::CHEVRON_RIGHT, 15.0, &format!("Scroll {title} right")).clicked() {
                scroll_to = Some(offset + width * 0.8);
            }
            if small_icon(ui, ic::CHEVRON_LEFT, 15.0, &format!("Scroll {title} left")).clicked() {
                scroll_to = Some((offset - width * 0.8).max(0.0));
            }
            extra(ui);
        });
    });
    ui.add_space(2.0);
    let mut out = None;
    let mut area = egui::ScrollArea::horizontal().id_salt(key).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden);
    if let Some(x) = scroll_to {
        area = area.horizontal_scroll_offset(x).animated(true);
    }
    let res = area.show(ui, |ui| {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            for g in games {
                ui.vertical(|ui| {
                    ui.set_width(124.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if let Some(a) = game_tile(ui, g, 124.0) {
                        out = Some((g.clone(), a));
                    }
                    if let Some(b) = below {
                        b(ui, g);
                    }
                });
            }
        });
    });
    ui.data_mut(|d| d.insert_temp(key, (res.state.clamped_offset().x, res.inner_rect.width())));
    ui.add_space(20.0);
    out
}

/// A tiny icon button (p-1, mute → fg on hover).
pub fn small_icon(ui: &mut Ui, icon: &str, size: f32, tip: &str) -> egui::Response {
    small_icon_ex(ui, icon, size, tip, true)
}

pub fn small_icon_ex(ui: &mut Ui, icon: &str, size: f32, tip: &str, enabled: bool) -> egui::Response {
    let p = pal(ui);
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size + 8.0), if enabled { Sense::click() } else { Sense::hover() });
    let c = if !enabled { p.mute.gamma_multiply(0.35) } else if resp.hovered() { p.fg } else { p.mute };
    paint_icon(ui, rect, icon, size, c);
    let resp = if enabled { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    if tip.is_empty() { resp } else { resp.on_hover_text(tip) }
}

/// Kuro's PanelCard: a compact card with an uppercase tracked title.
pub fn panel_card(ui: &mut Ui, title: &str, action: impl FnOnce(&mut Ui), add: impl FnOnce(&mut Ui)) {
    card_with(ui, 12, |ui| {
        ui.horizontal(|ui| {
            caps(ui, title);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), action);
        });
        ui.add_space(2.0);
        add(ui);
    });
}

/// 10px semibold uppercase label with wide tracking.
pub fn caps(ui: &mut Ui, text: &str) -> egui::Response {
    let p = pal(ui);
    let mut job = egui::text::LayoutJob::default();
    job.append(&text.to_uppercase(), 0.0, egui::text::TextFormat { font_id: font_semibold(10.0), color: p.mute, extra_letter_spacing: 1.8, ..Default::default() });
    ui.label(job)
}

/// A muted text link (10–12px) that turns fg on hover.
pub fn link(ui: &mut Ui, text: &str, size: f32) -> egui::Response {
    let p = pal(ui);
    let g = ui.painter().layout_no_wrap(text.to_string(), font(size), Color32::PLACEHOLDER);
    let (r, resp) = ui.allocate_exact_size(g.size(), Sense::click());
    ui.painter().galley(r.min, g, if resp.hovered() { p.fg } else { p.mute });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Kuro's GameRow: a 13px title over an auto-fill grid of 132px+ tiles.
pub fn game_section(ui: &mut Ui, title: &str, games: &[GameCard]) -> Option<(GameCard, TileAction)> {
    if games.is_empty() {
        return None;
    }
    if !title.is_empty() {
        ui.label(semibold(title, 13.0));
        ui.add_space(4.0);
    }
    let gap = 16.0;
    let w = ui.available_width();
    let cols = ((w + gap) / (132.0 + gap)).floor().max(1.0) as usize;
    let tile = ((w - gap * (cols as f32 - 1.0)) / cols as f32).floor();
    let mut out = None;
    for row in games.chunks(cols) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for g in row {
                if let Some(a) = game_tile(ui, g, tile) {
                    out = Some((g.clone(), a));
                }
            }
        });
        ui.add_space(gap - ui.spacing().item_spacing.y);
    }
    if !title.is_empty() {
        ui.add_space(16.0);
    }
    out
}

/// Rounded-full filter pill (Kuro's genre chips): fg when on, outlined when off.
pub fn pill(ui: &mut Ui, label: &str, count: Option<usize>, on: bool) -> egui::Response {
    let p = pal(ui);
    let f = if on { font_medium(12.0) } else { font(12.0) };
    let g = ui.painter().layout_no_wrap(label.to_string(), f, Color32::PLACEHOLDER);
    let cg = count.map(|n| ui.painter().layout_no_wrap(n.to_string(), font(12.0), Color32::PLACEHOLDER));
    let extra = cg.as_ref().map(|c| c.size().x + 5.0).unwrap_or(0.0);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + extra + 24.0, 28.0), Sense::click());
    let hov = resp.hovered();
    let h = ui.ctx().animate_bool_with_time(resp.id, hov, 0.12);
    if on {
        ui.painter().rect_filled(r, 14, p.hi);
    } else {
        ui.painter().rect(r, 14, p.raise.gamma_multiply(h), Stroke::new(1.0, p.line.lerp_to_gamma(p.hi, h * 0.6)), StrokeKind::Inside);
    }
    let c = if on { p.hi_fg } else if hov { p.fg } else { p.dim };
    let y = r.center().y - g.size().y / 2.0;
    let gx = g.size().x;
    ui.painter().galley(egui::pos2(r.left() + 12.0, y), g, c);
    if let Some(cg) = cg {
        ui.painter().galley(egui::pos2(r.left() + 12.0 + gx + 5.0, y), cg, if on { p.hi_fg.gamma_multiply(0.7) } else { p.mute });
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A compact dropdown (h-7, bordered), returns true when changed.
pub fn select(ui: &mut Ui, id: &str, current: &mut usize, options: &[&str], width: f32) -> bool {
    let before = *current;
    egui::ComboBox::from_id_salt(id)
        .width(width)
        .selected_text(RichText::new(options.get(*current).copied().unwrap_or("")).size(12.0))
        .show_ui(ui, |ui| {
            for (i, o) in options.iter().enumerate() {
                ui.selectable_value(current, i, RichText::new(*o).size(12.0));
            }
        });
    *current != before
}

/// Big search input (h-10, magnifier left, clear button right).
pub fn search_big(ui: &mut Ui, text: &mut String, hint: &str) -> egui::Response {
    let p = pal(ui);
    let w = ui.available_width();
    let resp = ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(RichText::new(hint).color(p.mute))
            .desired_width(w)
            .margin(egui::Margin { left: 34, right: 34, top: 11, bottom: 11 })
            .font(font(13.0)),
    );
    let r = Rect::from_min_size(resp.rect.min + Vec2::new(10.0, 0.0), Vec2::new(16.0, resp.rect.height()));
    paint_icon(ui, r, ic::SEARCH, 15.0, p.mute);
    if !text.is_empty() {
        let cr = Rect::from_min_size(egui::pos2(resp.rect.right() - 30.0, resp.rect.top()), Vec2::new(24.0, resp.rect.height()));
        let c = ui.interact(cr, resp.id.with("clear"), Sense::click());
        paint_icon(ui, cr, ic::X, 15.0, if c.hovered() { p.fg } else { p.mute });
        if c.on_hover_text("Clear search").clicked() {
            text.clear();
        }
    }
    resp
}

/// A card whose rows are separated by lines (Kuro's `Card divide-y`).
pub fn divided<T>(ui: &mut Ui, items: &[T], margin: egui::Margin, mut row: impl FnMut(&mut Ui, usize, &T)) {
    let p = pal(ui);
    egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.line)).corner_radius(12).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        for (i, it) in items.iter().enumerate() {
            if i > 0 {
                line(ui);
            }
            egui::Frame::new().inner_margin(margin).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 4.0;
                row(ui, i, it);
            });
        }
    });
}

/// Rectangular tab button (h-8, rounded-md): fg when on.
pub fn tab_button(ui: &mut Ui, label: &str, count: Option<usize>, on: bool) -> egui::Response {
    let p = pal(ui);
    let f = if on { font_medium(13.0) } else { font(13.0) };
    let mut job = egui::text::LayoutJob::default();
    let c = if on { p.hi_fg } else { Color32::PLACEHOLDER };
    job.append(label, 0.0, egui::TextFormat { font_id: f, color: c, ..Default::default() });
    if let Some(n) = count {
        job.append(&format!(" · {n}"), 0.0, egui::TextFormat { font_id: font(13.0), color: if on { p.hi_fg.gamma_multiply(0.7) } else { p.mute }, ..Default::default() });
    }
    let g = ui.painter().layout_job(job);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 24.0, 32.0), Sense::click());
    let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.12);
    let sel = ui.ctx().animate_bool_with_time(resp.id.with("on"), on, 0.18);
    if sel > 0.0 {
        ui.painter().rect_filled(Rect::from_center_size(r.center(), r.size() * (0.85 + 0.15 * sel)), 8, p.hi.gamma_multiply(sel));
    }
    if !on && h > 0.0 {
        ui.painter().rect_filled(r, 8, p.hover.gamma_multiply(h));
    }
    ui.painter().galley(r.center() - g.size() / 2.0, g, if resp.hovered() { p.fg } else { p.dim });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Account chip toggle (rounded-full, fg when picked).
pub fn account_chip(ui: &mut Ui, label: &str, on: bool) -> egui::Response {
    let p = pal(ui);
    let g = ui.painter().layout_no_wrap(label.to_string(), font(12.0), Color32::PLACEHOLDER);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 24.0, 32.0), Sense::click());
    if on {
        ui.painter().rect(r, 16, p.fg, Stroke::new(1.0, p.fg), StrokeKind::Inside);
    } else {
        ui.painter().rect_stroke(r, 16, Stroke::new(1.0, p.line_strong), StrokeKind::Inside);
    }
    ui.painter().galley(r.center() - g.size() / 2.0, g, if on { p.ink } else { p.dim });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Kuro's WatchButton: "notify me when they join a game".
pub fn watch_button(ui: &mut Ui, user_id: u64, username: &str, compact: bool) -> egui::Response {
    let on = ruvai_core::settings::settings().watchlist.iter().any(|w| w.user_id == user_id);
    let tip = if on { format!("Stop notifying about {username}") } else { format!("Notify me when {username} joins a game") };
    let icon = if on { ic::BELL_RING } else { ic::BELL_PLUS };
    let v = if on { Variant::Primary } else if compact { Variant::Ghost } else { Variant::Secondary };
    let label = if compact { "" } else if on { "Watching" } else { "Notify me" };
    let r = btn(ui, v, Some(icon), label).on_hover_text(tip);
    if r.clicked() {
        let name = username.to_string();
        ruvai_core::settings::SETTINGS.update(|s| {
            if on {
                s.watchlist.retain(|w| w.user_id != user_id);
            } else {
                s.watchlist.push(ruvai_core::settings::WatchedPlayer { user_id, username: name });
            }
        });
    }
    r
}

/// Avatar with a monochrome presence dot (filled = in game, dim = online).
pub fn avatar_presence(ui: &mut Ui, url: Option<&str>, size: f32, presence: Option<Presence>) -> egui::Response {
    let p = pal(ui);
    let r = avatar(ui, url, size);
    if let Some(pr) = presence {
        let c = r.rect.right_bottom() - Vec2::splat(size * 0.12);
        let fill = match pr {
            Presence::InGame | Presence::InStudio => p.fg,
            Presence::Online => p.dim,
            _ => p.line_strong,
        };
        ui.painter().circle_filled(c, size * 0.15 + 2.0, p.panel);
        ui.painter().circle_filled(c, size * 0.15, fill);
    }
    r
}

/// A painter clipped to `rect` whose `text` ends in "…" at the clip edge,
/// instead of cutting a letter in half. Everything else is the painter's.
pub struct Trunc(egui::Painter);

pub fn trunc(painter: &egui::Painter, rect: Rect) -> Trunc {
    Trunc(painter.with_clip_rect(rect))
}

impl std::ops::Deref for Trunc {
    type Target = egui::Painter;
    fn deref(&self) -> &egui::Painter {
        &self.0
    }
}

impl Trunc {
    pub fn text(&self, pos: egui::Pos2, anchor: Align2, text: impl ToString, font: egui::FontId, color: Color32) -> Rect {
        let clip = self.0.clip_rect();
        let room = match anchor.x() {
            egui::Align::Min => clip.right() - pos.x,
            egui::Align::Max => pos.x - clip.left(),
            egui::Align::Center => 2.0 * (pos.x - clip.left()).min(clip.right() - pos.x),
        };
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room.max(0.0));
        let galley = self.0.layout_job(job);
        let rect = anchor.anchor_size(pos, galley.size());
        self.0.galley(rect.min, galley, color);
        rect
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Quick Login opens on a one-line spinner, then grows to show the code:
    /// the dialog has to fit both, button row included.
    #[test]
    fn modal_fits_its_content() {
        let ctx = egui::Context::default();
        theme::install_fonts(&ctx);
        let mut frame_with = |h: f32| {
            let (mut visible, mut used) = (0.0, 0.0);
            for _ in 0..4 {
                let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1280.0, 800.0))), ..Default::default() };
                let mut out = ctx.run_ui(input, |ui| {
                    modal(ui.ctx(), "fit", "Fit", false, |ui| {
                        ui.allocate_space(Vec2::new(100.0, h));
                        actions(ui, |ui| {
                            let _ = btn(ui, Variant::Ghost, None, "Cancel");
                        });
                        visible = ui.clip_rect().height();
                        used = ui.min_rect().height();
                    });
                });
                out.textures_delta.clear();
            }
            (visible, used)
        };
        for h in [20.0, 300.0, 20.0] {
            let (visible, used) = frame_with(h);
            assert!(visible >= used, "{h}: only {visible} of {used} visible");
            assert!(used < h + 60.0, "{h}: dialog is {used} tall");
        }
    }
}
