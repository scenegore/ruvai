use crate::app::App;
use crate::rt::{Remote, Task};
use crate::widgets::{self, muted, small};
use egui::{RichText, Ui};
use ruvai_core::api::social::{self, ChatMessage, Conversation};

#[derive(Default)]
pub struct State {
    convos: Remote<Vec<Conversation>>,
    open: Option<String>,
    messages: Remote<Vec<ChatMessage>>,
    draft: String,
    sending: Option<Task<()>>,
    last_refresh: f64,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    st.convos.poll();
    st.messages.poll();
    if let Some(t) = &mut st.sending {
        if let Some(r) = t.take() {
            st.sending = None;
            if let Err(e) = r {
                app.toast("error", "Message not sent", e);
            }
            if let Some(id) = st.open.clone() {
                st.messages.load(&ctx, async move { social::chat_messages(&id).await });
            }
        }
    }
    widgets::heading(ui, "Chat");
    if !super::need_account(app, ui) {
        return;
    }
    st.convos.ensure(&ctx, social::conversations);
    // Refresh the open conversation every 10 s.
    let now = ctx.input(|i| i.time);
    if now - st.last_refresh > 10.0 {
        st.last_refresh = now;
        if let Some(id) = st.open.clone() {
            if !st.messages.loading() {
                st.messages.load(&ctx, async move { social::chat_messages(&id).await });
            }
        }
        if !st.convos.loading() && st.convos.data.is_some() {
            st.convos.load(&ctx, social::conversations());
        }
    }
    ctx.request_repaint_after(std::time::Duration::from_secs(10));

    ui.columns(2, |cols| {
        let ui = &mut cols[0];
        egui::ScrollArea::vertical().id_salt("convos").max_height(560.0).show(ui, |ui| {
            match &st.convos.data {
                Some(list) => {
                    for c in list {
                        let selected = st.open.as_ref() == Some(&c.id);
                        let r = ui
                            .horizontal(|ui| {
                                widgets::avatar(ui, c.avatar.as_deref(), 32.0);
                                ui.vertical(|ui| {
                                    let title = if c.unread > 0 { format!("{} ({})", c.title, c.unread) } else { c.title.clone() };
                                    let t = ui.selectable_label(selected, RichText::new(title).strong());
                                    small(ui, c.preview.chars().take(48).collect::<String>());
                                    t
                                })
                                .inner
                            })
                            .inner;
                        if r.clicked() {
                            st.open = Some(c.id.clone());
                            let id = c.id.clone();
                            st.messages.clear();
                            st.messages.load(&ctx, async move {
                                let m = social::chat_messages(&id).await;
                                social::mark_chat_read(&id).await;
                                m
                            });
                        }
                        ui.separator();
                    }
                    if list.is_empty() {
                        muted(ui, "No conversations yet.");
                    }
                }
                None => match &st.convos.error {
                    Some(e) => muted(ui, e),
                    None => widgets::loading(ui),
                },
            }
        });
        let ui = &mut cols[1];
        if st.open.is_none() {
            muted(ui, "Pick a conversation.");
            return;
        }
        egui::ScrollArea::vertical().id_salt("msgs").max_height(480.0).stick_to_bottom(true).show(ui, |ui| match &st.messages.data {
            Some(msgs) => {
                for m in msgs {
                    let layout = if m.mine { egui::Layout::right_to_left(egui::Align::TOP) } else { egui::Layout::left_to_right(egui::Align::TOP) };
                    ui.with_layout(layout, |ui| {
                        widgets::card(ui, |ui| {
                            ui.set_max_width(320.0);
                            if !m.mine {
                                small(ui, &m.sender_name);
                            }
                            ui.label(&m.content);
                        });
                    });
                }
            }
            None => widgets::loading(ui),
        });
        ui.horizontal(|ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut st.draft).hint_text("Message").desired_width(ui.available_width() - 70.0));
            let send = ui.button("Send").clicked() || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            if send && !st.draft.trim().is_empty() && st.sending.is_none() {
                let (id, text) = (st.open.clone().unwrap(), std::mem::take(&mut st.draft));
                st.sending = Some(Task::spawn(&ctx, async move { social::send_chat(&id, &text).await }));
                r.request_focus();
            }
        });
    });
}
