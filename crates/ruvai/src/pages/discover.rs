//! Discover, like Kuro's: search (or paste a link), genre chips with counts,
//! a sort menu, and the Roblox sorts as grids.

use crate::app::App;
use crate::rt::Remote;
use crate::widgets::{self, TileAction};
use egui::{RichText, Ui};
use ruvai_core::api::games::{self, DiscoverSort, GameCard};

const SORTS: &[&str] = &["Recommended", "Most playing", "Best rated", "Most liked", "A–Z"];

#[derive(Default)]
pub struct State {
    sorts: Remote<Vec<DiscoverSort>>,
    results: Remote<Vec<GameCard>>,
    query: String,
    searched: String,
    typed_at: f64,
    genre: Option<String>,
    sort: usize,
}

fn ratio(g: &GameCard) -> f64 {
    let total = g.up_votes.unwrap_or(0) + g.down_votes.unwrap_or(0);
    if total < 50 { -1.0 } else { g.up_votes.unwrap_or(0) as f64 / total as f64 }
}

async fn search(q: String) -> anyhow::Result<Vec<GameCard>> {
    // A pasted link or place id opens that game directly.
    let digits: String = {
        let after = q.split("games/").nth(1).unwrap_or(&q);
        after.chars().skip_while(|c| !c.is_ascii_digit()).take_while(|c| c.is_ascii_digit()).collect()
    };
    if digits.len() >= 4 && (q.chars().all(|c| c.is_ascii_digit()) || q.contains("roblox.com")) {
        let uid = games::universe_for_place(digits.parse()?).await?;
        let d = games::game_details(uid).await?;
        return Ok(vec![GameCard {
            universe_id: d.universe_id,
            place_id: d.place_id,
            name: d.name,
            player_count: Some(d.player_count),
            up_votes: d.up_votes,
            down_votes: d.down_votes,
            icon: d.icon,
            genre: Some(d.genre).filter(|g| !g.is_empty()),
        }]);
    }
    games::search_games(&q).await
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    st.sorts.poll();
    st.results.poll();
    let ctx = ui.ctx().clone();
    st.sorts.ensure(&ctx, games::discover_sorts);
    widgets::page_header(ui, "Discover", None, |_| {});
    let before = st.query.clone();
    widgets::search_big(ui, &mut st.query, "Search experiences, or paste a game link");
    let now = ui.input(|i| i.time);
    if st.query != before {
        st.typed_at = now;
    }
    let q = st.query.trim().to_string();
    if q.is_empty() {
        if !st.searched.is_empty() {
            st.results.clear();
            st.searched.clear();
        }
    } else if q != st.searched {
        if now - st.typed_at > 0.35 {
            st.searched = q.clone();
            st.results.load(&ctx, search(q.clone()));
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
    ui.add_space(8.0);

    let searching = !st.searched.is_empty();
    let pool: Vec<GameCard> = {
        let mut seen = std::collections::HashSet::new();
        let src: Vec<GameCard> = if searching { st.results.data.clone().unwrap_or_default() } else { st.sorts.data.iter().flatten().flat_map(|s| s.games.clone()).collect() };
        src.into_iter().filter(|g| seen.insert(g.universe_id)).collect()
    };
    let mut genres: Vec<(String, usize)> = vec![];
    for g in pool.iter().filter_map(|g| g.genre.clone()) {
        match genres.iter_mut().find(|(x, _)| *x == g) {
            Some(e) => e.1 += 1,
            None => genres.push((g, 1)),
        }
    }
    genres.sort_by(|a, b| b.1.cmp(&a.1));
    if st.genre.as_ref().is_some_and(|g| !genres.iter().any(|(x, _)| x == g)) {
        st.genre = None;
    }
    if !genres.is_empty() {
        ui.horizontal_top(|ui| {
            let w = ui.available_width() - 190.0;
            ui.vertical(|ui| {
                ui.set_width(w);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                    if widgets::pill(ui, "All genres", None, st.genre.is_none()).clicked() {
                        st.genre = None;
                    }
                    for (g, n) in &genres {
                        let on = st.genre.as_deref() == Some(g.as_str());
                        if widgets::pill(ui, g, Some(*n), on).clicked() {
                            st.genre = if on { None } else { Some(g.clone()) };
                        }
                    }
                });
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                widgets::select(ui, "discover-sort", &mut st.sort, SORTS, 130.0);
                ui.label(RichText::new("Sort").size(12.0).color(p.mute));
            });
        });
        ui.add_space(16.0);
    }
    if let Some(e) = st.sorts.error.clone().or(st.results.error.clone()) {
        widgets::notice(ui, e, true);
        ui.add_space(8.0);
    }
    let mut picked = None;
    if st.results.loading() || (!searching && st.sorts.data.is_none() && st.sorts.error.is_none()) {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(13.0).color(p.mute));
            ui.label(RichText::new(if st.results.loading() { "Searching…" } else { "Loading…" }).size(12.0).color(p.mute));
        });
    } else if searching && st.results.data.as_ref().is_some_and(|r| r.is_empty()) {
        ui.label(RichText::new("No experiences found.").size(13.0).color(p.mute));
    } else if st.genre.is_some() || st.sort != 0 {
        let mut list: Vec<GameCard> = pool.iter().filter(|g| st.genre.is_none() || g.genre == st.genre).cloned().collect();
        match st.sort {
            1 => list.sort_by(|a, b| b.player_count.unwrap_or(0).cmp(&a.player_count.unwrap_or(0))),
            2 => list.sort_by(|a, b| ratio(b).partial_cmp(&ratio(a)).unwrap_or(std::cmp::Ordering::Equal)),
            3 => list.sort_by(|a, b| b.up_votes.unwrap_or(0).cmp(&a.up_votes.unwrap_or(0))),
            4 => list.sort_by_key(|g| g.name.to_lowercase()),
            _ => {}
        }
        if list.is_empty() {
            ui.label(RichText::new(format!("No {} games here.", st.genre.clone().unwrap_or_default())).size(13.0).color(p.mute));
        } else {
            let head = st.genre.clone().unwrap_or_else(|| if searching { format!("Results for “{}”", st.searched) } else { "All games".into() });
            picked = widgets::game_section(ui, &format!("{head} · {} · {}", list.len(), SORTS[st.sort]), &list);
        }
    } else if searching {
        let r = st.results.data.clone().unwrap_or_default();
        picked = widgets::game_section(ui, &format!("Results for “{}”", st.searched), &r);
    } else {
        for s in st.sorts.data.clone().unwrap_or_default() {
            if let Some(x) = widgets::game_section(ui, &s.title, &s.games) {
                picked = Some(x);
            }
        }
    }
    match picked {
        Some((g, TileAction::Play)) => app.play(g.place_id, None),
        Some((g, a)) => app.drawer.open(g, a == TileAction::Servers),
        None => {}
    }
}
