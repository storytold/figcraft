//! The constraints square in the Design panel: a click on a side's bar or a centre line sets that
//! constraint, Shift adds or takes away a side, and the square is as wide as it is tall.

use egui::{Event, Id, Modifiers, PointerButton, Rect, vec2};
use figcraft_doc::{Constraints, HConstraint, NodeId, VConstraint};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::panels::right::{Pin, SelConstraints};

/// A rectangle in a frame without auto layout, selected.
fn child() -> (Ui, NodeId) {
    let mut s = Session::new();
    let f = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 300})).unwrap()["id"].as_u64().unwrap();
    let r = s.execute("shape.rectangle", &json!({"x": 40, "y": 40, "width": 50, "height": 50, "parent": f})).unwrap()["id"].as_u64().unwrap();
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    u.frame(vec![]);
    (u, NodeId(r))
}

fn constraints(u: &Ui, id: NodeId) -> Constraints {
    u.app.session.doc().unwrap().node(id).unwrap().constraints
}

fn part(u: &Ui, pin: Pin) -> Rect {
    u.ctx.read_response(Id::unique(("pin_square", pin))).expect("the constraints square is shown").rect
}

/// Click the middle of `pin`'s part, with `modifiers` held.
fn click(u: &mut Ui, pin: Pin, modifiers: Modifiers) {
    // Off the middle: the two centre lines cross there.
    let p = part(u, pin).lerp_inside(vec2(0.25, 0.25));
    for pressed in [true, false] {
        u.frame_with(vec![Event::PointerMoved(p), Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers }], modifiers);
    }
    u.frame(vec![]);
}

#[test]
fn a_click_pins_a_side_and_shift_adds_or_takes_away_the_other() {
    let (mut u, r) = child();
    click(&mut u, Pin::Right, Modifiers::NONE);
    assert_eq!(constraints(&u, r).horizontal, HConstraint::Right);
    click(&mut u, Pin::Left, Modifiers::SHIFT);
    assert_eq!(constraints(&u, r).horizontal, HConstraint::LeftRight, "Shift keeps the side that was pinned");
    click(&mut u, Pin::Right, Modifiers::SHIFT);
    assert_eq!(constraints(&u, r).horizontal, HConstraint::Left, "Shift on a pinned side takes it away");
    click(&mut u, Pin::Bottom, Modifiers::NONE);
    click(&mut u, Pin::Top, Modifiers::SHIFT);
    assert_eq!(constraints(&u, r).vertical, VConstraint::TopBottom);
    click(&mut u, Pin::Top, Modifiers::NONE);
    assert_eq!(constraints(&u, r).vertical, VConstraint::Top, "a plain click pins that side alone");
    assert_eq!(constraints(&u, r).horizontal, HConstraint::Left, "the other axis is left as it was");
    assert!(u.app.ui.last_error.is_none());
}

#[test]
fn the_centre_lines_centre_each_way() {
    let (mut u, r) = child();
    click(&mut u, Pin::HCenter, Modifiers::NONE);
    assert_eq!(constraints(&u, r), Constraints { horizontal: HConstraint::Center, vertical: VConstraint::Top });
    click(&mut u, Pin::VCenter, Modifiers::NONE);
    assert_eq!(constraints(&u, r), Constraints { horizontal: HConstraint::Center, vertical: VConstraint::Center });
}

#[test]
fn the_square_is_as_wide_as_it_is_tall_and_its_parts_do_not_cover_each_other() {
    let (u, _) = child();
    let all = Pin::ALL.iter().map(|p| part(&u, *p)).reduce(|a, b| a.union(b)).unwrap();
    assert!((all.width() - all.height()).abs() < 0.5, "a square, not a rectangle: {all:?}");
    let sides = [Pin::Left, Pin::Right, Pin::Top, Pin::Bottom].map(|p| part(&u, p));
    for (i, a) in sides.iter().enumerate() {
        for b in &sides[i + 1..] {
            assert!(!a.intersects(b.shrink(0.5)), "each side's bar is its own target");
        }
    }
}

#[test]
fn mixed_constraints_light_nothing_and_a_click_sets_them_all() {
    let mut s = Session::new();
    let f = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 300})).unwrap()["id"].as_u64().unwrap();
    let mk = |s: &mut Session, x: i32| {
        s.execute("shape.rectangle", &json!({"x": x, "y": 40, "width": 20, "height": 20, "parent": f})).unwrap()["id"].as_u64().unwrap()
    };
    let (a, b) = (mk(&mut s, 20), mk(&mut s, 80));
    s.execute("node.set", &json!({"id": b, "props": {"constraints": {"horizontal": "right"}}})).unwrap();
    s.execute("select.set", &json!({"ids": [a, b]})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    click(&mut u, Pin::Left, Modifiers::SHIFT);
    for id in [a, b] {
        assert_eq!(constraints(&u, NodeId(id)).horizontal, HConstraint::Left, "mixed: the clicked side, on every layer");
    }
    let scale = SelConstraints { horizontal: Some(HConstraint::Scale), vertical: Some(VConstraint::Scale) };
    assert!(Pin::ALL.iter().all(|p| !p.lit(scale)), "scale lights no bar");
}

/// The selection's constraints as the panel reads them.
fn shown(u: &Ui) -> SelConstraints {
    let ds = u.app.session.ds().unwrap();
    crate::right::position_values(&u.ctx, &ds.doc.clone(), &ds.selection.clone()).constraints
}

#[test]
fn an_axis_the_layers_share_shows_and_adds_to_their_constraint_when_the_other_differs() {
    let mut s = Session::new();
    let f = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 300})).unwrap()["id"].as_u64().unwrap();
    let mut ids = vec![];
    for (x, vertical) in [(20, "top"), (80, "bottom")] {
        let id = s.execute("shape.rectangle", &json!({"x": x, "y": 40, "width": 20, "height": 20, "parent": f})).unwrap()["id"].as_u64().unwrap();
        s.execute("node.set", &json!({"id": id, "props": {"constraints": {"horizontal": "right", "vertical": vertical}}})).unwrap();
        ids.push(id);
    }
    s.execute("select.set", &json!({"ids": ids})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    let c = shown(&u);
    assert!(Pin::Right.lit(c), "the shared horizontal constraint still lights its bar");
    assert!(![Pin::Top, Pin::Bottom].iter().any(|p| p.lit(c)), "the mixed vertical one lights none");
    click(&mut u, Pin::Left, Modifiers::SHIFT);
    let verticals = [VConstraint::Top, VConstraint::Bottom];
    for (id, vertical) in ids.into_iter().zip(verticals) {
        assert_eq!(
            constraints(&u, NodeId(id)),
            Constraints { horizontal: HConstraint::LeftRight, vertical },
            "Shift adds the side, the other axis kept"
        );
    }
}

#[test]
fn a_pinned_side_still_shows_when_the_accent_is_the_fields_colour() {
    use crate::theme::{BRAND, Tokens, ratio};
    let (mut u, _) = child();
    for theme in ["view.themeLight", "view.themeDark"] {
        u.app.session.execute(theme, &json!({})).unwrap();
        u.frame(vec![]);
        let field = Tokens::get(&u.ctx).field;
        let hex = format!("#{:02X}{:02X}{:02X}", field.r(), field.g(), field.b());
        u.app.session.execute("pref.accentColor", &json!({"color": hex})).unwrap();
        u.frame(vec![]);
        let out = u.frame_output(vec![]);
        let t = Tokens::get(&u.ctx);
        assert_eq!(t.accent, field, "{theme}: the accent is the field's colour");
        // The rectangle is pinned left and top: those bars are lit.
        let left = part(&u, Pin::Left);
        let lit: Vec<_> = crate::live_tests::flat(&out.shapes)
            .into_iter()
            .filter_map(|s| match s {
                egui::Shape::LineSegment { points, stroke } if stroke.width >= 2.0 && left.contains(points[0]) => Some(stroke.color),
                _ => None,
            })
            .collect();
        assert!(!lit.is_empty(), "{theme}: the pinned side is drawn");
        for c in lit {
            assert!(ratio(c, t.field) >= ratio(BRAND, t.field).min(3.0), "{theme}: the pinned side {c:?} on the field {:?}", t.field);
        }
    }
}

fn key(u: &mut Ui, key: egui::Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        u.frame_with(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }], modifiers);
    }
    u.frame(vec![]);
}

#[test]
fn a_part_with_the_keyboard_is_set_by_enter_and_keeps_its_focus_when_lit() {
    let (mut u, r) = child();
    let id = Id::unique(("pin_square", Pin::Bottom));
    u.ctx.memory_mut(|m| m.request_focus(id));
    u.frame(vec![]);
    key(&mut u, egui::Key::Enter, Modifiers::NONE);
    assert_eq!(constraints(&u, r).vertical, VConstraint::Bottom);
    assert!(u.ctx.memory(|m| m.has_focus(id)), "the lit part keeps the keyboard");
    let top = Id::unique(("pin_square", Pin::Top));
    u.ctx.memory_mut(|m| m.request_focus(top));
    u.frame(vec![]);
    key(&mut u, egui::Key::Enter, Modifiers::SHIFT);
    assert_eq!(constraints(&u, r).vertical, VConstraint::TopBottom, "Shift+Enter adds the side");
}
