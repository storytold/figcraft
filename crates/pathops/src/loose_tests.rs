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
