//! Alt tools, like Kuro's: launch profiles, multi-launch, follow a player,
//! make friends between your accounts, and an activity log.

use crate::app::App;
use crate::icon_codes as ic;
use crate::picker::Picker;
use crate::rt::{self, Task};
use crate::widgets::{self, Variant, btn, btn_ex, card, medium, semibold};
use egui::{RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::api::games;
use ruvai_core::events::notify;
use ruvai_core::instances::{self, LaunchRequest};
use ruvai_core::launch::Target;
use ruvai_core::settings::{self, LaunchProfile, SETTINGS};

const STRATEGIES: [(&str, &str, &str); 3] = [
    ("best-fit", "Busiest", "The fullest server that still has room for all of your accounts."),
    ("emptiest", "Quietest", "The emptiest server, so you mostly play with each other."),
    ("random", "Random", "Any server with room for everyone."),
];

const PROFILE_STRATEGIES: [(&str, &str); 5] = [
    ("best-fit", "Same server (best fit)"),
    ("emptiest", "Same server (emptiest)"),
    ("fullest", "Same server (fullest)"),
    ("random", "Same server (random)"),
    ("any", "Any server"),
];

static LOG: parking_lot::Mutex<Vec<String>> = parking_lot::Mutex::new(Vec::new());

/// Add a line to the Alt tools activity log.
pub fn log(msg: &str) {
    let mut l = LOG.lock();
    l.push(format!("{}  {msg}", chrono::Local::now().format("%H:%M:%S")));
    let n = l.len();
    if n > 200 {
        l.drain(..n - 200);
    }
}

#[derive(Default)]
pub struct State {
    init: bool,
    picked: Vec<u64>,
    picker: Picker,
    strategy: usize,
    running: Option<Task<usize>>,
    steps_from: usize,
    error: Option<String>,
    follow: String,
    follow_task: Option<Task<()>>,
    mf_ids: Vec<u64>,
    star: bool,
    center: usize,
    befriend: Option<Task<usize>>,
    editing: Option<LaunchProfile>,
    profile_running: Option<(String, f64)>,
    preset: Option<Task<games::GameCard>>,
}

fn account_picker(ui: &mut Ui, app: &App, selected: &mut Vec<u64>) {
    let p = widgets::pal(ui);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        for a in &app.accounts {
            let on = selected.contains(&a.user_id);
            if widgets::pill(ui, a.label(), None, on).clicked() {
                if on {
                    selected.retain(|x| *x != a.user_id);
                } else {
                    selected.push(a.user_id);
                }
            }
        }
        if ui.add(egui::Label::new(RichText::new("All").size(12.0).color(p.mute)).sense(Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            *selected = app.accounts.iter().map(|a| a.user_id).collect();
        }
    });
}

fn step(ui: &mut Ui, n: u32, label: &str, hint: Option<&str>) {
    let p = widgets::pal(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let (r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
        ui.painter().circle_stroke(r.center(), 9.5, Stroke::new(1.0, p.line_strong));
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, n.to_string(), widgets::font(10.0), p.dim);
        ui.label(medium(label, 12.0));
        if let Some(h) = hint {
            ui.label(RichText::new(format!("· {h}")).size(12.0).color(p.mute));
        }
    });
    ui.add_space(4.0);
}

fn titled(ui: &mut Ui, icon: Option<&str>, title: &str, size: f32) {
    let p = widgets::pal(ui);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if let Some(i) = icon {
            widgets::icon(ui, i, size + 1.0, p.fg);
        }
        ui.label(semibold(title, size));
    });
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    if !st.init && !app.accounts.is_empty() {
        st.init = true;
        st.picked = app.accounts.iter().filter(|a| a.valid).map(|a| a.user_id).collect();
    }
    if let Some(place) = PRESET.lock().take() {
        st.preset = Some(Task::spawn(&ctx, async move {
            let u = games::universe_for_place(place).await?;
            let mut c = games::game_cards(&[u]).await?.into_iter().next().ok_or_else(|| anyhow::anyhow!("Couldn't find that place."))?;
            c.place_id = place;
            Ok(c)
        }));
    }
    if let Some(t) = &mut st.preset {
        if let Some(r) = t.take() {
            st.preset = None;
            if let Ok(c) = r {
                st.picker.value = Some(c);
            }
        }
    }
    if let Some(t) = &mut st.running {
        if let Some(r) = t.take() {
            st.running = None;
            match r {
                Ok(n) => log(&format!("Multi-launch finished: started {n} accounts.")),
                Err(e) => st.error = Some(e),
            }
        }
    }
    if let Some(t) = &mut st.befriend {
        if let Some(r) = t.take() {
            st.befriend = None;
            match r {
                Ok(n) => log(&format!("Make Friends finished: {n} pairs done.")),
                Err(e) => st.error = Some(e),
            }
        }
    }
    if let Some(t) = &mut st.follow_task {
        if let Some(r) = t.take() {
            st.follow_task = None;
            if let Err(e) = r {
                st.error = Some(e);
            }
        }
    }
    widgets::page_header(ui, "Alt tools", Some("Run several accounts together."), |_| {});
    if let Some(e) = &st.error {
        widgets::notice(ui, e.clone(), true);
        ui.add_space(12.0);
    }
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        profiles(app, st, ui);
    });
    ui.add_space(16.0);
    // Multi-launch.
    egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.line)).corner_radius(12).inner_margin(20).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 16.0;
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            titled(ui, Some(ic::PLAY), "Multi-launch", 14.0);
            ui.label(RichText::new("Put several of your accounts into the same server, with room for all of them.").size(12.0).color(p.mute));
        });
        let w = ui.available_width();
        let wide = w > 700.0;
        let left = if wide { (w - 16.0) / 2.4 } else { w };
        let left_col = |ui: &mut Ui, st: &mut State| {
            ui.vertical(|ui| {
                ui.set_width(left);
                ui.spacing_mut().item_spacing.y = 6.0;
                let hint = if st.picked.is_empty() { "Pick at least one".to_string() } else { format!("{} picked", st.picked.len()) };
                step(ui, 1, "Accounts", Some(&hint));
                account_picker(ui, app, &mut st.picked);
                ui.add_space(16.0);
                step(ui, 3, "Server", None);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (i, (_, l, d)) in STRATEGIES.iter().enumerate() {
                        if widgets::pill(ui, l, None, st.strategy == i).on_hover_text(*d).clicked() {
                            st.strategy = i;
                        }
                    }
                });
                ui.label(RichText::new(STRATEGIES[st.strategy].2).size(11.0).color(p.mute));
            });
        };
        if wide {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                left_col(ui, st);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    step(ui, 2, "Game", None);
                    st.picker.show(ui);
                });
            });
        } else {
            left_col(ui, st);
            step(ui, 2, "Game", None);
            st.picker.show(ui);
        }
        let r = ui.cursor();
        ui.painter().hline(r.left()..=r.left() + w, r.top(), Stroke::new(1.0, p.line));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let busy = st.running.is_some();
            let n = st.picked.len();
            let label = if busy {
                "Launching…".to_string()
            } else {
                format!("Launch {} {}", if n > 0 { n.to_string() } else { String::new() }, if n == 1 { "account" } else { "accounts" })
            };
            let go = btn_ex(ui, Variant::Primary, Some(ic::PLAY), &label, n > 0 && st.picker.value.is_some() && !busy).clicked();
            let hint = if n == 0 {
                "Pick at least one account.".to_string()
            } else if let Some(g) = &st.picker.value {
                format!("{} · {}", g.name, STRATEGIES[st.strategy].1.to_lowercase())
            } else {
                "Pick a game.".into()
            };
            ui.label(RichText::new(hint).size(12.0).color(p.mute));
            if go {
                if let Some(g) = &st.picker.value {
                    st.error = None;
                    st.steps_from = LOG.lock().len();
                    let profile = LaunchProfile { user_ids: st.picked.clone(), target: g.place_id.to_string(), strategy: STRATEGIES[st.strategy].0.into(), ..Default::default() };
                    st.running = Some(Task::spawn(&ctx, run_profile(profile, 5)));
                }
            }
        });
        let steps: Vec<String> = {
            let l = LOG.lock();
            l.iter().skip(st.steps_from.min(l.len())).rev().take(6).rev().cloned().collect()
        };
        if st.steps_from > 0 || st.running.is_some() {
            if !steps.is_empty() {
                egui::Frame::new().fill(p.ink.gamma_multiply(0.4)).stroke(Stroke::new(1.0, p.line)).corner_radius(6).inner_margin(12).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 2.0;
                    for s in steps {
                        ui.label(RichText::new(s).monospace().size(11.0).color(p.dim));
                    }
                });
            }
        }
    });
    ui.add_space(16.0);
    let w = ui.available_width();
    let two = w > 900.0;
    let half = if two { (w - 16.0) / 2.0 } else { w };
    let mut cards: Vec<Box<dyn FnMut(&mut Ui, &mut State, &mut App)>> = vec![
        Box::new(|ui, st, app| follow_card(ui, st, app)),
        Box::new(|ui, _, _| windows_card(ui)),
        Box::new(|ui, st, app| friends_card(ui, st, app)),
        Box::new(|ui, _, _| log_card(ui)),
    ];
    for pair in cards.chunks_mut(if two { 2 } else { 1 }) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            for c in pair.iter_mut() {
                ui.vertical(|ui| {
                    ui.set_width(half);
                    card(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 10.0;
                        c(ui, st, app);
                    });
                });
            }
        });
        ui.add_space(16.0);
    }
    profile_editor(app, st, &ctx);
}

fn follow_card(ui: &mut Ui, st: &mut State, app: &mut App) {
    let p = widgets::pal(ui);
    titled(ui, None, "Follow a player", 13.0);
    ui.label(RichText::new("Join whatever server someone is in, with your active account.").size(12.0).color(p.mute));
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let w = ui.available_width() - 70.0;
        widgets::input(ui, &mut st.follow, "Username", w);
        if btn_ex(ui, Variant::Secondary, None, "Join", !st.follow.trim().is_empty() && app.active_id().is_some() && st.follow_task.is_none()).clicked() {
            if let Some(uid) = app.active_id() {
                let name = st.follow.trim().to_string();
                log(&format!("Following @{name}…"));
                st.follow_task = Some(Task::spawn(ui.ctx(), async move {
                    let u = ruvai_core::api::lookup_user(&name).await?;
                    instances::launch_target(uid, Some(Target::follow(u.user_id)), ruvai_core::engine::no_progress()).await?;
                    Ok(())
                }));
            }
        }
    });
}

fn windows_card(ui: &mut Ui) {
    let p = widgets::pal(ui);
    titled(ui, Some(ic::GRID2X2), "Windows", 13.0);
    ui.label(RichText::new("Window tools (tiling and anti-AFK) are Windows-only for now. On Linux each client runs in its own window you can arrange with your desktop's tiling.").size(12.0).color(p.mute));
}

fn friends_card(ui: &mut Ui, st: &mut State, app: &mut App) {
    let p = widgets::pal(ui);
    titled(ui, Some(ic::USER_PLUS), "Make Friends", 13.0);
    ui.label(RichText::new("Friends your saved accounts with each other: one sends the request, the other accepts.").size(12.0).color(p.mute));
    account_picker(ui, app, &mut st.mf_ids);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if widgets::tab_button(ui, "Everyone with everyone", None, !st.star).clicked() {
            st.star = false;
        }
        if widgets::tab_button(ui, "Everyone with one", None, st.star).clicked() {
            st.star = true;
        }
        if st.star {
            let names: Vec<String> = st.mf_ids.iter().filter_map(|id| app.accounts.iter().find(|a| a.user_id == *id)).map(|a| a.label().to_string()).collect();
            if !names.is_empty() {
                let refs: Vec<&str> = names.iter().map(String::as_str).collect();
                st.center = st.center.min(refs.len() - 1);
                widgets::select(ui, "mf-center", &mut st.center, &refs, 160.0);
            }
        }
    });
    let busy = st.befriend.is_some();
    if btn_ex(ui, Variant::Secondary, Some(ic::USERS), if busy { "Working…" } else { "Make friends" }, st.mf_ids.len() >= 2 && !busy).clicked() {
        let ids = st.mf_ids.clone();
        let center = st.star.then(|| ids.get(st.center).copied()).flatten();
        log("Make Friends started.");
        st.befriend = Some(Task::spawn(ui.ctx(), async move {
            match center {
                // Star: everyone befriends the centre account, one pair at a time.
                Some(c) => {
                    let mut n = 0;
                    for id in ids.iter().filter(|i| **i != c) {
                        n += ruvai_core::api::social::befriend_accounts(&[c, *id]).await.unwrap_or(0);
                    }
                    Ok(n)
                }
                None => ruvai_core::api::social::befriend_accounts(&ids).await,
            }
        }));
    }
}

fn log_card(ui: &mut Ui) {
    let p = widgets::pal(ui);
    titled(ui, None, "Activity log", 13.0);
    egui::Frame::new().fill(p.ink).stroke(Stroke::new(1.0, p.line)).corner_radius(6).inner_margin(12).show(ui, |ui| {
        ui.set_width(ui.available_width());
        egui::ScrollArea::vertical().id_salt("tools-log").max_height(200.0).min_scrolled_height(200.0).stick_to_bottom(true).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let l = LOG.lock().clone();
            if l.is_empty() {
                ui.label(RichText::new("Launches, rejoins and tool results show up here.").monospace().size(11.0).color(p.mute));
            }
            ui.spacing_mut().item_spacing.y = 2.0;
            for line in l {
                ui.add(egui::Label::new(RichText::new(line).monospace().size(11.0).color(p.dim)).wrap().selectable(true));
            }
        });
    });
}

fn profiles(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let now = ui.input(|i| i.time);
    ui.horizontal(|ui| {
        ui.label(semibold("Launch profiles", 13.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if btn(ui, Variant::Ghost, Some(ic::PLUS), "New").clicked() {
                st.editing = Some(LaunchProfile { id: format!("{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0)), ..Default::default() });
            }
        });
    });
    ui.add_space(8.0);
    let list = settings::settings().profiles;
    if list.is_empty() {
        ui.label(RichText::new("Save a group of accounts + a game, then start them all with one click — here or from the tray.").size(12.0).color(p.mute));
        return;
    }
    let gap = 12.0;
    let w = ui.available_width();
    let cols = ((w + gap) / (220.0 + gap)).floor().max(1.0) as usize;
    let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
    let mut delete = None;
    for row in list.chunks(cols) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for pr in row {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(cw, 60.0), Sense::hover());
                ui.painter().rect(r, 12, p.panel, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r.shrink(12.0)).layout(egui::Layout::left_to_right(egui::Align::Center)));
                child.spacing_mut().item_spacing.x = 12.0;
                let running = st.profile_running.as_ref().is_some_and(|(id, until)| *id == pr.id && *until > now);
                if widgets::play_button(&mut child, 36.0).on_hover_text(format!("Run {}", pr.name)).clicked() && !running {
                    st.profile_running = Some((pr.id.clone(), now + 4.0));
                    start_profile(pr.clone());
                }
                child.vertical(|ui| {
                    ui.set_width(cw - 24.0 - 48.0 - 52.0);
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.add(egui::Label::new(medium(&pr.name, 13.0)).truncate());
                    let strat = PROFILE_STRATEGIES.iter().find(|x| x.0 == pr.strategy).map(|x| x.1).unwrap_or("");
                    ui.add(egui::Label::new(RichText::new(format!("{} accounts · {strat}", pr.user_ids.len())).size(11.0).color(p.mute)).truncate());
                });
                if resp.hovered() || child.rect_contains_pointer(r) {
                    child.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if widgets::small_icon(ui, ic::TRASH2, 13.0, &format!("Delete {}", pr.name)).clicked() {
                            delete = Some((pr.id.clone(), pr.name.clone()));
                        }
                        if widgets::small_icon(ui, ic::PENCIL, 13.0, &format!("Edit {}", pr.name)).clicked() {
                            st.editing = Some(pr.clone());
                        }
                    });
                }
            }
        });
        ui.add_space(gap - ui.spacing().item_spacing.y);
    }
    if let Some((id, name)) = delete {
        app.ask(format!("Delete {name}?"), move |_| {
            SETTINGS.update(|s| s.profiles.retain(|x| x.id != id));
        });
    }
}

fn profile_editor(app: &App, st: &mut State, ctx: &egui::Context) {
    let Some(pr) = &mut st.editing else { return };
    let p = widgets::palette();
    let title = if pr.name.is_empty() { "New launch profile" } else { "Edit profile" };
    let mut done = None;
    let open = widgets::modal(ctx, "profile-editor", title, false, |ui| {
        ui.spacing_mut().item_spacing.y = 12.0;
        widgets::input(ui, &mut pr.name, "Name, e.g. Grind squad", f32::INFINITY);
        widgets::input(ui, &mut pr.target, "Place ID, game link or private server link", f32::INFINITY);
        let mut job = pr.job_id.clone().unwrap_or_default();
        widgets::input(ui, &mut job, "Server ID (optional)", f32::INFINITY);
        pr.job_id = (!job.trim().is_empty()).then(|| job.trim().to_string());
        ui.vertical(|ui| {
            ui.label(RichText::new("Accounts").size(12.0).color(p.dim));
            ui.add_space(4.0);
            account_picker(ui, app, &mut pr.user_ids);
        });
        let labels: Vec<&str> = PROFILE_STRATEGIES.iter().map(|x| x.1).collect();
        let mut i = PROFILE_STRATEGIES.iter().position(|x| x.0 == pr.strategy).unwrap_or(0);
        if widgets::select(ui, "profile-strategy", &mut i, &labels, ui.available_width()) {
            pr.strategy = PROFILE_STRATEGIES[i].0.into();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let ok = !pr.name.trim().is_empty() && !pr.target.trim().is_empty() && !pr.user_ids.is_empty();
            if btn_ex(ui, Variant::Primary, None, "Save profile", ok).clicked() {
                done = Some(true);
            }
            if widgets::ghost(ui, "Cancel").clicked() {
                done = Some(false);
            }
        });
    });
    if done == Some(true) {
        let pr = pr.clone();
        SETTINGS.update(|s| {
            match s.profiles.iter_mut().find(|x| x.id == pr.id) {
                Some(x) => *x = pr,
                None => s.profiles.push(pr),
            }
        });
    }
    if done.is_some() || !open {
        st.editing = None;
    }
}

/// Launch several accounts into one game, picking a server first.
pub async fn run_profile(p: LaunchProfile, stagger: u32) -> anyhow::Result<usize> {
    let first = p.user_ids.first().copied().ok_or_else(|| anyhow::anyhow!("Pick some accounts."))?;
    // Resolve links (share / private servers) once.
    let req = LaunchRequest { user_id: first, target: p.target.clone(), job_id: p.job_id.clone(), ..Default::default() };
    let target = if let Some(code) = ruvai_core::launch::share_code(&req.target) {
        let (place_id, link) = games::resolve_share_link(&code).await?;
        Target { place_id, link_code: Some(link), ..Default::default() }
    } else {
        ruvai_core::launch::parse_target(&req.target, req.job_id.as_deref())?
    };
    let mut target = target;
    let private = target.link_code.is_some() || target.access_code.is_some();
    if !private && target.job_id.is_none() && p.strategy != "any" {
        if let Some(s) = games::find_server(target.place_id, p.user_ids.len() as u64, &p.strategy).await? {
            target.job_id = Some(s.id);
        }
    }
    match &target.job_id {
        Some(j) => log(&format!("Picked server {}… for {} accounts.", &j[..j.len().min(8)], p.user_ids.len())),
        None if private => log("Joining the private server."),
        None => log("No server with room for everyone; each account picks its own."),
    }
    let mut n = 0;
    for (i, uid) in p.user_ids.iter().enumerate() {
        if i > 0 {
            tokio::time::sleep(std::time::Duration::from_secs(stagger as u64)).await;
        }
        let name = ruvai_core::accounts::ACCOUNTS.get(*uid).map(|a| a.label().to_string()).unwrap_or_else(|| uid.to_string());
        log(&format!("Launching {name} ({}/{})…", i + 1, p.user_ids.len()));
        match instances::launch_target(*uid, Some(target.clone()), ruvai_core::engine::no_progress()).await {
            Ok(_) => n += 1,
            Err(e) => {
                log(&format!("{name}: {e}"));
                notify("error", "Launch failed", e.to_string(), None)
            }
        }
    }
    Ok(n)
}

static PRESET: parking_lot::Mutex<Option<u64>> = parking_lot::Mutex::new(None);

/// Open the tools page with this place filled in (from the game panel).
pub fn preset_place(place_id: u64) {
    *PRESET.lock() = Some(place_id);
}

/// Run a saved launch profile in the background.
pub fn start_profile(p: LaunchProfile) {
    rt::spawn(async move {
        let name = p.name.clone();
        match run_profile(p, 5).await {
            Ok(n) => notify("success", format!("Profile “{name}”"), format!("Started {n} accounts"), None),
            Err(e) => notify("error", format!("Profile “{name}”"), e.to_string(), None),
        }
    });
}

/// Move a running client to another server of the same game.
pub fn hop(app: &mut App, pid: u32, user_id: u64, place_id: u64, current: Option<String>) {
    app.toast("info", "Server hop", "Looking for another server…");
    rt::spawn(async move {
        let mut cursor = None;
        let mut pick = None;
        for _ in 0..3 {
            match games::servers(place_id, cursor.as_deref(), false, false).await {
                Ok((list, next)) => {
                    let options: Vec<_> = list.into_iter().filter(|s| Some(&s.id) != current.as_ref() && s.playing < s.max_players).collect();
                    if !options.is_empty() {
                        pick = Some(options[rand_index(options.len())].id.clone());
                        break;
                    }
                    cursor = next;
                    if cursor.is_none() {
                        break;
                    }
                }
                Err(e) => {
                    notify("error", "Server hop", e.to_string(), None);
                    return;
                }
            }
        }
        let Some(job) = pick else {
            notify("warning", "Server hop", "No other server has room right now.", None);
            return;
        };
        instances::mark_hopping(pid);
        instances::kill(pid);
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        if let Err(e) = instances::launch_target(user_id, Some(Target::server(place_id, job)), ruvai_core::engine::no_progress()).await {
            notify("error", "Server hop", e.to_string(), None);
        }
    });
}

fn rand_index(n: usize) -> usize {
    (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0) as usize) % n.max(1)
}

/// Become (or stop being) the handler for roblox-player: / roblox: links.
pub fn register_handler(on: bool) -> anyhow::Result<()> {
    #[cfg(target_os = "linux")]
    {
        let apps = ruvai_core::paths::home().join(".local/share/applications");
        std::fs::create_dir_all(&apps)?;
        let desktop = apps.join("ruvai-links.desktop");
        let schemes = ["x-scheme-handler/roblox-player", "x-scheme-handler/roblox"];
        if on {
            // Remember the previous handlers to give links back later.
            for s in schemes {
                let prev = std::process::Command::new("xdg-mime").args(["query", "default", s]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
                if let Some(prev) = prev.filter(|p| !p.is_empty() && p != "ruvai-links.desktop") {
                    ruvai_core::settings::STATE.update(|st| {
                        st.previous_handlers.insert(s.to_string(), prev);
                    });
                }
            }
            let exec = if ruvai_core::paths::in_flatpak() {
                "flatpak run org.ruvai.Ruvai %u".to_string()
            } else {
                format!("\"{}\" %u", std::env::current_exe()?.display())
            };
            std::fs::write(
                &desktop,
                format!("[Desktop Entry]\nType=Application\nName=Ruvai (Roblox links)\nExec={exec}\nNoDisplay=true\nMimeType={};\n", schemes.join(";")),
            )?;
            for s in schemes {
                std::process::Command::new("xdg-mime").args(["default", "ruvai-links.desktop", s]).status()?;
            }
        } else {
            let prev = ruvai_core::settings::state().previous_handlers;
            for s in schemes {
                // Hand the link back to whatever had it before (nothing, if Ruvai
                // was the first).
                if let Some(target) = prev.get(s) {
                    let _ = std::process::Command::new("xdg-mime").args(["default", target, s]).status();
                }
            }
            let _ = std::fs::remove_file(desktop);
        }
        SETTINGS.update(|s| s.browser_launch = on);
        Ok(())
    }
    #[cfg(windows)]
    {
        let exe = std::env::current_exe()?;
        for scheme in ["roblox-player", "roblox"] {
            let base = format!(r"HKCU\Software\Classes\{scheme}");
            if on {
                let cmd = format!("\"{}\" \"%1\"", exe.display());
                std::process::Command::new("reg").args(["add", &base, "/ve", "/d", &format!("URL:{scheme}"), "/f"]).status()?;
                std::process::Command::new("reg").args(["add", &base, "/v", "URL Protocol", "/d", "", "/f"]).status()?;
                std::process::Command::new("reg").args(["add", &format!(r"{base}\shell\open\command"), "/ve", "/d", &cmd, "/f"]).status()?;
            } else {
                std::process::Command::new("reg").args(["delete", &base, "/f"]).status()?;
            }
        }
        SETTINGS.update(|s| s.browser_launch = on);
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let _ = on;
        anyhow::bail!("On macOS, link handling is set by the app bundle; open Ruvai.app once from /Applications.")
    }
}
