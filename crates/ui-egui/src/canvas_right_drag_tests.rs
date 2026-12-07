//! Duplicating by dragging with the right mouse button (`pref.duplicateDrag`, #3183), driven
//! through egui headless: a right drag drags out a copy (panning at the canvas's edge, and ending
//! when let go off the canvas), while a right click still opens the context menu with the
//! selection as it was.

use egui::{Event, PointerButton, Pos2, pos2, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;

/// Two 100 × 100 rectangles side by side, `selected` of them selected, in the app.
fn scene(right_button: bool, selected: usize) -> (Ui, [NodeId; 2]) {
    let mut s = Session::new();
    let mut rect = |x: i32| {
        let out = s.execute("shape.rectangle", &json!({"x": x, "y": 0, "width": 100, "height": 100})).unwrap();
        figcraft_engine::params::id_of(&out["id"]).unwrap()
    };
    let ids = [rect(0), rect(200)];
    s.execute("select.set", &json!({"ids": &ids[..selected]})).unwrap();
    if right_button {
        s.execute("pref.duplicateDrag", &json!({"by": "right"})).unwrap();
    }
    let mut u = Ui::new(s);
    u.frame(vec![]);
    (u, ids)
}

fn right(u: &mut Ui, p: Pos2, pressed: bool) {
    u.frame(vec![Event::PointerMoved(p), Event::PointerButton { pos: p, button: PointerButton::Secondary, pressed, modifiers: Default::default() }]);
}

fn layers(u: &Ui) -> usize {
    let ds = u.app.session.ds().unwrap();
    ds.doc.node(ds.page).map_or(0, |p| p.children.len())
}

fn x_of(u: &Ui, id: NodeId) -> f64 {
    u.app.session.doc().unwrap().world_bounds(id).unwrap().x0
}

#[test]
fn by_default_a_right_click_only_opens_the_context_menu() {
    let (mut u, _) = scene(false, 1);
    let p = u.app.to_screen(50.0, 50.0);
    right(&mut u, p, true);
    for k in 1..=5 {
        u.frame(vec![Event::PointerMoved(p + vec2(k as f32 * 16.0, 0.0))]);
    }
    right(&mut u, p + vec2(80.0, 0.0), false);
    assert_eq!(layers(&u), 2, "a right drag copies nothing");
}

#[test]
fn a_right_click_in_a_multi_selection_keeps_it_for_the_context_menu() {
    let (mut u, ids) = scene(true, 2);
    // Off the middle of the layers' height, where the spacing handle between them sits.
    let p = u.app.to_screen(20.0, 20.0);
    right(&mut u, p, true);
    right(&mut u, p, false);
    u.frame(vec![]);
    assert!(u.app.ui.context_menu.is_some(), "the context menu opens");
    assert_eq!(u.app.session.selection(), ids.to_vec(), "with both layers still selected");
    assert_eq!(layers(&u), 2, "and nothing copied");
    assert!(!u.app.session.tool.busy());
}

#[test]
fn a_right_drag_drags_out_a_copy_and_opens_no_menu() {
    let (mut u, [a, _]) = scene(true, 1);
    let p = u.app.to_screen(50.0, 50.0);
    right(&mut u, p, true);
    for k in 1..=6 {
        u.frame(vec![Event::PointerMoved(p + vec2(k as f32 * 15.0, 0.0))]);
    }
    right(&mut u, p + vec2(90.0, 0.0), false);
    u.frame(vec![]);
    assert_eq!(layers(&u), 3, "one copy");
    assert!(x_of(&u, a).abs() < 1e-9, "the original stays");
    let copy = u.app.session.selection()[0];
    assert!(x_of(&u, copy) > x_of(&u, a), "the copy went with the pointer");
    assert!(u.app.ui.context_menu.is_none(), "a drag is not a click");
    assert!(!u.app.session.tool.busy());
}

#[test]
fn a_right_drag_held_past_the_edge_pans_and_ends_when_let_go_off_the_canvas() {
    let (mut u, [a, _]) = scene(true, 1);
    let p = u.app.to_screen(50.0, 50.0);
    let edge = u.app.canvas.rect.max.x;
    right(&mut u, p, true);
    let off = pos2(edge + 30.0, p.y);
    for k in 1..=10 {
        u.frame(vec![Event::PointerMoved(p + (off - p) * (k as f32 / 10.0))]);
    }
    let cx = u.app.session.ds().unwrap().view.cx;
    for _ in 0..5 {
        u.frame(vec![]);
    }
    assert_ne!(u.app.session.ds().unwrap().view.cx, cx, "held past the edge, the view pans");
    right(&mut u, off, false);
    u.frame(vec![]);
    assert!(!u.app.session.tool.busy(), "the drag ended off the canvas");
    assert_eq!(layers(&u), 3, "with the copy dropped");
    assert!(x_of(&u, a).abs() < 1e-9, "the original stays");
}

#[test]
fn a_right_drag_let_go_before_any_move_reached_the_canvas_still_drops_its_copy() {
    // The press in one frame, the release far off in the next: no move between them.
    let (mut u, [a, _]) = scene(true, 1);
    let p = u.app.to_screen(50.0, 50.0);
    right(&mut u, p, true);
    right(&mut u, p + vec2(120.0, 0.0), false);
    u.frame(vec![]);
    assert_eq!(layers(&u), 3, "one copy");
    let copy = u.app.session.selection()[0];
    assert!(x_of(&u, copy) > x_of(&u, a) + 50.0, "dropped where the button came up");
    assert!(u.app.ui.context_menu.is_none(), "a drag is not a click");
    assert!(!u.app.session.tool.busy());
}

#[test]
fn a_right_drag_pressed_and_let_go_within_one_frame_drops_its_copy() {
    let (mut u, [a, _]) = scene(true, 1);
    let p = u.app.to_screen(50.0, 50.0);
    let q = p + vec2(120.0, 0.0);
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Secondary, pressed, modifiers: Default::default() };
    u.frame(vec![Event::PointerMoved(p), button(p, true), Event::PointerMoved(q), button(q, false)]);
    u.frame(vec![]);
    assert_eq!(layers(&u), 3, "one copy");
    let copy = u.app.session.selection()[0];
    assert!(x_of(&u, copy) > x_of(&u, a) + 50.0, "dropped where the button came up");
    assert!(u.app.ui.context_menu.is_none(), "a drag is not a click");
    assert!(!u.app.session.tool.busy());
}
