//! Where a border is hit is where it is painted: the engine's hit test (which cannot call the
//! renderer, a layer above it) agrees with the renderer's stroke area, point by point, except
//! within a pixel or two of the painted edge.

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, NodeId, NodeKind, StrokeAlign, StrokeJoin};
use figcraft_geom::kurbo::ParamCurveNearest;
use figcraft_geom::{CornerStyle, Point, Shape};

struct Case {
    size: (f64, f64),
    radius: f64,
    style: CornerStyle,
    smoothing: f64,
    sides: [f64; 4],
    align: StrokeAlign,
    join: StrokeJoin,
}

fn border(c: &Case) -> (Document, NodeId, NodeId) {
    let mut d = Document::new("x");
    let page = d.first_page().unwrap();
    let r = d.create(page, NodeKind::Rectangle, "R", 0.0, 0.0, c.size.0, c.size.1).unwrap();
    let n = d.get_mut(r).unwrap();
    n.fills.clear();
    n.strokes = vec![Paint::solid(Color::BLACK)];
    (n.stroke.weight, n.stroke.sides, n.stroke.align, n.stroke.join) = (1.0, Some(c.sides), c.align, c.join);
    (n.corners.radii, n.corners.style, n.corners.smoothing) = ([c.radius; 4], c.style, c.smoothing);
    (d, page, r)
}

/// The points of a grid round the box where hit testing and the painted area disagree.
fn disagreements(c: &Case) -> Vec<(f64, f64, bool)> {
    let (d, page, r) = border(c);
    let n = d.node(r).unwrap();
    let path = figcraft_doc::geometry::shape_path(n).unwrap();
    let area = crate::draw::stroke_area(n, &path, true);
    let reach = c.sides.into_iter().fold(0.0, f64::max) * 4.0 + 4.0;
    let near_edge = |p: Point| area.segments().any(|s| s.nearest(p, 0.01).distance_sq <= 2.5 * 2.5);
    let mut bad = Vec::new();
    let step = 3.1;
    let (mut y, mut x) = (-reach + 0.37, -reach);
    while y <= c.size.1 + reach {
        x = -reach + 0.41;
        while x <= c.size.0 + reach {
            let p = Point::new(x, y);
            if !near_edge(p) {
                // As the canvas fills it: per-side borders are even-odd, so where two contours
                // overlap nothing is painted.
                let painted = match crate::draw::stroke_rule(n, true) {
                    tiny_skia::FillRule::EvenOdd => area.winding(p) % 2 != 0,
                    _ => area.winding(p) != 0,
                };
                let hit = figcraft_doc::geometry::hit_leaf(&d, page, p, 0.0, None) == Some(r);
                if painted != hit {
                    bad.push((x, y, painted));
                }
            }
            x += step;
        }
        y += step;
    }
    let _ = x;
    bad
}

#[test]
fn a_border_is_hit_where_the_renderer_paints_it() {
    let mut cases = Vec::new();
    for align in [StrokeAlign::Inside, StrokeAlign::Center, StrokeAlign::Outside] {
        for join in [StrokeJoin::Miter, StrokeJoin::Bevel, StrokeJoin::Round] {
            cases.push(Case {
                size: (200.0, 100.0),
                radius: 40.0,
                style: CornerStyle::Chamfer,
                smoothing: 0.0,
                sides: [30.0, 60.0, 0.0, 0.0],
                align,
                join,
            });
            cases.push(Case { size: (200.0, 100.0), radius: 40.0, style: CornerStyle::Chamfer, smoothing: 0.0, sides: [10.0; 4], align, join });
        }
        cases.push(Case {
            size: (300.0, 300.0),
            radius: 60.0,
            style: CornerStyle::Round,
            smoothing: 1.0,
            sides: [0.0, 0.0, 6.0, 0.0],
            align,
            join: StrokeJoin::Miter,
        });
        cases.push(Case {
            size: (300.0, 200.0),
            radius: 50.0,
            style: CornerStyle::Round,
            smoothing: 0.6,
            sides: [4.0, 8.0, 12.0, 16.0],
            align,
            join: StrokeJoin::Miter,
        });
        cases.push(Case {
            size: (300.0, 200.0),
            radius: 50.0,
            style: CornerStyle::Round,
            smoothing: 0.0,
            sides: [4.0, 8.0, 12.0, 16.0],
            align,
            join: StrokeJoin::Miter,
        });
    }
    // Square corners paint a strip per side, as wide as it says: more than the box is high too,
    // and where two strips overlap nothing is painted.
    for align in [StrokeAlign::Inside, StrokeAlign::Center, StrokeAlign::Outside] {
        for sides in [[0.0, 0.0, 80.0, 0.0], [40.0, 0.0, 40.0, 0.0], [20.0, 70.0, 20.0, 10.0], [0.0, 90.0, 0.0, 90.0]] {
            cases.push(Case { size: (100.0, 60.0), radius: 0.0, style: CornerStyle::Round, smoothing: 0.0, sides, align, join: StrokeJoin::Miter });
        }
    }
    let mut report = Vec::new();
    for (k, c) in cases.iter().enumerate() {
        let bad = disagreements(c);
        if !bad.is_empty() {
            report.push(format!(
                "case {k} ({:?} {:?} {:?} smoothing {} sides {:?}): {} points, first {:?}",
                c.style,
                c.align,
                c.join,
                c.smoothing,
                c.sides,
                bad.len(),
                &bad[..bad.len().min(3)]
            ));
        }
    }
    assert!(report.is_empty(), "{}", report.join("\n"));
}

/// The same for a frame's single-width border outside its box (inside it, a frame is hit across
/// its whole box).
#[test]
fn a_frames_outer_border_is_hit_where_the_renderer_paints_it() {
    let mut report = Vec::new();
    for align in [StrokeAlign::Center, StrokeAlign::Outside] {
        for join in [StrokeJoin::Miter, StrokeJoin::Bevel, StrokeJoin::Round] {
            for limit in [1.1, 4.0] {
                for (radius, smoothing, dashes) in [
                    (0.0, 0.0, vec![]),
                    (20.0, 0.0, vec![]),
                    (60.0, 0.0, vec![]),
                    (60.0, 1.0, vec![]),
                    // Dash gaps are not painted.
                    (0.0, 0.0, vec![10.0, 30.0]),
                    (20.0, 0.0, vec![6.0, 6.0, 24.0]),
                ] {
                    let mut d = Document::new("x");
                    let page = d.first_page().unwrap();
                    let f = d.create(page, NodeKind::Frame, "F", 0.0, 0.0, 200.0, 140.0).unwrap();
                    let n = d.get_mut(f).unwrap();
                    n.fills.clear();
                    n.strokes = vec![Paint::solid(Color::BLACK)];
                    (n.stroke.weight, n.stroke.align, n.stroke.join, n.stroke.miter_limit) = (14.0, align, join, limit);
                    (n.corners.radii, n.corners.smoothing) = ([radius; 4], smoothing);
                    n.stroke.dashes = dashes.clone();
                    let n = d.node(f).unwrap();
                    let path = figcraft_doc::geometry::shape_path(n).unwrap();
                    let area = crate::draw::stroke_area(n, &path, true);
                    let near_edge = |p: Point| area.segments().any(|s| s.nearest(p, 0.01).distance_sq <= 2.5 * 2.5);
                    let mut bad = Vec::new();
                    let mut y = -60.37;
                    while y <= 200.0 {
                        let mut x = -60.41;
                        while x <= 260.0 {
                            let p = Point::new(x, y);
                            let in_box = (0.0..=200.0).contains(&x) && (0.0..=140.0).contains(&y);
                            if !in_box && !near_edge(p) {
                                let painted = area.winding(p) != 0;
                                let hit = figcraft_doc::geometry::hit_leaf(&d, page, p, 0.0, None) == Some(f);
                                if painted != hit {
                                    bad.push((x, y, painted));
                                }
                            }
                            x += 3.1;
                        }
                        y += 3.1;
                    }
                    if !bad.is_empty() {
                        report.push(format!(
                            "{align:?} {join:?} limit {limit} radius {radius} smoothing {smoothing} dashes {dashes:?}: {} points, first {:?}",
                            bad.len(),
                            &bad[..bad.len().min(3)]
                        ));
                    }
                }
            }
        }
    }
    assert!(report.is_empty(), "{}", report.join("\n"));
}
