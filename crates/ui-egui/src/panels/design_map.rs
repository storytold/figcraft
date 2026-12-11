//! The Assets panel's design-system map ([`figcraft_engine::components::dependency_map`], the
//! `component.map` command): a check list of this file's components missing a description or a
//! documentation link, then every component with the components it uses as nested instances and
//! those using it. Clicking a row (or Enter on it) selects that component, on its page, and zooms
//! to it.

use std::sync::Arc;

use egui::{CornerRadius, Id, Sense, Ui, pos2, vec2};
use figcraft_doc::{Document, NodeId};
use figcraft_engine::components::{NO_DESCRIPTION, NO_DOCS_URL, dependency_map};
use serde_json::json;

use super::assets_panel::{PAD, back_header, hint, title};
use crate::FigApp;
use crate::a11y::Tip;
use crate::i18n::{tr, trf};
use crate::theme::{Tokens, regular};
use crate::widgets::{flip_x, rtl, start_align};

/// A local component or set as listed: its name, what documentation it lacks and its links.
struct Row {
    id: NodeId,
    name: String,
    /// What it lacks, as shown; empty when documented.
    missing: String,
    /// What it uses and what uses it, as shown.
    links: String,
}

/// The rows, for the tab (`uid`) and revision they were built from.
struct Listing {
    key: (u64, u64),
    rows: Vec<Row>,
}

fn names(doc: &Document, ids: &[NodeId]) -> String {
    ids.iter().filter_map(|i| doc.node(*i)).map(|n| n.name.as_str()).collect::<Vec<_>>().join(", ")
}

fn build(doc: &Document, key: (u64, u64)) -> Listing {
    let rows = dependency_map(doc)
        .into_iter()
        .filter(|e| !doc.is_remote(e.id))
        .filter_map(|e| {
            let name = doc.node(e.id)?.name.clone();
            let missing = match (e.missing.contains(&NO_DESCRIPTION), e.missing.contains(&NO_DOCS_URL)) {
                (true, true) => tr("No description or documentation link"),
                (true, false) => tr("No description"),
                (false, true) => tr("No documentation link"),
                (false, false) => "",
            };
            let mut links = Vec::new();
            if !e.uses.is_empty() {
                links.push(trf("Uses {names}", &[("names", &names(doc, &e.uses))]));
            }
            if !e.used_by.is_empty() {
                links.push(trf("Used by {names}", &[("names", &names(doc, &e.used_by))]));
            }
            let links = if links.is_empty() { tr("Uses no components, and none use it").to_string() } else { links.join(" · ") };
            Some(Row { id: e.id, name, missing: missing.to_string(), links })
        })
        .collect();
    Listing { key, rows }
}

/// A two-line row: the component's name and `detail`. True when clicked (or Enter on it).
fn row(ui: &mut Ui, w: f32, r: &Row, detail: &str, selected: bool) -> bool {
    let t = Tokens::get(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 36.0), Sense::click());
    if selected || resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::ZERO, if selected { t.selected_row } else { t.hover });
    }
    let rtl = rtl(ui);
    let x = flip_x(rtl, rect, rect.min.x + PAD);
    crate::bidi::paint_name_from(ui.painter(), pos2(x, rect.min.y + 11.0), rtl, &r.name, regular(11.0), t.text, w - PAD * 2.0);
    let detail_shown = crate::widgets::elide_font(ui, detail, w - PAD * 2.0, regular(10.0));
    // The full detail when it was cut short.
    let tip = if detail_shown == detail { tr("Select this component").to_string() } else { format!("{detail}\n{}", tr("Select this component")) };
    ui.painter().text(pos2(x, rect.min.y + 26.0), start_align(rtl), detail_shown, regular(10.0), t.text_secondary);
    crate::a11y::named_button(&resp, &format!("{}, {detail}", r.name));
    resp.tip(&tip).clicked()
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
        if listing.rows.is_empty() {
            hint(ui, tr("No components in this file yet."));
            return;
        }
        title(ui, w, tr("Missing documentation"));
        let undocumented: Vec<&Row> = listing.rows.iter().filter(|r| !r.missing.is_empty()).collect();
        if undocumented.is_empty() {
            hint(ui, tr("Every component has a description and a documentation link."));
        }
        for r in undocumented {
            if row(ui, w, r, &r.missing, selection.contains(&r.id)) {
                picked = Some(r.id);
            }
        }
        crate::widgets::separator(ui);
        ui.add_space(4.0);
        title(ui, w, tr("Dependencies"));
        for r in &listing.rows {
            if row(ui, w, r, &r.links, selection.contains(&r.id)) {
                picked = Some(r.id);
            }
        }
    });
    if let Some(id) = picked
        && app.run("select.set", json!({"ids": [id]})).is_some()
    {
        app.run("view.zoomSelection", json!({}));
    }
}
