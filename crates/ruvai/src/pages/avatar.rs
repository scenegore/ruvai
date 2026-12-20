//! Avatar editor, laid out like Kuro's: the render with background and
//! R6/R15 on the left with what you're wearing (layer order, adjust, take
//! off); sections and the inventory grid on the right. Item clicks show
//! at once and save in the background, one save at a time.
//!
//! Kuro also has a live 3D viewer; Ruvai shows Roblox's 2D render, which
//! refreshes after every change.

use crate::app::App;
use crate::icon_codes as ic;
use crate::rt::{Remote, Task};
use crate::widgets::{self, Variant, btn, btn_ex, card, medium};
use egui::{Color32, Rect, RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::api::avatar::{self, AvatarAsset, AvatarState, Rules, Scales};
use serde_json::{Value, json};

const SECTIONS: [(&str, &[&str]); 5] = [
    ("Outfits", &[]),
    ("Clothing", &["Tops", "Bottoms", "Shoes"]),
    ("Accessories", &["Hats", "Hair", "Face", "Neck"]),
    ("Body", &["Body"]),
    ("Animations", &["Animations"]),
];
const DEFAULT_TONES: [&str; 10] = ["f8d9c6", "eac8a9", "d9a37d", "b67b55", "8e5a3c", "5c3a26", "3b2417", "ffffff", "a3a2a5", "1b2a35"];
const BG_COLOURS: [&str; 3] = ["#0b0b0f", "#2a2f3a", "#dfe6ee"];

#[derive(Default)]
pub struct State {
    bg_menu: bool,
    show_wearing: bool,
    avatar: Remote<AvatarState>,
    rules: Remote<Rules>,
    backgrounds: Remote<Vec<(u64, String, Option<String>)>>,
    outfits: Remote<Vec<avatar::Outfit>>,
    items: Remote<(Vec<AvatarAsset>, Option<String>)>,
    items_key: String,
    more: Option<Task<(Vec<AvatarAsset>, Option<String>)>>,
    section: usize,
    cat: usize,
    /// Bigger changes (outfits, body, R6/R15, adjustments): save then reload.
    change: Option<Task<()>>,
    /// Wearing saves, one at a time; the newest list waits in `queued`.
    saving: Option<Task<()>>,
    queued: Option<Vec<(u64, Option<Value>)>>,
    /// Wearing before the save that's in flight, to roll back on failure.
    rollback: Option<Vec<AvatarAsset>>,
    rendering: Option<Task<Option<String>>>,
    error: Option<String>,
    adjusting: Option<u64>,
    adjust: [[f64; 3]; 3],
    per_axis: bool,
    scales: Option<Scales>,
    custom_skin: Option<String>,
    bg: Option<Option<String>>,
}

fn layered(w: &[AvatarAsset]) -> Vec<AvatarAsset> {
    let mut v: Vec<AvatarAsset> = w.iter().filter(|a| a.layer().is_some()).cloned().collect();
    v.sort_by(|a, b| a.layer().partial_cmp(&b.layer()).unwrap_or(std::cmp::Ordering::Equal));
    v
}

fn meta_vec(m: &Option<Value>, key: &str, default: f64) -> [f64; 3] {
    let v = m.as_ref().map(|m| &m[key]);
    let g = |k: &str| v.and_then(|v| v[k].as_f64()).unwrap_or(default);
    [g("X"), g("Y"), g("Z")]
}

impl State {
    fn render_after(&mut self, ctx: &egui::Context) {
        let prev = self.avatar.data.as_ref().and_then(|a| a.render.clone());
        self.rendering = Some(Task::spawn(ctx, async move { Ok(avatar::render(prev).await) }));
    }

    /// Show a new wearing list at once and save it (queued behind any save in flight).
    fn wear(&mut self, ctx: &egui::Context, wearing: Vec<AvatarAsset>) {
        let Some(a) = &mut self.avatar.data else { return };
        let prev = std::mem::replace(&mut a.wearing, wearing.clone());
        self.error = None;
        let body: Vec<(u64, Option<Value>)> = wearing.into_iter().map(|w| (w.id, w.meta)).collect();
        if self.saving.is_some() {
            self.queued = Some(body);
        } else {
            self.rollback = Some(prev);
            self.saving = Some(Task::spawn(ctx, avatar::set_wearing(body)));
        }
    }

    fn big_change(&mut self, ctx: &egui::Context, fut: impl std::future::Future<Output = anyhow::Result<()>> + Send + 'static) {
        self.error = None;
        self.change = Some(Task::spawn(ctx, fut));
    }

    fn poll(&mut self, ctx: &egui::Context) {
        self.avatar.poll();
        self.rules.poll();
        self.backgrounds.poll();
        self.outfits.poll();
        self.items.poll();
        if let Some(t) = &mut self.saving {
            if let Some(r) = t.take() {
                self.saving = None;
                match r {
                    Ok(()) => self.render_after(ctx),
                    Err(e) => {
                        if let (Some(a), Some(prev)) = (&mut self.avatar.data, self.rollback.take()) {
                            a.wearing = prev;
                        }
                        self.error = Some(e);
                    }
                }
                if let Some(body) = self.queued.take() {
                    self.rollback = self.avatar.data.as_ref().map(|a| a.wearing.clone());
                    self.saving = Some(Task::spawn(ctx, avatar::set_wearing(body)));
                }
            }
        }
        if let Some(t) = &mut self.change {
            if let Some(r) = t.take() {
                self.change = None;
                match r {
                    Ok(()) => {
                        // Reload everything but keep the old picture until the new render is in.
                        let keep = self.avatar.data.as_ref().and_then(|a| a.render.clone());
                        self.avatar.load(ctx, async move {
                            let mut a = avatar::avatar().await?;
                            a.render = keep;
                            Ok(a)
                        });
                        self.render_after(ctx);
                        self.scales = None;
                    }
                    Err(e) => self.error = Some(e),
                }
            }
        }
        if let Some(t) = &mut self.rendering {
            if let Some(r) = t.take() {
                self.rendering = None;
                if let (Ok(Some(url)), Some(a)) = (r, &mut self.avatar.data) {
                    a.render = Some(url);
                }
            }
        }
        if let Some(t) = &mut self.more {
            if let Some(r) = t.take() {
                self.more = None;
                match r {
                    Ok((more, next)) => {
                        if let Some((list, cursor)) = &mut self.items.data {
                            list.extend(more);
                            *cursor = next;
                        }
                    }
                    Err(e) => self.error = Some(e),
                }
            }
        }
    }

    fn busy(&self) -> bool {
        self.change.is_some()
    }
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let p = widgets::pal(ui);
    st.poll(&ctx);
    widgets::page_header(ui, "Avatar", Some("Changes save to your Roblox account right away."), |_| {});
    if !super::need_account(app, ui) {
        return;
    }
    st.avatar.ensure(&ctx, avatar::avatar);
    st.rules.ensure(&ctx, avatar::rules);
    st.backgrounds.ensure(&ctx, avatar::backgrounds);
    if st.bg.is_none() {
        st.bg = Some(ctx.data_mut(|d| d.get_persisted::<Option<String>>(egui::Id::unique("avatar-bg"))).flatten());
    }
    if let Some(e) = st.error.clone().or_else(|| st.avatar.error.clone()) {
        widgets::notice(ui, e, true);
        ui.add_space(12.0);
    }

    let w = ui.available_width();
    let side_by_side = w >= 600.0;
    let left_w = if side_by_side { (w * 0.36).clamp(220.0, 320.0) } else { w };
    if side_by_side {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 20.0;
            ui.vertical(|ui| {
                ui.set_width(left_w);
                left(st, ui, &ctx, left_w);
            });
            ui.vertical(|ui| {
                ui.set_width(w - left_w - 20.0);
                right(st, ui, &ctx);
            });
        });
    } else {
        left(st, ui, &ctx, left_w);
        ui.add_space(16.0);
        right(st, ui, &ctx);
    }
    let _ = p;
}

fn left(st: &mut State, ui: &mut Ui, ctx: &egui::Context, w: f32) {
    let p = widgets::pal(ui);
    ui.spacing_mut().item_spacing.y = 12.0;
    // The render.
    let size = if w < 400.0 { w } else { w.min(320.0) };
    let (r, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    let bg = st.bg.clone().flatten();
    ui.painter().rect(r, 12, p.panel, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    match bg.as_deref() {
        Some(c) if c.starts_with('#') => {
            ui.painter().rect_filled(r.shrink(1.0), 11, crate::theme::hex(c));
        }
        Some(url) => {
            egui::Image::new(url.to_string()).corner_radius(11).fit_to_exact_size(r.size()).paint_at(ui, r.shrink(1.0));
        }
        None => {}
    }
    let busy = st.busy();
    match st.avatar.data.as_ref().and_then(|a| a.render.clone()) {
        Some(url) => {
            egui::Image::new(url).tint(if busy { Color32::from_white_alpha(100) } else { Color32::WHITE }).paint_at(ui, r.shrink(8.0));
        }
        None => {
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, ic::LOADER2, widgets::font_icon(18.0), p.mute);
        }
    }
    if busy {
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, ic::LOADER2, widgets::font_icon(20.0), p.fg);
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    }
    if st.rendering.is_some() && !busy {
        let pill = Rect::from_center_size(egui::pos2(r.center().x, r.bottom() - 18.0), Vec2::new(130.0, 22.0));
        ui.painter().rect(pill, 11, p.panel, Stroke::new(1.0, p.line_strong), egui::StrokeKind::Inside);
        ui.painter().text(pill.center(), egui::Align2::CENTER_CENTER, "Updating preview…", widgets::font(11.0), p.dim);
    }
    let rr = Rect::from_center_size(egui::pos2(r.right() - 20.0, r.top() + 20.0), Vec2::splat(26.0));
    let resp = ui.interact(rr, ui.scope_id().with("refresh-render"), Sense::click());
    ui.painter().circle_filled(rr.center(), 13.0, Color32::from_black_alpha(140));
    ui.painter().text(rr.center(), egui::Align2::CENTER_CENTER, ic::REFRESH_CW, widgets::font_icon(13.0), if resp.hovered() { Color32::WHITE } else { Color32::from_white_alpha(200) });
    if resp.on_hover_text("Refresh render").clicked() {
        st.rendering = Some(Task::spawn(ctx, async { Ok(avatar::render(None).await) }));
    }

    // Background and R6/R15 sit on the render as small controls.
    let mut pick: Option<Option<String>> = None;
    let br = Rect::from_center_size(egui::pos2(r.left() + 20.0, r.top() + 20.0), Vec2::splat(26.0));
    let bresp = ui.interact(br, ui.scope_id().with("bg-menu"), Sense::click());
    ui.painter().circle_filled(br.center(), 13.0 + if bresp.hovered() { 1.0 } else { 0.0 }, Color32::from_black_alpha(140));
    widgets::paint_icon(ui, br, ic::PALETTE, 13.0, if bresp.hovered() { Color32::WHITE } else { Color32::from_white_alpha(200) });
    if bresp.on_hover_text("Background").clicked() {
        st.bg_menu = !st.bg_menu;
    }
    if st.bg_menu {
        let area = egui::Area::new(egui::Id::unique("avatar-bg-menu")).order(egui::Order::Foreground).fixed_pos(br.left_bottom() + Vec2::new(0.0, 6.0)).show(ctx, |ui| {
            egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.line_strong)).corner_radius(10).inner_margin(8).shadow(ctx.global_style().visuals.popup_shadow).show(ui, |ui| {
                ui.set_max_width(260.0);
                ui.label(RichText::new("Background").size(11.0).color(p.mute));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            let mut chip = |ui: &mut Ui, val: Option<String>, width: f32, tip: &str| {
                let on = bg == val;
                let (r, resp) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::click());
                match val.as_deref() {
                    None => {
                        // Checkerboard: no background.
                        for i in 0..4 {
                            for j in 0..4 {
                                if (i + j) % 2 == 0 {
                                    let c = Rect::from_min_size(r.min + Vec2::new(i as f32 * 7.0, j as f32 * 7.0), Vec2::splat(7.0));
                                    ui.painter().rect_filled(c.intersect(r), 0, p.raise);
                                }
                            }
                        }
                    }
                    Some(c) if c.starts_with('#') => {
                        ui.painter().rect_filled(r, 6, crate::theme::hex(c));
                    }
                    Some(url) => {
                        egui::Image::new(url.to_string()).corner_radius(6).paint_at(ui, r);
                    }
                }
                ui.painter().rect_stroke(r, 6, Stroke::new(1.0, if on { p.fg } else { p.line_strong }), egui::StrokeKind::Inside);
                if resp.on_hover_text(tip).clicked() {
                    pick = Some(val);
                }
            };
            chip(ui, None, 28.0, "No background");
            for c in BG_COLOURS {
                chip(ui, Some(c.to_string()), 28.0, c);
            }
            if let Some(list) = &st.backgrounds.data {
                for (_, name, img) in list.clone() {
                    if let Some(img) = img {
                        chip(ui, Some(img), 48.0, &name);
                    }
                }
            }
                });
            });
        });
        let outside = ctx.input(|i| i.pointer.any_pressed()) && !area.response.contains_pointer() && !ctx.pointer_hover_pos().is_some_and(|pos| br.contains(pos));
        if outside || pick.is_some() {
            st.bg_menu = false;
        }
    }
    if let Some(v) = pick {
        ctx.data_mut(|d| d.insert_persisted(egui::Id::unique("avatar-bg"), v.clone()));
        st.bg = Some(v);
    }
    let r15 = st.avatar.data.as_ref().map(|a| a.r15);
    let seg = Rect::from_min_size(egui::pos2(r.left() + 8.0, r.bottom() - 34.0), Vec2::new(88.0, 26.0));
    ui.painter().rect_filled(seg, 13, Color32::from_black_alpha(150));
    for (i, (label, is15)) in [("R6", false), ("R15", true)].into_iter().enumerate() {
        let cell = Rect::from_min_size(seg.min + Vec2::new(2.0 + i as f32 * 42.0, 2.0), Vec2::new(42.0, 22.0));
        let resp = ui.interact(cell, ui.scope_id().with(("rig", i)), Sense::click());
        let on = r15 == Some(is15);
        if on {
            ui.painter().rect_filled(cell, 11, p.hi);
        }
        let c = if on { p.hi_fg } else if resp.hovered() { Color32::WHITE } else { Color32::from_white_alpha(180) };
        ui.painter().text(cell.center(), egui::Align2::CENTER_CENTER, label, widgets::font_semibold(11.0), c);
        if resp.on_hover_text(if is15 { "R15 body" } else { "Classic R6 body" }).clicked() && !on && r15.is_some() && !st.busy() {
            st.big_change(ctx, avatar::set_avatar_type(is15));
        }
    }

    // Wearing / adjust.
    let adjusting = st.adjusting.and_then(|id| st.avatar.data.as_ref()?.wearing.iter().find(|w| w.id == id).cloned());
    if adjusting.is_none() && !st.show_wearing {
        let n = st.avatar.data.as_ref().map(|a| a.wearing.len()).unwrap_or(0);
        if widgets::btn(ui, widgets::Variant::Secondary, Some(ic::SHIRT), &format!("Wearing · {n} items")).on_hover_text("Reorder layers, adjust or take off items").clicked() {
            st.show_wearing = true;
        }
        return;
    }
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        match (&adjusting, st.rules.data.clone()) {
            (Some(item), Some(rules)) => adjust_panel(st, ui, ctx, item, &rules),
            _ => {
                if widgets::link(ui, "Hide", 11.0).clicked() {
                    st.show_wearing = false;
                }
                wearing_list(st, ui, ctx)
            }
        }
    });
}

fn wearing_list(st: &mut State, ui: &mut Ui, ctx: &egui::Context) {
    let p = widgets::pal(ui);
    let Some(a) = st.avatar.data.clone() else {
        widgets::loading(ui);
        return;
    };
    let can_adjust: Vec<String> = st.rules.data.as_ref().map(|r| r.adjust.keys().cloned().collect()).unwrap_or_default();
    let layers = layered(&a.wearing);
    ui.horizontal(|ui| {
        ui.label(medium("Wearing", 12.0).color(p.dim));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(format!("{} items", a.wearing.len())).size(10.0).color(p.mute));
        });
    });
    ui.add_space(4.0);
    let mut take_off = None;
    let mut move_layer: Option<(u64, i32)> = None;
    let mut adjust = None;
    let busy = st.busy();
    egui::ScrollArea::vertical().id_salt("wearing").max_height(340.0).show(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 2.0;
        for w in &a.wearing {
            let li = layers.iter().position(|l| l.id == w.id);
            let row = ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                widgets::image(ui, w.thumbnail.as_deref(), Vec2::splat(36.0), 6);
                let btns = 24.0 * (1.0 + if can_adjust.contains(&w.asset_type) { 1.0 } else { 0.0 } + if li.is_some() && layers.len() > 1 { 2.0 } else { 0.0 });
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - btns - 8.0).max(60.0));
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add(egui::Label::new(RichText::new(&w.name).size(12.0)).truncate());
                    let mut sub = w.asset_type.trim_end_matches("Accessory").to_string();
                    if let Some(i) = li {
                        sub.push_str(&format!(" · layer {}", i + 1));
                    }
                    let sc = meta_vec(&w.meta, "scale", 1.0)[0];
                    if (sc - 1.0).abs() > 0.001 {
                        sub.push_str(&format!(" · {}%", (sc * 100.0).round()));
                    }
                    ui.label(RichText::new(sub).size(10.0).color(p.mute));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    if mini(ui, ic::X, !busy).on_hover_text("Take off").clicked() {
                        take_off = Some(w.id);
                    }
                    if can_adjust.contains(&w.asset_type) && mini(ui, ic::MOVE3D, !busy).on_hover_text("Adjust position, rotation and size").clicked() {
                        adjust = Some(w.id);
                    }
                    if let Some(i) = li.filter(|_| layers.len() > 1) {
                        if mini(ui, ic::ARROW_UP, !busy && i + 1 < layers.len()).on_hover_text("Move outward").clicked() {
                            move_layer = Some((w.id, 1));
                        }
                        if mini(ui, ic::ARROW_DOWN, !busy && i > 0).on_hover_text("Move inward").clicked() {
                            move_layer = Some((w.id, -1));
                        }
                    }
                });
            });
            if row.response.hovered() {
                ui.painter().rect_filled(row.response.rect.expand(2.0), 8, p.raise.gamma_multiply(0.5));
            }
        }
    });
    if let Some(id) = take_off {
        let list = a.wearing.iter().filter(|w| w.id != id).cloned().collect();
        st.wear(ctx, list);
    }
    if let Some((id, dir)) = move_layer {
        if let Some(i) = layers.iter().position(|l| l.id == id) {
            let j = i as i32 + dir;
            if j >= 0 && (j as usize) < layers.len() {
                let (x, y) = (&layers[i], &layers[j as usize]);
                let (ox, oy) = (x.layer(), y.layer());
                let list = a
                    .wearing
                    .iter()
                    .map(|w| {
                        let mut w = w.clone();
                        let swap = if w.id == x.id { oy } else if w.id == y.id { ox } else { None };
                        if let (Some(o), Some(m)) = (swap, w.meta.as_mut()) {
                            m["order"] = json!(o);
                        }
                        w
                    })
                    .collect();
                st.wear(ctx, list);
            }
        }
    }
    if let Some(id) = adjust {
        if let Some(w) = a.wearing.iter().find(|w| w.id == id) {
            st.adjust = [meta_vec(&w.meta, "position", 0.0), meta_vec(&w.meta, "rotation", 0.0), meta_vec(&w.meta, "scale", 1.0)];
            let s = st.adjust[2];
            st.per_axis = (s[0] - s[1]).abs() > 1e-6 || (s[1] - s[2]).abs() > 1e-6;
            st.adjusting = Some(id);
        }
    }
}

fn mini(ui: &mut Ui, icon: &str, enabled: bool) -> egui::Response {
    let p = widgets::pal(ui);
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(24.0), if enabled { Sense::click() } else { Sense::hover() });
    let c = if !enabled { p.mute.gamma_multiply(0.35) } else if resp.hovered() { p.fg } else { p.mute };
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, icon, widgets::font_icon(13.0), c);
    resp
}

fn slider(ui: &mut Ui, label: &str, v: &mut f64, min: f64, max: f64, step: f64, fmt: impl Fn(f64) -> String) {
    let p = widgets::pal(ui);
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(11.0).color(p.dim));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(fmt(*v)).size(11.0).monospace().color(p.mute));
        });
    });
    ui.spacing_mut().slider_width = ui.available_width();
    let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
    ui.add(egui::Slider::new(v, lo..=hi).step_by(step).show_value(false));
}

fn caps(ui: &mut Ui, t: &str) {
    ui.label(RichText::new(t.to_uppercase()).font(widgets::font_semibold(11.0)).extra_letter_spacing(0.6).color(widgets::pal(ui).mute));
}

fn adjust_panel(st: &mut State, ui: &mut Ui, ctx: &egui::Context, item: &AvatarAsset, rules: &Rules) {
    let p = widgets::pal(ui);
    ui.horizontal(|ui| {
        widgets::image(ui, item.thumbnail.as_deref(), Vec2::splat(44.0), 8);
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - 30.0).max(60.0));
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.add(egui::Label::new(medium(&item.name, 13.0)).truncate());
            ui.label(RichText::new("The picture updates after Apply.").size(11.0).color(p.mute));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if mini(ui, ic::X, true).on_hover_text("Close").clicked() {
                st.adjusting = None;
            }
        });
    });
    let Some(b) = rules.adjust.get(&item.asset_type) else {
        ui.label(RichText::new("Roblox doesn't allow adjusting this item.").size(12.0).color(p.mute));
        return;
    };
    ui.add_space(8.0);
    ui.spacing_mut().item_spacing.y = 4.0;
    caps(ui, "Position");
    for (k, name) in ["Left / right", "Up / down", "Forward / back"].iter().enumerate() {
        slider(ui, name, &mut st.adjust[0][k], b.min[0][k], b.max[0][k], 0.01, |v| format!("{v:.2}"));
    }
    ui.add_space(6.0);
    caps(ui, "Rotation");
    for (k, name) in ["Tilt", "Turn", "Roll"].iter().enumerate() {
        slider(ui, name, &mut st.adjust[1][k], b.min[1][k], b.max[1][k], 1.0, |v| format!("{}°", v.round()));
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        caps(ui, "Size");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::link(ui, if st.per_axis { "Same on all sides" } else { "Each side separately" }, 11.0).clicked() {
                st.per_axis = !st.per_axis;
                if !st.per_axis {
                    let x = st.adjust[2][0];
                    st.adjust[2] = [x; 3];
                }
            }
        });
    });
    let pct = |v: f64| format!("{}%", (v * 100.0).round());
    if st.per_axis {
        for (k, name) in ["Width", "Height", "Depth"].iter().enumerate() {
            slider(ui, name, &mut st.adjust[2][k], b.min[2][k], b.max[2][k], 0.01, pct);
        }
    } else {
        let lo = b.min[2].iter().cloned().fold(f64::MIN, f64::max);
        let hi = b.max[2].iter().cloned().fold(f64::MAX, f64::min);
        let mut v = st.adjust[2][0];
        slider(ui, "Size", &mut v, lo, hi, 0.01, pct);
        st.adjust[2] = [v; 3];
    }
    ui.add_space(8.0);
    let saved = [meta_vec(&item.meta, "position", 0.0), meta_vec(&item.meta, "rotation", 0.0), meta_vec(&item.meta, "scale", 1.0)];
    let changed = saved != st.adjust;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if btn(ui, Variant::Secondary, Some(ic::ROTATE_CCW), "Reset").clicked() {
            st.adjust = [[0.0; 3], [0.0; 3], [1.0; 3]];
        }
        if btn_ex(ui, Variant::Primary, None, "Apply", changed && !st.busy()).clicked() {
            let v3 = |a: [f64; 3]| json!({ "X": a[0], "Y": a[1], "Z": a[2] });
            let mut meta = item.meta.clone().unwrap_or_else(|| json!({}));
            meta["position"] = v3(st.adjust[0]);
            meta["rotation"] = v3(st.adjust[1]);
            meta["scale"] = v3(st.adjust[2]);
            if meta["version"].is_null() {
                meta["version"] = json!(1);
            }
            let list: Vec<(u64, Option<Value>)> = st
                .avatar
                .data
                .as_ref()
                .map(|a| a.wearing.iter().map(|w| (w.id, if w.id == item.id { Some(meta.clone()) } else { w.meta.clone() })).collect())
                .unwrap_or_default();
            st.big_change(ctx, avatar::set_wearing(list));
        }
    });
}

fn right(st: &mut State, ui: &mut Ui, ctx: &egui::Context) {
    let p = widgets::pal(ui);
    // Sections.
    egui::Frame::new().fill(p.raise).stroke(Stroke::new(1.0, p.line)).corner_radius(12).inner_margin(4).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let n = SECTIONS.len() as f32;
        let each = (ui.available_width() - 4.0 * (n - 1.0)) / n;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            // The highlight slides between sections.
            let x0 = ui.cursor().left();
            let sel_x = x0 + st.section as f32 * (each + 4.0);
            let ax = ui.ctx().animate_value_with_time(ui.scope_id().with("avatar-seg"), sel_x - x0, 0.25) + x0;
            let top = ui.cursor().top();
            ui.painter().rect_filled(Rect::from_min_size(egui::pos2(ax, top), Vec2::new(each, 32.0)), 8, p.hi);
            for (i, (label, _)) in SECTIONS.iter().enumerate() {
                let on = st.section == i;
                let (r, resp) = ui.allocate_exact_size(Vec2::new(each, 32.0), Sense::click());
                let near = 1.0 - ((ax - r.left()).abs() / each).min(1.0);
                let c = if near > 0.5 { p.hi_fg } else if resp.hovered() { p.fg } else { p.dim };
                let _ = on;
                let f = if each < 80.0 { 11.0 } else { 13.0 };
                ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, *label, if on { widgets::font_medium(f) } else { widgets::font(f) }, c);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    st.section = i;
                    st.cat = 0;
                }
            }
        });
    });
    ui.add_space(10.0);
    let (_, cats) = SECTIONS[st.section];
    if cats.len() > 1 {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            for (i, c) in cats.iter().enumerate() {
                if widgets::pill(ui, c, None, st.cat == i).clicked() {
                    st.cat = i;
                }
            }
        });
        ui.add_space(12.0);
    }
    if st.section == 3 {
        body_panel(st, ui, ctx);
        ui.add_space(16.0);
        ui.label(medium("Body parts and heads", 12.0).color(p.dim));
        ui.add_space(6.0);
    }
    let worn: Vec<u64> = st.avatar.data.as_ref().map(|a| a.wearing.iter().map(|w| w.id).collect()).unwrap_or_default();
    let busy = st.busy();
    if st.section == 0 {
        st.outfits.ensure(ctx, avatar::outfits);
        match (&st.outfits.data, &st.outfits.error) {
            (Some(list), _) if list.is_empty() => {
                ui.label(RichText::new("No saved outfits.").size(13.0).color(p.mute));
            }
            (Some(list), _) => {
                let list = list.clone();
                let tiles: Vec<(String, Option<String>, bool)> = list.iter().map(|o| (o.name.clone(), o.thumbnail.clone(), false)).collect();
                if let Some(i) = grid(ui, &tiles, busy) {
                    let id = list[i].id;
                    st.big_change(ctx, avatar::wear_outfit(id));
                }
            }
            (_, Some(e)) => widgets::notice(ui, e.clone(), true),
            _ => widgets::loading(ui),
        }
        return;
    }
    let cat = cats.get(st.cat.min(cats.len().saturating_sub(1))).copied().unwrap_or("Hats").to_string();
    if st.items_key != cat {
        st.items_key = cat.clone();
        st.items.clear();
    }
    let c2 = cat.clone();
    st.items.ensure(ctx, || avatar::inventory(c2, None));
    match (&st.items.data, &st.items.error) {
        (Some((list, _)), _) if list.is_empty() => {
            ui.label(RichText::new("Nothing in this category.").size(13.0).color(p.mute));
        }
        (Some((list, next)), _) => {
            let (list, next) = (list.clone(), next.clone());
            let tiles: Vec<(String, Option<String>, bool)> = list.iter().map(|i| (i.name.clone(), i.thumbnail.clone(), worn.contains(&i.id))).collect();
            if let Some(i) = grid(ui, &tiles, busy) {
                let item = list[i].clone();
                if let Some(a) = &st.avatar.data {
                    let mut wearing = a.wearing.clone();
                    if worn.contains(&item.id) {
                        wearing.retain(|w| w.id != item.id);
                        if st.adjusting == Some(item.id) {
                            st.adjusting = None;
                        }
                    } else {
                        wearing.push(item);
                    }
                    st.wear(ctx, wearing);
                }
            }
            if let Some(cursor) = next {
                ui.add_space(12.0);
                let label = if st.more.is_some() { "Loading…" } else { "Load more" };
                if btn_ex(ui, Variant::Secondary, None, label, st.more.is_none()).clicked() {
                    st.more = Some(Task::spawn(ctx, avatar::inventory(cat, Some(cursor))));
                }
            }
        }
        (_, Some(e)) => widgets::notice(ui, e.clone(), true),
        _ => widgets::loading(ui),
    }
}

/// Square item tiles (110px+), a check on worn ones. Returns the clicked index.
fn grid(ui: &mut Ui, tiles: &[(String, Option<String>, bool)], busy: bool) -> Option<usize> {
    let p = widgets::pal(ui);
    let w = ui.available_width();
    let gap = 12.0;
    let cols = ((w + gap) / (110.0 + gap)).floor().max(2.0) as usize;
    let tw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
    let mut out = None;
    for (ri, row) in tiles.chunks(cols).enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (ci, (name, thumb, on)) in row.iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(tw, tw + 26.0), if busy { Sense::hover() } else { Sense::click() });
                let img = Rect::from_min_size(r.min, Vec2::splat(tw));
                ui.painter().rect_filled(r, 12, p.panel);
                ui.painter().rect_filled(img, egui::CornerRadius { nw: 12, ne: 12, sw: 0, se: 0 }, p.raise);
                if let Some(u) = thumb {
                    egui::Image::new(u.clone()).corner_radius(egui::CornerRadius { nw: 12, ne: 12, sw: 0, se: 0 }).paint_at(ui, img);
                }
                let stroke = if *on { p.fg } else if resp.hovered() { p.line_strong } else { p.line };
                ui.painter().rect_stroke(r, 12, Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
                let clip = crate::widgets::trunc(ui.painter(), Rect::from_min_max(egui::pos2(r.left() + 8.0, img.bottom()), egui::pos2(r.right() - 8.0, r.bottom())));
                clip.text(egui::pos2(r.left() + 8.0, img.bottom() + 13.0), egui::Align2::LEFT_CENTER, name, widgets::font(11.0), p.dim);
                if *on {
                    let c = egui::pos2(r.right() - 16.0, r.top() + 16.0);
                    ui.painter().circle_filled(c, 10.0, p.fg);
                    ui.painter().text(c, egui::Align2::CENTER_CENTER, ic::CHECK, widgets::font_icon(12.0), p.ink);
                }
                if resp.on_hover_text(name).clicked() {
                    out = Some(ri * cols + ci);
                }
            }
        });
        ui.add_space(gap - ui.spacing().item_spacing.y);
    }
    out
}

fn body_panel(st: &mut State, ui: &mut Ui, ctx: &egui::Context) {
    let p = widgets::pal(ui);
    let (Some(a), Some(rules)) = (st.avatar.data.clone(), st.rules.data.clone()) else {
        widgets::loading(ui);
        return;
    };
    let busy = st.busy();
    let w = ui.available_width();
    let two = w >= 520.0;
    let cw = if two { (w - 16.0) / 2.0 } else { w };
    let skin = a.colors.get("torsoColor3").cloned().unwrap_or_default();
    let mut set_skin: Option<String> = None;
    let skin_card = |ui: &mut Ui, st: &mut State, set_skin: &mut Option<String>| {
        card(ui, |ui| {
            ui.set_width(cw - 26.0);
            ui.label(medium("Skin tone", 13.0));
            ui.add_space(8.0);
            let tones: Vec<String> = if rules.skin_tones.is_empty() { DEFAULT_TONES.iter().map(|s| s.to_string()).collect() } else { rules.skin_tones.clone() };
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                for c in tones {
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(32.0), if busy { Sense::hover() } else { Sense::click() });
                    let on = skin.eq_ignore_ascii_case(&c);
                    let rad = if resp.hovered() { 17.0 } else { 16.0 };
                    ui.painter().circle(r.center(), rad, crate::theme::hex(&c), Stroke::new(1.0, p.line_strong));
                    if on {
                        ui.painter().circle_stroke(r.center(), 19.0, Stroke::new(2.0, p.fg));
                    }
                    if resp.on_hover_text(format!("#{c}")).clicked() {
                        *set_skin = Some(c);
                    }
                }
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Custom").size(12.0).color(p.dim));
                let cur = st.custom_skin.clone().unwrap_or_else(|| skin.clone());
                let c = crate::theme::hex(&cur);
                let mut rgb = [c.r(), c.g(), c.b()];
                let r = ui.add_enabled(!busy, egui::Button::new("").min_size(Vec2::new(36.0, 26.0)).fill(c));
                // A colour button that applies when the picker closes.
                let popup_id = ui.scope_id().with("skin-picker");
                if r.clicked() {
                    egui::Popup::toggle_id(ui.ctx(), popup_id);
                }
                egui::Popup::from_response(&r).id(popup_id).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                    if egui::color_picker::color_edit_button_srgb(ui, &mut rgb).changed() {
                        st.custom_skin = Some(format!("{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]));
                    }
                    ui.add_space(6.0);
                    if btn(ui, Variant::Primary, None, "Use this colour").clicked() {
                        *set_skin = st.custom_skin.clone();
                        egui::Popup::close_id(ui.ctx(), popup_id);
                    }
                });
            });
        });
    };
    let scales_card = |ui: &mut Ui, st: &mut State| {
        card(ui, |ui| {
            ui.set_width(cw - 26.0);
            ui.horizontal(|ui| {
                ui.label(medium("Proportions", 13.0));
                if !a.r15 {
                    ui.label(RichText::new("R15 only").size(11.0).color(p.mute));
                }
            });
            ui.add_space(8.0);
            let sc = st.scales.get_or_insert_with(|| a.scales.clone());
            ui.add_enabled_ui(a.r15, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                let pct = |v: f64| format!("{}%", (v * 100.0).round());
                let rows: [(&str, &str); 5] = [("height", "Height"), ("width", "Width"), ("head", "Head"), ("proportion", "Proportions"), ("bodyType", "Body type")];
                for (key, label) in rows {
                    let rg = rules.scales.get(key).copied().unwrap_or(avatar::Range { min: 0.0, max: 1.0, step: 0.01 });
                    let v = match key {
                        "height" => &mut sc.height,
                        "width" => &mut sc.width,
                        "head" => &mut sc.head,
                        "proportion" => &mut sc.proportion,
                        _ => &mut sc.body_type,
                    };
                    slider(ui, label, v, rg.min, rg.max, if rg.step > 0.0 { rg.step } else { 0.01 }, pct);
                }
            });
            ui.add_space(10.0);
            let changed = st.scales.as_ref() != Some(&a.scales);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if btn_ex(ui, Variant::Secondary, None, "Undo", changed).clicked() {
                    st.scales = Some(a.scales.clone());
                }
                if btn_ex(ui, Variant::Primary, None, "Apply", changed && !busy).clicked() {
                    if let Some(s) = st.scales.clone() {
                        st.big_change(ctx, avatar::set_scales(s));
                    }
                }
            });
        });
    };
    if two {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            ui.vertical(|ui| skin_card(ui, st, &mut set_skin));
            ui.vertical(|ui| scales_card(ui, st));
        });
    } else {
        skin_card(ui, st, &mut set_skin);
        ui.add_space(12.0);
        scales_card(ui, st);
    }
    if let Some(c) = set_skin {
        st.custom_skin = None;
        st.big_change(ctx, avatar::set_skin(c));
    }
}
