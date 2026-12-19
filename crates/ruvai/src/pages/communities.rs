use crate::app::{App, Route};
use crate::rt::{Remote, Task};
use crate::widgets::{self, card, muted, section, small};
use egui::{RichText, Ui, Vec2};
use ruvai_core::api::economy::{self, GroupFunds};
use ruvai_core::api::social::{self, Community, CommunityDetails};

#[derive(Default)]
pub struct State {
    list: Remote<Vec<Community>>,
    detail_id: u64,
    detail: Remote<CommunityDetails>,
    funds: Remote<Vec<GroupFunds>>,
    leave: Option<Task<()>>,
    confirm_leave: bool,
    payout: Option<(u64, String, i64, i64)>,
    paying: Option<Task<String>>,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui, id: Option<u64>) {
    let ctx = ui.ctx().clone();
    st.list.poll();
    st.detail.poll();
    st.funds.poll();
    if let Some(t) = &mut st.leave {
        if let Some(r) = t.take() {
            st.leave = None;
            match r {
                Ok(()) => {
                    app.toast("success", "Left the community", "");
                    st.list.clear();
                    app.go_back();
                }
                Err(e) => app.toast("error", "Couldn't leave", e),
            }
        }
    }
    if let Some(t) = &mut st.paying {
        if let Some(r) = t.take() {
            st.paying = None;
            match r {
                Ok(m) => {
                    app.toast("success", "Payout sent", m);
                    st.payout = None;
                    st.funds.load(&ctx, economy::group_funds());
                }
                Err(e) => app.toast("error", "Payout failed", e),
            }
        }
    }
    if !super::need_account(app, ui) {
        return;
    }
    match id {
        Some(gid) => detail(app, st, ui, &ctx, gid),
        None => list(app, st, ui, &ctx),
    }
}

fn list(app: &mut App, st: &mut State, ui: &mut Ui, ctx: &egui::Context) {
    widgets::heading(ui, "Communities");
    st.list.ensure(ctx, social::communities);
    st.funds.ensure(ctx, economy::group_funds);
    if let Some(funds) = st.funds.data.clone().filter(|f| !f.is_empty()) {
        section(ui, "Funds you manage");
        for f in funds {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    widgets::image(ui, f.icon.as_deref(), Vec2::splat(40.0), 8);
                    ui.label(RichText::new(&f.name).strong());
                    if f.can_manage {
                        ui.label(widgets::robux(f.funds.unwrap_or(0)));
                        if let Some(p) = f.pending {
                            small(ui, format!("{} pending", widgets::commas(p)));
                        }
                        let [d, w, m] = f.revenue;
                        small(ui, format!("Revenue: day {} · week {} · month {}", d.unwrap_or(0), w.unwrap_or(0), m.unwrap_or(0)));
                        if f.one_time_payouts && ui.button("Pay out…").clicked() {
                            st.payout = Some((f.group_id, String::new(), 0, 0));
                        }
                    } else {
                        muted(ui, "No permission to see funds");
                    }
                });
                let mut cancel = false;
                if let Some((gid, name, amount, confirm)) = &mut st.payout {
                    if *gid == f.group_id {
                        ui.horizontal(|ui| {
                            ui.add(egui::TextEdit::singleline(name).hint_text("Username").desired_width(140.0));
                            ui.label("R$");
                            ui.add(egui::DragValue::new(amount).range(0..=f.funds.unwrap_or(0)));
                            ui.label("Type again to confirm:");
                            ui.add(egui::DragValue::new(confirm));
                            let ok = *amount > 0 && amount == confirm && !name.trim().is_empty() && st.paying.is_none();
                            if ui.add_enabled(ok, egui::Button::new("Send payout")).clicked() {
                                let (g, n, a, c) = (*gid, name.trim().to_string(), *amount, *confirm);
                                st.paying = Some(Task::spawn(ctx, async move { economy::group_payout(g, &n, a, c).await }));
                            }
                            if ui.button("Cancel").clicked() {
                                cancel = true;
                            }
                        });
                    }
                }
                if cancel {
                    st.payout = None;
                }
            });
        }
    }
    section(ui, "Your communities");
    match (&st.list.data, &st.list.error) {
        (Some(list), _) => {
            for c in list.clone() {
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        if widgets::image(ui, c.icon.as_deref(), Vec2::splat(44.0), 8).clicked() {
                            app.open(Route::Community(c.id));
                        }
                        ui.vertical(|ui| {
                            if ui.link(RichText::new(&c.name).strong()).clicked() {
                                app.open(Route::Community(c.id));
                            }
                            small(ui, format!("{} · {} members", c.role, widgets::num(c.member_count as i64)));
                        });
                    });
                });
            }
            if list.is_empty() {
                widgets::empty(ui, "You're not in any communities.");
            }
        }
        (_, Some(e)) => muted(ui, e),
        _ => widgets::loading(ui),
    }
}

fn detail(app: &mut App, st: &mut State, ui: &mut Ui, ctx: &egui::Context, gid: u64) {
    if st.detail_id != gid {
        st.detail_id = gid;
        st.detail.clear();
        st.confirm_leave = false;
    }
    st.detail.ensure(ctx, || social::community_details(gid));
    let Some(d) = st.detail.data.clone() else {
        match &st.detail.error {
            Some(e) => muted(ui, e),
            None => widgets::loading(ui),
        }
        return;
    };
    ui.horizontal(|ui| {
        widgets::image(ui, d.icon.as_deref(), Vec2::splat(110.0), 16);
        ui.vertical(|ui| {
            widgets::heading(ui, &d.name);
            muted(ui, format!("{} members{}", widgets::commas(d.member_count as i64), d.owner.as_ref().map(|o| format!(" · owned by @{o}")).unwrap_or_default()));
            ui.horizontal(|ui| {
                if ui.button("Open on roblox.com").clicked() {
                    let _ = open::that(format!("https://www.roblox.com/communities/{gid}"));
                }
                let mine = st.list.data.as_ref().is_some_and(|l| l.iter().any(|c| c.id == gid)) || true;
                if mine {
                    if st.confirm_leave {
                        if widgets::danger(ui, "Really leave").clicked() {
                            st.leave = Some(Task::spawn(ctx, social::leave_community(gid)));
                        }
                        if ui.button("Stay").clicked() {
                            st.confirm_leave = false;
                        }
                    } else if ui.button("Leave").clicked() {
                        st.confirm_leave = true;
                    }
                }
            });
        });
    });
    if let Some((body, poster, updated)) = &d.shout {
        card(ui, |ui| {
            small(ui, format!("📣 @{poster} · {}", widgets::ago_iso(updated)));
            ui.label(body);
        });
    }
    if !d.description.is_empty() {
        section(ui, "About");
        ui.label(&d.description);
    }
    if !d.games.is_empty() {
        section(ui, "Games");
        let (o, pl) = widgets::game_row(ui, "cgames", &d.games);
        if let Some(g) = o {
            app.open(Route::Game(g.universe_id));
        }
        if let Some(g) = pl {
            app.play(g.place_id, None);
        }
    }
    section(ui, "Recent members");
    ui.horizontal_wrapped(|ui| {
        for m in &d.members {
            ui.vertical(|ui| {
                if widgets::avatar(ui, m.headshot.as_deref(), 48.0).on_hover_text(format!("@{} · {}", m.username, m.role)).clicked() {
                    app.open(Route::Profile(m.user_id));
                }
            });
        }
    });
}
