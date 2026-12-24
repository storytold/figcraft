//! Optional, read-only summary along the bottom of the editor (#3418).

use crate::i18n::{tr, trf};
use crate::theme::{Tokens, regular};
use figcraft_doc::{Document, NodeId};
use figcraft_engine::DocState;
use std::sync::{Arc, Weak};

#[derive(Clone)]
struct PageCount {
    base: Weak<Document>,
    page: NodeId,
    file_nodes: usize,
    layers: usize,
}

/// Count nested layers too. On a multi-page file, keep the count across frames and pointer
/// moves. A gesture that adds or removes layers changes the node count even before it commits.
fn layer_count(ui: &egui::Ui, ds: &DocState) -> usize {
    let count = ds.doc.node_count();
    if ds.doc.pages.len() == 1 {
        return count.saturating_sub(1);
    }
    let id = egui::Id::unique("status_layer_count");
    let base = ds.interaction.as_ref().map_or(&ds.doc, |drag| &drag.doc);
    if let Some(saved) = ui.data(|d| d.get_temp::<PageCount>(id))
        && saved.base.as_ptr() == Arc::as_ptr(base)
        && saved.page == ds.page
        && saved.file_nodes == count
    {
        return saved.layers;
    }
    let layers = ds.doc.subtree(ds.page).len().saturating_sub(1);
    ui.data_mut(|d| d.insert_temp(id, PageCount { base: Arc::downgrade(base), page: ds.page, file_nodes: count, layers }));
    layers
}

pub(super) fn show(ui: &mut egui::Ui, session: &figcraft_engine::Session, t: &Tokens) {
    let Ok(ds) = session.ds() else { return };
    let view = &ds.view;
    if view.ui_hidden || !view.status_bar {
        return;
    }
    let mode = if ds.vector_edit.is_some() || ds.text_edit.is_some() { tr("Edit mode") } else { tr("Object mode") };
    let zoom = format!("{}%", (view.zoom * 100.0).round());
    let selected = trf("{selected} of {total} selected", &[("selected", &ds.selection.len()), ("total", &layer_count(ui, ds))]);
    let objects = if view.snap_objects { tr("Snap to objects on") } else { tr("Snap to objects off") };
    let geometry = if view.snap_geometry { tr("Snap to geometry on") } else { tr("Snap to geometry off") };
    let pixels = if view.snap_pixel { tr("Snap to pixel grid on") } else { tr("Snap to pixel grid off") };
    let frame = egui::Frame::NONE.fill(t.panel).inner_margin(egui::Margin::symmetric(12, 3));
    egui::Panel::bottom("canvas_status").resizable(false).frame(frame).show(ui, |ui| {
        ui.spacing_mut().item_spacing = egui::vec2(16.0, 0.0);
        ui.horizontal_wrapped(|ui| {
            for label in [mode, &zoom, &selected, objects, geometry, pixels] {
                ui.add(egui::Label::new(egui::RichText::new(label).font(regular(12.0)).color(t.text)).selectable(false));
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use crate::layers_drag_tests::Ui;
    use figcraft_engine::Session;
    use serde_json::json;

    #[test]
    fn status_bar_follows_the_active_page_selection_and_edit_mode() {
        let mut s = Session::new();
        s.execute("shape.rectangle", &json!({})).unwrap();
        s.execute("page.add", &json!({})).unwrap();
        let frame = s.execute("frame.create", &json!({})).unwrap()["id"].clone();
        let rect = s.execute("shape.rectangle", &json!({"parent": frame})).unwrap()["id"].clone();
        let mut u = Ui::new(s);
        let labels = |u: &mut Ui| {
            u.frame(vec![]);
            u.frame_output(vec![])
                .shapes
                .into_iter()
                .filter_map(|s| match s.shape {
                    egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert!(!labels(&mut u).iter().any(|t| t == "1 of 2 selected"));
        u.app.session.execute("view.statusBar", &json!({})).unwrap();
        u.app.session.execute("view.set", &json!({"zoom": 1.25})).unwrap();
        u.app.session.execute("view.snapGeometry", &json!({"on": false})).unwrap();
        let row = labels(&mut u);
        for want in ["Object mode", "125%", "1 of 2 selected", "Snap to objects on", "Snap to geometry off", "Snap to pixel grid on"] {
            assert!(row.iter().any(|t| t == want), "missing {want} in {row:?}");
        }
        u.app.session.execute("vector.edit.begin", &json!({"id": rect})).unwrap();
        assert!(labels(&mut u).iter().any(|t| t == "Edit mode"));
        u.app.session.execute("vector.edit.end", &json!({})).unwrap();
        u.app.session.execute("page.select", &json!({"index": 0})).unwrap();
        u.app.session.execute("select.none", &json!({})).unwrap();
        assert!(labels(&mut u).iter().any(|t| t == "0 of 1 selected"));
        u.screen.x = 360.0;
        u.app.session.execute("shape.rectangle", &json!({})).unwrap();
        let narrow = labels(&mut u);
        assert!(narrow.iter().any(|t| t == "1 of 2 selected"));
        assert!(narrow.iter().any(|t| t == "Snap to pixel grid on"));
        u.app.session.execute("view.toggleUi", &json!({})).unwrap();
        assert!(!labels(&mut u).iter().any(|t| t == "1 of 2 selected" || t == "Snap to pixel grid on"));
    }
}
