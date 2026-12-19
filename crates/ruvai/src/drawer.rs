//! Kuro's GameDrawer: a right-side panel with game details and a public
//! server browser (sort, region lookup, join).

use crate::app::{App, Route};
use crate::icon_codes as ic;
use crate::rt::Remote;
use crate::widgets::{self, Variant, btn, btn_ex, font, font_medium, medium, semibold};
use egui::{Color32, Rect, RichText, Sense, Stroke, Vec2};
use ruvai_core::api::games::{self, GameCard, GameDetails, ServerEntry};
use ruvai_core::regions::Location;
use std::collections::HashMap;

#[derive(Default)]
pub struct Drawer {
    pub game: Option<GameCard>,
    /// Open scrolled to the server list (a tile's "Pick a server").
    pub jump: bool,
    details: Remote<GameDetails>,
    servers: Remote<(Vec<ServerEntry>, Option<String>)>,
    list: Vec<ServerEntry>,
    next: Option<String>,
    sort: usize,
    regions: Remote<Vec<(String, Option<Location>)>>,
    region_map: HashMap<String, String>,
    region_filter: Option<String>,
}

impl Drawer {
    pub fn open(&mut self, g: GameCard, jump: bool) {
        *self = Self { game: Some(g), jump, ..Default::default() };
    }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(game) = app.drawer.game.clone() else { return };
    let p = widgets::palette();
    let busy = app.launching();
    // Alts picked in the account bar all launch together.
    let picked = app.selected_alts.len();
    let play_label = if picked > 1 { format!("Play ×{picked}") } else { "Play".to_string() };
    let d = &mut app.drawer;
    d.details.poll();
    if d.servers.poll() {
        if let Some((list, next)) = d.servers.data.take() {
            d.list.extend(list);
            d.next = next;
        }
    }
    if d.regions.poll() {
        for (job, loc) in d.regions.data.take().unwrap_or_default() {
            if let Some(l) = loc {
                d.region_map.insert(job, l.label());
            }
        }
    }
    let uid = game.universe_id;
    d.details.ensure(ctx, || games::game_details(uid));
    let place = d.details.data.as_ref().map(|x| x.place_id).filter(|p| *p > 0).unwrap_or(game.place_id);
    if place > 0 && d.list.is_empty() && !d.servers.loading() && d.servers.error.is_none() && d.next.is_none() && d.servers.loaded_at.is_none() {
        d.servers.load(ctx, async move { games::servers(place, None, false, false).await });
    }

    let screen = ctx.content_rect();
    let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    egui::Area::new(egui::Id::unique("drawer-scrim")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
        let r = ui.allocate_rect(screen, Sense::click());
        ui.painter().rect_filled(screen, 0.0, Color32::from_black_alpha(180));
        if r.clicked() {
            close = true;
        }
    });
    let w = 460.0f32.min(screen.width());
    let mut play: Option<(u64, Option<String>)> = None;
    let mut goto: Option<Route> = None;
    egui::Area::new(egui::Id::unique("drawer")).order(egui::Order::Foreground).fixed_pos(egui::pos2(screen.right() - w, screen.top())).show(ctx, |ui| {
        let rect = Rect::from_min_size(egui::pos2(screen.right() - w, screen.top()), Vec2::new(w, screen.height()));
        ui.painter().rect_filled(rect, 0.0, p.panel);
        ui.painter().vline(rect.left(), rect.y_range(), Stroke::new(1.0, p.line_strong));
        ui.set_width(w);
        ui.set_height(screen.height());
        ui.spacing_mut().item_spacing.y = 0.0;
        // Header.
        egui::Frame::new().inner_margin(16).show(ui, |ui| {
            ui.set_width(w - 32.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                let icon = d.details.data.as_ref().and_then(|x| x.icon.clone()).or(game.icon.clone());
                if icon.is_some() {
                    let r = widgets::image(ui, icon.as_deref(), Vec2::splat(80.0), 8);
                    ui.painter().rect_stroke(r.rect, 8, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
                }
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width() - 30.0);
                    ui.spacing_mut().item_spacing.y = 4.0;
                    ui.add(egui::Label::new(semibold(&game.name, 16.0)).wrap());
                    if let Some(x) = &d.details.data {
                        ui.label(RichText::new(format!("by {}", x.creator_name)).size(12.0).color(p.mute));
                    }
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if btn_ex(ui, Variant::Primary, Some(ic::PLAY), &play_label, place > 0 && !busy).clicked() {
                            play = Some((place, None));
                        }
                        if btn(ui, Variant::Secondary, None, "Game page").on_hover_text("Badges, notes, favorite and who you've played with").clicked() {
                            goto = Some(Route::Game(uid));
                        }
                        if btn_ex(ui, Variant::Secondary, None, "Multi-launch", place > 0).on_hover_text("Launch several of your accounts into one server").clicked() {
                            crate::pages::tools::preset_place(place);
                            goto = Some(Route::Tools);
                        }
                    });
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    if widgets::icon_button(ui, ic::X, 24.0, "Close").clicked() {
                        close = true;
                    }
                });
            });
        });
        widgets::line(ui);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            egui::Frame::new().inner_margin(16).show(ui, |ui| {
                ui.set_width(w - 32.0);
                ui.spacing_mut().item_spacing.y = 8.0;
                if let Some(e) = d.details.error.clone().or(d.servers.error.clone()) {
                    widgets::notice(ui, e, true);
                    ui.add_space(8.0);
                }
                if let Some(x) = &d.details.data {
                    let rating = match (x.up_votes, x.down_votes) {
                        (Some(u), Some(dn)) if u + dn > 0 => format!("{}%", ((u as f64 / (u + dn) as f64) * 100.0).round()),
                        _ => "—".into(),
                    };
                    let stats = [("PLAYING", widgets::num(x.player_count as i64)), ("RATING", rating), ("VISITS", widgets::num(x.visits as i64)), ("SERVER", x.max_players.to_string())];
                    let cw = (ui.available_width() - 24.0) / 4.0;
                    ui.horizontal(|ui| {
                        for (k, v) in stats {
                            let (r, _) = ui.allocate_exact_size(Vec2::new(cw, 48.0), Sense::hover());
                            ui.painter().rect_stroke(r, 6, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
                            ui.painter().text(egui::pos2(r.center().x, r.top() + 18.0), egui::Align2::CENTER_CENTER, v, widgets::font_semibold(13.0), p.fg);
                            let mut job = egui::text::LayoutJob::default();
                            job.append(k, 0.0, egui::TextFormat { font_id: font(10.0), color: p.mute, extra_letter_spacing: 0.5, ..Default::default() });
                            let g = ui.painter().layout_job(job);
                            ui.painter().galley(egui::pos2(r.center().x - g.size().x / 2.0, r.top() + 28.0), g, p.mute);
                        }
                    });
                    ui.add_space(8.0);
                    if !x.description.is_empty() {
                        egui::ScrollArea::vertical().id_salt("desc").max_height(160.0).show(ui, |ui| {
                            ui.add(egui::Label::new(RichText::new(&x.description).size(12.0).color(p.dim).line_height(Some(19.0))).wrap());
                        });
                        ui.add_space(16.0);
                    }
                }
                // Servers header.
                let header = ui.horizontal(|ui| {
                    ui.label(semibold("Servers", 13.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        if widgets::icon_button(ui, ic::REFRESH_CW, 24.0, "Refresh servers").clicked() && place > 0 {
                            d.list.clear();
                            d.next = None;
                            d.servers.clear();
                        }
                        // Right to left: shows as Fullest · Emptiest · Best ping.
                        for (idx, label) in [(2, "Best ping"), (1, "Emptiest"), (0, "Fullest")] {
                            if chip(ui, label, d.sort == idx).clicked() {
                                d.sort = idx;
                            }
                        }
                    });
                });
                if d.jump && d.details.data.is_some() {
                    ui.scroll_to_rect(header.response.rect, Some(egui::Align::TOP));
                    d.jump = false;
                }
                // Regions.
                egui::Frame::new().stroke(Stroke::new(1.0, p.line)).corner_radius(6).inner_margin(12).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        ui.label(widgets::icon_text(ic::GLOBE, 13.0).color(p.mute));
                        ui.label(medium("Server regions", 12.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let scanning = d.regions.loading();
                            let label = if scanning { "Locating…".to_string() } else if d.region_map.is_empty() { "Find regions".into() } else { "Rescan".into() };
                            if btn_ex(ui, Variant::Ghost, None, &label, !scanning && !d.list.is_empty()).clicked() {
                                let jobs: Vec<String> = d.list.iter().take(30).map(|s| s.id.clone()).collect();
                                let cookie = ruvai_core::api::active_cookie().unwrap_or_default();
                                d.regions.load(ctx, async move {
                                    use futures::StreamExt;
                                    let out = futures::stream::iter(jobs)
                                        .map(|j| {
                                            let c = cookie.clone();
                                            async move {
                                                let l = ruvai_core::regions::region_of(place, &j, &c).await.ok().flatten();
                                                (j, l)
                                            }
                                        })
                                        .buffer_unordered(6)
                                        .collect::<Vec<_>>()
                                        .await;
                                    Ok(out)
                                });
                            }
                            if scanning {
                                ui.add(egui::Spinner::new().size(12.0).color(p.mute));
                            }
                        });
                    });
                    let mut counts: Vec<(String, usize)> = vec![];
                    for v in d.region_map.values() {
                        match counts.iter_mut().find(|(k, _)| k == v) {
                            Some(x) => x.1 += 1,
                            None => counts.push((v.clone(), 1)),
                        }
                    }
                    counts.sort_by(|a, b| b.1.cmp(&a.1));
                    if !counts.is_empty() {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                            if chip(ui, "All", d.region_filter.is_none()).clicked() {
                                d.region_filter = None;
                            }
                            for (k, n) in &counts {
                                if chip(ui, &format!("{k} · {n}"), d.region_filter.as_deref() == Some(k)).clicked() {
                                    d.region_filter = Some(k.clone());
                                }
                            }
                        });
                    } else if !d.regions.loading() {
                        ui.add(egui::Label::new(RichText::new("Looks up where the first 30 servers are hosted so you can pick a region near you.").size(11.0).color(p.mute)).wrap());
                    }
                });
                ui.add_space(4.0);
                // List.
                let mut sorted: Vec<&ServerEntry> = d.list.iter().filter(|s| d.region_filter.as_ref().is_none_or(|f| d.region_map.get(&s.id) == Some(f))).collect();
                match d.sort {
                    0 => sorted.sort_by(|a, b| b.playing.cmp(&a.playing)),
                    1 => sorted.sort_by(|a, b| (b.max_players - b.playing.min(b.max_players)).cmp(&(a.max_players - a.playing.min(a.max_players)))),
                    _ => sorted.sort_by_key(|s| s.ping.unwrap_or(9999)),
                }
                if d.list.is_empty() && d.servers.loading() {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(13.0).color(p.mute));
                        ui.label(RichText::new("Loading servers…").size(12.0).color(p.mute));
                    });
                } else if sorted.is_empty() {
                    ui.label(RichText::new("No open public servers right now.").size(12.0).color(p.mute));
                } else {
                    egui::Frame::new().stroke(Stroke::new(1.0, p.line)).corner_radius(6).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let n = sorted.len();
                        for (i, s) in sorted.iter().enumerate() {
                            egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 12.0;
                                    ui.vertical(|ui| {
                                        ui.set_width(64.0);
                                        ui.spacing_mut().item_spacing.y = 4.0;
                                        ui.label(medium(format!("{}/{}", s.playing, s.max_players), 12.0));
                                        let (r, _) = ui.allocate_exact_size(Vec2::new(64.0, 2.0), Sense::hover());
                                        ui.painter().rect_filled(r, 1, p.line);
                                        let f = if s.max_players > 0 { s.playing as f32 / s.max_players as f32 } else { 0.0 };
                                        ui.painter().rect_filled(Rect::from_min_size(r.min, Vec2::new(64.0 * f.min(1.0), 2.0)), 1, p.fg);
                                    });
                                    ui.label(RichText::new(s.ping.map(|x| format!("{x} ms")).unwrap_or("—".into())).size(12.0).color(p.mute));
                                    if let Some(reg) = d.region_map.get(&s.id) {
                                        ui.label(RichText::new(reg).size(12.0).color(p.dim));
                                    } else if let Some(f) = s.fps {
                                        ui.label(RichText::new(format!("{} fps", f.round())).size(12.0).color(p.mute));
                                    }
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        if btn_ex(ui, Variant::Ghost, None, "Join", !busy).clicked() {
                                            play = Some((place, Some(s.id.clone())));
                                        }
                                    });
                                });
                            });
                            if i + 1 < n {
                                widgets::line(ui);
                            }
                        }
                    });
                }
                if d.next.is_some() {
                    ui.add_space(12.0);
                    let busy = d.servers.loading();
                    let r = ui.add_sized([ui.available_width(), 32.0], egui::Button::new(RichText::new(if busy { "Loading…" } else { "Load more" }).font(font_medium(12.5))));
                    if r.clicked() && !busy {
                        let cursor = d.next.clone();
                        d.servers.load(ctx, async move { games::servers(place, cursor.as_deref(), false, false).await });
                    }
                }
            });
        });
    });
    if let Some((place, job)) = play {
        app.play(place, job);
    }
    if let Some(r) = goto {
        close = true;
        app.open(r);
    }
    if close {
        app.drawer = Drawer::default();
    }
}


/// Small rounded filter chip (bg-fg when selected).
pub fn chip(ui: &mut egui::Ui, label: &str, on: bool) -> egui::Response {
    let p = widgets::palette();
    let g = ui.painter().layout_no_wrap(label.to_string(), font(11.0), Color32::PLACEHOLDER);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 16.0, 24.0), Sense::click());
    if on {
        ui.painter().rect_filled(r, 4, p.fg);
    } else if resp.hovered() {
        ui.painter().rect_filled(r, 4, p.hover);
    }
    ui.painter().galley(r.center() - g.size() / 2.0, g, if on { p.ink } else { p.dim });
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}
