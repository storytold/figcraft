//! The Outline section of a board's side panel (#2642): the selected mind map node's map as an
//! indented list beside the canvas. A row shows its node's text and edits it (`text.set`); the
//! selected node's row is highlighted and editing a row selects its node; Enter adds the next topic
//! and a list pasted in a row adds a topic per line after it (`board.mindMapPaste`);
//! Tab and Shift+Tab indent and outdent, Alt+Up and Alt+Down reorder, and a row dragged by its grip
//! lands beside the row it is dropped above (`board.mindMapMove`).

use egui::{Event, Id, Key, Modifiers, Rect, Sense, Ui, pos2, vec2};
use figcraft_doc::{Document, NodeId};
use figcraft_engine::board::{OutlineRow, OutlineStep, mind_outline, outline_drop, outline_step, owner_of_text, pasted_topics, text_of};
use serde_json::json;

use crate::FigApp;
use crate::i18n::tr;
use crate::icons::Icon;
use crate::list_drag::ListDrag;
use crate::theme::{Tokens, regular};
use crate::widgets::{self, PAD, PAD_RIGHT};

/// A row's height and how far each level is indented.
const ROW_H: f32 = 28.0;
const INDENT: f32 = 16.0;

/// The id of the field of `node`'s row (tests find rows by it).
pub(crate) fn field_id(node: NodeId) -> Id {
    Id::unique(("mind_outline", node))
}

/// The editor inside that field, which has the keyboard while the row is edited.
fn editor_id(node: NodeId) -> Id {
    field_id(node).with("te")
}

/// The node whose row takes the keyboard once it is shown (a topic just added; temp data).
fn pending_id() -> Id {
    Id::unique("mind_outline_pending")
}

/// The Outline section when the selection is in a mind map; whether it was shown.
pub fn section(app: &mut FigApp, ui: &mut Ui, doc: &Document, sel: &[NodeId]) -> bool {
    // Typing in a node on the canvas selects its text: the outline is its node's map.
    let Some(first) = sel.first().map(|s| owner_of_text(doc, *s).unwrap_or(*s)) else { return false };
    let rows = mind_outline(doc, first);
    if rows.is_empty() {
        return false;
    }
    if widgets::section_header(ui, tr("Outline"), &[(Icon::Plus, tr("Add a subtopic"))], false) == Some(0) {
        add(app, ui, first, "child");
    }
    let t = Tokens::get(ui.ctx());
    let rtl = widgets::rtl(ui);
    let pending: Option<NodeId> = ui.data_mut(|d| {
        let p = d.get_temp(pending_id());
        d.remove::<NodeId>(pending_id());
        p
    });
    let mut drag = ListDrag::in_order(ui, "mind_outline");
    for (i, row) in rows.iter().enumerate() {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW_H), Sense::hover());
        if sel.contains(&row.id) {
            ui.painter().rect_filled(r.shrink2(vec2(PAD_RIGHT, 2.0)), 5.0, t.selected_row);
        }
        if pending == Some(row.id) {
            ui.memory_mut(|m| m.request_focus(editor_id(row.id)));
        }
        let editing = ui.memory(|m| m.has_focus(editor_id(row.id)));
        if editing {
            keys(app, ui, &rows, i);
        }
        let x = r.min.x + PAD + row.depth as f32 * INDENT;
        let field = Rect::from_min_max(pos2(x.min(r.max.x - PAD_RIGHT - INDENT), r.min.y + 4.0), pos2(r.max.x - PAD_RIGHT, r.max.y - 4.0));
        let field = widgets::flip_rect(rtl, r, field);
        if let Some(text) = widgets::text_field_inline(ui, field_id(row.id), &row.text, field, regular(11.0))
            && let Some(label) = text_of(doc, row.id)
        {
            app.run("text.set", json!({"id": label, "characters": text}));
        }
        // Tab, Shift+Tab and the arrows are the row's own while it is edited (see `keys`). The
        // filter holds from the pass the field takes the keyboard, which the editor's own doesn't.
        let keeps = egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: false };
        ui.memory_mut(|m| {
            if m.has_focus(editor_id(row.id)) {
                m.request_focus_with_filter(editor_id(row.id), keeps);
            }
        });
        let clicked = drag.row_clicked(ui, i, r, r, || row.text.clone());
        // Editing a row, or a click on its grip, selects its node on the canvas.
        if (clicked || (!editing && ui.memory(|m| m.has_focus(editor_id(row.id))))) && sel != [row.id].as_slice() {
            app.run("select.set", json!({"ids": [row.id]}));
        }
    }
    if let Some((from, to)) = drag.finish(ui) {
        // The gap the row was let go in: `to` counts the rows above it once this one is gone.
        let gap = if to < from { to } else { to + 1 };
        if let (Some(row), Some(target)) = (rows.get(from), outline_drop(&rows, from, gap)) {
            move_to(app, row.id, target);
        }
    }
    ui.add_space(8.0);
    true
}

/// The keys of the row being edited, row `i`: Enter adds the next topic (a sibling after it, a
/// child of the first node) and edits it; Tab and Shift+Tab indent and outdent; Alt+Up and Alt+Down
/// move it among its siblings.
fn keys(app: &mut FigApp, ui: &Ui, rows: &[OutlineRow], i: usize) {
    let Some(row) = rows.get(i) else { return };
    let step = match widgets::take_tab(ui) {
        Some(back) => Some(if back { OutlineStep::Out } else { OutlineStep::In }),
        None => ui.input_mut(|inp| {
            if inp.consume_key(Modifiers::ALT, Key::ArrowUp) {
                Some(OutlineStep::Up)
            } else {
                inp.consume_key(Modifiers::ALT, Key::ArrowDown).then_some(OutlineStep::Down)
            }
        }),
    };
    if let Some(target) = step.and_then(|s| outline_step(rows, i, s)) {
        move_to(app, row.id, target);
    }
    if ui.input(|inp| inp.key_pressed(Key::Enter) && inp.modifiers.is_none()) {
        // The field commits its text after this (it sees the same Enter).
        add(app, ui, row.id, if row.depth == 0 { "child" } else { "sibling" });
    }
    // A pasted list becomes the next topics, as Enter adds one; the field never sees it. One line
    // pastes into the field as before.
    let list = ui.input_mut(|inp| {
        let at = inp.events.iter().position(|e| matches!(e, Event::Paste(t) if pasted_topics(t).is_some()))?;
        match inp.events.remove(at) {
            Event::Paste(t) => Some(t),
            _ => None,
        }
    });
    if let Some(text) = list {
        let relation = if row.depth == 0 { "child" } else { "sibling" };
        if crate::menus::paste_mind_list(app, &text, json!({"id": row.id, "relation": relation})) {
            // The new topics are selected; the row lets go of the keyboard so they stay so.
            ui.memory_mut(|m| m.surrender_focus(editor_id(row.id)));
        }
    }
}

/// `board.mindMapAdd` from `node` as `relation`; the new row takes the keyboard when it is shown.
fn add(app: &mut FigApp, ui: &Ui, node: NodeId, relation: &str) {
    let made = app.run("board.mindMapAdd", json!({"id": node, "relation": relation}));
    if let Some(new) = made.as_ref().and_then(|v| v["id"].as_u64()) {
        ui.data_mut(|d| d.insert_temp(pending_id(), NodeId(new)));
    }
}

/// `board.mindMapMove` of `node` to `(parent, index)` (no index: the end).
fn move_to(app: &mut FigApp, node: NodeId, (parent, index): (NodeId, Option<usize>)) {
    let mut p = json!({"id": node, "parent": parent});
    if let Some(index) = index {
        p["index"] = json!(index);
    }
    app.run("board.mindMapMove", p);
}
