//! Activity: what your friends started playing, from the once-a-minute
//! friend check (Kuro's Activity page).

use crate::app::{App, Route};
use crate::rt::Remote;
use crate::widgets::{self, medium};
use chrono::{Local, TimeZone};
use egui::{RichText, Sense, Ui, Vec2};
use ruvai_core::insights::{self, FeedEntry};

#[derive(Default)]
pub struct State {
    poll: Remote<()>,
}

fn day_label(t: i64) -> String {
    let d = crate::pages::stats::day_start(t);
    let today = crate::pages::stats::day_start(ruvai_core::accounts::now_ms());
    if d == today {
        "Today".into()
    } else if d == crate::pages::stats::day_start(today - 1) {
        "Yesterday".into()
    } else {
        Local.timestamp_millis_opt(t).single().map(|x| x.format("%A, %b %-d").to_string()).unwrap_or_default()
    }
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    st.poll.poll();
    // Refresh friends (which records the feed) once a minute while open.
    if app.active_id().is_some() && st.poll.stale(60) && !st.poll.loading() {
        st.poll.load(&ctx, async {
            let _ = ruvai_core::api::social::friends().await;
            Ok(())
        });
    }
    widgets::page_header(ui, "Activity", Some("What your friends played, while Ruvai was running."), |_| {});
    let items = insights::feed();
    if items.is_empty() {
        ui.label(RichText::new("Nothing yet — when a friend starts a game, it shows up here.").size(13.0).color(p.mute));
        return;
    }
    let mut groups: Vec<(String, Vec<FeedEntry>)> = vec![];
    for e in items {
        let d = day_label(e.at);
        if groups.last().is_none_or(|g| g.0 != d) {
            groups.push((d, vec![]));
        }
        groups.last_mut().unwrap().1.push(e);
    }
    let mut go = None;
    let mut play = None;
    for (day, list) in &groups {
        widgets::caps(ui, day);
        ui.add_space(2.0);
        widgets::divided(ui, list, egui::Margin::symmetric(12, 8), |ui, _, e| {
            let hovered = ui.rect_contains_pointer(ui.max_rect().expand(8.0));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let t = Local.timestamp_millis_opt(e.at).single().map(|d| d.format("%H:%M").to_string()).unwrap_or_default();
                ui.add_sized([48.0, 20.0], egui::Label::new(RichText::new(t).monospace().size(11.0).color(p.mute)));
                widgets::avatar(ui, e.headshot.as_deref(), 28.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.set_width(ui.available_width() - 40.0);
                    ui.label(medium(&e.display_name, 12.5));
                    ui.label(RichText::new("started").size(12.5).color(p.mute));
                    let g = ui.add(egui::Label::new(medium(&e.game, 12.5)).truncate().sense(Sense::click()));
                    if let Some(u) = e.universe_id {
                        if g.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            go = Some(Route::Game(u));
                        }
                    }
                });
                if let (Some(place), true) = (e.place_id, hovered) {
                    if widgets::play_button(ui, 28.0).on_hover_text(format!("Play {}", e.game)).clicked() {
                        play = Some(place);
                    }
                } else {
                    ui.allocate_exact_size(Vec2::splat(28.0), Sense::hover());
                }
            });
        });
        ui.add_space(20.0);
    }
    if let Some(r) = go {
        app.open(r);
    }
    if let Some(place) = play {
        app.play(place, None);
    }
}
