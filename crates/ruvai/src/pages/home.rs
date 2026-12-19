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
    rows: Remote<HomeRows>,
    /// Cards for pinned games and collections.
    saved: Remote<Vec<GameCard>>,
    saved_ids: Vec<u64>,
    popular: Remote<Vec<(GameCard, PopularRank)>>,
    friends: Remote<Vec<Friend>>,
    target: String,
    editing: Option<(String, String)>,
    msg: Option<(bool, String)>,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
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
        if st.friends.stale(60) && !st.friends.loading() {
            st.friends.load(&ctx, social::friends());
        }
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

    let wide = ui.available_width() >= 760.0;
    let side_w = 240.0;
    let mut picked: Option<(GameCard, TileAction)> = None;
    let main_w = if wide { ui.available_width() - side_w - 16.0 } else { ui.available_width() };
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        ui.vertical(|ui| {
            ui.set_width(main_w);
            main_column(app, st, ui, &mut picked);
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

fn main_column(app: &mut App, st: &mut State, ui: &mut Ui, picked: &mut Option<(GameCard, TileAction)>) {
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
    pick(widgets::game_strip(ui, "continue", "Continue", &recent, |_| {}, None));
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

fn side_column(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    ui.spacing_mut().item_spacing.y = 12.0;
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
    // Playtime.
    let now = ruvai_core::accounts::now_ms();
    let today_start = {
        use chrono::{Local, TimeZone};
        let d = Local::now().date_naive().and_hms_opt(0, 0, 0).unwrap();
        Local.from_local_datetime(&d).single().map(|x| x.timestamp_millis()).unwrap_or(now - 86_400_000)
    };
    let today: i64 = ruvai_core::playtime::totals_between(today_start, now).iter().map(|t| t.ms).sum();
    let week: i64 = ruvai_core::playtime::totals_between(now - 7 * 86_400_000, now).iter().map(|t| t.ms).sum();
    panel_card(
        ui,
        "Playtime",
        |ui| {
            if link(ui, "More", 10.0).clicked() {
                go = Some(Route::Stats);
            }
        },
        |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                for (v, l) in [(today, "today"), (week, "this week")] {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(semibold(widgets::duration(v), 18.0));
                        ui.label(RichText::new(l).size(10.0).color(p.mute));
                    });
                }
            });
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
