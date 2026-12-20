//! Chat, like Kuro's: conversation list on the left, messages on the right.

use crate::app::App;
use crate::icon_codes as ic;
use crate::rt::{Remote, Task};
use crate::widgets::{self, Variant, btn_ex};
use chrono::{DateTime, Local};
use egui::{RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::api::social::{self, ChatMessage, Conversation};

#[derive(Default)]
pub struct State {
    convs: Remote<Vec<Conversation>>,
    open: Option<String>,
    messages: Remote<Vec<ChatMessage>>,
    draft: String,
    send: Option<Task<()>>,
    error: Option<String>,
    seen: usize,
    for_account: Option<u64>,
}

fn time(iso: &str) -> String {
    let Ok(d) = iso.parse::<DateTime<chrono::Utc>>() else { return String::new() };
    let d = d.with_timezone(&Local);
    if d.date_naive() == Local::now().date_naive() { d.format("%H:%M").to_string() } else { d.format("%b %-d").to_string() }
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    st.convs.poll();
    st.messages.poll();
    if st.for_account != app.active_id() {
        *st = State { for_account: app.active_id(), ..Default::default() };
    }
    if let Some(t) = &mut st.send {
        if let Some(r) = t.take() {
            st.send = None;
            match r {
                Ok(()) => {
                    st.draft.clear();
                    if let Some(id) = st.open.clone() {
                        st.messages.load(&ctx, async move { social::chat_messages(&id).await });
                    }
                }
                Err(e) => st.error = Some(e),
            }
        }
    }
    widgets::page_header(ui, "Chat", None, |_| {});
    if !super::need_account(app, ui) {
        return;
    }
    if (st.convs.data.is_none() || st.convs.stale(20)) && !st.convs.loading() && st.convs.error.is_none() {
        st.convs.load(&ctx, social::conversations());
    }
    if let Some(id) = st.open.clone() {
        if st.messages.stale(6) && !st.messages.loading() {
            st.messages.load(&ctx, async move { social::chat_messages(&id).await });
        }
    }
    if let Some(e) = st.error.clone().or(st.convs.error.clone()) {
        widgets::notice(ui, e, true);
        ui.add_space(12.0);
    }
    let h = (ui.ctx().content_rect().height() - 190.0).max(420.0);
    let mut pick = None;
    egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.line)).corner_radius(12).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_height(h);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            // Conversations.
            ui.vertical(|ui| {
                ui.set_width(260.0);
                ui.set_height(h);
                egui::ScrollArea::vertical().id_salt("convs").show(ui, |ui| {
                    ui.set_width(260.0);
                    match &st.convs.data {
                        None => {
                            ui.add_space(16.0);
                            ui.horizontal(|ui| {
                                ui.add_space(16.0);
                                ui.add(egui::Spinner::new().size(13.0).color(p.mute));
                                ui.label(RichText::new("Loading…").size(12.0).color(p.mute));
                            });
                        }
                        Some(c) if c.is_empty() => {
                            ui.add_space(16.0);
                            ui.horizontal(|ui| {
                                ui.add_space(16.0);
                                ui.label(RichText::new("No conversations yet.").size(12.0).color(p.mute));
                            });
                        }
                        Some(convs) => {
                            for c in convs {
                                let (r, resp) = ui.allocate_exact_size(Vec2::new(260.0, 56.0), Sense::click());
                                let on = st.open.as_ref() == Some(&c.id);
                                if on {
                                    ui.painter().rect_filled(r, 0, p.hover);
                                } else if resp.hovered() {
                                    ui.painter().rect_filled(r, 0, p.raise);
                                }
                                ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, p.line));
                                let ar = egui::Rect::from_min_size(egui::pos2(r.left() + 12.0, r.center().y - 18.0), Vec2::splat(36.0));
                                ui.painter().circle_filled(ar.center(), 18.0, p.raise);
                                ui.painter().circle_stroke(ar.center(), 18.0, Stroke::new(1.0, p.line_strong));
                                match &c.avatar {
                                    Some(a) => {
                                        egui::Image::new(a.clone()).corner_radius(18).paint_at(ui, ar);
                                    }
                                    None => {
                                        ui.painter().text(ar.center(), egui::Align2::CENTER_CENTER, ic::USERS, widgets::font_icon(14.0), p.mute);
                                    }
                                }
                                let x = ar.right() + 12.0;
                                // No preview (or unread badge): the name sits in the middle.
                                let one_line = c.preview.trim().is_empty() && c.unread == 0;
                                let ty = if one_line { r.center().y } else { r.center().y - 9.0 };
                                let t = ui.painter().text(egui::pos2(r.right() - 12.0, ty), egui::Align2::RIGHT_CENTER, time(&c.updated_at), widgets::font(10.0), p.mute);
                                let title_font = if c.unread > 0 { widgets::font_semibold(13.0) } else { widgets::font_medium(13.0) };
                                crate::widgets::trunc(ui.painter(), egui::Rect::from_min_max(r.min, egui::pos2(t.left() - 8.0, r.bottom()))).text(
                                    egui::pos2(x, ty),
                                    egui::Align2::LEFT_CENTER,
                                    &c.title,
                                    title_font,
                                    p.fg,
                                );
                                let mut right = r.right() - 12.0;
                                if c.unread > 0 {
                                    let g = ui.painter().layout_no_wrap(c.unread.to_string(), widgets::font_semibold(10.0), p.ink);
                                    let br = egui::Rect::from_min_size(egui::pos2(right - g.size().x - 10.0, r.center().y + 2.0), Vec2::new(g.size().x + 10.0, 15.0));
                                    ui.painter().rect_filled(br, 8, p.fg);
                                    ui.painter().galley(br.center() - g.size() / 2.0, g, p.ink);
                                    right = br.left() - 6.0;
                                }
                                crate::widgets::trunc(ui.painter(), egui::Rect::from_min_max(r.min, egui::pos2(right, r.bottom()))).text(
                                    egui::pos2(x, r.center().y + 9.0),
                                    egui::Align2::LEFT_CENTER,
                                    &c.preview,
                                    widgets::font(12.0),
                                    p.mute,
                                );
                                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                    pick = Some(c.id.clone());
                                }
                            }
                        }
                    }
                });
            });
            let (line, _) = ui.allocate_exact_size(Vec2::new(1.0, h), Sense::hover());
            ui.painter().vline(line.center().x, line.y_range(), Stroke::new(1.0, p.line));
            // Messages.
            ui.vertical(|ui| {
                ui.set_height(h);
                let w = ui.available_width();
                let open = st.open.as_ref().and_then(|id| st.convs.data.iter().flatten().find(|c| &c.id == id)).cloned();
                let Some(open) = open else {
                    ui.allocate_ui_with_layout(Vec2::new(w, h), egui::Layout::centered_and_justified(egui::Direction::TopDown), |ui| {
                        ui.label(RichText::new("Pick a conversation").size(13.0).color(p.mute));
                    });
                    return;
                };
                egui::Frame::new().inner_margin(egui::Margin::symmetric(16, 12)).show(ui, |ui| {
                    ui.set_width(w - 32.0);
                    ui.label(widgets::semibold(&open.title, 13.0));
                });
                let r = ui.cursor();
                ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, p.line));
                let list_h = h - 44.0 - 58.0;
                let msgs = st.messages.data.clone();
                egui::ScrollArea::vertical().id_salt(("msgs", &open.id)).max_height(list_h).min_scrolled_height(list_h).stick_to_bottom(true).show(ui, |ui| {
                    egui::Frame::new().inner_margin(16).show(ui, |ui| {
                        ui.set_width(w - 32.0);
                        ui.spacing_mut().item_spacing.y = 8.0;
                        let Some(msgs) = msgs else {
                            ui.add(egui::Spinner::new().size(14.0).color(p.mute));
                            return;
                        };
                        let max_w = (w - 32.0) * 0.7;
                        for m in &msgs {
                            let layout = if m.mine { egui::Layout::right_to_left(egui::Align::Min) } else { egui::Layout::left_to_right(egui::Align::Min) };
                            ui.with_layout(layout, |ui| {
                                let (fill, stroke, fg, sub) = if m.mine { (p.fg, Stroke::NONE, p.ink, p.ink.gamma_multiply(0.6)) } else { (p.raise, Stroke::new(1.0, p.line_strong), p.fg, p.mute) };
                                // As wide as the text needs (up to 70%), not always 70%.
                                let width_of = |t: &str, size: f32| ui.painter().layout_no_wrap(t.to_string(), widgets::font(size), fg).size().x;
                                let mut need = width_of(&m.content, 13.0).max(width_of(&time(&m.created_at), 10.0));
                                if open.is_group && !m.mine {
                                    need = need.max(width_of(&m.sender_name, 11.0));
                                }
                                let bw = (need + 1.0).min(max_w).ceil();
                                egui::Frame::new().fill(fill).stroke(stroke).corner_radius(16).inner_margin(egui::Margin::symmetric(12, 8)).show(ui, |ui| {
                                    ui.set_width(bw);
                                    ui.vertical(|ui| {
                                        ui.set_width(bw);
                                        ui.spacing_mut().item_spacing.y = 2.0;
                                        if open.is_group && !m.mine {
                                            ui.label(RichText::new(&m.sender_name).size(11.0).color(p.mute));
                                        }
                                        ui.add(egui::Label::new(RichText::new(&m.content).size(13.0).color(fg)).wrap().selectable(true));
                                        ui.label(RichText::new(time(&m.created_at)).size(10.0).color(sub));
                                    });
                                });
                            });
                        }
                    });
                });
                let r = ui.cursor();
                ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0, p.line));
                egui::Frame::new().inner_margin(12).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let sending = st.send.is_some();
                        let mut go = false;
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            go = btn_ex(ui, Variant::Primary, Some(ic::SEND), "", !st.draft.trim().is_empty() && !sending).on_hover_text("Send").clicked();
                            let r = ui.add(
                                egui::TextEdit::singleline(&mut st.draft)
                                    .hint_text(RichText::new("Message").color(p.mute))
                                    .char_limit(200)
                                    .desired_width(ui.available_width())
                                    .margin(egui::Margin::symmetric(10, 7))
                                    .font(widgets::font(13.0)),
                            );
                            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                go = true;
                                r.request_focus();
                            }
                        });
                        if go && !st.draft.trim().is_empty() && !sending {
                            let (id, text) = (open.id.clone(), st.draft.trim().to_string());
                            st.send = Some(Task::spawn(ui.ctx(), async move { social::send_chat(&id, &text).await }));
                        }
                    });
                });
            });
        });
    });
    if let Some(id) = pick {
        if st.open.as_ref() != Some(&id) {
            st.open = Some(id.clone());
            st.messages.clear();
            if let Some(cs) = &mut st.convs.data {
                for c in cs.iter_mut().filter(|c| c.id == id) {
                    c.unread = 0;
                }
            }
            let i2 = id.clone();
            st.messages.load(&ctx, async move { social::chat_messages(&i2).await });
            crate::rt::spawn(async move { social::mark_chat_read(&id).await });
        }
    }
    let _ = st.seen;
}
