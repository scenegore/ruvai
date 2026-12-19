//! Look: OLED black base with one accent colour (Kuro's themes, same ids).

use egui::{Color32, CornerRadius, Stroke, Visuals};

pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub border: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
}

pub const THEMES: &[(&str, &str)] = &[
    ("oled", "OLED"),
    ("graphite", "Graphite"),
    ("midnight", "Midnight"),
    ("sakura", "Sakura"),
    ("matrix", "Matrix"),
    ("ember", "Ember"),
    ("arctic", "Arctic"),
    ("violet", "Violet"),
    ("ocean", "Ocean"),
    ("moss", "Moss"),
    ("crimson", "Crimson"),
    ("slate", "Slate"),
    ("sand", "Sand"),
    ("custom", "Custom"),
];

pub fn hex(c: &str) -> Color32 {
    let n = u32::from_str_radix(c.trim().trim_start_matches('#'), 16).unwrap_or(0x7ee0ff);
    Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8)
}

pub fn palette(theme: &str, custom_accent: &str) -> Palette {
    let (accent, bg) = match theme {
        "graphite" => ("#c8c8c8", "#121212"),
        "midnight" => ("#7aa2ff", "#05070f"),
        "sakura" => ("#ff9ecb", "#0d0609"),
        "matrix" => ("#4dff88", "#020703"),
        "ember" => ("#ff8a4c", "#0c0603"),
        "arctic" => ("#9be7ff", "#050a0d"),
        "violet" => ("#b48cff", "#08050d"),
        "ocean" => ("#3fb8ff", "#03080d"),
        "moss" => ("#a5d46a", "#060904"),
        "crimson" => ("#ff4d5e", "#0d0405"),
        "slate" => ("#94a8c0", "#0a0c10"),
        "sand" => ("#e8c98a", "#0d0b07"),
        "custom" => (custom_accent, "#000000"),
        _ => ("#7ee0ff", "#000000"),
    };
    let bg = hex(bg);
    let lift = |c: Color32, n: u8| Color32::from_rgb(c.r().saturating_add(n), c.g().saturating_add(n), c.b().saturating_add(n));
    Palette {
        bg,
        panel: lift(bg, 8),
        card: lift(bg, 16),
        card_hover: lift(bg, 26),
        border: lift(bg, 34),
        text: Color32::from_rgb(235, 235, 240),
        muted: Color32::from_rgb(140, 142, 152),
        accent: hex(accent),
    }
}

pub fn apply(ctx: &egui::Context, theme: &str, custom_accent: &str, scale: f32) {
    let p = palette(theme, custom_accent);
    let mut v = Visuals::dark();
    v.panel_fill = p.bg;
    v.window_fill = p.panel;
    v.extreme_bg_color = p.panel;
    v.faint_bg_color = p.card;
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.accent.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(1.0, p.accent);
    v.window_stroke = Stroke::new(1.0, p.border);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(10);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = CornerRadius::same(8);
    }
    v.widgets.noninteractive.bg_fill = p.card;
    v.widgets.noninteractive.weak_bg_fill = p.card;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    v.widgets.inactive.bg_fill = p.card;
    v.widgets.inactive.weak_bg_fill = p.card;
    v.widgets.hovered.bg_fill = p.card_hover;
    v.widgets.hovered.weak_bg_fill = p.card_hover;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.accent.gamma_multiply(0.6));
    v.widgets.active.bg_fill = p.accent.gamma_multiply(0.4);
    v.widgets.active.weak_bg_fill = p.accent.gamma_multiply(0.4);
    ctx.set_visuals(v);
    ctx.global_style_mut(|s| {
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.spacing.button_padding = egui::vec2(12.0, 6.0);
    });
    ctx.set_zoom_factor(scale.clamp(0.6, 2.5));
}
