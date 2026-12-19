//! Mods & flags, like Kuro's "FastFlags & mods": import from another
//! bootstrapper, custom font, mod packs, the icon recolour generator, mod
//! presets, the FPS cap, FastFlags and JSON import.

use crate::app::App;
use crate::icon_codes as ic;
use crate::widgets::{self, Variant, btn, btn_ex, card, medium};
use egui::{RichText, Stroke, Ui, Vec2};
use ruvai_core::engine::mods;
use ruvai_core::paths;
use ruvai_core::settings::{self, ModGeneratorPrefs, SETTINGS, flag_value_text, parse_flag_value};

const FPS_PRESETS: [u32; 6] = [0, 60, 144, 240, 360, 9999];

const GEN_PRESETS: [(&str, &str, &str, &str); 7] = [
    ("Ruvai white", "solid", "#ffffff", "#ffffff"),
    ("Silver", "gradient", "#ffffff", "#7a7a7a"),
    ("Ice", "gradient", "#e8f6ff", "#5aa9ff"),
    ("Sakura", "gradient", "#ffe1ec", "#ff6fa3"),
    ("Toxic", "solid", "#5dff7c", "#5dff7c"),
    ("Sunset", "gradient", "#ffd36b", "#ff5a5a"),
    ("Violet", "gradient", "#e3d1ff", "#8a4dff"),
];

#[derive(Default)]
pub struct State {
    msg: Option<(bool, String)>,
    tools_msg: Option<(bool, String)>,
    gen_msg: Option<(bool, String)>,
    cursors: Option<Vec<String>>,
    mod_files: Option<Vec<String>>,
    generator: Option<ModGeneratorPrefs>,
    name: String,
    value: String,
    json: String,
}

fn saved(st: &mut State, note: &str) {
    st.msg = Some((false, note.to_string()));
}

fn split_camel(s: &str) -> String {
    let mut out = String::new();
    let mut prev_lower = false;
    for c in s.chars() {
        if prev_lower && (c.is_uppercase() || c.is_ascii_digit()) {
            out.push(' ');
        }
        prev_lower = c.is_lowercase();
        out.push(c);
    }
    out
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let s = settings::settings();
    widgets::page_header(ui, "FastFlags & mods", Some("Changes are written to the client every time Ruvai launches Roblox."), |ui| {
        if btn(ui, Variant::Secondary, Some(ic::FOLDER_OPEN), "Open mods folder").clicked() {
            let _ = std::fs::create_dir_all(paths::mods());
            let _ = open::that(paths::mods());
        }
    });
    if let Some((err, m)) = &st.msg {
        widgets::notice(ui, m.clone(), *err);
        ui.add_space(16.0);
    }
    mod_tools(app, st, ui);
    generator(st, ui);
    presets(st, ui, &s);
    fps(st, ui, &s);
    flags(st, ui, &s);
    import_json(st, ui);
}

fn mod_tools(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    if let Some((err, m)) = &st.tools_msg {
        widgets::notice(ui, m.clone(), *err);
        ui.add_space(16.0);
    }
    // Import from another bootstrapper.
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            widgets::icon(ui, ic::DOWNLOAD, 14.0, p.fg);
            ui.label(medium("Import from another bootstrapper", 13.0));
        });
        ui.label(RichText::new("Copies FastFlags into Ruvai. The other app isn't changed. Kuro's own settings come over with a backup (Settings › Backup).").size(12.0).color(p.mute));
        ui.add_space(12.0);
        let found = ruvai_core::backup::strap_sources();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            if found.is_empty() && ruvai_core::backup::kuro_data_dir().is_none() {
                ui.label(RichText::new("No Voidstrap, Fishstrap, Bloxstrap or Kuro install found for this user.").size(12.0).color(p.mute));
            }
            for (name, path) in &found {
                if btn(ui, Variant::Primary, None, &format!("Import {name}")).clicked() {
                    st.tools_msg = Some(match ruvai_core::backup::import_flags_file(path) {
                        Ok(n) => (false, format!("Imported from {name}: {n} FastFlags.")),
                        Err(e) => (true, e.to_string()),
                    });
                }
            }
            if ruvai_core::backup::kuro_data_dir().is_some() && btn(ui, Variant::Primary, None, "Import Kuro").clicked() {
                st.tools_msg = Some(match ruvai_core::backup::import_kuro_settings() {
                    Ok(n) => (false, format!("Imported Kuro's settings ({n} FastFlags). Accounts need a backup file.")),
                    Err(e) => (true, e.to_string()),
                });
            }
            if btn(ui, Variant::Secondary, None, "Import a ClientAppSettings.json…").clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file() {
                    st.tools_msg = Some(match ruvai_core::backup::import_flags_file(&path) {
                        Ok(n) => (false, format!("Imported {n} FastFlags.")),
                        Err(e) => (true, e.to_string()),
                    });
                }
            }
        });
    });
    ui.add_space(16.0);
    // Custom font.
    let s = settings::settings();
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            widgets::icon(ui, ic::TYPE, 14.0, p.fg);
            ui.label(medium("Custom font", 13.0));
        });
        ui.label(RichText::new("Replaces every font in Roblox with one .ttf/.otf file.").size(12.0).color(p.mute));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let has = s.mods.custom_font.is_some() && paths::custom_font().exists();
            if btn(ui, Variant::Secondary, None, if has { "Change font" } else { "Pick a font" }).clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("Font", &["ttf", "otf"]).pick_file() {
                    let _ = std::fs::create_dir_all(paths::custom_font().parent().unwrap_or(paths::root()));
                    st.tools_msg = Some(match std::fs::copy(&path, paths::custom_font()) {
                        Ok(_) => {
                            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
                            SETTINGS.update(|x| x.mods.custom_font = name.clone());
                            (false, format!("Font set to {}.", name.unwrap_or_default()))
                        }
                        Err(e) => (true, format!("Couldn't copy the font: {e}")),
                    });
                }
            }
            if has {
                ui.label(RichText::new(s.mods.custom_font.clone().unwrap_or_default()).size(12.0).color(p.dim));
                if widgets::ghost(ui, "Remove").clicked() {
                    let _ = std::fs::remove_file(paths::custom_font());
                    SETTINGS.update(|x| x.mods.custom_font = None);
                    st.tools_msg = Some((false, "Back to the Roblox fonts.".into()));
                }
            }
        });
    });
    ui.add_space(16.0);
    // Mod packs.
    let files = st.mod_files.get_or_insert_with(|| mods::walk(&paths::mods()).iter().filter_map(|f| f.strip_prefix(paths::mods()).ok().map(mods::rel_str)).collect()).clone();
    let mut reload = false;
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(medium("Mod packs", 13.0));
        ui.label(RichText::new("Add texture packs, sound packs or anything laid out like the Roblox folder (content/, PlatformContent/, …).").size(12.0).color(p.mute));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if btn(ui, Variant::Secondary, Some(ic::FILE_ARCHIVE), "Import .zip").clicked() {
                if let Some(path) = rfd::FileDialog::new().add_filter("Zip", &["zip"]).pick_file() {
                    st.tools_msg = Some(match mods::import_pack_zip(&path) {
                        Ok(0) => (true, "Nothing in that zip looks like a Roblox folder (content/, PlatformContent/…).".into()),
                        Ok(n) => (false, format!("Added {n} files.")),
                        Err(e) => (true, e.to_string()),
                    });
                    reload = true;
                }
            }
            if btn(ui, Variant::Secondary, Some(ic::FOLDER_INPUT), "Import folder").clicked() {
                if let Some(path) = rfd::FileDialog::new().pick_folder() {
                    st.tools_msg = Some(match mods::import_pack_folder(&path) {
                        Ok(0) => (true, "Nothing in that folder looks like a Roblox folder (content/, PlatformContent/…).".into()),
                        Ok(n) => (false, format!("Added {n} files.")),
                        Err(e) => (true, e.to_string()),
                    });
                    reload = true;
                }
            }
            if !files.is_empty() && btn(ui, Variant::Ghost, Some(ic::TRASH2), "Clear mods").clicked() {
                let n = files.len();
                app.ask(format!("Remove all {n} files from your Mods folder?"), |app| {
                    let st = &mut app.pages.flags;
                    st.tools_msg = Some(match mods::clear_mods() {
                        Ok(()) => (false, "Mods folder cleared.".into()),
                        Err(e) => (true, e.to_string()),
                    });
                    st.mod_files = None;
                });
            }
        });
        ui.add_space(10.0);
        if files.is_empty() {
            ui.label(RichText::new("Your Mods folder is empty.").size(12.0).color(p.mute));
        } else {
            egui::Frame::new().fill(p.ink).stroke(Stroke::new(1.0, p.line)).corner_radius(6).inner_margin(8).show(ui, |ui| {
                ui.set_width(ui.available_width());
                egui::ScrollArea::vertical().id_salt("modfiles").max_height(160.0).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for f in files.iter().take(300) {
                        ui.label(RichText::new(f).monospace().size(11.0).color(p.dim));
                    }
                    if files.len() > 300 {
                        ui.label(RichText::new(format!("…and {} more", files.len() - 300)).monospace().size(11.0).color(p.mute));
                    }
                });
            });
        }
    });
    if reload {
        st.mod_files = None;
    }
    ui.add_space(16.0);
}

fn color_field(ui: &mut Ui, hex: &mut String) {
    let c = crate::theme::hex(hex);
    let mut rgb = [c.r(), c.g(), c.b()];
    if ui.color_edit_button_srgb(&mut rgb).changed() {
        *hex = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
    }
    let mut t = hex.clone();
    if ui.add(egui::TextEdit::singleline(&mut t).font(egui::FontId::monospace(12.0)).desired_width(80.0).margin(egui::Margin::symmetric(8, 6))).changed() {
        *hex = t;
    }
}

fn generator(st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let saved_prefs = settings::settings().mod_generator;
    let prefs = st.generator.get_or_insert_with(|| saved_prefs.clone());
    let mut save: Option<(ModGeneratorPrefs, &str)> = None;
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            widgets::icon(ui, ic::WAND2, 14.0, p.fg);
            ui.label(medium("Mod generator", 13.0));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut on = saved_prefs.enabled;
                if widgets::toggle(ui, &mut on).changed() {
                    save = Some((ModGeneratorPrefs { enabled: on, ..prefs.clone() }, if on { "Icons recoloured — open Roblox to see them." } else { "Back to Roblox's own icons." }));
                }
            });
        });
        ui.add(egui::Label::new(RichText::new("Recolours Roblox's white/grey UI icons — top bar, menus, buttons — with one colour or a gradient. Coloured artwork is left alone, and it regenerates automatically when Roblox updates.").size(12.0).color(p.mute)).wrap());
        ui.add_space(12.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            for (name, mode, c1, c2) in GEN_PRESETS {
                let g = ui.painter().layout_no_wrap(name.into(), widgets::font(12.0), p.fg);
                let (r, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 40.0, 32.0), egui::Sense::click());
                ui.painter().rect(r, 6, if resp.hovered() { p.hover } else { egui::Color32::TRANSPARENT }, Stroke::new(1.0, p.line_strong), egui::StrokeKind::Inside);
                let dot = egui::pos2(r.left() + 17.0, r.center().y);
                let (a, b) = (crate::theme::hex(c1), crate::theme::hex(if mode == "gradient" { c2 } else { c1 }));
                let top = egui::Rect::from_min_max(dot - Vec2::splat(7.0), egui::pos2(dot.x + 7.0, dot.y));
                ui.painter().with_clip_rect(top).circle_filled(dot, 7.0, a);
                let bottom = egui::Rect::from_min_max(egui::pos2(dot.x - 7.0, dot.y), dot + Vec2::splat(7.0));
                ui.painter().with_clip_rect(bottom).circle_filled(dot, 7.0, b);
                ui.painter().circle_stroke(dot, 7.0, Stroke::new(1.0, p.line));
                ui.painter().galley(egui::pos2(r.left() + 30.0, r.center().y - g.size().y / 2.0), g, p.fg);
                if resp.clicked() {
                    prefs.mode = mode.into();
                    prefs.color1 = c1.into();
                    prefs.color2 = c2.into();
                }
            }
        });
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if widgets::tab_button(ui, "Solid", None, prefs.mode == "solid").clicked() {
                prefs.mode = "solid".into();
            }
            if widgets::tab_button(ui, "Gradient", None, prefs.mode == "gradient").clicked() {
                prefs.mode = "gradient".into();
            }
            color_field(ui, &mut prefs.color1);
            if prefs.mode == "gradient" {
                color_field(ui, &mut prefs.color2);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(RichText::new("Menus & top bar").size(12.0).color(p.dim));
                widgets::toggle(ui, &mut prefs.include_menus);
            });
        });
        ui.add_space(12.0);
        // Preview: some Lucide icons in the chosen colours on Roblox's grey.
        egui::Frame::new().fill(egui::Color32::from_rgb(0x3a, 0x3a, 0x3a)).stroke(Stroke::new(1.0, p.line)).corner_radius(6).inner_margin(12).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let (a, b) = (crate::theme::hex(&prefs.color1), crate::theme::hex(if prefs.mode == "gradient" { &prefs.color2 } else { &prefs.color1 }));
                for i in [ic::HOME, ic::USERS, ic::SETTINGS, ic::MESSAGE_SQUARE, ic::SHOPPING_BAG, ic::SEARCH, ic::BELL, ic::SHIRT] {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(36.0), egui::Sense::hover());
                    let top = egui::Rect::from_min_max(r.min, egui::pos2(r.right(), r.center().y));
                    let bottom = egui::Rect::from_min_max(egui::pos2(r.left(), r.center().y), r.max);
                    if a == b {
                        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, i, widgets::font_icon(26.0), a);
                    } else {
                        ui.painter().with_clip_rect(top).text(r.center(), egui::Align2::CENTER_CENTER, i, widgets::font_icon(26.0), a);
                        ui.painter().with_clip_rect(bottom).text(r.center(), egui::Align2::CENTER_CENTER, i, widgets::font_icon(26.0), b);
                    }
                }
            });
        });
        ui.add_space(12.0);
        let dirty = *prefs != ModGeneratorPrefs { enabled: prefs.enabled, ..saved_prefs.clone() } || prefs.enabled != saved_prefs.enabled;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let label = if saved_prefs.enabled { "Apply changes" } else { "Generate & enable" };
            if btn_ex(ui, Variant::Primary, None, label, dirty || !saved_prefs.enabled).clicked() {
                save = Some((ModGeneratorPrefs { enabled: true, ..prefs.clone() }, "Saved. Your icons are generated the next time Roblox opens."));
            }
            if let Some((err, m)) = &st.gen_msg {
                ui.label(RichText::new(m).size(12.0).color(if *err { p.fg } else { p.dim }));
            }
        });
    });
    if let Some((next, note)) = save {
        SETTINGS.update(|x| x.mod_generator = next.clone());
        st.generator = Some(next);
        st.gen_msg = Some((false, note.to_string()));
    }
    ui.add_space(16.0);
}

fn presets(st: &mut State, ui: &mut Ui, s: &settings::Settings) {
    let p = widgets::pal(ui);
    let cursors = st.cursors.get_or_insert_with(mods::cursor_presets).clone();
    let mut note = None;
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(medium("Mod presets", 13.0));
        ui.label(RichText::new("Applied the next time Roblox opens. Turning one off restores the original Roblox file.").size(12.0).color(p.mute));
        ui.add_space(12.0);
        ui.label(medium("Cursor", 12.0).color(p.dim));
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            let mut opts: Vec<Option<String>> = vec![None];
            opts.extend(cursors.iter().cloned().map(Some));
            for c in opts {
                let label = c.as_deref().map(split_camel).unwrap_or_else(|| "Roblox default".into());
                let on = s.mods.cursor == c;
                if btn(ui, if on { Variant::Primary } else { Variant::Secondary }, None, &label).clicked() {
                    SETTINGS.update(|x| x.mods.cursor = c.clone());
                    note = Some("Cursor updated.".to_string());
                }
            }
        });
        ui.add_space(12.0);
        let rows: [(&str, &str, bool); 3] = [
            ("Classic sounds", "The old death “oof”, jump, walk and get-up sounds.", s.mods.old_sounds),
            ("Mute landing sound", "Silences the thud when you land from a jump.", s.mods.mute_landing_sound),
            ("Classic avatar background", "The old grey avatar editor backdrop.", s.mods.old_avatar_background),
        ];
        egui::Frame::new().stroke(Stroke::new(1.0, p.line)).corner_radius(6).show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (i, (title, desc, on)) in rows.iter().enumerate() {
                if i > 0 {
                    let r = ui.cursor();
                    ui.painter().hline(r.left()..=r.left() + ui.available_width(), r.top(), Stroke::new(1.0, p.line));
                }
                egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 1.0;
                            ui.label(RichText::new(*title).size(13.0));
                            ui.label(RichText::new(*desc).size(12.0).color(p.mute));
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let mut v = *on;
                            if widgets::toggle(ui, &mut v).changed() {
                                SETTINGS.update(|x| match i {
                                    0 => x.mods.old_sounds = v,
                                    1 => x.mods.mute_landing_sound = v,
                                    _ => x.mods.old_avatar_background = v,
                                });
                                note = Some(format!("{title} {}.", if v { "on" } else { "off" }));
                            }
                        });
                    });
                });
            }
        });
    });
    if let Some(n) = note {
        saved(st, &n);
    }
    ui.add_space(16.0);
}

fn fps(st: &mut State, ui: &mut Ui, s: &settings::Settings) {
    let mut set = None;
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(medium("Frame rate cap", 13.0));
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            for f in FPS_PRESETS {
                let label = match f {
                    0 => "Default".to_string(),
                    9999 => "Unlimited".into(),
                    n => n.to_string(),
                };
                if btn(ui, if s.fps_cap == f { Variant::Primary } else { Variant::Secondary }, None, &label).clicked() {
                    set = Some(f);
                }
            }
        });
    });
    if let Some(f) = set {
        SETTINGS.update(|x| x.fps_cap = f);
        saved(st, "Saved. Applies to the next Roblox window you open.");
    }
    ui.add_space(16.0);
}

fn flags(st: &mut State, ui: &mut Ui, s: &settings::Settings) {
    let p = widgets::pal(ui);
    let mut remove = None;
    let mut add = false;
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(medium("FastFlags", 13.0));
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            let w = ui.available_width() - 192.0 - 80.0 - 16.0;
            widgets::input(ui, &mut st.name, "FFlagExample", w);
            widgets::input(ui, &mut st.value, "value", 192.0);
            add = btn_ex(ui, Variant::Secondary, Some(ic::PLUS), "Add", !st.name.trim().is_empty()).clicked();
        });
        ui.add_space(12.0);
        if s.fast_flags.is_empty() {
            ui.label(RichText::new("No flags set.").size(13.0).color(p.mute));
            return;
        }
        egui::Frame::new().stroke(Stroke::new(1.0, p.line)).corner_radius(6).show(ui, |ui| {
            ui.set_width(ui.available_width());
            for (i, (k, v)) in s.fast_flags.iter().enumerate() {
                if i > 0 {
                    let r = ui.cursor();
                    ui.painter().hline(r.left()..=r.left() + ui.available_width(), r.top(), Stroke::new(1.0, p.line));
                }
                egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 4, top: 2, bottom: 2 }).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::Label::new(RichText::new(k).monospace().size(12.0)).truncate());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if btn(ui, Variant::Ghost, Some(ic::TRASH2), "").on_hover_text(format!("Remove {k}")).clicked() {
                                remove = Some(k.clone());
                            }
                            ui.label(RichText::new(flag_value_text(v)).monospace().size(12.0).color(p.dim));
                        });
                    });
                });
            }
        });
    });
    if add {
        let (n, v) = (st.name.trim().to_string(), parse_flag_value(st.value.trim()));
        SETTINGS.update(|x| {
            x.fast_flags.insert(n, v);
        });
        st.name.clear();
        st.value.clear();
        saved(st, "Saved. Applies to the next Roblox window you open.");
    }
    if let Some(k) = remove {
        SETTINGS.update(|x| {
            x.fast_flags.remove(&k);
        });
        saved(st, "Saved. Applies to the next Roblox window you open.");
    }
    ui.add_space(16.0);
}

fn import_json(st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let mut go = false;
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(medium("Import JSON", 13.0));
        ui.label(RichText::new("Paste a ClientAppSettings.json. Matching flags are overwritten.").size(12.0).color(p.mute));
        ui.add_space(10.0);
        ui.add(
            egui::TextEdit::multiline(&mut st.json)
                .hint_text(RichText::new("{ \"FFlagExample\": true }").color(p.mute))
                .desired_rows(5)
                .desired_width(f32::INFINITY)
                .font(egui::FontId::monospace(12.0))
                .margin(egui::Margin::same(12)),
        );
        ui.add_space(10.0);
        go = btn_ex(ui, Variant::Secondary, None, "Import", !st.json.trim().is_empty()).clicked();
    });
    if go {
        match serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(st.json.trim()) {
            Ok(m) => {
                let n = m.len();
                SETTINGS.update(|x| x.fast_flags.extend(m));
                st.json.clear();
                saved(st, &format!("Imported {n} flags."));
            }
            Err(_) => st.msg = Some((true, "That isn't a JSON object of flags.".into())),
        }
    }
}
