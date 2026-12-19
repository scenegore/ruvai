use crate::app::App;
use crate::rt::{self, Task};
use crate::widgets::{self, card, muted, section, small};
use egui::{RichText, Ui};
use ruvai_core::api::games;
use ruvai_core::events::notify;
use ruvai_core::instances::{self, LaunchRequest};
use ruvai_core::launch::Target;
use ruvai_core::settings::{self, LaunchProfile, SETTINGS};

#[derive(Default)]
pub struct State {
    target: String,
    picked: Vec<u64>,
    strategy: usize,
    stagger: u32,
    running: Option<Task<usize>>,
    befriend: Option<Task<usize>>,
    editing: Option<LaunchProfile>,
}

const STRATEGIES: &[(&str, &str)] = &[
    ("best-fit", "Best fit: fullest server with room for everyone"),
    ("fullest", "Fullest server"),
    ("emptiest", "Emptiest server"),
    ("random", "Random server"),
    ("any", "Any server (each account on its own)"),
];

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    if let Some(t) = &mut st.running {
        if let Some(r) = t.take() {
            st.running = None;
            match r {
                Ok(n) => app.toast("success", "Multi-launch", format!("Started {n} accounts")),
                Err(e) => app.toast("error", "Multi-launch failed", e),
            }
        }
    }
    if let Some(t) = &mut st.befriend {
        if let Some(r) = t.take() {
            st.befriend = None;
            match r {
                Ok(n) => app.toast("success", "Friend requests sent", format!("{n} pairs befriended")),
                Err(e) => app.toast("error", "Befriend failed", e),
            }
        }
    }
    if st.stagger == 0 {
        st.stagger = 5;
    }
    widgets::heading(ui, "Multi-launch & tools");

    // ── Multi-launch ────────────────────────────────────────────────────
    card(ui, |ui| {
        ui.label(RichText::new("Multi-launch").strong());
        small(ui, "Start several accounts into the same game and server.");
        ui.add(egui::TextEdit::singleline(&mut st.target).hint_text("Place ID, game or private server link").desired_width(420.0));
        ui.horizontal_wrapped(|ui| {
            for a in app.accounts.clone() {
                let mut on = st.picked.contains(&a.user_id);
                if ui.checkbox(&mut on, a.label()).changed() {
                    if on {
                        st.picked.push(a.user_id)
                    } else {
                        st.picked.retain(|u| *u != a.user_id)
                    }
                }
            }
            if ui.small_button("All").clicked() {
                st.picked = app.accounts.iter().map(|a| a.user_id).collect();
            }
        });
        egui::ComboBox::from_label("Server").selected_text(STRATEGIES[st.strategy].1).show_ui(ui, |ui| {
            for (i, (_, label)) in STRATEGIES.iter().enumerate() {
                ui.selectable_value(&mut st.strategy, i, *label);
            }
        });
        ui.horizontal(|ui| {
            ui.label("Seconds between launches");
            ui.add(egui::DragValue::new(&mut st.stagger).range(4..=60));
            small(ui, "(Roblox rejects sign-ins that are too close together)");
        });
        ui.horizontal(|ui| {
            let ok = st.running.is_none() && !st.picked.is_empty() && !st.target.trim().is_empty();
            if ui.add_enabled(ok, egui::Button::new(RichText::new("▶ Launch all").strong())).clicked() {
                let profile = LaunchProfile {
                    user_ids: st.picked.clone(),
                    target: st.target.trim().to_string(),
                    strategy: STRATEGIES[st.strategy].0.into(),
                    ..Default::default()
                };
                st.running = Some(Task::spawn(&ctx, run_profile(profile, st.stagger)));
            }
            if st.running.is_some() {
                ui.spinner();
                muted(ui, "Launching… (watch the top bar)");
            }
            if ui.add_enabled(!st.picked.is_empty() && !st.target.is_empty(), egui::Button::new("Save as profile")).clicked() {
                st.editing = Some(LaunchProfile {
                    name: format!("Profile {}", settings::settings().profiles.len() + 1),
                    user_ids: st.picked.clone(),
                    target: st.target.trim().to_string(),
                    strategy: STRATEGIES[st.strategy].0.into(),
                    ..Default::default()
                });
            }
        });
    });

    // ── Profiles ────────────────────────────────────────────────────────
    section(ui, "Launch profiles");
    if let Some(p) = &mut st.editing {
        let mut done = None;
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Name");
                ui.text_edit_singleline(&mut p.name);
                ui.checkbox(&mut p.arrange_windows, "Arrange windows (Windows)");
                if widgets::primary(ui, "Save").clicked() {
                    done = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    done = Some(false);
                }
            });
        });
        if let Some(save) = done {
            if save {
                let p = p.clone();
                SETTINGS.update(|s| {
                    s.profiles.retain(|x| x.id != p.id);
                    s.profiles.push(p);
                });
            }
            st.editing = None;
        }
    }
    let profiles = settings::settings().profiles;
    if profiles.is_empty() {
        muted(ui, "Save a multi-launch setup above to start it again with one click.");
    }
    for p in profiles {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(&p.name).strong());
                    let names: Vec<String> =
                        p.user_ids.iter().filter_map(|u| app.accounts.iter().find(|a| a.user_id == *u).map(|a| a.label().to_string())).collect();
                    small(ui, format!("{} · {} · {}", p.target, names.join(", "), p.strategy));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Delete").clicked() {
                        SETTINGS.update(|s| s.profiles.retain(|x| x.id != p.id));
                    }
                    if ui.button("Edit").clicked() {
                        st.editing = Some(p.clone());
                    }
                    if ui.add_enabled(st.running.is_none(), egui::Button::new("▶ Run")).clicked() {
                        st.running = Some(Task::spawn(&ctx, run_profile(p.clone(), st.stagger.max(4))));
                    }
                });
            });
        });
    }

    // ── Alts ────────────────────────────────────────────────────────────
    section(ui, "Alts");
    card(ui, |ui| {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Befriend selected accounts").strong());
                small(ui, "Sends and accepts friend requests between every pair of the accounts ticked above.");
            });
            if ui.add_enabled(st.picked.len() >= 2 && st.befriend.is_none(), egui::Button::new("Befriend")).clicked() {
                let ids = st.picked.clone();
                st.befriend = Some(Task::spawn(&ctx, async move { ruvai_core::api::social::befriend_accounts(&ids).await }));
            }
            if st.befriend.is_some() {
                ui.spinner();
            }
        });
    });

    // ── Browser links ───────────────────────────────────────────────────
    section(ui, "Browser");
    card(ui, |ui| {
        ui.label(RichText::new("Open Play buttons on roblox.com with Ruvai").strong());
        small(ui, "Ruvai becomes the handler for roblox-player: and roblox: links, so your flags and mods apply when you play from the website.");
        ui.horizontal(|ui| {
            if ui.button("Use Ruvai for Roblox links").clicked() {
                match register_handler(true) {
                    Ok(()) => app.toast("success", "Done", "roblox.com Play buttons now open Ruvai."),
                    Err(e) => app.toast("error", "Couldn't register", e.to_string()),
                }
            }
            if ui.button("Give links back").clicked() {
                match register_handler(false) {
                    Ok(()) => app.toast("success", "Done", "Roblox links go back to the previous app."),
                    Err(e) => app.toast("error", "Couldn't restore", e.to_string()),
                }
            }
        });
    });
}

/// Launch several accounts into one game, picking a server first.
async fn run_profile(p: LaunchProfile, stagger: u32) -> anyhow::Result<usize> {
    let first = p.user_ids.first().copied().ok_or_else(|| anyhow::anyhow!("Pick some accounts."))?;
    // Resolve links (share / private servers) once.
    let req = LaunchRequest { user_id: first, target: p.target.clone(), job_id: p.job_id.clone(), ..Default::default() };
    let target = if let Some(code) = ruvai_core::launch::share_code(&req.target) {
        let (place_id, link) = games::resolve_share_link(&code).await?;
        Target { place_id, link_code: Some(link), ..Default::default() }
    } else {
        ruvai_core::launch::parse_target(&req.target, req.job_id.as_deref())?
    };
    let mut target = target;
    let private = target.link_code.is_some() || target.access_code.is_some();
    if !private && target.job_id.is_none() && p.strategy != "any" {
        if let Some(s) = games::find_server(target.place_id, p.user_ids.len() as u64, &p.strategy).await? {
            target.job_id = Some(s.id);
        }
    }
    let mut n = 0;
    for (i, uid) in p.user_ids.iter().enumerate() {
        if i > 0 {
            tokio::time::sleep(std::time::Duration::from_secs(stagger as u64)).await;
        }
        match instances::launch_target(*uid, Some(target.clone()), ruvai_core::engine::no_progress()).await {
            Ok(_) => n += 1,
            Err(e) => notify("error", "Launch failed", e.to_string(), None),
        }
    }
    Ok(n)
}

/// Move a running client to another server of the same game.
pub fn hop(app: &mut App, pid: u32, user_id: u64, place_id: u64, current: Option<String>) {
    app.toast("info", "Server hop", "Looking for another server…");
    rt::spawn(async move {
        let mut cursor = None;
        let mut pick = None;
        for _ in 0..3 {
            match games::servers(place_id, cursor.as_deref(), false, false).await {
                Ok((list, next)) => {
                    let options: Vec<_> = list.into_iter().filter(|s| Some(&s.id) != current.as_ref() && s.playing < s.max_players).collect();
                    if !options.is_empty() {
                        pick = Some(options[rand_index(options.len())].id.clone());
                        break;
                    }
                    cursor = next;
                    if cursor.is_none() {
                        break;
                    }
                }
                Err(e) => {
                    notify("error", "Server hop", e.to_string(), None);
                    return;
                }
            }
        }
        let Some(job) = pick else {
            notify("warning", "Server hop", "No other server has room right now.", None);
            return;
        };
        instances::mark_hopping(pid);
        instances::kill(pid);
        tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        if let Err(e) = instances::launch_target(user_id, Some(Target::server(place_id, job)), ruvai_core::engine::no_progress()).await {
            notify("error", "Server hop", e.to_string(), None);
        }
    });
}

fn rand_index(n: usize) -> usize {
    (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0) as usize) % n.max(1)
}

/// Become (or stop being) the handler for roblox-player: / roblox: links.
fn register_handler(on: bool) -> anyhow::Result<()> {
    #[cfg(target_os = "linux")]
    {
        let apps = ruvai_core::paths::home().join(".local/share/applications");
        std::fs::create_dir_all(&apps)?;
        let desktop = apps.join("ruvai-links.desktop");
        let schemes = ["x-scheme-handler/roblox-player", "x-scheme-handler/roblox"];
        if on {
            // Remember the previous handlers to give links back later.
            for s in schemes {
                let prev = std::process::Command::new("xdg-mime").args(["query", "default", s]).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string());
                if let Some(prev) = prev.filter(|p| !p.is_empty() && p != "ruvai-links.desktop") {
                    ruvai_core::settings::STATE.update(|st| {
                        st.previous_handlers.insert(s.to_string(), prev);
                    });
                }
            }
            let exec = if ruvai_core::paths::in_flatpak() {
                "flatpak run org.ruvai.Ruvai %u".to_string()
            } else {
                format!("\"{}\" %u", std::env::current_exe()?.display())
            };
            std::fs::write(
                &desktop,
                format!("[Desktop Entry]\nType=Application\nName=Ruvai (Roblox links)\nExec={exec}\nNoDisplay=true\nMimeType={};\n", schemes.join(";")),
            )?;
            for s in schemes {
                std::process::Command::new("xdg-mime").args(["default", "ruvai-links.desktop", s]).status()?;
            }
        } else {
            let prev = ruvai_core::settings::state().previous_handlers;
            for s in schemes {
                let target = prev.get(s).cloned().unwrap_or_else(|| "org.vinegarhq.Sober.desktop".into());
                let _ = std::process::Command::new("xdg-mime").args(["default", &target, s]).status();
            }
            let _ = std::fs::remove_file(desktop);
        }
        SETTINGS.update(|s| s.browser_launch = on);
        Ok(())
    }
    #[cfg(windows)]
    {
        let exe = std::env::current_exe()?;
        for scheme in ["roblox-player", "roblox"] {
            let base = format!(r"HKCU\Software\Classes\{scheme}");
            if on {
                let cmd = format!("\"{}\" \"%1\"", exe.display());
                std::process::Command::new("reg").args(["add", &base, "/ve", "/d", &format!("URL:{scheme}"), "/f"]).status()?;
                std::process::Command::new("reg").args(["add", &base, "/v", "URL Protocol", "/d", "", "/f"]).status()?;
                std::process::Command::new("reg").args(["add", &format!(r"{base}\shell\open\command"), "/ve", "/d", &cmd, "/f"]).status()?;
            } else {
                std::process::Command::new("reg").args(["delete", &base, "/f"]).status()?;
            }
        }
        SETTINGS.update(|s| s.browser_launch = on);
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let _ = on;
        anyhow::bail!("On macOS, link handling is set by the app bundle; open Ruvai.app once from /Applications.")
    }
}
