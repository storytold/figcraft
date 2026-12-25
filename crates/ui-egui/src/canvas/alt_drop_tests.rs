//! An Alt-drag of a main component ends as the mouse-up event says: Alt held as the button goes up
//! drops a linked instance, Alt let go first moves the main, and either lands where the button
//! went up; keys let go or pointer moves later in the same frame change neither (#330).

use egui::{Event, Modifiers, PointerButton, Pos2, vec2};
use figcraft_doc::{NodeId, NodeKind};
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::layers_drag_tests::Ui;

fn id(v: Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

fn button(pos: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }
}

/// A main component at (0, 0, 100, 100), Alt-dragged from its middle to 200 points right of it
/// (the button still down); where the button then goes up on screen, 50 points further on.
fn alt_drag() -> (Ui, NodeId, Pos2) {
    let mut s = Session::new();
    let f = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    let main = id(s.execute("component.create", &json!({"ids": [f]})).unwrap());
    let mut u = Ui::new(s);
    let (from, to) = (u.app.to_screen(50.0, 50.0), u.app.to_screen(250.0, 50.0));
    u.frame_with(vec![Event::PointerMoved(from), button(from, true, Modifiers::ALT)], Modifiers::ALT);
    for k in 1..=10 {
        u.frame_with(vec![Event::PointerMoved(from + (to - from) * (k as f32 / 10.0))], Modifiers::ALT);
    }
    let [preview] = u.app.session.selection()[..] else { panic!("one layer dragged") };
    let doc = u.app.session.doc().unwrap();
    assert!(matches!(doc.node(preview).unwrap().kind, NodeKind::Instance { component, .. } if component == main), "the drag previews an instance");
    let up = u.app.to_screen(300.0, 50.0);
    (u, main, up)
}

#[test]
fn alt_let_go_after_the_button_drops_an_instance_even_with_the_pointer_off_the_canvas() {
    let (mut u, main, up) = alt_drag();
    // The button goes up over the canvas with Alt held; then, before the frame is read, Alt goes up
    // and the pointer moves over the layers panel.
    let off = Pos2::new(150.0, up.y);
    assert!(!u.app.canvas.rect.contains(off));
    u.frame_with(vec![button(up, false, Modifiers::ALT), Event::ModifiersChanged(Modifiers::NONE), Event::PointerMoved(off)], Modifiers::ALT);

    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.world_bounds(main).unwrap().x0, 0.0, "the main stays where it was");
    let [copy] = u.app.session.selection()[..] else { panic!("one layer dropped") };
    assert!(matches!(doc.node(copy).unwrap().kind, NodeKind::Instance { component, .. } if component == main));
    assert!((doc.world_bounds(copy).unwrap().x0 - 250.0).abs() < 1.0, "the instance is at the button's drop");
}

#[test]
fn alt_let_go_before_the_button_moves_the_main_to_where_the_button_went_up() {
    let (mut u, main, up) = alt_drag();
    u.frame_with(vec![], Modifiers::NONE);
    // The pointer moves on over the canvas after the button went up, in the same frame.
    u.frame_with(vec![button(up, false, Modifiers::NONE), Event::PointerMoved(up + vec2(100.0, 0.0))], Modifiers::NONE);

    let doc = u.app.session.doc().unwrap();
    let page = u.app.session.page().unwrap();
    assert_eq!(doc.node(page).unwrap().children, [main], "no instance is left");
    assert!((doc.world_bounds(main).unwrap().x0 - 250.0).abs() < 1.0, "the main is at the button's drop");
}
