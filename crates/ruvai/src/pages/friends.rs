use crate::app::{App, Route};
use crate::rt::{Remote, Task};
use crate::widgets::{self, card, muted, section, small};
use egui::{RichText, Ui};
use ruvai_core::api::social::{self, Friend, FriendAction, FriendRequest, Presence};
use ruvai_core::instances::LaunchRequest;
use ruvai_core::launch::Target;

#[derive(Default)]
pub struct State {
    friends: Remote<Vec<Friend>>,
    requests: Remote<Vec<FriendRequest>>,
    action: Option<Task<()>>,
    filter: String,
    only_online: bool,
    add_name: String,
    note_edit: Option<(u64, String)>,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    st.friends.poll();
    st.requests.poll();
    if let Some(t) = &mut st.action {
        if let Some(r) = t.take() {
            st.action = None;
            match r {
                Ok(()) => app.toast("success", "Done", ""),
                Err(e) => app.toast("error", "Friends", e),
            }
            st.requests.load(&ctx, social::friend_requests());
            st.friends.load(&ctx, social::friends());
        }
    }
    widgets::heading(ui, "Friends");
    if !super::need_account(app, ui) {
        return;
    }
    st.friends.ensure(&ctx, social::friends);
    st.requests.ensure(&ctx, social::friend_requests);
    if st.friends.stale(60) && !st.friends.loading() && st.friends.data.is_some() {
        st.friends.load(&ctx, social::friends());
    }

    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut st.filter).hint_text("Search friends").desired_width(200.0));
        ui.checkbox(&mut st.only_online, "Online only");
        ui.separator();
        ui.add(egui::TextEdit::singleline(&mut st.add_name).hint_text("Username to add").desired_width(160.0));
        if ui.add_enabled(!st.add_name.trim().is_empty() && st.action.is_none(), egui::Button::new("Send request")).clicked() {
            let name = st.add_name.trim().to_string();
            st.add_name.clear();
            st.action = Some(Task::spawn(&ctx, async move {
                let u = ruvai_core::api::lookup_user(&name).await?;
                social::friend_action(FriendAction::Request, u.user_id).await
            }));
        }
    });

    if let Some(reqs) = st.requests.data.clone().filter(|r| !r.is_empty()) {
        section(ui, &format!("Requests ({})", reqs.len()));
        for r in reqs {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    widgets::avatar(ui, r.headshot.as_deref(), 36.0);
                    if ui.link(RichText::new(&r.display_name).strong()).clicked() {
                        app.open(Route::Profile(r.user_id));
                    }
                    muted(ui, format!("@{} · {}", r.username, widgets::ago_iso(&r.sent_at)));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("Decline").clicked() {
                            st.action = Some(Task::spawn(&ctx, social::friend_action(FriendAction::Decline, r.user_id)));
                        }
                        if widgets::primary(ui, "Accept").clicked() {
                            st.action = Some(Task::spawn(&ctx, social::friend_action(FriendAction::Accept, r.user_id)));
                        }
                    });
                });
            });
        }
    }

    let Some(list) = st.friends.data.clone() else {
        if let Some(e) = st.friends.error.clone() {
            if widgets::error(ui, &e) {
                st.friends.load(&ctx, social::friends());
            }
        } else {
            widgets::loading(ui);
        }
        return;
    };
    let online = list.iter().filter(|f| f.info.presence != Presence::Offline).count();
    section(ui, &format!("{} friends · {online} online", list.len()));
    let filter = st.filter.to_lowercase();
    let notes = ruvai_core::settings::state().friend_notes;
    let watch = ruvai_core::settings::settings().watchlist;
    for f in list {
        if st.only_online && f.info.presence == Presence::Offline {
            continue;
        }
        if !filter.is_empty() && !f.display_name.to_lowercase().contains(&filter) && !f.username.to_lowercase().contains(&filter) {
            continue;
        }
        card(ui, |ui| {
            ui.horizontal(|ui| {
                widgets::avatar(ui, f.headshot.as_deref(), 40.0);
                widgets::dot(ui, widgets::presence_color(f.info.presence));
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        if ui.link(RichText::new(&f.display_name).strong()).clicked() {
                            app.open(Route::Profile(f.user_id));
                        }
                        muted(ui, format!("@{}", f.username));
                    });
                    let where_ = if f.info.presence == Presence::InGame && !f.info.last_location.is_empty() {
                        format!("Playing {}", f.info.last_location)
                    } else {
                        f.info.presence.label().to_string()
                    };
                    small(ui, where_);
                    if let Some(n) = notes.get(&f.user_id.to_string()) {
                        small(ui, format!("📝 {n}"));
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.menu_button("⋯", |ui| {
                        if ui.button("Note…").clicked() {
                            st.note_edit = Some((f.user_id, notes.get(&f.user_id.to_string()).cloned().unwrap_or_default()));
                            ui.close();
                        }
                        let watched = watch.iter().any(|w| w.user_id == f.user_id);
                        if ui.button(if watched { "Stop watching" } else { "Notify me when they join a game" }).clicked() {
                            ruvai_core::settings::SETTINGS.update(|s| {
                                if watched {
                                    s.watchlist.retain(|w| w.user_id != f.user_id);
                                } else {
                                    s.watchlist.push(ruvai_core::settings::WatchedPlayer { user_id: f.user_id, username: f.username.clone() });
                                }
                            });
                        }
                        if ui.button("Start a party").clicked() {
                            app.pages.party.start_with(f.user_id);
                            app.open(Route::Party);
                        }
                        if ui.button("Unfriend").clicked() {
                            st.action = Some(Task::spawn(&ctx, social::friend_action(FriendAction::Unfriend, f.user_id)));
                        }
                    });
                    if f.info.presence == Presence::InGame {
                        if let Some(place) = f.info.place_id {
                            if widgets::primary(ui, "Join").clicked() {
                                match (&f.info.game_id, app.active_id()) {
                                    (Some(job), Some(uid)) => app.launch(LaunchRequest {
                                        user_id: uid,
                                        target: place.to_string(),
                                        job_id: Some(job.clone()),
                                        ..Default::default()
                                    }),
                                    (None, Some(uid)) => {
                                        // Joins are hidden: follow them instead.
                                        let _ = Target::follow(f.user_id);
                                        app.launch(LaunchRequest { user_id: uid, follow_user_id: Some(f.user_id), ..Default::default() });
                                    }
                                    _ => {}
                                }
                            }
                        } else if let Some(uid) = app.active_id() {
                            if ui.button("Follow").on_hover_text("Join whatever they're playing").clicked() {
                                app.launch(LaunchRequest { user_id: uid, follow_user_id: Some(f.user_id), ..Default::default() });
                            }
                        }
                    }
                });
            });
            let mut close_note = false;
            if let Some((uid, text)) = &mut st.note_edit {
                if *uid == f.user_id {
                    ui.horizontal(|ui| {
                        ui.add(egui::TextEdit::singleline(text).hint_text("Private note").desired_width(300.0));
                        if ui.button("Save").clicked() {
                            let (k, v) = (uid.to_string(), text.trim().to_string());
                            ruvai_core::settings::STATE.update(|s| {
                                if v.is_empty() {
                                    s.friend_notes.remove(&k);
                                } else {
                                    s.friend_notes.insert(k, v);
                                }
                            });
                            close_note = true;
                        }
                    });
                }
            }
            if close_note {
                st.note_edit = None;
            }
        });
    }
}
