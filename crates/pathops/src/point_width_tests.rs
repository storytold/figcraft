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
