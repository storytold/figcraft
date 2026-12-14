//! An Open overlay action's background in the interaction editor: its swatch opens the colour
//! picker, whose colour and alpha reach the presenter's backdrop, and a scrub of its opacity
//! applies while dragging and undoes in one step.

use egui::accesskit::Role;
use egui::{Event, Id, Key, Modifiers, Pos2, Rect, pos2};
use figcraft_color::Color;
use figcraft_doc::NodeId;
use figcraft_doc::proto::{Action, OverlayPosition};
use figcraft_engine::Session;
use serde_json::json;

use crate::colorpicker::PickerTarget;
use crate::layers_drag_tests::Ui;
use crate::proto_editor::Slot;

fn id(v: serde_json::Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// The backdrop the action starts with.
fn dim() -> Color {
    Color::new(0.0, 0.0, 0.0, 0.25)
}

/// Frame A with a button that opens frame O as an overlay over a dimmed backdrop, the button
/// selected and its interaction open in the Prototype panel's editor.
fn setup() -> (Ui, NodeId, NodeId, NodeId) {
    let mut s = Session::new();
    let (a, o, btn) = build(&mut s);
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.app.ui.right_tab = crate::RightTab::Prototype;
    open_editor(&mut u, btn);
    (u, a, o, btn)
}

/// Open the interaction editor on the button's interaction, with its action expanded.
fn open_editor(u: &mut Ui, btn: NodeId) {
    crate::proto_panel::open_editor(&u.ctx, Some((btn, 0)));
    u.ctx.data_mut(|d| d.insert_temp(Id::unique(("proto_open_action", btn, 0usize)), vec![0usize]));
    settle(u);
}

/// In the session's open file: frames A and O and the button in A, selected, that opens O as an
/// overlay over a dimmed backdrop.
fn build(s: &mut Session) -> (NodeId, NodeId, NodeId) {
    let a = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 400, "height": 300, "name": "A"})).unwrap());
    let o = id(s.execute("frame.create", &json!({"x": 500, "y": 0, "width": 200, "height": 100, "name": "O"})).unwrap());
    let btn = id(s.execute("shape.rectangle", &json!({"x": 20, "y": 20, "width": 120, "height": 40, "parent": a})).unwrap());
    let action = Action::OpenOverlay {
        dest: o,
        position: OverlayPosition::Center,
        close_on_outside: true,
        background: Some(dim()),
        offset: None,
        anchor: Default::default(),
    };
    s.execute("proto.interaction.add", &json!({"id": btn, "trigger": {"type": "onClick"}, "action": action})).unwrap();
    s.execute("select.set", &json!({"ids": [btn]})).unwrap();
    (a, o, btn)
}

/// The picker on the button's overlay background in the open file.
fn target(u: &Ui, btn: NodeId) -> PickerTarget {
    let doc = u.app.session.doc().unwrap();
    PickerTarget::OverlayBackground {
        slot: slot(btn),
        document: u.app.session.ds().unwrap().uid,
        actions: crate::colorpicker::overlay_identity(doc, &slot(btn)).expect("an Open overlay action"),
    }
}

/// Where the opacity field of the open file's background row is scrubbed from.
fn opacity_lead(u: &Ui, btn: NodeId) -> Pos2 {
    rect_of(u, slot(btn).id("proto_ovbg_a").with(u.app.session.ds().unwrap().uid).with("lead")).center()
}

/// Press on the background's opacity and scrub it a little way right, holding the button; returns
/// where the press was and the alpha scrubbed to.
fn start_scrub(u: &mut Ui, btn: NodeId) -> (Pos2, f32) {
    let from = opacity_lead(u, btn);
    u.frame(vec![Event::PointerMoved(from), pointer(from, true)]);
    for k in 1..=5 {
        u.frame(vec![Event::PointerMoved(pos2(from.x + 8.0 * k as f32, from.y))]);
    }
    let scrubbed = background(u, btn).expect("a background").a;
    assert!(scrubbed > dim().a, "the scrub applied: {scrubbed}");
    (from, scrubbed)
}

fn pointer(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

fn key(key: Key, modifiers: Modifiers) -> Vec<Event> {
    let ev = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
    vec![ev(true), ev(false)]
}

/// Cmd on macOS, Ctrl elsewhere, as egui reports it.
fn cmd() -> Modifiers {
    if crate::shortcuts::platform() == figcraft_engine::keymap::Platform::Mac {
        Modifiers::MAC_CMD | Modifiers::COMMAND
    } else {
        Modifiers::CTRL | Modifiers::COMMAND
    }
}

fn settle(u: &mut Ui) {
    for _ in 0..4 {
        u.frame(vec![]);
    }
}

fn slot(btn: NodeId) -> Slot {
    Slot { node: btn, k: 0, path: vec![0] }
}

/// The background the button's Open overlay action has now.
fn background(u: &Ui, btn: NodeId) -> Option<Color> {
    match u.app.session.doc().unwrap().node(btn).unwrap().interactions[0].actions.first() {
        Some(Action::OpenOverlay { background, .. }) => *background,
        other => panic!("not an Open overlay action: {other:?}"),
    }
}

fn undo_steps(u: &Ui) -> usize {
    u.app.session.ds().unwrap().history.undo.len()
}

fn click(u: &mut Ui, p: Pos2) {
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
}

fn rect_of(u: &Ui, id: Id) -> Rect {
    u.ctx.read_response(id).unwrap_or_else(|| panic!("nothing drawn as {id:?}")).rect
}

/// The middle of the background row's swatch: the control named "Color" on the hex field's row,
/// before it.
fn swatch(u: &mut Ui, btn: NodeId) -> Pos2 {
    let hex = rect_of(u, slot(btn).id("proto_ovbg").with("click"));
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    nodes
        .iter()
        .map(|(_, n)| n)
        .filter(|n| n.label() == Some("Color") && n.role() != Role::Unknown)
        .filter_map(|n| n.bounds())
        .map(|b| pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
        .find(|p| (p.y - hex.center().y).abs() < hex.height() / 2.0 && p.x < hex.min.x)
        .expect("a swatch before the background's hex field")
}

#[test]
fn the_swatch_opens_the_picker_and_a_picked_colour_shows_behind_the_overlay() {
    let (mut u, a, o, btn) = setup();
    let steps = undo_steps(&u);
    let at = swatch(&mut u, btn);
    click(&mut u, at);
    let target = target(&u, btn);
    assert_eq!(u.app.ui.picker, Some(target.clone()), "the swatch opens the picker on this background");
    settle(&mut u);
    assert_eq!(u.app.ui.picker, Some(target), "it stays open while the layer is selected");
    assert_eq!(undo_steps(&u), steps, "opening it changes nothing");

    // A colour typed into the picker's hex field keeps the background's alpha.
    let hex = rect_of(&u, Id::unique("cp_hex").with("click"));
    click(&mut u, hex.center());
    u.frame(vec![Event::Text("FF0000".into())]);
    let enter = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    u.frame(vec![enter(true), enter(false)]);
    settle(&mut u);
    let red = background(&u, btn).expect("still a background");
    assert_eq!(red.to_rgba8(), Color::new(1.0, 0.0, 0.0, dim().a).to_rgba8());
    assert_eq!(undo_steps(&u), steps + 1, "one undo step");

    // A drag of the picker's alpha changes only the alpha, as one more step.
    let alpha = rect_of(&u, Id::unique("cp_a").with("lead")).center();
    drag(&mut u, alpha, 30.0, |_| {});
    let more = background(&u, btn).expect("still a background");
    assert!(more.a > red.a, "the alpha went up: {} then {}", red.a, more.a);
    assert_eq!(more.with_alpha(1.0).to_rgba8(), red.with_alpha(1.0).to_rgba8(), "the colour stays");
    assert_eq!(undo_steps(&u), steps + 2);

    // The presenter's backdrop behind the opened overlay is the picked one.
    crate::colorpicker::close(&mut u.app);
    u.app.run("proto.present", json!({"start": a}));
    u.frame(vec![]);
    let hot = u.app.ui.present.as_ref().map(crate::present::Presenter::inspect).unwrap()["hotspots"][0]["rect"].clone();
    let n = |i: usize| hot[i].as_f64().unwrap() as f32;
    click(&mut u, Rect::from_min_max(pos2(n(0), n(1)), pos2(n(2), n(3))).center());
    let p = u.app.ui.present.as_ref().unwrap();
    assert_eq!(p.overlays.iter().map(|ov| (ov.id, ov.background)).collect::<Vec<_>>(), vec![(o, Some(more))]);
}

#[test]
fn a_scrub_of_the_opacity_applies_while_dragging_and_undoes_in_one_step() {
    let (mut u, _, _, btn) = setup();
    let steps = undo_steps(&u);
    let from = opacity_lead(&u, btn);
    let mut seen = Vec::new();
    drag(&mut u, from, 40.0, |u| seen.push(background(u, btn).map(|c| c.a)));
    let live = seen.iter().flatten().copied().filter(|a| *a > dim().a).count();
    assert!(live > 1, "the alpha rises while the pointer moves: {seen:?}");
    let after = background(&u, btn).expect("still a background");
    assert!(after.a > dim().a, "{} then {}", dim().a, after.a);
    assert_eq!(after.with_alpha(1.0).to_rgba8(), dim().with_alpha(1.0).to_rgba8(), "only the alpha changed");
    assert_eq!(undo_steps(&u), steps + 1, "the whole drag is one undo step");
    assert!(u.app.session.undo().unwrap());
    assert_eq!(background(&u, btn).map(|c| c.to_rgba8()), Some(dim().to_rgba8()), "one undo restores it");
}

/// Close the interaction editor under a scrub: by Escape, or from elsewhere (the control
/// channel's `protoEditor: null`, a press on the canvas), which the next frame sees.
fn close_editor(u: &mut Ui, by_escape: bool, then: Vec<Event>) {
    if by_escape {
        u.frame([key(Key::Escape, Modifiers::NONE), then].concat());
    } else {
        crate::proto_panel::open_editor(&u.ctx, None);
        u.frame(then);
    }
    assert_eq!(crate::proto_panel::editor(&u.ctx), None, "the editor closed (Escape: {by_escape})");
}

/// An opacity scrub cut short by its editor closing with the button still down is its own undo
/// step at once: the undo key in the very next input undoes just the scrub.
#[test]
fn undo_right_after_the_editor_closes_under_a_scrub_undoes_the_scrub() {
    for by_escape in [true, false] {
        let (mut u, _, _, btn) = setup();
        let steps = undo_steps(&u);
        let (from, _) = start_scrub(&mut u, btn);
        // Escape and the undo key in one batch; or the undo key in the frame after the close.
        close_editor(&mut u, by_escape, key(Key::Z, cmd()));
        assert!(u.app.session.ds().unwrap().interaction.is_none(), "the scrub was finished (Escape: {by_escape})");
        assert_eq!(background(&u, btn).map(|c| c.to_rgba8()), Some(dim().to_rgba8()), "the scrub undone (Escape: {by_escape})");
        assert_eq!(undo_steps(&u), steps, "nothing older undone (Escape: {by_escape})");
        u.frame(vec![pointer(pos2(from.x + 40.0, from.y), false)]);
    }
}

/// Show/Hide UI during a held scrub stops drawing its row while the editor stays open: undo on
/// the first hidden frame undoes the scrub, not an older edit.
#[test]
fn undo_on_the_first_frame_the_interface_is_hidden_undoes_the_scrub() {
    let (mut u, _, _, btn) = setup();
    let steps = undo_steps(&u);
    let (from, _) = start_scrub(&mut u, btn);
    u.frame(key(Key::Backslash, cmd()));
    assert!(u.app.session.ds().unwrap().view.ui_hidden, "the interface is hidden");
    assert_eq!(crate::proto_panel::editor(&u.ctx), Some((btn, 0)), "the editor is still the open one");
    u.frame(key(Key::Z, cmd()));
    assert!(u.app.session.ds().unwrap().interaction.is_none(), "the scrub was finished");
    assert_eq!(background(&u, btn).map(|c| c.to_rgba8()), Some(dim().to_rgba8()), "the scrub undone");
    assert_eq!(undo_steps(&u), steps, "nothing older undone");
    u.frame(vec![pointer(pos2(from.x + 40.0, from.y), false)]);
}

/// Another window's frame during a held scrub (a detached window on another file redrawing) says
/// nothing of the scrub's row: the drag stays one undo step.
#[test]
fn another_windows_frame_leaves_a_held_scrub_alone() {
    let (mut u, _, _, btn) = setup();
    u.app.session.execute("file.new", &json!({"name": "Other"})).unwrap();
    u.app.session.active = 0;
    settle(&mut u);
    let steps = undo_steps(&u);
    let (from, _) = start_scrub(&mut u, btn);
    for k in 6..=10 {
        // The other window draws its file between this one's frames.
        u.app.session.active = 1;
        let id = egui::ViewportId::from_hash_of("other window");
        let mut other = egui::RawInput { viewport_id: id, ..Default::default() };
        other.viewports.insert(id, egui::ViewportInfo::default());
        let _ = u.ctx.run_ui(other, |ui| {
            crate::proto_panel::finish_lost_scrub(&mut u.app, ui.ctx(), false);
            crate::proto_panel::finish_lost_scrub(&mut u.app, ui.ctx(), true);
        });
        u.app.session.active = 0;
        u.frame(vec![Event::PointerMoved(pos2(from.x + 8.0 * k as f32, from.y))]);
    }
    let held = background(&u, btn).expect("a background").a;
    u.frame(vec![pointer(pos2(from.x + 80.0, from.y), false)]);
    settle(&mut u);
    assert!(u.app.session.ds().unwrap().interaction.is_none());
    assert_eq!(undo_steps(&u), steps + 1, "the whole drag is one undo step");
    assert!(held > dim().a);
    assert!(u.app.session.undo().unwrap());
    assert_eq!(background(&u, btn).map(|c| c.to_rgba8()), Some(dim().to_rgba8()), "one undo restores it");
}

/// The next edit after the editor closes under a scrub gets its own undo step.
#[test]
fn an_edit_right_after_the_editor_closes_under_a_scrub_gets_its_own_step() {
    for by_escape in [true, false] {
        let (mut u, _, _, btn) = setup();
        let steps = undo_steps(&u);
        let (from, scrubbed) = start_scrub(&mut u, btn);
        close_editor(&mut u, by_escape, vec![]);
        u.app.run("node.set", json!({"ids": [btn], "props": {"name": "Open menu"}}));
        assert_eq!(undo_steps(&u), steps + 2, "the scrub and the edit (Escape: {by_escape})");
        assert!(u.app.session.undo().unwrap());
        assert_eq!(background(&u, btn).map(|c| c.a), Some(scrubbed), "undoing the edit keeps the scrub (Escape: {by_escape})");
        assert!(u.app.session.undo().unwrap());
        assert_eq!(background(&u, btn).map(|c| c.to_rgba8()), Some(dim().to_rgba8()));
        u.frame(vec![pointer(pos2(from.x + 40.0, from.y), false)]);
    }
}

/// A scrub held while another file with the same layer and action comes to the front stays in
/// its own file: it is finished there as one step, and the other file's field takes none of it.
#[test]
fn a_scrub_held_across_a_file_switch_stays_in_its_file() {
    let (mut u, _, _, btn) = setup();
    let steps = undo_steps(&u);
    let (from, scrubbed) = start_scrub(&mut u, btn);
    u.app.run("file.new", json!({"name": "Other"}));
    let (_, _, other) = build(&mut u.app.session);
    assert_eq!(other, btn, "the same layer id in the other file");
    let other_steps = undo_steps(&u);
    open_editor(&mut u, btn);
    // The pointer goes on moving and lets go over the other file's field.
    for k in 6..=10 {
        u.frame(vec![Event::PointerMoved(pos2(from.x + 8.0 * k as f32, from.y))]);
    }
    u.frame(vec![pointer(pos2(from.x + 80.0, from.y), false)]);
    settle(&mut u);
    assert_eq!(background(&u, btn).map(|c| c.to_rgba8()), Some(dim().to_rgba8()), "the other file's background is untouched");
    assert_eq!(undo_steps(&u), other_steps, "and its history");
    assert!(u.app.session.ds().unwrap().interaction.is_none());
    let first = &u.app.session.docs[0];
    let Some(Action::OpenOverlay { background: Some(bg), .. }) = first.doc.node(btn).unwrap().interactions[0].actions.first() else {
        panic!("the first file's action")
    };
    assert_eq!(bg.a, scrubbed, "the first file keeps the scrub it made");
    assert!(first.interaction.is_none(), "finished in its own file");
    assert_eq!(first.history.undo.len(), steps + 1, "as one undo step");
}

/// Another action moved into the picker's place dismisses it rather than taking its colours.
#[test]
fn the_picker_closes_when_another_action_takes_its_place() {
    // Another overlay, and one the same as the picker's but for its background.
    for same_but_background in [false, true] {
        let (mut u, a, _, btn) = setup();
        let red = Color::from_hex("#FF000080").unwrap();
        let second = match u.app.session.doc().unwrap().node(btn).unwrap().interactions[0].actions[0].clone() {
            Action::OpenOverlay { dest, position, close_on_outside, offset, anchor, .. } => Action::OpenOverlay {
                dest: if same_but_background { dest } else { a },
                position,
                close_on_outside,
                background: Some(red),
                offset,
                anchor,
            },
            other => panic!("{other:?}"),
        };
        u.app.run("proto.action.add", json!({"id": btn, "index": 0, "action": second}));
        settle(&mut u);
        let at = swatch(&mut u, btn);
        click(&mut u, at);
        assert_eq!(u.app.ui.picker, Some(target(&u, btn)));
        u.app.run("proto.action.move", json!({"id": btn, "index": 0, "path": [0], "to": 1}));
        settle(&mut u);
        assert_eq!(u.app.ui.picker, None, "the picker was for the action that moved away (same but background: {same_but_background})");
        let actions = u.app.session.doc().unwrap().node(btn).unwrap().interactions[0].actions.clone();
        let bg = |i: usize| match &actions[i] {
            Action::OpenOverlay { background, .. } => background.map(|c| c.to_rgba8()),
            other => panic!("{other:?}"),
        };
        assert_eq!((bg(0), bg(1)), (Some(red.to_rgba8()), Some(dim().to_rgba8())), "both keep their own backgrounds");
    }
}

/// The picker's eyedropper samples the canvas for the overlay background: the press on the canvas
/// doesn't close the interaction editor, and with it the picker, before the colour arrives.
#[test]
fn the_pickers_eyedropper_colours_the_overlay_background() {
    let (mut u, _, _, btn) = setup();
    u.app.run("node.set", json!({"ids": [btn], "props": {"fill": "#3366FF"}}));
    settle(&mut u);
    let at = swatch(&mut u, btn);
    click(&mut u, at);
    assert_eq!(u.app.ui.picker, Some(target(&u, btn)));
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let b = nodes
        .iter()
        .map(|(_, n)| n)
        .find(|n| n.role() == Role::Button && n.label() == Some("Pick color (I)"))
        .and_then(|n| n.bounds())
        .expect("the eyedropper button");
    click(&mut u, pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32));
    assert!(u.app.session.tool.pick_only, "the eyedropper is sampling for the picker");
    // On the blue button, in the frame the editor sits beside.
    let on_blue = u.app.to_screen(80.0, 40.0);
    click(&mut u, on_blue);
    settle(&mut u);
    assert_eq!(background(&u, btn).map(|c| c.with_alpha(1.0).to_hex()), Some("3366FF".to_string()), "the backdrop takes the sampled colour");
    assert_eq!(crate::proto_panel::editor(&u.ctx), Some((btn, 0)), "the editor stays open");
    assert!(matches!(u.app.ui.picker, Some(PickerTarget::OverlayBackground { .. })), "and its picker");
}

#[test]
fn the_picker_closes_with_its_editor() {
    let (mut u, _, _, btn) = setup();
    let at = swatch(&mut u, btn);
    click(&mut u, at);
    assert_eq!(u.app.ui.picker, Some(target(&u, btn)));
    crate::proto_panel::open_editor(&u.ctx, None);
    settle(&mut u);
    assert_eq!(u.app.ui.picker, None, "no picker for an editor that is gone");
}

#[test]
fn the_picker_stays_with_its_file() {
    let (mut u, _, _, btn) = setup();
    let at = swatch(&mut u, btn);
    click(&mut u, at);
    let first = target(&u, btn);
    assert_eq!(u.app.ui.picker, Some(first.clone()));
    // Another file with the same layers, the same one selected and its editor open on the same
    // interaction.
    u.app.run("file.new", json!({"name": "Other"}));
    let (_, _, other) = build(&mut u.app.session);
    assert_eq!(other, btn, "the same layer id in the other file");
    open_editor(&mut u, btn);
    assert_eq!(u.app.ui.picker, None, "the picker of the first file closed");
    assert_eq!(background(&u, btn).map(|c| c.to_rgba8()), Some(dim().to_rgba8()), "this file's background is untouched");
}

/// Press at `from`, move `dx` points right in steps (calling `during` after each), and let go.
fn drag(u: &mut Ui, from: Pos2, dx: f32, mut during: impl FnMut(&Ui)) {
    let press = |p, pressed| Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    u.frame(vec![Event::PointerMoved(from), press(from, true)]);
    for k in 1..=10 {
        u.frame(vec![Event::PointerMoved(pos2(from.x + dx * k as f32 / 10.0, from.y))]);
        during(u);
    }
    let to = pos2(from.x + dx, from.y);
    u.frame(vec![Event::PointerMoved(to), press(to, false)]);
    u.frame(vec![]);
}
