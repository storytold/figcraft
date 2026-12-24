//! Board tables in the UI: while typing in a cell, Tab types in the next cell in reading order and
//! Shift+Tab in the previous one, and Tab in the last cell adds a row, one undo step.

use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use figcraft_doc::{NodeId, NodeKind};
use serde_json::json;

use crate::board_ui_tests::board;
use crate::layers_drag_tests::Ui;
use crate::shortcuts_tests::press;

fn double_click(u: &mut Ui, p: Pos2) {
    u.frame(vec![Event::PointerMoved(p)]);
    for _ in 0..2 {
        for pressed in [true, false] {
            u.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
        }
    }
    u.frame(vec![]);
}

/// The rows of table `t`, each its cells' text layers.
fn grid(u: &Ui, t: NodeId) -> Vec<Vec<NodeId>> {
    let d = u.app.session.doc().unwrap();
    let is_text = |c: &NodeId| d.node(*c).is_some_and(|n| matches!(n.kind, NodeKind::Text(_)));
    let rows = d.node(t).unwrap().children.iter().filter(|r| d.node(**r).is_some_and(|n| !n.child_layout.absolute));
    rows.map(|r| d.node(*r).unwrap().children.iter().map(|c| d.node(*c).unwrap().children.iter().copied().find(is_text).unwrap()).collect()).collect()
}

fn typing_in(u: &Ui) -> Option<NodeId> {
    u.app.session.ds().ok()?.text_edit.as_ref().map(|te| te.id)
}

fn text(u: &Ui, id: NodeId) -> String {
    match &u.app.session.doc().unwrap().node(id).unwrap().kind {
        NodeKind::Text(t) => t.characters.clone(),
        _ => panic!("not a text layer"),
    }
}

/// A 2 × 2 table at the page's origin, typing in its first cell.
fn table(u: &mut Ui) -> NodeId {
    let t = NodeId(u.app.run("board.table", json!({"rows": 2, "columns": 2, "x": 0, "y": 0})).unwrap()["id"].as_u64().unwrap());
    u.frame(vec![]);
    let at = u.app.to_screen(40.0, 20.0);
    double_click(u, at);
    assert_eq!(typing_in(u), Some(grid(u, t)[0][0]), "typing in the first cell");
    t
}

#[test]
fn tab_types_in_the_next_cell_and_wraps_to_the_next_row() {
    let mut u = board();
    let t = table(&mut u);
    u.frame(vec![Event::Text("a".into())]);
    press(&mut u, Key::Tab, Modifiers::NONE);
    let g = grid(&u, t);
    assert_eq!(typing_in(&u), Some(g[0][1]), "the next cell on the row");
    assert_eq!(text(&u, g[0][0]), "a", "no tab typed");
    u.frame(vec![Event::Text("b".into())]);
    press(&mut u, Key::Tab, Modifiers::NONE);
    assert_eq!(typing_in(&u), Some(g[1][0]), "the next row's first cell");
    u.frame(vec![Event::Text("c".into())]);
    assert_eq!((text(&u, g[0][1]), text(&u, g[1][0])), ("b".into(), "c".into()));
    // An empty cell Tab passed keeps its text layer.
    press(&mut u, Key::Tab, Modifiers::NONE);
    press(&mut u, Key::Tab, Modifiers::SHIFT);
    assert_eq!(grid(&u, t), g);
}

#[test]
fn shift_tab_types_in_the_previous_cell_and_stops_at_the_first() {
    let mut u = board();
    let t = table(&mut u);
    let g = grid(&u, t);
    for _ in 0..3 {
        press(&mut u, Key::Tab, Modifiers::NONE);
    }
    assert_eq!(typing_in(&u), Some(g[1][1]));
    for want in [g[1][0], g[0][1], g[0][0], g[0][0]] {
        press(&mut u, Key::Tab, Modifiers::SHIFT);
        assert_eq!(typing_in(&u), Some(want));
    }
    let te = u.app.session.ds().unwrap().text_edit.clone().unwrap();
    assert_eq!(te.caret, te.anchor, "an empty cell, nothing typed");
    assert_eq!(text(&u, g[0][0]), "");
}

#[test]
fn tab_in_the_last_cell_adds_a_row_in_one_undo_step() {
    let mut u = board();
    let t = table(&mut u);
    for _ in 0..3 {
        press(&mut u, Key::Tab, Modifiers::NONE);
    }
    let before = grid(&u, t);
    press(&mut u, Key::Tab, Modifiers::NONE);
    let g = grid(&u, t);
    assert!(g.len() > before.len(), "a row added");
    assert_eq!(g.last().map(Vec::len), Some(2), "as wide as the others");
    assert_eq!(typing_in(&u), Some(g[2][0]), "typing in its first cell");
    u.frame(vec![Event::Text("new".into())]);
    assert_eq!(text(&u, g[2][0]), "new");
    press(&mut u, Key::Escape, Modifiers::NONE);
    u.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(grid(&u, t).len(), g.len(), "the typing first");
    u.app.run("edit.undo", json!({})).unwrap();
    assert_eq!(grid(&u, t), before, "then the row, at once");
}

/// Takes text layer `id` out of its cell, as boards saved before emptied cell text was kept have
/// it; the cell's.
fn drop_text(u: &mut Ui, id: NodeId) -> NodeId {
    let doc = u.app.session.doc_mut().unwrap();
    let cell = doc.node(id).unwrap().parent.unwrap();
    doc.remove(id).unwrap();
    cell
}

/// The text layer typed in, which must be in cell `cell`.
fn typing_in_cell(u: &Ui, cell: NodeId) -> NodeId {
    let id = typing_in(u).expect("typing");
    assert_eq!(u.app.session.doc().unwrap().node(id).unwrap().parent, Some(cell), "typing in that cell");
    id
}

#[test]
fn tab_and_shift_tab_type_in_a_cell_left_without_text() {
    let mut u = board();
    let t = table(&mut u);
    let g = grid(&u, t);
    let cell = drop_text(&mut u, g[0][1]);
    press(&mut u, Key::Tab, Modifiers::NONE);
    let id = typing_in_cell(&u, cell);
    u.frame(vec![Event::Text("x".into())]);
    assert_eq!(text(&u, id), "x");
    for _ in 0..2 {
        press(&mut u, Key::Tab, Modifiers::NONE);
    }
    assert_eq!(typing_in(&u), Some(g[1][1]));
    let cell = drop_text(&mut u, g[1][0]);
    press(&mut u, Key::Tab, Modifiers::SHIFT);
    let id = typing_in_cell(&u, cell);
    u.frame(vec![Event::Text("y".into())]);
    assert_eq!(text(&u, id), "y");
}

/// The list paragraph at the start of text layer `id`, as (style, nesting).
fn list_at_start(u: &Ui, id: NodeId) -> (figcraft_doc::ListStyle, u8) {
    match &u.app.session.doc().unwrap().node(id).unwrap().kind {
        NodeKind::Text(t) => {
            let p = t.para_list(t.para_of(0));
            (p.list, p.indent)
        }
        _ => panic!("not a text layer"),
    }
}

/// Starts a bulleted list in the cell being typed in ("- " then text).
fn type_list(u: &mut Ui) {
    for typed in ["-", " ", "item"] {
        u.frame(vec![Event::Text(typed.into())]);
    }
}

#[test]
fn tab_in_a_cell_holding_a_list_still_moves_between_cells() {
    let mut u = board();
    let t = table(&mut u);
    let g = grid(&u, t);
    type_list(&mut u);
    let listed = list_at_start(&u, g[0][0]);
    assert_ne!(listed.0, figcraft_doc::ListStyle::None, "the cell holds a list");
    press(&mut u, Key::Tab, Modifiers::NONE);
    assert_eq!(typing_in(&u), Some(g[0][1]), "the next cell, not a deeper item");
    press(&mut u, Key::Tab, Modifiers::SHIFT);
    assert_eq!(typing_in(&u), Some(g[0][0]), "back to the list's cell");
    press(&mut u, Key::Tab, Modifiers::SHIFT);
    assert_eq!(list_at_start(&u, g[0][0]), listed, "Shift+Tab in the first cell leaves the list as it was");
    // A list in the last cell: Tab still adds a row.
    for _ in 0..3 {
        press(&mut u, Key::Tab, Modifiers::NONE);
    }
    assert_eq!(typing_in(&u), Some(g[1][1]));
    type_list(&mut u);
    press(&mut u, Key::Tab, Modifiers::NONE);
    let after = grid(&u, t);
    assert!(after.len() > g.len(), "a row added");
    assert_eq!(typing_in(&u), after.last().and_then(|r| r.first()).copied());
    assert_eq!(list_at_start(&u, g[1][1]).1, listed.1, "the list's item not nested");
}
