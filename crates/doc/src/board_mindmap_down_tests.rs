//! Org chart layout (`mind_layout_down`, #2642): rows under their parents, siblings side by side in
//! the order of their left edges, parents centred over their children.

use figcraft_geom::{Point, Rect};

use crate::NodeId;
use crate::board_mindmap::{MindBox, mind_layout_down};

fn node(id: u64, parent: Option<usize>, rect: Rect) -> MindBox {
    MindBox { id: NodeId(id), rect, parent, left: true }
}

/// The root at the origin; three children whose left edges put them in the order 3, 2, 4 (the
/// wide one first), and one grandchild under 2.
fn chart() -> Vec<MindBox> {
    vec![
        node(1, None, Rect::new(0.0, 0.0, 120.0, 36.0)),
        node(2, Some(0), Rect::new(50.0, 0.0, 110.0, 24.0)),
        node(3, Some(0), Rect::new(-500.0, 300.0, -200.0, 348.0)),
        node(4, Some(0), Rect::new(60.0, -90.0, 100.0, -66.0)),
        node(5, Some(1), Rect::new(0.0, 0.0, 40.0, 24.0)),
    ]
}

fn placed(nodes: &[MindBox]) -> Vec<MindBox> {
    let to = mind_layout_down(nodes);
    nodes
        .iter()
        .map(|b| match to.iter().find(|(id, _)| *id == b.id) {
            Some((_, p)) => MindBox { rect: Rect::from_origin_size(*p, b.rect.size()), ..*b },
            None => *b,
        })
        .collect()
}

#[test]
fn an_org_chart_puts_each_level_in_a_row_under_its_parent_in_left_edge_order() {
    let laid = placed(&chart());
    let [root, two, three, four, five] = [0, 1, 2, 3, 4].map(|i| laid[i].rect);
    assert_eq!(root, chart()[0].rect, "the root stays");
    // One row under the root, top-aligned, in the order of the left edges they had, not apart.
    assert!(two.y0 > root.y1 && two.y0 == three.y0 && two.y0 == four.y0);
    assert!(three.x1 < two.x0 && two.x1 < four.x0, "3, 2, 4 from left to right");
    // The row is centred under the root, and the grandchild is a row lower, centred under 2.
    assert!(((three.x0 + four.x1) / 2.0 - root.center().x).abs() < 1e-6);
    assert!(five.y0 > three.y1 && (five.center().x - two.center().x).abs() < 1e-6);
    // Laying the result out again moves nothing.
    assert!(mind_layout_down(&laid).iter().all(|(id, p)| laid.iter().any(|b| b.id == *id && (b.rect.origin() - *p).hypot() < 1e-6)));
}

#[test]
fn a_node_added_just_right_of_its_sibling_stays_next_to_it_however_wide() {
    let mut laid = placed(&chart());
    let three = laid[2].rect;
    // A new child of the root, 400 wide, whose left edge is just past 3's right edge.
    laid.push(node(6, Some(0), Rect::from_origin_size(Point::new(three.x1 + 1.0, three.y0), (400.0, 24.0))));
    let again = placed(&laid);
    let (three, new, two) = (again[2].rect, again[5].rect, again[1].rect);
    assert!(three.x1 < new.x0 && new.x1 < two.x0, "between 3 and 2, though its middle was past 2's");
}
