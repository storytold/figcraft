//! The player's side of the prototyping tail, written from the public documentation: controller
//! buttons play key/gamepad triggers (from the system's controllers and injected through the
//! control channel; no physical controller needed), and widgets react to clicks in a presented
//! prototype. Each case states the rule and a one-line derivation; "docs silent" cases pin what
//! FigCraft does. The model's side is the engine's `proto_tail_tests`.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use base64::Engine as _;
use egui::{Event, PointerButton, Rect, pos2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::Services;
use crate::present_tests::{Ui as Harness, id};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn frame(s: &mut Session, name: &str, x: f64) -> NodeId {
    id(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": 300, "height": 400, "name": name})))
}

fn key_trigger(s: &mut Session, layer: NodeId, key: &str, action: Value) {
    ex(
        s,
        "proto.interaction.add",
        json!({"id": layer, "trigger": {"type": "keyPress", "key": key}, "action": action, "transition": {"type": "instant"}}),
    );
}

fn screen(u: &Harness) -> String {
    u.app.inspect()["presenter"]["name"].as_str().unwrap_or_default().to_string()
}

/// Controllers as the system reports them: the buttons held (bit i: standard index i), and how
/// often the player asked.
struct FakePads {
    held: Arc<AtomicU32>,
    polls: Arc<AtomicUsize>,
}

impl Services for FakePads {
    fn gamepad_held(&mut self) -> u32 {
        self.polls.fetch_add(1, Ordering::Relaxed);
        self.held.load(Ordering::Relaxed)
    }
}

/// Screens A (presented) and B: a layer on A whose "Gamepad A" trigger goes to B, one on B whose
/// "Gamepad B" trigger goes back; the fake controllers attached.
fn pads_setup() -> (Harness, Arc<AtomicU32>, Arc<AtomicUsize>) {
    let mut s = Session::new();
    let a = frame(&mut s, "A", 0.0);
    let b = frame(&mut s, "B", 400.0);
    let on_a = id(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 30, "height": 30, "parent": a})));
    let on_b = id(&ex(&mut s, "shape.rectangle", json!({"x": 410, "y": 10, "width": 30, "height": 30, "parent": b})));
    key_trigger(&mut s, on_a, "Gamepad A", json!({"type": "navigate", "dest": b}));
    key_trigger(&mut s, on_b, "Gamepad B", json!({"type": "back"}));
    let (held, polls) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicUsize::new(0)));
    let mut u = Harness::new(s);
    u.app.services = Box::new(FakePads { held: held.clone(), polls: polls.clone() });
    u.run("proto.present", json!({"start": a}));
    (u, held, polls)
}

#[test]
fn controller_buttons_play_key_gamepad_triggers() {
    let (mut u, held, polls) = pads_setup();
    assert_eq!(u.app.inspect()["presenter"]["gamepad"], json!(true));
    assert_eq!(screen(&u), "A");
    // (buttons held, screen after, derivation)
    let steps = [
        (0b01, "B", "pressing the trigger's button anywhere on the screen plays it, like its key"),
        (0b01, "B", "a button held down plays once, not again every frame"),
        (0b11, "A", "another button while one is held: B's trigger goes back"),
        (0b00, "A", "releasing does nothing (the trigger is a press)"),
        (1 << 2, "A", "a button no trigger names does nothing"),
        (0b01, "B", "pressed again after letting go: plays again"),
    ];
    for (bits, want, why) in steps {
        held.store(bits, Ordering::Relaxed);
        u.frames(2, Vec::new);
        assert_eq!(screen(&u), want, "held {bits:#b}: {why}");
    }
    assert!(polls.load(Ordering::Relaxed) >= steps.len() * 2, "polled every frame while presenting");
    // The control channel presses buttons too: by short name, trigger name or index.
    let ctx = u.ctx.clone();
    held.store(0, Ordering::Relaxed);
    for (button, want) in [(json!("B"), "A"), (json!("gamepad a"), "B"), (json!(1), "A")] {
        crate::control::handle(&mut u.app, &ctx, "ui.input", &json!({"events": [{"gamepad": button}]})).unwrap();
        u.frames(2, Vec::new);
        assert_eq!(screen(&u), want, "{button}");
    }
    for junk in [json!("Z"), json!(17), json!(-1), json!(null), json!([0])] {
        let e = crate::control::handle(&mut u.app, &ctx, "ui.input", &json!({"events": [{"gamepad": junk}]})).unwrap_err();
        assert!(e.contains("unknown controller button"), "{junk}: {e}");
    }
}

#[test]
fn prototypes_without_gamepad_triggers_dont_poll() {
    let mut s = Session::new();
    let a = frame(&mut s, "A", 0.0);
    let held = Arc::new(AtomicU32::new(1));
    let polls = Arc::new(AtomicUsize::new(0));
    let mut u = Harness::new(s);
    u.app.services = Box::new(FakePads { held, polls: polls.clone() });
    let ctx = u.ctx.clone();
    // Nothing plays: a controller button needs a prototype to go to.
    let e = crate::control::handle(&mut u.app, &ctx, "ui.input", &json!({"events": [{"gamepad": "A"}]})).unwrap_err();
    assert!(e.contains("prototype that is playing"), "{e}");
    u.run("proto.present", json!({"start": a}));
    u.frames(5, Vec::new);
    assert_eq!(u.app.inspect()["presenter"]["gamepad"], json!(false));
    assert_eq!(polls.load(Ordering::Relaxed), 0, "no gamepad triggers: the controllers are left alone");
}

/// A widget plugin: inserted it shows "one" (state n: 1) with a clickable square `inc`; clicked,
/// it shows "two" (n: 2).
fn widget_module() -> Vec<u8> {
    let look = |n: u32, label: &str| {
        json!({"state": {"n": n}, "root": {"type": "frame", "name": "Tally", "layout": "horizontal", "gap": 8, "padding": 10, "fill": "#FFFFFF",
            "children": [{"type": "text", "text": label, "size": 12}, {"type": "rectangle", "target": "inc", "width": 40, "height": 40, "fill": "#0D99FF"}]}})
        .to_string()
    };
    let (one, two) = (look(1, "one"), look(2, "two"));
    // Clicked when the input holds `"tar` (the event's target), read as one little-endian i32.
    let wat = format!(
        r#"(module
          (import "figcraft" "reply_read" (func $reply_read (param i32 i32) (result i32)))
          (import "figcraft" "widget_render" (func $render (param i32 i32) (result i32)))
          (memory (export "memory") 2)
          (data (i32.const 1000) "{}") (data (i32.const 5000) "{}")
          (func (export "figcraft_run") (param $n i32) (result i32) (local $i i32)
            (drop (call $reply_read (i32.const 20000) (local.get $n)))
            (block $done (loop $scan
              (br_if $done (i32.gt_s (i32.add (local.get $i) (i32.const 4)) (local.get $n)))
              (if (i32.eq (i32.load (i32.add (i32.const 20000) (local.get $i))) (i32.const 0x72617422))
                (then (drop (call $render (i32.const 5000) (i32.const {}))) (return (i32.const 0))))
              (local.set $i (i32.add (local.get $i) (i32.const 1)))
              (br $scan)))
            (drop (call $render (i32.const 1000) (i32.const {})))
            (i32.const 0)))"#,
        one.replace('"', "\\\""),
        two.replace('"', "\\\""),
        two.len(),
        one.len()
    );
    wat::parse_str(&wat).unwrap()
}

/// Screen A (presented) holding the widget; the widget and its clickable square.
fn widget_setup() -> (Harness, NodeId, NodeId) {
    let mut s = Session::new();
    let manifest = json!({"id": "org.test.tally", "name": "Tally", "version": "1.0.0", "main": "w.wasm", "api": 3, "widget": true, "permissions": {"access": "read"}});
    ex(&mut s, "plugin.import", json!({"manifest": manifest, "wasm": base64::engine::general_purpose::STANDARD.encode(widget_module())}));
    let a = frame(&mut s, "A", 0.0);
    let w = id(&ex(&mut s, "widget.insert", json!({"plugin": "org.test.tally", "x": 40, "y": 40})));
    ex(&mut s, "node.reparent", json!({"ids": [w], "parent": a}));
    let doc = s.doc().unwrap();
    let square = doc.subtree(w).into_iter().find(|i| doc.node(*i).is_some_and(|n| n.plugin_data.contains_key("figcraft.widget.target"))).unwrap();
    let mut u = Harness::new(s);
    u.run("proto.present", json!({"start": a}));
    u.frames(2, Vec::new);
    (u, w, square)
}

fn state(doc: &figcraft_doc::Document, w: NodeId) -> String {
    doc.node(w).and_then(|n| n.plugin_data.get("figcraft.widget.state").cloned()).unwrap_or_default()
}

/// Where layer `id` shows in the presenter.
fn on_screen(u: &Harness, id: NodeId) -> Rect {
    let p = u.app.ui.present.as_ref().unwrap();
    let (_, place, _) = p.shown.unwrap();
    place.rect(p.doc.as_ref().unwrap().world_bounds(id).unwrap())
}

fn toast(u: &Harness) -> Option<String> {
    u.app.ui.toast.as_ref().map(|t| t.0.clone())
}

fn click(u: &mut Harness, at: egui::Pos2) {
    let b = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    u.frame(vec![Event::PointerMoved(at)]);
    u.frame(vec![b(true)]);
    u.frame(vec![b(false)]);
    u.frames(2, Vec::new);
}

#[test]
fn widgets_react_to_clicks_in_the_presented_prototype() {
    let (mut u, w, square) = widget_setup();
    let player = |u: &Harness| state(u.app.ui.present.as_ref().unwrap().doc.as_ref().unwrap(), w);
    let undo = u.app.session.ds().unwrap().history.undo.len();
    assert_eq!(player(&u), r#"{"n":1}"#);
    // A click on a clickable part calls the plugin back, which redraws the widget in the prototype.
    let r = on_screen(&u, square);
    click(&mut u, r.center());
    assert_eq!(player(&u), r#"{"n":2}"#, "the widget reacted in the prototype");
    // Docs silent (pinned): the state is the prototype's; the file, its history and the canvas
    // keep theirs, and restarting starts over.
    assert_eq!(state(u.app.session.doc().unwrap(), w), r#"{"n":1}"#);
    assert_eq!(u.app.session.ds().unwrap().history.undo.len(), undo);
    assert_eq!(toast(&u), None, "no error");
    let r_key = |pressed| Event::Key { key: egui::Key::R, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    u.frame(vec![r_key(true), r_key(false)]);
    u.frames(2, Vec::new);
    assert_eq!(player(&u), r#"{"n":1}"#, "restarted");
    // A click on the widget outside its clickable parts, or beside it, calls nothing.
    let whole = on_screen(&u, w);
    click(&mut u, pos2(whole.min.x + 3.0, whole.min.y + 3.0));
    click(&mut u, pos2(whole.max.x + 30.0, whole.max.y + 30.0));
    assert_eq!(player(&u), r#"{"n":1}"#);
}

#[test]
fn a_widget_without_its_plugin_says_so_and_stays() {
    let (mut u, w, square) = widget_setup();
    u.app.session.execute("plugin.remove", &json!({"id": "org.test.tally"})).unwrap();
    let r = on_screen(&u, square);
    click(&mut u, r.center());
    let p = u.app.ui.present.as_ref().unwrap();
    assert_eq!(state(p.doc.as_ref().unwrap(), w), r#"{"n":1}"#);
    assert!(toast(&u).is_some_and(|t| t.contains("no plugin")), "{:?}", toast(&u));
}

/// A widget plugin (API 14) with a field, one line of at most 5 characters with a placeholder,
/// and a clickable square `go`. Inserted or clicked it draws the field empty (its state stays);
/// an edit draws nothing (the value stays).
fn field_module() -> Vec<u8> {
    let look = json!({"root": {"type": "frame", "name": "Form", "layout": "vertical", "padding": 10, "fill": "#FFFFFF", "children": [
        {"type": "text", "name": "Name", "field": "name", "text": "", "placeholder": "Your name", "maxLength": 5, "singleLine": true, "size": 14, "width": 160},
        {"type": "rectangle", "name": "Go", "target": "go", "width": 20, "height": 20, "fill": "#0D99FF"}]}});
    form_module(&look, false, None)
}

/// A widget plugin drawing `look` when inserted, clicked or its timer fires, and after a field
/// edit only when `redraws` (a redraw makes new layers). With `timer` (a `widget_timer` request),
/// a click also asks for it.
fn form_module(look: &Value, redraws: bool, timer: Option<&Value>) -> Vec<u8> {
    let (look, timer) = (look.to_string(), timer.map(Value::to_string).unwrap_or_default());
    // Needles read as one little-endian i32: `"fie` (a field edit's field), `"tim` (a timer's
    // event), `"tar` (a click's target); bytes JSON never holds stand for "never".
    let never = 0x7fff_ffff;
    let edits = if redraws { never } else { 0x6569_6622 };
    let clicks = if timer.is_empty() { never } else { 0x7261_7422 };
    let q = |s: &str| s.replace('"', "\\\"");
    let wat = format!(
        r#"(module
          (import "figcraft" "reply_read" (func $reply_read (param i32 i32) (result i32)))
          (import "figcraft" "widget_render" (func $render (param i32 i32) (result i32)))
          (import "figcraft" "widget_timer" (func $timer (param i32 i32) (result i32)))
          (memory (export "memory") 2)
          (data (i32.const 1000) "{}") (data (i32.const 13000) "{}")
          (func $has (param $n i32) (param $needle i32) (result i32) (local $i i32)
            (block $done (loop $scan
              (br_if $done (i32.gt_s (i32.add (local.get $i) (i32.const 4)) (local.get $n)))
              (if (i32.eq (i32.load (i32.add (i32.const 20000) (local.get $i))) (local.get $needle)) (then (return (i32.const 1))))
              (local.set $i (i32.add (local.get $i) (i32.const 1)))
              (br $scan)))
            (i32.const 0))
          (func (export "figcraft_run") (param $n i32) (result i32)
            (drop (call $reply_read (i32.const 20000) (local.get $n)))
            (if (call $has (local.get $n) (i32.const {edits})) (then (return (i32.const 0))))
            (drop (call $render (i32.const 1000) (i32.const {})))
            (if (call $has (local.get $n) (i32.const 0x6d697422)) (then (return (i32.const 0))))
            (if (call $has (local.get $n) (i32.const {clicks})) (then (drop (call $timer (i32.const 13000) (i32.const {})))))
            (i32.const 0)))"#,
        q(&look),
        q(&timer),
        look.len(),
        timer.len()
    );
    wat::parse_str(&wat).unwrap()
}

/// The delay of the timer the test widget asks for when it's inserted, and a wait that outlasts
/// it.
const TIMER_MS: u64 = 300;
const PAST_DUE: std::time::Duration = std::time::Duration::from_millis(TIMER_MS * 2);
/// The delay of the timer a click asks for: long enough for the click's frames and a restart to
/// pass first, even in a slow (instrumented) build, and a wait that outlasts it.
const CLICK_TIMER_MS: u64 = 3000;
const PAST_CLICK_DUE: std::time::Duration = std::time::Duration::from_millis(CLICK_TIMER_MS + 600);

/// A widget plugin with timers (API 13): inserted it shows "one" (n: 1) and asks for timer `d`
/// ([`TIMER_MS`]); a click on its square `inc` shows "two" (n: 2) and asks for `d` and for `p`
/// ([`CLICK_TIMER_MS`]), which fires while presenting; any timer shows "fired" (n: 3).
fn timer_module() -> Vec<u8> {
    let look = |n: u32, label: &str| {
        json!({"state": {"n": n}, "root": {"type": "frame", "name": "Ticker", "layout": "horizontal", "gap": 8, "padding": 10, "fill": "#FFFFFF",
            "children": [{"type": "text", "text": label, "size": 12}, {"type": "rectangle", "target": "inc", "width": 40, "height": 40, "fill": "#0D99FF"}]}})
        .to_string()
    };
    let (one, two, fired) = (look(1, "one"), look(2, "two"), look(3, "fired"));
    let d = json!({"name": "d", "afterMs": TIMER_MS}).to_string();
    let p = json!({"name": "p", "afterMs": CLICK_TIMER_MS, "whilePresenting": true}).to_string();
    let q = |s: &str| s.replace('"', "\\\"");
    // `"tim` (a timer's event) and `"tar` (a click's), each read as one little-endian i32.
    let wat = format!(
        r#"(module
          (import "figcraft" "reply_read" (func $reply_read (param i32 i32) (result i32)))
          (import "figcraft" "widget_render" (func $render (param i32 i32) (result i32)))
          (import "figcraft" "widget_timer" (func $timer (param i32 i32) (result i32)))
          (memory (export "memory") 2)
          (data (i32.const 1000) "{}") (data (i32.const 5000) "{}") (data (i32.const 9000) "{}")
          (data (i32.const 13000) "{}") (data (i32.const 13200) "{}")
          (func $has (param $n i32) (param $needle i32) (result i32) (local $i i32)
            (block $done (loop $scan
              (br_if $done (i32.gt_s (i32.add (local.get $i) (i32.const 4)) (local.get $n)))
              (if (i32.eq (i32.load (i32.add (i32.const 20000) (local.get $i))) (local.get $needle)) (then (return (i32.const 1))))
              (local.set $i (i32.add (local.get $i) (i32.const 1)))
              (br $scan)))
            (i32.const 0))
          (func (export "figcraft_run") (param $n i32) (result i32)
            (drop (call $reply_read (i32.const 20000) (local.get $n)))
            (if (call $has (local.get $n) (i32.const 0x6d697422))
              (then (drop (call $render (i32.const 9000) (i32.const {}))) (return (i32.const 0))))
            (if (call $has (local.get $n) (i32.const 0x72617422))
              (then
                (drop (call $render (i32.const 5000) (i32.const {})))
                (drop (call $timer (i32.const 13000) (i32.const {})))
                (drop (call $timer (i32.const 13200) (i32.const {})))
                (return (i32.const 0))))
            (drop (call $render (i32.const 1000) (i32.const {})))
            (drop (call $timer (i32.const 13000) (i32.const {})))
            (i32.const 0)))"#,
        q(&one),
        q(&two),
        q(&fired),
        q(&d),
        q(&p),
        fired.len(),
        two.len(),
        d.len(),
        p.len(),
        one.len(),
        d.len()
    );
    wat::parse_str(&wat).unwrap()
}

/// Screen A (presented) holding the form widget; the widget and its field.
fn field_setup() -> (Harness, NodeId, NodeId) {
    let (u, w) = form_setup(field_module());
    let field = u.app.session.doc().unwrap().node(w).unwrap().children[0];
    (u, w, field)
}

/// Screen A (presented) holding a widget of plugin `module`; the widget.
fn form_setup(module: Vec<u8>) -> (Harness, NodeId) {
    let mut s = Session::new();
    let manifest = json!({"id": "org.test.form", "name": "Form", "version": "1.0.0", "main": "w.wasm", "api": 14, "widget": true, "permissions": {"access": "read"}});
    ex(&mut s, "plugin.import", json!({"manifest": manifest, "wasm": base64::engine::general_purpose::STANDARD.encode(module)}));
    let a = frame(&mut s, "A", 0.0);
    let w = id(&ex(&mut s, "widget.insert", json!({"plugin": "org.test.form", "x": 40, "y": 40})));
    ex(&mut s, "node.reparent", json!({"ids": [w], "parent": a}));
    // A fixed size, so each field has an area to click on even where no font lays its text out.
    let fields: Vec<NodeId> = s
        .doc()
        .unwrap()
        .node(w)
        .unwrap()
        .children
        .iter()
        .copied()
        .filter(|c| figcraft_engine::widgets::field_of(s.doc().unwrap(), *c).is_some())
        .collect();
    for field in fields {
        ex(&mut s, "node.set", json!({"id": field, "props": {"textAutoResize": "none", "width": 160, "height": 20}}));
    }
    let mut u = Harness::new(s);
    u.run("proto.present", json!({"start": a}));
    u.frames(2, Vec::new);
    (u, w)
}

/// A click at `at` pressed and released in one frame, as a quick tap can arrive.
fn tap(u: &mut Harness, at: egui::Pos2) {
    let b = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    u.frame(vec![Event::PointerMoved(at), b(true), b(false)]);
    u.frames(2, Vec::new);
}

fn key(key: egui::Key) -> Vec<Event> {
    let k = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    vec![k(true), k(false)]
}

/// The value field `field` of the presented copy holds (empty while its placeholder shows), and
/// what it shows.
fn typed(u: &Harness, field: NodeId) -> (String, String) {
    let doc = u.app.ui.present.as_ref().unwrap().doc.as_ref().unwrap();
    let shown = doc.node(field).unwrap().kind.text().unwrap().characters.clone();
    (figcraft_engine::widgets::field_value(doc, field).unwrap(), shown)
}

#[test]
fn a_widget_field_takes_typing_in_the_presented_prototype_within_its_settings() {
    let (mut u, w, field) = field_setup();
    let undo = u.app.session.ds().unwrap().history.undo.len();
    assert_eq!(typed(&u, field), (String::new(), "Your name".into()), "the placeholder shows in the prototype");
    // A click on the field opens a box over it with the keyboard: typing and pasting stop at five
    // characters, and a pasted line break is a space.
    let at = on_screen(&u, field).center();
    click(&mut u, at);
    assert!(crate::a11y::field_focused(&u.ctx), "the field takes the keyboard");
    u.frame(vec![Event::Text("ab".into())]);
    u.frame(vec![Event::Paste("c\nd".into())]);
    u.frame(vec![Event::Text("zz".into())]);
    // Enter ends a single-line field: the value reaches the widget on the prototype's copy.
    u.frame(key(egui::Key::Enter));
    u.frames(2, Vec::new);
    assert_eq!(typed(&u, field), ("abc d".into(), "abc d".into()));
    assert_eq!(state(u.app.ui.present.as_ref().unwrap().doc.as_ref().unwrap(), w), r#"{"name":"abc d"}"#);
    assert!(u.app.ui.present.is_some(), "Enter didn't end the presentation");
    // The file, its history and the canvas keep theirs.
    assert_eq!(state(u.app.session.doc().unwrap(), w), "");
    assert_eq!(u.app.session.ds().unwrap().history.undo.len(), undo);
    assert_eq!(toast(&u), None, "no error");
    // Escape drops what was typed and keeps the presentation.
    let at = on_screen(&u, field).center();
    click(&mut u, at);
    u.frame(vec![Event::Text("x".into())]);
    u.frame(key(egui::Key::Escape));
    u.frames(2, Vec::new);
    assert!(u.app.ui.present.is_some(), "Escape in the field only ends the typing");
    assert_eq!(typed(&u, field).0, "abc d");
}

/// Whether a widget's field is being typed in in the presenter.
fn editing(u: &Harness) -> bool {
    u.app.ui.present.as_ref().unwrap().field_edit.is_some()
}

#[test]
fn a_pasted_windows_line_break_counts_as_one_space_in_the_prototype() {
    let (mut u, _, field) = field_setup();
    let at = on_screen(&u, field).center();
    click(&mut u, at);
    // At the limit of five, as on the canvas: the line break is one space, and "d" still fits.
    u.frame(vec![Event::Paste("ab\r\ncd".into())]);
    u.frame(key(egui::Key::Enter));
    u.frames(2, Vec::new);
    assert_eq!(typed(&u, field).0, "ab cd");
}

#[test]
fn a_typed_list_mark_stays_text_in_the_prototype() {
    let (mut u, w, field) = field_setup();
    let at = on_screen(&u, field).center();
    click(&mut u, at);
    // Typed a key at a time, "- " starts no list here either.
    for c in ["-", " ", "a"] {
        u.frame(vec![Event::Text(c.into())]);
    }
    u.frame(key(egui::Key::Enter));
    u.frames(2, Vec::new);
    assert_eq!(state(u.app.ui.present.as_ref().unwrap().doc.as_ref().unwrap(), w), r#"{"name":"- a"}"#);
}

#[test]
fn a_widget_timer_waits_while_its_field_is_typed_in() {
    let look = json!({"root": {"type": "frame", "name": "Form", "layout": "vertical", "padding": 10, "fill": "#FFFFFF", "children": [
        {"type": "text", "name": "Name", "field": "name", "text": "", "maxLength": 5, "singleLine": true, "size": 14, "width": 160},
        {"type": "rectangle", "name": "Go", "target": "go", "width": 20, "height": 20, "fill": "#0D99FF"}]}});
    let timer = json!({"name": "t", "afterMs": TIMER_MS, "whilePresenting": true});
    let (mut u, w) = form_setup(form_module(&look, false, Some(&timer)));
    let child = |u: &Harness, i: usize| u.app.ui.present.as_ref().unwrap().doc.as_ref().unwrap().node(w).unwrap().children[i];
    let timers = |u: &Harness| u.app.ui.present.as_ref().unwrap().widget_timers.len();
    // A click on the square asks for a timer that redraws the widget on the prototype's copy.
    let at = on_screen(&u, child(&u, 1)).center();
    click(&mut u, at);
    assert_eq!(timers(&u), 1);
    let field = child(&u, 0);
    let at = on_screen(&u, field).center();
    click(&mut u, at);
    u.frame(vec![Event::Text("Ada".into())]);
    // Due while typing, it waits: the field keeps its layer and the box its typing.
    past_due(&mut u);
    assert_eq!((timers(&u), child(&u, 0), editing(&u)), (1, field, true));
    // Ending the typing hands the value on, then the timer fires.
    u.frame(key(egui::Key::Enter));
    u.frames(2, Vec::new);
    assert_eq!((timers(&u), editing(&u), toast(&u)), (0, false, None));
    assert_ne!(child(&u, 0), field, "the timer redrew the widget");
    assert_eq!(state(u.app.ui.present.as_ref().unwrap().doc.as_ref().unwrap(), w), r#"{"name":"Ada"}"#);
}

#[test]
fn a_click_on_the_widget_comes_after_the_typing_it_ends() {
    let (mut u, w, field) = field_setup();
    let at = on_screen(&u, field).center();
    click(&mut u, at);
    u.frame(vec![Event::Text("Ada".into())]);
    // The click on the widget's square ends the typing: the value reaches the plugin first, and
    // the click's redraw keeps it in the state.
    let go = u.app.ui.present.as_ref().unwrap().doc.as_ref().unwrap().node(w).unwrap().children[1];
    let at = on_screen(&u, go).center();
    click(&mut u, at);
    assert_eq!(state(u.app.ui.present.as_ref().unwrap().doc.as_ref().unwrap(), w), r#"{"name":"Ada"}"#);
    assert_eq!((toast(&u), editing(&u)), (None, false));
}

#[test]
fn a_tap_on_the_widget_in_one_frame_comes_after_the_typing_it_ends() {
    let (mut u, w, field) = field_setup();
    let at = on_screen(&u, field).center();
    tap(&mut u, at);
    assert!(editing(&u), "a tap opens the field");
    u.frame(vec![Event::Text("Ada".into())]);
    // Pressed and released in one frame, the tap on the square still hands the value on first.
    let go = u.app.ui.present.as_ref().unwrap().doc.as_ref().unwrap().node(w).unwrap().children[1];
    let at = on_screen(&u, go).center();
    tap(&mut u, at);
    assert_eq!(state(u.app.ui.present.as_ref().unwrap().doc.as_ref().unwrap(), w), r#"{"name":"Ada"}"#);
    assert_eq!((toast(&u), editing(&u)), (None, false));
}

#[test]
fn moving_to_another_field_of_a_widget_that_redraws_keeps_typing() {
    // Two fields; the widget redraws after each edit, which replaces their layers.
    let look = json!({"root": {"type": "frame", "name": "Form", "layout": "vertical", "padding": 10, "gap": 10, "fill": "#FFFFFF", "children": [
        {"type": "text", "name": "Name", "field": "name", "text": "", "size": 14, "width": 160},
        {"type": "text", "name": "City", "field": "city", "text": "", "maxLength": 3, "size": 14, "width": 160}]}});
    let (mut u, w) = form_setup(form_module(&look, true, None));
    let child = |u: &Harness, i: usize| u.app.ui.present.as_ref().unwrap().doc.as_ref().unwrap().node(w).unwrap().children[i];
    let (name, city) = (child(&u, 0), child(&u, 1));
    let at = on_screen(&u, name).center();
    tap(&mut u, at);
    u.frame(vec![Event::Text("Ada".into())]);
    // A tap on the other field in one frame: the name reaches the plugin, which redraws, and the
    // box opens on the city as it is now.
    let at = on_screen(&u, city).center();
    tap(&mut u, at);
    let p = u.app.ui.present.as_ref().unwrap();
    let new_city = child(&u, 1);
    assert_ne!(new_city, city, "the redraw made new layers");
    assert_eq!(p.field_edit.as_ref().map(|e| e.layer), Some(new_city), "typing goes on in the city");
    assert!(crate::a11y::field_focused(&u.ctx), "the box has the keyboard");
    // Its settings came with it: three characters at most.
    u.frame(vec![Event::Text("Rome".into())]);
    // A tap beside the widget ends it.
    let at = on_screen(&u, w).max + egui::vec2(30.0, 30.0);
    tap(&mut u, at);
    let doc = u.app.ui.present.as_ref().unwrap().doc.as_ref().unwrap();
    let saved: Value = serde_json::from_str(&state(doc, w)).unwrap();
    assert_eq!((saved["name"].as_str(), saved["city"].as_str()), (Some("Ada"), Some("Rom")));
    assert_eq!((toast(&u), editing(&u)), (None, false));
}

#[test]
fn typing_ends_when_its_field_leaves_the_screen_or_the_prototype_restarts() {
    let (mut u, w, field) = field_setup();
    // A button beside the widget on A goes to B.
    let a = u.app.ui.present.as_ref().unwrap().start();
    let b = frame(&mut u.app.session, "B", 400.0);
    let button = id(&u.run("shape.rectangle", json!({"x": 220, "y": 300, "width": 40, "height": 40, "parent": a})));
    u.run(
        "proto.interaction.add",
        json!({"id": button, "trigger": {"type": "onClick"}, "action": {"type": "navigate", "dest": b}, "transition": {"type": "instant"}}),
    );
    u.frames(2, Vec::new);
    let at = on_screen(&u, field).center();
    click(&mut u, at);
    u.frame(vec![Event::Text("Bo".into())]);
    let at = on_screen(&u, button).center();
    click(&mut u, at);
    // On B the field is gone: its typing ended and reached the widget on the prototype's copy.
    assert_eq!(screen(&u), "B");
    assert!(!editing(&u) && !crate::a11y::field_focused(&u.ctx), "no box left over B");
    assert_eq!(state(u.app.ui.present.as_ref().unwrap().design.as_ref().unwrap(), w), r#"{"name":"Bo"}"#);
    // Restarting drops what is being typed with the rest of the prototype's changes.
    u.app.ui.present.as_mut().unwrap().restart(a, 0.0);
    u.frames(2, Vec::new);
    let at = on_screen(&u, field).center();
    click(&mut u, at);
    u.frame(vec![Event::Text("Cy".into())]);
    let now = u.ctx.input(|i| i.time);
    u.app.ui.present.as_mut().unwrap().restart(a, now);
    u.frames(2, Vec::new);
    assert!(!editing(&u) && !crate::a11y::field_focused(&u.ctx), "the box went with the restart");
    assert_eq!((typed(&u, field).0, toast(&u)), (String::new(), None));
}

/// A file with screen A and the timer widget's plugin installed; nothing presented yet.
fn timer_setup() -> (Harness, NodeId) {
    let mut s = Session::new();
    let manifest = json!({"id": "org.test.ticker", "name": "Ticker", "version": "1.0.0", "main": "w.wasm", "api": 13, "widget": true, "permissions": {"access": "read"}});
    ex(&mut s, "plugin.import", json!({"manifest": manifest, "wasm": base64::engine::general_purpose::STANDARD.encode(timer_module())}));
    let a = frame(&mut s, "A", 0.0);
    (Harness::new(s), a)
}

/// Put the timer widget in screen A of the file: it asks for timer `d` at once.
fn insert_ticker(u: &mut Harness, a: NodeId) -> NodeId {
    let s = &mut u.app.session;
    let w = id(&ex(s, "widget.insert", json!({"plugin": "org.test.ticker", "x": 40, "y": 40})));
    ex(s, "node.reparent", json!({"ids": [w], "parent": a}));
    w
}

/// Let the timers asked for so far come due, then draw a few frames.
fn past_due(u: &mut Harness) {
    std::thread::sleep(PAST_DUE);
    u.frames(3, Vec::new);
}

/// Let the timer a click asked for come due too, then draw a few frames.
fn past_click_due(u: &mut Harness) {
    std::thread::sleep(PAST_CLICK_DUE);
    u.frames(3, Vec::new);
}

#[test]
fn restarting_the_prototype_drops_the_timers_of_its_run() {
    let (mut u, a) = timer_setup();
    // Presented with no frame in between: the file's own timer waits for the presentation.
    let w = insert_ticker(&mut u, a);
    let doc = u.app.session.doc().unwrap();
    let square = doc.subtree(w).into_iter().find(|i| doc.node(*i).is_some_and(|n| n.plugin_data.contains_key("figcraft.widget.target"))).unwrap();
    u.run("proto.present", json!({"start": a}));
    u.frames(2, Vec::new);
    let player = |u: &Harness| state(u.app.ui.present.as_ref().unwrap().doc.as_ref().unwrap(), w);
    assert_eq!(player(&u), r#"{"n":1}"#);
    // A click asks for a timer on the prototype's copy; a restart before it is due drops it.
    let r = on_screen(&u, square);
    click(&mut u, r.center());
    assert_eq!(player(&u), r#"{"n":2}"#);
    assert_eq!(u.app.ui.present.as_ref().unwrap().widget_timers.len(), 1);
    let r_key = |pressed| egui::Event::Key { key: egui::Key::R, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
    u.frame(vec![r_key(true), r_key(false)]);
    assert!(u.app.ui.present.as_ref().unwrap().widget_timers.is_empty());
    past_click_due(&mut u);
    assert_eq!(player(&u), r#"{"n":1}"#, "restarted, and the timer of the run before never fired");
    assert_eq!(state(u.app.session.doc().unwrap(), w), r#"{"n":1}"#, "the file's own timer still waits");
    assert_eq!(toast(&u), None, "no error");
}

/// How soon `out` asks window `viewport` to draw again (none: it doesn't).
fn repaint_delay(out: &egui::FullOutput, viewport: egui::ViewportId) -> Option<std::time::Duration> {
    out.viewport_output.get(&viewport).map(|v| v.repaint_delay)
}

#[test]
fn a_prototype_playing_in_another_window_holds_only_its_files_timers() {
    let mut s = Session::new();
    let manifest = json!({"id": "org.test.ticker", "name": "Ticker", "version": "1.0.0", "main": "w.wasm", "api": 13, "widget": true, "permissions": {"access": "read"}});
    ex(&mut s, "plugin.import", json!({"manifest": manifest, "wasm": base64::engine::general_purpose::STANDARD.encode(timer_module())}));
    let a = frame(&mut s, "A", 0.0);
    let main_file = s.ds().unwrap().uid;
    ex(&mut s, "file.new", json!({}));
    let b = frame(&mut s, "B", 0.0);
    let other_file = s.ds().unwrap().uid;
    let mut u = Harness::new(s);
    u.ctx.set_embed_viewports(false);
    let geo = crate::restore::Geometry { pos: None, size: egui::vec2(1000.0, 700.0), maximized: false, fullscreen: false, scale: None, settle: None };
    let win = crate::windows::push(&mut u.app, crate::UiState::default(), geo);
    crate::windows::take_tabs(&mut u.app, win, &[other_file], Some(other_file));
    u.frames(2, Vec::new);
    // The other window presents file B; then each file gets the ticker, with no frame in between.
    let w_other = crate::windows::as_window(&mut u.app, win, |app| {
        app.session.execute("proto.present", &json!({"start": b})).unwrap();
        app.handle_ui_requests();
        let w = id(&ex(&mut app.session, "widget.insert", json!({"plugin": "org.test.ticker", "x": 40, "y": 40})));
        ex(&mut app.session, "node.reparent", json!({"ids": [w], "parent": b}));
        w
    })
    .unwrap();
    assert!(u.app.ui.present.is_none(), "the main window presents nothing");
    assert_eq!(u.app.presented_files(), [other_file]);
    assert_eq!(u.app.session.ds().unwrap().uid, main_file);
    let w_main = insert_ticker(&mut u, a);
    past_due(&mut u);
    let file = |u: &Harness, uid: u64, w: NodeId| state(&u.app.session.docs.iter().find(|d| d.uid == uid).unwrap().doc, w);
    assert_eq!(file(&u, main_file, w_main), r#"{"n":3}"#, "the main window's file fires its timer");
    assert_eq!(file(&u, other_file, w_other), r#"{"n":1}"#, "the file presented in the other window holds its own");
    // The presentation ends: the timer fires, and the window showing that file draws again.
    crate::windows::as_window(&mut u.app, win, |app| app.ui.present = None);
    let out = u.frame_output(Vec::new());
    assert_eq!(file(&u, other_file, w_other), r#"{"n":3}"#);
    assert_eq!(repaint_delay(&out, crate::windows::viewport(win)), Some(std::time::Duration::ZERO), "the other window is asked to draw");
}

#[test]
fn a_timer_asked_for_in_another_window_wakes_the_main_window() {
    let mut s = Session::new();
    let manifest = json!({"id": "org.test.ticker", "name": "Ticker", "version": "1.0.0", "main": "w.wasm", "api": 13, "widget": true, "permissions": {"access": "read"}});
    ex(&mut s, "plugin.import", json!({"manifest": manifest, "wasm": base64::engine::general_purpose::STANDARD.encode(timer_module())}));
    ex(&mut s, "file.new", json!({}));
    let other_file = s.ds().unwrap().uid;
    let mut u = Harness::new(s);
    u.ctx.set_embed_viewports(false);
    let geo = crate::restore::Geometry { pos: None, size: egui::vec2(1000.0, 700.0), maximized: false, fullscreen: false, scale: None, settle: None };
    let win = crate::windows::push(&mut u.app, crate::UiState::default(), geo);
    crate::windows::take_tabs(&mut u.app, win, &[other_file], Some(other_file));
    // The main window settles until it asks for no frame soon.
    let idle = |out: &egui::FullOutput| repaint_delay(out, egui::ViewportId::ROOT).is_some_and(|d| d > std::time::Duration::from_secs(1));
    let mut settled = false;
    for _ in 0..60 {
        if idle(&u.frame_output(Vec::new())) {
            settled = true;
            break;
        }
    }
    assert!(settled, "the main window goes idle");
    // The other window's file gets the ticker; then only that window draws, the main one idle.
    crate::windows::as_window(&mut u.app, win, |app| ex(&mut app.session, "widget.insert", json!({"plugin": "org.test.ticker", "x": 40, "y": 40})));
    let vp = crate::windows::viewport(win);
    let mut input = egui::RawInput { viewport_id: vp, time: Some(u.time + 1.0 / 60.0), ..Default::default() };
    input.viewports.insert(vp, egui::ViewportInfo::default());
    let app = &mut u.app;
    let mut out = u.ctx.run_ui(input, |ui| crate::windows::draw(app, win, ui));
    out.textures_delta.clear();
    let wake = repaint_delay(&out, egui::ViewportId::ROOT);
    assert!(wake.is_some_and(|d| d <= std::time::Duration::from_millis(TIMER_MS)), "the main window wakes for the timer: {wake:?}");
}

#[test]
fn the_last_timer_of_a_prototype_redraws_it_at_once() {
    let (mut u, a) = timer_setup();
    let w = insert_ticker(&mut u, a);
    ex(&mut u.app.session, "widget.fireTimers", json!({"all": true}));
    let doc = u.app.session.doc().unwrap();
    let square = doc.subtree(w).into_iter().find(|i| doc.node(*i).is_some_and(|n| n.plugin_data.contains_key("figcraft.widget.target"))).unwrap();
    u.run("proto.present", json!({"start": a}));
    u.frames(2, Vec::new);
    let r = on_screen(&u, square);
    click(&mut u, r.center());
    // Once it has settled, the player only waits for its copy's timer.
    let mut out = u.frame_output(Vec::new());
    for _ in 0..30 {
        if repaint_delay(&out, egui::ViewportId::ROOT).is_some_and(|d| d > std::time::Duration::from_millis(100)) {
            break;
        }
        out = u.frame_output(Vec::new());
    }
    assert!(
        repaint_delay(&out, egui::ViewportId::ROOT).is_some_and(|d| d > std::time::Duration::from_millis(100)),
        "{:?}",
        repaint_delay(&out, egui::ViewportId::ROOT)
    );
    std::thread::sleep(PAST_CLICK_DUE);
    // The frame that fires it, the last one pending, asks for the next at once to show the change.
    let out = u.frame_output(Vec::new());
    let p = u.app.ui.present.as_ref().unwrap();
    assert!(p.widget_timers.is_empty());
    assert_eq!(state(p.doc.as_ref().unwrap(), w), r#"{"n":3}"#);
    assert_eq!(repaint_delay(&out, egui::ViewportId::ROOT), Some(std::time::Duration::ZERO));
}

#[test]
fn file_timers_wait_while_a_prototype_plays_full_window_or_in_the_preview_pane() {
    let (mut u, a) = timer_setup();
    let file = |u: &Harness, w: NodeId| state(u.app.session.doc().unwrap(), w);
    // Presented in the full window: the file's widget timer waits.
    u.run("proto.present", json!({"start": a}));
    let w = insert_ticker(&mut u, a);
    past_due(&mut u);
    assert_eq!(file(&u, w), r#"{"n":1}"#, "held while presenting");
    u.app.ui.present = None;
    past_due(&mut u);
    assert_eq!(file(&u, w), r#"{"n":3}"#, "fired once the presentation ended");
    // In the preview pane over the canvas: the same.
    u.run("proto.preview", json!({"start": a}));
    assert!(u.app.ui.preview.is_some());
    let w2 = insert_ticker(&mut u, a);
    past_due(&mut u);
    assert_eq!(file(&u, w2), r#"{"n":1}"#, "held while the preview pane plays");
    u.run("proto.closePreview", json!({}));
    past_due(&mut u);
    assert_eq!(file(&u, w2), r#"{"n":3}"#, "fired once the preview closed");
    assert_eq!(toast(&u), None, "no error");
}

#[test]
fn file_timers_wait_while_a_prototype_plays_in_a_presentation_window() {
    let (mut u, a) = timer_setup();
    // A platform that can open windows: one that can't presents in a tab instead.
    u.ctx.set_embed_viewports(false);
    u.run("proto.present", json!({"window": true, "start": a}));
    u.frames(2, Vec::new);
    assert!(u.app.ui.present_window.is_some(), "presented in a window of its own");
    let w = insert_ticker(&mut u, a);
    past_due(&mut u);
    assert_eq!(state(u.app.session.doc().unwrap(), w), r#"{"n":1}"#, "held while the window presents");
    u.app.ui.present_window = None;
    past_due(&mut u);
    assert_eq!(state(u.app.session.doc().unwrap(), w), r#"{"n":3}"#, "fired once the window closed");
}

#[test]
fn a_widget_clicked_in_the_prototype_keeps_its_presenting_timers_on_the_copy() {
    let (mut u, a) = timer_setup();
    let w = insert_ticker(&mut u, a);
    // The file's own timer fires first: nothing of the file's is pending while presenting.
    let r = ex(&mut u.app.session, "widget.fireTimers", json!({"all": true}));
    assert_eq!((r["fired"].as_array().map(Vec::len), &r["pending"]), (Some(1), &json!([])));
    let doc = u.app.session.doc().unwrap();
    let square = doc.subtree(w).into_iter().find(|i| doc.node(*i).is_some_and(|n| n.plugin_data.contains_key("figcraft.widget.target"))).unwrap();
    u.run("proto.present", json!({"start": a}));
    u.frames(2, Vec::new);
    let player = |u: &Harness| state(u.app.ui.present.as_ref().unwrap().doc.as_ref().unwrap(), w);
    assert_eq!(player(&u), r#"{"n":3}"#);
    let r = on_screen(&u, square);
    click(&mut u, r.center());
    assert_eq!(player(&u), r#"{"n":2}"#, "the click redrew the prototype's widget");
    let p = u.app.ui.present.as_ref().unwrap();
    assert_eq!(p.widget_timers.len(), 1, "only the timer that fires while presenting is kept for the copy");
    past_click_due(&mut u);
    assert_eq!(player(&u), r#"{"n":3}"#, "the timer fired on the prototype's copy");
    assert!(u.app.ui.present.as_ref().unwrap().widget_timers.is_empty());
    // The file keeps its own state, and the copy's timers never reach it.
    assert_eq!(state(u.app.session.doc().unwrap(), w), r#"{"n":3}"#);
    let r = ex(&mut u.app.session, "widget.fireTimers", json!({"all": true}));
    assert_eq!((&r["fired"], &r["pending"]), (&json!([]), &json!([])));
    assert_eq!(toast(&u), None, "no error");
}

#[test]
fn the_interaction_editor_picks_a_controller_button() {
    let mut s = Session::new();
    let a = frame(&mut s, "A", 0.0);
    let layer = id(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 30, "height": 30, "parent": a})));
    key_trigger(&mut s, layer, "K", json!({"type": "back"}));
    ex(&mut s, "select.set", json!({"ids": [layer]}));
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Prototype;
    crate::proto_panel::open_editor(&u.ctx, Some((layer, 0)));
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let at = |u: &mut crate::layers_drag_tests::Ui, name: &str| {
        let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
        let b = nodes.iter().map(|(_, n)| n).find(|n| n.label() == Some(name) || n.value() == Some(name)).and_then(|n| n.bounds());
        let b = b.unwrap_or_else(|| panic!("no control {name:?}"));
        let p = egui::Pos2::new(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
        u.button(p, true);
        u.button(p, false);
    };
    // The key field keeps recording keys; the menu beside it names the controller's buttons.
    at(&mut u, "Controller");
    // Each with what PlayStation and Switch controllers call the same button.
    let shown = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    for names in ["✕ · B", "□ · Y", "L2 · ZL", "Options · +", "PS · Home"] {
        assert!(crate::live_tests::has_text(&shown, names), "{names}");
    }
    at(&mut u, "Gamepad Menu");
    let trigger = u.app.session.doc().unwrap().node(layer).unwrap().interactions[0].trigger.clone();
    assert_eq!(trigger, figcraft_doc::proto::Trigger::KeyPress { key: "Gamepad Menu".into() });
}
