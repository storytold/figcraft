//! The 3D transform gizmo: three rings in the layer's own planes, turned by its 3D rotation, each
//! ring draggable to turn its own rotation.

use egui::{Pos2, Shape, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use figcraft_geom::{Point, rotation_matrix};
use serde_json::{Value, json};

use super::gizmo3d::{Axis, Geometry, gizmo_shapes, highlighted_ring, projected, shown_layer};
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

/// Press at `from`, drag to `to` in steps and release.
fn drag(u: &mut Ui, from: Pos2, to: Pos2) {
    u.drag_to(from, to);
    u.button(to, false);
}

/// Open effect `i`'s settings, as its row's settings icon does, so the floating 3D panel and the
/// canvas gizmo show. A headless run gets a fallback right-panel rect when the shell did not set
/// one.
fn open_panel(u: &mut Ui, i: usize) {
    crate::right::set_effect_open(&u.ctx, i, true);
    u.frame(vec![]);
    if u.app.ui.right_panel_rect.is_none() {
        u.app.ui.right_panel_rect = Some(egui::Rect::from_min_max(egui::pos2(1100.0, 0.0), egui::pos2(1440.0, 900.0)));
    }
}

/// The ring's radius on screen: its farthest point from the gizmo centre.
fn radius(g: &Geometry, axis: usize) -> f32 {
    g.rings[axis].iter().map(|p| (*p - g.centre).length()).fold(0.0, f32::max)
}

/// The largest distance from a point on `b` to the nearest point on `a`: how far the two point
/// sets are apart, independent of the order they were sampled in.
fn set_distance(a: &[Pos2], b: &[Pos2]) -> f32 {
    b.iter().map(|p| a.iter().map(|q| (*p - *q).length()).fold(f32::INFINITY, f32::min)).fold(0.0, f32::max)
}

/// The intrinsic angle between two rotation matrices, in degrees.
fn relative_degrees(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> f64 {
    let trace: f64 = (0..3).map(|i| (0..3).map(|j| a[j][i] * b[j][i]).sum::<f64>()).sum();
    ((trace - 1.0) * 0.5).clamp(-1.0, 1.0).acos().to_degrees()
}

#[test]
fn a_layer_without_a_3d_transform_effect_has_no_gizmo() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    let u = Ui::new(s);
    let doc = u.app.session.doc().unwrap().clone();
    assert!(gizmo_shapes(&u.app, &doc, n, None).is_empty(), "a plain rectangle has no 3D gizmo");
}

#[test]
fn a_hidden_layer_has_no_gizmo() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("node.set", &json!({"id": n, "props": {"visible": false}})).unwrap();
    let u = Ui::new(s);
    let doc = u.app.session.doc().unwrap().clone();
    assert!(gizmo_shapes(&u.app, &doc, n, None).is_empty(), "a hidden layer draws no gizmo");
}

/// The gizmo draws one closed ring for each rotation axis.
#[test]
fn a_layer_with_a_3d_effect_gets_three_rings() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [45.0, 0.0, 0.0], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    open_panel(&mut u, 0);
    let doc = u.app.session.doc().unwrap().clone();
    let shapes = gizmo_shapes(&u.app, &doc, n, None);
    assert_eq!(shapes.len(), 3, "one ring for each axis");
    for (i, ring) in shapes.iter().enumerate() {
        match ring {
            Shape::Path(path) => assert!(path.points.len() > 8, "ring {i} is a smooth closed line"),
            other => panic!("ring {i} is a closed line, got {other:?}"),
        }
    }
}

/// The path stroke of a ring shape.
fn stroke(shape: &Shape) -> &egui::epaint::PathStroke {
    match shape {
        Shape::Path(path) => &path.stroke,
        other => panic!("a ring is a closed line, got {other:?}"),
    }
}

/// A ring shape's solid stroke colour.
fn stroke_colour(shape: &Shape) -> egui::Color32 {
    match stroke(shape).color {
        egui::epaint::ColorMode::Solid(colour) => colour,
        _ => panic!("a ring's stroke is one solid colour"),
    }
}

/// A highlighted ring is drawn twice: a wide translucent glow under a thicker stroke, with the
/// other rings left at the resting width.
#[test]
fn a_highlighted_ring_draws_a_glow_and_a_thicker_stroke() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [35.0, 45.0, 55.0], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    open_panel(&mut u, 0);
    let doc = u.app.session.doc().unwrap().clone();
    let plain = gizmo_shapes(&u.app, &doc, n, None);
    let lit = gizmo_shapes(&u.app, &doc, n, Some(Axis::X));
    assert_eq!(plain.len(), 3, "three rings at rest");
    assert_eq!(lit.len(), 4, "the active ring adds its glow beside its thicker stroke");
    let widest_plain = plain.iter().map(|s| stroke(s).width).fold(0.0, f32::max);
    // The active ring is drawn last: its glow, then its stroke.
    let glow = stroke(&lit[2]);
    let active = stroke(&lit[3]);
    assert!(glow.width > active.width, "the glow is wider than the active stroke: {} then {}", glow.width, active.width);
    assert!(active.width > widest_plain, "the active stroke is wider than a resting ring: {} then {widest_plain}", active.width);
    assert!(stroke_colour(&lit[2]).a() < 255, "the glow is translucent");
    assert_eq!(stroke_colour(&lit[3]).a(), 255, "the active stroke keeps the ring's colour");
    let g = geometry(&u, n);
    for shape in &lit[2..] {
        match shape {
            Shape::Path(path) => assert_eq!(path.points, g.rings[0], "the highlight is on the X ring"),
            other => panic!("a ring is a closed line, got {other:?}"),
        }
    }
}

/// The ring under the pointer is the one highlighted before a press.
#[test]
fn the_ring_under_the_pointer_is_highlighted() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    open_panel(&mut u, 0);
    let g = geometry(&u, n);
    for (point, want) in [(g.rings[0][12], Axis::X), (g.rings[1][12], Axis::Y), (g.rings[2][12], Axis::Z)] {
        u.frame(vec![egui::Event::PointerMoved(point)]);
        let doc = u.app.session.doc().unwrap().clone();
        assert_eq!(highlighted_ring(&u.app, &doc, n, &u.ctx), Some(want), "the ring under the pointer is highlighted");
    }
}

/// The ring a drag started on stays highlighted for the whole drag, even under another ring; after
/// the release the highlight follows the pointer again.
#[test]
fn the_active_drag_ring_stays_highlighted() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    open_panel(&mut u, 0);
    let g = geometry(&u, n);
    let start = g.rings[2][12];
    let elsewhere = g.rings[1][12];
    u.button(start, true);
    u.frame(vec![egui::Event::PointerMoved(elsewhere)]);
    let doc = u.app.session.doc().unwrap().clone();
    assert_eq!(highlighted_ring(&u.app, &doc, n, &u.ctx), Some(Axis::Z), "the dragged ring stays lit under another ring");

    u.button(elsewhere, false);
    u.frame(vec![]);
    let after = geometry(&u, n);
    let y_ring = after.rings[1][12];
    u.frame(vec![egui::Event::PointerMoved(y_ring)]);
    let doc = u.app.session.doc().unwrap().clone();
    assert_eq!(highlighted_ring(&u.app, &doc, n, &u.ctx), Some(Axis::Y), "after the release the highlight follows the pointer");
}

/// While a ring is dragged it is the only one drawn, with its glow; the others come back on
/// release.
#[test]
fn a_gizmo_drag_draws_only_the_active_ring() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    open_panel(&mut u, 0);
    let g = geometry(&u, n);
    let start = g.rings[2][12];
    u.button(start, true);
    let doc = u.app.session.doc().unwrap().clone();
    let during = gizmo_shapes(&u.app, &doc, n, None);
    assert_eq!(during.len(), 2, "the drag shows its ring and its glow only");
    let glow = stroke(&during[0]);
    let active = stroke(&during[1]);
    assert!(glow.width > active.width, "the glow is under the active ring");
    match &during[1] {
        Shape::Path(path) => assert_eq!(path.points, g.rings[2], "only the dragged Z ring is drawn"),
        other => panic!("a ring is a closed line, got {other:?}"),
    }

    u.button(start, false);
    let doc = u.app.session.doc().unwrap().clone();
    let after = gizmo_shapes(&u.app, &doc, n, None);
    assert_eq!(after.len(), 3, "the other rings return on release");
}

/// A panel 3D edit keeps the gizmo while its interaction is open; a selection drag still hides it.
#[test]
fn panel_3d_edits_keep_the_gizmo_visible() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    open_panel(&mut u, 0);
    for label in ["3D transform", "Effect"] {
        u.app.session.begin_interaction(label).unwrap();
        assert_eq!(shown_layer(&u.app, &u.ctx), Some(n), "a {label} interaction keeps the gizmo");
        u.app.session.commit_interaction().unwrap();
    }
    u.app.session.begin_interaction("Move").unwrap();
    assert_eq!(shown_layer(&u.app, &u.ctx), None, "a Move gesture hides the gizmo");
    u.app.session.commit_interaction().unwrap();

    crate::right::set_effect_open(&u.ctx, 0, false);
    u.frame(vec![]);
    assert_eq!(shown_layer(&u.app, &u.ctx), None, "a closed panel hides the gizmo");
}

/// A closed 3D panel hides the gizmo entirely: no rings, no shown layer, and the press goes to
/// the canvas instead.
#[test]
fn a_closed_panel_hides_the_gizmo() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    let doc = u.app.session.doc().unwrap().clone();
    assert!(gizmo_shapes(&u.app, &doc, n, None).is_empty(), "a closed panel draws no rings");
    assert_eq!(shown_layer(&u.app, &u.ctx), None, "a closed panel shows no gizmo layer");
    let g = geometry(&u, n);
    let start = g.rings[0][12];
    u.button(start, true);
    assert!(u.app.canvas.gizmo3d.is_none(), "the gizmo did not take the press");
    assert_ne!(
        u.app.session.ds().unwrap().interaction.as_ref().map(|it| it.label.as_str()),
        Some("3D transform"),
        "the press is not a 3D transform drag"
    );
    u.button(start, false);
}

/// Closing the panel during a live drag commits it and stops applying edits.
#[test]
fn closing_the_panel_ends_the_drag() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    open_panel(&mut u, 0);
    let before = u.app.session.undo_depth().0;
    let g = geometry(&u, n);
    let start = g.rings[0][12];
    let (tangent, radius) = g.tangent(Axis::X, start);
    u.button(start, true);
    u.frame(vec![egui::Event::PointerMoved(start + tangent * radius * 0.1)]);
    let turned = rotation(&u, n);
    assert!(turned[0] > 0.0, "the drag turned the layer before the panel closed: {turned:?}");
    assert!(u.app.canvas.gizmo3d.is_some(), "the drag is live");

    crate::right::set_effect_open(&u.ctx, 0, false);
    u.frame(vec![egui::Event::PointerMoved(start + tangent * radius * 0.2)]);
    assert!(u.app.canvas.gizmo3d.is_none(), "closing the panel ends the drag");
    assert!(u.app.session.ds().unwrap().interaction.is_none(), "the drag was committed");
    assert_eq!(u.app.session.undo_depth().0, before + 1, "the drag is one undo step");
    assert_eq!(rotation(&u, n), turned, "the move after the panel closed changed nothing");
    u.button(start + tangent * radius * 0.2, false);
}

/// At rest the X and Y rings are edge on: a vertical and a horizontal line through the origin,
/// with the Z ring's circle around them.
#[test]
fn at_identity_the_x_and_y_rings_are_lines_and_the_z_ring_is_a_circle() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let u = Ui::new(s);
    let g = geometry(&u, n);
    let (_, _, zw, zh) = bounds(&g.rings[2]);
    assert!((zw - zh).abs() < zw * 0.02, "the Z ring is a circle: {zw} by {zh}");
    let (x0, _, xw, xh) = bounds(&g.rings[0]);
    assert!(xw < 1.0, "the X ring is seen edge on as a vertical line: width {xw}");
    assert!((xh - zh).abs() < 1.0, "the X line spans the circle: {xh} against {zh}");
    assert!((x0 + xw / 2.0 - g.centre.x).abs() < 0.5, "the X line crosses the ring's centre");
    let (_, y0, yw, yh) = bounds(&g.rings[1]);
    assert!(yh < 1.0, "the Y ring is seen edge on as a horizontal line: height {yh}");
    assert!((yw - zw).abs() < 1.0, "the Y line spans the circle: {yw} against {zw}");
    assert!((y0 + yh / 2.0 - g.centre.y).abs() < 0.5, "the Y line crosses the ring's centre");
}

/// A 45° X rotation turns the Y and Z rings into ellipses. The X ring's plane turns about X with
/// the layer, so it stays edge on as the vertical line; every ring's points still move.
#[test]
fn an_x_rotation_tilts_the_y_and_z_rings() {
    let mut s = Session::new();
    let flat = rectangle(&mut s);
    transform(&mut s, flat, [0.0; 3], [50.0, 50.0]);
    let turned = rectangle(&mut s);
    transform(&mut s, turned, [45.0, 0.0, 0.0], [50.0, 50.0]);
    let u = Ui::new(s);
    let flat = geometry(&u, flat);
    let turned = geometry(&u, turned);
    let (_, _, span, _) = bounds(&flat.rings[2]);
    for (i, (a, b)) in flat.rings.iter().zip(&turned.rings).enumerate() {
        let moved = a.iter().zip(b).map(|(p, q)| (*p - *q).length()).fold(0.0, f32::max);
        assert!(moved > span * 0.05, "ring {i} follows the layer's rotation: moved {moved} of {span}");
    }
    for i in [1, 2] {
        let (_, _, w, h) = bounds(&turned.rings[i]);
        assert!(w > 2.0 && h > 2.0, "ring {i} is an ellipse at X = 45°: {w} by {h}");
    }
    let (_, _, xw, _) = bounds(&turned.rings[0]);
    assert!(xw < 1.0, "the X ring's plane turns about X with the layer, so it stays edge on: width {xw}");
}

/// A rotation on more than one axis tilts all three rings into ellipses.
#[test]
fn a_generic_rotation_tilts_all_three_rings() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [35.0, 45.0, 55.0], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let u = Ui::new(s);
    let g = geometry(&u, n);
    for (i, ring) in g.rings.iter().enumerate() {
        let (_, _, w, h) = bounds(ring);
        assert!(w > 2.0 && h > 2.0, "ring {i} is a tilted ellipse: {w} by {h}");
    }
}

/// The rings are centred on the effect's projected origin, wherever the origin sits.
#[test]
fn the_gizmo_is_centred_on_the_projected_origin() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [15.0, 25.0, 35.0], [30.0, 70.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let u = Ui::new(s);
    let doc = u.app.session.doc().unwrap().clone();
    let node = doc.node(n).unwrap();
    let local = Point::new(node.width * 0.3, node.height * 0.7);
    let page = doc.parent_scene_transform(n).map_point(node.transform * local);
    let expected = u.app.to_screen(page.x, page.y);
    assert!((geometry(&u, n).centre - expected).length() < 0.5, "the rings are centred on the effect's origin");
}

/// A layer too small for a quarter of its side still gets the 12-point ring radius.
#[test]
fn a_tiny_layer_keeps_the_ring_radius_floor() {
    let mut s = Session::new();
    let n = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap());
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let u = Ui::new(s);
    let (_, _, w, h) = bounds(&geometry(&u, n).rings[2]);
    assert!(w >= 2.0 * 12.0 - 1.0 && h >= 2.0 * 12.0 - 1.0, "the ring keeps the 12-point radius floor: {w} by {h}");
}

/// At identity the X ring is a vertical line: dragging it up turns Rotation X alone.
#[test]
fn an_identity_pink_drag_turns_only_rotation_x() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    open_panel(&mut u, 0);
    let g = geometry(&u, n);
    let start = g.rings[0][12];
    drag(&mut u, start, start - vec2(0.0, radius(&g, 0) / 2.0));

    let r = rotation(&u, n);
    assert!(r[0] > 10.0, "an upward pink drag turns Rotation X up: {r:?}");
    assert_eq!([r[1], r[2]], [0.0, 0.0], "only Rotation X turns: {r:?}");
}

/// At identity the Y ring is a horizontal line: dragging it right turns Rotation Y alone.
#[test]
fn an_identity_green_drag_turns_only_rotation_y() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    open_panel(&mut u, 0);
    let g = geometry(&u, n);
    let start = g.rings[1][12];
    drag(&mut u, start, start + vec2(radius(&g, 1) / 2.0, 0.0));

    let r = rotation(&u, n);
    assert!(r[1] > 10.0, "a rightward green drag turns Rotation Y up: {r:?}");
    assert_eq!([r[0], r[2]], [0.0, 0.0], "only Rotation Y turns: {r:?}");
}

/// At identity the Z ring is a circle: following it clockwise turns Rotation Z alone.
#[test]
fn an_identity_blue_drag_turns_only_rotation_z() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    open_panel(&mut u, 0);
    let g = geometry(&u, n);
    let start = g.rings[2][12];
    let (tangent, ring_radius) = g.tangent(Axis::Z, start);
    drag(&mut u, start, start + tangent * ring_radius * std::f32::consts::FRAC_PI_2);

    let r = rotation(&u, n);
    assert!((r[2] - 90.0).abs() < 1.0, "a clockwise quarter turn adds 90° to Rotation Z: {r:?}");
    assert_eq!([r[0], r[1]], [0.0, 0.0], "only Rotation Z turns: {r:?}");
}

/// A drag about a ring's local axis leaves that ring's projected points where they are while the
/// other two rings turn.
#[test]
fn a_local_axis_drag_keeps_its_own_ring_in_place() {
    fn rings(axis: Axis) -> (Geometry, Geometry) {
        let mut s = Session::new();
        let n = rectangle(&mut s);
        transform(&mut s, n, [60.0, 60.0, 0.0], [50.0, 50.0]);
        s.execute("select.set", &json!({"ids": [n]})).unwrap();
        let mut u = Ui::new(s);
        open_panel(&mut u, 0);
        let before = geometry(&u, n);
        let start = before.rings[axis.index()][12];
        let (tangent, radius) = before.tangent(axis, start);
        // Thirty degrees is eight ring points, so the sampled ring turns exactly onto itself.
        drag(&mut u, start, start + tangent * radius * 30f32.to_radians());
        (before, geometry(&u, n))
    }

    for axis in [Axis::X, Axis::Y, Axis::Z] {
        let (before, after) = rings(axis);
        let index = axis.index();
        let radius = radius(&before, index);
        let stayed = set_distance(&before.rings[index], &after.rings[index]);
        assert!(stayed < 0.05, "ring {index} stays put: moved {stayed} points");
        for other in (0..3).filter(|i| *i != index) {
            let moved = set_distance(&before.rings[other], &after.rings[other]);
            assert!(moved > radius * 0.05, "ring {other} moves when ring {index} is dragged: {moved}");
        }
    }
}

/// From X 60 / Y 60, dragging the pink ring along its tangent by the captured angle's screen
/// distance turns the layer about its local X axis, so all three panel values change.
#[test]
fn a_pink_drag_at_a_rotated_state_turns_all_three_axes() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [60.0, 60.0, 0.0], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    open_panel(&mut u, 0);
    let g = geometry(&u, n);
    let start = g.rings[0][12];
    let (tangent, ring_radius) = g.tangent(Axis::X, start);
    drag(&mut u, start, start - tangent * ring_radius * 199.2f32.to_radians());

    let r = rotation(&u, n);
    for (got, want) in r.iter().zip([-154.86, -54.87, -29.67]) {
        assert!((got - want).abs() < 1.0, "the pink drag lands on the observed panel reading {want}: {r:?}");
    }
}

/// Pointer movement across the ring contributes nothing: only movement along its tangent turns
/// the layer.
#[test]
fn a_perpendicular_drag_changes_nothing() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [60.0, 60.0, 0.0], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    open_panel(&mut u, 0);
    let g = geometry(&u, n);
    let start = g.rings[0][12];
    let (tangent, _) = g.tangent(Axis::X, start);
    let normal = vec2(-tangent.y, tangent.x);
    drag(&mut u, start, start + normal * 40.0);

    let r = rotation(&u, n);
    for (got, want) in r.iter().zip([60.0, 60.0, 0.0]) {
        assert!((got - want).abs() < 1e-3, "a perpendicular drag leaves the rotation alone: {r:?}");
    }
}

/// Twenty small steps along the tangent turn the layer by similar angles: no nearest-segment
/// jumps and no stalls.
#[test]
fn a_tangential_drag_turns_in_smooth_steps() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [60.0, 60.0, 0.0], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    open_panel(&mut u, 0);
    let g = geometry(&u, n);
    let start = g.rings[0][12];
    let (tangent, ring_radius) = g.tangent(Axis::X, start);
    let step = ring_radius * 1f32.to_radians();
    u.button(start, true);
    let mut last = rotation_matrix(rotation(&u, n));
    let mut increments = Vec::with_capacity(20);
    for k in 1..=20 {
        u.frame(vec![egui::Event::PointerMoved(start + tangent * (step * k as f32))]);
        let now = rotation_matrix(rotation(&u, n));
        increments.push(relative_degrees(last, now));
        last = now;
    }
    u.button(start + tangent * (step * 20.0), false);

    let mean = increments.iter().sum::<f64>() / increments.len() as f64;
    let min = increments.iter().copied().fold(f64::INFINITY, f64::min);
    let max = increments.iter().copied().fold(0.0, f64::max);
    assert!(increments.iter().all(|step| *step > 0.0), "every step turns the layer forward: {increments:?}");
    assert!(max - min < mean * 0.05, "the steps are similar-sized: {increments:?}");
}

/// The whole drag is one interaction: one undo step puts the rotation back.
#[test]
fn one_gizmo_drag_is_one_undo_step() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    transform(&mut s, n, [0.0; 3], [50.0, 50.0]);
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    open_panel(&mut u, 0);
    let before = u.app.session.undo_depth().0;
    let g = geometry(&u, n);
    let start = g.rings[0][12];
    drag(&mut u, start, start - vec2(0.0, radius(&g, 0) / 2.0));
    assert!(rotation(&u, n)[0] > 5.0, "the drag turned the layer");
    assert_eq!(u.app.session.undo_depth().0, before + 1, "the drag's frames are one undo step");

    u.app.run("edit.undo", json!({}));
    assert_eq!(rotation(&u, n), [0.0; 3], "undo takes the whole drag back");
}

/// A ring drag leaves the effect's other values (depth, origin, backface) as they were.
#[test]
fn a_drag_keeps_the_effects_other_values() {
    let mut s = Session::new();
    let n = rectangle(&mut s);
    s.execute("effect.add", &json!({"ids": [n], "type": "transform3D"})).unwrap();
    let effect = json!({"type": "transform3D", "rotation": [0.0, 0.0, 0.0], "depth": 40.0, "origin": [25.0, 75.0], "backface": false});
    s.execute("effect.set", &json!({"ids": [n], "index": 0, "effect": effect})).unwrap();
    s.execute("select.set", &json!({"ids": [n]})).unwrap();
    let mut u = Ui::new(s);
    open_panel(&mut u, 0);
    let g = geometry(&u, n);
    let start = g.rings[0][12];
    drag(&mut u, start, start - vec2(0.0, radius(&g, 0) / 2.0));

    let t = u.app.session.doc().unwrap().node(n).unwrap().transform_3d().unwrap().clone();
    assert!(t.rotation[0] > 20.0, "the drag turned Rotation X: {:?}", t.rotation);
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
    open_panel(&mut u, 0);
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
    open_panel(&mut u, 0);
    let g = geometry(&u, n);
    let start = g.rings[1][12];
    let outside = egui::pos2(u.app.canvas.rect.max.x + 20.0, start.y);
    u.button(start, true);
    u.frame(vec![egui::Event::PointerMoved(outside)]);
    u.button(outside, false);

    assert!(rotation(&u, n)[1] != 0.0, "the drag kept turning the layer off the canvas");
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
    open_panel(&mut u, 0);
    let g = geometry(&u, first);
    let start = g.rings[0][12];
    drag(&mut u, start, start + vec2(0.0, -20.0));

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
    open_panel(&mut u, 1);
    let g = geometry(&u, n);
    let start = g.rings[0][12];
    drag(&mut u, start, start + vec2(0.0, -20.0));

    assert!(rotation(&u, n)[0] > 5.0, "the 3D effect after the drop shadow turned");
    assert_eq!(u.app.session.doc().unwrap().node(n).unwrap().effects.len(), 2, "the drop shadow stays");
}
