//! Repeats inside repeats stop multiplying past a cap, so a file can't make a render endless.

use crate::{MAX_REPEAT_LOAD, Node, NodeId, NodeKind, Repeat, RepeatKind, each_repeat};

fn group(count: u32) -> Node {
    let mut n = Node::new(NodeId(1), NodeKind::Group, "G", 10.0, 10.0);
    n.repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count, offset: 0.0 }));
    n
}

/// How many times the innermost of `levels` groups repeating `count` times draws its layers.
fn drawn(g: &Node, levels: usize) -> u64 {
    if levels == 0 {
        return 1;
    }
    let mut total = 0;
    each_repeat(g, |_| total += drawn(g, levels - 1));
    total
}

#[test]
fn nested_repeats_multiply_up_to_the_cap() {
    assert_eq!(drawn(&group(10), 3), 1000);
    let huge = drawn(&group(Repeat::MAX_COUNT), 5);
    assert!(huge <= MAX_REPEAT_LOAD, "{huge}");
    assert!(huge >= u64::from(Repeat::MAX_COUNT), "the outer repeats still draw");
    // A repeat elsewhere starts from no load again.
    assert_eq!(drawn(&group(10), 3), 1000);
}

#[test]
fn a_radial_repeat_turns_copies_around_the_circle() {
    let rep = Repeat { kind: RepeatKind::Radial, count: 4, offset: 30.0 };
    // The box's centre goes round the circle's centre, 30 below it.
    let at: Vec<_> = rep.copies(10.0, 10.0).map(|t| t * figcraft_geom::Point::new(5.0, 5.0)).collect();
    let centre = figcraft_geom::Point::new(5.0, 35.0);
    assert!(at.iter().all(|p| ((*p - centre).hypot() - 30.0).abs() < 1e-9), "{at:?}");
    assert!((at[2] - figcraft_geom::Point::new(5.0, 65.0)).hypot() < 1e-9, "half way round is across the circle: {at:?}");
}
