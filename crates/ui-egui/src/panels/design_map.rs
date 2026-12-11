//! The Assets panel's design-system map ([`figcraft_engine::components::dependency_map`], the
//! `component.map` command): a check list of this file's components missing a description or a
//! documentation link, then every component with the components it uses as nested instances and
//! those using it. Clicking a row (or Enter on it) selects that component, on its page, and zooms
//! to it.

use std::sync::Arc;

use egui::{CornerRadius, Id, Rect, Sense, Ui, pos2, vec2};
use figcraft_doc::{Document, NodeId};
use figcraft_engine::components::{NO_DESCRIPTION, NO_DOCS_URL, dependency_map};
use serde_json::json;

use super::assets_panel::{PAD, back_header, hint, title};
use crate::FigApp;
use crate::i18n::{tr, trf};
use crate::theme::{Tokens, regular};
use crate::widgets::{flip_x, rtl, start_align};

/// Rows are this tall: only those in view (and one past each end, for the keyboard) are laid out.
const ROW_H: f32 = 36.0;

/// A local component or set as listed: its name and the line under it.
struct Row {
    id: NodeId,
    name: String,
    detail: String,
}

/// The two lists, for the tab (`uid`) and revision they were built from.
struct Listing {
    key: (u64, u64),
    /// Those missing documentation, with what they lack.
    undocumented: Vec<Row>,
    /// Every one, with what it uses and what uses it.
    dependencies: Vec<Row>,
}

fn names(doc: &Document, ids: &[NodeId]) -> String {
    ids.iter().filter_map(|i| doc.node(*i)).map(|n| n.name.as_str()).collect::<Vec<_>>().join(", ")
}

fn build(doc: &Document, key: (u64, u64)) -> Listing {
    let mut listing = Listing { key, undocumented: Vec::new(), dependencies: Vec::new() };
    for e in dependency_map(doc).into_iter().filter(|e| !doc.is_remote(e.id)) {
        let Some(name) = doc.node(e.id).map(|n| n.name.clone()) else { continue };
        let missing = match (e.missing.contains(&NO_DESCRIPTION), e.missing.contains(&NO_DOCS_URL)) {
            (true, true) => Some(tr("No description or documentation link")),
            (true, false) => Some(tr("No description")),
            (false, true) => Some(tr("No documentation link")),
            (false, false) => None,
        };
        if let Some(m) = missing {
            listing.undocumented.push(Row { id: e.id, name: name.clone(), detail: m.to_string() });
        }
        let mut links = Vec::new();
        if !e.uses.is_empty() {
            links.push(trf("Uses {names}", &[("names", &names(doc, &e.uses))]));
        }
        if !e.used_by.is_empty() {
            links.push(trf("Used by {names}", &[("names", &names(doc, &e.used_by))]));
        }
        let detail = if links.is_empty() { tr("Uses no components, and none use it").to_string() } else { links.join(" · ") };
        listing.dependencies.push(Row { id: e.id, name, detail });
    }
    listing
}

/// Two-line rows (the component's name and its detail) of the list keyed `salt`; the component
/// whose row was clicked (or had Enter pressed on it).
fn rows(ui: &mut Ui, w: f32, salt: &str, list: &[Row], selection: &[NodeId]) -> Option<NodeId> {
    let t = Tokens::get(ui.ctx());
    let (all, _) = ui.allocate_exact_size(vec2(w, list.len() as f32 * ROW_H), Sense::hover());
    let clip = ui.clip_rect();
    let first = ((clip.min.y - all.min.y) / ROW_H).floor().max(1.0) as usize - 1;
    let last = (((clip.max.y - all.min.y) / ROW_H).ceil().max(0.0) as usize + 1).min(list.len());
    let rtl = rtl(ui);
    let mut picked = None;
    for (i, r) in list.iter().enumerate().take(last).skip(first) {
        let rect = Rect::from_min_size(pos2(all.min.x, all.min.y + i as f32 * ROW_H), vec2(w, ROW_H));
        let resp = ui.interact(rect, Id::unique(salt).with(r.id), Sense::click());
        if resp.gained_focus() {
            resp.scroll_to_me(None);
        }
        let selected = selection.contains(&r.id);
        if selected || resp.hovered() {
            ui.painter().rect_filled(rect, CornerRadius::ZERO, if selected { t.selected_row } else { t.hover });
        }
        let x = flip_x(rtl, rect, rect.min.x + PAD);
        crate::bidi::paint_name_from(ui.painter(), pos2(x, rect.min.y + 11.0), rtl, &r.name, regular(11.0), t.text, w - PAD * 2.0);
        let shown = crate::widgets::elide_font(ui, &r.detail, w - PAD * 2.0, regular(10.0));
        // The full detail when it was cut short.
        let tip = if shown == r.detail { tr("Select this component").to_string() } else { format!("{}\n{}", r.detail, tr("Select this component")) };
        ui.painter().text(pos2(x, rect.min.y + 26.0), start_align(rtl), shown, regular(10.0), t.text_secondary);
        crate::a11y::list_item(&resp, &format!("{}, {}", r.name, r.detail), selected);
        if resp.on_hover_text(tip).clicked() {
            picked = Some(r.id);
        }
    }
    picked
}

pub fn show(app: &mut FigApp, ui: &mut Ui) {
    let w = ui.available_width();
    if back_header(ui, w, "asset_map_back", tr("Design system map")) {
        app.ui.design_map = false;
        return;
    }
    let Ok(ds) = app.session.ds() else { return };
    let key = (ds.uid, ds.revision);
    let listing_id = Id::unique("asset_design_map");
    let listing = match ui.data(|d| d.get_temp::<Arc<Listing>>(listing_id)) {
        Some(l) if l.key == key => l,
        _ => {
            let l = Arc::new(build(&ds.doc, key));
            ui.data_mut(|d| d.insert_temp(listing_id, l.clone()));
            l
        }
    };
    let selection = app.session.selection();
    let mut picked = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        if listing.dependencies.is_empty() {
            hint(ui, tr("No components in this file yet."));
            return;
        }
        title(ui, w, tr("Missing documentation"));
        if listing.undocumented.is_empty() {
            hint(ui, tr("Every component has a description and a documentation link."));
        }
        picked = rows(ui, w, "asset_map_check", &listing.undocumented, &selection);
        crate::widgets::separator(ui);
        ui.add_space(4.0);
        title(ui, w, tr("Dependencies"));
        picked = rows(ui, w, "asset_map_links", &listing.dependencies, &selection).or(picked);
    });
    if let Some(id) = picked
        && app.run("select.set", json!({"ids": [id]})).is_some()
    {
        app.run("view.zoomSelection", json!({}));
    }
}
