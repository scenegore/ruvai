use crate::app::{App, Route};
use crate::rt::Remote;
use crate::widgets::{self, card, muted};
use egui::{RichText, Ui};
use ruvai_core::api::social::{self, PlayerResult};

#[derive(Default)]
pub struct State {
    query: String,
    results: Remote<Vec<PlayerResult>>,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    st.results.poll();
    widgets::heading(ui, "Players");
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut st.query).hint_text("Username or display name").desired_width(300.0));
        if (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Search").clicked() {
            let q = st.query.clone();
            st.results.load(&ctx, async move { social::search_players(&q).await });
        }
        if let Ok(id) = st.query.trim().parse::<u64>() {
            if ui.button(format!("Open user {id}")).clicked() {
                app.open(Route::Profile(id));
            }
        }
    });
    if st.results.loading() {
        widgets::loading(ui);
    }
    if let Some(e) = &st.results.error {
        muted(ui, e);
    }
    if let Some(list) = st.results.data.clone() {
        if list.is_empty() {
            widgets::empty(ui, "No players found.");
        }
        for p in list {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    widgets::avatar(ui, p.headshot.as_deref(), 40.0);
                    let name = format!("{}{}", p.display_name, if p.verified { " ✔" } else { "" });
                    if ui.link(RichText::new(name).strong()).clicked() {
                        app.open(Route::Profile(p.user_id));
                    }
                    muted(ui, format!("@{}", p.username));
                });
            });
        }
    }
}
