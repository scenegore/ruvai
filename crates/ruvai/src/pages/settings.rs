use crate::app::{App, NAV};
use crate::rt::{Remote, Task};
use crate::widgets::{self, card, muted, section, small};
use egui::Ui;
use ruvai_core::engine::{EngineKind, no_progress, sober};
use ruvai_core::settings::{self, SETTINGS, Settings};

#[derive(Default)]
pub struct State {
    sober: Remote<sober::SoberStatus>,
    installing: Option<Task<()>>,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    st.sober.poll();
    if let Some(t) = &mut st.installing {
        if let Some(r) = t.take() {
            st.installing = None;
            match r {
                Ok(()) => app.toast("success", "Sober installed", ""),
                Err(e) => app.toast("error", "Sober install failed", e),
            }
            st.sober.load(&ctx, async { Ok(sober::status().await) });
        }
    }
    widgets::heading(ui, "Settings");
    let before = settings::settings();
    let mut s = before.clone();

    section(ui, "Game engine");
    card(ui, |ui| {
        let current = EngineKind::current();
        ui.horizontal(|ui| {
            ui.label("Run Roblox with");
            egui::ComboBox::from_id_salt("engine")
                .selected_text(if s.engine == "auto" { format!("Automatic ({})", EngineKind::platform_default().label()) } else { current.label().to_string() })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut s.engine, "auto".to_string(), "Automatic");
                    for k in EngineKind::available() {
                        ui.selectable_value(&mut s.engine, k.id().to_string(), k.label());
                    }
                });
        });
        if current == EngineKind::Sober || (cfg!(target_os = "linux") && s.engine == "auto") {
            st.sober.ensure(&ctx, || async { Ok(sober::status().await) });
            match &st.sober.data {
                Some(sober::SoberStatus::Installed { version }) => muted(ui, format!("Sober {version} is installed.")),
                Some(sober::SoberStatus::NotInstalled) => {
                    ui.horizontal(|ui| {
                        muted(ui, "Sober isn't installed.");
                        if ui.add_enabled(st.installing.is_none(), egui::Button::new("Install from Flathub")).clicked() {
                            st.installing = Some(Task::spawn(&ctx, async { sober::install(&no_progress()).await }));
                        }
                        if st.installing.is_some() {
                            ui.spinner();
                        }
                    });
                }
                Some(sober::SoberStatus::NoFlatpak) => muted(ui, "Flatpak isn't available, so Sober can't run. Install flatpak from your distribution first."),
                None => widgets::loading(ui),
            }
            ui.checkbox(&mut s.sober_isolate_profiles, "Separate Sober data per account").on_hover_text("Needed to run several accounts at once. Large game files are shared through hard links, so this takes little disk space.");
            ui.checkbox(&mut s.sober_private_bus, "Private session bus per instance").on_hover_text("Stops a second Sober window from handing its launch to the first one.");
            ui.checkbox(&mut s.sober_use_opengl, "Use OpenGL instead of Vulkan").on_hover_text("Try this if Roblox shows a black screen.");
        }
        if current == EngineKind::Droid {
            small(ui, "The native runtime is a research preview and can't run games yet; launches will explain why.");
        }
        ui.checkbox(&mut s.multi_instance, "Allow several Roblox windows at once");
        ui.checkbox(&mut s.warm_start, "Warm start: keep Roblox's files cached and sign-ins ready for fast joins").on_hover_text("Ruvai pre-loads the game files into memory and pre-fetches a sign-in ticket when you hover Play. No Roblox process runs in the background.");
        if s.warm_start {
            let w = ruvai_core::warm::status();
            small(ui, format!(
                "{} · {} MB cached{}",
                if w.engine_ready { "Engine ready" } else { "Preparing engine" },
                w.files_cached_mb,
                w.last_warm.map(|t| format!(" · warmed {}", widgets::ago_ms(t))).unwrap_or_default()
            ));
        }
    });

    section(ui, "While playing");
    card(ui, |ui| {
        ui.checkbox(&mut s.close_on_leave, "Close Roblox when you leave a game");
        ui.checkbox(&mut s.auto_reconnect, "Reconnect automatically after a disconnect");
        ui.checkbox(&mut s.rejoin_on_crash, "Rejoin the same server if Roblox crashes");
        ui.checkbox(&mut s.smart_rejoin, "Smart rejoin: pick a fresh server if the old one is full or gone");
        ui.checkbox(&mut s.rename_windows, "Name each Roblox window after its account (Windows)");
        ui.checkbox(&mut s.discord_rpc, "Show the game you're playing on Discord");
        if s.discord_rpc {
            ui.horizontal(|ui| {
                ui.label("Discord application id");
                ui.add(egui::TextEdit::singleline(&mut s.discord_client_id).hint_text("default").desired_width(200.0));
            });
        }
        ui.horizontal(|ui| {
            ui.checkbox(&mut s.session_timer.enabled, "Remind me after");
            ui.add(egui::DragValue::new(&mut s.session_timer.minutes).range(5..=600).suffix(" min"));
            small(ui, "of play");
        });
    });

    section(ui, "Notifications");
    card(ui, |ui| {
        let n = &mut s.notifications;
        ui.checkbox(&mut n.enabled, "Desktop notifications");
        ui.add_enabled_ui(n.enabled, |ui| {
            ui.checkbox(&mut n.friend_online, "Friend comes online");
            ui.checkbox(&mut n.friend_in_game, "Friend joins a game");
            ui.checkbox(&mut n.friend_requests, "Friend requests");
            ui.checkbox(&mut n.trades, "New trades");
            ui.checkbox(&mut n.chat, "Chat messages");
        });
        ui.checkbox(&mut s.account_watch, "Warn me when a saved account gets signed out");
        ui.checkbox(&mut s.price_alerts, "Price alerts for tracked items");
    });

    section(ui, "Look");
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label("Theme");
            egui::ComboBox::from_id_salt("theme").selected_text(crate::theme::THEMES.iter().find(|t| t.0 == s.theme).map(|t| t.1).unwrap_or("Custom")).show_ui(ui, |ui| {
                for (id, label) in crate::theme::THEMES {
                    ui.selectable_value(&mut s.theme, id.to_string(), *label);
                }
            });
            ui.label("Accent");
            let c = crate::theme::hex(&s.custom_accent);
            let mut rgb = [c.r(), c.g(), c.b()];
            if ui.color_edit_button_srgb(&mut rgb).changed() {
                s.custom_accent = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
            }
        });
        ui.horizontal(|ui| {
            ui.label("Size");
            ui.add(egui::Slider::new(&mut s.ui_scale, 0.75..=1.75).step_by(0.05));
        });
        ui.label("Sidebar");
        ui.horizontal_wrapped(|ui| {
            for (_, items) in NAV {
                for (route, _, key) in *items {
                    if matches!(route, crate::app::Route::Home | crate::app::Route::Settings) {
                        continue;
                    }
                    let mut shown = !s.sidebar.hidden.iter().any(|h| h == key);
                    if ui.checkbox(&mut shown, *key).changed() {
                        if shown {
                            s.sidebar.hidden.retain(|h| h != key);
                        } else {
                            s.sidebar.hidden.push(key.to_string());
                        }
                    }
                }
            }
        });
    });

    section(ui, "Data");
    card(ui, |ui| {
        ui.horizontal(|ui| {
            muted(ui, ruvai_core::paths::root().display().to_string());
            if ui.button("Open data folder").clicked() {
                let _ = open::that(ruvai_core::paths::root());
            }
        });
        small(ui, "Backups and Kuro import are on the Accounts page.");
        small(ui, format!("Ruvai {}", env!("CARGO_PKG_VERSION")));
    });

    if s != before {
        save(s);
    }
}

fn save(s: Settings) {
    SETTINGS.set(s);
}
