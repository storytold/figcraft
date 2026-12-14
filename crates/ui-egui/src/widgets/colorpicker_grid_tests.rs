//! A layout grid's colour in the colour picker: its swatch in the grid's settings opens the picker
//! by click or keyboard, and a drag in the picker recolours that grid alone in one undo step.

use super::*;
use crate::layers_drag_tests::Ui;
use egui::{Event, Key, Modifiers};
use figcraft_engine::Session;

/// A selected frame with two grids, the second's settings open in the Design panel.
fn framed() -> (Ui, NodeId) {
    let mut s = Session::new();
    let f: NodeId =
        serde_json::from_value(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 200})).unwrap()["id"].clone()).unwrap();
    for kind in ["grid", "columns"] {
        s.execute("grid.add", &json!({"ids": [f], "grid": {"kind": kind}})).unwrap();
    }
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.ctx.data_mut(|d| d.insert_temp(Id::unique(("grid_open", 1)), true));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    (u, f)
}

fn grids(u: &Ui, f: NodeId) -> Vec<figcraft_doc::LayoutGrid> {
    u.app.session.doc().unwrap().node(f).unwrap().grids.clone()
}

fn swatch() -> Id {
    Id::unique(("grid_swatch", 1))
}

#[test]
fn the_grid_swatch_opens_the_picker_by_click_and_by_keyboard() {
    let (mut u, f) = framed();
    let target = PickerTarget::Grid { ids: vec![f], index: 1 };
    let before = grids(&u, f);
    // Named for screen readers by its label, as a fill's swatch is.
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let name = nodes.iter().find(|(at, _)| *at == swatch().accesskit_id()).and_then(|(_, n)| n.label().map(str::to_owned));
    assert!(name.as_deref().is_some_and(|n| n.starts_with(tr("Edit colour"))), "the swatch's name: {name:?}");

    // Scroll the Design panel until the swatch is in view.
    for _ in 0..20 {
        if u.ctx.read_response(swatch()).expect("the grid's swatch").rect.max.y < 860.0 {
            break;
        }
        let wheel = Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            source: egui::MouseWheelSource::Unknown,
            delta: egui::vec2(0.0, -100.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
        };
        u.frame(vec![Event::PointerMoved(egui::pos2(1300.0, 500.0)), wheel]);
        for _ in 0..30 {
            u.frame(vec![]);
        }
    }
    let at = u.ctx.read_response(swatch()).expect("the grid's swatch").rect.center();
    assert!(at.y < 860.0, "the swatch is in view: {at:?}");
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
    assert_eq!(u.app.ui.picker, Some(target.clone()), "a click opens the picker on that grid");
    assert_eq!(grids(&u, f), before, "opening the picker changes nothing");
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
    assert!(u.app.ui.picker.is_none(), "a second click closes it");

    u.ctx.memory_mut(|m| m.request_focus(swatch()));
    u.frame(vec![]);
    let enter = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    u.frame(vec![enter(true), enter(false)]);
    u.frame(vec![]);
    assert_eq!(u.app.ui.picker, Some(target), "Enter on the focused swatch opens the picker");
}

#[test]
fn a_picker_drag_recolours_the_grid_in_one_undo_step() {
    let (mut u, f) = framed();
    let target = PickerTarget::Grid { ids: vec![f], index: 1 };
    u.app.ui.picker = Some(target.clone());
    let before = grids(&u, f);
    let steps = u.app.session.undo_depth().0;
    for c in ["#FF000040", "#00FF0080"] {
        write(&mut u.app, &target, &Paint::solid(Color::from_hex(c).unwrap()), true);
    }
    finish(&mut u.app);
    let after = grids(&u, f);
    assert_eq!(after[1].color.to_rgba8(), Color::from_hex("#00FF0080").unwrap().to_rgba8(), "colour and alpha land on the grid");
    assert_eq!(after[0], before[0], "the other grid keeps its colour");
    assert_eq!(current_paint(&u.app, &target).and_then(|p| p.solid_color()).map(|c| c.to_rgba8()), Some(after[1].color.to_rgba8()));
    assert_eq!(u.app.session.undo_depth().0, steps + 1, "the drag is one undo step");
    u.app.session.undo().unwrap();
    assert_eq!(grids(&u, f), before, "undo reverts the whole drag");
}
