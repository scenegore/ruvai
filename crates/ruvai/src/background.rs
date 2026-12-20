//! Background services: warm start, account watch, notifications for
//! friends / requests / trades / chat, price alerts, session timer.

use crate::rt;
use ruvai_core::accounts::ACCOUNTS;
use ruvai_core::api::{economy, social};
use ruvai_core::events::{self, notify};
use ruvai_core::settings;
use std::collections::HashMap;
use std::time::Duration;

pub fn start(ctx: &egui::Context) {
    ruvai_core::warm::start();
    ruvai_core::engine::roblox_apk::start_auto_update();
    let c = ctx.clone();
    rt::spawn(async move { account_watch(c).await });
    let c = ctx.clone();
    rt::spawn(async move { notifier(c).await });
    rt::spawn(async { price_watch().await });
    rt::spawn(async { session_timer().await });
}

/// Show a desktop notification (best effort).
pub fn desktop_notify(title: &str, body: &str) {
    #[cfg(target_os = "linux")]
    {
        let cmd = if ruvai_core::paths::in_flatpak() {
            // Through the notification portal is the proper way; notify-send works in most sandboxes too.
            "notify-send"
        } else {
            "notify-send"
        };
        let _ = std::process::Command::new(cmd).args(["-a", "Ruvai", title, body]).spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let script = format!("display notification {:?} with title {:?}", body, title);
        let _ = std::process::Command::new("osascript").args(["-e", &script]).spawn();
    }
    #[cfg(windows)]
    {
        let _ = (title, body); // Windows: shown as in-app toasts.
    }
}

/// Every 3 hours: check saved sessions and tell the user about signed-out ones.
async fn account_watch(ctx: egui::Context) {
    tokio::time::sleep(Duration::from_secs(20)).await;
    loop {
        if settings::settings().account_watch {
            for a in ACCOUNTS.list() {
                let Some(cookie) = ACCOUNTS.cookie_for(a.user_id) else { continue };
                if let Some(valid) = ruvai_core::auth::session_valid(&cookie).await {
                    if a.valid && !valid {
                        notify("warning", format!("{} was signed out", a.label()), "Sign it in again on the Accounts page.", Some("accounts"));
                    }
                    if a.valid != valid {
                        ACCOUNTS.update(a.user_id, |x| x.valid = valid);
                        events::emit(events::Event::AccountsChanged);
                    }
                }
                tokio::time::sleep(Duration::from_secs(2)).await;
            }
            ctx.request_repaint();
        }
        tokio::time::sleep(Duration::from_secs(3 * 3600)).await;
    }
}

/// Every minute: friends coming online / joining games, friend requests,
/// inbound trades, unread chats. The first pass only records a baseline.
async fn notifier(ctx: egui::Context) {
    let mut last_presence: HashMap<u64, social::Presence> = HashMap::new();
    let mut last_requests: Option<usize> = None;
    let mut seen_trades: Option<std::collections::HashSet<u64>> = None;
    let mut last_unread: Option<u64> = None;
    let mut last_user = None;
    tokio::time::sleep(Duration::from_secs(10)).await;
    loop {
        let s = settings::settings();
        let n = &s.notifications;
        let user = settings::state().active_user_id;
        if user != last_user {
            last_presence.clear();
            last_requests = None;
            seen_trades = None;
            last_unread = None;
            last_user = user;
        }
        if n.enabled && user.is_some() {
            if n.friend_online || n.friend_in_game || !s.watchlist.is_empty() {
                if let Ok(friends) = social::friends().await {
                    let first = last_presence.is_empty();
                    for f in &friends {
                        let prev = last_presence.insert(f.user_id, f.info.presence);
                        if first {
                            continue;
                        }
                        let watched = s.watchlist.iter().any(|w| w.user_id == f.user_id);
                        let now = f.info.presence;
                        if now == social::Presence::InGame && prev != Some(social::Presence::InGame) && (n.friend_in_game || watched) {
                            let place = if f.info.last_location.is_empty() { "a game".to_string() } else { f.info.last_location.clone() };
                            notify("friend", format!("{} joined {place}", f.display_name), "", Some("friends"));
                        } else if now == social::Presence::Online && prev == Some(social::Presence::Offline) && n.friend_online {
                            notify("friend", format!("{} is online", f.display_name), "", Some("friends"));
                        }
                    }
                }
            }
            if n.friend_requests {
                if let Ok(r) = social::friend_requests().await {
                    if let Some(prev) = last_requests {
                        if r.len() > prev {
                            if let Some(newest) = r.first() {
                                notify("friend", "New friend request", format!("from {}", newest.display_name), Some("friends"));
                            }
                        }
                    }
                    last_requests = Some(r.len());
                }
            }
            if n.trades {
                if let Ok(t) = economy::trades("Inbound").await {
                    let ids: std::collections::HashSet<u64> = t.iter().map(|x| x.id).collect();
                    if let Some(seen) = &seen_trades {
                        for x in t.iter().filter(|x| !seen.contains(&x.id)) {
                            notify("trade", "New trade", format!("from {}", x.partner_name), Some("trades"));
                        }
                    }
                    seen_trades = Some(ids);
                }
            }
            if n.chat {
                if let Ok(c) = social::conversations().await {
                    let unread: u64 = c.iter().map(|x| x.unread).sum();
                    if let Some(prev) = last_unread {
                        if unread > prev {
                            if let Some(x) = c.iter().find(|x| x.unread > 0) {
                                notify("chat", format!("Message from {}", x.title), x.preview.clone(), Some("chat"));
                            }
                        }
                    }
                    last_unread = Some(unread);
                }
            }
            ctx.request_repaint();
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

async fn price_watch() {
    tokio::time::sleep(Duration::from_secs(60)).await;
    loop {
        let _ = economy::check_prices(true).await;
        tokio::time::sleep(Duration::from_secs(30 * 60)).await;
    }
}

/// Remind the user after N minutes in a game.
async fn session_timer() {
    let mut warned: std::collections::HashSet<u32> = Default::default();
    loop {
        tokio::time::sleep(Duration::from_secs(30)).await;
        let s = settings::settings();
        if !s.session_timer.enabled {
            continue;
        }
        let limit = s.session_timer.minutes as i64 * 60_000;
        for i in ruvai_core::instances::list() {
            if let Some(j) = i.joined_at {
                if ruvai_core::accounts::now_ms() - j > limit && warned.insert(i.pid) {
                    notify("warning", "Time for a break?", format!("{} has been playing for {} minutes.", i.username, s.session_timer.minutes), None);
                }
            }
        }
    }
}
