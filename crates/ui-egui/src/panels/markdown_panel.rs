//! The Markdown section of the Design panel (gap 31): the selected document's source in a field,
//! written back (`node.set {markdown}`) when the field loses focus; the canvas draws the headings,
//! paragraphs, lists and code it makes. Placing a document or double-clicking one puts the keyboard
//! here.

use egui::{Id, Ui};
use figcraft_doc::{Document, NodeId};
use serde_json::json;

use crate::FigApp;
use crate::i18n::tr;
use crate::widgets;

/// The id of document `id`'s source field (tests find it by this).
pub(crate) fn field_id(id: NodeId) -> Id {
    Id::unique(("markdown_source", id))
}

/// The section when the selection is one document; whether it was shown.
pub fn section(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId]) -> bool {
    // Asked for once: a request the selection doesn't meet is dropped, not kept for later.
    let focus = std::mem::take(&mut app.ui.focus_markdown);
    let [id] = *sel else { return false };
    let Some(source) = doc.node(id).and_then(|n| n.markdown.as_deref()) else { return false };
    widgets::section_header(ui, tr("Markdown"), &[], false);
    let rows = source.lines().count().clamp(6, 24);
    if let Some(new) = widgets::multiline_field(ui, field_id(id), source, tr("# Heading, - list item, ``` code"), rows) {
        app.run("node.set", json!({"id": id, "props": {"markdown": new}}));
    }
    if focus {
        app.ui.focus_markdown = !widgets::focus_after_canvas_press(ui, field_id(id));
    }
    ui.add_space(8.0);
    true
}
