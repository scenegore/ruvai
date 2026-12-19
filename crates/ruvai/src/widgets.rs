//! Shared widgets and formatting.

use crate::theme::Palette;
use egui::{Color32, CornerRadius, RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::api::games::GameCard;
use ruvai_core::api::social::Presence;

pub fn pal(_ui: &Ui) -> Palette {
    let s = ruvai_core::settings::settings();
    crate::theme::palette(&s.theme, &s.custom_accent)
}

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let p = pal(ui);
    egui::Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(12)
        .show(ui, add)
        .inner
}

pub fn heading(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(22.0).strong());
}

pub fn section(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    ui.label(RichText::new(text).size(15.0).strong());
}

pub fn muted(ui: &mut Ui, text: impl Into<String>) {
    let p = pal(ui);
    ui.label(RichText::new(text.into()).color(p.muted));
}

pub fn small(ui: &mut Ui, text: impl Into<String>) {
    let p = pal(ui);
    ui.label(RichText::new(text.into()).color(p.muted).size(12.0));
}

pub fn primary(ui: &mut Ui, text: &str) -> egui::Response {
    let p = pal(ui);
    ui.add(egui::Button::new(RichText::new(text).color(Color32::BLACK).strong()).fill(p.accent).corner_radius(8))
}

pub fn danger(ui: &mut Ui, text: &str) -> egui::Response {
    ui.add(egui::Button::new(RichText::new(text).color(Color32::WHITE)).fill(Color32::from_rgb(150, 40, 50)).corner_radius(8))
}

/// An image from a URL (or a grey box while there is none).
pub fn image(ui: &mut Ui, url: Option<&str>, size: Vec2, radius: u8) -> egui::Response {
    match url {
        Some(u) => ui.add(egui::Image::new(u.to_string()).fit_to_exact_size(size).corner_radius(radius).sense(Sense::click())),
        None => {
            let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
            ui.painter().rect_filled(rect, radius, pal(ui).card_hover);
            resp
        }
    }
}

pub fn avatar(ui: &mut Ui, url: Option<&str>, size: f32) -> egui::Response {
    image(ui, url, Vec2::splat(size), (size / 2.0) as u8)
}

pub fn presence_color(p: Presence) -> Color32 {
    match p {
        Presence::InGame => Color32::from_rgb(80, 200, 120),
        Presence::InStudio => Color32::from_rgb(255, 170, 60),
        Presence::Online => Color32::from_rgb(70, 160, 255),
        _ => Color32::from_gray(90),
    }
}

pub fn dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.0, color);
}

/// A game card. Returns (clicked, play_clicked).
pub fn game_tile(ui: &mut Ui, g: &GameCard, width: f32) -> (bool, bool) {
    let p = pal(ui);
    let mut play = false;
    let resp = ui
        .allocate_ui(Vec2::new(width, width + 62.0), |ui| {
            ui.set_width(width);
            ui.vertical(|ui| {
                let r = image(ui, g.icon.as_deref(), Vec2::splat(width), 12);
                if r.hovered() {
                    let btn = egui::Rect::from_center_size(r.rect.center(), Vec2::new(64.0, 30.0));
                    let b = ui.put(btn, egui::Button::new(RichText::new("▶ Play").color(Color32::BLACK).strong()).fill(p.accent));
                    play = b.clicked();
                }
                ui.add(egui::Label::new(RichText::new(&g.name).strong()).truncate());
                let mut meta = vec![];
                if let Some(r) = g.rating() {
                    meta.push(format!("👍 {r}%"));
                }
                if let Some(n) = g.player_count {
                    meta.push(format!("👥 {}", num(n as i64)));
                }
                if let Some(genre) = &g.genre {
                    meta.push(genre.clone());
                }
                ui.label(RichText::new(meta.join("  ·  ")).size(11.0).color(p.muted));
                r
            })
            .inner
        })
        .inner;
    (resp.clicked() && !play, play)
}

/// Horizontal or wrapped grid of game tiles. Returns (opened, played).
pub fn game_grid(ui: &mut Ui, games: &[GameCard], width: f32) -> (Option<GameCard>, Option<GameCard>) {
    let (mut open, mut play) = (None, None);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
        for g in games {
            let (o, pl) = game_tile(ui, g, width);
            if o {
                open = Some(g.clone());
            }
            if pl {
                play = Some(g.clone());
            }
        }
    });
    (open, play)
}

pub fn game_row(ui: &mut Ui, id: &str, games: &[GameCard]) -> (Option<GameCard>, Option<GameCard>) {
    let (mut open, mut play) = (None, None);
    egui::ScrollArea::horizontal().id_salt(id).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            for g in games {
                let (o, pl) = game_tile(ui, g, 132.0);
                if o {
                    open = Some(g.clone());
                }
                if pl {
                    play = Some(g.clone());
                }
            }
        });
    });
    (open, play)
}

pub fn loading(ui: &mut Ui) {
    ui.horizontal(|ui| {
        ui.spinner();
        muted(ui, "Loading…");
    });
}

/// Shows an error with a Retry button. Returns true if Retry was pressed.
pub fn error(ui: &mut Ui, msg: &str) -> bool {
    let mut retry = false;
    card(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("⚠").color(Color32::from_rgb(255, 120, 100)));
            ui.label(msg);
            retry = ui.button("Retry").clicked();
        });
    });
    retry
}

pub fn empty(ui: &mut Ui, msg: &str) {
    ui.add_space(20.0);
    ui.vertical_centered(|ui| muted(ui, msg));
}

pub fn stat(ui: &mut Ui, label: &str, value: String) {
    card(ui, |ui| {
        ui.set_min_width(130.0);
        ui.vertical(|ui| {
            small(ui, label);
            ui.label(RichText::new(value).size(20.0).strong());
        });
    });
}

// ── Formatting ──────────────────────────────────────────────────────────────

pub fn num(n: i64) -> String {
    let a = n.unsigned_abs() as f64;
    let sign = if n < 0 { "-" } else { "" };
    if a >= 1e9 {
        format!("{sign}{:.1}B", a / 1e9)
    } else if a >= 1e6 {
        format!("{sign}{:.1}M", a / 1e6)
    } else if a >= 1e4 {
        format!("{sign}{:.1}K", a / 1e3)
    } else {
        format!("{n}")
    }
}

pub fn commas(n: i64) -> String {
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

pub fn robux(n: i64) -> String {
    format!("R$ {}", commas(n))
}

pub fn duration(ms: i64) -> String {
    let m = ms / 60_000;
    if m < 1 {
        format!("{}s", ms / 1000)
    } else if m < 60 {
        format!("{m}m")
    } else {
        format!("{}h {}m", m / 60, m % 60)
    }
}

pub fn ago_ms(ts: i64) -> String {
    let d = ruvai_core::accounts::now_ms() - ts;
    if d < 60_000 {
        "just now".into()
    } else if d < 3_600_000 {
        format!("{}m ago", d / 60_000)
    } else if d < 86_400_000 {
        format!("{}h ago", d / 3_600_000)
    } else {
        format!("{}d ago", d / 86_400_000)
    }
}

pub fn ago_iso(iso: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(iso).map(|d| ago_ms(d.timestamp_millis())).unwrap_or_default()
}

pub fn date(iso: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(iso).map(|d| d.format("%b %e, %Y").to_string()).unwrap_or_else(|_| iso.chars().take(10).collect())
}
