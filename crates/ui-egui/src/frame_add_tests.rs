//! The "+" beside a hovered frame on the page: a click adds a copy to its right and pushes its
//! neighbour aside; with Alt, an empty frame of its size.

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::variant_add_tests::find;

/// Two 200 × 100 frames 40 apart, the pointer over the first; AccessKit on.
fn two_frames() -> (Ui, NodeId, NodeId) {
    let mut s = Session::new();
    let mut make =
        |x: f64| NodeId(s.execute("frame.create", &json!({"x": x, "y": 100, "width": 200, "height": 100})).unwrap()["id"].as_u64().unwrap());
    let (a, b) = (make(100.0), make(340.0));
    s.execute("select.set", &json!({"ids": []})).unwrap();
    s.execute("tool.set", &json!({"tool":"frame"})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    let over = u.app.to_screen(200.0, 150.0);
    assert!(u.app.canvas.rect.contains(over), "the frame is in view");
    u.frame(vec![Event::PointerMoved(over)]);
    (u, a, b)
}

fn left(u: &Ui, id: NodeId) -> f64 {
    u.app.session.doc().unwrap().world_bounds(id).unwrap().x0
}

/// Click the "+" beside the hovered frame with `modifiers` held.
fn click_plus(u: &mut Ui, modifiers: Modifiers) {
    let found = find(u, Role::Button, "Add a copy beside · Right");
    let [p]: [Pos2; 1] = found.try_into().expect("one + beside the hovered frame");
    for pressed in [true, false] {
        u.frame_with(vec![Event::PointerMoved(p), Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers }], modifiers);
    }
    u.frame_with(vec![], modifiers);
}

#[test]
fn the_plus_beside_a_frame_adds_a_copy_and_pushes_the_neighbour() {
    let (mut u, a, b) = two_frames();
    let steps = u.app.session.ds().unwrap().history.undo.len();
    click_plus(&mut u, Modifiers::NONE);
    let sel = u.app.session.ds().unwrap().selection.clone();
    let [copy] = sel[..] else { panic!("the copy is selected: {sel:?}") };
    assert_ne!(copy, a);
    assert_eq!(left(&u, copy), 340.0, "at the 40 gap");
    assert_eq!(left(&u, b), 580.0, "the neighbour moved by the copy's width plus the gap");
    assert_eq!(u.app.session.ds().unwrap().history.undo.len(), steps + 1);
}

/// Dev Mode edits nothing: no "+", and a click where it would be adds no frame.
#[test]
fn dev_mode_shows_no_plus() {
    let (mut u, a, _) = two_frames();
    let p = find(&mut u, Role::Button, "Add a copy beside · Right")[0];
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.frame(vec![Event::PointerMoved(u.app.to_screen(200.0, 150.0))]);
    assert!(find(&mut u, Role::Button, "Add a copy beside · Right").is_empty());
    let count = |u: &Ui| u.app.session.doc().unwrap().node(u.app.session.ds().unwrap().page).unwrap().children.len();
    let n = count(&u);
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
    assert_eq!(count(&u), n, "nothing added");
    assert_eq!(left(&u, a), 100.0);
}

/// Hiding the hovered frame takes its "+" away.
#[test]
fn a_hidden_frame_loses_its_plus() {
    let (mut u, a, _) = two_frames();
    assert!(!find(&mut u, Role::Button, "Add a copy beside · Right").is_empty());
    u.app.session.execute("node.set", &json!({"ids": [a], "props": {"visible": false}})).unwrap();
    u.frame(vec![]);
    assert!(find(&mut u, Role::Button, "Add a copy beside · Right").is_empty());
}

/// Ids are per document: in another file, a frame with the shown one's id doesn't keep the "+"
/// (here a layer on top covers it, so a fresh hover finds no frame).
#[test]
fn another_document_doesnt_keep_the_plus() {
    let (mut u, a, _) = two_frames();
    assert!(!find(&mut u, Role::Button, "Add a copy beside · Right").is_empty());
    let s = &mut u.app.session;
    s.execute("file.new", &json!({})).unwrap();
    let mut made = None;
    // Make frames until one takes the shown frame's id in this document.
    for _ in 0..8 {
        let f = NodeId(s.execute("frame.create", &json!({"x": 100, "y": 100, "width": 200, "height": 100})).unwrap()["id"].as_u64().unwrap());
        if f == a {
            made = Some(f);
            break;
        }
    }
    assert!(made.is_some(), "a frame with the same id in the other document");
    s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 200, "height": 100})).unwrap();
    s.execute("select.set", &json!({"ids": []})).unwrap();
    let over = u.app.to_screen(200.0, 150.0);
    u.frame(vec![Event::PointerMoved(over)]);
    assert!(find(&mut u, Role::Button, "Add a copy beside · Right").is_empty());
}

#[test]
fn with_alt_the_plus_adds_an_empty_frame() {
    let (mut u, a, _) = two_frames();
    u.app.session.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": a})).unwrap();
    click_plus(&mut u, Modifiers::ALT);
    let made = u.app.session.ds().unwrap().selection[0];
    let n = u.app.session.doc().unwrap().node(made).unwrap().clone();
    assert!(made != a && n.children.is_empty());
    assert_eq!((n.width, n.height, left(&u, made)), (200.0, 100.0, 340.0));
}

#[test]
fn four_directions_only_with_the_frame_tool_and_one_control_per_side_for_a_set() {
    let (mut u, a, b) = two_frames();
    u.app.run("tool.set", json!({"tool":"move"}));
    u.frame(vec![]);
    assert!(find(&mut u, Role::Button, "Add a copy beside · Right").is_empty());
    u.app.run("select.set", json!({"ids": [a,b]}));
    u.app.run("view.set", json!({"cx":320,"cy":150,"zoom":1}));
    u.app.run("tool.set", json!({"tool":"frame"}));
    u.frame(vec![Event::PointerMoved(u.app.to_screen(200.0, 150.0))]);
    u.frame(vec![]);
    for label in ["Add a copy beside · Right", "Add a copy beside · Left", "Add a copy beside · Top", "Add a copy beside · Bottom"] {
        assert_eq!(find(&mut u, Role::Button, label).len(), 1, "{label}");
    }
    let p = find(&mut u, Role::Button, "Add a copy beside · Bottom")[0];
    assert!((p.x - u.app.to_screen(320.0, 150.0).x).abs() < 2.0);
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
    assert!(find(&mut u, Role::Button, "Add a copy beside · Bottom").is_empty(), "the old set no longer owns the handles");
    let copies = u.app.session.selection();
    assert_eq!(copies.len(), 2);
    assert!(copies.iter().all(|id| u.app.session.doc().unwrap().world_bounds(*id).unwrap().y0 == 300.0));
}
