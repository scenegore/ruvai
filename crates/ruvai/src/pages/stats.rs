//! Playtime, like Kuro's: Overview (today / week / all time, last 14 days,
//! most played, by account) and History (every session, grouped by day).

use crate::app::App;
use crate::icon_codes as ic;
use crate::rt::Remote;
use crate::widgets::{self, Variant, btn, card, medium, semibold};
use chrono::{Datelike, Local, TimeZone};
use egui::{RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::playtime;

#[derive(Default)]
pub struct State {
    tab: usize,
    meta: Remote<()>,
    meta_for: usize,
}

/// Kuro's duration: 42m, 3h 5m, 120h.
pub fn duration(ms: i64) -> String {
    let m = (ms as f64 / 60_000.0).round() as i64;
    if m < 60 {
        return format!("{m}m");
    }
    let h = m / 60;
    if h < 100 { format!("{h}h {}m", m % 60) } else { format!("{h}h") }
}

pub fn day_start(ts: i64) -> i64 {
    Local
        .timestamp_millis_opt(ts)
        .single()
        .and_then(|d| d.date_naive().and_hms_opt(0, 0, 0))
        .and_then(|d| Local.from_local_datetime(&d).single())
        .map(|d| d.timestamp_millis())
        .unwrap_or(ts)
}

pub fn name_of(place: u64) -> String {
    playtime::game_meta(place).map(|m| m.name).unwrap_or_else(|| format!("Place {place}"))
}

pub fn icon_of(place: u64) -> Option<String> {
    playtime::game_meta(place).and_then(|m| m.icon)
}

/// Load names / icons for places we've played but haven't looked up.
pub fn ensure_meta(ctx: &egui::Context, r: &mut Remote<()>, seen: &mut usize) {
    r.poll();
    let s = playtime::sessions();
    if s.len() != *seen && !r.loading() {
        *seen = s.len();
        let mut ids: Vec<u64> = s.iter().map(|x| x.place_id).collect();
        ids.sort_unstable();
        ids.dedup();
        r.load(ctx, playtime::ensure_meta(ids));
    }
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    ensure_meta(ui.ctx(), &mut st.meta, &mut st.meta_for);
    widgets::page_header(ui, "Playtime", Some("Counted for every client Ruvai starts, from joining a game until you leave it."), |_| {});
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (i, l) in ["Overview", "History"].iter().enumerate() {
            if widgets::tab_button(ui, l, None, st.tab == i).clicked() {
                st.tab = i;
            }
        }
    });
    ui.add_space(12.0);
    if st.tab == 0 {
        overview(app, ui);
    } else {
        timeline(app, ui);
    }
}

fn overview(app: &mut App, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let now = ruvai_core::accounts::now_ms();
    let today = day_start(now);
    let sum = |from: i64| -> i64 { playtime::totals_between(from, now).iter().map(|t| t.ms).sum() };
    let tiles = [("TODAY", sum(today)), ("LAST 7 DAYS", sum(now - 7 * 86_400_000)), ("ALL TIME", sum(0))];
    let w = (ui.available_width() - 24.0) / 3.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        for (k, v) in tiles {
            ui.vertical(|ui| {
                ui.set_width(w);
                card(ui, |ui| {
                    widgets::caps(ui, k);
                    ui.label(semibold(duration(v), 24.0));
                });
            });
        }
    });
    ui.add_space(16.0);
    // Last 14 days.
    card(ui, |ui| {
        ui.label(semibold("Last 14 days", 13.0));
        ui.add_space(12.0);
        let days: Vec<(i64, i64)> = (0..14)
            .rev()
            .map(|i| {
                let start = day_start(now - i * 86_400_000);
                let end = start + 86_400_000;
                (start, playtime::totals_between(start, end.min(now)).iter().map(|t| t.ms).sum())
            })
            .collect();
        let max = days.iter().map(|d| d.1).max().unwrap_or(0).max(1) as f32;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 128.0), Sense::hover());
        let gap = 6.0;
        let bw = (rect.width() - gap * 13.0) / 14.0;
        for (i, (day, ms)) in days.iter().enumerate() {
            let x = rect.left() + i as f32 * (bw + gap);
            let col = egui::Rect::from_min_max(egui::pos2(x, rect.top()), egui::pos2(x + bw, rect.bottom() - 16.0));
            let frac = if *ms > 0 { (*ms as f32 / max).max(0.04) } else { 0.01 };
            let bar = egui::Rect::from_min_max(egui::pos2(col.left(), col.bottom() - col.height() * frac), col.right_bottom());
            let hov = ui.rect_contains_pointer(col);
            let c = if *ms == 0 { p.fg.gamma_multiply(0.15) } else if hov { p.fg } else { p.fg.gamma_multiply(0.85) };
            ui.painter().rect_filled(bar, egui::CornerRadius { nw: 2, ne: 2, sw: 0, se: 0 }, c);
            let d = Local.timestamp_millis_opt(*day).single();
            let letter = d.map(|d| d.format("%a").to_string().chars().next().unwrap_or(' ').to_string()).unwrap_or_default();
            ui.painter().text(egui::pos2(col.center().x, rect.bottom() - 6.0), egui::Align2::CENTER_CENTER, letter, widgets::font(9.0), p.mute);
            if hov {
                let label = d.map(|d| d.format("%Y-%m-%d").to_string()).unwrap_or_default();
                egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), egui::Id::unique(("day", i)), egui::PopupAnchor::Pointer).show(|ui| {
                    ui.label(format!("{label}: {}", duration(*ms)));
                });
            }
        }
    });
    ui.add_space(16.0);
    let all = playtime::totals_between(0, now);
    let wide = ui.available_width() > 700.0;
    let side = 280.0;
    let main_w = if wide { ui.available_width() - side - 16.0 } else { ui.available_width() };
    let mut play = None;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        ui.vertical(|ui| {
            ui.set_width(main_w);
            card(ui, |ui| {
                ui.label(semibold("Most played", 13.0));
                ui.add_space(6.0);
                if all.is_empty() {
                    ui.label(RichText::new("Play something through Ruvai and it'll show up here.").size(12.0).color(p.mute));
                }
                let max = all.first().map(|g| g.ms).unwrap_or(1).max(1) as f32;
                ui.spacing_mut().item_spacing.y = 10.0;
                for g in all.iter().take(15) {
                    let row = ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        let r = widgets::image(ui, icon_of(g.place_id).as_deref(), Vec2::splat(40.0), 6);
                        ui.painter().rect_stroke(r.rect, 6, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width() - 44.0);
                            ui.spacing_mut().item_spacing.y = 3.0;
                            ui.horizontal(|ui| {
                                ui.add(egui::Label::new(medium(name_of(g.place_id), 13.0)).truncate());
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.label(RichText::new(duration(g.ms)).size(12.0).color(p.dim));
                                });
                            });
                            let (b, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 4.0), Sense::hover());
                            ui.painter().rect_filled(b, 2, p.line);
                            ui.painter().rect_filled(egui::Rect::from_min_size(b.min, Vec2::new(b.width() * g.ms as f32 / max, 4.0)), 2, p.fg);
                            let last = Local.timestamp_millis_opt(g.last).single().map(|d| d.format("%-m/%-d/%Y").to_string()).unwrap_or_default();
                            ui.label(RichText::new(format!("{} sessions · last {last}", g.sessions)).size(10.0).color(p.mute));
                        });
                        ui.allocate_exact_size(Vec2::splat(32.0), Sense::hover()).0
                    });
                    let slot = row.inner;
                    if ui.rect_contains_pointer(row.response.rect) {
                        let r = ui.interact(slot, egui::Id::unique(("play", g.place_id)), Sense::click());
                        ui.painter().circle_filled(slot.center(), 16.0, if r.hovered() { p.fg.gamma_multiply(0.85) } else { p.fg });
                        let c = slot.center();
                        ui.painter().add(egui::Shape::convex_polygon(vec![egui::pos2(c.x - 4.0, c.y - 5.5), egui::pos2(c.x - 4.0, c.y + 5.5), egui::pos2(c.x + 5.5, c.y)], p.ink, Stroke::NONE));
                        if r.on_hover_text(format!("Play {}", name_of(g.place_id))).clicked() {
                            play = Some(g.place_id);
                        }
                    }
                }
            });
        });
        if wide {
            ui.vertical(|ui| {
                ui.set_width(side);
                by_account(app, ui);
            });
        }
    });
    if !wide {
        ui.add_space(12.0);
        by_account(app, ui);
    }
    if let Some(place) = play {
        app.play(place, None);
    }
}

fn by_account(app: &App, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let mut per: Vec<(u64, i64)> = vec![];
    for s in playtime::sessions() {
        match per.iter_mut().find(|x| x.0 == s.user_id) {
            Some(x) => x.1 += s.end - s.start,
            None => per.push((s.user_id, s.end - s.start)),
        }
    }
    per.sort_by_key(|x| std::cmp::Reverse(x.1));
    card(ui, |ui| {
        ui.label(semibold("By account", 13.0));
        ui.add_space(6.0);
        if per.is_empty() {
            ui.label(RichText::new("Nothing yet.").size(12.0).color(p.mute));
        }
        for (uid, ms) in per {
            ui.horizontal(|ui| {
                let name = app.accounts.iter().find(|a| a.user_id == uid).map(|a| format!("@{}", a.username)).unwrap_or_else(|| if uid == 0 { "Browser launches".into() } else { format!("User {uid}") });
                ui.label(RichText::new(name).size(13.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(duration(ms)).size(13.0).color(p.dim));
                });
            });
        }
    });
}

fn day_label(t: i64) -> String {
    let d = day_start(t);
    let today = day_start(ruvai_core::accounts::now_ms());
    if d == today {
        "Today".into()
    } else if d == day_start(today - 1) {
        "Yesterday".into()
    } else {
        Local.timestamp_millis_opt(t).single().map(|x| x.format("%A, %b %-d").to_string()).unwrap_or_default()
    }
}

fn timeline(app: &mut App, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let items = playtime::sessions();
    if items.is_empty() {
        ui.label(RichText::new("Sessions show up here once you play through Ruvai.").size(13.0).color(p.mute));
        return;
    }
    let mut groups: Vec<(String, Vec<playtime::Session>)> = vec![];
    for s in items.into_iter().take(500) {
        let day = day_label(s.start);
        if groups.last().is_none_or(|g| g.0 != day) {
            groups.push((day, vec![]));
        }
        groups.last_mut().unwrap().1.push(s);
    }
    let clock = |t: i64| Local.timestamp_millis_opt(t).single().map(|d| d.format("%H:%M").to_string()).unwrap_or_default();
    let mut rejoin = None;
    for (day, list) in &groups {
        widgets::caps(ui, day);
        ui.add_space(2.0);
        widgets::divided(ui, list, egui::Margin::symmetric(16, 10), |ui, _, s| {
            let hovered = ui.rect_contains_pointer(ui.max_rect().expand(10.0));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let t = RichText::new(format!("{}–{}", clock(s.start), clock(s.end))).monospace().size(11.0).color(p.mute);
                ui.add_sized([144.0, 20.0], egui::Label::new(t));
                let r = widgets::image(ui, icon_of(s.place_id).as_deref(), Vec2::splat(36.0), 6);
                ui.painter().rect_stroke(r.rect, 6, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 110.0);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(egui::Label::new(medium(name_of(s.place_id), 13.0)).truncate());
                    let who = app.accounts.iter().find(|a| a.user_id == s.user_id).map(|a| format!("@{}", a.username)).unwrap_or_default();
                    let mins = ((s.end - s.start) as f64 / 60_000.0).round().max(1.0) as i64;
                    let d = if mins < 60 { format!("{mins}m") } else { format!("{}h {}m", mins / 60, mins % 60) };
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.label(RichText::new(d).size(11.0).color(p.mute));
                        if !who.is_empty() {
                            ui.label(RichText::new(who).size(11.0).color(p.mute));
                        }
                    });
                });
                if let (Some(job), true) = (&s.job_id, s.user_id > 0) {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if hovered && btn(ui, Variant::Ghost, Some(ic::ROTATE_CW), "Rejoin").on_hover_text("Rejoin this server (if it's still running)").clicked() {
                            rejoin = Some((s.place_id, job.clone()));
                        }
                    });
                }
            });
        });
        ui.add_space(20.0);
    }
    if let Some((place, job)) = rejoin {
        app.play(place, Some(job));
    }
    let _ = Local::now().year();
}
