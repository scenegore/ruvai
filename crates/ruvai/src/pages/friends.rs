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
    /// The friend shown in the side panel.
    selected: Option<u64>,
    adding: bool,
    show_offline: bool,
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
    let reqs = st.requests.data.as_ref().map(|r| r.len()).unwrap_or(0);
    widgets::page_header(ui, "Friends", subtitle.as_deref(), |ui| {
        refresh = btn(ui, Variant::Ghost, Some(ic::REFRESH_CW), "").on_hover_text("Refresh").clicked();
        if btn(ui, Variant::Ghost, Some(ic::USER_PLUS), "").on_hover_text("Add a friend").clicked() {
            st.adding = !st.adding;
        }
        if reqs > 0 || st.tab == 1 {
            let label = if st.tab == 1 { "Back to friends".to_string() } else { format!("Requests · {reqs}") };
            if btn(ui, if st.tab == 1 { Variant::Ghost } else { Variant::Primary }, None, &label).clicked() {
                st.tab = if st.tab == 1 { 0 } else { 1 };
            }
        }
    });
    if !super::need_account(app, ui) {
        return;
    }
    if refresh {
        st.msg = None;
        st.friends.load(&ctx, social::friends());
        st.requests.load(&ctx, social::friend_requests());
    }
    if st.adding {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let r = widgets::input(ui, &mut st.add, "Their username", 220.0);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (btn_ex(ui, Variant::Primary, Some(ic::USER_PLUS), "Send request", !st.add.trim().is_empty() && st.action.is_none()).clicked() || enter) && !st.add.trim().is_empty() {
                let name = st.add.trim().to_string();
                st.add.clear();
                st.adding = false;
                st.action = Some(Task::spawn(&ctx, async move {
                    let u = ruvai_core::api::lookup_user(&name).await?;
                    social::friend_action(FriendAction::Request, u.user_id).await?;
                    Ok(format!("Friend request sent to @{}.", u.username))
                }));
            }
        });
        ui.add_space(8.0);
    }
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
    let together = ruvai_core::insights::last_together();
    if st.tab == 0 {
        let Some(friends) = friends else {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(13.0).color(p.mute));
                ui.label(RichText::new("Loading friends…").size(12.0).color(p.mute));
            });
            return;
        };
        let q = st.filter.trim().to_lowercase();
        let shown: Vec<Friend> = friends
            .into_iter()
            .filter(|f| format!("{} {} {} {}", f.display_name, f.username, note_of(f.user_id), tags_of(f.user_id).join(" ")).to_lowercase().contains(&q))
            .collect();
        // List on the left; the selected friend's panel slides in on the right.
        let full = ui.available_width();
        let wide = full >= 640.0;
        let open = ui.ctx().animate_bool_with_time(ui.scope_id().with("friend-panel"), st.selected.is_some() && wide, 0.22);
        let panel_w = 280.0 * open;
        let list_w = full - if panel_w > 0.5 { panel_w + 16.0 } else { 0.0 };
        let mut unfriend = None;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            ui.vertical(|ui| {
                ui.set_width(list_w);
                widgets::input(ui, &mut st.filter, "Search friends, notes or tags", list_w.min(360.0));
                ui.add_space(10.0);
                if shown.is_empty() {
                    ui.label(RichText::new("No friends to show.").size(13.0).color(p.mute));
                }
                let groups: [(&str, Vec<&Friend>); 3] = [
                    ("In game", shown.iter().filter(|f| f.info.presence == Presence::InGame).collect()),
                    ("Online", shown.iter().filter(|f| matches!(f.info.presence, Presence::Online | Presence::InStudio)).collect()),
                    ("Offline", shown.iter().filter(|f| matches!(f.info.presence, Presence::Offline | Presence::Invisible)).collect()),
                ];
                let mut n = 0;
                for (title, list) in groups {
                    if list.is_empty() {
                        continue;
                    }
                    ui.label(RichText::new(format!("{} · {}", title.to_uppercase(), list.len())).font(widgets::font_semibold(10.5)).extra_letter_spacing(1.4).color(p.mute));
                    ui.add_space(4.0);
                    let offline = title == "Offline";
                    let limit = if offline && !st.show_offline && q.is_empty() { 6 } else { usize::MAX };
                    for f in list.iter().take(limit) {
                        if let Some(a) = friend_row(app, ui, &p, f, st.selected == Some(f.user_id), n) {
                            match a {
                                RowAct::Select => st.selected = if st.selected == Some(f.user_id) { None } else { Some(f.user_id) },
                                RowAct::Join(place, job) => play = Some((place, job)),
                            }
                        }
                        n += 1;
                    }
                    if list.len() > limit && widgets::link(ui, &format!("Show all {} offline", list.len()), 12.0).clicked() {
                        st.show_offline = true;
                    }
                    ui.add_space(12.0);
                }
            });
            if panel_w > 0.5 {
                ui.vertical(|ui| {
                    ui.set_width(panel_w);
                    ui.set_opacity(open);
                    if let Some(f) = st.selected.and_then(|id| shown.iter().find(|f| f.user_id == id)) {
                        if let Some(a) = friend_panel(app, ui, &p, f, together.get(&f.user_id).copied(), &note_of(f.user_id), &tags_of(f.user_id)) {
                            match a {
                                PanelAct::Close => st.selected = None,
                                PanelAct::Go(r) => go = Some(r),
                                PanelAct::Join(place, job) => play = Some((place, job)),
                                PanelAct::Note => st.editing = Some((f.user_id, f.display_name.clone(), note_of(f.user_id), tags_of(f.user_id), String::new())),
                                PanelAct::Unfriend => unfriend = Some((f.user_id, f.username.clone())),
                            }
                        }
                    }
                });
            }
        });
        // Narrow windows: the panel opens as a dialog instead.
        if !wide {
            if let Some(f) = st.selected.and_then(|id| shown.iter().find(|f| f.user_id == id)).cloned() {
                let mut act = None;
                let open = widgets::modal(&ctx, "friend-panel", &f.display_name, false, |ui| {
                    act = friend_panel(app, ui, &p, &f, together.get(&f.user_id).copied(), &note_of(f.user_id), &tags_of(f.user_id));
                });
                if !open {
                    st.selected = None;
                }
                match act {
                    Some(PanelAct::Close) => st.selected = None,
                    Some(PanelAct::Go(r)) => go = Some(r),
                    Some(PanelAct::Join(place, job)) => play = Some((place, job)),
                    Some(PanelAct::Note) => st.editing = Some((f.user_id, f.display_name.clone(), note_of(f.user_id), tags_of(f.user_id), String::new())),
                    Some(PanelAct::Unfriend) => unfriend = Some((f.user_id, f.username.clone())),
                    None => {}
                }
            }
        }
        if let Some((id, name)) = unfriend {
            let ctx2 = ctx.clone();
            app.ask(format!("Unfriend @{name}?"), move |app| {
                app.pages.friends.selected = None;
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

enum RowAct {
    Select,
    Join(u64, Option<String>),
}

enum PanelAct {
    Close,
    Go(Route),
    Join(u64, Option<String>),
    Note,
    Unfriend,
}

fn status_line(f: &Friend) -> String {
    if f.info.presence == Presence::InGame && !f.info.last_location.is_empty() { f.info.last_location.clone() } else { label(f.info.presence).into() }
}

/// One friend: avatar, name, what they're doing, and Join when in game.
fn friend_row(app: &App, ui: &mut Ui, p: &crate::theme::Palette, f: &Friend, selected: bool, index: usize) -> Option<RowAct> {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 52.0), Sense::click());
    if !ui.is_rect_visible(r) {
        return None;
    }
    let hov = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || selected, 0.15);
    if selected {
        ui.painter().rect_filled(r, 12, p.hi.gamma_multiply(0.14));
    } else if hov > 0.0 {
        ui.painter().rect_filled(r, 12, p.raise.gamma_multiply(hov));
    }
    let x = r.left() + 8.0 + hov * 3.0;
    let av = egui::Rect::from_min_size(egui::pos2(x, r.center().y - 18.0), Vec2::splat(36.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(av));
    widgets::avatar_presence(&mut child, f.headshot.as_deref(), 36.0, Some(f.info.presence));
    let tx = av.right() + 12.0;
    let in_game = f.info.presence == Presence::InGame && f.info.place_id.is_some();
    let right = if in_game { r.right() - 76.0 } else { r.right() - 10.0 };
    let clip = crate::widgets::trunc(ui.painter(), egui::Rect::from_min_max(egui::pos2(tx, r.top()), egui::pos2(right, r.bottom())));
    clip.text(egui::pos2(tx, r.center().y - 8.0), egui::Align2::LEFT_CENTER, &f.display_name, widgets::font_medium(13.0), p.fg);
    let sc = if f.info.presence == Presence::InGame { egui::Color32::from_rgb(77, 163, 255) } else { p.mute };
    clip.text(egui::pos2(tx, r.center().y + 9.0), egui::Align2::LEFT_CENTER, status_line(f), widgets::font(11.5), sc);
    let mut act = None;
    if in_game {
        let jr = egui::Rect::from_center_size(egui::pos2(r.right() - 40.0, r.center().y), Vec2::new(60.0, 30.0));
        let jb = ui.interact(jr, resp.id.with("join"), Sense::click());
        let jh = ui.ctx().animate_bool_with_time(jb.id, jb.hovered(), 0.1);
        ui.painter().rect_filled(jr.expand(jh * 1.5), 9, if app.launching() { p.raise } else { p.hi });
        ui.painter().text(jr.center(), egui::Align2::CENTER_CENTER, "Join", widgets::font_semibold(12.0), p.hi_fg);
        if jb.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(if f.info.game_id.is_some() { "Join their server" } else { "Join the same game" }).clicked() && !app.launching() {
            act = Some(RowAct::Join(f.info.place_id.unwrap_or(0), f.info.game_id.clone()));
        }
    }
    crate::motion::reveal(ui, resp.id, index, r, p.ink, 12.0);
    if act.is_none() && resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        act = Some(RowAct::Select);
    }
    act
}

/// Everything else about a friend, in the side panel.
fn friend_panel(app: &App, ui: &mut Ui, p: &crate::theme::Palette, f: &Friend, together: Option<i64>, note: &str, tags: &[String]) -> Option<PanelAct> {
    let mut act = None;
    egui::Frame::new().fill(p.panel).stroke(egui::Stroke::new(1.0, p.line)).corner_radius(14).inner_margin(16).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if widgets::small_icon(ui, ic::X, 13.0, "Close").clicked() {
                    act = Some(PanelAct::Close);
                }
            });
        });
        ui.vertical_centered(|ui| {
            widgets::avatar_presence(ui, f.headshot.as_deref(), 72.0, Some(f.info.presence));
            ui.add_space(6.0);
            ui.label(widgets::semibold(&f.display_name, 16.0));
            ui.label(RichText::new(format!("@{}", f.username)).size(12.0).color(p.mute));
            ui.add_space(4.0);
            let sc = if f.info.presence == Presence::InGame { egui::Color32::from_rgb(77, 163, 255) } else { p.dim };
            ui.label(RichText::new(status_line(f)).size(12.0).color(sc));
            if let Some(t) = together {
                ui.label(RichText::new(format!("Played together {}", days_ago(t))).size(11.0).color(p.mute));
            }
        });
        ui.add_space(12.0);
        if f.info.presence == Presence::InGame {
            if let Some(place) = f.info.place_id {
                if crate::art::play_button(ui, p, "JOIN", Vec2::new(ui.available_width(), 42.0), !app.launching()).clicked() {
                    act = Some(PanelAct::Join(place, f.info.game_id.clone()));
                }
                ui.add_space(8.0);
            }
        }
        ui.spacing_mut().item_spacing.y = 4.0;
        let item = |ui: &mut Ui, icon: &str, label: &str| -> bool {
            let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::click());
            let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.12);
            if h > 0.0 {
                ui.painter().rect_filled(r, 9, p.raise.gamma_multiply(h));
            }
            widgets::paint_icon(ui, egui::Rect::from_center_size(egui::pos2(r.left() + 16.0 + h * 2.0, r.center().y), Vec2::splat(16.0)), icon, 15.0, p.dim);
            ui.painter().text(egui::pos2(r.left() + 34.0 + h * 2.0, r.center().y), egui::Align2::LEFT_CENTER, label, widgets::font(12.5), p.fg);
            resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
        };
        if item(ui, ic::USERS, "View profile") {
            act = Some(PanelAct::Go(Route::Profile(f.user_id)));
        }
        if item(ui, ic::MESSAGE_SQUARE, "Messages") {
            act = Some(PanelAct::Go(Route::Chat));
        }
        if item(ui, ic::STICKY_NOTE, if note.is_empty() && tags.is_empty() { "Add a note or tags" } else { "Edit note and tags" }) {
            act = Some(PanelAct::Note);
        }
        ui.horizontal(|ui| {
            ui.add_space(6.0);
            widgets::watch_button(ui, f.user_id, &f.username, false);
        });
        if !note.is_empty() || !tags.is_empty() {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for t in tags {
                    widgets::badge(ui, t);
                }
            });
            if !note.is_empty() {
                ui.label(RichText::new(note).size(11.5).italics().color(p.dim));
            }
        }
        ui.add_space(6.0);
        widgets::line(ui);
        ui.add_space(4.0);
        if item(ui, ic::USER_MINUS, "Unfriend") {
            act = Some(PanelAct::Unfriend);
        }
    });
    act
}
