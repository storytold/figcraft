//! The scroll wheel over a focused number field (#286): it steps the value as the arrow keys do
//! when Preferences ask for it, and never otherwise or on a field without the keyboard.

use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, TouchPhase, vec2};
use serde_json::json;

use crate::field_tests::{click, field, geom, setup};
use crate::layers_drag_tests::Ui;

/// The scroll wheel turned over `at`: `dy` notches of a mouse wheel (up: positive), or `dy` points
/// of a trackpad.
fn wheel(u: &mut Ui, at: Pos2, unit: MouseWheelUnit, dy: f32, modifiers: Modifiers) {
    let source = if unit == MouseWheelUnit::Point { MouseWheelSource::Trackpad } else { MouseWheelSource::Wheel };
    u.frame_with(
        vec![Event::PointerMoved(at), Event::MouseWheel { unit, source, delta: vec2(0.0, dy), phase: TouchPhase::Move, modifiers }],
        modifiers,
    );
    u.frame(vec![]);
}

#[test]
fn the_wheel_steps_a_focused_field_only_when_preferences_ask() {
    let (mut u, a, _) = setup();
    let width = |u: &Ui| geom(u, a).2;
    let (p, _) = field(&mut u, "Width");
    click(&mut u, p);
    let before = width(&u);
    wheel(&mut u, p, MouseWheelUnit::Line, 1.0, Modifiers::NONE);
    assert_eq!(width(&u), before, "off by default: the wheel only scrolls");

    assert_eq!(u.app.run("pref.wheelStepsFields", json!({})).unwrap()["on"], true);
    wheel(&mut u, p, MouseWheelUnit::Line, 1.0, Modifiers::NONE);
    let one = width(&u);
    assert!(one > before, "up adds");
    wheel(&mut u, p, MouseWheelUnit::Line, 1.0, Modifiers::SHIFT);
    assert!(width(&u) - one > one - before, "Shift takes the big step");
    let up = width(&u);
    wheel(&mut u, p, MouseWheelUnit::Line, -1.0, Modifiers::NONE);
    assert!(width(&u) < up, "down takes away");

    // A trackpad steps once enough of it has scrolled.
    let at = width(&u);
    wheel(&mut u, p, MouseWheelUnit::Point, 10.0, Modifiers::NONE);
    assert_eq!(width(&u), at, "a little trackpad scrolling waits for more");
    wheel(&mut u, p, MouseWheelUnit::Point, 20.0, Modifiers::NONE);
    assert!(width(&u) > at);

    // The field without the keyboard leaves the wheel alone.
    let (h, _) = field(&mut u, "Height");
    let height = geom(&u, a).3;
    wheel(&mut u, h, MouseWheelUnit::Line, 1.0, Modifiers::NONE);
    assert_eq!(geom(&u, a).3, height);
}

/// #3218 review: a trackpad scroll arriving in the same frame as the pointer moves from the
/// canvas onto a focused field steps the field once, not four times.
#[cfg(target_os = "linux")]
#[test]
fn linux_touchpad_scroll_arriving_with_a_move_to_a_field_steps_once() {
    // The step 24 points of trackpad scrolling give when the pointer is already on the field.
    let (mut u, a, _) = setup();
    u.app.run("pref.wheelStepsFields", json!({})).unwrap();
    let (p, _) = field(&mut u, "Width");
    click(&mut u, p);
    let before = geom(&u, a).2;
    wheel(&mut u, p, MouseWheelUnit::Point, 24.0, Modifiers::NONE);
    let normal = geom(&u, a).2 - before;
    assert!(normal > 0.0, "24 points step the field once");

    // The same scroll, but the pointer crosses from the canvas onto the field in that frame.
    let (mut u, a, _) = setup();
    u.app.run("pref.wheelStepsFields", json!({})).unwrap();
    let (p, _) = field(&mut u, "Width");
    click(&mut u, p);
    let canvas = {
        let r = u.app.canvas.rect;
        if r.is_positive() { r.center() } else { Pos2::new(720.0, 450.0) }
    };
    u.frame_with(vec![Event::PointerMoved(canvas)], Modifiers::NONE);
    let before = geom(&u, a).2;
    u.frame_with(
        vec![
            Event::PointerMoved(p),
            Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                source: MouseWheelSource::Trackpad,
                delta: vec2(0.0, 24.0),
                phase: TouchPhase::Move,
                modifiers: Modifiers::NONE,
            },
        ],
        Modifiers::NONE,
    );
    let stepped = geom(&u, a).2 - before;
    assert_eq!(stepped, normal, "a move onto the field must not change the step: {stepped} vs {normal}");
}
