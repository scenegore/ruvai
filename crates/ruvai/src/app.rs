//! The window, laid out like Kuro's Shell: a title bar (sidebar toggle, mark,
//! search, notifications, window buttons), a grouped sidebar with the
//! account chip at the bottom, and the page with its hub tabs on top.

use crate::icon_codes as ic;
use crate::pages;
use crate::rt::{RT, Task};
use crate::widgets::{self, font, font_icon, font_medium, font_semibold, pal};
use egui::{Align2, Color32, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};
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
    Avatar,
    PrivateServers,
    Stats,
    Recap,
    Screenshots,
    Friends,
    Party,
    Activity,
    Players,
    Profile(u64),
    Chat,
    Inbox,
    Communities,
    Community(u64),
    Marketplace,
    Tracked,
    Trades,
    Portfolio,
    Accounts,
    Tools,
    Macros,
    Flags,
    Settings,
    Game(u64),
    Droid,
}

impl Route {
    /// For `--page <name>`: open the app on a page.
    pub fn from_name(n: &str) -> Option<Self> {
        let id = |s: Option<&str>| s.and_then(|x| x.parse().ok());
        let mut parts = n.trim_start_matches('/').splitn(2, [':', '/']);
        Some(match (parts.next()?, parts.next()) {
            ("" | "home", _) => Self::Home,
            ("discover", _) => Self::Discover,
            ("avatar", _) => Self::Avatar,
            ("servers", _) => Self::PrivateServers,
            ("stats", _) => Self::Stats,
            ("recap", _) => Self::Recap,
            ("screenshots", _) => Self::Screenshots,
            ("friends", _) => Self::Friends,
            ("party", _) => Self::Party,
            ("activity", _) => Self::Activity,
            ("players", _) => Self::Players,
            ("profile" | "user", x) => Self::Profile(id(x)?),
            ("chat", _) => Self::Chat,
            ("inbox", _) => Self::Inbox,
            ("communities", None) => Self::Communities,
            ("communities", x) => Self::Community(id(x)?),
            ("market" | "marketplace", _) => Self::Marketplace,
            ("tracked", _) => Self::Tracked,
            ("trades", _) => Self::Trades,
            ("portfolio", _) => Self::Portfolio,
            ("accounts", _) => Self::Accounts,
            ("tools", _) => Self::Tools,
            ("macros", _) => Self::Macros,
            ("flags" | "mods", _) => Self::Flags,
            ("settings", _) => Self::Settings,
            ("game", x) => Self::Game(id(x)?),
            ("droid", _) => Self::Droid,
            _ => return None,
        })
    }

    /// Kuro's path for this page (sidebar prefs use these).
    pub fn path(&self) -> String {
        match self {
            Self::Home => "/".into(),
            Self::Discover => "/discover".into(),
            Self::Avatar => "/avatar".into(),
            Self::PrivateServers => "/servers".into(),
            Self::Stats => "/stats".into(),
            Self::Recap => "/recap".into(),
            Self::Screenshots => "/screenshots".into(),
            Self::Friends => "/friends".into(),
            Self::Party => "/party".into(),
            Self::Activity => "/activity".into(),
            Self::Players => "/players".into(),
            Self::Profile(id) => format!("/user/{id}"),
            Self::Chat => "/chat".into(),
            Self::Inbox => "/inbox".into(),
            Self::Communities => "/communities".into(),
            Self::Community(id) => format!("/communities/{id}"),
            Self::Marketplace => "/marketplace".into(),
            Self::Tracked => "/tracked".into(),
            Self::Trades => "/trades".into(),
            Self::Portfolio => "/portfolio".into(),
            Self::Accounts => "/accounts".into(),
            Self::Tools => "/tools".into(),
            Self::Macros => "/macros".into(),
            Self::Flags => "/flags".into(),
            Self::Settings => "/settings".into(),
            Self::Game(id) => format!("/game/{id}"),
            Self::Droid => "/droid".into(),
        }
    }
}

pub struct NavItem {
    pub route: Route,
    pub label: &'static str,
    pub icon: &'static str,
    /// Can't be hidden.
    pub pinned: bool,
    /// Pages grouped under this button, shown as tabs on top of the page.
    pub tabs: &'static [(Route, &'static str)],
}

const fn item(route: Route, label: &'static str, icon: &'static str) -> NavItem {
    NavItem { route, label, icon, pinned: false, tabs: &[] }
}

/// The sidebar, same groups and order as Kuro.
pub static NAV: &[&[NavItem]] = &[
    &[
        NavItem { pinned: true, ..item(Route::Home, "Home", ic::HOME) },
        item(Route::Discover, "Discover", ic::COMPASS),
        item(Route::Avatar, "Avatar", ic::SHIRT),
        item(Route::PrivateServers, "Private servers", ic::SERVER),
        NavItem {
            tabs: &[(Route::Stats, "Playtime"), (Route::Recap, "Year in review"), (Route::Screenshots, "Screenshots")],
            ..item(Route::Stats, "Playtime", ic::BAR_CHART3)
        },
    ],
    &[
        NavItem {
            tabs: &[(Route::Friends, "Friends"), (Route::Party, "Party"), (Route::Activity, "Activity"), (Route::Players, "Find players")],
            ..item(Route::Friends, "People", ic::USERS)
        },
        NavItem { tabs: &[(Route::Chat, "Chat"), (Route::Inbox, "Inbox")], ..item(Route::Chat, "Messages", ic::MESSAGE_SQUARE) },
        item(Route::Communities, "Communities", ic::USERS_ROUND),
        NavItem {
            tabs: &[(Route::Marketplace, "Marketplace"), (Route::Tracked, "Tracked"), (Route::Trades, "Trades"), (Route::Portfolio, "Portfolio")],
            ..item(Route::Marketplace, "Market", ic::SHOPPING_BAG)
        },
    ],
    &[
        item(Route::Accounts, "Accounts", ic::USER_COG),
        NavItem { tabs: &[(Route::Tools, "Tools"), (Route::Macros, "Macros")], ..item(Route::Tools, "Alt tools", ic::WRENCH) },
        item(Route::Flags, "Mods & flags", ic::FLAG),
        NavItem { pinned: true, ..item(Route::Settings, "Settings", ic::SETTINGS) },
    ],
];

/// The compact layouts' five hubs; each shows its pages as tabs.
pub struct Hub {
    pub label: &'static str,
    pub icon: &'static str,
    pub tabs: &'static [(Route, &'static str)],
}

pub static HUBS: &[Hub] = &[
    Hub {
        label: "Play",
        icon: ic::GAMEPAD2,
        tabs: &[
            (Route::Home, "Home"),
            (Route::Discover, "Discover"),
            (Route::PrivateServers, "Servers"),
            (Route::Stats, "Playtime"),
            (Route::Recap, "Recap"),
            (Route::Screenshots, "Screenshots"),
        ],
    },
    Hub {
        label: "People",
        icon: ic::USERS,
        tabs: &[
            (Route::Friends, "Friends"),
            (Route::Activity, "Activity"),
            (Route::Chat, "Chat"),
            (Route::Inbox, "Inbox"),
            (Route::Party, "Party"),
            (Route::Communities, "Communities"),
            (Route::Players, "Find"),
        ],
    },
    Hub {
        label: "Market",
        icon: ic::SHOPPING_BAG,
        tabs: &[(Route::Marketplace, "Market"), (Route::Tracked, "Tracked"), (Route::Trades, "Trades"), (Route::Portfolio, "Portfolio"), (Route::Avatar, "Avatar")],
    },
    Hub { label: "Accounts", icon: ic::USER_COG, tabs: &[(Route::Accounts, "Accounts"), (Route::Tools, "Alt tools"), (Route::Macros, "Macros")] },
    Hub { label: "Settings", icon: ic::SETTINGS, tabs: &[(Route::Settings, "Settings"), (Route::Flags, "Mods & flags")] },
];

/// Which hub a route lives in.
pub fn hub_of(r: &Route) -> usize {
    if let Some(i) = HUBS.iter().position(|h| h.tabs.iter().any(|(t, _)| t == r)) {
        return i;
    }
    match r {
        Route::Profile(_) | Route::Community(_) => 1,
        Route::Droid => 4,
        _ => 0,
    }
}

/// Compact layouts (rail + hubs) vs Kuro's classic sidebar.
pub fn compact() -> bool {
    settings::settings().layout != "classic"
}

impl NavItem {
    fn active(&self, r: &Route) -> bool {
        if self.tabs.iter().any(|(t, _)| t == r) || &self.route == r {
            return true;
        }
        matches!(
            (&self.route, r),
            (Route::Friends, Route::Profile(_)) | (Route::Communities, Route::Community(_)) | (Route::Discover, Route::Game(_)) | (Route::Settings, Route::Droid)
        )
    }
}

/// The sidebar as the user arranged it: their order in each group, hidden pages left out.
pub fn arrange_nav(include_hidden: bool) -> Vec<Vec<&'static NavItem>> {
    let prefs = settings::settings().sidebar;
    let rank = |r: &Route| prefs.order.iter().position(|p| *p == r.path()).unwrap_or(1000);
    NAV.iter()
        .map(|g| {
            let mut v: Vec<(usize, &NavItem)> = g.iter().enumerate().collect();
            v.sort_by_key(|(i, it)| (rank(&it.route), *i));
            v.into_iter()
                .map(|(_, it)| it)
                .filter(|it| include_hidden || it.pinned || !prefs.hidden.iter().any(|h| *h == it.route.path() || h == it.label))
                .collect::<Vec<_>>()
        })
        .filter(|g| !g.is_empty())
        .collect()
}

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
    launch_toast: Option<(bool, String, f64)>,
    toasts: Vec<Toast>,
    applied_theme: (String, String, f32),
    pub collapsed: bool,
    pub palette_open: bool,
    pub palette: crate::palette::State,
    bell_open: bool,
    headshots: crate::rt::Remote<std::collections::HashMap<u64, String>>,
    pub drawer: crate::drawer::Drawer,
    /// A yes/no question and what to do on yes (Kuro's confirm()).
    pub confirm: Option<(String, Box<dyn FnOnce(&mut App)>)>,
    /// Accounts picked in the account bar: Play launches all of them.
    pub selected_alts: Vec<u64>,
    last_in_hub: Vec<Option<Route>>,
    /// A page to open once something resolves (palette: place → game, @name → profile).
    pending_route: Option<Task<Route>>,
    want_size: Option<(Vec2, u32)>,
    /// First-run setup, shown instead of the normal window until finished.
    pub onboarding: Option<pages::onboarding::State>,
    pub pages: pages::Pages,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        crate::theme::install_fonts(&cc.egui_ctx);
        let s = settings::settings();
        crate::theme::apply(&cc.egui_ctx, &s.theme, &s.custom_accent, s.ui_scale);
        // Pick an active account if there isn't one.
        let accounts = ACCOUNTS.list();
        if settings::state().active_user_id.is_none_or(|u| !ACCOUNTS.has(u)) {
            if let Some(a) = accounts.first() {
                ruvai_core::api::set_active(a.user_id);
            }
        }
        let accounts_empty = accounts.is_empty();
        let route = if accounts.is_empty() { Route::Accounts } else { Route::Home };
        let collapsed = cc.egui_ctx.data_mut(|d| d.get_persisted::<bool>(egui::Id::unique("sidebar-collapsed"))).unwrap_or(false);
        let app = Self {
            ctx: cc.egui_ctx.clone(),
            route,
            back: vec![],
            accounts,
            instances: instances::list(),
            events: events::subscribe(),
            progress: Arc::new(Mutex::new(None)),
            launches: vec![],
            launch_toast: None,
            toasts: vec![],
            applied_theme: (s.theme.clone(), s.custom_accent.clone(), s.ui_scale),
            collapsed,
            palette_open: false,
            palette: Default::default(),
            bell_open: false,
            headshots: Default::default(),
            drawer: Default::default(),
            confirm: None,
            selected_alts: vec![],
            last_in_hub: vec![],
            pending_route: None,
            want_size: None,
            onboarding: (!settings::state().onboarded && accounts_empty).then(Default::default),
            pages: pages::Pages::default(),
        };
        crate::background::start(&cc.egui_ctx);
        app
    }

    // ── Actions pages use ───────────────────────────────────────────────

    pub fn open(&mut self, r: Route) {
        let h = hub_of(&r);
        if self.last_in_hub.len() < HUBS.len() {
            self.last_in_hub.resize(HUBS.len(), None);
        }
        self.last_in_hub[h] = Some(r.clone());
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
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    pub fn active_id(&self) -> Option<u64> {
        settings::state().active_user_id
    }

    pub fn active_account(&self) -> Option<&Account> {
        let id = self.active_id()?;
        self.accounts.iter().find(|a| a.user_id == id)
    }

    pub fn set_active(&mut self, user_id: u64) {
        ruvai_core::api::set_active(user_id);
        self.pages.account_changed();
        self.headshots.clear();
        ruvai_core::warm::prime(user_id);
    }

    pub fn refresh_accounts(&mut self) {
        self.accounts = ACCOUNTS.list();
        self.headshots.clear();
    }

    /// Show the first-run setup again.
    pub fn start_onboarding(&mut self) {
        self.onboarding = Some(Default::default());
    }

    pub fn toggle_sidebar(&mut self) {
        let layout = settings::settings().layout;
        if layout != "classic" {
            let next = if layout == "rail" { "rail-labels" } else { "rail" };
            settings::SETTINGS.update(|s| s.layout = next.into());
            return;
        }
        self.collapsed = !self.collapsed;
        let c = self.collapsed;
        self.ctx.data_mut(|d| d.insert_persisted(egui::Id::unique("sidebar-collapsed"), c));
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
        self.launch_toast = None;
    }

    /// Launch the active account into a place (or a specific server).
    pub fn play(&mut self, place_id: u64, job_id: Option<String>) {
        // Alts picked in the account bar all go (core spaces the launches out).
        let picked: Vec<u64> = self.selected_alts.iter().copied().filter(|id| self.accounts.iter().any(|a| a.user_id == *id)).collect();
        if picked.len() > 1 {
            for uid in picked {
                self.launch(LaunchRequest { user_id: uid, target: place_id.to_string(), job_id: job_id.clone(), ..Default::default() });
            }
            return;
        }
        match self.active_id() {
            Some(uid) => self.launch(LaunchRequest { user_id: uid, target: place_id.to_string(), job_id, ..Default::default() }),
            None => self.launch_toast = Some((true, "Add an account first (Accounts › Quick Login).".into(), f64::MAX)),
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

    /// Open a page once `fut` works out which one.
    pub fn open_when(&mut self, fut: impl std::future::Future<Output = anyhow::Result<Route>> + Send + 'static) {
        self.pending_route = Some(Task::spawn(&self.ctx, fut));
    }

    fn pump(&mut self) {
        if let Some(t) = &mut self.pending_route {
            if let Some(r) = t.take() {
                self.pending_route = None;
                match r {
                    Ok(route) => self.open(route),
                    Err(e) => self.toast("error", "Couldn't open that", e),
                }
            }
        }
        while let Ok(e) = self.events.try_recv() {
            match e {
                Event::InstancesChanged | Event::Activity(_) => self.instances = instances::list(),
                Event::Progress(p) => {
                    if !p.message.is_empty() {
                        crate::pages::tools::log(&p.message);
                    }
                    *self.progress.lock() = Some(p)
                }
                Event::Notice(n) => {
                    crate::pages::tools::log(&if n.body.is_empty() { n.title.clone() } else { format!("{}: {}", n.title, n.body) });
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
        let now = self.ctx.input(|i| i.time);
        for (i, label, r) in done.into_iter().rev() {
            self.launches.remove(i);
            match r {
                Ok(_) => {
                    self.instances = instances::list();
                    self.launch_toast = Some((false, format!("Launched Roblox as {label}"), now + 4.0));
                }
                Err(e) => self.launch_toast = Some((true, e, f64::MAX)),
            }
        }
        if self.launches.is_empty() {
            let mut p = self.progress.lock();
            if p.as_ref().is_some_and(|p| matches!(p.phase, Phase::Ready | Phase::Error)) {
                *p = None;
            }
        }
        let s = settings::settings();
        // Switching between compact and classic resizes the window to suit.
        let classic = s.layout == "classic";
        let sized_for = self.ctx.data_mut(|d| d.get_persisted::<bool>(egui::Id::unique("window-classic-v2")));
        if sized_for != Some(classic) {
            let (size, min) = if classic { (Vec2::new(1280.0, 820.0), Vec2::new(900.0, 600.0)) } else { (Vec2::new(760.0, 520.0), Vec2::new(640.0, 440.0)) };
            self.ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(min));
            if !self.ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
                self.want_size = Some((size, 60));
            }
            self.ctx.data_mut(|d| d.insert_persisted(egui::Id::unique("window-classic-v2"), classic));
        }
        // Window managers can drop a resize sent before the window is shown,
        // so keep asking for a moment until it sticks.
        if let Some((size, left)) = self.want_size {
            let now = self.ctx.input(|i| i.viewport().inner_rect.map(|r| r.size()));
            if left == 0 || now.is_some_and(|n| (n - size).length() < 2.0) {
                self.want_size = None;
            } else {
                self.ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
                self.want_size = Some((size, left - 1));
                self.ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
        }
        let key = (s.theme.clone(), s.custom_accent.clone(), s.ui_scale);
        if key != self.applied_theme {
            crate::theme::apply(&self.ctx, &key.0, &key.1, key.2);
            self.applied_theme = key;
        }
        // Shortcuts: Ctrl+K search, Ctrl+B sidebar.
        let (k, b) = self.ctx.input_mut(|i| {
            (i.consume_key(egui::Modifiers::COMMAND, egui::Key::K), i.consume_key(egui::Modifiers::COMMAND, egui::Key::B))
        });
        if k {
            self.palette_open = !self.palette_open;
            if self.palette_open {
                self.palette.reset();
            }
        }
        if b {
            self.toggle_sidebar();
        }
    }

    // ── Title bar ───────────────────────────────────────────────────────

    fn title_bar(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let rect = ui.max_rect();
        // Dragging the empty bar moves the window; double-click maximises.
        let bg = ui.interact(rect, ui.scope_id().with("titlebar"), Sense::click_and_drag());
        if bg.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        if bg.double_clicked() {
            let max = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
        }
        let h = rect.height();
        ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, p.line));
        let mut x = rect.left();
        let setup = self.onboarding.is_some();
        // Sidebar toggle.
        let tr = Rect::from_min_size(egui::pos2(x, rect.top()), Vec2::new(56.0, h - 1.0));
        let t = ui.interact(tr, ui.scope_id().with("toggle"), Sense::click());
        let layout = settings::settings().layout;
        let narrow = if layout == "classic" { self.collapsed } else { layout == "rail" };
        let icon = if narrow { ic::PANEL_LEFT_OPEN } else { ic::PANEL_LEFT_CLOSE };
        if !setup {
            widgets::paint_icon(ui, tr, icon, 17.0, if t.hovered() { p.fg } else { p.mute });
        }
        let tip = if layout == "classic" { format!("{} sidebar (Ctrl+B)", if narrow { "Expand" } else { "Collapse" }) } else { format!("{} labels (Ctrl+B)", if narrow { "Show" } else { "Hide" }) };
        if !setup && t.on_hover_text(tip).clicked() {
            self.toggle_sidebar();
        }
        x += 56.0;
        // Mark and wordmark.
        crate::brand::paint_mark(ui.painter(), Rect::from_center_size(egui::pos2(x + 9.0, rect.center().y), Vec2::splat(18.0)), p.fg);
        crate::brand::paint_wordmark(ui.painter(), egui::pos2(x + 26.0, rect.center().y), 11.0, p.fg);
        // Window buttons (right).
        let mut right = rect.right();
        let btns: [(&str, &str, u8); 3] = [(ic::X, "Close", 0), (ic::SQUARE, "Maximize", 1), (ic::MINUS, "Minimize", 2)];
        for (icon, label, kind) in btns {
            let r = Rect::from_min_max(egui::pos2(right - 44.0, rect.top()), egui::pos2(right, rect.bottom() - 1.0));
            let resp = ui.interact(r, ui.scope_id().with(label), Sense::click());
            let hov = resp.hovered();
            if hov {
                ui.painter().rect_filled(r, 0.0, if kind == 0 { p.fg } else { p.hover });
            }
            let c = if hov && kind == 0 { p.ink } else if hov { p.fg } else { p.dim };
            widgets::paint_icon(ui, r, icon, if kind == 1 { 11.0 } else { 14.0 }, c);
            if resp.on_hover_text(label).clicked() {
                let ctx = ui.ctx();
                match kind {
                    0 => {
                        if settings::settings().close_to_tray {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
                        } else {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                    1 => {
                        let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                        ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
                    }
                    _ => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                }
            }
            right -= 44.0;
        }
        if setup {
            return;
        }
        // Notification bell.
        let br = Rect::from_min_max(egui::pos2(right - 44.0, rect.top()), egui::pos2(right, rect.bottom() - 1.0));
        let bell = ui.interact(br, ui.scope_id().with("bell"), Sense::click());
        if bell.hovered() {
            ui.painter().rect_filled(br, 0.0, p.hover);
        }
        widgets::paint_icon(ui, br, ic::BELL, 14.0, if bell.hovered() { p.fg } else { p.dim });
        let unread = events::unread();
        if unread > 0 {
            let c = egui::pos2(br.right() - 13.0, br.top() + 11.0);
            ui.painter().circle_filled(c, 7.0, p.fg);
            let t = if unread > 9 { "9+".to_string() } else { unread.to_string() };
            ui.painter().text(c, Align2::CENTER_CENTER, t, font_semibold(9.0), p.ink);
        }
        if bell.on_hover_text("Notifications").clicked() {
            self.bell_open = !self.bell_open;
            events::mark_all_read();
        }
        // Search pill, centred in the space left.
        let left = x + 26.0 + 70.0;
        let compact = layout != "classic";
        let want: f32 = if compact { 340.0 } else { 288.0 };
        let w = want.min((right - 44.0 - left - 24.0).max(120.0)).min(ui.ctx().content_rect().width() * if compact { 0.46 } else { 0.36 });
        let cx = rect.center().x.clamp(left + w / 2.0 + 12.0, right - 44.0 - w / 2.0 - 12.0);
        let sr = Rect::from_center_size(egui::pos2(cx, rect.center().y), Vec2::new(w, 24.0));
        let s = ui.interact(sr, ui.scope_id().with("search"), Sense::click());
        ui.painter().rect(sr, 12, p.raise, Stroke::new(1.0, if s.hovered() { p.line_strong } else { p.line }), StrokeKind::Inside);
        let c = if s.hovered() { p.dim } else { p.mute };
        ui.painter().text(egui::pos2(sr.left() + 18.0, sr.center().y), Align2::CENTER_CENTER, ic::SEARCH, font_icon(12.0), c);
        let hint = if compact && w > 250.0 { "Play a game, link or player…" } else { "Search" };
        ui.painter().text(egui::pos2(sr.left() + 30.0, sr.center().y), Align2::LEFT_CENTER, hint, font(12.0), c);
        ui.painter().text(egui::pos2(sr.right() - 12.0, sr.center().y), Align2::RIGHT_CENTER, "Ctrl K", font(10.0), p.mute);
        if s.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.palette_open = true;
            self.palette.reset();
        }
        if self.bell_open {
            self.bell_popup(ui.ctx(), br);
        }
    }

    fn bell_popup(&mut self, ctx: &egui::Context, anchor: Rect) {
        let p = widgets::palette();
        let list = events::history();
        let mut join = None;
        let mut goto = None;
        let area = egui::Area::new(egui::Id::unique("bell-popup")).order(egui::Order::Foreground).fixed_pos(egui::pos2(anchor.right() - 320.0, anchor.bottom() + 4.0)).show(ctx, |ui| {
            egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.line_strong)).corner_radius(8).shadow(ctx.global_style().visuals.popup_shadow).show(ui, |ui| {
                ui.set_width(320.0);
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(widgets::semibold("Notifications", 12.0));
                        if !list.is_empty() {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                let r = ui.add(egui::Label::new(RichText::new("Clear").size(12.0).color(p.mute)).sense(Sense::click()));
                                if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                    events::clear_history();
                                }
                            });
                        }
                    });
                });
                widgets::line(ui);
                egui::ScrollArea::vertical().max_height(384.0).show(ui, |ui| {
                    if list.is_empty() {
                        egui::Frame::new().inner_margin(16).show(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new("Friends coming online, requests, trades and messages show up here.").size(12.0).color(p.mute)).wrap());
                        });
                    }
                    for n in &list {
                        let fill = if n.read { Color32::TRANSPARENT } else { p.raise };
                        let r = egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(12, 10)).show(ui, |ui| {
                            ui.set_width(296.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 12.0;
                                widgets::avatar(ui, n.notice.image.as_deref(), 32.0);
                                ui.vertical(|ui| {
                                    ui.set_width(200.0);
                                    ui.add(egui::Label::new(widgets::medium(&n.notice.title, 12.0)).truncate());
                                    if !n.notice.body.is_empty() {
                                        ui.add(egui::Label::new(RichText::new(&n.notice.body).size(11.0).color(p.mute)).truncate());
                                    }
                                });
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if let Some(place) = n.notice.place_id {
                                        if widgets::play_button(ui, 28.0).on_hover_text("Join").clicked() {
                                            join = Some((place, n.notice.job_id.clone()));
                                        }
                                    } else {
                                        ui.label(RichText::new(widgets::ago_short(n.at)).size(10.0).color(p.mute));
                                    }
                                });
                            });
                        });
                        if let Some(route) = n.notice.route.as_deref() {
                            if r.response.interact(Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                goto = Route::from_name(route);
                            }
                        }
                        widgets::line(ui);
                    }
                });
            });
        });
        if let Some((place, job)) = join {
            self.bell_open = false;
            self.play(place, job);
        }
        if let Some(r) = goto {
            self.bell_open = false;
            self.open(r);
        }
        let clicked_outside = ctx.input(|i| i.pointer.any_pressed()) && !area.response.contains_pointer() && !ctx.pointer_hover_pos().is_some_and(|pos| anchor.contains(pos));
        if clicked_outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.bell_open = false;
        }
    }

    // ── Sidebar ─────────────────────────────────────────────────────────

    fn sidebar(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let collapsed = self.collapsed;
        let full = ui.max_rect();
        ui.painter().vline(full.right() - 0.5, full.y_range(), Stroke::new(1.0, p.line));
        let chip_h = if collapsed { 57.0 } else { 61.0 };
        let nav_rect = Rect::from_min_max(full.min, egui::pos2(full.right() - 1.0, full.bottom() - chip_h));
        let mut nav_ui = ui.new_child(egui::UiBuilder::new().max_rect(nav_rect));
        egui::ScrollArea::vertical().id_salt("nav").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(&mut nav_ui, |ui| {
            let px = if collapsed { 8.0 } else { 10.0 };
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.add_space(8.0);
            let groups = arrange_nav(false);
            for (gi, group) in groups.iter().enumerate() {
                if gi > 0 {
                    ui.add_space(6.0);
                    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
                    let inset = if collapsed { px + 4.0 } else { px + 8.0 };
                    ui.painter().hline(r.left() + inset..=r.right() - inset, r.center().y, Stroke::new(1.0, p.line));
                    ui.add_space(6.0);
                }
                for it in group {
                    let on = it.active(&self.route);
                    let w = ui.available_width();
                    let (row, _) = ui.allocate_exact_size(Vec2::new(w, if collapsed { 44.0 } else { 38.0 }), Sense::hover());
                    let r = if collapsed {
                        Rect::from_center_size(row.center(), Vec2::splat(40.0))
                    } else {
                        Rect::from_min_max(egui::pos2(row.left() + px, row.top() + 1.0), egui::pos2(row.right() - px, row.bottom() - 1.0))
                    };
                    let resp = ui.interact(r, ui.scope_id().with(it.label), Sense::click());
                    let hov = resp.hovered();
                    if on {
                        ui.painter().add(egui::Shadow { offset: [0, 4], blur: 18, spread: 0, color: p.fg.gamma_multiply(0.22) }.as_shape(r.shrink(2.0), 12));
                        ui.painter().rect_filled(r, 12, p.fg);
                    } else if hov {
                        ui.painter().rect_filled(r, 12, p.raise);
                    }
                    let c = if on { p.ink } else if hov { p.fg } else { p.dim };
                    if collapsed {
                        widgets::paint_icon(ui, r, it.icon, 19.0, c);
                    } else {
                        ui.painter().text(egui::pos2(r.left() + 10.0 + 8.5, r.center().y), Align2::CENTER_CENTER, it.icon, font_icon(17.0), c);
                        let f = if on { font_medium(13.0) } else { font(13.0) };
                        ui.painter().text(egui::pos2(r.left() + 10.0 + 17.0 + 12.0, r.center().y), Align2::LEFT_CENTER, it.label, f, c);
                    }
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    let resp = if collapsed { resp.on_hover_text(it.label) } else { resp };
                    if resp.clicked() {
                        self.open(it.route.clone());
                    }
                }
            }
            ui.add_space(8.0);
        });
        // Account chip.
        let chip_area = Rect::from_min_max(egui::pos2(full.left(), full.bottom() - chip_h), egui::pos2(full.right() - 1.0, full.bottom()));
        ui.painter().hline(chip_area.x_range(), chip_area.top() + 0.5, Stroke::new(1.0, p.line));
        let inner = chip_area.shrink(8.0);
        let r = if collapsed { Rect::from_center_size(inner.center(), Vec2::splat(40.0)) } else { inner };
        self.account_chip(ui, r, collapsed);
    }

    /// Headshot URL for a saved account (all accounts are fetched together).
    pub fn headshot(&mut self, user_id: u64) -> Option<String> {
        self.headshots.poll();
        let ids: Vec<u64> = self.accounts.iter().map(|a| a.user_id).collect();
        if !ids.is_empty() {
            let ctx = self.ctx.clone();
            self.headshots.ensure(&ctx, || async move { Ok(ruvai_core::api::thumbnails(ruvai_core::api::Thumb::Headshot, &ids, "150x150").await) });
        }
        self.headshots.data.as_ref().and_then(|h| h.get(&user_id).cloned())
    }

    /// The active account: avatar, and name when there's room. Opens Accounts.
    fn account_chip(&mut self, ui: &mut Ui, r: Rect, collapsed: bool) {
        let p = pal(ui);
        let resp = ui.interact(r, ui.scope_id().with("chip"), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(r, 12, p.raise);
        }
        let active = self.active_account().cloned();
        let head = active.as_ref().and_then(|a| self.headshot(a.user_id));
        let av = if collapsed { Rect::from_center_size(r.center(), Vec2::splat(28.0)) } else { Rect::from_min_size(egui::pos2(r.left() + 8.0, r.center().y - 14.0), Vec2::splat(28.0)) };
        ui.painter().circle_filled(av.center(), 14.0, p.raise);
        match &head {
            Some(u) => {
                egui::Image::new(u.clone()).corner_radius(14).paint_at(ui, av);
            }
            None => {
                let initial = active.as_ref().map(|a| a.label().chars().next().unwrap_or('?').to_uppercase().to_string()).unwrap_or_else(|| "+".into());
                ui.painter().text(av.center(), Align2::CENTER_CENTER, initial, font_semibold(11.0), p.fg);
            }
        }
        ui.painter().circle_stroke(av.center(), 13.5, Stroke::new(1.0, p.line_strong));
        let (title, sub) = match &active {
            Some(a) => (a.label().to_string(), format!("@{}{}", a.username, if self.accounts.len() > 1 { format!(" · {}", self.accounts.len()) } else { String::new() })),
            None => ("Add an account".into(), "Quick Login".into()),
        };
        if !collapsed {
            let tx = av.right() + 10.0;
            let maxw = r.right() - tx - 6.0;
            let clip = ui.painter().with_clip_rect(Rect::from_min_max(egui::pos2(tx, r.top()), egui::pos2(tx + maxw, r.bottom())));
            clip.text(egui::pos2(tx, r.center().y - 7.0), Align2::LEFT_CENTER, &title, font_medium(12.0), p.fg);
            clip.text(egui::pos2(tx, r.center().y + 8.0), Align2::LEFT_CENTER, &sub, font(10.0), p.mute);
        }
        let hover = active.as_ref().map(|a| format!("{} (@{})", a.label(), a.username)).unwrap_or_else(|| "Add an account".into());
        if resp.on_hover_text(hover).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.open(Route::Accounts);
        }
    }

    /// Compact layouts: an icon rail with the five hubs (labels optional).
    fn rail(&mut self, ui: &mut Ui, labels: bool) {
        let p = pal(ui);
        let full = ui.max_rect();
        ui.painter().vline(full.right() - 0.5, full.y_range(), Stroke::new(1.0, p.line));
        let cur = hub_of(&self.route);
        let item = |ui: &mut Ui, app: &mut App, i: usize, row: Rect| {
            let h = &HUBS[i];
            let on = i == cur;
            let r = if labels {
                Rect::from_min_max(egui::pos2(row.left() + 8.0, row.top() + 2.0), egui::pos2(row.right() - 8.0, row.bottom() - 2.0))
            } else {
                Rect::from_center_size(row.center(), Vec2::splat(40.0))
            };
            let resp = ui.interact(r, ui.scope_id().with(("hub", i)), Sense::click());
            let hov = resp.hovered();
            if on {
                ui.painter().add(egui::Shadow { offset: [0, 4], blur: 18, spread: 0, color: p.fg.gamma_multiply(0.22) }.as_shape(r.shrink(2.0), 12));
                ui.painter().rect_filled(r, 12, p.fg);
            } else if hov {
                ui.painter().rect_filled(r, 12, p.raise);
            }
            let c = if on { p.ink } else if hov { p.fg } else { p.dim };
            if labels {
                ui.painter().text(egui::pos2(r.left() + 18.5, r.center().y), Align2::CENTER_CENTER, h.icon, font_icon(17.0), c);
                ui.painter().text(egui::pos2(r.left() + 39.0, r.center().y), Align2::LEFT_CENTER, h.label, if on { font_medium(13.0) } else { font(13.0) }, c);
            } else {
                widgets::paint_icon(ui, r, h.icon, 19.0, c);
            }
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            let resp = if labels { resp } else { resp.on_hover_text(h.label) };
            if resp.clicked() {
                // Back to the hub's first page, or the last page used in it.
                let target = app.last_in_hub.get(i).cloned().flatten().unwrap_or_else(|| h.tabs[0].0.clone());
                app.open(if on { h.tabs[0].0.clone() } else { target });
            }
        };
        let row_h = if labels { 40.0 } else { 48.0 };
        let mut y = full.top() + 8.0;
        for i in 0..HUBS.len() - 1 {
            item(ui, self, i, Rect::from_min_size(egui::pos2(full.left(), y), Vec2::new(full.width() - 1.0, row_h)));
            y += row_h;
        }
        // Settings and the account chip sit at the bottom.
        let chip_h = if labels { 61.0 } else { 57.0 };
        let sy = full.bottom() - chip_h - row_h - 4.0;
        item(ui, self, HUBS.len() - 1, Rect::from_min_size(egui::pos2(full.left(), sy), Vec2::new(full.width() - 1.0, row_h)));
        let chip_area = Rect::from_min_max(egui::pos2(full.left(), full.bottom() - chip_h), egui::pos2(full.right() - 1.0, full.bottom()));
        ui.painter().hline(chip_area.x_range(), chip_area.top() + 0.5, Stroke::new(1.0, p.line));
        let inner = chip_area.shrink(8.0);
        let r = if labels { inner } else { Rect::from_center_size(inner.center(), Vec2::splat(40.0)) };
        self.account_chip(ui, r, !labels);
    }

    /// Compact layouts: saved accounts along the bottom. Click switches,
    /// Ctrl/Shift-click picks several so Play launches all of them.
    fn account_bar(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let full = ui.max_rect();
        ui.painter().hline(full.x_range(), full.top() + 0.5, Stroke::new(1.0, p.line));
        let accounts = self.accounts.clone();
        let active = self.active_id();
        self.selected_alts.retain(|id| accounts.iter().any(|a| a.user_id == *id));
        let picked = self.selected_alts.len();
        // Right side: what Play will do.
        let mut right = full.right() - 12.0;
        if picked > 1 {
            let g = ui.painter().layout_no_wrap("Clear".into(), font_medium(12.0), Color32::PLACEHOLDER);
            let r = Rect::from_min_max(egui::pos2(right - g.size().x - 16.0, full.center().y - 13.0), egui::pos2(right, full.center().y + 13.0));
            let resp = ui.interact(r, ui.scope_id().with("clear-alts"), Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(r, 6, p.hover);
            }
            ui.painter().galley(r.center() - g.size() / 2.0, g, p.dim);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.selected_alts.clear();
            }
            right = r.left() - 8.0;
            let t = ui.painter().text(egui::pos2(right, full.center().y), Align2::RIGHT_CENTER, format!("{} Play launches {picked} accounts", ic::PLAY), font_medium(12.0), p.fg);
            right = t.left() - 12.0;
        } else if !accounts.is_empty() && full.width() > 620.0 {
            let t = ui.painter().text(egui::pos2(right, full.center().y), Align2::RIGHT_CENTER, "Ctrl-click to pick alts", font(11.0), p.mute);
            right = t.left() - 12.0;
        }
        let area = Rect::from_min_max(egui::pos2(full.left() + 8.0, full.top() + 1.0), egui::pos2(right, full.bottom()));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::left_to_right(egui::Align::Center)));
        let mut switch_to = None;
        egui::ScrollArea::horizontal().id_salt("account-bar").scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden).show(&mut child, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            ui.set_height(area.height());
            if accounts.is_empty() {
                if widgets::link(ui, "Add an account", 12.0).clicked() {
                    self.open(Route::Accounts);
                }
                return;
            }
            for a in &accounts {
                let sel = self.selected_alts.contains(&a.user_id);
                let is_active = active == Some(a.user_id);
                let name = a.label().to_string();
                let g = ui.painter().layout_no_wrap(name.clone(), if is_active { font_medium(12.0) } else { font(12.0) }, Color32::PLACEHOLDER);
                let w = 8.0 + 22.0 + 8.0 + g.size().x.min(110.0) + 10.0;
                let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::click());
                let hov = resp.hovered();
                let fill = if sel { p.raise } else if hov { p.hover } else { Color32::TRANSPARENT };
                let stroke = if sel { Stroke::new(1.0, p.fg) } else if is_active { Stroke::new(1.0, p.line_strong) } else { Stroke::NONE };
                ui.painter().rect(r, 15, fill, stroke, StrokeKind::Inside);
                let av = Rect::from_center_size(egui::pos2(r.left() + 8.0 + 11.0, r.center().y), Vec2::splat(22.0));
                ui.painter().circle_filled(av.center(), 11.0, p.raise);
                match self.headshot(a.user_id) {
                    Some(u) => {
                        egui::Image::new(u).corner_radius(11).paint_at(ui, av);
                    }
                    None => {
                        ui.painter().text(av.center(), Align2::CENTER_CENTER, name.chars().next().unwrap_or('?').to_uppercase().to_string(), font_semibold(10.0), p.fg);
                    }
                }
                if is_active {
                    ui.painter().circle_filled(av.right_bottom() - Vec2::splat(2.0), 4.0, p.ink);
                    ui.painter().circle_filled(av.right_bottom() - Vec2::splat(2.0), 2.5, p.fg);
                }
                let clip = ui.painter().with_clip_rect(Rect::from_min_max(egui::pos2(av.right() + 8.0, r.top()), egui::pos2(r.right() - 8.0, r.bottom())));
                clip.galley(egui::pos2(av.right() + 8.0, r.center().y - g.size().y / 2.0), g, if is_active || sel || hov { p.fg } else { p.dim });
                let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(format!(
                    "@{}{}\nClick: use this account · Ctrl-click: pick for Play",
                    a.username,
                    if is_active { " (active)" } else { "" }
                ));
                if resp.clicked() {
                    let m = ui.input(|i| i.modifiers);
                    if m.command || m.shift {
                        if self.selected_alts.is_empty() {
                            if let Some(act) = active {
                                if act != a.user_id {
                                    self.selected_alts.push(act);
                                }
                            }
                        }
                        if sel {
                            self.selected_alts.retain(|id| *id != a.user_id);
                        } else {
                            self.selected_alts.push(a.user_id);
                        }
                    } else {
                        self.selected_alts.clear();
                        if !is_active {
                            switch_to = Some(a.user_id);
                        }
                    }
                }
            }
        });
        if let Some(id) = switch_to {
            self.set_active(id);
        }
    }

    /// Tabs for the page group the current route belongs to.
    fn hub_tabs(&mut self, ui: &mut Ui) {
        if compact() {
            let i = hub_of(&self.route);
            let hub = &HUBS[i];
            let labels: Vec<&str> = hub.tabs.iter().map(|(_, l)| *l).collect();
            let sel = hub.tabs.iter().position(|(r, _)| *r == self.route).unwrap_or(usize::MAX);
            if let Some(t) = widgets::tabs(ui, &labels, sel) {
                self.open(hub.tabs[t].0.clone());
            }
            return;
        }
        let Some(hub) = NAV.iter().flat_map(|g| g.iter()).find(|i| i.tabs.iter().any(|(r, _)| *r == self.route)) else { return };
        let labels: Vec<&str> = hub.tabs.iter().map(|(_, l)| *l).collect();
        let sel = hub.tabs.iter().position(|(r, _)| *r == self.route).unwrap_or(0);
        if let Some(i) = widgets::tabs(ui, &labels, sel) {
            self.open(hub.tabs[i].0.clone());
        }
    }

    // ── Overlays ────────────────────────────────────────────────────────

    /// Kuro's launcher toast (bottom right): progress, launched, or error.
    fn launch_toast(&mut self, ctx: &egui::Context) {
        let p = widgets::palette();
        let now = ctx.input(|i| i.time);
        let prog = self.progress.lock().clone();
        let state: Option<(u8, String, Option<f32>)> = if self.launching() {
            let label = self.launches.last().map(|(l, _)| l.clone()).unwrap_or_default();
            match prog {
                Some(pr) if matches!(pr.phase, Phase::Downloading | Phase::Extracting | Phase::Checking) => {
                    let text = if matches!(pr.phase, Phase::Checking) { "Checking for Roblox updates…".to_string() } else { format!("Updating Roblox · {}", pr.message) };
                    Some((0, text, (pr.total > 0).then(|| pr.done as f32 / pr.total as f32)))
                }
                _ => Some((0, format!("Starting Roblox as {label}…"), None)),
            }
        } else {
            match &self.launch_toast {
                Some((err, text, until)) if *until > now => Some((if *err { 2 } else { 1 }, text.clone(), None)),
                _ => None,
            }
        };
        // Errors from the bus too: keep only launcher ones here.
        let toast_h = if self.toasts.is_empty() { 0.0 } else { self.toasts.len() as f32 * 78.0 };
        if let Some((kind, text, pct)) = state {
            let (fill, stroke, color) = if kind == 2 { (p.fg, p.fg, p.ink) } else { (p.panel, p.line_strong, p.fg) };
            let mut dismiss = false;
            egui::Area::new(egui::Id::unique("launch-toast")).order(egui::Order::Foreground).anchor(Align2::RIGHT_BOTTOM, [-20.0, -20.0 - toast_h]).show(ctx, |ui| {
                egui::Frame::new().fill(fill).stroke(Stroke::new(1.0, stroke)).corner_radius(8).inner_margin(12).shadow(ctx.global_style().visuals.popup_shadow).show(ui, |ui| {
                    ui.set_width(296.0);
                    ui.horizontal(|ui| {
                        if kind == 0 {
                            ui.add(egui::Spinner::new().size(14.0).color(color));
                        }
                        ui.add(egui::Label::new(RichText::new(&text).size(13.0).color(color)).wrap());
                        if kind != 0 {
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                                let r = ui.add(egui::Label::new(widgets::icon_text(ic::X, 14.0).color(color.gamma_multiply(0.6))).sense(Sense::click()));
                                dismiss = r.on_hover_text("Dismiss").clicked();
                            });
                        }
                    });
                    if let Some(f) = pct {
                        ui.add_space(4.0);
                        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 4.0), Sense::hover());
                        ui.painter().rect_filled(r, 2, p.line);
                        ui.painter().rect_filled(Rect::from_min_size(r.min, Vec2::new(r.width() * f.clamp(0.0, 1.0), 4.0)), 2, p.fg);
                    }
                });
            });
            if dismiss {
                self.launch_toast = None;
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    fn toasts(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        self.toasts.retain(|t| t.until > now);
        if self.toasts.is_empty() {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
        let p = widgets::palette();
        let mut close = None;
        egui::Area::new(egui::Id::unique("toasts")).order(egui::Order::Foreground).anchor(Align2::RIGHT_BOTTOM, [-20.0, -20.0]).show(ctx, |ui| {
            for (i, t) in self.toasts.iter().enumerate() {
                let err = t.kind == "error";
                let (fill, stroke, color, sub) = if err { (p.fg, p.fg, p.ink, p.ink) } else { (p.panel, p.line_strong, p.fg, p.mute) };
                egui::Frame::new().fill(fill).stroke(Stroke::new(1.0, stroke)).corner_radius(8).inner_margin(12).shadow(ctx.global_style().visuals.popup_shadow).show(ui, |ui| {
                    ui.set_width(296.0);
                    ui.horizontal(|ui| {
                        let icon = match t.kind.as_str() {
                            "friend" => ic::USERS,
                            "trade" => ic::ARROW_LEFT_RIGHT,
                            "chat" => ic::MESSAGE_SQUARE,
                            "price" => ic::TAG,
                            "warning" | "error" => ic::TRIANGLE_ALERT,
                            "success" => ic::CHECK,
                            _ => ic::BELL,
                        };
                        ui.label(widgets::icon_text(icon, 14.0).color(color));
                        ui.vertical(|ui| {
                            ui.set_width(236.0);
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.add(egui::Label::new(widgets::medium(&t.title, 13.0).color(color)).wrap());
                            if !t.body.is_empty() {
                                ui.add(egui::Label::new(RichText::new(&t.body).size(12.0).color(sub)).wrap());
                            }
                        });
                        let r = ui.add(egui::Label::new(widgets::icon_text(ic::X, 14.0).color(color.gamma_multiply(0.6))).sense(Sense::click()));
                        if r.clicked() {
                            close = Some(i);
                        }
                    });
                });
                ui.add_space(8.0);
            }
        });
        if let Some(i) = close {
            self.toasts.remove(i);
        }
    }

    /// Ask before doing something (unfriend, delete…).
    pub fn ask(&mut self, question: impl Into<String>, yes: impl FnOnce(&mut App) + 'static) {
        self.confirm = Some((question.into(), Box::new(yes)));
    }

    fn confirm_dialog(&mut self, ctx: &egui::Context) {
        let Some((q, _)) = &self.confirm else { return };
        let q = q.clone();
        let p = widgets::palette();
        let mut answer = None;
        let open = widgets::modal(ctx, "confirm", "Are you sure?", false, |ui| {
            ui.add(egui::Label::new(RichText::new(&q).size(13.0).color(p.dim)).wrap());
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::primary(ui, "OK").clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    answer = Some(true);
                }
                if widgets::ghost(ui, "Cancel").clicked() {
                    answer = Some(false);
                }
            });
        });
        if !open {
            answer = Some(false);
        }
        match answer {
            Some(true) => {
                if let Some((_, f)) = self.confirm.take() {
                    f(self);
                }
            }
            Some(false) => self.confirm = None,
            None => {}
        }
    }

    /// Frameless window: resize from the edges.
    fn resize_edges(&self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)) {
            return;
        }
        let Some(pos) = ctx.pointer_hover_pos() else { return };
        let r = ctx.content_rect();
        let m = 5.0;
        let (l, rt, t, b) = (pos.x - r.left() < m, r.right() - pos.x < m, pos.y - r.top() < m, r.bottom() - pos.y < m);
        use egui::ResizeDirection as D;
        let dir = match (l, rt, t, b) {
            (true, _, true, _) => Some(D::NorthWest),
            (_, true, true, _) => Some(D::NorthEast),
            (true, _, _, true) => Some(D::SouthWest),
            (_, true, _, true) => Some(D::SouthEast),
            (true, ..) => Some(D::West),
            (_, true, ..) => Some(D::East),
            (_, _, true, _) => Some(D::North),
            (.., true) => Some(D::South),
            _ => None,
        };
        if let Some(d) = dir {
            let cursor = match d {
                D::North | D::South => egui::CursorIcon::ResizeVertical,
                D::East | D::West => egui::CursorIcon::ResizeHorizontal,
                D::NorthWest | D::SouthEast => egui::CursorIcon::ResizeNwSe,
                _ => egui::CursorIcon::ResizeNeSw,
            };
            ctx.set_cursor_icon(cursor);
            if ctx.input(|i| i.pointer.primary_pressed()) {
                ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(d));
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.pump();
        let ctx = ui.ctx().clone();
        let p = pal(ui);
        egui::Panel::top("titlebar").exact_size(36.0).frame(egui::Frame::new().fill(p.ink)).show(ui, |ui| self.title_bar(ui));
        if let Some(mut ob) = self.onboarding.take() {
            self.onboarding = Some(Default::default()); // placeholder; finish() clears it
            egui::CentralPanel::default().frame(egui::Frame::new().fill(p.ink)).show(ui, |ui| pages::onboarding::show(self, &mut ob, ui));
            if self.onboarding.is_some() {
                self.onboarding = Some(ob);
            }
            self.confirm_dialog(&ctx);
            self.toasts(&ctx);
            self.resize_edges(&ctx);
            crate::shot::tick(&ctx);
            return;
        }
        let st = settings::settings();
        let compact = st.layout != "classic";
        if compact {
            let labels = st.layout == "rail-labels";
            egui::Panel::left("rail")
                .exact_size(if labels { 168.0 } else { 56.0 })
                .resizable(false)
                .frame(egui::Frame::new().fill(p.ink))
                .show(ui, |ui| self.rail(ui, labels));
        } else {
            egui::Panel::left("nav")
                .exact_size(if self.collapsed { 56.0 } else { 208.0 })
                .resizable(false)
                .frame(egui::Frame::new().fill(p.ink))
                .show(ui, |ui| self.sidebar(ui));
        }
        if st.account_bar && (compact || self.accounts.len() > 1) {
            egui::Panel::bottom("accounts-bar").exact_size(44.0).frame(egui::Frame::new().fill(p.ink)).show(ui, |ui| self.account_bar(ui));
        }
        egui::CentralPanel::default().frame(egui::Frame::new().fill(p.ink)).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).id_salt(self.route.path()).show(ui, |ui| {
                let avail = ui.available_width();
                let pad = if compact { 32.0 } else { 48.0 };
                let w = (avail - pad).min(1152.0);
                let side = ((avail - w) / 2.0).max(pad / 2.0);
                let top = ui.cursor().min + Vec2::new(side, if compact { 14.0 } else { 20.0 });
                let area = Rect::from_min_size(top, Vec2::new(w, f32::INFINITY));
                ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
                    ui.set_width(w);
                    self.hub_tabs(ui);
                    pages::show(self, ui);
                });
                ui.add_space(24.0);
            });
        });
        crate::drawer::show(self, &ctx);
        self.confirm_dialog(&ctx);
        if self.palette_open {
            crate::palette::show(self, &ctx);
        }
        self.launch_toast(&ctx);
        self.toasts(&ctx);
        self.resize_edges(&ctx);
        crate::shot::tick(&ctx);
        // Keep the running list and status fresh.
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
