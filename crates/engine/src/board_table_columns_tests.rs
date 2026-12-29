//! Board tables keep a width per column (#2176): a side drag grows only the last column, a corner
//! drag shares the change over every column, dragging the border between two columns of the
//! selected table sizes the one on its left (the table grows with it), and a table saved with
//! equal columns keeps its look.

use figcraft_doc::{HConstraint, NodeId, Sizing};
use serde_json::json;

use crate::board_tests::{board, id, node};
use crate::tools::{Cursor, PointerEvent, PointerKind};
use crate::{EngineError, Session};

/// A selected 3 × 3 table at 0,0, 480 wide (columns of 160).
fn table() -> (Session, NodeId) {
    let mut s = board();
    let r = s.execute("board.table", &json!({"x": 0, "y": 0})).unwrap();
    (s, id(&r, "id"))
}

fn rows_of(s: &Session, t: NodeId) -> Vec<NodeId> {
    node(s, t).children.into_iter().filter(|c| !node(s, *c).child_layout.absolute).collect()
}

/// Each row's cell widths.
fn widths(s: &Session, t: NodeId) -> Vec<Vec<f64>> {
    rows_of(s, t).into_iter().map(|r| node(s, r).children.iter().map(|c| node(s, *c).width).collect()).collect()
}

/// The first row's cell widths, checking every row has the same.
fn columns(s: &Session, t: NodeId) -> Vec<f64> {
    let all = widths(s, t);
    assert!(all.windows(2).all(|w| w[0] == w[1]), "every row has the same columns: {all:?}");
    all[0].clone()
}

/// The column lines' x.
fn lines(s: &Session, t: NodeId) -> Vec<f64> {
    node(s, t).children.into_iter().map(|c| node(s, c)).filter(|n| n.child_layout.absolute).map(|n| n.transform.translation().x).collect()
}

/// The borders between the columns: where the lines should be.
fn borders(cols: &[f64]) -> Vec<f64> {
    cols.iter()
        .take(cols.len() - 1)
        .scan(0.0, |x, w| {
            *x += w;
            Some(*x - 0.5)
        })
        .collect()
}

fn near(got: &[f64], want: &[f64]) -> bool {
    got.len() == want.len() && got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.6)
}

/// The table hugs its columns, and its lines sit on their borders.
fn check_hugs(s: &Session, t: NodeId) {
    let cols = columns(s, t);
    let n = node(s, t);
    assert!((n.width - cols.iter().sum::<f64>()).abs() < 0.6, "{} wide for {cols:?}", n.width);
    assert_eq!(n.child_layout.sizing_h, Sizing::Hug);
    assert!(near(&lines(s, t), &borders(&cols)), "lines {:?} for {cols:?}", lines(s, t));
}

fn drag(s: &mut Session, from: (f64, f64), to: (f64, f64)) {
    s.pointer(&PointerEvent::at(PointerKind::Down, from.0, from.1, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, (from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, to.0, to.1, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, to.0, to.1, 1.0)).unwrap();
}

#[test]
fn a_side_drag_grows_only_the_last_column() {
    let (mut s, t) = table();
    let before = columns(&s, t);
    drag(&mut s, (480.0, 60.0), (680.0, 60.0));
    let after = columns(&s, t);
    assert!(near(&after[..2], &before[..2]), "the first columns keep their widths: {after:?}");
    assert!((after[2] - before[2] - 200.0).abs() < 0.6, "the last column took the change: {after:?}");
    check_hugs(&s, t);
    // The same through a width set by command, and back down to the floor.
    s.execute("node.set", &json!({"id": t, "props": {"width": 200}})).unwrap();
    let floor = columns(&s, t);
    assert!(near(&floor[..2], &before[..2]) && floor[2] < before[2] && floor[2] > 0.0, "{floor:?}");
    check_hugs(&s, t);
}

#[test]
fn a_corner_drag_shares_the_change_after_a_column_was_sized() {
    let (mut s, t) = table();
    s.execute("board.tableEdit", &json!({"id": t, "action": "resizeColumn", "index": 0, "size": 260})).unwrap();
    let before = columns(&s, t);
    assert!(before[0] > before[1], "{before:?}");
    let right = before.iter().sum::<f64>();
    drag(&mut s, (right, 122.0), (right + 90.0, 182.0));
    let after = columns(&s, t);
    let grew: Vec<f64> = after.iter().zip(&before).map(|(a, b)| a - b).collect();
    assert!(grew.iter().all(|g| (g - grew[0]).abs() < 0.6 && *g > 0.0), "every column grew by as much: {grew:?}");
    check_hugs(&s, t);
}

#[test]
fn dragging_a_column_border_sizes_the_column_on_its_left() {
    let (mut s, t) = table();
    let before = columns(&s, t);
    let border = before[0];
    // The cursor shows the border can be dragged.
    s.pointer(&PointerEvent::at(PointerKind::Hover, border, 60.0, 1.0)).unwrap();
    assert!(matches!(s.tool.overlay.cursor, Cursor::Resize(_)), "{:?}", s.tool.overlay.cursor);
    drag(&mut s, (border, 60.0), (border + 60.0, 60.0));
    let after = columns(&s, t);
    assert!(after[0] > before[0] + 59.0, "the left column grew: {after:?}");
    assert!(near(&after[1..], &before[1..]), "the others kept theirs, so the table grew: {after:?}");
    check_hugs(&s, t);
    assert_eq!(s.selection(), [t]);
    // One undo step.
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(near(&columns(&s, t), &before));
    // Dragged far left, the column stops at the floor and the table shrinks with it.
    drag(&mut s, (border, 60.0), (-500.0, 60.0));
    let small = columns(&s, t);
    assert!(small[0] > 0.0 && small[0] < before[0] && near(&small[1..], &before[1..]), "{small:?}");
    check_hugs(&s, t);
    // A click on the border changes nothing.
    let now = columns(&s, t);
    s.pointer(&PointerEvent::at(PointerKind::Down, now[0], 60.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, now[0], 60.0, 1.0)).unwrap();
    assert!(near(&columns(&s, t), &now));
}

#[test]
fn the_same_drag_on_a_table_that_isnt_selected_moves_it() {
    let (mut s, t) = table();
    let before = columns(&s, t);
    s.execute("select.none", &json!({})).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Hover, before[0], 60.0, 1.0)).unwrap();
    assert!(!matches!(s.tool.overlay.cursor, Cursor::Resize(_)));
    drag(&mut s, (before[0], 60.0), (before[0] + 60.0, 60.0));
    assert!(near(&columns(&s, t), &before));
    assert!(node(&s, t).transform.translation().x > 59.0, "the table moved");
}

#[test]
fn column_widths_last_through_edits_and_saving() {
    let (mut s, t) = table();
    let edit = |s: &mut Session, p: serde_json::Value| s.execute("board.tableEdit", &p);
    edit(&mut s, json!({"id": t, "action": "resizeColumn", "index": 1, "size": 300})).unwrap();
    let sized = columns(&s, t);
    edit(&mut s, json!({"id": t, "action": "addRow"})).unwrap();
    assert!(near(&columns(&s, t), &sized), "a new row takes the columns");
    edit(&mut s, json!({"id": t, "action": "addColumn", "index": 0})).unwrap();
    let added = columns(&s, t);
    assert!(near(&added[1..], &sized), "{added:?}");
    edit(&mut s, json!({"id": t, "action": "removeColumn", "index": 0})).unwrap();
    assert!(near(&columns(&s, t), &sized));
    check_hugs(&s, t);
    // The default is the last column; a missing or junk size, or a column it hasn't, is refused.
    edit(&mut s, json!({"id": t, "action": "resizeColumn", "size": 90})).unwrap();
    assert!(columns(&s, t)[2] < sized[2]);
    for p in [
        json!({"id": t, "action": "resizeColumn"}),
        json!({"id": t, "action": "resizeColumn", "size": "wide"}),
        json!({"id": t, "action": "resizeColumn", "index": 3, "size": 100}),
    ] {
        assert!(matches!(edit(&mut s, p.clone()), Err(EngineError::BadParams { .. })), "{p}");
    }
    // Huge and tiny sizes are kept within the limits.
    for size in [1e308, -1e308, 0.0] {
        edit(&mut s, json!({"id": t, "action": "resizeColumn", "index": 0, "size": size})).unwrap();
        let c = columns(&s, t)[0];
        assert!(c.is_finite() && c > 0.0, "{size}: {c}");
    }
    edit(&mut s, json!({"id": t, "action": "resizeColumn", "index": 0, "size": 250})).unwrap();
    let kept = columns(&s, t);
    let doc = s.doc().unwrap();
    let (back, _) = figcraft_format::from_json(&figcraft_format::to_json(doc).unwrap().to_string()).unwrap();
    let row = back.node(t).unwrap().children[0];
    let reopened: Vec<f64> = back.node(row).unwrap().children.iter().map(|c| back.node(*c).unwrap().width).collect();
    assert!(near(&reopened, &kept), "{reopened:?}");
}

#[test]
fn a_table_saved_with_equal_columns_keeps_its_look_and_then_takes_widths() {
    // A table as saved before columns had widths: cells and rows filling a fixed-width table.
    let (mut s, t) = table();
    let doc = s.doc_mut().unwrap();
    doc.get_mut(t).unwrap().width = 600.0;
    doc.get_mut(t).unwrap().child_layout.sizing_h = Sizing::Fixed;
    for row in doc.node(t).unwrap().children.clone() {
        let n = doc.get_mut(row).unwrap();
        if n.child_layout.absolute {
            n.constraints.horizontal = HConstraint::Scale;
            continue;
        }
        n.width = 600.0;
        n.child_layout.sizing_h = Sizing::Fill;
        for cell in n.children.clone() {
            let c = doc.get_mut(cell).unwrap();
            c.width = 200.0;
            c.child_layout.sizing_h = Sizing::Fill;
        }
    }
    // Renaming it changes nothing about its columns.
    s.execute("node.set", &json!({"id": t, "props": {"name": "Plan"}})).unwrap();
    assert!(near(&columns(&s, t), &[200.0; 3]));
    // A side drag grows its last column from the equal shares.
    drag(&mut s, (600.0, 60.0), (700.0, 60.0));
    assert!(near(&columns(&s, t), &[200.0, 200.0, 300.0]), "{:?}", columns(&s, t));
    check_hugs(&s, t);
}
