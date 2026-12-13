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
