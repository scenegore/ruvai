//! Screenshots, like Kuro's: grouped by day, filtered by game, with a viewer.

use crate::app::App;
use crate::icon_codes as ic;
use crate::rt::Remote;
use crate::widgets::{self, Variant, btn};
use chrono::{Local, TimeZone};
use egui::{Color32, RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::screenshots::{self, Shot};

#[derive(Default)]
pub struct State {
    shots: Remote<Vec<Shot>>,
    game: String,
    open: Option<Shot>,
    copied: Option<(std::path::PathBuf, f64)>,
    msg: Option<String>,
}

fn day_label(t: i64) -> String {
    let d = crate::pages::stats::day_start(t);
    let today = crate::pages::stats::day_start(ruvai_core::accounts::now_ms());
    if d == today {
        "Today".into()
    } else if d == crate::pages::stats::day_start(today - 1) {
        "Yesterday".into()
    } else {
        Local.timestamp_millis_opt(t).single().map(|x| x.format("%b %-d, %Y").to_string()).unwrap_or_default()
    }
}

fn uri(s: &Shot) -> String {
    format!("file://{}", s.path.display())
}

fn copy(ctx: &egui::Context, s: &Shot) -> bool {
    match image::open(&s.path) {
        Ok(img) => {
            let rgba = img.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            ctx.copy_image(egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()));
            true
        }
        Err(_) => false,
    }
}

pub fn show(_app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    st.shots.poll();
    st.shots.ensure(&ctx, || async { Ok(screenshots::list()) });
    if st.game.is_empty() {
        st.game = "all".into();
    }
    widgets::page_header(ui, "Screenshots", Some("From your Roblox screenshots folder, matched to the game you were playing."), |ui| {
        if btn(ui, Variant::Secondary, Some(ic::FOLDER_OPEN), "Open folder").clicked() {
            let d = screenshots::main_dir();
            let _ = std::fs::create_dir_all(&d);
            let _ = open::that(d);
        }
    });
    if let Some(m) = &st.msg {
        widgets::notice(ui, m.clone(), true);
        ui.add_space(8.0);
    }
    let Some(shots) = st.shots.data.clone() else {
        ui.add(egui::Spinner::new().size(14.0).color(p.mute));
        return;
    };
    let mut games: Vec<String> = vec![];
    for g in shots.iter().filter_map(|s| s.game.clone()) {
        if !games.contains(&g) {
            games.push(g);
        }
    }
    if !games.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            let mut all = vec!["all".to_string()];
            all.extend(games.iter().cloned());
            all.push("other".into());
            for g in all {
                let label = match g.as_str() {
                    "all" => "All",
                    "other" => "Unknown game",
                    x => x,
                };
                if widgets::pill(ui, label, None, st.game == g).clicked() {
                    st.game = g.clone();
                }
            }
        });
        ui.add_space(12.0);
    }
    let shown: Vec<&Shot> = shots
        .iter()
        .filter(|s| match st.game.as_str() {
            "all" => true,
            "other" => s.game.is_none(),
            g => s.game.as_deref() == Some(g),
        })
        .collect();
    if shown.is_empty() {
        ui.label(RichText::new("No screenshots yet. Press Print Screen in game (or use Roblox's capture button) and they'll show here.").size(13.0).color(p.mute));
        return;
    }
    let mut groups: Vec<(String, Vec<&Shot>)> = vec![];
    for s in shown.into_iter().take(240) {
        let d = day_label(s.taken_at);
        if groups.last().is_none_or(|g| g.0 != d) {
            groups.push((d, vec![]));
        }
        groups.last_mut().unwrap().1.push(s);
    }
    let now = ui.input(|i| i.time);
    let mut reload = false;
    for (day, items) in &groups {
        widgets::caps(ui, day);
        ui.add_space(4.0);
        let gap = 8.0;
        let w = ui.available_width();
        let cols = ((w + gap) / (180.0 + gap)).floor().max(1.0) as usize;
        let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
        for row in items.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for s in row {
                    let ih = cw * 9.0 / 16.0;
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(cw, ih + 24.0), Sense::click());
                    if !ui.is_rect_visible(r) {
                        continue;
                    }
                    let img = egui::Rect::from_min_size(r.min, Vec2::new(cw, ih));
                    ui.painter().rect_filled(r, 6, p.raise);
                    egui::Image::new(uri(s)).corner_radius(egui::CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 }).paint_at(ui, img);
                    ui.painter().rect_stroke(r, 6, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
                    let clip = crate::widgets::trunc(ui.painter(), egui::Rect::from_min_max(egui::pos2(r.left() + 8.0, img.bottom()), egui::pos2(r.right() - 48.0, r.bottom())));
                    clip.text(egui::pos2(r.left() + 8.0, img.bottom() + 12.0), egui::Align2::LEFT_CENTER, s.game.as_deref().unwrap_or("Unknown game"), widgets::font(10.0), p.mute);
                    let t = Local.timestamp_millis_opt(s.taken_at).single().map(|d| d.format("%H:%M").to_string()).unwrap_or_default();
                    ui.painter().text(egui::pos2(r.right() - 8.0, img.bottom() + 12.0), egui::Align2::RIGHT_CENTER, t, widgets::font(10.0), p.mute);
                    let mut action = None;
                    if ui.rect_contains_pointer(r) {
                        let copied = st.copied.as_ref().is_some_and(|(f, until)| *f == s.path && *until > now);
                        for (i, (icon, tip)) in [(if copied { ic::CHECK } else { ic::COPY }, "Copy image"), (ic::FOLDER_OPEN, "Show in folder"), (ic::TRASH2, "Move to trash")].iter().enumerate() {
                            let br = egui::Rect::from_min_size(egui::pos2(r.right() - 6.0 - (3 - i) as f32 * 28.0, r.top() + 6.0), Vec2::splat(24.0));
                            let b = ui.interact(br, egui::Id::unique((&s.path, i)), Sense::click());
                            ui.painter().rect_filled(br, 4, p.ink.gamma_multiply(0.8));
                            widgets::paint_icon(ui, br, icon, 12.0, p.fg);
                            if b.on_hover_text(*tip).clicked() {
                                action = Some(i);
                            }
                        }
                    }
                    match action {
                        Some(0) => {
                            if copy(&ctx, s) {
                                st.copied = Some((s.path.clone(), now + 1.5));
                            }
                        }
                        Some(1) => {
                            let _ = open::that(s.path.parent().unwrap_or(&s.path));
                        }
                        Some(_) => {
                            match screenshots::trash(&s.path) {
                                Ok(()) => reload = true,
                                Err(e) => st.msg = Some(format!("Couldn't remove it: {e}")),
                            }
                        }
                        None => {
                            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                st.open = Some((*s).clone());
                            }
                        }
                    }
                }
            });
            ui.add_space(gap - ui.spacing().item_spacing.y);
        }
        ui.add_space(16.0);
    }
    if reload {
        st.shots.clear();
    }
    // Viewer.
    if let Some(s) = st.open.clone() {
        let screen = ctx.content_rect();
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
        egui::Area::new(egui::Id::unique("shot-viewer")).order(egui::Order::Foreground).fixed_pos(screen.min).show(&ctx, |ui| {
            let bg = ui.allocate_rect(screen, Sense::click());
            ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(230));
            let max = Vec2::new(screen.width() - 48.0, screen.height() * 0.8);
            let img = egui::Image::new(uri(&s)).max_size(max).corner_radius(6);
            let size = img.load_and_calc_size(ui, max).unwrap_or(max * 0.5);
            let ir = egui::Rect::from_center_size(egui::pos2(screen.center().x, screen.center().y - 24.0), size);
            img.paint_at(ui, ir);
            let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(egui::Rect::from_center_size(egui::pos2(screen.center().x, ir.bottom() + 28.0), Vec2::new(screen.width(), 36.0))));
            bar.horizontal_centered(|ui| {
                let when = Local.timestamp_millis_opt(s.taken_at).single().map(|d| d.format("%x %X").to_string()).unwrap_or_default();
                let text = format!("{} · {when}", s.game.as_deref().unwrap_or("Unknown game"));
                let tw = ui.painter().layout_no_wrap(text.clone(), widgets::font(12.0), p.dim).size().x;
                ui.add_space((ui.available_width() - tw - 180.0) / 2.0);
                ui.label(RichText::new(text).size(12.0).color(p.dim));
                let copied = st.copied.as_ref().is_some_and(|(f, until)| *f == s.path && *until > now);
                if btn(ui, Variant::Secondary, Some(if copied { ic::CHECK } else { ic::COPY }), "Copy").clicked() && copy(&ctx, &s) {
                    st.copied = Some((s.path.clone(), now + 1.5));
                }
                if btn(ui, Variant::Ghost, Some(ic::X), "").on_hover_text("Close").clicked() {
                    close = true;
                }
            });
            if bg.clicked() && !ui.rect_contains_pointer(ir) {
                close = true;
            }
        });
        if close {
            st.open = None;
        }
    }
}
