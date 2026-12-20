//! Ctrl+K search (Kuro's CommandPalette): pages, actions, themes, friends,
//! players and games, with live Roblox search for longer queries.

use crate::app::{App, Route};
use crate::icon_codes as ic;
use crate::rt::Remote;
use crate::widgets::{self, font, font_icon, font_semibold};
use egui::{Align2, Color32, Rect, RichText, Sense, Stroke, Vec2};
use ruvai_core::api::{games, social};
use ruvai_core::settings::SETTINGS;

const PAGES: &[(&str, &str, &str)] = &[
    ("/", "Home", ""),
    ("/discover", "Discover", ""),
    ("/avatar", "Avatar", ""),
    ("/servers", "Private servers", ""),
    ("/stats", "Playtime", ""),
    ("/recap", "Year in review", ""),
    ("/portfolio", "Limiteds portfolio", ""),
    ("/screenshots", "Screenshots", ""),
    ("/friends", "Friends", ""),
    ("/party", "Party", "roblox party squad play together group"),
    ("/activity", "Friend activity", ""),
    ("/players", "Find players", ""),
    ("/chat", "Chat", ""),
    ("/inbox", "Inbox", ""),
    ("/communities", "Communities", ""),
    ("/marketplace", "Marketplace", ""),
    ("/tracked", "Tracked items", "price tracker"),
    ("/trades", "Trades", ""),
    ("/accounts", "Accounts", "quick login status chat"),
    ("/tools", "Alt tools", "multi launch window grid anti afk"),
    ("/macros", "Macros", ""),
    ("/flags", "Mods & flags", "fastflags fps cursor font generator import"),
    ("/settings", "Settings", "theme backup startup discord notifications engine roblox version update apk"),
    ("/droid", "Native runtime (research)", "android apk droid"),
];

#[derive(Default)]
pub struct State {
    q: String,
    sel: usize,
    focus: bool,
    home: Remote<Vec<games::GameCard>>,
    friends: Remote<Vec<social::Friend>>,
    hits: Remote<(Vec<games::GameCard>, Vec<social::PlayerResult>)>,
    searched: String,
    typed_at: f64,
}

impl State {
    pub fn reset(&mut self) {
        self.q.clear();
        self.sel = 0;
        self.focus = true;
        self.home.clear();
        self.friends.clear();
        self.hits.clear();
        self.searched.clear();
    }
}

enum Run {
    Go(Route),
    Account(u64),
    Theme(&'static str),
    Sidebar,
    Rejoin(u64, u64, Option<String>),
    Hop(u32, u64, u64, Option<String>),
    Play(u64),
    JoinFriend(u64, Option<String>),
    PlacePage(u64),
    Lookup(String),
}

struct Cmd {
    group: &'static str,
    label: String,
    hint: String,
    icon: &'static str,
    image: Option<String>,
    keywords: String,
    run: Run,
    /// Shift+Enter alternative.
    alt: Option<Run>,
}

fn matches(c: &Cmd, q: &str) -> bool {
    if q.is_empty() {
        return true;
    }
    let hay = format!("{} {} {}", c.label, c.group, c.keywords).to_lowercase();
    q.to_lowercase().split_whitespace().all(|w| hay.contains(w))
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let p = widgets::palette();
    let st = &mut app.palette;
    st.home.poll();
    st.friends.poll();
    st.hits.poll();
    st.home.ensure(ctx, || async {
        let h = games::home_games().await?;
        Ok(h.recent.into_iter().take(30).chain(h.favorites).collect())
    });
    if app.accounts.iter().any(|a| Some(a.user_id) == ruvai_core::settings::state().active_user_id) {
        st.friends.ensure(ctx, || social::friends());
    }
    // Live search once typing stops.
    let term = st.q.trim().to_string();
    let now = ctx.input(|i| i.time);
    if term.len() >= 3 && term != st.searched && now - st.typed_at > 0.35 {
        st.searched = term.clone();
        let term = term.clone();
        st.hits.load(ctx, async move {
            let (g, pl) = tokio::join!(games::search_games(&term), social::search_players(&term));
            Ok((g.unwrap_or_default().into_iter().take(6).collect(), pl.unwrap_or_default().into_iter().take(5).collect()))
        });
    } else if term.len() >= 3 && term != st.searched {
        ctx.request_repaint_after(std::time::Duration::from_millis(120));
    }
    if term.len() < 3 && !st.searched.is_empty() {
        st.hits.clear();
        st.searched.clear();
    }

    // Build the list.
    let mut cmds: Vec<Cmd> = vec![];
    let cmd = |group, label: String, icon, keywords: &str, run| Cmd { group, label, hint: String::new(), icon, image: None, keywords: keywords.into(), run, alt: None };
    for r in app.instances.iter().filter(|i| i.status == ruvai_core::instances::Status::InGame && i.user_id > 0) {
        if let Some(place) = r.place_id {
            cmds.push(cmd("Actions", format!("Rejoin @{}'s server", r.username), ic::ROTATE_CCW, "rejoin reconnect same server", Run::Rejoin(r.user_id, place, r.job_id.clone())));
            cmds.push(cmd("Actions", format!("Hop @{} to another server", r.username), ic::SHUFFLE, "hop server move", Run::Hop(r.pid, r.user_id, place, r.job_id.clone())));
        }
    }
    for a in &app.accounts {
        let mut c = cmd("Actions", format!("Switch to {}", a.label()), ic::USER_CIRCLE2, "account switch use", Run::Account(a.user_id));
        c.hint = format!("@{}", a.username);
        cmds.push(c);
    }
    let mut c = cmd("Actions", "Toggle sidebar".into(), ic::ZAP, "collapse expand", Run::Sidebar);
    c.hint = "Ctrl+B".into();
    cmds.push(c);
    for (id, name, _) in crate::theme::THEMES {
        let label = if *id == "custom" { "Theme: Custom accent".to_string() } else { format!("Theme: {name}") };
        cmds.push(cmd("Themes", label, ic::PALETTE, "theme color colour custom accent", Run::Theme(id)));
    }
    for (path, label, kw) in PAGES {
        if let Some(r) = Route::from_name(path) {
            cmds.push(cmd("Go to", label.to_string(), "", kw, Run::Go(r)));
        }
    }
    let friends = st.friends.data.clone().unwrap_or_default();
    for f in &friends {
        let in_game = f.info.presence == social::Presence::InGame && f.info.place_id.is_some();
        let hint = if in_game {
            format!("in {} · Shift+Enter: join", if f.info.last_location.is_empty() { "a game" } else { &f.info.last_location })
        } else {
            format!("@{}", f.username)
        };
        cmds.push(Cmd {
            group: "Friends",
            label: f.display_name.clone(),
            hint,
            icon: ic::USERS,
            image: f.headshot.clone(),
            keywords: f.username.clone(),
            run: Run::Go(Route::Profile(f.user_id)),
            alt: in_game.then(|| Run::JoinFriend(f.info.place_id.unwrap_or(0), f.info.game_id.clone())),
        });
    }
    let (ghits, phits) = st.hits.data.clone().unwrap_or_default();
    for pl in &phits {
        if friends.iter().any(|f| f.user_id == pl.user_id) {
            continue;
        }
        cmds.push(Cmd { group: "Players", label: pl.display_name.clone(), hint: format!("@{}", pl.username), icon: ic::USERS, image: pl.headshot.clone(), keywords: pl.username.clone(), run: Run::Go(Route::Profile(pl.user_id)), alt: None });
    }
    let mut seen = std::collections::HashSet::new();
    for (g, searched) in ghits.iter().map(|g| (g, true)).chain(st.home.data.iter().flatten().map(|g| (g, false))) {
        if !seen.insert(g.universe_id) {
            continue;
        }
        cmds.push(Cmd {
            group: if searched { "Roblox games" } else { "Your games" },
            label: g.name.clone(),
            hint: "Enter: game page · Shift+Enter: play".into(),
            icon: ic::GAMEPAD2,
            image: g.icon.clone(),
            keywords: format!("play {}", g.place_id),
            run: Run::Go(Route::Game(g.universe_id)),
            alt: Some(Run::Play(g.place_id)),
        });
    }
    let q = st.q.trim().to_string();
    // A pasted link, place id or @username goes straight to the top.
    let mut direct: Vec<Cmd> = vec![];
    if let Some(place) = crate::picker::place_id_from(&q) {
        direct.push(Cmd { group: "Go", label: format!("Play place {place}"), hint: "Enter: play · Shift+Enter: game page".into(), icon: ic::PLAY, image: None, keywords: q.clone(), run: Run::Play(place), alt: Some(Run::PlacePage(place)) });
    }
    if let Some(uid) = profile_id_from(&q) {
        direct.push(Cmd { group: "Go", label: format!("Open profile {uid}"), hint: String::new(), icon: ic::USERS, image: None, keywords: q.clone(), run: Run::Go(Route::Profile(uid)), alt: None });
    }
    if let Some(name) = q.strip_prefix('@').filter(|n| n.len() >= 3 && !n.contains(' ')) {
        direct.push(Cmd { group: "Go", label: format!("Find @{name}"), hint: String::new(), icon: ic::SEARCH, image: None, keywords: q.clone(), run: Run::Lookup(name.to_string()), alt: None });
    }
    let shown: Vec<Cmd> = direct.into_iter().chain(cmds.into_iter().filter(|c| c.group == "Roblox games" || c.group == "Players" || matches(c, &q))).take(60).collect();
    st.sel = st.sel.min(shown.len().saturating_sub(1));

    // Keys.
    let (down, up, enter, shift, esc) = ctx.input_mut(|i| {
        (
            i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
            i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
            i.key_pressed(egui::Key::Enter),
            i.modifiers.shift,
            i.key_pressed(egui::Key::Escape),
        )
    });
    if down {
        st.sel = (st.sel + 1).min(shown.len().saturating_sub(1));
    }
    if up {
        st.sel = st.sel.saturating_sub(1);
    }
    let mut chosen: Option<(usize, bool)> = enter.then_some((st.sel, shift));
    let mut close = esc;

    // Draw: scrim, then the dialog 12% down.
    let screen = ctx.content_rect();
    egui::Area::new(egui::Id::unique("palette-scrim")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let r = ui.allocate_rect(screen, Sense::click());
        ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(180));
        if r.clicked() {
            close = true;
        }
    });
    let w = 560.0f32.min(screen.width() * 0.92);
    let scroll_to_sel = down || up;
    egui::Area::new(egui::Id::unique("palette")).order(egui::Order::Tooltip).fixed_pos(egui::pos2(screen.center().x - w / 2.0, screen.top() + screen.height() * 0.12)).show(ctx, |ui| {
        egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.line_strong)).corner_radius(12).shadow(ctx.global_style().visuals.popup_shadow).show(ui, |ui| {
            ui.set_width(w);
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            // Input row.
            ui.horizontal(|ui| {
                ui.set_height(48.0);
                ui.add_space(14.0);
                ui.label(widgets::icon_text(ic::SEARCH, 15.0).color(p.mute));
                ui.add_space(10.0);
                let mut style = (**ui.style()).clone();
                style.visuals.extreme_bg_color = Color32::TRANSPARENT;
                style.visuals.widgets.inactive.bg_stroke = Stroke::NONE;
                style.visuals.widgets.hovered.bg_stroke = Stroke::NONE;
                style.visuals.selection.stroke = Stroke::NONE;
                ui.set_style(style);
                let before = st.q.clone();
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut st.q)
                        .hint_text(RichText::new("Search games, friends, players, pages and actions…").color(p.mute))
                        .font(font(14.0))
                        .frame(egui::Frame::NONE)
                        .desired_width(w - 110.0),
                );
                if st.focus {
                    resp.request_focus();
                    st.focus = false;
                }
                if st.q != before {
                    st.sel = 0;
                    st.typed_at = now;
                }
                if enter {
                    resp.request_focus();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(14.0);
                    egui::Frame::new().stroke(Stroke::new(1.0, p.line_strong)).corner_radius(4).inner_margin(egui::Margin::symmetric(6, 1)).show(ui, |ui| {
                        ui.label(RichText::new("Esc").size(10.0).color(p.mute));
                    });
                    if st.hits.loading() {
                        ui.add_space(8.0);
                        ui.add(egui::Spinner::new().size(14.0).color(p.mute));
                    }
                });
            });
            widgets::line(ui);
            egui::ScrollArea::vertical().max_height(screen.height() * 0.52).show(ui, |ui| {
                ui.add_space(6.0);
                if shown.is_empty() {
                    ui.add_space(18.0);
                    ui.vertical_centered(|ui| ui.label(RichText::new(if st.hits.loading() { "Searching Roblox…" } else { "No matches." }).size(13.0).color(p.mute)));
                    ui.add_space(18.0);
                }
                let mut last = "";
                for (i, c) in shown.iter().enumerate() {
                    if c.group != last {
                        last = c.group;
                        ui.add_space(8.0);
                        let mut job = egui::text::LayoutJob::default();
                        job.append(&c.group.to_uppercase(), 0.0, egui::TextFormat { font_id: font_semibold(10.0), color: p.mute, extra_letter_spacing: 1.8, ..Default::default() });
                        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 18.0), Sense::hover());
                        ui.painter().galley(egui::pos2(r.left() + 14.0, r.top() + 2.0), ui.painter().layout_job(job), p.mute);
                    }
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), Sense::click());
                    if resp.hovered() && ui.ctx().input(|i| i.pointer.delta() != Vec2::ZERO) {
                        st.sel = i;
                    }
                    let on = i == st.sel;
                    if on {
                        ui.painter().rect_filled(r, 0.0, p.hover);
                        if scroll_to_sel {
                            ui.scroll_to_rect(r, None);
                        }
                    }
                    let ir = Rect::from_center_size(egui::pos2(r.left() + 14.0 + 12.0, r.center().y), Vec2::splat(24.0));
                    if let Some(img) = &c.image {
                        egui::Image::new(img.clone()).corner_radius(4).paint_at(ui, ir);
                    } else if !c.icon.is_empty() {
                        ui.painter().text(egui::pos2(r.left() + 14.0 + 7.5, r.center().y), Align2::CENTER_CENTER, c.icon, font_icon(15.0), p.dim);
                    }
                    let tx = if c.image.is_some() { ir.right() + 12.0 } else { r.left() + 14.0 + 15.0 + 12.0 };
                    let mut right = r.right() - 14.0;
                    if !c.hint.is_empty() {
                        let hr = ui.painter().text(egui::pos2(right, r.center().y), Align2::RIGHT_CENTER, &c.hint, font(11.0), p.mute);
                        right = hr.left() - 12.0;
                    } else if on {
                        ui.painter().text(egui::pos2(right, r.center().y), Align2::RIGHT_CENTER, ic::CORNER_DOWN_LEFT, font_icon(12.0), p.mute);
                        right -= 24.0;
                    }
                    let clip = crate::widgets::trunc(ui.painter(), Rect::from_min_max(egui::pos2(tx, r.top()), egui::pos2(right, r.bottom())));
                    clip.text(egui::pos2(tx, r.center().y), Align2::LEFT_CENTER, &c.label, font(13.0), p.fg);
                    if resp.clicked() {
                        chosen = Some((i, false));
                    }
                }
                ui.add_space(6.0);
            });
        });
    });

    if let Some((i, alt)) = chosen {
        if let Some(c) = shown.into_iter().nth(i) {
            let run = if alt { c.alt.unwrap_or(c.run) } else { c.run };
            close = true;
            match run {
                Run::Go(r) => app.open(r),
                Run::Account(id) => app.set_active(id),
                Run::Theme(id) => {
                    SETTINGS.update(|s| s.theme = id.to_string());
                }
                Run::Sidebar => app.toggle_sidebar(),
                Run::Rejoin(uid, place, job) => app.launch(ruvai_core::instances::LaunchRequest { user_id: uid, target: place.to_string(), job_id: job, ..Default::default() }),
                Run::Hop(pid, uid, place, job) => crate::pages::tools::hop(app, pid, uid, place, job),
                Run::Play(place) | Run::JoinFriend(place, None) => app.play(place, None),
                Run::JoinFriend(place, job) => app.play(place, job),
                Run::PlacePage(place) => app.open_when(async move { Ok(Route::Game(ruvai_core::api::games::universe_for_place(place).await?)) }),
                Run::Lookup(name) => app.open_when(async move { Ok(Route::Profile(ruvai_core::api::lookup_user(&name).await?.user_id)) }),
            }
        }
    }
    if close {
        app.palette_open = false;
    }
}

/// A roblox.com/users/<id> link.
fn profile_id_from(s: &str) -> Option<u64> {
    let t = s.trim();
    let i = t.find("roblox.com/users/")?;
    let d: String = t[i + "roblox.com/users/".len()..].chars().take_while(|c| c.is_ascii_digit()).collect();
    d.parse().ok()
}
