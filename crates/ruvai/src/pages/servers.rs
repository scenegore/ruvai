use crate::app::{App, Route};
use crate::rt::{Remote, Task};
use crate::widgets::{self, card, muted, small};
use egui::{RichText, Ui, Vec2};
use ruvai_core::api::games::{self, PrivateServer};
use ruvai_core::instances::LaunchRequest;

#[derive(Default)]
pub struct State {
    list: Remote<Vec<PrivateServer>>,
    joining: Option<(Vec<u64>, Task<(u64, Option<String>, Option<String>)>)>,
    filter: String,
    owned_only: bool,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    st.list.poll();
    if let Some((users, t)) = &mut st.joining {
        if let Some(r) = t.take() {
            let users = users.clone();
            st.joining = None;
            match r {
                Ok((place, link, access)) => {
                    for uid in users {
                        app.launch(LaunchRequest { user_id: uid, target: place.to_string(), link_code: link.clone(), access_code: access.clone(), ..Default::default() });
                    }
                }
                Err(e) => app.toast("error", "Couldn't join", e),
            }
        }
    }
    widgets::heading(ui, "Private servers");
    if !super::need_account(app, ui) {
        return;
    }
    st.list.ensure(&ctx, games::private_servers);
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut st.filter).hint_text("Filter").desired_width(200.0));
        ui.checkbox(&mut st.owned_only, "Only mine");
        if ui.button("⟳").clicked() {
            st.list.load(&ctx, games::private_servers());
        }
    });
    let Some(list) = st.list.data.clone() else {
        match &st.list.error {
            Some(e) => muted(ui, e),
            None => widgets::loading(ui),
        }
        return;
    };
    if list.is_empty() {
        widgets::empty(ui, "No private servers.");
    }
    let f = st.filter.to_lowercase();
    for s in list {
        if st.owned_only && !s.owned {
            continue;
        }
        if !f.is_empty() && !s.name.to_lowercase().contains(&f) && !s.game_name.to_lowercase().contains(&f) {
            continue;
        }
        card(ui, |ui| {
            ui.horizontal(|ui| {
                if widgets::image(ui, s.icon.as_deref(), Vec2::splat(48.0), 8).clicked() {
                    app.open(Route::Game(s.universe_id));
                }
                ui.vertical(|ui| {
                    ui.label(RichText::new(&s.name).strong());
                    let mut meta = vec![s.game_name.clone(), if s.owned { "yours".into() } else { format!("by {}", s.owner_name) }];
                    if !s.active {
                        meta.push("inactive".into());
                    }
                    if s.owned && !s.expires.is_empty() {
                        meta.push(format!("{} {}", if s.will_renew { "renews" } else { "expires" }, widgets::date(&s.expires)));
                    }
                    small(ui, meta.join(" · "));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let busy = st.joining.is_some();
                    if ui.add_enabled(!busy && s.active, egui::Button::new("Join")).clicked() {
                        if let Some(uid) = app.active_id() {
                            let (id, place) = (s.id, s.place_id);
                            st.joining = Some((vec![uid], Task::spawn(&ctx, async move { games::private_server_join(id, place).await })));
                        }
                    }
                    if ui.add_enabled(!busy && s.active && app.accounts.len() > 1, egui::Button::new("Join with all accounts")).clicked() {
                        let users: Vec<u64> = app.accounts.iter().map(|a| a.user_id).collect();
                        let (id, place) = (s.id, s.place_id);
                        st.joining = Some((users, Task::spawn(&ctx, async move { games::private_server_join(id, place).await })));
                    }
                });
            });
        });
    }
}
