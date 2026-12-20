//! Communities, like Kuro's: your communities on the left, the open one on
//! the right (funds and payouts if you manage it, shout, games, members).

use crate::app::{App, Route};
use crate::icon_codes as ic;
use crate::rt::{Remote, Task};
use crate::widgets::{self, TileAction, Variant, btn, btn_ex, card, semibold};
use chrono::{DateTime, Local};
use egui::{RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::api::economy::{self, GroupFunds};
use ruvai_core::api::social::{self, Community, CommunityDetails};

#[derive(Default)]
pub struct State {
    list: Remote<Vec<Community>>,
    open: Option<u64>,
    detail: Remote<CommunityDetails>,
    detail_for: u64,
    funds: Remote<Vec<GroupFunds>>,
    leave: Option<Task<()>>,
    error: Option<String>,
    // Payout dialog: (open, confirming, username, amount)
    pay: (bool, bool, String, String),
    paying: Option<Task<String>>,
    pay_msg: Option<(bool, String)>,
    for_account: Option<u64>,
}

fn rbx(n: Option<i64>) -> String {
    n.map(|n| format!("R$ {}", widgets::commas(n))).unwrap_or("—".into())
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui, id: Option<u64>) {
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    st.list.poll();
    st.detail.poll();
    st.funds.poll();
    if st.for_account != app.active_id() {
        *st = State { for_account: app.active_id(), ..Default::default() };
    }
    if let Some(id) = id {
        if st.open.is_none() {
            st.open = Some(id);
        }
    }
    if let Some(t) = &mut st.leave {
        if let Some(r) = t.take() {
            st.leave = None;
            match r {
                Ok(()) => {
                    st.open = None;
                    st.detail.clear();
                    st.detail_for = 0;
                    st.list.clear();
                }
                Err(e) => st.error = Some(e),
            }
        }
    }
    if let Some(t) = &mut st.paying {
        if let Some(r) = t.take() {
            st.paying = None;
            st.pay = Default::default();
            st.pay_msg = Some(match r {
                Ok(m) => (false, m),
                Err(e) => (true, e),
            });
            st.funds.clear();
        }
    }
    let sub = st.list.data.as_ref().map(|l| format!("{} communities", l.len()));
    widgets::page_header(ui, "Communities", sub.as_deref(), |_| {});
    if !super::need_account(app, ui) {
        return;
    }
    st.list.ensure(&ctx, social::communities);
    st.funds.ensure(&ctx, economy::group_funds);
    if st.open.is_none() {
        st.open = st.list.data.as_ref().and_then(|l| l.first()).map(|c| c.id);
    }
    if let Some(open) = st.open {
        if st.detail_for != open {
            st.detail_for = open;
            st.detail.clear();
            st.detail.load(&ctx, social::community_details(open));
        }
    }
    if let Some(e) = st.error.clone().or(st.list.error.clone()).or(st.detail.error.clone()) {
        widgets::notice(ui, e, true);
        ui.add_space(12.0);
    }
    let funds = st.funds.data.clone().unwrap_or_default();
    let manages = |gid: u64| funds.iter().find(|f| f.group_id == gid && f.can_manage).cloned();
    let wide = ui.available_width() >= 900.0;
    let h = (ui.ctx().content_rect().height() - 190.0).max(300.0);
    let mut pick = None;
    let list = |ui: &mut Ui, st: &State, pick: &mut Option<u64>| {
        egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.line)).corner_radius(12).show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical().id_salt("groups").max_height(h).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let w = ui.available_width();
                match &st.list.data {
                    None => {
                        egui::Frame::new().inner_margin(16).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.add(egui::Spinner::new().size(13.0).color(p.mute));
                                ui.label(RichText::new("Loading…").size(12.0).color(p.mute));
                            });
                        });
                    }
                    Some(l) if l.is_empty() => {
                        egui::Frame::new().inner_margin(16).show(ui, |ui| {
                            ui.label(RichText::new("You're not in any communities.").size(12.0).color(p.mute));
                        });
                    }
                    Some(l) => {
                        for g in l {
                            let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 56.0), Sense::click());
                            if st.open == Some(g.id) {
                                ui.painter().rect_filled(r, 0, p.hover);
                            } else if resp.hovered() {
                                ui.painter().rect_filled(r, 0, p.raise);
                            }
                            ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, p.line));
                            let ir = egui::Rect::from_min_size(egui::pos2(r.left() + 12.0, r.center().y - 18.0), Vec2::splat(36.0));
                            ui.painter().rect_filled(ir, 6, p.raise);
                            if let Some(i) = &g.icon {
                                egui::Image::new(i.clone()).corner_radius(6).paint_at(ui, ir);
                            }
                            ui.painter().rect_stroke(ir, 6, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
                            let clip = crate::widgets::trunc(ui.painter(), r.shrink2(Vec2::new(12.0, 0.0)));
                            clip.text(egui::pos2(ir.right() + 12.0, r.center().y - 8.0), egui::Align2::LEFT_CENTER, &g.name, widgets::font_medium(13.0), p.fg);
                            let mut role = g.role.clone();
                            if manages(g.id).is_some() {
                                role += " · funds";
                            }
                            clip.text(egui::pos2(ir.right() + 12.0, r.center().y + 9.0), egui::Align2::LEFT_CENTER, role, widgets::font(11.0), p.mute);
                            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                *pick = Some(g.id);
                            }
                        }
                    }
                }
            });
        });
    };
    let mut go = None;
    let mut picked_game = None;
    let mut leave = None;
    let detail = |ui: &mut Ui, st: &mut State, go: &mut Option<Route>, picked_game: &mut Option<(ruvai_core::api::games::GameCard, TileAction)>, leave: &mut Option<(u64, String)>| {
        let Some(d) = st.detail.data.clone() else {
            if st.open.is_some() && st.detail.error.is_none() {
                ui.add(egui::Spinner::new().size(15.0).color(p.mute));
            }
            return;
        };
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            if d.icon.is_some() {
                let r = widgets::image(ui, d.icon.as_deref(), Vec2::splat(80.0), 8);
                ui.painter().rect_stroke(r.rect, 8, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
            }
            ui.vertical(|ui| {
                ui.add(egui::Label::new(semibold(&d.name, 18.0)).wrap());
                let mut sub = format!("{} members", widgets::num(d.member_count as i64));
                if let Some(o) = &d.owner {
                    sub += &format!(" · owned by @{o}");
                }
                ui.label(RichText::new(sub).size(12.0).color(p.mute));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if btn(ui, Variant::Secondary, Some(ic::EXTERNAL_LINK), "Open on Roblox").clicked() {
                        let _ = open::that(format!("https://www.roblox.com/communities/{}", d.id));
                    }
                    if btn_ex(ui, Variant::Ghost, Some(ic::LOG_OUT), "Leave", st.leave.is_none()).clicked() {
                        *leave = Some((d.id, d.name.clone()));
                    }
                });
            });
        });
        ui.add_space(16.0);
        if let Some(f) = manages(d.id) {
            funds_card(ui, st, &f);
            ui.add_space(16.0);
        }
        if let Some((body, poster, updated)) = &d.shout {
            if !body.trim().is_empty() {
                card(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        widgets::icon(ui, ic::MEGAPHONE, 13.0, p.mute);
                        let date = updated.parse::<DateTime<chrono::Utc>>().map(|d| d.with_timezone(&Local).format("%x").to_string()).unwrap_or_default();
                        ui.label(RichText::new(format!("@{poster} · {date}")).size(12.0).color(p.mute));
                    });
                    ui.add(egui::Label::new(RichText::new(body).size(13.0)).wrap().selectable(true));
                });
                ui.add_space(16.0);
            }
        }
        if !d.description.trim().is_empty() {
            egui::ScrollArea::vertical().id_salt("gdesc").max_height(128.0).show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(d.description.trim()).size(12.0).color(p.dim)).wrap().selectable(true));
            });
            ui.add_space(24.0);
        }
        if let Some(x) = widgets::game_strip(ui, &format!("g-games-{}", d.id), "Experiences", &d.games, |_| {}, None) {
            *picked_game = Some(x);
        }
        if !d.members.is_empty() {
            ui.label(semibold("Recent members", 13.0));
            ui.add_space(8.0);
            let gap = 8.0;
            let w = ui.available_width();
            let cols = ((w + gap) / (180.0 + gap)).floor().max(1.0) as usize;
            let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
            for row in d.members.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for m in row {
                        let (r, resp) = ui.allocate_exact_size(Vec2::new(cw, 48.0), Sense::click());
                        ui.painter().rect_stroke(r, 6, Stroke::new(1.0, if resp.hovered() { p.line_strong } else { p.line }), egui::StrokeKind::Inside);
                        let ar = egui::Rect::from_min_size(egui::pos2(r.left() + 12.0, r.center().y - 16.0), Vec2::splat(32.0));
                        ui.painter().circle_filled(ar.center(), 16.0, p.raise);
                        if let Some(h) = &m.headshot {
                            egui::Image::new(h.clone()).corner_radius(16).paint_at(ui, ar);
                        }
                        let clip = crate::widgets::trunc(ui.painter(), r.shrink(8.0));
                        clip.text(egui::pos2(ar.right() + 12.0, r.center().y - 7.0), egui::Align2::LEFT_CENTER, &m.display_name, widgets::font_medium(12.0), p.fg);
                        clip.text(egui::pos2(ar.right() + 12.0, r.center().y + 8.0), egui::Align2::LEFT_CENTER, &m.role, widgets::font(11.0), p.mute);
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            *go = Some(Route::Profile(m.user_id));
                        }
                    }
                });
                ui.add_space(gap - ui.spacing().item_spacing.y);
            }
        }
    };
    if wide {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            ui.vertical(|ui| {
                ui.set_width(260.0);
                list(ui, st, &mut pick);
            });
            ui.vertical(|ui| detail(ui, st, &mut go, &mut picked_game, &mut leave));
        });
    } else {
        list(ui, st, &mut pick);
        ui.add_space(16.0);
        detail(ui, st, &mut go, &mut picked_game, &mut leave);
    }
    if let Some(id) = pick {
        st.open = Some(id);
        st.pay_msg = None;
    }
    if let Some((id, name)) = leave {
        let c = ctx.clone();
        app.ask(format!("Leave {name}?"), move |app| {
            app.pages.communities.leave = Some(Task::spawn(&c, social::leave_community(id)));
        });
    }
    match picked_game {
        Some((g, TileAction::Play)) => app.play(g.place_id, None),
        Some((g, TileAction::Servers)) => app.drawer.open(g, true),
        Some((g, TileAction::Open)) => app.drawer.open(g, false),
        None => {}
    }
    if let Some(r) = go {
        app.open(r);
    }
    if let Some(f) = st.funds.data.clone().and_then(|l| l.into_iter().find(|f| Some(f.group_id) == st.open)) {
        payout_dialog(st, &ctx, &f);
    }
}

fn funds_card(ui: &mut Ui, st: &mut State, f: &GroupFunds) {
    let p = widgets::pal(ui);
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            widgets::icon(ui, ic::COINS, 14.0, p.fg);
            ui.label(widgets::medium("Community funds", 13.0));
            if f.one_time_payouts {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if btn_ex(ui, Variant::Primary, Some(ic::SEND), "Pay a member", f.funds.unwrap_or(0) > 0).clicked() {
                        st.pay = (true, false, String::new(), String::new());
                    }
                });
            }
        });
        ui.add_space(10.0);
        let items = [("Available", f.funds), ("Pending", f.pending), ("Today", f.revenue[0]), ("This week", f.revenue[1]), ("This month", f.revenue[2])];
        let w = ui.available_width();
        let cols = if w > 560.0 { 5 } else { 2 };
        let cw = (w - 12.0 * (cols as f32 - 1.0)) / cols as f32;
        for row in items.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for (k, v) in row {
                    egui::Frame::new().stroke(Stroke::new(1.0, p.line)).corner_radius(6).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                        ui.set_width(cw - 26.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            widgets::caps(ui, k);
                            ui.label(semibold(rbx(*v), 14.0));
                        });
                    });
                }
            });
            ui.add_space(8.0);
        }
        if !f.one_time_payouts {
            ui.label(RichText::new("Roblox isn't allowing one-time payouts from this community right now.").size(12.0).color(p.mute));
        }
        if let Some((err, m)) = &st.pay_msg {
            ui.add_space(4.0);
            widgets::notice(ui, m.clone(), *err);
        }
    });
}

fn payout_dialog(st: &mut State, ctx: &egui::Context, f: &GroupFunds) {
    if !st.pay.0 {
        return;
    }
    let p = widgets::palette();
    let busy = st.paying.is_some();
    let n: i64 = st.pay.3.parse::<i64>().unwrap_or(0);
    let too_much = f.funds.is_some_and(|a| n > a);
    let mut close = false;
    let open = widgets::modal(ctx, "payout", &format!("Pay from {}", f.name), false, |ui| {
        ui.spacing_mut().item_spacing.y = 12.0;
        if !st.pay.1 {
            widgets::input(ui, &mut st.pay.2, "Member's username", f32::INFINITY);
            widgets::input(ui, &mut st.pay.3, "Amount (R$)", f32::INFINITY);
            st.pay.3.retain(|c| c.is_ascii_digit());
            ui.label(RichText::new(format!("Available: {}. The member must already be in the community.", rbx(f.funds))).size(12.0).color(p.mute));
            if too_much {
                widgets::notice(ui, "That's more than the community has.", true);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if btn_ex(ui, Variant::Primary, None, "Review payout", !st.pay.2.trim().is_empty() && n > 0 && !too_much).clicked() {
                    st.pay.1 = true;
                }
                if widgets::ghost(ui, "Cancel").clicked() {
                    close = true;
                }
            });
        } else {
            let left = f.funds.map(|a| a - n);
            widgets::notice(
                ui,
                format!("Send R$ {} from {} to @{}? Payouts can't be undone. Funds left afterwards: {}.", widgets::commas(n), f.name, st.pay.2.trim(), rbx(left)),
                false,
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let label = if busy { "Sending…".to_string() } else { format!("Send R$ {}", widgets::commas(n)) };
                if btn_ex(ui, Variant::Primary, None, &label, !busy).clicked() {
                    let (gid, name) = (f.group_id, st.pay.2.trim().to_string());
                    st.paying = Some(Task::spawn(ui.ctx(), async move { economy::group_payout(gid, &name, n, n).await }));
                }
                if btn_ex(ui, Variant::Ghost, None, "Back", !busy).clicked() {
                    st.pay.1 = false;
                }
            });
        }
    });
    if (close || !open) && !busy {
        st.pay = Default::default();
    }
}
