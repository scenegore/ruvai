//! Party, like Kuro's: who's in your Roblox party, where they are, and a
//! server with room for all of you (and your alts).

use crate::app::{App, Route};
use crate::icon_codes as ic;
use crate::picker::Picker;
use crate::rt::{Remote, Task};
use crate::widgets::{self, Variant, btn, btn_ex, card, medium, semibold};
use egui::{RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::api::games::{self, ServerEntry};
use ruvai_core::api::social::{self, Friend, Party, PartyInvite, Presence};
use ruvai_core::instances::LaunchRequest;

const STRATEGIES: [(&str, &str); 3] = [("best-fit", "Busiest"), ("emptiest", "Quietest"), ("random", "Random")];

#[derive(Default)]
pub struct State {
    party: Remote<Option<Party>>,
    invites: Remote<Vec<PartyInvite>>,
    dismissed: Vec<String>,
    friends: Remote<Vec<Friend>>,
    friend_q: String,
    busy: Option<String>,
    action: Option<Task<Option<Party>>>,
    leave: Option<Task<()>>,
    error: Option<String>,
    picker: Picker,
    strategy: usize,
    alts: Vec<u64>,
    server: Remote<Option<ServerEntry>>,
    copied_at: f64,
    pending_start: Option<u64>,
    for_account: Option<u64>,
}

impl State {
    /// Called from elsewhere: start a party with this friend when the page opens.
    pub fn start_with(&mut self, user_id: u64) {
        self.pending_start = Some(user_id);
    }
}

fn where_(m: &social::PartyMember) -> String {
    match m.info.presence {
        Presence::InGame => if m.info.last_location.is_empty() { "In a game".into() } else { m.info.last_location.clone() },
        Presence::Online => "Online".into(),
        Presence::InStudio => "In Studio".into(),
        _ => "Offline".into(),
    }
}

fn order(p: Presence) -> u8 {
    match p {
        Presence::InGame => 0,
        Presence::Online => 1,
        Presence::InStudio => 2,
        _ => 3,
    }
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    st.party.poll();
    st.invites.poll();
    st.friends.poll();
    st.server.poll();
    let active = app.active_account();
    let active_id = active.as_ref().map(|a| a.user_id);
    if st.for_account != active_id {
        st.for_account = active_id;
        st.party.clear();
        st.invites.clear();
        st.friends.clear();
    }
    if let Some(t) = &mut st.action {
        if let Some(r) = t.take() {
            st.action = None;
            st.busy = None;
            match r {
                Ok(party) => {
                    st.party.data = Some(party);
                    st.invites.clear();
                }
                Err(e) => st.error = Some(e),
            }
        }
    }
    if let Some(t) = &mut st.leave {
        if let Some(r) = t.take() {
            st.leave = None;
            st.busy = None;
            if let Err(e) = r {
                st.error = Some(e);
            }
            st.party.clear();
        }
    }
    let mut refresh = false;
    let sub = active.as_ref().map(|a| format!("Your Roblox party on @{}.", a.username)).unwrap_or_else(|| "Pick an account first.".into());
    widgets::page_header(ui, "Party", Some(&sub), |ui| {
        refresh = btn_ex(ui, Variant::Secondary, Some(ic::REFRESH_CW), "Refresh", active_id.is_some()).clicked();
    });
    if !super::need_account(app, ui) {
        return;
    }
    if refresh {
        st.error = None;
        st.party.clear();
        st.invites.clear();
    }
    // Parties change as people join and leave: refresh every 15 seconds.
    if (st.party.data.is_none() || st.party.stale(15)) && !st.party.loading() && st.action.is_none() {
        st.party.load(&ctx, social::party());
    }
    if let Some(uid) = st.pending_start.take() {
        st.busy = Some(format!("start-{uid}"));
        st.action = Some(Task::spawn(&ctx, social::party_start(uid)));
    }
    let party = st.party.data.clone();
    if matches!(party, Some(None)) {
        st.invites.ensure(&ctx, social::party_invites);
    }
    st.friends.ensure(&ctx, social::friends);
    if let Some(e) = st.error.clone().or(st.party.error.clone()) {
        widgets::notice(ui, e, true);
        ui.add_space(12.0);
    }
    let busy = st.busy.is_some();
    // Invites to someone else's party.
    if matches!(party, Some(None)) {
        let invites: Vec<PartyInvite> = st.invites.data.clone().unwrap_or_default().into_iter().filter(|i| !st.dismissed.contains(&i.channel_id)).collect();
        for inv in &invites {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    widgets::avatar(ui, inv.headshot.as_deref(), 36.0);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width() - 200.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(medium(&inv.from_name, 13.0));
                            ui.label(RichText::new("started a party with you").size(13.0));
                        });
                        ui.label(RichText::new(widgets::ago_iso(&inv.at)).size(11.0).color(p.mute));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let key = format!("inv-{}", inv.channel_id);
                        let label = if st.busy.as_ref() == Some(&key) { "Joining…" } else { "Join party" };
                        if btn_ex(ui, Variant::Primary, None, label, !busy).clicked() {
                            st.busy = Some(key);
                            let ch = inv.channel_id.clone();
                            st.action = Some(Task::spawn(&ctx, async move { social::party_join(&ch).await }));
                        }
                        if widgets::ghost(ui, "Not now").clicked() {
                            st.dismissed.push(inv.channel_id.clone());
                        }
                    });
                });
            });
            ui.add_space(12.0);
        }
    }
    if let Some(Some(pt)) = &party {
        if pt.invited_you {
            let inviter = pt.members.iter().find(|m| Some(m.user_id) == pt.leader_id).or(pt.members.iter().find(|m| !m.invited));
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    widgets::icon(ui, ic::PARTY_POPPER, 18.0, p.fg);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        ui.label(medium(inviter.map(|m| m.display_name.as_str()).unwrap_or("A friend"), 13.0));
                        ui.label(RichText::new("invited you to their party.").size(13.0));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if btn_ex(ui, Variant::Primary, None, if st.busy.as_deref() == Some("accept") { "Joining…" } else { "Join party" }, !busy).clicked() {
                            st.busy = Some("accept".into());
                            let ch = pt.channel_id.clone();
                            st.action = Some(Task::spawn(&ctx, async move { social::party_join(&ch).await }));
                        }
                        if btn_ex(ui, Variant::Secondary, None, "Decline", !busy).clicked() {
                            st.busy = Some("decline".into());
                            let id = pt.id.clone();
                            st.leave = Some(Task::spawn(&ctx, async move { social::party_leave(&id).await }));
                        }
                    });
                });
            });
            ui.add_space(12.0);
        }
    }

    let wide = ui.available_width() >= 900.0;
    let gap = 16.0;
    let left_w = if wide { (ui.available_width() - gap) / 2.2 } else { ui.available_width() };
    let right_w = if wide { ui.available_width() - gap - left_w } else { ui.available_width() };
    let mut go = None;
    let mut launches: Vec<LaunchRequest> = vec![];
    let members_card = |ui: &mut Ui, st: &mut State, go: &mut Option<Route>, launches: &mut Vec<LaunchRequest>| {
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                widgets::icon(ui, ic::USERS, 14.0, p.fg);
                match &party {
                    Some(Some(pt)) => {
                        ui.label(semibold("Members", 13.0));
                        ui.label(RichText::new(format!("· {}", pt.members.iter().filter(|m| !m.invited).count())).size(13.0).color(p.mute));
                        if !pt.invited_you {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if btn_ex(ui, Variant::Ghost, Some(ic::LOG_OUT), "Leave", st.busy.is_none()).clicked() {
                                    st.busy = Some("leave".into());
                                    let id = pt.id.clone();
                                    st.leave = Some(Task::spawn(ui.ctx(), async move { social::party_leave(&id).await }));
                                }
                            });
                        }
                    }
                    _ => {
                        ui.label(semibold("Start a party", 13.0));
                    }
                }
            });
            ui.add_space(10.0);
            match &party {
                None => {
                    ui.add(egui::Spinner::new().size(15.0).color(p.mute));
                }
                Some(None) => {
                    ui.add(egui::Label::new(RichText::new("Pick a friend to party with. Roblox sends them an invite in your chat; once they join you can find a server that fits everyone.").size(12.0).color(p.mute)).wrap());
                    ui.add_space(8.0);
                    widgets::search(ui, &mut st.friend_q, "Search friends", f32::INFINITY);
                    ui.add_space(6.0);
                    let Some(friends) = st.friends.data.clone() else {
                        ui.add(egui::Spinner::new().size(14.0).color(p.mute));
                        return;
                    };
                    let q = st.friend_q.trim().to_lowercase();
                    let mut pick: Vec<Friend> = friends.into_iter().filter(|f| q.is_empty() || format!("{} {}", f.display_name, f.username).to_lowercase().contains(&q)).collect();
                    pick.sort_by_key(|f| order(f.info.presence));
                    pick.truncate(30);
                    if pick.is_empty() {
                        ui.label(RichText::new("No friends match.").size(12.0).color(p.mute));
                    }
                    egui::ScrollArea::vertical().id_salt("party-friends").max_height(320.0).show(ui, |ui| {
                        for f in pick {
                            let row = ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                widgets::avatar(ui, f.headshot.as_deref(), 32.0);
                                ui.vertical(|ui| {
                                    ui.set_width(ui.available_width() - 80.0);
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    ui.add(egui::Label::new(medium(&f.display_name, 12.0)).truncate());
                                    let w = match f.info.presence {
                                        Presence::InGame => if f.info.last_location.is_empty() { "In a game".to_string() } else { f.info.last_location.clone() },
                                        Presence::Offline => "Offline".into(),
                                        _ => "Online".into(),
                                    };
                                    ui.add(egui::Label::new(RichText::new(w).size(10.0).color(p.mute)).truncate());
                                });
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    let key = format!("start-{}", f.user_id);
                                    let label = if st.busy.as_ref() == Some(&key) { "Starting…" } else { "Party" };
                                    if btn_ex(ui, Variant::Secondary, Some(ic::USER_PLUS), label, st.busy.is_none()).on_hover_text(format!("Party with {}", f.display_name)).clicked() {
                                        st.busy = Some(key);
                                        st.action = Some(Task::spawn(ui.ctx(), social::party_start(f.user_id)));
                                    }
                                });
                            });
                            let _ = row;
                        }
                    });
                }
                Some(Some(pt)) => {
                    for m in &pt.members {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            widgets::avatar_presence(ui, m.headshot.as_deref(), 36.0, Some(m.info.presence));
                            ui.vertical(|ui| {
                                ui.set_width(ui.available_width() - 80.0);
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if ui.add(egui::Label::new(medium(&m.display_name, 13.0)).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                        *go = Some(Route::Profile(m.user_id));
                                    }
                                    for (on, t) in [(m.you, "you"), (pt.leader_id == Some(m.user_id), "host"), (m.invited, "invited")] {
                                        if on {
                                            ui.label(RichText::new(t).size(10.0).color(p.mute));
                                        }
                                    }
                                });
                                ui.add(egui::Label::new(RichText::new(where_(m)).size(11.0).color(p.mute)).truncate());
                            });
                            if !m.you && m.info.presence == Presence::InGame {
                                if let Some(place) = m.info.place_id {
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if btn_ex(ui, Variant::Secondary, Some(ic::PLAY), "Join", st.busy.is_none()).clicked() {
                                            if let Some(uid) = active_id {
                                                launches.push(LaunchRequest { user_id: uid, target: place.to_string(), job_id: m.info.game_id.clone(), ..Default::default() });
                                            }
                                        }
                                    });
                                }
                            }
                        });
                        ui.add_space(4.0);
                    }
                }
            }
        });
    };
    let joined = party.as_ref().and_then(|p| p.as_ref()).map(|p| p.members.iter().filter(|m| !m.invited).count()).unwrap_or(0).max(1);
    let accounts = app.accounts.clone();
    let server_card = |ui: &mut Ui, st: &mut State, launches: &mut Vec<LaunchRequest>| {
        let size = joined + st.alts.len();
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 12.0;
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(semibold("Find a server for everyone", 13.0));
                let and = if st.alts.is_empty() { "" } else { " and your alts" };
                ui.label(RichText::new(format!("Picks a server with a free spot for each party member{and}: {size} {}.", if size == 1 { "spot" } else { "spots" })).size(12.0).color(p.mute));
            });
            if st.picker.show(ui) {
                st.server.clear();
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (i, (_, l)) in STRATEGIES.iter().enumerate() {
                    if widgets::pill(ui, l, None, st.strategy == i).clicked() {
                        st.strategy = i;
                        st.server.clear();
                    }
                }
            });
            if accounts.len() > 1 {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.label(RichText::new("Bring your alts too").size(11.0).color(p.mute));
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                        for a in accounts.iter().filter(|a| Some(a.user_id) != active_id) {
                            let on = st.alts.contains(&a.user_id);
                            if widgets::pill(ui, a.label(), None, on).clicked() {
                                if on {
                                    st.alts.retain(|x| *x != a.user_id);
                                } else {
                                    st.alts.push(a.user_id);
                                }
                                st.server.clear();
                            }
                        }
                    });
                });
            }
            let place = st.picker.value.as_ref().map(|g| g.place_id);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let finding = st.server.loading();
                if btn_ex(ui, Variant::Secondary, None, if finding { "Finding…" } else { "Find server" }, place.is_some() && !finding && st.busy.is_none()).clicked() {
                    let (place, strategy) = (place.unwrap(), STRATEGIES[st.strategy].0);
                    st.server.load(ui.ctx(), async move { games::find_server(place, size as u64, strategy).await });
                }
                if let (Some(Some(sv)), Some(place)) = (&st.server.data, place) {
                    let label = if st.alts.is_empty() { "Join it".to_string() } else { format!("Join it with {} accounts", st.alts.len() + 1) };
                    if btn_ex(ui, Variant::Primary, Some(ic::PLAY), &label, active_id.is_some()).clicked() {
                        // Exactly the server shown below, one account after another.
                        for id in active_id.into_iter().chain(st.alts.iter().copied()) {
                            launches.push(LaunchRequest { user_id: id, target: place.to_string(), job_id: Some(sv.id.clone()), ..Default::default() });
                        }
                    }
                }
            });
            if let Some(e) = &st.server.error {
                widgets::notice(ui, e.clone(), true);
            }
            match (&st.server.data, place) {
                (Some(None), _) => widgets::notice(ui, format!("No server has {size} free spots right now. Try Quietest, or fewer accounts."), false),
                (Some(Some(sv)), Some(place)) => {
                    let link = format!("https://www.roblox.com/games/start?placeId={place}&gameInstanceId={}", sv.id);
                    egui::Frame::new().fill(p.raise).stroke(Stroke::new(1.0, p.line)).corner_radius(8).inner_margin(12).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let mut head = format!("Server {}… · {}/{} playing", &sv.id[..sv.id.len().min(8)], sv.playing, sv.max_players);
                        if let Some(ping) = sv.ping {
                            head += &format!(" · ~{ping} ms");
                        }
                        ui.label(medium(head, 12.0));
                        ui.label(RichText::new("Send this link to your party so everyone lands in the same server.").size(12.0).color(p.mute));
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            let now = ui.input(|i| i.time);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if btn(ui, Variant::Secondary, Some(ic::COPY), if now - st.copied_at < 1.5 { "Copied" } else { "Copy" }).clicked() {
                                    ui.ctx().copy_text(link.clone());
                                    st.copied_at = now;
                                }
                                let mut l = link.clone();
                                ui.add(egui::TextEdit::singleline(&mut l).font(egui::FontId::monospace(11.0)).text_color(p.dim).desired_width(ui.available_width()).interactive(true));
                            });
                        });
                    });
                }
                _ => {}
            }
        });
    };
    if wide {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            ui.vertical(|ui| {
                ui.set_width(left_w);
                members_card(ui, st, &mut go, &mut launches);
            });
            ui.vertical(|ui| {
                ui.set_width(right_w);
                server_card(ui, st, &mut launches);
            });
        });
    } else {
        members_card(ui, st, &mut go, &mut launches);
        ui.add_space(gap);
        server_card(ui, st, &mut launches);
    }
    if let Some(r) = go {
        app.open(r);
    }
    for l in launches {
        app.launch(l);
    }
}
