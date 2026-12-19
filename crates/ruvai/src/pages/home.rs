use crate::app::{App, Route};
use crate::rt::Remote;
use crate::widgets::{self, card, muted, section};
use egui::{RichText, Ui};
use ruvai_core::api::games::{self, GameCard, HomeRows};
use ruvai_core::instances::{self, LaunchRequest, Status};

#[derive(Default)]
pub struct State {
    rows: Remote<HomeRows>,
    pinned: Remote<Vec<GameCard>>,
    target: String,
    job: String,
    accounts: Vec<u64>,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    st.rows.poll();
    st.pinned.poll();
    widgets::heading(ui, "Home");

    // ── Quick join ──────────────────────────────────────────────────────
    card(ui, |ui| {
        ui.label(RichText::new("Join a game").strong());
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut st.target).hint_text("Place ID, game link, private server or share link").desired_width(380.0));
            ui.add(egui::TextEdit::singleline(&mut st.job).hint_text("Server (job) ID, optional").desired_width(220.0));
        });
        ui.horizontal_wrapped(|ui| {
            muted(ui, "Play as:");
            if st.accounts.is_empty() {
                st.accounts.extend(app.active_id());
            }
            for a in app.accounts.clone() {
                let mut on = st.accounts.contains(&a.user_id);
                if ui.checkbox(&mut on, a.label()).changed() {
                    if on {
                        st.accounts.push(a.user_id);
                        ruvai_core::warm::prime(a.user_id);
                    } else {
                        st.accounts.retain(|u| *u != a.user_id);
                    }
                }
            }
        });
        ui.horizontal(|ui| {
            let ready = !st.target.trim().is_empty() && !st.accounts.is_empty();
            if ui.add_enabled(ready, egui::Button::new(RichText::new("▶  Join").strong())).clicked() {
                for uid in st.accounts.clone() {
                    app.launch(LaunchRequest {
                        user_id: uid,
                        target: st.target.trim().to_string(),
                        job_id: Some(st.job.trim().to_string()).filter(|j| !j.is_empty()),
                        ..Default::default()
                    });
                }
            }
            if ui.add_enabled(!st.accounts.is_empty(), egui::Button::new("Open Roblox app")).on_hover_text("Start signed in, without joining a game").clicked() {
                for uid in st.accounts.clone() {
                    app.launch(LaunchRequest { user_id: uid, ..Default::default() });
                }
            }
        });
    });

    // ── Running clients ─────────────────────────────────────────────────
    if !app.instances.is_empty() {
        section(ui, "Running");
        for inst in app.instances.clone() {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    let (color, label) = match inst.status {
                        Status::InGame => (egui::Color32::from_rgb(80, 200, 120), "In game"),
                        Status::Menu => (egui::Color32::from_rgb(70, 160, 255), "In menus"),
                        Status::Starting => (egui::Color32::GRAY, "Starting"),
                    };
                    widgets::dot(ui, color);
                    ui.label(RichText::new(&inst.username).strong());
                    muted(ui, label);
                    if let Some(place) = inst.place_id {
                        let name = ruvai_core::playtime::game_meta(place).map(|m| m.name).unwrap_or_else(|| format!("Place {place}"));
                        if ui.link(name).clicked() {
                            if let Some(u) = ruvai_core::playtime::game_meta(place).and_then(|m| m.universe_id) {
                                app.open(Route::Game(u));
                            }
                        }
                    }
                    if let Some(loc) = &inst.location {
                        muted(ui, format!("📍 {loc}"));
                    }
                    if let Some(j) = inst.joined_at {
                        muted(ui, widgets::duration(ruvai_core::accounts::now_ms() - j));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Close").clicked() {
                            instances::kill(inst.pid);
                        }
                        if let (Some(place), true) = (inst.place_id, inst.user_id != 0) {
                            if ui.button("Server hop").on_hover_text("Rejoin the same game in a different server").clicked() {
                                crate::pages::tools::hop(app, inst.pid, inst.user_id, place, inst.job_id.clone());
                            }
                            if ui.button("Rejoin").clicked() {
                                instances::mark_hopping(inst.pid);
                                instances::kill(inst.pid);
                                app.launch(LaunchRequest { user_id: inst.user_id, target: place.to_string(), job_id: inst.job_id.clone(), ..Default::default() });
                            }
                        }
                        if let Some(j) = &inst.job_id {
                            if ui.button("Copy server link").clicked() {
                                ui.ctx().copy_text(format!("https://www.roblox.com/games/start?placeId={}&gameInstanceId={j}", inst.place_id.unwrap_or(0)));
                            }
                        }
                    });
                });
            });
        }
    }

    if !super::need_account(app, ui) {
        return;
    }
    let ctx = ui.ctx().clone();
    st.rows.ensure(&ctx, || games::home_games());
    let pins = ruvai_core::settings::state().pinned;
    if !pins.is_empty() {
        st.pinned.ensure(&ctx, || async move { games::game_cards(&pins).await });
    }
    let mut actions = vec![];
    if let Some(p) = &st.pinned.data {
        if !p.is_empty() {
            section(ui, "📌 Pinned");
            actions.push(widgets::game_row(ui, "pinned", p));
        }
    }
    if let Some(e) = &st.rows.error {
        if widgets::error(ui, e) {
            st.rows.load(&ctx, games::home_games());
        }
    } else if let Some(rows) = &st.rows.data {
        for (title, list) in [("Continue", &rows.recent), ("Favorites", &rows.favorites), ("Recommended for you", &rows.recommended)] {
            if !list.is_empty() {
                section(ui, title);
                actions.push(widgets::game_row(ui, title, list));
            }
        }
    } else {
        widgets::loading(ui);
    }
    for (open, play) in actions {
        if let Some(g) = open {
            app.open(Route::Game(g.universe_id));
        }
        if let Some(g) = play {
            app.play(g.place_id, None);
        }
    }
    if ui.button("⟳ Refresh").clicked() {
        st.rows.load(&ctx, games::home_games());
        st.pinned.clear();
    }
}
