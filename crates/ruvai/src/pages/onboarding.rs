//! First-run setup, like Kuro's onboarding: welcome, sign in, preferences
//! (with the window layout), getting the game engine ready, done.
//! Shown full-window until finished; Settings can run it again.

use crate::app::App;
use crate::icon_codes as ic;
use crate::rt::Task;
use crate::widgets::{self, Variant, btn, btn_ex};
use egui::{RichText, Stroke, Ui, Vec2};
use parking_lot::Mutex;
use ruvai_core::engine::{self, EngineKind, Progress};
use ruvai_core::settings::{self, SETTINGS, STATE};
use std::sync::Arc;

const STEPS: [&str; 5] = ["Welcome", "Account", "Preferences", "Roblox", "Done"];

#[derive(Default)]
pub struct State {
    pub(crate) step: usize,
    install: Option<Task<()>>,
    installed: bool,
    progress: Arc<Mutex<Option<Progress>>>,
    error: Option<String>,
}

fn h1(ui: &mut Ui, text: &str, size: f32) {
    ui.label(RichText::new(text).font(widgets::font_semibold(size)).color(widgets::pal(ui).fg));
}

fn body(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).size(13.0).color(widgets::pal(ui).dim)).wrap());
}

fn big(ui: &mut Ui, v: Variant, icon: Option<&str>, label: &str, enabled: bool) -> egui::Response {
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = Vec2::new(20.0, 10.0);
        btn_ex(ui, v, icon, label, enabled)
    })
    .inner
}

fn pref(ui: &mut Ui, first: bool, title: &str, desc: &str, v: &mut bool) {
    let p = widgets::pal(ui);
    if !first {
        let r = ui.cursor();
        ui.painter().hline(r.left()..=r.left() + ui.available_width(), r.top(), Stroke::new(1.0, p.line));
    }
    egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 12)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.label(widgets::medium(title, 13.0));
                ui.label(RichText::new(desc).size(12.0).color(p.mute));
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                widgets::toggle(ui, v);
            });
        });
    });
}

/// Draw the whole setup flow in `ui` (the area below the title bar).
pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    // Sign-in dialogs live on the Accounts page's state.
    let mut acc = std::mem::take(&mut app.pages.accounts);
    crate::pages::accounts::dialogs(app, &mut acc, &ctx);

    let full = ui.max_rect();
    // Scrolls when a step is taller than the window (Preferences is).
    egui::ScrollArea::vertical().auto_shrink(false).id_salt("onboarding").show(ui, |ui| {
        let w = 480.0f32.min(full.width() - 48.0);
        ui.horizontal(|ui| {
            ui.add_space(((full.width() - w) / 2.0).max(0.0));
            ui.vertical(|ui| {
                ui.set_width(w);
                steps(app, st, &mut acc, &ctx, ui, w, full);
                ui.add_space(48.0);
            });
        });
    });
    app.pages.accounts = acc;
}

fn steps(app: &mut App, st: &mut State, acc: &mut crate::pages::accounts::State, ctx: &egui::Context, ui: &mut Ui, w: f32, full: egui::Rect) {
    let p = widgets::pal(ui);
    // Vertically centre the content a little below the top.
    ui.add_space((full.height() * 0.12).clamp(16.0, 90.0));
    // Progress bars.
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let seg = (w - 6.0 * (STEPS.len() as f32 - 1.0)) / STEPS.len() as f32;
        for i in 0..STEPS.len() {
            let (r, _) = ui.allocate_exact_size(Vec2::new(seg, 2.0), egui::Sense::hover());
            ui.painter().rect_filled(r, 1, if i <= st.step { p.fg } else { p.line_strong });
        }
    });
    ui.add_space(32.0);
    ui.spacing_mut().item_spacing.y = 8.0;

    match st.step {
        0 => {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(56.0), egui::Sense::hover());
            crate::brand::paint_mark(ui.painter(), r, p.fg);
            ui.add_space(20.0);
            h1(ui, "Welcome to Ruvai", 28.0);
            body(
                ui,
                "A clean, fast Roblox launcher. Play with as many accounts as you like, join friends, tweak the game, and keep everything in one window.",
            );
            ui.add_space(28.0);
            if big(ui, Variant::Primary, None, &format!("Get started  {}", ic::ARROW_RIGHT), true).clicked() {
                st.step = 1;
            }
        }
        1 => {
            h1(ui, "Sign in to Roblox", 22.0);
            body(ui, "Quick Login shows a code — approve it on your phone and you're in, no password typed here. You can add more accounts later.");
            if !app.accounts.is_empty() {
                ui.add_space(12.0);
                for a in app.accounts.clone() {
                    egui::Frame::new().stroke(Stroke::new(1.0, p.line)).corner_radius(6).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            widgets::icon(ui, ic::CHECK, 14.0, p.fg);
                            ui.label(widgets::medium(a.label(), 13.0));
                            ui.label(RichText::new(format!("@{}", a.username)).size(13.0).color(p.mute));
                        });
                    });
                }
            }
            ui.add_space(16.0);
            let has = !app.accounts.is_empty();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if big(ui, if has { Variant::Secondary } else { Variant::Primary }, Some(ic::QR_CODE), if has { "Add another" } else { "Quick Login" }, true).clicked() {
                    acc.start_quick(ctx);
                }
                if big(ui, Variant::Secondary, Some(ic::KEY_ROUND), "Use a cookie", true).clicked() {
                    acc.open_cookie();
                }
            });
            if let Some((err, m)) = acc.message() {
                ui.add_space(8.0);
                widgets::notice(ui, m, err);
            }
            if ruvai_core::backup::kuro_data_dir().is_some() || !has {
                ui.add_space(8.0);
                if widgets::link(ui, "Coming from Kuro? Restore a backup instead", 12.0).clicked() {
                    st.step = 4;
                    finish(app, st);
                    app.open(crate::app::Route::Settings);
                }
            }
            ui.add_space(28.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                if big(ui, Variant::Primary, None, &format!("Continue  {}", ic::ARROW_RIGHT), has).clicked() {
                    st.step = 2;
                }
                if !has && widgets::link(ui, "Skip for now", 12.0).clicked() {
                    st.step = 2;
                }
            });
        }
        2 => {
            let mut s = settings::settings();
            let before = s.clone();
            h1(ui, "How should Ruvai behave?", 22.0);
            body(ui, "You can change all of this later in Settings.");
            ui.add_space(8.0);
            ui.label(widgets::medium("Window", 13.0));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (id, label) in [("rail", "Compact"), ("rail-labels", "With labels"), ("zen", "Zen"), ("classic", "Classic")] {
                    if widgets::pill(ui, label, None, s.layout == id).clicked() {
                        s.layout = id.into();
                    }
                }
            });
            ui.label(RichText::new("Compact has a slim icon rail; Zen floats the page over a colour gradient; Classic lists every page in a sidebar.").size(12.0).color(p.mute));
            ui.add_space(4.0);
            pref(ui, true, "Update Roblox automatically", "Download new versions in the background.", &mut s.auto_update);
            pref(ui, false, "Multiple Roblox windows", "Play on several accounts at the same time.", &mut s.multi_instance);
            pref(ui, false, "Close Roblox when I leave a game", "Come straight back to Ruvai instead of Roblox's menu.", &mut s.close_on_leave);
            pref(ui, false, "Auto-reconnect", "Rejoin the same server if you get disconnected.", &mut s.auto_reconnect);
            ui.add_space(14.0);
            ui.label(widgets::medium("Show in Ruvai", 13.0));
            ui.label(RichText::new("Extra tools stay hidden unless you want them. Turn them on any time in Settings › Features.").size(12.0).color(p.mute));
            pref(ui, true, "Trading", "Trades, portfolio value and tracked limiteds.", &mut s.features.trading);
            pref(ui, false, "Alt tools & macros", "Multi-launch, launch profiles, server hopping and macros.", &mut s.features.alt_tools);
            pref(ui, false, "Mods & FastFlags", "Custom fonts, cursors, mod packs and engine flags.", &mut s.features.mods);
            if s != before {
                SETTINGS.set(s);
            }
            ui.add_space(20.0);
            if big(ui, Variant::Primary, None, &format!("Continue  {}", ic::ARROW_RIGHT), true).clicked() {
                st.step = 3;
            }
        }
        3 => engine_step(st, ui, ctx),
        _ => {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(40.0), egui::Sense::hover());
            crate::brand::paint_mark(ui.painter(), r, p.fg);
            ui.add_space(20.0);
            h1(ui, "You're all set", 22.0);
            body(
                ui,
                "Paste a game link into the bar at the top or press play on any game. Your last game is waiting on Home. Click your picture in the corner to switch accounts or launch several at once.",
            );
            ui.add_space(28.0);
            if big(ui, Variant::Primary, None, &format!("Open Ruvai  {}", ic::ARROW_RIGHT), true).clicked() {
                finish(app, st);
            }
        }
    }
}

/// One of two choices side by side. True when clicked.
fn choice(ui: &mut Ui, width: f32, selected: bool, enabled: bool, icon: &str, title: &str, desc: &str) -> bool {
    let p = widgets::pal(ui);
    let r = egui::Frame::new()
        .fill(if selected { p.raise } else { egui::Color32::TRANSPARENT })
        .stroke(Stroke::new(1.0, if selected { p.fg } else { p.line }))
        .corner_radius(8)
        .inner_margin(14)
        .show(ui, |ui| {
            ui.set_width(width - 30.0);
            ui.set_min_height(92.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.horizontal(|ui| {
                    widgets::icon(ui, icon, 15.0, if selected { p.fg } else { p.dim });
                    ui.label(widgets::medium(title, 13.0));
                });
                ui.add(egui::Label::new(RichText::new(desc).size(12.0).color(p.mute)).wrap().selectable(false));
            });
        })
        .response;
    let r = ui.interact(r.rect, ui.scope_id().with(title), if enabled { egui::Sense::click() } else { egui::Sense::hover() });
    if enabled && r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, enabled, selected, title));
    r.clicked()
}

/// Low-end or high-end computer, which picks the engine. Only where there's
/// more than one to pick from.
fn pc_step(st: &mut State, ui: &mut Ui, kind: EngineKind, running: bool) {
    if !EngineKind::available().contains(&EngineKind::MacOnLinux) {
        return;
    }
    h1(ui, "What kind of PC do you have?", 22.0);
    body(ui, "This picks which version of Roblox to run. You can switch any time in Settings.");
    ui.add_space(8.0);
    let mut pick = kind;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let w = (ui.available_width() - 10.0) / 2.0;
        if choice(ui, w, kind == EngineKind::Droid, !running, ic::CPU, "Low-end PC", "Roblox's Android version. Lightest to run, and can see far on the lowest graphics.") {
            pick = EngineKind::Droid;
        }
        if choice(ui, w, kind == EngineKind::MacOnLinux, !running, ic::SPARKLES, "High-end PC", "Roblox's Mac version. The full desktop game with better graphics; needs a stronger graphics card.") {
            pick = EngineKind::MacOnLinux;
        }
    });
    if pick != kind {
        SETTINGS.update(|s| s.engine = pick.id().into());
        st.installed = false;
        st.error = None;
        *st.progress.lock() = None;
    }
    ui.add_space(20.0);
}

fn finish(app: &mut App, _st: &mut State) {
    STATE.update(|s| s.onboarded = true);
    app.onboarding = None;
    app.refresh_accounts();
}

fn engine_step(st: &mut State, ui: &mut Ui, ctx: &egui::Context) {
    let p = widgets::pal(ui);
    let kind = EngineKind::current();
    if let Some(t) = &mut st.install {
        if let Some(r) = t.take() {
            st.install = None;
            match r {
                Ok(()) => st.installed = true,
                Err(e) => st.error = Some(e),
            }
        }
    }
    let running = st.install.is_some();
    pc_step(st, ui, kind, running);
    let kind = EngineKind::current();
    // Ruvai Droid's copy of Roblox, when it's already there.
    let droid_version = (kind == EngineKind::Droid).then(engine::roblox_apk::installed).flatten().map(|i| i.version);
    if kind == EngineKind::Droid {
        h1(ui, "Download Roblox", 22.0);
        body(
            ui,
            "Ruvai runs Roblox's Android app with its own runtime. It downloads the app (about 240 MB) from the APKPure mirror, checks it's signed by Roblox, and keeps it up to date in the background. If Sober already downloaded Roblox here, Ruvai copies that instead.",
        );
    } else {
        h1(ui, "Download Roblox", 22.0);
        body(ui, "Ruvai keeps its own copy of the Roblox player (about 200 MB). It doesn't touch any Roblox you already have installed.");
    }
    ui.add_space(20.0);
    let ready = st.installed || droid_version.is_some();
    if ready {
        ui.horizontal(|ui| {
            widgets::icon(ui, ic::CHECK, 15.0, p.fg);
            let text = match &droid_version {
                Some(v) => format!("Roblox {v} is ready."),
                None => "Roblox is ready.".into(),
            };
            ui.label(RichText::new(text).size(13.0));
        });
    } else if running {
        let pr = st.progress.lock().clone();
        let (msg, frac) = match &pr {
            Some(p) if p.total > 1 => (p.message.clone(), p.done as f32 / p.total as f32),
            Some(p) => (p.message.clone(), 0.05),
            None => ("Starting…".into(), 0.03),
        };
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(13.0).color(p.dim));
            ui.label(RichText::new(if msg.is_empty() { "Working…".into() } else { msg }).size(12.0).color(p.dim));
            if frac > 0.05 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new(format!("{}%", (frac * 100.0).round())).size(12.0).color(p.dim));
                });
            }
        });
        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 4.0), egui::Sense::hover());
        ui.painter().rect_filled(r, 2, p.line);
        ui.painter().rect_filled(egui::Rect::from_min_size(r.min, Vec2::new(r.width() * frac.clamp(0.0, 1.0), 4.0)), 2, p.hi);
        ctx.request_repaint_after(std::time::Duration::from_millis(200));
    } else {
        if big(ui, Variant::Primary, Some(ic::DOWNLOAD), "Download now", true).clicked() {
            st.error = None;
            let slot = st.progress.clone();
            let c2 = ctx.clone();
            let progress: engine::ProgressFn = Arc::new(move |p: Progress| {
                *slot.lock() = Some(p);
                c2.request_repaint();
            });
            st.install = Some(Task::spawn(ctx, async move { engine::prepare(kind, None, &progress).await.map(|_| ()) }));
        }
    }
    if let Some(e) = &st.error {
        ui.add_space(8.0);
        widgets::notice(ui, e.clone(), true);
    }
    ui.add_space(28.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        if big(ui, Variant::Primary, None, &format!("Continue  {}", ic::ARROW_RIGHT), !running).clicked() {
            st.step = 4;
        }
        if !ready && !running {
            let note = if st.error.is_some() { "You can retry from Settings." } else { "Or it's set up on your first launch." };
            ui.label(RichText::new(note).size(12.0).color(p.mute));
        }
    });
    let _ = btn;
}
