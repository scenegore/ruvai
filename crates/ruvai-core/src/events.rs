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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Notice {
    pub title: String,
    pub body: String,
    /// "info" | "success" | "warning" | "error" | "friend" | "trade" | "chat"
    pub kind: String,
    /// Optional route the UI opens when clicked (e.g. "trades").
    pub route: Option<String>,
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
    emit(Event::Notice(Notice { title: title.into(), body: body.into(), kind: kind.into(), route: route.map(str::to_string) }));
}
