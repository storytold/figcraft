//! The 3D transform gizmo: its ring and axes follow the layer's projected 3D shape, the effect's
//! origin moves it with the pivot, and dragging it turns the selected layer.

use egui::{Pos2, Shape, vec2};
use figcraft_doc::{Document, NodeId};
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

/// `n`'s gizmo as the app now draws and hit-tests it.
fn geometry(u: &Ui, n: NodeId) -> Geometry {
    let doc = u.app.session.doc().unwrap().clone();
    projected(&u.app, &doc, n).expect("the layer's gizmo shows")
}

/// `n`'s own 3D rotation.
fn rotation(u: &Ui, n: NodeId) -> [f64; 3] {
    u.app.session.doc().unwrap().node(n).unwrap().transform_3d().unwrap().rotation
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

/// The horizontal axis drags along X and turns Rotation Y only; the layer's X and Z stay put.
#[test]
fn dragging_the_horizontal_axis_turns_only_rotation_y() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [10.0, 20.0, 30.0], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    let [a, b] = geometry(&u, n).axes[0];
    // Not the middle: both axes cross there, and the horizontal one is tested first.
    let start = a + (b - a) * 0.25;
    let end = start + vec2(80.0, 48.0);
    drag(&mut u, start, end);

    let r = rotation(&u, n);
    assert!((r[1] - 60.0).abs() < 0.5, "a rightward drag adds dx * 0.5 to Rotation Y: {r:?}");
    assert_eq!([r[0], r[2]], [10.0, 30.0], "Rotation X and Z are untouched: {r:?}");
}

/// The vertical axis drags along Y and turns Rotation X only.
#[test]
fn dragging_the_vertical_axis_turns_only_rotation_x() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [10.0, 20.0, 30.0], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    let [a, b] = geometry(&u, n).axes[1];
    // Not the middle: both axes cross there, and the horizontal one is tested first.
    let start = a + (b - a) * 0.25;
    let end = start + vec2(-30.0, 60.0);
    drag(&mut u, start, end);

    let r = rotation(&u, n);
    assert!((r[0] - 40.0).abs() < 0.5, "a downward drag adds dy * 0.5 to Rotation X: {r:?}");
    assert_eq!([r[1], r[2]], [20.0, 30.0], "Rotation Y and Z are untouched: {r:?}");
}

/// A drag around the ring turns Rotation Z by the angle swept about the projected origin.
#[test]
fn dragging_the_ring_turns_only_rotation_z() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [10.0, 20.0, 30.0], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    let g = geometry(&u, n);
    // A point on the ring a quarter turn clockwise round the origin: a clockwise sweep is +Z.
    let start = g.ring[12];
    let arm = start - g.centre;
    let end = g.centre + vec2(-arm.y, arm.x);
    drag(&mut u, start, end);

    let r = rotation(&u, n);
    assert!((r[2] - 120.0).abs() < 1.0, "a quarter turn clockwise adds 90° to Rotation Z: {r:?}");
    assert_eq!([r[0], r[1]], [10.0, 20.0], "Rotation X and Y are untouched: {r:?}");
}

/// The whole drag is one interaction: one undo step puts every rotation back.
#[test]
fn one_gizmo_drag_is_one_undo_step() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    let before = u.app.session.undo_depth().0;
    let [a, b] = geometry(&u, n).axes[0];
    let start = a + (b - a) * 0.25;
    drag(&mut u, start, start + vec2(40.0, 0.0));
    assert!(rotation(&u, n)[1] > 5.0, "the drag turned the layer");
    assert_eq!(u.app.session.undo_depth().0, before + 1, "the drag's frames are one undo step");

    u.app.run("edit.undo", json!({}));
    assert_eq!(rotation(&u, n), [0.0; 3], "undo takes the whole drag back");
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

/// The gizmo supports one selected layer: with two selected, its parts do not drag either one.
#[test]
fn a_multi_selection_does_not_drag_one_layer() {
    let mut s = Session::new();
    let first = rectangle(&mut s);
    transform(&mut s, first, [0.0; 3], [50.0, 50.0]);
    let second = id(s.execute("shape.rectangle", &json!({"x": 400, "y": 0, "width": 300, "height": 300})).unwrap());
    transform(&mut s, second, [5.0, 10.0, 15.0], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [first, second]})).unwrap();
    let mut u = Ui::new(s);
    let [a, b] = geometry(&u, first).axes[0];
    let start = a + (b - a) * 0.25;
    drag(&mut u, start, start + vec2(40.0, 0.0));

    assert_eq!(rotation(&u, first), [0.0; 3], "the first layer keeps its rotation");
    assert_eq!(rotation(&u, second), [5.0, 10.0, 15.0], "the second keeps its own values");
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
    let [a, b] = geometry(&u, n).axes[0];
    let start = a + (b - a) * 0.25;
    let outside = egui::pos2(u.app.canvas.rect.max.x + 20.0, start.y);
    u.button(start, true);
    u.frame(vec![egui::Event::PointerMoved(outside)]);
    u.button(outside, false);

    assert!(rotation(&u, n)[1] > 5.0, "the drag kept turning the layer off the canvas");
    assert!(u.app.session.ds().unwrap().interaction.is_none(), "the release committed the drag");
    assert!(u.app.canvas.gizmo3d.is_none(), "the drag ended");
}

/// A press and its movement can arrive in one frame (a slow frame): the drag still turns the layer.
#[test]
fn a_press_and_a_move_in_one_frame_turn_the_layer() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    let [a, b] = geometry(&u, n).axes[0];
    let start = a + (b - a) * 0.25;
    let end = start + vec2(40.0, 0.0);
    let button = |pressed, pos| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    u.frame(vec![egui::Event::PointerMoved(start), button(true, start), egui::Event::PointerMoved(end), button(false, end)]);
    u.frame(vec![]);

    assert!((rotation(&u, n)[1] - 20.0).abs() < 0.5, "the movement in the press's frame turned Y by dx * 0.5: {:?}", rotation(&u, n));
    assert!(u.app.session.ds().unwrap().interaction.is_none(), "the release committed the drag");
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
    let [a, b] = geometry(&u, n).axes[0];
    let start = a + (b - a) * 0.25;
    drag(&mut u, start, start + vec2(40.0, 0.0));

    assert!(rotation(&u, n)[1] > 5.0, "the 3D effect after the drop shadow turned");
    assert_eq!(u.app.session.doc().unwrap().node(n).unwrap().effects.len(), 2, "the drop shadow stays");
}
