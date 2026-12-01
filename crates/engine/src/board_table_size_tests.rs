//! Sizing a board table's rows by their borders, and colouring cells: the documented steps are to
//! hover a border and drag it, and to pick a cell, or the table, and change its background from the
//! toolbar. Column borders are in `board_table_columns_tests`.

use figcraft_doc::{BoardItem, Document, NodeId};
use figcraft_geom::Point;
use serde_json::{Value, json};

use crate::Session;
use crate::board_table::active_cell;
use crate::tools::{PointerEvent, PointerKind};

/// A board with a selected 2 × 3 table at the origin: 480 wide, its columns 160, its rows at
/// least 40.
fn table() -> (Session, NodeId, Value) {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    let r = s.execute("board.table", &json!({"rows": 2, "columns": 3, "x": 0, "y": 0})).unwrap();
    (s, NodeId(r["id"].as_u64().unwrap()), r)
}

fn rows(d: &Document, t: NodeId) -> Vec<NodeId> {
    d.node(t).unwrap().children.iter().copied().filter(|c| !d.node(*c).unwrap().child_layout.absolute).collect()
}

fn row_height(s: &Session, t: NodeId, r: usize) -> f64 {
    let d = s.doc().unwrap();
    d.node(rows(d, t)[r]).unwrap().height
}

fn edit(s: &mut Session, t: NodeId, action: &str, index: usize, size: f64) {
    s.execute("board.tableEdit", &json!({"id": t, "action": action, "index": index, "size": size})).unwrap();
}

fn drag(s: &mut Session, from: Point, to: Point) {
    let ev = |kind, p: Point| PointerEvent::at(kind, p.x, p.y, 1.0);
    s.pointer(&ev(PointerKind::Down, from)).unwrap();
    s.pointer(&ev(PointerKind::Move, from.midpoint(to))).unwrap();
    s.pointer(&ev(PointerKind::Move, to)).unwrap();
    s.pointer(&ev(PointerKind::Up, to)).unwrap();
}

fn click(s: &mut Session, p: Point) {
    let ev = |kind| PointerEvent::at(kind, p.x, p.y, 1.0);
    s.pointer(&ev(PointerKind::Down)).unwrap();
    s.pointer(&ev(PointerKind::Up)).unwrap();
}

#[test]
fn a_rows_border_drags_to_a_new_height_in_one_undo_step() {
    let (mut s, t, _) = table();
    let start = row_height(&s, t, 0);
    let table_h = s.doc().unwrap().node(t).unwrap().height;
    drag(&mut s, Point::new(50.0, start), Point::new(50.0, start + 60.0));
    assert_eq!(row_height(&s, t, 0), start + 60.0);
    assert_eq!(s.doc().unwrap().node(t).unwrap().height, table_h + 60.0, "the table hugs its rows");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(row_height(&s, t, 0), start, "one undo step");
    // It can't go below a cell's least height (the line under it included).
    edit(&mut s, t, "resizeRow", 0, 1.0);
    assert_eq!(row_height(&s, t, 0), 41.0);
}

/// The last row's bottom is the table's own edge, not a row border.
#[test]
fn the_tables_bottom_edge_is_not_a_row_border() {
    let (s, t, _) = table();
    let h = s.doc().unwrap().node(t).unwrap().height;
    assert!(crate::board_table::border_at(s.doc().unwrap(), &[t], Point::new(50.0, h), 1.0).is_none());
    let b = crate::board_table::border_at(s.doc().unwrap(), &[t], Point::new(50.0, row_height(&s, t, 0)), 1.0).unwrap();
    assert!(!b.column);
}

/// A coloured cell reaches its row's line, whichever cell made the row tall.
#[test]
fn every_cell_of_a_row_is_as_tall_as_the_row() {
    let (mut s, t, made) = table();
    // Line breaks, so the row is taller whatever fonts are installed.
    let long = "One\nTwo\nThree\nFour";
    s.execute("node.set", &json!({"id": made["cells"][1][2], "props": {"characters": long}})).unwrap();
    let heights = |s: &Session, r: usize| {
        let d = s.doc().unwrap();
        d.node(rows(d, t)[r]).unwrap().children.iter().map(|c| d.node(*c).unwrap().height).collect::<Vec<_>>()
    };
    let tall = heights(&s, 1);
    assert!(tall[2] > 41.0, "{tall:?}");
    assert_eq!(tall, [tall[2]; 3]);
    // The shorter text again: they all come back.
    s.execute("node.set", &json!({"id": made["cells"][1][2], "props": {"characters": "Short"}})).unwrap();
    let short = heights(&s, 1);
    assert!(short[0] < tall[0] && short == [short[2]; 3], "{short:?}");
    edit(&mut s, t, "resizeRow", 0, 120.0);
    assert_eq!(heights(&s, 0), [119.0; 3], "its line is the row's last pixel");
}

#[test]
fn row_sizes_are_kept_in_range_and_junk_is_refused() {
    let (mut s, t, _) = table();
    edit(&mut s, t, "resizeRow", 0, 1e9);
    assert!(row_height(&s, t, 0) <= 100_001.0);
    // No index: the last row.
    s.execute("board.tableEdit", &json!({"id": t, "action": "resizeRow", "size": 90})).unwrap();
    assert_eq!(row_height(&s, t, 1), 90.0);
    for p in [
        json!({"id": t, "action": "resizeRow", "index": 9, "size": 100}),
        json!({"id": t, "action": "resizeRow", "index": 0}),
        json!({"id": t, "action": "resizeRow", "index": 0, "size": "tall"}),
        json!({"id": t, "action": "resizeRow", "index": -1, "size": 100}),
    ] {
        assert!(s.execute("board.tableEdit", &p).is_err(), "{p}");
    }
}

#[test]
fn colours_go_on_the_table_or_the_cell_picked_in_it() {
    let (mut s, t, made) = table();
    let fill = |s: &Session, c: NodeId| s.doc().unwrap().node(c).unwrap().fills.len();
    let cell = |d: &Document, r: usize, c: usize| d.node(rows(d, t)[r]).unwrap().children[c];
    let d = s.doc().unwrap();
    let (a, b, first) = (cell(d, 1, 1), cell(d, 1, 2), cell(d, 0, 0));
    // The table is selected: a click picks the cell, and the table stays selected.
    assert_eq!(s.selection(), [t]);
    let y = row_height(&s, t, 0) + 10.0;
    click(&mut s, Point::new(250.0, y));
    assert_eq!((s.selection().to_vec(), active_cell(&s)), (vec![t], Some(a)));
    s.execute("board.setColor", &json!({"ids": [a], "color": "blue"})).unwrap();
    assert_eq!((fill(&s, a), fill(&s, b)), (1, 0));
    // A cell's text stands for it, as `board.table` answers with the texts.
    let text = made["cells"][1][2].as_u64().unwrap();
    s.execute("board.setColor", &json!({"ids": [text], "color": "green"})).unwrap();
    assert_eq!(fill(&s, b), 1);
    // The table colours all its cells.
    s.execute("board.setColor", &json!({"ids": [t], "color": "red"})).unwrap();
    assert_eq!(fill(&s, first), 1);
    // A click on the empty board ends it.
    click(&mut s, Point::new(900.0, 900.0));
    assert_eq!(active_cell(&s), None);
}

#[test]
fn selecting_away_and_back_forgets_the_picked_cell() {
    let (mut s, t, made) = table();
    let y = row_height(&s, t, 0) + 10.0;
    let text = made["cells"][0][0].clone();
    // Through a command (the layers panel uses it) and through the session directly.
    for away in [true, false] {
        click(&mut s, Point::new(250.0, y));
        assert!(active_cell(&s).is_some());
        if away {
            s.execute("select.set", &json!({"ids": [text]})).unwrap();
            s.execute("select.set", &json!({"ids": [t]})).unwrap();
        } else {
            s.set_selection(vec![NodeId(text.as_u64().unwrap())]);
            s.set_selection(vec![t]);
        }
        assert_eq!((s.selection().to_vec(), active_cell(&s)), (vec![t], None));
    }
}

#[test]
fn a_selected_table_still_drags_and_a_drag_picks_no_cell() {
    let (mut s, t, _) = table();
    drag(&mut s, Point::new(250.0, 60.0), Point::new(300.0, 160.0));
    let n = s.doc().unwrap().node(t).unwrap();
    assert_eq!((n.transform.translation().x, n.transform.translation().y), (50.0, 100.0));
    assert_eq!(n.board, Some(BoardItem::Table));
    assert!(active_cell(&s).is_none());
}

#[test]
fn sized_rows_and_coloured_cells_save_and_reopen() {
    let (mut s, t, made) = table();
    edit(&mut s, t, "resizeRow", 0, 100.0);
    s.execute("board.setColor", &json!({"ids": [made["cells"][0][1]], "color": "blue"})).unwrap();
    let bytes = figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
    let (open, _) = figcraft_format::load_bytes(&bytes).unwrap();
    let row = rows(&open, t)[0];
    assert_eq!(open.node(row).unwrap().height, 100.0);
    let cell = open.node(row).unwrap().children[1];
    assert_eq!(open.node(cell).unwrap().fills.len(), 1);
}
