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
use crate::plugin_panel_tests::draw_window;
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
    PickerTarget::OverlayBackground {
        slot: slot(btn),
        document: u.app.session.ds().unwrap().uid,
        owner: crate::colorpicker::OverlayOwner::for_slot(&u.app, &slot(btn)).unwrap(),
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
    background_in(u.app.session.doc().unwrap(), btn)
}

/// The background the button's Open overlay action has in `doc`.
fn background_in(doc: &figcraft_doc::Document, btn: NodeId) -> Option<Color> {
    match doc.node(btn).unwrap().interactions[0].actions.first() {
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
    let opened = target(&u, btn);
    assert_eq!(u.app.ui.picker, Some(opened.clone()), "the swatch opens the picker on this background");
    settle(&mut u);
    assert_eq!(u.app.ui.picker, Some(opened), "it stays open while the layer is selected");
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
    assert_eq!(u.app.ui.picker, Some(target(&u, btn)), "the picker stays open through its own edit");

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

/// A detached window on another file, its Prototype panel showing with nothing selected, redraws
/// during a held scrub: it neither closes this window's editor nor ends the scrub, so the row goes
/// on responding until the release and the drag stays one undo step.
#[test]
fn a_detached_windows_frames_leave_a_held_scrub_alone() {
    let (mut u, _, _, btn) = setup();
    let first = u.app.session.active;
    u.ctx.set_embed_viewports(false);
    let win = crate::windows::open(&mut u.app, &u.ctx, None, None, None).unwrap();
    u.app.run("doc.switch", json!({"index": first})).unwrap();
    open_editor(&mut u, btn);
    let steps = undo_steps(&u);
    let (from, mut last) = start_scrub(&mut u, btn);
    for k in 1..=5 {
        draw_window(&mut u, win);
        u.frame(vec![Event::PointerMoved(pos2(from.x + 40.0 + 4.0 * k as f32, from.y))]);
        let now = background(&u, btn).expect("a background").a;
        assert!(now > last, "the row goes on responding after the other window's frame: {last} then {now}");
        last = now;
    }
    assert_eq!(crate::proto_panel::editor(&u.ctx), Some((btn, 0)), "this window's editor stays open");
    u.frame(vec![pointer(pos2(from.x + 60.0, from.y), false)]);
    settle(&mut u);
    assert!(u.app.session.ds().unwrap().interaction.is_none());
    assert_eq!(undo_steps(&u), steps + 1, "the whole drag is one undo step");
    assert!(u.app.session.undo().unwrap());
    assert_eq!(background(&u, btn).map(|c| c.to_rgba8()), Some(dim().to_rgba8()), "one undo restores it");
}

#[test]
fn a_detached_windows_control_requests_leave_a_held_scrub_alone() {
    let (mut u, _, _, btn) = setup();
    let first = u.app.session.active;
    u.ctx.set_embed_viewports(false);
    let win = crate::windows::open(&mut u.app, &u.ctx, None, None, None).unwrap();
    let (_, _, other) = build(&mut u.app.session);
    u.app.run("doc.switch", json!({"index": first})).unwrap();
    open_editor(&mut u, btn);
    let steps = undo_steps(&u);
    let (from, _) = start_scrub(&mut u, btn);

    // Hidden-window requests run with its file and the root egui context.
    crate::windows::as_window(&mut u.app, win, |app| {
        let mut control = |method, params| crate::control::handle(app, &u.ctx, method, &params).unwrap();
        control("ui.set", json!({"protoEditor": [other, 0]}));
        control("ui.key", json!({"key": "Escape"}));
        control("ui.set", json!({"protoEditor": [other, 0]}));
        control("ui.menu.invoke", json!({"id": "edit.delete"}));
        assert!(app.session.doc().unwrap().node(other).expect("only the interaction was deleted").interactions.is_empty());
    })
    .unwrap();
    assert_eq!(crate::proto_panel::editor(&u.ctx), Some((btn, 0)), "the original editor stays open");
    assert!(u.app.session.ds().unwrap().interaction.is_some(), "the original drag is still held");
    u.frame(vec![Event::PointerMoved(pos2(from.x + 60.0, from.y))]);
    u.frame(vec![pointer(pos2(from.x + 60.0, from.y), false)]);
    assert_eq!(undo_steps(&u), steps + 1);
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

/// Escape closes one of the picker's dropdowns first, then the picker, leaving its editor open with
/// the action expanded; the next Escape closes the editor.
#[test]
fn escape_closes_the_picker_before_its_editor() {
    let (mut u, _, _, btn) = setup();
    let at = swatch(&mut u, btn);
    click(&mut u, at);
    settle(&mut u);
    assert_eq!(u.app.ui.picker, Some(target(&u, btn)));
    // The colour model dropdown, its value the model it shows.
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let b = nodes
        .iter()
        .map(|(_, n)| n)
        .find(|n| n.role() == Role::ComboBox && n.value() == Some("Hex"))
        .and_then(|n| n.bounds())
        .expect("the colour model dropdown");
    click(&mut u, pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32));
    assert!(egui::Popup::is_any_open(&u.ctx), "the dropdown is open");
    u.frame(key(Key::Escape, Modifiers::NONE));
    settle(&mut u);
    assert!(!egui::Popup::is_any_open(&u.ctx), "the first Escape closes the dropdown");
    assert_eq!(u.app.ui.picker, Some(target(&u, btn)), "and leaves the picker open");
    assert_eq!(crate::proto_panel::editor(&u.ctx), Some((btn, 0)), "and its editor");
    u.frame(key(Key::Escape, Modifiers::NONE));
    settle(&mut u);
    assert_eq!(u.app.ui.picker, None, "the first Escape closes the picker");
    assert_eq!(crate::proto_panel::editor(&u.ctx), Some((btn, 0)), "and leaves the editor open");
    let expanded: Option<Vec<usize>> = u.ctx.data(|d| d.get_temp(Id::unique(("proto_open_action", btn, 0usize))));
    assert_eq!(expanded, Some(vec![0]), "with its action expanded");
    u.frame(key(Key::Escape, Modifiers::NONE));
    assert_eq!(crate::proto_panel::editor(&u.ctx), None, "the second Escape closes the editor");
}

/// Both Show/Hide UI and a window too narrow for the panel hide the open interaction editor.
#[test]
fn the_picker_closes_when_its_editor_is_hidden() {
    for hide_ui in [true, false] {
        let (mut u, _, _, btn) = setup();
        let at = swatch(&mut u, btn);
        click(&mut u, at);
        assert_eq!(u.app.ui.picker, Some(target(&u, btn)));
        if hide_ui {
            u.frame(key(Key::Backslash, cmd()));
            assert!(u.app.session.ds().unwrap().view.ui_hidden);
        } else {
            u.screen.x = 600.0;
            u.frame(vec![]);
            assert!(u.app.ui.narrow && u.app.ui.right_panel_rect.is_none());
        }
        assert_eq!(crate::proto_panel::editor(&u.ctx), Some((btn, 0)), "the editor stays open");
        assert_eq!(u.app.ui.picker, None, "the hidden editor's picker closes");
        assert_eq!(background(&u, btn).map(|c| c.to_rgba8()), Some(dim().to_rgba8()));
    }
}

/// An edit of the picker's action made elsewhere, even one that changes only its background,
/// dismisses the picker rather than have it write over that edit.
#[test]
fn the_picker_closes_when_its_action_is_replaced_elsewhere() {
    let (mut u, _, _, btn) = setup();
    let at = swatch(&mut u, btn);
    click(&mut u, at);
    assert_eq!(u.app.ui.picker, Some(target(&u, btn)));
    let blue = Color::from_hex("#0000FF80").unwrap();
    let mut action = u.app.session.doc().unwrap().node(btn).unwrap().interactions[0].actions[0].clone();
    let Action::OpenOverlay { background: bg, .. } = &mut action else { panic!("{action:?}") };
    *bg = Some(blue);
    u.app.run("proto.action.set", json!({"ids": [btn], "index": 0, "path": [0], "action": action})).unwrap();
    settle(&mut u);
    assert_eq!(u.app.ui.picker, None, "a background set elsewhere dismisses the picker");
    assert_eq!(background(&u, btn).map(|c| c.to_rgba8()), Some(blue.to_rgba8()), "and is kept");
}

/// The picker's interaction removed, and another moved into its index, dismisses it rather than
/// leave it editing the other.
#[test]
fn the_picker_closes_when_its_interaction_is_removed() {
    let (mut u, _, _, btn) = setup();
    // Even the action's background is identical in the interaction that moves into its slot.
    let action = u.app.session.doc().unwrap().node(btn).unwrap().interactions[0].actions[0].clone();
    u.app.run("proto.interaction.add", json!({"id": btn, "trigger": {"type": "onClick"}, "action": action})).unwrap();
    settle(&mut u);
    let at = swatch(&mut u, btn);
    click(&mut u, at);
    assert_eq!(u.app.ui.picker, Some(target(&u, btn)));
    u.app.run("proto.interaction.remove", json!({"ids": [btn], "index": 0})).unwrap();
    settle(&mut u);
    assert_eq!(u.app.ui.picker, None, "the picker was for the interaction removed");
    assert_eq!(background(&u, btn).map(|c| c.to_rgba8()), Some(dim().to_rgba8()), "the one now in its place keeps its own background");
}

/// The picker's interaction removed and an identical one added before the next redraw leaves the
/// list as it was by value, but the picker's interaction is gone: it closes all the same.
#[test]
fn the_picker_closes_when_an_identical_interaction_replaces_its_own() {
    let (mut u, _, _, btn) = setup();
    let action = u.app.session.doc().unwrap().node(btn).unwrap().interactions[0].actions[0].clone();
    let add = json!({"id": btn, "trigger": {"type": "onClick"}, "action": action});
    u.app.run("proto.interaction.add", add.clone()).unwrap();
    settle(&mut u);
    let at = swatch(&mut u, btn);
    click(&mut u, at);
    assert_eq!(u.app.ui.picker, Some(target(&u, btn)));
    let before = u.app.session.doc().unwrap().node(btn).unwrap().interactions.clone();
    u.app.run("proto.interaction.remove", json!({"ids": [btn], "index": 0})).unwrap();
    u.app.run("proto.interaction.add", add).unwrap();
    assert_eq!(u.app.session.doc().unwrap().node(btn).unwrap().interactions, before, "equal by value");
    settle(&mut u);
    assert_eq!(u.app.ui.picker, None, "the picker was for the interaction removed");
    assert_eq!(background(&u, btn).map(|c| c.to_rgba8()), Some(dim().to_rgba8()), "the one now in its place keeps its own background");
}

/// With two layers edited together, the picker writes to both: an identical interaction replacing
/// the picker's own on the second layer closes it too.
#[test]
fn the_picker_closes_when_another_selected_layers_interaction_is_replaced() {
    let (mut u, a, _, btn) = setup();
    let action = u.app.session.doc().unwrap().node(btn).unwrap().interactions[0].actions[0].clone();
    let add = |id: NodeId| json!({"id": id, "trigger": {"type": "onClick"}, "action": action});
    let other = id(u.app.run("shape.rectangle", json!({"x": 200, "y": 20, "width": 120, "height": 40, "parent": a})).unwrap());
    for (id, n) in [(btn, 1), (other, 2)] {
        for _ in 0..n {
            u.app.run("proto.interaction.add", add(id)).unwrap();
        }
    }
    u.app.run("select.set", json!({"ids": [btn, other]})).unwrap();
    settle(&mut u);
    let at = swatch(&mut u, btn);
    click(&mut u, at);
    assert_eq!(u.app.ui.picker, Some(target(&u, btn)));
    u.app.run("proto.interaction.remove", json!({"ids": [other], "index": 0})).unwrap();
    u.app.run("proto.interaction.add", add(other)).unwrap();
    settle(&mut u);
    assert_eq!(u.app.ui.picker, None, "the picker was for the interaction removed");
    let backgrounds: Vec<_> = u.app.session.doc().unwrap().node(other).unwrap().interactions.iter().map(|i| i.actions[0].clone()).collect();
    assert!(
        backgrounds.iter().all(|act| matches!(act, Action::OpenOverlay { background: Some(c), .. } if c.to_rgba8() == dim().to_rgba8())),
        "the second layer's interactions keep their backgrounds"
    );
}

/// Another action moved into the slot during a held opacity scrub ends the scrub there: the rest
/// of the drag leaves the newcomer's opacity alone, and the scrubbed action keeps what it got. The
/// reorder is an undo step of its own, also when the newcomer (a Back action) has no opacity row.
#[test]
fn a_reorder_during_a_held_scrub_leaves_the_newcomer_alone() {
    for back in [false, true] {
        let (mut u, a, _, btn) = setup();
        let red = Color::from_hex("#FF000080").unwrap();
        let Action::OpenOverlay { position, close_on_outside, offset, anchor, .. } =
            u.app.session.doc().unwrap().node(btn).unwrap().interactions[0].actions[0].clone()
        else {
            panic!("not an Open overlay action")
        };
        let second =
            if back { Action::Back } else { Action::OpenOverlay { dest: a, position, close_on_outside, background: Some(red), offset, anchor } };
        u.app.run("proto.action.add", json!({"id": btn, "index": 0, "action": second}));
        settle(&mut u);
        let steps = undo_steps(&u);
        let (from, scrubbed) = start_scrub(&mut u, btn);
        u.app.run("proto.action.move", json!({"id": btn, "index": 0, "path": [0], "to": 1})).unwrap();
        for k in 6..=10 {
            u.frame(vec![Event::PointerMoved(pos2(from.x + 8.0 * k as f32, from.y))]);
        }
        u.frame(vec![pointer(pos2(from.x + 80.0, from.y), false)]);
        settle(&mut u);
        assert!(u.app.session.ds().unwrap().interaction.is_none(), "the scrub was finished (Back: {back})");
        // The two actions' backgrounds, in order (none for Back).
        let backgrounds = |u: &Ui| -> Vec<Option<[u8; 4]>> {
            let actions = &u.app.session.doc().unwrap().node(btn).unwrap().interactions[0].actions;
            actions
                .iter()
                .map(|act| match act {
                    Action::OpenOverlay { background, .. } => background.map(|c| c.to_rgba8()),
                    Action::Back => None,
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        let red = (!back).then(|| red.to_rgba8());
        let (scrubbed, dim) = (Some(dim().with_alpha(scrubbed).to_rgba8()), Some(dim().to_rgba8()));
        assert_eq!(backgrounds(&u), vec![red, scrubbed], "the newcomer keeps its opacity, the scrubbed one its scrub (Back: {back})");
        assert_eq!(undo_steps(&u), steps + 2, "the scrub and the reorder (Back: {back})");
        assert!(u.app.session.undo().unwrap());
        assert_eq!(backgrounds(&u), vec![scrubbed, red], "the first undo restores the order and keeps the scrub (Back: {back})");
        assert!(u.app.session.undo().unwrap());
        assert_eq!(backgrounds(&u), vec![dim, red], "the second restores the opacity (Back: {back})");
    }
}

/// Independent control requests between frames each keep their place in the scrub's undo history.
#[test]
fn control_renames_during_a_held_scrub_undo_independently() {
    let (mut u, a, o, btn) = setup();
    let steps = undo_steps(&u);
    let (from, scrubbed) = start_scrub(&mut u, btn);
    for (node, name) in [(a, "First"), (o, "Second")] {
        let request = json!({"command": "node.set", "params": {"ids": [node], "props": {"name": name}}});
        crate::control::handle(&mut u.app, &u.ctx, "engine.execute", &request).unwrap();
    }
    for k in 6..=10 {
        u.frame(vec![Event::PointerMoved(pos2(from.x + 8.0 * k as f32, from.y))]);
    }
    u.frame(vec![pointer(pos2(from.x + 80.0, from.y), false)]);
    settle(&mut u);
    assert!(background(&u, btn).unwrap().a > scrubbed, "the drag continued after the renames");
    assert!(u.app.session.ds().unwrap().interaction.is_none(), "the scrub was finished");
    for (first, second, alpha) in [("First", "Second", scrubbed), ("First", "O", scrubbed), ("A", "O", scrubbed), ("A", "O", dim().a)] {
        assert!(u.app.session.undo().unwrap());
        let doc = u.app.session.doc().unwrap();
        assert_eq!((doc.node(a).unwrap().name.as_str(), doc.node(o).unwrap().name.as_str(), background(&u, btn).unwrap().a), (first, second, alpha));
    }
    assert_eq!(undo_steps(&u), steps);
}

#[test]
fn control_batch_switching_tabs_during_a_held_scrub_keeps_renames_separate() {
    let (mut u, a, _, btn) = setup();
    let original = u.app.session.ds().unwrap().uid;
    let first = u.app.session.active;
    u.app.run("file.new", json!({"name": "Other"})).unwrap();
    let other = u.app.session.active;
    u.app.run("doc.switch", json!({"index": first})).unwrap();
    open_editor(&mut u, btn);
    let steps = undo_steps(&u);
    let (_, scrubbed) = start_scrub(&mut u, btn);

    let rename = |name: &str| json!({"command": "node.set", "params": {"ids": [a], "props": {"name": name}}});
    let batch = json!({"command": "command.batch", "params": {"commands": [rename("First"), {"command": "doc.switch", "params": {"index": other}}]}});
    crate::control::handle(&mut u.app, &u.ctx, "engine.execute", &batch).unwrap();
    let mut second = rename("Second");
    second["document"] = json!(original);
    crate::control::handle(&mut u.app, &u.ctx, "engine.execute", &second).unwrap();
    assert_eq!(u.app.session.active, other);
    u.app.run("doc.switch", json!({"index": first})).unwrap();
    for (name, alpha) in [("First", scrubbed), ("A", scrubbed), ("A", dim().a)] {
        assert!(u.app.session.undo().unwrap());
        assert_eq!(u.app.session.doc().unwrap().node(a).unwrap().name, name);
        assert_eq!(background(&u, btn).unwrap().a, alpha);
    }
    assert_eq!(undo_steps(&u), steps);
}

#[test]
fn marking_a_comment_read_during_a_held_scrub_survives_undo() {
    let (mut u, _, _, btn) = setup();
    u.app.run("comment.add", json!({"x": 0, "y": 0, "text": "Check opacity", "author": "Sam"})).unwrap();
    let unread = |u: &Ui| u.app.session.doc().unwrap().comments[0].is_unread("You");
    assert!(unread(&u));
    let steps = undo_steps(&u);
    let (from, _) = start_scrub(&mut u, btn);
    crate::control::handle(&mut u.app, &u.ctx, "engine.execute", &json!({"command": "comment.markRead"})).unwrap();
    u.frame(vec![pointer(pos2(from.x + 40.0, from.y), false)]);
    assert!(u.app.session.undo().unwrap());
    assert!(!unread(&u));
    assert_eq!(background(&u, btn).unwrap().a, dim().a);
    assert_eq!(undo_steps(&u), steps);
}

/// In a live file the receipt goes out apart from the scrub: undo takes back only the opacity, for
/// the other person in the session too.
#[test]
fn a_comment_read_during_a_held_scrub_stays_read_through_live_undo() {
    let mut s = Session::new();
    let (_, _, btn) = build(&mut s);
    s.execute("comment.add", &json!({"x": 0, "y": 0, "text": "Check opacity", "author": "Sam"})).unwrap();
    let mut peer = crate::live_tests::share_with_peer(&mut s);
    let mut u = Ui::new(s);
    settle(&mut u);
    assert!(u.app.session.ds().is_ok_and(|d| u.app.session.live_doc(d.uid)), "the synced file is in front");
    u.app.ui.right_tab = crate::RightTab::Prototype;
    u.app.run("select.set", json!({"ids": [btn]})).unwrap();
    open_editor(&mut u, btn);
    // Whether the comment is unread and the overlay's opacity, for each person.
    let seen = |u: &Ui, peer: &mut Session| {
        peer.live_poll();
        [u.app.session.doc().unwrap(), peer.doc().unwrap()].map(|doc| (doc.comments[0].is_unread("You"), background_in(doc, btn).unwrap().a))
    };
    assert_eq!(seen(&u, &mut peer), [(true, dim().a); 2]);
    let (from, scrubbed) = start_scrub(&mut u, btn);
    crate::control::handle(&mut u.app, &u.ctx, "engine.execute", &json!({"command": "comment.markRead", "params": {"author": "You"}})).unwrap();
    u.frame(vec![pointer(pos2(from.x + 40.0, from.y), false)]);
    settle(&mut u);
    assert_eq!(seen(&u, &mut peer), [(false, scrubbed); 2], "both see the receipt and the scrub");
    assert!(u.app.session.undo().unwrap());
    settle(&mut u);
    assert_eq!(seen(&u, &mut peer), [(false, dim().a); 2], "the opacity is back and the comment stays read for both");
}

/// A control request that deletes the page a held scrub is on is undone from the page shown
/// after it, not from an unrelated page.
#[test]
fn a_page_deleted_during_a_held_scrub_is_undone_from_the_page_shown_after() {
    let mut s = Session::new();
    let (_, _, btn) = build(&mut s);
    let scrubbed_on = s.page().unwrap();
    let others = [(); 2].map(|_| id(s.execute("page.add", &json!({})).unwrap()));
    s.execute("page.select", &json!({"id": scrubbed_on})).unwrap();
    s.execute("select.set", &json!({"ids": [btn]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Prototype;
    open_editor(&mut u, btn);
    let (from, _) = start_scrub(&mut u, btn);
    crate::control::handle(&mut u.app, &u.ctx, "engine.execute", &json!({"command": "page.delete", "params": {"id": scrubbed_on}})).unwrap();
    u.frame(vec![pointer(pos2(from.x + 40.0, from.y), false)]);
    settle(&mut u);
    let landed = u.app.session.page().unwrap();
    assert!(others.contains(&landed), "another page shows");
    let unrelated = others.into_iter().find(|p| *p != landed).unwrap();
    let undo_on = |u: &mut Ui, page: NodeId| {
        u.app.run("page.select", json!({"id": page})).unwrap();
        u.app.run("edit.undo", json!({})).unwrap()["undone"].as_bool().unwrap()
    };
    assert!(!undo_on(&mut u, unrelated), "an unrelated page has nothing to take back");
    assert!(!u.app.session.doc().unwrap().pages.contains(&scrubbed_on));
    assert!(undo_on(&mut u, landed), "the page shown after the deletion takes it back");
    assert!(u.app.session.doc().unwrap().pages.contains(&scrubbed_on));
}

/// Undoing a layer a control request made during a held scrub selects what was selected before it.
#[test]
fn undoing_a_layer_made_during_a_held_scrub_selects_what_was_selected() {
    let (mut u, _, _, btn) = setup();
    let (from, scrubbed) = start_scrub(&mut u, btn);
    let request = json!({"command": "shape.rectangle", "params": {"x": 600, "y": 300, "width": 40, "height": 40}});
    let rect = id(crate::control::handle(&mut u.app, &u.ctx, "engine.execute", &request).unwrap());
    assert_eq!(u.app.session.ds().unwrap().selection, vec![rect], "the new layer is selected");
    u.frame(vec![pointer(pos2(from.x + 40.0, from.y), false)]);
    settle(&mut u);
    assert!(u.app.session.undo().unwrap());
    let ds = u.app.session.ds().unwrap();
    assert!(ds.doc.node(rect).is_none(), "the layer is gone");
    assert_eq!(ds.selection, vec![btn], "the overlay's trigger is selected again");
    assert_eq!(background(&u, btn).unwrap().a, scrubbed, "the scrub stays");
}

/// Delete during a drag of the picker's alpha finishes the drag first: the first undo brings the
/// interaction back at the dragged opacity, the second restores the opacity it had.
#[test]
fn delete_during_a_picker_drag_undoes_apart_from_the_drag() {
    let (mut u, _, _, btn) = setup();
    let steps = undo_steps(&u);
    let at = swatch(&mut u, btn);
    click(&mut u, at);
    settle(&mut u);
    let from = rect_of(&u, Id::unique("cp_a").with("lead")).center();
    u.frame(vec![Event::PointerMoved(from), pointer(from, true)]);
    for k in 1..=5 {
        u.frame(vec![Event::PointerMoved(pos2(from.x + 6.0 * k as f32, from.y))]);
    }
    let dragged = background(&u, btn).expect("a background").a;
    assert!(dragged > dim().a, "the drag applied: {dragged}");
    assert!(crate::proto_panel::delete_selected_interaction(&mut u.app, &u.ctx.clone()));
    assert!(u.app.session.doc().unwrap().node(btn).unwrap().interactions.is_empty(), "the interaction was deleted");
    u.frame(vec![pointer(pos2(from.x + 30.0, from.y), false)]);
    settle(&mut u);
    assert_eq!(undo_steps(&u), steps + 2, "the drag and the delete");
    assert!(u.app.session.undo().unwrap());
    assert_eq!(background(&u, btn).map(|c| c.a), Some(dragged), "the delete undone keeps the drag");
    assert!(u.app.session.undo().unwrap());
    assert_eq!(background(&u, btn).map(|c| c.to_rgba8()), Some(dim().to_rgba8()), "then the drag undone");
}

/// Delete with a scrub held finishes the scrub first: the first undo brings the interaction back
/// at its scrubbed opacity, the second restores the opacity it had.
#[test]
fn delete_during_a_scrub_undoes_apart_from_the_scrub() {
    let (mut u, _, _, btn) = setup();
    let steps = undo_steps(&u);
    let (from, scrubbed) = start_scrub(&mut u, btn);
    assert!(crate::proto_panel::delete_selected_interaction(&mut u.app, &u.ctx.clone()));
    assert!(u.app.session.doc().unwrap().node(btn).unwrap().interactions.is_empty(), "the interaction was deleted");
    u.frame(vec![pointer(pos2(from.x + 40.0, from.y), false)]);
    settle(&mut u);
    assert_eq!(undo_steps(&u), steps + 2, "the scrub and the delete");
    assert!(u.app.session.undo().unwrap());
    assert_eq!(background(&u, btn).map(|c| c.a), Some(scrubbed), "the delete undone keeps the scrub");
    assert!(u.app.session.undo().unwrap());
    assert_eq!(background(&u, btn).map(|c| c.to_rgba8()), Some(dim().to_rgba8()), "then the scrub undone");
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
