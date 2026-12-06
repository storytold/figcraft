//! Mind map nodes dragged on the canvas (#2226): onto a node, into the gap between the children of
//! another node, or to the other side of the first node, a node moves there with everything under
//! it, each drag one undo step, and the map lays itself out again in the new order.

use figcraft_doc::{BoardItem, NodeId, Side};
use figcraft_geom::Point;
use serde_json::json;

use crate::Session;
use crate::board::mind_outline;
use crate::board_mindmap_tests::{bx, map};
use crate::board_tests::{board, id};
use crate::tools::{PointerEvent, PointerKind};

fn add_child(s: &mut Session, node: NodeId) -> NodeId {
    id(&s.execute("board.mindMapAdd", &json!({"id": node})).unwrap(), "id")
}

/// The map of `node` as (node, depth) rows, depth first in the map's order.
fn tree(s: &Session, node: NodeId) -> Vec<(NodeId, usize)> {
    mind_outline(s.doc().unwrap(), node).into_iter().map(|r| (r.id, r.depth)).collect()
}

/// Press on `n`'s middle and drag it until its middle is at `to`, stopping half way first.
fn press_and_move(s: &mut Session, n: NodeId, to: Point) {
    let from = bx(s, n).center();
    s.pointer(&PointerEvent::at(PointerKind::Down, from.x, from.y, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, (from.x + to.x) / 2.0, (from.y + to.y) / 2.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, to.x, to.y, 1.0)).unwrap();
}

fn let_go(s: &mut Session, at: Point) {
    s.pointer(&PointerEvent::at(PointerKind::Up, at.x, at.y, 1.0)).unwrap();
}

fn drag(s: &mut Session, n: NodeId, to: Point) {
    press_and_move(s, n, to);
    let_go(s, to);
}

/// The sides the branch arriving at `n` leaves and arrives on.
fn branch_sides(s: &Session, n: NodeId) -> (Side, Side) {
    s.doc()
        .unwrap()
        .nodes()
        .find_map(|l| match &l.board {
            Some(BoardItem::Connector(c)) if c.branch && c.to.node() == Some(n) => match (&c.from, &c.to) {
                (figcraft_doc::End::Node { side: a, .. }, figcraft_doc::End::Node { side: b, .. }) => Some((*a, *b)),
                _ => None,
            },
            _ => None,
        })
        .unwrap()
}

#[test]
fn a_node_dragged_onto_another_takes_its_branch_there_shown_while_dragging_and_undone_in_one_step() {
    let mut s = board();
    let (root, [a, b, c], _) = map(&mut s);
    let grandchild = add_child(&mut s, c);
    let depth = s.undo_depth().0;
    let onto = bx(&s, a).center();
    press_and_move(&mut s, c, onto);
    // The map already shows where it lands.
    assert_eq!(tree(&s, root), [(root, 0), (a, 1), (c, 2), (grandchild, 3), (b, 1)]);
    let_go(&mut s, onto);
    assert_eq!(tree(&s, root), [(root, 0), (a, 1), (c, 2), (grandchild, 3), (b, 1)]);
    assert!(bx(&s, c).x0 > bx(&s, a).x1 && bx(&s, grandchild).x0 > bx(&s, c).x1, "laid out in a's column, its child after it");
    assert_eq!(s.undo_depth().0, depth + 1, "one undo step");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(tree(&s, root), [(root, 0), (a, 1), (b, 1), (c, 1), (grandchild, 2)]);
}

#[test]
fn a_node_dragged_between_siblings_takes_its_place_among_them() {
    let mut s = board();
    let (root, [a, b, c], _) = map(&mut s);
    // Below b's middle and above c's: between them.
    let to = Point::new(bx(&s, b).center().x, (bx(&s, b).center().y + bx(&s, c).center().y) / 2.0);
    drag(&mut s, a, to);
    assert_eq!(tree(&s, root), [(root, 0), (b, 1), (a, 1), (c, 1)]);
}

#[test]
fn a_node_dragged_into_the_gap_between_another_nodes_children_joins_them_there() {
    let mut s = board();
    let (root, [a, b, c], _) = map(&mut s);
    let x = add_child(&mut s, a);
    let (p, q) = (add_child(&mut s, c), add_child(&mut s, c));
    let under_x = add_child(&mut s, x);
    // Between p and q, on neither of them.
    let gap = Point::new(bx(&s, p).x0 + 4.0, (bx(&s, p).y1 + bx(&s, q).y0) / 2.0);
    assert!(!bx(&s, p).contains(gap) && !bx(&s, q).contains(gap));
    drag(&mut s, x, gap);
    assert_eq!(tree(&s, root), [(root, 0), (a, 1), (b, 1), (c, 1), (p, 2), (x, 2), (under_x, 3), (q, 2)]);
    // Below the last child of a column: the end of it.
    let below = Point::new(bx(&s, q).x0 + 4.0, bx(&s, q).y1 + 30.0);
    drag(&mut s, p, below);
    assert_eq!(tree(&s, root), [(root, 0), (a, 1), (b, 1), (c, 1), (x, 2), (under_x, 3), (q, 2), (p, 2)]);
}

#[test]
fn a_first_nodes_child_dragged_to_its_other_side_grows_there_with_everything_under_it() {
    let mut s = board();
    let (root, [a, b, c], _) = map(&mut s);
    s.execute("board.mindMapLayout", &json!({"id": root, "layout": "both"})).unwrap();
    let under_a = add_child(&mut s, a);
    // c is the left column's only node: a goes above it.
    let to = Point::new(bx(&s, c).center().x, bx(&s, c).y0 - 20.0);
    drag(&mut s, a, to);
    assert!(bx(&s, a).x1 < bx(&s, root).x0, "a is left of the first node now");
    assert!(bx(&s, under_a).x1 < bx(&s, a).x0, "and its child follows it");
    assert_eq!(branch_sides(&s, a), (Side::Left, Side::Right));
    assert_eq!(branch_sides(&s, under_a), (Side::Left, Side::Right), "the branch under it turns too");
    assert!(bx(&s, a).center().y < bx(&s, c).center().y);
    assert!(bx(&s, root).x1 < bx(&s, b).x0, "b stays on the right");
}

#[test]
fn a_node_dragged_away_from_every_column_goes_back() {
    let mut s = board();
    let (root, [a, ..], _) = map(&mut s);
    let was = tree(&s, root);
    let places: Vec<_> = was.iter().map(|(n, _)| bx(&s, *n)).collect();
    let far = bx(&s, a).center() + figcraft_geom::Vec2::new(600.0, 0.0);
    drag(&mut s, a, far);
    assert_eq!(tree(&s, root), was);
    assert_eq!(was.iter().map(|(n, _)| bx(&s, *n)).collect::<Vec<_>>(), places);
}

#[test]
fn a_first_nodes_child_dragged_to_its_empty_other_side_starts_a_column_there() {
    let mut s = board();
    let (root, [a, b, c], _) = map(&mut s);
    let under_a = add_child(&mut s, a);
    // Every child is on the right: left of the first node, where a column would stand.
    let to = Point::new(bx(&s, root).x0 - 88.0 - bx(&s, a).width() / 2.0, bx(&s, root).center().y);
    drag(&mut s, a, to);
    assert!(bx(&s, a).x1 < bx(&s, root).x0, "a is left of the first node now");
    assert!(bx(&s, under_a).x1 < bx(&s, a).x0, "and its child follows it");
    assert_eq!(branch_sides(&s, a), (Side::Left, Side::Right));
    assert_eq!(branch_sides(&s, under_a), (Side::Left, Side::Right), "the branch under it turns too");
    assert!(bx(&s, root).x1 < bx(&s, b).x0 && bx(&s, root).x1 < bx(&s, c).x0, "b and c stay on the right");
}

#[test]
fn an_org_charts_only_child_dragged_beside_its_first_node_stays_in_the_chart() {
    let mut s = board();
    let (root, [a, b, c], _) = map(&mut s);
    s.execute("board.mindMapLayout", &json!({"id": root, "layout": "down"})).unwrap();
    // Down to one child: the chart is still an org chart.
    s.execute("edit.delete", &json!({"ids": [b, c]})).unwrap();
    let was = branch_sides(&s, a);
    assert_eq!(was, (Side::Bottom, Side::Top));
    // Where a sideways map's left column would stand.
    let to = Point::new(bx(&s, root).x0 - 88.0 - bx(&s, a).width() / 2.0, bx(&s, root).center().y);
    drag(&mut s, a, to);
    assert_eq!(branch_sides(&s, a), was, "its branch still grows down");
    assert!(bx(&s, a).y0 > bx(&s, root).y1, "laid out below the first node again");
}
