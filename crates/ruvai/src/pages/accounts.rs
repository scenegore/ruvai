use crate::app::App;
use crate::rt::{Remote, Task};
use crate::widgets::{self, card, muted, section, small};
use egui::{Color32, RichText, Ui, Vec2};
use ruvai_core::accounts::{ACCOUNTS, Account};
use ruvai_core::api::{self, Thumb, economy::AccountHealth};
use ruvai_core::auth::{self, QuickLogin, QuickLoginStatus};
use ruvai_core::instances::LaunchRequest;
use std::collections::HashMap;

#[derive(Default)]
pub struct State {
    heads: Remote<HashMap<u64, String>>,
    heads_for: Vec<u64>,
    cookie: String,
    adding: Option<Task<(Account, bool)>>,
    quick: Option<QuickLogin>,
    quick_create: Option<Task<QuickLogin>>,
    quick_poll: Option<Task<QuickLoginStatus>>,
    quick_redeem: Option<Task<(Account, bool)>>,
    quick_linked: Option<String>,
    last_poll: f64,
    health: HashMap<u64, Remote<AccountHealth>>,
    editing: Option<(u64, String, String)>,
    confirm_remove: Option<u64>,
    refreshing: HashMap<u64, Task<()>>,
    filter: String,
    tag_filter: Option<String>,
    selected: Vec<u64>,
    backup: BackupUi,
}

#[derive(Default)]
struct BackupUi {
    path: Option<std::path::PathBuf>,
    info: Option<ruvai_core::backup::BackupInfo>,
    password: String,
    export_password: String,
    export_accounts: bool,
    message: Option<String>,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    st.heads.poll();
    for h in st.health.values_mut() {
        h.poll();
    }
    poll_tasks(app, st, &ctx);

    widgets::heading(ui, "Accounts");
    if ruvai_core::vault::key_source() == ruvai_core::vault::KeySource::File {
        small(ui, "⚠ No system key store was found, so the account key is kept in a private file in Ruvai's data folder.");
    }

    add_panel(app, st, ui, &ctx);

    let ids: Vec<u64> = app.accounts.iter().map(|a| a.user_id).collect();
    if ids != st.heads_for {
        st.heads_for = ids.clone();
        st.heads.load(&ctx, async move { Ok(api::thumbnails(Thumb::Headshot, &ids, "150x150").await) });
    }

    section(ui, &format!("Saved accounts ({})", app.accounts.len()));
    let mut tags: Vec<String> = app.accounts.iter().flat_map(|a| a.tags.clone()).collect();
    tags.sort();
    tags.dedup();
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::TextEdit::singleline(&mut st.filter).hint_text("Filter").desired_width(160.0));
        if !tags.is_empty() {
            if ui.selectable_label(st.tag_filter.is_none(), "All").clicked() {
                st.tag_filter = None;
            }
            for t in &tags {
                if ui.selectable_label(st.tag_filter.as_ref() == Some(t), format!("#{t}")).clicked() {
                    st.tag_filter = Some(t.clone());
                }
            }
        }
        ui.separator();
        if !st.selected.is_empty() {
            if ui.button(format!("▶ Launch {} selected", st.selected.len())).clicked() {
                for uid in st.selected.clone() {
                    app.launch(LaunchRequest { user_id: uid, ..Default::default() });
                }
            }
            if ui.button("Check health").clicked() {
                for uid in st.selected.clone() {
                    let mut r = Remote::default();
                    r.load(&ctx, api::economy::account_health(uid));
                    st.health.insert(uid, r);
                }
            }
            if ui.button("Clear selection").clicked() {
                st.selected.clear();
            }
        } else if ui.button("Check all").on_hover_text("Robux, Premium, email, 2-step, limiteds for every account").clicked() {
            for a in &app.accounts {
                let mut r = Remote::default();
                r.load(&ctx, api::economy::account_health(a.user_id));
                st.health.insert(a.user_id, r);
            }
        }
    });

    let active = app.active_id();
    let heads = st.heads.data.clone().unwrap_or_default();
    let filter = st.filter.to_lowercase();
    for a in app.accounts.clone() {
        if !filter.is_empty() && !a.username.to_lowercase().contains(&filter) && !a.alias.to_lowercase().contains(&filter) {
            continue;
        }
        if let Some(t) = &st.tag_filter {
            if !a.tags.contains(t) {
                continue;
            }
        }
        account_row(app, st, ui, &ctx, &a, active == Some(a.user_id), heads.get(&a.user_id).map(String::as_str));
    }
    if app.accounts.is_empty() {
        widgets::empty(ui, "No accounts yet. Add one above.");
    }

    backup_panel(app, st, ui);
}

fn poll_tasks(app: &mut App, st: &mut State, ctx: &egui::Context) {
    if let Some(t) = &mut st.adding {
        if let Some(r) = t.take() {
            st.adding = None;
            added(app, st, r);
        }
    }
    if let Some(t) = &mut st.quick_create {
        if let Some(r) = t.take() {
            st.quick_create = None;
            match r {
                Ok(q) => st.quick = Some(q),
                Err(e) => app.toast("error", "Quick Login", e),
            }
        }
    }
    if let Some(t) = &mut st.quick_redeem {
        if let Some(r) = t.take() {
            st.quick_redeem = None;
            st.quick = None;
            st.quick_linked = None;
            added(app, st, r);
        }
    }
    if let Some(t) = &mut st.quick_poll {
        if let Some(r) = t.take() {
            st.quick_poll = None;
            match r {
                Ok(QuickLoginStatus::Validated) => {
                    if let Some(q) = st.quick.clone() {
                        st.quick_redeem = Some(Task::spawn(ctx, async move {
                            let cookie = auth::quick_login_redeem(&q).await?;
                            auth::add_account(&cookie).await
                        }));
                    }
                }
                Ok(QuickLoginStatus::Linked(name)) => st.quick_linked = Some(name.unwrap_or_else(|| "your account".into())),
                Ok(QuickLoginStatus::Cancelled) => {
                    st.quick = None;
                    app.toast("warning", "Quick Login cancelled", "");
                }
                Ok(QuickLoginStatus::Expired) => {
                    st.quick = None;
                    app.toast("warning", "Code expired", "Get a new code and try again.");
                }
                Ok(QuickLoginStatus::Pending) => {}
                Err(e) => app.toast("error", "Quick Login", e),
            }
        }
    }
    // Poll the Quick Login status every 3 s while a code is shown.
    let now = ctx.input(|i| i.time);
    if let Some(q) = st.quick.clone() {
        if st.quick_poll.is_none() && st.quick_redeem.is_none() && now - st.last_poll > 3.0 {
            st.last_poll = now;
            st.quick_poll = Some(Task::spawn(ctx, async move { auth::quick_login_status(&q).await }));
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
    }
    let done: Vec<u64> = st.refreshing.iter_mut().filter_map(|(k, t)| t.take().map(|r| (k, r))).map(|(k, r)| {
        match r {
            Ok(()) => app.toast("success", "Session refreshed", "Other sessions of this account were signed out."),
            Err(e) => app.toast("error", "Refresh failed", e),
        }
        *k
    }).collect();
    for k in done {
        st.refreshing.remove(&k);
    }
}

fn added(app: &mut App, st: &mut State, r: Result<(Account, bool), String>) {
    match r {
        Ok((a, existed)) => {
            st.cookie.clear();
            app.toast("success", if existed { "Account updated" } else { "Account added" }, a.label().to_string());
            if app.active_id().is_none() {
                app.set_active(a.user_id);
            }
            app.refresh_accounts();
        }
        Err(e) => app.toast("error", "Couldn't add account", e),
    }
}

fn add_panel(_app: &mut App, st: &mut State, ui: &mut Ui, ctx: &egui::Context) {
    card(ui, |ui| {
        ui.label(RichText::new("Add an account").strong());
        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            ui.label(RichText::new("Quick Login").strong());
            small(ui, "Roblox's official sign-in with a code. Nothing is typed into Ruvai.");
            match (&st.quick, &st.quick_linked) {
                (Some(q), None) => {
                    ui.label(RichText::new(&q.code).size(30.0).strong().monospace());
                    small(ui, "On a device where you're signed in, open roblox.com/crossdevicelogin (or Settings › Quick Log In) and enter this code.");
                    if ui.button("Open roblox.com/crossdevicelogin").clicked() {
                        let _ = open::that("https://www.roblox.com/crossdevicelogin");
                    }
                    if ui.button("Cancel").clicked() {
                        st.quick = None;
                    }
                }
                (Some(_), Some(name)) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(format!("Linked to {name}. Confirm on your other device…"));
                    });
                }
                (None, _) => {
                    let busy = st.quick_create.is_some() || st.quick_redeem.is_some();
                    if ui.add_enabled(!busy, egui::Button::new("Get a code")).clicked() {
                        st.quick_linked = None;
                        st.quick_create = Some(Task::spawn(ctx, auth::quick_login_create()));
                    }
                    if busy {
                        ui.spinner();
                    }
                }
            }
            let ui = &mut cols[1];
            ui.label(RichText::new("Paste a cookie").strong());
            small(ui, "The .ROBLOSECURITY cookie from a browser where you're signed in. It's encrypted on this computer.");
            ui.add(egui::TextEdit::singleline(&mut st.cookie).password(true).hint_text("_|WARNING:-DO-NOT-SHARE-THIS…").desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                let ok = !st.cookie.trim().is_empty() && st.adding.is_none();
                if ui.add_enabled(ok, egui::Button::new("Add")).clicked() {
                    let c = st.cookie.clone();
                    st.adding = Some(Task::spawn(ctx, async move { auth::add_account(&c).await }));
                }
                if st.adding.is_some() {
                    ui.spinner();
                }
            });
        });
    });
}

fn account_row(app: &mut App, st: &mut State, ui: &mut Ui, ctx: &egui::Context, a: &Account, active: bool, head: Option<&str>) {
    let p = widgets::pal(ui);
    let running = app.instances.iter().filter(|i| i.user_id == a.user_id).count();
    card(ui, |ui| {
        ui.horizontal(|ui| {
            let mut sel = st.selected.contains(&a.user_id);
            if ui.checkbox(&mut sel, "").changed() {
                if sel {
                    st.selected.push(a.user_id);
                } else {
                    st.selected.retain(|u| *u != a.user_id);
                }
            }
            widgets::avatar(ui, head, 44.0);
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(a.label()).strong().size(15.0));
                    if !a.alias.is_empty() {
                        muted(ui, format!("@{}", a.username));
                    }
                    if active {
                        ui.label(RichText::new("ACTIVE").size(10.0).color(p.accent));
                    }
                    if !a.valid {
                        ui.label(RichText::new("⚠ signed out").color(Color32::from_rgb(255, 120, 100)));
                    }
                    if running > 0 {
                        ui.label(RichText::new(format!("● {running} running")).color(Color32::from_rgb(80, 200, 120)).size(12.0));
                    }
                });
                ui.horizontal(|ui| {
                    for t in &a.tags {
                        small(ui, format!("#{t}"));
                    }
                    small(ui, match a.last_used_at {
                        Some(t) => format!("Last played {}", widgets::ago_ms(t)),
                        None => "Never launched from Ruvai".into(),
                    });
                });
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button("⋯", |ui| {
                    if ui.button("Edit name & tags").clicked() {
                        st.editing = Some((a.user_id, a.alias.clone(), a.tags.join(", ")));
                        ui.close();
                    }
                    if ui.button("Move up").clicked() {
                        ACCOUNTS.reorder(a.user_id, -1);
                        app.refresh_accounts();
                    }
                    if ui.button("Move down").clicked() {
                        ACCOUNTS.reorder(a.user_id, 1);
                        app.refresh_accounts();
                    }
                    if ui.button("Refresh session").on_hover_text("Signs out every other session of this account and keeps a fresh one").clicked() {
                        let uid = a.user_id;
                        st.refreshing.insert(uid, Task::spawn(ctx, async move {
                            let c = ACCOUNTS.cookie_for(uid).ok_or_else(|| anyhow::anyhow!("no cookie"))?;
                            let fresh = auth::refresh_cookie(&c).await?;
                            ACCOUNTS.set_cookie(uid, &fresh);
                            Ok(())
                        }));
                        ui.close();
                    }
                    if ui.button("View profile").clicked() {
                        app.open(crate::app::Route::Profile(a.user_id));
                    }
                    ui.separator();
                    if ui.button(RichText::new("Remove").color(Color32::from_rgb(255, 110, 110))).clicked() {
                        st.confirm_remove = Some(a.user_id);
                        ui.close();
                    }
                });
                if ui.button("Health").clicked() {
                    let mut r = Remote::default();
                    r.load(ctx, api::economy::account_health(a.user_id));
                    st.health.insert(a.user_id, r);
                }
                if !active && ui.button("Make active").clicked() {
                    app.set_active(a.user_id);
                }
                let play = widgets::primary(ui, "▶ Open");
                if play.hovered() {
                    ruvai_core::warm::prime(a.user_id);
                }
                if play.on_hover_text("Start Roblox signed in as this account").clicked() {
                    app.launch(LaunchRequest { user_id: a.user_id, ..Default::default() });
                }
            });
        });
        let mut close_edit = false;
        if let Some((uid, alias, tags)) = &mut st.editing {
            if *uid == a.user_id {
                ui.horizontal(|ui| {
                    ui.label("Name");
                    ui.add(egui::TextEdit::singleline(alias).desired_width(160.0));
                    ui.label("Tags");
                    ui.add(egui::TextEdit::singleline(tags).hint_text("main, trading").desired_width(200.0));
                    if ui.button("Save").clicked() {
                        let (alias, tags) = (alias.trim().to_string(), tags.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect());
                        ACCOUNTS.update(a.user_id, |x| {
                            x.alias = alias;
                            x.tags = tags;
                        });
                        close_edit = true;
                        app.refresh_accounts();
                    } else if ui.button("Cancel").clicked() {
                        close_edit = true;
                    }
                });
            }
        }
        if close_edit {
            st.editing = None;
        }
        if st.confirm_remove == Some(a.user_id) {
            ui.horizontal(|ui| {
                ui.label(format!("Remove {} from Ruvai? Its session stays valid on Roblox.", a.label()));
                if widgets::danger(ui, "Remove").clicked() {
                    ACCOUNTS.remove(a.user_id);
                    st.confirm_remove = None;
                    app.refresh_accounts();
                    if app.active_id() == Some(a.user_id) {
                        if let Some(first) = app.accounts.first().map(|x| x.user_id) {
                            app.set_active(first);
                        }
                    }
                }
                if ui.button("Keep").clicked() {
                    st.confirm_remove = None;
                }
            });
        }
        if let Some(h) = st.health.get(&a.user_id) {
            ui.separator();
            if h.loading() {
                widgets::loading(ui);
            } else if let Some(e) = &h.error {
                muted(ui, e);
            } else if let Some(h) = &h.data {
                health(ui, h);
            }
        }
    });
}

fn health(ui: &mut Ui, h: &AccountHealth) {
    if !h.valid {
        ui.label(RichText::new("Signed out: add the account again to refresh it.").color(Color32::from_rgb(255, 120, 100)));
        return;
    }
    let yes_no = |b: Option<bool>| match b {
        Some(true) => "✅",
        Some(false) => "❌",
        None => "–",
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(format!("💰 {}", h.robux.map(widgets::robux).unwrap_or_else(|| "–".into())));
        if let Some(p) = h.pending_robux.filter(|p| *p > 0) {
            small(ui, format!("(+{} pending)", widgets::commas(p)));
        }
        ui.label(format!("Premium {}", yes_no(h.premium)));
        ui.label(format!("Email {} {}", yes_no(h.email_verified), h.email.clone().unwrap_or_default()));
        ui.label(format!("2-step {}", yes_no(h.two_step)));
        if let Some((n, rap, value)) = h.limiteds {
            ui.label(format!("Limiteds: {n} · RAP {} · value {}", widgets::commas(rap), widgets::commas(value)));
        }
    });
}

fn backup_panel(app: &mut App, st: &mut State, ui: &mut Ui) {
    section(ui, "Backup & import");
    card(ui, |ui| {
        let b = &mut st.backup;
        ui.label(RichText::new("Restore a Kuro or Ruvai backup").strong());
        small(ui, "Kuro: Settings › Backup › Export, with accounts included. Accounts in a backup are protected by the password you chose.");
        ui.horizontal(|ui| {
            if ui.button("Choose .kuro file…").clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("Kuro / Ruvai backup", &["kuro"]).pick_file() {
                    b.info = ruvai_core::backup::inspect(&p).map_err(|e| b.message = Some(e.to_string())).ok();
                    b.path = Some(p);
                }
            }
            if let Some(info) = &b.info {
                small(ui, format!("{} · {} · {} mod files{}", info.from, widgets::date(&info.created), info.mods, if info.has_accounts { " · has accounts" } else { "" }));
            }
        });
        if let (Some(path), Some(info)) = (b.path.clone(), b.info.clone()) {
            ui.horizontal(|ui| {
                if info.has_accounts {
                    ui.add(egui::TextEdit::singleline(&mut b.password).password(true).hint_text("Backup password").desired_width(200.0));
                }
                if widgets::primary(ui, "Restore").clicked() {
                    let pw = (info.has_accounts && !b.password.is_empty()).then(|| b.password.clone());
                    match ruvai_core::backup::restore(&path, pw.as_deref()) {
                        Ok(s) => {
                            b.message = Some(format!("Restored settings, {} accounts, {} mod files{}.", s.accounts, s.mods, if s.playtime { ", playtime history" } else { "" }));
                            b.password.clear();
                            app.refresh_accounts();
                        }
                        Err(e) => b.message = Some(e.to_string()),
                    }
                }
            });
        }
        ui.separator();
        ui.label(RichText::new("Make a backup").strong());
        ui.horizontal(|ui| {
            ui.checkbox(&mut b.export_accounts, "Include accounts");
            if b.export_accounts {
                ui.add(egui::TextEdit::singleline(&mut b.export_password).password(true).hint_text("Password (6+ characters)").desired_width(200.0));
            }
            if ui.button("Save backup…").clicked() {
                let name = format!("Ruvai-backup-{}.kuro", chrono::Local::now().format("%Y-%m-%d"));
                if let Some(p) = rfd::FileDialog::new().set_file_name(&name).add_filter("Backup", &["kuro"]).save_file() {
                    let pw = b.export_accounts.then_some(b.export_password.as_str());
                    b.message = Some(match ruvai_core::backup::export(&p, b.export_accounts, pw) {
                        Ok(()) => format!("Saved {}", p.display()),
                        Err(e) => e.to_string(),
                    });
                }
            }
        });
        if ruvai_core::backup::kuro_data_dir().is_some() && ui.button("Import settings & flags from Kuro on this computer").clicked() {
            b.message = Some(match ruvai_core::backup::import_kuro_settings() {
                Ok(n) => format!("Imported Kuro's settings ({n} fast flags). Accounts need a backup file."),
                Err(e) => e.to_string(),
            });
        }
        if let Some(m) = &b.message {
            muted(ui, m);
        }
        let _ = Vec2::ZERO;
    });
}
