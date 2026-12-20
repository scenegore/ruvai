//! Trades, like Kuro's: Inbound / Outbound / Completed / Inactive, a trade's
//! two sides with RAP and value, accept / decline, and a New trade dialog.

use crate::app::App;
use crate::icon_codes as ic;
use crate::rt::{Remote, Task};
use crate::widgets::{self, Variant, btn, btn_ex, card, semibold};
use chrono::{DateTime, Local};
use egui::{RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::api::economy::{self, Collectible, ItemValue, TradeDetails, TradeSide, TradeSummary};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

const KINDS: [&str; 4] = ["Inbound", "Outbound", "Completed", "Inactive"];

#[derive(Clone)]
struct GridItem {
    id: u64,
    name: String,
    rap: i64,
    value: Option<i64>,
    thumbnail: Option<String>,
}

impl GridItem {
    fn worth(&self) -> i64 {
        self.value.filter(|v| *v > 0).unwrap_or(self.rap)
    }
}

#[derive(Default)]
struct NewTrade {
    username: String,
    partner: Remote<(u64, String)>,
    mine: Remote<Vec<Collectible>>,
    theirs: Remote<Vec<Collectible>>,
    theirs_for: u64,
    give: BTreeSet<u64>,
    get: BTreeSet<u64>,
    robux: String,
    confirm: bool,
    send: Option<Task<String>>,
    error: Option<String>,
}

#[derive(Default)]
pub struct State {
    kind: usize,
    list: Remote<Vec<TradeSummary>>,
    open: Option<u64>,
    details: Remote<TradeDetails>,
    details_for: u64,
    values: Remote<Arc<HashMap<u64, ItemValue>>>,
    busy: Option<Task<String>>,
    msg: Option<(bool, String)>,
    new: Option<NewTrade>,
    for_account: Option<u64>,
}

fn date(iso: &str) -> String {
    iso.parse::<DateTime<chrono::Utc>>().map(|d| d.with_timezone(&Local).format("%x").to_string()).unwrap_or_default()
}

fn side_items(s: &TradeSide) -> Vec<GridItem> {
    s.items.iter().map(|i| GridItem { id: i.user_asset_id, name: i.name.clone(), rap: i.rap, value: Some(i.value), thumbnail: i.thumbnail.clone() }).collect()
}

fn coll_items(c: &[Collectible], values: Option<&HashMap<u64, ItemValue>>) -> Vec<GridItem> {
    c.iter()
        .filter(|i| !i.on_hold)
        .map(|i| GridItem {
            id: i.user_asset_id,
            name: i.name.clone(),
            rap: i.rap,
            value: values.and_then(|v| v.get(&i.asset_id)).map(|v| v.value),
            thumbnail: i.thumbnail.clone(),
        })
        .collect()
}

fn worth(items: &[GridItem]) -> i64 {
    items.iter().map(|i| i.worth()).sum()
}

/// Item tiles; with `selected`, clicking toggles (up to 4).
fn grid(ui: &mut Ui, items: &[GridItem], mut selected: Option<&mut BTreeSet<u64>>) {
    let p = widgets::pal(ui);
    if items.is_empty() {
        ui.label(RichText::new("No items.").size(12.0).color(p.mute));
        return;
    }
    let gap = 8.0;
    let w = ui.available_width();
    let cols = ((w + gap) / (92.0 + gap)).floor().max(1.0) as usize;
    let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
    for row in items.chunks(cols) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for i in row {
                let extra = if i.value.is_some_and(|v| v > 0 && v != i.rap) { 14.0 } else { 0.0 };
                let (r, resp) = ui.allocate_exact_size(Vec2::new(cw, cw + 36.0 + extra), if selected.is_some() { Sense::click() } else { Sense::hover() });
                let on = selected.as_ref().is_some_and(|s| s.contains(&i.id));
                let img = egui::Rect::from_min_size(r.min, Vec2::splat(cw));
                ui.painter().rect_filled(img, egui::CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 }, p.raise);
                if let Some(t) = &i.thumbnail {
                    egui::Image::new(t.clone()).paint_at(ui, img.shrink(4.0));
                }
                let stroke = if on { p.fg } else if selected.is_some() && resp.hovered() { p.line_strong } else { p.line };
                ui.painter().rect_stroke(r, 6, Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
                let clip = crate::widgets::trunc(ui.painter(), r.shrink(6.0));
                clip.text(egui::pos2(r.left() + 6.0, img.bottom() + 10.0), egui::Align2::LEFT_CENTER, &i.name, widgets::font(11.0), p.fg);
                clip.text(egui::pos2(r.left() + 6.0, img.bottom() + 25.0), egui::Align2::LEFT_CENTER, format!("RAP {}", widgets::commas(i.rap)), widgets::font(10.0), p.mute);
                if extra > 0.0 {
                    clip.text(egui::pos2(r.left() + 6.0, img.bottom() + 39.0), egui::Align2::LEFT_CENTER, format!("Val {}", widgets::commas(i.value.unwrap_or(0))), widgets::font(10.0), p.dim);
                }
                let resp = resp.on_hover_text(&i.name);
                if let Some(s) = selected.as_deref_mut() {
                    if resp.clicked() {
                        if !s.remove(&i.id) && s.len() < 4 {
                            s.insert(i.id);
                        }
                    }
                }
            }
        });
        ui.add_space(gap - ui.spacing().item_spacing.y);
    }
}

fn side(ui: &mut Ui, title: &str, s: &TradeSide) {
    let p = widgets::pal(ui);
    let items = side_items(s);
    ui.horizontal(|ui| {
        ui.label(semibold(title, 12.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut t = format!("RAP {} · Value {}", widgets::commas(s.rap()), widgets::commas(worth(&items)));
            if s.robux > 0 {
                t += &format!(" + R$ {}", widgets::commas(s.robux));
            }
            ui.label(RichText::new(t).size(12.0).color(p.mute));
        });
    });
    ui.add_space(6.0);
    grid(ui, &items, None);
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    st.list.poll();
    st.details.poll();
    st.values.poll();
    if st.for_account != app.active_id() {
        *st = State { for_account: app.active_id(), ..Default::default() };
    }
    if let Some(t) = &mut st.busy {
        if let Some(r) = t.take() {
            st.busy = None;
            match r {
                Ok(m) => {
                    st.msg = Some((false, m));
                    st.open = None;
                    st.list.clear();
                }
                Err(e) => st.msg = Some((true, e)),
            }
        }
    }
    let mut new = false;
    widgets::page_header(ui, "Trades", None, |ui| {
        new = btn(ui, Variant::Primary, Some(ic::PLUS), "New trade").clicked();
    });
    if !super::need_account(app, ui) {
        return;
    }
    if new {
        st.new = Some(NewTrade { robux: "0".into(), ..Default::default() });
    }
    let kind = KINDS[st.kind];
    st.list.ensure(&ctx, || economy::trades(kind));
    st.values.ensure(&ctx, economy::item_values);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (i, k) in KINDS.iter().enumerate() {
            if widgets::tab_button(ui, k, None, st.kind == i).clicked() && st.kind != i {
                st.kind = i;
                st.open = None;
                st.list.clear();
            }
        }
    });
    ui.add_space(12.0);
    if let Some((err, m)) = &st.msg {
        widgets::notice(ui, m.clone(), *err);
        ui.add_space(12.0);
    }
    if let Some(e) = st.list.error.clone().or(st.details.error.clone()) {
        widgets::notice(ui, e, true);
        ui.add_space(12.0);
    }
    if let Some(id) = st.open {
        if st.details_for != id {
            st.details_for = id;
            st.details.clear();
            st.details.load(&ctx, economy::trade_details(id));
        }
    }
    let wide = ui.available_width() >= 900.0;
    let h = (ui.ctx().content_rect().height() - 230.0).max(300.0);
    let mut pick = None;
    let list = |ui: &mut Ui, st: &State, pick: &mut Option<u64>| {
        egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.line)).corner_radius(12).show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical().id_salt("trades").max_height(h).show(ui, |ui| {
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
                            ui.label(RichText::new(format!("No {} trades.", kind.to_lowercase())).size(12.0).color(p.mute));
                        });
                    }
                    Some(l) => {
                        for t in l {
                            let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 52.0), Sense::click());
                            if st.open == Some(t.id) {
                                ui.painter().rect_filled(r, 0, p.hover);
                            } else if resp.hovered() {
                                ui.painter().rect_filled(r, 0, p.raise);
                            }
                            ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, p.line));
                            let ar = egui::Rect::from_min_size(egui::pos2(r.left() + 12.0, r.center().y - 16.0), Vec2::splat(32.0));
                            ui.painter().circle_filled(ar.center(), 16.0, p.raise);
                            if let Some(hs) = &t.partner_headshot {
                                egui::Image::new(hs.clone()).corner_radius(16).paint_at(ui, ar);
                            }
                            let clip = crate::widgets::trunc(ui.painter(), r.shrink2(Vec2::new(12.0, 0.0)));
                            clip.text(egui::pos2(ar.right() + 12.0, r.center().y - 8.0), egui::Align2::LEFT_CENTER, &t.partner_name, widgets::font_medium(13.0), p.fg);
                            clip.text(egui::pos2(ar.right() + 12.0, r.center().y + 9.0), egui::Align2::LEFT_CENTER, format!("{} · {}", t.status, date(&t.created)), widgets::font(11.0), p.mute);
                            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                *pick = Some(t.id);
                            }
                        }
                    }
                }
            });
        });
    };
    let mut act: Option<(&str, u64, String)> = None;
    let detail = |ui: &mut Ui, st: &State, act: &mut Option<(&str, u64, String)>| {
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            let Some(_) = st.open else {
                ui.label(RichText::new("Pick a trade.").size(13.0).color(p.mute));
                return;
            };
            let Some(d) = &st.details.data else {
                ui.add(egui::Spinner::new().size(15.0).color(p.mute));
                return;
            };
            side(ui, "You give", &d.mine);
            ui.add_space(20.0);
            side(ui, &format!("You get from @{}", d.theirs.username), &d.theirs);
            ui.add_space(20.0);
            let diff = worth(&side_items(&d.theirs)) - worth(&side_items(&d.mine));
            egui::Frame::new().stroke(Stroke::new(1.0, p.line)).corner_radius(6).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let t = match diff {
                        0 => "Even trade by value.".to_string(),
                        d if d > 0 => format!("You gain {} in value.", widgets::commas(d)),
                        d => format!("You lose {} in value.", widgets::commas(-d)),
                    };
                    ui.label(RichText::new(t).size(12.0));
                    ui.label(RichText::new("Values from Rolimons.").size(12.0).color(p.mute));
                });
            });
            ui.add_space(20.0);
            let busy = st.busy.is_some();
            if d.status == "Open" {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if kind == "Inbound" {
                        if btn_ex(ui, Variant::Primary, Some(ic::CHECK), "Accept", !busy).clicked() {
                            *act = Some(("accept", d.id, d.theirs.username.clone()));
                        }
                        if btn_ex(ui, Variant::Secondary, Some(ic::X), "Decline", !busy).clicked() {
                            *act = Some(("decline", d.id, d.theirs.username.clone()));
                        }
                    } else if kind == "Outbound" && btn_ex(ui, Variant::Secondary, Some(ic::X), "Cancel trade", !busy).clicked() {
                        *act = Some(("decline", d.id, d.theirs.username.clone()));
                    }
                });
            }
        });
    };
    if wide {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            ui.vertical(|ui| {
                ui.set_width(280.0);
                list(ui, st, &mut pick);
            });
            ui.vertical(|ui| detail(ui, st, &mut act));
        });
    } else {
        list(ui, st, &mut pick);
        ui.add_space(16.0);
        detail(ui, st, &mut act);
    }
    if let Some(id) = pick {
        st.open = Some(id);
    }
    if let Some((action, id, who)) = act {
        let verb = if action == "accept" { "Accept" } else { "Decline" };
        let c = ctx.clone();
        app.ask(format!("{verb} this trade with @{who}?"), move |app| {
            let done = if action == "accept" { "Trade accepted." } else { "Trade declined." };
            app.pages.trades.busy = Some(Task::spawn(&c, async move {
                economy::trade_action(id, action).await?;
                Ok(done.to_string())
            }));
        });
    }
    new_trade(st, &ctx);
}

fn new_trade(st: &mut State, ctx: &egui::Context) {
    let values = st.values.data.clone();
    let Some(n) = &mut st.new else { return };
    n.partner.poll();
    n.mine.poll();
    n.theirs.poll();
    n.mine.ensure(ctx, || economy::collectibles(None));
    if let Some((uid, _)) = n.partner.data.clone() {
        if n.theirs_for != uid {
            n.theirs_for = uid;
            n.theirs.load(ctx, economy::collectibles(Some(uid)));
        }
    }
    let mut sent = None;
    if let Some(t) = &mut n.send {
        if let Some(r) = t.take() {
            n.send = None;
            match r {
                Ok(m) => sent = Some(m),
                Err(e) => {
                    n.error = Some(e);
                    n.confirm = false;
                }
            }
        }
    }
    if let Some(m) = sent {
        st.new = None;
        st.msg = Some((false, m));
        if st.kind == 1 {
            st.list.clear();
        }
        return;
    }
    let p = widgets::palette();
    let busy = n.send.is_some();
    let mut close = false;
    let vals = values.as_deref();
    let open = widgets::modal(ctx, "new-trade", "New trade", true, |ui| {
        ui.spacing_mut().item_spacing.y = 12.0;
        egui::ScrollArea::vertical().max_height(ui.ctx().content_rect().height() * 0.6).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 12.0;
            match n.partner.data.clone() {
                None => {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let w = ui.available_width() - 70.0;
                        let r = widgets::input(ui, &mut n.username, "Their username", w);
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        if (btn_ex(ui, Variant::Secondary, None, "Find", !n.username.trim().is_empty() && !n.partner.loading()).clicked() || enter) && !n.username.trim().is_empty() {
                            n.error = None;
                            let name = n.username.trim().to_string();
                            n.partner.load(ui.ctx(), async move {
                                let u = ruvai_core::api::lookup_user(&name).await?;
                                Ok((u.user_id, u.username))
                            });
                        }
                    });
                    if let Some(e) = &n.partner.error {
                        n.error = Some(e.clone());
                    }
                }
                Some((_, uname)) => {
                    ui.label(RichText::new("Up to 4 items per side.").size(12.0).color(p.mute));
                    ui.vertical(|ui| {
                        ui.label(semibold("You give", 12.0));
                        match &n.mine.data {
                            None => {
                                ui.add(egui::Spinner::new().size(13.0).color(p.mute));
                            }
                            Some(m) => grid(ui, &coll_items(m, vals), Some(&mut n.give)),
                        }
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Plus Robux").size(12.0).color(p.mute));
                            widgets::input(ui, &mut n.robux, "0", 112.0);
                            n.robux.retain(|c| c.is_ascii_digit());
                        });
                    });
                    ui.vertical(|ui| {
                        ui.label(semibold(format!("You get from @{uname}"), 12.0));
                        match &n.theirs.data {
                            None => match &n.theirs.error {
                                Some(e) => widgets::notice(ui, e.clone(), true),
                                None => {
                                    ui.add(egui::Spinner::new().size(13.0).color(p.mute));
                                }
                            },
                            Some(t) => grid(ui, &coll_items(t, vals), Some(&mut n.get)),
                        }
                    });
                }
            }
        });
        if let Some(e) = &n.error {
            widgets::notice(ui, e.clone(), true);
        }
        let partner = n.partner.data.clone();
        if let (true, Some((_, uname))) = (n.confirm, &partner) {
            let give: Vec<GridItem> = coll_items(n.mine.data.as_deref().unwrap_or(&[]), vals).into_iter().filter(|i| n.give.contains(&i.id)).collect();
            let get: Vec<GridItem> = coll_items(n.theirs.data.as_deref().unwrap_or(&[]), vals).into_iter().filter(|i| n.get.contains(&i.id)).collect();
            let rb: i64 = n.robux.parse::<i64>().unwrap_or(0);
            let plus = if rb > 0 { format!(" + R$ {}", widgets::commas(rb)) } else { String::new() };
            widgets::notice(
                ui,
                format!(
                    "Send @{uname} a trade: you give {} item(s) (value {}){plus} for {} item(s) (value {})? Roblox takes a 30% fee on Robux in trades.",
                    give.len(),
                    widgets::commas(worth(&give)),
                    get.len(),
                    widgets::commas(worth(&get))
                ),
                false,
            );
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some((uid, uname)) = &partner {
                let label = if busy {
                    "Sending…"
                } else if n.confirm {
                    "Confirm and send"
                } else {
                    "Review trade"
                };
                if btn_ex(ui, Variant::Primary, None, label, !busy && (!n.give.is_empty() || !n.get.is_empty())).clicked() {
                    if !n.confirm {
                        n.confirm = true;
                    } else {
                        let (uid, uname) = (*uid, uname.clone());
                        let give: Vec<u64> = n.give.iter().copied().collect();
                        let get: Vec<u64> = n.get.iter().copied().collect();
                        let rb: i64 = n.robux.parse::<i64>().unwrap_or(0);
                        n.send = Some(Task::spawn(ui.ctx(), async move {
                            economy::send_trade(uid, &give, &get, rb).await?;
                            Ok(format!("Trade sent to @{uname}."))
                        }));
                    }
                }
            }
            if btn_ex(ui, Variant::Ghost, None, "Cancel", !busy).clicked() {
                close = true;
            }
        });
    });
    if (close || !open) && !busy {
        st.new = None;
    }
}
