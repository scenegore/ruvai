use crate::app::App;
use crate::widgets::{self, card, muted, section, small};
use egui::{RichText, Ui};
use ruvai_core::settings::{self, SETTINGS, flag_value_text, parse_flag_value};

#[derive(Default)]
pub struct State {
    filter: String,
    new_name: String,
    new_value: String,
    import_text: String,
    message: Option<String>,
}

/// Commonly used flags, offered as one-click presets.
const PRESETS: &[(&str, &str, &str)] = &[
    ("Uncap FPS", "DFIntTaskSchedulerTargetFps", "9999"),
    ("Disable telemetry", "FFlagDebugDisableTelemetryEphemeralCounter", "true"),
    ("Show FPS counter", "FFlagDebugDisplayFPS", "true"),
    ("Low graphics quality", "DFIntDebugFRMQualityLevelOverride", "1"),
    ("Disable post-processing", "FFlagDisablePostFx", "true"),
    ("Force Vulkan (Windows)", "FFlagDebugGraphicsPreferVulkan", "true"),
    ("Force D3D11 (Windows)", "FFlagDebugGraphicsPreferD3D11", "true"),
    ("Pixelated textures (low)", "DFIntTextureQualityOverride", "0"),
    ("Disable shadows", "FIntRenderShadowIntensity", "0"),
    ("Grey sky", "FFlagDebugSkyGray", "true"),
];

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    widgets::heading(ui, "FastFlags");
    let mut s = settings::settings();
    small(ui, "Flags are written before every launch: ClientAppSettings.json on Windows/macOS, Sober's config.json on Linux. Roblox only honours flags on its allowlist; others are ignored.");

    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label("FPS cap");
            let mut fps = s.fps_cap;
            let r = ui.add(egui::DragValue::new(&mut fps).range(0..=1000).suffix(" fps"));
            small(ui, "0 = Roblox default (60). Sets DFIntTaskSchedulerTargetFps.");
            if r.changed() {
                SETTINGS.update(|x| x.fps_cap = fps);
            }
        });
        ui.horizontal(|ui| {
            ui.label("Channel");
            let mut ch = s.channel.clone();
            if ui.add(egui::TextEdit::singleline(&mut ch).desired_width(120.0)).lost_focus() && ch != s.channel {
                SETTINGS.update(|x| x.channel = if ch.trim().is_empty() { "LIVE".into() } else { ch.trim().to_string() });
            }
            small(ui, "LIVE unless you're on a Roblox beta channel (Windows/macOS only).");
        });
    });

    section(ui, "Presets");
    ui.horizontal_wrapped(|ui| {
        for (label, name, value) in PRESETS {
            let on = s.fast_flags.get(*name).map(flag_value_text).as_deref() == Some(*value);
            if ui.selectable_label(on, *label).on_hover_text(format!("{name} = {value}")).clicked() {
                SETTINGS.update(|x| {
                    if on {
                        x.fast_flags.remove(*name);
                    } else {
                        x.fast_flags.insert(name.to_string(), parse_flag_value(value));
                    }
                });
            }
        }
    });

    section(ui, &format!("Your flags ({})", s.fast_flags.len()));
    ui.horizontal(|ui| {
        ui.add(egui::TextEdit::singleline(&mut st.new_name).hint_text("FFlagName").desired_width(280.0));
        ui.add(egui::TextEdit::singleline(&mut st.new_value).hint_text("value").desired_width(120.0));
        if ui.add_enabled(!st.new_name.trim().is_empty(), egui::Button::new("Add")).clicked() {
            let (n, v) = (st.new_name.trim().to_string(), parse_flag_value(st.new_value.trim()));
            SETTINGS.update(|x| {
                x.fast_flags.insert(n, v);
            });
            st.new_name.clear();
            st.new_value.clear();
        }
        ui.separator();
        ui.add(egui::TextEdit::singleline(&mut st.filter).hint_text("Filter").desired_width(160.0));
    });
    let f = st.filter.to_lowercase();
    let mut remove = None;
    let mut change = None;
    egui::Grid::new("flags").striped(true).num_columns(3).show(ui, |ui| {
        for (name, value) in &s.fast_flags {
            if !f.is_empty() && !name.to_lowercase().contains(&f) {
                continue;
            }
            ui.label(RichText::new(name).monospace());
            let mut text = flag_value_text(value);
            if ui.add(egui::TextEdit::singleline(&mut text).desired_width(160.0)).changed() {
                change = Some((name.clone(), text));
            }
            if ui.small_button("✕").clicked() {
                remove = Some(name.clone());
            }
            ui.end_row();
        }
    });
    if let Some((n, t)) = change {
        let v = parse_flag_value(&t);
        SETTINGS.update(|x| {
            x.fast_flags.insert(n, v);
        });
    }
    if let Some(n) = remove {
        SETTINGS.update(|x| {
            x.fast_flags.remove(&n);
        });
    }
    s = settings::settings();
    ui.horizontal(|ui| {
        if ui.button("Copy as JSON").clicked() {
            ui.ctx().copy_text(serde_json::to_string_pretty(&s.fast_flags).unwrap_or_default());
            app.toast("success", "Copied", "Flags JSON is on the clipboard");
        }
        if !s.fast_flags.is_empty() && ui.button("Clear all").clicked() {
            SETTINGS.update(|x| x.fast_flags.clear());
        }
    });

    section(ui, "Import");
    card(ui, |ui| {
        ui.add(egui::TextEdit::multiline(&mut st.import_text).hint_text("Paste a flags JSON object").desired_rows(4).desired_width(f32::INFINITY).code_editor());
        ui.horizontal(|ui| {
            if ui.button("Import pasted JSON").clicked() {
                st.message = Some(match serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(st.import_text.trim()) {
                    Ok(m) => {
                        let n = m.len();
                        SETTINGS.update(|x| x.fast_flags.extend(m));
                        st.import_text.clear();
                        format!("Imported {n} flags.")
                    }
                    Err(e) => format!("That isn't a JSON object: {e}"),
                });
            }
            if ui.button("Import file…").clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file() {
                    st.message = Some(match ruvai_core::backup::import_flags_file(&p) {
                        Ok(n) => format!("Imported {n} flags."),
                        Err(e) => e.to_string(),
                    });
                }
            }
            for (name, path) in ruvai_core::backup::strap_sources() {
                if ui.button(format!("Import from {name}")).clicked() {
                    st.message = Some(match ruvai_core::backup::import_flags_file(&path) {
                        Ok(n) => format!("Imported {n} flags from {name}."),
                        Err(e) => e.to_string(),
                    });
                }
            }
        });
        if let Some(m) = &st.message {
            muted(ui, m);
        }
    });
}
