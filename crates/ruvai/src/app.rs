//! The window: sidebar, top bar (active account, running clients, install
//! progress), routing to pages, toasts, and core events.

use crate::pages;
use crate::rt::{RT, Task};
use crate::widgets::{self, pal};
use egui::{Color32, RichText, Ui};
use parking_lot::Mutex;
use ruvai_core::accounts::{ACCOUNTS, Account};
use ruvai_core::engine::{Phase, Progress};
use ruvai_core::events::{self, Event};
use ruvai_core::instances::{self, Instance, LaunchRequest};
use ruvai_core::settings;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq)]
pub enum Route {
    Home,
    Discover,
    Game(u64),
    PrivateServers,
    Party,
    Accounts,
    Tools,
    Friends,
    Chat,
    Inbox,
    Players,
    Profile(u64),
    Communities,
    Community(u64),
    Trades,
    Portfolio,
    Marketplace,
    Avatar,
    Stats,
    Flags,
    Mods,
    Settings,
    Droid,
}

impl Route {
    /// For `--page <name>`: open the app on a page.
    pub fn from_name(n: &str) -> Option<Self> {
        let id = |s: Option<&str>| s.and_then(|x| x.parse().ok());
        let mut parts = n.splitn(2, ':');
        Some(match (parts.next()?, parts.next()) {
            ("home", _) => Self::Home,
            ("discover", _) => Self::Discover,
            ("game", x) => Self::Game(id(x)?),
            ("servers", _) => Self::PrivateServers,
            ("party", _) => Self::Party,
            ("accounts", _) => Self::Accounts,
            ("tools", _) => Self::Tools,
            ("friends", _) => Self::Friends,
            ("chat", _) => Self::Chat,
            ("inbox", _) => Self::Inbox,
            ("players", _) => Self::Players,
            ("profile", x) => Self::Profile(id(x)?),
            ("communities", None) => Self::Communities,
            ("communities", x) => Self::Community(id(x)?),
            ("trades", _) => Self::Trades,
            ("portfolio", _) => Self::Portfolio,
            ("market", _) => Self::Marketplace,
            ("avatar", _) => Self::Avatar,
            ("stats", _) => Self::Stats,
            ("flags", _) => Self::Flags,
            ("mods", _) => Self::Mods,
            ("settings", _) => Self::Settings,
            ("droid", _) => Self::Droid,
            _ => return None,
        })
    }
}

pub const NAV: &[(&str, &[(Route, &str, &str)])] = &[
    ("Play", &[(Route::Home, "🏠", "Home"), (Route::Discover, "🧭", "Discover"), (Route::PrivateServers, "🔒", "Private servers"), (Route::Party, "🎉", "Party")]),
    ("Accounts", &[(Route::Accounts, "👥", "Accounts"), (Route::Tools, "🛠", "Multi-launch & tools")]),
    ("Social", &[(Route::Friends, "🤝", "Friends"), (Route::Chat, "💬", "Chat"), (Route::Inbox, "✉", "Inbox"), (Route::Players, "🔎", "Players"), (Route::Communities, "🏛", "Communities")]),
    ("Economy", &[(Route::Trades, "🔁", "Trades"), (Route::Portfolio, "📈", "Portfolio"), (Route::Marketplace, "🛒", "Marketplace")]),
    ("You", &[(Route::Avatar, "🧍", "Avatar"), (Route::Stats, "⏱", "Playtime & recap")]),
    ("Client", &[(Route::Flags, "🚩", "Fast flags"), (Route::Mods, "🎨", "Mods"), (Route::Settings, "⚙", "Settings"), (Route::Droid, "🧪", "Ruvai Droid")]),
];

struct Toast {
    title: String,
    body: String,
    kind: String,
    until: f64,
}

pub struct App {
    pub ctx: egui::Context,
    pub route: Route,
    back: Vec<Route>,
    pub accounts: Vec<Account>,
    pub instances: Vec<Instance>,
    events: tokio::sync::broadcast::Receiver<Event>,
    progress: Arc<Mutex<Option<Progress>>>,
    launches: Vec<(String, Task<Instance>)>,
    toasts: Vec<Toast>,
    applied_theme: (String, String, f32),
    pub pages: pages::Pages,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        let s = settings::settings();
        crate::theme::apply(&cc.egui_ctx, &s.theme, &s.custom_accent, s.ui_scale);
        // Pick an active account if there isn't one.
        let accounts = ACCOUNTS.list();
        if settings::state().active_user_id.is_none_or(|u| !ACCOUNTS.has(u)) {
            if let Some(a) = accounts.first() {
                ruvai_core::api::set_active(a.user_id);
            }
        }
        let route = if accounts.is_empty() { Route::Accounts } else { Route::Home };
        let app = Self {
            ctx: cc.egui_ctx.clone(),
            route,
            back: vec![],
            accounts,
            instances: instances::list(),
            events: events::subscribe(),
            progress: Arc::new(Mutex::new(None)),
            launches: vec![],
            toasts: vec![],
            applied_theme: (s.theme.clone(), s.custom_accent.clone(), s.ui_scale),
            pages: pages::Pages::default(),
        };
        crate::background::start(&cc.egui_ctx);
        app
    }

    // ── Actions pages use ───────────────────────────────────────────────

    pub fn open(&mut self, r: Route) {
        if r != self.route {
            self.back.push(std::mem::replace(&mut self.route, r));
            if self.back.len() > 30 {
                self.back.remove(0);
            }
        }
    }

    pub fn go_back(&mut self) {
        if let Some(r) = self.back.pop() {
            self.route = r;
        }
    }

    pub fn toast(&mut self, kind: &str, title: impl Into<String>, body: impl Into<String>) {
        let now = self.ctx.input(|i| i.time);
        self.toasts.push(Toast { title: title.into(), body: body.into(), kind: kind.into(), until: now + 5.0 });
        if self.toasts.len() > 5 {
            self.toasts.remove(0);
        }
    }

    pub fn active_id(&self) -> Option<u64> {
        settings::state().active_user_id
    }

    pub fn set_active(&mut self, user_id: u64) {
        ruvai_core::api::set_active(user_id);
        self.pages.account_changed();
        ruvai_core::warm::prime(user_id);
    }

    pub fn refresh_accounts(&mut self) {
        self.accounts = ACCOUNTS.list();
    }

    fn progress_fn(&self) -> ruvai_core::engine::ProgressFn {
        let (slot, ctx) = (self.progress.clone(), self.ctx.clone());
        Arc::new(move |p: Progress| {
            *slot.lock() = Some(p);
            ctx.request_repaint();
        })
    }

    /// Launch an account.
    pub fn launch(&mut self, req: LaunchRequest) {
        let label = ACCOUNTS.get(req.user_id).map(|a| a.label().to_string()).unwrap_or_default();
        let progress = self.progress_fn();
        let task = Task::spawn(&self.ctx, instances::launch(req, progress));
        self.launches.push((label, task));
    }

    /// Launch the active account into a place (or a specific server).
    pub fn play(&mut self, place_id: u64, job_id: Option<String>) {
        match self.active_id() {
            Some(uid) => self.launch(LaunchRequest { user_id: uid, target: place_id.to_string(), job_id, ..Default::default() }),
            None => self.toast("error", "No account", "Add an account first."),
        }
    }

    pub fn launch_raw(&mut self, uri: String) {
        let progress = self.progress_fn();
        let task = Task::spawn(&self.ctx, async move { instances::launch_raw_uri(&uri, progress).await });
        self.launches.push(("Browser".into(), task));
    }

    pub fn launching(&self) -> bool {
        !self.launches.is_empty()
    }

    // ── Frame ───────────────────────────────────────────────────────────

    fn pump(&mut self) {
        while let Ok(e) = self.events.try_recv() {
            match e {
                Event::InstancesChanged | Event::Activity(_) => self.instances = instances::list(),
                Event::Progress(p) => *self.progress.lock() = Some(p),
                Event::Notice(n) => {
                    let s = settings::settings();
                    if s.notifications.enabled {
                        crate::background::desktop_notify(&n.title, &n.body);
                    }
                    self.toast(&n.kind, n.title, n.body);
                }
                Event::ShowWindow => {
                    self.ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    self.ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                Event::AccountsChanged => self.refresh_accounts(),
            }
        }
        let mut done = vec![];
        for (i, (label, t)) in self.launches.iter_mut().enumerate() {
            if let Some(r) = t.take() {
                done.push((i, label.clone(), r));
            }
        }
        for (i, label, r) in done.into_iter().rev() {
            self.launches.remove(i);
            match r {
                Ok(_) => {
                    self.instances = instances::list();
                    self.toast("success", "Launched", format!("{label} is starting"));
                }
                Err(e) => self.toast("error", format!("Couldn't launch {label}"), e),
            }
        }
        if self.launches.is_empty() {
            let mut p = self.progress.lock();
            if p.as_ref().is_some_and(|p| matches!(p.phase, Phase::Ready | Phase::Error)) {
                *p = None;
            }
        }
        let s = settings::settings();
        let key = (s.theme.clone(), s.custom_accent.clone(), s.ui_scale);
        if key != self.applied_theme {
            crate::theme::apply(&self.ctx, &key.0, &key.1, key.2);
            self.applied_theme = key;
        }
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("◆").color(p.accent).size(20.0));
            ui.label(RichText::new("Ruvai").size(20.0).strong());
        });
        ui.add_space(8.0);
        // Active account switcher.
        let active = self.active_id();
        let current = self.accounts.iter().find(|a| Some(a.user_id) == active).map(|a| a.label().to_string());
        egui::ComboBox::from_id_salt("active-account")
            .width(ui.available_width() - 4.0)
            .selected_text(current.unwrap_or_else(|| "No account".into()))
            .show_ui(ui, |ui| {
                for a in self.accounts.clone() {
                    let mark = if a.valid { "" } else { "  ⚠ signed out" };
                    if ui.selectable_label(Some(a.user_id) == active, format!("{}{mark}", a.label())).clicked() {
                        self.set_active(a.user_id);
                    }
                }
                ui.separator();
                if ui.button("➕ Add account").clicked() {
                    self.open(Route::Accounts);
                }
            });
        ui.add_space(6.0);
        let hidden = settings::settings().sidebar.hidden;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for (group, items) in NAV {
                ui.add_space(6.0);
                ui.label(RichText::new(*group).size(11.0).color(p.muted));
                for (route, icon, label) in *items {
                    if hidden.iter().any(|h| h == label) {
                        continue;
                    }
                    let selected = &self.route == route
                        || matches!((&self.route, route), (Route::Game(_), Route::Discover) | (Route::Profile(_), Route::Players) | (Route::Community(_), Route::Communities));
                    let text = RichText::new(format!("{icon}  {label}")).color(if selected { p.accent } else { p.text });
                    let resp = ui.add_sized([ui.available_width(), 28.0], egui::Button::selectable(selected, text).frame_when_inactive(false));
                    if resp.clicked() {
                        self.open(route.clone());
                    }
                }
            }
        });
    }

    fn topbar(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        ui.horizontal(|ui| {
            if !self.back.is_empty() && ui.button("←").on_hover_text("Back").clicked() {
                self.go_back();
            }
            let engine = ruvai_core::engine::EngineKind::current();
            widgets::small(ui, engine.label());
            let warm = ruvai_core::warm::status();
            if settings::settings().warm_start {
                let (c, t) = if warm.engine_ready { (Color32::from_rgb(80, 200, 120), "Warm") } else { (p.muted, "Warming") };
                widgets::dot(ui, c);
                ui.label(RichText::new(t).size(12.0).color(p.muted)).on_hover_text(if warm.note.is_empty() {
                    "Getting the engine ready in the background".to_string()
                } else {
                    format!("{}\n{} MB of client files cached", warm.note, warm.files_cached_mb)
                });
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !self.instances.is_empty() && widgets::danger(ui, "Close all").clicked() {
                    instances::kill_all();
                }
                for inst in self.instances.clone().iter().rev() {
                    let (c, state) = match inst.status {
                        instances::Status::InGame => (Color32::from_rgb(80, 200, 120), "in game"),
                        instances::Status::Menu => (Color32::from_rgb(70, 160, 255), "menu"),
                        instances::Status::Starting => (p.muted, "starting"),
                    };
                    let r = widgets::card(ui, |ui| {
                        ui.horizontal(|ui| {
                            widgets::dot(ui, c);
                            ui.label(RichText::new(&inst.username).strong());
                            widgets::small(ui, state);
                            ui.button("✕").on_hover_text("Close this client").clicked()
                        })
                        .inner
                    });
                    if r {
                        instances::kill(inst.pid);
                    }
                }
            });
        });
        let prog = self.progress.lock().clone();
        if let Some(pr) = prog.filter(|_| self.launching()) {
            let frac = if pr.total > 0 { pr.done as f32 / pr.total as f32 } else { 0.0 };
            ui.add(egui::ProgressBar::new(frac).text(pr.message.clone()).animate(pr.total == 0).desired_height(16.0));
        } else if self.launching() {
            ui.add(egui::ProgressBar::new(0.0).text("Launching…").animate(true).desired_height(16.0));
        }
    }

    fn toasts(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        self.toasts.retain(|t| t.until > now);
        if self.toasts.is_empty() {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
        egui::Area::new(egui::Id::unique("toasts")).anchor(egui::Align2::RIGHT_BOTTOM, [-16.0, -16.0]).show(ctx, |ui| {
            let p = pal(ui);
            for t in &self.toasts {
                let accent = match t.kind.as_str() {
                    "error" => Color32::from_rgb(255, 90, 90),
                    "warning" => Color32::from_rgb(255, 190, 70),
                    "success" => Color32::from_rgb(80, 200, 120),
                    _ => p.accent,
                };
                egui::Frame::new().fill(p.panel).stroke(egui::Stroke::new(1.0, accent)).corner_radius(10).inner_margin(10).show(ui, |ui| {
                    ui.set_max_width(320.0);
                    ui.label(RichText::new(&t.title).strong().color(accent));
                    if !t.body.is_empty() {
                        ui.label(&t.body);
                    }
                });
                ui.add_space(6.0);
            }
        });
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.pump();
        let ctx = ui.ctx().clone();
        let p = pal(ui);
        egui::Panel::left("nav")
            .exact_size(210.0)
            .frame(egui::Frame::new().fill(p.panel).inner_margin(10))
            .show(ui, |ui| self.sidebar(ui));
        egui::Panel::top("top")
            .frame(egui::Frame::new().fill(p.bg).inner_margin(egui::Margin::symmetric(16, 8)))
            .show(ui, |ui| self.topbar(ui));
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.bg).inner_margin(16)).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).id_salt(format!("{:?}", std::mem::discriminant(&self.route))).show(ui, |ui| {
                pages::show(self, ui);
            });
        });
        self.toasts(&ctx);
        // Keep the running list and warm status fresh.
        if !self.instances.is_empty() || self.launching() {
            ctx.request_repaint_after(std::time::Duration::from_secs(1));
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs(5));
        }
        let _ = &RT;
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        ruvai_core::playtime::flush();
    }
}
