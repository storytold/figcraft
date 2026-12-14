//! Brushes: stretch shapes bend along the path, scatter copies are spaced, capped and repeatable,
//! and a width profile (pen pressure) scales them. Points' own caps and joins: stretch brushes take
//! both, scatter brushes the caps only.

use figcraft_doc::{Brush, StrokeAlign, StrokeCap, StrokeJoin, StrokeProps, VectorNetwork, WidthProfile};
use figcraft_geom::kurbo::{BezPath, Point, Shape, Vec2};

use crate::brush::{BrushKind, MAX_COPIES, PRESETS, outline};

fn line(len: f64) -> BezPath {
    let mut p = BezPath::new();
    p.move_to((0.0, 0.0));
    p.line_to((len, 0.0));
    p
}

fn brush(preset: &str) -> Brush {
    Brush { preset: preset.into(), ..Default::default() }
}

fn props(weight: f64, b: &Brush) -> StrokeProps {
    StrokeProps { weight, align: StrokeAlign::Center, brush: Some(b.clone()), ..Default::default() }
}

/// What a brush paints stays within half [`StrokeProps::max_weight`] of the path, which the
/// stroke's bounds go by: plain, with copies grown, turned and strayed all they can, and with a
/// width profile thinning or widening it (strays keep their distance, whatever the profile).
#[test]
fn every_preset_draws_inside_its_reach() {
    for p in PRESETS {
        let wild = Brush { size_jitter: 1.0, rotation_jitter: 1.0, scatter: 4.0, ..brush(p.id) };
        for (b, profile) in [(brush(p.id), None), (wild.clone(), None), (wild.clone(), Some(0.2)), (wild, Some(2.0))] {
            let k = StrokeProps { width_profile: profile.map(|s| WidthProfile::new([(0.0, s), (1.0, s)])), ..props(10.0, &b) };
            let out = outline(&line(200.0), 10.0, &k, &b).unwrap();
            let bb = out.bounding_box();
            let reach = k.max_weight() / 2.0;
            assert!(!out.elements().is_empty(), "{}", p.id);
            assert!(
                bb.y0 >= -reach && bb.y1 <= reach && bb.x0 >= -reach && bb.x1 <= 200.0 + reach,
                "{} {b:?} {profile:?}: {bb:?}, reach {reach}",
                p.id
            );
        }
    }
    assert!(outline(&line(10.0), 1.0, &props(1.0, &brush("nope")), &brush("nope")).is_none());
}

#[test]
fn stretch_bends_with_the_path() {
    // Down a vertical line, the taper's widest point sits halfway down, across x.
    let mut p = BezPath::new();
    p.move_to((0.0, 0.0));
    p.line_to((0.0, 100.0));
    let b = brush("taper");
    let out = outline(&p, 20.0, &props(20.0, &b), &b).unwrap();
    let bb = out.bounding_box();
    assert!((bb.height() - 100.0).abs() < 1.0 && (bb.width() - 15.0).abs() < 1.5, "{bb:?}");
    assert_ne!(out.winding(Point::new(0.0, 50.0)), 0, "filled in the middle");
    assert_eq!(out.winding(Point::new(6.0, 2.0)), 0, "pointed at the start");
}

#[test]
fn scatter_is_spaced_capped_and_repeatable() {
    let b = Brush { spacing: 2.0, size_jitter: 0.5, rotation_jitter: 1.0, scatter: 1.0, seed: 7, ..brush("dots") };
    let a = outline(&line(200.0), 10.0, &props(10.0, &b), &b).unwrap();
    assert_eq!(a, outline(&line(200.0), 10.0, &props(10.0, &b), &b).unwrap(), "the same seed, the same copies");
    let c = Brush { seed: 8, ..b.clone() };
    assert_ne!(a, outline(&line(200.0), 10.0, &props(10.0, &c), &c).unwrap());
    // 200 long, a copy every 20: ten circles (each a move-to).
    let moves = |p: &BezPath| p.elements().iter().filter(|e| matches!(e, figcraft_geom::kurbo::PathEl::MoveTo(_))).count();
    assert_eq!(moves(&a), 10);
    // A tiny spacing on a long path stops at the cap.
    let dense = Brush { spacing: 0.0, ..brush("dots") };
    assert!(moves(&outline(&line(1e6), 1.0, &props(1.0, &dense), &dense).unwrap()) <= MAX_COPIES + 1);
}

/// Scatter copies stay within the copy budget however many lines the path has, and a stroke with
/// no line long enough for a copy draws as a plain stroke.
#[test]
fn scatter_copies_are_budgeted_across_every_line() {
    let dashes = |count: usize, len: f64| {
        let mut p = BezPath::new();
        for k in 0..count {
            let y = k as f64 * 3.0;
            p.move_to((0.0, y));
            p.line_to((len, y));
        }
        p
    };
    let moves = |p: &BezPath| p.elements().iter().filter(|e| matches!(e, figcraft_geom::kurbo::PathEl::MoveTo(_))).count();
    let b = brush("dots");
    // 2 000 dashes 1 long, a copy every 15: no dash is long enough for one, so a plain stroke.
    assert!(outline(&dashes(2_000, 1.0), 10.0, &props(10.0, &b), &b).is_none());
    // 9 000 dashes each long enough for a copy at the budget's spacing (one every 54): still
    // within the budget.
    let dense = Brush { spacing: 0.0, ..brush("dots") };
    let many = outline(&dashes(9_000, 30.0), 1.0, &props(1.0, &dense), &dense).unwrap();
    assert!(moves(&many) <= MAX_COPIES, "{} copies", moves(&many));
    // Shorter than half a spacing: no copy fits, so a plain stroke, still painted.
    assert!(outline(&line(1.0), 10.0, &props(10.0, &b), &b).is_none());
    assert!(!crate::stroke_outline_of(&line(1.0), &props(10.0, &b), false, None).elements().is_empty());
}

/// A built-in scatter brush on disconnected segments within its budget: each segment starts its own
/// copies, so a short one past the first still gets its dot.
#[test]
fn scatter_copies_start_again_on_each_segment_within_the_budget() {
    let mut p = BezPath::new();
    p.move_to((0.0, 0.0));
    p.line_to((20.0, 0.0));
    p.move_to((100.0, 0.0));
    p.line_to((108.0, 0.0));
    let b = brush("dots");
    let out = outline(&p, 8.0, &props(8.0, &b), &b).unwrap();
    let moves = |p: &BezPath| p.elements().iter().filter(|e| matches!(e, figcraft_geom::kurbo::PathEl::MoveTo(_))).count();
    // A dot every 12: at 6 and 18 on the first segment, at 6 on the second.
    assert_eq!(moves(&out), 3);
    assert_ne!(out.winding(Point::new(104.0, 0.0)), 0, "the second segment has its dot");
    // Two segments each shorter than half the spacing: no dot on either, and no carry across the
    // gap putting one on the second, so a plain stroke.
    let mut short = BezPath::new();
    for x in [0.0, 100.0] {
        short.move_to((x, 0.0));
        short.line_to((x + 5.0, 0.0));
    }
    assert!(outline(&short, 8.0, &props(8.0, &b), &b).is_none());
}

/// A reversed brush on a straight line is the forward one turned half a turn about the line's
/// middle (scatter copies included, jitter and all), and differs from it for an asymmetric shape.
#[test]
fn a_reversed_brush_runs_from_the_end() {
    let filled = |p: &BezPath, q: Point| p.winding(q) != 0;
    let mid = Point::new(100.0, 0.0);
    let grid: Vec<Point> =
        (0..=207).flat_map(|i| (0..=29).map(move |j| Point::new(-3.3 + f64::from(i) * 0.997, -7.1 + f64::from(j) * 0.493))).collect();
    for p in PRESETS {
        let fwd = Brush { size_jitter: 0.5, rotation_jitter: 0.5, scatter: 0.5, seed: 3, ..brush(p.id) };
        let rev = Brush { reversed: true, ..fwd.clone() };
        let a = outline(&line(200.0), 10.0, &props(10.0, &fwd), &fwd).unwrap();
        let b = outline(&line(200.0), 10.0, &props(10.0, &rev), &rev).unwrap();
        let mirrored = grid.iter().filter(|q| filled(&b, **q) != filled(&a, mid + (mid - **q))).count();
        assert!(mirrored <= 2, "{}: {mirrored} samples differ from the turned forward brush", p.id);
    }
    // The ink brush's blunt start moves to the path's end.
    let ink = brush("ink");
    let rev = Brush { reversed: true, ..ink.clone() };
    let a = outline(&line(200.0), 10.0, &props(10.0, &ink), &ink).unwrap();
    let b = outline(&line(200.0), 10.0, &props(10.0, &rev), &rev).unwrap();
    let (start, end) = (Point::new(4.0, 1.0), Point::new(196.0, 1.0));
    assert!(filled(&a, start) && !filled(&a, end), "forward: blunt start, pointed end");
    assert!(filled(&b, end) && !filled(&b, start), "reversed: blunt end, pointed start");
}

#[test]
fn a_width_profile_scales_the_brush() {
    let b = brush("dots");
    let mut pr = props(10.0, &b);
    pr.width_profile = Some(WidthProfile::new([(0.0, 0.2), (1.0, 2.0)]));
    let out = outline(&line(300.0), 10.0, &pr, &b).unwrap();
    let parts = figcraft_geom::split_subpaths(&out);
    let (first, last) = (parts.first().unwrap().bounding_box(), parts.last().unwrap().bounding_box());
    assert!(last.width() > first.width() * 3.0, "{first:?} {last:?}");
}

#[test]
fn an_unsanitized_profile_is_bounded_before_sampling() {
    // 100k points, all past the 64-point cap and out of range: the brush reads the clamped profile.
    let raw = WidthProfile { points: (0..100_000).map(|i| figcraft_doc::WidthPoint::new(f64::from(i), 1e300)).collect() };
    let b = brush("taper");
    let mut p = props(1.0, &b);
    p.width_profile = Some(raw);
    let out = outline(&line(50.0), 1.0, &p, &b).unwrap();
    assert!(out.bounding_box().height() <= 2.0 * WidthProfile::MAX_SCALE);
}

/// A bend and two open ends: 50 along (0.6, 0.8), then 100 along x, so the bend sits a third of
/// the way along, where every stretch preset is wide.
fn bent(cap: Option<StrokeCap>, join: Option<StrokeJoin>) -> (BezPath, VectorNetwork) {
    let mut net = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(30.0, 40.0), Point::new(130.0, 40.0)], false);
    for (i, v) in net.vertices.iter_mut().enumerate() {
        v.cap = cap.filter(|_| i != 1);
        v.join = join.filter(|_| i == 1);
    }
    (net.stroke_path(), net)
}

fn brushed(b: &Brush, cap: Option<StrokeCap>, join: Option<StrokeJoin>) -> BezPath {
    let (path, net) = bent(cap, join);
    crate::stroke_outline_of(&path, &props(10.0, b), false, Some(&net))
}

#[test]
fn without_point_styles_a_brush_draws_as_before() {
    for p in PRESETS {
        let b = brush(p.id);
        let (path, net) = bent(None, None);
        assert_eq!(
            crate::stroke_outline_of(&path, &props(10.0, &b), false, Some(&net)),
            outline(&path, 10.0, &props(10.0, &b), &b).unwrap(),
            "{}",
            p.id
        );
    }
}

#[test]
fn stretch_brushes_join_where_a_point_says_so() {
    let (corner, out_dir) = (Point::new(30.0, 40.0), Vec2::new(-1.0, 2.0).normalize());
    // How far the stroke reaches out of the bend, along the middle of its outer side.
    let far = |s: &BezPath| s.elements().iter().filter_map(|e| e.end_point()).map(|q| (q - corner).dot(out_dir)).fold(f64::MIN, f64::max);
    for p in PRESETS.iter().filter(|p| p.kind == BrushKind::Stretch) {
        let b = brush(p.id);
        let plain = brushed(&b, None, None);
        let [miter, round, bevel] = [StrokeJoin::Miter, StrokeJoin::Round, StrokeJoin::Bevel].map(|j| brushed(&b, None, Some(j)));
        // Without a join the two halves meet in a straight cut across the bend, as a bevel does.
        assert!(far(&bevel) <= far(&plain) + 0.05, "{}", p.id);
        assert!(far(&miter) > far(&round) && far(&round) > far(&plain) + 0.1, "{}", p.id);
        // Between the cut and the round join's edge: filled by the round and mitred joins only.
        let between = corner + out_dir * ((far(&plain) + far(&round)) / 2.0);
        assert_eq!(plain.winding(between), 0, "{}", p.id);
        assert_eq!(bevel.winding(between), 0, "{}", p.id);
        assert_ne!(round.winding(between), 0, "{}", p.id);
        assert_ne!(miter.winding(between), 0, "{}", p.id);
    }
}

#[test]
fn stretch_brushes_cap_their_ends_as_wide_as_they_are_there() {
    // The ribbon is a full weight wide at its ends: a cap shows past the start.
    let b = brush("ribbon");
    let past = Point::new(0.0, 0.0) - Vec2::new(0.6, 0.8) * 2.0;
    let corner = Point::new(0.0, 0.0) - Vec2::new(0.6, 0.8) * 4.0 + Vec2::new(-0.8, 0.6) * 4.0;
    assert_eq!(brushed(&b, None, None).winding(past), 0);
    let round = brushed(&b, Some(StrokeCap::Round), None);
    let square = brushed(&b, Some(StrokeCap::Square), None);
    assert!(round.winding(past) != 0 && square.winding(past) != 0);
    assert!(round.winding(corner) == 0 && square.winding(corner) != 0, "a square cap fills the corner a round one leaves");
    // An arrow cap of its own puts an arrowhead there.
    assert_ne!(brushed(&b, Some(StrokeCap::TriangleArrow), None), brushed(&b, None, None));
    // The taper comes to a point at its ends, and stays pointed.
    let taper = brush("taper");
    let (capped, bare) = (brushed(&taper, Some(StrokeCap::Round), None).bounding_box(), brushed(&taper, None, None).bounding_box());
    assert!((capped.area() - bare.area()).abs() < 1.0, "{capped:?} {bare:?}");
}

#[test]
fn scatter_brushes_take_point_caps_but_no_joins() {
    for p in PRESETS.iter().filter(|p| p.kind == BrushKind::Scatter) {
        let b = brush(p.id);
        let plain = brushed(&b, None, None);
        assert_eq!(brushed(&b, None, Some(StrokeJoin::Round)), plain, "{}: copies have no edges to join", p.id);
        // The cap is a whole mark centred on the end: it reaches past it and back over it, where
        // the last copy stops short.
        let capped = brushed(&b, Some(StrokeCap::Round), None);
        for q in [Point::new(132.0, 40.0), Point::new(128.0, 40.0)] {
            assert_eq!(plain.winding(q), 0, "{} {q:?}", p.id);
            assert_ne!(capped.winding(q), 0, "{} {q:?}", p.id);
        }
    }
}

/// How far `s` reaches from `from` along `dir`.
fn reach(s: &BezPath, from: Point, dir: Vec2) -> f64 {
    s.elements().iter().filter_map(|e| e.end_point()).map(|q| (q - from).dot(dir)).fold(f64::MIN, f64::max)
}

#[test]
fn a_closed_path_joins_at_its_first_point_too() {
    // A square drawn from (0, 0): the ribbon ends and starts again at that corner.
    let b = brush("ribbon");
    let stroke = |join_at: Option<usize>| {
        let mut net =
            VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(100.0, 100.0), Point::new(0.0, 100.0)], true);
        if let Some(v) = join_at {
            net.vertices[v].join = Some(StrokeJoin::Round);
        }
        crate::stroke_outline_of(&net.stroke_path(), &props(10.0, &b), true, Some(&net))
    };
    let (corner, out) = (Point::new(0.0, 0.0), Vec2::new(-1.0, -1.0).normalize());
    let (plain, first, second) = (stroke(None), stroke(Some(0)), stroke(Some(1)));
    assert!(reach(&first, corner, out) > reach(&plain, corner, out) + 0.5, "the first point's join is drawn");
    let inside = corner + out * 4.0;
    assert_eq!(plain.winding(inside), 0);
    assert_ne!(first.winding(inside), 0);
    assert_eq!(second.winding(inside), 0, "another point's join stays at that point");
}

#[test]
fn points_sharing_a_place_keep_their_own_caps() {
    // Two separate lines meeting end to start at (100, 0), on points of their own.
    let b = brush("ribbon");
    let stroke = |caps: [Option<StrokeCap>; 2]| {
        let mut net = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(100.0, 0.0)], false);
        let other = VectorNetwork::from_points(&[Point::new(100.0, 0.0), Point::new(100.0, 100.0)], false);
        net.vertices.extend(other.vertices);
        net.segments.push(figcraft_doc::Segment::line(2, 3));
        (net.vertices[1].cap, net.vertices[2].cap) = (caps[0], caps[1]);
        crate::stroke_outline_of(&net.stroke_path(), &props(10.0, &b), false, Some(&net))
    };
    let moves = |p: &BezPath| p.elements().iter().filter(|e| matches!(e, figcraft_geom::kurbo::PathEl::MoveTo(_))).count();
    let (round, square) = (Some(StrokeCap::Round), Some(StrokeCap::Square));
    // One cap of one point: one shape more, at that line's end only.
    assert_eq!(moves(&stroke([round, None])), moves(&stroke([None, None])) + 1);
    assert_ne!(stroke([round, None]), stroke([None, round]), "each point caps its own line");
    assert_ne!(stroke([round, square]), stroke([square, round]), "different caps on points in one place stay apart");
}

#[test]
fn a_points_arrow_cap_shows_on_an_open_line_in_a_filled_network() {
    // A filled square and a separate open line whose end has an arrow cap of its own.
    let b = brush("ribbon");
    for align in [StrokeAlign::Center, StrokeAlign::Inside] {
        let stroke = |arrow: bool| {
            let mut net =
                VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(100.0, 100.0), Point::new(0.0, 100.0)], true);
            net.vertices.extend([figcraft_doc::Vertex::new(50.0, 50.0), figcraft_doc::Vertex::new(200.0, 50.0)]);
            net.segments.push(figcraft_doc::Segment::line(4, 5));
            if arrow {
                net.vertices[5].cap = Some(StrokeCap::TriangleArrow);
            }
            crate::stroke_outline_of(&net.stroke_path(), &StrokeProps { align, ..props(10.0, &b) }, true, Some(&net))
        };
        let (with, without) = (stroke(true), stroke(false));
        // The arrowhead's tip stands past the line's end, where the brush alone draws nothing.
        let past = Point::new(202.0, 50.0);
        assert_eq!(without.winding(past), 0, "{align:?}");
        assert_ne!(with.winding(past), 0, "{align:?}: the arrowhead is drawn");
    }
}

/// A ribbon along `points` (open), with a round join of its own at point `join_at`.
fn ribbon_through(points: &[Point], join_at: Option<usize>) -> BezPath {
    let b = brush("ribbon");
    let mut net = VectorNetwork::from_points(points, false);
    if let Some(v) = join_at {
        net.vertices[v].join = Some(StrokeJoin::Round);
    }
    crate::stroke_outline_of(&net.stroke_path(), &props(10.0, &b), false, Some(&net))
}

#[test]
fn nearby_points_in_one_line_keep_their_own_joins() {
    // Two bends 0.00005 apart: a right angle at (100, 0), then a turn back left at the next point.
    let pts = [Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(100.0, 5e-5), Point::new(0.0, 100.0)];
    assert_ne!(ribbon_through(&pts, Some(1)), ribbon_through(&pts, Some(2)), "each bend is joined as its own point says");
    assert_ne!(ribbon_through(&pts, Some(2)), ribbon_through(&pts, None));
}

#[test]
fn a_segment_with_no_length_before_a_bend_keeps_its_join() {
    // The line starts with a segment that has no length, then bends at (100, 0), a third of the
    // way along (where the ribbon is wide).
    let pts = [Point::new(0.0, 0.0), Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(100.0, 200.0)];
    let (corner, out) = (Point::new(100.0, 0.0), Vec2::new(1.0, -1.0).normalize());
    let (plain, joined) = (ribbon_through(&pts, None), ribbon_through(&pts, Some(2)));
    assert!(reach(&joined, corner, out) > reach(&plain, corner, out) + 0.5);
}

/// A detailed stretch outline (a saw of 500 teeth, each crossing the whole length) and a plain
/// hexagon stay within the stretch budget, caps and joins included, over one subpath and over
/// many, and every subpath is painted along its length; past the shares the budget has, the path
/// draws as a plain stroke.
#[test]
fn a_detailed_stretch_brush_stays_within_its_budget() {
    use crate::brush::{MAX_STRETCH_POINTS, MIN_STRETCH_SHARE};
    use figcraft_doc::{BrushShape, Segment, Vertex};
    let mut saw = String::from("M0 0");
    for i in 0..500 {
        saw.push_str(&format!(" L100 {} L0 {}", 2 * i + 1, 2 * i + 2));
    }
    saw.push_str(" L-10 500 Z");
    let custom = |name: &str, path: String| Brush { custom: Some(Box::new(BrushShape { name: name.into(), scatter: false, path })), ..brush(name) };
    let brushes = [custom("Saw", saw), custom("Hexagon", "M0 5 L3 0 L9 0 L12 5 L9 10 L3 10 Z".into())];
    // Lines 20 apart, 200 long, each with round caps at its ends.
    let lines = |rows: usize| {
        let mut net = VectorNetwork::default();
        for k in 0..rows {
            let y = k as f64 * 20.0;
            net.vertices.extend([Vertex::new(0.0, y), Vertex::new(200.0, y)]);
            net.segments.push(Segment::line(2 * k, 2 * k + 1));
        }
        for v in &mut net.vertices {
            v.cap = Some(StrokeCap::Round);
        }
        net
    };
    // Each line is painted all along it: somewhere across it at every tenth of its length.
    let painted = |out: &BezPath, rows: usize| {
        let mut near: Vec<BezPath> = vec![BezPath::new(); rows];
        for sub in figcraft_geom::split_subpaths(out) {
            let k = (sub.bounding_box().center().y / 20.0).round();
            if k >= 0.0 && (k as usize) < rows {
                near[k as usize].extend(sub);
            }
        }
        for (k, row) in near.iter().enumerate() {
            let y = k as f64 * 20.0;
            for i in 1..10 {
                let x = f64::from(i) * 20.0;
                assert!((0..=40).any(|j| row.winding(Point::new(x, y - 5.0 + f64::from(j) * 0.25)) != 0), "line {k} of {rows} is painted at {x}");
            }
        }
    };
    let most = MAX_STRETCH_POINTS / MIN_STRETCH_SHARE;
    for b in &brushes {
        for rows in [1, 300, most] {
            let net = lines(rows);
            let out = crate::stroke_outline_of(&net.stroke_path(), &props(10.0, b), false, Some(&net));
            assert!(out.elements().len() <= MAX_STRETCH_POINTS, "{} on {rows} lines: {} elements", b.preset, out.elements().len());
            painted(&out, rows);
        }
        // More lines than the budget has shares for: a plain stroke, still painted.
        let net = lines(most + 1);
        assert!(outline(&net.stroke_path(), 10.0, &props(10.0, b), b).is_none(), "{}", b.preset);
        assert!(!crate::stroke_outline_of(&net.stroke_path(), &props(10.0, b), false, Some(&net)).elements().is_empty());
    }
    // Round caps and a round join at every bend of a long zigzag: they come out of the same budget.
    let zigzag: Vec<Point> = (0..400).map(|i| Point::new(f64::from(i) * 4.0, f64::from(i % 2) * 4.0)).collect();
    let mut net = VectorNetwork::from_points(&zigzag, false);
    for v in &mut net.vertices {
        (v.cap, v.join) = (Some(StrokeCap::Round), Some(StrokeJoin::Round));
    }
    let out = crate::stroke_outline_of(&net.stroke_path(), &props(10.0, &brushes[0]), false, Some(&net));
    assert!(!out.elements().is_empty() && out.elements().len() <= MAX_STRETCH_POINTS, "{} elements", out.elements().len());
}

/// On a path with so many lines that each draws the brush as its silhouette, a narrow spike away
/// from the middle of the silhouette's columns still shows: the band reaches as far across as the
/// spike does.
#[test]
fn a_coarse_stretch_brush_keeps_its_narrow_spikes() {
    use crate::brush::{MAX_STRETCH_POINTS, MIN_STRETCH_SHARE};
    use figcraft_doc::BrushShape;
    // A bar 10 deep with a spike 0.4 wide reaching 30 past it, a fifth of the way along.
    let spiked = "M0 0 L19.8 0 L20 -30 L20.2 0 L100 0 L100 10 L0 10 Z";
    let b = Brush { custom: Some(Box::new(BrushShape { name: "Spike".into(), scatter: false, path: spiked.into() })), ..brush("Spike") };
    let rows = MAX_STRETCH_POINTS / MIN_STRETCH_SHARE;
    let mut path = BezPath::new();
    for k in 0..rows {
        path.move_to((0.0, k as f64 * 20.0));
        path.line_to((200.0, k as f64 * 20.0));
    }
    let out = outline(&path, 10.0, &props(10.0, &b), &b).unwrap();
    let first: Vec<BezPath> = figcraft_geom::split_subpaths(&out).into_iter().filter(|s| s.bounding_box().center().y.abs() < 10.0).collect();
    let across = first.iter().map(Shape::bounding_box).reduce(|a, c| a.union(c)).unwrap();
    // The whole shape spans one weight (10) across; the bar alone a quarter of it.
    assert!(across.height() > 9.0, "the spike is drawn: {across:?}");
}

/// A closed outline becomes a brush shape fitted to brush units; an open, flat or overly detailed
/// one doesn't, and a stroke carrying a shape that isn't one draws no brush.
#[test]
fn a_closed_outline_becomes_a_brush_shape() {
    use crate::brush::{MAX_CUSTOM_ELEMENTS, normalized, unit};
    use figcraft_doc::BrushShape;
    let star = BezPath::from_svg("M50 0 L61 35 L98 35 L68 57 L79 91 L50 70 L21 91 L32 57 L2 35 L39 35 Z").unwrap();
    let stretch = normalized(&star, BrushKind::Stretch).unwrap().bounding_box();
    assert!(stretch.x0.abs() < 1e-9 && (stretch.x1 - 1.0).abs() < 1e-9 && (stretch.y0 + 0.5).abs() < 1e-9 && (stretch.y1 - 0.5).abs() < 1e-9);
    let scatter = normalized(&star, BrushKind::Scatter).unwrap().bounding_box();
    assert!(scatter.width() <= 1.0 + 1e-9 && scatter.height() <= 1.0 + 1e-9 && scatter.contains(Point::ZERO), "{scatter:?}");
    let mut open = star.clone();
    open.truncate(open.elements().len() - 1);
    assert!(normalized(&open, BrushKind::Stretch).is_none(), "open");
    assert!(normalized(&BezPath::from_svg("M0 0 L10 0 L20 0 Z").unwrap(), BrushKind::Scatter).is_none(), "no area");
    // Two squares apart, wound opposite ways: their signed areas cancel, yet both are filled.
    let pair = BezPath::from_svg("M0 0 L10 0 L10 10 L0 10 Z M20 0 L20 10 L30 10 L30 0 Z").unwrap();
    assert!(pair.area().abs() < 1e-9, "the signed areas cancel");
    let pair = normalized(&pair, BrushKind::Stretch).expect("filled by the non-zero rule");
    assert!(pair.winding(Point::new(0.1, 0.0)) != 0 && pair.winding(Point::new(0.9, 0.0)) != 0, "both squares");
    let mut busy = BezPath::new();
    for i in 0..MAX_CUSTOM_ELEMENTS {
        let x = i as f64 * 3.0;
        busy.move_to((x, 0.0));
        busy.line_to((x + 1.0, 0.0));
        busy.line_to((x, 1.0));
        busy.close_path();
    }
    assert!(normalized(&busy, BrushKind::Scatter).is_none(), "too detailed");
    // A stroke carries its shape: it draws inside the brush's reach, either way.
    for scatter in [false, true] {
        let b = Brush { custom: Some(Box::new(BrushShape { name: "Star".into(), scatter, path: star.to_svg() })), ..brush("Star") };
        assert_eq!(unit(&b).map(|(k, _)| k == BrushKind::Scatter), Some(scatter));
        let k = props(10.0, &b);
        let bb = outline(&line(200.0), 10.0, &k, &b).unwrap().bounding_box();
        let reach = k.max_weight() / 2.0;
        assert!(bb.y0 >= -reach && bb.y1 <= reach && bb.x0 >= -reach && bb.x1 <= 200.0 + reach, "{bb:?}");
    }
    // A side left implied by the close bends with the path too: along a U, the band hugs it rather
    // than cutting across the U's mouth and filling it.
    let band = BezPath::from_svg("M100 10 L100 0 L0 0 L0 10 Z").unwrap();
    let b = Brush { custom: Some(Box::new(BrushShape { name: "Band".into(), scatter: false, path: band.to_svg() })), ..brush("Band") };
    let u = BezPath::from_svg("M0 0 L0 100 L100 100 L100 0").unwrap();
    let out = outline(&u, 10.0, &props(10.0, &b), &b).unwrap();
    assert_ne!(out.winding(Point::new(50.0, 100.0)), 0, "on the path");
    assert_eq!(out.winding(Point::new(50.0, 50.0)), 0, "inside the U, away from the path");
    let junk = Brush { custom: Some(Box::new(BrushShape { name: "x".into(), scatter: false, path: "M0 0 L1".into() })), ..brush("taper") };
    assert!(outline(&line(10.0), 1.0, &props(1.0, &junk), &junk).is_none(), "a carried shape wins over the preset name");
}
