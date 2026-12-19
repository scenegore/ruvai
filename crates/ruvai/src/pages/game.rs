use crate::app::App;
use crate::rt::Remote;
use crate::widgets::{self, card, muted, section, small};
use egui::{RichText, Ui, Vec2};
use ruvai_core::api::games::{self, Badge, GameDetails, ServerEntry};
use ruvai_core::instances::LaunchRequest;
use std::collections::HashMap;

#[derive(Default)]
pub struct State {
    id: u64,
    details: Remote<GameDetails>,
    servers: Remote<(Vec<ServerEntry>, Option<String>)>,
    more: Vec<ServerEntry>,
    more_task: Remote<(Vec<ServerEntry>, Option<String>)>,
    next: Option<String>,
    next_set: bool,
    badges: Remote<Vec<Badge>>,
    regions: HashMap<String, Remote<Option<ruvai_core::regions::Location>>>,
    tab: usize,
    smallest_first: bool,
    region_filter: String,
    fav: Remote<()>,
    finder: Remote<Option<ServerEntry>>,
    group_size: u64,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui, universe_id: u64) {
    if st.id != universe_id {
        *st = State { id: universe_id, group_size: 1, ..Default::default() };
    }
    let ctx = ui.ctx().clone();
    st.details.poll();
    st.servers.poll();
    st.badges.poll();
    if st.fav.poll() {
        st.details.load(&ctx, games::game_details(universe_id));
    }
    if st.finder.poll() {
        match (&st.finder.data, &st.finder.error) {
            (Some(Some(s)), _) => {
                let place = st.details.data.as_ref().map(|d| d.place_id).unwrap_or(0);
                app.play(place, Some(s.id.clone()));
            }
            (Some(None), _) => app.toast("warning", "No server found", "No server has room for your group right now."),
            (_, Some(e)) => app.toast("error", "Server finder", e.clone()),
            _ => {}
        }
    }
    for r in st.regions.values_mut() {
        r.poll();
    }
    st.details.ensure(&ctx, || games::game_details(universe_id));
    let Some(d) = st.details.data.clone() else {
        if let Some(e) = &st.details.error {
            if widgets::error(ui, e) {
                st.details.load(&ctx, games::game_details(universe_id));
            }
        } else {
            widgets::loading(ui);
        }
        return;
    };

    ui.horizontal(|ui| {
        widgets::image(ui, d.icon.as_deref(), Vec2::splat(150.0), 16);
        ui.vertical(|ui| {
            widgets::heading(ui, &d.name);
            muted(ui, format!("by {}", d.creator_name));
            ui.horizontal_wrapped(|ui| {
                small(ui, format!("👥 {} playing", widgets::commas(d.player_count as i64)));
                small(ui, format!("👁 {} visits", widgets::num(d.visits as i64)));
                small(ui, format!("⭐ {} favorites", widgets::num(d.favorited_count as i64)));
                if let (Some(u), Some(dn)) = (d.up_votes, d.down_votes) {
                    if u + dn > 0 {
                        small(ui, format!("👍 {}%", u * 100 / (u + dn)));
                    }
                }
                small(ui, format!("Max {} per server", d.max_players));
                if !d.updated.is_empty() {
                    small(ui, format!("Updated {}", widgets::ago_iso(&d.updated)));
                }
            });
            let mine = ruvai_core::playtime::totals_between(0, i64::MAX).into_iter().find(|t| t.place_id == d.place_id);
            if let Some(t) = mine {
                small(ui, format!("You've played {} over {} sessions", widgets::duration(t.ms), t.sessions));
            }
            ui.horizontal(|ui| {
                if widgets::primary(ui, "▶  Play").clicked() {
                    app.play(d.place_id, None);
                }
                if let Some(f) = d.is_favorited {
                    if ui.button(if f { "★ Favorited" } else { "☆ Favorite" }).clicked() {
                        st.fav.load(&ctx, games::set_favorite(universe_id, !f));
                    }
                }
                let pinned = ruvai_core::settings::state().pinned.contains(&universe_id);
                if ui.button(if pinned { "📌 Unpin" } else { "📌 Pin to Home" }).clicked() {
                    ruvai_core::settings::STATE.update(|s| {
                        if pinned {
                            s.pinned.retain(|x| *x != universe_id)
                        } else {
                            s.pinned.push(universe_id)
                        }
                    });
                    app.pages.home = Default::default();
                }
                if ui.button("Open on roblox.com").clicked() {
                    let _ = open::that(format!("https://www.roblox.com/games/{}", d.place_id));
                }
            });
        });
    });
    if !d.thumbnails.is_empty() {
        egui::ScrollArea::horizontal().id_salt("shots").show(ui, |ui| {
            ui.horizontal(|ui| {
                for t in &d.thumbnails {
                    widgets::image(ui, Some(t), Vec2::new(320.0, 180.0), 10);
                }
            });
        });
    }
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        for (i, t) in ["Servers", "About", "Badges"].iter().enumerate() {
            if ui.selectable_label(st.tab == i, *t).clicked() {
                st.tab = i;
            }
        }
    });
    ui.separator();
    match st.tab {
        1 => {
            ui.label(&d.description);
            small(ui, format!("Genre: {}  ·  Created {}", d.genre, widgets::date(&d.created)));
        }
        2 => badges(st, ui, &ctx, universe_id),
        _ => servers(app, st, ui, &ctx, &d),
    }
}

fn servers(app: &mut App, st: &mut State, ui: &mut Ui, ctx: &egui::Context, d: &GameDetails) {
    let place = d.place_id;
    let asc = st.smallest_first;
    st.servers.ensure(ctx, || games::servers(place, None, asc, true));
    if st.servers.poll() || (!st.next_set && st.servers.data.is_some()) {
        st.next = st.servers.data.as_ref().and_then(|d| d.1.clone());
        st.next_set = true;
    }
    if st.more_task.poll() {
        if let Some((page, next)) = st.more_task.data.take() {
            st.more.extend(page);
            st.next = next;
        }
    }
    ui.horizontal_wrapped(|ui| {
        if ui.checkbox(&mut st.smallest_first, "Smallest first").changed() {
            st.more.clear();
            st.next_set = false;
            let asc = st.smallest_first;
            st.servers.load(ctx, games::servers(place, None, asc, true));
        }
        if ui.button("⟳ Refresh").clicked() {
            st.more.clear();
            st.next_set = false;
            st.servers.load(ctx, games::servers(place, None, asc, true));
        }
        ui.separator();
        ui.label("Server finder: group of");
        ui.add(egui::DragValue::new(&mut st.group_size).range(1..=50));
        if ui.button("Find best fit & join").on_hover_text("The fullest server that still has room for everyone").clicked() {
            let n = st.group_size;
            st.finder.load(ctx, async move { games::find_server(place, n, "best-fit").await });
        }
        if ui.button("Random server").clicked() {
            st.finder.load(ctx, async move { games::find_server(place, 1, "random").await });
        }
        ui.separator();
        ui.add(egui::TextEdit::singleline(&mut st.region_filter).hint_text("Filter by region").desired_width(140.0));
    });
    if let Some(e) = &st.servers.error {
        widgets::error(ui, e);
        return;
    }
    let Some((first, _)) = st.servers.data.clone() else {
        widgets::loading(ui);
        return;
    };
    let list: Vec<ServerEntry> = first.iter().chain(st.more.iter()).cloned().collect();
    if list.is_empty() {
        widgets::empty(ui, "No public servers right now.");
    }
    let cookie = ruvai_core::api::active_cookie();
    let filter = st.region_filter.to_lowercase();
    for s in &list {
        let region = st.regions.get(&s.id).and_then(|r| r.data.clone()).flatten();
        if !filter.is_empty() && !region.as_ref().is_some_and(|l| l.label().to_lowercase().contains(&filter)) {
            continue;
        }
        card(ui, |ui| {
            ui.horizontal(|ui| {
                let frac = s.playing as f32 / s.max_players.max(1) as f32;
                ui.add(egui::ProgressBar::new(frac).desired_width(120.0).text(format!("{}/{}", s.playing, s.max_players)));
                if let Some(p) = s.ping {
                    small(ui, format!("{p} ms"));
                }
                if let Some(f) = s.fps {
                    small(ui, format!("{f:.0} fps"));
                }
                match st.regions.get(&s.id) {
                    Some(r) if r.loading() => {
                        ui.spinner();
                    }
                    Some(r) => small(ui, r.data.clone().flatten().map(|l| format!("📍 {}", l.label())).unwrap_or_else(|| "📍 Unknown".into())),
                    None => {
                        if let Some(c) = cookie.clone() {
                            if ui.small_button("📍 Region").clicked() {
                                let id = s.id.clone();
                                let mut r = Remote::default();
                                r.load(ctx, async move { ruvai_core::regions::region_of(place, &id, &c).await });
                                st.regions.insert(s.id.clone(), r);
                            }
                        }
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Join").clicked() {
                        app.play(place, Some(s.id.clone()));
                    }
                    egui::ComboBox::from_id_salt(format!("as-{}", s.id)).selected_text("Join as…").show_ui(ui, |ui| {
                        for a in app.accounts.clone() {
                            if ui.button(a.label()).clicked() {
                                app.launch(LaunchRequest { user_id: a.user_id, target: place.to_string(), job_id: Some(s.id.clone()), ..Default::default() });
                            }
                        }
                    });
                    if ui.small_button("Copy link").clicked() {
                        ui.ctx().copy_text(format!("https://www.roblox.com/games/start?placeId={place}&gameInstanceId={}", s.id));
                    }
                });
            });
        });
    }
    ui.horizontal(|ui| {
        if let Some(c) = cookie {
            if ui.button("📍 Find regions for the first 30").clicked() {
                for s in list.iter().take(30) {
                    if st.regions.contains_key(&s.id) {
                        continue;
                    }
                    let (id, c) = (s.id.clone(), c.clone());
                    let mut r = Remote::default();
                    r.load(ctx, async move {
                        // Spread out to stay under Roblox's rate limit.
                        tokio::time::sleep(std::time::Duration::from_millis(rand_delay())).await;
                        ruvai_core::regions::region_of(place, &id, &c).await
                    });
                    st.regions.insert(s.id.clone(), r);
                }
            }
        }
        if st.more_task.loading() {
            ui.spinner();
        } else if let Some(cur) = st.next.clone() {
            if ui.button("Load more").clicked() {
                st.more_task.load(ctx, async move { games::servers(place, Some(&cur), asc, true).await });
            }
        }
    });
}

fn rand_delay() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    (N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 30) * 400
}

fn badges(st: &mut State, ui: &mut Ui, ctx: &egui::Context, universe_id: u64) {
    st.badges.ensure(ctx, || games::game_badges(universe_id));
    let Some(list) = &st.badges.data else {
        if let Some(e) = &st.badges.error {
            widgets::error(ui, e);
        } else {
            widgets::loading(ui);
        }
        return;
    };
    let owned = list.iter().filter(|b| b.owned).count();
    section(ui, &format!("{owned} of {} badges earned", list.len()));
    for b in list {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                widgets::image(ui, b.icon.as_deref(), Vec2::splat(48.0), 24);
                ui.vertical(|ui| {
                    ui.label(RichText::new(format!("{}{}", if b.owned { "✅ " } else { "" }, b.name)).strong());
                    small(ui, format!("{:.1}% of players · {} awarded", b.win_rate * 100.0, widgets::num(b.awarded as i64)));
                    if !b.description.is_empty() {
                        muted(ui, &b.description);
                    }
                });
            });
        });
    }
}
