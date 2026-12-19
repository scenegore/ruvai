use crate::app::App;
use crate::rt::Remote;
use crate::widgets::{self, card, muted, section, small};
use egui::{RichText, Ui};

#[derive(Default)]
pub struct State {
    report: Remote<ruvai_droid::ApkReport>,
}

pub fn show(_app: &mut App, st: &mut State, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    st.report.poll();
    widgets::heading(ui, "Native runtime (research)");
    let p = ruvai_droid::probe();
    card(ui, |ui| {
        ui.label(RichText::new(if p.can_run_games { "Can run games" } else { "Can't run games yet" }).strong());
        muted(ui, &p.summary);
        small(ui, "This is the start of Ruvai's own Android runtime, so one day Linux won't need Sober. Running the Roblox app needs an ELF loader, a bionic libc shim, a JNI environment, graphics, input and audio. Roblox's integrity checks may block it entirely. Until then Sober runs games on Linux.");
        ui.label(format!("x86_64 host: {}", if p.host_arch_ok { "yes" } else { "no" }));
        ui.label(format!("Vulkan loader: {}", if p.vulkan_loader { "found" } else { "missing" }));
        ui.label(format!("Done: {}", p.steps_done.join(", ")));
        ui.label(format!("Missing: {}", p.steps_missing.join(", ")));
    });
    section(ui, "Inspect the Roblox APK");
    let apk = ruvai_core::engine::sober::find_apk(&ruvai_core::engine::sober::profile_home(None));
    ui.horizontal(|ui| {
        match &apk {
            Some(path) => {
                small(ui, path.display().to_string());
                if ui.button("Inspect").clicked() {
                    let path = path.clone();
                    st.report.load(&ctx, async move { tokio::task::spawn_blocking(move || ruvai_droid::inspect_apk(&path).map_err(anyhow::Error::msg)).await? });
                }
            }
            None => muted(ui, "Sober's copy of the Roblox APK wasn't found. Launch Roblox through Sober once first."),
        }
    });
    if st.report.loading() {
        widgets::loading(ui);
    }
    if let Some(e) = &st.report.error {
        muted(ui, e);
    }
    if let Some(r) = &st.report.data {
        ui.label(format!("{} entries · ABIs: {}", r.entries, r.abis.join(", ")));
        section(ui, "Native libraries");
        for l in &r.libs {
            ui.label(RichText::new(format!("{} ({} KB) · {} imports · {} exports", l.path, l.size / 1024, l.imports, l.exports)).monospace());
            small(ui, format!("needs: {}", l.needed.join(", ")));
        }
        section(ui, "System libraries the runtime must provide");
        for (dep, n) in &r.system_deps {
            small(ui, format!("{dep}  (used by {n})"));
        }
    }
}
