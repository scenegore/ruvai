//! Private servers, like Kuro's: Mine / Invited to tabs, filter, one list
//! card, invite links and joining with alts.

use crate::app::{App, Route};
use crate::icon_codes as ic;
use crate::rt::{Remote, Task};
use crate::widgets::{self, Variant, btn, btn_ex, medium};
use egui::{RichText, Stroke, Ui, Vec2};
use ruvai_core::api::games::{self, PrivateServer};
use ruvai_core::instances::LaunchRequest;

#[derive(Default)]
pub struct State {
    list: Remote<Vec<PrivateServer>>,
    joining: Option<(u64, Vec<u64>, String, Task<(u64, Option<String>, Option<String>)>)>,
    link: Option<(u64, Task<Option<String>>)>,
    copied: Option<(u64, f64)>,
    filter: String,
    tab: usize,
    group: Option<PrivateServer>,
    picked: Vec<u64>,
    msg: Option<(bool, String)>,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    st.list.poll();
    if let Some((_, users, name, t)) = &mut st.joining {
        if let Some(r) = t.take() {
            let (users, name) = (users.clone(), name.clone());
            st.joining = None;
            match r {
                Ok((place, link, access)) => {
                    st.msg = Some((false, format!("Joining {name}{}…", if users.len() > 1 { format!(" with {} accounts", users.len()) } else { String::new() })));
                    for uid in users {
                        app.launch(LaunchRequest { user_id: uid, target: place.to_string(), link_code: link.clone(), access_code: access.clone(), ..Default::default() });
                    }
                }
                Err(e) => st.msg = Some((true, e)),
            }
        }
    }
    if let Some((id, t)) = &mut st.link {
        if let Some(r) = t.take() {
            let id = *id;
            st.link = None;
            match r {
                Ok(Some(l)) => {
                    ctx.copy_text(l);
                    st.copied = Some((id, ui.input(|i| i.time) + 1.5));
                }
                Ok(None) => st.msg = Some((true, "This server has no invite link yet — create one on roblox.com first.".into())),
                Err(e) => st.msg = Some((true, e)),
            }
        }
    }
    let mut refresh = false;
    widgets::page_header(ui, "Private servers", Some("Yours and the ones you've been invited to. Join alone or bring your alts."), |ui| {
        refresh = btn(ui, Variant::Ghost, Some(ic::REFRESH_CW), "").on_hover_text("Refresh").clicked();
    });
    if !super::need_account(app, ui) {
        return;
    }
    st.list.ensure(&ctx, games::private_servers);
    if refresh {
        st.msg = None;
        st.list.data = None;
        st.list.load(&ctx, games::private_servers());
    }
    let list = st.list.data.clone();
    let owned = list.iter().flatten().filter(|s| s.owned).count();
    let access = list.iter().flatten().filter(|s| !s.owned).count();
    ui.horizontal(|ui| {
        for (i, (label, n)) in [("Mine", owned), ("Invited to", access)].into_iter().enumerate() {
            if widgets::tab_button(ui, label, list.as_ref().map(|_| n), st.tab == i).clicked() {
                st.tab = i;
            }
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            widgets::input(ui, &mut st.filter, "Filter", 224.0);
        });
    });
    ui.add_space(8.0);
    if let Some((err, m)) = &st.msg {
        widgets::notice(ui, m.clone(), *err);
        ui.add_space(8.0);
    } else if let Some(e) = &st.list.error {
        widgets::notice(ui, e.clone(), true);
        ui.add_space(8.0);
    }
    let Some(list) = list else {
        if st.list.error.is_none() {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().size(13.0).color(p.mute));
                ui.label(RichText::new("Loading private servers…").size(12.0).color(p.mute));
            });
        }
        return;
    };
    let f = st.filter.trim().to_lowercase();
    let mut shown: Vec<PrivateServer> = list
        .into_iter()
        .filter(|s| s.owned == (st.tab == 0))
        .filter(|s| format!("{} {} {}", s.name, s.game_name, s.owner_name).to_lowercase().contains(&f))
        .collect();
    shown.sort_by(|a, b| b.active.cmp(&a.active).then_with(|| a.game_name.to_lowercase().cmp(&b.game_name.to_lowercase())));
    if shown.is_empty() {
        ui.label(RichText::new("No private servers here.").size(13.0).color(p.mute));
        return;
    }
    let now = ui.input(|i| i.time);
    let multi = app.accounts.len() > 1;
    let active = app.active_id();
    let mut join: Option<(PrivateServer, Vec<u64>)> = None;
    let mut open_game = None;
    widgets::divided(ui, &shown, egui::Margin::symmetric(16, 10), |ui, _, s| {
        let a = if s.active { 1.0 } else { 0.5 };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let r = widgets::image(ui, s.icon.as_deref(), Vec2::splat(40.0), 6);
            ui.painter().rect_stroke(r.rect, 6, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
            if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                open_game = Some(s.universe_id);
            }
            ui.vertical(|ui| {
                ui.set_width(ui.available_width() - 260.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.add(egui::Label::new(medium(&s.name, 13.0).color(p.fg.gamma_multiply(a))).truncate());
                let mut sub = s.game_name.clone();
                if !s.owned {
                    sub += &format!(" · by @{}", s.owner_name);
                }
                if s.owned && s.active && !s.expires.is_empty() {
                    let d = chrono::DateTime::parse_from_rfc3339(&s.expires).map(|t| t.format("%-m/%-d/%Y").to_string()).unwrap_or_default();
                    sub += &format!(" · {} {d}", if s.will_renew { "renews" } else { "ends" });
                }
                if !s.active {
                    sub += " · inactive";
                }
                ui.add(egui::Label::new(RichText::new(sub).size(11.0).color(p.mute.gamma_multiply(a))).truncate());
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if s.active {
                    let busy = st.joining.as_ref().is_some_and(|j| j.0 == s.id);
                    if btn_ex(ui, Variant::Primary, Some(ic::PLAY), "Join", !busy && active.is_some()).clicked() {
                        join = Some((s.clone(), active.into_iter().collect()));
                    }
                    if multi && btn(ui, Variant::Ghost, Some(ic::USERS), "Alts").on_hover_text("Join with several accounts").clicked() {
                        st.group = Some(s.clone());
                        st.picked = active.into_iter().collect();
                    }
                    if s.owned {
                        let copied = st.copied.is_some_and(|(id, until)| id == s.id && until > now);
                        if btn(ui, Variant::Ghost, Some(if copied { ic::CHECK } else { ic::COPY }), "Invite").on_hover_text("Copy invite link").clicked() {
                            let id = s.id;
                            st.link = Some((id, Task::spawn(&ctx, async move { games::private_server_link(id).await })));
                        }
                    }
                }
            });
        });
    });
    if st.copied.is_some_and(|(_, until)| until > now) {
        ctx.request_repaint_after(std::time::Duration::from_millis(300));
    }
    if let Some(g) = st.group.clone() {
        let mut go = None;
        let mut cancel = false;
        let open = widgets::modal(&ctx, "ps-group", &format!("Join {}", g.name), false, |ui| {
            ui.add(egui::Label::new(RichText::new("Each account joins through the server's invite. Accounts without access to this server will be turned away by Roblox.").size(12.0).color(p.mute)).wrap());
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                for a in &app.accounts {
                    let on = st.picked.contains(&a.user_id);
                    if widgets::account_chip(ui, a.label(), on).clicked() {
                        if on {
                            st.picked.retain(|x| *x != a.user_id);
                        } else {
                            st.picked.push(a.user_id);
                        }
                    }
                }
            });
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if btn_ex(ui, Variant::Primary, Some(ic::PLAY), &format!("Join with {}", st.picked.len()), !st.picked.is_empty()).clicked() {
                    go = Some(st.picked.clone());
                }
                if btn(ui, Variant::Ghost, None, "Cancel").clicked() {
                    cancel = true;
                }
            });
        });
        if let Some(users) = go {
            join = Some((g.clone(), users));
            st.group = None;
        } else if cancel || !open {
            st.group = None;
        }
    }
    if let Some((s, users)) = join {
        st.msg = None;
        let (id, place) = (s.id, s.place_id);
        st.joining = Some((s.id, users, s.name.clone(), Task::spawn(&ctx, async move { games::private_server_join(id, place).await })));
    }
    if let Some(u) = open_game {
        app.open(Route::Game(u));
    }
}
