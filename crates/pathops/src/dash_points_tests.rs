//! Points' own caps and joins on dashed strokes: a dash running through a point with a join of its
//! own draws that join there, and a dash at the start or end of an open line takes the cap of the
//! point there. The dashes themselves, and every point without a style, stay as they were.

use figcraft_doc::{Segment, StrokeAlign, StrokeCap, StrokeJoin, StrokeProps, VectorNetwork, Vertex};
use figcraft_geom::Point;
use figcraft_geom::kurbo::{BezPath, Shape};

use crate::{stroke_center, stroke_outline_of};

/// An L from (0, 0) right to (60, 0), then down to (60, 60): 120 long, so a `20, 10` pattern fits
/// it four times and dashes 50 to 70 run through the corner, 110 to 120 end at (60, 60).
fn ell() -> BezPath {
    let mut p = BezPath::new();
    p.move_to((0.0, 0.0));
    p.line_to((60.0, 0.0));
    p.line_to((60.0, 60.0));
    p
}

/// The L as a network: a round join on the corner, a square cap on the end, the start unset.
fn styled_ell() -> VectorNetwork {
    VectorNetwork {
        vertices: vec![
            Vertex::new(0.0, 0.0),
            Vertex { join: Some(StrokeJoin::Round), ..Vertex::new(60.0, 0.0) },
            Vertex { cap: Some(StrokeCap::Square), ..Vertex::new(60.0, 60.0) },
        ],
        segments: vec![Segment::line(0, 1), Segment::line(1, 2)],
        ..Default::default()
    }
}

fn solid() -> StrokeProps {
    StrokeProps { weight: 10.0, align: StrokeAlign::Center, join: StrokeJoin::Miter, ..Default::default() }
}

fn dashed(dashes: &[f64]) -> StrokeProps {
    StrokeProps { dashes: dashes.to_vec(), ..solid() }
}

/// Whether `a` and `b` cover the same points of `[x0, x1] × [y0, y1]` (non-zero).
fn same_in(a: &BezPath, b: &BezPath, (x0, x1): (f64, f64), (y0, y1): (f64, f64)) -> Result<(), Point> {
    let step = 0.37;
    let mut y = y0;
    while y <= y1 {
        let mut x = x0;
        while x <= x1 {
            let p = Point::new(x, y);
            if (a.winding(p) != 0) != (b.winding(p) != 0) {
                return Err(p);
            }
            x += step;
        }
        y += step;
    }
    Ok(())
}

fn covers(s: &BezPath, x: f64, y: f64) -> bool {
    s.winding(Point::new(x, y)) != 0
}

#[test]
fn a_dash_through_a_point_takes_its_join_and_an_end_dash_its_cap_as_the_solid_stroke_does() {
    let net = styled_ell();
    let dashed_out = stroke_outline_of(&ell(), &dashed(&[20.0, 10.0]), false, Some(&net));
    let solid_out = stroke_outline_of(&ell(), &solid(), false, Some(&net));
    // Around the corner, the dash from 50 to 70 is drawn like the solid stroke: a round join.
    same_in(&dashed_out, &solid_out, (52.0, 68.0), (-8.0, 8.0)).unwrap_or_else(|p| panic!("the corner differs at {p:?}"));
    // Around the end, the last dash takes the point's square cap, as the solid stroke does.
    same_in(&dashed_out, &solid_out, (52.0, 68.0), (52.0, 68.0)).unwrap_or_else(|p| panic!("the end differs at {p:?}"));
    // The layer alone would draw a miter there and leave the end butt.
    let layer = stroke_center(&ell(), 10.0, &dashed(&[20.0, 10.0]));
    assert!(covers(&layer, 64.5, -4.5) && !covers(&dashed_out, 64.5, -4.5), "the point's round join replaces the layer's miter");
    assert!(!covers(&layer, 60.0, 63.0) && covers(&dashed_out, 60.0, 63.0), "the point's square cap is drawn at the end");
    // The gaps stay gaps.
    assert!(!covers(&dashed_out, 45.0, 0.0) && !covers(&dashed_out, 60.0, 15.0), "the dashes are where they were");
}

#[test]
fn points_without_a_style_draw_their_dashes_as_before() {
    let net = styled_ell();
    let props = dashed(&[20.0, 10.0]);
    let styled = stroke_outline_of(&ell(), &props, false, Some(&net));
    let before = stroke_center(&ell(), 10.0, &props);
    // From the unset start up to the dash before the corner, and along the second leg between the
    // corner's dash and the last one.
    same_in(&styled, &before, (-8.0, 48.0), (-8.0, 8.0)).unwrap_or_else(|p| panic!("the first leg differs at {p:?}"));
    same_in(&styled, &before, (52.0, 68.0), (12.0, 48.0)).unwrap_or_else(|p| panic!("the second leg differs at {p:?}"));
    // A network without styles strokes exactly as before.
    let plain = VectorNetwork { vertices: styled_ell().vertices.iter().map(|v| Vertex::new(v.x, v.y)).collect(), ..styled_ell() };
    assert_eq!(stroke_outline_of(&ell(), &props, false, Some(&plain)), stroke_center(&ell(), 10.0, &props));
}

#[test]
fn the_dash_cap_keeps_the_ends_between_and_a_point_cap_wins_at_its_end() {
    let net = styled_ell();
    let props = StrokeProps { dash_cap: Some(StrokeCap::Round), ..dashed(&[20.0, 10.0]) };
    let s = stroke_outline_of(&ell(), &props, false, Some(&net));
    // The dash from 80 to 100 starts at (60, 20): a round dash end.
    assert!(covers(&s, 60.0, 16.0) && !covers(&s, 64.5, 16.5), "a dash end in between is round");
    // The last dash ends at the point with its own square cap: its corner is filled.
    assert!(covers(&s, 64.5, 64.5), "the end takes the point's square cap");
    // The unset start keeps the dash cap.
    assert!(covers(&s, -4.0, 0.0) && !covers(&s, -4.5, -4.5), "the unset start is round");
    // Where the corner's dash is cut for the join, it isn't capped.
    let solid_round = stroke_outline_of(&ell(), &StrokeProps { dash_cap: Some(StrokeCap::Round), ..solid() }, false, Some(&net));
    same_in(&s, &solid_round, (52.0, 68.0), (-8.0, 8.0)).unwrap_or_else(|p| panic!("the corner differs at {p:?}"));
}

#[test]
fn custom_patterns_and_closed_paths_take_point_joins_too() {
    let square = || figcraft_geom::Rect::new(0.0, 0.0, 60.0, 60.0).to_path(0.1);
    let mut net = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(60.0, 0.0), Point::new(60.0, 60.0), Point::new(0.0, 60.0)], true);
    if let Some(v) = net.vertices.get_mut(1) {
        v.join = Some(StrokeJoin::Round);
    }
    let solid_out = stroke_outline_of(&square(), &solid(), true, Some(&net));
    // Dash and a custom pattern, each with a dash through (60, 0): 50 to 65, and 10 to 62.
    for dashes in [vec![15.0, 10.0], vec![5.0, 5.0, 52.0, 3.0]] {
        let s = stroke_outline_of(&square(), &dashed(&dashes), true, Some(&net));
        let layer = stroke_center(&square(), 10.0, &dashed(&dashes));
        same_in(&s, &solid_out, (55.5, 68.0), (-8.0, 1.5)).unwrap_or_else(|p| panic!("{dashes:?}: the corner differs at {p:?}"));
        assert!(covers(&layer, 64.5, -4.5) && !covers(&s, 64.5, -4.5), "{dashes:?}: the point's join replaces the layer's");
    }
    // One dash all the way round, cut at the point: the round join there and the layer's miter on
    // the other corners, the start included.
    let s = stroke_outline_of(&square(), &dashed(&[1000.0, 10.0]), true, Some(&net));
    same_in(&s, &solid_out, (-8.0, 68.0), (-8.0, 68.0)).unwrap_or_else(|p| panic!("the whole loop differs at {p:?}"));
    assert!(covers(&s, -4.5, -4.5) && !covers(&s, 64.5, -4.5));
}

#[test]
fn a_dash_ending_at_a_point_with_a_join_keeps_its_dash_cap() {
    // `20, 10` from 0 on the closed square: a gap ends at 60, at (60, 0), and the next dash starts
    // there going down; none runs through.
    let square = figcraft_geom::Rect::new(0.0, 0.0, 60.0, 60.0).to_path(0.1);
    let mut net = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(60.0, 0.0), Point::new(60.0, 60.0), Point::new(0.0, 60.0)], true);
    if let Some(v) = net.vertices.get_mut(1) {
        v.join = Some(StrokeJoin::Round);
    }
    let props = StrokeProps { dash_cap: Some(StrokeCap::Square), ..dashed(&[20.0, 10.0]) };
    let s = stroke_outline_of(&square, &props, true, Some(&net));
    assert!(covers(&s, 64.5, -4.5) && covers(&s, 60.0, -3.0), "the dash starting there is square capped");
    // Nothing runs through the point, so its join isn't drawn: the stroke is the one without it.
    let before = stroke_center(&square, 10.0, &props);
    same_in(&s, &before, (-8.0, 68.0), (-8.0, 68.0)).unwrap_or_else(|p| panic!("the stroke differs at {p:?}"));
}

#[test]
fn junk_dashes_with_point_styles_do_not_panic() {
    let net = styled_ell();
    for dashes in [vec![f64::NAN, -1.0], vec![0.0, 1e-9], vec![1e-300, 1e300], vec![0.0, 5.0]] {
        for dash_cap in [None, Some(StrokeCap::Round), Some(StrokeCap::Square)] {
            let props = StrokeProps { dash_cap, ..dashed(&dashes) };
            let s = stroke_outline_of(&ell(), &props, false, Some(&net));
            assert!(s.elements().iter().all(|e| e.end_point().is_none_or(|p| p.x.is_finite() && p.y.is_finite())), "{dashes:?}");
        }
    }
}

/// Lines `a` and `b` (each a list of points) as one network, with `style` setting points' own caps
/// and joins by index.
fn lines(a: &[(f64, f64)], b: &[(f64, f64)], style: impl Fn(usize, &mut Vertex)) -> VectorNetwork {
    let mut net = VectorNetwork::default();
    for line in [a, b] {
        let first = net.vertices.len();
        net.vertices.extend(line.iter().map(|&(x, y)| Vertex::new(x, y)));
        net.segments.extend((first..first + line.len() - 1).map(|i| Segment::line(i, i + 1)));
    }
    for (i, v) in net.vertices.iter_mut().enumerate() {
        style(i, v);
    }
    net
}

#[test]
fn a_point_on_top_of_another_keeps_its_own_cap() {
    // A from (0, 0) right to (50, 0), B from there down to (50, 50): two lines, two points at
    // (50, 0). The layer's ends are square; the point given a round cap is the only round end.
    let props = StrokeProps { cap_start: StrokeCap::Square, cap_end: StrokeCap::Square, ..dashed(&[10.0, 10.0]) };
    for round in [1, 2] {
        let net = lines(&[(0.0, 0.0), (50.0, 0.0)], &[(50.0, 0.0), (50.0, 50.0)], |i, v| {
            if i == round {
                v.cap = Some(StrokeCap::Round);
            }
        });
        let s = stroke_outline_of(&net.stroke_path(), &props, false, Some(&net));
        // Up and right of (50, 0) only a square end reaches: A's end going right, B's start going
        // down. One of them stays square, whichever point is round.
        assert!(covers(&s, 54.5, -4.5), "point {round}: the other end at (50, 0) keeps the layer's square cap");
    }
}

#[test]
fn a_point_on_top_of_another_keeps_its_own_join() {
    // A: (0, 0) to (55, 0) to (55, 55), a round join at its corner, which a gap of `20, 10` covers.
    // B: (55, -30) to (55, 0) to (125, 0), its corner on A's and in a dash, without a join of its
    // own: it keeps the layer's miter, and A's join isn't drawn there.
    let net = lines(&[(0.0, 0.0), (55.0, 0.0), (55.0, 55.0)], &[(55.0, -30.0), (55.0, 0.0), (125.0, 0.0)], |i, v| {
        if i == 1 {
            v.join = Some(StrokeJoin::Round);
        }
    });
    let props = dashed(&[20.0, 10.0]);
    let s = stroke_outline_of(&net.stroke_path(), &props, false, Some(&net));
    assert!(covers(&s, 51.0, 4.0), "B's corner is mitred");
    let plain = VectorNetwork { vertices: net.vertices.iter().map(|v| Vertex::new(v.x, v.y)).collect(), ..net.clone() };
    same_in(&s, &stroke_center(&plain.stroke_path(), 10.0, &props), (40.0, 70.0), (-15.0, 15.0))
        .unwrap_or_else(|p| panic!("the stroke differs from the one without A's join at {p:?}"));
}

#[test]
fn a_join_reaches_no_further_than_a_short_dash_through_it() {
    // The L, 20 wide, a round join on its corner. `20, 40, 10.3, 49.7` fits it once: dashes 0 to
    // 10, 50 to 60.3 (through the corner, 0.3 past it) and 110 to 120.
    let net = VectorNetwork { vertices: styled_ell().vertices.iter().map(|v| Vertex { cap: None, ..*v }).collect(), ..styled_ell() };
    let props = StrokeProps { weight: 20.0, ..dashed(&[20.0, 40.0, 10.3, 49.7]) };
    let s = stroke_outline_of(&ell(), &props, false, Some(&net));
    assert!(covers(&s, 65.0, 0.2), "the dash reaches 0.3 down the second leg");
    assert!(!covers(&s, 65.0, 0.6), "the join doesn't paint into the gap after the dash");
    assert!(covers(&s, 67.0, -7.0) && !covers(&s, 69.0, -9.0), "the corner is round");
}

#[test]
fn overlapping_subpaths_keep_their_own_points_styles() {
    // A: a closed triangle, its corner at (0, 0) round. B: a line laid over A's bottom edge from
    // (0, 0) to (50, 0), a square cap on its own start. The stroke draws B first, then A, and
    // `20, 10` runs a dash on A through its start. Each draws as it does alone: B's start
    // square, A's corner round.
    let a = [(0.0, 0.0), (50.0, 0.0), (25.0, 30.0)];
    let b = [(0.0, 0.0), (50.0, 0.0)];
    let triangle = |first: usize| -> (Vec<Vertex>, Vec<Segment>) {
        let vertices = a.iter().enumerate().map(|(i, &(x, y))| Vertex { join: (i == 0).then_some(StrokeJoin::Round), ..Vertex::new(x, y) }).collect();
        (vertices, (0..3).map(|i| Segment::line(first + i, first + (i + 1) % 3)).collect())
    };
    let line = |first: usize| -> (Vec<Vertex>, Vec<Segment>) {
        let vertices = b.iter().enumerate().map(|(i, &(x, y))| Vertex { cap: (i == 0).then_some(StrokeCap::Square), ..Vertex::new(x, y) }).collect();
        (vertices, vec![Segment::line(first, first + 1)])
    };
    let network = |parts: &[(Vec<Vertex>, Vec<Segment>)]| VectorNetwork {
        vertices: parts.iter().flat_map(|p| p.0.iter().copied()).collect(),
        segments: parts.iter().flat_map(|p| p.1.iter().copied()).collect(),
        ..Default::default()
    };
    let both = network(&[triangle(0), line(3)]);
    let (tri, ln) = (network(&[triangle(0)]), network(&[line(0)]));
    let props = dashed(&[20.0, 10.0]);
    let stroke = |net: &VectorNetwork| stroke_outline_of(&net.stroke_path(), &props, false, Some(net));
    let (s, ta, lb) = (stroke(&both), stroke(&tri), stroke(&ln));
    let (mut y, step) = (-10.0, 0.37);
    while y <= 40.0 {
        let mut x = -10.0;
        while x <= 60.0 {
            let alone = covers(&ta, x, y) || covers(&lb, x, y);
            assert_eq!(covers(&s, x, y), alone, "at ({x}, {y}) the stroke isn't each subpath's own");
            x += step;
        }
        y += step;
    }
    assert!(covers(&s, -4.5, -4.5), "B's square start");
}

#[test]
fn a_join_stays_on_a_short_segment_before_the_next_corner() {
    // Right to (50, 0), a round join there, down 0.5, then right again at an unstyled corner, 20
    // wide. `2, 39, 12.5, 47` puts a dash from 40 to 52.5 along it: through the round corner and
    // 2 past the next, the rest of the second leg in a gap.
    let net = VectorNetwork {
        vertices: vec![
            Vertex::new(0.0, 0.0),
            Vertex { join: Some(StrokeJoin::Round), ..Vertex::new(50.0, 0.0) },
            Vertex::new(50.0, 0.5),
            Vertex::new(100.0, 0.5),
        ],
        segments: vec![Segment::line(0, 1), Segment::line(1, 2), Segment::line(2, 3)],
        ..Default::default()
    };
    let props = StrokeProps { weight: 20.0, ..dashed(&[2.0, 39.0, 12.5, 47.0]) };
    let s = stroke_outline_of(&net.stroke_path(), &props, false, Some(&net));
    assert!(covers(&s, 51.0, 0.8), "the dash goes on 2 past the second corner");
    assert!(!covers(&s, 56.0, 0.8), "the round join doesn't reach down past the short segment");
    assert!(covers(&s, 57.0, -7.0) && !covers(&s, 58.0, -8.0), "the first corner is round");
}

#[test]
fn a_join_on_a_point_added_mid_line_keeps_the_layers_end_arrow() {
    // A line from (0, 0) to (100, 0) split at (50, 50): the new point comes after both ends, as a
    // split adds it. Its round join breaks the stroke there, but the layer's end arrow stays at
    // (100, 0), drawn as without the join.
    let net = |join: Option<StrokeJoin>| VectorNetwork {
        vertices: vec![Vertex::new(0.0, 0.0), Vertex::new(100.0, 0.0), Vertex { join, ..Vertex::new(50.0, 50.0) }],
        segments: vec![Segment::line(0, 2), Segment::line(2, 1)],
        ..Default::default()
    };
    let (joined, plain) = (net(Some(StrokeJoin::Round)), net(None));
    for dashes in [vec![10.0, 10.0], vec![]] {
        let props = StrokeProps { weight: 4.0, cap_end: StrokeCap::TriangleArrow, ..dashed(&dashes) };
        let with = stroke_outline_of(&joined.stroke_path(), &props, false, Some(&joined));
        let without = stroke_outline_of(&plain.stroke_path(), &props, false, Some(&plain));
        // 10 back from the tip and 4 to the side: inside the arrowhead, off the 4 wide line.
        assert!(covers(&without, 95.8, 9.9), "{dashes:?}: the arrowhead is drawn without the join");
        same_in(&with, &without, (80.0, 115.0), (-15.0, 20.0)).unwrap_or_else(|p| panic!("{dashes:?}: the end arrow differs at {p:?}"));
    }
}

#[test]
fn a_pattern_too_dense_to_dash_keeps_the_dash_cap_at_unset_ends() {
    // `0.001, 0.001` makes far more dashes than a stroke draws (about 120,000 on the L): it draws
    // solid. Its unset ends keep the square Dash cap, with or without the corner's round join.
    let net = VectorNetwork { vertices: styled_ell().vertices.iter().map(|v| Vertex { cap: None, ..*v }).collect(), ..styled_ell() };
    let plain = VectorNetwork { vertices: net.vertices.iter().map(|v| Vertex::new(v.x, v.y)).collect(), ..net.clone() };
    let props = StrokeProps { dash_cap: Some(StrokeCap::Square), ..dashed(&[0.001, 0.001]) };
    let styled = stroke_outline_of(&ell(), &props, false, Some(&net));
    let before = stroke_outline_of(&ell(), &props, false, Some(&plain));
    assert!(covers(&before, -3.0, 0.0) && covers(&before, 60.0, 63.0), "without the join both ends are square");
    same_in(&styled, &before, (-8.0, 8.0), (-8.0, 8.0)).unwrap_or_else(|p| panic!("the start differs at {p:?}"));
    same_in(&styled, &before, (52.0, 68.0), (52.0, 68.0)).unwrap_or_else(|p| panic!("the end differs at {p:?}"));
    assert!(covers(&before, 64.5, -4.5) && !covers(&styled, 64.5, -4.5), "the corner's own round join still replaces the miter");
}
