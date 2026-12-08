//! Choosing how a drag duplicates (`pref.duplicateDrag`, #3183): Alt held by default, or the right
//! mouse button. The other way then only moves (Alt) or does nothing (the right button, whose click
//! is the context menu's).

use serde_json::{Value, json};

use crate::tools::{PointerEvent, PointerKind, ToolId};
use crate::{DuplicateDrag, Prefs, Session};
use figcraft_doc::NodeId;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// A session with one 100 × 100 rectangle at the origin, selected.
fn scene() -> (Session, NodeId) {
    let mut s = Session::new();
    let out = ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 100, "height": 100}));
    let id = crate::params::id_of(&out["id"]).unwrap();
    ex(&mut s, "select.set", json!({"ids": [id]}));
    (s, id)
}

fn layers(s: &Session) -> usize {
    let ds = s.ds().unwrap();
    ds.doc.node(ds.page).map_or(0, |p| p.children.len())
}

fn x_of(s: &Session, id: NodeId) -> f64 {
    s.doc().unwrap().world_bounds(id).unwrap().x0
}

/// A drag from (50, 50) by 200 to the right, with Alt held or the right button.
fn drag(s: &mut Session, alt: bool, secondary: bool) {
    let ev = |kind, x| PointerEvent { alt, secondary, ..PointerEvent::at(kind, x, 50.0, 1.0) };
    s.pointer(&ev(PointerKind::Down, 50.0)).unwrap();
    for x in [100.0, 150.0, 200.0, 250.0] {
        s.pointer(&ev(PointerKind::Move, x)).unwrap();
    }
    s.pointer(&ev(PointerKind::Up, 250.0)).unwrap();
}

#[test]
fn by_default_alt_drags_out_a_copy_and_the_right_button_does_nothing() {
    let (mut s, a) = scene();
    drag(&mut s, false, true);
    assert_eq!(layers(&s), 1, "a right drag copies nothing");
    assert!(x_of(&s, a).abs() < 1e-9, "nor moves the layer");
    assert!(!s.tool.busy(), "and leaves no gesture behind");
    drag(&mut s, true, false);
    assert!(layers(&s) > 1, "an Alt-drag copies");
    assert!(x_of(&s, a).abs() < 1e-9, "the original stays");
}

#[test]
fn with_the_right_button_chosen_it_drags_out_a_copy_and_alt_only_moves() {
    let (mut s, a) = scene();
    assert_eq!(ex(&mut s, "pref.duplicateDrag", json!({"by": "right"}))["by"], "right");
    drag(&mut s, false, true);
    assert!(layers(&s) > 1, "a right drag copies");
    assert!(x_of(&s, a).abs() < 1e-9, "the original stays");
    let copy = s.selection()[0];
    assert_ne!(copy, a);
    assert!(x_of(&s, copy) > x_of(&s, a), "the copy went where the pointer took it");
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(layers(&s), 1, "one undo takes the copy away");

    let before = layers(&s);
    ex(&mut s, "select.set", json!({"ids": [a]}));
    drag(&mut s, true, false);
    assert_eq!(layers(&s), before, "an Alt-drag copies nothing now");
    assert!(x_of(&s, a) > 0.0, "it moves the layer");
}

#[test]
fn a_right_click_without_a_drag_keeps_a_multi_selection() {
    let (mut s, a) = scene();
    let out = ex(&mut s, "shape.rectangle", json!({"x": 200, "y": 0, "width": 100, "height": 100}));
    let b = crate::params::id_of(&out["id"]).unwrap();
    ex(&mut s, "pref.duplicateDrag", json!({"by": "right"}));
    // Shift held too: a primary Shift-click there would take the layer out.
    for shift in [false, true] {
        ex(&mut s, "select.set", json!({"ids": [a, b]}));
        let ev = |kind| PointerEvent { secondary: true, shift, ..PointerEvent::at(kind, 50.0, 50.0, 1.0) };
        s.pointer(&ev(PointerKind::Down)).unwrap();
        s.pointer(&ev(PointerKind::Up)).unwrap();
        assert_eq!(s.selection(), vec![a, b], "shift {shift}: the context menu gets both layers");
        assert_eq!(layers(&s), 2);
    }
}

#[test]
fn a_right_click_on_a_version_being_viewed_is_no_error_and_copies_nothing() {
    let (mut s, a) = scene();
    ex(&mut s, "pref.duplicateDrag", json!({"by": "right"}));
    let v = ex(&mut s, "file.saveVersion", json!({"name": "Start"}));
    ex(&mut s, "version.preview", json!({"id": v["id"]}));
    ex(&mut s, "select.set", json!({"ids": [a]}));
    let ev = |kind, x| PointerEvent { secondary: true, ..PointerEvent::at(kind, x, 50.0, 1.0) };
    s.pointer(&ev(PointerKind::Down, 50.0)).expect("a right click on a read-only file is the context menu's");
    assert!(!s.tool.busy(), "no copy drag starts");
    s.pointer(&ev(PointerKind::Move, 200.0)).unwrap();
    s.pointer(&ev(PointerKind::Up, 200.0)).unwrap();
    assert_eq!(layers(&s), 1);
    assert_eq!(s.selection(), vec![a]);
}

#[test]
fn a_right_press_off_the_layers_or_with_another_tool_starts_nothing() {
    let (mut s, a) = scene();
    ex(&mut s, "pref.duplicateDrag", json!({"by": "right"}));
    // On empty canvas: no marquee, and the selection stays for the context menu.
    let ev = |kind, x, y| PointerEvent { secondary: true, ..PointerEvent::at(kind, x, y, 1.0) };
    s.pointer(&ev(PointerKind::Down, 400.0, 400.0)).unwrap();
    assert!(!s.tool.busy());
    assert_eq!(s.selection(), vec![a]);
    // With a shape tool, a right drag draws nothing.
    s.set_tool(ToolId::Rectangle);
    s.pointer(&ev(PointerKind::Down, 300.0, 300.0)).unwrap();
    s.pointer(&ev(PointerKind::Move, 400.0, 400.0)).unwrap();
    s.pointer(&ev(PointerKind::Up, 400.0, 400.0)).unwrap();
    assert_eq!(layers(&s), 1);
}

#[test]
fn the_choice_reads_back_refuses_unknown_ways_and_survives_a_bad_settings_file() {
    let mut s = Session::new();
    assert_eq!(ex(&mut s, "pref.duplicateDrag", json!({}))["by"], "alt", "Alt is the default");
    ex(&mut s, "pref.duplicateDrag", json!({"by": "Right"}));
    for bad in [json!({"by": "middle"}), json!({"by": 3}), json!({"by": ""})] {
        assert!(s.execute("pref.duplicateDrag", &bad).is_err(), "{bad} is refused");
    }
    assert_eq!(s.prefs.duplicate_drag, DuplicateDrag::RightButton, "and the choice stays");

    // Saved and read again.
    let saved = serde_json::to_value(&s.prefs).unwrap();
    assert_eq!(saved["duplicate_drag"], "right");
    let read: Prefs = serde_json::from_value(saved).unwrap();
    assert_eq!(read.duplicate_drag, DuplicateDrag::RightButton);
    // Something else there reads as the default, and the rest of the preferences still read.
    for bad in [json!("wheel"), json!(7), json!({"by": "right"})] {
        let read: Prefs = serde_json::from_value(json!({"duplicate_drag": bad, "nudge_big": 25.0})).unwrap();
        assert_eq!(read.duplicate_drag, DuplicateDrag::Alt, "{bad}");
        assert!((read.nudge_big - 25.0).abs() < 1e-9);
    }
}

#[test]
fn the_right_button_edits_nothing_but_its_own_copy_drag() {
    for by in ["alt", "right"] {
        let (mut s, a) = scene();
        ex(&mut s, "pref.duplicateDrag", json!({"by": by}));
        let right = |kind, x| PointerEvent { secondary: true, ..PointerEvent::at(kind, x, 50.0, 1.0) };
        // A right double-click doesn't edit the layer's points as a left one does.
        s.pointer(&right(PointerKind::DoubleClick, 50.0)).unwrap();
        assert!(s.ds().unwrap().vector_edit.is_none(), "{by}: a right double-click edits nothing");
        // Right moves and a release with no copy drag of their own move nothing: not a left drag
        // under way either.
        s.pointer(&PointerEvent::at(PointerKind::Down, 50.0, 50.0, 1.0)).unwrap();
        for x in [100.0, 200.0] {
            s.pointer(&right(PointerKind::Move, x)).unwrap();
        }
        s.pointer(&right(PointerKind::Up, 200.0)).unwrap();
        assert!(x_of(&s, a).abs() < 1e-9, "{by}: right moves don't drive a left press");
        s.pointer(&PointerEvent::at(PointerKind::Up, 50.0, 50.0, 1.0)).unwrap();
        assert_eq!(layers(&s), 1, "{by}");
        assert!(x_of(&s, a).abs() < 1e-9, "{by}");
    }
    // A left double-click there does edit the points (the right one above is what differs).
    let (mut s, _) = scene();
    s.pointer(&PointerEvent::at(PointerKind::DoubleClick, 50.0, 50.0, 1.0)).unwrap();
    assert!(s.ds().unwrap().vector_edit.is_some());
}

#[test]
fn a_right_drag_on_a_frames_background_keeps_the_selection() {
    let (mut s, a) = scene();
    let f = crate::params::id_of(&ex(&mut s, "frame.create", json!({"x": 300, "y": 0, "width": 300, "height": 300}))["id"]).unwrap();
    ex(&mut s, "shape.rectangle", json!({"x": 320, "y": 20, "width": 40, "height": 40, "parent": f}));
    ex(&mut s, "select.set", json!({"ids": [a]}));
    ex(&mut s, "pref.duplicateDrag", json!({"by": "right"}));
    let before = layers(&s);
    let right = |kind, x, y| PointerEvent { secondary: true, ..PointerEvent::at(kind, x, y, 1.0) };
    s.pointer(&right(PointerKind::Down, 500.0, 200.0)).unwrap();
    assert!(!s.tool.busy(), "nothing to drag out there");
    s.pointer(&right(PointerKind::Move, 550.0, 250.0)).unwrap();
    s.pointer(&right(PointerKind::Up, 550.0, 250.0)).unwrap();
    assert_eq!(s.selection(), vec![a], "the selection stays");
    assert_eq!(layers(&s), before);
}

#[test]
fn a_second_right_press_during_a_right_copy_drag_leaves_it_to_finish() {
    let (mut s, a) = scene();
    ex(&mut s, "pref.duplicateDrag", json!({"by": "right"}));
    let right = |kind, x| PointerEvent { secondary: true, ..PointerEvent::at(kind, x, 50.0, 1.0) };
    s.pointer(&right(PointerKind::Down, 50.0)).unwrap();
    s.pointer(&right(PointerKind::Move, 120.0)).unwrap();
    s.pointer(&right(PointerKind::Down, 120.0)).unwrap();
    s.pointer(&right(PointerKind::Move, 250.0)).unwrap();
    s.pointer(&right(PointerKind::Up, 250.0)).unwrap();
    assert!(!s.tool.busy(), "the drag ended");
    assert_eq!(layers(&s), 2, "with its copy dropped");
    let copy = s.selection()[0];
    assert!(x_of(&s, copy) > 150.0, "where the drag went on to");
    assert!(x_of(&s, a).abs() < 1e-9, "the original stays");
    assert!(s.ds().unwrap().interaction.is_none(), "nothing left unfinished");
}
