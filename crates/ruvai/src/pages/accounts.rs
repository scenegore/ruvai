//! Accounts, like Kuro's: Quick Login / Cookie, online status, every
//! account's health at a glance, and the saved accounts list.

use crate::app::{App, Route};
use crate::icon_codes as ic;
use crate::rt::{Remote, Task};
use crate::widgets::{self, Variant, btn, btn_ex, card, medium, semibold};
use egui::{RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::accounts::{ACCOUNTS, Account};
use ruvai_core::api::{self, Thumb, economy::AccountHealth, social};
use ruvai_core::auth::{self, QuickLogin, QuickLoginStatus};
use ruvai_core::instances::LaunchRequest;
use std::collections::HashMap;

const STATUS_LABELS: [(&str, &str); 6] = [
    ("AllUsers", "Everyone"),
    ("FriendsFollowingAndFollowers", "Friends, following & followers"),
    ("FriendsAndFollowing", "Friends & following"),
    ("Friends", "Friends only"),
    ("TrustedFriends", "Trusted friends only"),
    ("NoOne", "No one (appear offline)"),
];

fn status_label(v: &str) -> String {
    STATUS_LABELS.iter().find(|x| x.0 == v).map(|x| x.1.to_string()).unwrap_or_else(|| v.to_string())
}

enum Quick {
    Starting(Task<QuickLogin>),
    Code { q: QuickLogin, linked: Option<String>, poll: Option<Task<QuickLoginStatus>>, last: f64, copied: f64 },
    Redeeming(Task<(Account, bool)>),
    Done(String, bool),
    Ended(String),
    Error(String),
}

#[derive(Default)]
pub struct State {
    heads: Remote<HashMap<u64, String>>,
    heads_for: Vec<u64>,
    quick: Option<Quick>,
    cookie_open: bool,
    cookie: String,
    busy: Option<Task<String>>,
    msg: Option<(bool, String)>,
    status: Remote<(String, Vec<String>)>,
    status_for: Option<u64>,
    status_set: Option<Task<String>>,
    status_msg: Option<(bool, String)>,
    health: HashMap<u64, AccountHealth>,
    health_task: Option<Task<Vec<Result<AccountHealth, (u64, String)>>>>,
    failed: Vec<u64>,
    editing: Option<(u64, String, String)>,
}

impl State {
    /// Open the Quick Login dialog (also used from Home's welcome card).
    pub fn start_quick(&mut self, ctx: &egui::Context) {
        self.quick = Some(Quick::Starting(Task::spawn(ctx, auth::quick_login_create())));
    }

    /// Open the "Sign in with a cookie" dialog.
    pub fn open_cookie(&mut self) {
        self.cookie_open = true;
    }

    /// The last result of adding an account (for pages that host the dialogs).
    pub fn message(&self) -> Option<(bool, String)> {
        self.msg.clone()
    }
}

/// Quick Login / cookie dialogs and their background work, for pages other
/// than Accounts that let you sign in (onboarding).
pub fn dialogs(app: &mut App, st: &mut State, ctx: &egui::Context) {
    poll(app, st, ctx);
    quick_dialog(app, st, ctx);
    cookie_dialog(st, ctx);
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    st.heads.poll();
    st.status.poll();
    poll(app, st, &ctx);
    let ids: Vec<u64> = app.accounts.iter().map(|a| a.user_id).collect();
    if ids != st.heads_for {
        st.heads_for = ids.clone();
        st.heads.load(&ctx, async move { Ok(api::thumbnails(Thumb::Headshot, &ids, "150x150").await) });
    }
    let mut quick = false;
    let mut cookie = false;
    widgets::page_header(ui, "Accounts", Some("Stored encrypted on this device. Ruvai never sends your cookies anywhere except Roblox."), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        cookie = btn(ui, Variant::Secondary, Some(ic::KEY_ROUND), "Cookie").clicked();
        quick = btn(ui, Variant::Primary, Some(ic::QR_CODE), "Quick Login").clicked();
    });
    if quick {
        st.start_quick(&ctx);
    }
    if cookie {
        st.cookie_open = true;
    }
    if ruvai_core::vault::key_source() == ruvai_core::vault::KeySource::File {
        widgets::notice(ui, "No system key store was found, so the account key is kept in a private file in Ruvai's data folder.", false);
        ui.add_space(12.0);
    }
    if let Some((err, m)) = &st.msg {
        widgets::notice(ui, m.clone(), *err);
        ui.add_space(16.0);
    }
    if app.accounts.is_empty() {
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.add_space(48.0);
                ui.label(medium("No accounts yet", 15.0));
                ui.add_space(4.0);
                ui.set_max_width(400.0);
                ui.add(egui::Label::new(RichText::new("Quick Login is the easiest: Ruvai shows a code, you approve it on your phone, and you're in. No password typed here.").size(13.0).color(p.dim)).wrap());
                ui.add_space(20.0);
                if btn(ui, Variant::Primary, Some(ic::QR_CODE), "Start Quick Login").clicked() {
                    st.start_quick(&ctx);
                }
                ui.add_space(48.0);
            });
        });
    } else {
        online_status(app, st, ui);
        ui.add_space(16.0);
        health_card(app, st, ui);
        ui.add_space(16.0);
        list(app, st, ui);
    }
    quick_dialog(app, st, &ctx);
    cookie_dialog(st, &ctx);
}

fn poll(app: &mut App, st: &mut State, ctx: &egui::Context) {
    if let Some(t) = &mut st.busy {
        if let Some(r) = t.take() {
            st.busy = None;
            st.msg = Some(match r {
                Ok(m) => (false, m),
                Err(e) => (true, e),
            });
            app.refresh_accounts();
            if app.active_id().is_none() {
                if let Some(a) = app.accounts.first().map(|a| a.user_id) {
                    app.set_active(a);
                }
            }
        }
    }
    if let Some(t) = &mut st.status_set {
        if let Some(r) = t.take() {
            st.status_set = None;
            st.status_msg = Some(match r {
                Ok(m) => (false, m),
                Err(e) => (true, e),
            });
            st.status.clear();
        }
    }
    if let Some(t) = &mut st.health_task {
        if let Some(r) = t.take() {
            st.health_task = None;
            if let Ok(list) = r {
                for x in list {
                    match x {
                        Ok(h) => {
                            st.health.insert(h.user_id, h);
                        }
                        Err((id, _)) => st.failed.push(id),
                    }
                }
            }
        }
    }
    // Quick Login state machine.
    let now = ctx.input(|i| i.time);
    let next = match &mut st.quick {
        Some(Quick::Starting(t)) => t.take().map(|r| match r {
            Ok(q) => Quick::Code { q, linked: None, poll: None, last: now, copied: 0.0 },
            Err(e) => Quick::Error(e),
        }),
        Some(Quick::Code { q, linked, poll, last, .. }) => {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
            let mut out = None;
            if let Some(t) = poll {
                if let Some(r) = t.take() {
                    *poll = None;
                    match r {
                        Ok(QuickLoginStatus::Validated) => {
                            let q = q.clone();
                            out = Some(Quick::Redeeming(Task::spawn(ctx, async move {
                                let cookie = auth::quick_login_redeem(&q).await?;
                                auth::add_account(&cookie).await
                            })));
                        }
                        Ok(QuickLoginStatus::Linked(name)) => *linked = Some(name.unwrap_or_default()),
                        Ok(QuickLoginStatus::Cancelled) => out = Some(Quick::Ended("The sign-in was cancelled on the other device.".into())),
                        Ok(QuickLoginStatus::Expired) => out = Some(Quick::Ended("This code expired.".into())),
                        Ok(QuickLoginStatus::Pending) => {}
                        Err(e) => out = Some(Quick::Error(e)),
                    }
                }
            } else if now - *last > 2.5 {
                *last = now;
                let q = q.clone();
                *poll = Some(Task::spawn(ctx, async move { auth::quick_login_status(&q).await }));
            }
            out
        }
        Some(Quick::Redeeming(t)) => t.take().map(|r| match r {
            Ok((a, existed)) => Quick::Done(a.username.clone(), existed),
            Err(e) => Quick::Error(e),
        }),
        _ => None,
    };
    if let Some(n) = next {
        if let Quick::Done(..) = n {
            app.refresh_accounts();
            if app.active_id().is_none() {
                if let Some(a) = app.accounts.first().map(|a| a.user_id) {
                    app.set_active(a);
                }
            }
        }
        st.quick = Some(n);
    }
}

fn quick_dialog(app: &mut App, st: &mut State, ctx: &egui::Context) {
    let Some(q) = &mut st.quick else { return };
    let p = widgets::palette();
    let mut close = false;
    let mut restart = false;
    let now = ctx.input(|i| i.time);
    let open = widgets::modal(ctx, "quick-login", "Quick Login", false, |ui| {
        ui.spacing_mut().item_spacing.y = 16.0;
        match q {
            Quick::Starting(_) | Quick::Redeeming(_) => {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(15.0).color(p.dim));
                    ui.label(RichText::new(if matches!(q, Quick::Starting(_)) { "Getting a code from Roblox…" } else { "Signing in…" }).size(13.0).color(p.dim));
                });
            }
            Quick::Code { q, linked, copied, .. } => {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let t = |s: &str, fg: bool| RichText::new(s).size(13.0).color(if fg { p.fg } else { p.dim });
                    ui.label(t("On a phone or browser that's already signed in, open ", false));
                    ui.label(t("Settings › Quick Log In", true));
                    ui.label(t(" or go to ", false));
                    if ui.add(egui::Label::new(t("roblox.com/crossdevicelogin", true).underline()).sense(Sense::click())).clicked() {
                        let _ = open::that("https://www.roblox.com/crossdevicelogin");
                    }
                    ui.label(t(" and enter this code.", false));
                });
                let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 76.0), Sense::click());
                ui.painter().rect(r, 8, p.ink, Stroke::new(1.0, if resp.hovered() { p.fg } else { p.line_strong }), egui::StrokeKind::Inside);
                let mut job = egui::text::LayoutJob::default();
                job.append(&q.code, 0.0, egui::text::TextFormat { font_id: egui::FontId::monospace(30.0), color: p.fg, extra_letter_spacing: 9.0, ..Default::default() });
                let g = ui.painter().layout_job(job);
                let total = g.size().x + 28.0;
                let start = r.center().x - total / 2.0;
                ui.painter().galley(egui::pos2(start, r.center().y - g.size().y / 2.0), g.clone(), p.fg);
                let icon = if now - *copied < 1.5 { ic::CHECK } else { ic::COPY };
                ui.painter().text(egui::pos2(start + g.size().x + 20.0, r.center().y), egui::Align2::CENTER_CENTER, icon, widgets::font_icon(16.0), if resp.hovered() { p.fg } else { p.mute });
                if resp.on_hover_text("Copy code").clicked() {
                    ui.ctx().copy_text(q.code.clone());
                    *copied = now;
                }
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0).color(p.dim));
                    let t = match linked {
                        Some(n) if !n.is_empty() => format!("Code entered by {n}. Confirm it on that device."),
                        Some(_) => "Code entered. Confirm it on that device.".into(),
                        None => "Waiting for the code to be entered…".into(),
                    };
                    ui.label(RichText::new(t).size(13.0).color(p.dim));
                });
            }
            Quick::Done(name, existed) => {
                widgets::notice(ui, format!("{}@{name}.", if *existed { "Signed in again as " } else { "Added " }), false);
            }
            Quick::Ended(m) => widgets::notice(ui, m.clone(), false),
            Quick::Error(m) => widgets::notice(ui, m.clone(), true),
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let done = matches!(q, Quick::Done(..));
            if btn(ui, if done { Variant::Primary } else { Variant::Ghost }, None, if done { "Done" } else { "Cancel" }).clicked() {
                close = true;
            }
            if matches!(q, Quick::Ended(_) | Quick::Error(_)) && btn(ui, Variant::Secondary, None, "Get a new code").clicked() {
                restart = true;
            }
        });
    });
    if restart {
        st.start_quick(ctx);
    } else if close || !open {
        st.quick = None;
    }
    let _ = app;
}

fn cookie_dialog(st: &mut State, ctx: &egui::Context) {
    if !st.cookie_open {
        return;
    }
    let p = widgets::palette();
    let mut close = false;
    let open = widgets::modal(ctx, "cookie", "Add with cookie", false, |ui| {
        ui.add(egui::Label::new(RichText::new("Paste a .ROBLOSECURITY value. Only paste cookies for accounts you own — anyone with it can use the account.").size(13.0).color(p.dim)).wrap());
        ui.add_space(12.0);
        ui.add(
            egui::TextEdit::singleline(&mut st.cookie)
                .password(true)
                .hint_text(RichText::new("_|WARNING:-DO-NOT-SHARE-THIS…").color(p.mute))
                .desired_width(f32::INFINITY)
                .margin(egui::Margin::symmetric(10, 7)),
        );
        ui.add_space(20.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if btn_ex(ui, Variant::Primary, None, "Add account", !st.cookie.trim().is_empty() && st.busy.is_none()).clicked() {
                let c = std::mem::take(&mut st.cookie);
                st.msg = None;
                st.busy = Some(Task::spawn(ui.ctx(), async move {
                    let (a, existed) = auth::add_account(c.trim()).await?;
                    Ok(if existed { format!("Updated @{}.", a.username) } else { format!("Added @{}.", a.username) })
                }));
                close = true;
            }
            if widgets::ghost(ui, "Cancel").clicked() {
                close = true;
            }
        });
    });
    if close || !open {
        st.cookie_open = false;
    }
}

fn online_status(app: &App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    if st.status_for != app.active_id() {
        st.status_for = app.active_id();
        st.status.clear();
        st.status_msg = None;
    }
    st.status.ensure(ui.ctx(), social::online_status_setting);
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            widgets::icon(ui, ic::EYE_OFF, 14.0, p.fg);
            ui.label(medium("Online status", 13.0));
            if let Some(a) = app.active_account() {
                ui.label(RichText::new(format!("· @{}", a.username)).size(13.0).color(p.mute));
            }
        });
        ui.add(egui::Label::new(RichText::new("Who can see when you're online or in a game. This is Roblox's own privacy setting, so it applies everywhere — website, app and Ruvai.").size(12.0).color(p.mute)).wrap());
        ui.add_space(10.0);
        match st.status.data.clone() {
            None => {
                if let Some(e) = &st.status.error {
                    widgets::notice(ui, e.clone(), true);
                } else {
                    ui.add(egui::Spinner::new().size(14.0).color(p.mute));
                }
            }
            Some((current, options)) => {
                let offline = ["NoOne", "TrustedFriends", "Friends"].into_iter().find(|o| options.iter().any(|x| x == o));
                let busy = st.status_set.is_some();
                let mut set = None;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                    let mut chip = |ui: &mut Ui, value: &str, label: String, strong: bool| {
                        let on = current == value;
                        let font = if strong || on { widgets::font_medium(13.0) } else { widgets::font(13.0) };
                        let g = ui.painter().layout_no_wrap(label, font, egui::Color32::PLACEHOLDER);
                        let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 24.0, 36.0), if busy { Sense::hover() } else { Sense::click() });
                        let (fill, stroke, fg) = if on { (p.fg, p.fg, p.ink) } else if resp.hovered() { (p.hover, p.line_strong, p.fg) } else { (egui::Color32::TRANSPARENT, p.line_strong, if strong { p.fg } else { p.dim }) };
                        ui.painter().rect(r, 6, fill, Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
                        ui.painter().galley(r.center() - g.size() / 2.0, g, fg);
                        if resp.clicked() {
                            set = Some(value.to_string());
                        }
                    };
                    if let Some(o) = offline {
                        chip(ui, o, "Appear offline".into(), true);
                    }
                    for o in options.iter().filter(|o| Some(o.as_str()) != offline) {
                        chip(ui, o, status_label(o), false);
                    }
                    if busy {
                        ui.add(egui::Spinner::new().size(14.0).color(p.mute));
                    }
                });
                if let Some(v) = set {
                    st.status_msg = None;
                    st.status_set = Some(Task::spawn(ui.ctx(), async move {
                        social::set_online_status_setting(&v).await?;
                        Ok(format!("Online status now visible to: {}.", status_label(&v)))
                    }));
                }
            }
        }
        if let Some((err, m)) = &st.status_msg {
            ui.add_space(8.0);
            widgets::notice(ui, m.clone(), *err);
        }
    });
}

fn days(t: Option<i64>) -> String {
    let Some(t) = t else { return "never".into() };
    match (ruvai_core::accounts::now_ms() - t) / 86_400_000 {
        0 => "today".into(),
        1 => "yesterday".into(),
        d => format!("{d} days ago"),
    }
}

fn num(n: Option<i64>) -> String {
    n.map(widgets::commas).unwrap_or("—".into())
}

fn chip(ui: &mut Ui, ok: Option<bool>, label: &str) {
    let p = widgets::pal(ui);
    let text = format!("{label} {}", match ok {
        None => "?",
        Some(true) => ic::CHECK,
        Some(false) => ic::X,
    });
    let (fill, stroke, fg, font) = match ok {
        None => (egui::Color32::TRANSPARENT, p.line, p.mute, widgets::font(10.0)),
        Some(true) => (egui::Color32::TRANSPARENT, p.line_strong, p.dim, widgets::font(10.0)),
        Some(false) => (p.fg, p.fg, p.ink, widgets::font_semibold(10.0)),
    };
    let g = ui.painter().layout_no_wrap(text, font, fg);
    let (r, _) = ui.allocate_exact_size(g.size() + Vec2::new(12.0, 4.0), Sense::hover());
    ui.painter().rect(r, 4, fill, Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
    ui.painter().galley(r.min + Vec2::new(6.0, 2.0), g, fg);
}

fn check_all(app: &App, st: &mut State, ctx: &egui::Context) {
    st.failed.clear();
    let ids: Vec<u64> = app.accounts.iter().map(|a| a.user_id).collect();
    st.health_task = Some(Task::spawn(ctx, async move {
        let mut out = vec![];
        for id in ids {
            out.push(api::economy::account_health(id).await.map_err(|e| (id, e.to_string())));
        }
        Ok(out)
    }));
}

fn health_card(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let now = ruvai_core::accounts::now_ms();
    let oldest = app.accounts.iter().map(|a| st.health.get(&a.user_id).map(|h| h.checked_at).unwrap_or(0)).min().unwrap_or(now);
    if st.health_task.is_none() && now - oldest > 15 * 60_000 && st.failed.is_empty() {
        check_all(app, st, ui.ctx());
    }
    let busy = st.health_task.is_some();
    let checked: Vec<&AccountHealth> = app.accounts.iter().filter_map(|a| st.health.get(&a.user_id)).collect();
    let signed: Vec<&&AccountHealth> = checked.iter().filter(|h| h.valid).collect();
    let problems = checked.iter().filter(|h| !h.valid || h.email_verified == Some(false) || h.two_step == Some(false)).count();
    let sum = |f: &dyn Fn(&AccountHealth) -> Option<i64>| -> i64 { signed.iter().map(|h| f(h).unwrap_or(0)).sum() };
    let last = checked.iter().map(|h| h.checked_at).min();
    let mut again = false;
    let mut sign_in = false;
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            widgets::icon(ui, ic::HEART_PULSE, 14.0, p.fg);
            ui.label(medium("All accounts", 13.0));
            let t = if busy {
                "checking…".to_string()
            } else if let Some(l) = last {
                let m = (now - l) / 60_000;
                format!("checked {}", if m < 1 { "just now".into() } else if m < 60 { format!("{m} min ago") } else { format!("{} h ago", m / 60) })
            } else {
                String::new()
            };
            ui.label(RichText::new(t).size(11.0).color(p.mute));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                again = btn_ex(ui, Variant::Secondary, Some(ic::REFRESH_CW), "Check again", !busy).clicked();
            });
        });
        let summary = if checked.is_empty() {
            "Checking your accounts…".to_string()
        } else if problems > 0 {
            format!("{problems} account{} need{} attention.", if problems == 1 { "" } else { "s" }, if problems == 1 { "s" } else { "" })
        } else {
            "Everything looks good.".into()
        };
        ui.label(RichText::new(summary).size(12.0).color(p.mute));
        if checked.is_empty() {
            return;
        }
        ui.add_space(10.0);
        let premium = signed.iter().filter(|h| h.premium == Some(true)).count();
        let lim = |i: usize| -> i64 { signed.iter().filter_map(|h| h.limiteds).map(|l| [l.0 as i64, l.1, l.2][i]).sum() };
        let stats: [(&str, String, Option<String>); 4] = [
            ("Signed in", format!("{} / {}", signed.len(), app.accounts.len()), (premium > 0).then(|| format!("{premium} with Premium"))),
            ("Robux", format!("R$ {}", widgets::commas(sum(&|h| h.robux))), None),
            ("Pending", format!("R$ {}", widgets::commas(sum(&|h| h.pending_robux))), Some("from sales, past year".into())),
            ("Limiteds value", widgets::commas(lim(2)), Some(format!("{} items · RAP {}", widgets::commas(lim(0)), widgets::commas(lim(1))))),
        ];
        let w = ui.available_width();
        let cols = if w > 640.0 { 4 } else { 2 };
        let cw = (w - 8.0 * (cols as f32 - 1.0)) / cols as f32;
        for row in stats.chunks(cols) {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (k, v, sub) in row {
                    egui::Frame::new().stroke(Stroke::new(1.0, p.line)).corner_radius(6).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                        ui.set_width(cw - 26.0);
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            widgets::caps(ui, k);
                            ui.label(semibold(v, 15.0));
                            if let Some(s) = sub {
                                ui.label(RichText::new(s).size(10.0).color(p.mute));
                            }
                        });
                    });
                }
            });
            ui.add_space(8.0);
        }
        // Table.
        egui::Frame::new().stroke(Stroke::new(1.0, p.line)).corner_radius(6).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let w = ui.available_width();
            let cols = [w * 0.21, w * 0.18, w * 0.1, w * 0.1, w * 0.13, w * 0.17, w * 0.11];
            let row = |ui: &mut Ui, cells: &mut dyn FnMut(&mut Ui, usize)| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for (i, cw) in cols.iter().enumerate() {
                        let right = matches!(i, 2 | 3 | 4 | 6);
                        let layout = if right { egui::Layout::right_to_left(egui::Align::Center) } else { egui::Layout::left_to_right(egui::Align::Center) };
                        ui.allocate_ui_with_layout(Vec2::new(*cw, 36.0), layout, |ui| {
                            ui.set_min_size(Vec2::new(*cw, 36.0));
                            // Security follows a right-aligned number: give it room.
                            ui.add_space(match i {
                                0 | 6 => 12.0,
                                5 => 24.0,
                                _ => 8.0,
                            });
                            ui.spacing_mut().item_spacing.x = 4.0;
                            cells(ui, i);
                        });
                    }
                });
            };
            row(ui, &mut |ui, i| {
                widgets::caps(ui, ["Account", "Status", "Robux", "Pending", "Limiteds", "Security", "Last used"][i]);
            });
            for a in app.accounts.clone() {
                let r = ui.cursor();
                ui.painter().hline(r.left()..=r.left() + w, r.top(), Stroke::new(1.0, p.line));
                let h = st.health.get(&a.user_id).cloned();
                row(ui, &mut |ui, i| match (&h, i) {
                    (_, 0) => {
                        ui.add(egui::Label::new(medium(format!("@{}", a.username), 12.0)).truncate());
                    }
                    (None, 1) => {
                        let t = if st.failed.contains(&a.user_id) { "Couldn't reach Roblox — try again." } else if busy { "Checking…" } else { "—" };
                        ui.label(RichText::new(t).size(12.0).color(p.mute));
                    }
                    (None, _) => {}
                    (Some(h), 1) => {
                        if h.valid {
                            chip(ui, Some(true), "Signed in");
                        } else if btn(ui, Variant::Primary, Some(ic::QR_CODE), "Sign in again").clicked() {
                            sign_in = true;
                        }
                        if h.premium == Some(true) {
                            chip(ui, None, "Premium");
                        }
                    }
                    (Some(h), 2) => {
                        ui.label(RichText::new(if h.valid { num(h.robux) } else { "—".into() }).size(12.0));
                    }
                    (Some(h), 3) => {
                        ui.label(RichText::new(if h.valid { num(h.pending_robux) } else { "—".into() }).size(12.0).color(p.dim));
                    }
                    (Some(h), 4) => {
                        let t = match h.limiteds {
                            Some((0, ..)) => "0".into(),
                            Some((n, _, v)) => format!("{} · {n}", widgets::commas(v)),
                            None => "—".into(),
                        };
                        let r = ui.label(RichText::new(t).size(12.0));
                        if let Some((_, rap, _)) = h.limiteds {
                            r.on_hover_text(format!("RAP {}", widgets::commas(rap)));
                        }
                    }
                    (Some(h), 5) => {
                        if h.valid {
                            chip(ui, h.email_verified, "Email");
                            chip(ui, h.two_step, "2-step");
                        }
                    }
                    (Some(_), _) => {
                        ui.label(RichText::new(days(a.last_used_at)).size(12.0).color(p.mute));
                    }
                });
            }
        });
    });
    if again {
        check_all(app, st, ui.ctx());
    }
    if sign_in {
        st.start_quick(ui.ctx());
    }
}

fn list(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let active = app.active_id();
    let heads = st.heads.data.clone().unwrap_or_default();
    let accounts = app.accounts.clone();
    let mut use_ = None;
    let mut check = None;
    let mut remove = None;
    let mut launch = None;
    let mut go = None;
    let mut refresh = false;
    widgets::divided(ui, &accounts, egui::Margin::symmetric(16, 12), |ui, _, a| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            let on = active == Some(a.user_id);
            let (r, _) = ui.allocate_exact_size(Vec2::splat(36.0), Sense::hover());
            match heads.get(&a.user_id) {
                Some(h) => {
                    ui.painter().circle_filled(r.center(), 18.0, p.raise);
                    egui::Image::new(h.clone()).corner_radius(18).paint_at(ui, r);
                }
                None => {
                    ui.painter().circle_filled(r.center(), 18.0, if on { p.fg } else { p.raise });
                    let l = a.label().chars().next().unwrap_or('?').to_uppercase().to_string();
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, l, widgets::font_semibold(13.0), if on { p.ink } else { p.fg });
                }
            }
            ui.painter().circle_stroke(r.center(), 18.0, if on { Stroke::new(2.0, p.fg) } else { Stroke::new(1.0, p.line_strong) });
            ui.vertical(|ui| {
                ui.set_width(ui.available_width() - 200.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(medium(a.label(), 13.0));
                    if !a.valid {
                        widgets::badge_strong(ui, "SIGNED OUT");
                    }
                    for t in &a.tags {
                        widgets::badge(ui, t);
                    }
                });
                ui.label(RichText::new(format!("@{} · {}", a.username, a.user_id)).size(12.0).color(p.mute));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.menu_button(widgets::icon_text(ic::MORE_HORIZONTAL, 14.0).color(p.dim), |ui| {
                    if ui.button("Launch Roblox").clicked() {
                        launch = Some(a.user_id);
                        ui.close();
                    }
                    if ui.button("Edit name & tags").clicked() {
                        st.editing = Some((a.user_id, a.alias.clone(), a.tags.join(", ")));
                        ui.close();
                    }
                    if ui.button("View profile").clicked() {
                        go = Some(Route::Profile(a.user_id));
                        ui.close();
                    }
                    if ui.button("Move up").clicked() {
                        ACCOUNTS.reorder(a.user_id, -1);
                        refresh = true;
                    }
                    if ui.button("Move down").clicked() {
                        ACCOUNTS.reorder(a.user_id, 1);
                        refresh = true;
                    }
                    if ui.button("Refresh session").on_hover_text("Signs out every other session of this account and keeps a fresh one").clicked() {
                        let uid = a.user_id;
                        st.busy = Some(Task::spawn(ui.ctx(), async move {
                            let c = ACCOUNTS.cookie_for(uid).ok_or_else(|| anyhow::anyhow!("No saved session for this account."))?;
                            let fresh = auth::refresh_cookie(&c).await?;
                            ACCOUNTS.set_cookie(uid, &fresh);
                            Ok("Session refreshed. Other sessions of this account were signed out.".to_string())
                        }));
                        ui.close();
                    }
                });
                if btn(ui, Variant::Ghost, Some(ic::TRASH2), "").on_hover_text("Remove").clicked() {
                    remove = Some((a.user_id, a.username.clone()));
                }
                if btn(ui, Variant::Ghost, Some(ic::REFRESH_CW), "").on_hover_text("Check session").clicked() {
                    check = Some((a.user_id, a.username.clone()));
                }
                if on {
                    ui.label(RichText::new("Active").size(12.0).color(p.dim));
                } else if btn(ui, Variant::Ghost, None, "Use").clicked() {
                    use_ = Some(a.user_id);
                }
            });
        });
    });
    if let Some(id) = use_ {
        app.set_active(id);
    }
    if let Some((id, name)) = check {
        st.busy = Some(Task::spawn(ui.ctx(), async move {
            let h = api::economy::account_health(id).await?;
            Ok(if h.valid { format!("@{name} is signed in.") } else { format!("@{name} was signed out. Add it again.") })
        }));
    }
    if let Some((id, name)) = remove {
        app.ask(format!("Remove @{name} from Ruvai?"), move |app| {
            ACCOUNTS.remove(id);
            app.refresh_accounts();
            if app.active_id() == Some(id) {
                if let Some(first) = app.accounts.first().map(|x| x.user_id) {
                    app.set_active(first);
                }
            }
        });
    }
    if let Some(id) = launch {
        app.launch(LaunchRequest { user_id: id, ..Default::default() });
    }
    if refresh {
        app.refresh_accounts();
    }
    if let Some(r) = go {
        app.open(r);
    }
    // Edit name & tags.
    let ctx = ui.ctx().clone();
    if let Some((uid, alias, tags)) = &mut st.editing {
        let mut done = None;
        let open = widgets::modal(&ctx, "edit-account", "Name & tags", false, |ui| {
            ui.label(medium("Name", 12.0));
            widgets::input(ui, alias, "Shown instead of the username", f32::INFINITY);
            ui.add_space(8.0);
            ui.label(medium("Tags", 12.0));
            widgets::input(ui, tags, "main, trading", f32::INFINITY);
            ui.add_space(16.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::primary(ui, "Save").clicked() {
                    done = Some(true);
                }
                if widgets::ghost(ui, "Cancel").clicked() {
                    done = Some(false);
                }
            });
        });
        if done == Some(true) {
            let (a, t): (String, Vec<String>) = (alias.trim().to_string(), tags.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect());
            ACCOUNTS.update(*uid, |x| {
                x.alias = a;
                x.tags = t;
            });
            app.refresh_accounts();
        }
        if done.is_some() || !open {
            st.editing = None;
        }
    }
}
