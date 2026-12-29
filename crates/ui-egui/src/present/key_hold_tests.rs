//! Hold times on key/gamepad presses and key/gamepad releases in the player: keys go through egui
//! headless and controller buttons through the control channel, on the harness's clock (a frame is
//! 1/60 s). The model's side is the engine's `proto` command tests.

use egui::{Event, Key, Modifiers};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::present_tests::{Ui as Harness, id};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn frame(s: &mut Session, name: &str, x: f64) -> NodeId {
    id(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": 300, "height": 400, "name": name})))
}

fn on(s: &mut Session, layer: NodeId, ty: &str, key: &str, hold: u32, action: Value) {
    let it = json!({"id": layer, "trigger": {"type": ty, "key": key}, "action": action, "transition": {"type": "instant"}, "delayMs": hold});
    ex(s, "proto.interaction.add", it);
}

fn screen(u: &Harness) -> String {
    u.app.inspect()["presenter"]["name"].as_str().unwrap_or_default().to_string()
}

/// A (presented) and B: a layer on A whose `ty` trigger on `key`, held `hold` ms, goes to B.
fn setup(ty: &str, key: &str, hold: u32) -> Harness {
    let mut s = Session::new();
    let a = frame(&mut s, "A", 0.0);
    let b = frame(&mut s, "B", 400.0);
    let hot = id(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 30, "height": 30, "parent": a})));
    on(&mut s, hot, ty, key, hold, json!({"type": "navigate", "dest": b}));
    let mut u = Harness::new(s);
    u.run("proto.present", json!({"start": a}));
    u.frames(2, Vec::new);
    u
}

fn key(k: Key, pressed: bool) -> Event {
    Event::Key { key: k, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }
}

/// Holds K down for `frames` frames, then lets it go (none: keeps holding it).
fn hold_k(u: &mut Harness, frames: usize, release: bool) {
    u.frame(vec![key(Key::K, true)]);
    u.frames(frames, Vec::new);
    if release {
        u.frame(vec![key(Key::K, false)]);
    }
}

#[test]
fn a_key_press_with_a_hold_time_fires_once_held_that_long() {
    // 500 ms is 30 frames.
    let mut u = setup("keyPress", "K", 500);
    hold_k(&mut u, 15, false);
    assert_eq!(screen(&u), "A", "held for less than its hold time: not yet");
    u.frames(25, Vec::new);
    assert_eq!(screen(&u), "B", "held past its hold time: it fires while still held");

    // Letting go sooner cancels it, and the next press starts timing again.
    let mut u = setup("keyPress", "K", 500);
    hold_k(&mut u, 15, true);
    u.frames(40, Vec::new);
    assert_eq!(screen(&u), "A", "let go before the hold time: cancelled");
    hold_k(&mut u, 15, true);
    u.frames(40, Vec::new);
    assert_eq!(screen(&u), "A", "the earlier press's time doesn't count towards the next");

    // Without a hold time it fires as the key goes down.
    let mut u = setup("keyPress", "K", 0);
    hold_k(&mut u, 1, false);
    assert_eq!(screen(&u), "B", "no hold time: at once");
}

#[test]
fn a_key_release_fires_only_after_its_hold_time() {
    let mut u = setup("keyRelease", "K", 500);
    hold_k(&mut u, 40, false);
    assert_eq!(screen(&u), "A", "a release doesn't fire while the key is held");
    u.frame(vec![key(Key::K, false)]);
    u.frames(2, Vec::new);
    assert_eq!(screen(&u), "B", "let go after the hold time: it fires");

    let mut u = setup("keyRelease", "K", 500);
    hold_k(&mut u, 15, true);
    u.frames(40, Vec::new);
    assert_eq!(screen(&u), "A", "let go before the hold time: nothing");

    let mut u = setup("keyRelease", "K", 0);
    hold_k(&mut u, 1, true);
    u.frames(2, Vec::new);
    assert_eq!(screen(&u), "B", "no hold time: whenever it comes up");
}

#[test]
fn a_long_press_opens_and_its_release_closes() {
    // Hold the controller's A button to go to B; let go of it there after holding it long enough
    // to go back. Pressing it again briefly does neither.
    let mut s = Session::new();
    let a = frame(&mut s, "A", 0.0);
    let b = frame(&mut s, "B", 400.0);
    let on_a = id(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 30, "height": 30, "parent": a})));
    let on_b = id(&ex(&mut s, "shape.rectangle", json!({"x": 410, "y": 10, "width": 30, "height": 30, "parent": b})));
    on(&mut s, on_a, "keyPress", "Gamepad A", 500, json!({"type": "navigate", "dest": b}));
    on(&mut s, on_b, "keyRelease", "Gamepad A", 500, json!({"type": "back"}));
    let mut u = Harness::new(s);
    u.run("proto.present", json!({"start": a}));
    u.frames(2, Vec::new);
    let ctx = u.ctx.clone();
    let pad = |u: &mut Harness, pressed: bool| {
        crate::control::handle(&mut u.app, &ctx, "ui.input", &json!({"events": [{"gamepad": "A", "pressed": pressed}]})).unwrap();
        u.frame(Vec::new());
    };

    pad(&mut u, true);
    u.frames(40, Vec::new);
    assert_eq!(screen(&u), "B", "held past the press's hold time");
    assert_eq!(u.app.inspect()["presenter"]["held"], json!(["Gamepad A"]));
    pad(&mut u, false);
    u.frames(2, Vec::new);
    assert_eq!(screen(&u), "A", "let go after the release's hold time: back");
    assert_eq!(u.app.inspect()["presenter"]["held"], json!([]));

    pad(&mut u, true);
    u.frames(5, Vec::new);
    pad(&mut u, false);
    u.frames(40, Vec::new);
    assert_eq!(screen(&u), "A", "a short press does neither");

    // `pressed` is a yes or no.
    for junk in [json!(1), json!("down")] {
        let e = crate::control::handle(&mut u.app, &ctx, "ui.input", &json!({"events": [{"gamepad": "A", "pressed": junk}]})).unwrap_err();
        assert!(e.contains("`pressed`"), "{junk}: {e}");
        let e = crate::control::handle(&mut u.app, &ctx, "ui.input", &json!({"events": [{"key": "K", "pressed": junk}]})).unwrap_err();
        assert!(e.contains("`pressed`"), "{junk}: {e}");
    }
}

#[test]
fn buttons_pressed_together_are_all_held_when_one_fires_at_once() {
    // Gamepad A goes to B as it goes down; on B, letting go of Gamepad X after a 500 ms hold goes
    // on to C. Both go down in one frame: A firing must not lose X.
    let mut s = Session::new();
    let a = frame(&mut s, "A", 0.0);
    let b = frame(&mut s, "B", 400.0);
    let c = frame(&mut s, "C", 800.0);
    let on_a = id(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 30, "height": 30, "parent": a})));
    let on_b = id(&ex(&mut s, "shape.rectangle", json!({"x": 410, "y": 10, "width": 30, "height": 30, "parent": b})));
    on(&mut s, on_a, "keyPress", "Gamepad A", 0, json!({"type": "navigate", "dest": b}));
    on(&mut s, on_b, "keyRelease", "Gamepad X", 500, json!({"type": "navigate", "dest": c}));
    let mut u = Harness::new(s);
    u.run("proto.present", json!({"start": a}));
    u.frames(2, Vec::new);
    let ctx = u.ctx.clone();
    let both = json!({"events": [{"gamepad": "A", "pressed": true}, {"gamepad": "X", "pressed": true}]});
    crate::control::handle(&mut u.app, &ctx, "ui.input", &both).unwrap();
    u.frames(3, Vec::new);
    assert_eq!(screen(&u), "B", "A fired as it went down");
    let held = u.app.inspect()["presenter"]["held"].clone();
    assert!(held.as_array().is_some_and(|h| h.contains(&json!("Gamepad X"))), "X is held too: {held}");
    u.frames(40, Vec::new);
    crate::control::handle(&mut u.app, &ctx, "ui.input", &json!({"events": [{"gamepad": "X", "pressed": false}]})).unwrap();
    u.frames(3, Vec::new);
    assert_eq!(screen(&u), "C", "X let go after its hold time plays its release");
}

#[test]
fn a_key_let_go_and_pressed_again_in_one_frame_plays_its_release() {
    let mut u = setup("keyRelease", "K", 500);
    hold_k(&mut u, 40, false);
    assert_eq!(screen(&u), "A");
    // Up and down again before the next frame: the first hold still ends in its release.
    u.frame(vec![key(Key::K, false), key(Key::K, true)]);
    u.frames(2, Vec::new);
    assert_eq!(screen(&u), "B", "the release in between fires");
    assert_eq!(u.app.inspect()["presenter"]["held"], json!(["K"]), "the new press is held, timed from itself");
}

#[test]
fn a_hold_that_ran_out_fires_even_when_its_release_comes_in_the_same_frame() {
    // 500 ms is 30 frames: the first frame past it also lets go of the key.
    let mut u = setup("keyPress", "K", 500);
    hold_k(&mut u, 29, false);
    assert_eq!(screen(&u), "A", "not held long enough yet");
    u.frame(vec![key(Key::K, false)]);
    u.frames(2, Vec::new);
    assert_eq!(screen(&u), "B", "it was held its hold time before it was let go");
}

#[test]
fn a_held_button_does_nothing_behind_a_link_notice() {
    // Gamepad X held 500 ms goes to B; Gamepad A opens a link, whose notice then shows.
    let mut s = Session::new();
    let a = frame(&mut s, "A", 0.0);
    let b = frame(&mut s, "B", 400.0);
    let hot = id(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 30, "height": 30, "parent": a})));
    on(&mut s, hot, "keyPress", "Gamepad X", 500, json!({"type": "navigate", "dest": b}));
    on(&mut s, hot, "keyPress", "Gamepad A", 0, json!({"type": "openUrl", "url": "https://example.com/"}));
    let mut u = Harness::new(s);
    u.run("proto.present", json!({"start": a}));
    u.frames(2, Vec::new);
    let ctx = u.ctx.clone();
    let press = json!({"events": [{"gamepad": "X", "pressed": true}, {"gamepad": "A"}]});
    crate::control::handle(&mut u.app, &ctx, "ui.input", &press).unwrap();
    u.frames(3, Vec::new);
    assert_eq!(u.app.inspect()["presenter"]["linkNotice"], "https://example.com/", "the link waits behind its notice");
    u.frames(40, Vec::new);
    assert_eq!(screen(&u), "A", "X's hold time ran out behind the notice: cancelled");
    assert_eq!(u.app.inspect()["presenter"]["held"], json!([]), "X was let go of");
}

#[test]
fn repeats_of_a_held_prototype_key_reach_neither_the_editor_nor_its_hold_time() {
    // In the preview pane, ArrowRight let go of after a 1 s hold goes to B. A layer outside the
    // prototype is selected in the editor, where ArrowRight nudges it.
    let mut s = Session::new();
    let a = frame(&mut s, "A", 0.0);
    let b = frame(&mut s, "B", 400.0);
    let hot = id(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 30, "height": 30, "parent": a})));
    on(&mut s, hot, "keyRelease", "ArrowRight", 1000, json!({"type": "navigate", "dest": b}));
    let loose = id(&ex(&mut s, "shape.rectangle", json!({"x": 900, "y": 0, "width": 40, "height": 40})));
    ex(&mut s, "select.set", json!({"ids": [loose]}));
    let x = |u: &Harness| u.app.session.doc().unwrap().node(loose).unwrap().transform;
    let mut u = Harness::new(s);
    u.run("proto.preview", json!({"start": a}));
    let over = Event::PointerMoved(u.pane().center());
    u.frame(vec![over.clone()]);
    let before = x(&u);
    let repeat = Event::Key { key: Key::ArrowRight, physical_key: None, pressed: true, repeat: true, modifiers: Modifiers::NONE };
    u.frame(vec![over.clone(), key(Key::ArrowRight, true)]);
    // The keyboard repeats it for well past the hold time.
    u.frames(80, || vec![repeat.clone()]);
    assert_eq!(x(&u), before, "the repeats didn't nudge the editor's selection");
    assert_eq!(u.preview()["name"], "A", "a release doesn't fire while the key is held");
    u.frame(vec![key(Key::ArrowRight, false)]);
    u.frames(2, Vec::new);
    assert_eq!(u.preview()["name"], "B", "the repeats didn't restart the hold time: the release fires");
    assert_eq!(x(&u), before);
}

#[test]
fn a_prototype_key_waiting_its_turn_is_kept_from_the_editor() {
    // In the preview pane, K goes to B and ArrowRight to C, both on A. Both go down in one
    // frame: K fires, so ArrowRight waits for the next frame, and meanwhile the editor's
    // ArrowRight must not nudge the layer selected outside the prototype.
    let mut s = Session::new();
    let a = frame(&mut s, "A", 0.0);
    let b = frame(&mut s, "B", 400.0);
    let c = frame(&mut s, "C", 800.0);
    let hot = id(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 30, "height": 30, "parent": a})));
    on(&mut s, hot, "keyPress", "K", 0, json!({"type": "navigate", "dest": b}));
    on(&mut s, hot, "keyPress", "ArrowRight", 0, json!({"type": "navigate", "dest": c}));
    let loose = id(&ex(&mut s, "shape.rectangle", json!({"x": 1300, "y": 0, "width": 40, "height": 40})));
    ex(&mut s, "select.set", json!({"ids": [loose]}));
    let x = |u: &Harness| u.app.session.doc().unwrap().node(loose).unwrap().transform;
    let mut u = Harness::new(s);
    u.run("proto.preview", json!({"start": a}));
    let over = Event::PointerMoved(u.pane().center());
    u.frame(vec![over.clone()]);
    let before = x(&u);
    u.frame(vec![over.clone(), key(Key::K, true), key(Key::ArrowRight, true)]);
    u.frames(3, Vec::new);
    assert_eq!(u.preview()["name"], "B", "K fired first");
    assert_eq!(x(&u), before, "the prototype's ArrowRight didn't nudge the editor's selection");
}

#[test]
fn keys_left_waiting_ask_for_the_next_frame() {
    // On A, K and L count up a variable (nothing on screen changes) and J goes to B. All three
    // pressed in one frame: K fires and the rest wait. The next frame, which had no input of its
    // own, plays L and leaves J waiting: it must ask to be followed at once, so J plays without
    // further input on a still prototype.
    let mut s = Session::new();
    let a = frame(&mut s, "A", 0.0);
    let b = frame(&mut s, "B", 400.0);
    ex(&mut s, "variable.createCollection", json!({"name": "Run", "modes": ["Default"]}));
    ex(&mut s, "variable.create", json!({"collection": "Run", "name": "count", "type": "number", "value": 0}));
    let count = s.doc().unwrap().variables.get("count").map(|v| v.id.clone()).unwrap();
    let inc = json!({"op": {"op": "add", "args": [{"value": {"type": "alias", "value": count}}, {"value": {"type": "number", "value": 1}}]}});
    let on_a = id(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 30, "height": 30, "parent": a})));
    for k in ["K", "L"] {
        on(&mut s, on_a, "keyPress", k, 0, json!({"type": "setVariable", "variable": count, "value": null, "expr": inc}));
    }
    on(&mut s, on_a, "keyPress", "J", 0, json!({"type": "navigate", "dest": b}));
    let mut u = Harness::new(s);
    u.run("proto.present", json!({"start": a}));
    // Left alone, the player settles: it no longer asks for a frame at once.
    let delay = |out: &egui::FullOutput| out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    let idle = (0..600).map(|_| delay(&u.frame_output(Vec::new()))).find(|d| !d.is_zero());
    let idle = idle.unwrap_or_else(|| panic!("the player never settles"));
    u.frame(vec![key(Key::K, true), key(Key::L, true), key(Key::J, true)]);
    let out = u.frame_output(Vec::new());
    assert_eq!(screen(&u), "A", "K and L fired; J waits");
    let waiting = delay(&out);
    assert!(waiting < idle && waiting.is_zero(), "J waiting asks for the next frame at once: {waiting:?} (idle {idle:?})");
    u.frame(Vec::new());
    assert_eq!(screen(&u), "B", "J played on the next frame");
}

#[test]
fn a_key_left_to_the_editor_as_it_arrives_never_plays_in_the_prototype() {
    // In the preview pane, K on A goes to B, and ArrowRight is bound only on B (to C). Both go
    // down in one frame while A shows: A doesn't use ArrowRight, so the editor gets it and nudges
    // the layer selected outside the prototype. Once B shows, that same ArrowRight must not go
    // on to C as well.
    let mut s = Session::new();
    let a = frame(&mut s, "A", 0.0);
    let b = frame(&mut s, "B", 400.0);
    let c = frame(&mut s, "C", 800.0);
    let on_a = id(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 30, "height": 30, "parent": a})));
    let on_b = id(&ex(&mut s, "shape.rectangle", json!({"x": 410, "y": 10, "width": 30, "height": 30, "parent": b})));
    on(&mut s, on_a, "keyPress", "K", 0, json!({"type": "navigate", "dest": b}));
    on(&mut s, on_b, "keyPress", "ArrowRight", 0, json!({"type": "navigate", "dest": c}));
    let loose = id(&ex(&mut s, "shape.rectangle", json!({"x": 1300, "y": 0, "width": 40, "height": 40})));
    ex(&mut s, "select.set", json!({"ids": [loose]}));
    let x = |u: &Harness| u.app.session.doc().unwrap().node(loose).unwrap().transform;
    let mut u = Harness::new(s);
    u.run("proto.preview", json!({"start": a}));
    let over = Event::PointerMoved(u.pane().center());
    u.frame(vec![over.clone()]);
    let before = x(&u);
    u.frame(vec![over.clone(), key(Key::K, true), key(Key::ArrowRight, true)]);
    u.frames(3, Vec::new);
    let nudged = x(&u) != before;
    assert_eq!(u.preview()["name"], "B", "the ArrowRight that went to the editor didn't play B's interaction (nudged: {nudged})");
    // A later ArrowRight, pressed while B shows, is B's.
    u.frame(vec![over.clone(), key(Key::ArrowRight, false)]);
    u.frame(vec![over.clone(), key(Key::ArrowRight, true)]);
    u.frames(2, Vec::new);
    assert_eq!(u.preview()["name"], "C", "pressed while B shows, it plays B's interaction");
}

#[test]
fn a_key_held_as_the_editors_never_times_a_prototype_hold() {
    // In the preview pane, A doesn't use ArrowDown; K on A goes to B, where holding ArrowDown
    // 500 ms goes to C. ArrowDown goes down on A (the editor's: it nudges the selection), then K
    // goes to B while ArrowDown stays held: that press must not time B's hold. A fresh press on
    // B is the prototype's.
    let mut s = Session::new();
    let a = frame(&mut s, "A", 0.0);
    let b = frame(&mut s, "B", 400.0);
    let c = frame(&mut s, "C", 800.0);
    let on_a = id(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 30, "height": 30, "parent": a})));
    let on_b = id(&ex(&mut s, "shape.rectangle", json!({"x": 410, "y": 10, "width": 30, "height": 30, "parent": b})));
    on(&mut s, on_a, "keyPress", "K", 0, json!({"type": "navigate", "dest": b}));
    on(&mut s, on_b, "keyPress", "ArrowDown", 500, json!({"type": "navigate", "dest": c}));
    let loose = id(&ex(&mut s, "shape.rectangle", json!({"x": 1300, "y": 0, "width": 40, "height": 40})));
    ex(&mut s, "select.set", json!({"ids": [loose]}));
    let y = |u: &Harness| u.app.session.doc().unwrap().node(loose).unwrap().transform;
    let mut u = Harness::new(s);
    u.run("proto.preview", json!({"start": a}));
    let over = Event::PointerMoved(u.pane().center());
    u.frame(vec![over.clone()]);
    let before = y(&u);
    u.frame(vec![over.clone(), key(Key::ArrowDown, true)]);
    u.frames(2, || vec![over.clone()]);
    assert_ne!(y(&u), before, "on A the editor took ArrowDown");
    u.frame(vec![over.clone(), key(Key::K, true)]);
    u.frame(vec![over.clone(), key(Key::K, false)]);
    assert_eq!(u.preview()["name"], "B");
    // Held well past B's hold time, still the editor's press.
    u.frames(60, || vec![over.clone()]);
    assert_eq!(u.preview()["name"], "B", "the editor's ArrowDown didn't time B's hold");
    u.frame(vec![over.clone(), key(Key::ArrowDown, false)]);
    u.frames(2, || vec![over.clone()]);
    assert_eq!(u.preview()["name"], "B", "nor did letting it go play anything");
    // Pressed again while B shows, it is B's: held 500 ms, it goes to C.
    u.frame(vec![over.clone(), key(Key::ArrowDown, true)]);
    u.frames(40, || vec![over.clone()]);
    assert_eq!(u.preview()["name"], "C", "a fresh press on B times B's hold");
}
