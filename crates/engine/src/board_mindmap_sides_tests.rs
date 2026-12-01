//! Mind maps that grow left of their first node, or on both sides (`board.mindMapLayout`, #2642):
//! the branches change side, every node keeps its parent, new children follow the map's sides,
//! and one undo puts the map back.

use figcraft_doc::NodeId;
use serde_json::json;

use crate::Session;
use crate::board::{MindSides, mind_sides};
use crate::board_mindmap_tests::{bx, map};
use crate::board_tests::{board, id};

fn layout(s: &mut Session, node: NodeId, layout: &str) -> serde_json::Value {
    s.execute("board.mindMapLayout", &json!({"id": node, "layout": layout})).unwrap()
}

fn add_child(s: &mut Session, node: NodeId) -> NodeId {
    id(&s.execute("board.mindMapAdd", &json!({"id": node})).unwrap(), "id")
}

fn left_of(s: &Session, a: NodeId, b: NodeId) -> bool {
    bx(s, a).x1 < bx(s, b).x0
}

#[test]
fn a_map_turned_left_grows_left_of_its_first_node_and_undo_turns_it_back() {
    let mut s = board();
    let (root, kids, _) = map(&mut s);
    let grandchild = add_child(&mut s, kids[0]);
    let root_box = bx(&s, root);
    let depth = s.undo_depth().0;
    // Asked from any node of the map: it is the whole map that turns.
    let out = layout(&mut s, grandchild, "left");
    assert_eq!((id(&out, "id"), out["layout"].as_str()), (root, Some("left")));
    assert_eq!(s.undo_depth().0, depth + 1);
    assert!(kids.iter().all(|k| left_of(&s, *k, root)));
    assert!(left_of(&s, grandchild, kids[0]), "deeper nodes follow their side");
    assert_eq!(bx(&s, root), root_box, "the first node stays");
    assert_eq!(mind_sides(s.doc().unwrap(), kids[1]), Some(MindSides::Left));
    // A new child of the first node goes on the map's side.
    let new = add_child(&mut s, root);
    assert!(left_of(&s, new, root));
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(kids.iter().all(|k| left_of(&s, root, *k)));
    assert_eq!(mind_sides(s.doc().unwrap(), root), Some(MindSides::Right));
}

#[test]
fn a_map_on_both_sides_splits_its_first_nodes_children_and_new_ones_fill_the_shorter_side() {
    let mut s = board();
    let (root, kids, _) = map(&mut s);
    layout(&mut s, root, "both");
    assert_eq!(mind_sides(s.doc().unwrap(), root), Some(MindSides::Both));
    assert!(left_of(&s, root, kids[0]) && left_of(&s, root, kids[1]), "the first half on the right");
    assert!(left_of(&s, kids[2], root), "the rest on the left");
    let new = add_child(&mut s, root);
    assert!(left_of(&s, new, root), "two on the right, one on the left: the left");
    let next = add_child(&mut s, root);
    assert!(left_of(&s, root, next), "a tie: the right");
    // Back to the right: every node keeps its parent.
    layout(&mut s, root, "right");
    assert!([kids[0], kids[1], kids[2], new, next].iter().all(|k| left_of(&s, root, *k)));
}

#[test]
fn a_layout_needs_a_mind_map_node_and_a_known_side() {
    let mut s = board();
    let (root, _, lines) = map(&mut s);
    assert!(s.execute("board.mindMapLayout", &json!({"id": root, "layout": "down"})).is_err());
    assert!(s.execute("board.mindMapLayout", &json!({"id": root})).is_err());
    assert!(s.execute("board.mindMapLayout", &json!({"id": lines[0], "layout": "left"})).is_err());
    assert_eq!(mind_sides(s.doc().unwrap(), lines[0]), None);
}
