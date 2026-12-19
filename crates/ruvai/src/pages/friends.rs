//! Friends, like Kuro's: Friends / Requests tabs, add by username, filter by
//! name / note / tag, notes and tags, join, watch, unfriend.

use crate::app::{App, Route};
use crate::icon_codes as ic;
use crate::rt::{Remote, Task};
use crate::widgets::{self, Variant, btn, btn_ex, medium};
use egui::{RichText, Sense, Ui, Vec2};
use ruvai_core::api::social::{self, Friend, FriendAction, FriendRequest, Presence};
use ruvai_core::settings::STATE;

/// (user id, name, note, tags, tag being typed)
pub type NoteEdit = (u64, String, String, Vec<String>, String);

/// Every tag used on any friend, sorted.
pub fn all_tags() -> Vec<String> {
    let mut v: Vec<String> = STATE.get().friend_tags.values().flatten().cloned().collect();
    v.sort();
    v.dedup();
    v
}

pub fn note_of(id: u64) -> (String, Vec<String>) {
    let s = STATE.get();
    (s.friend_notes.get(&id.to_string()).cloned().unwrap_or_default(), s.friend_tags.get(&id.to_string()).cloned().unwrap_or_default())
}

#[derive(Default)]
pub struct State {
    tab: usize,
    friends: Remote<Vec<Friend>>,
    requests: Remote<Vec<FriendRequest>>,
    filter: String,
    add: String,
    tag: Option<String>,
    msg: Option<(bool, String)>,
    action: Option<Task<String>>,
    editing: Option<NoteEdit>,
}

fn label(p: Presence) -> &'static str {
    match p {
        Presence::InGame => "In game",
        Presence::InStudio => "In Studio",
        Presence::Online => "Online",
        _ => "Offline",
    }
}

fn days_ago(t: i64) -> String {
    match (ruvai_core::accounts::now_ms() - t) / 86_400_000 {
        ..=0 => "today".into(),
        1 => "yesterday".into(),
        d => format!("{d} days ago"),
    }
}

fn run(st: &mut State, ctx: &egui::Context, action: FriendAction, user: u64, done: String) {
    st.action = Some(Task::spawn(ctx, async move {
        social::friend_action(action, user).await?;
        Ok(done)
    }));
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    st.friends.poll();
    st.requests.poll();
    if let Some(t) = &mut st.action {
        if let Some(r) = t.take() {
            st.action = None;
            st.msg = Some(match r {
                Ok(m) => (false, m),
                Err(e) => (true, e),
            });
            st.friends.load(&ctx, social::friends());
            st.requests.load(&ctx, social::friend_requests());
        }
    }
    if app.active_id().is_some() {
        if st.friends.stale(60) && !st.friends.loading() && st.friends.error.is_none() {
            st.friends.load(&ctx, social::friends());
        }
        st.requests.ensure(&ctx, social::friend_requests);
    }
    let friends = st.friends.data.clone();
    let online = friends.iter().flatten().filter(|f| !matches!(f.info.presence, Presence::Offline)).count();
    let subtitle = friends.as_ref().map(|f| format!("{online} online · {} friends", f.len()));
    let mut refresh = false;
    widgets::page_header(ui, "Friends", subtitle.as_deref(), |ui| {
        refresh = btn(ui, Variant::Ghost, Some(ic::REFRESH_CW), "").on_hover_text("Refresh").clicked();
    });
    if !super::need_account(app, ui) {
        return;
    }
    if refresh {
        st.msg = None;
        st.friends.load(&ctx, social::friends());
        st.requests.load(&ctx, social::friend_requests());
    }
    ui.horizontal(|ui| {
        let reqs = st.requests.data.as_ref().map(|r| r.len()).unwrap_or(0);
        if widgets::tab_button(ui, "Friends", None, st.tab == 0).clicked() {
            st.tab = 0;
        }
        let rl = if reqs > 0 { format!("Requests · {reqs}") } else { "Requests".into() };
        if widgets::tab_button(ui, &rl, None, st.tab == 1).clicked() {
            st.tab = 1;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if btn_ex(ui, Variant::Secondary, Some(ic::USER_PLUS), "Add", !st.add.trim().is_empty() && st.action.is_none()).clicked() {
                let name = st.add.trim().to_string();
                st.add.clear();
                st.action = Some(Task::spawn(&ctx, async move {
                    let u = ruvai_core::api::lookup_user(&name).await?;
                    social::friend_action(FriendAction::Request, u.user_id).await?;
                    Ok(format!("Friend request sent to @{}.", u.username))
                }));
            }
            widgets::input(ui, &mut st.add, "Add by username", 192.0);
        });
    });
    ui.add_space(12.0);
    if let Some((err, m)) = &st.msg {
        widgets::notice(ui, m.clone(), *err);
        ui.add_space(12.0);
    } else if let Some(e) = &st.friends.error {
        widgets::notice(ui, e.clone(), true);
        ui.add_space(12.0);
    }

    let state = STATE.get();
    let note_of = |id: u64| state.friend_notes.get(&id.to_string()).cloned().unwrap_or_default();
    let tags_of = |id: u64| state.friend_tags.get(&id.to_string()).cloned().unwrap_or_default();
    let mut all_tags: Vec<String> = state.friend_tags.values().flatten().cloned().collect();
    all_tags.sort();
    all_tags.dedup();
    let mut go = None;
    let mut play = None;
    if st.tab == 0 {
        let Some(friends) = friends else {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(13.0).color(p.mute));
                ui.label(RichText::new("Loading friends…").size(12.0).color(p.mute));
            });
            return;
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            widgets::input(ui, &mut st.filter, "Filter by name, note or tag", 320.0);
            ui.add_space(4.0);
            for t in &all_tags {
                let on = st.tag.as_ref() == Some(t);
                if widgets::pill(ui, t, None, on).clicked() {
                    st.tag = if on { None } else { Some(t.clone()) };
                }
            }
        });
        ui.add_space(8.0);
        let q = st.filter.trim().to_lowercase();
        let shown: Vec<Friend> = friends
            .into_iter()
            .filter(|f| {
                let tags = tags_of(f.user_id);
                if st.tag.as_ref().is_some_and(|t| !tags.contains(t)) {
                    return false;
                }
                format!("{} {} {} {}", f.display_name, f.username, note_of(f.user_id), tags.join(" ")).to_lowercase().contains(&q)
            })
            .collect();
        let together = ruvai_core::insights::last_together();
        if shown.is_empty() {
            widgets::card(ui, |ui| {
                ui.label(RichText::new("No friends to show.").size(13.0).color(p.mute));
            });
        }
        let mut unfriend = None;
        widgets::divided(ui, &shown, egui::Margin::symmetric(16, 10), |ui, _, f| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                let a = widgets::avatar_presence(ui, f.headshot.as_deref(), 40.0, Some(f.info.presence));
                if a.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    go = Some(Route::Profile(f.user_id));
                }
                let note = note_of(f.user_id);
                let tags = tags_of(f.user_id);
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 200.0);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let n = ui.add(egui::Label::new(medium(&f.display_name, 13.0)).truncate().sense(Sense::click()));
                    if n.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        go = Some(Route::Profile(f.user_id));
                    }
                    let mut sub = format!(
                        "@{} · {}",
                        f.username,
                        if f.info.presence == Presence::InGame && !f.info.last_location.is_empty() { f.info.last_location.clone() } else { label(f.info.presence).into() }
                    );
                    if let Some(t) = together.get(&f.user_id) {
                        sub += &format!(" · played together {}", days_ago(*t));
                    }
                    ui.add(egui::Label::new(RichText::new(sub).size(12.0).color(p.mute)).truncate());
                    if !note.is_empty() || !tags.is_empty() {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            for t in &tags {
                                widgets::badge(ui, t);
                            }
                            if !note.is_empty() {
                                ui.add(egui::Label::new(RichText::new(note.lines().next().unwrap_or("")).size(11.0).italics().color(p.dim)).truncate());
                            }
                        });
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if btn(ui, Variant::Ghost, Some(ic::USER_MINUS), "").on_hover_text("Unfriend").clicked() {
                        unfriend = Some((f.user_id, f.username.clone()));
                    }
                    widgets::watch_button(ui, f.user_id, &f.username, true);
                    if f.info.presence == Presence::InGame {
                        if let Some(place) = f.info.place_id {
                            let tip = if f.info.game_id.is_some() { "Join their server" } else { "Join the same game" };
                            if btn_ex(ui, Variant::Primary, Some(ic::PLAY), "Join", !app.launching()).on_hover_text(tip).clicked() {
                                play = Some((place, f.info.game_id.clone()));
                            }
                        }
                    }
                    let has = !note.is_empty() || !tags.is_empty();
                    if btn(ui, Variant::Ghost, Some(ic::STICKY_NOTE), "").on_hover_text(if has { "Edit note and tags" } else { "Add a note or tags" }).clicked() {
                        st.editing = Some((f.user_id, f.display_name.clone(), note.clone(), tags.clone(), String::new()));
                    }
                });
            });
        });
        if let Some((id, name)) = unfriend {
            let ctx2 = ctx.clone();
            app.ask(format!("Unfriend @{name}?"), move |app| {
                run(&mut app.pages.friends, &ctx2, FriendAction::Unfriend, id, format!("Unfriended @{name}."));
            });
        }
    } else {
        let reqs = st.requests.data.clone().unwrap_or_default();
        if reqs.is_empty() {
            widgets::card(ui, |ui| {
                ui.label(RichText::new("No pending requests.").size(13.0).color(p.mute));
            });
        }
        let mut act = None;
        widgets::divided(ui, &reqs, egui::Margin::symmetric(16, 10), |ui, _, r| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                if widgets::avatar(ui, r.headshot.as_deref(), 40.0).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    go = Some(Route::Profile(r.user_id));
                }
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 140.0);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let name = if r.display_name.is_empty() { &r.username } else { &r.display_name };
                    if ui.add(egui::Label::new(medium(name, 13.0)).truncate().sense(Sense::click())).clicked() {
                        go = Some(Route::Profile(r.user_id));
                    }
                    ui.label(RichText::new(format!("@{}", r.username)).size(12.0).color(p.mute));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if btn(ui, Variant::Ghost, Some(ic::X), "").on_hover_text("Decline").clicked() {
                        act = Some((FriendAction::Decline, r.user_id, format!("Declined @{}.", r.username)));
                    }
                    if btn(ui, Variant::Primary, Some(ic::CHECK), "Accept").clicked() {
                        act = Some((FriendAction::Accept, r.user_id, format!("You're now friends with @{}.", r.username)));
                    }
                });
            });
        });
        if let Some((a, id, done)) = act {
            run(st, &ctx, a, id, done);
        }
    }
    if let Some(r) = go {
        app.open(r);
    }
    if let Some((place, job)) = play {
        app.play(place, job);
    }
    note_editor(&mut st.editing, &ctx, &all_tags);
}

pub fn note_editor(editing: &mut Option<NoteEdit>, ctx: &egui::Context, all_tags: &[String]) {
    let Some((id, name, note, tags, draft)) = editing else { return };
    let p = widgets::palette();
    let mut done: Option<bool> = None;
    let open = widgets::modal(ctx, "friend-note", &format!("Notes on {name}"), false, |ui| {
        ui.label(medium("Tags", 12.0));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            let mut remove = None;
            for t in tags.iter() {
                egui::Frame::new().stroke(egui::Stroke::new(1.0, p.line_strong)).corner_radius(12).inner_margin(egui::Margin { left: 10, right: 4, top: 2, bottom: 2 }).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(RichText::new(t).size(11.0));
                        if widgets::small_icon(ui, ic::X, 11.0, &format!("Remove tag {t}")).clicked() {
                            remove = Some(t.clone());
                        }
                    });
                });
            }
            if let Some(t) = remove {
                tags.retain(|x| *x != t);
            }
            let r = widgets::input(ui, draft, "Add tag, press Enter", 144.0);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if enter || draft.contains(',') {
                let clean: String = draft.replace(',', "").trim().to_lowercase().chars().take(24).collect();
                if !clean.is_empty() && !tags.contains(&clean) && tags.len() < 12 {
                    tags.push(clean);
                }
                draft.clear();
                r.request_focus();
            }
        });
        let suggestions: Vec<&String> = all_tags.iter().filter(|t| !tags.contains(t)).take(10).collect();
        if !suggestions.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for t in suggestions {
                    if widgets::link(ui, &format!("+ {t}"), 10.0).clicked() {
                        tags.push(t.clone());
                    }
                }
            });
        }
        ui.add_space(8.0);
        ui.label(medium("Note", 12.0));
        ui.add(
            egui::TextEdit::multiline(note)
                .hint_text(RichText::new("Where you met, what they play, anything. Only you see this.").color(p.mute))
                .desired_rows(4)
                .desired_width(f32::INFINITY)
                .char_limit(2000)
                .margin(egui::Margin::same(10))
                .font(widgets::font(12.5)),
        );
        ui.add_space(12.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if widgets::primary(ui, "Save").clicked() {
                done = Some(true);
            }
            if widgets::ghost(ui, "Cancel").clicked() {
                done = Some(false);
            }
        });
    });
    if !open && done.is_none() {
        done = Some(false);
    }
    match done {
        Some(true) => {
            let (key, note, tags) = (id.to_string(), note.trim().to_string(), tags.clone());
            STATE.update(|s| {
                if note.is_empty() {
                    s.friend_notes.remove(&key);
                } else {
                    s.friend_notes.insert(key.clone(), note);
                }
                if tags.is_empty() {
                    s.friend_tags.remove(&key);
                } else {
                    s.friend_tags.insert(key, tags);
                }
            });
            *editing = None;
        }
        Some(false) => *editing = None,
        None => {}
    }
}
