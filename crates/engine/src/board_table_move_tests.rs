//! Moving a board table's rows and columns, and their grabbers: a row's grabber sits on the
//! table's left edge and a column's on its top edge; a click picks the row or column (its cells
//! take the board colours), a drag moves it to the index under the pointer in one undo step
//! (`board.tableEdit {action: moveRow|moveColumn, from, to}`), synced in live sessions.

use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_geom::Point;
use serde_json::{Value, json};

use crate::Session;
use crate::board_table::{Grabber, active_cell, active_cells, grabber_at, grabbers, picked_line};
use crate::board_tests::board;
use crate::collab_live_tests::Room;
use crate::tools::{PointerEvent, PointerKind};

/// A board with a selected 2 × 3 table at the origin (columns 160 wide), its cells `A1`…`C2`.
fn table() -> (Session, NodeId) {
    let mut s = board();
    let cells = json!([["A1", "B1", "C1"], ["A2", "B2", "C2"]]);
    let r = s.execute("board.table", &json!({"cells": cells, "x": 0, "y": 0})).unwrap();
    (s, NodeId(r["id"].as_u64().unwrap()))
}

fn rows(d: &Document, t: NodeId) -> Vec<NodeId> {
    d.node(t).unwrap().children.iter().copied().filter(|c| !d.node(*c).unwrap().child_layout.absolute).collect()
}

fn cells(d: &Document, row: NodeId) -> Vec<NodeId> {
    d.node(row).unwrap().children.clone()
}

/// The cells' texts, row by row.
fn texts(s: &Session, t: NodeId) -> Vec<Vec<String>> {
    let d = s.doc().unwrap();
    let text = |cell: NodeId| match &d.node(d.node(cell).unwrap().children[0]).unwrap().kind {
        NodeKind::Text(td) => td.characters.clone(),
        _ => panic!("not text"),
    };
    rows(d, t).into_iter().map(|r| cells(d, r).into_iter().map(text).collect()).collect()
}

fn widths(s: &Session, t: NodeId) -> Vec<f64> {
    let d = s.doc().unwrap();
    cells(d, rows(d, t)[0]).into_iter().map(|c| d.node(c).unwrap().width).collect()
}

/// The column lines' x.
fn lines(s: &Session, t: NodeId) -> Vec<f64> {
    let d = s.doc().unwrap();
    let kids = d.node(t).unwrap().children.iter().map(|c| d.node(*c).unwrap());
    kids.filter(|n| n.child_layout.absolute).map(|n| n.transform.translation().x + 0.5).collect()
}

fn row_height(s: &Session, t: NodeId, r: usize) -> f64 {
    let d = s.doc().unwrap();
    d.node(rows(d, t)[r]).unwrap().height
}

fn edit(s: &mut Session, p: Value) -> Result<Value, crate::EngineError> {
    s.execute("board.tableEdit", &p)
}

fn ev(kind: PointerKind, p: Point) -> PointerEvent {
    PointerEvent::at(kind, p.x, p.y, 1.0)
}

fn drag(s: &mut Session, from: Point, to: Point) {
    s.pointer(&ev(PointerKind::Down, from)).unwrap();
    s.pointer(&ev(PointerKind::Move, from.midpoint(to))).unwrap();
    s.pointer(&ev(PointerKind::Move, to)).unwrap();
    s.pointer(&ev(PointerKind::Up, to)).unwrap();
}

fn click(s: &mut Session, p: Point) {
    s.pointer(&ev(PointerKind::Down, p)).unwrap();
    s.pointer(&ev(PointerKind::Up, p)).unwrap();
}

/// The middle of row `r`'s grabber (14 left of the table at 100 %), or column `c`'s (14 above it).
fn row_grabber(s: &Session, t: NodeId, r: usize) -> Point {
    let y: f64 = (0..r).map(|i| row_height(s, t, i)).sum::<f64>() + row_height(s, t, r) / 2.0;
    Point::new(-14.0, y)
}

fn column_grabber(c: usize) -> Point {
    Point::new(160.0 * c as f64 + 80.0, -14.0)
}

#[test]
fn move_row_and_move_column_reorder_the_table_in_one_undo_step() {
    let (mut s, t) = table();
    edit(&mut s, json!({"id": t, "action": "moveRow", "from": 0, "to": 1})).unwrap();
    assert_eq!(texts(&s, t), [["A2", "B2", "C2"], ["A1", "B1", "C1"]]);
    // The header tint and the lines between rows follow the rows' new order.
    let d = s.doc().unwrap();
    let [first, last] = rows(d, t)[..] else { panic!() };
    assert_eq!((d.node(first).unwrap().fills.len(), d.node(last).unwrap().fills.len()), (1, 0));
    assert_eq!((d.node(first).unwrap().strokes.len(), d.node(last).unwrap().strokes.len()), (1, 0));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(texts(&s, t), [["A1", "B1", "C1"], ["A2", "B2", "C2"]], "one undo step");
    // A column takes its width along; the lines stay on the borders.
    edit(&mut s, json!({"id": t, "action": "resizeColumn", "index": 0, "size": 200})).unwrap();
    let answer = edit(&mut s, json!({"id": t, "action": "moveColumn", "from": 0, "to": 2})).unwrap();
    assert_eq!(texts(&s, t), [["B1", "C1", "A1"], ["B2", "C2", "A2"]]);
    assert_eq!(widths(&s, t), [160.0, 160.0, 200.0]);
    assert_eq!(lines(&s, t), [160.0, 320.0]);
    assert_eq!(s.doc().unwrap().node(t).unwrap().width, 520.0);
    assert_eq!((answer["rows"].as_u64(), answer["columns"].as_u64()), (Some(2), Some(3)));
    // Back to the front, through a layer in the table; to its own index changes nothing.
    let in_it = answer["cells"][0][2].clone();
    edit(&mut s, json!({"id": in_it, "action": "moveColumn", "from": 2, "to": 0})).unwrap();
    edit(&mut s, json!({"id": t, "action": "moveRow", "from": 1, "to": 1})).unwrap();
    assert_eq!(texts(&s, t), [["A1", "B1", "C1"], ["A2", "B2", "C2"]]);
    assert_eq!(widths(&s, t), [200.0, 160.0, 160.0]);
    assert_eq!(s.selection(), [t]);
}

#[test]
fn move_actions_survive_junk() {
    let (mut s, t) = table();
    for p in [
        json!({"id": t, "action": "moveRow", "from": 2, "to": 0}),
        json!({"id": t, "action": "moveRow", "from": 0, "to": 2}),
        json!({"id": t, "action": "moveRow", "to": 1}),
        json!({"id": t, "action": "moveRow", "from": 0}),
        json!({"id": t, "action": "moveRow", "from": -1, "to": 0}),
        json!({"id": t, "action": "moveColumn", "from": 0, "to": 3}),
        json!({"id": t, "action": "moveColumn", "from": "first", "to": 1}),
        json!({"id": t, "action": "moveColumn", "from": 0.5, "to": 1}),
        json!({"id": t, "action": "moveColumn", "from": 1e30, "to": 1}),
    ] {
        assert!(edit(&mut s, p.clone()).is_err(), "{p}");
    }
    assert_eq!(texts(&s, t), [["A1", "B1", "C1"], ["A2", "B2", "C2"]]);
}

#[test]
fn the_selected_table_has_a_grabber_for_every_row_and_column() {
    let (s, t) = table();
    let d = s.doc().unwrap();
    let all = grabbers(d, &[t], 1.0);
    let rows_n = all.iter().filter(|(g, _)| !g.column).count();
    assert_eq!((rows_n, all.len() - rows_n), (2, 3));
    // Outside the table: left of it for rows, above it for columns.
    for (g, c) in &all {
        assert!(if g.column { c.iter().all(|p| p.y < 0.0) } else { c.iter().all(|p| p.x < 0.0) }, "{g:?}");
    }
    assert_eq!(grabber_at(d, &[t], row_grabber(&s, t, 1), 1.0), Some(Grabber { table: t, column: false, index: 1 }));
    assert_eq!(grabber_at(d, &[t], column_grabber(2), 1.0), Some(Grabber { table: t, column: true, index: 2 }));
    assert_eq!(grabber_at(d, &[t], Point::new(80.0, 20.0), 1.0), None, "in a cell");
    // Only on a selected table, alone; rows too short on screen get none.
    assert!(grabbers(d, &[], 1.0).is_empty());
    let row = rows(d, t)[0];
    assert!(grabbers(d, &[row], 1.0).is_empty());
    assert_eq!(grabbers(d, &[t], 0.1).len(), 3, "the columns are 16 on screen, the rows 4");
}

#[test]
fn a_click_on_a_grabber_picks_the_row_or_column_for_colouring() {
    let (mut s, t) = table();
    let d = s.doc().unwrap();
    let row1 = cells(d, rows(d, t)[1]);
    let col2: Vec<NodeId> = rows(d, t).into_iter().map(|r| cells(d, r)[2]).collect();
    let at = row_grabber(&s, t, 1);
    click(&mut s, at);
    assert_eq!((s.selection().to_vec(), active_cells(&s)), (vec![t], row1.clone()));
    assert_eq!(picked_line(&s), Some(Grabber { table: t, column: false, index: 1 }));
    assert_eq!(active_cell(&s), None, "a row, not one cell");
    s.execute("board.setColor", &json!({"ids": active_cells(&s), "color": "blue"})).unwrap();
    let filled = |s: &Session, c: NodeId| !s.doc().unwrap().node(c).unwrap().fills.is_empty();
    assert!(row1.iter().all(|c| filled(&s, *c)));
    assert!(!filled(&s, col2[0]));
    click(&mut s, column_grabber(2));
    assert_eq!(active_cells(&s), col2);
    assert_eq!(picked_line(&s), Some(Grabber { table: t, column: true, index: 2 }));
    // Moved, it stays picked; removed, nothing is.
    edit(&mut s, json!({"id": t, "action": "moveColumn", "from": 2, "to": 0})).unwrap();
    assert_eq!(picked_line(&s), Some(Grabber { table: t, column: true, index: 0 }), "it follows its cells");
    edit(&mut s, json!({"id": t, "action": "removeColumn", "index": 0})).unwrap();
    assert_eq!((picked_line(&s), active_cells(&s)), (None, vec![]), "gone with its cells");
    // A click in a cell picks just that cell again.
    click(&mut s, Point::new(80.0, 20.0));
    assert!(active_cell(&s).is_some() && picked_line(&s).is_none());
}

/// The current cells of row `r` and column `c`, in order.
fn row_cells(s: &Session, t: NodeId, r: usize) -> Vec<NodeId> {
    let d = s.doc().unwrap();
    cells(d, rows(d, t)[r])
}

fn column_cells(s: &Session, t: NodeId, c: usize) -> Vec<NodeId> {
    let d = s.doc().unwrap();
    rows(d, t).into_iter().map(|r| cells(d, r)[c]).collect()
}

#[test]
fn a_picked_line_keeps_up_with_inserts_and_reorders_across_it() {
    let (mut s, t) = table();
    let at = row_grabber(&s, t, 1);
    click(&mut s, at);
    // A column added across the picked row: the row, all four cells of it, is still picked.
    edit(&mut s, json!({"id": t, "action": "addColumn", "index": 1})).unwrap();
    assert_eq!(picked_line(&s), Some(Grabber { table: t, column: false, index: 1 }));
    assert_eq!(active_cells(&s), row_cells(&s, t, 1));
    assert_eq!(active_cells(&s).len(), 4);
    // Its cells reordered: they come in their order now (the outline spans first to last).
    edit(&mut s, json!({"id": t, "action": "moveColumn", "from": 0, "to": 3})).unwrap();
    assert_eq!(active_cells(&s), row_cells(&s, t, 1));
    // A row added above it: it is now the third row.
    edit(&mut s, json!({"id": t, "action": "addRow", "index": 0})).unwrap();
    assert_eq!(picked_line(&s), Some(Grabber { table: t, column: false, index: 2 }));
    // The same for a column: a row added across it, and its rows reordered.
    click(&mut s, column_grabber(2));
    edit(&mut s, json!({"id": t, "action": "addRow", "index": 1})).unwrap();
    assert_eq!(picked_line(&s), Some(Grabber { table: t, column: true, index: 2 }));
    assert_eq!(active_cells(&s), column_cells(&s, t, 2));
    assert_eq!(active_cells(&s).len(), 4);
    edit(&mut s, json!({"id": t, "action": "moveRow", "from": 3, "to": 0})).unwrap();
    assert_eq!(active_cells(&s), column_cells(&s, t, 2));
    // The colours go on exactly the line that shows as picked.
    s.execute("board.setColor", &json!({"ids": active_cells(&s), "color": "blue"})).unwrap();
    let d = s.doc().unwrap();
    let filled: Vec<NodeId> = rows(d, t).into_iter().flat_map(|r| cells(d, r)).filter(|c| !d.node(*c).unwrap().fills.is_empty()).collect();
    let mut want = column_cells(&s, t, 2);
    want.sort();
    let mut got = filled;
    got.sort();
    assert_eq!(got, want);
}

#[test]
fn a_peers_insert_across_a_picked_line_keeps_it_whole() {
    let s = board();
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 14);
    let texts = json!([["A1", "B1"], ["A2", "B2"]]);
    let t = NodeId(room.s(0).execute("board.table", &json!({"cells": texts, "x": 0, "y": 0})).unwrap()["id"].as_u64().unwrap());
    room.settle();
    let at = row_grabber(room.s(0), t, 0);
    click(room.s(0), at);
    room.s(1).execute("board.tableEdit", &json!({"id": t, "action": "addColumn", "index": 0})).unwrap();
    room.settle();
    room.check();
    let me = room.s(0);
    assert_eq!(picked_line(me), Some(Grabber { table: t, column: false, index: 0 }));
    assert_eq!(active_cells(me), row_cells(me, t, 0));
    assert_eq!(active_cells(me).len(), 3);
}

#[test]
fn a_drags_preview_shows_the_table_as_the_move_leaves_it() {
    let (mut s, t) = table();
    edit(&mut s, json!({"id": t, "action": "resizeColumn", "index": 0, "size": 240})).unwrap();
    // Column 0 (240 wide) held over the last column: the preview has it last, at its width,
    // with the lines on the new borders.
    let from = Point::new(120.0, -14.0);
    s.pointer(&ev(PointerKind::Down, from)).unwrap();
    s.pointer(&ev(PointerKind::Move, Point::new(500.0, -14.0))).unwrap();
    assert_eq!(texts(&s, t), [["B1", "C1", "A1"], ["B2", "C2", "A2"]]);
    assert_eq!(widths(&s, t), [160.0, 160.0, 240.0]);
    assert_eq!(lines(&s, t), [160.0, 320.0]);
    s.pointer(&ev(PointerKind::Up, Point::new(500.0, -14.0))).unwrap();
    // The header row held below the other: the tint and the line under it go with the order.
    let at = row_grabber(&s, t, 0);
    s.pointer(&ev(PointerKind::Down, at)).unwrap();
    let below = row_height(&s, t, 0) + row_height(&s, t, 1) - 5.0;
    s.pointer(&ev(PointerKind::Move, Point::new(-14.0, below))).unwrap();
    assert_eq!(texts(&s, t), [["B2", "C2", "A2"], ["B1", "C1", "A1"]]);
    let d = s.doc().unwrap();
    let [first, last] = rows(d, t)[..] else { panic!() };
    assert_eq!((d.node(first).unwrap().fills.len(), d.node(last).unwrap().fills.len()), (1, 0), "the new first row is tinted");
    assert_eq!((d.node(first).unwrap().strokes.len(), d.node(last).unwrap().strokes.len()), (1, 0), "no line under the last");
    s.pointer(&ev(PointerKind::Up, Point::new(-14.0, below))).unwrap();
    assert_eq!(texts(&s, t), [["B2", "C2", "A2"], ["B1", "C1", "A1"]]);
}

#[test]
fn dragging_a_grabber_moves_the_row_or_column_in_one_undo_step() {
    let (mut s, t) = table();
    let below = row_height(&s, t, 0) + row_height(&s, t, 1) - 5.0;
    let at = row_grabber(&s, t, 0);
    drag(&mut s, at, Point::new(-14.0, below));
    assert_eq!(texts(&s, t), [["A2", "B2", "C2"], ["A1", "B1", "C1"]]);
    // The moved row stays picked.
    assert_eq!(picked_line(&s), Some(Grabber { table: t, column: false, index: 1 }));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(texts(&s, t), [["A1", "B1", "C1"], ["A2", "B2", "C2"]], "one undo step");
    // Past the table's end: the last column; the drag goes along the top, the pointer may stray.
    drag(&mut s, column_grabber(0), Point::new(900.0, 60.0));
    assert_eq!(texts(&s, t), [["B1", "C1", "A1"], ["B2", "C2", "A2"]]);
    drag(&mut s, column_grabber(2), Point::new(-50.0, -14.0));
    assert_eq!(texts(&s, t), [["A1", "B1", "C1"], ["A2", "B2", "C2"]]);
    // A drag that stays in the column's own slot changes nothing and adds no undo step.
    drag(&mut s, column_grabber(1), Point::new(250.0, -14.0));
    assert_eq!(texts(&s, t), [["A1", "B1", "C1"], ["A2", "B2", "C2"]]);
    // The table didn't move.
    let at = s.doc().unwrap().node(t).unwrap().transform.translation();
    assert_eq!((at.x, at.y), (0.0, 0.0));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(texts(&s, t), [["B1", "C1", "A1"], ["B2", "C2", "A2"]], "the undo takes back the last real move");
}

#[test]
fn row_and_column_moves_sync_in_live_sessions() {
    let s = board();
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 13);
    let texts = json!([["A1", "B1"], ["A2", "B2"], ["A3", "B3"]]);
    let t = NodeId(room.s(0).execute("board.table", &json!({"cells": texts, "x": 0, "y": 0})).unwrap()["id"].as_u64().unwrap());
    room.settle();
    room.check();
    room.s(1).execute("board.tableEdit", &json!({"id": t, "action": "moveRow", "from": 2, "to": 0})).unwrap();
    room.s(0).execute("board.tableEdit", &json!({"id": t, "action": "moveColumn", "from": 1, "to": 0})).unwrap();
    room.settle();
    room.check();
    let doc = room.server.document();
    let text = |cell: NodeId| match &doc.node(doc.node(cell).unwrap().children[0]).unwrap().kind {
        NodeKind::Text(td) => td.characters.clone(),
        _ => panic!("not text"),
    };
    let got: Vec<Vec<String>> = rows(doc, t).into_iter().map(|r| cells(doc, r).into_iter().map(text).collect()).collect();
    assert_eq!(got, [["B3", "A3"], ["B1", "A1"], ["B2", "A2"]]);
}
