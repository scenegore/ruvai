//! Settings, laid out like Kuro's: theme, sidebar, backup, browser links,
//! notifications, gameplay options, Discord, the game engine and About.

use crate::app::{self, App};
use crate::icon_codes as ic;
use crate::rt::Task;
use crate::widgets::{self, Variant, btn, btn_ex, card, medium};
use egui::{Rect, RichText, Stroke, Ui, Vec2};
use ruvai_core::engine::{EngineKind, no_progress, roblox_apk};
use ruvai_core::settings::{self, SETTINGS, Settings};
use std::path::PathBuf;

const ACCENTS: [&str; 7] = ["#7ee0ff", "#ff8ad8", "#ffd166", "#9dff6e", "#ff7a59", "#b59cff", "#5effc2"];
const BREAK_MINUTES: [u32; 6] = [30, 45, 60, 90, 120, 180];

#[derive(Default)]
pub struct State {
    /// Check for updates / install from file / roll back, with its toast.
    roblox_job: Option<Task<(String, String)>>,
    /// The mod check, run once when the Roblox card is first shown.
    mod_check: Option<Task<()>>,
    mods_checked: bool,
    client_id: Option<String>,
    discord_open: bool,
    browser_msg: Option<String>,
    backup: Backup,
    section: usize,
}

#[derive(Default)]
struct Backup {
    saving: bool,
    include_accounts: bool,
    password: String,
    restore: Option<(PathBuf, Result<ruvai_core::backup::BackupInfo, String>)>,
    restore_password: String,
    msg: Option<(bool, String)>,
}

/// A titled row with a control on the right, like Kuro's settings rows.
fn row(ui: &mut Ui, first: bool, title: &str, desc: &str, control: impl FnOnce(&mut Ui)) {
    let p = widgets::pal(ui);
    if !first {
        let r = ui.cursor();
        ui.painter().hline(r.left()..=r.left() + ui.available_width(), r.top(), Stroke::new(1.0, p.line));
    }
    egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let w = ui.available_width() - 220.0;
            ui.vertical(|ui| {
                ui.set_max_width(w.max(200.0));
                ui.spacing_mut().item_spacing.y = 2.0;
                if desc.is_empty() {
                    // Alone, the title lines up with the control's middle.
                    ui.add_space(7.0);
                }
                ui.label(medium(title, 13.0));
                if !desc.is_empty() {
                    ui.add(egui::Label::new(RichText::new(desc).size(12.0).color(p.mute)).wrap());
                }
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
        });
    });
}

fn rows_card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let p = widgets::pal(ui);
    egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.line)).corner_radius(8).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 0.0;
        add(ui);
    });
    ui.add_space(16.0);
}

fn toggle_row(ui: &mut Ui, first: bool, title: &str, desc: &str, v: &mut bool) {
    row(ui, first, title, desc, |ui| {
        widgets::toggle(ui, v);
    });
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    if let Some(t) = &mut st.roblox_job {
        if let Some(r) = t.take() {
            st.roblox_job = None;
            match r {
                Ok((title, body)) => app.toast("success", &title, body),
                Err(e) => app.toast("error", "Roblox", e),
            }
        }
    }
    let before = settings::settings();
    let mut s = before.clone();
    const SECTIONS: [(&str, &str); 7] = [
        (ic::PALETTE, "Appearance"),
        (ic::PLAY, "Launching"),
        (ic::GAMEPAD2, "Roblox"),
        (ic::BELL, "Alerts"),
        (ic::ARCHIVE, "Backup"),
        (ic::LAYOUT_GRID, "Features"),
        (ic::INFO, "About"),
    ];
    // Screenshots: RUVAI_SCREENSHOT_SECTION=Roblox opens that section.
    if crate::shot::active() {
        if let Some(i) = std::env::var("RUVAI_SCREENSHOT_SECTION").ok().and_then(|n| SECTIONS.iter().position(|(_, l)| l.eq_ignore_ascii_case(&n))) {
            st.section = i;
        }
    }
    // Sections on the left, one shown at a time (a row of pills when narrow).
    let wide = ui.available_width() >= 640.0;
    if wide {
        let side_w = 168.0;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 18.0;
            ui.vertical(|ui| {
                ui.set_width(side_w);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(widgets::semibold("Settings", 18.0));
                ui.add_space(10.0);
                for (i, (icon, label)) in SECTIONS.iter().enumerate() {
                    if section_item(ui, icon, label, st.section == i, side_w).clicked() {
                        st.section = i;
                    }
                }
            });
            ui.vertical(|ui| {
                ui.set_width(ui.available_width());
                section_enter(ui, st.section);
                section_body(app, st, ui, &mut s, &ctx);
            });
        });
    } else {
        ui.label(widgets::semibold("Settings", 18.0));
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            for (i, (_, label)) in SECTIONS.iter().enumerate() {
                if widgets::pill(ui, label, None, st.section == i).clicked() {
                    st.section = i;
                }
            }
        });
        ui.add_space(12.0);
        section_enter(ui, st.section);
        section_body(app, st, ui, &mut s, &ctx);
    }

    if s != before {
        SETTINGS.set(s);
    }
}

/// Pick the window layout and the home style. Each option has a small
/// drawing of itself.
fn layout_card(ui: &mut Ui, s: &mut Settings) {
    let p = widgets::pal(ui);
    const LAYOUTS: [(&str, &str, &str); 4] = [
        ("rail", "Compact", "Slim icon rail. Smallest window."),
        ("rail-labels", "Compact + labels", "The rail with page names."),
        ("zen", "Zen", "Gradient frame, floating page, pinned games."),
        ("classic", "Classic", "Full sidebar with every page."),
    ];
    const HOMES: [(&str, &str, &str); 4] = [
        ("spotlight", "Spotlight", "Your last game huge, big PLAY, your avatar beside it."),
        ("deck", "Launcher deck", "Your games as a grid, PLAY always at the bottom."),
        ("split", "Split stage", "Avatar on a stage, friends and games at the side."),
        ("classic", "Classic", "Rows of games with a side column."),
    ];
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(medium("Layout", 13.0));
        ui.label(RichText::new("How the window is arranged. The window resizes when you switch to or from Classic.").size(12.0).color(p.mute));
        ui.add_space(10.0);
        if let Some(id) = option_grid(ui, &LAYOUTS, &s.layout, sketch_layout) {
            s.layout = id.into();
        }
        ui.add_space(16.0);
        ui.label(medium("Home", 13.0));
        ui.label(RichText::new("What the first page looks like. Click a game to feature it; ▶ or double-click plays.").size(12.0).color(p.mute));
        ui.add_space(10.0);
        if let Some(id) = option_grid(ui, &HOMES, &s.home_style, sketch_home) {
            s.home_style = id.into();
        }
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(medium("Highlight", 13.0));
                ui.label(RichText::new("Colour of PLAY, the current page and glows.").size(12.0).color(p.mute));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                const SWATCHES: [(&str, &str); 7] = [
                    ("", "Theme colour"),
                    ("#ffffff", "White"),
                    ("#ff9f1c", "Orange"),
                    ("#34d27b", "Green"),
                    ("#00c2ff", "Cyan"),
                    ("#ff3d6e", "Pink"),
                    ("#8b5cff", "Violet"),
                ];
                for (hex, name) in SWATCHES {
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(24.0), egui::Sense::click());
                    let col = if hex.is_empty() { p.fg } else { crate::theme::hex(hex) };
                    let on = s.highlight == hex;
                    if hex.is_empty() {
                        ui.painter().circle_filled(r.center(), 10.0, p.raise);
                        ui.painter().circle_stroke(r.center(), 6.0, Stroke::new(2.0, col));
                    } else {
                        ui.painter().circle_filled(r.center(), 10.0, col);
                    }
                    if on || resp.hovered() {
                        ui.painter().circle_stroke(r.center(), 12.0, Stroke::new(1.5, if on { p.fg } else { p.line_strong }));
                    }
                    if resp.on_hover_text(name).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        s.highlight = hex.into();
                    }
                }
            });
        });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(medium("Account bar", 13.0));
                ui.label(RichText::new("Also show your accounts along the bottom (they're always under your picture in the rail).").size(12.0).color(p.mute));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                widgets::toggle(ui, &mut s.account_bar);
            });
        });
    });
    ui.add_space(16.0);
}

/// A row (or 2×2 grid when narrow) of drawn options; returns the clicked id.
fn option_grid(ui: &mut Ui, opts: &[(&'static str, &'static str, &'static str)], current: &str, sketch: fn(&Ui, &crate::theme::Palette, &str, Rect)) -> Option<&'static str> {
    let p = widgets::pal(ui);
    let full = ui.available_width();
    let cols = if full >= 620.0 { opts.len() } else { 2 };
    let w = (full - 8.0 * (cols as f32 - 1.0)) / cols as f32;
    let mut picked = None;
    for row in opts.chunks(cols) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for (id, name, desc) in row {
                let on = current == *id;
                let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 150.0), egui::Sense::click());
                let hov = resp.hovered();
                let stroke = if on { Stroke::new(2.0, p.hi) } else if hov { Stroke::new(1.0, p.line_strong) } else { Stroke::new(1.0, p.line) };
                if on {
                    ui.painter().rect_filled(r, 10, p.hi.gamma_multiply(0.07));
                }
                ui.painter().rect_stroke(r, 10, stroke, egui::StrokeKind::Inside);
                let pic = Rect::from_min_size(r.min + Vec2::new(10.0, 10.0), Vec2::new(r.width() - 20.0, 72.0));
                sketch(ui, &p, id, pic);
                let ty = pic.bottom() + 10.0;
                ui.painter().text(egui::pos2(r.left() + 12.0, ty), egui::Align2::LEFT_TOP, *name, widgets::font_medium(12.5), p.fg);
                let g = ui.painter().layout((*desc).into(), widgets::font(10.5), p.mute, r.width() - 24.0);
                ui.painter().galley(egui::pos2(r.left() + 12.0, ty + 17.0), g, p.mute);
                if on {
                    let c = egui::pos2(r.right() - 16.0, ty + 7.0);
                    ui.painter().circle_filled(c, 7.0, p.hi);
                    ui.painter().text(c, egui::Align2::CENTER_CENTER, ic::CHECK, widgets::font_icon(9.0), p.hi_fg);
                }
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    picked = Some(*id);
                }
            }
        });
        ui.add_space(8.0);
    }
    picked
}

fn sketch_layout(ui: &Ui, p: &crate::theme::Palette, id: &str, pic: Rect) {
    let paint = ui.painter();
    let dim = p.mute.gamma_multiply(0.6);
    if id == "zen" {
        let mut m = egui::epaint::Mesh::default();
        let mix = |t: f32| p.ink.lerp_to_gamma(p.hi, t);
        m.colored_vertex(pic.left_top(), mix(0.5));
        m.colored_vertex(pic.right_top(), mix(0.15));
        m.colored_vertex(pic.left_bottom(), mix(0.2));
        m.colored_vertex(pic.right_bottom(), mix(0.35));
        m.add_triangle(0, 1, 2);
        m.add_triangle(1, 3, 2);
        paint.add(egui::Shape::mesh(m));
        // essentials grid + tabs
        for i in 0..6 {
            let x = pic.left() + 5.0 + (i % 3) as f32 * 9.0;
            let y = pic.top() + 6.0 + (i / 3) as f32 * 9.0;
            paint.rect_filled(Rect::from_min_size(egui::pos2(x, y), Vec2::splat(7.0)), 2, p.fg.gamma_multiply(0.35));
        }
        paint.rect_filled(Rect::from_min_size(egui::pos2(pic.left() + 5.0, pic.top() + 28.0), Vec2::new(25.0, 6.0)), 2, p.fg);
        for i in 0..3 {
            paint.rect_filled(Rect::from_min_size(egui::pos2(pic.left() + 5.0, pic.top() + 38.0 + i as f32 * 8.0), Vec2::new(22.0, 3.0)), 1, p.fg.gamma_multiply(0.4));
        }
        let card = Rect::from_min_max(egui::pos2(pic.left() + 36.0, pic.top() + 5.0), pic.max - Vec2::splat(5.0));
        paint.rect_filled(card, 5, p.ink);
        paint.rect_filled(Rect::from_min_size(card.min + Vec2::new(6.0, 18.0), Vec2::new(22.0, 7.0)), 2, p.hi);
        return;
    }
    paint.rect(pic, 5, p.ink, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    let side = match id {
        "rail" => 12.0,
        "rail-labels" => 30.0,
        _ => 38.0,
    };
    let sb = Rect::from_min_max(pic.min + Vec2::splat(1.0), egui::pos2(pic.left() + side, pic.bottom() - 1.0));
    paint.rect_filled(sb, 4, p.raise);
    let rows = if id == "classic" { 8 } else { 4 };
    for i in 0..rows {
        let y = sb.top() + 6.0 + i as f32 * if id == "classic" { 7.5 } else { 10.0 };
        let c = if i == 0 { p.hi } else { dim };
        paint.circle_filled(egui::pos2(sb.left() + 6.0, y), 2.0, c);
        if id != "rail" {
            paint.hline(sb.left() + 11.0..=sb.right() - 4.0, y, Stroke::new(1.5, c));
        }
    }
    paint.circle_filled(egui::pos2(sb.left() + 6.0, sb.bottom() - 6.0), 3.0, p.fg);
    let body = Rect::from_min_max(egui::pos2(sb.right() + 6.0, pic.top() + 6.0), pic.max - Vec2::new(6.0, 6.0));
    for i in 0..3 {
        let tw = (body.width() - 8.0) / 3.0;
        paint.rect_filled(Rect::from_min_size(egui::pos2(body.left() + i as f32 * (tw + 4.0), body.top() + 10.0), Vec2::new(tw, 22.0)), 3, p.hover);
    }
}

fn sketch_home(ui: &Ui, p: &crate::theme::Palette, id: &str, pic: Rect) {
    let paint = ui.painter();
    paint.rect(pic, 5, p.ink, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
    let art = p.hi.gamma_multiply(0.25);
    let figure = |c: egui::Pos2, s: f32| {
        paint.add(egui::Shape::ellipse_filled(c + Vec2::new(0.0, s * 0.95), Vec2::new(s * 0.7, s * 0.14), p.hi.gamma_multiply(0.35)));
        paint.rect_filled(Rect::from_center_size(c - Vec2::new(0.0, s * 0.55), Vec2::splat(s * 0.36)), 2, p.fg.gamma_multiply(0.85));
        paint.rect_filled(Rect::from_center_size(c - Vec2::new(0.0, s * 0.08), Vec2::new(s * 0.5, s * 0.5)), 2, p.hi);
        paint.rect_filled(Rect::from_center_size(c + Vec2::new(0.0, s * 0.45), Vec2::new(s * 0.42, s * 0.5)), 2, p.fg.gamma_multiply(0.5));
    };
    let play = |r: Rect| {
        paint.rect_filled(r, 3, p.hi);
    };
    match id {
        "spotlight" => {
            paint.rect_filled(pic.shrink(1.0), 5, art);
            paint.rect_filled(Rect::from_min_size(pic.min + Vec2::new(8.0, 14.0), Vec2::new(40.0, 6.0)), 2, p.fg);
            play(Rect::from_min_size(pic.min + Vec2::new(8.0, 26.0), Vec2::new(24.0, 9.0)));
            figure(egui::pos2(pic.right() - 26.0, pic.top() + 28.0), 20.0);
            for i in 0..5 {
                paint.rect_filled(Rect::from_min_size(egui::pos2(pic.left() + 8.0 + i as f32 * 22.0, pic.bottom() - 16.0), Vec2::new(19.0, 11.0)), 2, p.hover);
            }
        }
        "deck" => {
            for i in 0..8 {
                let w = (pic.width() - 16.0 - 12.0) / 4.0;
                let x = pic.left() + 8.0 + (i % 4) as f32 * (w + 4.0);
                let y = pic.top() + 6.0 + (i / 4) as f32 * 16.0;
                paint.rect_filled(Rect::from_min_size(egui::pos2(x, y), Vec2::new(w, 13.0)), 2, if i == 0 { p.hi.gamma_multiply(0.6) } else { p.hover });
            }
            let bar = Rect::from_min_max(egui::pos2(pic.left() + 1.0, pic.bottom() - 24.0), pic.max - Vec2::splat(1.0));
            paint.rect_filled(bar, 3, art);
            play(Rect::from_min_size(bar.min + Vec2::new(7.0, 7.0), Vec2::new(26.0, 10.0)));
            paint.rect_filled(Rect::from_min_size(bar.min + Vec2::new(38.0, 9.0), Vec2::new(30.0, 5.0)), 2, p.fg.gamma_multiply(0.7));
        }
        "split" => {
            let stage = Rect::from_min_max(pic.min + Vec2::splat(1.0), egui::pos2(pic.left() + pic.width() * 0.6, pic.bottom() - 1.0));
            paint.rect_filled(stage, 4, art);
            figure(egui::pos2(stage.center().x, stage.top() + 24.0), 18.0);
            play(Rect::from_min_size(egui::pos2(stage.left() + 6.0, stage.bottom() - 13.0), Vec2::new(22.0, 8.0)));
            for i in 0..5 {
                let y = pic.top() + 8.0 + i as f32 * 12.0;
                paint.rect_filled(Rect::from_min_size(egui::pos2(stage.right() + 6.0, y), Vec2::new(8.0, 8.0)), 2, p.hover);
                paint.hline(stage.right() + 18.0..=pic.right() - 8.0, y + 4.0, Stroke::new(1.5, p.mute.gamma_multiply(0.6)));
            }
        }
        _ => {
            for row in 0..3 {
                for i in 0..4 {
                    let x = pic.left() + 8.0 + i as f32 * 16.0;
                    let y = pic.top() + 8.0 + row as f32 * 20.0;
                    paint.rect_filled(Rect::from_min_size(egui::pos2(x, y), Vec2::splat(13.0)), 2, p.hover);
                }
            }
            let side = Rect::from_min_max(egui::pos2(pic.right() - 36.0, pic.top() + 8.0), pic.max - Vec2::splat(8.0));
            paint.rect_filled(side, 3, p.raise);
        }
    }
}

fn caps_label(ui: &mut Ui, text: &str) {
    let p = widgets::pal(ui);
    ui.label(RichText::new(text.to_uppercase()).font(widgets::font_semibold(10.0)).extra_letter_spacing(1.8).color(p.mute));
}

fn theme_card(ui: &mut Ui, s: &mut Settings) {
    let p = widgets::pal(ui);
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(medium("Theme", 13.0));
        });
        ui.add_space(12.0);
        for (group, light) in [("Dark", false), ("Light", true)] {
            caps_label(ui, group);
            ui.add_space(6.0);
            let list: Vec<_> = crate::theme::THEMES.iter().filter(|t| t.2 == light && t.0 != "custom").collect();
            let w = ui.available_width();
            let cols = ((w + 6.0) / 124.0).floor().max(1.0) as usize;
            let cw = (w - 6.0 * (cols as f32 - 1.0)) / cols as f32;
            for chunk in list.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (id, name, _) in chunk {
                        let tp = crate::theme::palette(id, &s.custom_accent);
                        let sel = s.theme == *id;
                        let (r, resp) = ui.allocate_exact_size(Vec2::new(cw, 36.0), egui::Sense::click());
                        let stroke = if sel { p.fg } else if resp.hovered() { p.line_strong } else { p.line };
                        ui.painter().rect_stroke(r, 6, Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
                        let dot = egui::pos2(r.left() + 20.0, r.center().y);
                        ui.painter().circle(dot, 10.0, tp.ink, Stroke::new(1.0, p.line_strong));
                        ui.painter().circle_filled(dot, 4.0, if tp.accent == tp.fg { tp.fg } else { tp.accent });
                        ui.painter().text(egui::pos2(r.left() + 38.0, r.center().y), egui::Align2::LEFT_CENTER, *name, widgets::font(12.0), p.fg);
                        if resp.clicked() {
                            s.theme = id.to_string();
                        }
                    }
                });
                ui.add_space(6.0);
            }
            ui.add_space(6.0);
        }
        caps_label(ui, "Custom");
        ui.add_space(6.0);
        let sel = s.theme == "custom";
        egui::Frame::new().stroke(Stroke::new(1.0, if sel { p.fg } else { p.line })).corner_radius(6).inner_margin(egui::Margin::symmetric(10, 8)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("OLED black with your colour").size(12.0));
                ui.add_space(8.0);
                ui.spacing_mut().item_spacing.x = 4.0;
                for c in ACCENTS {
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::click());
                    let on = sel && s.custom_accent.eq_ignore_ascii_case(c);
                    ui.painter().circle(r.center(), 10.0, crate::theme::hex(c), Stroke::new(1.0, if on { p.fg } else { p.line_strong }));
                    if on {
                        ui.painter().circle_stroke(r.center(), 12.0, Stroke::new(1.0, p.fg));
                    }
                    if resp.on_hover_text(c).clicked() {
                        s.theme = "custom".into();
                        s.custom_accent = c.into();
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let c = crate::theme::hex(&s.custom_accent);
                    let mut rgb = [c.r(), c.g(), c.b()];
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        s.theme = "custom".into();
                        s.custom_accent = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
                    }
                    ui.label(RichText::new("Pick").size(11.0).color(p.mute));
                });
            });
        });
    });
    ui.add_space(16.0);
}

fn sidebar_card(ui: &mut Ui, s: &mut Settings) {
    let p = widgets::pal(ui);
    let groups = app::arrange_nav(true);
    let custom = !s.sidebar.hidden.is_empty() || !s.sidebar.order.is_empty();
    let mut swap: Option<(usize, usize, usize)> = None;
    let mut flip: Option<String> = None;
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(medium("Sidebar", 13.0));
            if custom {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if btn(ui, Variant::Ghost, Some(ic::ROTATE_CCW), "Reset").clicked() {
                        s.sidebar.hidden.clear();
                        s.sidebar.order.clear();
                    }
                });
            }
        });
        ui.label(RichText::new("Hide pages you don't use and put the rest in your order. Hidden pages are still in search (Ctrl+K).").size(12.0).color(p.mute));
        ui.add_space(12.0);
        let n = groups.len().max(1) as f32;
        let w = (ui.available_width() - 12.0 * (n - 1.0)) / n;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            for (gi, group) in groups.iter().enumerate() {
                egui::Frame::new().stroke(Stroke::new(1.0, p.line)).corner_radius(6).show(ui, |ui| {
                    ui.set_width(w - 2.0);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (i, it) in group.iter().enumerate() {
                            let key = it.route.path();
                            let off = !it.pinned && s.sidebar.hidden.iter().any(|h| *h == key);
                            if i > 0 {
                                let r = ui.cursor();
                                ui.painter().hline(r.left()..=r.left() + w - 2.0, r.top(), Stroke::new(1.0, p.line));
                            }
                            egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
                                ui.set_width(w - 18.0);
                                if off {
                                    ui.multiply_opacity(0.45);
                                }
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    widgets::icon(ui, it.icon, 15.0, p.dim);
                                    ui.add_space(4.0);
                                    ui.add(egui::Label::new(RichText::new(it.label).size(12.0)).truncate());
                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                        let tip = if it.pinned { "Always shown" } else if off { "Show" } else { "Hide" };
                                        if mini(ui, if off { ic::EYE_OFF } else { ic::EYE }, !it.pinned).on_hover_text(tip).clicked() {
                                            flip = Some(key.clone());
                                        }
                                        if mini(ui, ic::ARROW_DOWN, i + 1 < group.len()).clicked() {
                                            swap = Some((gi, i, i + 1));
                                        }
                                        if mini(ui, ic::ARROW_UP, i > 0).clicked() {
                                            swap = Some((gi, i, i - 1));
                                        }
                                    });
                                });
                            });
                        }
                    });
                });
            }
        });
    });
    if let Some((gi, a, b)) = swap {
        let mut order: Vec<Vec<String>> = groups.iter().map(|g| g.iter().map(|it| it.route.path()).collect()).collect();
        order[gi].swap(a, b);
        s.sidebar.order = order.concat();
    }
    if let Some(key) = flip {
        if s.sidebar.hidden.contains(&key) {
            s.sidebar.hidden.retain(|h| *h != key);
        } else {
            s.sidebar.hidden.push(key);
        }
    }
    ui.add_space(16.0);
}

fn mini(ui: &mut Ui, icon: &str, enabled: bool) -> egui::Response {
    let p = widgets::pal(ui);
    let (r, resp) = ui.allocate_exact_size(Vec2::splat(20.0), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    let c = if !enabled { p.mute.gamma_multiply(0.4) } else if resp.hovered() { p.fg } else { p.mute };
    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, icon, widgets::font_icon(12.0), c);
    resp
}

fn backup_card(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    let b = &mut st.backup;
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.label(medium("Backup", 13.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if btn(ui, Variant::Secondary, Some(ic::UPLOAD), "Restore…").clicked() {
                    if let Some(path) = rfd::FileDialog::new().add_filter("Kuro / Ruvai backup", &["kuro", "json"]).pick_file() {
                        let info = ruvai_core::backup::inspect(&path).map_err(|e| e.to_string());
                        b.restore = Some((path, info));
                        b.restore_password.clear();
                    }
                }
                if btn(ui, Variant::Secondary, Some(ic::DOWNLOAD), "Save backup").clicked() {
                    b.saving = !b.saving;
                }
            });
        });
        ui.label(RichText::new("One file with your settings, FastFlags, profiles, macros, playtime and mods. Restores Kuro backups too.").size(12.0).color(p.mute));
        if b.saving {
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                widgets::toggle(ui, &mut b.include_accounts);
                ui.label(RichText::new("Include accounts").size(12.0));
                if b.include_accounts {
                    ui.add(egui::TextEdit::singleline(&mut b.password).password(true).hint_text("Password (6+ characters)").desired_width(220.0).margin(egui::Margin::symmetric(10, 7)));
                }
                let ok = !b.include_accounts || b.password.chars().count() >= 6;
                if btn_ex(ui, Variant::Primary, None, "Save…", ok).clicked() {
                    let name = format!("Ruvai-backup-{}.kuro", chrono::Local::now().format("%Y-%m-%d"));
                    if let Some(path) = rfd::FileDialog::new().set_file_name(&name).add_filter("Backup", &["kuro"]).save_file() {
                        let pw = b.include_accounts.then_some(b.password.as_str());
                        b.msg = Some(match ruvai_core::backup::export(&path, b.include_accounts, pw) {
                            Ok(()) => {
                                b.saving = false;
                                b.password.clear();
                                (false, format!("Saved {}", path.display()))
                            }
                            Err(e) => (true, e.to_string()),
                        });
                    }
                }
            });
            if b.include_accounts {
                ui.add_space(4.0);
                ui.label(RichText::new("Accounts are encrypted with this password. You need it to restore them.").size(11.0).color(p.mute));
            }
        }
        if ruvai_core::backup::kuro_data_dir().is_some() {
            ui.add_space(10.0);
            if widgets::link(ui, "Import settings & flags from Kuro on this computer", 12.0).clicked() {
                b.msg = Some(match ruvai_core::backup::import_kuro_settings() {
                    Ok(n) => (false, format!("Imported Kuro's settings ({n} FastFlags). Accounts need a backup file.")),
                    Err(e) => (true, e.to_string()),
                });
            }
        }
        if let Some((err, m)) = &b.msg {
            ui.add_space(10.0);
            widgets::notice(ui, m.clone(), *err);
        }
    });
    ui.add_space(16.0);

    // Restore modal.
    let mut close = false;
    let mut restored = false;
    if let Some((path, info)) = &b.restore {
        let path = path.clone();
        let open = widgets::modal(&ctx, "restore", "Restore a backup", false, |ui| {
            match info {
                Err(e) => {
                    widgets::notice(ui, e.clone(), true);
                    ui.add_space(12.0);
                    if btn(ui, Variant::Secondary, None, "Close").clicked() {
                        close = true;
                    }
                }
                Ok(info) => {
                    ui.label(RichText::new(path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()).size(12.0).color(p.dim));
                    ui.add_space(8.0);
                    ui.label(RichText::new(format!("{} · {}", info.from, widgets::date(&info.created))).size(13.0));
                    ui.label(
                        RichText::new(format!("Settings, FastFlags, profiles, playtime · {} mod files{}", info.mods, if info.has_accounts { " · accounts" } else { "" }))
                            .size(12.0)
                            .color(p.mute),
                    );
                    ui.add_space(12.0);
                    if info.has_accounts {
                        ui.add(
                            egui::TextEdit::singleline(&mut b.restore_password)
                                .password(true)
                                .hint_text("Backup password")
                                .desired_width(f32::INFINITY)
                                .margin(egui::Margin::symmetric(10, 7)),
                        );
                        ui.add_space(4.0);
                        ui.label(RichText::new("Leave blank to restore everything except the accounts.").size(11.0).color(p.mute));
                        ui.add_space(12.0);
                    }
                    widgets::notice(ui, "Your current settings are replaced. Accounts in the backup are added to the ones you have.", false);
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if btn(ui, Variant::Primary, None, "Restore").clicked() {
                            let pw = (info.has_accounts && !b.restore_password.is_empty()).then(|| b.restore_password.clone());
                            b.msg = Some(match ruvai_core::backup::restore(&path, pw.as_deref()) {
                                Ok(r) => {
                                    restored = true;
                                    close = true;
                                    (false, format!("Restored settings, {} accounts, {} mod files{}.", r.accounts, r.mods, if r.playtime { ", playtime history" } else { "" }))
                                }
                                Err(e) => (true, e.to_string()),
                            });
                        }
                        if btn(ui, Variant::Ghost, None, "Cancel").clicked() {
                            close = true;
                        }
                    });
                    if let Some((true, m)) = &b.msg {
                        ui.add_space(10.0);
                        widgets::notice(ui, m.clone(), true);
                    }
                }
            }
        });
        if !open || close {
            b.restore = None;
            b.restore_password.clear();
        }
    }
    if restored {
        app.refresh_accounts();
    }
}

fn notifications_card(ui: &mut Ui, s: &mut Settings) {
    let p = widgets::pal(ui);
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(medium("Notifications", 13.0));
                ui.label(RichText::new("Desktop alerts for the active account, checked every minute.").size(12.0).color(p.mute));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                widgets::toggle(ui, &mut s.notifications.enabled);
            });
        });
        if !s.notifications.enabled {
            return;
        }
        if !s.watchlist.is_empty() {
            ui.add_space(12.0);
            let r = ui.cursor();
            ui.painter().hline(r.left()..=r.left() + ui.available_width(), r.top(), Stroke::new(1.0, p.line));
            ui.add_space(12.0);
            ui.label(RichText::new("Watching — you get a notification when they join a game").size(12.0).color(p.dim));
            ui.add_space(6.0);
            let mut drop = None;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                for w in &s.watchlist {
                    egui::Frame::new().stroke(Stroke::new(1.0, p.line_strong)).corner_radius(99).inner_margin(egui::Margin { left: 12, right: 4, top: 4, bottom: 4 }).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(RichText::new(format!("@{}", w.username)).size(12.0));
                            if mini(ui, ic::X, true).on_hover_text(format!("Stop watching {}", w.username)).clicked() {
                                drop = Some(w.user_id);
                            }
                        });
                    });
                }
            });
            if let Some(id) = drop {
                s.watchlist.retain(|w| w.user_id != id);
            }
        }
        ui.add_space(16.0);
        let n = &mut s.notifications;
        let items: [(&str, &mut bool); 6] = [
            ("Friend comes online", &mut n.friend_online),
            ("Friend joins a game", &mut n.friend_in_game),
            ("Friend requests", &mut n.friend_requests),
            ("Trade offers", &mut n.trades),
            ("Chat messages", &mut n.chat),
            ("Play a sound", &mut n.sound),
        ];
        let w = (ui.available_width() - 24.0) / 2.0;
        let mut it = items.into_iter();
        while let Some((la, a)) = it.next() {
            let b = it.next();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 24.0;
                for (label, v) in std::iter::once((la, a)).chain(b) {
                    ui.allocate_ui_with_layout(Vec2::new(w, 22.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.set_min_size(Vec2::new(w, 22.0));
                        ui.label(RichText::new(label).size(12.0));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            widgets::toggle(ui, v);
                        });
                    });
                }
            });
            ui.add_space(8.0);
        }
    });
    ui.add_space(16.0);
}

fn discord_card(st: &mut State, ui: &mut Ui, s: &mut Settings) {
    let p = widgets::pal(ui);
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_max_width(ui.available_width() - 60.0);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(medium("Discord status", 13.0));
                ui.add(
                    egui::Label::new(RichText::new("Shows the game you're playing on your Discord profile, with a “View game” button. Works out of the box while Discord is open.").size(12.0).color(p.mute))
                        .wrap(),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                widgets::toggle(ui, &mut s.discord_rpc);
            });
        });
        if !s.discord_rpc {
            return;
        }
        ui.add_space(10.0);
        let r = ui.add(egui::Label::new(RichText::new(format!("{} Use your own Discord application (optional)", if st.discord_open { ic::CHEVRON_DOWN } else { ic::CHEVRON_RIGHT })).size(12.0).color(p.mute)).sense(egui::Sense::click()));
        if r.clicked() {
            st.discord_open = !st.discord_open;
        }
        if st.discord_open {
            ui.add_space(6.0);
            ui.label(RichText::new("Discord shows the application's name. Leave blank for the default “Roblox”.").size(12.0).color(p.mute));
            ui.add_space(6.0);
            let id = st.client_id.get_or_insert_with(|| s.discord_client_id.clone());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let mut t = id.clone();
                if ui.add(egui::TextEdit::singleline(&mut t).hint_text("Application ID").font(egui::FontId::monospace(12.0)).desired_width(256.0).margin(egui::Margin::symmetric(10, 7))).changed() {
                    *id = t.chars().filter(|c| c.is_ascii_digit()).collect();
                }
                if btn_ex(ui, Variant::Secondary, None, "Save", *id != s.discord_client_id).clicked() {
                    s.discord_client_id = id.clone();
                }
            });
        }
    });
    ui.add_space(16.0);
}

fn engine_card(app: &mut App, st: &mut State, ui: &mut Ui, s: &mut Settings, ctx: &egui::Context) {
    let p = widgets::pal(ui);
    let current = EngineKind::current();
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(medium("Roblox client", 13.0));
        ui.add_space(2.0);
        ui.label(RichText::new(format!("Runs through {}.", current.label())).size(12.0).color(p.mute));
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let mut opts = vec![format!("Automatic ({})", EngineKind::platform_default().label())];
            let kinds = EngineKind::available();
            opts.extend(kinds.iter().map(|k| k.label().to_string()));
            let refs: Vec<&str> = opts.iter().map(|s| s.as_str()).collect();
            let mut i = if s.engine == "auto" { 0 } else { kinds.iter().position(|k| k.id() == s.engine).map(|i| i + 1).unwrap_or(0) };
            if widgets::select(ui, "engine", &mut i, &refs, 240.0) {
                s.engine = if i == 0 { "auto".into() } else { kinds[i - 1].id().into() };
            }
            if current == EngineKind::Droid && widgets::link(ui, "Runtime details", 12.0).clicked() {
                app.open(app::Route::Droid);
            }
        });
        if !cfg!(target_os = "linux") {
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(RichText::new("Channel").size(12.0).color(p.dim));
                let mut ch = s.channel.clone();
                if ui.add(egui::TextEdit::singleline(&mut ch).desired_width(160.0).margin(egui::Margin::symmetric(10, 7))).lost_focus() && !ch.trim().is_empty() {
                    s.channel = ch.trim().to_string();
                }
            });
        }
    });
    ui.add_space(16.0);
    if current == EngineKind::Droid {
        roblox_card(st, ui, ctx);
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        if current == EngineKind::MacOnLinux {
            mac_card(ui, s);
        }
        studio_card(app, ui);
    }
    rows_card(ui, |ui| {
        let what = if matches!(current, EngineKind::Droid | EngineKind::MacOnLinux) {
            "Checks for a new Roblox version when Ruvai starts and every 6 hours, and installs it in the background. A game that's running isn't touched; your next launch uses the new version. Off: keep the installed version until you check yourself."
        } else {
            "Download new Roblox versions in the background and before every launch. Off: keep using the installed version."
        };
        toggle_row(ui, true, "Update Roblox automatically", what, &mut s.auto_update);
        toggle_row(
            ui,
            false,
            "Warm start",
            "Keeps Roblox's files cached and a sign-in ready when you hover Play, so joins start faster. No Roblox process runs in the background.",
            &mut s.warm_start,
        );
        if current == EngineKind::Droid {
            toggle_row(ui, false, "Console interface", "Roblox's TV interface, made for playing with a controller.", &mut s.console_ui);
        }
        if current == EngineKind::MacOnLinux {
            row(ui, false, "Console interface", "Roblox's TV interface, made for playing with a controller.", |ui| {
                ui.label(RichText::new("Android version only").size(12.0).color(widgets::pal(ui).mute));
            });
        }
        if matches!(current, EngineKind::Droid | EngineKind::MacOnLinux) {
            // Its three options are too wide for the right-hand column.
            let line = ui.cursor();
            ui.painter().hline(line.left()..=line.left() + ui.available_width(), line.top(), Stroke::new(1.0, widgets::pal(ui).line));
            egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(medium("Game window", 13.0));
                let what = if current == EngineKind::Droid {
                    "How Roblox opens. Borderless and full screen both cover the whole display, top bar included: borderless keeps Alt+Tab and notifications smooth, full screen hands the display to the game for the least delay. F11 switches in game either way."
                } else {
                    "How Roblox opens. Borderless and full screen are the same with Ruvai Mac."
                };
                ui.add(egui::Label::new(RichText::new(what).size(12.0).color(widgets::pal(ui).mute)).wrap());
                ui.add_space(8.0);
                if current == EngineKind::MacOnLinux {
                    widgets::warning(ui, "A new account gets this from its second launch: Roblox makes its settings file during the first. In a window, your desktop picks the display.");
                    ui.add_space(8.0);
                }
                const MODES: [(&str, &str); 3] = [("windowed", "Windowed"), ("borderless", "Borderless"), ("fullscreen", "Full screen")];
                let mut i = MODES.iter().position(|(id, _)| *id == s.window_mode).unwrap_or(0);
                let labels: Vec<&str> = MODES.iter().map(|(_, l)| *l).collect();
                if widgets::segmented(ui, &labels, &mut i) {
                    s.window_mode = MODES[i].0.into();
                }
                // Which display, when there's more than one.
                let monitors = displays(ui.ctx());
                if monitors.len() > 1 {
                    ui.add_space(14.0);
                    ui.label(medium("Display", 13.0));
                    ui.add(egui::Label::new(RichText::new("The screen Roblox opens on. Main is the one with the top bar.").size(12.0).color(widgets::pal(ui).mute)).wrap());
                    ui.add_space(8.0);
                    let labels: Vec<String> = monitors
                        .iter()
                        .map(|m| {
                            let name = m.model.clone().unwrap_or_else(|| m.name.clone());
                            if m.primary { format!("{name} · Main") } else { name }
                        })
                        .collect();
                    let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
                    let mut i = monitors.iter().position(|m| m.name == s.game_display).or_else(|| monitors.iter().position(|m| m.primary)).unwrap_or(0);
                    if widgets::segmented(ui, &refs, &mut i) {
                        // The main display is stored as "", so it follows the main one.
                        s.game_display = if monitors[i].primary { String::new() } else { monitors[i].name.clone() };
                    }
                }
            });
        }
    });
}

/// Ruvai Mac's own settings.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn mac_card(ui: &mut Ui, s: &mut Settings) {
    let m = &mut s.mac;
    rows_card(ui, |ui| {
        row(ui, true, "Graphics", "Vulkan is faster. Try OpenGL if the game doesn't draw properly.", |ui| {
            let mut i = usize::from(m.opengl);
            if widgets::segmented(ui, &["Vulkan", "OpenGL"], &mut i) {
                m.opengl = i == 1;
            }
        });
        toggle_row(ui, false, "Match the display's refresh rate", "Paces the game to your screen. Off: as many frames as your computer can draw.", &mut m.display_sync);
        toggle_row(ui, false, "Desktop title bar", "Uses your desktop's title bar instead of a Mac-style one.", &mut m.system_title_bar);
        toggle_row(ui, false, "Mac menu bar", "Shows Roblox's Mac menus.", &mut m.menu_bar);
        toggle_row(ui, false, "MangoHud", "Shows frame rate and load over the game, if MangoHud is installed.", &mut m.mangohud);
        row(ui, false, "Graphics card", "Leave empty to pick automatically, or enter a Vulkan device ID such as 1002:67ef.", |ui| {
            ui.add(egui::TextEdit::singleline(&mut m.gpu).hint_text("Automatic").desired_width(180.0).margin(egui::Margin::symmetric(10, 7)));
        });
        row(ui, false, "Launch wrapper", "A command put in front of the game, such as gamemoderun.", |ui| {
            ui.add(egui::TextEdit::singleline(&mut m.wrapper).hint_text("None").desired_width(180.0).margin(egui::Margin::symmetric(10, 7)));
        });
    });
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn studio_card(app: &mut App, ui: &mut Ui) {
    use ruvai_core::engine::macrun::{self, StudioTarget};
    let p = widgets::pal(ui);
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(medium("Roblox Studio", 13.0));
        ui.add_space(2.0);
        let line = if macrun::studio_running() {
            "Studio is open."
        } else if macrun::studio_version().is_some() {
            "The macOS version, run by Ruvai Mac."
        } else {
            "The macOS version, run by Ruvai Mac. It downloads the first time you open it."
        };
        ui.label(RichText::new(line).size(12.0).color(p.mute));
        ui.add_space(10.0);
        let free = !macrun::studio_running();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if btn_ex(ui, Variant::Primary, None, "Open Studio", free).clicked() {
                app.open_studio(StudioTarget::Start);
            }
            if btn_ex(ui, Variant::Secondary, None, "Open a place file", free).clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("Roblox place", &["rbxl", "rbxlx"]).pick_file() {
                    app.open_studio(StudioTarget::Place(path));
                }
            }
        });
    });
    ui.add_space(16.0);
}

/// How the mods fit the installed version: checked once per session (and by
/// the updater after every install).
fn mods_line(st: &mut State, ui: &mut Ui, ctx: &egui::Context, installed: Option<&roblox_apk::Installed>, report: Option<&roblox_apk::ModReport>) {
    let p = widgets::pal(ui);
    if let Some(t) = &mut st.mod_check {
        if t.take().is_some() {
            st.mod_check = None;
        }
    }
    let Some(installed) = installed else { return };
    let fresh = report.filter(|r| r.version == installed.version);
    if fresh.is_none() && !st.mods_checked && st.mod_check.is_none() {
        st.mods_checked = true;
        st.mod_check = Some(Task::spawn(ctx, async { tokio::task::spawn_blocking(|| roblox_apk::mod_report().map(|_| ())).await? }));
    }
    let Some(r) = fresh else {
        if st.mod_check.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Checking your mods against this version…").size(12.0).color(p.dim));
            });
        }
        return;
    };
    if r.check.replaced == 0 && r.check.unmatched.is_empty() {
        return;
    }
    ui.add_space(4.0);
    let list = |v: &[String]| {
        let mut s = v.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
        if v.len() > 4 {
            s.push_str(&format!(" and {} more", v.len() - 4));
        }
        s
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("Mods: {} files replace Roblox's in {}.", r.check.replaced, r.version)).size(12.0).color(p.dim));
        if widgets::link(ui, "Check again", 12.0).clicked() && st.mod_check.is_none() {
            st.mod_check = Some(Task::spawn(ctx, async { tokio::task::spawn_blocking(|| roblox_apk::mod_report().map(|_| ())).await? }));
        }
    });
    if !r.lost.is_empty() {
        let prev = r.previous.as_deref().unwrap_or("the previous version");
        widgets::notice(
            ui,
            format!(
                "The update from {prev} moved or renamed files these mods replaced, so they don't apply in {}: {}. Update the mod for this version, or roll back.",
                r.version,
                list(&r.lost)
            ),
            true,
        );
    }
    if !r.stray.is_empty() {
        ui.label(RichText::new(format!("{} files in your Mods folder don't match any Roblox file, so they do nothing: {}", r.stray.len(), list(&r.stray))).size(11.0).color(p.mute));
    }
}

/// Ruvai Droid's copy of Roblox: version, updates, install from file, roll back.
fn roblox_card(st: &mut State, ui: &mut Ui, ctx: &egui::Context) {
    let p = widgets::pal(ui);
    let installed = roblox_apk::installed();
    let status = roblox_apk::status();
    let only_on_play = status.only_on_play(installed.as_ref());
    let busy = roblox_apk::busy() || st.roblox_job.is_some();
    if busy {
        ctx.request_repaint_after(std::time::Duration::from_millis(400));
    }
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(medium("Roblox", 13.0));
        ui.add_space(2.0);
        let line = match &installed {
            Some(i) => format!("Version {} · from {} · installed {}", i.version, i.source, widgets::ago_ms(i.installed_at)),
            None => "Not downloaded yet: it downloads on your first launch, or now with Check for updates.".into(),
        };
        ui.label(RichText::new(line).size(12.0).color(p.mute));
        ui.add_space(6.0);
        // What the updater is doing.
        if let Some((v, done, total)) = &status.downloading {
            let frac = if *total > 0 { *done as f32 / *total as f32 } else { 0.0 };
            let mb = |b: u64| b as f64 / (1u64 << 20) as f64;
            ui.label(RichText::new(format!("Downloading Roblox {v} · {:.0} / {:.0} MB", mb(*done), mb(*total))).size(12.0).color(p.dim));
            let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 4.0), egui::Sense::hover());
            ui.painter().rect_filled(r, 2, p.line);
            ui.painter().rect_filled(Rect::from_min_size(r.min, Vec2::new(r.width() * frac.clamp(0.0, 1.0), 4.0)), 2, p.hi);
        } else if let Some(v) = &status.installing {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new(format!("Checking Roblox's signature and installing ({v})…")).size(12.0).color(p.dim));
            });
        } else if status.checking {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Checking for a new version…").size(12.0).color(p.dim));
            });
        } else if let Some(at) = status.last_check {
            let newest = status.latest.as_deref().unwrap_or("?");
            let text = match &installed {
                Some(i) if roblox_apk::compare(newest, &i.version) == std::cmp::Ordering::Greater => format!("Version {newest} is available (checked {})", widgets::ago_ms(at)),
                Some(_) if only_on_play.is_some() => format!("The mirror has nothing newer (checked {}; its newest is {newest})", widgets::ago_ms(at)),
                Some(_) => format!("Up to date (checked {}; the mirror's newest is {newest}, Google Play's {})", widgets::ago_ms(at), status.play.as_deref().unwrap_or("unknown")),
                None => format!("The mirror's newest is {newest} (checked {})", widgets::ago_ms(at)),
            };
            ui.label(RichText::new(text).size(12.0).color(p.dim));
        }
        if let Some(v) = only_on_play.filter(|_| !busy) {
            ui.add_space(4.0);
            widgets::notice(
                ui,
                format!("Google Play has Roblox {v}, but the mirror doesn't yet. To get it now, download {v} from APKMirror (a build that includes x86_64), then choose Install from file."),
                false,
            );
            ui.add_space(6.0);
            if btn(ui, Variant::Secondary, None, "Open APKMirror").clicked() {
                let _ = open::that(roblox_apk::APKMIRROR_PAGE);
            }
        }
        if let Some(e) = &status.error {
            ui.add_space(4.0);
            widgets::notice(ui, format!("Last update failed: {e}"), true);
        }
        mods_line(st, ui, ctx, installed.as_ref(), status.mods.as_ref());
        if let Some(held) = installed.as_ref().and_then(|i| i.skip_through.clone()) {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("Rolled back: versions up to {held} are skipped.")).size(12.0).color(p.mute));
                if widgets::link(ui, "Allow updates again", 12.0).clicked() {
                    st.roblox_job = Some(Task::spawn(ctx, async {
                        roblox_apk::resume_updates()?;
                        Ok(("Updates allowed".into(), "The next check installs the newest version.".into()))
                    }));
                }
            });
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if btn_ex(ui, Variant::Secondary, Some(ic::DOWNLOAD), "Check for updates", !busy).clicked() {
                st.roblox_job = Some(Task::spawn(ctx, async {
                    let had = roblox_apk::installed().is_some();
                    match if had { roblox_apk::check_and_update(&no_progress()).await? } else { Some(roblox_apk::ensure(&no_progress()).await?) } {
                        Some(i) => Ok((format!("Roblox {} installed", i.version), format!("From {}. Your next launch uses it.", i.source))),
                        None => Ok(match roblox_apk::status().only_on_play(roblox_apk::installed().as_ref()) {
                            Some(v) => (format!("Roblox {v} is out"), "The mirror doesn't have it yet, but APKMirror may.".into()),
                            None => ("Roblox is up to date".into(), String::new()),
                        }),
                    }
                }));
            }
            if btn_ex(ui, Variant::Secondary, None, "Install from file…", !busy).clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("Roblox APK or bundle", &["apk", "xapk", "apkm", "apks", "zip"]).pick_file() {
                    st.roblox_job = Some(Task::spawn(ctx, async move {
                        let i = roblox_apk::import(path, &no_progress()).await?;
                        Ok((format!("Roblox {} installed", i.version), "Its signature checks out. Your next launch uses it.".into()))
                    }));
                }
            }
            if let Some(prev) = installed.as_ref().and_then(|i| i.previous.clone()).filter(|v| roblox_apk::root().join(v).join("base.apk").is_file()) {
                if btn_ex(ui, Variant::Secondary, None, &format!("Roll back to {prev}"), !busy).clicked() {
                    st.roblox_job = Some(Task::spawn(ctx, async {
                        let i = roblox_apk::rollback()?;
                        Ok((format!("Back on Roblox {}", i.version), "Newer versions are skipped until you allow updates again.".into()))
                    }));
                }
            }
            if busy {
                ui.spinner();
            }
        });
        ui.add_space(6.0);
        ui.label(
            RichText::new("Downloads come from the APKPure mirror. Ruvai only installs an APK whose signature proves Roblox built it and nobody changed it since.")
                .size(11.0)
                .color(p.mute),
        );
    });
    ui.add_space(16.0);
}

fn about_card(app: &mut App, ui: &mut Ui) {
    let p = widgets::pal(ui);
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let (r, _) = ui.allocate_exact_size(Vec2::splat(32.0), egui::Sense::hover());
            crate::brand::paint_mark(ui.painter(), r, p.fg);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new("RUVAI").font(widgets::font_semibold(13.0)).extra_letter_spacing(3.9));
                ui.label(RichText::new(format!("Version {} · GPL-3.0", env!("CARGO_PKG_VERSION"))).size(12.0).color(p.mute));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if btn(ui, Variant::Secondary, Some(ic::FOLDER_OPEN), "Open data folder").clicked() {
                    let _ = open::that(ruvai_core::paths::root());
                }
                if ruvai_core::paths::in_flatpak() {
                    ui.label(RichText::new("Updates come through Flatpak.").size(12.0).color(p.mute));
                }
            });
        });
        ui.add_space(14.0);
        ui.separator();
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(widgets::medium("Setup", 13.0));
                ui.label(RichText::new("Go through the first-time setup again: layout, home style, highlight and which features show.").size(12.0).color(p.mute));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if btn(ui, Variant::Primary, Some(ic::REFRESH_CW), "Run setup again").clicked() {
                    app.start_onboarding();
                }
            });
        });
        ui.add_space(12.0);
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Ruvai is free software under the GNU GPL v3. It includes code adapted from open-source projects; their licenses are listed in THIRD-PARTY-NOTICES.md that ships with the app. Not affiliated with Roblox Corporation.",
                )
                .size(12.0)
                .color(p.mute),
            )
            .wrap(),
        );
    });
}

fn section_item(ui: &mut Ui, icon: &str, label: &str, on: bool, w: f32) -> egui::Response {
    let p = widgets::pal(ui);
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 34.0), egui::Sense::click());
    let hov = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || on, 0.15);
    if on {
        ui.painter().rect_filled(r, 10, p.hi.gamma_multiply(0.18));
        let bar = Rect::from_min_max(egui::pos2(r.left(), r.top() + 9.0), egui::pos2(r.left() + 3.0, r.bottom() - 9.0));
        ui.painter().rect_filled(bar, 2, p.hi);
    } else if hov > 0.0 {
        ui.painter().rect_filled(r, 10, p.raise.gamma_multiply(hov));
    }
    let c = if on { p.fg } else { p.mute.lerp_to_gamma(p.fg, hov) };
    widgets::paint_icon(ui, Rect::from_center_size(egui::pos2(r.left() + 20.0 + hov * 2.0, r.center().y), Vec2::splat(16.0)), icon, 15.0, c);
    ui.painter().text(egui::pos2(r.left() + 38.0 + hov * 2.0, r.center().y), egui::Align2::LEFT_CENTER, label, widgets::font_medium(13.0), c);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Slide-and-fade the section content in after switching sections.
fn section_enter(ui: &mut Ui, section: usize) {
    let id = egui::Id::unique("settings-enter");
    let now = ui.input(|i| i.time);
    let (last, since) = ui.ctx().data(|d| d.get_temp::<(usize, f64)>(id)).unwrap_or((section, now - 1.0));
    let since = if last != section { now } else { since };
    ui.ctx().data_mut(|d| d.insert_temp(id, (section, since)));
    let t = ((now - since) / 0.28).clamp(0.0, 1.0) as f32;
    if t < 1.0 {
        ui.ctx().request_repaint();
        let e = 1.0 - (1.0 - t).powi(3);
        ui.set_opacity(e);
        ui.add_space((1.0 - e) * 14.0);
    }
}

fn launching(st: &mut State, ui: &mut Ui, s: &mut Settings) {
    let mut browser = s.browser_launch;
    rows_card(ui, |ui| {
        row(
            ui,
            true,
            "Open Roblox through Ruvai from the browser",
            "When you press Play on roblox.com, Ruvai starts the game with your mods and FastFlags. Turning this off gives the link back to whatever handled it before.",
            |ui| {
                if widgets::toggle(ui, &mut browser).changed() {
                    st.browser_msg = crate::pages::tools::register_handler(browser).err().map(|e| format!("Couldn't change the Roblox link handler: {e}"));
                }
            },
        );
        if let Some(m) = &st.browser_msg {
            egui::Frame::new().inner_margin(egui::Margin::symmetric(20, 12)).show(ui, |ui| {
                ui.label(RichText::new(m).size(12.0).color(widgets::pal(ui).mute));
            });
        }
    });
    // register_handler saved browser_launch itself; keep our copy in step.
    s.browser_launch = settings::settings().browser_launch;
    let win = cfg!(windows);
    rows_card(ui, |ui| {
        toggle_row(ui, true, "Multiple Roblox windows", "Run several clients at once. Close any Roblox window that was open before Ruvai started.", &mut s.multi_instance);
        toggle_row(
            ui,
            false,
            "Close Roblox when I leave a game",
            "Instead of dropping you on Roblox's home screen, the window closes and Ruvai comes back to the front.",
            &mut s.close_on_leave,
        );
        toggle_row(ui, false, "Auto-reconnect", "If a client loses connection or gets disconnected, rejoin the same server automatically.", &mut s.auto_reconnect);
        if s.auto_reconnect {
            toggle_row(
                ui,
                false,
                "Smart rejoin",
                "If the server shut down or you were kicked, join a different server of the same game instead. Never rejoins when the account was signed in somewhere else.",
                &mut s.smart_rejoin,
            );
            toggle_row(
                ui,
                false,
                "Rejoin after a crash",
                "Also rejoin when a client closes with an error while in a game. Gives up after 3 rejoins in 10 minutes and notifies you.",
                &mut s.rejoin_on_crash,
            );
        }
        if win {
            toggle_row(ui, false, "Name Roblox windows", "Title each window after its account, so alts are easy to tell apart in the taskbar.", &mut s.rename_windows);
        }
        toggle_row(ui, false, "Close to tray", "Keep Ruvai running in the background when the window is closed.", &mut s.close_to_tray);
    });
}

fn features_card(app: &mut App, ui: &mut Ui, s: &mut Settings) {
    rows_card(ui, |ui| {
        toggle_row(ui, true, "Trading", "Trades, portfolio value and tracked limiteds (under Market › More).", &mut s.features.trading);
        toggle_row(ui, false, "Alt tools & macros", "Multi-launch, launch profiles, server hopping and macros (under Accounts).", &mut s.features.alt_tools);
        toggle_row(ui, false, "Mods & FastFlags", "Custom fonts, cursors, mod packs and engine flags (under Settings).", &mut s.features.mods);
    });
    if s.features.mods && widgets::link(ui, "Open Mods & FastFlags", 12.0).clicked() {
        app.open(app::Route::Flags);
    }
}

fn alerts(ui: &mut Ui, s: &mut Settings) {
    rows_card(ui, |ui| {
        toggle_row(
            ui,
            true,
            "Watch account sign-ins",
            "Every few hours, check that your saved accounts are still signed in and notify you when one gets signed out.",
            &mut s.account_watch,
        );
        row(ui, false, "Break reminder", "A gentle notification after you've been in game for a while, then again every interval.", |ui| {
            widgets::toggle(ui, &mut s.session_timer.enabled);
            if s.session_timer.enabled {
                let labels: Vec<String> = BREAK_MINUTES.iter().map(|m| if *m >= 60 { format!("every {}h", *m as f32 / 60.0) } else { format!("every {m}m") }).collect();
                let refs: Vec<&str> = labels.iter().map(|s| s.as_str()).collect();
                let mut i = BREAK_MINUTES.iter().position(|m| *m == s.session_timer.minutes).unwrap_or(2);
                if widgets::select(ui, "break", &mut i, &refs, 110.0) {
                    s.session_timer.minutes = BREAK_MINUTES[i];
                }
            }
        });
        if s.features.trading {
            toggle_row(ui, false, "Price alerts", "Notify me when an item on my Tracked list gets cheaper, hits my price or comes back on sale.", &mut s.price_alerts);
        }
        toggle_row(
            ui,
            false,
            "Game update alerts",
            "Notify me when a game I pinned or put in a collection updates. Checked every 30 minutes.",
            &mut s.game_update_alerts,
        );
    });
}

fn section_body(app: &mut App, st: &mut State, ui: &mut Ui, s: &mut Settings, ctx: &egui::Context) {
    match st.section {
        0 => {
            layout_card(ui, s);
            theme_card(ui, s);
            if s.layout == "classic" {
                sidebar_card(ui, s);
            }
            rows_card(ui, |ui| {
                row(ui, true, "Interface size", "Makes everything in Ruvai bigger or smaller.", |ui| {
                    let mut pct = (s.ui_scale * 100.0).round() as i32;
                    if ui.add(egui::Slider::new(&mut pct, 75..=175).step_by(5.0).suffix("%")).changed() {
                        s.ui_scale = pct as f32 / 100.0;
                    }
                });
                toggle_row(ui, false, "Interface sounds", "Soft ticks when you hover games, clicks for buttons, and a chime when a game starts.", &mut s.ui_sounds);
                if s.ui_sounds {
                    row(ui, false, "Sound volume", "", |ui| {
                        let mut pct = (s.ui_sound_volume * 100.0).round() as i32;
                        let r = ui.add(egui::Slider::new(&mut pct, 5..=100).step_by(5.0).suffix("%"));
                        if r.changed() {
                            s.ui_sound_volume = pct as f32 / 100.0;
                        }
                        if r.drag_stopped() {
                            crate::sound::play(crate::sound::Cue::Hover);
                        }
                    });
                }
            });
        }
        1 => {
            launching(st, ui, s);
            discord_card(st, ui, s);
        }
        2 => engine_card(app, st, ui, s, ctx),
        3 => {
            notifications_card(ui, s);
            alerts(ui, s);
        }
        4 => backup_card(app, st, ui),
        5 => features_card(app, ui, s),
        _ => about_card(app, ui),
    }
}

/// The displays the game can open on, read at most every 3 s.
fn displays(ctx: &egui::Context) -> Vec<ruvai_droid::window::Monitor> {
    static CACHE: parking_lot::Mutex<Option<(f64, Vec<ruvai_droid::window::Monitor>)>> = parking_lot::Mutex::new(None);
    let now = ctx.input(|i| i.time);
    let mut c = CACHE.lock();
    match &*c {
        Some((at, v)) if now - at < 3.0 => v.clone(),
        _ => {
            let v = ruvai_droid::window::monitors();
            *c = Some((now, v.clone()));
            v
        }
    }
}
