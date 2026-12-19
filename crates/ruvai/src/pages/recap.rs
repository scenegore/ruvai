//! Year in review, like Kuro's recap card, with "Save as image".

use crate::app::{App, Route};
use crate::icon_codes as ic;
use crate::pages::stats::{duration, icon_of, name_of};
use crate::rt::Remote;
use crate::widgets::{self, Variant, btn, semibold};
use chrono::{Datelike, Local, TimeZone};
use egui::{RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::playtime;
use std::sync::{Arc, Mutex};

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const DAYS: [&str; 7] = ["Mondays", "Tuesdays", "Wednesdays", "Thursdays", "Fridays", "Saturdays", "Sundays"];

#[derive(Default)]
pub struct State {
    year: Option<i32>,
    badges: Remote<u64>,
    badges_for: i32,
    meta: Remote<()>,
    meta_for: usize,
    card_rect: Option<egui::Rect>,
    saving: bool,
    saved: Arc<Mutex<Option<Result<String, String>>>>,
}

fn hours(ms: i64) -> String {
    let h = ms as f64 / 3_600_000.0;
    if h >= 10.0 { widgets::commas(h.round() as i64) } else { format!("{h:.1}") }
}

fn argmax(xs: &[i64]) -> usize {
    xs.iter().enumerate().fold(0, |b, (i, x)| if *x > xs[b] { i } else { b })
}

fn persona(by_hour: &[i64; 24]) -> &'static str {
    let sum = |a: usize, b: usize| -> i64 { by_hour[a..b].iter().sum() };
    let mut parts = [("Early bird", sum(5, 12)), ("Afternoon regular", sum(12, 18)), ("Evening player", sum(18, 23)), ("Night owl", sum(23, 24) + sum(0, 5))];
    parts.sort_by_key(|p| std::cmp::Reverse(p.1));
    parts[0].0
}

fn stat(ui: &mut Ui, value: String, label: String, w: f32) {
    let p = widgets::pal(ui);
    ui.vertical(|ui| {
        ui.set_width(w);
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add(egui::Label::new(semibold(value, 24.0)).wrap());
        ui.add(egui::Label::new(RichText::new(label).size(11.0).color(p.mute)).wrap());
    });
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    crate::pages::stats::ensure_meta(&ctx, &mut st.meta, &mut st.meta_for);
    st.badges.poll();
    let this_year = Local::now().year();
    let mut years = playtime::years();
    if !years.contains(&this_year) {
        years.insert(0, this_year);
    }
    let year = *st.year.get_or_insert(this_year);
    if st.badges_for != year && app.active_id().is_some() {
        st.badges_for = year;
        st.badges.clear();
        st.badges.load(&ctx, ruvai_core::api::games::badges_earned_in_year(year));
    }
    let r = playtime::recap(year);
    let mut save = false;
    ui.horizontal(|ui| {
        ui.label(semibold("Year in review", 18.0));
        ui.add_space(8.0);
        ui.spacing_mut().item_spacing.x = 4.0;
        for y in &years {
            if widgets::pill(ui, &y.to_string(), None, *y == year).clicked() {
                st.year = Some(*y);
            }
        }
        if r.total_ms > 0 {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                save = btn(ui, Variant::Secondary, Some(ic::DOWNLOAD), "Save as image").clicked();
            });
        }
    });
    ui.add_space(12.0);
    if let Some(res) = st.saved.lock().unwrap().as_ref() {
        match res {
            Ok(path) => widgets::notice(ui, format!("Saved to {path}"), false),
            Err(e) => widgets::notice(ui, e.clone(), true),
        }
        ui.add_space(8.0);
    }
    if r.total_ms == 0 {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.label(RichText::new(format!("No playtime recorded in {year}. Ruvai counts time from games you launch through it; check back after you've played a bit. Your running totals are on")).size(12.0).color(p.mute));
            if ui.add(egui::Label::new(RichText::new("Playtime").size(12.0).underline()).sense(Sense::click())).clicked() {
                app.open(Route::Stats);
            }
        });
        return;
    }
    // New games tried: first ever session falls in this year.
    let all = playtime::sessions();
    let in_year = |t: i64| Local.timestamp_millis_opt(t).single().is_some_and(|d| d.year() == year);
    let mut first_seen: std::collections::HashMap<u64, i64> = Default::default();
    for s in &all {
        let e = first_seen.entry(s.place_id).or_insert(s.start);
        *e = (*e).min(s.start);
    }
    let new_games = first_seen.values().filter(|t| in_year(**t)).count();
    let first_day = all.iter().filter(|s| in_year(s.start)).map(|s| s.start).min();

    let frame = egui::Frame::new().fill(p.ink).stroke(Stroke::new(1.0, p.line)).corner_radius(12).inner_margin(24).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let w = ui.available_width();
        ui.horizontal(|ui| {
            let (mr, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
            crate::brand::paint_mark(ui.painter(), mr, p.fg);
            let (wr, _) = ui.allocate_exact_size(Vec2::new(60.0, 20.0), Sense::hover());
            crate::brand::paint_wordmark(ui.painter(), egui::pos2(wr.left() + 4.0, wr.center().y), 10.0, p.fg);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new(format!("{year} in review")).size(11.0).color(p.mute));
            });
        });
        ui.add_space(20.0);
        widgets::caps(ui, "You played");
        ui.label(semibold(hours(r.total_ms), 60.0));
        ui.label(RichText::new("hours of Roblox").size(13.0).color(p.dim));
        ui.add_space(20.0);
        let cw = (w - 48.0) / 4.0;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            stat(ui, widgets::commas(r.sessions as i64), "sessions".into(), cw);
            stat(ui, r.days_played.to_string(), "days you played".into(), cw);
            stat(ui, new_games.to_string(), "new games tried".into(), cw);
            stat(ui, st.badges.data.map(|b| b.to_string()).unwrap_or("–".into()), "badges earned".into(), cw);
        });
        ui.add_space(20.0);
        // Top games.
        let left = (w - 16.0) * 1.0 / 2.2;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            if let Some(top) = r.top_games.first() {
                ui.vertical(|ui| {
                    ui.set_width(left);
                    egui::Frame::new().stroke(Stroke::new(1.0, p.line)).corner_radius(8).inner_margin(12).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            widgets::image(ui, icon_of(top.place_id).as_deref(), Vec2::splat(64.0), 8);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                widgets::caps(ui, "Your #1 game");
                                ui.add(egui::Label::new(semibold(name_of(top.place_id), 15.0)).truncate());
                                let pct = (top.ms as f64 / r.total_ms as f64 * 100.0).round();
                                ui.add(egui::Label::new(RichText::new(format!("{} · {} sessions · {pct}% of your time", duration(top.ms), top.sessions)).size(11.0).color(p.dim)).wrap());
                            });
                        });
                    });
                });
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                for (i, g) in r.top_games.iter().enumerate().skip(1) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_sized([16.0, 24.0], egui::Label::new(RichText::new((i + 1).to_string()).size(12.0).color(p.mute)));
                        widgets::image(ui, icon_of(g.place_id).as_deref(), Vec2::splat(24.0), 4);
                        ui.add(egui::Label::new(RichText::new(name_of(g.place_id)).size(12.0)).truncate());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(duration(g.ms)).size(12.0).color(p.mute));
                        });
                    });
                }
            });
        });
        ui.add_space(20.0);
        // By month.
        widgets::caps(ui, "Month by month");
        ui.add_space(4.0);
        let max = r.by_month.iter().copied().max().unwrap_or(0).max(1) as f32;
        let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 96.0), Sense::hover());
        let gap = 6.0;
        let bw = (w - gap * 11.0) / 12.0;
        for (i, ms) in r.by_month.iter().enumerate() {
            let x = rect.left() + i as f32 * (bw + gap);
            let h = if *ms > 0 { (*ms as f32 / max * 80.0).max(4.0) } else { 1.0 };
            let bar = egui::Rect::from_min_max(egui::pos2(x, rect.bottom() - 14.0 - h), egui::pos2(x + bw, rect.bottom() - 14.0));
            ui.painter().rect_filled(bar, 2, if *ms > 0 { p.fg } else { p.fg.gamma_multiply(0.15) });
            ui.painter().text(egui::pos2(x + bw / 2.0, rect.bottom() - 5.0), egui::Align2::CENTER_CENTER, &MONTHS[i][..1], widgets::font(9.0), p.mute);
        }
        ui.add_space(16.0);
        widgets::line(ui);
        ui.add_space(16.0);
        let hour = argmax(&r.by_hour);
        let hour_label = chrono::NaiveTime::from_hms_opt(hour as u32, 0, 0).map(|t| t.format("%-I %p").to_string()).unwrap_or_default();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            stat(ui, persona(&r.by_hour).into(), format!("most active around {hour_label}"), cw);
            stat(ui, DAYS[argmax(&r.by_weekday)].into(), "your biggest day".into(), cw);
            stat(ui, MONTHS[argmax(&r.by_month)].into(), "your biggest month".into(), cw);
            if let Some(l) = &r.longest {
                let d = Local.timestamp_millis_opt(l.start).single().map(|d| d.format("%B %-d").to_string()).unwrap_or_default();
                stat(ui, duration(l.end - l.start), format!("longest session · {}, {d}", name_of(l.place_id)), cw);
            }
        });
    });
    st.card_rect = Some(frame.response.rect);
    let mut note = String::from("Counts time in games launched through Ruvai");
    if let Some(f) = first_day {
        note += &Local.timestamp_millis_opt(f).single().map(|d| format!(", from {}", d.format("%B %-d"))).unwrap_or_default();
    }
    note.push('.');
    if let Some((uid, _)) = r.top_account {
        if let Some(a) = app.accounts.iter().find(|a| a.user_id == uid) {
            note += &format!(" Most played on @{}.", a.username);
        }
    }
    note += " Badges are from the active account.";
    ui.add_space(6.0);
    ui.label(RichText::new(note).size(11.0).color(p.mute));

    if save {
        frame.response.scroll_to_me(Some(egui::Align::TOP));
        st.saving = true;
        *st.saved.lock().unwrap() = None;
    } else if st.saving {
        st.saving = false;
        let rect = frame.response.rect.intersect(ctx.content_rect());
        let ppp = ctx.pixels_per_point();
        let slot = st.saved.clone();
        let c = ctx.clone();
        ctx.request_screenshot(move |img| {
            let [w, h] = img.resolution();
            let (x0, y0) = ((rect.left() * ppp) as usize, (rect.top() * ppp) as usize);
            let (x1, y1) = (((rect.right() * ppp) as usize).min(w), ((rect.bottom() * ppp) as usize).min(h));
            let mut buf = image::RgbaImage::new((x1 - x0) as u32, (y1 - y0) as u32);
            for y in y0..y1 {
                for x in x0..x1 {
                    let px = img.pixels()[y * w + x].to_array();
                    buf.put_pixel((x - x0) as u32, (y - y0) as u32, image::Rgba(px));
                }
            }
            let dir = ruvai_core::paths::host_home().join("Pictures");
            let _ = std::fs::create_dir_all(&dir);
            let path = dir.join(format!("Ruvai {year} in review.png"));
            *slot.lock().unwrap() = Some(buf.save(&path).map(|_| path.display().to_string()).map_err(|e| format!("Couldn't save the image: {e}")));
            c.request_repaint();
        });
    }
}
