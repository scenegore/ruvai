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
