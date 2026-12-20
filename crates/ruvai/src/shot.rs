//! Debug aid: `RUVAI_SCREENSHOT=/path.png ruvai --page <name>` saves a
//! screenshot of the window once the page has settled, then quits.

use std::sync::atomic::{AtomicU32, Ordering};

static FRAMES: AtomicU32 = AtomicU32::new(0);

pub fn tick(ctx: &egui::Context) {
    let Ok(path) = std::env::var("RUVAI_SCREENSHOT") else { return };
    let wait: u32 = std::env::var("RUVAI_SCREENSHOT_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(120);
    let n = FRAMES.fetch_add(1, Ordering::Relaxed);
    ctx.request_repaint_after(std::time::Duration::from_millis(50));
    if n == wait {
        let c = ctx.clone();
        ctx.request_screenshot(move |img| {
            let [w, h] = img.resolution();
            let rgba: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_array()).collect();
            if let Some(buf) = image::RgbaImage::from_raw(w as u32, h as u32, rgba) {
                let _ = buf.save(&path);
            }
            c.send_viewport_cmd(egui::ViewportCommand::Close);
            c.request_repaint();
        });
    }
}

/// True during a screenshot run.
pub fn active() -> bool {
    std::env::var_os("RUVAI_SCREENSHOT").is_some()
}

fn env_pair(name: &str) -> Option<(f32, f32)> {
    let v = std::env::var(name).ok()?;
    let (a, b) = v.split_once(',').unwrap_or((v.as_str(), "0"));
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

/// A screenshot run with a fake pointer or scroll.
pub fn scripted() -> bool {
    active() && (std::env::var_os("RUVAI_SCREENSHOT_POINTER").is_some() || std::env::var_os("RUVAI_SCREENSHOT_SCROLL").is_some())
}

/// Replace real input with the scripted pointer and scroll.
pub fn input(raw: &mut egui::RawInput) {
    if !active() {
        return;
    }
    raw.events.clear();
    let n = FRAMES.load(Ordering::Relaxed);
    if let Some((x, y)) = env_pair("RUVAI_SCREENSHOT_POINTER") {
        raw.events.push(egui::Event::PointerMoved(egui::pos2(x, y)));
    }
    // Scroll in steps over the first frames, once the page has content.
    if let Some((dy, _)) = env_pair("RUVAI_SCREENSHOT_SCROLL") {
        if (140..160).contains(&n) {
            raw.events.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -dy / 20.0), modifiers: Default::default(), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel });
        }
    }
    if let Some(click_at) = std::env::var("RUVAI_SCREENSHOT_CLICK_FRAME").ok().and_then(|v| v.parse::<u32>().ok()) {
        if let Some((x, y)) = env_pair("RUVAI_SCREENSHOT_POINTER") {
            if n == click_at || n == click_at + 1 {
                raw.events.push(egui::Event::PointerButton { pos: egui::pos2(x, y), button: egui::PointerButton::Primary, pressed: n == click_at, modifiers: Default::default() });
            }
        }
    }
}
