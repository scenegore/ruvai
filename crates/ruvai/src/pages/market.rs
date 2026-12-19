use crate::app::App;
use crate::rt::{Remote, Task};
use crate::widgets::{self, card, muted, section, small};
use egui::{RichText, Ui, Vec2};
use ruvai_core::api::economy::{self, CATALOG_CATEGORIES, CATALOG_SORTS, CatalogItem, TrackedItem};

#[derive(Default)]
pub struct State {
    query: String,
    category: usize,
    sort: usize,
    results: Remote<(Vec<CatalogItem>, Option<String>)>,
    shown: Vec<CatalogItem>,
    more: Remote<(Vec<CatalogItem>, Option<String>)>,
    next: Option<String>,
    robux: Remote<i64>,
    confirm: Option<CatalogItem>,
    buying: Option<Task<String>>,
    tracked: Remote<Vec<TrackedItem>>,
    tab: usize,
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    if st.results.poll() {
        if let Some((items, next)) = st.results.data.clone() {
            st.shown = items;
            st.next = next;
        }
    }
    if st.more.poll() {
        if let Some((items, next)) = st.more.data.take() {
            st.shown.extend(items);
            st.next = next;
        }
    }
    st.robux.poll();
    st.tracked.poll();
    if let Some(t) = &mut st.buying {
        if let Some(r) = t.take() {
            st.buying = None;
            match r {
                Ok(m) => app.toast("success", "Purchased", m),
                Err(e) => app.toast("error", "Not bought", e),
            }
            st.robux.load(&ctx, economy::robux());
        }
    }
    ui.horizontal(|ui| {
        widgets::heading(ui, "Marketplace");
        if app.active_id().is_some() {
            st.robux.ensure(&ctx, economy::robux);
            if let Some(r) = st.robux.data {
                ui.label(RichText::new(widgets::robux(r)).strong());
            }
        }
    });
    ui.horizontal(|ui| {
        for (i, t) in ["Catalog", "Price alerts"].iter().enumerate() {
            if ui.selectable_label(st.tab == i, *t).clicked() {
                st.tab = i;
            }
        }
    });
    ui.separator();
    if st.tab == 1 {
        tracked(app, st, ui, &ctx);
        return;
    }
    let mut search = false;
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut st.query).hint_text("Search the catalog").desired_width(260.0));
        search |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        egui::ComboBox::from_id_salt("cat").selected_text(CATALOG_CATEGORIES[st.category].0).show_ui(ui, |ui| {
            for (i, (n, _)) in CATALOG_CATEGORIES.iter().enumerate() {
                search |= ui.selectable_value(&mut st.category, i, *n).changed();
            }
        });
        egui::ComboBox::from_id_salt("sort").selected_text(CATALOG_SORTS[st.sort].0).show_ui(ui, |ui| {
            for (i, (n, _)) in CATALOG_SORTS.iter().enumerate() {
                search |= ui.selectable_value(&mut st.sort, i, *n).changed();
            }
        });
        search |= ui.button("Search").clicked();
    });
    if search || (st.results.data.is_none() && !st.results.loading() && st.results.error.is_none()) {
        let (q, c, s) = (st.query.clone(), st.category, st.sort);
        st.results.load(&ctx, async move { economy::catalog_search(&q, c, s, None).await });
    }
    if let Some(item) = st.confirm.clone() {
        card(ui, |ui| {
            let price = item.price.unwrap_or(0);
            ui.label(RichText::new(format!("Buy {} for {}?", item.name, widgets::robux(price))).strong());
            small(ui, "If the price changes before Roblox confirms, nothing is bought.");
            ui.horizontal(|ui| {
                if widgets::primary(ui, "Buy").clicked() {
                    let (t, id) = (item.item_type.clone(), item.id);
                    st.buying = Some(Task::spawn(&ctx, async move { economy::purchase(&t, id, price).await }));
                    st.confirm = None;
                }
                if ui.button("Cancel").clicked() {
                    st.confirm = None;
                }
            });
        });
    }
    if let Some(e) = &st.results.error {
        muted(ui, e);
    }
    if st.results.loading() && st.shown.is_empty() {
        widgets::loading(ui);
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
        for item in st.shown.clone() {
            ui.allocate_ui(Vec2::new(150.0, 230.0), |ui| {
                ui.vertical(|ui| {
                    ui.set_width(150.0);
                    widgets::image(ui, item.thumbnail.as_deref(), Vec2::splat(150.0), 10);
                    ui.add(egui::Label::new(RichText::new(&item.name).strong()).truncate());
                    small(ui, format!("by {}", item.creator_name));
                    ui.horizontal(|ui| {
                        let label = match (item.off_sale, item.price) {
                            (true, _) => "Off sale".to_string(),
                            (false, Some(0)) => "Free".to_string(),
                            (false, Some(p)) => widgets::robux(p),
                            _ => "–".into(),
                        };
                        ui.label(label);
                        if item.limited {
                            small(ui, "◆ limited");
                        }
                    });
                    ui.horizontal(|ui| {
                        if !item.off_sale && item.price.is_some() && app.active_id().is_some() && st.buying.is_none() && ui.small_button("Buy").clicked() {
                            st.confirm = Some(item.clone());
                        }
                        if ui.small_button("🔔").on_hover_text("Alert me when the price drops or it's back on sale").clicked() {
                            economy::track_item(&item.item_type, item.id, &item.name, item.thumbnail.clone());
                            app.toast("success", "Tracking price", item.name.clone());
                        }
                        if ui.small_button("↗").on_hover_text("Open on roblox.com").clicked() {
                            let kind = if item.item_type == "Bundle" { "bundles" } else { "catalog" };
                            let _ = open::that(format!("https://www.roblox.com/{kind}/{}", item.id));
                        }
                    });
                });
            });
        }
    });
    if st.more.loading() {
        ui.spinner();
    } else if let Some(cur) = st.next.clone() {
        if ui.button("Load more").clicked() {
            let (q, c, s) = (st.query.clone(), st.category, st.sort);
            st.more.load(&ctx, async move { economy::catalog_search(&q, c, s, Some(&cur)).await });
        }
    }
}

fn tracked(_app: &mut App, st: &mut State, ui: &mut Ui, ctx: &egui::Context) {
    small(ui, "Prices are checked every 30 minutes; you get a notification on drops, restocks and when your target is hit.");
    if st.tracked.data.is_none() {
        st.tracked.data = Some(economy::tracked_items());
    }
    if ui.button("Check prices now").clicked() {
        st.tracked.load(ctx, economy::check_prices(false));
    }
    if st.tracked.loading() {
        ui.spinner();
    }
    let items = st.tracked.data.clone().unwrap_or_default();
    if items.is_empty() {
        widgets::empty(ui, "Press 🔔 on a catalog item to track its price.");
    }
    for it in items {
        card(ui, |ui| {
            ui.horizontal(|ui| {
                widgets::image(ui, it.thumbnail.as_deref(), Vec2::splat(40.0), 6);
                ui.vertical(|ui| {
                    ui.label(RichText::new(&it.name).strong());
                    small(ui, format!(
                        "{} · lowest seen {}{}",
                        if it.on_sale { it.price.map(widgets::robux).unwrap_or_else(|| "–".into()) } else { "Off sale".into() },
                        it.lowest.map(widgets::commas).unwrap_or_else(|| "–".into()),
                        it.checked_at.map(|t| format!(" · checked {}", widgets::ago_ms(t))).unwrap_or_default()
                    ));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Remove").clicked() {
                        economy::untrack_item(&it.item_type, it.id);
                        st.tracked.data = Some(economy::tracked_items());
                    }
                    let mut target = it.target.unwrap_or(0);
                    if ui.add(egui::DragValue::new(&mut target).prefix("Target R$ ")).changed() {
                        economy::set_target(&it.item_type, it.id, (target > 0).then_some(target));
                        st.tracked.data = Some(economy::tracked_items());
                    }
                });
            });
        });
    }
    let _ = section;
}
