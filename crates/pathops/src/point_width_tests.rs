//! Points' own caps and joins on variable-width strokes: each scaled to the width at its point.

use figcraft_doc::{StrokeAlign, StrokeCap, StrokeJoin, StrokeProps, VectorNetwork, WidthPoint, WidthProfile};
use figcraft_geom::kurbo::{BezPath, Point, Shape};

use crate::{stroke_outline, stroke_outline_of};

/// A path through `pts` as a vector network.
fn net(pts: &[(f64, f64)], closed: bool) -> VectorNetwork {
    let pts: Vec<Point> = pts.iter().map(|&(x, y)| Point::new(x, y)).collect();
    VectorNetwork::from_points(&pts, closed)
}

/// Weight 10, square-cornered by default (miter joins, no caps), width from `profile`.
fn props(profile: WidthProfile) -> StrokeProps {
    StrokeProps {
        weight: 10.0,
        align: StrokeAlign::Center,
        join: StrokeJoin::Miter,
        cap_start: StrokeCap::None,
        cap_end: StrokeCap::None,
        width_profile: Some(profile),
        ..Default::default()
    }
}

fn covers(p: &BezPath, x: f64, y: f64) -> bool {
    p.winding(Point::new(x, y)) != 0
}

/// The points of a grid over `x0..x1` by `y0..y1`, half a unit apart (off the round numbers, so
/// none lies on an edge of the path).
fn grid(x0: f64, y0: f64, x1: f64, y1: f64) -> impl Iterator<Item = (f64, f64)> {
    let (nx, ny) = (((x1 - x0) / 0.5) as usize, ((y1 - y0) / 0.5) as usize);
    (0..=nx).flat_map(move |i| (0..=ny).map(move |j| (x0 + i as f64 * 0.5 + 0.13, y0 + j as f64 * 0.5 + 0.17)))
}

#[test]
fn an_open_path_takes_its_points_round_and_square_settings_scaled_to_the_width() {
    // Right, then down (y down): the corner at (100, 0) turns clockwise, its outer side up and right.
    let mut n = net(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)], false);
    n.vertices[0].cap = Some(StrokeCap::Round);
    n.vertices[1].join = Some(StrokeJoin::Round);
    n.vertices[2].cap = Some(StrokeCap::Square);
    let mut plain = n.clone();
    for v in &mut plain.vertices {
        (v.cap, v.join) = (None, None);
    }
    let path = n.stroke_path();
    // 20 wide at the start, 15 at the corner (halfway along), 10 at the end.
    let p = props(WidthProfile::new([(0.0, 2.0), (1.0, 1.0)]));
    let styled = stroke_outline_of(&path, &p, false, Some(&n));
    let base = stroke_outline_of(&path, &p, false, Some(&plain));
    assert_eq!(base, stroke_outline(&path, &p, false), "without point styles the stroke is the layer's");
    // The expected outline: the layer's, with a half disc of radius 10 before the start, a quarter
    // disc of radius 7.5 instead of the miter at the corner and a 10 × 5 square past the end.
    let (r0, rc, r1) = (10.0, 7.5, 5.0);
    let expected = |x: f64, y: f64| -> (bool, f64) {
        let d = Point::new(x, y).distance(Point::ZERO);
        let dc = Point::new(x, y).distance(Point::new(100.0, 0.0));
        if x < 0.0 {
            (d < r0, (d - r0).abs().min(-x))
        } else if x > 100.0 && y < 0.0 {
            (dc < rc, (dc - rc).abs().min(x - 100.0).min(-y))
        } else if y > 100.0 {
            ((x - 100.0).abs() < r1 && y < 100.0 + r1, ((x - 100.0).abs() - r1).abs().min((y - 100.0 - r1).abs()).min(y - 100.0))
        } else {
            (covers(&base, x, y), f64::INFINITY)
        }
    };
    let mut checked = 0;
    for (x, y) in grid(-15.0, -15.0, 115.0, 115.0) {
        let (inside, edge) = expected(x, y);
        if edge < 0.3 {
            continue;
        }
        assert_eq!(covers(&styled, x, y), inside, "at ({x}, {y})");
        checked += 1;
    }
    assert!(checked > 10_000, "{checked}");
    // The per-point settings changed what the layer alone draws.
    assert!(covers(&styled, -8.0, 0.0) && !covers(&base, -8.0, 0.0), "a round start");
    assert!(covers(&base, 107.0, -7.0) && !covers(&styled, 107.0, -7.0), "a round corner, not a miter");
    assert!(covers(&styled, 104.0, 104.0) && !covers(&base, 104.0, 104.0), "a square end");
}

#[test]
fn a_closed_path_turns_with_its_first_points_join() {
    let mut n = net(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)], true);
    n.vertices[0].join = Some(StrokeJoin::Bevel);
    let path = n.stroke_path();
    let p = props(WidthProfile::uniform());
    let s = stroke_outline_of(&path, &p, true, Some(&n));
    // The corner where the path starts and ends is bevelled, the others keep their miters.
    assert!(!covers(&s, -4.5, -4.5) && covers(&s, -1.0, -1.0), "bevelled at the start");
    assert!(covers(&s, 104.5, -4.5) && covers(&s, 104.5, 104.5) && covers(&s, -4.5, 104.5), "mitred elsewhere");
}

#[test]
fn a_one_sided_end_takes_its_points_cap_around_the_middle_of_the_end() {
    let mut n = net(&[(0.0, 0.0), (100.0, 0.0)], false);
    n.vertices[1].cap = Some(StrokeCap::Square);
    let path = n.stroke_path();
    // All on the right: 0 to the left, 10 to the right.
    let p = props(WidthProfile { points: vec![WidthPoint::from_sides(0.0, 0.0, 2.0), WidthPoint::from_sides(1.0, 0.0, 2.0)] }.sanitized());
    let s = stroke_outline_of(&path, &p, false, Some(&n));
    assert!(covers(&s, 104.0, 5.0) && covers(&s, 104.0, 9.0) && !covers(&s, 104.0, -1.0), "square around the middle of the end");
    assert!(!covers(&s, -1.0, 5.0), "the start keeps the layer's cap");
    assert!(!covers(&stroke_outline(&path, &p, false), 104.0, 5.0));
}

#[test]
fn layer_styled_points_and_widths_stay_as_they_were() {
    // Joins equal to the layer's change nothing, and the width keeps following the profile.
    let mut n = net(&[(0.0, 0.0), (50.0, 30.0), (100.0, 0.0)], false);
    n.vertices[1].join = Some(StrokeJoin::Miter);
    let path = n.stroke_path();
    let p = props(WidthProfile::new([(0.0, 0.5), (1.0, 3.0)]));
    assert_eq!(stroke_outline_of(&path, &p, false, Some(&n)), stroke_outline(&path, &p, false));
    // A cap of its own at the start leaves the width along the path alone: the end is as wide.
    n.vertices[0].cap = Some(StrokeCap::Round);
    let s = stroke_outline_of(&path, &p, false, Some(&n));
    let plain = stroke_outline(&path, &p, false);
    let near_end = |o: &BezPath| (0..60).filter(|k| covers(o, 98.0, -16.0 + *k as f64 * 0.5)).count();
    assert_eq!(near_end(&s), near_end(&plain));
    assert!(s.bounding_box().x0 < plain.bounding_box().x0, "the round start reaches back");
}

#[test]
fn two_points_at_one_place_keep_their_own_joins() {
    // The path turns sharply at (0, 0) twice, through two points: first east then back up-left
    // (its corner points east), later south then up-right (its corner points south).
    let n = net(&[(-100.0, 0.0), (0.0, 0.0), (-100.0, -60.0), (0.0, -100.0), (0.0, 0.0), (60.0, -100.0)], false);
    let mut later = n.clone();
    later.vertices[4].join = Some(StrokeJoin::Round);
    let mut earlier = n.clone();
    earlier.vertices[1].join = Some(StrokeJoin::Round);
    let path = n.stroke_path();
    let p = props(WidthProfile::uniform());
    let (east, south) = ((9.64, 2.67), (-2.67, 9.64));
    let draws = |net: &VectorNetwork| {
        let s = stroke_outline_of(&path, &p, false, Some(net));
        (covers(&s, east.0, east.1), covers(&s, south.0, south.1))
    };
    assert_eq!(draws(&n), (true, true), "both mitred by the layer");
    assert_eq!(draws(&later), (true, false), "only the later point is round");
    assert_eq!(draws(&earlier), (false, true), "only the earlier point is round");
}

#[test]
fn a_one_sided_corner_turns_with_its_points_join_at_that_sides_width() {
    // Right, then down: the outer corner is on the left (-y) side, 15 wide; the right side is 5.
    let mut n = net(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0)], false);
    let plain = n.clone();
    let path = n.stroke_path();
    let p = props(WidthProfile { points: vec![WidthPoint::from_sides(0.0, 3.0, 1.0), WidthPoint::from_sides(1.0, 3.0, 1.0)] }.sanitized());
    let base = stroke_outline_of(&path, &p, false, Some(&plain));
    // Points beside the outer corner, then everywhere else.
    let outer = |x: f64, y: f64| x > 100.0 && y < 0.0;
    for (join, inside) in [
        // A quarter disc of radius 15: wider than the right side (5) or the mean (10).
        (StrokeJoin::Round, &(|x: f64, y: f64| Point::new(x, y).distance(Point::new(100.0, 0.0)) < 15.0) as &dyn Fn(f64, f64) -> bool),
        // Cut from (100, -15) to (115, 0).
        (StrokeJoin::Bevel, &|x: f64, y: f64| (x - 100.0) - y < 15.0),
    ] {
        n.vertices[1].join = Some(join);
        let s = stroke_outline_of(&path, &p, false, Some(&n));
        let mut checked = 0;
        for (x, y) in grid(-10.0, -25.0, 125.0, 110.0) {
            if outer(x, y) {
                if x - 100.0 > 0.3 && -y > 0.3 && x < 114.7 && y > -14.7 {
                    let r = Point::new(x, y).distance(Point::new(100.0, 0.0));
                    let edge = if join == StrokeJoin::Round { (r - 15.0).abs() } else { ((x - 100.0) - y - 15.0).abs() / std::f64::consts::SQRT_2 };
                    if edge > 0.3 {
                        assert_eq!(covers(&s, x, y), inside(x, y), "{join:?} at ({x}, {y})");
                        checked += 1;
                    }
                } else if x >= 115.3 || y <= -15.3 {
                    assert!(!covers(&s, x, y), "{join:?} at ({x}, {y})");
                }
            } else {
                assert_eq!(covers(&s, x, y), covers(&base, x, y), "{join:?} unchanged at ({x}, {y})");
            }
        }
        assert!(checked > 300, "{checked}");
        assert!(covers(&s, 106.0, -6.0) && !covers(&s, 113.0, -13.0), "{join:?} cuts the 15 × 15 miter");
        // Past the mean width (10): the outer side's 15 sets the corner.
        assert_eq!(covers(&s, 112.0, -6.0), join == StrokeJoin::Round);
        assert!(covers(&base, 113.0, -13.0), "the layer mitres it");
    }
}

#[test]
fn a_styled_path_past_the_sample_budget_is_refused_before_flattening_it_all() {
    use crate::width::{StyledRun, run_line, variable_outline_runs};
    // One big curve flattens to far more than 8 samples: refused while flattening.
    let mut curve = BezPath::new();
    curve.move_to((0.0, 0.0));
    curve.curve_to((0.0, 1_000.0), (1_000.0, 1_000.0), (1_000.0, 0.0));
    let joins = [None, Some(StrokeJoin::Round)];
    assert!(run_line(&curve, &joins, &mut 8).is_none());
    assert!(run_line(&curve, &joins, &mut 40_000).is_some());
    // More elements than the budget: refused up front.
    let mut long = BezPath::new();
    long.move_to((0.0, 0.0));
    for i in 1..=50 {
        long.line_to((i as f64, (i % 2) as f64));
    }
    assert!(run_line(&long, &[Some(StrokeJoin::Bevel); 51], &mut 10).is_none());
    // The budget is shared: runs that fit one by one are refused once together they don't.
    let mut left = 80;
    assert!(run_line(&long, &[None; 51], &mut left).is_some_and(|l| l.is_some()));
    assert!(run_line(&long, &[None; 51], &mut left).is_none(), "{left} left");
    // Also by samples that are dropped: runs of one repeated point, none drawn, but flattened.
    let mut dot = BezPath::new();
    dot.move_to((5.0, 5.0));
    for _ in 0..25_000 {
        dot.line_to((5.0, 5.0));
    }
    let run = || StyledRun { path: &dot, caps: [StrokeCap::None; 2], joins: vec![None; 25_001] };
    let p = props(WidthProfile::uniform());
    assert!(variable_outline_runs(&[run()], 10.0, &p, &WidthProfile::uniform()).is_some(), "one fits");
    assert!(variable_outline_runs(&[run(), run()], 10.0, &p, &WidthProfile::uniform()).is_none(), "two don't");
    // A styled run longer than the stroke's budget gives no outline (the caller strokes it
    // uniformly), as without point styles.
    let mut huge = BezPath::new();
    huge.move_to((0.0, 0.0));
    for i in 1..=40_001 {
        huge.line_to((i as f64, (i % 2) as f64));
    }
    let run = StyledRun { path: &huge, caps: [StrokeCap::None; 2], joins: vec![Some(StrokeJoin::Round); 40_002] };
    assert!(variable_outline_runs(&[run], 10.0, &props(WidthProfile::uniform()), &WidthProfile::uniform()).is_none());
}

#[test]
fn a_points_own_arrowhead_follows_the_width_at_its_end() {
    // All on the right (+y), twice the weight: 20 wide from y = 0 to 20, its middle at y = 10.
    let mut n = net(&[(0.0, 0.0), (100.0, 0.0)], false);
    n.vertices[1].cap = Some(StrokeCap::TriangleArrow);
    let path = n.stroke_path();
    let p = props(WidthProfile { points: vec![WidthPoint::from_sides(0.0, 0.0, 4.0), WidthPoint::from_sides(1.0, 0.0, 4.0)] }.sanitized());
    let b = stroke_outline_of(&path, &p, false, Some(&n)).bounding_box();
    // A head for a 20-wide stroke: 60 long, 72 across around the middle, its tip 10 past the end.
    assert!((b.y0 + 26.0).abs() < 0.5 && (b.y1 - 46.0).abs() < 0.5 && (b.x1 - 110.0).abs() < 0.5, "{b:?}");
    // The layer's arrowhead stays as it was without point styles, also beside a point's own join.
    let layer = StrokeProps { cap_end: StrokeCap::TriangleArrow, ..p.clone() };
    let mut bent = net(&[(0.0, 0.0), (50.0, 0.0), (100.0, 0.0)], false);
    bent.vertices[1].join = Some(StrokeJoin::Round);
    let plain = stroke_outline(&bent.stroke_path(), &layer, false).bounding_box();
    let styled = stroke_outline_of(&bent.stroke_path(), &layer, false, Some(&bent)).bounding_box();
    assert!((plain.y0 + 18.0).abs() < 0.5 && (styled.y0 - plain.y0).abs() < 1e-9 && (styled.x1 - plain.x1).abs() < 1e-9, "{plain:?} {styled:?}");
}

#[test]
fn an_open_line_beside_a_filled_loop_ends_at_its_points_own_arrow() {
    // A filled square and, apart from it, an open line from (200, 0) to (300, 0).
    let mut n = net(&[(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)], true);
    n.vertices.push(figcraft_doc::Vertex::new(200.0, 0.0));
    n.vertices.push(figcraft_doc::Vertex::new(300.0, 0.0));
    n.segments.push(figcraft_doc::Segment::line(4, 5));
    let plain = n.clone();
    n.vertices[5].cap = Some(StrokeCap::TriangleArrow);
    let path = n.stroke_path();
    // Beside the arrowhead's base, off the 10 wide band.
    let beside = (280.0, 12.0);
    let widths = [props(WidthProfile::new([(0.0, 1.0), (1.0, 1.0)])), StrokeProps { width_profile: None, ..props(WidthProfile::uniform()) }];
    for (base, align) in widths.iter().flat_map(|p| [StrokeAlign::Center, StrokeAlign::Inside, StrokeAlign::Outside].map(|a| (p, a))) {
        let p = StrokeProps { align, ..base.clone() };
        // Filled as the renderer fills it: aligned strokes of closed shapes even-odd.
        let filled = |o: &BezPath, x: f64, y: f64| {
            let w = o.winding(Point::new(x, y));
            if align == StrokeAlign::Center { w != 0 } else { w % 2 != 0 }
        };
        let s = stroke_outline_of(&path, &p, true, Some(&n));
        assert!(filled(&s, 250.0, 0.0), "{align:?}: the line is drawn");
        assert!(filled(&s, beside.0, beside.1), "{align:?} {:?}", p.width_profile);
        // Where the arrowhead lies over the line, both drawn.
        for (x, y) in [(285.0, 0.0), (290.0, 2.0), (298.0, -1.0), (275.0, -3.0)] {
            assert!(filled(&s, x, y), "{align:?} {:?}: filled at ({x}, {y})", p.width_profile);
        }
        assert!(!filled(&stroke_outline_of(&path, &p, true, Some(&plain)), beside.0, beside.1), "{align:?}");
        // The layer's own arrow caps stay off a closed shape.
        let layer = StrokeProps { cap_end: StrokeCap::TriangleArrow, ..p.clone() };
        assert!(!filled(&stroke_outline_of(&path, &layer, true, Some(&plain)), beside.0, beside.1), "{align:?}");
    }
}
