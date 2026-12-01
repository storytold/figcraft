//! Touch in the full-window presenter. Touches arrive as a browser or a touch screen sends them:
//! an `Event::Touch` per finger plus pointer events for the first finger, the press without a move
//! before it and the release followed by `PointerGone`.

use egui::{Event, Modifiers, PointerButton, Pos2, TouchDeviceId, TouchId, TouchPhase, pos2, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::present_tests::{Ui, id};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn finger(n: u64, phase: TouchPhase, pos: Pos2) -> Event {
    Event::Touch { device_id: TouchDeviceId(1), id: TouchId(n), phase, pos, force: None }
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

fn down(u: &mut Ui, at: Pos2) {
    u.frame(vec![button(at, true), finger(0, TouchPhase::Start, at)]);
}

fn slide(u: &mut Ui, to: Pos2) {
    u.frame(vec![Event::PointerMoved(to), finger(0, TouchPhase::Move, to)]);
}

fn up(u: &mut Ui, at: Pos2) {
    u.frame(vec![button(at, false), Event::PointerGone, finger(0, TouchPhase::End, at)]);
    u.frames(2, Vec::new);
}

fn tap(u: &mut Ui, at: Pos2) {
    down(u, at);
    up(u, at);
}

/// Press, move by `by` in five steps, lift.
fn swipe(u: &mut Ui, at: Pos2, by: egui::Vec2) {
    down(u, at);
    for k in 1..=5 {
        slide(u, at + by * (k as f32 / 5.0));
    }
    up(u, at + by);
}

fn presenter(u: &Ui) -> Value {
    u.app.inspect()["presenter"].clone()
}

fn screen(u: &Ui) -> String {
    presenter(u)["name"].as_str().unwrap_or_default().to_string()
}

fn hotspot(u: &Ui, layer: NodeId) -> Pos2 {
    let hot = presenter(u)["hotspots"].as_array().cloned().unwrap_or_default();
    let h = hot.iter().find(|h| h["id"] == json!(layer)).unwrap_or_else(|| panic!("no hotspot on {layer}: {hot:?}"));
    let r: Vec<f32> = h["rect"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap() as f32).collect();
    pos2((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0)
}

/// On a phone, screens A (300×`height`, scrolling vertically, presented), B and C; a 100×60 layer "Hot" in A
/// going to B on each of `to_b` and to C on each of `to_c` (trigger types).
fn prototype(height: f64, to_b: &[&str], to_c: &[&str]) -> (Ui, NodeId) {
    let mut s = Session::new();
    ex(&mut s, "proto.settings", json!({"device": "iPhone 17"}));
    let frame =
        |s: &mut Session, name: &str, x: f64, h: f64| id(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": 300, "height": h, "name": name})));
    let a = frame(&mut s, "A", 0.0, height);
    let b = frame(&mut s, "B", 400.0, 400.0);
    let c = frame(&mut s, "C", 800.0, 400.0);
    ex(&mut s, "node.set", json!({"id": a, "props": {"overflow": "vertical"}}));
    let hot = id(&ex(&mut s, "shape.rectangle", json!({"x": 50, "y": 50, "width": 100, "height": 60, "parent": a, "props": {"name": "Hot"}})));
    for (dest, triggers) in [(b, to_b), (c, to_c)] {
        for t in triggers {
            let action = json!({"type": "navigate", "dest": dest});
            ex(&mut s, "proto.interaction.add", json!({"id": hot, "trigger": {"type": t}, "action": action, "transition": {"type": "instant"}}));
        }
    }
    let mut u = Ui::new(s);
    u.run("proto.present", json!({"start": a}));
    (u, hot)
}

/// A tap is a click, even with no hover before it and the pointer gone on release; the hover-only
/// triggers on the same layer can't fire from a finger and don't swallow it.
#[test]
fn a_tap_clicks_a_hotspot() {
    let (mut u, hot) = prototype(400.0, &["onClick"], &["onHover", "mouseEnter"]);
    let at = hotspot(&u, hot);
    tap(&mut u, at);
    assert_eq!(screen(&u), "B");
}

/// Holding a finger down is "While pressing"; lifting it reverts.
#[test]
fn a_held_finger_is_while_pressing() {
    let (mut u, hot) = prototype(400.0, &["onPress"], &[]);
    let at = hotspot(&u, hot);
    down(&mut u, at);
    u.frames(2, Vec::new);
    assert_eq!(screen(&u), "B");
    up(&mut u, at);
    assert_eq!(screen(&u), "A");
}

/// A finger that wobbles a little still taps and moves nothing; a swipe scrolls the scrolling frame
/// as a mouse drag does, and is no click.
#[test]
fn a_short_drag_taps_and_a_swipe_scrolls() {
    let (mut u, hot) = prototype(2000.0, &["onClick"], &[]);
    let at = hotspot(&u, hot);
    swipe(&mut u, at, vec2(3.0, -4.0));
    assert_eq!(screen(&u), "B");
    assert_eq!(presenter(&u)["pan"], json!([0.0, 0.0]));

    let (mut u, hot) = prototype(2000.0, &["onClick"], &[]);
    let at = hotspot(&u, hot);
    swipe(&mut u, at, vec2(0.0, -120.0));
    assert_eq!(screen(&u), "A", "a swipe is not a tap");
    assert!(presenter(&u)["scroll"][1].as_f64().unwrap() > 0.0, "{}", presenter(&u));
}

#[test]
fn a_swipe_fires_on_drag() {
    let (mut u, hot) = prototype(400.0, &["onDrag"], &[]);
    let at = hotspot(&u, hot);
    swipe(&mut u, at, vec2(60.0, 0.0));
    assert_eq!(screen(&u), "B");
}

/// Two fingers pinching neither drag the prototype (no On drag, no scrolling) nor zoom the editor
/// behind the presenter.
#[test]
fn a_pinch_does_nothing() {
    let (mut u, hot) = prototype(2000.0, &["onDrag"], &[]);
    let zoom = u.app.session.ds().unwrap().view.zoom;
    let at = hotspot(&u, hot);
    let other = at + vec2(0.0, 40.0);
    down(&mut u, at);
    u.frame(vec![finger(1, TouchPhase::Start, other)]);
    for k in 1..=5 {
        let d = vec2(0.0, -12.0) * k as f32;
        u.frame(vec![Event::PointerMoved(at + d), finger(0, TouchPhase::Move, at + d), finger(1, TouchPhase::Move, other - d)]);
    }
    let end = at + vec2(0.0, -60.0);
    u.frame(vec![finger(1, TouchPhase::End, other + vec2(0.0, 60.0))]);
    up(&mut u, end);
    assert_eq!(screen(&u), "A");
    assert_eq!(presenter(&u)["scroll"], json!([0.0, 0.0]));
    assert_eq!(u.app.session.ds().unwrap().view.zoom, zoom);
}

#[test]
fn a_mouse_click_still_clicks() {
    let (mut u, hot) = prototype(400.0, &["onClick"], &[]);
    let at = hotspot(&u, hot);
    u.button(at, true);
    u.button(at, false);
    u.frames(2, Vec::new);
    assert_eq!(screen(&u), "B");
}

/// A mouse moved after a tap hovers again.
#[test]
fn a_mouse_after_a_finger_hovers() {
    let (mut u, hot) = prototype(400.0, &[], &["onHover"]);
    let at = hotspot(&u, hot);
    tap(&mut u, at);
    assert_eq!(screen(&u), "A", "a finger doesn't hover");
    u.frame(vec![Event::PointerMoved(at + vec2(200.0, 0.0))]);
    u.frame(vec![Event::PointerMoved(at)]);
    u.frames(2, Vec::new);
    assert_eq!(screen(&u), "C");
}

/// The control channel taps as a touch screen does; a touch without a phase is refused.
#[test]
fn the_control_channel_taps() {
    let (mut u, hot) = prototype(400.0, &["onClick"], &["onHover"]);
    let at = hotspot(&u, hot);
    let ctx = u.ctx.clone();
    let send = |u: &mut Ui, phase: &str| {
        let e = json!({"events": [{"touch": [at.x, at.y], "phase": phase}]});
        crate::control::handle(&mut u.app, &ctx, "ui.input", &e).unwrap();
        let events = crate::windows::take_input(&mut u.app, egui::ViewportId::ROOT);
        u.frame(events);
        u.frames(2, Vec::new);
    };
    send(&mut u, "start");
    send(&mut u, "end");
    assert_eq!(screen(&u), "B");
    let bad = json!({"events": [{"touch": [at.x, at.y]}]});
    assert!(crate::control::handle(&mut u.app, &u.ctx.clone(), "ui.input", &bad).is_err());
}
