use crate::app::{App, Route};
use crate::rt::Remote;
use crate::widgets::{self, section};
use egui::Ui;
use ruvai_core::api::games::{self, DiscoverSort, GameCard};

#[derive(Default)]
pub struct State {
    sorts: Remote<Vec<DiscoverSort>>,
    results: Remote<Vec<GameCard>>,
    query: String,
    genre: Option<String>,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    st.sorts.poll();
    st.results.poll();
    let ctx = ui.ctx().clone();
    widgets::heading(ui, "Discover");
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut st.query).hint_text("Search experiences").desired_width(360.0));
        if (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("Search").clicked() {
            let q = st.query.trim().to_string();
            if q.is_empty() {
                st.results.clear();
            } else {
                st.results.load(&ctx, async move { games::search_games(&q).await });
            }
        }
        if st.results.data.is_some() && ui.button("Clear").clicked() {
            st.results.clear();
            st.query.clear();
        }
    });
    let mut picks = vec![];
    if st.results.loading() {
        widgets::loading(ui);
    } else if let Some(e) = &st.results.error {
        widgets::error(ui, e);
    } else if let Some(r) = &st.results.data {
        section(ui, &format!("Results for “{}”", st.query));
        if r.is_empty() {
            widgets::empty(ui, "Nothing found.");
        }
        picks.push(widgets::game_grid(ui, r, 140.0));
    } else {
        st.sorts.ensure(&ctx, || games::discover_sorts());
        if let Some(e) = &st.sorts.error {
            if widgets::error(ui, e) {
                st.sorts.load(&ctx, games::discover_sorts());
            }
        }
        if let Some(sorts) = &st.sorts.data {
            let mut genres: Vec<String> = sorts.iter().flat_map(|s| s.games.iter().filter_map(|g| g.genre.clone())).collect();
            genres.sort();
            genres.dedup();
            ui.horizontal_wrapped(|ui| {
                if ui.selectable_label(st.genre.is_none(), "All").clicked() {
                    st.genre = None;
                }
                for g in genres {
                    if ui.selectable_label(st.genre.as_ref() == Some(&g), &g).clicked() {
                        st.genre = Some(g);
                    }
                }
            });
            for s in sorts {
                let list: Vec<GameCard> = s.games.iter().filter(|g| st.genre.is_none() || g.genre == st.genre).cloned().collect();
                if list.is_empty() {
                    continue;
                }
                section(ui, &s.title);
                picks.push(widgets::game_row(ui, &s.id, &list));
            }
        } else if st.sorts.loading() {
            widgets::loading(ui);
        }
    }
    for (open, play) in picks {
        if let Some(g) = open {
            app.open(Route::Game(g.universe_id));
        }
        if let Some(g) = play {
            app.play(g.place_id, None);
        }
    }
}
