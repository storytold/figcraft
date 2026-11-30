//! The 3D transform gizmo: a sphere on the effect's origin with a ring for each rotation axis,
//! each ring draggable to turn its own rotation.

use egui::{Pos2, Shape, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use figcraft_geom::Point;
use serde_json::{Value, json};

use super::gizmo3d::{Geometry, gizmo_shapes, projected};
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

/// The screen bounds of `points`: left, top, width and height.
fn bounds(points: &[Pos2]) -> (f32, f32, f32, f32) {
    let xs = points.iter().map(|p| p.x);
    let ys = points.iter().map(|p| p.y);
    let (x0, x1) = xs.fold((f32::MAX, f32::MIN), |(a, b), x| (a.min(x), b.max(x)));
    let (y0, y1) = ys.fold((f32::MAX, f32::MIN), |(a, b), y| (a.min(y), b.max(y)));
    (x0, y0, x1 - x0, y1 - y0)
}

/// `n`'s gizmo as the app now draws and hit-tests it.
fn geometry(u: &Ui, n: NodeId) -> Geometry {
    let doc = u.app.session.doc().unwrap().clone();
    projected(&u.app, &doc, n).expect("the layer's gizmo shows")
}

/// `n`'s own 3D rotation.
fn rotation(u: &Ui, n: NodeId) -> [f64; 3] {
    u.app.session.doc().unwrap().node(n).unwrap().transform_3d().unwrap().rotation
}

/// `p` turned a quarter turn clockwise around `centre` on screen.
fn clockwise(p: Pos2, centre: Pos2) -> Pos2 {
    let arm = p - centre;
    centre + vec2(-arm.y, arm.x)
}

/// Press at `from`, drag to `to` in steps and release.
fn drag(u: &mut Ui, from: Pos2, to: Pos2) {
    u.drag_to(from, to);
    u.button(to, false);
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

/// The gizmo draws a sphere (its fill and its border) and one closed ring for each rotation axis.
#[test]
fn a_layer_with_a_3d_effect_gets_a_sphere_and_three_rings() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [45.0, 0.0, 0.0], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let u = Ui::new(s);
    let doc = u.app.session.doc().unwrap().clone();
    let shapes = gizmo_shapes(&u.app, &doc, n);
    assert_eq!(shapes.len(), 5, "the sphere's fill and border, then one ring each way");
    assert!(matches!(shapes[0], Shape::Circle(_)), "the sphere's fill is a circle");
    assert!(matches!(shapes[1], Shape::Circle(_)), "the sphere's border is a circle");
    for (i, ring) in shapes[2..].iter().enumerate() {
        match ring {
            Shape::Path(path) => assert!(path.points.len() > 8, "ring {i} is a smooth closed line"),
            other => panic!("ring {i} is a closed line, got {other:?}"),
        }
    }
}

/// The sphere and every ring share the effect's projected origin, and the rings wrap the sphere:
/// each passes inside it and reaches its edge.
#[test]
fn the_sphere_and_rings_are_centred_on_the_projected_origin() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [15.0, 25.0, 35.0], [30.0, 70.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let u = Ui::new(s);
    let doc = u.app.session.doc().unwrap().clone();
    let node = doc.node(n).unwrap();
    let origin = doc.world_render_transform(n) * Point::new(node.width * 0.3, node.height * 0.7);
    let expected = u.app.to_screen(origin.x, origin.y);
    let g = geometry(&u, n);
    assert!((g.centre - expected).length() < 0.5, "the sphere sits on the effect's origin: {:?} against {expected:?}", g.centre);
    for (i, ring) in g.rings.iter().enumerate() {
        let far = ring.iter().map(|p| (*p - g.centre).length()).fold(f32::MIN, f32::max);
        assert!((far - g.radius).abs() < 1.0, "ring {i} reaches the sphere's edge: {far} against {}", g.radius);
    }
    for (i, ring) in g.rings[..2].iter().enumerate() {
        let near = ring.iter().map(|p| (*p - g.centre).length()).fold(f32::MAX, f32::min);
        assert!(near < g.radius * 0.5, "ring {i} passes inside the sphere: {near} against {}", g.radius);
    }
}

/// The X ring is the tall one, the Y ring the wide one, and the Z ring is the sphere's circle.
#[test]
fn the_x_y_and_z_rings_have_their_own_orientations() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let u = Ui::new(s);
    let g = geometry(&u, n);
    let (_, _, xw, xh) = bounds(&g.rings[0]);
    assert!(xh > xw * 2.0, "the X ring is a vertical ellipse: {xw} by {xh}");
    let (_, _, yw, yh) = bounds(&g.rings[1]);
    assert!(yw > yh * 2.0, "the Y ring is a horizontal ellipse: {yw} by {yh}");
    let (_, _, zw, zh) = bounds(&g.rings[2]);
    assert!((zw - zh).abs() < (zw + zh) * 0.01, "the Z ring is a circle: {zw} by {zh}");
}

/// A layer too small for a quarter of its side still gets the 12-point sphere.
#[test]
fn a_tiny_layer_keeps_the_radius_floor() {
    let mut s = Session::new();
    let n = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap());
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let u = Ui::new(s);
    assert!(geometry(&u, n).radius >= 12.0 - 1e-3, "a tiny layer's sphere keeps the 12-point floor");
}

/// A clockwise quarter turn of the X ring turns Rotation X only.
#[test]
fn dragging_the_x_ring_turns_only_rotation_x() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [10.0, 20.0, 30.0], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    let g = geometry(&u, n);
    let start = g.rings[0][12];
    drag(&mut u, start, clockwise(start, g.centre));

    let r = rotation(&u, n);
    assert!((r[0] - 100.0).abs() < 1.0, "a clockwise quarter turn adds 90° to Rotation X: {r:?}");
    assert_eq!([r[1], r[2]], [20.0, 30.0], "Rotation Y and Z are untouched: {r:?}");
}

/// A clockwise quarter turn of the Y ring turns Rotation Y only.
#[test]
fn dragging_the_y_ring_turns_only_rotation_y() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [10.0, 20.0, 30.0], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    let g = geometry(&u, n);
    let start = g.rings[1][12];
    drag(&mut u, start, clockwise(start, g.centre));

    let r = rotation(&u, n);
    assert!((r[1] - 110.0).abs() < 1.0, "a clockwise quarter turn adds 90° to Rotation Y: {r:?}");
    assert_eq!([r[0], r[2]], [10.0, 30.0], "Rotation X and Z are untouched: {r:?}");
}

/// A clockwise quarter turn of the Z ring turns Rotation Z only.
#[test]
fn dragging_the_z_ring_turns_only_rotation_z() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [10.0, 20.0, 30.0], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    let g = geometry(&u, n);
    let start = g.rings[2][12];
    drag(&mut u, start, clockwise(start, g.centre));

    let r = rotation(&u, n);
    assert!((r[2] - 120.0).abs() < 1.0, "a clockwise quarter turn adds 90° to Rotation Z: {r:?}");
    assert_eq!([r[0], r[1]], [10.0, 20.0], "Rotation X and Y are untouched: {r:?}");
}

/// The whole drag is one interaction: one undo step puts the rotation back.
#[test]
fn one_gizmo_drag_is_one_undo_step() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    let before = u.app.session.undo_depth().0;
    let g = geometry(&u, n);
    let start = g.rings[0][12];
    drag(&mut u, start, clockwise(start, g.centre));
    assert!(rotation(&u, n)[0] > 5.0, "the drag turned the layer");
    assert_eq!(u.app.session.undo_depth().0, before + 1, "the drag's frames are one undo step");

    u.app.run("edit.undo", json!({}));
    assert_eq!(rotation(&u, n), [0.0; 3], "undo takes the whole drag back");
}

/// A ring drag leaves the effect's other values (depth, origin, backface) as they were.
#[test]
fn a_ring_drag_keeps_the_effects_other_values() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    s.execute("effect.add", &json!({"ids": [n], "type": "transform3D"})).unwrap();
    let effect = json!({"type": "transform3D", "rotation": [0.0, 0.0, 0.0], "depth": 40.0, "origin": [25.0, 75.0], "backface": false});
    s.execute("effect.set", &json!({"ids": [n], "index": 0, "effect": effect})).unwrap();
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    let g = geometry(&u, n);
    let start = g.rings[0][12];
    drag(&mut u, start, clockwise(start, g.centre));

    let t = u.app.session.doc().unwrap().node(n).unwrap().transform_3d().unwrap().clone();
    assert!(t.rotation[0] > 45.0, "the drag turned Rotation X: {:?}", t.rotation);
    assert_eq!([t.rotation[1], t.rotation[2]], [0.0, 0.0], "the other rotations are untouched: {:?}", t.rotation);
    assert_eq!(t.depth, 40.0, "depth stays");
    assert_eq!(t.origin, [25.0, 75.0], "the origin stays");
    assert!(!t.backface, "the backface setting stays");
}

/// A press away from the gizmo still selects: the gizmo takes only its own press.
#[test]
fn a_press_away_from_the_gizmo_is_not_consumed() {
    let mut s = Session::new();
    let gizmo = rectangle(&mut s);
    transform(&mut s, gizmo, [0.0; 3], [50.0, 50.0]);
    let other = id(s.execute("shape.rectangle", &json!({"x": 400, "y": 0, "width": 120, "height": 120})).unwrap());
    s.execute("select.set", &json!({"ids": [gizmo]})).unwrap();
    let mut u = Ui::new(s);
    let at = u.app.to_screen(460.0, 60.0);
    assert!(u.app.canvas.rect.contains(at), "the other layer is on screen");
    u.button(at, true);
    u.button(at, false);

    assert_eq!(u.app.session.selection(), vec![other], "the press reached the canvas's selection");
    assert_eq!(rotation(&u, gizmo), [0.0; 3], "the gizmo's layer did not turn");
    assert!(u.app.canvas.gizmo3d.is_none(), "no gizmo drag started");
}

/// A gizmo drag released outside the canvas still turns the layer and commits its one step.
#[test]
fn a_gizmo_drag_released_off_the_canvas_commits() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    let g = geometry(&u, n);
    let start = g.rings[0][12];
    let outside = egui::pos2(u.app.canvas.rect.max.x + 20.0, start.y);
    u.button(start, true);
    u.frame(vec![egui::Event::PointerMoved(outside)]);
    u.button(outside, false);

    assert!(rotation(&u, n)[0] != 0.0, "the drag kept turning the layer off the canvas");
    assert!(u.app.session.ds().unwrap().interaction.is_none(), "the release committed the drag");
    assert!(u.app.canvas.gizmo3d.is_none(), "the drag ended");
}

/// The gizmo supports one selected layer: with two selected, its rings do not drag either one.
#[test]
fn a_multi_selection_does_not_drag_one_layer() {
    let mut s = Session::new();
    let first = rectangle(&mut s);
    transform(&mut s, first, [0.0; 3], [50.0, 50.0]);
    let second = id(s.execute("shape.rectangle", &json!({"x": 400, "y": 0, "width": 300, "height": 300})).unwrap());
    transform(&mut s, second, [5.0, 10.0, 15.0], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [first, second]})).unwrap();
    let mut u = Ui::new(s);
    let g = geometry(&u, first);
    let start = g.rings[0][12];
    drag(&mut u, start, clockwise(start, g.centre));

    assert_eq!(rotation(&u, first), [0.0; 3], "the first layer keeps its rotation");
    assert_eq!(rotation(&u, second), [5.0, 10.0, 15.0], "the second keeps its own values");
    assert!(u.app.canvas.gizmo3d.is_none(), "no gizmo drag started");
}

/// A drag edits the first visible 3D effect, not whichever effect sits first on the layer.
#[test]
fn a_drag_edits_the_3d_effect_after_another_effect() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    s.execute("effect.add", &json!({"ids": [n], "type": "dropShadow"})).unwrap();
    s.execute("effect.add", &json!({"ids": [n], "type": "transform3D"})).unwrap();
    let effect = json!({"type": "transform3D", "rotation": [0.0, 0.0, 0.0], "depth": 0.0, "origin": [50.0, 50.0], "backface": true});
    s.execute("effect.set", &json!({"ids": [n], "index": 1, "effect": effect})).unwrap();
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    let g = geometry(&u, n);
    let start = g.rings[0][12];
    drag(&mut u, start, clockwise(start, g.centre));

    assert!(rotation(&u, n)[0] > 5.0, "the 3D effect after the drop shadow turned");
    assert_eq!(u.app.session.doc().unwrap().node(n).unwrap().effects.len(), 2, "the drop shadow stays");
}
