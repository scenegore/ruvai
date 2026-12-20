//! Pages. Each page keeps its own state in `Pages`; `show` lends it out
//! alongside the app so pages can call app actions (open, play, toast).

use crate::app::{App, Route};
use egui::Ui;

pub mod accounts;
pub mod activity;
pub mod avatar;
pub mod chat;
pub mod communities;
pub mod discover;
pub mod droid;
pub mod flags;
pub mod friends;
pub mod game;
pub mod home;
pub mod home_styles;
pub mod inbox;
pub mod macros;
pub mod market;
pub mod party;
pub mod players;
pub mod portfolio;
pub mod profile;
pub mod recap;
pub mod screenshots;
pub mod servers;
pub mod settings;
pub mod stats;
pub mod tools;
pub mod onboarding;
pub mod tracked;
pub mod trades;

#[derive(Default)]
pub struct Pages {
    pub home: home::State,
    pub discover: discover::State,
    pub game: game::State,
    pub servers: servers::State,
    pub party: party::State,
    pub accounts: accounts::State,
    pub tools: tools::State,
    pub friends: friends::State,
    pub chat: chat::State,
    pub inbox: inbox::State,
    pub players: players::State,
    pub profile: profile::State,
    pub communities: communities::State,
    pub trades: trades::State,
    pub portfolio: portfolio::State,
    pub market: market::State,
    pub avatar: avatar::State,
    pub stats: stats::State,
    pub flags: flags::State,
    pub settings: settings::State,
    pub droid: droid::State,
    pub activity: activity::State,
    pub macros: macros::State,
    pub recap: recap::State,
    pub screenshots: screenshots::State,
    pub tracked: tracked::State,
}

impl Pages {
    /// The active account changed: everything account-specific reloads.
    pub fn account_changed(&mut self) {
        let keep_accounts = std::mem::take(&mut self.accounts);
        let keep_tools = std::mem::take(&mut self.tools);
        let keep_flags = std::mem::take(&mut self.flags);
        let keep_settings = std::mem::take(&mut self.settings);
        let keep_droid = std::mem::take(&mut self.droid);
        let keep_discover = std::mem::take(&mut self.discover);
        *self = Self::default();
        self.accounts = keep_accounts;
        self.tools = keep_tools;
        self.flags = keep_flags;
        self.settings = keep_settings;
        self.droid = keep_droid;
        self.discover = keep_discover;
    }
}

macro_rules! page {
    ($app:expr, $ui:expr, $field:ident, $module:ident $(, $arg:expr)*) => {{
        let mut st = std::mem::take(&mut $app.pages.$field);
        $module::show($app, &mut st, $ui $(, $arg)*);
        $app.pages.$field = st;
    }};
}

pub fn show(app: &mut App, ui: &mut Ui) {
    match app.route.clone() {
        Route::Home => page!(app, ui, home, home),
        Route::Discover => page!(app, ui, discover, discover),
        Route::Game(id) => page!(app, ui, game, game, id),
        Route::PrivateServers => page!(app, ui, servers, servers),
        Route::Party => page!(app, ui, party, party),
        Route::Accounts => page!(app, ui, accounts, accounts),
        Route::Tools => page!(app, ui, tools, tools),
        Route::Friends => page!(app, ui, friends, friends),
        Route::Chat => page!(app, ui, chat, chat),
        Route::Inbox => page!(app, ui, inbox, inbox),
        Route::Players => page!(app, ui, players, players),
        Route::Profile(id) => page!(app, ui, profile, profile, id),
        Route::Communities => page!(app, ui, communities, communities, None),
        Route::Community(id) => page!(app, ui, communities, communities, Some(id)),
        Route::Trades => page!(app, ui, trades, trades),
        Route::Portfolio => page!(app, ui, portfolio, portfolio),
        Route::Marketplace => page!(app, ui, market, market),
        Route::Avatar => page!(app, ui, avatar, avatar),
        Route::Stats => page!(app, ui, stats, stats),
        Route::Flags => page!(app, ui, flags, flags),
        Route::Recap => page!(app, ui, recap, recap),
        Route::Screenshots => page!(app, ui, screenshots, screenshots),
        Route::Activity => page!(app, ui, activity, activity),
        Route::Tracked => page!(app, ui, tracked, tracked),
        Route::Macros => page!(app, ui, macros, macros),
        Route::Settings => page!(app, ui, settings, settings),
        Route::Droid => page!(app, ui, droid, droid),
    }
}

/// Common "needs an account" guard. Returns false (and shows a hint) if none.
pub fn need_account(app: &mut App, ui: &mut Ui) -> bool {
    if app.active_id().is_some() {
        return true;
    }
    crate::widgets::empty(ui, "Add an account first.");
    ui.vertical_centered(|ui| {
        if crate::widgets::primary(ui, "Add account").clicked() {
            app.open(Route::Accounts);
        }
    });
    false
}
