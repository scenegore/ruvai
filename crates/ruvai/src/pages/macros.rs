//! Macros, like Kuro's: hotkey sequences of key presses, clicks and waits.
//! Kuro runs them on Windows only; Ruvai keeps them (and their backups)
//! editable everywhere but only runs them on Windows.

use crate::app::App;
use crate::icon_codes as ic;
use crate::widgets::{self, Variant, btn, btn_ex, card};
use egui::{RichText, Ui};
use ruvai_core::settings::{self, Macro, MacroStep, SETTINGS};

#[derive(Default)]
pub struct State {
    capturing: Option<String>,
}

/// Turn a key press into an accelerator such as "Ctrl+Shift+F6".
fn accelerator(ui: &Ui) -> Option<String> {
    ui.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::Key { key, pressed: true, modifiers, .. } => {
                let name = match key {
                    egui::Key::Space => "Space".to_string(),
                    egui::Key::ArrowUp => "Up".into(),
                    egui::Key::ArrowDown => "Down".into(),
                    egui::Key::ArrowLeft => "Left".into(),
                    egui::Key::ArrowRight => "Right".into(),
                    k => k.name().to_uppercase(),
                };
                let mut parts = vec![];
                if modifiers.ctrl {
                    parts.push("Ctrl".to_string());
                }
                if modifiers.alt {
                    parts.push("Alt".into());
                }
                if modifiers.shift {
                    parts.push("Shift".into());
                }
                parts.push(name);
                Some(parts.join("+"))
            }
            _ => None,
        })
    })
}

fn num_input(ui: &mut Ui, v: &mut u64, w: f32) {
    let mut s = v.to_string();
    if widgets::input(ui, &mut s, "", w).changed() {
        *v = s.chars().filter(|c| c.is_ascii_digit()).collect::<String>().parse().unwrap_or(0);
    }
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let win = cfg!(windows);
    let mut macros = settings::settings().macros;
    let before = macros.clone();
    let mut add = false;
    widgets::page_header(ui, "Macros", Some("Hotkey sequences that only run while a Roblox window from Ruvai is focused."), |ui| {
        add = btn(ui, Variant::Primary, Some(ic::PLUS), "New macro").clicked();
    });
    if add {
        macros.push(Macro { enabled: false, hotkey: String::new(), steps: vec![MacroStep::Key { key: "E".into(), hold_ms: 60 }], ..Default::default() });
    }
    widgets::notice(
        ui,
        if win {
            "Some experiences forbid macros or auto-clickers — check a game's rules before turning one on. Press the hotkey again to stop."
        } else {
            "Macros run on Windows only for now. You can still set them up here; they're kept in your backups."
        },
        false,
    );
    ui.add_space(16.0);
    if macros.is_empty() {
        ui.label(RichText::new("No macros yet.").size(13.0).color(p.mute));
    }
    let mut delete = None;
    for m in macros.iter_mut() {
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                widgets::input(ui, &mut m.name, "Name", 192.0);
                // Hotkey: click the box, then press keys.
                let capturing = st.capturing.as_ref() == Some(&m.id);
                let label = if capturing { "Press keys…".to_string() } else if m.hotkey.is_empty() { "Click, then press keys".into() } else { m.hotkey.clone() };
                let r = ui.add_sized([160.0, 32.0], egui::Button::new(RichText::new(label).size(12.5).color(if m.hotkey.is_empty() || capturing { p.mute } else { p.fg })).fill(p.ink).stroke(egui::Stroke::new(1.0, if capturing { p.fg } else { p.line_strong })).corner_radius(6));
                if r.clicked() {
                    st.capturing = Some(m.id.clone());
                }
                if capturing {
                    if let Some(acc) = accelerator(ui) {
                        if acc != "ESCAPE" {
                            m.hotkey = acc;
                        }
                        st.capturing = None;
                    }
                    if r.clicked_elsewhere() {
                        st.capturing = None;
                    }
                }
                ui.label(RichText::new("Repeat").size(12.0).color(p.mute));
                let mut rep = m.repeat as u64;
                num_input(ui, &mut rep, 64.0);
                m.repeat = rep as u32;
                if m.repeat == 0 {
                    ui.label(RichText::new("(until stopped)").size(12.0).color(p.mute));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if btn(ui, Variant::Ghost, Some(ic::TRASH2), "").on_hover_text("Delete macro").clicked() {
                        delete = Some((m.id.clone(), m.name.clone()));
                    }
                    let mut on = m.enabled;
                    if widgets::toggle(ui, &mut on).changed() {
                        m.enabled = on && !m.hotkey.is_empty();
                    }
                });
            });
            ui.add_space(12.0);
            let mut remove = None;
            for (i, s) in m.steps.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let t = |s: &str| RichText::new(s).size(12.0);
                    match s {
                        MacroStep::Key { key, hold_ms } => {
                            widgets::icon(ui, ic::KEYBOARD, 13.0, p.mute);
                            ui.label(t("Press"));
                            widgets::input(ui, key, "Key", 96.0);
                            ui.label(t("for"));
                            num_input(ui, hold_ms, 80.0);
                            ui.label(t("ms"));
                        }
                        MacroStep::Click { button } => {
                            widgets::icon(ui, ic::MOUSE_POINTER_CLICK, 13.0, p.mute);
                            let mut idx = if button == "right" { 1 } else { 0 };
                            if widgets::select(ui, &format!("btn-{}-{i}", m.id), &mut idx, &["Left click", "Right click"], 120.0) {
                                *button = if idx == 1 { "right".into() } else { "left".into() };
                            }
                        }
                        MacroStep::Wait { ms } => {
                            widgets::icon(ui, ic::TIMER, 13.0, p.mute);
                            ui.label(t("Wait"));
                            num_input(ui, ms, 96.0);
                            ui.label(t("ms"));
                        }
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if widgets::small_icon(ui, ic::TRASH2, 13.0, "Remove step").clicked() {
                            remove = Some(i);
                        }
                    });
                });
            }
            if let Some(i) = remove {
                m.steps.remove(i);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if btn(ui, Variant::Ghost, None, "+ Key").clicked() {
                    m.steps.push(MacroStep::Key { key: "E".into(), hold_ms: 60 });
                }
                if btn(ui, Variant::Ghost, None, "+ Click").clicked() {
                    m.steps.push(MacroStep::Click { button: "left".into() });
                }
                if btn(ui, Variant::Ghost, None, "+ Wait").clicked() {
                    m.steps.push(MacroStep::Wait { ms: 500 });
                }
            });
        });
        ui.add_space(16.0);
    }
    if macros != before {
        SETTINGS.update(|s| s.macros = macros.clone());
    }
    if let Some((id, name)) = delete {
        app.ask(format!("Delete {name}?"), move |_| {
            SETTINGS.update(|s| s.macros.retain(|m| m.id != id));
        });
    }
    let _ = btn_ex;
}
