//! Widgets on boards: the plugin widgets of design files are inserted, clicked, typed in
//! and kept on a board file as on a design file.

use serde_json::json;

use crate::components::tests::{ex, idv, node};
use crate::plugins_tests::install;
use crate::tools::{PointerEvent, PointerKind};
use crate::widgets_tests::state;
use crate::{Session, textedit};
use figcraft_doc::{FileKind, NodeId};

/// A board with the note widget (a field and a clickable square) inserted on it; the tally
/// widget is installed too.
pub(crate) fn board_with_note() -> (Session, NodeId) {
    let mut s = crate::widgets_tests::session();
    install(&mut s, crate::widget_input_tests::manifest("org.test.note", 4), &crate::widget_input_tests::note(""));
    ex(&mut s, "file.newBoard", json!({}));
    let w = idv(&ex(&mut s, "widget.insert", json!({"plugin": "org.test.note", "x": 400, "y": 40})));
    (s, w)
}

fn at(kind: PointerKind, p: figcraft_geom::Point) -> PointerEvent {
    PointerEvent::at(kind, p.x, p.y, 1.0)
}

#[test]
fn a_widget_on_a_board_takes_clicks_and_typing_and_survives_a_reload() {
    let (mut s, w) = board_with_note();
    assert!(crate::board::is_board(s.doc().unwrap()));
    let listed = ex(&mut s, "widget.list", json!({}));
    assert!(listed["widgets"].as_array().unwrap().iter().any(|x| x["id"] == json!(w)), "{listed}");
    // A click on the tally's button with the board's Move tool calls its plugin back.
    let (tally, _) = crate::widgets_tests::insert(&mut s);
    let button = node(&s, tally).children[1];
    let p = s.doc().unwrap().world_bounds(button).unwrap().center();
    ex(&mut s, "select.set", json!({"ids": []}));
    s.pointer(&at(PointerKind::Down, p)).unwrap();
    s.pointer(&at(PointerKind::Up, p)).unwrap();
    assert_eq!(state(&mut s, tally), json!({"n": 2}), "the click reached the plugin");
    // Typing in its field goes to the plugin, as on a design file.
    ex(&mut s, "widget.setText", json!({"id": w, "field": "label", "value": "On a board"}));
    assert_eq!(state(&mut s, w), json!({"label": "On a board"}));
    // Saved and opened again it is still a board with a working widget.
    let bytes = figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
    let (back, _) = figcraft_format::load_bytes(&bytes).unwrap();
    assert_eq!(back.kind, FileKind::Board);
    s.ds_mut().unwrap().doc = std::sync::Arc::new(back);
    assert_eq!(state(&mut s, w), json!({"label": "On a board"}), "the state is saved with the board");
    ex(&mut s, "widget.setText", json!({"id": w, "field": "label", "value": "Again"}));
    assert_eq!(state(&mut s, w), json!({"label": "Again"}));
}

#[test]
fn double_clicking_a_widget_field_on_a_board_edits_it() {
    let (mut s, w) = board_with_note();
    let field = node(&s, w).children[0];
    // A fixed size, so the field has an area to click on even where no font lays its text out.
    ex(&mut s, "node.set", json!({"id": field, "props": {"textAutoResize": "none", "width": 120, "height": 20}}));
    let b = s.doc().unwrap().world_bounds(field).unwrap();
    assert!(b.width() > 1.0 && b.height() > 1.0, "the field has an area: {b:?}");
    let p = b.center();
    s.pointer(&at(PointerKind::Down, p)).unwrap();
    s.pointer(&at(PointerKind::Up, p)).unwrap();
    s.pointer(&at(PointerKind::Down, p)).unwrap();
    s.pointer(&at(PointerKind::DoubleClick, p)).unwrap();
    assert_eq!(s.ds().unwrap().text_edit.as_ref().map(|te| te.id), Some(field), "a double-click edits the field");
    textedit::insert(&mut s, "Hi").unwrap();
    ex(&mut s, "text.edit.end", json!({}));
    assert_eq!(state(&mut s, w), json!({"label": "Hi"}));
}
