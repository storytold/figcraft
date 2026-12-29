//! A mind map as an outline (#2642): `board.mindMapOutline` lists it depth first in the map's
//! order, and `board.mindMapMove` (with the steps and drops the outline offers) reorders and
//! reparents a node with everything under it, which the map shows at once.

use figcraft_doc::NodeId;
use serde_json::json;

use crate::Session;
use crate::board::{OutlineRow, OutlineStep, mind_outline, outline_drop, outline_step};
use crate::board_mindmap_tests::{bx, map};
use crate::board_tests::{board, id};

fn add(s: &mut Session, node: NodeId, text: &str) -> NodeId {
    id(&s.execute("board.mindMapAdd", &json!({"id": node, "text": text})).unwrap(), "id")
}

/// The outline as (text, depth) pairs.
fn shape(s: &Session, node: NodeId) -> Vec<(String, usize)> {
    mind_outline(s.doc().unwrap(), node).into_iter().map(|r| (r.text, r.depth)).collect()
}

fn owned(v: &[(&str, usize)]) -> Vec<(String, usize)> {
    v.iter().map(|(t, d)| ((*t).to_string(), *d)).collect()
}

/// Take `step` on the row of `node`, through the command.
fn step(s: &mut Session, node: NodeId, step: OutlineStep) {
    let rows = mind_outline(s.doc().unwrap(), node);
    let i = rows.iter().position(|r| r.id == node).unwrap();
    let (parent, index) = outline_step(&rows, i, step).unwrap();
    s.execute("board.mindMapMove", &json!({"id": node, "parent": parent, "index": index})).unwrap();
}

#[test]
fn the_outline_lists_the_map_depth_first_in_its_order() {
    let mut s = board();
    let (root, kids, _) = map(&mut s);
    add(&mut s, kids[0], "Deep");
    let want = owned(&[("Topic", 0), ("Idea 1", 1), ("Deep", 2), ("Idea 2", 1), ("Idea 3", 1)]);
    assert_eq!(shape(&s, kids[2]), want);
    let out = s.execute("board.mindMapOutline", &json!({"id": root})).unwrap();
    let rows = out["rows"].as_array().unwrap();
    assert_eq!((rows.len(), rows[2]["text"].as_str(), rows[2]["depth"].as_u64()), (5, Some("Deep"), Some(2)));
    // As an org chart the row left to right is the same order.
    s.execute("board.mindMapLayout", &json!({"id": root, "layout": "down"})).unwrap();
    assert_eq!(shape(&s, root), want);
    assert!(s.execute("board.mindMapOutline", &json!({"id": 999_999})).is_err());
}

#[test]
fn steps_reorder_indent_and_outdent_and_the_map_follows() {
    let mut s = board();
    let (root, kids, _) = map(&mut s);
    step(&mut s, kids[2], OutlineStep::Up);
    assert_eq!(shape(&s, root), owned(&[("Topic", 0), ("Idea 1", 1), ("Idea 3", 1), ("Idea 2", 1)]));
    assert!(bx(&s, kids[2]).y1 < bx(&s, kids[1]).y0, "the map shows the new order");
    let depth = s.undo_depth().0;
    step(&mut s, kids[1], OutlineStep::In);
    assert_eq!(s.undo_depth().0, depth + 1, "one undo step");
    assert_eq!(shape(&s, root), owned(&[("Topic", 0), ("Idea 1", 1), ("Idea 3", 1), ("Idea 2", 2)]));
    assert!(bx(&s, kids[2]).x1 < bx(&s, kids[1]).x0, "a child stands right of its parent");
    step(&mut s, kids[1], OutlineStep::Out);
    assert_eq!(shape(&s, root), owned(&[("Topic", 0), ("Idea 1", 1), ("Idea 3", 1), ("Idea 2", 1)]));
    step(&mut s, kids[0], OutlineStep::Down);
    assert_eq!(shape(&s, root), owned(&[("Topic", 0), ("Idea 3", 1), ("Idea 1", 1), ("Idea 2", 1)]));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(shape(&s, root), owned(&[("Topic", 0), ("Idea 1", 1), ("Idea 3", 1), ("Idea 2", 1)]));
}

#[test]
fn a_step_down_on_a_two_sided_map_crosses_to_the_left_side() {
    let mut s = board();
    let (root, kids, _) = map(&mut s);
    s.execute("board.mindMapLayout", &json!({"id": root, "layout": "both"})).unwrap();
    // Idea 1 and Idea 2 on the right, Idea 3 on the left: Idea 2 goes past Idea 3.
    step(&mut s, kids[1], OutlineStep::Down);
    assert_eq!(shape(&s, root), owned(&[("Topic", 0), ("Idea 1", 1), ("Idea 3", 1), ("Idea 2", 1)]));
    assert!(bx(&s, kids[1]).x1 < bx(&s, root).x0, "now on the left");
    assert!(bx(&s, kids[2]).y1 < bx(&s, kids[1]).y0, "under Idea 3");
}

#[test]
fn a_move_refuses_a_first_node_and_a_parent_under_the_node() {
    let mut s = board();
    let (root, kids, _) = map(&mut s);
    let deep = add(&mut s, kids[0], "Deep");
    let mv = |s: &mut Session, p: serde_json::Value| s.execute("board.mindMapMove", &p);
    assert!(mv(&mut s, json!({"id": root, "parent": kids[0]})).is_err());
    assert!(mv(&mut s, json!({"id": kids[0], "parent": deep})).is_err());
    assert!(mv(&mut s, json!({"id": kids[0], "parent": kids[0]})).is_err());
    assert!(mv(&mut s, json!({})).is_err());
    // Under another node, at the end by default, with everything under it.
    let out = mv(&mut s, json!({"id": kids[0], "parent": kids[2]})).unwrap();
    assert_eq!(id(&out, "parent"), kids[2]);
    assert_eq!(shape(&s, root), owned(&[("Topic", 0), ("Idea 2", 1), ("Idea 3", 1), ("Idea 1", 2), ("Deep", 3)]));
}

fn rows(spec: &[usize]) -> Vec<OutlineRow> {
    spec.iter().enumerate().map(|(i, d)| OutlineRow { id: NodeId(i as u64 + 1), depth: *d, text: String::new() }).collect()
}

#[test]
fn a_drop_lands_beside_the_row_under_the_gap_and_never_inside_itself() {
    // Rows 0 to 5 (ids 1 to 6): Topic; A; A1 and A2 under A; B; C.
    let r = rows(&[0, 1, 2, 2, 1, 1]);
    let n = |i: u64| NodeId(i);
    assert_eq!(outline_drop(&r, 1, 0), None, "above the first node");
    assert_eq!(outline_drop(&r, 1, 1), None, "where it is");
    assert_eq!(outline_drop(&r, 1, 2), None, "into its own rows");
    assert_eq!(outline_drop(&r, 1, 4), None, "right after its rows, before its next sibling");
    assert_eq!(outline_drop(&r, 4, 2), Some((n(2), Some(0))), "B before A1: A's first child");
    assert_eq!(outline_drop(&r, 4, 6), Some((n(1), Some(2))), "B after C: the end of Topic's children");
    assert_eq!(outline_drop(&r, 3, 6), Some((n(1), Some(3))), "A2 after C: out to Topic's children");
    assert_eq!(outline_drop(&r, 2, 4), Some((n(1), Some(1))), "A1 before B: Topic's child between A and B");
    assert_eq!(outline_step(&r, 0, OutlineStep::Up), None, "the first node never moves");
    assert_eq!(outline_step(&r, 1, OutlineStep::Up), None);
    assert_eq!(outline_step(&r, 5, OutlineStep::Down), None);
    assert_eq!(outline_step(&r, 1, OutlineStep::In), None, "no sibling above to go into");
    assert_eq!(outline_step(&r, 1, OutlineStep::Out), None, "already under the first node");
    assert_eq!(outline_step(&r, 3, OutlineStep::Out), Some((n(1), Some(1))), "A2 right after A");
    assert_eq!(outline_step(&r, 4, OutlineStep::In), Some((n(2), None)), "B at the end of A's children");
}
