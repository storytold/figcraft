//! Mind maps turned into org charts (`board.mindMapLayout {layout: down}`, #2642): every level is a
//! row under its parent joined by right-angled lines, siblings keep their order through every turn,
//! and new nodes land at their place in the row.

use figcraft_doc::{NodeId, Routing};
use serde_json::json;

use crate::Session;
use crate::board::{MindSides, mind_sides};
use crate::board_mindmap_tests::{bx, map};
use crate::board_tests::{board, connector, id};

fn layout(s: &mut Session, node: NodeId, layout: &str) {
    s.execute("board.mindMapLayout", &json!({"id": node, "layout": layout})).unwrap();
}

fn add(s: &mut Session, node: NodeId, relation: &str) -> NodeId {
    id(&s.execute("board.mindMapAdd", &json!({"id": node, "relation": relation})).unwrap(), "id")
}

fn left_to_right(s: &Session, row: &[NodeId]) -> bool {
    row.windows(2).all(|w| bx(s, w[0]).x1 < bx(s, w[1]).x0)
}

fn top_to_bottom(s: &Session, column: &[NodeId]) -> bool {
    column.windows(2).all(|w| bx(s, w[0]).y1 < bx(s, w[1]).y0)
}

fn below(s: &Session, child: NodeId, parent: NodeId) -> bool {
    bx(s, child).y0 > bx(s, parent).y1
}

#[test]
fn an_org_chart_puts_each_level_in_a_row_and_turns_back_in_the_same_order() {
    let mut s = board();
    let (root, kids, lines) = map(&mut s);
    let grandchild = add(&mut s, kids[0], "child");
    let root_box = bx(&s, root);
    layout(&mut s, grandchild, "down");
    assert_eq!(mind_sides(s.doc().unwrap(), kids[2]), Some(MindSides::Down));
    assert_eq!(bx(&s, root), root_box, "the first node stays");
    assert!(kids.iter().all(|k| below(&s, *k, root)) && below(&s, grandchild, kids[0]));
    assert!(left_to_right(&s, &kids), "top to bottom became left to right");
    assert!(lines.iter().all(|l| connector(&s, *l).routing == Routing::Elbow), "reporting lines");
    // A sibling of the first child lands between it and the second; a child of the first node at the end.
    let sibling = add(&mut s, kids[0], "sibling");
    let last = add(&mut s, root, "child");
    assert!(below(&s, sibling, root) && below(&s, last, root));
    assert!(left_to_right(&s, &[kids[0], sibling, kids[1], kids[2], last]));
    // Back to the right: the row becomes a column in the same order, with curves again.
    layout(&mut s, root, "right");
    assert!(top_to_bottom(&s, &[kids[0], sibling, kids[1], kids[2], last]));
    assert!(kids.iter().all(|k| bx(&s, root).x1 < bx(&s, *k).x0));
    assert!(lines.iter().all(|l| connector(&s, *l).routing == Routing::Curved));
}

#[test]
fn a_two_sided_map_becomes_a_row_of_its_right_side_then_its_left_and_undo_turns_it_back() {
    let mut s = board();
    let (root, kids, _) = map(&mut s);
    layout(&mut s, root, "both");
    let depth = s.undo_depth().0;
    layout(&mut s, root, "down");
    assert_eq!(s.undo_depth().0, depth + 1, "one undo step");
    assert!(left_to_right(&s, &kids));
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(mind_sides(s.doc().unwrap(), root), Some(MindSides::Both));
    // From the chart to both sides: the first half of the row on the right, the rest on the left.
    s.execute("edit.redo", &json!({})).unwrap();
    layout(&mut s, root, "both");
    assert!(bx(&s, root).x1 < bx(&s, kids[0]).x0 && bx(&s, root).x1 < bx(&s, kids[1]).x0);
    assert!(bx(&s, kids[2]).x1 < bx(&s, root).x0);
    assert!(top_to_bottom(&s, &kids[..2]));
}
