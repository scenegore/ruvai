//! Ruvai: a Roblox client and account manager.
//!
//! `ruvai`                      open the app
//! `ruvai roblox-player:...`    launch a browser link (when registered as handler)
//! `ruvai --hidden`             start minimised (start with the system)

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod background;
mod pages;
mod rt;
mod theme;
mod widgets;

fn main() -> eframe::Result {
    tracing_subscriber::fmt().with_env_filter(tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "ruvai=info,ruvai_core=info".into())).init();
    if let Err(e) = ruvai_core::paths::ensure_dirs() {
        eprintln!("Ruvai can't create its data folder: {e}");
    }
    // Core code spawns Tokio tasks from the UI thread, so keep the runtime entered.
    let _guard = rt::RT.enter();

    let args: Vec<String> = std::env::args().skip(1).collect();
    let uri = args.iter().find(|a| a.to_ascii_lowercase().starts_with("roblox")).cloned();
    let hidden = args.iter().any(|a| a == "--hidden");
    let start_page = args.iter().position(|a| a == "--page").and_then(|i| args.get(i + 1)).cloned();

    let icon = image::load_from_memory(include_bytes!("../../../resources/icon.png"))
        .ok()
        .map(|i| {
            let i = i.to_rgba8();
            egui::IconData { width: i.width(), height: i.height(), rgba: i.into_raw() }
        });
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Ruvai")
        .with_app_id("org.ruvai.Ruvai")
        .with_inner_size([1280.0, 820.0])
        .with_min_inner_size([900.0, 600.0])
        .with_visible(!hidden);
    if let Some(i) = icon {
        viewport = viewport.with_icon(std::sync::Arc::new(i));
    }
    eframe::run_native(
        "Ruvai",
        eframe::NativeOptions { viewport, ..Default::default() },
        Box::new(move |cc| {
            let mut a = app::App::new(cc);
            if let Some(r) = start_page.as_deref().and_then(app::Route::from_name) {
                a.open(r);
            }
            if let Some(u) = uri {
                a.launch_raw(u);
            }
            Ok(Box::new(a))
        }),
    )
}
