//! Kuro's GamePicker: pinned, recent and favourite games one click away,
//! typing searches Roblox, and a pasted link or place id still works.

use crate::icon_codes as ic;
use crate::rt::Remote;
use crate::widgets;
use egui::{RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::api::games::{self, GameCard};

#[derive(Default)]
pub struct Picker {
    pub value: Option<GameCard>,
    q: String,
    typed_at: f64,
    searched: String,
    quick: Remote<Vec<GameCard>>,
    results: Remote<Vec<GameCard>>,
}

/// A link or a bare place id.
pub fn place_id_from(s: &str) -> Option<u64> {
    let t = s.trim();
    if t.len() >= 4 && t.chars().all(|c| c.is_ascii_digit()) {
        return t.parse().ok();
    }
    if t.to_lowercase().contains("roblox.com") {
        for key in ["games/", "game-details/", "places/", "placeId=", "placeid="] {
            if let Some(i) = t.find(key) {
                let d: String = t[i + key.len()..].chars().take_while(|c| c.is_ascii_digit()).collect();
                if d.len() >= 4 {
                    return d.parse().ok();
                }
            }
        }
    }
    None
}

async fn card_for_place(place: u64) -> anyhow::Result<GameCard> {
    let u = games::universe_for_place(place).await?;
    let mut c = games::game_cards(&[u]).await?.into_iter().next().ok_or_else(|| anyhow::anyhow!("Couldn't find that place."))?;
    c.place_id = place;
    Ok(c)
}

fn row(ui: &mut Ui, g: &GameCard, h: f32) -> egui::Response {
    let p = widgets::pal(ui);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, 6, p.hover);
    }
    let ir = egui::Rect::from_min_size(egui::pos2(r.left() + 8.0, r.center().y - 16.0), Vec2::splat(32.0));
    ui.painter().rect_filled(ir, 4, p.raise);
    if let Some(i) = &g.icon {
        egui::Image::new(i.clone()).corner_radius(4).paint_at(ui, ir);
    }
    ui.painter().rect_stroke(ir, 4, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    let right = if let Some(n) = g.player_count {
        let t = ui.painter().text(egui::pos2(r.right() - 8.0, r.center().y), egui::Align2::RIGHT_CENTER, format!("{} playing", widgets::num(n as i64)), widgets::font(10.0), p.mute);
        t.left() - 8.0
    } else {
        r.right() - 8.0
    };
    crate::widgets::trunc(ui.painter(), egui::Rect::from_min_max(r.min, egui::pos2(right, r.bottom()))).text(
        egui::pos2(ir.right() + 10.0, r.center().y),
        egui::Align2::LEFT_CENTER,
        &g.name,
        widgets::font(12.0),
        p.fg,
    );
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

impl Picker {
    /// Returns true when the picked game changed.
    pub fn show(&mut self, ui: &mut Ui) -> bool {
        ui.scope(|ui| self.show_inner(ui)).inner
    }

    fn show_inner(&mut self, ui: &mut Ui) -> bool {
        let p = widgets::pal(ui);
        let ctx = ui.ctx().clone();
        self.quick.poll();
        self.results.poll();
        if let Some(g) = &self.value {
            let mut clear = false;
            egui::Frame::new().fill(p.raise).stroke(Stroke::new(1.0, p.line_strong)).corner_radius(8).inner_margin(8).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    widgets::image(ui, g.icon.as_deref(), Vec2::splat(40.0), 6);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width() - 40.0);
                        ui.add(egui::Label::new(widgets::medium(&g.name, 13.0)).truncate());
                        let mut sub = format!("Place {}", g.place_id);
                        if let Some(n) = g.player_count {
                            sub += &format!(" · {} playing", widgets::num(n as i64));
                        }
                        ui.label(RichText::new(sub).size(11.0).color(p.mute));
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        clear = widgets::btn(ui, widgets::Variant::Ghost, Some(ic::X), "").on_hover_text("Pick a different game").clicked();
                    });
                });
            });
            if clear {
                self.value = None;
                return true;
            }
            return false;
        }
        self.quick.ensure(&ctx, || async {
            let state = ruvai_core::settings::STATE.get();
            let home = games::home_games().await.unwrap_or_default();
            let pins = if state.pinned.is_empty() { vec![] } else { games::game_cards(&state.pinned).await.unwrap_or_default() };
            let mut seen = std::collections::HashSet::new();
            Ok(pins.into_iter().chain(home.recent).chain(home.favorites).filter(|g| g.place_id > 0 && seen.insert(g.universe_id)).take(12).collect())
        });
        let before = self.q.clone();
        widgets::search(ui, &mut self.q, "Search games, or paste a link or place ID", f32::INFINITY);
        let now = ui.input(|i| i.time);
        if self.q != before {
            self.typed_at = now;
        }
        let text = self.q.trim().to_string();
        if text.is_empty() {
            self.searched.clear();
            self.results.clear();
        } else if text != self.searched {
            if now - self.typed_at > 0.35 {
                self.searched = text.clone();
                let text = text.clone();
                self.results.load(&ctx, async move {
                    match place_id_from(&text) {
                        Some(id) => Ok(vec![card_for_place(id).await.map_err(|_| anyhow::anyhow!("Couldn't find that place."))?]),
                        None => Ok(games::search_games(&text).await?.into_iter().filter(|g| g.place_id > 0).collect()),
                    }
                });
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        ui.add_space(4.0);
        let mut picked = None;
        if !text.is_empty() {
            if self.results.loading() {
                ui.add(egui::Spinner::new().size(13.0).color(p.mute));
            } else if let Some(e) = &self.results.error {
                ui.label(RichText::new(e).size(12.0).color(p.mute));
            } else if let Some(r) = &self.results.data {
                if r.is_empty() {
                    ui.label(RichText::new("No games found.").size(12.0).color(p.mute));
                }
                egui::ScrollArea::vertical().id_salt("picker-results").max_height(240.0).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for g in r.iter().take(20) {
                        if row(ui, g, 44.0).clicked() {
                            picked = Some(g.clone());
                        }
                    }
                });
            }
        } else if let Some(q) = &self.quick.data {
            if !q.is_empty() {
                widgets::caps(ui, "Your games");
                ui.spacing_mut().item_spacing.y = 0.0;
                egui::ScrollArea::vertical().id_salt("picker-quick").max_height(240.0).show(ui, |ui| {
                    for g in q {
                        if row(ui, g, 44.0).clicked() {
                            picked = Some(g.clone());
                        }
                    }
                });
            }
        }
        if let Some(g) = picked {
            self.value = Some(g);
            self.q.clear();
            return true;
        }
        false
    }
}
