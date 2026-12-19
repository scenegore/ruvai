use crate::app::App;
use crate::rt::Remote;
use crate::widgets::{self, card, muted, section, small};
use egui::{Color32, Pos2, Stroke, Ui, Vec2};
use ruvai_core::api::economy::{self, Mover, Portfolio};

#[derive(Default)]
pub struct State {
    data: Remote<Portfolio>,
    show_rap: bool,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    st.data.poll();
    widgets::heading(ui, "Portfolio");
    if !super::need_account(app, ui) {
        return;
    }
    st.data.ensure(&ctx, economy::portfolio);
    let Some(p) = st.data.data.clone() else {
        match st.data.error.clone() {
            Some(e) => {
                if widgets::error(ui, &e) {
                    st.data.load(&ctx, economy::portfolio());
                }
            }
            None => widgets::loading(ui),
        }
        return;
    };
    small(ui, "Values from Rolimons where known, RAP otherwise. A snapshot is kept each day you open this page.");
    let last = p.history.last().cloned().unwrap_or_default();
    ui.horizontal(|ui| {
        widgets::stat(ui, "Items", last.count.to_string());
        widgets::stat(ui, "Total value", widgets::commas(last.value));
        widgets::stat(ui, "Total RAP", widgets::commas(last.rap));
        if let Some(first) = p.history.iter().rev().nth(7).or(p.history.first()) {
            let d = last.value - first.value;
            widgets::stat(ui, &format!("Since {}", first.day), format!("{}{}", if d >= 0 { "+" } else { "" }, widgets::commas(d)));
        }
        if ui.button("⟳").clicked() {
            st.data.load(&ctx, economy::portfolio());
        }
    });
    if p.history.len() >= 2 {
        section(ui, "History");
        ui.checkbox(&mut st.show_rap, "Show RAP instead of value");
        card(ui, |ui| chart(ui, &p.history.iter().map(|s| if st.show_rap { s.rap } else { s.value } as f32).collect::<Vec<_>>()));
    }
    ui.columns(2, |cols| {
        movers(&mut cols[0], "📈 Gainers (week)", &p.gainers);
        movers(&mut cols[1], "📉 Losers (week)", &p.losers);
    });
    section(ui, "Items");
    for i in &p.items {
        ui.horizontal(|ui| {
            widgets::image(ui, i.c.thumbnail.as_deref(), Vec2::splat(36.0), 6);
            ui.label(&i.c.name);
            small(ui, format!("value {} · RAP {}{}", widgets::commas(i.value), widgets::commas(i.c.rap), i.c.serial.map(|s| format!(" · #{s}")).unwrap_or_default()));
            if i.c.on_hold {
                small(ui, "on hold");
            }
        });
    }
    if p.items.is_empty() {
        muted(ui, "No limiteds on this account.");
    }
}

fn movers(ui: &mut Ui, title: &str, list: &[Mover]) {
    section(ui, title);
    if list.is_empty() {
        muted(ui, "Nothing moved yet.");
    }
    for m in list {
        ui.horizontal(|ui| {
            widgets::image(ui, m.thumbnail.as_deref(), Vec2::splat(28.0), 6);
            ui.label(&m.name);
            let c = if m.change > 0 { Color32::from_rgb(80, 200, 120) } else { Color32::from_rgb(255, 110, 110) };
            ui.colored_label(c, format!("{}{}", if m.change > 0 { "+" } else { "" }, widgets::commas(m.change)));
        });
    }
}

/// A simple line chart.
pub fn chart(ui: &mut Ui, values: &[f32]) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 140.0), egui::Sense::hover());
    if values.len() < 2 {
        return;
    }
    let (min, max) = values.iter().fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
    let span = (max - min).max(1.0);
    let pts: Vec<Pos2> = values
        .iter()
        .enumerate()
        .map(|(i, v)| Pos2::new(rect.left() + rect.width() * i as f32 / (values.len() - 1) as f32, rect.bottom() - (v - min) / span * rect.height()))
        .collect();
    let accent = widgets::pal(ui).accent;
    ui.painter().add(egui::Shape::line(pts, Stroke::new(2.0, accent)));
    ui.painter().text(rect.left_top(), egui::Align2::LEFT_TOP, widgets::commas(max as i64), egui::FontId::proportional(11.0), Color32::GRAY);
    ui.painter().text(rect.left_bottom(), egui::Align2::LEFT_BOTTOM, widgets::commas(min as i64), egui::FontId::proportional(11.0), Color32::GRAY);
}
