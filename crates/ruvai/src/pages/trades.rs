use crate::app::{App, Route};
use crate::rt::{Remote, Task};
use crate::widgets::{self, card, muted, section, small};
use egui::{Color32, RichText, Ui, Vec2};
use ruvai_core::api::economy::{self, Collectible, TradeDetails, TradeSide, TradeSummary};

const TABS: [&str; 4] = ["Inbound", "Outbound", "Completed", "Inactive"];

#[derive(Default)]
pub struct State {
    tab: usize,
    list: Remote<Vec<TradeSummary>>,
    open: Option<u64>,
    details: Remote<TradeDetails>,
    action: Option<Task<()>>,
    confirm: Option<(u64, &'static str)>,
    compose: Option<Compose>,
}

struct Compose {
    partner_id: u64,
    partner_name: String,
    mine: Remote<Vec<Collectible>>,
    theirs: Remote<Vec<Collectible>>,
    give: Vec<u64>,
    get: Vec<u64>,
    robux: i64,
    sending: Option<Task<u64>>,
}

impl State {
    pub fn compose_with(&mut self, partner_id: u64, partner_name: String) {
        self.compose = Some(Compose {
            partner_id,
            partner_name,
            mine: Remote::default(),
            theirs: Remote::default(),
            give: vec![],
            get: vec![],
            robux: 0,
            sending: None,
        });
    }
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    st.list.poll();
    st.details.poll();
    if let Some(t) = &mut st.action {
        if let Some(r) = t.take() {
            st.action = None;
            match r {
                Ok(()) => app.toast("success", "Trade updated", ""),
                Err(e) => app.toast("error", "Trade", e),
            }
            st.open = None;
            let k = TABS[st.tab];
            st.list.load(&ctx, economy::trades(k));
        }
    }
    widgets::heading(ui, "Trades");
    if !super::need_account(app, ui) {
        return;
    }
    if st.compose.is_some() {
        compose(app, st, ui, &ctx);
        return;
    }
    let kind = TABS[st.tab];
    st.list.ensure(&ctx, || economy::trades(kind));
    ui.horizontal(|ui| {
        for (i, t) in TABS.iter().enumerate() {
            if ui.selectable_label(st.tab == i, *t).clicked() && st.tab != i {
                st.tab = i;
                st.open = None;
                st.list.clear();
            }
        }
    });
    let Some(list) = st.list.data.clone() else {
        match &st.list.error {
            Some(e) => muted(ui, e),
            None => widgets::loading(ui),
        }
        return;
    };
    if list.is_empty() {
        widgets::empty(ui, "No trades here.");
    }
    for t in list {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                widgets::avatar(ui, t.partner_headshot.as_deref(), 36.0);
                if ui.link(RichText::new(&t.partner_name).strong()).clicked() {
                    app.open(Route::Profile(t.partner_id));
                }
                muted(ui, format!("@{} · {} · {}", t.partner_username, t.status, widgets::ago_iso(&t.created)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let open = st.open == Some(t.id);
                    if ui.button(if open { "Hide" } else { "View" }).clicked() {
                        st.open = if open { None } else { Some(t.id) };
                        if !open {
                            let id = t.id;
                            st.details.clear();
                            st.details.load(&ctx, economy::trade_details(id));
                        }
                    }
                    if ui.button("Counter").on_hover_text("Start a new trade with them").clicked() {
                        st.compose_with(t.partner_id, t.partner_username.clone());
                    }
                });
            });
            if st.open == Some(t.id) {
                ui.separator();
                match &st.details.data {
                    Some(d) => {
                        ui.columns(2, |cols| {
                            side(&mut cols[0], "You give", &d.mine);
                            side(&mut cols[1], "You get", &d.theirs);
                        });
                        let diff = d.theirs.value() + d.theirs.robux - d.mine.value() - d.mine.robux;
                        let color = if diff >= 0 { Color32::from_rgb(80, 200, 120) } else { Color32::from_rgb(255, 110, 110) };
                        ui.label(RichText::new(format!("Value difference: {}{}", if diff >= 0 { "+" } else { "" }, widgets::commas(diff))).color(color).strong());
                        if t.is_active && TABS[st.tab] == "Inbound" {
                            ui.horizontal(|ui| match st.confirm {
                                Some((id, what)) if id == t.id => {
                                    ui.label(format!("{} this trade?", if what == "accept" { "Accept" } else { "Decline" }));
                                    if widgets::primary(ui, "Yes").clicked() {
                                        st.action = Some(Task::spawn(&ctx, economy::trade_action(t.id, what)));
                                        st.confirm = None;
                                    }
                                    if ui.button("No").clicked() {
                                        st.confirm = None;
                                    }
                                }
                                _ => {
                                    if widgets::primary(ui, "Accept").clicked() {
                                        st.confirm = Some((t.id, "accept"));
                                    }
                                    if ui.button("Decline").clicked() {
                                        st.confirm = Some((t.id, "decline"));
                                    }
                                }
                            });
                        } else if t.is_active && TABS[st.tab] == "Outbound" && ui.button("Cancel trade").clicked() {
                            st.action = Some(Task::spawn(&ctx, economy::trade_action(t.id, "decline")));
                        }
                    }
                    None => widgets::loading(ui),
                }
            }
        });
    }
}

fn side(ui: &mut Ui, title: &str, s: &TradeSide) {
    ui.label(RichText::new(title).strong());
    for i in &s.items {
        ui.horizontal(|ui| {
            widgets::image(ui, i.thumbnail.as_deref(), Vec2::splat(36.0), 6);
            ui.vertical(|ui| {
                ui.label(&i.name);
                small(ui, format!("RAP {} · value {}{}", widgets::commas(i.rap), widgets::commas(i.value), i.serial.map(|n| format!(" · #{n}")).unwrap_or_default()));
            });
        });
    }
    if s.robux > 0 {
        ui.label(format!("+ {}", widgets::robux(s.robux)));
    }
    small(ui, format!("Total RAP {} · value {}", widgets::commas(s.rap()), widgets::commas(s.value())));
}

fn compose(app: &mut App, st: &mut State, ui: &mut Ui, ctx: &egui::Context) {
    let c = st.compose.as_mut().unwrap();
    c.mine.poll();
    c.theirs.poll();
    if let Some(t) = &mut c.sending {
        if let Some(r) = t.take() {
            c.sending = None;
            match r {
                Ok(id) => {
                    app.toast("success", "Trade sent", format!("Trade #{id}"));
                    st.compose = None;
                    return;
                }
                Err(e) => app.toast("error", "Trade not sent", e),
            }
        }
    }
    let pid = c.partner_id;
    c.mine.ensure(ctx, || economy::collectibles(None));
    c.theirs.ensure(ctx, || economy::collectibles(Some(pid)));
    let title = format!("New trade with @{}", c.partner_name);
    let mut cancel = false;
    ui.horizontal(|ui| {
        section(ui, &title);
        cancel = ui.button("Cancel").clicked();
    });
    if cancel {
        st.compose = None;
    }
    let Some(c) = st.compose.as_mut() else { return };
    let pick = |ui: &mut Ui, title: &str, list: &Remote<Vec<Collectible>>, chosen: &mut Vec<u64>| {
        ui.label(RichText::new(title).strong());
        match (&list.data, &list.error) {
            (Some(items), _) => {
                egui::ScrollArea::vertical().id_salt(title).max_height(380.0).show(ui, |ui| {
                    for i in items.iter().filter(|i| !i.on_hold) {
                        let mut on = chosen.contains(&i.user_asset_id);
                        ui.horizontal(|ui| {
                            if ui.checkbox(&mut on, "").changed() {
                                if on && chosen.len() < 4 {
                                    chosen.push(i.user_asset_id);
                                } else {
                                    chosen.retain(|x| *x != i.user_asset_id);
                                }
                            }
                            widgets::image(ui, i.thumbnail.as_deref(), Vec2::splat(32.0), 6);
                            ui.label(&i.name);
                            small(ui, format!("RAP {}", widgets::commas(i.rap)));
                        });
                    }
                    if items.is_empty() {
                        muted(ui, "No tradable items.");
                    }
                });
            }
            (_, Some(e)) => muted(ui, e),
            _ => widgets::loading(ui),
        }
    };
    ui.columns(2, |cols| {
        pick(&mut cols[0], "You give (up to 4)", &c.mine, &mut c.give);
        pick(&mut cols[1], "You get (up to 4)", &c.theirs, &mut c.get);
    });
    ui.horizontal(|ui| {
        ui.label("Add Robux");
        ui.add(egui::DragValue::new(&mut c.robux).range(0..=1_000_000));
        let ok = (!c.give.is_empty() || c.robux > 0) && !c.get.is_empty() && c.sending.is_none();
        if ui.add_enabled(ok, egui::Button::new(RichText::new("Send trade").strong())).clicked() {
            let (give, get, robux) = (c.give.clone(), c.get.clone(), c.robux);
            c.sending = Some(Task::spawn(ctx, async move { economy::send_trade(pid, &give, &get, robux).await }));
        }
    });
}
