//! Look: the same tokens and themes as Kuro's stylesheet. "fg" doubles as the
//! accent (primary buttons, active nav, toggles) and "ink" is the canvas.

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle, Visuals};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Palette {
    pub ink: Color32,
    pub panel: Color32,
    pub raise: Color32,
    pub hover: Color32,
    pub line: Color32,
    pub line_strong: Color32,
    pub fg: Color32,
    pub dim: Color32,
    pub mute: Color32,
    pub light: bool,
    // Older names the pages still use.
    pub bg: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    /// The bold highlight (Play, active page, glows) and text that reads on it.
    pub hi: Color32,
    pub hi_fg: Color32,
}

/// (id, name, light). Same order as Kuro's theme picker.
pub const THEMES: &[(&str, &str, bool)] = &[
    ("oled", "OLED", false),
    ("graphite", "Graphite", false),
    ("slate", "Slate", false),
    ("midnight", "Midnight", false),
    ("violet", "Violet", false),
    ("ocean", "Ocean", false),
    ("matrix", "Matrix", false),
    ("moss", "Moss", false),
    ("ember", "Ember", false),
    ("crimson", "Crimson", false),
    ("sakura", "Sakura", false),
    ("paper", "Paper", true),
    ("sand", "Sand", true),
    ("arctic", "Arctic", true),
    ("lavender", "Lavender", true),
    ("mint", "Mint", true),
    ("custom", "Custom", false),
];

pub fn hex(c: &str) -> Color32 {
    let n = u32::from_str_radix(c.trim().trim_start_matches('#'), 16).unwrap_or(0xffffff);
    Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)
}

/// `a` mixed into `b` at `t` (0..1 of `a`), like CSS color-mix.
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let m = |x: u8, y: u8| (x as f32 * t + y as f32 * (1.0 - t)).round() as u8;
    Color32::from_rgb(m(a.r(), b.r()), m(a.g(), b.g()), m(a.b(), b.b()))
}

pub fn palette(theme: &str, custom_accent: &str) -> Palette {
    // ink, panel, raise, hover, line, line-strong, fg, dim, mute
    let t: [&str; 9] = match theme {
        "graphite" => ["#121212", "#181818", "#1f1f1f", "#2a2a2a", "#2a2a2a", "#3a3a3a", "#f2f2f2", "#b0b0b0", "#7a7a7a"],
        "paper" => ["#ffffff", "#fafafa", "#f2f2f2", "#ebebeb", "#e5e5e5", "#d0d0d0", "#0a0a0a", "#4a4a4a", "#8a8a8a"],
        "midnight" => ["#05070f", "#0a0e1c", "#10162a", "#182038", "#1a2340", "#283357", "#9db8ff", "#a7b1cc", "#5d6886"],
        "sakura" => ["#0d0709", "#140b0f", "#1c1015", "#26161d", "#2a1820", "#3d2430", "#ffb3cf", "#d8b3c1", "#8a6574"],
        "matrix" => ["#000000", "#030803", "#071107", "#0c1a0c", "#0f2410", "#17361a", "#4dff7a", "#8fcf9c", "#3f7a4c"],
        "ember" => ["#0a0603", "#110a05", "#1a0f07", "#24150a", "#2a190c", "#3d2512", "#ffb056", "#d8b48f", "#8a6a4a"],
        "arctic" => ["#f4f8fb", "#eef3f8", "#e4ecf3", "#d9e4ee", "#d5e0ea", "#bccbd8", "#0e3a5c", "#3e5a72", "#7d93a6"],
        "violet" => ["#08050f", "#0e0a19", "#151024", "#1e1733", "#221a38", "#33285a", "#c4a8ff", "#b3a6d4", "#6d6390"],
        "ocean" => ["#020a0c", "#061215", "#0a1b1f", "#10262b", "#12292e", "#1c3d44", "#5fe3d0", "#9ccbc6", "#4f7d79"],
        "moss" => ["#070905", "#0d1009", "#13180e", "#1b2214", "#1e2616", "#2d3a20", "#c2d98a", "#b0bf95", "#6b7a52"],
        "crimson" => ["#0a0304", "#120607", "#1b090b", "#260d10", "#2b1013", "#43181d", "#ff6b73", "#d6a4a7", "#8a5a5e"],
        "slate" => ["#0e1116", "#141820", "#1a1f29", "#232a36", "#252c38", "#343d4d", "#e3e8f0", "#a3adbd", "#6a7486"],
        "sand" => ["#f6f1e7", "#f1ebdf", "#e9e1d2", "#e0d7c5", "#ddd3c0", "#c9bca4", "#3b2f22", "#6b5c49", "#9a8b75"],
        "lavender" => ["#f5f3fb", "#efecf8", "#e6e2f4", "#dcd6ef", "#dad4ec", "#c4bbe0", "#3e2f7a", "#5e5490", "#948cb8"],
        "mint" => ["#f1f8f5", "#ebf4f0", "#e0eee8", "#d4e8df", "#d1e4db", "#b4d2c4", "#134d3c", "#3d6b5c", "#7fa597"],
        _ => ["#000000", "#070707", "#0e0e0e", "#161616", "#1a1a1a", "#2b2b2b", "#ffffff", "#a3a3a3", "#666666"],
    };
    let [ink, panel, raise, mut hover, mut line, mut line_strong, mut fg, mut dim, mut mute] = t.map(hex);
    if theme == "custom" {
        fg = hex(custom_accent);
        dim = mix(fg, hex("#9a9a9a"), 0.55);
        mute = mix(fg, hex("#5a5a5a"), 0.30);
        line = mix(fg, hex("#141414"), 0.10);
        line_strong = mix(fg, hex("#222222"), 0.18);
        hover = mix(fg, hex("#111111"), 0.08);
    }
    let light = THEMES.iter().any(|(id, _, l)| *id == theme && *l);
    let hl = ruvai_core::settings::settings().highlight;
    let hi = if hl.len() == 7 && hl.starts_with('#') { hex(&hl) } else { fg };
    let lum = 0.2126 * hi.r() as f32 + 0.7152 * hi.g() as f32 + 0.0722 * hi.b() as f32;
    let hi_fg = if lum > 165.0 { Color32::from_rgb(10, 10, 12) } else { Color32::WHITE };
    Palette {
        ink,
        panel,
        raise,
        hover,
        line,
        line_strong,
        fg,
        dim,
        mute,
        light,
        bg: ink,
        card: panel,
        card_hover: hover,
        border: line,
        text: fg,
        muted: mute,
        accent: fg,
        hi,
        hi_fg,
    }
}

/// Positive / negative / warning colours that read on every theme.
pub const GOOD: Color32 = Color32::from_rgb(74, 222, 128);
pub const BAD: Color32 = Color32::from_rgb(248, 113, 113);
pub const WARN: Color32 = Color32::from_rgb(251, 191, 36);

pub const MEDIUM: &str = "medium";
pub const SEMIBOLD: &str = "semibold";
pub const ICONS: &str = "icons";

/// Which emoji the fonts were built with: (chosen set, Roblox version).
static FONTS_FOR: parking_lot::Mutex<Option<(Option<String>, Option<String>)>> = parking_lot::Mutex::new(None);

fn emoji_key() -> (Option<String>, Option<String>) {
    (ruvai_core::settings::settings().mods.emoji, ruvai_core::engine::roblox_apk::installed().map(|i| i.version))
}

/// Rebuild the fonts when the emoji set (or the Roblox version) changes.
/// Cheap to call every frame: it checks at most every 2 s.
pub fn refresh_fonts(ctx: &egui::Context) {
    let t = ctx.input(|i| i.time);
    let due = ctx.data_mut(|d| {
        let last = d.get_temp_mut_or_insert_with(egui::Id::unique("fonts-checked"), || t);
        let due = t - *last > 2.0;
        if due {
            *last = t;
        }
        due
    });
    if due && FONTS_FOR.lock().as_ref() != Some(&emoji_key()) {
        install_fonts(ctx);
    }
}

pub fn install_fonts(ctx: &egui::Context) {
    *FONTS_FOR.lock() = Some(emoji_key());
    let mut f = FontDefinitions::default();
    let add = |f: &mut FontDefinitions, name: &str, bytes: &'static [u8]| {
        f.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes)));
    };
    add(&mut f, "inter", include_bytes!("../../../resources/fonts/Inter-Regular.ttf"));
    add(&mut f, "inter-medium", include_bytes!("../../../resources/fonts/Inter-Medium.ttf"));
    add(&mut f, "inter-semibold", include_bytes!("../../../resources/fonts/Inter-SemiBold.ttf"));
    add(&mut f, "lucide", include_bytes!("../../../resources/fonts/lucide.ttf"));
    // Every emoji (game names are full of them), in one colour: egui draws
    // monochrome glyphs only. Noto Emoji, SIL OFL 1.1.
    add(&mut f, "noto-emoji", include_bytes!("../../../resources/fonts/NotoEmoji-Regular.ttf"));
    // The emoji the game shows (the chosen set, or Roblox's Twemoji), in
    // colour, ahead of everything but Inter. Noto Emoji stays as the
    // fallback for anything it lacks.
    let game_emoji = ruvai_core::engine::emoji::in_game_font();
    if let Some(b) = game_emoji {
        f.font_data.insert("game-emoji".into(), Arc::new(FontData::from_owned(b)));
    }
    // Proportional: Inter first, then egui's fallbacks (emoji, symbols), then
    // icons so a Lucide glyph can sit inside ordinary text.
    let fallbacks = f.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let has_game_emoji = f.font_data.contains_key("game-emoji");
    let chain = |first: &str| {
        // Lucide before the emoji: its icons sit in the Private Use Area,
        // where emoji fonts keep glyphs of their own.
        let mut v = vec![first.to_string(), "lucide".into()];
        if has_game_emoji {
            v.push("game-emoji".into());
        }
        v.extend(fallbacks.iter().cloned());
        v.push("noto-emoji".into());
        v
    };
    f.families.insert(FontFamily::Proportional, chain("inter"));
    f.families.insert(FontFamily::Name(MEDIUM.into()), chain("inter-medium"));
    f.families.insert(FontFamily::Name(SEMIBOLD.into()), chain("inter-semibold"));
    f.families.insert(FontFamily::Name(ICONS.into()), vec!["lucide".into()]);
    ctx.set_fonts(f);
}

static CURRENT: parking_lot::RwLock<Option<Palette>> = parking_lot::RwLock::new(None);

/// The palette in use (set by `apply`); cheap to call every frame.
pub fn current() -> Palette {
    if let Some(p) = *CURRENT.read() {
        return p;
    }
    let s = ruvai_core::settings::settings();
    palette(&s.theme, &s.custom_accent)
}

pub fn apply(ctx: &egui::Context, theme: &str, custom_accent: &str, scale: f32) {
    let p = palette(theme, custom_accent);
    *CURRENT.write() = Some(p);
    let mut v = if p.light { Visuals::light() } else { Visuals::dark() };
    v.panel_fill = p.ink;
    v.window_fill = p.panel;
    v.extreme_bg_color = p.ink;
    v.faint_bg_color = p.raise;
    v.override_text_color = Some(p.fg);
    v.weak_text_color = Some(p.mute);
    v.hyperlink_color = p.fg;
    v.selection.bg_fill = p.fg.gamma_multiply(0.25);
    v.selection.stroke = Stroke::new(1.0, p.fg);
    v.window_stroke = Stroke::new(1.0, p.line_strong);
    v.window_corner_radius = CornerRadius::same(16);
    v.menu_corner_radius = CornerRadius::same(12);
    v.window_shadow = egui::Shadow { offset: [0, 10], blur: 40, spread: 0, color: Color32::from_black_alpha(120) };
    v.popup_shadow = egui::Shadow { offset: [0, 6], blur: 24, spread: 0, color: Color32::from_black_alpha(90) };
    v.slider_trailing_fill = true;
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = p.panel;
    w.noninteractive.weak_bg_fill = p.panel;
    w.noninteractive.bg_stroke = Stroke::new(1.0, p.line);
    w.noninteractive.fg_stroke = Stroke::new(1.0, p.dim);
    w.inactive.bg_fill = p.raise;
    w.inactive.weak_bg_fill = p.raise;
    w.inactive.bg_stroke = Stroke::new(1.0, p.line_strong);
    w.inactive.fg_stroke = Stroke::new(1.0, p.fg);
    w.hovered.bg_fill = p.hover;
    w.hovered.weak_bg_fill = p.hover;
    w.hovered.bg_stroke = Stroke::new(1.0, p.line_strong);
    w.hovered.fg_stroke = Stroke::new(1.0, p.fg);
    w.hovered.expansion = 0.0;
    w.active.bg_fill = p.hover;
    w.active.weak_bg_fill = p.hover;
    w.active.bg_stroke = Stroke::new(1.0, p.fg);
    w.active.fg_stroke = Stroke::new(1.0, p.fg);
    w.active.expansion = 0.0;
    w.open.bg_fill = p.raise;
    w.open.weak_bg_fill = p.raise;
    w.open.bg_stroke = Stroke::new(1.0, p.line_strong);
    w.open.fg_stroke = Stroke::new(1.0, p.fg);
    for x in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        x.corner_radius = CornerRadius::same(8);
    }
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(12.0, 7.0);
        s.spacing.interact_size.y = 32.0;
        s.spacing.combo_height = 320.0;
        s.spacing.scroll = egui::style::ScrollStyle::floating();
        s.text_styles = [
            (TextStyle::Small, FontId::proportional(11.0)),
            (TextStyle::Body, FontId::proportional(13.0)),
            (TextStyle::Button, FontId::proportional(12.5)),
            (TextStyle::Heading, FontId::new(18.0, FontFamily::Name(SEMIBOLD.into()))),
            (TextStyle::Monospace, FontId::monospace(12.0)),
        ]
        .into();
    });
    ctx.set_zoom_factor(scale.clamp(0.6, 2.5));
}
