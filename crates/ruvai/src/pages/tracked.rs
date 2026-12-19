//! Tracked items: catalog items you're watching, re-checked every 10 minutes.

use crate::app::{App, Route};
use crate::icon_codes as ic;
use crate::rt::Remote;
use crate::widgets::{self, Variant, btn_ex, medium, semibold};
use chrono::{Local, TimeZone};
use egui::{RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::api::economy::{self, TrackedItem};
use std::collections::HashMap;

#[derive(Default)]
pub struct State {
    check: Remote<Vec<TrackedItem>>,
    targets: HashMap<(String, u64), String>,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    st.check.poll();
    let mut check = false;
    widgets::page_header(ui, "Tracked items", Some("You get a notification when one gets cheaper, hits your price or comes back on sale."), |ui| {
        let busy = st.check.loading();
        check = btn_ex(ui, Variant::Ghost, Some(ic::REFRESH_CW), if busy { "Checking…" } else { "Check now" }, !busy).clicked();
    });
    if check {
        st.check.load(&ctx, economy::check_prices(false));
    }
    if let Some(e) = &st.check.error {
        widgets::notice(ui, e.clone(), true);
        ui.add_space(12.0);
    }
    let items = economy::tracked_items();
    if items.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.label(RichText::new("Nothing tracked yet. In the").size(13.0).color(p.mute));
            if ui.add(egui::Label::new(RichText::new("Marketplace").size(13.0).underline()).sense(Sense::click())).clicked() {
                app.open(Route::Marketplace);
            }
            ui.label(RichText::new(", hover an item and press Track.").size(13.0).color(p.mute));
        });
        return;
    }
    let mut remove = None;
    widgets::divided(ui, &items, egui::Margin::symmetric(12, 10), |ui, _, i| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let r = widgets::image(ui, i.thumbnail.as_deref(), Vec2::splat(44.0), 6);
            ui.painter().rect_stroke(r.rect, 6, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
            ui.vertical(|ui| {
                ui.set_width(ui.available_width() - 300.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(egui::Label::new(medium(&i.name, 13.0)).truncate());
                let mut sub = String::new();
                if let Some(l) = i.lowest {
                    sub += &format!("Lowest seen R$ {} · ", widgets::commas(l));
                }
                sub += &match i.checked_at.and_then(|t| Local.timestamp_millis_opt(t).single()) {
                    Some(t) => format!("checked {}", t.format("%H:%M")),
                    None => "checking…".into(),
                };
                ui.label(RichText::new(sub).size(11.0).color(p.mute));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if widgets::small_icon(ui, ic::TRASH2, 13.0, &format!("Stop tracking {}", i.name)).clicked() {
                    remove = Some((i.item_type.clone(), i.id));
                }
                let key = (i.item_type.clone(), i.id);
                let text = st.targets.entry(key).or_insert_with(|| i.target.map(|t| t.to_string()).unwrap_or_default());
                let r = ui.add(
                    egui::TextEdit::singleline(text)
                        .hint_text(RichText::new("any drop").color(p.mute))
                        .desired_width(80.0)
                        .font(widgets::font(12.0))
                        .margin(egui::Margin::symmetric(8, 4)),
                );
                text.retain(|c| c.is_ascii_digit());
                if r.lost_focus() {
                    economy::set_target(&i.item_type, i.id, text.parse().ok());
                }
                ui.label(RichText::new("Alert at").size(11.0).color(p.mute));
                let price = if i.on_sale && i.price.is_some() { format!("R$ {}", widgets::commas(i.price.unwrap())) } else { "Off sale".into() };
                ui.add_sized([96.0, 20.0], egui::Label::new(semibold(price, 13.0).color(if i.on_sale { p.fg } else { p.mute })));
            });
        });
    });
    if let Some((kind, id)) = remove {
        economy::untrack_item(&kind, id);
    }
}
