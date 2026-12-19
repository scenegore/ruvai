use crate::app::App;
use crate::rt::{Remote, Task};
use crate::widgets::{self, muted, section, small};
use egui::{Ui, Vec2};
use ruvai_core::api::{self, Thumb, avatar};

#[derive(Default)]
pub struct State {
    render: Remote<Option<String>>,
    outfits: Remote<Vec<avatar::Outfit>>,
    action: Option<Task<()>>,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    st.render.poll();
    st.outfits.poll();
    if let Some(t) = &mut st.action {
        if let Some(r) = t.take() {
            st.action = None;
            match r {
                Ok(()) => app.toast("success", "Avatar updated", "The picture refreshes in a few seconds."),
                Err(e) => app.toast("error", "Avatar", e),
            }
            st.render.clear();
        }
    }
    widgets::heading(ui, "Avatar");
    if !super::need_account(app, ui) {
        return;
    }
    let uid = app.active_id().unwrap_or(0);
    st.render.ensure(&ctx, || async move { Ok(api::thumb(Thumb::Avatar, uid, "420x420").await) });
    st.outfits.ensure(&ctx, avatar::outfits);
    ui.horizontal(|ui| {
        match &st.render.data {
            Some(url) => {
                widgets::image(ui, url.as_deref(), Vec2::splat(300.0), 16);
            }
            None => {
                ui.allocate_ui(Vec2::splat(300.0), widgets::loading);
            }
        }
        ui.vertical(|ui| {
            section(ui, "Body type");
            ui.horizontal(|ui| {
                let busy = st.action.is_some();
                if ui.add_enabled(!busy, egui::Button::new("R6")).clicked() {
                    st.action = Some(Task::spawn(&ctx, avatar::set_avatar_type(false)));
                }
                if ui.add_enabled(!busy, egui::Button::new("R15")).clicked() {
                    st.action = Some(Task::spawn(&ctx, avatar::set_avatar_type(true)));
                }
                if busy {
                    ui.spinner();
                }
            });
            small(ui, "Colours, scales and individual items: use the editor on roblox.com for now.");
            if ui.button("Open the avatar editor on roblox.com").clicked() {
                let _ = open::that("https://www.roblox.com/my/avatar");
            }
        });
    });
    section(ui, "Outfits");
    match (&st.outfits.data, &st.outfits.error) {
        (Some(list), _) => {
            if list.is_empty() {
                muted(ui, "No saved outfits.");
            }
            ui.horizontal_wrapped(|ui| {
                for o in list.clone() {
                    ui.vertical(|ui| {
                        ui.set_width(120.0);
                        widgets::image(ui, o.thumbnail.as_deref(), Vec2::splat(120.0), 10);
                        ui.add(egui::Label::new(&o.name).truncate());
                        if ui.add_enabled(st.action.is_none(), egui::Button::new("Wear")).clicked() {
                            st.action = Some(Task::spawn(&ctx, avatar::wear_outfit(o.id)));
                        }
                    });
                }
            });
        }
        (_, Some(e)) => muted(ui, e),
        _ => widgets::loading(ui),
    }
}
