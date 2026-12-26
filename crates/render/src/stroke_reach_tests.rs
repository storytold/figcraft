//! What a stroke paints stays within the bounds an export and a redraw go by: square dash ends
//! that stand out round a curve, brush shapes past half the weight and brush copies that stray
//! further than a width profile thins them included.

use figcraft_color::{Color, Paint};
use figcraft_doc::{Brush, Document, Node, NodeKind, StrokeAlign, StrokeCap, StrokeJoin, WidthProfile};

use super::*;

/// How many pixels `kind` (at (200, 200), `size` square) with a 40-unit stroke styled by `style`
/// paints more than a pixel outside its export bounds, on a 600 × 600 view.
fn painted_outside(kind: &NodeKind, size: f64, align: StrokeAlign, miter_limit: f64, style: fn(&mut Node)) -> usize {
    let mut d = Document::new("reach");
    let p = d.first_page().unwrap();
    let n = d.create(p, kind.clone(), "S", 200.0, 200.0, size, size).unwrap();
    let node = d.get_mut(n).unwrap();
    node.fills.clear();
    node.corners.radii = [30.0; 4];
    node.strokes = vec![Paint::solid(Color::WHITE)];
    (node.stroke.weight, node.stroke.align, node.stroke.join, node.stroke.miter_limit) = (40.0, align, StrokeJoin::Miter, miter_limit);
    style(node);
    let b = crate::export_bounds(&d, n).unwrap();
    let mut pix = Pixmap::new(600, 600).unwrap();
    render_nodes_into(&d, &[n], &View { origin: (0.0, 0.0), scale: 1.0, width: 600, height: 600 }, &mut pix);
    let (xs, ys) = (b.x0 - 1.0..=b.x1 + 1.0, b.y0 - 1.0..=b.y1 + 1.0);
    let inside = |i: usize| xs.contains(&((i % 600) as f64 + 0.5)) && ys.contains(&((i / 600) as f64 + 0.5));
    pix.data().chunks(4).enumerate().filter(|(i, p)| p[3] > 0 && !inside(*i)).count()
}

#[test]
fn a_stroke_with_corners_paints_within_its_bounds() {
    type Style = fn(&mut Node);
    let strokes: [(&str, Style); 4] = [
        ("square dash ends", |n| (n.stroke.dashes, n.stroke.dash_cap) = (vec![30.0, 30.0], Some(StrokeCap::Square))),
        ("short square dashes", |n| (n.stroke.dashes, n.stroke.dash_cap) = (vec![1.0, 7.0], Some(StrokeCap::Square))),
        ("the ink brush", |n| n.stroke.brush = Some(Brush::new("ink"))),
        ("a thinned scatter brush", |n| {
            n.stroke.brush = Some(Brush { scatter: 1.0, ..Brush::new("dots") });
            n.stroke.width_profile = Some(WidthProfile::new([(0.0, 0.5), (1.0, 0.5)]));
        }),
    ];
    let circle = NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 };
    let shapes = [(&circle, 200.0), (&circle, 30.0), (&NodeKind::Rectangle, 200.0), (&NodeKind::Star { count: 5, inner_ratio: 0.4 }, 200.0)];
    for (kind, size) in shapes {
        for (name, style) in strokes {
            for align in [StrokeAlign::Center, StrokeAlign::Outside] {
                for miter_limit in [4.0, 1.0] {
                    let outside = painted_outside(kind, size, align, miter_limit, style);
                    assert_eq!(outside, 0, "{kind:?} {size}, {name}, {align:?}, mitre limit {miter_limit}");
                }
            }
        }
    }
}

/// A border with a width for each side runs along corners smoothed on each side as far as it has
/// room, not past them.
#[test]
fn a_border_by_side_follows_corners_smoothed_by_side() {
    let mut d = Document::new("capsule");
    let page = d.first_page().unwrap();
    let id = d.create(page, NodeKind::Rectangle, "R", 10.0, 10.0, 100.0, 40.0).unwrap();
    let n = d.get_mut(id).unwrap();
    (n.corners.radii, n.corners.smoothing, n.corners.smooth_by_side) = ([20.0; 4], 0.6, true);
    let draw = |d: &Document| {
        let opts = Options { background: Some(Color::TRANSPARENT), ..Default::default() };
        render_view(d, page, &View { origin: (0.0, 0.0), scale: 2.0, width: 240, height: 120 }, &opts).unwrap()
    };
    d.get_mut(id).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    let shape = draw(&d);
    let n = d.get_mut(id).unwrap();
    (n.fills, n.strokes) = (vec![], vec![Paint::solid(Color::BLACK)]);
    (n.stroke.align, n.stroke.sides) = (figcraft_doc::StrokeAlign::Inside, Some([1.0, 2.0, 3.0, 4.0]));
    let border = draw(&d);
    assert!(border.pixels().iter().any(|p| p.alpha() == 255));
    let past = shape.pixels().iter().zip(border.pixels()).map(|(s, b)| b.alpha().saturating_sub(s.alpha())).max().unwrap();
    // The sides are cut from the shape's outline, which moves its edge by an eighth of a pixel.
    assert!(past <= 48, "the border passes the shape by {past} of 255");
}

/// A side's border wider than half the box is painted at its whole width.
#[test]
fn a_thick_border_on_one_side_of_corners_smoothed_by_side_is_whole() {
    use figcraft_geom::Shape;
    let mut d = Document::new("capsule");
    let p = d.first_page().unwrap();
    let id = d.create(p, NodeKind::Rectangle, "Box", 0.0, 0.0, 100.0, 40.0).unwrap();
    let n = d.get_mut(id).unwrap();
    (n.corners.radii, n.corners.smoothing, n.corners.smooth_by_side) = ([20.0; 4], 0.6, true);
    n.strokes = vec![Paint::solid(Color::BLACK)];
    n.stroke.align = StrokeAlign::Inside;
    for (side, inside, past) in
        [(0, (50.0, 25.0), (50.0, 32.0)), (1, (75.0, 20.0), (45.0, 20.0)), (2, (50.0, 15.0), (50.0, 8.0)), (3, (25.0, 20.0), (55.0, 20.0))]
    {
        let n = d.get_mut(id).unwrap();
        let mut sides = [0.0; 4];
        sides[side] = if side % 2 == 0 { 30.0 } else { 50.0 };
        n.stroke.sides = Some(sides);
        let area = crate::draw::stroke_area(n, &figcraft_doc::geometry::shape_path(n).unwrap(), true);
        assert!(area.contains(inside.into()) && !area.contains(past.into()), "side {side}");
        assert!(!area.contains((0.5, 0.5).into()) && !area.contains((99.5, 39.5).into()), "side {side}: the corners stay round");
    }
}
