//! What the menu knows from Ruvai, and the parts of it that show that: the
//! game, its servers, friends, chat, notices and the small display that
//! stays while playing.

use crate::config::Config;
use crate::link;
use egui::{Align, Color32, Layout, RichText, ScrollArea, Ui, vec2};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const DIM: Color32 = Color32::from_gray(170);
pub const MUTE: Color32 = Color32::from_gray(130);
const WARN: Color32 = Color32::from_rgb(250, 180, 90);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tab {
    #[default]
    Game,
    Servers,
    Friends,
    Chat,
    Shaders,
    Options,
}

pub const TABS: [(Tab, &str); 6] =
    [(Tab::Game, "Game"), (Tab::Servers, "Servers"), (Tab::Friends, "Friends"), (Tab::Chat, "Chat"), (Tab::Shaders, "Shaders"), (Tab::Options, "Options")];

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Game {
    user: String,
    name: String,
    place: Option<u64>,
    job: Option<String>,
    /// Where the server is.
    location: Option<String>,
    /// Milliseconds since 1970.
    joined: Option<i64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Server {
    id: String,
    playing: u64,
    max: u64,
    ping: Option<u64>,
    fps: Option<f64>,
    location: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Friend {
    id: u64,
    name: String,
    doing: String,
    joinable: bool,
    job: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Chat {
    id: String,
    title: String,
    group: bool,
    unread: u64,
    preview: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Message {
    text: String,
    from: String,
    mine: bool,
}

/// Something asked of Ruvai.
struct Remote<T> {
    data: Option<T>,
    error: Option<String>,
    asked: Option<Instant>,
    busy: bool,
}

impl<T> Default for Remote<T> {
    fn default() -> Self {
        Self { data: None, error: None, asked: None, busy: false }
    }
}

impl<T: DeserializeOwned> Remote<T> {
    fn ask(&mut self, what: &str, with: Value) {
        self.busy = link::ask(what, with);
        self.asked = Some(Instant::now());
    }

    /// Ask at first, and again every `secs`.
    fn keep(&mut self, secs: u64, what: &str, with: Value) {
        let old = self.asked.is_none_or(|t| t.elapsed() > Duration::from_secs(secs));
        // An answer that never came doesn't block the next for good.
        let lost = self.asked.is_some_and(|t| t.elapsed() > Duration::from_secs(45));
        if old && (!self.busy || lost) {
            self.ask(what, with);
        }
    }

    fn got(&mut self, answer: Result<Value, String>) {
        self.busy = false;
        match answer.and_then(|v| serde_json::from_value(v).map_err(|_| "Ruvai answered something unexpected. Are it and this menu of the same version?".to_string())) {
            Ok(v) => (self.data, self.error) = (Some(v), None),
            Err(e) => self.error = Some(e),
        }
    }

    /// Loading and errors; whether there's something to show.
    fn status(&self, ui: &mut Ui) {
        if let Some(e) = &self.error {
            ui.label(RichText::new(e).color(WARN));
        } else if self.data.is_none() {
            ui.label(RichText::new("Loading…").color(DIM));
        }
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
enum Sort {
    #[default]
    Full,
    Empty,
    Ping,
}

/// Kept for the whole program: a resized window starts a new menu.
#[derive(Default)]
pub struct Live {
    pub tab: Tab,
    game: Game,
    servers: Remote<Vec<Server>>,
    sort: Sort,
    region: Option<String>,
    regions: Remote<HashMap<String, Option<String>>>,
    friends: Remote<Vec<Friend>>,
    chats: Remote<Vec<Chat>>,
    chat: Option<String>,
    messages: Remote<Vec<Message>>,
    draft: String,
    sending: bool,
    /// How the last thing asked for went.
    said: Option<(Instant, String, bool)>,
    leaving: Option<Instant>,
    notices: VecDeque<(Instant, String, String)>,
    /// How long the last frames took, in seconds.
    frames: VecDeque<f32>,
}

const NOTICE: Duration = Duration::from_secs(7);

impl Live {
    pub fn frame(&mut self, took: f32) {
        if self.frames.len() == 1000 {
            self.frames.pop_front();
        }
        self.frames.push_back(took);
    }

    /// Frames a second in the slowest hundredth of the last frames.
    fn low(&self) -> Option<f32> {
        if self.frames.len() < 200 {
            return None;
        }
        let mut all: Vec<f32> = self.frames.iter().copied().collect();
        all.sort_by(|a, b| b.total_cmp(a));
        let n = all.len() / 100;
        Some(n as f32 / all[..n].iter().sum::<f32>())
    }

    /// Take in what Ruvai sent.
    pub fn listen(&mut self) {
        for (re, answer) in link::take() {
            self.got(&re, answer);
        }
        self.notices.retain(|n| n.0.elapsed() < NOTICE);
    }

    fn say(&mut self, text: impl Into<String>, bad: bool) {
        self.said = Some((Instant::now(), text.into(), bad));
    }

    fn got(&mut self, re: &str, answer: Result<Value, String>) {
        match re {
            "game" => {
                let Some(g) = answer.ok().and_then(|v| serde_json::from_value::<Game>(v).ok()) else { return };
                if g.place != self.game.place {
                    self.servers = Default::default();
                    self.regions = Default::default();
                    self.region = None;
                }
                self.game = g;
            }
            "notice" => {
                let Ok(v) = answer else { return };
                let text = |k: &str| v[k].as_str().unwrap_or_default().to_string();
                self.notices.push_back((Instant::now(), text("title"), text("body")));
                if self.notices.len() > 3 {
                    self.notices.pop_front();
                }
            }
            "servers" => {
                self.servers.got(answer);
                self.place_servers();
            }
            "regions" => {
                let before = self.regions.data.take().unwrap_or_default();
                self.regions.got(answer);
                let all = self.regions.data.get_or_insert_default();
                for (job, place) in before {
                    all.entry(job).or_insert(place);
                }
                self.place_servers();
            }
            "friends" => self.friends.got(answer),
            "chats" => self.chats.got(answer),
            // `messages` names its chat: another may be open by now.
            _ if re.strip_prefix("messages ").is_some_and(|c| Some(c) == self.chat.as_deref()) => self.messages.got(answer),
            "send" => {
                self.sending = false;
                match answer {
                    Ok(_) => {
                        self.draft.clear();
                        self.messages.asked = None;
                    }
                    Err(e) => self.say(e, true),
                }
            }
            "do" => match answer {
                Ok(v) => self.say(v.as_str().unwrap_or("Done"), false),
                Err(e) => self.say(e, true),
            },
            _ => {}
        }
    }

    /// Put the places found on the servers they belong to.
    fn place_servers(&mut self) {
        let (Some(list), Some(found)) = (&mut self.servers.data, &self.regions.data) else { return };
        for s in list {
            if let Some(l) = found.get(&s.id) {
                s.location.clone_from(l);
            }
        }
    }

    pub fn notices(&self) -> bool {
        !self.notices.is_empty()
    }

    /// Everything but the shaders and options.
    pub fn show(&mut self, ui: &mut Ui, fps: f32, height: f32) {
        if !link::connected() {
            if self.tab == Tab::Game {
                self.speed(ui, fps);
                ui.add_space(8.0);
            }
            ui.label(RichText::new("This part needs Ruvai. Keep it open while you play, and start the game from it.").color(DIM));
            return;
        }
        if let Some((_, text, bad)) = self.said.as_ref().filter(|s| s.0.elapsed() < Duration::from_secs(8)) {
            ui.label(RichText::new(text).color(if *bad { WARN } else { Color32::from_rgb(140, 220, 160) }));
            ui.add_space(4.0);
        }
        match self.tab {
            Tab::Game => self.game(ui, fps),
            Tab::Servers => self.servers(ui, height),
            Tab::Friends => self.friends(ui, height),
            Tab::Chat => self.chat(ui, height),
            Tab::Shaders | Tab::Options => {}
        }
    }

    fn speed(&self, ui: &mut Ui, fps: f32) {
        row(ui, "Frame rate", &format!("{fps:.0} FPS"));
        if let Some(low) = self.low() {
            row(ui, "Slowest 1% of frames", &format!("{low:.0} FPS"));
        }
    }

    fn game(&mut self, ui: &mut Ui, fps: f32) {
        let g = self.game.clone();
        let playing = g.place.is_some() && g.joined.is_some();
        ui.label(RichText::new(if !playing { "Not in a game" } else if g.name.is_empty() { "In a game" } else { &g.name }).size(17.0).strong().color(Color32::WHITE));
        ui.add_space(4.0);
        if !g.user.is_empty() {
            row(ui, "Playing as", &g.user);
        }
        if playing {
            row(ui, "Server is in", g.location.as_deref().unwrap_or("Not known"));
            row(ui, "In this server for", &g.joined.map(lasted).unwrap_or_default());
        }
        self.speed(ui, fps);
        row(ui, "Time", &clock());
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(playing, egui::Button::new("Another server")).clicked() {
                self.act("hop", json!({}), "Looking for another server…");
            }
            if ui.add_enabled(playing, egui::Button::new("Rejoin")).clicked() {
                self.act("rejoin", json!({}), "Rejoining…");
            }
            let sure = self.leaving.is_some_and(|t| t.elapsed() < Duration::from_secs(4));
            if ui.button(if sure { "Click again to close" } else { "Close Roblox" }).clicked() {
                if sure {
                    self.act("leave", json!({}), "Closing…");
                } else {
                    self.leaving = Some(Instant::now());
                }
            }
        });
        ui.add_space(4.0);
        ui.label(RichText::new("Changing servers closes this game and opens it again in the other one.").size(12.0).color(MUTE));
    }

    fn act(&mut self, what: &str, with: Value, text: &str) {
        if link::ask(what, with) {
            self.say(text, false);
        }
    }

    fn servers(&mut self, ui: &mut Ui, height: f32) {
        let Some(place) = self.game.place else {
            ui.label(RichText::new("Join a game to see its servers.").color(DIM));
            return;
        };
        let mut again = false;
        ui.horizontal(|ui| {
            for (s, name) in [(Sort::Full, "Most players"), (Sort::Empty, "Fewest players"), (Sort::Ping, "Best ping")] {
                if pill(ui, name, self.sort == s) {
                    self.sort = s;
                    again = true;
                }
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                again |= ui.add_enabled(!self.servers.busy, egui::Button::new("Refresh")).clicked();
            });
        });
        let with = json!({ "place": place, "few": self.sort == Sort::Empty });
        if again {
            self.servers.ask("servers", with);
        } else {
            self.servers.keep(60, "servers", with);
        }
        self.servers.status(ui);
        let mut list = self.servers.data.clone().unwrap_or_default();
        if self.servers.data.is_none() {
            return;
        }
        match self.sort {
            Sort::Full => list.sort_by_key(|s| std::cmp::Reverse(s.playing)),
            Sort::Empty => list.sort_by_key(|s| s.playing),
            Sort::Ping => list.sort_by_key(|s| s.ping.unwrap_or(u64::MAX)),
        }
        // Where they are.
        let mut places: Vec<(String, usize)> = vec![];
        for l in list.iter().filter_map(|s| s.location.as_ref()) {
            match places.iter_mut().find(|p| p.0 == *l) {
                Some(p) => p.1 += 1,
                None => places.push((l.clone(), 1)),
            }
        }
        places.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        if self.region.as_ref().is_some_and(|r| !places.iter().any(|p| p.0 == *r)) {
            self.region = None;
        }
        ui.horizontal_wrapped(|ui| {
            // Some servers never say; those aren't asked again.
            let tried = self.regions.data.as_ref();
            let unknown: Vec<&str> = list.iter().filter(|s| s.location.is_none() && !tried.is_some_and(|t| t.contains_key(&s.id))).map(|s| &*s.id).take(20).collect();
            let text = if self.regions.busy { "Finding…" } else { "Find where they are" };
            if !unknown.is_empty() && ui.add_enabled(!self.regions.busy, egui::Button::new(text)).on_hover_text("The next 20 in the list").clicked() {
                self.regions.ask("regions", json!({ "place": place, "jobs": unknown }));
            }
            if !places.is_empty() {
                if pill(ui, "Anywhere", self.region.is_none()) {
                    self.region = None;
                }
                for (p, n) in &places {
                    if pill(ui, &format!("{p} ({n})"), self.region.as_ref() == Some(p)) {
                        self.region = Some(p.clone());
                    }
                }
            }
        });
        if let Some(e) = &self.regions.error {
            ui.label(RichText::new(e).color(WARN));
        }
        if let Some(r) = &self.region {
            list.retain(|s| s.location.as_ref() == Some(r));
        }
        if list.is_empty() {
            ui.label(RichText::new("No public servers with room.").color(DIM));
        }
        ui.add_space(4.0);
        let mut join = None;
        ScrollArea::vertical().auto_shrink([false, true]).max_height((height - 150.0).max(80.0)).show_rows(ui, 30.0, list.len(), |ui, rows| {
            for s in &list[rows] {
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), Layout::left_to_right(Align::Center), |ui| {
                    cell(ui, 76.0, &format!("{} / {}", s.playing, s.max), Color32::WHITE);
                    cell(ui, 66.0, &s.ping.map(|p| format!("{p} ms")).unwrap_or_default(), DIM);
                    cell(ui, 60.0, &s.fps.map(|f| format!("{f:.0} fps")).unwrap_or_default(), DIM);
                    cell(ui, 180.0, s.location.as_deref().unwrap_or(""), DIM);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(12.0);
                        if self.game.job.as_deref() == Some(&*s.id) {
                            ui.label(RichText::new("You're here").color(DIM));
                        } else if ui.add_enabled(s.playing < s.max, egui::Button::new("Join")).clicked() {
                            join = Some(s.id.clone());
                        }
                    });
                });
            }
        });
        ui.label(RichText::new("Ping and fps are Roblox's averages for each server.").size(12.0).color(MUTE));
        if let Some(job) = join {
            self.act("join", json!({ "place": place, "job": job }), "Changing servers…");
        }
    }

    fn friends(&mut self, ui: &mut Ui, height: f32) {
        self.friends.keep(30, "friends", json!({}));
        self.friends.status(ui);
        let mut follow = None;
        let list = self.friends.data.as_deref().unwrap_or_default();
        if self.friends.data.is_some() && list.is_empty() {
            ui.label(RichText::new("None of your friends are online.").color(DIM));
        }
        ScrollArea::vertical().auto_shrink([false, true]).max_height((height - 60.0).max(80.0)).show(ui, |ui| {
            for f in list {
                ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), Layout::left_to_right(Align::Center), |ui| {
                    cell(ui, 170.0, &f.name, Color32::WHITE);
                    cell(ui, 220.0, &f.doing, DIM);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(12.0);
                        if f.job.is_some() && f.job == self.game.job {
                            ui.label(RichText::new("With you").color(DIM));
                        } else if f.joinable && ui.button("Join").clicked() {
                            follow = Some((f.id, f.name.clone()));
                        }
                    });
                });
            }
        });
        if let Some((id, name)) = follow {
            self.act("follow", json!({ "user": id }), &format!("Joining {name}…"));
        }
    }

    fn chat(&mut self, ui: &mut Ui, height: f32) {
        self.chats.keep(20, "chats", json!({}));
        let Some(id) = self.chat.clone() else {
            self.chats.status(ui);
            let list = self.chats.data.as_deref().unwrap_or_default();
            if self.chats.data.is_some() && list.is_empty() {
                ui.label(RichText::new("No conversations yet.").color(DIM));
            }
            let mut pick = None;
            ScrollArea::vertical().auto_shrink([false, true]).max_height((height - 60.0).max(80.0)).show(ui, |ui| {
                for c in list {
                    ui.allocate_ui_with_layout(vec2(ui.available_width(), 30.0), Layout::left_to_right(Align::Center), |ui| {
                        cell(ui, 160.0, &c.title, Color32::WHITE);
                        cell(ui, 230.0, &c.preview, DIM);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.add_space(12.0);
                            if ui.button(if c.unread > 0 { format!("Open ({})", c.unread) } else { "Open".into() }).clicked() {
                                pick = Some(c.id.clone());
                            }
                        });
                    });
                }
            });
            if let Some(id) = pick {
                link::ask("read", json!({ "chat": id }));
                if let Some(c) = self.chats.data.iter_mut().flatten().find(|c| c.id == id) {
                    c.unread = 0;
                }
                self.messages = Default::default();
                self.draft.clear();
                self.chat = Some(id);
            }
            return;
        };
        let open = self.chats.data.iter().flatten().find(|c| c.id == id).cloned().unwrap_or_default();
        ui.horizontal(|ui| {
            if ui.button("Back").clicked() {
                self.chat = None;
            }
            ui.label(RichText::new(&open.title).strong().color(Color32::WHITE));
        });
        self.messages.keep(5, "messages", json!({ "chat": id }));
        self.messages.status(ui);
        let tall = (height - 130.0).clamp(80.0, 420.0);
        ScrollArea::vertical().id_salt(&id).auto_shrink([false, false]).max_height(tall).stick_to_bottom(true).show(ui, |ui| {
            for m in self.messages.data.iter().flatten() {
                let layout = Layout::top_down(if m.mine { Align::Max } else { Align::Min });
                ui.with_layout(layout, |ui| {
                    if open.group && !m.mine {
                        ui.label(RichText::new(&m.from).size(11.0).color(MUTE));
                    }
                    let fill = if m.mine { crate::overlay::ACCENT.gamma_multiply(0.7) } else { Color32::from_gray(38) };
                    egui::Frame::new().fill(fill).corner_radius(10).inner_margin(egui::Margin::symmetric(10, 6)).show(ui, |ui| {
                        ui.set_max_width(340.0);
                        ui.add(egui::Label::new(RichText::new(&m.text).color(Color32::WHITE)).wrap());
                    });
                });
            }
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let mut go = false;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let some = !self.draft.trim().is_empty() && !self.sending;
                go = ui.add_enabled(some, egui::Button::new("Send")).clicked();
                let r = ui.add(egui::TextEdit::singleline(&mut self.draft).hint_text("Message").char_limit(200).desired_width(ui.available_width()));
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    go = some;
                    r.request_focus();
                }
            });
            if go {
                self.sending = link::ask("send", json!({ "chat": id, "text": self.draft.trim() }));
            }
        });
    }

    /// The small display that stays while playing.
    pub fn hud(&self, ui: &mut Ui, c: &Config, fps: f32) {
        let mut all = vec![];
        if c.hud_fps {
            all.push(format!("{fps:.0} FPS"));
        }
        if c.hud_clock {
            all.push(clock());
        }
        if let Some(j) = self.game.joined.filter(|_| c.hud_played) {
            all.push(lasted(j));
        }
        if let Some(l) = self.game.location.as_ref().filter(|_| c.hud_server) {
            all.push(l.clone());
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            for t in all {
                ui.label(RichText::new(t).size(14.0).color(Color32::WHITE));
            }
        });
    }

    pub fn toasts(&self, ctx: &egui::Context) {
        egui::Area::new(egui::Id::unique("notices")).anchor(egui::Align2::RIGHT_BOTTOM, vec2(-24.0, -24.0)).interactable(false).show(ctx, |ui| {
            for (_, title, body) in &self.notices {
                egui::Frame::window(ui.style()).inner_margin(12).show(ui, |ui| {
                    ui.set_width(300.0);
                    ui.label(RichText::new(title).strong().color(Color32::WHITE));
                    if !body.is_empty() {
                        ui.add(egui::Label::new(RichText::new(body).color(DIM)).wrap());
                    }
                });
            }
        });
    }
}

pub fn options(ui: &mut Ui, c: &mut Config) {
    ui.label(RichText::new("Always on screen").color(DIM));
    ui.checkbox(&mut c.hud_fps, "Frame rate");
    ui.checkbox(&mut c.hud_clock, "Time");
    ui.checkbox(&mut c.hud_played, "How long you've been in the server");
    ui.checkbox(&mut c.hud_server, "Where the server is");
    ui.add_space(8.0);
    ui.label(RichText::new("In which corner").color(DIM));
    ui.horizontal(|ui| {
        for (n, name) in ["Top left", "Top right", "Bottom left", "Bottom right"].iter().enumerate() {
            if pill(ui, name, c.hud_corner == n as u8) {
                c.hud_corner = n as u8;
            }
        }
    });
    ui.add_space(8.0);
    ui.checkbox(&mut c.notices, "Show Ruvai's notifications in the game");
}

pub fn pill(ui: &mut Ui, text: &str, on: bool) -> bool {
    let t = RichText::new(text).color(if on { Color32::WHITE } else { Color32::from_gray(200) });
    ui.add(egui::Button::new(t).selected(on).corner_radius(14)).clicked()
}

fn row(ui: &mut Ui, name: &str, value: &str) {
    ui.horizontal(|ui| {
        cell(ui, 180.0, name, DIM);
        ui.label(RichText::new(value).color(Color32::WHITE));
    });
}

/// Text in a column of its own, cut off where that ends.
fn cell(ui: &mut Ui, width: f32, text: &str, color: Color32) {
    ui.allocate_ui_with_layout(vec2(width, 20.0), Layout::left_to_right(Align::Center), |ui| {
        ui.set_min_width(width);
        ui.add(egui::Label::new(RichText::new(text).color(color)).truncate());
    });
}

/// Since a time in milliseconds since 1970.
fn lasted(since: i64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let m = (now - since).max(0) / 60_000;
    if m < 60 { format!("{m} min") } else { format!("{} h {} min", m / 60, m % 60) }
}

fn clock() -> String {
    // SAFETY: the C library fills in `t`, which is ours.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut t: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&now, &mut t).is_null() {
            return String::new();
        }
        format!("{:02}:{:02}", t.tm_hour, t.tm_min)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_land_where_they_belong() {
        let mut l = Live::default();
        l.got("game", Ok(json!({"place": 5, "job": "a", "location": "Paris, France", "joined": 1})));
        l.got("servers", Ok(json!([{"id": "a", "playing": 3, "max": 12, "ping": 50, "fps": 59.9}, {"id": "b", "playing": 1, "max": 12}])));
        l.got("regions", Ok(json!({"b": "Tokyo, Japan"})));
        assert_eq!(l.servers.data.as_ref().unwrap()[1].location.as_deref(), Some("Tokyo, Japan"));
        // Another game's servers aren't this one's.
        l.got("game", Ok(json!({"place": 6})));
        assert!(l.servers.data.is_none());
        l.chat = Some("x".into());
        l.got("messages y", Ok(json!([{"text": "no"}])));
        assert!(l.messages.data.is_none());
        l.got("messages x", Ok(json!([{"text": "hi", "mine": true}])));
        assert_eq!(l.messages.data.as_ref().unwrap().len(), 1);
        l.draft = "hello".into();
        l.got("send", Err("Not allowed".into()));
        assert_eq!(l.draft, "hello", "kept to try again");
        l.got("send", Ok(json!(null)));
        assert_eq!(l.draft, "");
        l.got("friends", Ok(json!("nonsense")));
        assert!(l.friends.error.is_some());
        for _ in 0..990 {
            l.frame(0.01);
        }
        for _ in 0..10 {
            l.frame(0.1);
        }
        assert_eq!(l.low().unwrap().round(), 10.0);
    }
}
