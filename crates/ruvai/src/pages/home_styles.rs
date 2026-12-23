//! The bold home styles:
//! - Spotlight: the featured game's art fills the page, big PLAY, your
//!   avatar beside it, a shelf of games along the bottom; the rest of Home
//!   scrolls underneath.
//! - Deck: your games as a library grid, with a fixed deck at the bottom
//!   holding the selected game and PLAY.
//! - Split: your avatar on a stage with the featured game, and a side panel
//!   with Continue, friends in game, pinned and favourites.

use super::home::{State, below};
use crate::app::{App, Route};
use crate::art;
use crate::icon_codes as ic;
use crate::theme::Palette;
use crate::widgets::{self, font, font_icon, font_medium, font_semibold, pal};
use egui::{Align2, Color32, CornerRadius, Rect, Sense, Stroke, Ui, UiBuilder, Vec2};
use ruvai_core::api::games::GameCard;
use ruvai_core::api::social::{Friend, Presence};
use ruvai_core::settings::{self, STATE};

/// Rounded corners in the Zen layout (its page is a floating card).
fn corners(nw: bool, ne: bool, sw: bool, se: bool) -> CornerRadius {
    let r = if settings::settings().layout == "zen" { 12 } else { 0 };
    let f = |on: bool| if on { r } else { 0 };
    CornerRadius { nw: f(nw), ne: f(ne), sw: f(sw), se: f(se) }
}

pub(crate) enum Act {
    Select(u64),
    Play(GameCard),
    Servers(GameCard),
    Join(u64, Option<String>),
    Go(Route),
}

pub(crate) fn run(app: &mut App, st: &mut State, ui: &Ui, act: Option<Act>) {
    match act {
        Some(Act::Select(id)) => st.pick(ui, id),
        Some(Act::Play(g)) => app.play(g.place_id, None),
        Some(Act::Servers(g)) => app.drawer.open(g, true),
        Some(Act::Join(place, job)) => app.play(place, job),
        Some(Act::Go(r)) => app.open(r),
        None => {}
    }
}

fn child(ui: &mut Ui, rect: Rect, layout: egui::Layout) -> Ui {
    let mut c = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout));
    c.set_clip_rect(ui.clip_rect());
    c
}

/// 0→1 over 0.3 s after the featured game changes.
fn fade(ui: &Ui, st: &State) -> f32 {
    let t = ((ui.input(|i| i.time) - st.spot_at) / 0.3).clamp(0.0, 1.0) as f32;
    if t < 1.0 {
        ui.ctx().request_repaint();
    }
    t
}

/// The featured game's art, blurred, under gradients that keep text readable.
fn backdrop(ui: &Ui, p: &Palette, st: &State, g: Option<&GameCard>, rect: Rect, alpha: f32, radius: CornerRadius) {
    ui.painter().rect_filled(rect, radius, p.ink);
    let url = g.and_then(|g| st.banner(g.universe_id).or_else(|| g.icon.clone()));
    if let Some(t) = url.and_then(|u| art::blurred(ui.ctx(), &u)) {
        // Parallax: the art drifts a little against the pointer.
        let off = ui.ctx().pointer_hover_pos().filter(|pos| rect.contains(*pos)).map(|pos| (pos - rect.center()) / rect.size()).unwrap_or_default();
        let ox = ui.ctx().animate_value_with_time(ui.scope_id().with("par-x"), off.x, 0.6);
        let oy = ui.ctx().animate_value_with_time(ui.scope_id().with("par-y"), off.y, 0.6);
        let s = t.resolution_vec2();
        let uv = art::cover_uv(s.x / s.y.max(1.0), rect).shrink2(Vec2::new(0.06, 0.06)).translate(Vec2::new(-ox * 0.08, -oy * 0.08));
        egui::Image::new((t.id(), s)).uv(uv).corner_radius(radius).tint(Color32::WHITE.gamma_multiply(0.9 * alpha)).paint_at(ui, rect);
    }
    // Readability: dark from the left, and from the bottom.
    let h = art::ramp(ui.ctx(), p.ink, &[(0.0, 0.94), (0.55, 0.45), (1.0, 0.0)], false);
    art::paint_ramp(ui, &h, rect, radius);
    let v = art::ramp(ui.ctx(), p.ink, &[(0.0, 0.0), (0.55, 0.0), (1.0, 1.0)], true);
    art::paint_ramp(ui, &v, rect, radius);
}

/// The full-body avatar, gently floating over a glow. Click: avatar editor.
fn avatar(ui: &mut Ui, p: &Palette, st: &State, rect: Rect) -> Option<Act> {
    let feet = egui::pos2(rect.center().x, rect.bottom() - rect.height() * 0.06);
    art::glow(ui, feet, Vec2::new(rect.width() * 0.42, rect.height() * 0.07), p.hi);
    let r = rect;
    let resp = ui.interact(rect, ui.scope_id().with("avatar-stage"), Sense::click());
    match st.body_url() {
        Some(u) => {
            egui::Image::new(u).paint_at(ui, r);
        }
        None => {
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, ic::USER_CIRCLE2, font_icon(rect.width() * 0.3), p.mute.gamma_multiply(0.5));
        }
    }
    resp.on_hover_text("Edit your avatar").on_hover_cursor(egui::CursorIcon::PointingHand).clicked().then_some(Act::Go(Route::Avatar))
}

fn kicker(ui: &mut Ui, p: &Palette, text: &str) {
    ui.label(egui::RichText::new(text.to_uppercase()).font(font_semibold(11.0)).extra_letter_spacing(2.2).color(p.hi));
}

fn short(n: u64) -> String {
    widgets::num(n as i64)
}

/// "● 379K playing · 91% · Horror"
fn meta(ui: &mut Ui, p: &Palette, g: &GameCard, extra: Option<String>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        if let Some(n) = g.player_count {
            let (d, _) = ui.allocate_exact_size(Vec2::new(8.0, 14.0), Sense::hover());
            ui.painter().circle_filled(d.center(), 3.5, Color32::from_rgb(52, 210, 123));
            ui.painter().circle_filled(d.center(), 6.0, Color32::from_rgb(52, 210, 123).gamma_multiply(0.18));
            ui.add_space(-6.0);
            ui.label(egui::RichText::new(format!("{} playing", short(n))).font(font(13.0)).color(p.dim));
        }
        if let Some(r) = g.rating() {
            ui.label(egui::RichText::new(format!("{} {r}%", ic::THUMBS_UP)).font(font(13.0)).color(p.dim));
        }
        if let Some(e) = extra {
            ui.label(egui::RichText::new(e).font(font(13.0)).color(p.dim));
        }
    });
}

/// Big title, at most two lines.
fn title(ui: &mut Ui, p: &Palette, name: &str, size: f32, width: f32) {
    let mut size = size;
    let mut g = ui.painter().layout(name.to_string(), font_semibold(size), p.fg, width);
    while g.rows.len() > 2 && size > 18.0 {
        size -= 3.0;
        g = ui.painter().layout(name.to_string(), font_semibold(size), p.fg, width);
    }
    let (r, _) = ui.allocate_exact_size(Vec2::new(width, g.size().y), Sense::hover());
    ui.painter().galley(r.min, g, p.fg);
}

fn pin_toggle(ui: &mut Ui, p: &Palette, g: &GameCard, h: f32) {
    let pinned = settings::state().pinned.contains(&g.universe_id);
    let r = art::ghost_button(ui, p, Some(ic::PIN), "", h).on_hover_text(if pinned { "Unpin" } else { "Pin to Home" });
    if r.clicked() {
        let id = g.universe_id;
        STATE.update(|s| {
            if s.pinned.contains(&id) {
                s.pinned.retain(|x| *x != id);
            } else {
                s.pinned.insert(0, id);
            }
        });
    }
}

/// A game as 16:9 art with its name. On hover it grows (by `grow`, e.g.
/// 0.6 = 60% bigger) above its neighbours, staying inside `bounds`, and shows
/// its details. Click selects it; the ▶ (or double-click) plays.
fn art_card(ui: &mut Ui, p: &Palette, st: &State, g: &GameCard, size: Vec2, selected: bool, grow: f32, bounds: Rect) -> Option<Act> {
    let (slot, resp) = ui.allocate_exact_size(size, Sense::click());
    if !ui.is_rect_visible(slot) {
        return None;
    }
    let ctx = ui.ctx().clone();
    let key = resp.id;
    // Hover is worked out from the pointer, not from layers: a neighbour's
    // grown (or shrinking) card must never steal it. A card counts as hovered
    // over its own column, including the part that grows upwards.
    let gap = ui.spacing().item_spacing.x;
    let col = slot.x_range().expand(gap / 2.0);
    let last_big: Option<Rect> = ctx.data(|d| d.get_temp(key.with("big")));
    let menu_open = egui::Popup::is_any_open(&ctx);
    let my_menu = menu_open && ctx.data(|d| d.get_temp::<u64>(egui::Id::unique("card-menu"))) == Some(g.universe_id);
    let hovered = my_menu
        || !menu_open
        && ui.ui_contains_pointer()
        && ctx.pointer_hover_pos().is_some_and(|pos| col.contains(pos.x) && (slot.y_range().contains(pos.y) || last_big.is_some_and(|b| b.contains(pos))));
    // Hover intent: open only once the pointer settles (a fast sweep across
    // the row opens nothing). Moving from an open card to its neighbour
    // hands over at once, like a dock.
    let now = ctx.input(|i| i.time);
    let speed = ctx.input(|i| i.pointer.velocity().length());
    let handoff_id = egui::Id::unique("card-open-at");
    let open_id = key.with("open");
    let was_open = ctx.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    let since: f64 = if hovered { ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(key.with("since"), || now)) } else {
        ctx.data_mut(|d| d.remove::<f64>(key.with("since")));
        now
    };
    let recent_open = ctx.data(|d| d.get_temp::<f64>(handoff_id)).is_some_and(|t| now - t < 0.18);
    let open = hovered && (was_open || my_menu || ((now - since > 0.12 || recent_open) && speed < 900.0));
    if hovered && !open {
        ctx.request_repaint_after(std::time::Duration::from_millis(30));
    }
    if open && !was_open {
        crate::sound::play(crate::sound::Cue::Hover);
    }
    ctx.data_mut(|d| d.insert_temp(open_id, open));
    if open {
        ctx.data_mut(|d| d.insert_temp(handoff_id, now));
    }
    let hovered = open;
    let t = ctx.animate_bool_with_time(key.with("grow"), hovered, 0.38);
    // Ease out on the way up (quick start, soft landing), ease in-out back down.
    let e = if hovered { 1.0 - (1.0 - t).powi(4) } else { t * t * (3.0 - 2.0 * t) };
    if e <= 0.01 {
        ctx.data_mut(|d| d.remove::<Rect>(key.with("big")));
        return paint_card(ui, p, st, g, slot, selected, 0.0, Some(resp), true, true);
    }
    // Grown: anchored at the bottom centre, kept inside the bounds.
    let info = 34.0 * e;
    let bw = size.x * (1.0 + grow * e);
    let bh = size.y * (1.0 + grow * e) + info;
    let mut big = Rect::from_min_size(egui::pos2(slot.center().x - bw / 2.0, slot.bottom() - bh), Vec2::new(bw, bh));
    let dx = (bounds.left() - big.left()).max(0.0) + (bounds.right() - big.right()).min(0.0);
    let dy = (bounds.top() - big.top()).max(0.0) + (bounds.bottom() - big.bottom()).min(0.0);
    big = big.translate(Vec2::new(dx, dy));
    ctx.data_mut(|d| d.insert_temp(key.with("big"), big));
    // Above the page but under menus; the one being hovered sits on top of
    // any that are still shrinking.
    let layer = egui::LayerId::new(egui::Order::Middle, key.with("fg"));
    if hovered {
        ctx.move_to_top(layer);
    }
    let mut fg = ui.new_child(UiBuilder::new().layer_id(layer).max_rect(big));
    fg.set_clip_rect(bounds.expand(24.0));
    let _ = resp;
    paint_card(&mut fg, p, st, g, big, selected, e, None, hovered, true)
}

/// `name`: write the name over the art (the dock shows it above instead).
#[allow(clippy::too_many_arguments)]
fn paint_card(ui: &mut Ui, p: &Palette, st: &State, g: &GameCard, r: Rect, selected: bool, e: f32, slot: Option<egui::Response>, live: bool, name: bool) -> Option<Act> {
    let resp = match slot {
        Some(r) => r,
        // A shrinking card is only a picture: clicks go to what's under it.
        None => ui.interact(r, ui.scope_id().with(("card", g.universe_id)), if live { Sense::click() } else { Sense::hover() }),
    };
    let hov = resp.hovered() || e > 0.0;
    let info = 34.0 * e;
    let img = Rect::from_min_max(r.min, egui::pos2(r.right(), r.bottom() - info));
    let radius = 10.0 + 4.0 * e;
    let glow = if selected { p.hi.gamma_multiply(0.5) } else { Color32::from_black_alpha((90.0 + 120.0 * e) as u8) };
    if selected || e > 0.0 {
        ui.painter().add(egui::Shadow { offset: if selected { [0, 0] } else { [0, 10] }, blur: (22.0 + 20.0 * e) as u8, spread: if selected { 2 } else { 0 }, color: glow }.as_shape(r, radius as u8));
    }
    ui.painter().rect_filled(r, radius, if e > 0.0 { p.panel } else { p.raise });
    let top = CornerRadius { nw: radius as u8, ne: radius as u8, sw: if e > 0.0 { 0 } else { radius as u8 }, se: if e > 0.0 { 0 } else { radius as u8 } };
    match st.banner(g.universe_id) {
        Some(u) => egui::Image::new(u).uv(art::cover_uv(16.0 / 9.0, img).shrink(0.035 * e)).corner_radius(top).paint_at(ui, img),
        None => {
            if let Some(u) = &g.icon {
                egui::Image::new(u.clone()).uv(art::cover_uv(1.0, img)).corner_radius(top).paint_at(ui, img);
            }
        }
    }
    if e < 1.0 && name {
        // Name over the art (fades out as the card grows).
        // A texture, so it follows the card's rounded bottom corners.
        let shade = Rect::from_min_max(egui::pos2(img.left(), img.bottom() - img.height() * 0.55), img.max);
        let ramp = art::ramp(ui.ctx(), Color32::BLACK, &[(0.0, 0.0), (1.0, 0.84)], true);
        let rr = radius as u8;
        egui::Image::new((ramp.id(), ramp.resolution_vec2()))
            .corner_radius(CornerRadius { nw: 0, ne: 0, sw: rr, se: rr })
            .tint(Color32::WHITE.gamma_multiply(1.0 - e))
            .paint_at(ui, shade);
        let mut job = egui::text::LayoutJob::simple_singleline(g.name.clone(), font_semibold(11.5), Color32::WHITE.gamma_multiply(1.0 - e));
        job.wrap = egui::text::TextWrapping::truncate_at_width(img.width() - 16.0);
        let name = ui.painter().layout_job(job);
        ui.painter().galley(egui::pos2(img.left() + 8.0, img.bottom() - 8.0 - name.size().y), name, Color32::WHITE);
    }
    let mut act = None;
    if e > 0.0 {
        // Details strip: name, players, rating, and a PLAY pill.
        let strip = Rect::from_min_max(egui::pos2(r.left(), img.bottom()), r.max);
        let clip = crate::widgets::trunc(ui.painter(), strip);
        let mut job = egui::text::LayoutJob::simple_singleline(g.name.clone(), font_semibold(12.5), p.fg.gamma_multiply(e));
        job.wrap = egui::text::TextWrapping::truncate_at_width(strip.width() - 96.0);
        let name = clip.layout_job(job);
        clip.galley(egui::pos2(strip.left() + 10.0, strip.top() + 4.0), name, p.fg);
        let mut bits = vec![];
        if let Some(n) = g.player_count {
            bits.push(format!("{} playing", short(n)));
        }
        if let Some(rt) = g.rating() {
            bits.push(format!("{rt}% liked"));
        }
        clip.text(egui::pos2(strip.left() + 10.0, strip.top() + 22.0), Align2::LEFT_CENTER, bits.join(" · "), font(10.5), p.mute.gamma_multiply(e));
        let pr = Rect::from_center_size(egui::pos2(strip.right() - 40.0, strip.center().y), Vec2::new(64.0, 24.0));
        let pb = ui.interact(pr, resp.id.with("play-pill"), Sense::click());
        ui.painter().rect_filled(pr.expand(if pb.hovered() { 1.5 } else { 0.0 }), 8, p.hi.gamma_multiply(e));
        ui.painter().text(pr.center(), Align2::CENTER_CENTER, "PLAY", font_semibold(11.0), p.hi_fg.gamma_multiply(e));
        if pb.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            crate::motion::burst(ui.ctx(), pr, p.hi);
            crate::sound::play(crate::sound::Cue::Launch);
            act = Some(Act::Play(g.clone()));
        }
    }
    let stroke = if selected { Stroke::new(2.0, p.hi) } else if hov { Stroke::new(1.5, p.hi.gamma_multiply(0.8)) } else { Stroke::new(1.0, Color32::from_white_alpha(14)) };
    ui.painter().rect_stroke(r, radius, stroke, egui::StrokeKind::Inside);
    // Friends playing it: stacked heads, click to join the first.
    let here: Vec<&Friend> = st.friends.data.iter().flatten().filter(|f| f.info.presence == Presence::InGame && f.info.universe_id == Some(g.universe_id)).collect();
    if !here.is_empty() {
        let d = 22.0 + 4.0 * e;
        let shown = here.len().min(3);
        let extra = here.len() - shown;
        let w = d + (shown as f32 - 1.0) * d * 0.62 + if extra > 0 { 24.0 } else { 0.0 } + if e > 0.3 { 36.0 } else { 0.0 };
        let chip = Rect::from_min_size(img.min + Vec2::splat(7.0), Vec2::new(w + 8.0, d + 6.0));
        let cr = ui.interact(chip, resp.id.with("friends"), Sense::click());
        ui.painter().rect_filled(chip, (d + 6.0) / 2.0, Color32::from_black_alpha(if cr.hovered() { 220 } else { 170 }));
        for (k, f) in here.iter().take(shown).enumerate().rev() {
            let c = egui::pos2(chip.left() + 4.0 + d / 2.0 + k as f32 * d * 0.62, chip.center().y);
            ui.painter().circle_filled(c, d / 2.0 + 1.5, Color32::from_rgb(77, 163, 255));
            ui.painter().circle_filled(c, d / 2.0, p.raise);
            if let Some(h) = &f.headshot {
                egui::Image::new(h.clone()).corner_radius(d / 2.0).paint_at(ui, Rect::from_center_size(c, Vec2::splat(d)));
            }
        }
        let mut tx = chip.left() + 4.0 + d + (shown as f32 - 1.0) * d * 0.62 + 6.0;
        if extra > 0 {
            ui.painter().text(egui::pos2(tx, chip.center().y), Align2::LEFT_CENTER, format!("+{extra}"), font_semibold(10.5), Color32::WHITE);
            tx += 24.0;
        }
        if e > 0.3 {
            ui.painter().text(egui::pos2(tx, chip.center().y), Align2::LEFT_CENTER, "Join", font_semibold(11.0), Color32::from_rgb(120, 190, 255).gamma_multiply(e));
        }
        let names: Vec<&str> = here.iter().map(|f| f.display_name.as_str()).collect();
        if cr.on_hover_text(format!("{} playing · click to join {}", names.join(", "), here[0].display_name)).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            if let Some(place) = here[0].info.place_id {
                act = Some(Act::Join(place, here[0].info.game_id.clone()));
            }
        }
    }
    // Right-click menu (its card stays open while it is).
    if resp.secondary_clicked() {
        ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("card-menu"), g.universe_id));
    }
    resp.context_menu(|ui| {
        ui.set_min_width(170.0);
        if ui.button(format!("{}  Play", ic::PLAY)).clicked() {
            act = Some(Act::Play(g.clone()));
            ui.close();
        }
        for f in here.iter().take(3) {
            if let Some(place) = f.info.place_id {
                if ui.button(format!("{}  Join {}", ic::USERS, f.display_name)).clicked() {
                    act = Some(Act::Join(place, f.info.game_id.clone()));
                    ui.close();
                }
            }
        }
        if ui.button(format!("{}  Servers", ic::SERVER)).clicked() {
            act = Some(Act::Servers(g.clone()));
            ui.close();
        }
        ui.separator();
        let pinned = settings::state().pinned.contains(&g.universe_id);
        if ui.button(format!("{}  {}", ic::PIN, if pinned { "Unpin" } else { "Pin to Home" })).clicked() {
            let id = g.universe_id;
            STATE.update(|s| {
                if s.pinned.contains(&id) {
                    s.pinned.retain(|x| *x != id);
                } else {
                    s.pinned.insert(0, id);
                }
            });
            ui.close();
        }
        if ui.button(format!("{}  Open game page", ic::EXTERNAL_LINK)).clicked() {
            act = Some(Act::Go(Route::Game(g.universe_id)));
            ui.close();
        }
        if ui.button(format!("{}  Copy link", ic::LINK)).clicked() {
            ui.ctx().copy_text(format!("https://www.roblox.com/games/{}", g.place_id));
            ui.close();
        }
    });
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if act.is_none() {
        if resp.double_clicked() {
            act = Some(Act::Play(g.clone()));
        } else if resp.clicked() {
            act = Some(Act::Select(g.universe_id));
        }
    }
    act
}

fn loading_or_empty(ui: &mut Ui, p: &Palette, st: &State) -> bool {
    if st.rows.data.is_none() && st.rows.error.is_none() {
        // Shimmering placeholders shaped like what's coming.
        let w = ui.available_width().min(380.0);
        let (base, light) = (p.raise, p.fg.gamma_multiply(0.07));
        for (h, frac) in [(12.0, 0.3), (34.0, 0.85), (34.0, 0.6), (14.0, 0.45)] {
            let (r, _) = ui.allocate_exact_size(Vec2::new(w * frac, h), Sense::hover());
            crate::motion::shimmer(ui, r, 6.0, base, light);
        }
        let (r, _) = ui.allocate_exact_size(Vec2::new(150.0, 52.0), Sense::hover());
        crate::motion::shimmer(ui, r, 14.0, base, light);
        return true;
    }
    if let Some(e) = &st.rows.error {
        widgets::notice(ui, e.clone(), true);
        return true;
    }
    false
}

// ── Spotlight ───────────────────────────────────────────────────────────────

pub fn spotlight(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = pal(ui);
    let mut act = None;
    egui::ScrollArea::vertical().auto_shrink(false).id_salt("home-spotlight").show(ui, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        let w = ui.available_width();
        let view_h = ui.clip_rect().height().max(380.0);
        let (hero, _) = ui.allocate_exact_size(Vec2::new(w, view_h), Sense::hover());
        let featured = st.featured();
        // Carousel: when the featured game changes, the old one slides out
        // and the new one pushes in from the side it sits on in the shelf.
        let fid = featured.as_ref().map(|f| f.0.universe_id);
        let old = st.last_feat.as_ref().map(|f| f.0.universe_id);
        if fid != old {
            if old.is_some() && fid.is_some() {
                let lib = st.library();
                let at = |id: Option<u64>| lib.iter().position(|g| Some(g.universe_id) == id);
                st.slide_dir = if at(fid) >= at(old) { 1.0 } else { -1.0 };
                st.prev_feat = st.last_feat.take();
                st.spot_at = ui.input(|i| i.time);
            }
            st.last_feat = featured.clone();
        }
        let raw = ((ui.input(|i| i.time) - st.spot_at) / 0.5).clamp(0.0, 1.0) as f32;
        if raw < 1.0 {
            ui.ctx().request_repaint();
        } else {
            st.prev_feat = None;
        }
        let a = crate::motion::ease(raw);
        let dir = st.slide_dir;
        {
            let mut clip = ui.new_child(UiBuilder::new().max_rect(hero));
            clip.set_clip_rect(hero.intersect(ui.clip_rect()));
            let rad = corners(true, true, false, false);
            if let Some((g, _)) = &st.prev_feat {
                backdrop(&clip, &p, st, Some(g), hero.translate(Vec2::new(-dir * a * w, 0.0)), 1.0, rad);
                backdrop(&clip, &p, st, featured.as_ref().map(|f| &f.0), hero.translate(Vec2::new(dir * (1.0 - a) * w, 0.0)), 1.0, rad);
            } else {
                backdrop(&clip, &p, st, featured.as_ref().map(|f| &f.0), hero, 1.0, rad);
            }
        }

        // Page tabs (Home · Discover · …) over the art.
        let mut tabs = child(ui, Rect::from_min_size(hero.min + Vec2::new(24.0, 12.0), Vec2::new(w - 48.0, 34.0)), egui::Layout::left_to_right(egui::Align::Center));
        let nb = egui::Id::unique("tabs-no-baseline");
        ui.ctx().data_mut(|d| d.insert_temp(nb, true));
        app.hub_tabs(&mut tabs);
        ui.ctx().data_mut(|d| d.insert_temp(nb, false));

        let shelf_h = 28.0 + 168.0 * 9.0 / 16.0 + 22.0;
        let stage = Rect::from_min_max(hero.min + Vec2::new(0.0, 48.0), egui::pos2(hero.right(), hero.bottom() - shelf_h));
        let show_avatar = w >= 560.0;
        let av_size = (stage.height() * 0.98).min(w * 0.42).min(380.0);
        if show_avatar {
            let r = Rect::from_center_size(egui::pos2(hero.right() - av_size * 0.5 - (w * 0.04).max(16.0), stage.center().y + 4.0), Vec2::splat(av_size));
            if let Some(x) = avatar(ui, &p, st, r) {
                act = Some(x);
            }
        }
        // Title block.
        let text_w = if show_avatar { (w - av_size - 80.0).clamp(220.0, 380.0) } else { (w - 56.0).min(420.0) };
        let est = 11.0 + 10.0 + 76.0 + 10.0 + 18.0 + 18.0 + 52.0;
        let top = stage.top() + ((stage.height() - est) / 2.0).max(8.0);
        let enter = crate::motion::since_first_seen(ui.ctx(), ui.scope_id().with("spot-enter"), 0.05, 0.5);
        let sliding = st.prev_feat.is_some();
        // The outgoing title leaves the other way.
        if let Some((g, label)) = st.prev_feat.clone() {
            let mut o = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_size(egui::pos2(hero.left() + 28.0 - dir * a * w * 0.6, top), Vec2::new(text_w, est + 40.0))).layout(egui::Layout::top_down(egui::Align::Min)));
            o.set_clip_rect(hero.intersect(ui.clip_rect()));
            o.set_opacity(1.0 - a);
            o.spacing_mut().item_spacing.y = 10.0;
            kicker(&mut o, &p, label);
            title(&mut o, &p, &g.name, 34.0, text_w);
        }
        let slide = if sliding { dir * (1.0 - a) * w * 0.6 } else { 0.0 } - (1.0 - enter) * 28.0;
        let mut c = child(ui, Rect::from_min_size(egui::pos2(hero.left() + 28.0 + slide, top), Vec2::new(text_w, est + 40.0)), egui::Layout::top_down(egui::Align::Min));
        c.set_clip_rect(hero.intersect(ui.clip_rect()));
        c.set_opacity(if sliding { a } else { 1.0 } * enter);
        c.spacing_mut().item_spacing.y = 10.0;
        match &featured {
            Some((g, label)) => {
                kicker(&mut c, &p, label);
                title(&mut c, &p, &g.name, 34.0, text_w);
                meta(&mut c, &p, g, g.genre.clone().filter(|x| !x.is_empty() && x != "All"));
                c.add_space(8.0);
                c.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let n = app.selected_alts.len();
                    let label = if n > 1 { format!("PLAY ×{n}") } else { "PLAY".into() };
                    if art::play_button(ui, &p, &label, Vec2::new(if n > 1 { 172.0 } else { 150.0 }, 52.0), !app.launching()).clicked() {
                        act = Some(Act::Play(g.clone()));
                    }
                    if art::ghost_button(ui, &p, Some(ic::SERVER), "Servers", 52.0).clicked() {
                        act = Some(Act::Servers(g.clone()));
                    }
                    pin_toggle(ui, &p, g, 52.0);
                });
            }
            None => {
                if !loading_or_empty(&mut c, &p, st) {
                    kicker(&mut c, &p, "Welcome");
                    title(&mut c, &p, "Find something to play", 30.0, text_w);
                    if art::ghost_button(&mut c, &p, Some(ic::COMPASS), "Discover", 44.0).clicked() {
                        act = Some(Act::Go(Route::Discover));
                    }
                }
            }
        }

        // Shelf: as many cards as fit, with ‹ › to page through the rest.
        let lib = st.library();
        if !lib.is_empty() {
            let row = Rect::from_min_max(egui::pos2(hero.left() + 28.0, hero.bottom() - shelf_h + 4.0), egui::pos2(hero.right() - 24.0, hero.bottom()));
            let mut s = ui.new_child(UiBuilder::new().max_rect(row).layout(egui::Layout::top_down(egui::Align::Min)));
            let bounds = Rect::from_min_max(egui::pos2(hero.left() + 8.0, hero.top() + 56.0), egui::pos2(hero.right() - 8.0, hero.bottom() - 6.0));
            let cur = featured.as_ref().map(|f| f.0.universe_id);
            let (x, page) = game_shelf(&mut s, &p, st, "shelf", "Your games", "", &lib, st.shelf_page, bounds, cur);
            st.shelf_page = page;
            if x.is_some() {
                act = x;
            }
        }

        // The rest of Home underneath.
        ui.add_space(18.0);
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                ui.set_width(w - 48.0);
                below(app, st, ui);
            });
        });
        ui.add_space(24.0);
    });
    run(app, st, ui, act);
}

// ── Deck ────────────────────────────────────────────────────────────────────

pub fn deck(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = pal(ui);
    let full = ui.max_rect();
    let deck_h = 112.0;
    let top = Rect::from_min_max(full.min, egui::pos2(full.right(), full.bottom() - deck_h));
    let bar = Rect::from_min_max(egui::pos2(full.left(), full.bottom() - deck_h), full.max);
    let mut act = None;
    let lib = st.library();
    let featured = st.featured();
    let cur = featured.as_ref().map(|f| f.0.universe_id);

    let mut c = child(ui, top, egui::Layout::top_down(egui::Align::Min));
    egui::ScrollArea::vertical().auto_shrink(false).id_salt("home-deck").show(&mut c, |ui| {
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            ui.vertical(|ui| {
                let w = ui.available_width() - 20.0;
                ui.set_width(w);
                ui.spacing_mut().item_spacing.y = 10.0;
                app.hub_tabs(ui);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Your games").font(font_semibold(16.0)).color(p.fg));
                    ui.label(egui::RichText::new("Pinned · Recent · Favourites").font(font(11.0)).color(p.mute));
                });
                if loading_or_empty(ui, &p, st) {
                    return;
                }
                let cols = ((w + 10.0) / 170.0).floor().max(2.0) as usize;
                let cw = (w - 10.0 * (cols as f32 - 1.0)) / cols as f32;
                for row in lib.chunks(cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        for g in row {
                            let before = ui.cursor().min;
                            if let Some(x) = art_card(ui, &p, st, g, Vec2::new(cw, cw * 9.0 / 16.0), cur == Some(g.universe_id), 0.18, top) {
                                act = Some(x);
                            }
                            let i = lib.iter().position(|x| x.universe_id == g.universe_id).unwrap_or(0);
                            crate::motion::reveal(ui, ui.scope_id().with(("deck", g.universe_id)), i, Rect::from_min_size(before, Vec2::new(cw, cw * 9.0 / 16.0)), p.ink, 10.0);
                        }
                    });
                }
                ui.add_space(14.0);
                ui.separator();
                ui.add_space(6.0);
                below(app, st, ui);
            });
        });
        ui.add_space(16.0);
    });

    // The deck.
    let a = fade(ui, st);
    backdrop(ui, &p, st, featured.as_ref().map(|f| &f.0), bar, a, corners(false, false, true, true));
    ui.painter().hline(bar.x_range(), bar.top(), Stroke::new(1.0, p.line));
    if bar.width() >= 520.0 {
        let s = deck_h * 1.9;
        let r = Rect::from_min_size(egui::pos2(bar.right() - s * 0.85, bar.top() - 6.0), Vec2::splat(s));
        let mut av = child(ui, bar, egui::Layout::top_down(egui::Align::Min));
        av.set_clip_rect(bar);
        if let Some(x) = avatar(&mut av, &p, st, r) {
            act = Some(x);
        }
    }
    let mut d = child(ui, bar.shrink2(Vec2::new(20.0, 0.0)), egui::Layout::left_to_right(egui::Align::Center));
    d.spacing_mut().item_spacing.x = 18.0;
    if let Some((g, _)) = &featured {
        let n = app.selected_alts.len();
        let label = if n > 1 { format!("PLAY ×{n}") } else { "PLAY".into() };
        if art::play_button(&mut d, &p, &label, Vec2::new(if n > 1 { 182.0 } else { 160.0 }, 58.0), !app.launching()).clicked() {
            act = Some(Act::Play(g.clone()));
        }
        d.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.set_max_width((bar.width() - 440.0).max(160.0));
            kicker(ui, &p, "Selected");
            ui.add(egui::Label::new(egui::RichText::new(&g.name).font(font_semibold(19.0)).color(p.fg)).truncate());
            let who = match (app.active_account(), n) {
                (_, n) if n > 1 => Some(format!("on {n} accounts")),
                (Some(a), _) => Some(format!("as {}", a.label())),
                _ => None,
            };
            meta(ui, &p, g, who);
        });
        if art::ghost_button(&mut d, &p, Some(ic::SERVER), "", 40.0).on_hover_text("Pick a server").clicked() {
            act = Some(Act::Servers(g.clone()));
        }
    }
    run(app, st, ui, act);
}

// ── Split ───────────────────────────────────────────────────────────────────

pub fn split(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = pal(ui);
    let full = ui.max_rect();
    let side_w = if full.width() >= 700.0 { 270.0 } else { 240.0 };
    let stage = Rect::from_min_max(full.min, egui::pos2(full.right() - side_w, full.bottom()));
    let side = Rect::from_min_max(egui::pos2(stage.right(), full.top()), full.max);
    let mut act = None;
    let featured = st.featured();
    let a = fade(ui, st);
    backdrop(ui, &p, st, featured.as_ref().map(|f| &f.0), stage, a, corners(true, false, true, false));
    let mut tabs = child(ui, Rect::from_min_size(stage.min + Vec2::new(20.0, 12.0), Vec2::new(stage.width() - 40.0, 34.0)), egui::Layout::left_to_right(egui::Align::Center));
    app.hub_tabs(&mut tabs);

    // Avatar on its stage, title and PLAY under it.
    let text_h = 150.0;
    let av_s = (stage.height() - text_h - 56.0).min(stage.width() * 0.75).min(360.0).max(120.0);
    let av = Rect::from_center_size(egui::pos2(stage.center().x, stage.top() + 48.0 + av_s / 2.0), Vec2::splat(av_s));
    if let Some(x) = avatar(ui, &p, st, av) {
        act = Some(x);
    }
    let tb = Rect::from_min_max(egui::pos2(stage.left() + 24.0, stage.bottom() - text_h), egui::pos2(stage.right() - 24.0, stage.bottom() - 16.0));
    let mut c = child(ui, tb, egui::Layout::top_down(egui::Align::Min));
    c.set_opacity(0.35 + 0.65 * a);
    c.spacing_mut().item_spacing.y = 8.0;
    match &featured {
        Some((g, label)) => {
            kicker(&mut c, &p, label);
            title(&mut c, &p, &g.name, 28.0, tb.width());
            c.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let n = app.selected_alts.len();
                let label = if n > 1 { format!("PLAY ×{n}") } else { "PLAY".into() };
                if art::play_button(ui, &p, &label, Vec2::new(if n > 1 { 160.0 } else { 136.0 }, 48.0), !app.launching()).clicked() {
                    act = Some(Act::Play(g.clone()));
                }
                if art::ghost_button(ui, &p, Some(ic::SERVER), "", 48.0).on_hover_text("Pick a server").clicked() {
                    act = Some(Act::Servers(g.clone()));
                }
                meta(ui, &p, g, None);
            });
        }
        None => {
            loading_or_empty(&mut c, &p, st);
        }
    }

    // Side panel.
    ui.painter().rect_filled(side, corners(false, true, false, true), p.panel);
    ui.painter().vline(side.left(), side.y_range(), Stroke::new(1.0, p.line));
    let mut s = child(ui, side, egui::Layout::top_down(egui::Align::Min));
    egui::ScrollArea::vertical().auto_shrink(false).id_salt("home-split-side").show(&mut s, |ui| {
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.vertical(|ui| {
                ui.set_width(side.width() - 24.0);
                ui.spacing_mut().item_spacing.y = 4.0;
                let rows = st.rows.data.clone().unwrap_or_default();
                let cur = featured.as_ref().map(|f| f.0.universe_id);
                section(ui, &p, "Continue");
                for g in rows.recent.iter().take(5) {
                    if let Some(x) = game_row(ui, &p, g, cur == Some(g.universe_id)) {
                        act = Some(x);
                    }
                }
                // Friends in game.
                let playing: Vec<_> = st.friends.data.iter().flatten().filter(|f| f.info.presence == Presence::InGame).cloned().collect();
                if !playing.is_empty() {
                    ui.add_space(10.0);
                    section(ui, &p, &format!("Friends in game · {}", playing.len()));
                    for f in playing.iter().take(6) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let r = widgets::avatar(ui, f.headshot.as_deref(), 30.0);
                            ui.painter().circle_filled(r.rect.right_bottom() - Vec2::splat(3.0), 5.0, p.panel);
                            ui.painter().circle_filled(r.rect.right_bottom() - Vec2::splat(3.0), 3.5, Color32::from_rgb(77, 163, 255));
                            ui.vertical(|ui| {
                                ui.set_width(ui.available_width() - 52.0);
                                ui.spacing_mut().item_spacing.y = 0.0;
                                if ui.add(egui::Label::new(egui::RichText::new(&f.display_name).font(font_medium(12.0)).color(p.fg)).truncate().sense(Sense::click())).clicked() {
                                    act = Some(Act::Go(Route::Profile(f.user_id)));
                                }
                                let loc = if f.info.last_location.is_empty() { "In game".to_string() } else { f.info.last_location.clone() };
                                ui.add(egui::Label::new(egui::RichText::new(loc).size(10.5).color(p.mute)).truncate());
                            });
                            if let Some(place) = f.info.place_id {
                                if small_pill(ui, &p, "Join").clicked() {
                                    act = Some(Act::Join(place, f.info.game_id.clone()));
                                }
                            }
                        });
                    }
                }
                let lib = st.library();
                let more: Vec<_> = lib.iter().filter(|g| !rows.recent.iter().take(5).any(|r| r.universe_id == g.universe_id)).take(8).cloned().collect();
                if !more.is_empty() {
                    ui.add_space(10.0);
                    section(ui, &p, "Pinned & favourites");
                    for g in &more {
                        if let Some(x) = game_row(ui, &p, g, cur == Some(g.universe_id)) {
                            act = Some(x);
                        }
                    }
                }
            });
        });
        ui.add_space(14.0);
    });
    run(app, st, ui, act);
}

fn section(ui: &mut Ui, p: &Palette, t: &str) {
    ui.label(egui::RichText::new(t).font(font_semibold(12.5)).color(p.fg));
    ui.add_space(2.0);
}

fn small_pill(ui: &mut Ui, p: &Palette, label: &str) -> egui::Response {
    let g = ui.painter().layout_no_wrap(label.into(), font_semibold(11.0), p.hi_fg);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 18.0, 24.0), Sense::click());
    let hov = resp.hovered();
    ui.painter().rect_filled(r, 8, if hov { p.hi.gamma_multiply(0.85) } else { p.hi });
    ui.painter().galley(r.center() - g.size() / 2.0, g, p.hi_fg);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A compact game row: icon, name, players, ▶.
fn game_row(ui: &mut Ui, p: &Palette, g: &GameCard, selected: bool) -> Option<Act> {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 46.0), Sense::click());
    let hov = resp.hovered();
    if selected || hov {
        ui.painter().rect_filled(r, 10, if selected { p.hi.gamma_multiply(0.16) } else { p.raise });
    }
    let icon = Rect::from_min_size(r.min + Vec2::new(4.0, 4.0), Vec2::splat(38.0));
    ui.painter().rect_filled(icon, 9, p.raise);
    if let Some(u) = &g.icon {
        egui::Image::new(u.clone()).corner_radius(9).paint_at(ui, icon);
    }
    let tx = icon.right() + 10.0;
    let clip = crate::widgets::trunc(ui.painter(), Rect::from_min_max(egui::pos2(tx, r.top()), egui::pos2(r.right() - 36.0, r.bottom())));
    clip.text(egui::pos2(tx, r.center().y - 8.0), Align2::LEFT_CENTER, &g.name, font_medium(12.0), p.fg);
    let sub = g.player_count.map(|n| format!("{} playing", short(n))).unwrap_or_default();
    clip.text(egui::pos2(tx, r.center().y + 8.0), Align2::LEFT_CENTER, sub, font(10.5), p.mute);
    let pr = Rect::from_center_size(egui::pos2(r.right() - 18.0, r.center().y), Vec2::splat(26.0));
    let pb = ui.interact(pr, resp.id.with("play"), Sense::click());
    if hov || pb.hovered() || selected {
        ui.painter().circle_filled(pr.center(), 13.0, p.hi);
        let t = Rect::from_center_size(pr.center() + Vec2::new(1.0, 0.0), Vec2::splat(9.0));
        ui.painter().add(egui::Shape::convex_polygon(vec![t.left_top(), t.left_bottom(), egui::pos2(t.right(), t.center().y)], p.hi_fg, Stroke::NONE));
    }
    if pb.on_hover_text(format!("Play {}", g.name)).clicked() {
        return Some(Act::Play(g.clone()));
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.double_clicked() {
        Some(Act::Play(g.clone()))
    } else if resp.clicked() {
        Some(Act::Select(g.universe_id))
    } else {
        None
    }
}

/// A row of game cards (the Spotlight look): title, ‹ › paging, and cards
/// that grow on hover. Returns what was clicked and the (clamped) page.
pub(crate) fn game_shelf(ui: &mut Ui, p: &Palette, st: &State, id: &str, heading: &str, hint: &str, games: &[GameCard], page: usize, bounds: Rect, cur: Option<u64>) -> (Option<Act>, usize) {
    let mut act = None;
    let gap = 12.0;
    let cw = 168.0;
    let ch = cw * 9.0 / 16.0;
    let width = ui.available_width();
    let n = ((width + gap) / (cw + gap)).floor().max(1.0) as usize;
    let pages = games.len().div_ceil(n).max(1);
    let mut page = page.min(pages - 1);
    let (head, _) = ui.allocate_exact_size(Vec2::new(width, 24.0), Sense::hover());
    let hg = ui.painter().layout_no_wrap(heading.to_string(), font_semibold(14.0), p.fg);
    let hw = hg.size().x;
    ui.painter().galley(egui::pos2(head.left(), head.center().y - hg.size().y / 2.0), hg, p.fg);
    if !hint.is_empty() && width > 520.0 {
        ui.painter().text(egui::pos2(head.left() + hw + 10.0, head.center().y), Align2::LEFT_CENTER, hint, font(11.0), p.mute);
    }
    let arrow = |k: usize| Rect::from_center_size(egui::pos2(head.right() - 13.0 - k as f32 * 32.0, head.center().y), Vec2::splat(26.0));
    let arrows = (pages > 1).then(|| arrow(0).union(arrow(1)));
    ui.add_space(4.0);
    let shown: Vec<&GameCard> = games.iter().skip(page * n).take(n).collect();
    let (row, _) = ui.allocate_exact_size(Vec2::new(width, ch), Sense::hover());
    if let Some(x) = dock(ui, p, st, id, page, &shown, row, Vec2::new(cw, ch), gap, bounds, cur, arrows) {
        act = Some(x);
    }
    if pages > 1 {
        // After the cards and on their layer: magnified art grows up over the
        // heading and must not cover the arrows or take their clicks.
        let mut top = ui.new_child(UiBuilder::new().layer_id(dock_layer(ui, id)).max_rect(head));
        top.set_clip_rect(ui.clip_rect());
        for (k, (icon, dir)) in [(ic::CHEVRON_RIGHT, 1i32), (ic::CHEVRON_LEFT, -1)].into_iter().enumerate() {
            let br = arrow(k);
            let ok = if dir > 0 { page + 1 < pages } else { page > 0 };
            // A disabled arrow still takes the click, so it can't hit a card.
            let resp = top.interact(br, ui.scope_id().with((id, "page", k)), Sense::click());
            top.painter().circle_filled(br.center(), 13.0, if resp.hovered() && ok { p.hover } else { p.raise });
            widgets::paint_icon(&top, br, icon, 14.0, if ok { p.fg } else { p.mute.gamma_multiply(0.5) });
            if ok && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                page = (page as i32 + dir) as usize;
            }
        }
    }
    (act, page)
}

/// The layer a shelf's cards (and its arrows, over them) are painted on.
fn dock_layer(ui: &Ui, id: &str) -> egui::LayerId {
    egui::LayerId::new(egui::Order::Middle, ui.scope_id().with(("dock", id)).with("layer"))
}

/// macOS Dock-style magnification. Each card scales smoothly with its
/// distance from the pointer (no on/off threshold, so fast sweeps stay
/// smooth); the card under the pointer stays put while neighbours spread to
/// both sides. Cards grow upwards from the row's baseline, except while the
/// pointer is over `avoid` (the paging arrows).
#[allow(clippy::too_many_arguments)]
fn dock(ui: &mut Ui, p: &Palette, st: &State, id: &str, page: usize, games: &[&GameCard], row: Rect, size: Vec2, gap: f32, bounds: Rect, cur: Option<u64>, avoid: Option<Rect>) -> Option<Act> {
    const MAX: f32 = 1.55; // biggest scale, right under the pointer
    let ctx = ui.ctx().clone();
    let key = ui.scope_id().with(("dock", id));
    let step = size.x + gap;
    // The band the pointer can magnify from: the row plus the grown height.
    let band = Rect::from_min_max(egui::pos2(row.left() - gap, row.bottom() - size.y * MAX - 8.0), egui::pos2(row.right() + gap, row.bottom() + 4.0));
    let menu = egui::Popup::is_any_open(&ctx);
    let pointer = ctx.pointer_hover_pos().filter(|pos| band.contains(*pos) && !avoid.is_some_and(|a| a.contains(*pos)) && ui.ui_contains_pointer());
    // Keep the last position while a card's menu is open, so it doesn't collapse.
    let last: Option<f32> = ctx.data(|d| d.get_temp(key.with("x")));
    let target_x = if menu { last } else { pointer.map(|pos| pos.x) };
    if let Some(x) = target_x {
        ctx.data_mut(|d| d.insert_temp(key.with("x"), x));
    }
    // Ease the strength in and out, and glide the focus point.
    let strength = ctx.animate_bool_with_time(key.with("on"), target_x.is_some(), 0.28);
    let strength = strength * strength * (3.0 - 2.0 * strength);
    let fx = ctx.animate_value_with_time(key.with("fx"), target_x.or(last).unwrap_or(row.center().x), 0.09);
    // Scale per card from its resting centre's distance to the focus point.
    let reach = step * 1.6;
    let scales: Vec<f32> = (0..games.len())
        .map(|i| {
            let c = row.left() + i as f32 * step + size.x / 2.0;
            let d = ((c - fx) / reach).abs();
            let k = if d < 1.0 { (d * std::f32::consts::FRAC_PI_2).cos().powi(2) } else { 0.0 };
            1.0 + (MAX - 1.0) * k * strength
        })
        .collect();
    // Lay the scaled cards out, then shift so the point under the pointer
    // stays where it was (neighbours spread both ways).
    let mut xs = vec![];
    let mut x = row.left();
    for s in &scales {
        xs.push(x);
        x += size.x * s + gap;
    }
    let rest_i = ((fx - row.left()) / step).floor().clamp(0.0, games.len().saturating_sub(1) as f32) as usize;
    let frac = ((fx - row.left() - rest_i as f32 * step) / size.x).clamp(0.0, 1.0);
    let shift = if games.is_empty() { 0.0 } else { (fx - (xs[rest_i] + frac * size.x * scales[rest_i])) * strength };
    // Paint smallest first so the magnified ones sit on top.
    let mut order: Vec<usize> = (0..games.len()).collect();
    order.sort_by(|a, b| scales[*a].total_cmp(&scales[*b]));
    let mut fg = ui.new_child(UiBuilder::new().layer_id(dock_layer(ui, id)).max_rect(bounds));
    fg.set_clip_rect(bounds.expand(16.0));
    let mut act = None;
    let mut under = None;
    for i in order {
        let g = games[i];
        let s = scales[i];
        let r = Rect::from_min_size(egui::pos2(xs[i] + shift, row.bottom() - size.y * s), size * s);
        if pointer.is_some_and(|pos| r.contains(pos)) {
            under = Some(g.universe_id);
        }
        let lift = (s - 1.0) / (MAX - 1.0);
        if let Some(a) = paint_card(&mut fg, p, st, g, r, cur == Some(g.universe_id), 0.0, None, true, false) {
            act = Some(a);
        }
        // The magnified card's name floats above it, like Dock labels.
        if lift > 0.6 {
            let t = ((lift - 0.6) / 0.4).clamp(0.0, 1.0);
            let label = fg.painter().layout_no_wrap(g.name.clone(), font_semibold(11.5), Color32::WHITE);
            let lr = Rect::from_center_size(egui::pos2(r.center().x, r.top() - 16.0 - 4.0 * t), label.size() + Vec2::new(16.0, 8.0));
            fg.painter().rect_filled(lr, 8, Color32::from_black_alpha((200.0 * t) as u8));
            fg.painter().galley(lr.center() - label.size() / 2.0, label, Color32::WHITE.gamma_multiply(t));
        }
        crate::motion::reveal(&fg, fg.scope_id().with((id, page, g.universe_id)), i, r, p.ink, 10.0);
    }
    // One soft tick when a different card comes under the pointer (not
    // again while it stays there, nor for the gaps between cards).
    let last: Option<u64> = ctx.data(|d| d.get_temp::<u64>(key.with("under")));
    match under {
        Some(id) if last != Some(id) => {
            crate::sound::play(crate::sound::Cue::Hover);
            ctx.data_mut(|d| d.insert_temp(key.with("under"), id));
        }
        None if pointer.is_none() => ctx.data_mut(|d| d.remove::<u64>(key.with("under"))),
        _ => {}
    }
    if strength > 0.0 && strength < 1.0 {
        ctx.request_repaint();
    }
    act
}
