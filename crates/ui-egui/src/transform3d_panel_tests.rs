//! The floating 3D transform panel, driven through egui headless: it opens for an open 3D effect
//! row, closes on Escape, edits each layer's whole effect, shows "Mixed" and keeps every other
//! value each layer had, drags its cube preview, toggles its back face switch, and resets to the
//! defaults.

use egui::accesskit::{Role, Toggled};
use egui::{Event, Id, Key, Modifiers, Pos2, pos2, vec2};
use figcraft_doc::{EffectKind, NodeId, Transform3D};
use figcraft_engine::Session;
use serde_json::json;

use crate::field_tests::{field, scrub, type_into};
use crate::layers_drag_tests::Ui;

fn id(v: serde_json::Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// Open effect `i`'s settings, as a click on its row's settings icon does.
fn open(u: &mut Ui, i: usize) {
    u.ctx.data_mut(|d| d.insert_temp(Id::unique(("fx_open", i)), true));
    u.frame(vec![]);
}

/// The middle of the cube preview.
fn preview_at(u: &mut Ui) -> Pos2 {
    control(u, Role::Image, "Preview").expect("the cube preview")
}

/// Press in the preview at `from`, drag by `delta` and release.
fn drag_preview(u: &mut Ui, from: Pos2, delta: egui::Vec2) {
    let to = from + delta;
    u.drag_to(from, to);
    u.button(to, false);
}

fn is_open(u: &Ui, i: usize) -> bool {
    u.ctx.data(|d| d.get_temp::<bool>(Id::unique(("fx_open", i)))).unwrap_or(false)
}

fn click(u: &mut Ui, p: Pos2) {
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
}

fn key(u: &mut Ui, key: Key) {
    let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    u.frame(vec![event(true), event(false)]);
    u.frame(vec![]);
}

/// Whether the panel's named group is in the AccessKit tree.
fn panel_shown(u: &mut Ui) -> bool {
    let out = u.frame_output(vec![]);
    out.platform_output
        .accesskit_update
        .is_some_and(|update| update.nodes.iter().any(|(_, n)| n.role() == Role::Group && n.label() == Some("3D transform")))
}

/// The middle of the first control with `role` named `label`.
fn control(u: &mut Ui, role: Role, label: &str) -> Option<Pos2> {
    node_rect(u, role, label).map(|r| r.center())
}

/// The bounds of the first control with `role` named `label`.
fn node_rect(u: &mut Ui, role: Role, label: &str) -> Option<egui::Rect> {
    let out = u.frame_output(vec![]);
    let update = out.platform_output.accesskit_update?;
    update
        .nodes
        .iter()
        .find(|(_, n)| n.role() == role && n.label() == Some(label))
        .and_then(|(_, n)| n.bounds())
        .map(|b| egui::Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32)))
}

/// The back face switch's announced state (`None` when it is absent).
fn switch_state(u: &mut Ui) -> Option<Toggled> {
    let out = u.frame_output(vec![]);
    let update = out.platform_output.accesskit_update?;
    update.nodes.iter().find(|(_, n)| n.role() == Role::Switch && n.label() == Some("Show back face")).and_then(|(_, n)| n.toggled())
}

/// The shapes the preview painted inside its tile.
fn painted_shapes(out: &egui::FullOutput, clip: egui::Rect) -> Vec<egui::Shape> {
    out.shapes.iter().filter(|clipped| clipped.clip_rect == clip).flat_map(|clipped| crate::live_tests::flat(std::slice::from_ref(clipped))).collect()
}

fn transform(u: &Ui, n: NodeId) -> Transform3D {
    match &u.app.session.doc().unwrap().node(n).unwrap().effects[0].kind {
        EffectKind::Transform3D(t) => t.clone(),
        other => panic!("expected a 3D transform, got {other:?}"),
    }
}

/// A rectangle with a 3D transform effect, selected, and no settings open.
fn setup_single() -> (Ui, NodeId) {
    let mut s = Session::new();
    let r = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 300, "height": 300})).unwrap());
    s.execute("effect.add", &json!({"ids": [r], "type": "transform3D"})).unwrap();
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let u = Ui::new(s);
    u.ctx.enable_accesskit();
    (u, r)
}

#[test]
fn an_open_3d_effect_row_draws_the_floating_panel_and_escape_closes_it() {
    let (mut u, _) = setup_single();
    assert!(!panel_shown(&mut u), "the panel starts closed");
    open(&mut u, 0);
    assert!(panel_shown(&mut u), "the open row draws the floating 3D panel");
    assert!(is_open(&u, 0));
    assert!(control(&mut u, Role::Button, "Close").is_some(), "the panel has a close button");
    assert!(control(&mut u, Role::Button, "Reset").is_some(), "the panel has a reset button");

    key(&mut u, Key::Escape);
    assert!(!panel_shown(&mut u), "Escape closes the panel");
    assert!(!is_open(&u, 0), "Escape closes the row's settings too");
}

#[test]
fn the_panel_edits_the_whole_effect_and_reset_restores_its_defaults() {
    let (mut u, r) = setup_single();
    open(&mut u, 0);

    type_into(&mut u, "Rotation Z", "45", Key::Enter);
    assert_eq!(transform(&u, r).rotation, [0.0, 0.0, 45.0]);

    type_into(&mut u, "Depth", "100", Key::Enter);
    let t = transform(&u, r);
    assert_eq!((t.depth, t.rotation), (100.0, [0.0, 0.0, 45.0]));

    type_into(&mut u, "Origin X", "0", Key::Enter);
    let t = transform(&u, r);
    assert_eq!((t.origin, t.depth, t.rotation), ([0.0, 50.0], 100.0, [0.0, 0.0, 45.0]));

    let at = control(&mut u, Role::Switch, "Show back face").expect("the back face switch");
    let before = u.app.session.undo_depth().0;
    click(&mut u, at);
    assert!(!transform(&u, r).backface);
    assert_eq!(u.app.session.undo_depth().0, before + 1, "one switch click is one undo step");

    type_into(&mut u, "Origin Y", "0", Key::Enter);
    let at = control(&mut u, Role::Button, "Reset").expect("the reset button");
    click(&mut u, at);
    assert_eq!(transform(&u, r), Transform3D::default());
}

#[test]
fn a_mixed_selection_shows_mixed_and_keeps_each_layers_other_values() {
    let mut s = Session::new();
    let a = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    let b = id(s.execute("shape.rectangle", &json!({"x": 200, "y": 0, "width": 100, "height": 100})).unwrap());
    s.execute("effect.add", &json!({"ids": [a, b], "type": "transform3D"})).unwrap();
    s.execute(
        "effect.set",
        &json!({"ids": [a], "index": 0, "effect": {"type": "transform3D", "rotation": [45, 0, 0], "depth": 100, "origin": [0, 50], "backface": false}}),
    )
    .unwrap();
    s.execute(
        "effect.set",
        &json!({"ids": [b], "index": 0, "effect": {"type": "transform3D", "rotation": [0, 30, 0], "depth": 0, "origin": [50, 50], "backface": true}}),
    )
    .unwrap();
    s.execute("select.set", &json!({"ids": [a, b]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    open(&mut u, 0);

    // Differing back faces show a mixed switch; the values themselves stay as they were.
    assert_eq!(switch_state(&mut u), Some(Toggled::Mixed), "differing back faces show a mixed switch");

    // The differing values show Mixed, and a typed edit sets only that field on each layer.
    assert_eq!(field(&mut u, "Depth").1, "Mixed");
    type_into(&mut u, "Depth", "25", Key::Enter);
    let ta = transform(&u, a);
    let tb = transform(&u, b);
    assert_eq!((ta.depth, ta.rotation, ta.origin, ta.backface), (25.0, [45.0, 0.0, 0.0], [0.0, 50.0], false));
    assert_eq!((tb.depth, tb.rotation, tb.origin, tb.backface), (25.0, [0.0, 30.0, 0.0], [50.0, 50.0], true));

    // Z is 0 on both layers, so it is shared even though X and Y differ.
    assert_eq!(field(&mut u, "Rotation Z").1, "0°");
    type_into(&mut u, "Rotation Z", "10", Key::Enter);
    let ta = transform(&u, a);
    let tb = transform(&u, b);
    assert_eq!(ta.rotation, [45.0, 0.0, 10.0]);
    assert_eq!(tb.rotation, [0.0, 30.0, 10.0]);
    assert_eq!((ta.depth, tb.depth), (25.0, 25.0));

    // An origin preset sets both axes on every layer and leaves the other values alone.
    assert_eq!(field(&mut u, "Origin X").1, "Mixed");
    let at = control(&mut u, Role::Button, "Top left").expect("the top-left origin preset");
    click(&mut u, at);
    let ta = transform(&u, a);
    let tb = transform(&u, b);
    assert_eq!((ta.origin, tb.origin), ([0.0, 0.0], [0.0, 0.0]));
    assert_eq!((ta.rotation, ta.depth), ([45.0, 0.0, 10.0], 25.0));
    assert_eq!((tb.rotation, tb.depth), ([0.0, 30.0, 10.0], 25.0));
}

#[test]
fn scrubbing_a_rotation_field_right_decreases_it() {
    let (mut u, r) = setup_single();
    open(&mut u, 0);
    scrub(&mut u, "Rotation X", 40.0, Modifiers::NONE);
    let got = transform(&u, r).rotation[0];
    assert!(got < 0.0, "an angle field subtracts when scrubbed right, got {got}");
}

#[test]
fn a_horizontal_drag_in_the_preview_changes_only_rotation_y() {
    let (mut u, r) = setup_single();
    open(&mut u, 0);
    let at = preview_at(&mut u);
    drag_preview(&mut u, at, vec2(40.0, 0.0));
    let rotation = transform(&u, r).rotation;
    assert!((rotation[1] - 20.0).abs() < 1e-6, "40 pt right adds 20° to Rotation Y: {rotation:?}");
    assert_eq!(rotation[0], 0.0, "the horizontal drag leaves Rotation X alone");
    assert_eq!(rotation[2], 0.0, "the horizontal drag leaves Rotation Z alone");
}

#[test]
fn a_vertical_drag_in_the_preview_changes_only_rotation_x() {
    let (mut u, r) = setup_single();
    open(&mut u, 0);
    let at = preview_at(&mut u);
    drag_preview(&mut u, at, vec2(0.0, 40.0));
    let rotation = transform(&u, r).rotation;
    assert!((rotation[0] - 20.0).abs() < 1e-6, "40 pt down adds 20° to Rotation X: {rotation:?}");
    assert_eq!(rotation[1], 0.0, "the vertical drag leaves Rotation Y alone");
    assert_eq!(rotation[2], 0.0, "the vertical drag leaves Rotation Z alone");
}

#[test]
fn a_diagonal_drag_keeps_the_layers_own_rotation_z() {
    let (mut u, r) = setup_single();
    u.app.run(
        "effect.set",
        json!({"ids": [r], "index": 0, "effect": {"type": "transform3D", "rotation": [5, 10, 25], "depth": 0, "origin": [50, 50], "backface": true}}),
    );
    open(&mut u, 0);
    let at = preview_at(&mut u);
    drag_preview(&mut u, at, vec2(30.0, -20.0));
    let rotation = transform(&u, r).rotation;
    assert!((rotation[0] - -5.0).abs() < 1e-6, "20 pt up takes 10° off Rotation X: {rotation:?}");
    assert!((rotation[1] - 25.0).abs() < 1e-6, "30 pt right adds 15° to Rotation Y: {rotation:?}");
    assert_eq!(rotation[2], 25.0, "the preview drag leaves Rotation Z unchanged");
}

#[test]
fn a_mixed_selection_each_layer_gets_the_drag_delta() {
    let mut s = Session::new();
    let a = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    let b = id(s.execute("shape.rectangle", &json!({"x": 200, "y": 0, "width": 100, "height": 100})).unwrap());
    s.execute("effect.add", &json!({"ids": [a, b], "type": "transform3D"})).unwrap();
    s.execute(
        "effect.set",
        &json!({"ids": [a], "index": 0, "effect": {"type": "transform3D", "rotation": [10, 20, 5], "depth": 0, "origin": [50, 50], "backface": true}}),
    )
    .unwrap();
    s.execute(
        "effect.set",
        &json!({"ids": [b], "index": 0, "effect": {"type": "transform3D", "rotation": [30, 40, 15], "depth": 0, "origin": [50, 50], "backface": true}}),
    )
    .unwrap();
    s.execute("select.set", &json!({"ids": [a, b]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    open(&mut u, 0);

    let at = preview_at(&mut u);
    drag_preview(&mut u, at, vec2(30.0, -20.0));
    let ta = transform(&u, a);
    let tb = transform(&u, b);
    assert_eq!(ta.rotation, [0.0, 35.0, 5.0], "the first layer keeps its own Z and gets the delta");
    assert_eq!(tb.rotation, [20.0, 55.0, 15.0], "the second layer keeps its own Z and gets the delta");
}

#[test]
fn one_preview_drag_is_one_undo_step() {
    let (mut u, r) = setup_single();
    open(&mut u, 0);
    let before = u.app.session.undo_depth().0;
    let at = preview_at(&mut u);
    drag_preview(&mut u, at, vec2(40.0, 20.0));
    assert_eq!(u.app.session.undo_depth().0, before + 1, "every frame of the drag, and its release, are one step");
    assert_ne!(transform(&u, r).rotation, [0.0, 0.0, 0.0], "the drag changed the effect");
    assert!(u.app.session.undo().unwrap(), "the drag's step can be undone");
    assert_eq!(transform(&u, r).rotation, [0.0, 0.0, 0.0], "undo restores the rotation the drag started from");
}

#[test]
fn a_click_in_the_preview_changes_nothing() {
    let (mut u, r) = setup_single();
    open(&mut u, 0);
    let before = u.app.session.undo_depth().0;
    let at = preview_at(&mut u);
    click(&mut u, at);
    assert_eq!(transform(&u, r).rotation, [0.0, 0.0, 0.0], "a click is not a drag");
    assert_eq!(u.app.session.undo_depth().0, before, "a click records no undo step");
}

#[test]
fn the_preview_says_it_can_be_dragged_to_rotate() {
    let (mut u, _) = setup_single();
    open(&mut u, 0);
    let out = u.frame_output(vec![]);
    let update = out.platform_output.accesskit_update.expect("the AccessKit tree");
    let node = update.nodes.iter().find(|(_, n)| n.role() == Role::Image && n.label() == Some("Preview")).map(|(_, n)| n).expect("the cube preview");
    assert_eq!(node.description(), Some("Drag to rotate"));
}

#[test]
fn the_reset_button_sits_in_the_preview_tile() {
    let (mut u, _) = setup_single();
    open(&mut u, 0);
    let preview = node_rect(&mut u, Role::Image, "Preview").expect("the cube preview");
    let reset = node_rect(&mut u, Role::Button, "Reset").expect("the reset button");
    assert!(preview.contains(reset.center()), "the reset sits on the preview tile: {reset:?} in {preview:?}");
}

#[test]
fn the_pivot_dot_stays_at_the_preview_centre_for_any_origin() {
    let (mut u, r) = setup_single();
    open(&mut u, 0);
    for origin in [[0.0, 0.0], [100.0, 100.0]] {
        u.app.run(
            "effect.set",
            json!({"ids": [r], "index": 0, "effect": {"type": "transform3D", "rotation": [20, 35, 10], "depth": 0, "origin": origin, "backface": true}}),
        );
        let preview = node_rect(&mut u, Role::Image, "Preview").expect("the cube preview");
        let out = u.frame_output(vec![]);
        let shapes = crate::live_tests::flat(&out.shapes);
        let centre = preview.center();
        assert!(
            shapes.iter().any(|s| matches!(s, egui::Shape::Circle(c) if c.radius > 2.0 && c.center.distance(centre) < 0.5)),
            "the pivot dot stays at the preview centre for origin {origin:?}"
        );
    }
}

#[test]
fn the_layer_face_puts_the_origin_point_at_the_preview_centre() {
    let (mut u, r) = setup_single();
    open(&mut u, 0);
    for (origin, at) in [([0.0, 0.0], "top-left"), ([50.0, 50.0], "centre"), ([100.0, 100.0], "bottom-right")] {
        u.app.run(
            "effect.set",
            json!({"ids": [r], "index": 0, "effect": {"type": "transform3D", "rotation": [0, 0, 0], "depth": 0, "origin": origin, "backface": true}}),
        );
        let preview = node_rect(&mut u, Role::Image, "Preview").expect("the cube preview");
        let out = u.frame_output(vec![]);
        let face = painted_shapes(&out, preview)
            .into_iter()
            .find_map(|s| match s {
                egui::Shape::Path(p) => Some(p.points),
                _ => None,
            })
            .expect("the layer face");
        let bounds = egui::Rect::from_points(&face);
        let point = match at {
            "top-left" => bounds.min,
            "bottom-right" => bounds.max,
            _ => bounds.center(),
        };
        assert!(point.distance(preview.center()) < 0.5, "origin {origin:?} puts the face's {at} at the preview centre: {bounds:?}");
    }
}

#[test]
fn a_rotated_cube_shows_edges_beyond_the_layer_face() {
    let (mut u, r) = setup_single();
    u.app.run(
        "effect.set",
        json!({"ids": [r], "index": 0, "effect": {"type": "transform3D", "rotation": [30, 35, 0], "depth": 0, "origin": [50, 50], "backface": true}}),
    );
    open(&mut u, 0);
    let preview = node_rect(&mut u, Role::Image, "Preview").expect("the cube preview");
    let out = u.frame_output(vec![]);
    let shapes = painted_shapes(&out, preview);
    let face = shapes
        .iter()
        .find_map(|s| match s {
            egui::Shape::Path(p) => Some(&p.points),
            _ => None,
        })
        .expect("the layer face");
    let face_bounds = egui::Rect::from_points(face);
    let edges: Vec<[Pos2; 2]> = shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::LineSegment { points, .. } => Some(*points),
            _ => None,
        })
        .collect();
    assert_eq!(edges.len(), 8, "the cube's side and back edges are drawn");
    assert!(
        edges.iter().any(|[a, b]| !face_bounds.contains(*a) || !face_bounds.contains(*b)),
        "a rotated cube's edges extend beyond the filled face"
    );
}

#[test]
fn the_taller_preview_lays_out_inside_the_panel() {
    let (mut u, _) = setup_single();
    open(&mut u, 0);
    let panel = node_rect(&mut u, Role::Group, "3D transform").expect("the 3D panel");
    let preview = node_rect(&mut u, Role::Image, "Preview").expect("the cube preview");
    assert!(preview.height() > preview.width() / 2.0, "the preview is a tall tile: {preview:?}");
    assert!(panel.contains_rect(preview), "the preview stays inside the panel: {preview:?} in {panel:?}");
    let screen = egui::Rect::from_min_size(Pos2::ZERO, u.screen);
    assert!(screen.contains_rect(panel), "the panel stays on the window: {panel:?} in {screen:?}");
}

#[test]
fn the_back_face_switch_announces_its_state() {
    let (mut u, r) = setup_single();
    open(&mut u, 0);
    assert_eq!(switch_state(&mut u), Some(Toggled::True), "the default shows the back face");
    let at = control(&mut u, Role::Switch, "Show back face").expect("the back face switch");
    click(&mut u, at);
    assert!(!transform(&u, r).backface);
    assert_eq!(switch_state(&mut u), Some(Toggled::False), "the switch follows the effect");
}

#[test]
fn only_the_layer_face_is_filled_in_the_cube_preview() {
    let (mut u, _) = setup_single();
    open(&mut u, 0);
    // At rotation 0 the face is straight on: side faces are edge-on, and none of them is filled.
    let preview = node_rect(&mut u, Role::Image, "Preview").expect("the cube preview");
    let out = u.frame_output(vec![]);
    let shapes = painted_shapes(&out, preview);
    let faces: Vec<&egui::epaint::PathShape> = shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Path(p) => Some(p),
            _ => None,
        })
        .collect();
    assert_eq!(faces.len(), 1, "only the highlighted layer face is a filled polygon, not the side faces: {faces:?}");
    let face_bounds = egui::Rect::from_points(&faces[0].points);
    assert!((face_bounds.width() - face_bounds.height()).abs() < 1.0, "at rotation 0 the layer face is a straight-on square: {face_bounds:?}");
    let tokens = crate::theme::Tokens::get(&u.ctx);
    // The panel is still fading in, so the painter's colours are premultiplied: compare the
    // unpremultiplied channels with rounding room.
    let close = |a: &egui::Color32, b: &egui::Color32| {
        let (a, b) = (a.to_srgba_unmultiplied(), b.to_srgba_unmultiplied());
        a[..3].iter().zip(&b[..3]).all(|(x, y)| x.abs_diff(*y) <= 2)
    };
    assert!(close(&faces[0].fill, &tokens.selected_row), "the layer face uses the selected-row fill");
    let stroke = match &faces[0].stroke.color {
        egui::epaint::ColorMode::Solid(c) => c,
        _ => panic!("the layer face's outline is a solid colour"),
    };
    assert!(close(stroke, &tokens.accent), "the layer face keeps its accent outline");
    let edges = shapes.iter().filter(|s| matches!(s, egui::Shape::LineSegment { .. })).count();
    assert_eq!(edges, 8, "the eight edges beside the plane's four are still drawn");
}

#[test]
fn the_back_face_switch_toggles_from_the_keyboard() {
    let (mut u, r) = setup_single();
    open(&mut u, 0);
    u.ctx.memory_mut(|m| m.request_focus(Id::unique(("fx", "switch", ("backface", 0)))));
    u.frame(vec![]);
    assert_eq!(crate::a11y::focused_name(&u.ctx), "Show back face", "the switch takes the keyboard");
    assert!(transform(&u, r).backface);
    key(&mut u, Key::Space);
    assert!(!transform(&u, r).backface, "Space toggles the focused switch");
    key(&mut u, Key::Enter);
    assert!(transform(&u, r).backface, "Enter toggles it back");
}

#[test]
fn the_preserve_3d_switch_keeps_or_flattens_nested_3d_and_drops_other_effects() {
    let mut s = Session::new();
    let f = id(s.execute("node.create", &json!({"type": "frame", "width": 200, "height": 200})).unwrap());
    let c = id(s.execute("node.create", &json!({"type": "rectangle", "parent": f, "width": 100, "height": 100})).unwrap());
    s.execute("effect.add", &json!({"ids": [c], "type": "transform3D"})).unwrap();
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();

    let at = control(&mut u, Role::Switch, "Keep nested layers 3D").expect("the Preserve 3D switch, on by default");
    click(&mut u, at);
    assert!(!u.app.session.doc().unwrap().node(f).unwrap().preserve_3d, "the switch turns flat");

    // Other effects are allowed again; turning preserve back on removes them in the same step.
    u.app.session.execute("effect.add", &json!({"ids": [f], "type": "dropShadow"})).unwrap();
    u.frame(vec![]);
    let at = control(&mut u, Role::Switch, "Turn into flat plane").expect("the flat state's switch");
    click(&mut u, at);
    let n = u.app.session.doc().unwrap().node(f).unwrap().clone();
    assert!(n.preserve_3d, "the switch preserves 3D");
    assert!(n.effects.is_empty(), "the drop shadow is removed");

    u.app.session.undo().unwrap();
    let n = u.app.session.doc().unwrap().node(f).unwrap();
    assert!(!n.preserve_3d, "undo brings the flat choice back");
    assert_eq!(n.effects.len(), 1, "and the effect it removed");
}
