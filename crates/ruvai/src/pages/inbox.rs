use crate::app::App;
use crate::rt::{Remote, Task};
use crate::widgets::{self, card, muted, small};
use egui::{RichText, Ui};
use ruvai_core::api::social::{self, InboxMessage};

#[derive(Default)]
pub struct State {
    tab: usize,
    page: u32,
    data: Remote<(Vec<InboxMessage>, u32)>,
    open: Option<u64>,
    mark: Option<Task<()>>,
}

const TABS: [&str; 3] = ["Inbox", "Sent", "Archive"];

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    st.data.poll();
    if let Some(t) = &mut st.mark {
        if t.take().is_some() {
            st.mark = None;
        }
    }
    widgets::heading(ui, "Inbox");
    if !super::need_account(app, ui) {
        return;
    }
    let (tab, page) = (TABS[st.tab], st.page);
    st.data.ensure(&ctx, || social::inbox(tab, page));
    let mut reload = false;
    ui.horizontal(|ui| {
        for (i, t) in TABS.iter().enumerate() {
            if ui.selectable_label(st.tab == i, *t).clicked() {
                st.tab = i;
                st.page = 0;
                reload = true;
            }
        }
    });
    if reload {
        let tab = TABS[st.tab];
        st.data.clear();
        st.data.load(&ctx, social::inbox(tab, 0));
    }
    let Some((msgs, pages)) = st.data.data.clone() else {
        match &st.data.error {
            Some(e) => {
                widgets::error(ui, e);
            }
            None => widgets::loading(ui),
        }
        return;
    };
    if msgs.is_empty() {
        widgets::empty(ui, "No messages.");
    }
    for m in &msgs {
        card(ui, |ui| {
            let title = RichText::new(&m.subject).strong();
            let r = ui.horizontal(|ui| {
                if !m.is_read {
                    widgets::dot(ui, widgets::pal(ui).accent);
                }
                let l = ui.add(egui::Label::new(title).sense(egui::Sense::click()));
                muted(ui, format!("{} · {}", m.from, widgets::ago_iso(&m.created)));
                l
            });
            if r.inner.clicked() {
                st.open = if st.open == Some(m.id) { None } else { Some(m.id) };
                if !m.is_read {
                    let id = m.id;
                    st.mark = Some(Task::spawn(&ctx, async move { social::mark_inbox_read(&[id]).await }));
                }
            }
            if st.open == Some(m.id) {
                ui.separator();
                ui.label(&m.body);
            }
        });
    }
    ui.horizontal(|ui| {
        let tab = TABS[st.tab];
        if ui.add_enabled(st.page > 0, egui::Button::new("← Newer")).clicked() {
            st.page -= 1;
            let p = st.page;
            st.data.load(&ctx, social::inbox(tab, p));
        }
        small(ui, format!("Page {} of {}", st.page + 1, pages.max(1)));
        if ui.add_enabled(st.page + 1 < pages, egui::Button::new("Older →")).clicked() {
            st.page += 1;
            let p = st.page;
            st.data.load(&ctx, social::inbox(tab, p));
        }
    });
}
