//! Inbox, like Kuro's: Roblox messages with Inbox / Sent / Archive tabs.

use crate::app::App;
use crate::icon_codes as ic;
use crate::rt::Remote;
use crate::widgets::{self, Variant, btn_ex, card, semibold};
use chrono::{DateTime, Local};
use egui::{RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::api::social::{self, InboxMessage};

const TABS: [&str; 3] = ["Inbox", "Sent", "Archive"];

#[derive(Default)]
pub struct State {
    tab: usize,
    page: u32,
    data: Remote<(Vec<InboxMessage>, u32)>,
    open: Option<InboxMessage>,
    for_account: Option<u64>,
}

fn local(iso: &str, long: bool) -> String {
    iso.parse::<DateTime<chrono::Utc>>()
        .map(|d| {
            let d = d.with_timezone(&Local);
            if long { d.format("%x %X").to_string() } else { d.format("%x").to_string() }
        })
        .unwrap_or_default()
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    st.data.poll();
    if st.for_account != app.active_id() {
        *st = State { for_account: app.active_id(), ..Default::default() };
    }
    widgets::page_header(ui, "Inbox", Some("Roblox messages and announcements."), |_| {});
    if !super::need_account(app, ui) {
        return;
    }
    let (tab, page) = (TABS[st.tab], st.page);
    st.data.ensure(&ctx, || async move { social::inbox(tab, page).await });
    let mut reload = false;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (i, t) in TABS.iter().enumerate() {
            if widgets::tab_button(ui, t, None, st.tab == i).clicked() && st.tab != i {
                st.tab = i;
                st.page = 0;
                reload = true;
            }
        }
        if let Some((_, total)) = &st.data.data {
            if *total > 1 {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if btn_ex(ui, Variant::Ghost, Some(ic::CHEVRON_RIGHT), "", st.page + 1 < *total).on_hover_text("Next page").clicked() {
                        st.page += 1;
                        reload = true;
                    }
                    ui.label(RichText::new(format!("{} / {total}", st.page + 1)).size(12.0).color(p.mute));
                    if btn_ex(ui, Variant::Ghost, Some(ic::CHEVRON_LEFT), "", st.page > 0).on_hover_text("Previous page").clicked() {
                        st.page -= 1;
                        reload = true;
                    }
                });
            }
        }
    });
    if reload {
        st.data.clear();
        st.open = None;
    }
    ui.add_space(12.0);
    if let Some(e) = &st.data.error {
        widgets::notice(ui, e.clone(), true);
        ui.add_space(12.0);
    }
    let wide = ui.available_width() >= 900.0;
    let h = (ui.ctx().content_rect().height() - 230.0).max(300.0);
    let mut pick = None;
    let list = |ui: &mut Ui, st: &State, pick: &mut Option<InboxMessage>| {
        egui::Frame::new().fill(p.panel).stroke(Stroke::new(1.0, p.line)).corner_radius(12).show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::vertical().id_salt("inbox-list").max_height(h).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let w = ui.available_width();
                match &st.data.data {
                    None => {
                        egui::Frame::new().inner_margin(16).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.add(egui::Spinner::new().size(13.0).color(p.mute));
                                ui.label(RichText::new("Loading…").size(12.0).color(p.mute));
                            });
                        });
                    }
                    Some((m, _)) if m.is_empty() => {
                        egui::Frame::new().inner_margin(16).show(ui, |ui| {
                            ui.label(RichText::new("No messages.").size(12.0).color(p.mute));
                        });
                    }
                    Some((msgs, _)) => {
                        for m in msgs {
                            let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 56.0), Sense::click());
                            let on = st.open.as_ref().is_some_and(|o| o.id == m.id);
                            if on {
                                ui.painter().rect_filled(r, 0, p.hover);
                            } else if resp.hovered() {
                                ui.painter().rect_filled(r, 0, p.raise);
                            }
                            ui.painter().hline(r.x_range(), r.bottom() - 0.5, Stroke::new(1.0, p.line));
                            let mut x = r.left() + 16.0;
                            if !m.is_read {
                                ui.painter().circle_filled(egui::pos2(x + 3.0, r.center().y - 8.0), 3.0, p.fg);
                                x += 14.0;
                            }
                            let font = if m.is_read { widgets::font_medium(13.0) } else { widgets::font_semibold(13.0) };
                            let clip = crate::widgets::trunc(ui.painter(), r.shrink2(Vec2::new(16.0, 0.0)));
                            clip.text(egui::pos2(x, r.center().y - 8.0), egui::Align2::LEFT_CENTER, &m.subject, font, p.fg);
                            let d = clip.text(egui::pos2(r.right() - 16.0, r.center().y + 10.0), egui::Align2::RIGHT_CENTER, local(&m.created, false), widgets::font(11.0), p.mute);
                            crate::widgets::trunc(ui.painter(), egui::Rect::from_min_max(r.min, egui::pos2(d.left() - 8.0, r.bottom()))).text(
                                egui::pos2(r.left() + 16.0, r.center().y + 10.0),
                                egui::Align2::LEFT_CENTER,
                                &m.from,
                                widgets::font(11.0),
                                p.mute,
                            );
                            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                *pick = Some(m.clone());
                            }
                        }
                    }
                }
            });
        });
    };
    let reader = |ui: &mut Ui, st: &State| {
        card(ui, |ui| {
            ui.set_width(ui.available_width());
            match &st.open {
                Some(m) => {
                    ui.add(egui::Label::new(semibold(&m.subject, 15.0)).wrap());
                    ui.label(RichText::new(format!("{} · {}", m.from, local(&m.created, true))).size(12.0).color(p.mute));
                    ui.add_space(12.0);
                    ui.add(egui::Label::new(RichText::new(&m.body).size(13.0).color(p.dim)).wrap().selectable(true));
                }
                None => {
                    ui.label(RichText::new("Pick a message.").size(13.0).color(p.mute));
                }
            }
        });
    };
    if wide {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            ui.vertical(|ui| {
                ui.set_width(320.0);
                list(ui, st, &mut pick);
            });
            ui.vertical(|ui| reader(ui, st));
        });
    } else {
        list(ui, st, &mut pick);
        ui.add_space(16.0);
        reader(ui, st);
    }
    if let Some(mut m) = pick {
        if !m.is_read && st.tab == 0 {
            let id = m.id;
            crate::rt::spawn(async move {
                let _ = social::mark_inbox_read(&[id]).await;
            });
            if let Some((msgs, _)) = &mut st.data.data {
                for x in msgs.iter_mut().filter(|x| x.id == id) {
                    x.is_read = true;
                }
            }
            m.is_read = true;
        }
        st.open = Some(m);
    }
}
