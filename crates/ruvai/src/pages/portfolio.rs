//! Portfolio, like Kuro's: your limiteds' value over time, this week's
//! movers and a holdings table.

use crate::app::App;
use crate::icon_codes as ic;
use crate::rt::Remote;
use crate::widgets::{self, Variant, btn, card, medium, semibold};
use egui::{RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::api::economy::{self, Mover, Portfolio, Snapshot};

const RANGES: [(i64, &str); 4] = [(30, "30D"), (90, "90D"), (365, "1Y"), (0, "All")];

#[derive(Default)]
pub struct State {
    data: Remote<Portfolio>,
    range: usize,
    rap: bool,
    for_account: Option<u64>,
    init: bool,
}

fn n(v: i64) -> String {
    widgets::commas(v)
}

fn short(v: i64) -> String {
    let f = v as f64;
    if f >= 1e6 {
        if f >= 1e7 { format!("{:.0}M", f / 1e6) } else { format!("{:.1}M", f / 1e6) }
    } else if f >= 1e3 {
        format!("{}K", (f / 1e3).round())
    } else {
        v.to_string()
    }
}

fn day_label(d: &str) -> String {
    chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").map(|d| d.format("%b %-d").to_string()).unwrap_or_else(|_| d.to_string())
}

fn metric(s: &Snapshot, rap: bool) -> i64 {
    if rap { s.rap } else { s.value }
}

fn chart(ui: &mut Ui, points: &[Snapshot], rap: bool) {
    let p = widgets::pal(ui);
    let h = 180.0;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
    let (pl, pr, pt, pb) = (44.0, 12.0, 10.0, 22.0);
    let vals: Vec<i64> = points.iter().map(|s| metric(s, rap)).collect();
    let max = *vals.iter().max().unwrap_or(&0) as f64;
    let min = *vals.iter().min().unwrap_or(&0) as f64;
    let span = if max - min > 0.0 { max - min } else { (max * 0.1).max(1.0) };
    let lo = (min - span * 0.15).max(0.0);
    let hi = max + span * 0.15;
    let w = rect.width();
    let x = |i: usize| -> f32 {
        rect.left() + pl + if points.len() == 1 { (w - pl - pr) / 2.0 } else { i as f32 / (points.len() - 1) as f32 * (w - pl - pr) }
    };
    let y = |v: f64| -> f32 { rect.top() + pt + (1.0 - ((v - lo) / (hi - lo)) as f32) * (h - pt - pb) };
    let painter = ui.painter();
    for t in [lo, (lo + hi) / 2.0, hi] {
        let yy = y(t);
        painter.hline(rect.left() + pl..=rect.right() - pr, yy, Stroke::new(1.0, p.line));
        let label = if hi - lo < 20_000.0 { n(t.round() as i64) } else { short(t.round() as i64) };
        painter.text(egui::pos2(rect.left() + pl - 6.0, yy), egui::Align2::RIGHT_CENTER, label, widgets::font(10.0), p.mute);
    }
    if let Some(f) = points.first() {
        painter.text(egui::pos2(rect.left() + pl, rect.bottom() - 6.0), egui::Align2::LEFT_CENTER, day_label(&f.day), widgets::font(10.0), p.mute);
    }
    if points.len() > 1 {
        painter.text(egui::pos2(rect.right() - pr, rect.bottom() - 6.0), egui::Align2::RIGHT_CENTER, day_label(&points.last().unwrap().day), widgets::font(10.0), p.mute);
    }
    let line: Vec<egui::Pos2> = vals.iter().enumerate().map(|(i, v)| egui::pos2(x(i), y(*v as f64))).collect();
    if line.len() == 1 {
        painter.circle_filled(line[0], 4.0, p.fg);
    } else {
        painter.add(egui::Shape::line(line.clone(), Stroke::new(2.0, p.fg)));
    }
    if let Some(pos) = resp.hover_pos() {
        let i = if points.len() == 1 { 0 } else { (((pos.x - rect.left() - pl) / (w - pl - pr)) * (points.len() - 1) as f32).round().clamp(0.0, (points.len() - 1) as f32) as usize };
        let s = &points[i];
        painter.vline(x(i), rect.top() + pt..=rect.bottom() - pb, Stroke::new(1.0, p.line_strong));
        painter.circle(line[i], 4.0, p.fg, Stroke::new(2.0, p.panel));
        let tx = (x(i) - 70.0).clamp(rect.left(), rect.right() - 150.0);
        let tip = egui::Rect::from_min_size(egui::pos2(tx, rect.top()), Vec2::new(140.0, 50.0));
        painter.rect(tip, 6, p.raise, Stroke::new(1.0, p.line_strong), egui::StrokeKind::Inside);
        painter.text(tip.min + Vec2::new(10.0, 10.0), egui::Align2::LEFT_CENTER, day_label(&s.day), widgets::font(11.0), p.mute);
        painter.text(tip.min + Vec2::new(10.0, 25.0), egui::Align2::LEFT_CENTER, format!("Value {}", n(s.value)), widgets::font_semibold(11.0), p.fg);
        painter.text(tip.min + Vec2::new(10.0, 40.0), egui::Align2::LEFT_CENTER, format!("RAP {} · {} items", n(s.rap), s.count), widgets::font(11.0), p.dim);
    }
}

fn movers(ui: &mut Ui, title: &str, list: &[Mover], up: bool) {
    let p = widgets::pal(ui);
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            widgets::icon(ui, if up { ic::TRENDING_UP } else { ic::TRENDING_DOWN }, 13.0, p.fg);
            ui.label(medium(title, 12.0));
        });
        ui.add_space(6.0);
        if list.is_empty() {
            ui.add(egui::Label::new(RichText::new("Nothing moved yet. Ruvai compares against your snapshot from about a week ago.").size(11.0).color(p.mute)).wrap());
        }
        for m in list {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                widgets::image(ui, m.thumbnail.as_deref(), Vec2::splat(28.0), 4);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(medium(format!("{}{}", if up { "+" } else { "−" }, n(m.change.abs())), 12.0));
                    ui.add(egui::Label::new(RichText::new(&m.name).size(12.0)).truncate());
                });
            });
        }
    });
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    if !st.init {
        st.init = true;
        st.range = 1;
    }
    st.data.poll();
    if st.for_account != app.active_id() {
        st.for_account = app.active_id();
        st.data.clear();
    }
    if !super::need_account(app, ui) {
        return;
    }
    st.data.ensure(&ctx, economy::portfolio);
    if let Some(e) = &st.data.error {
        if widgets::error(ui, e) {
            st.data.clear();
        }
        return;
    }
    let Some(data) = st.data.data.clone() else {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(13.0).color(p.mute));
            ui.label(RichText::new("Counting your limiteds…").size(12.0).color(p.mute));
        });
        return;
    };
    let Some(now) = data.history.last().cloned() else {
        ui.label(RichText::new("No limiteds on this account.").size(13.0).color(p.mute));
        return;
    };
    let range = RANGES[st.range].0;
    let cutoff = if range > 0 { (chrono::Local::now() - chrono::Duration::days(range)).format("%Y-%m-%d").to_string() } else { String::new() };
    let points: Vec<Snapshot> = data.history.iter().filter(|s| s.day >= cutoff).cloned().collect();
    let first = points.first().cloned().unwrap_or(now.clone());
    let change = metric(&now, st.rap) - metric(&first, st.rap);
    let mut refresh = false;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let who = app.active_account().map(|a| format!("@{}'s", a.username)).unwrap_or("Your".into());
            ui.label(RichText::new(format!("{who} limiteds · {} items", now.count)).size(11.0).color(p.mute));
            ui.label(semibold(n(metric(&now, st.rap)), 30.0));
            let mut sub = (if st.rap { "RAP" } else { "Value" }).to_string();
            if points.len() > 1 {
                sub += &format!(" · {}{} since {}", if change >= 0 { "+" } else { "−" }, n(change.abs()), day_label(&first.day));
            }
            ui.label(RichText::new(sub).size(12.0).color(p.dim));
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            refresh = btn(ui, Variant::Ghost, Some(ic::REFRESH_CW), "").on_hover_text("Refresh").clicked();
            for (i, (_, l)) in RANGES.iter().enumerate().rev() {
                if widgets::tab_button(ui, l, None, st.range == i).clicked() {
                    st.range = i;
                }
            }
            let (r, _) = ui.allocate_exact_size(Vec2::new(9.0, 16.0), Sense::hover());
            ui.painter().vline(r.center().x, r.y_range(), Stroke::new(1.0, p.line));
            if widgets::tab_button(ui, "RAP", None, st.rap).clicked() {
                st.rap = true;
            }
            if widgets::tab_button(ui, "Value", None, !st.rap).clicked() {
                st.rap = false;
            }
        });
    });
    if refresh {
        st.data.clear();
    }
    ui.add_space(16.0);
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        chart(ui, &points, st.rap);
        if data.history.len() < 2 {
            ui.label(RichText::new("This is your first snapshot. Ruvai saves one a day while it's open, so the line grows from here.").size(11.0).color(p.mute));
        }
    });
    ui.add_space(16.0);
    let w = ui.available_width();
    if w >= 640.0 {
        let half = (w - 16.0) / 2.0;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            ui.vertical(|ui| {
                ui.set_width(half);
                movers(ui, "Biggest gains this week", &data.gainers, true);
            });
            ui.vertical(|ui| {
                ui.set_width(half);
                movers(ui, "Biggest drops this week", &data.losers, false);
            });
        });
    } else {
        movers(ui, "Biggest gains this week", &data.gainers, true);
        ui.add_space(16.0);
        movers(ui, "Biggest drops this week", &data.losers, false);
    }
    ui.add_space(16.0);
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(medium("Holdings", 12.0));
        ui.add_space(6.0);
        if data.items.is_empty() {
            ui.label(RichText::new("No limiteds on this account.").size(12.0).color(p.mute));
        } else {
            let w = ui.available_width();
            let cols = [w - 240.0, 80.0, 80.0, 80.0];
            let cell = |ui: &mut Ui, i: usize, right: bool, add: &mut dyn FnMut(&mut Ui)| {
                let layout = if right { egui::Layout::right_to_left(egui::Align::Center) } else { egui::Layout::left_to_right(egui::Align::Center) };
                ui.allocate_ui_with_layout(Vec2::new(cols[i], 30.0), layout, |ui| {
                    ui.set_min_size(Vec2::new(cols[i], 30.0));
                    add(ui)
                });
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (i, h) in ["Item", "RAP", "Value", "Share"].iter().enumerate() {
                    cell(ui, i, i > 0, &mut |ui| {
                        widgets::caps(ui, h);
                    });
                }
            });
            for it in data.items.iter().take(100) {
                let r = ui.cursor();
                ui.painter().hline(r.left()..=r.left() + w, r.top(), Stroke::new(1.0, p.line));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    cell(ui, 0, false, &mut |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        widgets::image(ui, it.c.thumbnail.as_deref(), Vec2::splat(28.0), 4);
                        ui.add(egui::Label::new(RichText::new(&it.c.name).size(12.0)).truncate());
                        if let Some(s) = it.c.serial {
                            ui.label(RichText::new(format!("#{s}")).size(10.0).color(p.mute));
                        }
                    });
                    cell(ui, 1, true, &mut |ui| {
                        ui.label(RichText::new(n(it.c.rap)).size(12.0).color(p.dim));
                    });
                    cell(ui, 2, true, &mut |ui| {
                        ui.label(medium(n(it.value), 12.0));
                    });
                    cell(ui, 3, true, &mut |ui| {
                        let share = if now.value > 0 { format!("{:.1}%", it.value as f64 / now.value as f64 * 100.0) } else { "—".into() };
                        ui.label(RichText::new(share).size(12.0).color(p.mute));
                    });
                });
            }
        }
        ui.add_space(6.0);
        ui.label(RichText::new("Values from Rolimons where an item has one, RAP otherwise.").size(10.0).color(p.mute));
    });
}
