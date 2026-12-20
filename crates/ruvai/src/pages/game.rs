//! A game's page, like Kuro's: header with Play / Servers / Favorite / Pin /
//! collections, stat tiles, notes, who you played with, and badges.

use crate::app::App;
use crate::icon_codes as ic;
use crate::rt::Remote;
use crate::widgets::{self, Variant, btn, btn_ex, card, medium, semibold};
use egui::{RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::api::games::{self, Badge, GameCard, GameDetails};
use ruvai_core::settings::{Collection, STATE};

#[derive(Default)]
pub struct State {
    id: u64,
    details: Remote<GameDetails>,
    badges: Remote<Vec<Badge>>,
    fav: Remote<()>,
    favorited: Option<bool>,
    notes: Option<String>,
    badge_filter: usize,
    collections_open: bool,
    new_collection: String,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui, universe_id: u64) {
    if st.id != universe_id {
        *st = State { id: universe_id, ..Default::default() };
    }
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    st.details.poll();
    st.badges.poll();
    if st.fav.poll() && st.fav.error.is_some() {
        st.favorited = st.favorited.map(|f| !f);
    }
    st.details.ensure(&ctx, || games::game_details(universe_id));
    st.badges.ensure(&ctx, || games::game_badges(universe_id));
    if let Some(e) = &st.details.error {
        widgets::notice(ui, e.clone(), true);
        return;
    }
    let Some(d) = st.details.data.clone() else {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(13.0).color(p.mute));
            ui.label(RichText::new("Loading game…").size(12.0).color(p.mute));
        });
        return;
    };
    if st.favorited.is_none() {
        st.favorited = d.is_favorited;
    }
    let key = universe_id.to_string();
    let state = STATE.get();
    if st.notes.is_none() {
        st.notes = Some(state.game_notes.get(&key).cloned().unwrap_or_default());
    }
    let pinned = state.pinned.contains(&universe_id);
    let in_cols = state.collections.iter().filter(|c| c.universe_ids.contains(&universe_id)).count();
    let card_g = GameCard {
        universe_id,
        place_id: d.place_id,
        name: d.name.clone(),
        player_count: Some(d.player_count),
        up_votes: d.up_votes,
        down_votes: d.down_votes,
        icon: d.icon.clone(),
        genre: None,
    };

    // Header.
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 20.0;
        if d.icon.is_some() {
            let r = widgets::image(ui, d.icon.as_deref(), Vec2::splat(112.0), 12);
            ui.painter().rect_stroke(r.rect, 12, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
        }
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(egui::Label::new(semibold(&d.name, 20.0)).truncate());
            let updated = chrono::DateTime::parse_from_rfc3339(&d.updated).map(|t| t.format("%-m/%-d/%Y").to_string()).unwrap_or_default();
            ui.label(RichText::new(format!("by {} · {} · updated {updated}", d.creator_name, d.genre)).size(12.0).color(p.mute));
            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                if btn_ex(ui, Variant::Primary, Some(ic::PLAY), "Play", !app.launching()).clicked() {
                    app.play(d.place_id, None);
                }
                if btn(ui, Variant::Secondary, Some(ic::SERVER), "Servers").clicked() {
                    app.drawer.open(card_g.clone(), true);
                }
                if let Some(f) = st.favorited {
                    let icon = if f { ic::HEART } else { ic::HEART };
                    if btn(ui, Variant::Ghost, Some(icon), if f { "Favorited" } else { "Favorite" }).clicked() {
                        let on = !f;
                        st.favorited = Some(on);
                        st.fav.load(&ctx, games::set_favorite(universe_id, on));
                    }
                }
                if btn(ui, Variant::Ghost, Some(ic::PIN), if pinned { "Pinned" } else { "Pin to Home" }).on_hover_text("Pinned games show first on Home").clicked() {
                    STATE.update(|s| {
                        if pinned {
                            s.pinned.retain(|x| *x != universe_id);
                        } else {
                            s.pinned.push(universe_id);
                        }
                    });
                }
                let label = if in_cols > 0 { format!("In {in_cols} collection{}", if in_cols > 1 { "s" } else { "" }) } else { "Add to collection".into() };
                if btn(ui, Variant::Ghost, Some(ic::FOLDER_PLUS), &label).on_hover_text("Your own game lists, shown on Home").clicked() {
                    st.collections_open = true;
                }
            });
        });
    });
    ui.add_space(20.0);

    // Stat tiles.
    let sessions: Vec<_> = ruvai_core::playtime::sessions().into_iter().filter(|s| s.place_id == d.place_id).collect();
    let mine: i64 = sessions.iter().map(|s| s.end - s.start).sum();
    let rating = match (d.up_votes, d.down_votes) {
        (Some(u), Some(dn)) if u + dn > 0 => format!("{}%", ((u as f64 / (u + dn) as f64) * 100.0).round()),
        _ => "—".into(),
    };
    let tiles = [
        ("PLAYING", widgets::num(d.player_count as i64)),
        ("RATING", rating),
        ("VISITS", widgets::num(d.visits as i64)),
        ("YOUR TIME", widgets::duration(mine)),
        ("SESSIONS", sessions.len().to_string()),
    ];
    let cols = if ui.available_width() > 600.0 { 5 } else { 2 };
    let w = (ui.available_width() - 8.0 * (cols as f32 - 1.0)) / cols as f32;
    for row in tiles.chunks(cols) {
        ui.horizontal(|ui| {
            for (k, v) in row {
                let (r, _) = ui.allocate_exact_size(Vec2::new(w, 50.0), Sense::hover());
                ui.painter().rect_stroke(r, 6, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
                let mut job = egui::text::LayoutJob::default();
                job.append(k, 0.0, egui::TextFormat { font_id: widgets::font(10.0), color: p.mute, extra_letter_spacing: 1.5, ..Default::default() });
                ui.painter().galley(r.min + Vec2::new(12.0, 9.0), ui.painter().layout_job(job), p.mute);
                ui.painter().text(r.min + Vec2::new(12.0, 24.0), egui::Align2::LEFT_TOP, v, widgets::font_semibold(14.0), p.fg);
            }
        });
    }
    ui.add_space(20.0);

    // Notes + played with.
    let wide = ui.available_width() > 700.0;
    let side = 260.0;
    let notes_w = if wide { ui.available_width() - side - 16.0 } else { ui.available_width() };
    let place = d.place_id;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 16.0;
        ui.vertical(|ui| {
            ui.set_width(notes_w);
            card(ui, |ui| {
                ui.label(medium("Your notes", 12.0));
                ui.add_space(4.0);
                let notes = st.notes.get_or_insert_default();
                let r = ui.add(
                    egui::TextEdit::multiline(notes)
                        .hint_text(RichText::new("Codes, strategies, who to play with… saved automatically.").color(p.mute))
                        .desired_rows(4)
                        .desired_width(f32::INFINITY)
                        .margin(egui::Margin::same(10))
                        .font(widgets::font(12.5)),
                );
                if r.changed() {
                    let text = notes.clone();
                    let k = key.clone();
                    STATE.update(|s| {
                        if text.trim().is_empty() {
                            s.game_notes.remove(&k);
                        } else {
                            s.game_notes.insert(k, text);
                        }
                    });
                }
            });
        });
        if wide {
            ui.vertical(|ui| {
                ui.set_width(side);
                played_with(ui, universe_id, place);
            });
        }
    });
    if !wide {
        ui.add_space(12.0);
        played_with(ui, universe_id, place);
    }
    ui.add_space(20.0);

    // Badges.
    card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(widgets::icon_text(ic::AWARD, 14.0));
                ui.label(medium("Badges", 13.0));
            });
            match (&st.badges.data, &st.badges.error) {
                (_, Some(_)) => {
                    ui.label(RichText::new("Couldn't load badges.").size(12.0).color(p.mute));
                }
                (None, _) => {
                    ui.add(egui::Spinner::new().size(12.0).color(p.mute));
                }
                (Some(b), _) if b.is_empty() => {
                    ui.label(RichText::new("This game has no badges.").size(12.0).color(p.mute));
                }
                (Some(b), _) => {
                    let owned = b.iter().filter(|x| x.owned).count();
                    ui.label(RichText::new(format!("{owned} / {}", b.len())).size(12.0).color(p.dim));
                    let (r, _) = ui.allocate_exact_size(Vec2::new(160.0, 6.0), Sense::hover());
                    ui.painter().rect_filled(r, 3, p.line);
                    ui.painter().rect_filled(egui::Rect::from_min_size(r.min, Vec2::new(160.0 * owned as f32 / b.len() as f32, 6.0)), 3, p.fg);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        for (i, l) in [(2, "Earned"), (1, "Still to get"), (0, "All")] {
                            if crate::drawer::chip(ui, l, st.badge_filter == i).clicked() {
                                st.badge_filter = i;
                            }
                        }
                    });
                }
            }
        });
        if let Some(b) = &st.badges.data {
            let shown: Vec<&Badge> = b.iter().filter(|x| match st.badge_filter {
                1 => !x.owned,
                2 => x.owned,
                _ => true,
            }).collect();
            if !shown.is_empty() {
                ui.add_space(8.0);
                let gap = 8.0;
                let w = ui.available_width();
                let cols = ((w + gap) / (220.0 + gap)).floor().max(1.0) as usize;
                let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
                for row in shown.chunks(cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for x in row {
                            let (r, resp) = ui.allocate_exact_size(Vec2::new(cw, 56.0), Sense::hover());
                            let a = if x.owned { 1.0 } else { 0.6 };
                            ui.painter().rect_stroke(r, 6, Stroke::new(1.0, if x.owned { p.line_strong } else { p.line }), egui::StrokeKind::Inside);
                            let ir = egui::Rect::from_min_size(r.min + Vec2::new(12.0, 8.0), Vec2::splat(40.0));
                            ui.painter().circle_filled(ir.center(), 20.0, p.raise);
                            if let Some(icon) = &x.icon {
                                let img = egui::Image::new(icon.clone()).corner_radius(20);
                                let img = if x.owned { img } else { img.tint(egui::Color32::from_gray(120)) };
                                img.paint_at(ui, ir);
                            }
                            let tx = ir.right() + 12.0;
                            let clip = crate::widgets::trunc(ui.painter(), egui::Rect::from_min_max(egui::pos2(tx, r.top()), egui::pos2(r.right() - 8.0, r.bottom())));
                            clip.text(egui::pos2(tx, r.center().y - 8.0), egui::Align2::LEFT_CENTER, &x.name, widgets::font_medium(12.0), p.fg.gamma_multiply(a));
                            let sub = if x.owned { "Earned".to_string() } else { format!("{:.1}% of players have it", x.win_rate * if x.win_rate <= 1.0 { 100.0 } else { 1.0 }) };
                            clip.text(egui::pos2(tx, r.center().y + 8.0), egui::Align2::LEFT_CENTER, sub, widgets::font(10.0), p.mute.gamma_multiply(a));
                            if !x.description.is_empty() {
                                resp.on_hover_text(&x.description);
                            }
                        }
                    });
                }
            }
        }
    });

    if st.collections_open {
        collections_modal(&ctx, st, universe_id);
    }
}

fn played_with(ui: &mut Ui, universe_id: u64, place_id: u64) {
    let p = widgets::pal(ui);
    card(ui, |ui| {
        ui.label(medium("Played with", 12.0));
        ui.add_space(4.0);
        let list = ruvai_core::insights::played_with(universe_id, place_id);
        if list.is_empty() {
            ui.add(egui::Label::new(RichText::new("Friends who end up in your server show here.").size(11.0).color(p.mute)).wrap());
        }
        for t in list.iter().take(8) {
            ui.horizontal(|ui| {
                widgets::avatar(ui, t.headshot.as_deref(), 28.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add(egui::Label::new(medium(&t.display_name, 12.0)).truncate());
                    let days = (ruvai_core::accounts::now_ms() - t.last_seen) / 86_400_000;
                    let ago = match days {
                        0 => "today".to_string(),
                        1 => "yesterday".into(),
                        n => format!("{n} days ago"),
                    };
                    ui.label(RichText::new(ago).size(10.0).color(p.mute));
                });
            });
        }
    });
}

fn collections_modal(ctx: &egui::Context, st: &mut State, universe_id: u64) {
    let p = widgets::palette();
    let mut keep = true;
    let list = STATE.get().collections;
    let open = widgets::modal(ctx, "collections", "Collections", false, |ui| {
        ui.spacing_mut().item_spacing.y = 4.0;
        if list.is_empty() {
            ui.label(RichText::new("No collections yet. Make one below; each shows as a row on Home.").size(12.0).color(p.mute));
        }
        for c in &list {
            let on = c.universe_ids.contains(&universe_id);
            let w = ui.available_width();
            let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 36.0), Sense::click());
            ui.painter().rect_stroke(r, 6, Stroke::new(1.0, if on { p.fg } else if resp.hovered() { p.line_strong } else { p.line }), egui::StrokeKind::Inside);
            let b = egui::Rect::from_center_size(egui::pos2(r.left() + 20.0, r.center().y), Vec2::splat(16.0));
            if on {
                ui.painter().rect_filled(b, 3, p.hi);
                ui.painter().text(b.center(), egui::Align2::CENTER_CENTER, ic::CHECK, widgets::font_icon(11.0), p.hi_fg);
            } else {
                ui.painter().rect_stroke(b, 3, Stroke::new(1.0, p.line_strong), egui::StrokeKind::Inside);
            }
            ui.painter().text(egui::pos2(b.right() + 10.0, r.center().y), egui::Align2::LEFT_CENTER, &c.name, widgets::font(13.0), p.fg);
            ui.painter().text(egui::pos2(r.right() - 12.0, r.center().y), egui::Align2::RIGHT_CENTER, c.universe_ids.len().to_string(), widgets::font(11.0), p.mute);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                let id = c.id.clone();
                STATE.update(|s| {
                    if let Some(x) = s.collections.iter_mut().find(|x| x.id == id) {
                        if on {
                            x.universe_ids.retain(|u| *u != universe_id);
                        } else {
                            x.universe_ids.push(universe_id);
                        }
                    }
                });
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let r = widgets::input(ui, &mut st.new_collection, "New collection, e.g. With friends", ui.available_width() - 96.0);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (btn_ex(ui, Variant::Secondary, Some(ic::PLUS), "Create", !st.new_collection.trim().is_empty()).clicked() || enter) && !st.new_collection.trim().is_empty() {
                let name: String = st.new_collection.trim().chars().take(40).collect();
                let id = format!("c{}", ruvai_core::accounts::now_ms());
                STATE.update(|s| s.collections.push(Collection { id, name, universe_ids: vec![universe_id] }));
                st.new_collection.clear();
            }
        });
        let _ = &mut keep;
    });
    if !open {
        st.collections_open = false;
    }
}
