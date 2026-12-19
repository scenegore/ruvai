use crate::app::{App, Route};
use crate::rt::Remote;
use crate::widgets::{self, card, muted, section, small};
use chrono::{Datelike, Local, TimeZone};
use egui::{RichText, Ui, Vec2};
use ruvai_core::api::{self, Thumb};
use ruvai_core::playtime::{self, GameTotal};
use std::collections::HashMap;

#[derive(Default)]
pub struct State {
    range: usize,
    year: Option<i32>,
    icons: Remote<HashMap<u64, String>>,
    icons_for: Vec<u64>,
}

const RANGES: [(&str, i64); 4] = [("Today", 1), ("7 days", 7), ("30 days", 30), ("All time", 0)];

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    st.icons.poll();
    widgets::heading(ui, "Playtime");
    ui.horizontal(|ui| {
        for (i, (l, _)) in RANGES.iter().enumerate() {
            if ui.selectable_label(st.range == i && st.year.is_none(), *l).clicked() {
                st.range = i;
                st.year = None;
            }
        }
        ui.separator();
        for y in playtime::years() {
            if ui.selectable_label(st.year == Some(y), format!("{y} recap")).clicked() {
                st.year = Some(y);
            }
        }
    });
    if let Some(y) = st.year {
        recap(app, st, ui, &ctx, y);
        return;
    }
    let now = chrono::Utc::now().timestamp_millis();
    let days = RANGES[st.range].1;
    let from = if days == 0 {
        0
    } else if days == 1 {
        Local::now().date_naive().and_hms_opt(0, 0, 0).and_then(|d| Local.from_local_datetime(&d).single()).map(|d| d.timestamp_millis()).unwrap_or(now - 86_400_000)
    } else {
        now - days * 86_400_000
    };
    let totals = playtime::totals_between(from, now);
    let total: i64 = totals.iter().map(|t| t.ms).sum();
    ui.horizontal(|ui| {
        widgets::stat(ui, "Played", widgets::duration(total / 1000));
        widgets::stat(ui, "Games", totals.len().to_string());
        widgets::stat(ui, "Sessions", totals.iter().map(|t| t.sessions).sum::<usize>().to_string());
    });
    games_list(app, st, ui, &ctx, &totals, total);
}

fn games_list(app: &mut App, st: &mut State, ui: &mut Ui, ctx: &egui::Context, totals: &[GameTotal], total: i64) {
    if totals.is_empty() {
        widgets::empty(ui, "Nothing played in this period yet. Playtime is recorded for games launched from Ruvai.");
        return;
    }
    let ids: Vec<u64> = totals.iter().take(40).map(|t| t.place_id).collect();
    if ids != st.icons_for {
        st.icons_for = ids.clone();
        st.icons.load(ctx, async move { Ok(api::thumbnails(Thumb::PlaceIcon, &ids, "150x150").await) });
    }
    let icons = st.icons.data.clone().unwrap_or_default();
    section(ui, "Games");
    for t in totals.iter().take(40) {
        let meta = playtime::game_meta(t.place_id);
        card(ui, |ui| {
            ui.horizontal(|ui| {
                widgets::image(ui, icons.get(&t.place_id).map(String::as_str), Vec2::splat(40.0), 8);
                ui.vertical(|ui| {
                    let name = meta.as_ref().map(|m| m.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("Place {}", t.place_id));
                    let r = ui.link(RichText::new(name).strong());
                    if r.clicked() {
                        if let Some(u) = meta.as_ref().and_then(|m| m.universe_id) {
                            app.open(Route::Game(u));
                        }
                    }
                    small(ui, format!("{} sessions · last {}", t.sessions, widgets::ago_ms(t.last)));
                    let frac = if total > 0 { t.ms as f32 / total as f32 } else { 0.0 };
                    ui.add(egui::ProgressBar::new(frac).desired_width(300.0).desired_height(6.0));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("▶").clicked() {
                        app.play(t.place_id, None);
                    }
                    ui.label(widgets::duration(t.ms / 1000));
                });
            });
        });
    }
}

fn recap(app: &mut App, st: &mut State, ui: &mut Ui, ctx: &egui::Context, year: i32) {
    let r = playtime::recap(year);
    ui.horizontal(|ui| {
        widgets::stat(ui, "Hours played", format!("{:.1}", r.total_ms as f64 / 3_600_000.0));
        widgets::stat(ui, "Sessions", r.sessions.to_string());
        widgets::stat(ui, "Days played", r.days_played.to_string());
        if let Some((uid, ms)) = r.top_account {
            let name = app.accounts.iter().find(|a| a.user_id == uid).map(|a| a.label().to_string()).unwrap_or_else(|| uid.to_string());
            widgets::stat(ui, "Top account", format!("{name} ({})", widgets::duration(ms / 1000)));
        }
    });
    if let Some(l) = &r.longest {
        let name = playtime::game_meta(l.place_id).map(|m| m.name).unwrap_or_else(|| format!("Place {}", l.place_id));
        muted(ui, format!("Longest session: {} in {name}", widgets::duration((l.end - l.start) / 1000)));
    }
    section(ui, "By month");
    bars(ui, &r.by_month, &["J", "F", "M", "A", "M", "J", "J", "A", "S", "O", "N", "D"]);
    section(ui, "By weekday");
    bars(ui, &r.by_weekday, &["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]);
    section(ui, "By hour");
    let hours: Vec<String> = (0..24).map(|h| if h % 3 == 0 { h.to_string() } else { String::new() }).collect();
    bars(ui, &r.by_hour, &hours.iter().map(String::as_str).collect::<Vec<_>>());
    let total = r.total_ms;
    games_list(app, st, ui, ctx, &r.top_games, total);
    let _ = Local::now().year();
}

fn bars(ui: &mut Ui, values: &[i64], labels: &[&str]) {
    let max = values.iter().copied().max().unwrap_or(0).max(1) as f32;
    let accent = widgets::pal(ui).accent;
    ui.horizontal(|ui| {
        for (i, v) in values.iter().enumerate() {
            ui.vertical(|ui| {
                let h = 80.0 * *v as f32 / max;
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(22.0, 80.0), egui::Sense::hover());
                let bar = egui::Rect::from_min_max(egui::pos2(rect.left() + 3.0, rect.bottom() - h), egui::pos2(rect.right() - 3.0, rect.bottom()));
                ui.painter().rect_filled(bar, 3.0, accent);
                resp.on_hover_text(widgets::duration(v / 1000));
                small(ui, labels.get(i).copied().unwrap_or(""));
            });
        }
    });
}
