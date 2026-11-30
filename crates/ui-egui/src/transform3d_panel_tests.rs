//! The floating 3D transform panel, driven through egui headless: it opens for an open 3D effect
//! row, closes on Escape, edits each layer's whole effect, shows "Mixed" and keeps every other
//! value each layer had, and resets to the defaults.

use egui::accesskit::Role;
use egui::{Event, Id, Key, Modifiers, Pos2, pos2, vec2};
use figcraft_doc::{EffectKind, NodeId, Transform3D};
use figcraft_engine::Session;
use serde_json::json;

use crate::field_tests::{field, type_into};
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

    type_into(&mut u, "Z", "45", Key::Enter);
    assert_eq!(transform(&u, r).rotation, [0.0, 0.0, 45.0]);

    type_into(&mut u, "Depth", "100", Key::Enter);
    let t = transform(&u, r);
    assert_eq!((t.depth, t.rotation), (100.0, [0.0, 0.0, 45.0]));

    type_into(&mut u, "Origin X", "0", Key::Enter);
    let t = transform(&u, r);
    assert_eq!((t.origin, t.depth, t.rotation), ([0.0, 50.0], 100.0, [0.0, 0.0, 45.0]));

    let at = control(&mut u, Role::CheckBox, "Show back face").expect("the back face checkbox");
    click(&mut u, at);
    assert!(!transform(&u, r).backface);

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

    // The differing values show Mixed, and a typed edit sets only that field on each layer.
    assert_eq!(field(&mut u, "Depth").1, "Mixed");
    type_into(&mut u, "Depth", "25", Key::Enter);
    let ta = transform(&u, a);
    let tb = transform(&u, b);
    assert_eq!((ta.depth, ta.rotation, ta.origin, ta.backface), (25.0, [45.0, 0.0, 0.0], [0.0, 50.0], false));
    assert_eq!((tb.depth, tb.rotation, tb.origin, tb.backface), (25.0, [0.0, 30.0, 0.0], [50.0, 50.0], true));

    // Z is 0 on both layers, so it is shared even though X and Y differ.
    assert_eq!(field(&mut u, "Z").1, "0°");
    type_into(&mut u, "Z", "10", Key::Enter);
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
