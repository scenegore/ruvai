//! Ruvai: a Roblox client and account manager.
//!
//! `ruvai`                      open the app
//! `ruvai roblox-player:...`    launch a browser link (when registered as handler)
//! `ruvai --hidden`             start minimised (start with the system)

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod art;
mod motion;
mod background;
mod brand;
mod drawer;
mod icon_codes;
mod palette;
mod picker;
mod shot;
mod sound;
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
    #[cfg(target_os = "linux")]
    {
        ruvai_core::engine::fx::adopt();
        ruvai_core::overlay::start();
    }
    let uri = args.iter().find(|a| a.to_ascii_lowercase().starts_with("roblox")).cloned();
    let hidden = args.iter().any(|a| a == "--hidden");
    let start_page = args.iter().position(|a| a == "--page").and_then(|i| args.get(i + 1)).cloned();

    let icon = image::load_from_memory(include_bytes!("../../../resources/icon.png"))
        .ok()
        .map(|i| {
            let i = i.to_rgba8();
            egui::IconData { width: i.width(), height: i.height(), rgba: i.into_raw() }
        });
    // Compact layouts start small; Kuro's classic sidebar needs more room.
    if ruvai_core::settings::needs_flag_migration() {
        ruvai_core::settings::SETTINGS.update(|s| {
            ruvai_core::settings::migrate_flags(s);
        });
    }
    let classic = ruvai_core::settings::settings().layout == "classic";
    let (size, min) = if classic { ([1280.0, 820.0], [900.0, 600.0]) } else { ([1100.0, 660.0], [760.0, 500.0]) };
    // Screenshot runs can pick the window size: RUVAI_SCREENSHOT_SIZE=w,h.
    let size = std::env::var("RUVAI_SCREENSHOT_SIZE").ok().filter(|_| crate::shot::active()).and_then(|v| {
        let (w, h) = v.split_once(',')?;
        Some([w.trim().parse().ok()?, h.trim().parse().ok()?])
    }).unwrap_or(size);
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Ruvai")
        .with_app_id("org.ruvai.Ruvai")
        .with_inner_size(size)
        .with_min_inner_size(min)
        .with_decorations(false)
        .with_visible(!hidden);
    if let Some(i) = icon {
        viewport = viewport.with_icon(std::sync::Arc::new(i));
    }
    eframe::run_native(
        "Ruvai",
        eframe::NativeOptions { viewport, persist_window: !crate::shot::active(), ..Default::default() },
        Box::new(move |cc| {
            let mut a = app::App::new(cc);
            if start_page.as_deref() == Some("onboarding") {
                a.start_onboarding();
                // Screenshots: jump to a step.
                if let (Some(ob), Some(n)) = (a.onboarding.as_mut(), std::env::var("RUVAI_ONBOARD_STEP").ok().and_then(|v| v.parse().ok())) {
                    ob.step = n;
                }
            } else if let Some(r) = start_page.as_deref().and_then(app::Route::from_name) {
                a.open(r);
            }
            if let Some(u) = uri {
                a.launch_raw(u);
            }
            Ok(Box::new(a))
        }),
    )
}
