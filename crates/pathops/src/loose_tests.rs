//! Inside and outside strokes of networks with lines that are not the fill's outline.

use figcraft_doc::{Region, Segment, StrokeAlign, StrokeProps, VectorNetwork, Vertex};
use figcraft_geom::kurbo::{BezPath, Point, Shape as _};

/// A filled square of 100 with a bent line across it through its centre (bottom left corner to
/// the centre to the top right corner), `spoke`: a third line from the centre to the bottom right
/// corner, `tail`: a line that leaves the square from its top right corner.
fn crossed_square(spoke: bool, tail: bool) -> VectorNetwork {
    let mut vertices: Vec<Vertex> =
        [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0), (50.0, 50.0)].iter().map(|(x, y)| Vertex::new(*x, *y)).collect();
    let mut segments =
        vec![Segment::line(0, 1), Segment::line(1, 2), Segment::line(2, 3), Segment::line(3, 0), Segment::line(3, 4), Segment::line(4, 1)];
    if spoke {
        segments.push(Segment::line(4, 2));
    }
    if tail {
        vertices.push(Vertex::new(160.0, -60.0));
        segments.push(Segment::line(1, 5));
    }
    VectorNetwork { vertices, segments, regions: vec![Region { loops: vec![vec![0, 1, 2, 3]], ..Default::default() }] }
}

fn stroke(net: &VectorNetwork, align: StrokeAlign) -> BezPath {
    let props = StrokeProps { weight: 4.0, align, ..Default::default() };
    crate::stroke_outline_of(&net.stroke_path(), &props, true, Some(net))
}

/// Painted by the even-odd rule, as the renderer fills an aligned stroke.
fn painted(area: &BezPath, x: f64, y: f64) -> bool {
    area.winding(Point::new(x, y)) % 2 != 0
}

/// A point `off` away from the middle of the line from the bottom left corner to the centre.
fn beside_line(off: f64) -> (f64, f64) {
    let d = off / std::f64::consts::SQRT_2;
    (25.0 + d, 75.0 + d)
}

#[test]
fn a_line_across_the_fill_is_as_thick_as_the_outline() {
    for spoke in [false, true] {
        for align in [StrokeAlign::Inside, StrokeAlign::Outside] {
            let area = stroke(&crossed_square(spoke, false), align);
            let (near, far) = (beside_line(1.4), beside_line(3.2));
            assert!(painted(&area, near.0, near.1), "{align:?} spoke {spoke}: the line is missing");
            assert!(!painted(&area, far.0, far.1), "{align:?} spoke {spoke}: the line is thicker than its weight");
            // The outline keeps its side, at the weight.
            let (within, beyond) = (painted(&area, 30.0, 2.0), painted(&area, 30.0, -2.0));
            assert_eq!((within, beyond), (align == StrokeAlign::Inside, align == StrokeAlign::Outside), "{align:?} spoke {spoke}");
            assert!(!painted(&area, 30.0, 6.0) && !painted(&area, 30.0, -6.0), "{align:?} spoke {spoke}: the outline is too thick");
            // The faces between the lines stay clear.
            assert!(!painted(&area, 50.0, 20.0) && !painted(&area, 20.0, 50.0) && !painted(&area, 80.0, 60.0), "{align:?} spoke {spoke}");
        }
    }
}

#[test]
fn a_line_that_leaves_the_fill_is_drawn_with_an_inside_stroke() {
    let area = stroke(&crossed_square(false, true), StrokeAlign::Inside);
    assert!(painted(&area, 130.0, -30.0));
    assert!(!painted(&area, 130.0, -26.0));
}

#[test]
fn a_dynamic_inside_stroke_still_draws_the_line_that_leaves_the_fill() {
    let net = crossed_square(false, true);
    let dynamic = Some(Box::new(figcraft_doc::DynamicStroke { frequency: 10.0, wiggle: 1.0, smoothing: 0.5 }));
    let props = StrokeProps { weight: 4.0, align: StrokeAlign::Inside, dynamic, ..Default::default() };
    let area = crate::stroke_outline_of(&net.stroke_path(), &props, true, Some(&net));
    let bb = area.bounding_box();
    assert!(bb.x1 > 150.0 && bb.y0 < -50.0, "the tail is drawn: {bb:?}");
}

#[test]
fn a_line_ending_on_the_outline_does_not_show_past_it_with_an_inside_stroke() {
    // Beside the bottom left corner, where the square end of the line from it would lie.
    let area = stroke(&crossed_square(false, false), StrokeAlign::Inside);
    assert!(!painted(&area, -0.5, 99.2));
    assert!(painted(&area, 3.0, 96.5), "the line starts in the corner");
}

/// The square of 100 with one more line, from `a` to `b`, that is in no loop.
fn square_and_line(a: (f64, f64), b: (f64, f64)) -> VectorNetwork {
    let vertices: Vec<Vertex> = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0), a, b].iter().map(|(x, y)| Vertex::new(*x, *y)).collect();
    let segments = vec![Segment::line(0, 1), Segment::line(1, 2), Segment::line(2, 3), Segment::line(3, 0), Segment::line(4, 5)];
    VectorNetwork { vertices, segments, regions: vec![Region { loops: vec![vec![0, 1, 2, 3]], ..Default::default() }] }
}

fn two_inks() -> VectorNetwork {
    let mut net = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(50.0, 0.0), Point::new(100.0, 0.0)], false);
    net.segments[0].stroke = Some(figcraft_doc::SegmentStroke { weight: None, color: Some(figcraft_doc::color::Color::BLACK) });
    net
}

#[test]
fn segment_stroke_keeps_the_width_profile_across_dashes_and_colours() {
    let mut props = StrokeProps {
        weight: 10.0,
        align: StrokeAlign::Center,
        dashes: vec![10.0, 10.0],
        width_profile: Some(figcraft_doc::WidthProfile::new([(0.0, 0.0), (1.0, 2.0)])),
        ..Default::default()
    };
    let mut net = two_inks();
    for dashed in [true, false] {
        if !dashed {
            props.dashes.clear();
            net.segments[1] = Segment::line(2, 1);
        }
        let plain = crate::stroke_outline_of(&net.stroke_path(), &props, false, Some(&net));
        let areas = crate::segment_outlines(&net, &props, true);
        // Include the dash centres. The ends alone can be outside both outlines.
        for x in [2.5, 5.0, 20.0, 25.0, 40.0, 45.0, 60.0, 65.0, 80.0, 85.0, 97.5] {
            for y in [0.2, 1.0, 3.0, 5.5, 7.5, 8.5] {
                let at = Point::new(x, y);
                let ink = areas.iter().any(|(_, path)| path.winding(at) != 0);
                assert_eq!(ink, plain.winding(at) != 0, "profile at {at:?}, dashed={dashed}");
            }
        }
    }
}

#[test]
fn segment_stroke_colour_groups_share_the_width_sample_budget() {
    let mut net = VectorNetwork::default();
    // At 128 profile steps per run, either paint fits by itself. Together
    // the runs exceed MAX_WIDTH_SAMPLES and the whole stroke falls back.
    for i in 0..320 {
        let y = i as f64 * 24.0;
        net.vertices.extend([Vertex::new(0.0, y), Vertex::new(100.0, y)]);
        let mut edge = Segment::line(2 * i, 2 * i + 1);
        if i % 2 == 0 {
            edge.stroke = Some(figcraft_doc::SegmentStroke { weight: None, color: Some(figcraft_doc::color::Color::BLACK) });
        }
        net.segments.push(edge);
    }
    let props = StrokeProps {
        weight: 10.0,
        align: StrokeAlign::Center,
        width_profile: Some(figcraft_doc::WidthProfile::new([(0.0, 0.1), (1.0, 2.0)])),
        ..Default::default()
    };
    let plain = crate::stroke_outline_of(&net.stroke_path(), &props, false, Some(&net));
    let areas = crate::segment_outlines(&net, &props, true);
    for y in [4.0, 28.0] {
        let at = Point::new(5.0, y);
        assert_ne!(plain.winding(at), 0);
        assert!(areas.iter().any(|(_, path)| path.winding(at) != 0));
    }
}

#[test]
fn segment_stroke_closed_profile_survives_a_rotated_segment_list() {
    let mut net = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(100.0, 100.0), Point::new(0.0, 100.0)], true);
    net.segments.rotate_left(1);
    // The closed stroke here has no fill.
    net.regions.clear();
    for edge in &mut net.segments {
        edge.stroke = Some(figcraft_doc::SegmentStroke { weight: Some(10.0), color: None });
    }
    let props = StrokeProps {
        weight: 10.0,
        align: StrokeAlign::Center,
        width_profile: Some(figcraft_doc::WidthProfile::new([(0.0, 0.2), (0.5, 2.0), (1.0, 0.2)])),
        ..Default::default()
    };
    let plain = crate::stroke_outline_of(&net.stroke_path(), &props, true, Some(&net));
    let areas = crate::segment_outlines(&net, &props, true);
    for d in [1.0, 4.0, 7.0] {
        for p in [Point::new(50.0, -d), Point::new(100.0 + d, 50.0), Point::new(50.0, 100.0 + d), Point::new(-d, 50.0)] {
            let ink = areas.iter().any(|(_, path)| path.winding(p) != 0);
            assert_eq!(ink, plain.winding(p) != 0, "profile at {p:?}");
        }
    }
}

#[test]
fn segment_stroke_layer_caps_follow_the_original_ends_when_an_edge_is_reversed() {
    use figcraft_doc::StrokeCap::{None, Square, TriangleArrow};
    for (i, reversed) in [(1, Segment::line(2, 1)), (0, Segment::line(1, 0))] {
        let mut net = two_inks();
        net.segments[i] = Segment { stroke: net.segments[i].stroke, ..reversed };
        for (cap_start, cap_end) in [(None, TriangleArrow), (TriangleArrow, Square), (Square, None)] {
            let props = StrokeProps { weight: 10.0, cap_start, cap_end, align: StrokeAlign::Center, ..Default::default() };
            let whole = crate::stroke_outline_of(&net.stroke_path(), &props, false, Some(&net));
            let parts = crate::segment_outlines(&net, &props, true);
            for x in (-5..=105).step_by(2) {
                for y in [1.0, 6.0, 10.0] {
                    let p = Point::new(f64::from(x) + 0.5, y);
                    let painted = parts.iter().any(|(_, path)| path.winding(p) != 0);
                    assert_eq!(painted, whole.winding(p) != 0, "edge {i}, {cap_start:?} to {cap_end:?} at {p:?}");
                }
            }
        }
    }
}

#[test]
fn segment_stroke_layer_arrows_keep_their_size_even_at_a_zero_width_tip() {
    use figcraft_doc::{StrokeCap, WidthProfile};
    for (start, sample) in [(false, Point::new(85.0, 6.0)), (true, Point::new(15.0, 6.0))] {
        let caps = if start { [StrokeCap::TriangleArrow, StrokeCap::None] } else { [StrokeCap::None, StrokeCap::TriangleArrow] };
        let widths = if start { [(0.0, 0.0), (1.0, 1.0)] } else { [(0.0, 1.0), (1.0, 0.0)] };
        for (dashes, dash_cap) in [(vec![], None), (vec![10.0, 10.0], None), (vec![10.0, 10.0], Some(StrokeCap::Round))] {
            let props = StrokeProps {
                weight: 10.0,
                align: StrokeAlign::Center,
                cap_start: caps[0],
                cap_end: caps[1],
                dashes,
                dash_cap,
                width_profile: Some(WidthProfile::new(widths)),
                ..Default::default()
            };
            let mut net = two_inks();
            let painted = |net: &VectorNetwork| crate::segment_outlines(net, &props, true).iter().any(|(_, path)| path.winding(sample) != 0);
            assert_ne!(crate::stroke_outline_of(&net.stroke_path(), &props, false, Some(&net)).winding(sample), 0);
            assert!(painted(&net), "the layer arrow at {sample:?} takes the pen width");
            net.vertices[if start { 0 } else { 2 }].cap = Some(StrokeCap::TriangleArrow);
            assert!(!painted(&net), "a point's own arrow takes the local width");
            net.vertices[if start { 0 } else { 2 }].cap = None;
            let i = usize::from(!start);
            net.segments[i] = Segment { stroke: net.segments[i].stroke, ..Segment::line(i + 1, i) };
            assert!(painted(&net), "reversed storage leaves the layer endpoint unchanged");
            net.vertices[if start { 0 } else { 2 }].cap = Some(StrokeCap::TriangleArrow);
            assert!(!painted(&net), "the reversed point still lies at the zero-width tip");
        }
    }
}

#[test]
fn segment_stroke_reversing_the_last_edge_does_not_move_an_off_centre_point_arrow() {
    use figcraft_doc::{StrokeCap, WidthPoint, WidthProfile};
    let mut net = two_inks();
    net.vertices[2].cap = Some(StrokeCap::TriangleArrow);
    let profile = WidthProfile { points: vec![WidthPoint::from_sides(0.0, 0.0, 2.0), WidthPoint::from_sides(1.0, 0.0, 2.0)] };
    let props = StrokeProps { weight: 10.0, width_profile: Some(profile), align: StrokeAlign::Center, ..Default::default() };
    let whole = crate::stroke_outline_of(&net.stroke_path(), &props, false, Some(&net));
    net.segments[1] = Segment { stroke: net.segments[1].stroke, ..Segment::line(2, 1) };
    let parts = crate::segment_outlines(&net, &props, true);
    for y in [-12.0, 12.0] {
        let p = Point::new(85.0, y);
        assert_eq!(parts.iter().any(|(_, path)| path.winding(p) != 0), whole.winding(p) != 0, "{p:?}");
    }
}

#[test]
fn segment_stroke_brush_arrow_covers_the_ribbon_without_cancelling_it() {
    let mut net = two_inks();
    net.vertices[2].cap = Some(figcraft_doc::StrokeCap::TriangleArrow);
    let props = StrokeProps { weight: 10.0, brush: Some(figcraft_doc::Brush::new("ribbon")), align: StrokeAlign::Center, ..Default::default() };
    let parts = crate::segment_outlines(&net, &props, true);
    for p in [Point::new(75.0, 1.0), Point::new(95.0, 1.0)] {
        assert!(parts.iter().any(|(_, path)| path.winding(p) != 0), "missing ink at {p:?}");
    }
}

#[test]
fn segment_stroke_brush_turns_require_two_painted_edges() {
    use figcraft_doc::{SegmentStroke, StrokeJoin, color::Color};
    let props = StrokeProps { weight: 10.0, brush: Some(figcraft_doc::Brush::new("taper")), align: StrokeAlign::Center, ..Default::default() };
    let mut net = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(50.0, 0.0), Point::new(50.0, 50.0)], false);
    net.vertices[1].join = Some(StrokeJoin::Round);
    let turn = Point::new(51.0, -1.0);
    for (color, painted) in [(Color::TRANSPARENT, false), (Color::BLACK, true)] {
        net.segments[1].stroke = Some(SegmentStroke { color: Some(color), weight: None });
        let parts = crate::segment_outlines(&net, &props, true);
        assert_eq!(parts.iter().any(|(_, path)| path.winding(turn) != 0), painted, "painted={painted}");
    }
    // At a closed seam, the first painted edge must also check its predecessor.
    let props = StrokeProps { brush: Some(figcraft_doc::Brush::new("ribbon")), ..props };
    let mut net = VectorNetwork::from_points(&[Point::ZERO, Point::new(50.0, 0.0), Point::new(50.0, 50.0), Point::new(0.0, 50.0)], true);
    net.vertices[0].join = Some(StrokeJoin::Round);
    for (color, painted) in [(Color::TRANSPARENT, false), (Color::BLACK, true)] {
        net.segments[3].stroke = Some(SegmentStroke { color: Some(color), weight: None });
        let parts = crate::segment_outlines(&net, &props, true);
        assert_eq!(parts.iter().any(|(_, p)| p.winding(Point::new(-1.0, -1.0)) != 0), painted, "seam painted={painted}");
    }
}

#[test]
fn segment_stroke_keeps_the_brush_and_pressure_along_the_original_run() {
    let mut net = two_inks();
    net.segments[1] = Segment::line(2, 1);
    for preset in ["taper", "ribbon", "dots"] {
        for reversed in [false, true] {
            let mut brush = figcraft_doc::Brush::new(preset);
            brush.reversed = reversed;
            let props = StrokeProps {
                weight: 12.0,
                brush: Some(brush),
                align: StrokeAlign::Center,
                width_profile: Some(figcraft_doc::WidthProfile::new([(0.0, 0.1), (1.0, 2.0)])),
                ..Default::default()
            };
            let plain = crate::stroke_outline_of(&net.stroke_path(), &props, false, Some(&net));
            let areas = crate::segment_outlines(&net, &props, true);
            for x in [6.5, 23.5, 38.5, 49.5, 50.5, 61.5, 73.5, 92.5] {
                for y in [0.2, 0.8, 1.8, 3.1, 4.7, 6.8, 8.7] {
                    let at = Point::new(x, y);
                    let ink = areas.iter().any(|(_, path)| path.winding(at) != 0);
                    assert_eq!(ink, plain.winding(at) != 0, "{preset} at {at:?}, reversed={reversed}");
                }
            }
        }
    }
}

#[test]
fn segment_stroke_scatter_shares_the_copy_budget_across_colours() {
    use figcraft_geom::kurbo::PathEl;
    let mut net = two_inks();
    net.scale(10_000.0, 1.0);
    let props = StrokeProps { weight: 1.0, brush: Some(figcraft_doc::Brush::new("dots")), align: StrokeAlign::Center, ..Default::default() };
    let copies = |p: &BezPath| p.elements().iter().filter(|e| matches!(e, PathEl::MoveTo(_))).count();
    let plain = crate::stroke_outline_of(&net.stroke_path(), &props, false, Some(&net));
    let areas = crate::segment_outlines(&net, &props, true);
    assert_eq!(areas.iter().map(|(_, p)| copies(p)).sum::<usize>(), copies(&plain));
    assert!(areas.iter().all(|(_, p)| copies(p) > 0));
}

#[test]
fn segment_stroke_keeps_the_brush_continuous_when_dashes_are_set() {
    let mut props = StrokeProps { weight: 8.0, brush: Some(figcraft_doc::Brush::new("ribbon")), align: StrokeAlign::Center, ..Default::default() };
    let net = two_inks();
    let solid = crate::segment_outlines(&net, &props, true);
    assert!(!solid.is_empty());
    props.dashes = vec![10.0, 10.0];
    let dashed = crate::segment_outlines(&net, &props, true);
    assert!(solid == dashed, "a brush ignores the layer dash settings");
}

#[test]
fn segment_stroke_wobbles_the_entire_run_before_dashing() {
    let props = StrokeProps {
        weight: 2.0,
        align: StrokeAlign::Center,
        dashes: vec![12.0, 6.0],
        dynamic: Some(Box::new(figcraft_doc::DynamicStroke { frequency: 10.0, wiggle: 5.0, smoothing: 0.5 })),
        ..Default::default()
    };
    let net = two_inks();
    let plain = crate::stroke_outline_of(&net.stroke_path(), &props, false, Some(&net));
    let areas = crate::segment_outlines(&net, &props, true);
    // Compare the centre of each painted band away from the split and from its caps.
    let mut samples = 0;
    for x in (2..98).filter(|x| !(48..=52).contains(x)) {
        for y in -6..=6 {
            let at = Point::new(f64::from(x), f64::from(y));
            if [(-0.5, 0.0), (0.5, 0.0), (0.0, -0.5), (0.0, 0.5)].into_iter().all(|d| plain.winding(at + d) != 0) {
                samples += 1;
                assert!(areas.iter().any(|(_, path)| path.winding(at) != 0), "the stroke left {at:?}");
            }
        }
    }
    assert!(samples > 30);
}

#[test]
fn a_line_through_the_fill_keeps_its_parts_outside_it() {
    for align in [StrokeAlign::Inside, StrokeAlign::Outside] {
        let area = stroke(&square_and_line((-20.0, 50.0), (120.0, 50.0)), align);
        for x in [-10.0, 50.0, 110.0] {
            assert!(painted(&area, x, 51.4), "{align:?}: the line is missing at {x}");
            assert!(!painted(&area, x, 53.2), "{align:?}: the line is thicker than its weight at {x}");
        }
    }
}

#[test]
fn a_line_close_to_the_outline_keeps_its_whole_stroke() {
    // One unit inside the top edge, at a weight of 4: a unit of the stroke lies outside the square.
    let area = stroke(&square_and_line((20.0, 1.0), (80.0, 1.0)), StrokeAlign::Inside);
    assert!(painted(&area, 50.0, -0.5));
    assert!(!painted(&area, 50.0, -1.5) && !painted(&area, 10.0, -0.5));
}

#[test]
fn segment_stroke_keeps_round_caps_at_a_junction_of_inherited_edges() {
    use figcraft_doc::{SegmentStroke, StrokeCap};
    let mut net = VectorNetwork {
        vertices: [(0.0, 0.0), (50.0, 1.0), (50.0, 0.0), (50.0, -1.0), (60.0, 5.0), (80.0, 5.0)].map(|(x, y)| Vertex::new(x, y)).into(),
        segments: vec![Segment::line(0, 1), Segment::line(0, 2), Segment::line(0, 3), Segment::line(4, 5)],
        regions: vec![],
    };
    net.segments[3].stroke = Some(SegmentStroke { color: None, weight: Some(2.0) });
    let props = StrokeProps { weight: 8.0, cap_start: StrokeCap::Round, cap_end: StrokeCap::Round, ..Default::default() };
    let covered = |path: &BezPath| path.winding(Point::new(-3.0, 0.0)) != 0;
    assert!(covered(&crate::stroke_outline_of(&net.stroke_path(), &props, false, Some(&net))));
    assert!(crate::segment_outlines(&net, &props, true).iter().any(|(_, path)| covered(path)));
}

#[test]
fn a_loop_the_fill_rule_does_not_cut_out_is_a_line_in_the_fill() {
    // Two squares that turn the same way, one in the other: the non-zero rule fills both, so the
    // inner one bounds nothing. And a tail, so not every segment is in a loop once.
    let at = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0), (30.0, 30.0), (70.0, 30.0), (70.0, 70.0), (30.0, 70.0), (160.0, -60.0)];
    let vertices: Vec<Vertex> = at.iter().map(|(x, y)| Vertex::new(*x, *y)).collect();
    let mut segments: Vec<Segment> =
        [(0, 1), (1, 2), (2, 3), (3, 0), (4, 5), (5, 6), (6, 7), (7, 4)].iter().map(|(a, b)| Segment::line(*a, *b)).collect();
    for tail in [false, true] {
        if tail {
            segments.push(Segment::line(1, 8));
        }
        let net = VectorNetwork {
            vertices: vertices.clone(),
            segments: segments.clone(),
            regions: vec![Region { loops: vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]], ..Default::default() }],
        };
        assert_ne!(net.fill_path().winding(Point::new(50.0, 50.0)), 0, "the inner square is filled");
        let mut coloured = net.clone();
        coloured.segments[0].stroke = Some(figcraft_doc::SegmentStroke { weight: Some(6.0), color: None });
        for align in [StrokeAlign::Inside, StrokeAlign::Outside] {
            let props = StrokeProps { weight: 4.0, align, ..Default::default() };
            let parts = crate::segment_outlines(&coloured, &props, true);
            let ink = |y| parts.iter().any(|(_, area)| area.winding(Point::new(50.0, y)) != 0);
            assert!(ink(28.6) && ink(31.4), "{align:?}: keep the inner stroke");
            assert!(!ink(26.8) && !ink(33.2), "{align:?}: keep its weight");
        }
        for align in [StrokeAlign::Inside, StrokeAlign::Outside] {
            let area = stroke(&net, align);
            // The inner square's top edge, at y = 30.
            assert!(painted(&area, 50.0, 28.6) && painted(&area, 50.0, 31.4), "{align:?}, tail {tail}: the inner line is missing");
            assert!(!painted(&area, 50.0, 26.8) && !painted(&area, 50.0, 33.2), "{align:?}, tail {tail}: the inner line is too thick");
            // The outer square keeps its side.
            assert_eq!((painted(&area, 30.0, 2.0), painted(&area, 30.0, -2.0)), (align == StrokeAlign::Inside, align == StrokeAlign::Outside));
        }
    }
}

/// The square of 100 and more points and lines: `extra` points after the square's four, and
/// `lines` between points by number.
fn square_with(extra: &[(f64, f64)], lines: &[(usize, usize)]) -> VectorNetwork {
    let mut vertices: Vec<Vertex> = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)].iter().map(|(x, y)| Vertex::new(*x, *y)).collect();
    vertices.extend(extra.iter().map(|(x, y)| Vertex::new(*x, *y)));
    let mut segments = vec![Segment::line(0, 1), Segment::line(1, 2), Segment::line(2, 3), Segment::line(3, 0)];
    segments.extend(lines.iter().map(|(a, b)| Segment::line(*a, *b)));
    VectorNetwork { vertices, segments, regions: vec![Region { loops: vec![vec![0, 1, 2, 3]], ..Default::default() }] }
}

#[test]
fn shapes_far_apart_keep_their_aligned_strokes() {
    // Two squares of 10, two million units apart: what lies beside an edge is looked for a
    // little way off by the edge's own length, not by the size of the whole network.
    let far = 2_000_000.0;
    let at = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (far, 0.0), (far + 10.0, 0.0), (far + 10.0, 10.0), (far, 10.0)];
    let vertices: Vec<Vertex> = at.iter().map(|(x, y)| Vertex::new(*x, *y)).collect();
    let segments: Vec<Segment> =
        [(0, 1), (1, 2), (2, 3), (3, 0), (4, 5), (5, 6), (6, 7), (7, 4)].iter().map(|(a, b)| Segment::line(*a, *b)).collect();
    let net = VectorNetwork { vertices, segments, regions: vec![Region { loops: vec![vec![0, 1, 2, 3], vec![4, 5, 6, 7]], ..Default::default() }] };
    for align in [StrokeAlign::Inside, StrokeAlign::Outside] {
        let area = stroke(&net, align);
        for x in [5.0, far + 5.0] {
            assert_eq!(
                (painted(&area, x, 1.0), painted(&area, x, -1.0)),
                (align == StrokeAlign::Inside, align == StrokeAlign::Outside),
                "{align:?} at {x}"
            );
        }
    }
}

#[test]
fn lines_that_are_not_the_outline_keep_the_join_between_them() {
    // From the middle out through the right edge and up: the corner at (105, 50) lies outside
    // the fill, between a line that starts in it and one that doesn't.
    let net = square_with(&[(50.0, 50.0), (105.0, 50.0), (105.0, -50.0)], &[(4, 5), (5, 6)]);
    let props = StrokeProps { weight: 4.0, align: StrokeAlign::Inside, join: figcraft_doc::StrokeJoin::Round, ..Default::default() };
    let area = crate::stroke_outline_of(&net.stroke_path(), &props, true, Some(&net));
    assert!(painted(&area, 106.0, 51.0), "the round join");
    assert!(!painted(&area, 107.5, 52.5), "and no more than it");
}

#[test]
fn a_line_ending_on_the_outline_leaves_another_lines_stroke_whole() {
    // A branch from a point on the left edge, and a short line just inside that edge beside it,
    // a unit of whose stroke lies outside the square.
    let mut net = square_with(&[(0.0, 50.0), (40.0, 50.0), (1.0, 45.0), (1.0, 55.0)], &[(4, 5), (6, 7)]);
    // The point (0, 50) is on the outline: the left edge goes through it.
    net.segments[3] = Segment::line(3, 4);
    net.segments.push(Segment::line(4, 0));
    net.regions[0].loops = vec![vec![0, 1, 2, 3, 6]];
    let with_branch = stroke(&net, StrokeAlign::Inside);
    assert!(painted(&with_branch, -0.5, 50.0), "the short line's stroke beside the branch's end");
    assert!(painted(&with_branch, 20.0, 51.4) && !painted(&with_branch, 20.0, 53.2), "the branch");
}

#[test]
fn the_rows_give_the_fills_own_winding_numbers() {
    // A ring and a curved blob beside it, asked at a grid of points.
    let mut fill = figcraft_geom::kurbo::Circle::new((40.0, 40.0), 35.0).to_path(0.1);
    fill.extend(figcraft_geom::kurbo::Circle::new((40.0, 40.0), 12.0).to_path(0.1).reverse_subpaths());
    fill.extend(figcraft_geom::kurbo::Ellipse::new((130.0, 20.0), (30.0, 55.0), 0.4).to_path(0.1));
    let rows = crate::loose::Rows::new(&fill, 3000).unwrap();
    for i in 0..60 {
        for j in 0..50 {
            let p = Point::new(-10.0 + f64::from(i) * 3.37, -45.0 + f64::from(j) * 2.91);
            assert_eq!(rows.winding(p), fill.winding(p), "at {p:?}");
        }
    }
}

/// Rectangles `at` (x, y, width, height), all turning the same way, as one region's loops.
fn rectangles(at: &[(f64, f64, f64, f64)]) -> VectorNetwork {
    let (mut vertices, mut segments, mut loops) = (Vec::new(), Vec::new(), Vec::new());
    for (x, y, w, h) in at {
        let (v, s) = (vertices.len(), segments.len());
        vertices.extend([(*x, *y), (x + w, *y), (x + w, y + h), (*x, y + h)].iter().map(|(x, y)| Vertex::new(*x, *y)));
        segments.extend([(0, 1), (1, 2), (2, 3), (3, 0)].iter().map(|(a, b)| Segment::line(v + a, v + b)));
        loops.push(vec![s, s + 1, s + 2, s + 3]);
    }
    VectorNetwork { vertices, segments, regions: vec![Region { loops, ..Default::default() }] }
}

#[test]
fn thin_and_long_shapes_keep_their_aligned_strokes() {
    // Long and far across with another above it, and thin beside a far one: neither the
    // network's size, nor an edge's length, nor how far from the origin it lies says how thick
    // the shape beside the edge is. (x, the rectangle's thickness, the weight.)
    let long = rectangles(&[(0.0, 0.0, 2_000_000.0, 10.0), (0.0, 100.0, 2_000_000.0, 10.0)]);
    let flat = rectangles(&[(0.0, 0.0, 2_000_000.0, 0.1), (0.0, 100.0, 2_000_000.0, 0.1)]);
    let thin = rectangles(&[(0.0, 0.0, 10.0, 0.004), (2_000_000.0, 0.0, 10.0, 0.004)]);
    for (net, weight, x) in [(&long, 4.0, 1_000_000.0), (&flat, 0.04, 1_000_000.0), (&thin, 0.002, 5.0), (&thin, 0.002, 2_000_005.0)] {
        for align in [StrokeAlign::Inside, StrokeAlign::Outside] {
            let props = StrokeProps { weight, align, ..Default::default() };
            let area = crate::stroke_outline_of(&net.stroke_path(), &props, true, Some(net));
            let (within, beyond) = (painted(&area, x, weight / 4.0), painted(&area, x, -weight / 4.0));
            assert_eq!((within, beyond), (align == StrokeAlign::Inside, align == StrokeAlign::Outside), "{align:?}, weight {weight} at {x}");
        }
    }
}

#[test]
fn shapes_level_with_one_another_by_the_thousand_are_placed_by_their_loops() {
    // Every point would look at every side of every square: too many looks, and no rows.
    let squares: Vec<(f64, f64, f64, f64)> = (0..4000).map(|i| (f64::from(i) * 20.0, 0.0, 10.0, 10.0)).collect();
    let net = rectangles(&squares);
    assert!(crate::loose::Rows::new(&net.fill_path(), net.segments.len() * 2).is_none());
    // All of them outline by their loops: the plain clip aligns them.
    let props = StrokeProps { weight: 4.0, align: StrokeAlign::Inside, ..Default::default() };
    assert!(crate::loose::outline(&net, &props, StrokeAlign::Inside).is_none());
    // A few hundred get their rows, each square's sides in its own.
    let grid: Vec<(f64, f64, f64, f64)> = (0..400).map(|i| (f64::from(i % 20) * 20.0, f64::from(i / 20) * 20.0, 10.0, 10.0)).collect();
    let net = rectangles(&grid);
    assert!(crate::loose::Rows::new(&net.fill_path(), net.segments.len() * 2).is_some());
}

#[test]
fn a_wide_line_ending_on_the_outline_does_not_show_past_it() {
    // A branch from a point on the left edge, ten times its weight wide with square ends: its
    // end reaches 20 units past the edge.
    let mut net = square_with(&[(0.0, 50.0), (40.0, 50.0)], &[(4, 5)]);
    net.segments[3] = Segment::line(3, 4);
    net.segments.push(Segment::line(4, 0));
    net.regions[0].loops = vec![vec![0, 1, 2, 3, 5]];
    let wide = figcraft_doc::WidthProfile { points: [0.0, 1.0].iter().map(|t| figcraft_doc::WidthPoint { t: *t, scale: 10.0, bias: 0.0 }).collect() };
    let props = StrokeProps {
        weight: 4.0,
        align: StrokeAlign::Inside,
        cap_start: figcraft_doc::StrokeCap::Square,
        cap_end: figcraft_doc::StrokeCap::Square,
        width_profile: Some(wide),
        ..Default::default()
    };
    let area = crate::stroke_outline_of(&net.stroke_path(), &props, true, Some(&net));
    assert!(!painted(&area, -10.0, 50.0), "past the outline");
    assert!(painted(&area, 20.0, 60.0), "the branch, 40 wide");
}

/// Rectangles `at` (x, y, width, height), each its own region, as flatten leaves them.
fn regions(at: &[(f64, f64, f64, f64)]) -> VectorNetwork {
    apart(rectangles(at))
}

/// `net` with each loop of its one region a region of its own.
fn apart(mut net: VectorNetwork) -> VectorNetwork {
    let loops = std::mem::take(&mut net.regions[0].loops);
    net.regions = loops.into_iter().map(|lp| Region { loops: vec![lp], ..Default::default() }).collect();
    net
}

#[test]
fn regions_over_one_another_at_a_corner_stroke_their_shared_outline() {
    // Each square's corner is under the other's: no edge has its middle there, however small the
    // overlap is beside the squares. (Size, overlap, weight.)
    for (size, by, weight) in [(100.0, 10.0, 4.0), (1e6, 0.5, 0.1)] {
        let net = regions(&[(0.0, 0.0, size, size), (size - by, size - by, size, size)]);
        let props = StrokeProps { weight, align: StrokeAlign::Inside, ..Default::default() };
        let area = crate::stroke_outline_of(&net.stroke_path(), &props, true, Some(&net));
        // Beside the buried edge, further than the weight from where the edges cross.
        let (near, along) = (weight / 5.0, (by - weight) / 2.0);
        assert!(!painted(&area, size - near, size - along) && !painted(&area, size - along, size - near), "{size}: an edge under the other square");
        assert!(painted(&area, size - near, size / 2.0) && painted(&area, size / 2.0, size - near), "{size}: the outline");
    }
}

#[test]
fn regions_apart_with_curves_stroke_each_outline_on_its_own() {
    let mut path = figcraft_geom::kurbo::Circle::new((0.0, 0.0), 50.0).to_path(0.1);
    path.extend(figcraft_geom::kurbo::Circle::new((200.0, 0.0), 50.0).to_path(0.1));
    let net = apart(VectorNetwork::from_path(&path));
    let props = StrokeProps { weight: 4.0, align: StrokeAlign::Inside, ..Default::default() };
    assert!(crate::loose::outline(&net, &props, StrokeAlign::Inside).is_none());
}

#[test]
fn regions_over_one_another_keep_a_corners_own_join() {
    use figcraft_doc::StrokeJoin;
    let mut net = regions(&[(0.0, 0.0, 100.0, 100.0), (0.0, 30.0, 100.0, 100.0)]);
    net.vertices[0].join = Some(StrokeJoin::Round);
    let props = StrokeProps { weight: 10.0, align: StrokeAlign::Outside, join: StrokeJoin::Miter, ..Default::default() };
    let area = crate::stroke_outline_of(&net.stroke_path(), &props, true, Some(&net));
    assert!(painted(&area, -5.0, -5.0) && !painted(&area, -8.0, -8.0), "the corner's round join");
    assert!(painted(&area, 108.0, -8.0), "the layer's mitre at a corner without a join of its own");
}

#[test]
fn a_corner_regions_share_keeps_the_join_one_of_them_gives_it() {
    use figcraft_doc::StrokeJoin;
    // The second square's first point is the first's, without a join of its own.
    let mut net = regions(&[(0.0, 0.0, 100.0, 100.0), (0.0, 0.0, 50.0, 150.0)]);
    net.vertices[0].join = Some(StrokeJoin::Round);
    let props = StrokeProps { weight: 10.0, align: StrokeAlign::Outside, join: StrokeJoin::Miter, ..Default::default() };
    let area = crate::stroke_outline_of(&net.stroke_path(), &props, true, Some(&net));
    assert!(painted(&area, -5.0, -5.0) && !painted(&area, -8.0, -8.0), "the shared corner's round join");
}

#[test]
fn a_join_of_a_point_under_the_fill_stays_off_a_corner_close_by() {
    use figcraft_doc::StrokeJoin;
    // Far out, the second square's corner is half a unit inside the first's.
    let at = 1e9;
    let mut net = regions(&[(at, at, 100.0, 100.0), (at + 0.5, at + 0.5, 100.0, 100.0)]);
    net.vertices[4].join = Some(StrokeJoin::Round);
    let props = StrokeProps { weight: 10.0, align: StrokeAlign::Outside, join: StrokeJoin::Miter, ..Default::default() };
    let area = crate::stroke_outline_of(&net.stroke_path(), &props, true, Some(&net));
    assert!(painted(&area, at - 8.0, at - 8.0), "the first square's corner keeps the layer's mitre");
}

#[test]
fn regions_apart_by_the_thousand_are_not_unioned() {
    // Squares apart, each its own region: no two boxes meet, so no union of the whole fill.
    let squares: Vec<(f64, f64, f64, f64)> = (0..4000).map(|i| (f64::from(i % 64) * 20.0, f64::from(i / 64) * 20.0, 10.0, 10.0)).collect();
    let net = regions(&squares);
    let boxes = |net: &VectorNetwork| (0..net.regions.len()).map(|r| net.region_path(r).map(|p| (p, false))).collect::<Vec<_>>();
    assert!(!crate::loose::boxes_meet(&boxes(&net)));
    let props = StrokeProps { weight: 4.0, align: StrokeAlign::Inside, ..Default::default() };
    assert!(crate::loose::outline(&net, &props, StrokeAlign::Inside).is_none());
    // One more square over the last: two boxes meet.
    let mut over = squares.clone();
    over.push((625.0, 1245.0, 10.0, 10.0));
    assert!(crate::loose::boxes_meet(&boxes(&regions(&over))));
}

#[test]
fn boxes_in_a_column_by_the_thousand_are_apart_until_one_meets_another() {
    let boxes = |at: &[(f64, f64, f64, f64)]| -> Vec<_> {
        at.iter().map(|&(x, y, w, h)| Some((figcraft_geom::kurbo::Rect::new(x, y, x + w, y + h).to_path(0.1), false))).collect()
    };
    // Each box shares the sweep with every other: a sweep that looks at all of them is too slow.
    let mut column: Vec<(f64, f64, f64, f64)> = (0..100_000).map(|i| (0.0, f64::from(i) * 20.0, 10.0, 10.0)).collect();
    assert!(!crate::loose::boxes_meet(&boxes(&column)));
    // One further right reaching a box in the middle, and one only touching another.
    column.push((5.0, 1_000_005.0, 10.0, 10.0));
    assert!(crate::loose::boxes_meet(&boxes(&column)));
    assert!(crate::loose::boxes_meet(&boxes(&[(0.0, 0.0, 10.0, 10.0), (0.0, 50.0, 10.0, 10.0), (10.0, 30.0, 10.0, 10.0), (-20.0, 60.0, 20.0, 5.0)])));
}
