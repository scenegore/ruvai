use crate::app::{App, Route};
use crate::rt::{Remote, Task};
use crate::widgets::{self, card, muted, section, small};
use egui::{RichText, Ui};
use ruvai_core::api::social::{self, Friend, Party, PartyInvite, Presence};
use ruvai_core::instances::LaunchRequest;

#[derive(Default)]
pub struct State {
    party: Remote<Option<Party>>,
    invites: Remote<Vec<PartyInvite>>,
    friends: Remote<Vec<Friend>>,
    action: Option<Task<Option<Party>>>,
    leave: Option<Task<()>>,
    pending_start: Option<u64>,
    last: f64,
}

impl State {
    /// Called from Friends: start a party with this friend when the page opens.
    pub fn start_with(&mut self, user_id: u64) {
        self.pending_start = Some(user_id);
    }
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    st.party.poll();
    st.invites.poll();
    st.friends.poll();
    if let Some(t) = &mut st.action {
        if let Some(r) = t.take() {
            st.action = None;
            match r {
                Ok(p) => st.party.data = Some(p),
                Err(e) => app.toast("error", "Party", e),
            }
        }
    }
    if let Some(t) = &mut st.leave {
        if let Some(r) = t.take() {
            st.leave = None;
            if let Err(e) = r {
                app.toast("error", "Party", e);
            }
            st.party.load(&ctx, social::party());
        }
    }
    widgets::heading(ui, "Party");
    if !super::need_account(app, ui) {
        return;
    }
    if let Some(uid) = st.pending_start.take() {
        st.action = Some(Task::spawn(&ctx, social::party_start(uid)));
    }
    st.party.ensure(&ctx, social::party);
    st.invites.ensure(&ctx, social::party_invites);
    let now = ctx.input(|i| i.time);
    if now - st.last > 15.0 {
        st.last = now;
        if !st.party.loading() && st.party.data.is_some() {
            st.party.load(&ctx, social::party());
        }
    }
    ctx.request_repaint_after(std::time::Duration::from_secs(15));
    small(ui, "Roblox parties: friends gather here, then join the same game together.");

    if let Some(invites) = st.invites.data.clone().filter(|i| !i.is_empty()) {
        section(ui, "Invites");
        for inv in invites {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    widgets::avatar(ui, inv.headshot.as_deref(), 32.0);
                    ui.label(format!("{} started a party · {}", inv.from_name, widgets::ago_iso(&inv.at)));
                    if widgets::primary(ui, "Join party").clicked() {
                        let ch = inv.channel_id.clone();
                        st.action = Some(Task::spawn(&ctx, async move { social::party_join(&ch).await }));
                    }
                });
            });
        }
    }

    match st.party.data.clone() {
        Some(Some(p)) => {
            section(ui, &format!("Your party ({} people)", p.members.len()));
            for m in &p.members {
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        widgets::avatar(ui, m.headshot.as_deref(), 36.0);
                        widgets::dot(ui, widgets::presence_color(m.info.presence));
                        if ui.link(RichText::new(&m.display_name).strong()).clicked() {
                            app.open(Route::Profile(m.user_id));
                        }
                        if Some(m.user_id) == p.leader_id {
                            small(ui, "👑 leader");
                        }
                        if m.invited {
                            small(ui, "invited");
                        }
                        if m.you {
                            small(ui, "you");
                        }
                        if m.info.presence == Presence::InGame {
                            muted(ui, &m.info.last_location);
                            if let (Some(place), Some(uid), false) = (m.info.place_id, app.active_id(), m.you) {
                                if ui.button("Join them").clicked() {
                                    app.launch(LaunchRequest { user_id: uid, target: place.to_string(), job_id: m.info.game_id.clone(), ..Default::default() });
                                }
                            }
                        }
                    });
                });
            }
            ui.horizontal(|ui| {
                if p.invited_you && widgets::primary(ui, "Accept invite").clicked() {
                    let ch = p.channel_id.clone();
                    st.action = Some(Task::spawn(&ctx, async move { social::party_join(&ch).await }));
                }
                if widgets::danger(ui, "Leave party").clicked() {
                    let id = p.id.clone();
                    st.leave = Some(Task::spawn(&ctx, async move { social::party_leave(&id).await }));
                }
            });
        }
        Some(None) => {
            muted(ui, "You're not in a party. Start one with a friend:");
            st.friends.ensure(&ctx, social::friends);
            if let Some(list) = st.friends.data.clone() {
                ui.horizontal_wrapped(|ui| {
                    for f in list.iter().filter(|f| f.info.presence != Presence::Offline).take(30) {
                        if ui.button(&f.display_name).clicked() {
                            st.action = Some(Task::spawn(&ctx, social::party_start(f.user_id)));
                        }
                    }
                });
            }
        }
        None => match &st.party.error {
            Some(e) => muted(ui, e),
            None => widgets::loading(ui),
        },
    }
}
