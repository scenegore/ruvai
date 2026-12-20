//! A player's profile, like Kuro's: avatar, presence, actions, stats,
//! Overview (about, wearing, games, communities) and their Friends.

use crate::app::{App, Route};
use crate::icon_codes as ic;
use crate::rt::{Remote, Task};
use crate::widgets::{self, TileAction, Variant, btn, btn_ex, card, semibold};
use chrono::{DateTime, Utc};
use egui::{RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::api::games::GameCard;
use ruvai_core::api::social::{self, Friend, FriendAction, Presence, Profile, ProfileExtras};

#[derive(Default)]
pub struct State {
    id: u64,
    profile: Remote<Profile>,
    extras: Remote<ProfileExtras>,
    friends: Remote<Vec<Friend>>,
    tab: usize,
    q: String,
    mutual_only: bool,
    action: Option<Task<String>>,
    msg: Option<(bool, String)>,
    editing: Option<super::friends::NoteEdit>,
}

fn presence_label(p: Presence) -> &'static str {
    match p {
        Presence::InGame => "In game",
        Presence::InStudio => "In Studio",
        Presence::Online => "Online",
        _ => "Offline",
    }
}

fn presence_dot(p: Presence, pal: &crate::theme::Palette) -> egui::Color32 {
    match p {
        Presence::InGame | Presence::InStudio => pal.fg,
        Presence::Online => pal.dim,
        _ => pal.line_strong,
    }
}

fn age(created: &str) -> String {
    let Ok(d) = created.parse::<DateTime<Utc>>() else { return "—".into() };
    let days = (Utc::now() - d).num_days();
    let y = days / 365;
    if y >= 1 { format!("{y} year{}", if y > 1 { "s" } else { "" }) } else { format!("{days} days") }
}

fn stat(ui: &mut Ui, label: &str, value: String, w: f32) {
    let p = widgets::pal(ui);
    egui::Frame::new().stroke(Stroke::new(1.0, p.line)).corner_radius(6).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
        ui.set_width(w - 26.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            widgets::caps(ui, label);
            ui.add(egui::Label::new(semibold(value, 14.0)).truncate());
        });
    });
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui, user_id: u64) {
    let pal = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    if st.id != user_id {
        *st = State { id: user_id, ..Default::default() };
    }
    st.profile.poll();
    st.extras.poll();
    st.friends.poll();
    if let Some(t) = &mut st.action {
        if let Some(r) = t.take() {
            st.action = None;
            st.msg = Some(match r {
                Ok(m) => (false, m),
                Err(e) => (true, e),
            });
        }
    }
    st.profile.ensure(&ctx, || social::profile(user_id));
    st.extras.ensure(&ctx, || social::profile_extras(user_id));
    if widgets::link(ui, &format!("{}  Back", ic::ARROW_LEFT), 12.0).clicked() {
        app.go_back();
        return;
    }
    ui.add_space(10.0);
    let Some(p) = st.profile.data.clone() else {
        match &st.profile.error {
            Some(e) => widgets::notice(ui, e.clone(), true),
            None => {
                ui.add(egui::Spinner::new().size(15.0).color(pal.mute));
            }
        }
        return;
    };
    let extras = st.extras.data.clone();
    let me = app.active_id() == Some(p.user_id);
    let together = ruvai_core::insights::last_together().get(&p.user_id).copied();
    let (note, tags) = super::friends::note_of(p.user_id);
    let mut go = None;
    let mut party_with: Option<u64> = None;
    let mut play = None;

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 20.0;
        let r = widgets::image(ui, p.avatar.as_deref(), Vec2::splat(160.0), 12);
        ui.painter().rect_stroke(r.rect, 12, Stroke::new(1.0, pal.line), egui::StrokeKind::Inside);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(semibold(&p.display_name, 20.0));
                if p.verified {
                    widgets::icon(ui, ic::BADGE_CHECK, 16.0, pal.fg).on_hover_text("Verified");
                }
                if p.banned {
                    widgets::badge_strong(ui, "BANNED");
                }
                if p.is_friend {
                    widgets::badge(ui, "Friend");
                }
                if me {
                    widgets::badge(ui, "You");
                }
            });
            ui.add(egui::Label::new(RichText::new(format!("@{} · {}", p.username, p.user_id)).size(13.0).color(pal.mute)).selectable(true));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (d, _) = ui.allocate_exact_size(Vec2::splat(8.0), Sense::hover());
                ui.painter().circle_filled(d.center(), 4.0, presence_dot(p.info.presence, &pal));
                ui.label(RichText::new(presence_label(p.info.presence)).size(12.0));
                if p.info.presence == Presence::InGame && !p.info.last_location.is_empty() {
                    ui.label(RichText::new(format!("· {}", p.info.last_location)).size(12.0).color(pal.mute));
                }
                if let (Some(t), false) = (together, me) {
                    let d = (ruvai_core::accounts::now_ms() - t) / 86_400_000;
                    let ago = match d {
                        ..=0 => "today".to_string(),
                        1 => "yesterday".into(),
                        d => format!("{d} days ago"),
                    };
                    ui.label(RichText::new(format!("· played together {ago}")).size(12.0).color(pal.mute));
                }
            });
            if !note.is_empty() || !tags.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for t in &tags {
                        widgets::badge(ui, t);
                    }
                    if !note.is_empty() {
                        ui.label(RichText::new(&note).size(12.0).italics().color(pal.dim));
                    }
                });
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                if p.info.presence == Presence::InGame {
                    if let Some(place) = p.info.place_id {
                        let label = if p.info.game_id.is_some() { "Join their server" } else { "Join game" };
                        if btn_ex(ui, Variant::Primary, Some(ic::PLAY), label, !app.launching()).clicked() {
                            play = Some((place, p.info.game_id.clone()));
                        }
                    }
                }
                if !p.is_friend && !me && btn_ex(ui, Variant::Secondary, Some(ic::USER_PLUS), "Add friend", st.action.is_none()).clicked() {
                    let (id, name) = (p.user_id, p.username.clone());
                    st.action = Some(Task::spawn(&ctx, async move {
                        social::friend_action(FriendAction::Request, id).await?;
                        Ok(format!("Friend request sent to @{name}."))
                    }));
                }
                if p.is_friend && btn(ui, Variant::Secondary, Some(ic::MESSAGE_SQUARE), "Chat").clicked() {
                    go = Some(Route::Chat);
                }
                if p.is_friend && !me && btn(ui, Variant::Secondary, Some(ic::PARTY_POPPER), "Party").on_hover_text("Start a party with them").clicked() {
                    party_with = Some(p.user_id);
                }
                if !me {
                    widgets::watch_button(ui, p.user_id, &p.username, false);
                    let has = !note.is_empty() || !tags.is_empty();
                    if btn(ui, Variant::Ghost, Some(ic::STICKY_NOTE), if has { "Edit note" } else { "Add note" }).clicked() {
                        st.editing = Some((p.user_id, p.display_name.clone(), note.clone(), tags.clone(), String::new()));
                    }
                }
                if btn(ui, Variant::Ghost, Some(ic::EXTERNAL_LINK), "Roblox").clicked() {
                    let _ = open::that(format!("https://www.roblox.com/users/{}/profile", p.user_id));
                }
            });
            if let Some((err, m)) = &st.msg {
                ui.add_space(8.0);
                widgets::notice(ui, m.clone(), *err);
            }
        });
    });
    ui.add_space(16.0);

    // Six stat boxes.
    let w = ui.available_width();
    let cols = if w >= 640.0 { 6 } else { 3 };
    let cw = (w - 8.0 * (cols as f32 - 1.0)) / cols as f32;
    let mutual = match &extras {
        Some(e) if !me => e.mutual_friends.map(|m| m.to_string()).unwrap_or("—".into()),
        _ => "—".into(),
    };
    let limiteds = match &extras {
        Some(e) => e.limiteds.map(|l| widgets::num(l.2)).unwrap_or("Private".into()),
        None => "…".into(),
    };
    let stats = [
        ("Friends", widgets::num(p.friends as i64)),
        ("Followers", widgets::num(p.followers as i64)),
        ("Following", widgets::num(p.following as i64)),
        ("Mutual", mutual),
        ("Account age", age(&p.created)),
        ("Limiteds", limiteds),
    ];
    for row in stats.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for (l, v) in row {
                stat(ui, l, v.clone(), cw);
            }
        });
        ui.add_space(8.0);
    }
    ui.add_space(8.0);
    let friends_label = format!("Friends · {}", widgets::num(p.friends as i64));
    if let Some(i) = widgets::tabs(ui, &["Overview", &friends_label], st.tab) {
        st.tab = i;
    }
    ui.add_space(16.0);

    if st.tab == 1 {
        friends_tab(st, ui, &mut go, p.friends);
    } else {
        if !p.description.trim().is_empty() {
            card(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(RichText::new(p.description.trim()).size(12.0).color(pal.dim)).wrap().selectable(true));
            });
            ui.add_space(16.0);
        }
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 24.0;
            let kv = |ui: &mut Ui, k: &str, v: String| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(RichText::new(k).size(12.0).color(pal.mute));
                    ui.label(RichText::new(v).size(12.0));
                });
            };
            if let Ok(d) = p.created.parse::<DateTime<Utc>>() {
                kv(ui, "Joined", d.format("%B %-d, %Y").to_string());
            }
            if !p.previous_names.is_empty() {
                kv(ui, "Previously", p.previous_names.join(", "));
            }
            if let Some((count, rap, value)) = extras.as_ref().and_then(|e| e.limiteds) {
                kv(ui, "Limiteds", format!("{count} items · RAP {} · value {}", widgets::commas(rap), widgets::commas(value)));
            }
        });
        ui.add_space(20.0);
        if let Some(e) = &extras {
            if !e.wearing.is_empty() {
                ui.label(semibold("Wearing", 13.0));
                ui.add_space(8.0);
                egui::ScrollArea::horizontal().id_salt("wearing").max_width(ui.available_width()).scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        for w in &e.wearing {
                            ui.vertical(|ui| {
                                ui.set_width(84.0);
                                let r = widgets::image(ui, w.thumbnail.as_deref(), Vec2::splat(84.0), 6);
                                ui.painter().rect_stroke(r.rect, 6, Stroke::new(1.0, pal.line), egui::StrokeKind::Inside);
                                ui.add(egui::Label::new(RichText::new(&w.name).size(10.0).color(pal.dim)).truncate()).on_hover_text(&w.name);
                            });
                        }
                    });
                });
                ui.add_space(24.0);
            }
        }
        let mut picked: Option<(GameCard, TileAction)> = None;
        if let Some(e) = &extras {
            if let Some(x) = widgets::game_strip(ui, "p-favs", "Favorite games", &e.favorites, |_| {}, None) {
                picked = Some(x);
            }
        }
        if let Some(x) = widgets::game_strip(ui, "p-games", "Their experiences", &p.games, |_| {}, None) {
            picked = Some(x);
        }
        match picked {
            Some((g, TileAction::Play)) => play = Some((g.place_id, None)),
            Some((g, TileAction::Servers)) => app.drawer.open(g, true),
            Some((g, TileAction::Open)) => app.drawer.open(g, false),
            None => {}
        }
        if !p.groups.is_empty() {
            ui.label(semibold("Communities", 13.0));
            ui.add_space(8.0);
            let gap = 8.0;
            let w = ui.available_width();
            let cols = ((w + gap) / (200.0 + gap)).floor().max(1.0) as usize;
            let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
            for row in p.groups.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for g in row {
                        let (r, resp) = ui.allocate_exact_size(Vec2::new(cw, 48.0), Sense::click());
                        ui.painter().rect_stroke(r, 6, Stroke::new(1.0, if resp.hovered() { pal.line_strong } else { pal.line }), egui::StrokeKind::Inside);
                        let ir = egui::Rect::from_min_size(egui::pos2(r.left() + 12.0, r.center().y - 16.0), Vec2::splat(32.0));
                        ui.painter().rect_filled(ir, 4, pal.raise);
                        if let Some(i) = &g.icon {
                            egui::Image::new(i.clone()).corner_radius(4).paint_at(ui, ir);
                        }
                        let clip = crate::widgets::trunc(ui.painter(), r.shrink(8.0));
                        clip.text(egui::pos2(ir.right() + 12.0, r.center().y - 8.0), egui::Align2::LEFT_CENTER, &g.name, widgets::font_medium(12.0), pal.fg);
                        clip.text(egui::pos2(ir.right() + 12.0, r.center().y + 8.0), egui::Align2::LEFT_CENTER, &g.role, widgets::font(11.0), pal.mute);
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            go = Some(Route::Community(g.id));
                        }
                    }
                });
                ui.add_space(gap - ui.spacing().item_spacing.y);
            }
        }
    }
    super::friends::note_editor(&mut st.editing, &ctx, &super::friends::all_tags());
    if let Some(id) = party_with {
        app.pages.party.start_with(id);
        go = Some(Route::Party);
    }
    if let Some(r) = go {
        app.open(r);
    }
    if let Some((place, job)) = play {
        app.play(place, job);
    }
}

fn friends_tab(st: &mut State, ui: &mut Ui, go: &mut Option<Route>, count: u64) {
    let pal = widgets::pal(ui);
    let id = st.id;
    st.friends.ensure(ui.ctx(), || social::friends_of(id));
    if let Some(e) = &st.friends.error {
        if e.to_lowercase().contains("private") {
            ui.label(RichText::new(e).size(12.0).color(pal.mute));
        } else {
            widgets::notice(ui, e.clone(), true);
        }
        return;
    }
    let Some(list) = st.friends.data.clone() else {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(13.0).color(pal.mute));
            ui.label(RichText::new(format!("Loading {} friends…", widgets::num(count as i64))).size(12.0).color(pal.mute));
        });
        return;
    };
    let mutual = list.iter().filter(|f| f.mutual).count();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        widgets::input(ui, &mut st.q, &format!("Filter {} friends", list.len()), 320.0);
        if mutual > 0 && widgets::pill(ui, &format!("Mutual · {mutual}"), None, st.mutual_only).clicked() {
            st.mutual_only = !st.mutual_only;
        }
    });
    ui.add_space(12.0);
    let q = st.q.trim().to_lowercase();
    let shown: Vec<&Friend> = list.iter().filter(|f| (!st.mutual_only || f.mutual) && format!("{} {}", f.display_name, f.username).to_lowercase().contains(&q)).collect();
    if shown.is_empty() {
        ui.label(RichText::new(if list.is_empty() { "No friends to show." } else { "No matches." }).size(12.0).color(pal.mute));
        return;
    }
    let gap = 8.0;
    let w = ui.available_width();
    let cols = ((w + gap) / (200.0 + gap)).floor().max(1.0) as usize;
    let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
    for row in shown.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for f in row {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(cw, 52.0), Sense::click());
                if !ui.is_rect_visible(r) {
                    continue;
                }
                let hov = resp.hovered();
                if hov {
                    ui.painter().rect_filled(r, 6, pal.raise);
                }
                ui.painter().rect_stroke(r, 6, Stroke::new(1.0, if hov { pal.line_strong } else { pal.line }), egui::StrokeKind::Inside);
                let ar = egui::Rect::from_min_size(egui::pos2(r.left() + 12.0, r.center().y - 18.0), Vec2::splat(36.0));
                ui.painter().circle_filled(ar.center(), 18.0, pal.raise);
                if let Some(h) = &f.headshot {
                    egui::Image::new(h.clone()).corner_radius(18).paint_at(ui, ar);
                }
                let dc = ar.right_bottom() - Vec2::splat(4.0);
                ui.painter().circle_filled(dc, 6.0, pal.panel);
                ui.painter().circle_filled(dc, 4.0, presence_dot(f.info.presence, &pal));
                let clip = crate::widgets::trunc(ui.painter(), r.shrink(8.0));
                clip.text(egui::pos2(ar.right() + 10.0, r.center().y - 7.0), egui::Align2::LEFT_CENTER, &f.display_name, widgets::font_medium(12.0), pal.fg);
                let mut sub = if f.mutual { "Mutual · ".to_string() } else { String::new() };
                sub += &if f.info.presence == Presence::InGame && !f.info.last_location.is_empty() { f.info.last_location.clone() } else { format!("@{}", f.username) };
                clip.text(egui::pos2(ar.right() + 10.0, r.center().y + 8.0), egui::Align2::LEFT_CENTER, sub, widgets::font(10.0), pal.mute);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    *go = Some(Route::Profile(f.user_id));
                }
            }
        });
        ui.add_space(gap - ui.spacing().item_spacing.y);
    }
}
