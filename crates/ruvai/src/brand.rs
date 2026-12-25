//! Ruvai's mark and wordmark (where Kuro draws its 黒 glyph). The mark is a
//! glowing violet diamond outline with a smaller solid diamond inside, in the
//! theme's text colour; resources/icon.svg is the same shape.

use egui::{Align2, Color32, Painter, Pos2, Rect, Shape, Stroke, pos2};

pub fn paint_mark(p: &Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) / 2.0;
    let diamond = |s: f32, dy: f32| -> Vec<Pos2> { vec![pos2(c.x, c.y - s + dy), pos2(c.x + s, c.y + dy), pos2(c.x, c.y + s + dy), pos2(c.x - s, c.y + dy)] };
    let w = (r * 0.17).max(1.4);
    // Pale and glowing on dark, a deeper violet where text is dark.
    let on_dark = color.r() > 127;
    let ring = if on_dark { Color32::from_rgb(217, 200, 255) } else { Color32::from_rgb(110, 62, 240) };
    if on_dark {
        for (wide, alpha) in [(3.4, 0.10), (2.5, 0.16), (1.7, 0.28)] {
            p.add(Shape::closed_line(diamond(r - w / 2.0, 0.0), Stroke::new(w * wide, Color32::from_rgb(139, 92, 255).gamma_multiply(alpha))));
        }
    }
    p.add(Shape::closed_line(diamond(r - w / 2.0, 0.0), Stroke::new(w, ring)));
    p.add(Shape::convex_polygon(diamond(r * 0.36, 0.0), color, Stroke::NONE));
}

/// "RUVAI" in small caps with wide tracking, left edge at `left`, centred on `left.y`.
pub fn paint_wordmark(p: &Painter, left: Pos2, size: f32, color: Color32) -> Rect {
    let mut job = egui::text::LayoutJob::default();
    job.append(
        "RUVAI",
        0.0,
        egui::TextFormat { font_id: crate::widgets::font_semibold(size), color, extra_letter_spacing: size * 0.35, ..Default::default() },
    );
    let g = p.layout_job(job);
    let rect = Align2::LEFT_CENTER.anchor_size(left, g.size());
    p.galley(rect.min, g, color);
    rect
}
