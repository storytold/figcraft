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
