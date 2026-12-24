//! A layout grid's colour in the colour picker: its swatch in the grid's settings opens the picker
//! by click or keyboard, a drag in the picker recolours that grid alone in one undo step, and the
//! picker closes rather than edit another grid once an undo reorders the list.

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

/// The picker of grid `i` of `f`, as its swatch opens it.
fn target(u: &Ui, f: NodeId, i: usize) -> PickerTarget {
    grid_target(&u.app, vec![f], &grids(u, f), i)
}

fn swatch() -> Id {
    Id::unique(("grid_swatch", 1))
}

/// Scroll the Design panel until widget `id` is in view; its centre.
fn in_view(u: &mut Ui, id: Id) -> egui::Pos2 {
    for _ in 0..20 {
        if u.ctx.read_response(id).expect("the widget").rect.max.y < 860.0 {
            break;
        }
        scroll_panel(u, -100.0);
    }
    let at = u.ctx.read_response(id).expect("the widget").rect.center();
    assert!(at.y < 860.0, "the widget is in view: {at:?}");
    at
}

fn scroll_panel(u: &mut Ui, delta: f32) {
    let wheel = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Unknown,
        delta: egui::vec2(0.0, delta),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    };
    u.frame(vec![Event::PointerMoved(egui::pos2(1300.0, 500.0)), wheel]);
    for _ in 0..30 {
        u.frame(vec![]);
    }
}

/// The label of the AccessKit node of widget `id`.
fn a11y_name(u: &mut Ui, id: Id) -> Option<String> {
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    nodes.iter().find(|(at, _)| *at == id.accesskit_id()).and_then(|(_, n)| n.label().map(str::to_owned))
}

fn press(u: &mut Ui, key: Key) {
    let ev = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    u.frame(vec![ev(true), ev(false)]);
    u.frame(vec![]);
}

#[test]
fn the_hex_field_is_named_while_edited_and_drops_its_draft_when_the_selection_changes() {
    let (mut u, f) = framed();
    let g: NodeId =
        serde_json::from_value(u.app.run("frame.create", json!({"x": 300, "y": 0, "width": 200, "height": 200})).unwrap()["id"].clone()).unwrap();
    u.app.set_props(&[g], json!({"grids": grids(&u, f)}));
    u.app.run("select.set", json!({"ids": [f]}));
    let hex = Id::unique(("grid_hex", 1));
    let at = in_view(&mut u, hex.with("click"));
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
    assert!(u.ctx.memory(|m| m.has_focus(hex.with("te"))), "a click starts the edit");
    assert_eq!(a11y_name(&mut u, hex.with("te")).as_deref(), Some(tr("Hex")), "the editor with the keyboard is named too");
    u.frame(vec![Event::Text("00FF00".into())]);
    let (fs, gs) = (grids(&u, f), grids(&u, g));
    // Another frame with the same grids is selected while the edit is open.
    u.app.run("select.set", json!({"ids": [g]}));
    u.frame(vec![]);
    press(&mut u, Key::Enter);
    u.frame(vec![]);
    assert_eq!((grids(&u, f), grids(&u, g)), (fs, gs), "the draft begun on one frame recolours neither");
}

#[test]
fn the_hex_field_drops_its_draft_when_the_colour_changes_under_it() {
    let (mut u, f) = framed();
    let hex = Id::unique(("grid_hex", 1));
    let at = in_view(&mut u, hex.with("click"));
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
    u.frame(vec![Event::Text("00FF00".into())]);
    // The same frame stays selected while its grid is recoloured from elsewhere.
    let mut changed = grids(&u, f);
    changed[1].color = Color::from_hex("#0000FF").unwrap().with_alpha(changed[1].color.a);
    u.app.set_props(&[f], json!({"grids": changed}));
    u.frame(vec![]);
    press(&mut u, Key::Enter);
    u.frame(vec![]);
    assert_eq!(grids(&u, f), changed, "the old draft does not overwrite the new colour");
}

#[test]
fn switching_tabs_mid_drag_commits_the_grid_colour_in_its_own_file() {
    let mut s = Session::new();
    let frame = |s: &mut Session| -> NodeId {
        let f =
            serde_json::from_value(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 200})).unwrap()["id"].clone()).unwrap();
        for kind in ["grid", "columns"] {
            s.execute("grid.add", &json!({"ids": [f], "grid": {"kind": kind}})).unwrap();
        }
        s.execute("select.set", &json!({"ids": [f]})).unwrap();
        f
    };
    let f = frame(&mut s);
    s.execute("file.new", &json!({})).unwrap();
    let f2 = frame(&mut s);
    assert_eq!(f, f2, "both files have the same frame id");
    s.active = 0;
    let mut u = Ui::new(s);
    let t = target(&u, f, 1);
    u.app.ui.picker = Some(t.clone());
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(u.app.ui.picker, Some(t.clone()), "the picker opens in the first file");
    let before = grids(&u, f);
    let steps = u.app.session.undo_depth().0;
    drag_control(&mut u, "cp_alpha", (0.9, 0.5), (0.3, 0.5), |u| {
        assert_ne!(grids(u, f)[1].color, before[1].color, "the drag has changed the colour");
        u.app.run("doc.nextTab", json!({})).unwrap();
        // The other tab has the same frame id, grids and selection.
        assert!(current_paint(&u.app, &t).is_none(), "the picker reads nothing in another file");
        write(&mut u.app, &t, &Paint::solid(Color::from_hex("#00FF00").unwrap()), false);
        u.frame(vec![]);
        assert!(u.app.ui.picker.is_none(), "the picker closes before the drag is released");
    });
    assert_eq!(u.app.session.active, 1);
    assert_eq!(grids(&u, f), before, "the second file keeps its grids");
    u.app.run("doc.previousTab", json!({})).unwrap();
    assert_eq!(u.app.session.undo_depth().0, steps + 1, "the interrupted drag adds one undo step");
    u.app.session.undo().unwrap();
    assert_eq!(grids(&u, f), before, "one undo restores the first file's grids");
}

#[test]
fn the_grid_swatch_opens_the_picker_by_click_and_by_keyboard() {
    let (mut u, f) = framed();
    let target = target(&u, f, 1);
    let before = grids(&u, f);
    // Named for screen readers by their labels, as a fill's swatch is; the hex field as a hex field.
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let name = |id: Id| nodes.iter().find(|(at, _)| *at == id.accesskit_id()).and_then(|(_, n)| n.label().map(str::to_owned));
    let swatch_name = name(swatch());
    assert!(swatch_name.as_deref().is_some_and(|n| n.starts_with(tr("Edit colour"))), "the swatch's name: {swatch_name:?}");
    assert_eq!(name(Id::unique(("grid_hex", 1)).with("click")).as_deref(), Some(tr("Hex")), "the hex field's name");

    let at = in_view(&mut u, swatch());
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
fn removing_an_earlier_grid_by_keyboard_keeps_the_picker_anchored_to_its_swatch() {
    use egui::accesskit::{Action, ActionRequest, TreeId};

    let (mut u, f) = framed();
    let row = in_view(&mut u, crate::list_drag::grip_id("grids", 0));
    let at = u.ctx.read_response(swatch()).unwrap().rect.center();
    u.button(at, true);
    u.button(at, false);
    assert_eq!(u.app.ui.picker, Some(target(&u, f, 1)));
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    let (remove, _) = nodes
        .into_iter()
        .find(|(_, n)| n.label() == Some(tr("Remove")) && n.bounds().is_some_and(|b| (b.y0..b.y1).contains(&f64::from(row.y))))
        .expect("the earlier grid's Remove button");
    u.frame(vec![Event::AccessKitActionRequest(ActionRequest { action: Action::Focus, target_tree: TreeId::ROOT, target_node: remove, data: None })]);
    press(&mut u, Key::Enter);
    assert_eq!(grids(&u, f).len(), 1);
    assert_eq!(u.app.ui.picker, Some(target(&u, f, 0)));

    let surviving = Id::unique(("grid_swatch", 0));
    let before = u.ctx.read_response(surviving).unwrap().rect;
    scroll_panel(&mut u, 24.0);
    let after = u.ctx.read_response(surviving).unwrap().rect;
    assert_ne!(after, before, "the swatch moved with the panel");
    assert_eq!(u.app.ui.picker_button, Some(after), "the picker followed its surviving swatch");
}

/// Drag from `from` to `to` (fractions of picker control `id`'s rect) and let go; `during` sees
/// the harness mid-drag.
fn drag_control(u: &mut Ui, id: &str, from: (f32, f32), to: (f32, f32), during: impl FnOnce(&mut Ui)) {
    let r = u.ctx.read_response(Id::unique(id)).unwrap_or_else(|| panic!("no picker control {id}")).rect;
    let at = |(x, y): (f32, f32)| r.min + egui::vec2(x * r.width(), y * r.height());
    u.drag_to(at(from), at(to));
    during(u);
    u.button(at(to), false);
    for _ in 0..3 {
        u.frame(vec![]);
    }
}

#[test]
fn dragging_the_pickers_palette_or_alpha_slider_recolours_the_grid_in_one_undo_step() {
    for control in ["cp_sv", "cp_alpha"] {
        let (mut u, f) = framed();
        u.app.ui.picker = Some(target(&u, f, 1));
        for _ in 0..5 {
            u.frame(vec![]);
        }
        let before = grids(&u, f);
        let steps = u.app.session.undo_depth().0;
        drag_control(&mut u, control, (0.9, 0.2), (0.3, 0.7), |u| {
            assert_ne!(grids(u, f)[1].color, before[1].color, "{control}: the grid follows the drag");
        });
        let after = grids(&u, f);
        assert_ne!(after[1].color, before[1].color, "{control}: the grid keeps the colour let go on");
        if control == "cp_alpha" {
            assert!((after[1].color.a - 0.3).abs() < 0.05, "{control}: the alpha is where the slider was let go: {}", after[1].color.a);
        }
        assert_eq!(after[0], before[0], "{control}: the other grid keeps its colour");
        assert_eq!(u.app.session.undo_depth().0, steps + 1, "{control}: the drag is one undo step");
        u.app.session.undo().unwrap();
        assert_eq!(grids(&u, f), before, "{control}: one undo reverts the whole drag");
    }
}

#[test]
fn undoing_a_reorder_closes_the_picker_rather_than_edit_another_grid() {
    let (mut u, f) = framed();
    u.app.run("grid.move", json!({"ids": [f], "from": 0, "to": 1}));
    let t = target(&u, f, 1);
    u.app.ui.picker = Some(t.clone());
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(u.app.ui.picker, Some(t.clone()), "the picker opens on the reordered grid");
    u.app.session.undo().unwrap();
    let restored = grids(&u, f);
    assert!(current_paint(&u.app, &t).is_none(), "the picker no longer reads a grid");
    write(&mut u.app, &t, &Paint::solid(Color::from_hex("#00FF00").unwrap()), false);
    assert_eq!(grids(&u, f), restored, "nor writes one");
    u.frame(vec![]);
    u.frame(vec![]);
    assert!(u.app.ui.picker.is_none(), "it closes");
}

#[test]
fn undoing_a_reorder_of_equal_grids_with_different_bindings_closes_the_picker() {
    let mut s = Session::new();
    let f: NodeId =
        serde_json::from_value(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 300})).unwrap()["id"].clone()).unwrap();
    s.execute("variable.createCollection", &json!({"name": "T"})).unwrap();
    s.execute("variable.create", &json!({"collection": "T", "name": "gap", "type": "number", "value": 20})).unwrap();
    for _ in 0..2 {
        s.execute("grid.add", &json!({"ids": [f], "grid": {"kind": "columns", "count": 4, "gutter": 20}})).unwrap();
    }
    // Grid 0's gutter follows a variable worth what grid 1 holds: the two grids are equal.
    s.execute("variable.bind", &json!({"ids": [f], "field": "layoutGrids/0/gutter", "variable": "gap"})).unwrap();
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    let mut u = Ui::new(s);
    let g = grids(&u, f);
    assert_eq!(g[0], g[1], "the grids are equal but for the binding");
    u.app.run("grid.move", json!({"ids": [f], "from": 0, "to": 1}));
    // The bound grid's picker; undo moves the binding back to grid 0.
    let t = target(&u, f, 1);
    u.app.ui.picker = Some(t.clone());
    u.frame(vec![]);
    assert_eq!(u.app.ui.picker, Some(t.clone()), "the picker opens on the bound grid");
    u.app.session.undo().unwrap();
    let restored = grids(&u, f);
    assert!(current_paint(&u.app, &t).is_none(), "the picker no longer reads a grid");
    write(&mut u.app, &t, &Paint::solid(Color::from_hex("#00FF00").unwrap()), false);
    assert_eq!(grids(&u, f), restored, "nor recolours the unbound grid");
    u.frame(vec![]);
    u.frame(vec![]);
    assert!(u.app.ui.picker.is_none(), "it closes");
}

#[test]
fn a_picker_on_several_frames_writes_only_while_they_share_the_list() {
    let (mut u, f) = framed();
    let g: NodeId =
        serde_json::from_value(u.app.run("frame.create", json!({"x": 300, "y": 0, "width": 200, "height": 200})).unwrap()["id"].clone()).unwrap();
    u.app.set_props(&[g], json!({"grids": grids(&u, f)}));
    let t = grid_target(&u.app, vec![f, g], &grids(&u, f), 1);
    assert!(current_paint(&u.app, &t).is_some(), "the frames share the list");
    let mut other = grids(&u, g);
    other[1].color = Color::from_hex("#0000FF").unwrap();
    u.app.set_props(&[g], json!({"grids": other}));
    let (fs, gs) = (grids(&u, f), grids(&u, g));
    write(&mut u.app, &t, &Paint::solid(Color::from_hex("#00FF00").unwrap()), false);
    assert_eq!((grids(&u, f), grids(&u, g)), (fs, gs), "lists that differ are not overwritten with the first frame's");
}
