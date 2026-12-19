use crate::app::App;
use crate::widgets::{self, card, muted, section, small};
use egui::{RichText, Ui};
use ruvai_core::engine::mods;
use ruvai_core::paths;
use ruvai_core::settings::{self, SETTINGS};

#[derive(Default)]
pub struct State {
    cursors: Option<Vec<String>>,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    widgets::heading(ui, "Mods");
    let s = settings::settings();
    small(ui, "Mods apply at the next launch. On Linux they go into Sober's asset overlay (per account), on Windows/macOS into the Roblox install; originals are kept and restored when you turn a mod off.");

    section(ui, "Presets");
    card(ui, |ui| {
        let mut m = s.mods.clone();
        let mut changed = false;
        changed |= ui.checkbox(&mut m.old_sounds, "Old death sound (\"oof\")").changed();
        changed |= ui.checkbox(&mut m.old_avatar_background, "Old avatar editor background").changed();
        changed |= ui.checkbox(&mut m.mute_landing_sound, "Mute the landing sound").changed();
        let cursors = st.cursors.get_or_insert_with(mods::cursor_presets).clone();
        ui.horizontal(|ui| {
            ui.label("Cursor");
            egui::ComboBox::from_id_salt("cursor").selected_text(m.cursor.clone().unwrap_or_else(|| "Default".into())).show_ui(ui, |ui| {
                changed |= ui.selectable_value(&mut m.cursor, None, "Default").changed();
                for c in &cursors {
                    changed |= ui.selectable_value(&mut m.cursor, Some(c.clone()), c).changed();
                }
            });
        });
        ui.horizontal(|ui| {
            ui.label("Font");
            let has_font = paths::custom_font().exists();
            muted(ui, if has_font { m.custom_font.clone().unwrap_or_else(|| "custom font".into()) } else { "Roblox default".into() });
            if ui.button("Choose font…").clicked() {
                if let Some(p) = rfd::FileDialog::new().add_filter("Font", &["ttf", "otf"]).pick_file() {
                    match std::fs::copy(&p, paths::custom_font()) {
                        Ok(_) => {
                            m.custom_font = p.file_name().map(|n| n.to_string_lossy().into_owned());
                            changed = true;
                        }
                        Err(e) => app.toast("error", "Couldn't copy font", e.to_string()),
                    }
                }
            }
            if has_font && ui.button("Reset").clicked() {
                let _ = std::fs::remove_file(paths::custom_font());
                m.custom_font = None;
                changed = true;
            }
        });
        if changed {
            SETTINGS.update(|x| x.mods = m);
        }
    });

    section(ui, "Icon recolour");
    card(ui, |ui| {
        let mut g = s.mod_generator.clone();
        let mut changed = ui.checkbox(&mut g.enabled, "Recolour Roblox's in-game icons").changed();
        ui.add_enabled_ui(g.enabled, |ui| {
            ui.horizontal(|ui| {
                changed |= ui.radio_value(&mut g.mode, "solid".to_string(), "Solid").changed();
                changed |= ui.radio_value(&mut g.mode, "gradient".to_string(), "Gradient").changed();
                changed |= color(ui, &mut g.color1);
                if g.mode == "gradient" {
                    changed |= color(ui, &mut g.color2);
                }
            });
            changed |= ui.checkbox(&mut g.include_menus, "Include menu icons").changed();
            small(ui, "Generated from the installed Roblox files at launch and cached per version.");
        });
        if changed {
            SETTINGS.update(|x| x.mod_generator = g);
        }
    });

    section(ui, "Your own files");
    card(ui, |ui| {
        let files = mods::walk(&paths::mods());
        ui.label(format!("{} files in the Mods folder", files.len()));
        small(ui, "Mirror Roblox's content layout, for example content/sounds/ouch.ogg or content/textures/Cursors/KeyboardMouse/ArrowCursor.png.");
        for f in files.iter().take(30) {
            ui.label(RichText::new(mods::rel_str(f)).monospace().small());
        }
        if files.len() > 30 {
            small(ui, format!("…and {} more", files.len() - 30));
        }
        if ui.button("Open Mods folder").clicked() {
            let _ = std::fs::create_dir_all(paths::mods());
            let _ = open::that(paths::mods());
        }
    });
}

fn color(ui: &mut Ui, hex: &mut String) -> bool {
    let c = crate::theme::hex(hex);
    let mut rgb = [c.r(), c.g(), c.b()];
    if ui.color_edit_button_srgb(&mut rgb).changed() {
        *hex = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
        return true;
    }
    false
}
