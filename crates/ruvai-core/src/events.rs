//! Events the core sends to the UI (running clients, install progress,
//! notifications). The UI drains them every frame.

use crate::engine::Progress;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;
use tokio::sync::broadcast;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub enum ActivityKind {
    Joined,
    Left,
    Disconnected,
    Closed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ActivityEvent {
    pub pid: u32,
    pub user_id: u64,
    pub kind: ActivityKind,
    pub place_id: Option<u64>,
    pub job_id: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Notice {
    pub title: String,
    pub body: String,
    /// "info" | "success" | "warning" | "error" | "friend" | "trade" | "chat"
    pub kind: String,
    /// Optional route the UI opens when clicked (e.g. "trades").
    pub route: Option<String>,
    /// Picture for the notification list (headshot, game icon).
    pub image: Option<String>,
    /// A game the notification can join straight away.
    pub place_id: Option<u64>,
    pub job_id: Option<String>,
}

/// A notification as kept in the title-bar list.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Stored {
    pub id: u64,
    pub at: i64,
    pub read: bool,
    #[serde(flatten)]
    pub notice: Notice,
}

static HISTORY: crate::store::JsonFile<Vec<Stored>> = crate::store::JsonFile::new(|| crate::paths::root().join("notifications.json"));

/// The notification list, newest first.
pub fn history() -> Vec<Stored> {
    HISTORY.get()
}

pub fn unread() -> usize {
    HISTORY.get().iter().filter(|n| !n.read).count()
}

pub fn mark_all_read() {
    if unread() > 0 {
        HISTORY.update(|l| l.iter_mut().for_each(|n| n.read = true));
    }
}

pub fn clear_history() {
    HISTORY.set(vec![]);
}

#[derive(Clone, Debug)]
pub enum Event {
    InstancesChanged,
    Activity(ActivityEvent),
    Progress(Progress),
    Notice(Notice),
    /// Show / raise the main window (close-on-leave, crash, etc.).
    ShowWindow,
    AccountsChanged,
}

static BUS: LazyLock<broadcast::Sender<Event>> = LazyLock::new(|| broadcast::channel(512).0);

pub fn emit(e: Event) {
    let _ = BUS.send(e);
}

pub fn subscribe() -> broadcast::Receiver<Event> {
    BUS.subscribe()
}

pub fn notify(kind: &str, title: impl Into<String>, body: impl Into<String>, route: Option<&str>) {
    notice(Notice { title: title.into(), body: body.into(), kind: kind.into(), route: route.map(str::to_string), ..Default::default() });
}

/// Send a notification and keep it in the list (at most 100).
pub fn notice(n: Notice) {
    let at = crate::accounts::now_ms();
    HISTORY.update(|l| {
        let id = l.first().map(|x| x.id + 1).unwrap_or(1);
        l.insert(0, Stored { id, at, read: false, notice: n.clone() });
        l.truncate(100);
    });
    emit(Event::Notice(n));
}
