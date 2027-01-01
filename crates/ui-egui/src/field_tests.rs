//! Number fields: what typed text means (arithmetic, units, edits relative to the value), how far
//! a scrub and an arrow key move a value, and the Design panel's fields driven through egui
//! headless: scrubbing by the label with and without Shift and Alt, arrow keys, arithmetic on
//! commit, Tab and Shift+Tab, Escape, fields showing "Mixed", and one undo step per scrub or
//! commit (the colour picker's, the prototype panel's and the Scale panel's fields too).

use egui::accesskit::Role;
use egui::{Event, Id, Key, Modifiers, Pos2, pos2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::a11y::focused_name;
use crate::field_math::{Rel, Typed, eval, parse, stepped};
use crate::layers_drag_tests::Ui;
use crate::widgets::{scrub_amount, scrubbed};

#[test]
fn typed_text_is_a_number_arithmetic_or_an_edit_relative_to_the_value() {
    use Typed::{Rel as R, Value as V};
    // (text, in a percentage field, meaning)
    let rows: Vec<(&str, bool, Option<Typed>)> = vec![
        ("12", false, Some(V(12.0))),
        (" 12.5 ", false, Some(V(12.5))),
        ("12,5", false, Some(V(12.5))),
        (".5", false, Some(V(0.5))),
        ("-3", false, Some(V(-3.0))),
        ("- 3", false, Some(V(-3.0))),
        ("10+5", false, Some(V(15.0))),
        ("10 - 3", false, Some(V(7.0))),
        ("2*3+4", false, Some(V(10.0))),
        ("2+3*4", false, Some(V(14.0))),
        ("(2+3)*4", false, Some(V(20.0))),
        ("100/(2+3)", false, Some(V(20.0))),
        ("-(4+1)", false, Some(V(-5.0))),
        ("((1+2)*(3+4))/7", false, Some(V(3.0))),
        ("2*-3", false, Some(V(-6.0))),
        ("10--2", false, Some(V(12.0))),
        ("12px", false, Some(V(12.0))),
        ("45°", false, Some(V(45.0))),
        ("2x", false, Some(V(2.0))),
        ("300ms", false, Some(V(300.0))),
        ("10px + 2px", false, Some(V(12.0))),
        ("+10", false, Some(R(Rel::Add(10.0)))),
        ("+ 2*3", false, Some(R(Rel::Add(6.0)))),
        ("*2", false, Some(R(Rel::Mul(2.0)))),
        ("/4", false, Some(R(Rel::Div(4.0)))),
        ("*(1+1)", false, Some(R(Rel::Mul(2.0)))),
        ("x2", false, Some(R(Rel::Mul(2.0)))),
        ("X1.5", false, Some(R(Rel::Mul(1.5)))),
        ("x 1,5", false, Some(R(Rel::Mul(1.5)))),
        ("×2", false, Some(R(Rel::Mul(2.0)))),
        ("x2", true, Some(R(Rel::Mul(2.0)))),
        ("x", false, None),
        ("xx2", false, None),
        ("x*2", false, None),
        ("2xx2", false, None),
        ("50%", false, Some(R(Rel::Mul(0.5)))),
        ("+10%", false, Some(R(Rel::Mul(1.1)))),
        ("-10%", false, Some(R(Rel::Mul(0.9)))),
        ("50%", true, Some(V(50.0))),
        ("+10%", true, Some(R(Rel::Add(10.0)))),
        ("50% + 10%", true, Some(V(60.0))),
        ("", false, None),
        ("   ", false, None),
        ("abc", false, None),
        ("1/0", false, None),
        ("/0", false, Some(R(Rel::Div(0.0)))),
        ("(1+2", false, None),
        ("1+2)", false, None),
        ("1+", false, None),
        ("*", false, None),
        ("1 2", false, None),
        ("1..2", false, None),
        ("50%%", false, None),
        ("5%+1", false, None),
        ("1e999", false, None),
        ("٣", false, None),
    ];
    for (text, pct, want) in rows {
        let got = parse(text, pct);
        match (got, want) {
            (Some(V(a)), Some(V(b)))
            | (Some(R(Rel::Add(a))), Some(R(Rel::Add(b))))
            | (Some(R(Rel::Mul(a))), Some(R(Rel::Mul(b))))
            | (Some(R(Rel::Div(a))), Some(R(Rel::Div(b)))) => {
                assert!((a - b).abs() < 1e-9, "{text:?}: {got:?} (wanted {want:?})");
            }
            (None, None) => {}
            _ => panic!("{text:?} (percentage field: {pct}): {got:?} (wanted {want:?})"),
        }
    }
    // Relative edits: the value they give, and nothing where there is none.
    assert_eq!(Rel::Add(10.0).apply(5.0), Some(15.0));
    assert_eq!(Rel::Mul(2.0).apply(5.0), Some(10.0));
    assert_eq!(Rel::Div(4.0).apply(10.0), Some(2.5));
    assert_eq!(Rel::Div(0.0).apply(10.0), None);
    assert_eq!(Rel::Mul(f64::MAX).apply(f64::MAX), None);
    // `eval`: every unit is a unit; without a value `+4` is 4.
    for (text, cur, want) in [
        ("12", None, Some(12.0)),
        ("10+5", None, Some(15.0)),
        ("*2", Some(8.0), Some(16.0)),
        ("+4", Some(8.0), Some(12.0)),
        ("+4", None, Some(4.0)),
        ("*2", None, None),
        ("-3", None, Some(-3.0)),
        ("50%", None, Some(50.0)),
        ("1/0", None, None),
        ("abc", None, None),
    ] {
        assert_eq!(eval(text, cur), want, "eval({text:?}, {cur:?})");
    }
    // Junk never panics: long, deep and odd text.
    for junk in ["(".repeat(5000), "1+".repeat(5000), format!("{}1{}", "(".repeat(40), ")".repeat(40)), "−1".into(), "1\u{0}2".into(), "é%".into()]
    {
        let _ = parse(&junk, false);
        let _ = parse(&junk, true);
    }
}

#[test]
fn a_scrub_moves_half_a_step_a_point_ten_times_that_with_shift_and_a_tenth_with_alt() {
    // (points dragged, the field's step, Shift, Alt) → how far the value moves
    let rows = [
        ((25.0, 1.0, false, false), 12.5),
        ((-25.0, 1.0, false, false), -12.5),
        ((10.0, 1.0, true, false), 50.0),
        ((20.0, 1.0, false, true), 1.0),
        ((20.0, 1.0, true, true), 10.0),
        ((10.0, 0.1, false, false), 0.5),
        ((10.0, 0.1, true, false), 5.0),
        ((10.0, 10.0, false, false), 50.0),
        ((0.0, 1.0, true, false), 0.0),
    ];
    for ((dx, step, shift, alt), want) in rows {
        let got = scrub_amount(dx, step, shift, alt);
        assert!((got - want).abs() < 1e-9, "{dx} points, step {step}, shift {shift}, alt {alt}: {got} (wanted {want})");
    }
    // The value shown: whole steps from where the scrub began (it keeps its fraction), tenths
    // with Alt, and no dust from adding tenths.
    for ((from, amount, quantum), want) in [
        ((12.5, 3.4, 1.0), 15.5),
        ((12.5, -3.6, 1.0), 8.5),
        ((10.0, 0.34, 0.1), 10.3),
        ((0.1, 0.2, 0.1), 0.3),
        ((5.0, 7.0, 0.0), 5.0),
        ((5.0, f64::NAN, 1.0), 5.0),
    ] {
        assert_eq!(scrubbed(from, amount, quantum), want, "from {from}, moved {amount}, quantum {quantum}");
    }
    assert_eq!(stepped(0.1, 1.0, 0.2), 0.3);
    assert_eq!(stepped(1.0, 1.0, f64::INFINITY), 1.0);
}

fn id(v: serde_json::Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

#[test]
fn layout_add_button_requires_every_selected_container_to_have_no_layout() {
    let mut s = Session::new();
    let rect = id(s.execute("shape.rectangle", &json!({"width": 40, "height": 20})).unwrap());
    let group = id(s.execute("object.group", &json!({"ids": [rect]})).unwrap());
    let frame = id(s.execute("frame.create", &json!({"x": 200, "width": 100, "height": 60})).unwrap());
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    for (selection, layout, expected) in [
        (vec![group], false, true),
        (vec![frame, group], false, true),
        (vec![frame, group], true, false),
        (vec![frame], true, false),
        (vec![], true, false),
    ] {
        if layout {
            u.app.session.execute("node.set", &json!({"id": frame, "props": {"layout": "horizontal"}})).unwrap();
        }
        u.app.session.execute("select.set", &json!({"ids": selection})).unwrap();
        u.frame(vec![]);
        let output = u.frame_output(vec![]);
        let nodes = output.platform_output.accesskit_update.unwrap().nodes;
        let has_add = nodes.iter().any(|(_, n)| n.role() == Role::Button && n.label() == Some("Add auto layout"));
        assert_eq!(has_add, expected, "selection: {selection:?}, frame has layout: {layout}");
    }
}

/// Rectangles A (10, 20, 40×30) and B (100, 50, 20×20); A is selected.
pub(crate) fn setup() -> (Ui, NodeId, NodeId) {
    let mut s = Session::new();
    let a = id(s.execute("shape.rectangle", &json!({"x": 10, "y": 20, "width": 40, "height": 30})).unwrap());
    let b = id(s.execute("shape.rectangle", &json!({"x": 100, "y": 50, "width": 20, "height": 20})).unwrap());
    s.execute("select.set", &json!({"ids": [a]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    (u, a, b)
}

/// The topmost field named `name` in the Design panel: its value centre and displayed text.
/// Layer opacity precedes the equally named opacity fields in paint rows.
pub(crate) fn field(u: &mut Ui, name: &str) -> (Pos2, String) {
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let n = nodes
        .iter()
        .map(|(_, n)| n)
        .filter(|n| n.role() == Role::SpinButton && n.label() == Some(name))
        .min_by(|a, b| a.bounds().map_or(f64::INFINITY, |r| r.y0).total_cmp(&b.bounds().map_or(f64::INFINITY, |r| r.y0)))
        .unwrap_or_else(|| panic!("no field {name:?}"));
    let b = n.bounds().expect("bounds");
    (pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32), n.value().unwrap_or_default().to_string())
}

/// The middle of field `name`'s label (what scrubs): just left of its value.
pub(crate) fn label(u: &mut Ui, name: &str) -> Pos2 {
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let n = nodes
        .iter()
        .map(|(_, n)| n)
        .filter(|n| n.role() == Role::SpinButton && n.label() == Some(name))
        .min_by(|a, b| a.bounds().map_or(f64::INFINITY, |r| r.y0).total_cmp(&b.bounds().map_or(f64::INFINITY, |r| r.y0)))
        .unwrap();
    let b = n.bounds().unwrap();
    pos2(b.x0 as f32 - 12.0, ((b.y0 + b.y1) / 2.0) as f32)
}

/// Layer and fill opacity are both named for assistive technology, even without a visible lead.
#[test]
fn paint_opacity_has_an_accessible_name() {
    let (mut u, _, _) = setup();
    let output = u.frame_output(vec![]);
    let nodes = output.platform_output.accesskit_update.unwrap().nodes;
    let opacity_fields = nodes.iter().filter(|(_, n)| n.role() == Role::SpinButton && n.label() == Some("Opacity")).count();
    assert_eq!(opacity_fields, 2, "both layer and fill opacity must have an accessible name");
}

pub(crate) fn geom(u: &Ui, n: NodeId) -> (f64, f64, f64, f64) {
    let doc = u.app.session.doc().unwrap();
    let b = doc.world_bounds(n).unwrap();
    (b.x0, b.y0, b.width(), b.height())
}

pub(crate) fn undo_steps(u: &Ui) -> usize {
    u.app.session.ds().unwrap().history.undo.len()
}

/// A key pressed and let go within one frame (a quick tap, and what the control channel sends).
fn key(u: &mut Ui, key: Key, modifiers: Modifiers) {
    let event = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
    u.frame_with(vec![event(true), event(false)], modifiers);
    u.frame(vec![]);
}

pub(crate) fn click(u: &mut Ui, p: Pos2) {
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
}

/// Click into field `name`, type `text` over what it shows and press `end`.
pub(crate) fn type_into(u: &mut Ui, name: &str, text: &str, end: Key) {
    let (p, _) = field(u, name);
    click(u, p);
    u.frame(vec![Event::Text(text.into())]);
    key(u, end, Modifiers::NONE);
    u.frame(vec![]);
}

/// Scrub field `name` by its label: `dx` points with `modifiers` held, then let go.
pub(crate) fn scrub(u: &mut Ui, name: &str, dx: f32, modifiers: Modifiers) {
    let from = label(u, name);
    drag(u, from, dx, modifiers);
}

/// Press at field `name`'s label, move `rise` points up (down when negative), then `dx` sideways
/// in small steps at that height, and let go.
fn scrub_at_height(u: &mut Ui, name: &str, rise: f32, dx: f32) {
    let from = label(u, name);
    let m = Modifiers::NONE;
    let press = |pressed, pos| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: m };
    u.frame_with(vec![Event::PointerMoved(from), press(true, from)], m);
    for k in 1..=5 {
        u.frame_with(vec![Event::PointerMoved(pos2(from.x, from.y - rise * k as f32 / 5.0))], m);
    }
    let up = pos2(from.x, from.y - rise);
    for k in 1..=10 {
        u.frame_with(vec![Event::PointerMoved(pos2(up.x + dx * k as f32 / 10.0, up.y))], m);
    }
    let to = pos2(up.x + dx, up.y);
    u.frame_with(vec![Event::PointerMoved(to), press(false, to)], m);
    u.frame(vec![]);
}

/// Press at `from`, move `dx` points sideways in small steps with `modifiers` held, then let go.
fn drag(u: &mut Ui, from: Pos2, dx: f32, modifiers: Modifiers) {
    let press = |pressed| Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed, modifiers };
    u.frame_with(vec![Event::PointerMoved(from), press(true)], modifiers);
    let steps = 10;
    for k in 1..=steps {
        u.frame_with(vec![Event::PointerMoved(pos2(from.x + dx * k as f32 / steps as f32, from.y))], modifiers);
    }
    let to = pos2(from.x + dx, from.y);
    u.frame_with(
        vec![Event::PointerMoved(to), Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers }],
        modifiers,
    );
    u.frame(vec![]);
}

/// Scrub speed follows the pointer's height, with a notice of the speed (#1837): more than 100
/// points above where the scrub began is 2x, that far below 1/2, twice as far 1/4.
#[test]
fn moving_up_or_down_while_scrubbing_changes_the_speed_and_says_so() {
    let (mut u, a, _) = setup();
    let toast = |u: &Ui| u.app.ui.toast.clone().map(|t| t.0).unwrap_or_default();
    // (rise in points, how far 40 points of scrub move X, the notice)
    for (rise, want, notice) in [(150.0, 40.0, "2x"), (0.0, 20.0, ""), (-150.0, 10.0, "1/2"), (-300.0, 5.0, "1/4"), (40.0, 20.0, "")] {
        let x0 = geom(&u, a).0;
        u.app.ui.toast = None;
        scrub_at_height(&mut u, "X", rise, 40.0);
        assert_eq!(geom(&u, a).0 - x0, want, "rise {rise}");
        if notice.is_empty() {
            assert!(toast(&u).is_empty(), "no notice at the usual speed: {}", toast(&u));
        } else {
            assert!(toast(&u).contains(notice), "rise {rise}: the notice says {}", toast(&u));
        }
    }
    // Speeds compose with the modifiers' rates: 2x with Shift is ten steps a point.
    let x0 = geom(&u, a).0;
    let from = label(&mut u, "X");
    let shift = Modifiers { shift: true, ..Modifiers::NONE };
    let press = |pressed, pos| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: shift };
    u.frame_with(vec![Event::PointerMoved(from), press(true, from)], shift);
    let up = pos2(from.x, from.y - 150.0);
    u.frame_with(vec![Event::PointerMoved(up)], shift);
    for k in 1..=5 {
        u.frame_with(vec![Event::PointerMoved(pos2(up.x + 2.0 * k as f32, up.y))], shift);
    }
    let to = pos2(up.x + 10.0, up.y);
    u.frame_with(vec![Event::PointerMoved(to), press(false, to)], shift);
    u.frame(vec![]);
    assert_eq!(geom(&u, a).0 - x0, 100.0, "ten points at 2x with Shift");
    // The pointer reported gone from the window (egui's PointerGone) with the button still down
    // keeps the speed it had: no notice of 1x, and the scrub goes on at 2x once it is back.
    let x0 = geom(&u, a).0;
    let from = label(&mut u, "X");
    let m = Modifiers::NONE;
    let press = |pressed, pos| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: m };
    u.frame_with(vec![Event::PointerMoved(from), press(true, from)], m);
    let up = pos2(from.x, from.y - 150.0);
    u.frame_with(vec![Event::PointerMoved(up)], m);
    u.frame_with(vec![Event::PointerMoved(pos2(up.x + 10.0, up.y))], m);
    assert!(toast(&u).contains("2x"), "{}", toast(&u));
    u.app.ui.toast = None;
    u.frame_with(vec![Event::PointerGone], m);
    u.frame_with(vec![Event::PointerMoved(pos2(up.x + 20.0, up.y))], m);
    u.frame_with(vec![Event::PointerMoved(pos2(up.x + 30.0, up.y))], m);
    assert!(toast(&u).is_empty(), "no notice while the pointer was gone or back at the same height: {}", toast(&u));
    // Back down to the press height and gone in the same frame: that last position counts (1x).
    u.frame_with(vec![Event::PointerMoved(pos2(up.x + 30.0, from.y)), Event::PointerGone], m);
    assert!(toast(&u).contains("1x"), "{}", toast(&u));
    let to = pos2(up.x + 30.0, up.y);
    u.frame_with(vec![Event::PointerMoved(to), press(false, to)], m);
    u.frame(vec![]);
    assert_eq!(geom(&u, a).0 - x0, 20.0, "ten points before and ten after the pointer was gone, at 2x both");
}

/// One frame of `events` on a window that fills its screen (1440 x 900), as the desktop reports it.
fn screen_frame(u: &mut Ui, events: Vec<Event>) -> egui::FullOutput {
    screen_frame_at(u, Pos2::ZERO, events)
}

/// One frame of `events` on a window whose inside begins at `origin` (screen points), on the
/// screens of `u.app.monitors` (the window's own screen when none is set).
fn screen_frame_at(u: &mut Ui, origin: Pos2, mut events: Vec<Event>) -> egui::FullOutput {
    if u.app.monitors.is_empty() {
        u.app.monitors = vec![[0.0, 0.0, u.screen.x, u.screen.y]];
    }
    events.insert(0, Event::ModifiersChanged(Modifiers::NONE));
    let mut raw = egui::RawInput { events, ..Default::default() };
    let info = egui::ViewportInfo { inner_rect: Some(egui::Rect::from_min_size(origin, u.screen)), ..Default::default() };
    raw.viewports.insert(egui::ViewportId::ROOT, info);
    u.frame_raw(raw)
}

/// Where a frame asked the pointer to be moved to, if it did.
fn moved_pointer(out: &egui::FullOutput) -> Option<Pos2> {
    out.viewport_output.get(&egui::ViewportId::ROOT)?.commands.iter().find_map(|c| match c {
        egui::ViewportCommand::CursorPosition(p) => Some(*p),
        _ => None,
    })
}

/// The pointer wraps to the other side of the screen at an edge it moves towards, on the screen
/// it is on (screens of different sizes side by side), and a jump is taken out of the hand's move
/// once the pointer is nearer where it was sent than where it was, on each axis on its own.
#[test]
fn a_scrubbed_pointer_wraps_at_the_screen_edge_it_moves_towards() {
    use crate::widgets::{Jump, WRAP_WAIT, land, screen_of, wrap_target};
    use egui::{Rect, Vec2, vec2};
    let screen = Rect::from_min_max(pos2(-40.0, 0.0), pos2(1400.0, 900.0));
    for (at, dir, want) in [
        (pos2(1399.0, 300.0), vec2(5.0, 0.0), Some(pos2(-34.0, 300.0))),
        (pos2(-39.0, 300.0), vec2(-5.0, 0.0), Some(pos2(1394.0, 300.0))),
        (pos2(-39.0, 300.0), vec2(5.0, 0.0), None),
        (pos2(700.0, 899.0), vec2(0.0, 3.0), Some(pos2(700.0, 6.0))),
        (pos2(700.0, 1.0), vec2(2.0, -3.0), Some(pos2(700.0, 894.0))),
        (pos2(700.0, 300.0), vec2(5.0, 5.0), None),
        (pos2(700.0, 300.0), vec2(0.0, 0.0), None),
    ] {
        assert_eq!(wrap_target(screen, at, dir), want, "at {at:?} moving {dir:?}");
    }
    // A 1920 x 1080 screen with a 2560 x 1440 one to its right (at 1920, not 2560) and a
    // 1280 x 1024 one above, offset: the window (inside at 2000, 100) sees each where it is.
    let screens = [
        Rect::from_min_size(pos2(0.0, 0.0), vec2(1920.0, 1080.0)),
        Rect::from_min_size(pos2(1920.0, 0.0), vec2(2560.0, 1440.0)),
        Rect::from_min_size(pos2(300.0, -1024.0), vec2(1280.0, 1024.0)),
    ];
    let inner = Rect::from_min_size(pos2(2000.0, 100.0), vec2(1440.0, 900.0));
    let window = |r: Rect| Some(r.translate(-inner.min.to_vec2()));
    assert_eq!(screen_of(&screens, 1.0, inner, pos2(10.0, 10.0)), window(screens[1]));
    assert_eq!(screen_of(&screens, 1.0, inner, pos2(-100.0, 10.0)), window(screens[0]), "the part of the window on the left screen");
    assert_eq!(screen_of(&screens, 1.0, inner, pos2(-1500.0, -150.0)), window(screens[2]));
    assert_eq!(screen_of(&screens, 1.0, inner, pos2(-2500.0, 2000.0)), window(screens[1]), "on none: the window's own");
    assert_eq!(screen_of(&[], 1.0, inner, pos2(10.0, 10.0)), None, "no screens known: no wrap");
    let at_right = pos2(4479.0, 300.0) - inner.min.to_vec2();
    assert_eq!(wrap_target(window(screens[1]).unwrap(), at_right, vec2(5.0, 0.0)), Some(pos2(1926.0 - 2000.0, 200.0)));
    // Screens of different scales (pixels): a 1x 1920 x 1080 one and a 2x 3840 x 2160 one to its
    // right. A window on the second, at 2 pixels a point, its inside at (1000, 50) points, sees
    // that screen from 960 to 2880 points across, 1080 down.
    let px = [Rect::from_min_size(pos2(0.0, 0.0), vec2(1920.0, 1080.0)), Rect::from_min_size(pos2(1920.0, 0.0), vec2(3840.0, 2160.0))];
    let inner2 = Rect::from_min_size(pos2(1000.0, 50.0), vec2(1440.0, 900.0));
    let on2 = Rect::from_min_max(pos2(-40.0, -50.0), pos2(1880.0, 1030.0));
    assert_eq!(screen_of(&px, 2.0, inner2, pos2(100.0, 100.0)), Some(on2));
    assert_eq!(wrap_target(on2, pos2(1879.0, 100.0), vec2(5.0, 0.0)), Some(pos2(-34.0, 100.0)), "the screen's own left edge");
    assert_eq!(screen_of(&px, 0.0, inner2, pos2(100.0, 100.0)), None);
    // (the pointer now, its move, the time) → (the hand's move, the jump landed, still to land)
    let jump = Jump { from: pos2(1438.0, 300.0), to: pos2(6.0, 300.0), asked: 1.0, gone: false };
    let gone = Jump { gone: true, ..jump };
    let none = Vec2::ZERO;
    for (jump, at, delta, now, want) in [
        (jump, Some(pos2(16.0, 300.0)), vec2(-1422.0, 0.0), 1.02, (vec2(10.0, 0.0), vec2(-1432.0, 0.0), None)),
        // An ordinary move, even a quick one, isn't the jump.
        (jump, Some(pos2(1430.0, 300.0)), vec2(-8.0, 0.0), 1.02, (vec2(-8.0, 0.0), none, Some(jump))),
        (jump, Some(pos2(938.0, 300.0)), vec2(-500.0, 0.0), 1.02, (vec2(-500.0, 0.0), none, Some(jump))),
        // Nor is one past the middle, after a jump that never happened, nor no move there.
        (jump, Some(pos2(700.0, 300.0)), vec2(-40.0, 0.0), 1.2, (vec2(-40.0, 0.0), none, Some(jump))),
        (jump, Some(pos2(700.0, 300.0)), vec2(0.0, 3.0), 1.2, (vec2(0.0, 3.0), none, Some(jump))),
        // Out of the window: still waiting; back in where it was sent (egui sees no continuous move): landed.
        (jump, None, none, 1.02, (none, none, Some(gone))),
        (gone, Some(pos2(16.0, 300.0)), none, 1.02, (none, vec2(-1432.0, 0.0), None)),
        (gone, Some(pos2(1430.0, 300.0)), none, 1.02, (none, none, Some(jump))),
        // A jump that never happened, the pointer out of the window and back in on the side it
        // was sent to but not where: no landing (a hand's own way back), and from then on only a
        // move with the jump in it lands it.
        (gone, Some(pos2(600.0, 300.0)), none, 1.2, (none, none, Some(jump))),
        (gone, Some(pos2(30.0, 300.0)), none, 1.2, (none, none, Some(jump))),
        (gone, Some(pos2(6.0, 500.0)), none, 1.2, (none, none, Some(jump))),
        // Not landed in time: given up, and a move that would have landed it is the hand's.
        (jump, Some(pos2(1438.0, 302.0)), vec2(0.0, 2.0), 1.0 + WRAP_WAIT, (vec2(0.0, 2.0), none, None)),
        (jump, Some(pos2(16.0, 300.0)), vec2(-1422.0, 0.0), 1.0 + WRAP_WAIT, (vec2(-1422.0, 0.0), none, None)),
    ] {
        assert_eq!(land(Some(jump), at, delta, now), want, "{jump:?}: at {at:?} moved {delta:?} at {now}");
    }
    // Up from the bottom edge, never happened; out and back in high on the screen: not the jump,
    // so no height is taken for it (the speed stays by where the pointer really is).
    let up = Jump { from: pos2(700.0, 898.0), to: pos2(700.0, 6.0), asked: 1.0, gone: true };
    let back_in = Jump { gone: false, ..up };
    assert_eq!(land(Some(up), Some(pos2(700.0, 200.0)), none, 1.2), (none, none, Some(back_in)));
    // Then the hand moves up to where it was sent: its own move, no landing, no height for it.
    let (mut at, mut jump) = (pos2(700.0, 200.0), Some(back_in));
    for k in 1..=24 {
        let step = vec2(0.0, -8.0);
        at += step;
        let (hand, landed, still) = land(jump, Some(at), step, 1.2 + 0.01 * f64::from(k));
        assert_eq!((hand, landed), (step, none), "the hand's move at {at:?}");
        jump = still;
    }
    assert!(at.distance(up.to) <= crate::widgets::WRAP_NEAR, "ended up next to where it was sent ({at:?})");
    assert_eq!(land(Some(up), Some(pos2(704.0, 12.0)), none, 1.2), (none, vec2(0.0, -892.0), None), "back where it was sent");
    let corner = Jump { from: pos2(1438.0, 898.0), to: pos2(6.0, 6.0), asked: 1.0, gone: false };
    let half = Jump { from: pos2(6.0, 898.0), ..corner };
    assert_eq!(land(Some(corner), Some(pos2(9.0, 897.0)), vec2(-1429.0, -1.0), 1.02), (vec2(3.0, -1.0), vec2(-1432.0, 0.0), Some(half)));
    assert_eq!(land(None, Some(pos2(3.0, 2.0)), vec2(3.0, 2.0), 1.0), (vec2(3.0, 2.0), none, None));
}

/// The screens the app gives (in the main window's points) are kept in pixels, by the main
/// window's scale; another window's frame doesn't set them with its own.
#[test]
fn the_screens_to_wrap_on_are_kept_in_pixels_by_the_main_windows_scale() {
    use crate::widgets::{screens, set_screens};
    use egui::{Rect, vec2};
    let ctx = egui::Context::default();
    let frame = |viewport: egui::ViewportId, ppp: f32, list: Vec<[f32; 4]>| {
        let mut raw = egui::RawInput { viewport_id: viewport, ..Default::default() };
        raw.viewports.insert(viewport, egui::ViewportInfo { native_pixels_per_point: Some(ppp), ..Default::default() });
        ctx.run_ui(raw, |ui| set_screens(ui.ctx(), &list)).textures_delta.clear();
    };
    frame(egui::ViewportId::ROOT, 2.0, vec![[0.0, 0.0, 960.0, 540.0], [960.0, 0.0, 1920.0, 1080.0]]);
    let px = vec![Rect::from_min_size(pos2(0.0, 0.0), vec2(1920.0, 1080.0)), Rect::from_min_size(pos2(1920.0, 0.0), vec2(3840.0, 2160.0))];
    assert_eq!(screens(&ctx), px);
    frame(egui::ViewportId::from_hash_of("child"), 1.0, vec![[0.0, 0.0, 960.0, 540.0]]);
    assert_eq!(screens(&ctx), px, "a child window at another scale leaves them");
    // The main window's scale changes before the screens are looked up again: the list it has is
    // still in the old scale's points, and keeps the pixels it was measured in.
    frame(egui::ViewportId::ROOT, 1.0, vec![[0.0, 0.0, 960.0, 540.0], [960.0, 0.0, 1920.0, 1080.0]]);
    assert_eq!(screens(&ctx), px, "the same list at a new scale: the same pixels");
    // Looked up again, at the new scale.
    frame(egui::ViewportId::ROOT, 1.0, vec![[0.0, 0.0, 1920.0, 1080.0], [1920.0, 0.0, 3840.0, 2160.0]]);
    assert_eq!(screens(&ctx), px, "the new list, measured at 1 pixel a point");
    frame(egui::ViewportId::ROOT, 1.0, vec![[0.0, 0.0, 1920.0, 1080.0]]);
    assert_eq!(screens(&ctx), px[..1], "a screen gone");
}

/// A jump down to up the screen that the platform never makes, then the hand takes the pointer
/// out of the window and back in high on the screen (not where it was sent): that isn't the jump,
/// so the scrub's speed goes by where the pointer really is.
#[test]
fn a_failed_jump_then_the_pointer_back_in_elsewhere_is_no_jump() {
    let (mut u, a, _) = setup();
    let press = |pressed, pos| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let from = label(&mut u, "X");
    let bottom = pos2(from.x, u.screen.y - 1.0);
    screen_frame(&mut u, vec![Event::PointerMoved(from), press(true, from)]);
    screen_frame(&mut u, vec![Event::PointerMoved(pos2(from.x, (from.y + bottom.y) / 2.0))]);
    let to = moved_pointer(&screen_frame(&mut u, vec![Event::PointerMoved(bottom)])).expect("a wrap at the bottom edge");
    // Not moved there; out of the window and back in 30 points below where it was sent.
    screen_frame(&mut u, vec![Event::PointerGone]);
    let back = pos2(from.x, to.y + 30.0);
    screen_frame(&mut u, vec![Event::PointerMoved(back)]);
    let x0 = geom(&u, a).0;
    for k in 1..=4 {
        screen_frame(&mut u, vec![Event::PointerMoved(pos2(back.x + 10.0 * k as f32, back.y))]);
    }
    let end = pos2(back.x + 40.0, back.y);
    screen_frame(&mut u, vec![press(false, end)]);
    screen_frame(&mut u, vec![]);
    let (speed, _) = crate::widgets::scrub_speed(f64::from(from.y - back.y));
    assert_eq!(geom(&u, a).0 - x0, (20.0 * speed).round(), "40 points at the speed of where the pointer is");
}

/// The same failed jump up from the bottom edge, the pointer back in away from where it was sent,
/// then moved by the hand right up to there: still no jump, so no height is taken for it.
#[test]
fn a_failed_jump_isnt_landed_by_the_hand_moving_to_its_target_after_coming_back() {
    let (mut u, a, _) = setup();
    let press = |pressed, pos| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let from = label(&mut u, "X");
    let bottom = pos2(from.x, u.screen.y - 1.0);
    screen_frame(&mut u, vec![Event::PointerMoved(from), press(true, from)]);
    screen_frame(&mut u, vec![Event::PointerMoved(pos2(from.x, (from.y + bottom.y) / 2.0))]);
    let to = moved_pointer(&screen_frame(&mut u, vec![Event::PointerMoved(bottom)])).expect("a wrap at the bottom edge");
    screen_frame(&mut u, vec![Event::PointerGone]);
    let mut at = pos2(from.x, to.y + 60.0);
    screen_frame(&mut u, vec![Event::PointerMoved(at)]);
    while at.y > to.y + 4.0 {
        at.y = (at.y - 8.0).max(to.y + 4.0);
        screen_frame(&mut u, vec![Event::PointerMoved(at)]);
    }
    let x0 = geom(&u, a).0;
    for k in 1..=4 {
        screen_frame(&mut u, vec![Event::PointerMoved(pos2(at.x + 10.0 * k as f32, at.y))]);
    }
    let end = pos2(at.x + 40.0, at.y);
    screen_frame(&mut u, vec![press(false, end)]);
    screen_frame(&mut u, vec![]);
    let (speed, _) = crate::widgets::scrub_speed(f64::from(from.y - at.y));
    assert_ne!(speed, 0.25, "not the speed of a pointer wrapped from far below");
    assert_eq!(geom(&u, a).0 - x0, (20.0 * speed).round(), "40 points at the speed of where the pointer is");
}

/// On a 2560-point screen to the right of a 1920-point one, a window at its right edge wraps the
/// scrubbed pointer at that screen's own edges.
#[test]
fn a_scrub_wraps_on_the_screen_the_window_is_on() {
    let (mut u, _, _) = setup();
    let press = |pressed, pos| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    u.app.monitors = vec![[0.0, 0.0, 1920.0, 1080.0], [1920.0, 0.0, 2560.0, 1440.0]];
    let origin = pos2(1920.0 + 2560.0 - u.screen.x, 0.0);
    let from = label(&mut u, "X");
    screen_frame_at(&mut u, origin, vec![Event::PointerMoved(from), press(true, from)]);
    let edge = u.screen.x - 1.0;
    let mut out = None;
    for x in [from.x + 20.0, edge] {
        out = Some(screen_frame_at(&mut u, origin, vec![Event::PointerMoved(pos2(x, from.y))]));
    }
    assert_eq!(moved_pointer(&out.unwrap()), Some(pos2(1920.0 + 6.0 - origin.x, from.y)), "to the left edge of the same screen");
    screen_frame_at(&mut u, origin, vec![press(false, pos2(edge, from.y))]);
}

/// A jump the platform never makes is given up after a while: the scrub goes on by the mouse's own
/// motion meanwhile, takes no move for the jump, and asks again. A pointer that leaves the window
/// and comes back where it was sent lands the jump without moving the value by it, and the scrub
/// can wrap again after.
#[test]
fn a_jump_that_does_not_land_or_lands_out_of_sight_keeps_the_scrub_going() {
    let (mut u, a, _) = setup();
    let press = |pressed, pos| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let from = label(&mut u, "X");
    let edge = pos2(u.screen.x - 1.0, from.y);
    screen_frame(&mut u, vec![Event::PointerMoved(from), press(true, from)]);
    screen_frame(&mut u, vec![Event::PointerMoved(pos2(from.x + 20.0, from.y))]);
    let to = moved_pointer(&screen_frame(&mut u, vec![Event::PointerMoved(edge)])).expect("a wrap at the edge");
    // The pointer stays at the edge: the mouse goes on (raw motion), the value with it.
    let before = geom(&u, a).0;
    let mut asked = 0;
    for _ in 0..40 {
        let o = screen_frame(&mut u, vec![Event::MouseMoved(egui::vec2(2.0, 0.0)), Event::PointerMoved(edge)]);
        asked += usize::from(moved_pointer(&o).is_some());
    }
    assert_eq!(asked, 1, "asked again once the first jump was given up (40 frames, 2/3 s)");
    assert_eq!(geom(&u, a).0 - before, 40.0, "80 points of the mouse's own motion");
    // That jump lands with the pointer out of the window, which it comes back into where it was sent.
    let before = geom(&u, a).0;
    screen_frame(&mut u, vec![Event::PointerGone]);
    screen_frame(&mut u, vec![Event::PointerMoved(pos2(to.x, to.y))]);
    let moved = geom(&u, a).0 - before;
    assert!(moved.abs() < 1.0, "the jump doesn't move the value ({moved})");
    let before = geom(&u, a).0;
    for k in 1..=2 {
        screen_frame(&mut u, vec![Event::PointerMoved(pos2(to.x + 10.0 * k as f32, to.y))]);
    }
    assert_eq!(geom(&u, a).0 - before, 10.0, "20 points of the hand after it");
    // And to the edge once more: wraps again.
    screen_frame(&mut u, vec![Event::PointerMoved(pos2(700.0, to.y))]);
    assert!(moved_pointer(&screen_frame(&mut u, vec![Event::PointerMoved(edge)])).is_some(), "wraps again");
    screen_frame(&mut u, vec![press(false, edge)]);
}

/// A long scrub moves the pointer to the opposite edge of the screen when it reaches one, and the
/// value goes on from where it was, the jump moving it not at all; the speed by height counts from
/// where the pointer would be had it not wrapped.
#[test]
fn a_scrub_past_the_screen_edge_wraps_the_pointer_and_the_value_goes_on() {
    let (mut u, a, _) = setup();
    let press = |pressed, pos| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    let x0 = geom(&u, a).0;
    let from = label(&mut u, "X");
    let edge = u.screen.x - 1.0;
    screen_frame(&mut u, vec![Event::PointerMoved(from), press(true, from)]);
    let mut x = from.x;
    let mut out = None;
    while x < edge {
        x = (x + 20.0).min(edge);
        let o = screen_frame(&mut u, vec![Event::PointerMoved(pos2(x, from.y))]);
        assert!(x == edge || moved_pointer(&o).is_none(), "no wrap before the edge (at {x})");
        out = Some(o);
    }
    let to = moved_pointer(&out.unwrap()).expect("the pointer is moved at the screen's right edge");
    assert_eq!(to, pos2(6.0, from.y), "to the left edge, at the same height");
    let before = geom(&u, a).0;
    assert_eq!(before - x0, ((edge - from.x) * 0.5).round() as f64);
    // The jump lands with ten more points of the hand in it, then ten more.
    let o = screen_frame(&mut u, vec![Event::PointerMoved(pos2(to.x + 10.0, to.y))]);
    assert!(moved_pointer(&o).is_none(), "no second wrap as it lands");
    assert_eq!(geom(&u, a).0 - before, 5.0, "the jump itself doesn't move the value");
    let end = pos2(to.x + 20.0, to.y);
    screen_frame(&mut u, vec![Event::PointerMoved(end)]);
    screen_frame(&mut u, vec![press(false, end)]);
    screen_frame(&mut u, vec![]);
    assert_eq!(geom(&u, a).0 - x0, ((edge - from.x + 20.0) * 0.5).round() as f64, "as one scrub of the whole distance");
    // Down to the bottom edge and over to the top: still far below where it began (1/4), not the
    // 1x or 2x of where the pointer now is.
    let x0 = geom(&u, a).0;
    let bottom = u.screen.y - 1.0;
    screen_frame(&mut u, vec![Event::PointerMoved(from), press(true, from)]);
    screen_frame(&mut u, vec![Event::PointerMoved(pos2(from.x, (from.y + bottom) / 2.0))]);
    let o = screen_frame(&mut u, vec![Event::PointerMoved(pos2(from.x, bottom))]);
    let to = moved_pointer(&o).expect("the pointer is moved at the screen's bottom edge");
    assert_eq!(to, pos2(from.x, 6.0));
    u.app.ui.toast = None;
    screen_frame(&mut u, vec![Event::PointerMoved(to)]);
    for k in 1..=4 {
        screen_frame(&mut u, vec![Event::PointerMoved(pos2(to.x + 10.0 * k as f32, to.y))]);
    }
    let end = pos2(to.x + 40.0, to.y);
    screen_frame(&mut u, vec![Event::PointerMoved(end), press(false, end)]);
    screen_frame(&mut u, vec![]);
    assert_eq!(geom(&u, a).0 - x0, 5.0, "40 points at 1/4");
    assert!(u.app.ui.toast.is_none(), "no change of speed across the jump");
}

#[test]
fn scrubbing_the_label_moves_the_value_and_is_one_undo_step() {
    let (mut u, a, _) = setup();
    let shift = Modifiers { shift: true, ..Modifiers::NONE };
    let alt = Modifiers { alt: true, ..Modifiers::NONE };
    // (field, points, modifiers, x after): X starts at 10.
    let rows = [
        ("X", 24.0, Modifiers::NONE, 22.0),
        ("X", 10.0, shift, 72.0),
        ("X", 20.0, alt, 73.0),
        ("X", -36.0, Modifiers::NONE, 55.0),
        ("X", -8.0, shift, 15.0),
    ];
    for (name, dx, m, want) in rows {
        let steps = undo_steps(&u);
        scrub(&mut u, name, dx, m);
        assert_eq!(geom(&u, a).0, want, "{name} scrubbed {dx} points with {m:?}");
        assert_eq!(undo_steps(&u), steps + 1, "one undo step for the whole scrub");
    }
    u.app.run("edit.undo", json!({}));
    assert_eq!(geom(&u, a).0, 55.0, "undo takes back the last scrub alone");
    // A few points aren't a drag yet (a click on the label), then it counts from the press.
    // Alt gives tenths (the field shows them); the fraction stays under a plain scrub.
    let width = |u: &Ui| u.app.session.doc().unwrap().node(a).unwrap().width;
    scrub(&mut u, "Width", 8.0, alt);
    assert_eq!(width(&u), 40.4);
    scrub(&mut u, "Width", 8.0, Modifiers::NONE);
    assert_eq!(width(&u), 44.4);
    // Fractional fields: opacity moves half a percent a point, rotation half a degree.
    scrub(&mut u, "Opacity", -60.0, Modifiers::NONE);
    assert_eq!(u.app.session.doc().unwrap().node(a).unwrap().opacity, 0.7);
    scrub(&mut u, "Rotation", 30.0, Modifiers::NONE);
    let rot = figcraft_geom::rotation_degrees(u.app.session.doc().unwrap().node(a).unwrap().transform);
    assert!((rot.abs() - 15.0).abs() < 1e-6, "rotation {rot}");
    // A press on the label that doesn't move changes nothing.
    let before = (geom(&u, a), undo_steps(&u));
    let p = label(&mut u, "Y");
    click(&mut u, p);
    assert_eq!((geom(&u, a), undo_steps(&u)), before);
}

#[test]
fn the_arrow_keys_step_by_the_nudge_amounts_and_fractional_fields_by_their_own() {
    let (mut u, a, _) = setup();
    let shift = Modifiers { shift: true, ..Modifiers::NONE };
    let (p, _) = field(&mut u, "Width");
    click(&mut u, p);
    key(&mut u, Key::ArrowUp, Modifiers::NONE);
    assert_eq!(geom(&u, a).2, 41.0, "Up: the small nudge");
    key(&mut u, Key::ArrowUp, shift);
    assert_eq!(geom(&u, a).2, 51.0, "Shift+Up: the big nudge");
    key(&mut u, Key::ArrowDown, shift);
    key(&mut u, Key::ArrowDown, Modifiers::NONE);
    assert_eq!(geom(&u, a).2, 40.0);
    // The nudge preferences are the steps of a field in pixels.
    u.app.run("pref.nudge", json!({"small": 2, "big": 25}));
    key(&mut u, Key::ArrowUp, Modifiers::NONE);
    key(&mut u, Key::ArrowUp, shift);
    assert_eq!(geom(&u, a).2, 67.0);
    // From what is typed, arithmetic included.
    u.frame(vec![Event::Text("10*2".into())]);
    key(&mut u, Key::ArrowUp, Modifiers::NONE);
    assert_eq!(geom(&u, a).2, 22.0);
    key(&mut u, Key::Enter, Modifiers::NONE);
    u.frame(vec![]);
    assert_eq!(geom(&u, a).2, 22.0, "Enter after the step commits nothing more");
    // Opacity steps a percent and ten, rotation a degree and ten, whatever the nudge.
    let (p, _) = field(&mut u, "Opacity");
    click(&mut u, p);
    key(&mut u, Key::ArrowDown, Modifiers::NONE);
    key(&mut u, Key::ArrowDown, shift);
    key(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!(u.app.session.doc().unwrap().node(a).unwrap().opacity, 0.89);
    let (p, _) = field(&mut u, "Rotation");
    click(&mut u, p);
    key(&mut u, Key::ArrowUp, Modifiers::NONE);
    key(&mut u, Key::ArrowUp, shift);
    key(&mut u, Key::Escape, Modifiers::NONE);
    let rot = figcraft_geom::rotation_degrees(u.app.session.doc().unwrap().node(a).unwrap().transform);
    assert!((rot.abs() - 11.0).abs() < 1e-6, "rotation {rot}: the steps stay after Escape");
}

#[test]
fn arrow_steps_on_a_fill_opacity_keep_the_field_editing() {
    // A paint keeps its opacity in single precision and within 0–100%, so the value read back can
    // differ from the one stepped to; that is not an outside change that ends the edit (#3048).
    let (mut u, a, _) = setup();
    u.frame(vec![]);
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    // The fill's opacity is below the layer's.
    let b = nodes
        .iter()
        .map(|(_, n)| n)
        .filter(|n| n.role() == Role::SpinButton && n.label() == Some("Opacity"))
        .filter_map(|n| n.bounds())
        .max_by(|a, b| a.y0.total_cmp(&b.y0))
        .expect("the fill's opacity field");
    click(&mut u, pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32));
    let shift = Modifiers { shift: true, ..Modifiers::NONE };
    let fill = |u: &Ui| u.app.session.doc().unwrap().node(a).unwrap().fills[0].opacity;
    // Up at 100% and Down at 0% stay at the limit, and the next step goes from the limit, not from
    // past it.
    let (up, down) = (Key::ArrowUp, Key::ArrowDown);
    let mut steps = vec![(up, 1.0), (down, 0.9)];
    steps.extend((0..=8u8).rev().map(|tenths| (down, f32::from(tenths) / 10.0)));
    steps.extend([(down, 0.0), (up, 0.1)]);
    for (k, want) in steps {
        key(&mut u, k, shift);
        assert!((fill(&u) - want).abs() < 1e-6, "fill opacity {} (wanted {want} after {k:?})", fill(&u));
        assert!(u.ctx.text_edit_focused(), "the opacity field keeps the keyboard after {k:?} to {want}");
    }
    assert!(geom(&u, a).1 == 20.0, "the layer did not move");
}

#[test]
fn an_outside_change_right_after_an_arrow_step_ends_the_edit() {
    let (mut u, a, _) = setup();
    let (h_pos, _) = field(&mut u, "Height");
    click(&mut u, h_pos);
    let up = |pressed| Event::Key { key: Key::ArrowUp, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    u.frame(vec![up(true), up(false)]);
    assert_eq!(geom(&u, a).3, 31.0, "the step applied");
    // Before the field sees the stepped value back, the height changes elsewhere.
    u.app.session.execute("node.set", &json!({"id": a, "props": {"height": 75.0}})).unwrap();
    u.frame(vec![]);
    let h_editing = u.ctx.data(|d| d.get_temp::<String>(Id::unique("lay_h").with("editing")));
    assert_eq!(h_editing, None, "the draft of the stepped height is dropped");
    assert_eq!(field(&mut u, "Height").1, "75", "the field shows the height set elsewhere");
}

#[test]
fn an_outside_change_a_step_could_explain_is_shown_and_not_overwritten() {
    let (mut u, a, _) = setup();
    let (h_pos, _) = field(&mut u, "Height");
    click(&mut u, h_pos);
    let up = |pressed| Event::Key { key: Key::ArrowUp, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    u.frame(vec![up(true), up(false)]);
    // Between the height before the step (30) and after it (31): a clamp could have left it there.
    u.app.session.execute("node.set", &json!({"id": a, "props": {"height": 30.5}})).unwrap();
    u.frame(vec![]);
    let h_editing = u.ctx.data(|d| d.get_temp::<String>(Id::unique("lay_h").with("editing")));
    assert_eq!(h_editing.as_deref(), Some("30.5"), "the field's draft is the height set elsewhere, not the stepped one");
    key(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!(geom(&u, a).3, 30.5, "committing the field leaves the height set elsewhere");
}

#[test]
fn a_small_outside_change_to_a_large_value_ends_the_edit() {
    let (mut u, a, _) = setup();
    u.app.session.execute("node.set", &json!({"id": a, "props": {"height": 1e9}})).unwrap();
    let (h_pos, _) = field(&mut u, "Height");
    click(&mut u, h_pos);
    assert!(u.ctx.text_edit_focused(), "the Height field is editing");
    u.app.session.execute("node.set", &json!({"id": a, "props": {"height": 1e9 + 100.0}})).unwrap();
    u.frame(vec![]);
    let h_editing = u.ctx.data(|d| d.get_temp::<String>(Id::unique("lay_h").with("editing")));
    assert_eq!(h_editing, None, "the draft of the old height is dropped, so it can't overwrite the new one");
}

#[test]
fn the_rotation_field_shows_and_sets_the_rotation_on_the_page() {
    let mut s = Session::new();
    let f = id(s.execute("frame.create", &json!({"x": 0, "y": 100, "width": 400, "height": 400})).unwrap());
    s.execute("node.set", &json!({"ids": [f], "props": {"rotation": 10}})).unwrap();
    let r = id(s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 120, "height": 80, "parent": f})).unwrap());
    s.execute("node.set", &json!({"ids": [r], "props": {"rotation": -10}})).unwrap();
    let b = id(s.execute("shape.rectangle", &json!({"x": 600, "y": 0, "width": 50, "height": 50})).unwrap());
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let page = |u: &Ui, n: NodeId| figcraft_geom::rotation_degrees(u.app.session.doc().unwrap().world_transform(n));
    let local = |u: &Ui, n: NodeId| figcraft_geom::rotation_degrees(u.app.session.doc().unwrap().node(n).unwrap().transform);
    assert_eq!(field(&mut u, "Rotation").1, "0°");
    type_into(&mut u, "Rotation", "7", Key::Enter);
    assert!((page(&u, r) - 7.0).abs() < 1e-6 && (local(&u, r) + 3.0).abs() < 1e-6, "{} {}", page(&u, r), local(&u, r));
    assert_eq!(field(&mut u, "Rotation").1, "7°");
    // Arrows step the shown value.
    let shift = Modifiers { shift: true, ..Modifiers::NONE };
    let (p, _) = field(&mut u, "Rotation");
    click(&mut u, p);
    key(&mut u, Key::ArrowUp, Modifiers::NONE);
    key(&mut u, Key::ArrowUp, shift);
    key(&mut u, Key::Escape, Modifiers::NONE);
    assert!((page(&u, r) - 18.0).abs() < 1e-6, "{}", page(&u, r));
    assert_eq!(field(&mut u, "Rotation").1, "18°");
    // Scrubbing is one undo step.
    let steps = undo_steps(&u);
    scrub(&mut u, "Rotation", 30.0, Modifiers::NONE);
    assert!((page(&u, r) - 33.0).abs() < 1e-6, "{}", page(&u, r));
    assert_eq!(undo_steps(&u), steps + 1);
    // Mixed: layers in differently turned parents agree when their page angles do.
    u.app.session.execute("node.set", &json!({"ids": [b], "props": {"rotation": 33}})).unwrap();
    u.app.session.execute("select.set", &json!({"ids": [r, b]})).unwrap();
    assert_eq!(field(&mut u, "Rotation").1, "33°");
    u.app.session.execute("node.set", &json!({"ids": [b], "props": {"rotation": 20}})).unwrap();
    assert_eq!(field(&mut u, "Rotation").1, "Mixed");
    let steps = undo_steps(&u);
    type_into(&mut u, "Rotation", "+10", Key::Enter);
    assert!((page(&u, r) - 43.0).abs() < 1e-6 && (page(&u, b) - 30.0).abs() < 1e-6, "{} {}", page(&u, r), page(&u, b));
    assert_eq!(undo_steps(&u), steps + 1);
}

#[test]
fn a_relative_rotation_edit_turns_a_selected_parent_before_its_child_whatever_the_selection_order() {
    let mut s = Session::new();
    let f = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 400})).unwrap());
    let c = id(s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 120, "height": 80, "parent": f})).unwrap());
    s.execute("node.set", &json!({"ids": [f], "props": {"rotation": 10}})).unwrap();
    s.execute("node.set", &json!({"ids": [c], "props": {"absoluteRotation": 30}})).unwrap();
    // The child first, then its parent.
    s.execute("select.set", &json!({"ids": [c, f]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let page = |u: &Ui, n: NodeId| figcraft_geom::rotation_degrees(u.app.session.doc().unwrap().world_transform(n));
    assert_eq!(field(&mut u, "Rotation").1, "Mixed");
    type_into(&mut u, "Rotation", "+10", Key::Enter);
    assert!((page(&u, f) - 20.0).abs() < 1e-6 && (page(&u, c) - 40.0).abs() < 1e-6, "{} {}", page(&u, f), page(&u, c));
}

#[test]
fn arithmetic_commits_tab_moves_on_and_escape_restores() {
    let (mut u, a, _) = setup();
    // (field, typed) → (x, y, w, h)
    let rows = [
        ("X", "(10+5)*2", (30.0, 20.0, 40.0, 30.0)),
        ("X", "*2", (60.0, 20.0, 40.0, 30.0)),
        ("X", "+15", (75.0, 20.0, 40.0, 30.0)),
        ("X", "/3", (25.0, 20.0, 40.0, 30.0)),
        ("Width", "x2", (25.0, 20.0, 80.0, 30.0)),
        ("Width", "×0.5", (25.0, 20.0, 40.0, 30.0)),
        ("Width", "x", (25.0, 20.0, 40.0, 30.0)),
        ("Width", "xx2", (25.0, 20.0, 40.0, 30.0)),
        ("Y", "-8", (25.0, -8.0, 40.0, 30.0)),
        ("Width", "50%", (25.0, -8.0, 20.0, 30.0)),
        ("Height", "30px + 12", (25.0, -8.0, 20.0, 42.0)),
        ("Height", "nonsense", (25.0, -8.0, 20.0, 42.0)),
        ("Height", "1/0", (25.0, -8.0, 20.0, 42.0)),
    ];
    for (name, text, want) in rows {
        type_into(&mut u, name, text, Key::Enter);
        assert_eq!(geom(&u, a), want, "{text:?} typed into {name}");
    }
    // In a percentage field `%` is the unit.
    type_into(&mut u, "Opacity", "50%", Key::Enter);
    assert_eq!(u.app.session.doc().unwrap().node(a).unwrap().opacity, 0.5);
    // One undo step per commit; a field left as it was commits nothing.
    let steps = undo_steps(&u);
    type_into(&mut u, "X", "40", Key::Enter);
    assert_eq!(undo_steps(&u), steps + 1);
    let (p, _) = field(&mut u, "X");
    click(&mut u, p);
    key(&mut u, Key::Enter, Modifiers::NONE);
    click(&mut u, p);
    let (other, _) = field(&mut u, "Y");
    click(&mut u, other);
    key(&mut u, Key::Escape, Modifiers::NONE);
    assert_eq!(undo_steps(&u), steps + 1, "Enter or a click away from an untouched field isn't an edit");
    // Escape restores: nothing of what was typed is kept.
    type_into(&mut u, "X", "999", Key::Escape);
    assert_eq!((geom(&u, a).0, undo_steps(&u)), (40.0, steps + 1));
    assert_eq!(field(&mut u, "X").1, "40", "the field shows the value again");
    // Tab commits and moves to the next field, Shift+Tab back; what is typed there replaces it.
    type_into(&mut u, "X", "77", Key::Tab);
    assert_eq!(geom(&u, a).0, 77.0, "Tab commits");
    assert_eq!(focused_name(&u.ctx), "Y", "and moves on");
    u.frame(vec![Event::Text("5".into())]);
    u.frame(vec![Event::Text("5".into())]);
    key(&mut u, Key::Tab, Modifiers::SHIFT);
    u.frame(vec![]);
    assert_eq!(geom(&u, a).1, 55.0, "Shift+Tab commits too");
    assert_eq!(focused_name(&u.ctx), "X", "and moves back");
    // With the keyboard on a field and nothing typed, the arrows step it.
    key(&mut u, Key::ArrowUp, Modifiers::NONE);
    assert_eq!(geom(&u, a).0, 78.0);
    // An editor opened from the keyboard is the same one Tab stop in both directions.
    for (first, mods) in [("X", Modifiers::NONE), ("Y", Modifiers::SHIFT)] {
        assert_eq!(focused_name(&u.ctx), first);
        key(&mut u, Key::Enter, Modifiers::NONE);
        assert!(u.ctx.text_edit_focused(), "Enter opens the editor of {first}");
        key(&mut u, Key::Tab, mods);
        assert_eq!(focused_name(&u.ctx), if first == "X" { "Y" } else { "X" }, "one Tab from the editor of {first}");
    }
}

/// Answers a Save as dialog with `path`, once, and counts the dialogs asked for.
struct SaveAsPicker {
    path: Option<std::path::PathBuf>,
    asked: std::rc::Rc<std::cell::Cell<usize>>,
}

impl crate::Services for SaveAsPicker {
    fn pick_save(&mut self, _title: &str, _name: &str, _exts: &[&str]) -> crate::DialogFuture {
        self.asked.set(self.asked.get() + 1);
        Box::pin(std::future::ready(self.path.take()))
    }
}

/// The x of layer `a` in the file at `path`, opened again.
fn saved_x(path: &std::path::Path, a: NodeId) -> f64 {
    let mut back = Session::new();
    back.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
    back.doc().unwrap().world_bounds(a).unwrap().x0
}

#[test]
fn the_save_shortcut_saves_from_a_field_with_what_was_typed() {
    // Cmd/Ctrl+S with the keyboard in a panel field saved nothing (#1157). It commits the field
    // first (as clicking away does), then saves; the field lets go of the keyboard.
    // Shift+Cmd/Ctrl+S does the same through Save as.
    let cmd = if cfg!(target_os = "macos") { Modifiers::COMMAND } else { Modifiers::COMMAND.plus(Modifiers::CTRL) };
    let (mut u, a, _) = setup();
    let dir = std::env::temp_dir().join(format!("figcraft-save-from-field-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (path, copy) = (dir.join("doc.figcraft"), dir.join("copy.figcraft"));
    u.app.session.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
    let asked = std::rc::Rc::new(std::cell::Cell::new(0));
    u.app.services = Box::new(SaveAsPicker { path: Some(copy.clone()), asked: asked.clone() });
    for (shortcut, mods, x, file) in [("Cmd/Ctrl+S", cmd, 77.0, &path), ("Shift+Cmd/Ctrl+S", cmd.plus(Modifiers::SHIFT), 66.0, &copy)] {
        let (p, _) = field(&mut u, "X");
        click(&mut u, p);
        assert!(crate::a11y::field_focused(&u.ctx), "{shortcut}: the field has the keyboard");
        u.frame(vec![Event::Text(x.to_string())]);
        key(&mut u, Key::S, mods);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        crate::control_async::finish_saves(&mut u.app);
        assert_eq!(geom(&u, a).0, x, "{shortcut}: what was typed is committed");
        assert!(!crate::a11y::field_focused(&u.ctx), "{shortcut}: the field let go");
        assert!(!u.app.session.ds().unwrap().is_dirty(), "{shortcut}: saved");
        assert_eq!(saved_x(file, a), x, "{shortcut}: the file on disk has the typed value");
    }
    assert_eq!(asked.get(), 1, "only Save as asked where");
    assert_eq!(saved_x(&path, a), 77.0, "Save as left the first file alone");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn mixed_values_take_edits_relative_to_each_layer() {
    let (mut u, a, b) = setup();
    u.app.run("select.set", json!({"ids": [a, b]}));
    assert_eq!(field(&mut u, "X").1, "Mixed");
    assert_eq!(field(&mut u, "Width").1, "Mixed");
    let steps = undo_steps(&u);
    // (field, typed) → A's and B's (x, y, w, h) after it
    let rows = [
        ("X", "+10", (20.0, 20.0, 40.0, 30.0), (110.0, 50.0, 20.0, 20.0)),
        ("Width", "*2", (20.0, 20.0, 80.0, 30.0), (110.0, 50.0, 40.0, 20.0)),
        ("Width", "x1.5", (20.0, 20.0, 120.0, 30.0), (110.0, 50.0, 60.0, 20.0)),
        ("Width", "xx2", (20.0, 20.0, 120.0, 30.0), (110.0, 50.0, 60.0, 20.0)),
        ("Width", "x", (20.0, 20.0, 120.0, 30.0), (110.0, 50.0, 60.0, 20.0)),
        ("Width", "/6", (20.0, 20.0, 20.0, 30.0), (110.0, 50.0, 10.0, 20.0)),
        ("Height", "50%", (20.0, 20.0, 20.0, 15.0), (110.0, 50.0, 10.0, 10.0)),
        ("Y", "+ (2*3)", (20.0, 26.0, 20.0, 15.0), (110.0, 56.0, 10.0, 10.0)),
        ("Y", "/0", (20.0, 26.0, 20.0, 15.0), (110.0, 56.0, 10.0, 10.0)),
    ];
    let mut edits = 0;
    for (name, text, wa, wb) in rows {
        let before = (geom(&u, a), geom(&u, b));
        type_into(&mut u, name, text, Key::Enter);
        assert_eq!((geom(&u, a), geom(&u, b)), (wa, wb), "{text:?} typed into {name} showing Mixed");
        edits += usize::from(before != (wa, wb));
        assert_eq!(undo_steps(&u), steps + edits, "{text:?}: one undo step for all the layers");
    }
    // One undo takes the last edit back from both layers.
    u.app.run("edit.undo", json!({}));
    assert_eq!((geom(&u, a).1, geom(&u, b).1), (20.0, 50.0));
    // An arrow key steps each layer from its own value.
    let (p, _) = field(&mut u, "X");
    click(&mut u, p);
    key(&mut u, Key::ArrowUp, Modifiers::NONE);
    key(&mut u, Key::ArrowUp, Modifiers { shift: true, ..Modifiers::NONE });
    key(&mut u, Key::Escape, Modifiers::NONE);
    assert_eq!((geom(&u, a).0, geom(&u, b).0), (31.0, 121.0));
    // A plain number is that value for all of them: the field isn't mixed any more.
    type_into(&mut u, "X", "64", Key::Enter);
    assert_eq!((geom(&u, a).0, geom(&u, b).0), (64.0, 64.0));
    assert_eq!(field(&mut u, "X").1, "64");
}

/// Scrubbing a field showing Mixed moves each layer by the scrubbed amount from its own value, at
/// the rates of a single value's scrub, live, in one undo step when let go.
#[test]
fn scrubbing_a_mixed_field_moves_each_layer_from_its_own_value() {
    let (mut u, a, b) = setup();
    u.app.run("select.set", json!({"ids": [a, b]}));
    assert_eq!(field(&mut u, "X").1, "Mixed");
    let shift = Modifiers { shift: true, ..Modifiers::NONE };
    let alt = Modifiers { alt: true, ..Modifiers::NONE };
    // (points, modifiers, how far each layer moves): half a pixel a point, Shift ×10, Alt ×0.1.
    for (dx, m, by) in [(24.0, Modifiers::NONE, 12.0), (-8.0, shift, -40.0), (20.0, alt, 1.0)] {
        let (xa, xb) = (geom(&u, a).0, geom(&u, b).0);
        let steps = undo_steps(&u);
        scrub(&mut u, "X", dx, m);
        let (na, nb) = (geom(&u, a).0, geom(&u, b).0);
        assert!((na - xa - by).abs() < 1e-9 && (nb - xb - by).abs() < 1e-9, "{dx} points with {m:?}: A {xa} → {na}, B {xb} → {nb}");
        assert_eq!(undo_steps(&u), steps + 1, "one undo step for the whole scrub");
        assert_eq!(field(&mut u, "X").1, "Mixed");
    }
    // Live: the layers follow the pointer while the button is down, each from its own X.
    let (xa, xb) = (geom(&u, a).0, geom(&u, b).0);
    let from = label(&mut u, "X");
    let m = Modifiers::NONE;
    let press = |pressed, pos| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: m };
    u.frame_with(vec![Event::PointerMoved(from), press(true, from)], m);
    for k in 1..=10 {
        u.frame_with(vec![Event::PointerMoved(pos2(from.x + 2.0 * k as f32, from.y))], m);
    }
    assert_eq!((geom(&u, a).0, geom(&u, b).0), (xa + 10.0, xb + 10.0), "twenty points move both by ten while still held");
    let to = pos2(from.x + 20.0, from.y);
    u.frame_with(vec![Event::PointerMoved(to), press(false, to)], m);
    u.frame(vec![]);
    assert_eq!((geom(&u, a).0, geom(&u, b).0), (xa + 10.0, xb + 10.0));
    // One undo takes the scrub back from both layers.
    u.app.run("edit.undo", json!({}));
    assert_eq!((geom(&u, a).0, geom(&u, b).0), (xa, xb));
    // Width too, from each layer's own: A is 40 wide, B 20.
    let (wa, wb) = (geom(&u, a).2, geom(&u, b).2);
    scrub(&mut u, "Width", 16.0, Modifiers::NONE);
    assert_eq!((geom(&u, a).2, geom(&u, b).2), (wa + 8.0, wb + 8.0));
}

/// A scrub of a Mixed field that ends where it began, or only moved up or down, changes nothing:
/// a rectangle's unequal corners stay as they were, and there is no undo step.
#[test]
fn a_mixed_scrub_with_no_distance_changes_nothing() {
    let (mut u, a, b) = setup();
    let radii = json!({"topLeftRadius": 0, "topRightRadius": 60, "bottomRightRadius": 20, "bottomLeftRadius": 43});
    u.app.run("node.set", json!({"ids": [a], "props": radii}));
    u.app.run("node.set", json!({"ids": [b], "props": {"cornerRadius": 8}}));
    u.app.run("select.set", json!({"ids": [a, b]}));
    assert_eq!(field(&mut u, "Corner radius").1, "Mixed");
    let corners = |u: &Ui| {
        let doc = u.app.session.doc().unwrap();
        (doc.node(a).unwrap().corners.radii, doc.node(b).unwrap().corners.radii)
    };
    let before = (corners(&u), undo_steps(&u));
    let from = label(&mut u, "Corner radius");
    let m = Modifiers::NONE;
    let press = |pressed, pos| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: m };
    // Out and back to where it began.
    u.frame_with(vec![Event::PointerMoved(from), press(true, from)], m);
    for x in [5.0, 10.0, 20.0, 10.0, 5.0, 0.0] {
        u.frame_with(vec![Event::PointerMoved(pos2(from.x + x, from.y))], m);
    }
    assert_eq!(corners(&u), before.0, "back where it began, the corners are as they were while still held");
    u.frame_with(vec![press(false, from)], m);
    u.frame(vec![]);
    assert_eq!((corners(&u), undo_steps(&u)), before, "out and back");
    // Only up and down.
    u.frame_with(vec![Event::PointerMoved(from), press(true, from)], m);
    for y in [10.0, 20.0, 30.0] {
        u.frame_with(vec![Event::PointerMoved(pos2(from.x, from.y + y))], m);
    }
    let to = pos2(from.x, from.y + 30.0);
    u.frame_with(vec![press(false, to)], m);
    u.frame(vec![]);
    assert_eq!((corners(&u), undo_steps(&u)), before, "only down");
}

/// A Mixed opacity scrub moves each layer from its own opacity, fraction and all, not from the
/// whole percent the field would show for it.
#[test]
fn a_mixed_opacity_scrub_keeps_each_layers_fraction() {
    let (mut u, a, b) = setup();
    u.app.run("node.set", json!({"ids": [a], "props": {"opacity": 0.404}}));
    u.app.run("node.set", json!({"ids": [b], "props": {"opacity": 0.706}}));
    u.app.run("select.set", json!({"ids": [a, b]}));
    assert_eq!(field(&mut u, "Opacity").1, "Mixed");
    let steps = undo_steps(&u);
    // Twenty points: ten percent.
    scrub(&mut u, "Opacity", 20.0, Modifiers::NONE);
    let doc = u.app.session.doc().unwrap();
    let (oa, ob) = (f64::from(doc.node(a).unwrap().opacity), f64::from(doc.node(b).unwrap().opacity));
    assert!((oa - 0.504).abs() < 1e-6 && (ob - 0.806).abs() < 1e-6, "A 40.4% → {oa}, B 70.6% → {ob}");
    assert_eq!(undo_steps(&u), steps + 1);
}

/// The middle of the label (what scrubs) of the field with id `id`, as last painted.
fn lead(u: &Ui, id: Id) -> Pos2 {
    u.ctx.read_response(id.with("lead")).unwrap_or_else(|| panic!("no field {id:?}")).rect.center()
}

/// Asserts scrubbing the colour picker's R and alpha fields updates the colour live, each
/// scrub adding one undo step.
#[test]
fn scrubbing_colour_picker_fields_is_live_and_one_undo_step() {
    let (mut u, a, _) = setup();
    let rgba = |u: &Ui| u.app.session.doc().unwrap().node(a).unwrap().fills[0].solid_color().unwrap().to_rgba8();
    let [r0, .., a0] = rgba(&u);
    u.ctx.data_mut(|d| d.insert_temp(Id::unique("cp_model"), 1usize));
    u.app.ui.picker = Some(crate::colorpicker::PickerTarget::Paint { fills: true, index: 0, ids: vec![a] });
    // Settle sizing and the anchored position before reading field hit rectangles.
    for _ in 0..5 {
        u.frame(vec![]);
    }
    let steps = undo_steps(&u);
    let from = lead(&u, Id::unique(("cp_f", "r")));
    drag(&mut u, from, -20.0, Modifiers::NONE);
    assert_eq!((rgba(&u)[0], undo_steps(&u)), (r0 - 10, steps + 1), "R");
    // Committing adds a recent colour row and can lift the anchored picker. Settle its layout.
    for _ in 0..3 {
        u.frame(vec![]);
    }
    // The alpha field: a scrub moves it too.
    let from = lead(&u, Id::unique("cp_a"));
    drag(&mut u, from, -30.0, Modifiers::NONE);
    let [.., alpha] = rgba(&u);
    assert!(alpha < a0, "alpha {a0} → {alpha}");
    assert_eq!(undo_steps(&u), steps + 2, "alpha");
}

/// Asserts scrubbing a prototype delay sets the value once when released and adds one undo
/// step.
#[test]
fn lch_and_oklch_picker_fields_edit_lightness_keeping_hue() {
    for (model, name, l) in [(4usize, "LCH", "lch_l"), (5, "OKLCH", "oklch_l")] {
        let (mut u, a, _) = setup();
        let color = |u: &Ui| u.app.session.doc().unwrap().node(a).unwrap().fills[0].solid_color().unwrap();
        u.app.set_props(&[a], json!({"fills": [{"type": "solid", "color": "#0D99FF"}]}));
        let before = color(&u);
        assert_eq!(before.to_hex(), "0D99FF");
        u.ctx.data_mut(|d| d.insert_temp(Id::unique("cp_model"), model));
        u.app.ui.picker = Some(crate::colorpicker::PickerTarget::Paint { fills: true, index: 0, ids: vec![a] });
        for _ in 0..5 {
            u.frame(vec![]);
        }
        let steps = undo_steps(&u);
        let from = lead(&u, Id::unique(("cp_f", l)));
        drag(&mut u, from, -20.0, Modifiers::NONE);
        let after = color(&u);
        let hue = |c| figcraft_color::Oklch::from_color(c).h;
        assert!(after.luminance() < before.luminance(), "{name}: darker");
        assert!((hue(after) - hue(before)).abs() < 3.0, "{name}: hue kept {} → {}", hue(before), hue(after));
        assert_eq!(undo_steps(&u), steps + 1, "{name}: one undo step");
    }
}

/// Type `text` into the picker field `id` (`("cp_f", id)`) and press Enter.
fn type_into_picker(u: &mut Ui, id: &str, text: &str) {
    let rect = u.ctx.read_response(Id::unique(("cp_f", id)).with("field")).unwrap_or_else(|| panic!("no picker field {id}")).rect;
    click(u, rect.center());
    u.frame(vec![Event::Text(text.into())]);
    key(u, Key::Enter, Modifiers::NONE);
    for _ in 0..3 {
        u.frame(vec![]);
    }
}

/// A picker on layer `a` in model `model` (an index into the model menu), drawn and settled.
fn open_picker(u: &mut Ui, a: NodeId, model: usize) {
    u.ctx.data_mut(|d| d.insert_temp(Id::unique("cp_model"), model));
    u.app.ui.picker = Some(crate::colorpicker::PickerTarget::Paint { fills: true, index: 0, ids: vec![a] });
    for _ in 0..5 {
        u.frame(vec![]);
    }
}

fn kept_polar(u: &Ui) -> [f64; 3] {
    u.ctx.data(|d| d.get_temp::<(&'static str, [f64; 3], [u8; 4])>(Id::unique("cp_polar"))).unwrap().1
}

#[test]
fn oklch_keeps_a_hue_typed_on_a_grey() {
    let (mut u, a, _) = setup();
    let color = |u: &Ui| u.app.session.doc().unwrap().node(a).unwrap().fills[0].solid_color().unwrap();
    u.app.set_props(&[a], json!({"fills": [{"type": "solid", "color": "#808080"}]}));
    open_picker(&mut u, a, 5);
    type_into_picker(&mut u, "oklch_h", "250");
    u.frame(vec![]);
    assert_eq!(kept_polar(&u)[2].round(), 250.0, "the hue stays on a grey");
    type_into_picker(&mut u, "oklch_c", "0.1");
    let ok = figcraft_color::Oklch::from_color(color(&u));
    assert!(ok.c > 0.05 && (ok.h - 250.0).abs() < 3.0, "chroma raised along the typed hue: {ok:?}");
}

#[test]
fn lch_keeps_the_typed_chroma_while_the_colour_is_out_of_srgb() {
    let (mut u, a, _) = setup();
    let color = |u: &Ui| u.app.session.doc().unwrap().node(a).unwrap().fills[0].solid_color().unwrap();
    u.app.set_props(&[a], json!({"fills": [{"type": "solid", "color": "#0D99FF"}]}));
    open_picker(&mut u, a, 4);
    let hue = kept_polar(&u)[2];
    // Lightness near white: sRGB holds almost no chroma there, so the colour comes out near grey.
    type_into_picker(&mut u, "lch_l", "98");
    assert_eq!(kept_polar(&u)[2], hue, "hue kept near white");
    // Back down: the chroma and hue asked for come back instead of a grey or a red.
    type_into_picker(&mut u, "lch_l", "60");
    let lch = figcraft_color::Lch::from_color(color(&u));
    assert!(lch.c > 50.0 && (lch.h - hue as f32).abs() < 2.0, "blue again: {lch:?} (hue {hue})");
}

#[test]
fn scrubbing_a_prototype_delay_sets_it_once_when_let_go() {
    let mut s = Session::new();
    let f1 = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 300})).unwrap());
    let f2 = id(s.execute("frame.create", &json!({"x": 300, "y": 0, "width": 200, "height": 300})).unwrap());
    let it = json!({"id": f1, "trigger": {"type": "afterDelay", "ms": 500}, "action": {"type": "navigate", "dest": f2}});
    s.execute("proto.interaction.add", &it).unwrap();
    s.execute("select.set", &json!({"ids": [f1]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Prototype;
    crate::proto_panel::open_editor(&u.ctx, Some((f1, 0)));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let steps = undo_steps(&u);
    let from = lead(&u, Id::unique(("proto_delay", f1, 0usize)));
    drag(&mut u, from, 30.0, Modifiers::NONE);
    let ms = match u.app.session.doc().unwrap().node(f1).unwrap().interactions[0].trigger {
        figcraft_doc::proto::Trigger::AfterDelay { ms } => ms,
        _ => panic!("still after a delay"),
    };
    assert_eq!((ms, undo_steps(&u)), (650, steps + 1));
}

/// Asserts scrubbing the scale panel's width scales the layer live in one undo step.
#[test]
fn scrubbing_the_scale_panel_width_scales_live_in_one_undo_step() {
    let (mut u, a, _) = setup();
    u.app.run("tool.set", json!({"tool": "scale"}));
    u.frame(vec![]);
    let steps = undo_steps(&u);
    let from = lead(&u, Id::unique("scale_w"));
    drag(&mut u, from, 20.0, Modifiers::NONE);
    let (_, _, w, h) = geom(&u, a);
    assert_eq!((w, h, undo_steps(&u)), (50.0, 37.5, steps + 1), "40×30 scaled to a width of 50");
}

/// A 100 x 100 rectangle at the origin, selected, in a Ui with the Move tool.
fn scale_setup() -> (Ui, NodeId) {
    let mut s = Session::new();
    let r = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    u.frame(vec![]);
    (u, r)
}

fn scale_field_focused(u: &Ui) -> bool {
    u.ctx.memory(|m| m.has_focus(Id::unique("scale_k").with("te")))
}

/// Measured in Figma's web app (2026-11-09): K opens the Scale section with its input focused.
#[test]
fn pressing_k_focuses_the_scale_field_with_its_text_selected() {
    let (mut u, _) = scale_setup();
    assert!(!scale_field_focused(&u));
    key(&mut u, Key::K, Modifiers::NONE);
    u.frame(vec![]);
    assert_eq!(u.app.session.tool.tool, figcraft_engine::ToolId::Scale);
    assert!(scale_field_focused(&u), "the scale field has the keyboard");
    let state = egui::TextEdit::load_state(&u.ctx, Id::unique("scale_k").with("te")).expect("the editor exists");
    let range = state.cursor.char_range().expect("a selection");
    let shown = u.ctx.data(|d| d.get_temp::<String>(Id::unique("scale_k").with("editing"))).expect("the field is being edited");
    let (lo, hi) = (range.primary.index.min(range.secondary.index), range.primary.index.max(range.secondary.index));
    assert_eq!((lo, hi), (egui::text::CCursor::new(0).index, egui::text::CCursor::new(shown.chars().count()).index), "all of its text is selected");
}

/// K with nothing selected, then a selection: the field doesn't take the keyboard from the canvas.
#[test]
fn a_selection_after_k_does_not_move_the_keyboard_to_the_scale_field() {
    let (mut u, r) = scale_setup();
    u.app.run("select.set", json!({"ids": []}));
    u.frame(vec![]);
    key(&mut u, Key::K, Modifiers::NONE);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    u.app.run("select.set", json!({"ids": [r]}));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(u.app.session.tool.tool, figcraft_engine::ToolId::Scale);
    assert!(!scale_field_focused(&u), "the canvas keeps the keyboard");
}

/// Ctrl+Enter in the factor field is not the tool's exit.
#[test]
fn ctrl_enter_in_the_scale_field_keeps_the_scale_tool() {
    let (mut u, _) = scale_setup();
    key(&mut u, Key::K, Modifiers::NONE);
    u.frame(vec![]);
    key(&mut u, Key::Enter, Modifiers::CTRL);
    u.frame(vec![]);
    assert_eq!(u.app.session.tool.tool, figcraft_engine::ToolId::Scale);
}

/// An Enter on the first frame the panel is back from another tab (the field not yet focused again)
/// doesn't end the tool on a stale "had the keyboard" flag.
#[test]
fn enter_on_the_first_frame_back_from_another_tab_keeps_the_scale_tool() {
    let (mut u, _) = scale_setup();
    key(&mut u, Key::K, Modifiers::NONE);
    u.frame(vec![]);
    assert!(scale_field_focused(&u));
    u.app.ui.right_tab = crate::state::RightTab::Prototype;
    u.frame(vec![]);
    u.frame(vec![]);
    u.app.ui.right_tab = crate::state::RightTab::Design;
    key(&mut u, Key::Enter, Modifiers::NONE);
    u.frame(vec![]);
    assert_eq!(u.app.session.tool.tool, figcraft_engine::ToolId::Scale);
}

/// The Scale tool chosen again while the Design tab was away (Prototype tab, Move, then K): the
/// field takes the keyboard again when the Design tab comes back.
#[test]
fn the_scale_field_takes_the_keyboard_again_after_another_tab() {
    let (mut u, _) = scale_setup();
    key(&mut u, Key::K, Modifiers::NONE);
    u.frame(vec![]);
    assert!(scale_field_focused(&u));
    u.app.ui.right_tab = crate::state::RightTab::Prototype;
    u.frame(vec![]);
    u.app.run("tool.set", json!({"tool": "move"}));
    u.frame(vec![]);
    u.app.run("tool.set", json!({"tool": "scale"}));
    u.frame(vec![]);
    u.app.ui.right_tab = crate::state::RightTab::Design;
    u.frame(vec![]);
    u.frame(vec![]);
    assert!(scale_field_focused(&u), "the field has the keyboard again");
}

/// A value typed and left unsettled when the panel went away is dropped: back again, the field
/// shows the fresh value with all of its text selected, so typing replaces it.
#[test]
fn the_scale_field_comes_back_fresh_with_its_text_selected() {
    let (mut u, r) = scale_setup();
    key(&mut u, Key::K, Modifiers::NONE);
    u.frame(vec![]);
    u.frame(vec![Event::Text("7".to_string())]);
    u.app.ui.right_tab = crate::state::RightTab::Prototype;
    u.frame(vec![]);
    u.frame(vec![]);
    u.app.ui.right_tab = crate::state::RightTab::Design;
    u.frame(vec![]);
    u.frame(vec![]);
    assert!(scale_field_focused(&u));
    let shown = u.ctx.data(|d| d.get_temp::<String>(Id::unique("scale_k").with("editing"))).expect("the field is being edited");
    assert_ne!(shown, "7", "the leftover edit is gone");
    let state = egui::TextEdit::load_state(&u.ctx, Id::unique("scale_k").with("te")).expect("the editor exists");
    let range = state.cursor.char_range().expect("a selection");
    let (lo, hi) = (range.primary.index.min(range.secondary.index), range.primary.index.max(range.secondary.index));
    assert_eq!((lo, hi), (egui::text::CCursor::new(0).index, egui::text::CCursor::new(shown.chars().count()).index));
    assert_eq!(geom(&u, r), (0.0, 0.0, 100.0, 100.0));
}

/// Tab moves the keyboard from the factor field to the next one; an Enter there leaves the
/// Scale tool on.
#[test]
fn enter_in_another_field_after_tab_keeps_the_scale_tool() {
    let (mut u, _) = scale_setup();
    key(&mut u, Key::K, Modifiers::NONE);
    u.frame(vec![]);
    assert!(scale_field_focused(&u));
    // Tab, then Enter on the very next frame (as a quick Tab, Enter or a click and Enter would).
    let ev = |key, pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    u.frame(vec![ev(Key::Tab, true), ev(Key::Tab, false)]);
    assert!(!scale_field_focused(&u), "Tab moved the keyboard on");
    for _ in 0..4 {
        u.frame(vec![]);
        assert!(!scale_field_focused(&u), "the field doesn't take the keyboard back");
    }
    u.frame(vec![ev(Key::Enter, true), ev(Key::Enter, false)]);
    u.frame(vec![]);
    assert_eq!(u.app.session.tool.tool, figcraft_engine::ToolId::Scale);
}

/// K, 2, Enter: 100 x 100 becomes 200 x 200 about the panel's origin (the centre), the tool is Move, one undo step.
#[test]
fn k_two_enter_scales_the_selection_by_two() {
    let (mut u, r) = scale_setup();
    let steps = undo_steps(&u);
    key(&mut u, Key::K, Modifiers::NONE);
    u.frame(vec![]);
    u.frame(vec![Event::Text("2".to_string())]);
    key(&mut u, Key::Enter, Modifiers::NONE);
    u.frame(vec![]);
    // About the panel's origin, which starts at the centre as Figma's grid does.
    assert_eq!(geom(&u, r), (-50.0, -50.0, 200.0, 200.0));
    assert!(!scale_field_focused(&u), "the field let go of the keyboard");
    assert_eq!(u.app.session.tool.tool, figcraft_engine::ToolId::Move);
    assert_eq!(u.app.session.ds().unwrap().selection, vec![r]);
    assert_eq!(undo_steps(&u), steps + 1);
    u.app.run("edit.undo", json!({}));
    assert_eq!(geom(&u, r), (0.0, 0.0, 100.0, 100.0));
}

/// "2x" and "1.5" are factors too.
#[test]
fn the_scale_field_takes_2x_and_1_5() {
    for (text, size) in [("2x", 200.0), ("1.5", 150.0)] {
        let (mut u, r) = scale_setup();
        key(&mut u, Key::K, Modifiers::NONE);
        u.frame(vec![]);
        u.frame(vec![Event::Text(text.to_string())]);
        key(&mut u, Key::Enter, Modifiers::NONE);
        u.frame(vec![]);
        let at = 50.0 - size / 2.0;
        assert_eq!(geom(&u, r), (at, at, size, size), "{text}");
    }
}

/// Escape in the scale field closes it and changes nothing.
#[test]
fn escape_in_the_scale_field_closes_it_and_changes_nothing() {
    let (mut u, r) = scale_setup();
    let steps = undo_steps(&u);
    key(&mut u, Key::K, Modifiers::NONE);
    u.frame(vec![]);
    u.frame(vec![Event::Text("3".to_string())]);
    key(&mut u, Key::Escape, Modifiers::NONE);
    u.frame(vec![]);
    assert_eq!(geom(&u, r), (0.0, 0.0, 100.0, 100.0));
    assert!(!scale_field_focused(&u), "the field let go of the keyboard");
    assert_eq!(u.app.session.tool.tool, figcraft_engine::ToolId::Move);
    assert_eq!(u.app.session.ds().unwrap().selection, vec![r]);
    assert_eq!(undo_steps(&u), steps);
}

/// A rectangle at `x` with a code shader running `source`, selected.
fn code_shader_rect(s: &mut Session, x: f64, source: &str) -> NodeId {
    let r = NodeId(s.execute("shape.rectangle", &json!({"x": x, "y": 0, "width": 100, "height": 80})).unwrap()["id"].as_u64().unwrap());
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    s.execute("effect.add", &json!({"type": "shader"})).unwrap();
    s.execute("effect.set", &json!({"index": 0, "effect": {"type": "shader", "pattern": "code", "source": source}})).unwrap();
    r
}

/// Layer `r`'s first effect, a shader.
fn shader_of(u: &Ui, r: NodeId) -> figcraft_doc::Shader {
    match &u.app.session.doc().unwrap().node(r).unwrap().effects[0].kind {
        figcraft_doc::EffectKind::Shader(sh) => sh.clone(),
        k => panic!("{k:?}"),
    }
}

/// Click into effect 0's code field, type `text` over its code, run `before_tab`, then press Tab.
fn retype_code(u: &mut Ui, text: &str, before_tab: impl FnOnce(&mut Ui)) {
    let code = u.ctx.read_response(Id::unique(("fx_code", 0usize)).with("te")).expect("the code field").rect;
    click(u, code.center());
    key(u, Key::A, Modifiers::COMMAND);
    u.frame(vec![Event::Text(text.into())]);
    before_tab(u);
    key(u, Key::Tab, Modifiers::NONE);
}

/// A code shader in the Design panel: broken code keeps its field and says why under it; new code
/// redraws the layer in one undo step and brings a field for each parameter it reads, each edit of
/// which redraws it in one step too.
#[test]
fn shader_code_and_its_parameters_are_edited_in_the_design_panel() {
    let mut s = Session::new();
    let r = code_shader_rect(&mut s, 0.0, "x +");
    let error_shown = |u: &mut Ui| painted_texts(&u.frame_output(vec![]).shapes).iter().any(|(t, ..)| t.starts_with("Line 1: "));
    let pixels = |u: &Ui| {
        let ds = u.app.session.ds().unwrap();
        let view = figcraft_render::View { origin: (0.0, 0.0), scale: 1.0, width: 100, height: 80 };
        figcraft_render::render_view(&ds.doc, ds.page, &view, &Default::default()).unwrap().data().to_vec()
    };
    let mut u = Ui::new(s);
    u.ctx.data_mut(|d| d.insert_temp(Id::unique(("fx_open", 0usize)), true));
    u.frame(vec![]);
    assert!(error_shown(&mut u), "why the code can't be drawn shows under it");
    let (broken, steps) = (pixels(&u), undo_steps(&u));
    retype_code(&mut u, "fract(k * x)", |_| {});
    let sh = shader_of(&u, r);
    assert_eq!((sh.source.as_str(), sh.params.len()), ("fract(k * x)", 1), "{sh:?}");
    assert!(matches!(sh.code(), Some(Ok(_))));
    assert_eq!(undo_steps(&u), steps + 1);
    assert!(!error_shown(&mut u));
    let drawn = pixels(&u);
    assert_ne!(drawn, broken, "the new code redraws the layer");
    // The parameter's own field.
    let k = u.ctx.read_response(Id::unique(("fx_sp", 0usize, 0usize)).with("field")).expect("a field for `k`").rect;
    click(&mut u, k.center());
    u.frame(vec![Event::Text("3".into())]);
    key(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!(shader_of(&u, r).params[0].value, 3.0);
    assert_eq!(undo_steps(&u), steps + 2);
    assert_ne!(pixels(&u), drawn, "the parameter redraws the layer");
    u.app.run("edit.undo", json!({}));
    u.app.run("edit.undo", json!({}));
    assert_eq!(shader_of(&u, r).source, "x +", "each edit undoes alone");
}

/// Code typed into one layer's shader and left unfinished when another layer is selected is
/// dropped, not saved into the other layer's shader at the same place.
#[test]
fn unfinished_shader_code_stays_with_its_layer() {
    let mut s = Session::new();
    let a = code_shader_rect(&mut s, 0.0, "x");
    let b = code_shader_rect(&mut s, 200.0, "x");
    s.execute("select.set", &json!({"ids": [a]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.data_mut(|d| d.insert_temp(Id::unique(("fx_open", 0usize)), true));
    u.frame(vec![]);
    retype_code(&mut u, "y", |u| {
        u.app.run("select.set", json!({"ids": [b]}));
        u.frame(vec![]);
    });
    u.frame(vec![]);
    assert_eq!((shader_of(&u, a).source, shader_of(&u, b).source), ("x".to_string(), "x".to_string()));
}

/// Removing or hiding an effect while its code field holds unfinished code: the click that takes
/// the field's focus acts on the row first, and the code that follows neither lands in the effect
/// that moves into its place, even one equal to it, nor brings the hidden one back.
#[test]
fn a_row_action_during_a_code_edit_keeps_what_it_did() {
    let shadow = json!({"type": "dropShadow"});
    let same_code = json!({"type": "shader", "pattern": "code", "source": "x"});
    for (label, next) in [("Remove", &shadow), ("Remove", &same_code), ("Toggle", &shadow)] {
        let mut s = Session::new();
        let r = code_shader_rect(&mut s, 0.0, "x");
        s.execute("effect.add", &json!({"type": "dropShadow"})).unwrap();
        s.execute("effect.set", &json!({"index": 1, "effect": next})).unwrap();
        let shadow = effects_of(s.doc().unwrap(), r)[1].clone();
        let mut u = Ui::new(s);
        u.ctx.enable_accesskit();
        u.ctx.data_mut(|d| d.insert_temp(Id::unique(("fx_open", 0usize)), true));
        u.frame(vec![]);
        let code = u.ctx.read_response(Id::unique(("fx_code", 0usize)).with("te")).expect("the code field").rect;
        // The row's button: the last one so named above the code field (the fill's is higher up).
        let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
        let at = nodes
            .iter()
            .filter(|(_, n)| n.role() == Role::Button && n.label() == Some(label))
            .filter_map(|(_, n)| n.bounds())
            .filter(|b| (b.y1 as f32) <= code.min.y)
            .max_by(|a, b| a.y0.total_cmp(&b.y0))
            .map(|b| pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
            .expect("the effect row's button");
        retype_code(&mut u, "y", |u| click(u, at));
        u.frame(vec![]);
        let effects = effects_of(u.app.session.doc().unwrap(), r);
        if label == "Remove" {
            assert_eq!(effects, [shadow], "the effect that moved up is left as it was: {next}");
        } else {
            assert!(!effects[0].visible, "the effect stays hidden");
            assert_eq!(shader_of(&u, r).source, "y", "and gets the code typed into it");
            assert_eq!(effects[1], shadow);
        }
    }
}

/// Layer `r`'s effects.
fn effects_of(doc: &figcraft_doc::Document, r: NodeId) -> Vec<figcraft_doc::Effect> {
    doc.node(r).unwrap().effects.to_vec()
}

/// The texts painted in the last frame: what they say, whether they end in an ellipsis, and where
/// they show (within their clip).
fn painted_texts(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, bool, egui::Rect)> {
    fn walk(shape: &egui::Shape, clip: egui::Rect, out: &mut Vec<(String, bool, egui::Rect)>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.galley.elided, t.visual_bounding_rect().intersect(clip))),
            _ => {}
        }
    }
    let mut out = Vec::new();
    shapes.iter().for_each(|c| walk(&c.shape, c.clip_rect, &mut out));
    out
}

/// The glass effect's light intensity field is labelled (#256): drawn in the Design panel with the
/// effect's settings open.
#[test]
fn the_glass_light_intensity_field_has_a_label() {
    let mut s = Session::new();
    let r = NodeId(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 80})).unwrap()["id"].as_u64().unwrap());
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    s.execute("effect.add", &json!({"type": "glass"})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.data_mut(|d| d.insert_temp(Id::unique(("fx_open", 0usize)), true));
    u.frame(vec![]);
    let shapes = u.frame_output(vec![]).shapes;
    let lead = u.ctx.read_response(Id::unique(("fx", "lightIntensity", 0usize)).with("lead")).expect("the intensity field is shown").rect;
    let labels: Vec<(String, bool)> =
        painted_texts(&shapes).into_iter().filter(|(_, _, at)| lead.contains(at.center())).map(|(text, cut, _)| (text, cut)).collect();
    assert_eq!(labels, [("Intensity".to_string(), false)], "labelled, and not cut short");
    let field = u.ctx.read_response(Id::unique(("fx", "lightIntensity", 0usize)).with("field")).expect("its value").rect;
    assert_eq!(field.max.x - lead.min.x, GLASS_FIELD_W, "the width the next test measures against");
}

/// A glass settings field's width in the Design panel at its default width.
const GLASS_FIELD_W: f32 = 87.5;

/// The light intensity label this fix adds fits whole beside its value (#256): at the default
/// width the grid's column leaves 47.5 pt for it, and "Intensity" is 46.2. Longer translations
/// (de "Intensit\u00e4t", es "Intensidad") end in "…" — whole on hover — rather than run into the
/// value.
#[test]
fn the_intensity_label_fits_whole_beside_its_value() {
    use crate::i18n::{self, Forms, Text};
    let ctx = egui::Context::default();
    let mut out = ctx.run_ui(Default::default(), |ui| {
        let width = |s: &str| ui.painter().layout_no_wrap(s.to_string(), crate::theme::regular(11.0), egui::Color32::WHITE).size().x;
        let mut english = 0.0;
        for lang in i18n::languages() {
            let label = lang.ui().iter().find(|(k, _)| *k == "Intensity").map_or("Intensity", |(_, t)| match t {
                Text::Plain(s) | Text::Plural(Forms { other: s, .. }) => s,
            });
            // The test's context has only egui's own font: a label it can't draw (Vietnamese
            // diacritics, CJK) can't be measured here, and the app draws it with a system font.
            if !ui.ctx().fonts_mut(|f| f.has_glyphs(&crate::theme::regular(11.0), label)) {
                continue;
            }
            let lead = crate::widgets::text_lead_width(ui, label, GLASS_FIELD_W);
            if lang.code == "en" {
                english = width(label);
                assert!(lead >= 8.0 + english, "en: {label:?} would end in \"…\"");
            }
            // The value keeps its room at the field's end whatever the label's length.
            assert!(lead <= GLASS_FIELD_W - 32.0, "{}: {label:?} leaves the value its room", lang.code);
        }
        assert!(english > 0.0, "the English label is in the table");
    });
    out.textures_delta.clear();
}

/// Asserts a label too long for its number field is elided before the value, while the value
/// stays whole and both remain inside the field.
#[test]
fn a_label_too_long_for_its_field_ends_in_an_ellipsis_before_the_value() {
    let ctx = egui::Context::default();
    let mut field = egui::Rect::NOTHING;
    let mut out = ctx.run_ui(Default::default(), |ui| {
        let lead = crate::widgets::Lead::Text("A label much wider than its field");
        let _ = crate::widgets::number_field(ui, Id::unique("long"), lead, Some(80.0), "%", 60.0, 1.0);
        field = ui.min_rect();
    });
    out.textures_delta.clear();
    let texts = painted_texts(&out.shapes);
    let [(_, label_cut, l), (value, value_cut, v)] = texts.as_slice() else { panic!("the label and the value: {texts:?}") };
    assert!(*label_cut, "the label ends in an ellipsis");
    assert_eq!((value.as_str(), *value_cut), ("80%", false), "the value shows whole");
    assert!(field.contains_rect(*l) && field.contains_rect(*v), "both inside the field {field:?}: {l:?} {v:?}");
    assert!(l.max.x < v.min.x, "the label stops before the value: {l:?} {v:?}");
}

/// The middle of the field with response `id`.
fn at(u: &Ui, id: Id) -> Pos2 {
    u.ctx.read_response(id.with("field")).unwrap_or_else(|| panic!("no field {id:?}")).rect.center()
}

/// Type `text` into the field whose response is `id` and press Enter.
fn type_at(u: &mut Ui, id: Id, text: &str) {
    let p = at(u, id);
    click(u, p);
    u.frame(vec![Event::Text(text.into())]);
    key(u, Key::Enter, Modifiers::NONE);
    u.frame(vec![]);
}

/// A frame with one layout grid, its settings open in the Design panel.
fn grid_ui(grid: serde_json::Value) -> (Ui, NodeId) {
    let mut s = Session::new();
    let f = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 300})).unwrap());
    s.execute("node.set", &json!({"ids": [f], "props": {"grids": [grid]}})).unwrap();
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.data_mut(|d| d.insert_temp(Id::unique(("grid_open", 0usize)), true));
    u.frame(vec![]);
    (u, f)
}

/// Scroll the Design panel (over its own field `id`) until that field is on the test screen: the
/// grid settings sit below the fold.
fn scroll_to(u: &mut Ui, id: Id) {
    let wheel = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Unknown,
        delta: egui::vec2(0.0, -300.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    };
    for _ in 0..10 {
        let p = at(u, id);
        if p.y < 860.0 {
            break;
        }
        u.frame(vec![Event::PointerMoved(pos2(p.x, 500.0)), wheel.clone()]);
        // Let the scroll settle.
        for _ in 0..30 {
            u.frame(vec![]);
        }
    }
}

/// The word for Auto types 0 only where 0 *is* the automatic value: a fixed layout grid's count
/// does, an auto layout's gap (Auto there is "Space between") does not. Keying it on the field's
/// placeholder said 0 everywhere, which turned the gap's mode off.
#[test]
fn typing_auto_is_zero_only_where_zero_is_the_automatic_value() {
    let count_id = Id::unique(("grid_field", "count", 0usize));
    let (mut u, f) = grid_ui(json!({"kind": "columns", "align": "min", "count": 3, "size": 8, "gutter": 10}));
    let count = |u: &Ui| u.app.session.doc().unwrap().node(f).unwrap().grids[0].count;
    scroll_to(&mut u, count_id);
    type_at(&mut u, count_id, "Auto");
    assert_eq!(count(&u), 0, "a fixed grid's count: Auto is 0");
    type_at(&mut u, count_id, "4");
    assert_eq!(count(&u), 4, "and a number is that count");
    // A stretched grid works its width out from the frame: the field shows Auto and takes no edit.
    let (mut u, f) = grid_ui(json!({"kind": "columns", "align": "stretch", "count": 3, "size": 0}));
    let size_id = Id::unique(("grid_field", "size", 0usize));
    scroll_to(&mut u, size_id);
    type_at(&mut u, size_id, "40");
    assert_eq!(u.app.session.doc().unwrap().node(f).unwrap().grids[0].size, 0.0, "a stretched grid's width isn't set");
    // Nor its count: a stretched grid has at least one band, so the word commits nothing.
    type_at(&mut u, count_id, "Auto");
    assert_eq!(u.app.session.doc().unwrap().node(f).unwrap().grids[0].count, 3, "a stretched grid keeps its count");

    // The auto layout's gap: its placeholder says Auto, but Auto is a mode, not 0.
    let mut s = Session::new();
    let f = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 300})).unwrap());
    s.execute("layout.add", &json!({"ids": [f], "direction": "vertical"})).unwrap();
    s.execute("node.set", &json!({"ids": [f], "props": {"mainAlign": "spaceBetween"}})).unwrap();
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    let gap = |u: &Ui| u.app.session.doc().unwrap().node(f).unwrap().layout.as_ref().unwrap().gap;
    let before = gap(&u);
    type_at(&mut u, Id::unique("al_gap"), "Auto");
    assert_eq!(gap(&u), before, "the word isn't a value where Auto is a mode");
}

/// Save starts after the field commits, even if the next raw input releases a tab click first.
#[test]
fn a_deferred_field_save_keeps_its_document_when_the_next_input_switches_tabs() {
    for (save_as, same_batch, discard) in
        [(false, false, false), (true, false, false), (false, true, false), (true, true, false), (false, true, true), (true, true, true)]
    {
        let (mut u, a, _) = setup();
        let dir = std::env::temp_dir().join(format!("figcraft-deferred-field-tab-{}-{save_as}-{same_batch}-{discard}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (path, copy, other) = (dir.join("a.figcraft"), dir.join("copy.figcraft"), dir.join("b.figcraft"));
        u.app.session.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
        let owner = u.app.session.ds().unwrap().uid;
        u.app.session.execute("file.new", &json!({"name": "Deferred B"})).unwrap();
        u.app.session.execute("shape.rectangle", &json!({"x": 200, "y": 0, "width": 30, "height": 30})).unwrap();
        u.app.session.execute("file.saveAs", &json!({"path": other.to_string_lossy()})).unwrap();
        u.app.session.execute("shape.rectangle", &json!({"x": 300, "y": 0, "width": 10, "height": 10})).unwrap();
        let other_uid = u.app.session.ds().unwrap().uid;
        let other_name = u.app.session.doc().unwrap().name.clone();
        let other_bytes = std::fs::read(&other).unwrap();
        let index = u.app.session.docs.iter().position(|d| d.uid == owner).unwrap();
        u.app.session.execute("doc.switch", &json!({"index": index})).unwrap();
        let asked = std::rc::Rc::new(std::cell::Cell::new(0));
        u.app.services = Box::new(SaveAsPicker { path: Some(copy.clone()), asked: asked.clone() });
        u.frame(vec![]);
        let output = u.frame_output(vec![]);
        let nodes = output.platform_output.accesskit_update.unwrap().nodes;
        let tab = nodes
            .iter()
            .map(|(_, node)| node)
            .find(|node| node.role() == Role::Tab && node.label() == Some(other_name.as_str()))
            .expect("the actual B tab");
        let bounds = tab.bounds().unwrap();
        let at = pos2(((bounds.x0 + bounds.x1) / 2.0) as f32, ((bounds.y0 + bounds.y1) / 2.0) as f32);
        let (field_at, _) = field(&mut u, "X");
        click(&mut u, field_at);
        assert!(crate::a11y::field_focused(&u.ctx));
        assert!(u.ctx.text_edit_focused(), "the actual field editor owns raw text");
        assert_eq!(u.ctx.memory(|m| m.focused()), Some(Id::unique("pos_x").with("te")), "X owns the keyboard");
        if !same_batch {
            u.frame(vec![Event::Text("77".into())]);
            assert_eq!(u.ctx.data(|d| d.get_temp::<String>(Id::unique("pos_x").with("editing"))), Some("77".into()), "raw text reached X's draft");
        }
        assert_eq!(geom(&u, a).0, 10.0, "the field has not committed before the shortcut");
        let mut modifiers = if cfg!(target_os = "macos") { Modifiers::COMMAND } else { Modifiers::COMMAND.plus(Modifiers::CTRL) };
        if save_as {
            modifiers = modifiers.plus(Modifiers::SHIFT);
        }
        let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        // Pressing the tab relinquishes the real field; its release switches documents in the
        // next frame, before shortcuts::handle consumes the deferred request.
        let mut events = vec![
            Event::Key { key: Key::S, physical_key: Some(Key::S), pressed: true, repeat: false, modifiers },
            Event::Key { key: Key::S, physical_key: Some(Key::S), pressed: false, repeat: false, modifiers },
            Event::PointerMoved(at),
            button(true),
        ];
        if same_batch {
            events.insert(0, Event::Text("77".into()));
        }
        if discard {
            events.insert(0, Event::ModifiersChanged(modifiers));
            u.frame_raw_with_discard(egui::RawInput { events, ..Default::default() });
        } else {
            u.frame_with(events, modifiers);
        }
        assert!(u.app.ui.after_field.is_some(), "the real shortcut deferred a save");
        if !discard {
            assert!(
                !u.ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { key: Key::S, pressed: true, .. }))),
                "the save press was consumed once"
            );
        }
        // A discarded presented pass sees the original RawInput but does not dispatch it again;
        // pending/picker/write assertions below also prove that pass did not duplicate the save.
        assert_eq!(u.app.session.ds().unwrap().uid, owner, "press alone did not switch tabs");
        assert_eq!(geom(&u, a).0, 77.0, "the original field committed before delivery");
        u.frame(vec![button(false)]);
        assert_eq!(u.app.session.ds().unwrap().uid, other_uid, "the real tab release switched to B");
        for _ in 0..3 {
            u.frame(vec![]);
        }
        crate::control_async::finish_saves(&mut u.app);
        assert_eq!(u.app.session.ds().unwrap().uid, other_uid, "saving A restores the front tab B");
        assert!(u.app.session.ds().unwrap().is_dirty(), "B was not saved");
        assert_eq!(std::fs::read(&other).unwrap(), other_bytes, "B's file was not overwritten");
        assert_eq!(asked.get(), usize::from(save_as), "only the original Save as asks for a path");
        assert_eq!(saved_x(if save_as { &copy } else { &path }, a), 77.0, "A's typed field is saved");
        assert_eq!(saved_x(&path, a), if save_as { 10.0 } else { 77.0 });
        assert!(u.app.ui.after_field.is_none());
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// Asserts a deferred field save does not retarget a closed, moved or foreign owner: the other
/// file stays untouched, Save as is not opened, and the stale request is consumed once.
#[test]
fn a_deferred_field_save_does_not_retarget_a_closed_moved_or_foreign_owner() {
    for change in ["closed", "moved", "foreign"] {
        for save_as in [false, true] {
            let (mut u, a, _) = setup();
            u.ctx.set_embed_viewports(false);
            let dir = std::env::temp_dir().join(format!("figcraft-deferred-field-invalid-{}-{change}-{save_as}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let (path, other, copy) = (dir.join("a.figcraft"), dir.join("b.figcraft"), dir.join("copy.figcraft"));
            u.app.session.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
            let owner = u.app.session.ds().unwrap().uid;
            u.app.session.execute("file.new", &json!({"name": "Deferred B"})).unwrap();
            u.app.session.execute("file.saveAs", &json!({"path": other.to_string_lossy()})).unwrap();
            u.app.session.execute("shape.rectangle", &json!({"x": 200, "y": 0, "width": 10, "height": 10})).unwrap();
            let other_uid = u.app.session.ds().unwrap().uid;
            let other_bytes = std::fs::read(&other).unwrap();
            let index = u.app.session.docs.iter().position(|d| d.uid == owner).unwrap();
            u.app.session.execute("doc.switch", &json!({"index": index})).unwrap();
            let asked = std::rc::Rc::new(std::cell::Cell::new(0));
            u.app.services = Box::new(SaveAsPicker { path: Some(copy.clone()), asked: asked.clone() });
            let (at, _) = field(&mut u, "X");
            click(&mut u, at);
            assert!(crate::a11y::field_focused(&u.ctx));
            assert!(u.ctx.text_edit_focused(), "the actual field editor owns raw text");
            assert_eq!(u.ctx.memory(|m| m.focused()), Some(Id::unique("pos_x").with("te")), "X owns the keyboard");
            u.frame(vec![Event::Text("77".into())]);
            assert_eq!(u.ctx.data(|d| d.get_temp::<String>(Id::unique("pos_x").with("editing"))), Some("77".into()), "raw text reached X's draft");
            assert_eq!(geom(&u, a).0, 10.0, "typed field text is not committed before Save");
            let mut modifiers = if cfg!(target_os = "macos") { Modifiers::COMMAND } else { Modifiers::COMMAND.plus(Modifiers::CTRL) };
            if save_as {
                modifiers = modifiers.plus(Modifiers::SHIFT);
            }
            u.frame_with(
                vec![
                    Event::Key { key: Key::S, physical_key: Some(Key::S), pressed: true, repeat: false, modifiers },
                    Event::Key { key: Key::S, physical_key: Some(Key::S), pressed: false, repeat: false, modifiers },
                ],
                modifiers,
            );
            assert!(u.app.ui.after_field.is_some());
            assert_eq!(geom(&u, a).0, 77.0, "field commit is still before the save");
            let owner_index = u.app.session.docs.iter().position(|d| d.uid == owner).unwrap();
            if change == "closed" {
                u.app.session.execute("file.close", &json!({"index": owner_index, "force": true})).unwrap();
            } else if change == "moved" {
                let window = crate::windows::open(&mut u.app, &u.ctx, Some(owner_index), None, None).unwrap();
                assert_ne!(window, 0);
                assert_eq!(u.app.windows.of(owner), window);
            } else {
                // An impossible/misrouted pane must fail closed too; no real window has this id.
                u.app.windows.current = u64::MAX;
            }
            let other_index = u.app.session.docs.iter().position(|d| d.uid == other_uid).unwrap();
            u.app.session.execute("doc.switch", &json!({"index": other_index})).unwrap();
            if change == "foreign" {
                // Exercise the actual consumer without begin() resetting this deliberate invalid
                // scope; the valid input/field producer above was the real app path.
                // Match this direct pass and the harness clock; egui's default predicted_dt is f32.
                let time = u.ctx.input(|i| i.time) + 1.0 / 60.0;
                u.advance_clock(time);
                u.ctx
                    .run_ui(egui::RawInput { time: Some(time), ..Default::default() }, |ui| {
                        crate::shortcuts::handle(&mut u.app, ui.ctx(), false, Default::default())
                    })
                    .textures_delta
                    .clear();
                u.app.windows.current = 0;
            } else {
                u.frame(vec![]);
            }
            for _ in 0..2 {
                u.frame(vec![]);
            }
            assert_eq!(u.app.session.ds().unwrap().uid, other_uid);
            assert!(u.app.session.ds().unwrap().is_dirty(), "stale delivery must not save B");
            assert_eq!(std::fs::read(&other).unwrap(), other_bytes);
            assert_eq!(saved_x(&path, a), 10.0, "a cancelled owner is not saved");
            assert_eq!(asked.get(), 0, "a stale Save as must not open for B");
            assert!(!copy.exists());
            assert!(u.app.ui.after_field.is_none(), "consume stale requests once");
            std::fs::remove_dir_all(&dir).ok();
        }
    }
}

/// A save prepared for A must not force its cached X editor into B when routing changes the
/// presented document before the fields draw, even though both panels use the same widget ID. The
/// control channel is the route that presents B in the save's pass: a click on B's tab cannot, as
/// the runtime ends a pass at a pointer press and the click lands in the next one.
#[test]
fn a_prepared_field_save_cannot_commit_into_a_same_pass_replacement_document() {
    for save_as in [false, true] {
        for discard in [false, true] {
            prepared_save_cannot_enter_a_replacement(save_as, discard);
        }
    }
}

/// The save shortcut's key events, with the modifiers held.
fn save_events(save_as: bool) -> (Vec<Event>, Modifiers) {
    let mut modifiers = if cfg!(target_os = "macos") { Modifiers::COMMAND } else { Modifiers::COMMAND.plus(Modifiers::CTRL) };
    if save_as {
        modifiers = modifiers.plus(Modifiers::SHIFT);
    }
    let events = vec![
        Event::Key { key: Key::S, physical_key: Some(Key::S), pressed: true, repeat: false, modifiers },
        Event::Key { key: Key::S, physical_key: Some(Key::S), pressed: false, repeat: false, modifiers },
    ];
    (events, modifiers)
}

/// One save-as/discard combination of the same-pass replacement test: a save prepared for A must
/// not commit A's cached X editor into B when routing presents B before the fields draw, even
/// though both panels use the same widget ID.
fn prepared_save_cannot_enter_a_replacement(save_as: bool, discard: bool) {
    let (mut u, a, _) = setup();
    let dir = std::env::temp_dir().join(format!("figcraft-field-save-owner-{}-{save_as}-{discard}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (path, other, copy) = (dir.join("a.figcraft"), dir.join("b.figcraft"), dir.join("copy.figcraft"));
    u.app.session.execute("file.saveAs", &json!({"path": path.to_string_lossy()})).unwrap();
    let owner = u.app.session.ds().unwrap().uid;
    let owner_bytes = std::fs::read(&path).unwrap();
    u.app.session.execute("file.new", &json!({"name": "Same-pass B"})).unwrap();
    let b = id(u.app.session.execute("shape.rectangle", &json!({"x": 200, "y": 40, "width": 30, "height": 30})).unwrap());
    u.app.session.execute("file.saveAs", &json!({"path": other.to_string_lossy()})).unwrap();
    u.app.session.execute("shape.rectangle", &json!({"x": 300, "y": 0, "width": 10, "height": 10})).unwrap();
    u.app.session.execute("select.set", &json!({"ids": [b]})).unwrap();
    let other_index = u.app.session.active;
    let other_uid = u.app.session.ds().unwrap().uid;
    let other_model = u.app.session.ds().unwrap().doc.clone();
    let before_switch_revision = u.app.session.ds().unwrap().revision;
    let other_history = u.app.session.undo_depth();
    let other_selection = u.app.session.ds().unwrap().selection.clone();
    let other_dirty = u.app.session.ds().unwrap().is_dirty();
    let other_bytes = std::fs::read(&other).unwrap();
    assert!(other_dirty, "B has independent unsaved content");
    let owner_index = u.app.session.docs.iter().position(|d| d.uid == owner).unwrap();
    u.app.session.execute("doc.switch", &json!({"index": owner_index})).unwrap();
    // Every command bumps the outgoing document's revision, even a nonediting switch.
    let other_revision = u.app.session.docs.iter().find(|d| d.uid == other_uid).unwrap().revision;
    assert_eq!(other_revision, before_switch_revision + 1, "the setup switch advances only B's command revision");
    let asked = std::rc::Rc::new(std::cell::Cell::new(0));
    u.app.services = Box::new(SaveAsPicker { path: Some(copy.clone()), asked: asked.clone() });
    u.frame(vec![]);
    let (at, _) = field(&mut u, "X");
    click(&mut u, at);
    assert_eq!(u.ctx.memory(|m| m.focused()), Some(Id::unique("pos_x").with("te")));
    assert!(u.ctx.text_edit_focused());
    u.frame(vec![Event::Text("77".into())]);
    assert_eq!(u.ctx.data(|d| d.get_temp::<String>(Id::unique("pos_x").with("editing"))), Some("77".into()));
    assert_eq!(geom(&u, a).0, 10.0, "A's raw draft is not committed yet");
    assert_eq!(u.app.session.ds().unwrap().uid, owner, "the save begins with A presented");
    let (reply, rx) = std::sync::mpsc::channel();
    u.app.control_queue.push(crate::ControlRequest {
        roots: None,
        id: json!("same-pass-switch"),
        method: "engine.execute".into(),
        params: json!({"command": "doc.switch", "params": {"index": other_index}, "window": 0}),
        reply,
        state: Default::default(),
    });
    let (events, modifiers) = save_events(save_as);
    if discard {
        let mut events = events;
        events.insert(0, Event::ModifiersChanged(modifiers));
        u.frame_raw_with_discard(egui::RawInput { events, ..Default::default() });
    } else {
        u.frame_with(events, modifiers);
    }
    let reply = rx.try_recv().expect("real control::drain acknowledged doc.switch in this pass");
    assert!(reply.result.is_ok(), "{:?}", reply.result);
    let unchanged = |u: &Ui| {
        assert_eq!(u.app.session.ds().unwrap().uid, other_uid, "the real same-pass route presents B");
        assert_eq!(geom(u, b), (200.0, 40.0, 30.0, 30.0), "A's draft cannot enter B's field: save_as={save_as}, discard={discard}");
        assert!(std::sync::Arc::ptr_eq(&u.app.session.ds().unwrap().doc, &other_model), "B's model is untouched");
        assert_eq!(u.app.session.ds().unwrap().revision, other_revision);
        assert_eq!(u.app.session.undo_depth(), other_history, "B's undo/redo history is unchanged");
        assert_eq!(u.app.session.ds().unwrap().selection, other_selection);
        assert_eq!(u.app.session.ds().unwrap().is_dirty(), other_dirty);
        assert_eq!(std::fs::read(&other).unwrap(), other_bytes);
        assert_eq!(std::fs::read(&path).unwrap(), owner_bytes);
        assert_eq!(u.app.session.docs.iter().find(|d| d.uid == owner).unwrap().doc.world_bounds(a).unwrap().x0, 10.0);
        assert_eq!(asked.get(), 0, "the cancelled request never asks for a path");
        assert!(!copy.exists());
        assert!(u.app.ui.after_field.is_none(), "cancel before late fallback or queueing");
    };
    unchanged(&u);
    for _ in 0..3 {
        u.frame(vec![]);
        unchanged(&u);
    }
    // A cancelled draft is not a permanent veto: B accepts a later real field edit
    // and saves its own value through the same focused-field shortcut path.
    let (at, _) = field(&mut u, "X");
    click(&mut u, at);
    assert_eq!(u.ctx.memory(|m| m.focused()), Some(Id::unique("pos_x").with("te")));
    u.frame(vec![Event::Text("88".into())]);
    assert_eq!(geom(&u, b).0, 200.0, "fresh B text still waits for a normal commit");
    assert_eq!(u.ctx.data(|d| d.get_temp::<String>(Id::unique("pos_x").with("editing"))), Some("88".into()));
    u.frame_with(
        vec![
            Event::Key { key: Key::S, physical_key: Some(Key::S), pressed: true, repeat: false, modifiers },
            Event::Key { key: Key::S, physical_key: Some(Key::S), pressed: false, repeat: false, modifiers },
        ],
        modifiers,
    );
    assert_eq!(geom(&u, b).0, 88.0, "a fresh B field commits normally");
    assert!(u.app.ui.after_field.is_some());
    for _ in 0..3 {
        u.frame(vec![]);
    }
    crate::control_async::finish_saves(&mut u.app);
    assert_eq!(u.app.session.ds().unwrap().uid, other_uid);
    assert_eq!(saved_x(if save_as { &copy } else { &other }, b), 88.0, "a later valid save belongs to B");
    if save_as {
        assert_eq!(std::fs::read(&other).unwrap(), other_bytes);
    }
    assert_eq!(std::fs::read(&path).unwrap(), owner_bytes, "A stays unsaved");
    assert_eq!(asked.get(), usize::from(save_as));
    assert!(u.app.ui.after_field.is_none());
    std::fs::remove_dir_all(&dir).ok();
}

/// Replacing a painted value with its editor must preserve its baseline, including inside
/// the horizontal rows used by the sidebar.
#[test]
fn sidebar_field_text_stays_in_place_on_focus() {
    for numeric in [true, false] {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx, crate::theme::Tokens::light());
        let id = Id::unique("baseline_field");
        let draw = |events| {
            let mut out = ctx.run_ui(
                egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 200.0))), events, ..Default::default() },
                |ui| {
                    ui.horizontal(|ui| {
                        if numeric {
                            crate::widgets::number_field(ui, id, crate::widgets::Lead::None, Some(123.0), "", 100.0, 1.0);
                        } else {
                            crate::widgets::text_field(ui, id, "123", 100.0, "");
                        }
                    });
                },
            );
            out.textures_delta.clear();
            out
        };
        draw(vec![]);
        let before = draw(vec![]);
        let bounds = |out: &egui::FullOutput| painted_texts(&out.shapes).into_iter().find(|(text, _, _)| text == "123").expect("field text").2;
        let before = bounds(&before);
        let p = before.center();
        for pressed in [true, false] {
            draw(vec![
                Event::PointerMoved(p),
                Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE },
            ]);
        }
        assert!(ctx.memory(|m| m.has_focus(id.with("te"))), "editor is focused");
        let after = bounds(&draw(vec![]));
        assert!((before.center().y - after.center().y).abs() <= 0.5, "numeric={numeric}: before={before:?}, after={after:?}");
    }
}

/// The shared paint control shows the same precision as Fill and keeps the picker toggle.
#[test]
fn page_background_shows_fractional_opacity_like_fill_and_keeps_it_when_opening_the_picker() {
    let mut u = Ui::new(Session::new());
    u.ctx.enable_accesskit();
    u.app.run("page.setBackground", json!({"color": "#FF000080"}));
    u.frame(vec![]);
    assert_eq!(field(&mut u, "Opacity").1, "50.2%");
    let page = u.app.session.page().unwrap();
    let background = |u: &Ui| match u.app.session.doc().unwrap().node(page).unwrap().kind {
        figcraft_doc::NodeKind::Page { background, .. } => background,
        _ => panic!("the page"),
    };
    let original = background(&u);
    let steps = undo_steps(&u);
    let swatch = u.ctx.read_response(Id::unique("pagebg_swatch")).expect("shared page swatch").rect.center();
    click(&mut u, swatch);
    assert!(matches!(u.app.ui.picker, Some(crate::colorpicker::PickerTarget::PageBackground)));
    assert_eq!(undo_steps(&u), steps, "opening the picker does not edit the colour");
    assert_eq!(background(&u), original, "opening preserves the stored alpha");
    assert_eq!(field(&mut u, "Opacity").1, "50.2%");
    click(&mut u, swatch);
    assert!(u.app.ui.picker.is_none(), "the swatch toggles the picker closed");
    assert_eq!(background(&u), original, "closing preserves the stored alpha");
    assert_eq!(field(&mut u, "Opacity").1, "50.2%");
    assert_eq!(undo_steps(&u), steps, "neither toggle creates an edit");
}

/// The Prototype settings' Background row is the shared paint control: its swatch toggles the
/// colour picker on the prototype background, and its opacity field keeps the colour's alpha.
#[test]
fn prototype_background_swatch_opens_the_picker_and_shows_its_opacity() {
    let mut u = Ui::new(Session::new());
    u.ctx.enable_accesskit();
    u.app.run("proto.settings", json!({"background": "#00FF0080"}));
    u.app.ui.right_tab = crate::state::RightTab::Prototype;
    u.frame(vec![]);
    assert_eq!(field(&mut u, "Opacity").1, "50.2%");
    let page = u.app.session.page().unwrap();
    let background = |u: &Ui| match &u.app.session.doc().unwrap().node(page).unwrap().kind {
        figcraft_doc::NodeKind::Page { prototype, .. } => prototype.background,
        _ => panic!("the page"),
    };
    let original = background(&u);
    let steps = undo_steps(&u);
    let swatch = u.ctx.read_response(Id::unique("proto_bg_swatch")).expect("shared prototype background swatch").rect.center();
    click(&mut u, swatch);
    assert!(matches!(u.app.ui.picker, Some(crate::colorpicker::PickerTarget::PrototypeBackground)));
    assert_eq!(background(&u), original, "opening the picker does not edit the colour");
    click(&mut u, swatch);
    assert!(u.app.ui.picker.is_none(), "the swatch toggles the picker closed");
    assert_eq!(undo_steps(&u), steps, "neither toggle creates an edit");
    // The hex field is named for what it edits.
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let named = nodes.iter().find(|(_, n)| n.label() == Some("Background color (hex)")).expect("the hex field's name");
    assert_eq!(named.1.value(), Some("00FF00"), "it reads the colour");
    // A typed colour without alpha keeps the opacity.
    let hex = u.ctx.read_response(Id::unique("proto_bg").with(egui::ViewportId::ROOT).with("click")).expect("the hex field").rect.center();
    click(&mut u, hex);
    // The editor that takes the keyboard has the same name.
    let update = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    let focused = update.nodes.iter().find(|(id, _)| *id == update.focus).expect("the focused node");
    assert_eq!(focused.1.label(), Some("Background color (hex)"));
    u.frame(vec![Event::Text("336699".into())]);
    key(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!(background(&u).to_css_hex(), "#33669980");
    assert_eq!(undo_steps(&u), steps + 1, "a typed colour is one undo step");
    // The opacity field changes only the alpha.
    type_into(&mut u, "Opacity", "25", Key::Enter);
    let c = background(&u);
    assert!(c.a < original.a, "{c:?}");
    assert_eq!(c.to_hex(), "336699");
    assert_eq!(undo_steps(&u), steps + 2);

    let edge = lead(&u, Id::unique("proto_bg_a").with(egui::ViewportId::ROOT));
    drag(&mut u, edge, 30.0, Modifiers::NONE);
    let scrubbed = background(&u);
    assert!(scrubbed.a > c.a);
    assert_eq!(scrubbed.to_hex(), c.to_hex());
    assert_eq!(undo_steps(&u), steps + 3, "releasing the scrub commits one step");
    u.app.run("edit.undo", json!({}));
    assert_eq!(background(&u), c);
}

/// A background opacity scrub cut off by Shift+E (the row gone before it is let go) is one undo
/// step of its own: the edit after it doesn't join it.
#[test]
fn a_prototype_background_scrub_ends_when_its_panel_goes_away() {
    let mut u = Ui::new(Session::new());
    u.app.ui.right_tab = crate::state::RightTab::Prototype;
    u.frame(vec![]);
    let page = u.app.session.page().unwrap();
    let settings = |u: &Ui| match &u.app.session.doc().unwrap().node(page).unwrap().kind {
        figcraft_doc::NodeKind::Page { prototype, .. } => prototype.clone(),
        _ => panic!("the page"),
    };
    let before = settings(&u);
    let steps = undo_steps(&u);
    let from = lead(&u, Id::unique("proto_bg_a").with(egui::ViewportId::ROOT));
    let m = Modifiers::NONE;
    u.frame_with(
        vec![Event::PointerMoved(from), Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: m }],
        m,
    );
    for k in 1..=10 {
        u.frame_with(vec![Event::PointerMoved(pos2(from.x - 5.0 * k as f32, from.y))], m);
    }
    assert!(settings(&u).background.a < before.background.a, "the scrub is live");
    assert!(u.app.session.ds().unwrap().interaction.is_some(), "held open while scrubbing");
    key(&mut u, Key::E, Modifiers::SHIFT);
    assert_eq!(u.app.ui.right_tab, crate::state::RightTab::Design);
    assert!(u.app.session.ds().unwrap().interaction.is_none(), "the scrub ended with its row");
    let to = pos2(from.x - 50.0, from.y);
    u.frame_with(vec![Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: m }], m);
    u.frame(vec![]);
    let scrubbed = settings(&u).background;
    u.app.run("proto.settings", json!({"responsive": !before.responsive}));
    assert_eq!(undo_steps(&u), steps + 2, "the scrub and the next edit are separate steps");
    u.app.run("edit.undo", json!({}));
    assert_eq!((settings(&u).responsive, settings(&u).background), (before.responsive, scrubbed), "undo takes back the later edit alone");
    u.app.run("edit.undo", json!({}));
    assert_eq!(settings(&u).background, before.background);
}

/// A background opacity scrub cut off by switching to another open file ends in the file it began
/// in, as one undo step of its own; the rest of the drag doesn't change the other file.
#[test]
fn a_prototype_background_scrub_ends_in_its_own_file_on_a_tab_switch() {
    let mut s = Session::new();
    s.execute("file.new", &json!({"name": "Other"})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::state::RightTab::Prototype;
    u.frame(vec![]);
    let settings = |u: &Ui, index: usize| {
        let ds = &u.app.session.docs[index];
        let page = ds.page;
        match &ds.doc.node(page).unwrap().kind {
            figcraft_doc::NodeKind::Page { prototype, .. } => prototype.clone(),
            _ => panic!("the page"),
        }
    };
    let (owner, other) = (u.app.session.active, 1 - u.app.session.active);
    let (before, other_before) = (settings(&u, owner), settings(&u, other));
    let steps = |u: &Ui, index: usize| u.app.session.docs[index].history.undo.len();
    let (owner_steps, other_steps) = (steps(&u, owner), steps(&u, other));
    let from = lead(&u, Id::unique("proto_bg_a").with(egui::ViewportId::ROOT));
    let m = Modifiers::NONE;
    let press = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: m };
    u.frame_with(vec![Event::PointerMoved(from), press(from, true)], m);
    for k in 1..=10 {
        u.frame_with(vec![Event::PointerMoved(pos2(from.x - 5.0 * k as f32, from.y))], m);
    }
    assert!(settings(&u, owner).background.a < before.background.a, "the scrub is live");
    u.app.run("doc.nextTab", json!({}));
    assert_eq!(u.app.session.active, other);
    u.frame_with(vec![Event::PointerMoved(pos2(from.x - 60.0, from.y))], m);
    assert!(u.app.session.docs[owner].interaction.is_none(), "the scrub ended in its own file");
    for k in 1..=5 {
        u.frame_with(vec![Event::PointerMoved(pos2(from.x - 60.0 - 5.0 * k as f32, from.y))], m);
    }
    u.frame_with(vec![press(pos2(from.x - 85.0, from.y), false)], m);
    u.frame(vec![]);
    assert_eq!(settings(&u, other), other_before, "the rest of the drag leaves the other file alone");
    assert_eq!(steps(&u, other), other_steps);
    u.app.run("doc.nextTab", json!({}));
    assert_eq!(u.app.session.active, owner);
    u.frame(vec![]);
    let scrubbed = settings(&u, owner).background;
    u.app.run("proto.settings", json!({"responsive": !before.responsive}));
    assert_eq!(steps(&u, owner), owner_steps + 2, "the scrub and the next edit are separate steps");
    u.app.run("edit.undo", json!({}));
    assert_eq!((settings(&u, owner).responsive, settings(&u, owner).background), (before.responsive, scrubbed));
}

/// A background opacity scrub cut off by going to the next page ends on its own page, as an undo
/// step of that page; the rest of the drag doesn't change the next page's background.
#[test]
fn a_prototype_background_scrub_ends_on_its_own_page_on_a_page_switch() {
    let mut s = Session::new();
    let first = s.page().unwrap();
    let second = NodeId(s.execute("page.add", &json!({})).unwrap()["id"].as_u64().unwrap());
    s.execute("page.select", &json!({"id": first})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::state::RightTab::Prototype;
    u.frame(vec![]);
    let background = |u: &Ui, page: NodeId| match &u.app.session.doc().unwrap().node(page).unwrap().kind {
        figcraft_doc::NodeKind::Page { prototype, .. } => prototype.background,
        _ => panic!("the page"),
    };
    let (before, second_before) = (background(&u, first), background(&u, second));
    let steps = undo_steps(&u);
    let from = lead(&u, Id::unique("proto_bg_a").with(egui::ViewportId::ROOT));
    let m = Modifiers::NONE;
    let press = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: m };
    u.frame_with(vec![Event::PointerMoved(from), press(from, true)], m);
    for k in 1..=10 {
        u.frame_with(vec![Event::PointerMoved(pos2(from.x - 5.0 * k as f32, from.y))], m);
    }
    let scrubbed = background(&u, first);
    assert!(scrubbed.a < before.a, "the scrub is live");
    key(&mut u, Key::PageDown, m);
    assert_eq!(u.app.session.page().unwrap(), second);
    assert!(u.app.session.ds().unwrap().interaction.is_none(), "the scrub ended with its page");
    for k in 1..=5 {
        u.frame_with(vec![Event::PointerMoved(pos2(from.x - 50.0 - 5.0 * k as f32, from.y))], m);
    }
    u.frame_with(vec![press(pos2(from.x - 75.0, from.y), false)], m);
    u.frame(vec![]);
    assert_eq!(background(&u, second), second_before, "the rest of the drag leaves the next page alone");
    assert_eq!(background(&u, first), scrubbed);
    let history = &u.app.session.ds().unwrap().history.undo;
    assert_eq!(history.len(), steps + 1, "one step for the scrub");
    assert_eq!(history.last().map(|entry| entry.page), Some(first), "filed under the page it was made on");
}

/// A prototype background drag held in `u` (`picker`: in the colour picker's square, else the
/// Background row's opacity scrub), pressed and moved left: where it started.
fn hold_background_drag(u: &mut Ui, picker: bool) -> Pos2 {
    hold_background_drag_by(u, picker, -5.0)
}

/// [`hold_background_drag`], each of its moves `dx` across.
fn hold_background_drag_by(u: &mut Ui, picker: bool, dx: f32) -> Pos2 {
    let from = if picker {
        u.app.open_picker(crate::colorpicker::PickerTarget::PrototypeBackground, None);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        u.ctx.read_response(Id::unique("cp_sv")).expect("the picker's square").rect.center()
    } else {
        u.app.ui.right_tab = crate::state::RightTab::Prototype;
        u.frame(vec![]);
        lead(u, Id::unique("proto_bg_a").with(egui::ViewportId::ROOT))
    };
    let m = Modifiers::NONE;
    u.frame_with(
        vec![Event::PointerMoved(from), Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: m }],
        m,
    );
    for k in 1..=10 {
        u.frame_with(vec![Event::PointerMoved(pos2(from.x + dx * k as f32, from.y))], m);
    }
    from
}

/// Send `method` with `params` down the control channel and draw the frame that runs it, the
/// pointer (still held) moved to `to`: the reply.
fn control_mid_drag(u: &mut Ui, method: &str, params: serde_json::Value, to: Pos2) -> Result<serde_json::Value, String> {
    let (reply, rx) = std::sync::mpsc::channel();
    u.app.control_queue.push(crate::ControlRequest {
        roots: None,
        id: json!("mid-drag"),
        method: method.into(),
        params,
        reply,
        state: Default::default(),
    });
    u.frame_with(vec![Event::PointerMoved(to)], Modifiers::NONE);
    rx.try_recv().expect("the control channel answered in that frame").result
}

/// Move the held pointer further left from `from` and let go.
fn finish_background_drag(u: &mut Ui, from: Pos2) {
    let m = Modifiers::NONE;
    for k in 1..=5 {
        u.frame_with(vec![Event::PointerMoved(pos2(from.x - 55.0 - 5.0 * k as f32, from.y))], m);
    }
    let to = pos2(from.x - 80.0, from.y);
    u.frame_with(vec![Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: m }], m);
    u.frame(vec![]);
}

/// An edit from automation or a menu request that arrives during a prototype background drag
/// (the opacity scrub or the picker) doesn't join its undo step: the drag ends first, the rest of
/// it changes nothing, and each undoes on its own.
#[test]
fn an_outside_edit_mid_background_drag_is_its_own_undo_step() {
    // A new page (which goes to it) and a new layer on the page shown.
    let routes = [
        ("engine.execute", json!({"command": "page.add", "params": {}, "window": 0})),
        ("ui.menu.invoke", json!({"id": "page.add", "window": 0})),
        ("engine.execute", json!({"command": "shape.rectangle", "params": {"x": 0, "y": 0, "width": 10, "height": 10}, "window": 0})),
        ("engine.execute", json!({"command": "command.batch", "params": {"commands": [{"command": "page.add", "params": {}}]}, "window": 0})),
    ];
    for picker in [false, true] {
        for (method, params) in &routes {
            let mut u = Ui::new(Session::new());
            u.app.run("proto.settings", json!({"background": "#336699"}));
            let page = u.app.session.page().unwrap();
            let background = |u: &Ui| match &u.app.session.doc().unwrap().node(page).unwrap().kind {
                figcraft_doc::NodeKind::Page { prototype, .. } => prototype.background,
                _ => panic!("the page"),
            };
            let nodes = |u: &Ui| u.app.session.doc().unwrap().nodes().count();
            let (before, nodes_before, steps) = (background(&u), nodes(&u), undo_steps(&u));
            let from = hold_background_drag(&mut u, picker);
            let held = background(&u);
            assert_ne!(held, before, "the drag is live (picker: {picker})");
            let reply = control_mid_drag(&mut u, method, params.clone(), pos2(from.x - 55.0, from.y));
            assert!(reply.is_ok(), "{method}: {reply:?}");
            finish_background_drag(&mut u, from);
            let why = format!("picker: {picker}, {method} {params}");
            assert_eq!(background(&u), held, "the rest of the drag changes nothing ({why})");
            assert!(nodes(&u) > nodes_before, "{why}");
            assert_eq!(undo_steps(&u), steps + 2, "the drag and the edit are separate steps ({why})");
            u.app.run("edit.undo", json!({}));
            assert_eq!((nodes(&u), background(&u)), (nodes_before, held), "undo takes back the edit alone ({why})");
            u.app.run("edit.undo", json!({}));
            assert_eq!(background(&u), before, "{why}");
        }
    }
}

/// The prototype background of the page `u` shows.
fn shown_background(u: &Ui) -> figcraft_color::Color {
    let doc = u.app.session.doc().unwrap();
    match &doc.node(u.app.session.page().unwrap()).unwrap().kind {
        figcraft_doc::NodeKind::Page { prototype, .. } => prototype.background,
        _ => panic!("the page"),
    }
}

/// A read from automation, or a batch that fails and changes nothing, during a prototype
/// background drag leaves the drag going: it still changes the colour, as one undo step.
#[test]
fn a_read_or_failed_batch_mid_background_drag_leaves_it_going() {
    let failed = json!({"command": "command.batch", "params": {"commands": [{"command": "page.add", "params": {}}, {"command": "no.such", "params": {}}]}, "window": 0});
    for picker in [false, true] {
        for read in [true, false] {
            let mut u = Ui::new(Session::new());
            u.app.run("proto.settings", json!({"background": "#336699"}));
            let (before, steps, nodes) = (shown_background(&u), undo_steps(&u), u.app.session.doc().unwrap().nodes().count());
            let from = hold_background_drag(&mut u, picker);
            let held = shown_background(&u);
            let why = format!("picker: {picker}, read: {read}");
            let params = if read { json!({"command": "proto.settings", "params": {}, "window": 0}) } else { failed.clone() };
            let reply = control_mid_drag(&mut u, "engine.execute", params, pos2(from.x - 55.0, from.y));
            if read {
                assert_eq!(reply.expect("the settings")["background"], json!(held.to_css_hex()), "the read sees the live colour ({why})");
            } else {
                assert!(reply.is_err(), "{why}");
            }
            finish_background_drag(&mut u, from);
            assert_ne!(shown_background(&u), held, "the drag goes on ({why})");
            assert_eq!(u.app.session.doc().unwrap().nodes().count(), nodes, "{why}");
            assert_eq!(undo_steps(&u), steps + 1, "as one undo step ({why})");
            u.app.run("edit.undo", json!({}));
            assert_eq!(shown_background(&u), before, "{why}");
        }
    }
}

/// Undo from automation during a prototype background drag takes back the drag, not the edit
/// before it, and the rest of the drag changes nothing.
#[test]
fn an_outside_undo_mid_background_drag_takes_back_the_drag() {
    for picker in [false, true] {
        let mut u = Ui::new(Session::new());
        u.app.run("proto.settings", json!({"background": "#336699"}));
        let rect = u.app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"].as_u64().unwrap();
        // With nothing selected, the Prototype tab shows the page's settings.
        u.app.run("select.none", json!({}));
        let before = shown_background(&u);
        let from = hold_background_drag(&mut u, picker);
        let reply =
            control_mid_drag(&mut u, "engine.execute", json!({"command": "edit.undo", "params": {}, "window": 0}), pos2(from.x - 55.0, from.y));
        assert!(reply.is_ok(), "{reply:?}");
        finish_background_drag(&mut u, from);
        assert_eq!(shown_background(&u), before, "undo took back the drag and the rest changed nothing (picker: {picker})");
        assert!(u.app.session.doc().unwrap().node(NodeId(rect)).is_some(), "the rectangle stays (picker: {picker})");
    }
}

/// Cmd/Ctrl+Z pressed during a prototype background drag takes back the drag, not the edit before
/// it, and the rest of the drag changes nothing.
#[test]
fn the_undo_key_mid_background_drag_takes_back_the_drag() {
    for picker in [false, true] {
        let mut u = Ui::new(Session::new());
        u.app.run("proto.settings", json!({"background": "#336699"}));
        let rect = u.app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"].as_u64().unwrap();
        u.app.run("select.none", json!({}));
        let before = shown_background(&u);
        let from = hold_background_drag(&mut u, picker);
        assert_ne!(shown_background(&u), before, "the drag is live (picker: {picker})");
        let m = Modifiers::COMMAND;
        let z = |pressed| Event::Key { key: Key::Z, physical_key: Some(Key::Z), pressed, repeat: false, modifiers: m };
        u.frame_with(vec![z(true), z(false)], m);
        u.frame(vec![]);
        finish_background_drag(&mut u, from);
        assert_eq!(shown_background(&u), before, "undo took back the drag and the rest changed nothing (picker: {picker})");
        assert!(u.app.session.doc().unwrap().node(NodeId(rect)).is_some(), "the rectangle stays (picker: {picker})");
    }
}

/// Cmd/Ctrl+V during a prototype background drag: the paste is an undo step of its own after the
/// drag's, and the rest of the drag changes nothing.
#[test]
fn the_paste_key_mid_background_drag_is_its_own_undo_step() {
    let mut u = Ui::new(Session::new());
    u.app.run("proto.settings", json!({"background": "#336699"}));
    u.app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    u.app.run("edit.copy", json!({}));
    u.app.run("select.none", json!({}));
    let (before, nodes) = (shown_background(&u), u.app.session.doc().unwrap().nodes().count());
    let from = hold_background_drag(&mut u, false);
    let held = shown_background(&u);
    assert_ne!(held, before, "the drag is live");
    let m = Modifiers::COMMAND;
    let v = |pressed| Event::Key { key: Key::V, physical_key: Some(Key::V), pressed, repeat: false, modifiers: m };
    u.frame_with(vec![v(true), v(false)], m);
    u.frame(vec![]);
    finish_background_drag(&mut u, from);
    let count = |u: &Ui| u.app.session.doc().unwrap().nodes().count();
    assert!(count(&u) > nodes, "pasted");
    assert_eq!(shown_background(&u), held, "the rest of the drag changed nothing");
    u.app.run("edit.undo", json!({"scope": "file"}));
    assert_eq!((count(&u), shown_background(&u)), (nodes, held), "undo takes back the paste alone");
    u.app.run("edit.undo", json!({"scope": "file"}));
    assert_eq!(shown_background(&u), before, "then the drag");
}

#[test]
fn background_field_drafts_survive_another_windows_repaint() {
    let mut u = Ui::new(Session::new());
    u.app.ui.right_tab = crate::state::RightTab::Prototype;
    u.ctx.set_embed_viewports(false);
    let first = u.app.session.active;
    let win = crate::windows::open(&mut u.app, &u.ctx, None, None, None).unwrap();
    u.app.run("doc.switch", json!({"index": first})).unwrap();
    u.frame(vec![]);
    for (id, part, text, expected) in [("proto_bg", "click", "336699", "#336699"), ("proto_bg_a", "field", "20", "#33669933")] {
        let at = u.ctx.read_response(Id::unique(id).with(egui::ViewportId::ROOT).with(part)).unwrap().rect.center();
        click(&mut u, at);
        u.frame(vec![Event::Text(text.into())]);
        crate::plugin_panel_tests::draw_window(&mut u, win);
        key(&mut u, Key::Enter, Modifiers::NONE);
        assert_eq!(shown_background(&u).to_css_hex(), expected);
    }
}

#[test]
fn background_opacity_draft_is_discarded_on_page_switch() {
    let mut s = Session::new();
    let first = s.page().unwrap();
    let second = id(s.execute("page.add", &json!({})).unwrap());
    s.execute("page.select", &json!({"id": first})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::state::RightTab::Prototype;
    u.frame(vec![]);
    let before = shown_background(&u);
    let at = u.ctx.read_response(Id::unique("proto_bg_a").with(egui::ViewportId::ROOT).with("field")).unwrap().rect.center();
    click(&mut u, at);
    u.frame(vec![Event::Text("25".into())]);
    u.app.run("page.select", json!({"id": second})).unwrap();
    assert_eq!(shown_background(&u), before);
    let steps = undo_steps(&u);
    key(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!((shown_background(&u), undo_steps(&u)), (before, steps));
    u.app.run("page.select", json!({"id": first})).unwrap();
    assert_eq!(shown_background(&u), before);
}

#[test]
fn hidden_window_request_has_its_own_undo_step_during_a_background_scrub() {
    let mut u = Ui::new(Session::new());
    u.app.ui.right_tab = crate::state::RightTab::Prototype;
    u.ctx.set_embed_viewports(false);
    let win = crate::windows::open(&mut u.app, &u.ctx, None, None, None).unwrap();
    let vp = crate::windows::viewport(win);
    let before = u.app.session.ds().unwrap().doc.clone();
    let mut frame = |events| {
        let mut raw =
            egui::RawInput { viewport_id: vp, screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, u.screen)), events, ..Default::default() };
        raw.viewports.insert(vp, Default::default());
        let mut at = Pos2::ZERO;
        let mut output = u.ctx.run_ui(raw, |ui| {
            crate::windows::draw(&mut u.app, win, ui);
            at = ui.ctx().read_response(Id::unique("proto_bg_a").with(vp).with("lead")).unwrap().rect.center();
        });
        output.textures_delta.clear();
        at
    };
    let from = frame(vec![]);
    frame(vec![Event::PointerMoved(from)]);
    frame(vec![Event::PointerButton { pos: from, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
    for k in 1..=10 {
        frame(vec![Event::PointerMoved(pos2(from.x - 5.0 * k as f32, from.y))]);
    }
    let (held, steps) = crate::windows::as_window(&mut u.app, win, |app| {
        assert!(app.session.ds().unwrap().interaction.is_some());
        (app.session.ds().unwrap().doc.clone(), app.session.undo_depth().0)
    })
    .unwrap();
    let (reply, rx) = std::sync::mpsc::channel();
    u.app.control_queue.push(crate::ControlRequest {
        roots: None,
        id: json!("background"),
        method: "engine.execute".into(),
        params: json!({"command": "shape.rectangle", "params": {"x": 0, "y": 0, "width": 10, "height": 10}, "window": win}),
        reply,
        state: Default::default(),
    });
    let raw = egui::RawInput::default();
    let _ = u.ctx.run_logic(&raw, |ctx| crate::control::background(&mut u.app, ctx));
    u.advance_clock(crate::control::NOT_DRAWING_AFTER + 0.05);
    let _ = u.ctx.run_logic(&raw, |ctx| crate::control::background(&mut u.app, ctx));
    let rect = id(rx.try_recv().expect("answered without a detached window frame").result.unwrap());
    crate::windows::as_window(&mut u.app, win, |app| {
        assert_eq!(app.session.undo_depth().0, steps + 2);
        assert!(app.session.doc().unwrap().node(rect).is_some());
        assert!(app.session.undo().unwrap());
        assert_eq!(app.session.ds().unwrap().doc, held);
        assert!(app.session.undo().unwrap());
        assert_eq!(app.session.ds().unwrap().doc, before);
    })
    .unwrap();
}

/// A hex typed into the Background row and not committed doesn't follow a switch to another file:
/// Enter there leaves that file's colour and undo history alone.
#[test]
fn a_background_hex_draft_stays_with_its_file() {
    let mut s = Session::new();
    s.execute("proto.settings", &json!({"background": "#336699"})).unwrap();
    s.execute("file.new", &json!({"name": "Other"})).unwrap();
    s.execute("proto.settings", &json!({"background": "#AA5500"})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::state::RightTab::Prototype;
    u.frame(vec![]);
    let hex = u.ctx.read_response(Id::unique("proto_bg").with(egui::ViewportId::ROOT).with("click")).expect("the hex field").rect.center();
    click(&mut u, hex);
    u.frame(vec![Event::Text("112233".into())]);
    let (before, steps) = (shown_background(&u), undo_steps(&u));
    u.app.run("doc.nextTab", json!({}));
    u.frame(vec![]);
    let (other, other_steps) = (shown_background(&u), undo_steps(&u));
    key(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!((shown_background(&u), undo_steps(&u)), (other, other_steps), "the other file is untouched");
    u.app.run("doc.nextTab", json!({}));
    u.frame(vec![]);
    assert_eq!((shown_background(&u), undo_steps(&u)), (before, steps), "the draft went uncommitted");
}

/// In a live file, an agent shows a version during the person's background drag, goes back and
/// makes a layer: the drag, sent when the preview ends, stays the person's, and Undo answer takes
/// back the layer alone.
#[test]
fn undo_answer_leaves_a_live_drag_sent_after_a_version_preview() {
    use crate::chat::Entry;
    let (mut h, _) = crate::live_tests::Harness::new();
    h.joined();
    h.sync();
    let mut u = Ui::new(Session::new());
    std::mem::swap(&mut u.app, &mut h.app);
    u.frame(vec![]);
    u.app.session.execute("file.saveVersion", &json!({"name": "Before"})).unwrap();
    let nodes = u.app.session.doc().unwrap().nodes().count();
    let from = hold_background_drag(&mut u, false);
    let held = shown_background(&u);
    u.app.chat.begin_turn(&u.app.session);
    let at = pos2(from.x - 50.0, from.y);
    let calls = [
        ("version.preview", json!({"index": 0})),
        ("version.exitPreview", json!({})),
        ("shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})),
    ];
    for (command, params) in calls {
        let call = json!({"command": command, "params": params, "window": 0, "agent": figcraft_agent::AGENT_NAME});
        assert!(control_mid_drag(&mut u, "engine.execute", call, at).is_ok(), "{command}");
    }
    u.frame_with(
        vec![Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }],
        Modifiers::NONE,
    );
    u.app.chat.apply(figcraft_agent::ChatEvent::Done { stopped: false });
    u.app.chat.finish_turn(&u.app.session);
    let i = u.app.chat.entries.iter().position(|e| matches!(e, Entry::Changes { .. })).expect("the answer's changes");
    let Entry::Changes { steps, .. } = u.app.chat.entries[i] else { panic!("a changes line") };
    assert!(u.app.chat.can_undo(i), "Undo answer is offered");
    assert_eq!(steps, 1, "the agent's layer alone");
    u.app.run("edit.undo", json!({"scope": "file"}));
    assert_eq!((u.app.session.doc().unwrap().nodes().count(), shown_background(&u)), (nodes, held));
}

/// An agent's edit that arrives during a prototype background drag the person began before the
/// turn: Undo answer takes back the agent's edit alone, and the person's colour stays.
#[test]
fn undo_answer_leaves_a_background_drag_held_through_the_turn() {
    use crate::chat::Entry;
    let mut u = Ui::new(Session::new());
    u.app.run("proto.settings", json!({"background": "#336699"}));
    let nodes = u.app.session.doc().unwrap().nodes().count();
    let from = hold_background_drag(&mut u, false);
    let held = shown_background(&u);
    u.app.chat.begin_turn(&u.app.session);
    let params = json!({"command": "shape.rectangle", "params": {"x": 0, "y": 0, "width": 10, "height": 10}, "window": 0, "agent": figcraft_agent::AGENT_NAME});
    // The pointer stays where it was, so the file is as the turn found it until the agent's edit.
    let at = pos2(from.x - 50.0, from.y);
    assert!(control_mid_drag(&mut u, "engine.execute", params, at).is_ok());
    u.frame_with(
        vec![Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }],
        Modifiers::NONE,
    );
    u.app.chat.apply(figcraft_agent::ChatEvent::Done { stopped: false });
    u.app.chat.finish_turn(&u.app.session);
    let i = u.app.chat.entries.iter().position(|e| matches!(e, Entry::Changes { .. })).expect("the answer's changes");
    let Entry::Changes { steps, .. } = u.app.chat.entries[i] else { panic!("a changes line") };
    assert!(u.app.chat.can_undo(i), "Undo answer is offered");
    assert_eq!(steps, 1, "the agent's edit alone");
    for _ in 0..steps {
        u.app.run("edit.undo", json!({"scope": "file"}));
    }
    assert_eq!((u.app.session.doc().unwrap().nodes().count(), shown_background(&u)), (nodes, held));
}

/// In a live file, an opacity drag that changes nothing (right from 100%) during an agent's edit
/// sends no step of its own: the agent's edit is still its answer's, and Undo answer takes it back.
#[test]
fn undo_answer_counts_an_agents_edit_beside_a_live_drag_that_changes_nothing() {
    use crate::chat::Entry;
    let (mut h, _) = crate::live_tests::Harness::new();
    h.joined();
    h.sync();
    let mut u = Ui::new(Session::new());
    std::mem::swap(&mut u.app, &mut h.app);
    u.frame(vec![]);
    let uid = u.app.session.ds().unwrap().uid;
    assert!(u.app.session.live_doc(uid), "the file in front is live");
    let (nodes, before) = (u.app.session.doc().unwrap().nodes().count(), shown_background(&u));
    let from = hold_background_drag_by(&mut u, false, 5.0);
    assert_eq!(shown_background(&u), before, "the drag changed nothing");
    assert!(u.app.session.ds().unwrap().interaction.is_some(), "but is held");
    u.app.chat.begin_turn(&u.app.session);
    let params = json!({"command": "shape.rectangle", "params": {"x": 0, "y": 0, "width": 10, "height": 10}, "window": 0, "agent": figcraft_agent::AGENT_NAME});
    let at = pos2(from.x + 50.0, from.y);
    assert!(control_mid_drag(&mut u, "engine.execute", params, at).is_ok());
    u.frame_with(
        vec![Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }],
        Modifiers::NONE,
    );
    u.app.chat.apply(figcraft_agent::ChatEvent::Done { stopped: false });
    u.app.chat.finish_turn(&u.app.session);
    let i = u.app.chat.entries.iter().position(|e| matches!(e, Entry::Changes { .. })).expect("the answer's changes");
    let Entry::Changes { steps, .. } = u.app.chat.entries[i] else { panic!("a changes line") };
    assert!(u.app.chat.can_undo(i), "Undo answer is offered");
    assert_eq!(steps, 1, "the agent's edit");
    u.app.run("edit.undo", json!({"scope": "file"}));
    assert_eq!((u.app.session.doc().unwrap().nodes().count(), shown_background(&u)), (nodes, before));
}

/// The picker's Hex field: a colour typed without alpha keeps the opacity, one with `FF` is opaque.
#[test]
fn the_picker_hex_field_keeps_opacity_unless_alpha_is_typed() {
    let mut u = Ui::new(Session::new());
    u.app.run("proto.settings", json!({"background": "#33669980"}));
    u.ctx.data_mut(|d| d.insert_temp(Id::unique("cp_model"), 0usize));
    u.app.open_picker(crate::colorpicker::PickerTarget::PrototypeBackground, None);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let page = u.app.session.page().unwrap();
    let background = |u: &Ui| match &u.app.session.doc().unwrap().node(page).unwrap().kind {
        figcraft_doc::NodeKind::Page { prototype, .. } => prototype.background.to_css_hex(),
        _ => panic!("the page"),
    };
    for (typed, want) in [("112233", "#11223380"), ("112233FF", "#112233")] {
        let hex = u.ctx.read_response(Id::unique("cp_hex").with("click")).expect("the Hex field").rect.center();
        click(&mut u, hex);
        u.frame(vec![Event::Text(typed.into())]);
        key(&mut u, Key::Enter, Modifiers::NONE);
        assert_eq!(background(&u), want, "typed {typed}");
    }
}

/// The shared page colour row uses the sidebar's width without hiding either field.
#[test]
fn page_background_colour_and_opacity_fit_a_resized_sidebar() {
    // Find the whole galley, rather than its already-clipped bounding box.
    fn hex_text(shape: &egui::Shape) -> Option<&egui::epaint::TextShape> {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().find_map(hex_text),
            egui::Shape::Text(text) if text.galley.text() == "123ABC" => Some(text),
            _ => None,
        }
    }
    let mut widths = Vec::new();
    for width in [240.0, 500.0] {
        let mut session = Session::new();
        session.prefs.panel_widths.1 = width;
        session.execute("page.setBackground", &json!({"color": "#123ABC80"})).unwrap();
        let mut u = Ui::new(session);
        let mut previous = None;
        let mut settled = None;
        // Stop at stable geometry, with a bound so a layout regression cannot hang the test.
        for _ in 0..16 {
            let out = u.frame_output(vec![]);
            let hex = u.ctx.read_response(Id::unique("pagebg").with("click")).unwrap().rect;
            let alpha = u.ctx.read_response(Id::unique("pagebg_a").with("field")).unwrap().rect;
            let panel = u.app.ui.right_panel_rect.unwrap();
            if previous == Some((hex, alpha, panel)) {
                settled = Some((out, hex, alpha, panel));
                break;
            }
            previous = Some((hex, alpha, panel));
        }
        let (out, hex, alpha, panel) = settled.expect("the page row settles");
        assert!(hex.left() >= u.app.canvas.rect.right(), "the colour stays in the sidebar");
        assert!(hex.right() < alpha.left(), "the colour and opacity never overlap");
        // Half a point permits device-pixel rounding, not an arbitrary gap from the panel edge.
        assert!((alpha.right() - (panel.right() - crate::widgets::PAD_RIGHT)).abs() <= 0.5, "opacity stays at the right edge");
        assert!((hex.center().y - alpha.center().y).abs() <= 0.5, "both fields stay on the same row");
        let (text, clip) = out.shapes.iter().find_map(|s| hex_text(&s.shape).map(|text| (text, s.clip_rect))).expect("the HEX text");
        assert!(!text.galley.elided, "the whole HEX value fits at {width} pt");
        assert!(hex.expand(0.5).contains_rect(text.visual_bounding_rect()), "the HEX text fits its field");
        assert!(clip.expand(0.5).contains_rect(text.visual_bounding_rect()), "the HEX text is not clipped");
        widths.push(hex.width());
    }
    assert!(widths[1] > widths[0], "a wider sidebar gives the colour field more room");
}

/// The Page section's opacity field edits the page background's alpha (#1748; it was a label),
/// one undo step per commit, and the hex field keeps that opacity unless the typed colour
/// carries its own.
#[test]
fn the_page_background_opacity_field_sets_the_page_colour_alpha() {
    let mut u = Ui::new(Session::new());
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let page_bg = |u: &Ui| {
        let page = u.app.session.page().unwrap();
        match &u.app.session.doc().unwrap().node(page).unwrap().kind {
            figcraft_doc::NodeKind::Page { background, .. } => *background,
            _ => panic!("the page"),
        }
    };
    // Within an 8-bit step: the colour travels as RRGGBBAA.
    let near = |a: f32, b: f32| (a - b).abs() < 1.0 / 255.0;
    assert!(near(page_bg(&u).a, 1.0));
    let steps = undo_steps(&u);
    type_into(&mut u, "Opacity", "50", Key::Enter);
    assert!(near(page_bg(&u).a, 0.5), "{:?}", page_bg(&u));
    assert_eq!(undo_steps(&u), steps + 1, "one undo step for the commit");
    // No label is drawn, so the field's leading strip scrubs it: half a percent a point, live, and one
    // undo step for the whole drag.
    let edge = lead(&u, Id::unique("pagebg_a"));
    drag(&mut u, edge, -50.0, Modifiers::NONE);
    assert!(near(page_bg(&u).a, 0.25), "{:?}", page_bg(&u));
    assert_eq!(undo_steps(&u), steps + 2, "one undo step for the whole scrub");
    u.app.run("edit.undo", json!({}));
    assert!(near(page_bg(&u).a, 0.5), "undo takes back the scrub alone");
    // The hex field keeps the opacity when the typed colour has none, and takes one it carries.
    let hex = |u: &mut Ui| u.ctx.read_response(Id::unique("pagebg").with("click")).expect("the hex field").rect.center();
    let at = hex(&mut u);
    click(&mut u, at);
    u.frame(vec![Event::Text("FF0000".into())]);
    key(&mut u, Key::Enter, Modifiers::NONE);
    let c = page_bg(&u);
    assert!(near(c.r, 1.0) && near(c.g, 0.0) && near(c.a, 0.5), "{c:?}");
    let at = hex(&mut u);
    click(&mut u, at);
    u.frame(vec![Event::Text("00FF0080".into())]);
    key(&mut u, Key::Enter, Modifiers::NONE);
    let c = page_bg(&u);
    assert!(near(c.g, 1.0) && near(c.a, 128.0 / 255.0), "{c:?}");
    // Eight digits asking for opaque set 100 %: an alpha of 1 in the text is not "no alpha".
    let at = hex(&mut u);
    click(&mut u, at);
    u.frame(vec![Event::Text("0000FFFF".into())]);
    key(&mut u, Key::Enter, Modifiers::NONE);
    let c = page_bg(&u);
    assert!(near(c.b, 1.0) && near(c.a, 1.0), "{c:?}");
    assert_eq!(undo_steps(&u), steps + 4);
    u.app.run("edit.undo", json!({}));
    assert!(near(page_bg(&u).g, 1.0) && near(page_bg(&u).a, 128.0 / 255.0), "undo takes back the last colour alone");
}

/// "You can also hover the input field itself and hold down the modifier key: Mac: ⌥ Option
/// Windows: Alt" to scrub it (Adjust alignment, rotation, position, and dimensions). Alt is what
/// makes the drag a scrub there, not the fine rate: a point moves half a step, as on the label. Without
/// Alt a drag on the field is no click, so it neither edits nor moves anything.
#[test]
fn alt_held_over_a_field_scrubs_it() {
    let (mut u, a, _) = setup();
    let (at, _) = field(&mut u, "X");
    let steps = undo_steps(&u);
    // Alt is held as the pointer arrives over the field, a frame before the press (the field takes
    // a drag only once it has seen Alt; egui assigns a press by the frame before it).
    let alt = Modifiers { alt: true, ..Modifiers::NONE };
    u.frame_with(vec![Event::PointerMoved(at)], alt);
    drag(&mut u, at, 24.0, alt);
    assert_eq!(geom(&u, a).0, 22.0, "half a step a point: X from 10");
    assert_eq!(undo_steps(&u), steps + 1, "one undo step for the whole scrub");
    assert_eq!(field(&mut u, "X").1, "22", "the field shows it and isn't editing");
    let (at, _) = field(&mut u, "X");
    drag(&mut u, at, 25.0, Modifiers::NONE);
    assert_eq!(geom(&u, a).0, 22.0, "without Alt the field doesn't scrub");
    assert_eq!(undo_steps(&u), steps + 1);
    // Alt let go before the button still ends the scrub with its undo step.
    let (at, _) = field(&mut u, "X");
    let press = |pressed: bool, m: Modifiers, p: Pos2| Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: m };
    u.frame_with(vec![Event::PointerMoved(at)], alt);
    u.frame_with(vec![press(true, alt, at)], alt);
    for k in 1..=10 {
        u.frame_with(vec![Event::PointerMoved(pos2(at.x + 2.0 * k as f32, at.y))], alt);
    }
    let to = pos2(at.x + 20.0, at.y);
    u.frame_with(vec![Event::PointerMoved(to), press(false, Modifiers::NONE, to)], Modifiers::NONE);
    u.frame(vec![]);
    assert_eq!(geom(&u, a).0, 32.0, "ten more");
    assert_eq!(undo_steps(&u), steps + 2, "committed when the button went up, without Alt");
    // Without Alt the field doesn't take the drag at all (a touch swipe over it is the panel's to
    // scroll): the press is a click of the field's, not a drag.
    let (at, _) = field(&mut u, "X");
    let field_id = Id::unique("pos_x").with("field");
    u.frame_with(vec![Event::PointerMoved(at)], Modifiers::NONE);
    u.frame_with(vec![press(true, Modifiers::NONE, at)], Modifiers::NONE);
    u.frame_with(vec![Event::PointerMoved(pos2(at.x + 10.0, at.y))], Modifiers::NONE);
    assert!(!u.ctx.is_being_dragged(field_id), "a plain press on the field isn't a drag of the field's");
    u.frame_with(vec![Event::PointerMoved(pos2(at.x + 10.0, at.y)), press(false, Modifiers::NONE, pos2(at.x + 10.0, at.y))], Modifiers::NONE);
    u.frame(vec![]);
    assert_eq!(geom(&u, a).0, 32.0, "nothing scrubbed");
    // With Alt held over it, the field does take the drag.
    let (at, _) = field(&mut u, "X");
    u.frame_with(vec![Event::PointerMoved(at)], alt);
    u.frame_with(vec![press(true, alt, at)], alt);
    u.frame_with(vec![Event::PointerMoved(pos2(at.x + 10.0, at.y))], alt);
    assert!(u.ctx.is_being_dragged(field_id), "with Alt the drag is the field's");
    u.frame_with(vec![Event::PointerMoved(pos2(at.x + 10.0, at.y)), press(false, alt, pos2(at.x + 10.0, at.y))], alt);
    u.frame(vec![]);
    assert_eq!(geom(&u, a).0, 37.0, "five more");
}

#[test]
fn a_boolean_group_has_one_corner_radius_field_and_a_mixed_selection_reads_mixed() {
    let (mut u, a, b) = setup();
    let g = id(u.app.session.execute("bool.union", &json!({"ids": [a, b]})).unwrap());
    let r = id(u.app.session.execute("shape.rectangle", &json!({"x": 400, "y": 0, "width": 50, "height": 50})).unwrap());
    u.app.run("select.set", json!({"ids": [g]}));
    assert_eq!(field(&mut u, "Corner radius").1, "0");
    let steps = undo_steps(&u);
    type_into(&mut u, "Corner radius", "20", Key::Enter);
    let radii = |u: &Ui, n: NodeId| u.app.session.doc().unwrap().node(n).unwrap().corners.radii;
    assert_eq!(radii(&u, g), [20.0; 4]);
    assert_eq!(undo_steps(&u), steps + 1, "one undo step");
    u.app.run("select.set", json!({"ids": [g, r]}));
    assert_eq!(field(&mut u, "Corner radius").1, "Mixed");
    type_into(&mut u, "Corner radius", "8", Key::Enter);
    assert_eq!((radii(&u, g), radii(&u, r)), ([8.0; 4], [8.0; 4]));
}

/// A boolean group draws its first radius; per-corner values a script or a file left behind don't
/// make its field read Mixed, and a relative edit starts from the radius it draws.
#[test]
fn a_boolean_groups_field_shows_the_radius_it_draws() {
    let (mut u, a, b) = setup();
    let g = id(u.app.session.execute("bool.union", &json!({"ids": [a, b]})).unwrap());
    let corners = json!({"topRightRadius": 30, "bottomRightRadius": 30, "bottomLeftRadius": 30});
    u.app.session.execute("node.set", &json!({"ids": [g], "props": corners})).unwrap();
    u.app.run("select.set", json!({"ids": [g]}));
    assert_eq!(field(&mut u, "Corner radius").1, "0", "the radius it draws");
    type_into(&mut u, "Corner radius", "+10", Key::Enter);
    assert_eq!(u.app.session.doc().unwrap().node(g).unwrap().corners.radii, [10.0; 4], "0 + 10, not 30 + 10");
}

#[test]
fn a_draft_is_dropped_when_the_selection_changes() {
    let (mut u, _a, b) = setup();
    let (h_pos, _) = field(&mut u, "Height");
    click(&mut u, h_pos);
    u.frame(vec![Event::Text("23".into())]);

    // Deselect (clear selection) while field is in editing state
    u.app.run("select.clear", json!({}));
    u.frame(vec![]);

    // Now select b (which has height 20)
    u.app.run("select.set", json!({"ids": [b]}));
    u.frame(vec![]);

    // Verify height field does NOT stay stuck in editing state
    let h_editing = u.ctx.data(|d| d.get_temp::<String>(Id::unique("lay_h").with("editing")));
    assert_eq!(h_editing, None, "Height field must not be stuck in editing state after deselect and reselect");
    assert_eq!(field(&mut u, "Height").1, "20", "Height field must show layer b's height");
}

#[test]
fn clicking_canvas_while_editing_number_field_commits_value() {
    let (mut u, a, _) = setup();
    let (h_pos, _) = field(&mut u, "Height");
    click(&mut u, h_pos);
    u.frame(vec![Event::Text("50".into())]);

    // Click on empty canvas (outside the layers and panels)
    let canvas_click = pos2(500.0, 500.0);
    click(&mut u, canvas_click);

    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.node(a).unwrap().height, 50.0, "Clicking canvas must commit the edited field value");
}

#[test]
fn field_draft_is_retained_when_window_loses_focus() {
    let (mut u, _a, _) = setup();
    let (h_pos, _) = field(&mut u, "Height");
    click(&mut u, h_pos);
    u.frame(vec![Event::Text("55".into())]);

    // Simulate window deactivation (e.g. user switching windows/applications)
    u.frame_raw(egui::RawInput { focused: false, ..Default::default() });

    // Verify draft is still present
    let h_editing = u.ctx.data(|d| d.get_temp::<String>(Id::unique("lay_h").with("editing")));
    assert_eq!(h_editing.as_deref(), Some("55"), "field draft must be retained when window loses focus");
}

#[test]
fn selecting_different_layer_in_layers_panel_drops_draft() {
    let (mut u, a, b) = setup();
    let (h_pos, _) = field(&mut u, "Height");
    click(&mut u, h_pos);
    u.frame(vec![Event::Text("99".into())]);

    // Click layer B in the Layers panel with press and release in the same frame
    let b_row = u.row_at(b);
    u.frame(vec![
        Event::PointerButton { pos: b_row, button: egui::PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE },
        Event::PointerButton { pos: b_row, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
    ]);
    u.frame(vec![]);

    // Verify draft was dropped, A was not committed with 99, and B retains its height
    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.node(a).unwrap().height, 30.0, "Layer A must retain its original height and not commit the draft");
    assert_eq!(doc.node(b).unwrap().height, 20.0, "Layer B must retain its original height");
    let h_editing = u.ctx.data(|d| d.get_temp::<String>(Id::unique("lay_h").with("editing")));
    assert_eq!(h_editing, None, "stale draft must not leak into newly selected layer");
    assert_eq!(field(&mut u, "Height").1, "20", "Height field must show layer b's height");
}

#[test]
fn draft_is_dropped_across_empty_selection_transition() {
    let (mut u, a, _) = setup();
    let (h_pos, _) = field(&mut u, "Height");
    click(&mut u, h_pos);
    u.frame(vec![Event::Text("23".into())]);

    // Clear selection for one frame (Design panel will not render Height during this frame)
    u.app.session.execute("select.set", &json!({"ids": []})).unwrap();
    u.frame(vec![]);

    // Update A's height externally while deselected
    u.app.session.execute("node.set", &json!({"id": a, "props": {"height": 60.0}})).unwrap();

    // Reselect A
    u.app.session.execute("select.set", &json!({"ids": [a]})).unwrap();
    u.frame(vec![]);

    // Draft must have been invalidated across the hidden selection transition
    let h_editing = u.ctx.data(|d| d.get_temp::<String>(Id::unique("lay_h").with("editing")));
    assert_eq!(h_editing, None, "draft must be invalidated across empty selection transition");
    assert_eq!(field(&mut u, "Height").1, "60", "Height field must display A's updated height");
    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.node(a).unwrap().height, 60.0, "Layer A height must remain 60");
}

#[test]
fn draft_is_dropped_when_layer_value_changes_externally() {
    let (mut u, a, _) = setup();
    let (h_pos, _) = field(&mut u, "Height");
    click(&mut u, h_pos);
    u.frame(vec![Event::Text("23".into())]);

    // Change A's height externally through node.set while selection remains unchanged
    u.app.session.execute("node.set", &json!({"id": a, "props": {"height": 75.0}})).unwrap();
    u.frame(vec![]);

    // Draft must be dropped and field must show the new size 75
    let h_editing = u.ctx.data(|d| d.get_temp::<String>(Id::unique("lay_h").with("editing")));
    assert_eq!(h_editing, None, "draft must be dropped when layer size changes");
    assert_eq!(field(&mut u, "Height").1, "75", "Height field must show the new layer size");
}
