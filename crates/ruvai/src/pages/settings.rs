//! Settings, laid out like Kuro's: theme, sidebar, backup, browser links,
//! notifications, gameplay options, Discord, the game engine and About.

use crate::app::{self, App};
use crate::icon_codes as ic;
use crate::rt::{Remote, Task};
use crate::widgets::{self, Variant, btn, btn_ex, card, medium};
use egui::{Color32, Rect, RichText, Stroke, Ui, Vec2};
use ruvai_core::engine::{EngineKind, no_progress, sober};
use ruvai_core::settings::{self, SETTINGS, Settings};
use std::path::PathBuf;

const ACCENTS: [&str; 7] = ["#7ee0ff", "#ff8ad8", "#ffd166", "#9dff6e", "#ff7a59", "#b59cff", "#5effc2"];
const BREAK_MINUTES: [u32; 6] = [30, 45, 60, 90, 120, 180];

#[derive(Default)]
pub struct State {
    sober: Remote<sober::SoberStatus>,
    installing: Option<Task<()>>,
    client_id: Option<String>,
    discord_open: bool,
    browser_msg: Option<String>,
    backup: Backup,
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
                ui.label(medium(title, 13.0));
                ui.add(egui::Label::new(RichText::new(desc).size(12.0).color(p.mute)).wrap());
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
    st.sober.poll();
    if let Some(t) = &mut st.installing {
        if let Some(r) = t.take() {
            st.installing = None;
            match r {
                Ok(()) => app.toast("success", "Sober installed", ""),
                Err(e) => app.toast("error", "Sober install failed", e),
            }
            st.sober.load(&ctx, async { Ok(sober::status().await) });
        }
    }
    widgets::page_header(ui, "Settings", None, |_| {});
    let before = settings::settings();
    let mut s = before.clone();

    layout_card(ui, &mut s);
    theme_card(ui, &mut s);
    if s.layout == "classic" {
        sidebar_card(ui, &mut s);
    }
    backup_card(app, st, ui);

    // Browser links + UI size.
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
        row(ui, false, "Interface size", "Makes everything in Ruvai bigger or smaller.", |ui| {
            let mut pct = (s.ui_scale * 100.0).round() as i32;
            if ui.add(egui::Slider::new(&mut pct, 75..=175).step_by(5.0).suffix("%")).changed() {
                s.ui_scale = pct as f32 / 100.0;
            }
        });
    });
    // register_handler saved browser_launch itself; keep our copy in step.
    s.browser_launch = settings::settings().browser_launch;

    notifications_card(ui, &mut s);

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
        toggle_row(
            ui,
            false,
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
        toggle_row(ui, false, "Price alerts", "Notify me when an item on my Tracked list gets cheaper, hits my price or comes back on sale.", &mut s.price_alerts);
        toggle_row(
            ui,
            false,
            "Game update alerts",
            "Notify me when a game I pinned or put in a collection updates. Checked every 30 minutes.",
            &mut s.game_update_alerts,
        );
        if win {
            toggle_row(ui, false, "Name Roblox windows", "Title each window after its account, so alts are easy to tell apart in the taskbar.", &mut s.rename_windows);
        }
        toggle_row(ui, false, "Close to tray", "Keep Ruvai running in the background when the window is closed.", &mut s.close_to_tray);
    });

    discord_card(st, ui, &mut s);
    engine_card(app, st, ui, &mut s, &ctx);
    about_card(app, ui);

    if s != before {
        SETTINGS.set(s);
    }
}

/// Pick the window layout. Each option has a small drawing of itself.
fn layout_card(ui: &mut Ui, s: &mut Settings) {
    let p = widgets::pal(ui);
    const OPTIONS: [(&str, &str, &str); 3] = [
        ("rail", "Compact", "Icon rail, five hubs with tabs. Smallest window."),
        ("rail-labels", "Compact with labels", "The same hubs with their names beside the icons."),
        ("classic", "Classic", "The full sidebar with every page listed."),
    ];
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(medium("Layout", 13.0));
        ui.label(RichText::new("Ctrl+B switches labels (or collapses the classic sidebar). The window resizes to suit when you switch to or from Classic.").size(12.0).color(p.mute));
        ui.add_space(12.0);
        let w = (ui.available_width() - 16.0) / 3.0;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for (id, name, desc) in OPTIONS {
                let on = s.layout == id;
                let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 162.0), egui::Sense::click());
                let stroke = if on { p.fg } else if resp.hovered() { p.line_strong } else { p.line };
                ui.painter().rect_stroke(r, 8, Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
                // Drawing: window, rail/sidebar, tabs, content blocks, account bar.
                let pic = Rect::from_min_size(r.min + Vec2::new(10.0, 10.0), Vec2::new(r.width() - 20.0, 82.0));
                ui.painter().rect(pic, 5, p.ink, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
                let side = match id {
                    "rail" => 12.0,
                    "rail-labels" => 30.0,
                    _ => 38.0,
                };
                let sb = Rect::from_min_max(pic.min + Vec2::splat(1.0), egui::pos2(pic.left() + side, pic.bottom() - 1.0));
                ui.painter().rect_filled(sb, 4, p.raise);
                let rows = if id == "classic" { 10 } else { 4 };
                for i in 0..rows {
                    let y = sb.top() + 6.0 + i as f32 * if id == "classic" { 7.0 } else { 10.0 };
                    let c = if i == 0 { p.fg } else { p.mute.gamma_multiply(0.6) };
                    ui.painter().circle_filled(egui::pos2(sb.left() + 6.0, y), 2.0, c);
                    if id != "rail" {
                        ui.painter().hline(sb.left() + 11.0..=sb.right() - 4.0, y, Stroke::new(1.5, c));
                    }
                }
                let body = Rect::from_min_max(egui::pos2(sb.right() + 6.0, pic.top() + 6.0), pic.max - Vec2::new(6.0, 6.0));
                let mut y = body.top();
                if id != "classic" {
                    for t in 0..4 {
                        let x = body.left() + t as f32 * 14.0;
                        ui.painter().hline(x..=x + 10.0, y + 2.0, Stroke::new(1.5, if t == 0 { p.fg } else { p.mute.gamma_multiply(0.6) }));
                    }
                    y += 8.0;
                }
                let bottom = if id != "classic" && s.account_bar { body.bottom() - 10.0 } else { body.bottom() };
                let tile_w = (body.width() - 12.0) / 4.0;
                for i in 0..4 {
                    let tr = Rect::from_min_size(egui::pos2(body.left() + i as f32 * (tile_w + 4.0), y), Vec2::new(tile_w, (bottom - y - 4.0).min(28.0)));
                    ui.painter().rect_filled(tr, 3, p.hover);
                }
                if id != "classic" && s.account_bar {
                    for i in 0..3 {
                        ui.painter().circle_filled(egui::pos2(body.left() + 4.0 + i as f32 * 12.0, body.bottom() - 3.0), 3.0, if i == 0 { p.fg } else { p.mute });
                    }
                }
                let ty = pic.bottom() + 12.0;
                ui.painter().text(egui::pos2(r.left() + 12.0, ty), egui::Align2::LEFT_TOP, name, widgets::font_medium(13.0), p.fg);
                let g = ui.painter().layout(desc.into(), widgets::font(11.0), p.mute, r.width() - 24.0);
                ui.painter().galley(egui::pos2(r.left() + 12.0, ty + 18.0), g, p.mute);
                if on {
                    ui.painter().circle_filled(egui::pos2(r.right() - 16.0, pic.bottom() + 20.0), 7.0, p.fg);
                    ui.painter().text(egui::pos2(r.right() - 16.0, pic.bottom() + 20.0), egui::Align2::CENTER_CENTER, ic::CHECK, widgets::font_icon(9.0), p.ink);
                }
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    s.layout = id.into();
                }
            }
        });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(medium("Account bar", 13.0));
                ui.label(RichText::new("Your accounts along the bottom. Click to switch; Ctrl-click several and Play launches them all.").size(12.0).color(p.mute));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                widgets::toggle(ui, &mut s.account_bar);
            });
        });
    });
    ui.add_space(16.0);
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
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Glass / Legacy segmented pill.
                egui::Frame::new().fill(p.raise).stroke(Stroke::new(1.0, p.line)).corner_radius(99).inner_margin(2).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for (on, label, tip) in [(false, "Legacy", "The original flat look"), (true, "Glass", "Frosted panels over a soft glow in your theme colour")] {
                        let sel = s.glass == on;
                        let g = ui.painter().layout_no_wrap(label.into(), widgets::font_medium(11.0), Color32::PLACEHOLDER);
                        let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 24.0, 24.0), egui::Sense::click());
                        if sel {
                            ui.painter().rect_filled(r, 99, p.fg);
                        }
                        let c = if sel { p.ink } else if resp.hovered() { p.fg } else { p.dim };
                        ui.painter().galley(r.center() - g.size() / 2.0, g, c);
                        if resp.on_hover_text(tip).clicked() {
                            s.glass = on;
                        }
                    }
                });
                ui.label(RichText::new("Style").size(12.0).color(p.dim));
            });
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
        let uses_sober = current == EngineKind::Sober;
        if uses_sober {
            st.sober.ensure(ctx, || async { Ok(sober::status().await) });
            let text = match &st.sober.data {
                Some(sober::SoberStatus::Installed { version }) => format!("Runs through Sober · installed: {version}"),
                Some(sober::SoberStatus::NotInstalled) => "Runs through Sober · not installed".into(),
                Some(sober::SoberStatus::NoFlatpak) => "Flatpak isn't available, so Sober can't run. Install flatpak from your distribution first.".into(),
                None => "Checking Sober…".into(),
            };
            ui.label(RichText::new(text).size(12.0).color(p.mute));
        } else {
            ui.label(RichText::new(format!("Runs through {}.", current.label())).size(12.0).color(p.mute));
        }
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
            if uses_sober && matches!(st.sober.data, Some(sober::SoberStatus::NotInstalled)) {
                if btn_ex(ui, Variant::Primary, Some(ic::DOWNLOAD), "Install Sober from Flathub", st.installing.is_none()).clicked() {
                    st.installing = Some(Task::spawn(ctx, async { sober::install(&no_progress()).await }));
                }
                if st.installing.is_some() {
                    ui.spinner();
                }
            }
        });
        if current == EngineKind::Droid {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("The native runtime is a research preview and can't run games yet.").size(12.0).color(p.mute));
                if widgets::link(ui, "Open Droid", 12.0).clicked() {
                    app.open(app::Route::Droid);
                }
            });
        }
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
    rows_card(ui, |ui| {
        toggle_row(
            ui,
            true,
            "Update Roblox automatically",
            "Download new Roblox versions in the background and before every launch. Off: keep using the installed version.",
            &mut s.auto_update,
        );
        toggle_row(
            ui,
            false,
            "Warm start",
            "Keeps Roblox's files cached and a sign-in ready when you hover Play, so joins start faster. No Roblox process runs in the background.",
            &mut s.warm_start,
        );
        if current == EngineKind::Sober {
            toggle_row(
                ui,
                false,
                "Separate Sober data per account",
                "Needed to run several accounts at once. Game files are shared through hard links, so this takes little disk space.",
                &mut s.sober_isolate_profiles,
            );
            toggle_row(ui, false, "Private session bus per window", "Stops a second Sober window from handing its launch to the first one.", &mut s.sober_private_bus);
            toggle_row(ui, false, "Use OpenGL instead of Vulkan", "Try this if Roblox shows a black screen.", &mut s.sober_use_opengl);
        }
    });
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
                if btn(ui, Variant::Ghost, None, "Run setup again").clicked() {
                    app.start_onboarding();
                }
                if btn(ui, Variant::Secondary, Some(ic::FOLDER_OPEN), "Open data folder").clicked() {
                    let _ = open::that(ruvai_core::paths::root());
                }
                if ruvai_core::paths::in_flatpak() {
                    ui.label(RichText::new("Updates come through Flatpak.").size(12.0).color(p.mute));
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
