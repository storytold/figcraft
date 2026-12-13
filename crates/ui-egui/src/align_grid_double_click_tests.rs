//! A double-click on a cell of the auto layout alignment grid switches between an auto gap and
//! that cell: an auto gap packs the items at the cell, packed items spread out with space between.

use egui::{Event, Id, Modifiers, PointerButton, Pos2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::layers_drag_tests::Ui;

/// A frame with an auto layout in `direction` and the alignment `props`, selected.
fn frame(direction: &str, props: Value) -> (Ui, NodeId) {
    let mut s = Session::new();
    let f = NodeId(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 300})).unwrap()["id"].as_u64().unwrap());
    s.execute("layout.add", &json!({"ids": [f], "direction": direction})).unwrap();
    s.execute("node.set", &json!({"ids": [f], "props": props})).unwrap();
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    u.frame(vec![]);
    (u, f)
}

/// The frame's main and cross alignment, as `node.set` names them.
fn align(u: &Ui, f: NodeId) -> (Value, Value) {
    let doc = u.app.session.doc().unwrap();
    let l = doc.node(f).unwrap().layout.clone().unwrap();
    (json!(l.main_align), json!(l.cross_align))
}

/// The middle of the alignment grid's cell in column `x` and row `y`.
fn cell(u: &Ui, x: usize, y: usize) -> Pos2 {
    u.ctx.read_response(Id::unique(("al_grid", x, y))).expect("the alignment grid is shown").rect.center()
}

/// Double-click at `p`, a second after the frame before, so it isn't taken as more clicks of an
/// earlier double-click.
fn double_click(u: &mut Ui, p: Pos2) {
    let later = u.ctx.input(|i| i.time) + 1.0;
    u.advance_clock(later);
    let mut events = vec![Event::PointerMoved(p)];
    for _ in 0..2 {
        for pressed in [true, false] {
            events.push(Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        }
    }
    for e in events {
        u.frame(vec![e]);
    }
    u.frame(vec![]);
}

#[test]
fn a_double_click_on_a_cell_switches_between_space_between_and_that_cell() {
    let (mut u, f) = frame("horizontal", json!({"mainAlign": "min", "crossAlign": "min"}));
    let p = cell(&u, 2, 2);
    double_click(&mut u, p);
    assert_eq!(align(&u, f), (json!("spaceBetween"), json!("max")), "packed items spread out, at the cell's cross alignment");
    let p = cell(&u, 1, 0);
    double_click(&mut u, p);
    assert_eq!(align(&u, f), (json!("center"), json!("min")), "an auto gap packs the items at the cell");
    assert!(u.app.ui.last_error.is_none());
}

#[test]
fn in_a_vertical_layout_the_rows_are_the_main_axis() {
    let (mut u, f) = frame("vertical", json!({"mainAlign": "spaceEvenly", "crossAlign": "center"}));
    let p = cell(&u, 0, 2);
    double_click(&mut u, p);
    assert_eq!(align(&u, f), (json!("max"), json!("min")));
    let p = cell(&u, 2, 0);
    double_click(&mut u, p);
    assert_eq!(align(&u, f), (json!("spaceBetween"), json!("max")));
}

#[test]
fn a_single_click_on_an_auto_gap_still_keeps_it() {
    let (mut u, f) = frame("horizontal", json!({"mainAlign": "spaceBetween", "crossAlign": "min"}));
    let p = cell(&u, 0, 1);
    for pressed in [true, false] {
        u.button(p, pressed);
    }
    u.frame(vec![]);
    assert_eq!(align(&u, f), (json!("spaceBetween"), json!("center")));
}

#[test]
fn one_undo_takes_back_the_whole_double_click() {
    let starts = [(json!({"mainAlign": "min", "crossAlign": "min"}), 2, 2), (json!({"mainAlign": "spaceBetween", "crossAlign": "min"}), 1, 2)];
    for full in [false, true] {
        for (props, x, y) in starts.clone() {
            let (mut u, f) = frame("horizontal", props);
            let before = (align(&u, f), u.app.session.undo_depth().0);
            if full {
                // A full history: each new step pushes the oldest out, so the depth stays put.
                u.app.session.ds_mut().unwrap().history.limit = before.1;
            }
            let p = cell(&u, x, y);
            double_click(&mut u, p);
            assert_ne!(align(&u, f), before.0);
            assert!(u.app.session.undo_depth().0 <= before.1 + 1, "one undo step");
            u.app.session.undo().unwrap();
            assert_eq!(align(&u, f), before.0, "the first click's alignment is undone with the switch (full history: {full})");
        }
    }
}
