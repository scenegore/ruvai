//! Find players (Kuro's Players page): search by name, ID or profile link.

use crate::app::{App, Route};
use crate::icon_codes as ic;
use crate::rt::Remote;
use crate::widgets;
use egui::{RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::api::social::{self, PlayerResult};

#[derive(Default)]
pub struct State {
    query: String,
    searched: String,
    typed_at: f64,
    results: Remote<Vec<PlayerResult>>,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    st.results.poll();
    widgets::page_header(ui, "Players", Some("Look up anyone on Roblox by username, display name, ID or profile link."), |_| {});
    let before = st.query.clone();
    widgets::search_big(ui, &mut st.query, "Search players");
    let now = ui.input(|i| i.time);
    if st.query != before {
        st.typed_at = now;
    }
    ui.add_space(16.0);
    let q = st.query.trim().to_string();
    if q.len() >= 3 && q != st.searched {
        if now - st.typed_at > 0.45 {
            st.searched = q.clone();
            // A pasted profile link or numeric id opens that player straight away.
            let id = q.split("users/").nth(1).map(|x| x.chars().take_while(|c| c.is_ascii_digit()).collect::<String>()).filter(|x| !x.is_empty()).or_else(|| (q.len() >= 3 && q.chars().all(|c| c.is_ascii_digit())).then(|| q.clone()));
            if let Some(id) = id.and_then(|x| x.parse().ok()) {
                app.open(Route::Profile(id));
                return;
            }
            let q2 = q.clone();
            st.results.load(&ctx, async move { social::search_players(&q2).await });
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
    if q.len() < 3 {
        st.searched.clear();
        st.results.clear();
    }
    if let Some(e) = &st.results.error {
        widgets::notice(ui, e.clone(), true);
        ui.add_space(12.0);
    }
    if st.results.loading() {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(13.0).color(p.mute));
            ui.label(RichText::new("Searching…").size(12.0).color(p.mute));
        });
        return;
    }
    let Some(results) = st.results.data.clone() else {
        ui.label(RichText::new("Type at least 3 characters.").size(13.0).color(p.mute));
        return;
    };
    if results.is_empty() {
        ui.label(RichText::new("No players found.").size(13.0).color(p.mute));
        return;
    }
    let gap = 8.0;
    let w = ui.available_width();
    let cols = ((w + gap) / (220.0 + gap)).floor().max(1.0) as usize;
    let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
    let mut go = None;
    for row in results.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for u in row {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(cw, 60.0), Sense::click());
                let hov = resp.hovered();
                if hov {
                    ui.painter().rect_filled(r, 6, p.raise);
                }
                ui.painter().rect_stroke(r, 6, Stroke::new(1.0, if hov { p.line_strong } else { p.line }), egui::StrokeKind::Inside);
                let ar = egui::Rect::from_min_size(r.min + Vec2::new(12.0, 10.0), Vec2::splat(40.0));
                ui.painter().circle_filled(ar.center(), 20.0, p.raise);
                if let Some(h) = &u.headshot {
                    egui::Image::new(h.clone()).corner_radius(20).paint_at(ui, ar);
                }
                let tx = ar.right() + 12.0;
                let clip = crate::widgets::trunc(ui.painter(), egui::Rect::from_min_max(egui::pos2(tx, r.top()), egui::pos2(r.right() - 8.0, r.bottom())));
                let nr = clip.text(egui::pos2(tx, r.center().y - 8.0), egui::Align2::LEFT_CENTER, &u.display_name, widgets::font_medium(13.0), p.fg);
                if u.verified {
                    clip.text(egui::pos2(nr.right() + 4.0, nr.center().y), egui::Align2::LEFT_CENTER, ic::BADGE_CHECK, widgets::font_icon(12.0), p.fg);
                }
                clip.text(egui::pos2(tx, r.center().y + 9.0), egui::Align2::LEFT_CENTER, format!("@{}", u.username), widgets::font(11.0), p.mute);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    go = Some(u.user_id);
                }
            }
        });
        ui.add_space(gap - ui.spacing().item_spacing.y);
    }
    if let Some(id) = go {
        app.open(Route::Profile(id));
    }
}
