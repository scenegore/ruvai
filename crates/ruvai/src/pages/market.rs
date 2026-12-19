//! Marketplace, like Kuro's: search, sort, categories, a tile grid with Buy /
//! Track / Open on hover, and a confirm-purchase dialog.

use crate::app::App;
use crate::icon_codes as ic;
use crate::rt::{Remote, Task};
use crate::widgets::{self, Variant, btn, btn_ex, medium, semibold};
use egui::{RichText, Sense, Stroke, Ui, Vec2};
use ruvai_core::api::economy::{self, CATALOG_CATEGORIES, CATALOG_SORTS, CatalogItem};

#[derive(Default)]
pub struct State {
    query: String,
    typed_at: f64,
    category: usize,
    sort: usize,
    key: Option<(String, usize, usize)>,
    items: Remote<(Vec<CatalogItem>, Option<String>)>,
    more: Remote<(Vec<CatalogItem>, Option<String>)>,
    list: Vec<CatalogItem>,
    next: Option<String>,
    robux: Remote<i64>,
    buying: Option<CatalogItem>,
    buy: Option<Task<String>>,
    msg: Option<(bool, String)>,
    for_account: Option<u64>,
}

fn price_label(i: &CatalogItem) -> String {
    if i.off_sale {
        "Off sale".into()
    } else {
        match i.price {
            Some(0) => "Free".into(),
            Some(p) => format!("R$ {}", widgets::commas(p)),
            None => "—".into(),
        }
    }
}

pub fn show(app: &mut App, st: &mut State, ui: &mut Ui) {
    let p = widgets::pal(ui);
    let ctx = ui.ctx().clone();
    st.items.poll();
    st.more.poll();
    st.robux.poll();
    if st.for_account != app.active_id() {
        st.for_account = app.active_id();
        st.robux.clear();
    }
    if app.active_id().is_some() {
        st.robux.ensure(&ctx, economy::robux);
    }
    if let Some(t) = &mut st.buy {
        if let Some(r) = t.take() {
            st.buy = None;
            st.buying = None;
            st.msg = Some(match r {
                Ok(m) => (false, m),
                Err(e) => (true, e),
            });
            st.robux.clear();
        }
    }
    if let Some((items, next)) = st.items.data.take() {
        st.list = items;
        st.next = next;
    }
    if let Some((items, next)) = st.more.data.take() {
        st.list.extend(items);
        st.next = next;
    }
    let sub = st.robux.data.map(|r| format!("Balance: R$ {}", widgets::commas(r)));
    widgets::page_header(ui, "Marketplace", sub.as_deref(), |_| {});
    let before = st.query.clone();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let sorts: Vec<&str> = CATALOG_SORTS.iter().map(|s| s.0).collect();
        let w = ui.available_width() - 180.0;
        widgets::search(ui, &mut st.query, "Search items", w);
        widgets::select(ui, "market-sort", &mut st.sort, &sorts, 172.0);
    });
    let now = ui.input(|i| i.time);
    if st.query != before {
        st.typed_at = now;
    }
    ui.add_space(12.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        for (i, (c, _)) in CATALOG_CATEGORIES.iter().enumerate() {
            if widgets::tab_button(ui, c, None, st.category == i).clicked() {
                st.category = i;
            }
        }
    });
    ui.add_space(12.0);
    let key = (st.query.trim().to_string(), st.category, st.sort);
    if st.key.as_ref() != Some(&key) {
        if now - st.typed_at > 0.3 {
            st.key = Some(key.clone());
            st.list.clear();
            st.next = None;
            st.items.clear();
            let (q, c, s) = key;
            st.items.load(&ctx, async move { economy::catalog_search(&q, c, s, None).await });
        } else {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
    if let Some((err, m)) = &st.msg {
        widgets::notice(ui, m.clone(), *err);
        ui.add_space(12.0);
    }
    if let Some(e) = &st.items.error {
        widgets::notice(ui, e.clone(), true);
        ui.add_space(12.0);
    }
    if st.items.loading() {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(13.0).color(p.mute));
            ui.label(RichText::new("Loading…").size(12.0).color(p.mute));
        });
        return;
    }
    if st.list.is_empty() {
        ui.label(RichText::new("No items found.").size(13.0).color(p.mute));
        return;
    }
    let gap = 16.0;
    let w = ui.available_width();
    let cols = ((w + gap) / (150.0 + gap)).floor().max(1.0) as usize;
    let cw = (w - gap * (cols as f32 - 1.0)) / cols as f32;
    let mut buy = None;
    let mut track = None;
    let list = st.list.clone();
    for (ri, row) in list.chunks(cols).enumerate() {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (ci, i) in row.iter().enumerate() {
                ui.vertical(|ui| {
                    ui.set_width(cw);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(cw), Sense::hover());
                    if !ui.is_rect_visible(r) {
                        return;
                    }
                    ui.painter().rect_filled(r, 8, p.raise);
                    if let Some(t) = &i.thumbnail {
                        egui::Image::new(t.clone()).corner_radius(8).fit_to_exact_size(r.size()).paint_at(ui, r);
                    }
                    ui.painter().rect_stroke(r, 8, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
                    if i.limited {
                        let g = ui.painter().layout_no_wrap("LIMITED".into(), widgets::font_semibold(10.0), p.ink);
                        let br = egui::Rect::from_min_size(r.min + Vec2::splat(8.0), g.size() + Vec2::new(12.0, 4.0));
                        ui.painter().rect_filled(br, 4, p.fg);
                        ui.painter().galley(br.min + Vec2::new(6.0, 2.0), g, p.ink);
                    }
                    if ui.rect_contains_pointer(r) {
                        let bar = egui::Rect::from_min_max(egui::pos2(r.left() + 8.0, r.bottom() - 40.0), egui::pos2(r.right() - 8.0, r.bottom() - 8.0));
                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(bar).layout(egui::Layout::right_to_left(egui::Align::Center)).id_salt(("tile", ri, ci)));
                        child.spacing_mut().item_spacing.x = 6.0;
                        if btn(&mut child, Variant::Secondary, Some(ic::EXTERNAL_LINK), "").on_hover_text("Open on Roblox").clicked() {
                            let kind = if i.item_type == "Bundle" { "bundles" } else { "catalog" };
                            let _ = open::that(format!("https://www.roblox.com/{kind}/{}", i.id));
                        }
                        if btn(&mut child, Variant::Secondary, Some(ic::BELL_PLUS), "").on_hover_text("Track price").clicked() {
                            track = Some(i.clone());
                        }
                        let label = if i.price == Some(0) { "Get" } else { "Buy" };
                        let can = !i.off_sale && i.price.is_some();
                        child.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.spacing_mut().interact_size.x = ui.available_width();
                            if btn_ex(ui, Variant::Primary, None, label, can).clicked() {
                                buy = Some(i.clone());
                            }
                        });
                    }
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(medium(&i.name, 13.0)).truncate());
                    ui.horizontal(|ui| {
                        ui.add(egui::Label::new(RichText::new(&i.creator_name).size(11.0).color(p.mute)).truncate());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(medium(price_label(i), 11.0).color(p.dim));
                        });
                    });
                });
            }
        });
        ui.add_space(gap);
    }
    if let Some(next) = st.next.clone() {
        let loading = st.more.loading();
        let r = ui.add_sized([ui.available_width(), 34.0], egui::Button::new(RichText::new(if loading { "Loading…" } else { "Load more" }).size(12.5)).fill(p.raise).stroke(Stroke::new(1.0, p.line_strong)).corner_radius(6));
        if r.clicked() && !loading {
            let (q, c, s) = st.key.clone().unwrap_or_default();
            st.more.load(&ctx, async move { economy::catalog_search(&q, c, s, Some(&next)).await });
        }
    }
    if let Some(i) = track {
        economy::track_item(&i.item_type, i.id, &i.name, i.thumbnail.clone());
        st.msg = Some((false, format!("Tracking {}. You'll get a notification when it gets cheaper or back on sale.", i.name)));
    }
    if let Some(i) = buy {
        st.buying = Some(i);
    }
    confirm(st, &ctx);
}

fn confirm(st: &mut State, ctx: &egui::Context) {
    let Some(i) = st.buying.clone() else { return };
    let p = widgets::palette();
    let busy = st.buy.is_some();
    let robux = st.robux.data;
    let short = matches!((robux, i.price), (Some(r), Some(pr)) if r < pr);
    let mut close = false;
    let open = widgets::modal(ctx, "buy", "Confirm purchase", false, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            if i.thumbnail.is_some() {
                let r = widgets::image(ui, i.thumbnail.as_deref(), Vec2::splat(80.0), 6);
                ui.painter().rect_stroke(r.rect, 6, Stroke::new(1.0, p.line), egui::StrokeKind::Inside);
            }
            ui.vertical(|ui| {
                ui.add(egui::Label::new(medium(&i.name, 14.0)).wrap());
                ui.label(RichText::new(format!("by {}", i.creator_name)).size(12.0).color(p.mute));
                ui.add_space(6.0);
                ui.label(semibold(price_label(&i), 15.0));
            });
        });
        ui.add_space(12.0);
        if let (Some(r), Some(pr)) = (robux, i.price) {
            let mut t = format!("Balance after: R$ {}", widgets::commas(r - pr));
            if short {
                t += " — not enough Robux.";
            }
            ui.label(RichText::new(t).size(12.0).color(p.dim));
        }
        ui.add(egui::Label::new(RichText::new("Purchases can't be undone. If the price changes before Roblox confirms, nothing is bought.").size(12.0).color(p.mute)).wrap());
        ui.add_space(16.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let label = if busy {
                "Buying…".to_string()
            } else if i.price == Some(0) {
                "Get for free".into()
            } else {
                format!("Buy for R$ {}", widgets::commas(i.price.unwrap_or(0)))
            };
            if btn_ex(ui, Variant::Primary, None, &label, !busy && !short).clicked() {
                let (kind, id, price) = (i.item_type.clone(), i.id, i.price.unwrap_or(0));
                st.buy = Some(Task::spawn(ui.ctx(), async move { economy::purchase(&kind, id, price).await }));
            }
            if btn_ex(ui, Variant::Ghost, None, "Cancel", !busy).clicked() {
                close = true;
            }
        });
    });
    if (close || !open) && !busy {
        st.buying = None;
    }
}
