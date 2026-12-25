//! Mods & flags, like Kuro's "FastFlags & mods": import from another
//! bootstrapper, custom font, mod packs, the icon recolour generator, mod
//! presets, the FPS cap, FastFlags and JSON import.

use crate::app::App;
use crate::icon_codes as ic;
use crate::widgets::{self, Variant, btn, btn_ex, card, medium};
use egui::{RichText, Stroke, Ui, Vec2};
use ruvai_core::engine::EngineKind;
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
    /// A sky being built in the background: (which, result channel).
    sky_job: Option<(String, std::sync::mpsc::Receiver<Result<(), String>>)>,
    sky_msg: Option<(bool, String)>,
    /// An emoji set being downloaded: (which, task).
    emoji_job: Option<(String, crate::rt::Task<()>)>,
    emoji_msg: Option<(bool, String)>,
    /// When the choices made in the game were last looked for.
    adopted: Option<std::time::Instant>,
    /// Shader packs being fetched or unpacked: how many shaders came.
    pack_job: Option<crate::rt::Task<usize>>,
    preset_msg: Option<(bool, String)>,
    /// What the chosen preset lacks, and its last run, looked up now and then.
    preset_state: Option<(String, std::time::Instant, Vec<String>, Option<ruvai_core::engine::reshade::Report>)>,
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
    #[cfg(target_os = "linux")]
    if st.adopted.is_none_or(|t| t.elapsed().as_secs() >= 1) {
        st.adopted = Some(std::time::Instant::now());
        ruvai_core::engine::fx::adopt();
        ui.ctx().request_repaint_after(std::time::Duration::from_secs(1));
    }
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
    graphics(st, ui, &s);
    #[cfg(target_os = "linux")]
    shaders(st, ui, &s);
    skybox(st, ui, &s);
    fps(st, ui, &s);
    mod_tools(app, st, ui);
    generator(st, ui);
    presets(st, ui, &s);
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
    emoji_card(st, ui);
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
        let rows: [(&str, &str, bool); 1] = [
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
                                SETTINGS.update(|x| x.mods.old_avatar_background = v);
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
        if EngineKind::current() == EngineKind::MacOnLinux {
            ui.add_space(8.0);
            widgets::warning(ui, "Ruvai Mac: a new account gets this from its second launch. Roblox makes its settings file during the first.");
        }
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

/// Skybox: Ruvai's generated skies, or six images of your own.
fn skybox(st: &mut State, ui: &mut Ui, s: &settings::Settings) {
    use ruvai_core::engine::sky;
    let p = widgets::pal(ui);
    // A build finished?
    if let Some((name, rx)) = &st.sky_job {
        match rx.try_recv() {
            Ok(Ok(())) => {
                let n = name.clone();
                SETTINGS.update(|x| x.mods.sky = Some(n));
                st.sky_msg = Some((false, "Sky set. Applies to the next Roblox window you open.".into()));
                st.sky_job = None;
            }
            Ok(Err(e)) => {
                st.sky_msg = Some((true, e));
                st.sky_job = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => ui.ctx().request_repaint_after(std::time::Duration::from_millis(100)),
            Err(_) => st.sky_job = None,
        }
    }
    let building = st.sky_job.as_ref().map(|j| j.0.clone());
    let mut choose: Option<Option<String>> = None;
    let mut custom = false;
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(medium("Skybox", 13.0));
        ui.label(RichText::new("Replaces Roblox's default sky. Games that set their own sky keep it.").size(12.0).color(p.mute));
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
            let tile = |ui: &mut Ui, label: &str, on: bool, busy: bool, paint: &dyn Fn(&egui::Painter, egui::Rect)| -> bool {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(112.0, 86.0), egui::Sense::click());
                let pic = egui::Rect::from_min_size(r.min, Vec2::new(112.0, 64.0));
                let h = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.12);
                let pic = pic.translate(Vec2::new(0.0, -2.0 * h));
                paint(&ui.painter().with_clip_rect(pic), pic);
                let stroke = if on { Stroke::new(2.0, p.hi) } else { Stroke::new(1.0, p.line_strong.lerp_to_gamma(p.hi, h * 0.6)) };
                ui.painter().rect_stroke(pic, 8, stroke, egui::StrokeKind::Inside);
                if busy {
                    ui.painter().rect_filled(pic, 8, egui::Color32::from_black_alpha(140));
                    ui.painter().text(pic.center(), egui::Align2::CENTER_CENTER, "Building…", widgets::font_medium(11.0), egui::Color32::WHITE);
                    ui.ctx().request_repaint();
                }
                ui.painter().text(egui::pos2(r.left() + 2.0, r.bottom() - 8.0), egui::Align2::LEFT_CENTER, label, if on { widgets::font_medium(12.0) } else { widgets::font(12.0) }, if on { p.fg } else { p.dim });
                resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
            };
            let cur = s.mods.sky.clone();
            if tile(ui, "Default", cur.is_none(), false, &|pt, r| {
                pt.rect_filled(r, 8, p.raise);
                pt.text(r.center(), egui::Align2::CENTER_CENTER, "Roblox", widgets::font(11.0), p.mute);
            }) {
                choose = Some(None);
            }
            for pr in sky::PRESETS {
                let paint = |pt: &egui::Painter, r: egui::Rect| {
                    let c = |a: [u8; 3]| egui::Color32::from_rgb(a[0], a[1], a[2]);
                    let mid = r.top() + r.height() * 0.62;
                    let mut m = egui::epaint::Mesh::default();
                    for (y, col) in [(r.top(), c(pr.zenith)), (mid, c(pr.horizon)), (r.bottom(), c(pr.ground))] {
                        m.colored_vertex(egui::pos2(r.left(), y), col);
                        m.colored_vertex(egui::pos2(r.right(), y), col);
                    }
                    m.add_triangle(0, 1, 2);
                    m.add_triangle(1, 3, 2);
                    m.add_triangle(2, 3, 4);
                    m.add_triangle(3, 5, 4);
                    pt.add(egui::Shape::mesh(m));
                    if pr.stars > 0.0 {
                        for i in 0..(pr.stars * 6000.0) as u32 {
                            let rnd = |k: f32| ((k * 12.9898).sin() * 43758.547).rem_euclid(1.0);
                            let (fx, fy) = (rnd(i as f32 + 1.0), rnd(i as f32 + 77.0) * 0.6);
                            pt.circle_filled(egui::pos2(r.left() + fx * r.width(), r.top() + fy * r.height()), 0.8, egui::Color32::from_white_alpha(200));
                        }
                    }
                };
                if tile(ui, pr.label, cur.as_deref() == Some(pr.id), building.as_deref() == Some(pr.id), &paint) && building.is_none() {
                    choose = Some(Some(pr.id.to_string()));
                }
            }
            let has_custom = sky::ready("custom");
            if tile(ui, if has_custom { "Custom · change" } else { "Custom…" }, cur.as_deref() == Some("custom"), building.as_deref() == Some("custom"), &|pt, r| {
                pt.rect_filled(r, 8, p.panel);
                pt.text(r.center(), egui::Align2::CENTER_CENTER, ic::FOLDER_OPEN, widgets::font_icon(18.0), p.dim);
            }) && building.is_none()
            {
                custom = true;
            }
        });
        if let Some((err, m)) = &st.sky_msg {
            ui.add_space(8.0);
            ui.label(RichText::new(m).size(12.0).color(if *err { crate::theme::BAD } else { p.mute }));
        }
        ui.add_space(4.0);
        ui.label(RichText::new("Custom: pick a folder with six images named bk, dn, ft, lf, rt, up (or back, down, front, left, right, top), or six ready-made .tex files.").size(11.0).color(p.mute));
    });
    let start = |st: &mut State, name: String, job: Box<dyn FnOnce() -> anyhow::Result<()> + Send>| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(job().map_err(|e| format!("Couldn't build the sky: {e}")));
        });
        st.sky_msg = None;
        st.sky_job = Some((name, rx));
    };
    match choose {
        Some(None) => {
            SETTINGS.update(|x| x.mods.sky = None);
            st.sky_msg = Some((false, "Back to Roblox's sky from the next Roblox window.".into()));
        }
        Some(Some(id)) if sky::ready(&id) => {
            SETTINGS.update(|x| x.mods.sky = Some(id));
            st.sky_msg = Some((false, "Sky set. Applies to the next Roblox window you open.".into()));
        }
        Some(Some(id)) => {
            let i = id.clone();
            start(st, id, Box::new(move || sky::build_preset(&i)));
        }
        None => {}
    }
    if custom {
        if let Some(dir) = rfd::FileDialog::new().set_title("Folder with six sky images").pick_folder() {
            start(st, "custom".into(), Box::new(move || sky::import_folder(&dir)));
        }
    }
    ui.add_space(16.0);
}

// ── Flag catalog ────────────────────────────────────────────────────────────
// Roblox only honours an allowlist of FastFlags now; everything else is
// ignored. These are the useful ones from that list, explained.

#[derive(Clone, Copy)]
enum V {
    B(bool),
    I(i64),
}

impl V {
    fn json(self) -> serde_json::Value {
        match self {
            V::B(b) => serde_json::json!(b),
            V::I(i) => serde_json::json!(i),
        }
    }
}

struct Entry {
    title: &'static str,
    what: &'static str,
    /// Every flag this entry may set (Default removes them all).
    flags: &'static [&'static str],
    /// (label, flags to set). "Default" is implied first.
    choices: &'static [(&'static str, &'static [(&'static str, V)])],
}

const LOD: [&str; 4] = ["DFIntCSGLevelOfDetailSwitchingDistance", "DFIntCSGLevelOfDetailSwitchingDistanceL12", "DFIntCSGLevelOfDetailSwitchingDistanceL23", "DFIntCSGLevelOfDetailSwitchingDistanceL34"];

const CATALOG: &[Entry] = &[
    Entry {
        title: "Graphics quality & view distance",
        what: "Forces Roblox's render quality, whatever its own slider says. Roblox's servers now lock view distance to this level (the in-game slider no longer adds distance on top), so each option shows the distance it gets today: 500 studs at Lowest, no limit at Max. Roblox can change that table at any time. To see far and keep frame rate up, keep a low level here and raise View distance below.",
        // The old "Lowest, full view" and View distance flags are listed so
        // picking any option clears them: none of them did anything in game.
        flags: &["DFIntDebugFRMQualityLevelOverride", "DFFlagDebugRenderForceTechnologyVoxel", "FIntRenderShadowIntensity", "DFIntFRMFinalDistanceMinStuds"],
        // Levels and distances from the server's FStringFRMLockstepProfileOverride
        // (Distance: 1→500, 4-12→1600, 14→3000, 17→10000, 18-21→100000).
        choices: &[
            ("Lowest · 500 studs", &[("DFIntDebugFRMQualityLevelOverride", V::I(1))]),
            ("Low · 1600", &[("DFIntDebugFRMQualityLevelOverride", V::I(4))]),
            ("Medium · 3000", &[("DFIntDebugFRMQualityLevelOverride", V::I(14))]),
            ("High · 10000", &[("DFIntDebugFRMQualityLevelOverride", V::I(17))]),
            ("Max · no limit", &[("DFIntDebugFRMQualityLevelOverride", V::I(21))]),
        ],
    },
    Entry {
        title: "View distance",
        what: "Multiplies the view distance that the quality level above gives, so you can keep Lowest quality for frame rate and still see far: at Lowest, 4× is 2000 studs and 10× is 5000. Seeing further draws more, so it costs some FPS.",
        // Confirmed in play with Shift+F2's "FRM Distance" line: level 1 at
        // 600% reads "render 3000 view 3000".
        flags: &["FIntFRMDrawDistanceScalePercent"],
        choices: &[
            ("2×", &[("FIntFRMDrawDistanceScalePercent", V::I(200))]),
            ("4×", &[("FIntFRMDrawDistanceScalePercent", V::I(400))]),
            ("10×", &[("FIntFRMDrawDistanceScalePercent", V::I(1000))]),
            ("20×", &[("FIntFRMDrawDistanceScalePercent", V::I(2000))]),
            ("No limit", &[("FIntFRMDrawDistanceScalePercent", V::I(20000))]),
        ],
    },
    Entry {
        title: "Anti-aliasing (MSAA)",
        what: "Smooths jagged edges. Off is the fastest and looks sharper but more jagged; 4× and 8× look smoother and cost GPU time.",
        flags: &["FIntDebugForceMSAASamples"],
        choices: &[
            ("Off", &[("FIntDebugForceMSAASamples", V::I(0))]),
            ("2×", &[("FIntDebugForceMSAASamples", V::I(2))]),
            ("4×", &[("FIntDebugForceMSAASamples", V::I(4))]),
            ("8×", &[("FIntDebugForceMSAASamples", V::I(8))]),
        ],
    },
    Entry {
        title: "Mesh detail at a distance",
        what: "How soon far-away meshes switch to simpler versions. Low keeps them simple at every distance: blockier scenery, noticeably more FPS in big maps.",
        flags: &LOD,
        choices: &[(
            "Low",
            &[
                ("DFIntCSGLevelOfDetailSwitchingDistance", V::I(0)),
                ("DFIntCSGLevelOfDetailSwitchingDistanceL12", V::I(0)),
                ("DFIntCSGLevelOfDetailSwitchingDistanceL23", V::I(0)),
                ("DFIntCSGLevelOfDetailSwitchingDistanceL34", V::I(0)),
            ],
        )],
    },
    Entry {
        title: "Grass",
        what: "Terrain grass. None removes it completely (cleaner view, more FPS on grassy maps). Still keeps the grass but stops it waving.",
        flags: &["FIntFRMMinGrassDistance", "FIntFRMMaxGrassDistance", "FIntGrassMovementReducedMotionFactor"],
        choices: &[
            ("None", &[("FIntFRMMinGrassDistance", V::I(0)), ("FIntFRMMaxGrassDistance", V::I(0))]),
            ("Still", &[("FIntGrassMovementReducedMotionFactor", V::I(0))]),
        ],
    },
    Entry {
        title: "Gray sky",
        what: "Replaces the sky with flat gray. Mostly a look (and a tiny saving). A Skybox below wins only if this is off.",
        flags: &["FFlagDebugSkyGray"],
        choices: &[("On", &[("FFlagDebugSkyGray", V::B(true))])],
    },
    Entry {
        title: "Pause light updates",
        what: "Stops Roblox recalculating the light and shadow grid. Big CPU saving, but lighting can look wrong when things move or open up (doors, building games).",
        flags: &["DFFlagDebugPauseVoxelizer"],
        choices: &[("On", &[("DFFlagDebugPauseVoxelizer", V::B(true))])],
    },
    Entry {
        title: "Native-resolution UI",
        what: "Turns off display scaling, so on high-DPI screens Roblox's menus render at native size: smaller and sharper.",
        flags: &["DFFlagDisableDPIScale"],
        choices: &[("On", &[("DFFlagDisableDPIScale", V::B(true))])],
    },
    Entry {
        title: "Renderer",
        what: "Which graphics API Roblox prefers. Vulkan is usually smoother on Linux; OpenGL can help with driver bugs.",
        flags: &["FFlagDebugGraphicsPreferVulkan", "FFlagDebugGraphicsPreferOpenGL"],
        choices: &[("Vulkan", &[("FFlagDebugGraphicsPreferVulkan", V::B(true))]), ("OpenGL", &[("FFlagDebugGraphicsPreferOpenGL", V::B(true))])],
    },
];

/// Which choice is active: Some(0) = Default, Some(i+1) = choice i, None = custom values.
fn current(e: &Entry, set: &std::collections::BTreeMap<String, serde_json::Value>) -> Option<usize> {
    if e.flags.iter().all(|f| !set.contains_key(*f)) {
        return Some(0);
    }
    e.choices.iter().position(|(_, fl)| {
        fl.iter().all(|(k, v)| set.get(*k) == Some(&v.json())) && e.flags.iter().filter(|f| set.contains_key(**f)).count() == fl.len()
    }).map(|i| i + 1)
}

fn graphics(st: &mut State, ui: &mut Ui, s: &settings::Settings) {
    let p = widgets::pal(ui);
    let mut pick: Option<(usize, usize)> = None;
    let mac = EngineKind::current() == EngineKind::MacOnLinux;
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(medium("Performance & graphics flags", 13.0));
        ui.label(RichText::new("FastFlags Roblox still accepts. Pick an option to see it applied to the next Roblox window.").size(12.0).color(p.mute));
        ui.add_space(6.0);
        for (ei, e) in CATALOG.iter().enumerate() {
            ui.add_space(8.0);
            if ei > 0 {
                ui.separator();
                ui.add_space(8.0);
            }
            let cur = current(e, &s.fast_flags);
            ui.horizontal_wrapped(|ui| {
                ui.label(medium(e.title, 13.0));
                if cur.is_none() {
                    ui.label(RichText::new("custom value").size(11.0).color(p.mute));
                }
            });
            ui.add(egui::Label::new(RichText::new(e.what).size(12.0).color(p.mute)).wrap());
            if mac && e.flags.contains(&"FIntFRMDrawDistanceScalePercent") {
                ui.add_space(6.0);
                widgets::warning(ui, "Doesn't work with Ruvai Mac: Roblox blocks this flag in its desktop version. While it's set, the graphics quality above isn't applied either. Pick Default here to use that one.");
                ui.add_space(4.0);
            }
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                if widgets::pill(ui, "Default", None, cur == Some(0)).on_hover_text("Roblox decides (removes the flag)").clicked() {
                    pick = Some((ei, 0));
                }
                for (ci, (label, fl)) in e.choices.iter().enumerate() {
                    let tip: Vec<String> = fl.iter().map(|(k, v)| format!("{k} = {}", v.json())).collect();
                    if widgets::pill(ui, label, None, cur == Some(ci + 1)).on_hover_text(tip.join("\n")).clicked() {
                        pick = Some((ei, ci + 1));
                    }
                }
            });
        }
    });
    if let Some((ei, ci)) = pick {
        let e = &CATALOG[ei];
        SETTINGS.update(|x| {
            for f in e.flags {
                x.fast_flags.remove(*f);
            }
            if ci > 0 {
                for (k, v) in e.choices[ci - 1].1 {
                    x.fast_flags.insert(k.to_string(), v.json());
                }
            }
        });
        saved(st, &format!("{}: {}. Applies to the next Roblox window you open.", e.title, if ci == 0 { "Default" } else { e.choices[ci - 1].0 }));
    }
    ui.add_space(16.0);
}

/// Looks to start from: name, then sharpen, contrast, saturation, vibrance,
/// temperature, vignette, grain, bloom, ambient shadows, reflections, blur.
#[cfg(target_os = "linux")]
const LOOKS: [(&str, [f32; 11]); 7] = [
    ("Neutral", [0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Crisp", [0.6, 1.05, 1.0, 0.15, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Vivid", [0.4, 1.1, 1.15, 0.4, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Warm film", [0.2, 1.08, 0.95, 0.1, 0.35, 0.35, 0.2, 0.2, 0.0, 0.0, 0.0]),
    ("Cold night", [0.3, 1.12, 0.85, 0.0, -0.45, 0.45, 0.1, 0.25, 0.0, 0.0, 0.0]),
    ("Realistic", [0.3, 1.06, 1.05, 0.2, 0.05, 0.1, 0.0, 0.25, 0.7, 0.5, 0.0]),
    ("Cinematic", [0.3, 1.1, 1.0, 0.2, 0.15, 0.3, 0.08, 0.35, 0.8, 0.6, 0.4]),
];

/// Picture effects for both Linux runtimes.
#[cfg(target_os = "linux")]
/// ReShade presets, run by Ruvai's own layer.
fn reshade_presets(st: &mut State, ui: &mut Ui, fx: &mut settings::FxPrefs) {
    use ruvai_core::engine::reshade;
    let p = widgets::pal(ui);
    if let Some(r) = st.pack_job.as_mut().and_then(|t| t.take()) {
        st.pack_job = None;
        st.preset_state = None;
        st.preset_msg = Some(match r {
            Ok(n) => (false, format!("Added {n} shaders.")),
            Err(e) => (true, format!("Couldn't add the shaders: {e}")),
        });
    }
    ui.label(medium("ReShade presets", 13.0));
    ui.add(egui::Label::new(RichText::new("Import a preset's .ini file and pick it here. It runs after the effects above. A preset needs the shader packs it was made with, and heavy ones can halve your frame rate.").size(12.0).color(p.mute)).wrap());
    ui.add_space(8.0);
    let presets = reshade::presets();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        if widgets::pill(ui, "None", None, fx.preset.is_empty()).clicked() {
            fx.preset.clear();
        }
        for name in &presets {
            if widgets::pill(ui, name, None, fx.preset == *name).clicked() {
                fx.preset = name.clone();
            }
        }
    });
    ui.add_space(10.0);
    let busy = st.pack_job.is_some();
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
        if btn(ui, Variant::Secondary, Some(ic::PLUS), "Import preset").clicked() {
            if let Some(path) = rfd::FileDialog::new().add_filter("ReShade preset", &["ini"]).pick_file() {
                st.preset_msg = Some(match reshade::import_preset(&path) {
                    Ok(name) => {
                        fx.preset = name.clone();
                        (false, format!("{name} is on."))
                    }
                    Err(e) => (true, format!("{e}")),
                });
                st.preset_state = None;
            }
        }
        if !reshade::has_common() || busy {
            let label = if busy { "Adding shaders…" } else { "Get common shader packs" };
            if btn_ex(ui, Variant::Secondary, None, label, !busy).on_hover_text("ReShade's own, SweetFX, qUINT, prod80, OtisFX, Fubax, AstrayFX and FXShaders, from their authors' GitHub pages").clicked() {
                st.pack_job = Some(crate::rt::Task::spawn(ui.ctx(), reshade::download_common()));
            }
        }
        if btn_ex(ui, Variant::Secondary, Some(ic::FILE_ARCHIVE), "Import shader pack", !busy).clicked() {
            if let Some(path) = rfd::FileDialog::new().add_filter("Zip", &["zip"]).pick_file() {
                st.pack_job = Some(crate::rt::Task::spawn(ui.ctx(), async move { reshade::import_pack(&path) }));
            }
        }
        if !fx.preset.is_empty() && btn(ui, Variant::Ghost, Some(ic::TRASH2), "Remove preset").clicked() {
            st.preset_msg = Some(match reshade::remove_preset(&fx.preset) {
                Ok(()) => (false, format!("{} removed.", fx.preset)),
                Err(e) => (true, format!("{e}")),
            });
            fx.preset.clear();
        }
    });
    if let Some((bad, msg)) = &st.preset_msg {
        ui.add_space(8.0);
        widgets::notice(ui, msg.clone(), *bad);
    }
    if fx.preset.is_empty() {
        return;
    }
    if st.preset_state.as_ref().is_none_or(|s| s.0 != fx.preset || s.1.elapsed().as_secs() >= 2) {
        st.preset_state = Some((fx.preset.clone(), std::time::Instant::now(), reshade::missing(&fx.preset), reshade::report(&fx.preset)));
    }
    let Some((_, _, missing, report)) = &st.preset_state else { return };
    let say = |ui: &mut Ui, text: String| {
        ui.add_space(8.0);
        ui.add(egui::Label::new(RichText::new(text).size(12.0).color(p.dim)).wrap());
    };
    if !missing.is_empty() {
        say(ui, format!("This preset also needs shaders you don't have: {}.", missing.join(", ")));
    }
    if let Some(r) = report.as_ref().filter(|r| !r.failed.is_empty()) {
        say(ui, format!("Last time {} of its effects ran. These didn't:", r.running.len()));
        for (f, e) in &r.failed {
            ui.add(egui::Label::new(RichText::new(format!("{f}: {e}")).monospace().size(11.0).color(p.mute)).wrap());
        }
    }
}

fn shaders(st: &mut State, ui: &mut Ui, s: &settings::Settings) {
    use ruvai_core::engine::fx as layer;
    let p = widgets::pal(ui);
    let mut fx = s.fx.clone();
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        if layer::library().is_none() {
            ui.label(medium("Shaders", 13.0));
            ui.label(RichText::new("Ruvai's shader library isn't part of this build.").size(12.0).color(p.mute));
            return;
        }
        widgets::toggle_row(ui, "Menu in the game", "Ctrl+Shift+E opens it: other servers and where they are, friends, chat, and the shaders below. It can also keep the frame rate and time on screen. Counts from the next time Roblox opens.", &mut fx.overlay);
        ui.add_space(8.0);
        widgets::toggle_row(ui, "Shaders", "Effects drawn over the finished picture, in Ruvai Droid and Ruvai Mac. Everything here changes while you play.", &mut fx.enabled);
        if !fx.enabled {
            return;
        }
        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
            for (name, v) in LOOKS {
                let look = settings::FxPrefs {
                    enabled: true,
                    sharpen: v[0],
                    contrast: v[1],
                    saturation: v[2],
                    vibrance: v[3],
                    temperature: v[4],
                    vignette: v[5],
                    grain: v[6],
                    bloom: v[7],
                    ao: v[8],
                    reflect: v[9],
                    dof: v[10],
                    brightness: 0.0,
                    gamma: 1.0,
                    ..fx.clone()
                };
                if widgets::pill(ui, name, None, fx == look).clicked() {
                    fx = look;
                }
            }
        });
        ui.add_space(8.0);
        widgets::toggle_row(ui, "Smooth edges (FXAA)", "Softens jagged edges for very little GPU time.", &mut fx.fxaa);
        ui.add_space(6.0);
        ui.add(egui::Label::new(RichText::new("Reflections, ambient shadows and background blur cost the most frame rate.").size(12.0).color(p.mute)).wrap());
        ui.add_space(6.0);
        egui::Grid::new("fx").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
            for (name, v, lo, hi) in [
                ("Reflections", &mut fx.reflect, 0.0, 1.0),
                ("Ambient shadows", &mut fx.ao, 0.0, 1.0),
                ("Background blur", &mut fx.dof, 0.0, 1.0),
                ("Bloom", &mut fx.bloom, 0.0, 1.0),
                ("Sharpen", &mut fx.sharpen, 0.0, 1.0),
                ("Brightness", &mut fx.brightness, -0.5, 0.5),
                ("Contrast", &mut fx.contrast, 0.5, 1.5),
                ("Gamma", &mut fx.gamma, 0.5, 2.0),
                ("Saturation", &mut fx.saturation, 0.0, 2.0),
                ("Vibrance", &mut fx.vibrance, -1.0, 1.0),
                ("Temperature", &mut fx.temperature, -1.0, 1.0),
                ("Vignette", &mut fx.vignette, 0.0, 1.0),
                ("Film grain", &mut fx.grain, 0.0, 1.0),
            ] {
                ui.label(RichText::new(name).size(12.0).color(p.dim));
                ui.add(egui::Slider::new(v, lo..=hi).step_by(0.01).fixed_decimals(2));
                ui.end_row();
            }
        });
        ui.add_space(16.0);
        widgets::line(ui);
        ui.add_space(12.0);
        reshade_presets(st, ui, &mut fx);
    });
    if fx != s.fx {
        if let Err(e) = layer::save(&fx) {
            tracing::warn!("couldn't save the shader settings: {e:#}");
        }
        SETTINGS.update(|x| x.fx = fx);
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

/// Emoji set: Roblox's own (Twemoji), a downloadable set, or the user's font.
fn emoji_card(st: &mut State, ui: &mut Ui) {
    use ruvai_core::engine::emoji;
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    if let Some((id, t)) = &mut st.emoji_job {
        if let Some(r) = t.take() {
            let id = id.clone();
            st.emoji_job = None;
            st.emoji_msg = Some(match r {
                Ok(()) => {
                    SETTINGS.update(|x| x.mods.emoji = Some(id.clone()));
                    (false, format!("Emoji set to {}. Applies from the next launch.", emoji::preset(&id).map_or(id.as_str(), |p| p.name)))
                }
                Err(e) => (true, format!("Couldn't get the emoji set: {e}")),
            });
        }
    }
    let current = settings::settings().mods.emoji;
    card(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            widgets::icon(ui, ic::PARTY_POPPER, 14.0, p.fg);
            ui.label(medium("Emoji", 13.0));
        });
        ui.label(RichText::new("The emoji in chat, names and game titles. Roblox draws colour fonts of the COLR v0 kind only.").size(12.0).color(p.mute));
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            let busy = st.emoji_job.is_some();
            let pick = |on: bool| if on { Variant::Primary } else { Variant::Secondary };
            if btn(ui, pick(current.is_none()), None, "Roblox (Twemoji)").clicked() && !busy {
                SETTINGS.update(|x| x.mods.emoji = None);
                st.emoji_msg = Some((false, "Back to Roblox's emoji.".into()));
            }
            for preset in emoji::PRESETS {
                let on = current.as_deref() == Some(preset.id);
                let label = if busy && st.emoji_job.as_ref().is_some_and(|(id, _)| id == preset.id) { format!("Downloading {}…", preset.name) } else { preset.name.to_string() };
                if btn(ui, pick(on), None, &label).clicked() && !busy && !on {
                    let id = preset.id.to_string();
                    let task_id = id.clone();
                    st.emoji_job = Some((id, crate::rt::Task::spawn(&ctx, async move { emoji::fetch(&task_id).await.map(|_| ()) })));
                }
            }
            let custom = current.as_deref() == Some(emoji::CUSTOM);
            if btn(ui, pick(custom), None, if custom { "Your font ✓" } else { "Pick a font…" }).clicked() && !busy {
                if let Some(path) = rfd::FileDialog::new().add_filter("TrueType font", &["ttf"]).pick_file() {
                    st.emoji_msg = Some(match emoji::import(&path) {
                        Ok(()) => {
                            SETTINGS.update(|x| x.mods.emoji = Some(emoji::CUSTOM.into()));
                            (false, "Emoji font set. Applies from the next launch.".into())
                        }
                        Err(e) => (true, format!("Can't use that font: {e}")),
                    });
                }
            }
        });
        if let Some(preset) = current.as_deref().and_then(emoji::preset) {
            ui.add_space(4.0);
            ui.label(RichText::new(preset.credit).size(11.0).color(p.mute));
        }
        if let Some((err, m)) = &st.emoji_msg {
            ui.add_space(6.0);
            widgets::notice(ui, m.clone(), *err);
        }
    });
}
