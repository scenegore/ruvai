//! Home, laid out like Kuro's: game rows on the left (pinned, collections,
//! continue, favorites, popular with friends, recommended) and a side column
//! (running clients, quick join, friends online, playtime).

use crate::app::{App, Route};
use crate::icon_codes as ic;
use crate::rt::Remote;
use crate::widgets::{self, TileAction, Variant, btn, btn_ex, caps, card, link, medium, panel_card, semibold, small_icon};
use egui::{RichText, Sense, Ui, Vec2};
use ruvai_core::api::games::{self, GameCard, HomeRows};
use ruvai_core::api::social::{self, Friend, Presence};
use ruvai_core::insights::PopularRank;
use ruvai_core::instances::{self, LaunchRequest, Status};
use ruvai_core::settings::{self, STATE};

#[derive(Default)]
pub struct State {
    pub(crate) rows: Remote<HomeRows>,
    /// Cards for pinned games and collections.
    pub(crate) saved: Remote<Vec<GameCard>>,
    saved_ids: Vec<u64>,
    popular: Remote<Vec<(GameCard, PopularRank)>>,
    pub(crate) friends: Remote<Vec<Friend>>,
    /// Wide 16:9 art for the library's games.
    pub(crate) banners: Remote<std::collections::HashMap<u64, String>>,
    banner_ids: Vec<u64>,
    /// The active account's full-body render.
    pub(crate) body: Remote<std::collections::HashMap<u64, String>>,
    body_for: Option<u64>,
    /// The game picked for the spotlight/deck (universe id) and when.
    pub(crate) spot: Option<u64>,
    pub(crate) spot_at: f64,
    /// Spotlight shelf page.
    pub(crate) shelf_page: usize,
    /// Carousel: the featured game last frame, the one sliding out, and
    /// which way (+1 = new comes from the right).
    pub(crate) last_feat: Option<(GameCard, &'static str)>,
    pub(crate) prev_feat: Option<(GameCard, &'static str)>,
    pub(crate) slide_dir: f32,
    /// Recommended strip page.
    pub(crate) rec_page: usize,
    target: String,
    editing: Option<(String, String)>,
    msg: Option<(bool, String)>,
    /// Fresh player counts and ratings, merged into the rows every 30 s.
    counts: Remote<Vec<GameCard>>,
    /// Games you joined this session, newest first: they lead "Your games"
    /// right away, before Roblox's own history catches up.
    joined: Vec<GameCard>,
    /// Places already handled (pid, place) and their lookups in flight.
    seen_joins: std::collections::HashSet<(u32, u64)>,
    join_lookups: Vec<crate::rt::Task<GameCard>>,
    /// Reload the rows at these times (after a join, Roblox updates its
    /// history a little later).
    reload_at: Vec<std::time::Instant>,
}

/// The bold home styles draw edge to edge (no page padding or outer scroll).
pub fn full_bleed() -> bool {
    matches!(settings::settings().home_style.as_str(), "spotlight" | "deck" | "split")
}

impl State {
    /// Pinned, then recent, then favourites, without repeats.
    pub(crate) fn library(&self) -> Vec<GameCard> {
        let saved = self.saved.data.clone().unwrap_or_default();
        let rows = self.rows.data.clone().unwrap_or_default();
        let mut out: Vec<GameCard> = settings::state().pinned.iter().filter_map(|id| saved.iter().find(|g| g.universe_id == *id).cloned()).collect();
        for g in self.joined.iter().chain(rows.recent.iter()).chain(rows.favorites.iter()) {
            if !out.iter().any(|x| x.universe_id == g.universe_id) {
                out.push(g.clone());
            }
        }
        out
    }
    pub(crate) fn banner(&self, universe_id: u64) -> Option<String> {
        self.banners.data.as_ref().and_then(|b| b.get(&universe_id).cloned())
    }
    pub(crate) fn body_url(&self) -> Option<String> {
        self.body_for.and_then(|id| self.body.data.as_ref().and_then(|b| b.get(&id).cloned()))
    }
    /// The featured game and the line above its name.
    pub(crate) fn featured(&self) -> Option<(GameCard, &'static str)> {
        let lib = self.library();
        if let Some(g) = self.spot.and_then(|id| lib.iter().find(|g| g.universe_id == id)) {
            return Some((g.clone(), "Up next"));
        }
        let rows = self.rows.data.as_ref();
        if let Some(g) = self.joined.first().or_else(|| rows.and_then(|r| r.recent.first())) {
            return Some((g.clone(), "Jump back in"));
        }
        lib.first().map(|g| (g.clone(), "Your games"))
    }
    pub(crate) fn pick(&mut self, ui: &Ui, universe_id: u64) {
        if self.spot != Some(universe_id) {
            self.spot = Some(universe_id);
            self.spot_at = ui.input(|i| i.time);
        }
    }
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    st.banners.poll();
    st.body.poll();
    st.rows.poll();
    st.saved.poll();
    st.popular.poll();
    st.friends.poll();
    if app.accounts.is_empty() {
        ui.add_space(64.0);
        ui.vertical_centered(|ui| {
            ui.set_max_width(384.0);
            card(ui, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(24.0);
                    ui.label(medium("Welcome to Ruvai", 15.0));
                    ui.label(RichText::new("Add a Roblox account to start playing.").size(13.0).color(p.dim));
                    ui.add_space(12.0);
                    if widgets::primary(ui, "Add account").clicked() {
                        app.open(Route::Accounts);
                    }
                    ui.add_space(24.0);
                });
            });
        });
        return;
    }
    let ctx = ui.ctx().clone();
    if app.active_id().is_some() {
        st.rows.ensure(&ctx, games::home_games);
        st.popular.ensure(&ctx, games::friends_popular);
        if st.friends.stale(30) && !st.friends.loading() {
            st.friends.load(&ctx, social::friends());
        }
        keep_live(app, st, &ctx);
    }
    let state = settings::state();
    let mut want: Vec<u64> = state.pinned.clone();
    for c in &state.collections {
        want.extend(c.universe_ids.iter().copied());
    }
    want.sort_unstable();
    want.dedup();
    if want != st.saved_ids {
        st.saved_ids = want.clone();
        if !want.is_empty() {
            st.saved.load(&ctx, async move { games::game_cards(&want).await });
        }
    }

    // Art for the bold styles: wide banners and the full-body render.
    let style = settings::settings().home_style;
    if style != "classic" {
        let mut ids: Vec<u64> = st.library().iter().take(48).map(|g| g.universe_id).collect();
        if let Some(r) = &st.rows.data {
            ids.extend(r.recommended.iter().take(24).map(|g| g.universe_id));
        }
        ids.sort_unstable();
        ids.dedup();
        if !ids.is_empty() && ids != st.banner_ids {
            st.banner_ids = ids.clone();
            st.banners.load(&ctx, async move { Ok(games::banners(&ids).await) });
        }
        if let Some(uid) = app.active_id() {
            if st.body_for != Some(uid) {
                st.body_for = Some(uid);
                st.body.load(&ctx, async move { Ok(ruvai_core::api::thumbnails(ruvai_core::api::Thumb::Avatar, &[uid], "420x420").await) });
            }
        }
    }
    match style.as_str() {
        "spotlight" => return super::home_styles::spotlight(app, st, ui),
        "deck" => return super::home_styles::deck(app, st, ui),
        "split" => return super::home_styles::split(app, st, ui),
        _ => {}
    }
    rest(app, st, ui, false);
}

/// Keeps Home's numbers current: player counts and ratings every 30 s, the
/// rows every 2 minutes, and the games you join go to the front of your
/// library at once (then Roblox's history is re-read as it catches up).
fn keep_live(app: &App, st: &mut State, ctx: &egui::Context) {
    use std::time::{Duration, Instant};
    // Counts: one light request for everything on the page.
    if st.counts.poll() {
        if let Some(fresh) = st.counts.data.take() {
            let by: std::collections::HashMap<u64, &GameCard> = fresh.iter().map(|g| (g.universe_id, g)).collect();
            let patch = |g: &mut GameCard| {
                if let Some(f) = by.get(&g.universe_id) {
                    g.player_count = f.player_count.or(g.player_count);
                    g.up_votes = f.up_votes.or(g.up_votes);
                    g.down_votes = f.down_votes.or(g.down_votes);
                }
            };
            if let Some(r) = &mut st.rows.data {
                r.recent.iter_mut().chain(r.favorites.iter_mut()).chain(r.recommended.iter_mut()).for_each(patch);
            }
            st.saved.data.iter_mut().flatten().for_each(patch);
            st.popular.data.iter_mut().flatten().for_each(|(g, _)| patch(g));
            st.joined.iter_mut().for_each(patch);
        }
    }
    let have_rows = st.rows.data.is_some();
    if have_rows && st.counts.stale(30) && !st.counts.loading() && st.rows.loaded_at.is_some_and(|t| t.elapsed() > Duration::from_secs(25)) {
        let mut ids: Vec<u64> = st.library().iter().map(|g| g.universe_id).collect();
        if let Some(r) = &st.rows.data {
            ids.extend(r.recommended.iter().map(|g| g.universe_id));
        }
        ids.extend(st.popular.data.iter().flatten().map(|(g, _)| g.universe_id));
        ids.sort_unstable();
        ids.dedup();
        if !ids.is_empty() {
            st.counts.load(ctx, async move { games::game_counts(&ids).await });
        }
    }
    // Joins: put the game first straight away.
    for i in app.instances.iter().filter(|i| i.status == Status::InGame) {
        let Some(place) = i.place_id else { continue };
        if st.seen_joins.insert((i.pid, place)) {
            let known = st.library().into_iter().chain(st.rows.data.iter().flat_map(|r| r.recommended.clone())).chain(st.popular.data.iter().flatten().map(|(g, _)| g.clone())).find(|g| g.place_id == place);
            match known {
                Some(g) => joined_first(st, g),
                None => st.join_lookups.push(crate::rt::Task::spawn(ctx, async move {
                    let uni = games::universe_for_place(place).await?;
                    games::game_cards(&[uni]).await?.into_iter().next().ok_or_else(|| anyhow::anyhow!("no game for place {place}"))
                })),
            }
            let now = Instant::now();
            st.reload_at.extend([now + Duration::from_secs(10), now + Duration::from_secs(60)]);
        }
    }
    let mut found = vec![];
    st.join_lookups.retain_mut(|t| match t.take() {
        Some(Ok(g)) => {
            found.push(g);
            false
        }
        Some(Err(_)) => false,
        None => true,
    });
    for g in found {
        joined_first(st, g);
    }
    // Rows: every 2 minutes, and on the schedule a join set.
    let due = st.reload_at.iter().any(|t| Instant::now() >= *t);
    if have_rows && !st.rows.loading() && (due || st.rows.stale(120)) {
        st.reload_at.retain(|t| Instant::now() < *t);
        st.rows.load(ctx, games::home_games());
    }
    if let Some(next) = st.reload_at.iter().min() {
        ctx.request_repaint_after(next.saturating_duration_since(Instant::now()));
    }
    ctx.request_repaint_after(Duration::from_secs(30));
}

fn joined_first(st: &mut State, g: GameCard) {
    st.joined.retain(|x| x.universe_id != g.universe_id);
    st.joined.insert(0, g);
    st.joined.truncate(8);
}

/// Kuro's home: game rows with a side column. Also shown under the
/// spotlight (without its Continue row, which the spotlight already has).
pub(crate) fn rest(app: &mut App, st: &mut State, ui: &mut Ui, skip_continue: bool) {
    let wide = ui.available_width() >= 760.0;
    let side_w = 240.0;
    let mut picked: Option<(GameCard, TileAction)> = None;
    let main_w = if wide { ui.available_width() - side_w - 16.0 } else { ui.available_width() };
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        ui.vertical(|ui| {
            ui.set_width(main_w);
            main_column(app, st, ui, &mut picked, skip_continue);
        });
        if wide {
            ui.vertical(|ui| {
                ui.set_width(side_w);
                side_column(app, st, ui);
            });
        }
    });
    if !wide {
        ui.add_space(8.0);
        side_column(app, st, ui);
    }
    match picked {
        Some((g, TileAction::Play)) => app.play(g.place_id, None),
        Some((g, TileAction::Servers)) => app.drawer.open(g, true),
        Some((g, TileAction::Open)) => app.drawer.open(g, false),
        None => {}
    }
}

fn main_column(app: &mut App, st: &mut State, ui: &mut Ui, picked: &mut Option<(GameCard, TileAction)>, skip_continue: bool) {
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    ui.horizontal(|ui| {
        let title = app.active_account().map(|a| format!("Hey, {}", a.label())).unwrap_or_else(|| "Home".into());
        ui.label(semibold(title, 18.0));
        if small_icon(ui, ic::REFRESH_CW, 12.0, "Refresh").clicked() {
            st.rows.load(&ctx, games::home_games());
            st.popular.load(&ctx, games::friends_popular());
            st.saved_ids.clear();
        }
    });
    ui.add_space(8.0);
    profiles_strip(app, ui);
    if st.rows.data.is_none() && st.rows.error.is_none() {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(13.0).color(p.mute));
            ui.label(RichText::new("Loading your games…").size(12.0).color(p.mute));
        });
        return;
    }
    if let Some(e) = &st.rows.error {
        widgets::notice(ui, e.clone(), true);
        return;
    }
    let rows = st.rows.data.clone().unwrap_or_default();
    if rows.recent.is_empty() && rows.favorites.is_empty() && rows.recommended.is_empty() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.label(RichText::new("Nothing here yet. Find something in").size(12.0).color(p.mute));
            if ui.add(egui::Label::new(RichText::new("Discover").size(12.0).underline()).sense(Sense::click())).clicked() {
                app.open(Route::Discover);
            }
        });
        return;
    }
    let saved = st.saved.data.clone().unwrap_or_default();
    let cards_for = |ids: &[u64]| -> Vec<GameCard> { ids.iter().filter_map(|id| saved.iter().find(|g| g.universe_id == *id).cloned()).collect() };
    let state = settings::state();
    let mut pick = |r: Option<(GameCard, TileAction)>| {
        if r.is_some() {
            *picked = r;
        }
    };
    pick(widgets::game_strip(ui, "pinned", "Pinned", &cards_for(&state.pinned), |_| {}, None));
    collection_rows(st, ui, &state.collections, &cards_for, &mut pick);
    let recent: Vec<GameCard> = rows.recent.iter().take(40).cloned().collect();
    if !skip_continue {
        pick(widgets::game_strip(ui, "continue", "Continue", &recent, |_| {}, None));
    }
    pick(widgets::game_strip(ui, "favorites", "Favorites", &rows.favorites, |_| {}, None));
    let popular = st.popular.data.clone().unwrap_or_default();
    let pop_games: Vec<GameCard> = popular.iter().map(|(g, _)| g.clone()).collect();
    let below = |ui: &mut Ui, g: &GameCard| {
        let Some((_, r)) = popular.iter().find(|(x, _)| x.universe_id == g.universe_id) else { return };
        let names: Vec<String> = r.friends.iter().map(|f| f.1.clone()).collect();
        let resp = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let n = r.friends.len().min(3);
            let (rect, _) = ui.allocate_exact_size(Vec2::new(16.0 + (n.saturating_sub(1)) as f32 * 10.0, 16.0), Sense::hover());
            for (i, f) in r.friends.iter().take(3).enumerate() {
                let c = egui::pos2(rect.left() + 8.0 + i as f32 * 10.0, rect.center().y);
                ui.painter().circle_filled(c, 8.0, p.ink);
                ui.painter().circle_filled(c, 7.0, p.raise);
                if let Some(h) = &f.2 {
                    egui::Image::new(h.clone()).corner_radius(7).paint_at(ui, egui::Rect::from_center_size(c, Vec2::splat(14.0)));
                }
            }
            let text = if r.playing_now > 0 { format!("{} playing now", r.playing_now) } else { format!("{} friends", r.friends.len()) };
            ui.label(RichText::new(text).size(10.0).color(p.mute));
        });
        resp.response.on_hover_text(names.join(", "));
    };
    pick(widgets::game_strip(ui, "popular", "Popular with your friends", &pop_games, |_| {}, Some(&below)));
    pick(widgets::game_strip(ui, "recommended", "Recommended for you", &rows.recommended, |_| {}, None));
}

fn collection_rows(
    st: &mut State,
    ui: &mut Ui,
    list: &[settings::Collection],
    cards_for: &dyn Fn(&[u64]) -> Vec<GameCard>,
    pick: &mut dyn FnMut(Option<(GameCard, TileAction)>),
) {
    let p = widgets::pal(ui);
    let n = list.len();
    for (i, c) in list.iter().enumerate() {
        if let Some((id, name)) = &mut st.editing {
            if *id == c.id {
                let mut done = None;
                ui.horizontal(|ui| {
                    widgets::input(ui, name, "Collection name", 224.0);
                    if btn_ex(ui, Variant::Secondary, None, "Save", !name.trim().is_empty()).clicked() {
                        done = Some(true);
                    }
                    if btn(ui, Variant::Ghost, None, "Cancel").clicked() {
                        done = Some(false);
                    }
                });
                if let Some(save) = done {
                    if save {
                        let (id, name) = (id.clone(), name.trim().to_string());
                        STATE.update(|s| s.collections.iter_mut().filter(|x| x.id == id).for_each(|x| x.name = name.clone()));
                    }
                    st.editing = None;
                }
                ui.add_space(4.0);
            }
        }
        let games = cards_for(&c.universe_ids);
        let mut action: Option<(&str, i32)> = None;
        if games.is_empty() {
            ui.horizontal(|ui| {
                ui.label(semibold(&c.name, 12.0));
                ui.label(RichText::new("Empty. Add games from their game page.").size(12.0).color(p.mute));
                if small_icon(ui, ic::TRASH2, 12.0, &format!("Delete {}", c.name)).clicked() {
                    action = Some(("delete", 0));
                }
            });
            ui.add_space(20.0);
        } else {
            let editing = st.editing.as_ref().is_some_and(|e| e.0 == c.id);
            let title = if editing { String::new() } else { c.name.clone() };
            let r = widgets::game_strip(
                ui,
                &format!("col-{}", c.id),
                &title,
                &games,
                |ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(9.0, 12.0), Sense::hover());
                    ui.painter().vline(r.center().x, r.y_range(), egui::Stroke::new(1.0, p.line));
                    if small_icon(ui, ic::TRASH2, 12.0, &format!("Delete {}", c.name)).clicked() {
                        action = Some(("delete", 0));
                    }
                    if small_icon(ui, ic::PENCIL, 12.0, &format!("Rename {}", c.name)).clicked() {
                        action = Some(("rename", 0));
                    }
                    if widgets::small_icon_ex(ui, ic::ARROW_DOWN, 12.0, &format!("Move {} down", c.name), i + 1 < n).clicked() {
                        action = Some(("move", 1));
                    }
                    if widgets::small_icon_ex(ui, ic::ARROW_UP, 12.0, &format!("Move {} up", c.name), i > 0).clicked() {
                        action = Some(("move", -1));
                    }
                },
                None,
            );
            pick(r);
        }
        match action {
            Some(("delete", _)) => {
                let id = c.id.clone();
                STATE.update(|s| s.collections.retain(|x| x.id != id));
            }
            Some(("rename", _)) => st.editing = Some((c.id.clone(), c.name.clone())),
            Some(("move", d)) => {
                let j = (i as i32 + d) as usize;
                STATE.update(|s| {
                    if j < s.collections.len() && i < s.collections.len() {
                        s.collections.swap(i, j);
                    }
                });
            }
            _ => {}
        }
    }
}

fn profiles_strip(app: &mut App, ui: &mut Ui) {
    let profiles = settings::settings().profiles;
    if profiles.is_empty() {
        return;
    }
    let p = widgets::pal(ui);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        caps(ui, "Profiles");
        ui.add_space(4.0);
        for pr in profiles {
            let g = ui.painter().layout_no_wrap(pr.name.clone(), widgets::font(12.0), p.fg);
            let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 40.0, 28.0), Sense::click());
            ui.painter().rect(r, 14, if resp.hovered() { p.hover } else { egui::Color32::TRANSPARENT }, egui::Stroke::new(1.0, p.line_strong), egui::StrokeKind::Inside);
            let tri = egui::Rect::from_center_size(egui::pos2(r.left() + 17.0, r.center().y), Vec2::splat(10.0));
            ui.painter().add(egui::Shape::convex_polygon(vec![tri.left_top() + Vec2::new(1.5, 0.0), tri.left_bottom() + Vec2::new(1.5, 0.0), egui::pos2(tri.right(), tri.center().y)], p.fg, egui::Stroke::NONE));
            ui.painter().galley(egui::pos2(r.left() + 27.0, r.center().y - g.size().y / 2.0), g, p.fg);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                crate::pages::tools::start_profile(pr.clone());
                app.toast("info", format!("Starting “{}”", pr.name), "");
            }
        }
        if link(ui, "Edit", 11.0).clicked() {
            app.open(Route::Tools);
        }
    });
    ui.add_space(8.0);
}

pub(crate) fn side_column(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    ui.spacing_mut().item_spacing.y = 12.0;
    running_card(app, st, ui);
    // Quick join.
    let mut go_tools = false;
    let mut join = false;
    panel_card(
        ui,
        "Quick join",
        |ui| {
            go_tools = link(ui, "Multi-launch", 10.0).clicked();
        },
        |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let r = widgets::input(ui, &mut st.target, "Link or place ID", ui.available_width() - 40.0);
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    join = true;
                }
                if btn_ex(ui, Variant::Primary, Some(ic::PLAY), "", !st.target.trim().is_empty() && !app.launching() && app.active_id().is_some()).on_hover_text("Join").clicked() {
                    join = true;
                }
            });
            if let Some(a) = app.active_account() {
                ui.label(RichText::new(format!("as @{}", a.username)).size(10.0).color(p.mute));
            }
        },
    );
    if go_tools {
        app.open(Route::Tools);
    }
    if join && !st.target.trim().is_empty() {
        if let Some(uid) = app.active_id() {
            app.launch(LaunchRequest { user_id: uid, target: st.target.trim().to_string(), ..Default::default() });
        }
    }
    // Friends online.
    let online: Vec<Friend> = st.friends.data.iter().flatten().filter(|f| matches!(f.info.presence, Presence::InGame | Presence::Online | Presence::InStudio)).cloned().collect();
    let title = match &st.friends.data {
        Some(_) => format!("Friends online · {}", online.len()),
        None => "Friends online".into(),
    };
    let mut go: Option<Route> = None;
    let mut go_all = false;
    let mut play: Option<(u64, Option<String>)> = None;
    panel_card(
        ui,
        &title,
        |ui| {
            if link(ui, "All", 10.0).clicked() {
                go_all = true;
            }
        },
        |ui| {
            if st.friends.data.is_none() {
                ui.add(egui::Spinner::new().size(12.0).color(p.mute));
            } else if online.is_empty() {
                ui.label(RichText::new("Nobody's online right now.").size(11.0).color(p.mute));
            } else {
                ui.spacing_mut().item_spacing.y = 6.0;
                for f in online.iter().take(8) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let r = widgets::avatar(ui, f.headshot.as_deref(), 28.0);
                        let c = r.rect.right_bottom() - Vec2::splat(3.0);
                        ui.painter().circle_filled(c, 5.0, p.panel);
                        ui.painter().circle_filled(c, 3.5, if f.info.presence == Presence::InGame { p.fg } else { p.dim });
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width() - 30.0);
                            ui.spacing_mut().item_spacing.y = 0.0;
                            let n = ui.add(egui::Label::new(medium(&f.display_name, 12.0)).truncate().sense(Sense::click()));
                            if n.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                go = Some(Route::Profile(f.user_id));
                            }
                            let loc = if f.info.presence == Presence::InGame {
                                if f.info.last_location.is_empty() { "In game".to_string() } else { f.info.last_location.clone() }
                            } else {
                                "Online".into()
                            };
                            ui.add(egui::Label::new(RichText::new(loc).size(10.0).color(p.mute)).truncate());
                        });
                        if f.info.presence == Presence::InGame {
                            if let Some(place) = f.info.place_id {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if widgets::play_button(ui, 24.0).on_hover_text("Join").clicked() {
                                        play = Some((place, f.info.game_id.clone()));
                                    }
                                });
                            }
                        }
                    });
                }
            }
        },
    );
    if go_all {
        go = Some(Route::Friends);
    }
    if let Some(r) = go {
        app.open(r);
    }
    if let Some((place, job)) = play {
        app.play(place, job);
    }
}

/// Running clients with close / hop / rejoin.
pub(crate) fn running_card(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    // Running.
    let running = app.instances.clone();
    if !running.is_empty() {
        let mut act: Option<(u8, ruvai_core::instances::Instance)> = None;
        panel_card(ui, &format!("Running · {}", running.len()), |_| {}, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for r in &running {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (d, _) = ui.allocate_exact_size(Vec2::splat(6.0), Sense::hover());
                    ui.painter().circle_filled(d.center(), 3.0, if r.status == Status::InGame { p.fg } else { p.mute });
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width() - 72.0);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.add(egui::Label::new(medium(format!("@{}", r.username), 12.0)).truncate());
                        let s = match r.status {
                            Status::InGame => "In game",
                            Status::Menu => "In menu",
                            Status::Starting => "Starting…",
                        };
                        ui.label(RichText::new(s).size(10.0).color(p.mute));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        if small_icon(ui, ic::X, 12.0, "Close").clicked() {
                            act = Some((0, r.clone()));
                        }
                        if r.status == Status::InGame && r.user_id > 0 && r.place_id.is_some() {
                            if small_icon(ui, ic::SHUFFLE, 12.0, "Hop to another server").clicked() {
                                act = Some((1, r.clone()));
                            }
                            if small_icon(ui, ic::ROTATE_CCW, 12.0, "Rejoin this server").clicked() {
                                act = Some((2, r.clone()));
                            }
                        }
                    });
                });
            }
            if let Some((err, m)) = &st.msg {
                widgets::notice(ui, m.clone(), *err);
            }
        });
        match act {
            Some((0, r)) => instances::kill(r.pid),
            Some((1, r)) => crate::pages::tools::hop(app, r.pid, r.user_id, r.place_id.unwrap_or(0), r.job_id.clone()),
            Some((_, r)) => {
                instances::mark_hopping(r.pid);
                instances::kill(r.pid);
                app.launch(LaunchRequest { user_id: r.user_id, target: r.place_id.unwrap_or(0).to_string(), job_id: r.job_id.clone(), ..Default::default() });
            }
            None => {}
        }
    }
}

/// Under the bold home styles: only what you'd act on. Running clients,
/// friends in game (Join), Roblox's recommendations, and your playtime.
pub(crate) fn below(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    ui.spacing_mut().item_spacing.y = 12.0;
    if !app.instances.is_empty() {
        running_card(app, st, ui);
    }
    let in_game: Vec<Friend> = st.friends.data.iter().flatten().filter(|f| f.info.presence == Presence::InGame).cloned().collect();
    let mut join = None;
    let mut go = None;
    if !in_game.is_empty() {
        ui.label(semibold(format!("Friends in game · {}", in_game.len()), 14.0));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            for (i, f) in in_game.iter().take(12).enumerate() {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(236.0, 52.0), Sense::click());
                let hov = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.15);
                let r = r.translate(Vec2::new(0.0, -2.0 * hov));
                ui.painter().rect(r, 12, p.panel, egui::Stroke::new(1.0, p.line.lerp_to_gamma(p.hi, hov * 0.8)), egui::StrokeKind::Inside);
                let av = egui::Rect::from_center_size(egui::pos2(r.left() + 26.0, r.center().y), Vec2::splat(34.0));
                ui.painter().circle_filled(av.center(), 17.0, p.raise);
                if let Some(h) = &f.headshot {
                    egui::Image::new(h.clone()).corner_radius(17).paint_at(ui, av);
                }
                ui.painter().circle_filled(av.right_bottom() - Vec2::splat(4.0), 5.5, p.panel);
                ui.painter().circle_filled(av.right_bottom() - Vec2::splat(4.0), 4.0, egui::Color32::from_rgb(77, 163, 255));
                let tx = av.right() + 10.0;
                let clip = crate::widgets::trunc(ui.painter(), egui::Rect::from_min_max(egui::pos2(tx, r.top()), egui::pos2(r.right() - 60.0, r.bottom())));
                clip.text(egui::pos2(tx, r.center().y - 8.0), egui::Align2::LEFT_CENTER, &f.display_name, widgets::font_medium(12.5), p.fg);
                let loc = if f.info.last_location.is_empty() { "In game".to_string() } else { f.info.last_location.clone() };
                clip.text(egui::pos2(tx, r.center().y + 8.0), egui::Align2::LEFT_CENTER, loc, widgets::font(10.5), p.mute);
                if let Some(place) = f.info.place_id {
                    let jr = egui::Rect::from_center_size(egui::pos2(r.right() - 32.0, r.center().y), Vec2::new(46.0, 26.0));
                    let jb = ui.interact(jr, resp.id.with("join"), Sense::click());
                    ui.painter().rect_filled(jr.expand(if jb.hovered() { 1.5 } else { 0.0 }), 8, p.hi);
                    ui.painter().text(jr.center(), egui::Align2::CENTER_CENTER, "Join", widgets::font_semibold(11.0), p.hi_fg);
                    if jb.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        join = Some((place, f.info.game_id.clone()));
                    }
                }
                crate::motion::reveal(ui, resp.id, i, r, p.ink, 12.0);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    go = Some(Route::Profile(f.user_id));
                }
            }
        });
        ui.add_space(6.0);
    }
    let rows = st.rows.data.clone().unwrap_or_default();
    let mut picked = None;
    if !rows.recommended.is_empty() {
        let bounds = ui.clip_rect().shrink(4.0);
        let (x, page) = super::home_styles::game_shelf(ui, &p, st, "rec", "Recommended for you", "", &rows.recommended, st.rec_page, bounds, None);
        st.rec_page = page;
        picked = x;
        ui.add_space(6.0);
    }
    match picked {
        // Not in your library, so clicking shows its details instead.
        Some(super::home_styles::Act::Select(id)) => {
            if let Some(g) = rows.recommended.iter().find(|g| g.universe_id == id) {
                app.drawer.open(g.clone(), false);
            }
        }
        x => super::home_styles::run(app, st, ui, x),
    }
    if let Some((place, job)) = join {
        app.play(place, job);
    }
    if let Some(r) = go {
        app.open(r);
    }
}
