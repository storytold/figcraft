//! Individual padding in the Design panel, driven headless: the four side fields only
//! appear once the toggle opens, and typing in one sets that side alone.

use egui::accesskit::Role;
use egui::{Event, Id, Key, Modifiers, Pos2, pos2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;

/// An auto layout frame with uniform padding 10, selected.
fn scene() -> (Ui, NodeId) {
    let mut s = Session::new();
    let f =
        NodeId(
            s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 200, "props": {"layout": "horizontal", "padding": 10}}))
                .unwrap()["id"]
                .as_u64()
                .unwrap(),
        );
    s.execute("select.set", &json!({"ids": [f]})).unwrap();
    (Ui::new(s), f)
}

/// The frame's padding as `[top, right, bottom, left]`.
fn padding(u: &Ui, f: NodeId) -> [f64; 4] {
    u.app.session.doc().unwrap().node(f).unwrap().layout.clone().unwrap().padding
}

/// A full press-and-release at `p`, then settling one frame.
fn click(u: &mut Ui, p: Pos2) {
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
}

/// A press-and-release of Enter, committing the focused number field.
fn enter(u: &mut Ui) {
    u.frame(vec![
        Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE },
        Event::Key { key: Key::Enter, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE },
    ]);
}

/// The middle of the toggle button named `label`, found in the AccessKit tree.
fn named_button(u: &mut Ui, label: &str) -> Pos2 {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let n = nodes.iter().map(|(_, n)| n).find(|n| n.role() == Role::Button && n.label() == Some(label)).expect(label);
    let b = n.bounds().expect("bounds");
    pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

/// The side fields stay hidden until the toggle opens, then typing in one sets
/// that side alone in a single undo step.
#[test]
fn side_fields_show_only_once_the_toggle_opens_and_set_one_side() {
    let (mut u, f) = scene();
    assert_eq!(padding(&u, f), [10.0; 4]);
    // Shut: no per-side fields.
    assert!(u.ctx.read_response(Id::unique(("padding", 0)).with("field")).is_none(), "top field hidden until toggled");
    // Click the toggle: the four sides appear.
    let t = named_button(&mut u, "Individual padding");
    click(&mut u, t);
    let top = u.ctx.read_response(Id::unique(("padding", 0)).with("field")).expect("top field shows").rect.center();
    assert!(u.ctx.read_response(Id::unique(("padding", 3)).with("field")).is_some(), "left field shows");
    // Typing in the top field sets only the top, in one undo step.
    let history = u.app.session.undo_depth().0;
    click(&mut u, top);
    u.frame(vec![Event::Text("8".into())]);
    enter(&mut u);
    u.frame(vec![]);
    assert_eq!(padding(&u, f), [8.0, 10.0, 10.0, 10.0]);
    assert_eq!(u.app.session.undo_depth().0, history + 1);
    u.app.run("edit.undo", json!({}));
    assert_eq!(padding(&u, f), [10.0; 4]);
}

/// The middle of the shut pair field with accessible name `label`.
fn named_field(u: &mut Ui, label: &str) -> Pos2 {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let n = nodes.iter().map(|(_, n)| n).find(|n| n.role() != Role::Button && n.label() == Some(label)).expect(label);
    let b = n.bounds().expect("bounds");
    pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

/// The shut pair fields read Mixed when their sides disagree and edit their own axis: horizontal
/// touches left and right only, vertical touches top and bottom only.
#[test]
fn shut_pair_fields_edit_their_own_axis() {
    let (mut u, f) = scene();
    u.app.run("node.set", json!({"ids": [f], "props": {"paddingLeft": 16.0, "paddingRight": 54.0}}));
    assert_eq!(padding(&u, f), [10.0, 54.0, 10.0, 16.0]);
    let shown = crate::live_tests::texts(&crate::live_tests::flat(&u.frame_output(vec![]).shapes));
    assert!(shown.iter().any(|(t, _, _)| t == "Mixed"), "sides that disagree read Mixed: {shown:?}");
    let h = named_field(&mut u, "Horizontal padding");
    click(&mut u, h);
    u.frame(vec![Event::Text("20".into())]);
    enter(&mut u);
    u.frame(vec![]);
    assert_eq!(padding(&u, f), [10.0, 20.0, 10.0, 20.0]);
    let v = named_field(&mut u, "Vertical padding");
    click(&mut u, v);
    u.frame(vec![Event::Text("7".into())]);
    enter(&mut u);
    u.frame(vec![]);
    assert_eq!(padding(&u, f), [7.0, 20.0, 7.0, 20.0]);
}

/// A press and release at `p` with Cmd/Ctrl held (Alt is the field's own scrub modifier).
fn command_click(u: &mut Ui, p: Pos2) {
    let m = Modifiers::COMMAND;
    let press = |pressed: bool| Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: m };
    u.frame_with(vec![Event::PointerMoved(p)], m);
    u.frame_with(vec![press(true)], m);
    u.frame_with(vec![press(false)], m);
    u.frame(vec![]);
}

/// A value typed
/// after a Cmd/Ctrl-click on any padding field goes to all four sides in one undo step; a plain
/// click keeps editing that side or axis alone.
#[test]
fn a_command_click_on_a_padding_field_edits_all_sides() {
    let (mut u, f) = scene();
    u.app.run("node.set", json!({"ids": [f], "props": {"paddingLeft": 16.0, "paddingRight": 54.0}}));
    assert_eq!(padding(&u, f), [10.0, 54.0, 10.0, 16.0]);
    // Cmd/Ctrl-click and Tab away without typing: nothing is committed, to any side.
    let before = u.app.session.undo_depth().0;
    let v = named_field(&mut u, "Vertical padding");
    command_click(&mut u, v);
    u.frame(vec![
        Event::Key { key: Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE },
        Event::Key { key: Key::Tab, physical_key: None, pressed: false, repeat: false, modifiers: Modifiers::NONE },
    ]);
    u.frame(vec![]);
    assert_eq!(padding(&u, f), [10.0, 54.0, 10.0, 16.0], "an untouched field commits nothing");
    assert_eq!(u.app.session.undo_depth().0, before);
    // The shut pair: Cmd/Ctrl-click Vertical padding and type 7: every side is 7.
    let history = u.app.session.undo_depth().0;
    let v = named_field(&mut u, "Vertical padding");
    command_click(&mut u, v);
    u.frame(vec![Event::Text("7".into())]);
    enter(&mut u);
    u.frame(vec![]);
    assert_eq!(padding(&u, f), [7.0; 4]);
    assert_eq!(u.app.session.undo_depth().0, history + 1, "one undo step");
    // A plain click afterwards edits its own axis again.
    let v = named_field(&mut u, "Vertical padding");
    click(&mut u, v);
    u.frame(vec![Event::Text("9".into())]);
    enter(&mut u);
    u.frame(vec![]);
    assert_eq!(padding(&u, f), [9.0, 7.0, 9.0, 7.0]);
    // Individual padding open: Cmd/Ctrl-click the left field and type 3: every side is 3.
    let t = named_button(&mut u, "Individual padding");
    click(&mut u, t);
    let left = u.ctx.read_response(Id::unique(("padding", 3)).with("field")).expect("left field shows").rect.center();
    command_click(&mut u, left);
    u.frame(vec![Event::Text("3".into())]);
    enter(&mut u);
    u.frame(vec![]);
    assert_eq!(padding(&u, f), [3.0; 4]);
    u.app.run("edit.undo", json!({}));
    assert_eq!(padding(&u, f), [9.0, 7.0, 9.0, 7.0], "undone as one step");
}

/// An arrow step in a Cmd/Ctrl-begun padding edit sets every side; when one side then changes
/// elsewhere to a value the step could explain, the field shows it and Enter writes nothing more:
/// the other sides keep the stepped value.
#[test]
fn enter_after_an_outside_change_to_a_stepped_padding_writes_no_side() {
    let (mut u, f) = scene();
    let t = named_button(&mut u, "Individual padding");
    click(&mut u, t);
    let top = u.ctx.read_response(Id::unique(("padding", 0)).with("field")).expect("top field shows").rect.center();
    command_click(&mut u, top);
    let up = |pressed| Event::Key { key: Key::ArrowUp, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    u.frame(vec![up(true), up(false)]);
    assert_eq!(padding(&u, f), [11.0; 4], "the step sets every side");
    // Before the field sees the stepped value back, the top changes elsewhere.
    u.app.session.execute("node.set", &json!({"ids": [f], "props": {"paddingTop": 10.5}})).unwrap();
    u.frame(vec![]);
    let editing = u.ctx.data(|d| d.get_temp::<String>(Id::unique(("padding", 0)).with("editing")));
    assert_eq!(editing.as_deref(), Some("10.5"), "the field shows the top set elsewhere");
    let history = u.app.session.undo_depth().0;
    enter(&mut u);
    u.frame(vec![]);
    assert_eq!(padding(&u, f), [10.5, 11.0, 11.0, 11.0], "Enter writes the adopted top to no other side");
    assert_eq!(u.app.session.undo_depth().0, history);
}

/// Each group of an auto layout's fields has its heading, right above it and lined up with it: the
/// flow, the alignment picker, the gap beside it, and the padding (#4283).
#[test]
fn the_auto_layout_fields_are_headed() {
    let (mut u, f) = scene();
    for layout in ["horizontal", "vertical", "grid"] {
        u.app.run("node.set", json!({"ids": [f], "props": {"layout": layout}}));
        u.frame(vec![]);
        let shown = crate::live_tests::texts(&crate::live_tests::flat(&u.frame_output(vec![]).shapes));
        let panel = u.app.ui.right_panel_rect.unwrap();
        // The Position section above has an "Alignment" of its own: look from the flow down.
        let top = shown.iter().find(|(t, p, _)| t == "Flow" && panel.contains(*p)).map(|(_, p, _)| p.y).expect("the flow's heading");
        let heading = |name: &str| {
            let at: Vec<_> = shown.iter().filter(|(t, p, _)| t == name && panel.contains(*p) && p.y >= top).map(|(_, p, _)| *p).collect();
            assert_eq!(at.len(), 1, "one {name} heading in a {layout} layout: {shown:?}");
            at[0]
        };
        let (flow, align, gap, padding) = (heading("Flow"), heading("Alignment"), heading("Gap"), heading("Padding"));
        assert!(flow.y < align.y && align.y == gap.y && gap.y < padding.y, "{layout}");
        assert!(flow.x == align.x && align.x == padding.x && align.x < gap.x, "{layout}");
        let field = named_field(&mut u, "Horizontal padding");
        assert!((0.0..40.0).contains(&(field.y - padding.y)), "{layout}: the padding's heading is right above its fields");
    }
}
