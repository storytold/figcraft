//! The ways a mind map node's "+" handles offer (#2226): its children's way, both for the first
//! node of a map on both sides, down in an org chart; and `board.mindMapAdd {side}`, which adds a
//! child that way, one undo step, refusing a way that doesn't fit the map.

use figcraft_doc::NodeId;
use serde_json::json;

use crate::Session;
use crate::board::mind_child_sides;
use crate::board_mindmap_tests::{bx, map};
use crate::board_tests::{board, id};

fn sides(s: &Session, n: NodeId) -> Option<Vec<&'static str>> {
    mind_child_sides(s.doc().unwrap(), n)
}

fn layout(s: &mut Session, n: NodeId, layout: &str) {
    s.execute("board.mindMapLayout", &json!({"id": n, "layout": layout})).unwrap();
}

fn add(s: &mut Session, n: NodeId, side: &str) -> crate::Result<serde_json::Value> {
    s.execute("board.mindMapAdd", &json!({"id": n, "side": side}))
}

#[test]
fn handles_follow_the_maps_sides() {
    let mut s = board();
    let (root, kids, lines) = map(&mut s);
    assert_eq!(sides(&s, root), Some(vec!["right"]));
    assert_eq!(sides(&s, kids[0]), Some(vec!["right"]));
    assert_eq!(sides(&s, lines[0]), None, "a branch has none");
    layout(&mut s, root, "left");
    assert_eq!(sides(&s, root), Some(vec!["left"]));
    layout(&mut s, root, "both");
    assert_eq!(sides(&s, root), Some(vec!["right", "left"]), "the first node grows both ways");
    let (right, left) = (kids[0], kids[2]);
    assert_eq!(sides(&s, right), Some(vec!["right"]));
    assert_eq!(sides(&s, left), Some(vec!["left"]));
    layout(&mut s, root, "down");
    assert_eq!(sides(&s, root), Some(vec!["down"]));
    assert_eq!(sides(&s, kids[1]), Some(vec!["down"]));
}

#[test]
fn a_side_picks_the_way_of_a_first_nodes_new_child_and_undo_takes_it_away() {
    let mut s = board();
    let (root, _, _) = map(&mut s);
    layout(&mut s, root, "both");
    let r = bx(&s, root);
    let depth = s.undo_depth().0;
    let count = s.doc().unwrap().ids().count();
    // Both sides with two on the right: unasked it would go left; asked, right.
    let new = id(&add(&mut s, root, "right").unwrap(), "id");
    assert_eq!(s.undo_depth().0, depth + 1, "one undo step");
    assert!(bx(&s, new).x0 > r.x1, "right of the first node");
    assert_eq!(s.selection().to_vec(), vec![new], "the new node is selected");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(s.doc().unwrap().ids().count(), count, "undo takes the node and its branch away");
    let new = id(&add(&mut s, root, "left").unwrap(), "id");
    assert!(bx(&s, new).x1 < r.x0, "left of the first node");
}

#[test]
fn a_side_that_does_not_fit_the_map_is_refused() {
    let mut s = board();
    let (root, kids, _) = map(&mut s);
    assert!(add(&mut s, root, "down").is_err(), "a map growing sideways");
    assert!(add(&mut s, kids[0], "left").is_err(), "a node grows its own way");
    assert!(add(&mut s, root, "up").is_err());
    let count = s.doc().unwrap().ids().count();
    for wrong in [json!(["right"]), json!({"side": "right"}), json!(1)] {
        assert!(s.execute("board.mindMapAdd", &json!({"id": root, "side": wrong})).is_err(), "{wrong} is not a way");
    }
    assert_eq!(s.doc().unwrap().ids().count(), count, "nothing added on the default side");
    assert!(s.execute("board.mindMapAdd", &json!({"id": kids[0], "relation": "sibling", "side": "right"})).is_err());
    assert!(add(&mut s, kids[0], "right").is_ok(), "its own way");
    // A first node with no children takes any way: down makes an org chart.
    let lone = id(&s.execute("board.mindMap", &json!({"x": 2000, "y": 0, "children": []})).unwrap(), "id");
    let child = id(&add(&mut s, lone, "down").unwrap(), "id");
    assert!(bx(&s, child).y0 > bx(&s, lone).y1, "below it");
    assert_eq!(sides(&s, lone), Some(vec!["down"]));
}
