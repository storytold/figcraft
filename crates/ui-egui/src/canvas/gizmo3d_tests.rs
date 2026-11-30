//! The 3D transform gizmo: its ring and axes follow the layer's projected 3D shape, and the
//! effect's origin moves it with the pivot.

use egui::{Pos2, Shape};
use figcraft_doc::{Document, NodeId};
use figcraft_engine::Session;
use figcraft_geom::Point;
use serde_json::{Value, json};

use super::gizmo3d::gizmo_shapes;
use crate::layers_drag_tests::Ui;

fn id(v: Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// A plain 300 × 300 rectangle at the page origin.
fn rectangle(s: &mut Session) -> NodeId {
    id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 300, "height": 300})).unwrap())
}

/// Add a 3D transform effect to `n` and set its rotation and origin.
fn transform(s: &mut Session, n: NodeId, rotation: [f64; 3], origin: [f64; 2]) {
    s.execute("effect.add", &json!({"ids": [n], "type": "transform3D"})).unwrap();
    let effect = json!({"type": "transform3D", "rotation": rotation, "depth": 0.0, "origin": origin, "backface": true});
    s.execute("effect.set", &json!({"ids": [n], "index": 0, "effect": effect})).unwrap();
}

/// The ring's screen points (the gizmo's first shape).
fn ring_points(shapes: &[Shape]) -> Vec<Pos2> {
    match shapes.first() {
        Some(Shape::Path(path)) => path.points.clone(),
        other => panic!("the first gizmo shape is the ring, got {other:?}"),
    }
}

/// The screen bounds of `points`: left, top, width and height.
fn bounds(points: &[Pos2]) -> (f32, f32, f32, f32) {
    let xs = points.iter().map(|p| p.x);
    let ys = points.iter().map(|p| p.y);
    let (x0, x1) = xs.fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(x), b.max(x)));
    let (y0, y1) = ys.fold((f32::MAX, f32::MIN), |(a, b), y| (a.min(y), b.max(y)));
    (x0, y0, x1 - x0, y1 - y0)
}

/// The middle of the ring on screen (its bounds' centre: the ring has points on both axes).
fn ring_centre(shapes: &[Shape]) -> Pos2 {
    let (x, y, w, h) = bounds(&ring_points(shapes));
    Pos2::new(x + w / 2.0, y + h / 2.0)
}

/// `n`'s box on screen, at the transform the canvas draws with.
fn screen_box(app: &crate::FigApp, doc: &Document, n: NodeId) -> (f32, f32, f32, f32) {
    let node = doc.node(n).unwrap();
    let world = doc.world_render_transform(n);
    let corners = [Point::new(0.0, 0.0), Point::new(node.width, 0.0), Point::new(node.width, node.height), Point::new(0.0, node.height)].map(|p| {
        let q = world * p;
        app.to_screen(q.x, q.y)
    });
    bounds(&corners)
}

#[test]
fn a_layer_without_a_3d_transform_effect_has_no_gizmo() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    let u = Ui::new(s);
    let doc = u.app.session.doc().unwrap().clone();
    assert!(gizmo_shapes(&u.app, &doc, n).is_empty(), "a plain rectangle has no 3D gizmo");
}

#[test]
fn a_hidden_layer_has_no_gizmo() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("node.set", &json!({"id": n, "props": {"visible": false}})).unwrap();
    let u = Ui::new(s);
    let doc = u.app.session.doc().unwrap().clone();
    assert!(gizmo_shapes(&u.app, &doc, n).is_empty(), "a hidden layer draws no gizmo");
}

#[test]
fn a_tilted_layer_gets_a_ring_and_two_axes() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [45.0, 0.0, 0.0], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let u = Ui::new(s);
    let doc = u.app.session.doc().unwrap().clone();
    let shapes = gizmo_shapes(&u.app, &doc, n);
    assert_eq!(shapes.len(), 3, "the ring and one axis each way");
    assert!(ring_points(&shapes).len() > 8, "the ring is a projected circle, not a segment");
    assert!(matches!(shapes.get(1), Some(Shape::LineSegment { .. })), "the horizontal axis is a line");
    assert!(matches!(shapes.get(2), Some(Shape::LineSegment { .. })), "the vertical axis is a line");
}

/// A 45° X rotation foreshortens the ring vertically: it is an ellipse, not the flat circle the
/// untransformed layer would have.
#[test]
fn the_projected_ring_follows_the_tilt() {
    let mut s = Session::new();
    let flat = rectangle(&mut s);
    transform(&mut s, flat, [0.0; 3], [50.0, 50.0]);
    let tilted = rectangle(&mut s);
    transform(&mut s, tilted, [45.0, 0.0, 0.0], [50.0, 50.0]);
    let u = Ui::new(s);
    let doc = u.app.session.doc().unwrap().clone();
    let (_, _, flat_w, flat_h) = bounds(&ring_points(&gizmo_shapes(&u.app, &doc, flat)));
    let (_, _, tilt_w, tilt_h) = bounds(&ring_points(&gizmo_shapes(&u.app, &doc, tilted)));
    assert!((flat_w - flat_h).abs() < flat_w * 0.02, "the flat ring is a circle: {flat_w} by {flat_h}");
    assert!(tilt_h < tilt_w * 0.85, "the 45° ring is shorter than it is wide: {tilt_w} by {tilt_h}");
    assert!(tilt_h > tilt_w * 0.5, "the 45° ring keeps the layer's height less of its width: {tilt_w} by {tilt_h}");
}

/// Origin X = 0% puts the gizmo on the layer's left edge; 50% keeps it in the middle.
#[test]
fn origin_x_moves_the_gizmo_toward_the_left_edge() {
    let mut s = Session::new();
    let centred = rectangle(&mut s);
    transform(&mut s, centred, [0.0; 3], [50.0, 50.0]);
    let left = rectangle(&mut s);
    transform(&mut s, left, [0.0; 3], [0.0, 50.0]);
    let u = Ui::new(s);
    let doc = u.app.session.doc().unwrap().clone();
    let middle = ring_centre(&gizmo_shapes(&u.app, &doc, centred));
    let at_left = ring_centre(&gizmo_shapes(&u.app, &doc, left));
    let (box_left, ..) = screen_box(&u.app, &doc, left);
    assert!(at_left.x < middle.x - 40.0, "0% moves the gizmo left of the centre: {} then {}", at_left.x, middle.x);
    assert!((at_left.x - box_left).abs() < 1.0, "0% sits on the layer's left edge: {} against {box_left}", at_left.x);
}
