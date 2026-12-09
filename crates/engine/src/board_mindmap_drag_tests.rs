//! Dragging a mind map node on the canvas (#2226): let go on a node of its map it becomes that
//! node's last child with everything under it, in a gap between two siblings it goes there, clear
//! of the map it leaves it as a map of its own, and anywhere else it goes back;
//! `board.mindMapMove` refuses what such a drop can't do.

use figcraft_doc::{BoardItem, Document, NodeId};
use figcraft_geom::{Point, Vec2};
use serde_json::json;

use crate::Session;
use crate::board_mindmap_tests::{bx, map};
use crate::board_tests::{board, id};
use crate::collab_live_tests::Room;
use crate::tools::{PointerEvent, PointerKind};

fn add(s: &mut Session, node: NodeId) -> NodeId {
    id(&s.execute("board.mindMapAdd", &json!({"id": node})).unwrap(), "id")
}

/// The node `n`'s branch leaves, in `doc`.
fn parent_in(doc: &Document, n: NodeId) -> Option<NodeId> {
    doc.nodes().find_map(|l| match &l.board {
        Some(BoardItem::Connector(c)) if c.branch && c.to.node() == Some(n) => c.from.node(),
        _ => None,
    })
}

fn parent(s: &Session, n: NodeId) -> Option<NodeId> {
    parent_in(s.doc().unwrap(), n)
}

/// `parent`'s children, top to bottom.
fn column(s: &Session, of: NodeId) -> Vec<NodeId> {
    let doc = s.doc().unwrap();
    let mut v: Vec<NodeId> = doc.nodes().map(|n| n.id).filter(|n| parent_in(doc, *n) == Some(of)).collect();
    v.sort_by(|a, b| bx(s, *a).center().y.total_cmp(&bx(s, *b).center().y));
    v
}

fn at(s: &mut Session, kind: PointerKind, p: Point) {
    s.pointer(&PointerEvent::at(kind, p.x, p.y, 1.0)).unwrap();
}

/// Press on `n`'s middle, drag it away (the map closes up without it), then to where `to` finds
/// on the map as the drag shows it, not letting go: that point.
fn hold(s: &mut Session, n: NodeId, to: impl Fn(&Session) -> Point) -> Point {
    let from = bx(s, n).center();
    at(s, PointerKind::Down, from);
    at(s, PointerKind::Move, from + Vec2::new(0.0, 5000.0));
    let p = to(s);
    at(s, PointerKind::Move, p);
    p
}

/// Drag `n` by its middle and let go where `to` finds.
fn drag(s: &mut Session, n: NodeId, to: impl Fn(&Session) -> Point) {
    let p = hold(s, n, to);
    at(s, PointerKind::Up, p);
}

/// The middle of `n` as the drag shows it.
fn on(n: NodeId) -> impl Fn(&Session) -> Point {
    move |s| bx(s, n).center()
}

/// Halfway between siblings `a` and `b` (a above b) as the drag shows them.
fn between(a: NodeId, b: NodeId) -> impl Fn(&Session) -> Point {
    move |s| Point::new(bx(s, a).center().x, (bx(s, a).y1 + bx(s, b).y0) / 2.0)
}

/// The places of every mind map node.
fn places(s: &Session) -> Vec<(NodeId, [f64; 4])> {
    let doc = s.doc().unwrap();
    doc.nodes()
        .filter(|n| matches!(n.board, Some(BoardItem::MindNode { .. })))
        .map(|n| (n.id, doc.world_bounds(n.id).unwrap()))
        .map(|(i, r)| (i, [r.x0, r.y0, r.x1, r.y1]))
        .collect()
}

#[test]
fn a_node_dragged_onto_another_becomes_its_last_child_with_its_own_in_one_step() {
    let mut s = board();
    let (root, [a, b, c], _) = map(&mut s);
    let a1 = add(&mut s, a);
    let deep = add(&mut s, c);
    let depth = s.undo_depth().0;
    let onto = hold(&mut s, c, on(a));
    assert!(bx(&s, c).contains(onto), "the node follows the pointer");
    assert!(bx(&s, deep).x0 > bx(&s, c).x1, "with its own child");
    assert_eq!(s.tool.overlay.drop_target, Some(a), "the node under the pointer is outlined");
    assert_eq!(s.tool.overlay.insert_line, None);
    at(&mut s, PointerKind::Up, onto);
    assert_eq!((parent(&s, c), parent(&s, deep)), (Some(a), Some(c)), "c hangs from a and keeps its child");
    assert_eq!(column(&s, a), [a1, c], "the last of a's children");
    assert_eq!(column(&s, root), [a, b]);
    assert!(bx(&s, c).x0 > bx(&s, a).x1 && bx(&s, deep).x0 > bx(&s, c).x1, "laid out in a's column, its child after it");
    assert_eq!(s.tool.overlay.drop_target, None, "the outline goes with the drag");
    assert_eq!(s.undo_depth().0, depth + 1, "one undo step");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!((parent(&s, c), column(&s, root)), (Some(root), vec![a, b, c]));
}

#[test]
fn a_drop_on_its_own_child_or_elsewhere_in_the_map_goes_back() {
    let mut s = board();
    let (root, [a, b, c], _) = map(&mut s);
    let deep = add(&mut s, c);
    let (was, depth) = (places(&s), s.undo_depth().0);
    // Its child moves with it, so the pointer is never on it: let go where it was.
    let at_child = bx(&s, deep).center();
    hold(&mut s, c, |_| at_child);
    assert_eq!((s.tool.overlay.drop_target, s.tool.overlay.insert_line), (None, None), "nothing there to land on");
    at(&mut s, PointerKind::Up, at_child);
    assert_eq!(places(&s), was, "it goes back");
    // Between the first node and its children: inside the map, on nothing.
    let inside = Point::new((bx(&s, root).x1 + bx(&s, a).x0) / 2.0, bx(&s, b).center().y);
    drag(&mut s, c, |_| inside);
    assert_eq!(places(&s), was, "it goes back");
    assert_eq!((parent(&s, c), parent(&s, deep), s.undo_depth().0), (Some(root), Some(c), depth), "nothing changed");
}

#[test]
fn a_leaf_dropped_clear_of_the_map_leaves_it_in_one_step() {
    let mut s = board();
    let (root, [a, b, c], _) = map(&mut s);
    let (was, depth) = (places(&s), s.undo_depth().0);
    let far = bx(&s, root).center() + Vec2::new(0.0, 2000.0);
    drag(&mut s, c, |_| far);
    assert_eq!(parent(&s, c), None, "its branch is gone");
    assert!(bx(&s, c).contains(far), "it stays where it was let go");
    assert_eq!(column(&s, root), [a, b], "the map closes up without it");
    assert_eq!(s.selection(), vec![c]);
    assert_eq!(s.undo_depth().0, depth + 1, "one undo step");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!((parent(&s, c), places(&s)), (Some(root), was), "undo brings the map back as it was");
}

#[test]
fn a_subtree_dropped_clear_of_the_map_becomes_a_map_of_its_own() {
    let mut s = board();
    let (root, [a, b, c], _) = map(&mut s);
    let (d1, d2) = (add(&mut s, c), add(&mut s, c));
    let leaf = add(&mut s, d2);
    let (was, depth) = (places(&s), s.undo_depth().0);
    let far = bx(&s, root).center() + Vec2::new(3000.0, -2000.0);
    drag(&mut s, c, |_| far);
    assert_eq!(parent(&s, c), None, "c is a first node now");
    assert_eq!((parent(&s, d1), parent(&s, d2), parent(&s, leaf)), (Some(c), Some(c), Some(d2)), "with everything under it");
    assert!(bx(&s, c).contains(far), "where it was let go");
    assert_eq!(column(&s, c), [d1, d2]);
    assert!(bx(&s, d1).x0 > bx(&s, c).x1 && bx(&s, leaf).x0 > bx(&s, d2).x1, "laid out from it");
    let mid = |n: NodeId| bx(&s, n).center().y;
    assert!(((mid(d1) + mid(d2)) / 2.0 - mid(c)).abs() < 1e-6, "its children centred on it");
    assert_eq!(column(&s, root), [a, b], "the old map closes up");
    assert_eq!(s.undo_depth().0, depth + 1, "one undo step");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(places(&s), was, "undo brings the map back as it was");
    assert_eq!((parent(&s, c), parent(&s, d1), parent(&s, leaf)), (Some(root), Some(c), Some(d2)));
}

#[test]
fn where_it_is_let_go_decides_not_the_last_move() {
    let mut s = board();
    let (root, [a, b, c], _) = map(&mut s);
    let (was, depth) = (places(&s), s.undo_depth().0);
    let inside = Point::new((bx(&s, root).x1 + bx(&s, a).x0) / 2.0, bx(&s, b).center().y);
    let far = bx(&s, root).center() + Vec2::new(0.0, 2000.0);
    // Last shown inside the map, let go clear of it: it leaves where it was let go.
    hold(&mut s, c, |_| inside);
    at(&mut s, PointerKind::Up, far);
    assert_eq!(parent(&s, c), None, "it leaves the map");
    assert!(bx(&s, c).contains(far), "where it was let go");
    assert_eq!(s.undo_depth().0, depth + 1);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(places(&s), was);
    // Last shown clear of the map, let go inside it: it goes back.
    hold(&mut s, c, |_| far);
    at(&mut s, PointerKind::Up, inside);
    assert_eq!((parent(&s, c), places(&s)), (Some(root), was), "it goes back");
    assert_eq!(s.undo_depth().0, depth, "nothing changed");
}

#[test]
fn a_node_detached_in_a_live_session_reaches_everyone() {
    let mut s = board();
    let (root, [_, _, c], _) = map(&mut s);
    let deep = add(&mut s, c);
    let far = bx(&s, root).center() + Vec2::new(0.0, 2000.0);
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 12);
    drag(room.s(0), c, |_| far);
    room.settle();
    room.check();
    assert_eq!((parent_in(room.server.document(), c), parent_in(room.server.document(), deep)), (None, Some(c)));
}

#[test]
fn a_drop_between_two_siblings_goes_between_them_with_a_line_shown() {
    let mut s = board();
    let (root, [a, b, c], _) = map(&mut s);
    let (a1, a2) = (add(&mut s, a), add(&mut s, a));
    let p = hold(&mut s, c, between(a1, a2));
    let [x0, y0, x1, y1] = s.tool.overlay.insert_line.expect("a line marks the gap");
    assert!(y0 == y1 && y0 > bx(&s, a1).y1 && y0 < bx(&s, a2).y0 && x0 <= bx(&s, a1).x0 && x1 >= bx(&s, a1).x1, "across the gap");
    assert_eq!(s.tool.overlay.drop_target, None);
    at(&mut s, PointerKind::Up, p);
    assert_eq!(column(&s, a), [a1, c, a2], "between them");
    // Among its own siblings too; above the first one there is no gap, and it goes back.
    drag(&mut s, b, move |s| Point::new(bx(s, a).center().x, bx(s, a).y0 - 1.0));
    assert_eq!(column(&s, root), [a, b]);
    drag(&mut s, c, between(a, b));
    assert_eq!(column(&s, root), [a, c, b]);
}

#[test]
fn a_node_dropped_on_the_other_side_lays_out_there() {
    let mut s = board();
    let (root, [a, b, c], _) = map(&mut s);
    s.execute("board.mindMapLayout", &json!({"id": root, "layout": "both"})).unwrap();
    let left = [a, b, c].into_iter().find(|k| bx(&s, *k).x1 < bx(&s, root).x0).unwrap();
    let right = [a, b, c].into_iter().find(|k| bx(&s, *k).x0 > bx(&s, root).x1).unwrap();
    drag(&mut s, right, on(left));
    assert_eq!(parent(&s, right), Some(left));
    assert!(bx(&s, right).x1 < bx(&s, left).x0, "on its new parent's side: {:?} of {:?}", bx(&s, right), bx(&s, left));
}

#[test]
fn a_drag_in_a_live_session_reaches_everyone() {
    let mut s = board();
    let (_, [a, _, c], _) = map(&mut s);
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 11);
    drag(room.s(0), c, on(a));
    room.settle();
    room.check();
    assert_eq!(parent_in(room.server.document(), c), Some(a));
}

#[test]
fn a_move_keeps_its_parent_where_the_layout_puts_it_on_another_map() {
    let mut s = board();
    let (_, [a, _, c], _) = map(&mut s);
    let mv = json!({"id": c, "parent": a, "index": 0});
    // Where c lands, and where a new map's first node stands from the point it is placed at.
    s.execute("board.mindMapMove", &mv).unwrap();
    let landed = bx(&s, c).center();
    s.execute("edit.undo", &json!({})).unwrap();
    let probe = id(&s.execute("board.mindMap", &json!({"x": 5000, "y": 5000})).unwrap(), "id");
    let off = bx(&s, probe).center() - Point::new(5000.0, 5000.0);
    s.execute("edit.undo", &json!({})).unwrap();
    let to = landed - off;
    let other = id(&s.execute("board.mindMap", &json!({"x": to.x, "y": to.y})).unwrap(), "id");
    s.execute("board.mindMapMove", &mv).unwrap();
    assert!(bx(&s, other).contains(bx(&s, c).center()), "c lands on the other map's first node");
    assert_eq!(parent(&s, c), Some(a), "and keeps the parent it was moved to");
}

#[test]
fn a_move_refuses_another_map_and_an_index_out_of_range() {
    let mut s = board();
    let (_, [a, b, c], _) = map(&mut s);
    let other = id(&s.execute("board.mindMap", &json!({"x": 2000, "y": 0})).unwrap(), "id");
    let mv = |s: &mut Session, p: serde_json::Value| s.execute("board.mindMapMove", &p);
    assert!(mv(&mut s, json!({"id": c, "parent": other})).is_err(), "another map");
    for index in [json!(-1), json!(1.5), json!(1), json!("x")] {
        assert!(mv(&mut s, json!({"id": c, "parent": a, "index": index})).is_err(), "index {index}");
    }
    assert!(mv(&mut s, json!({"id": 999_999, "parent": a})).is_err());
    mv(&mut s, json!({"id": c, "parent": a, "index": 0})).unwrap();
    assert_eq!((parent(&s, c), parent(&s, b)), (Some(a), parent(&s, a)));
    let mut d = Session::new();
    d.execute("file.new", &json!({})).unwrap();
    assert!(matches!(d.execute("board.mindMapMove", &json!({"id": c})), Err(crate::EngineError::Disabled(..))), "board files only");
}

#[test]
fn a_node_dropped_where_folded_away_nodes_stood_leaves_the_map() {
    let mut s = board();
    let (_, [a, _, c], _) = map(&mut s);
    let kids: Vec<NodeId> = (0..3).map(|_| add(&mut s, a)).collect();
    let deep = add(&mut s, kids[2]);
    s.execute("board.mindMapFold", &json!({"id": a, "folded": true})).unwrap();
    // Where a folded-away node still stands, out of sight: empty space on the canvas.
    let spot = bx(&s, deep).center();
    assert!(!s.doc().unwrap().node(deep).unwrap().visible);
    drag(&mut s, c, |_| spot);
    assert_eq!(parent(&s, c), None, "it leaves the map as a map of its own");
    assert!(bx(&s, c).contains(spot), "where it was let go");
}
