//! Sizing a board table's rows by their borders, and colouring cells: the documented steps are to
//! hover a border and drag it, and to pick a cell, or the table, and change its background from the
//! toolbar. Column borders are in `board_table_columns_tests`.

use figcraft_doc::{BoardItem, Document, NodeId};
use figcraft_geom::Point;
use serde_json::{Value, json};

use crate::Session;
use crate::board_table::active_cells;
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
    assert_eq!((s.selection().to_vec(), active_cells(&s)), (vec![t], vec![a]));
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
    assert!(active_cells(&s).is_empty());
}

fn click_with(s: &mut Session, p: Point, shift: bool, cmd: bool) {
    for kind in [PointerKind::Down, PointerKind::Up] {
        s.pointer(&PointerEvent { shift, cmd, ctrl: cmd, ..PointerEvent::at(kind, p.x, p.y, 1.0) }).unwrap();
    }
}

/// The middle of cell `(r, c)` of the 2 × 3 table at the origin.
fn at(s: &Session, t: NodeId, r: usize, c: usize) -> Point {
    let y = if r == 0 { 10.0 } else { row_height(s, t, 0) + 10.0 };
    Point::new(80.0 + 160.0 * c as f64, y)
}

/// A click on cell `(r, c)` of the 2 × 3 table, with Shift or Cmd/Ctrl held.
fn pick(s: &mut Session, t: NodeId, (r, c): (usize, usize), shift: bool, cmd: bool) {
    let p = at(s, t, r, c);
    click_with(s, p, shift, cmd);
}

fn cell_at(s: &Session, t: NodeId, r: usize, c: usize) -> NodeId {
    let d = s.doc().unwrap();
    d.node(rows(d, t)[r]).unwrap().children[c]
}

#[test]
fn shift_click_picks_the_range_from_the_first_cell() {
    let (mut s, t, _) = table();
    pick(&mut s, t, (0, 2), false, false);
    pick(&mut s, t, (1, 1), true, false);
    let range = vec![cell_at(&s, t, 0, 1), cell_at(&s, t, 0, 2), cell_at(&s, t, 1, 1), cell_at(&s, t, 1, 2)];
    assert_eq!((s.selection().to_vec(), active_cells(&s)), (vec![t], range));
    // The range starts from the same cell again, and shrinks.
    pick(&mut s, t, (0, 1), true, false);
    assert_eq!(active_cells(&s), [cell_at(&s, t, 0, 1), cell_at(&s, t, 0, 2)]);
    // With nothing picked, a Shift-click picks just its cell.
    s.escape().unwrap();
    pick(&mut s, t, (1, 0), true, false);
    assert_eq!((s.selection().to_vec(), active_cells(&s)), (vec![t], vec![cell_at(&s, t, 1, 0)]));
}

#[test]
fn cmd_click_adds_and_takes_out_a_cell() {
    let (mut s, t, _) = table();
    pick(&mut s, t, (0, 0), false, false);
    pick(&mut s, t, (1, 2), false, true);
    let (a, b) = (cell_at(&s, t, 0, 0), cell_at(&s, t, 1, 2));
    assert_eq!((s.selection().to_vec(), active_cells(&s)), (vec![t], vec![a, b]));
    pick(&mut s, t, (0, 0), false, true);
    assert_eq!(active_cells(&s), [b]);
    // Shift goes on from the last cell picked.
    pick(&mut s, t, (0, 1), true, false);
    assert_eq!(active_cells(&s), [cell_at(&s, t, 0, 1), cell_at(&s, t, 0, 2), cell_at(&s, t, 1, 1), b]);
    // A plain click picks one cell again.
    pick(&mut s, t, (1, 0), false, false);
    assert_eq!(active_cells(&s), [cell_at(&s, t, 1, 0)]);
}

#[test]
fn the_picked_cells_take_a_colour_in_one_undo_step_and_escape_lets_them_go() {
    let (mut s, t, _) = table();
    pick(&mut s, t, (0, 0), false, false);
    pick(&mut s, t, (1, 1), true, false);
    pick(&mut s, t, (0, 2), false, true);
    let picked = active_cells(&s);
    assert_eq!(picked.len(), 5);
    s.execute("board.setColor", &json!({"ids": picked, "color": "blue"})).unwrap();
    let filled = |s: &Session, c: NodeId| !s.doc().unwrap().node(c).unwrap().fills.is_empty();
    assert!(picked.iter().all(|c| filled(&s, *c)) && !filled(&s, cell_at(&s, t, 1, 2)));
    // Escape lets them go, and the table stays selected; the next Escape is the usual one.
    s.escape().unwrap();
    assert_eq!((s.selection().to_vec(), active_cells(&s)), (vec![t], vec![]));
    s.escape().unwrap();
    assert!(s.selection().is_empty());
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(picked.iter().all(|c| !filled(&s, *c)), "one undo step");
}

/// Escape during a drag of the table or a row's border cancels the drag, cells picked or not: the
/// release that follows changes nothing, and the picked cells stay.
#[test]
fn escape_cancels_a_drag_before_it_lets_the_picked_cells_go() {
    let (mut s, t, _) = table();
    pick(&mut s, t, (0, 0), false, false);
    pick(&mut s, t, (1, 1), true, false);
    let picked = active_cells(&s);
    let ev = |kind, p: Point| PointerEvent::at(kind, p.x, p.y, 1.0);
    let row = row_height(&s, t, 0);
    let (cell, border) = (at(&s, t, 1, 2), Point::new(50.0, row));
    for (from, to) in [(cell, Point::new(300.0, 300.0)), (border, Point::new(50.0, row + 80.0))] {
        s.pointer(&ev(PointerKind::Down, from)).unwrap();
        s.pointer(&ev(PointerKind::Move, from.midpoint(to))).unwrap();
        s.pointer(&ev(PointerKind::Move, to)).unwrap();
        s.escape().unwrap();
        s.pointer(&ev(PointerKind::Up, to)).unwrap();
        let n = s.doc().unwrap().node(t).unwrap();
        assert_eq!((n.transform.translation().x, n.transform.translation().y), (0.0, 0.0), "the table stays put");
        assert_eq!(row_height(&s, t, 0), row, "the row keeps its height");
        assert_eq!((s.selection().to_vec(), active_cells(&s)), (vec![t], picked.clone()));
    }
    // With no gesture under way, Escape lets the cells go.
    s.escape().unwrap();
    assert_eq!((s.selection().to_vec(), active_cells(&s)), (vec![t], vec![]));
}

/// A Cmd/Ctrl click right after a click on the same cell comes as a double-click: it still takes
/// the cell out of the pick, and types in nothing.
#[test]
fn a_quick_cmd_click_after_a_click_toggles_the_cell() {
    let (mut s, t, _) = table();
    pick(&mut s, t, (0, 0), false, false);
    let p = at(&s, t, 0, 0);
    for kind in [PointerKind::Down, PointerKind::DoubleClick] {
        s.pointer(&PointerEvent { cmd: true, ctrl: true, ..PointerEvent::at(kind, p.x, p.y, 1.0) }).unwrap();
    }
    assert_eq!((s.selection().to_vec(), active_cells(&s)), (vec![t], vec![]));
    assert!(s.ds().unwrap().text_edit.is_none());
}

/// A quick Cmd/Ctrl click whose press came along with its double-click (no press of its own)
/// still takes the cell out of the pick.
#[test]
fn a_cmd_double_click_without_its_press_toggles_the_cell() {
    let (mut s, t, _) = table();
    pick(&mut s, t, (0, 0), false, false);
    let p = at(&s, t, 0, 0);
    s.pointer(&PointerEvent { cmd: true, ctrl: true, ..PointerEvent::at(PointerKind::DoubleClick, p.x, p.y, 1.0) }).unwrap();
    assert_eq!((s.selection().to_vec(), active_cells(&s)), (vec![t], vec![]));
    assert!(s.ds().unwrap().text_edit.is_none());
}

/// A layer over a cell of the selected table takes Shift-clicks there as usual; the cells it
/// leaves showing still take them.
#[test]
fn shift_click_on_a_layer_over_the_table_selects_it() {
    let (mut s, t, _) = table();
    let sticky = NodeId(s.execute("board.sticky", &json!({"x": 400, "y": 0})).unwrap()["id"].as_u64().unwrap());
    s.execute("select.set", &json!({"ids": [t]})).unwrap();
    pick(&mut s, t, (0, 0), false, false);
    pick(&mut s, t, (1, 1), true, false);
    assert_eq!(active_cells(&s).len(), 4);
    let over = Point::new(440.0, at(&s, t, 0, 2).y);
    assert!(s.doc().unwrap().world_bounds(sticky).unwrap().contains(over), "the sticky covers the cell there");
    click_with(&mut s, over, true, false);
    assert_eq!(s.selection(), [t, sticky]);
}

/// An empty, unfilled frame over the table in the same parent frame takes Shift-clicks there as
/// usual (a Shift-click hits its bounds); the cells it leaves showing still take them.
#[test]
fn shift_click_on_an_unfilled_frame_over_the_table_selects_it() {
    let (mut s, t, _) = table();
    let id = |v: Value| NodeId(v["id"].as_u64().unwrap());
    let parent = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 1000, "height": 600})).unwrap());
    s.execute("node.reparent", &json!({"ids": [t], "parent": parent})).unwrap();
    let over = at(&s, t, 0, 2);
    let frame = id(s
        .execute("frame.create", &json!({"parent": parent, "x": over.x - 40.0, "y": 0, "width": 80, "height": 20, "props": {"fills": []}}))
        .unwrap());
    assert!(s.doc().unwrap().node(frame).unwrap().fills.is_empty(), "the frame is unfilled");
    s.execute("select.set", &json!({"ids": [t]})).unwrap();
    pick(&mut s, t, (0, 0), false, false);
    pick(&mut s, t, (1, 1), true, false);
    assert_eq!(active_cells(&s).len(), 4);
    pick(&mut s, t, (1, 2), true, false);
    assert_eq!((s.selection().to_vec(), active_cells(&s).len()), (vec![t], 6), "an exposed cell extends the pick");
    click_with(&mut s, Point::new(over.x, 10.0), true, false);
    assert_eq!(s.selection(), [t, frame]);
}

/// A quick Cmd/Ctrl click on a row's border whose press came along with its double-click leaves no
/// resize going once the button is up.
#[test]
fn a_cmd_double_click_on_a_border_leaves_no_resize_going() {
    let (mut s, t, _) = table();
    pick(&mut s, t, (0, 0), false, false);
    let row = row_height(&s, t, 0);
    let p = Point::new(50.0, row + 1.0);
    assert!(crate::board_table::border_at(s.doc().unwrap(), &[t], p, 1.0).is_some(), "on the border");
    s.pointer(&PointerEvent { cmd: true, ctrl: true, ..PointerEvent::at(PointerKind::DoubleClick, p.x, p.y, 1.0) }).unwrap();
    assert!(matches!(s.tool.gesture, crate::tools::Gesture::None), "no gesture going");
    assert!(s.ds().unwrap().interaction.is_none(), "no interaction open");
    assert_eq!((row_height(&s, t, 0), s.selection().to_vec()), (row, vec![t]));
    assert!(s.ds().unwrap().text_edit.is_none());
}

/// Escape after a press on a cell: the release in place picks nothing, and the range stays.
#[test]
fn escape_drops_a_pending_cell_pick() {
    let (mut s, t, _) = table();
    pick(&mut s, t, (0, 0), false, false);
    pick(&mut s, t, (1, 1), true, false);
    let picked = active_cells(&s);
    let p = at(&s, t, 1, 2);
    s.pointer(&PointerEvent::at(PointerKind::Down, p.x, p.y, 1.0)).unwrap();
    s.escape().unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, p.x, p.y, 1.0)).unwrap();
    assert_eq!((s.selection().to_vec(), active_cells(&s)), (vec![t], picked));
}

/// Shift or Cmd/Ctrl off the selected table's cells still changes the selection as usual.
#[test]
fn modified_clicks_off_the_table_still_select() {
    let (mut s, t, _) = table();
    let sticky = s.execute("board.sticky", &json!({"x": 900, "y": 0})).unwrap();
    s.execute("select.set", &json!({"ids": [t]})).unwrap();
    let sticky = NodeId(sticky["id"].as_u64().unwrap());
    let c = s.doc().unwrap().world_bounds(sticky).unwrap().center();
    click_with(&mut s, c, true, false);
    assert_eq!((s.selection().to_vec(), active_cells(&s)), (vec![t, sticky], vec![]));
}

#[test]
fn selecting_away_and_back_forgets_the_picked_cell() {
    let (mut s, t, made) = table();
    let y = row_height(&s, t, 0) + 10.0;
    let text = made["cells"][0][0].clone();
    // Through a command (the layers panel uses it) and through the session directly.
    for away in [true, false] {
        click(&mut s, Point::new(250.0, y));
        assert!(!active_cells(&s).is_empty());
        if away {
            s.execute("select.set", &json!({"ids": [text]})).unwrap();
            s.execute("select.set", &json!({"ids": [t]})).unwrap();
        } else {
            s.set_selection(vec![NodeId(text.as_u64().unwrap())]);
            s.set_selection(vec![t]);
        }
        assert_eq!((s.selection().to_vec(), active_cells(&s)), (vec![t], vec![]));
    }
}

#[test]
fn a_selected_table_still_drags_and_a_drag_picks_no_cell() {
    let (mut s, t, _) = table();
    drag(&mut s, Point::new(250.0, 60.0), Point::new(300.0, 160.0));
    let n = s.doc().unwrap().node(t).unwrap();
    assert_eq!((n.transform.translation().x, n.transform.translation().y), (50.0, 100.0));
    assert_eq!(n.board, Some(BoardItem::Table));
    assert!(active_cells(&s).is_empty());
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
