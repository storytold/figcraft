//! The interaction editor's conditionals and the presenter's hotspot hints, driven headless
//! through egui (the harness is `present_tests`').

use egui::{Event, Key, Modifiers, Pos2, Rect, pos2};
use figcraft_doc::proto::{Action, Expr, ExprOp};
use figcraft_doc::{NodeId, VariableValue};
use figcraft_engine::Session;
use figcraft_engine::keymap::Platform;
use serde_json::{Value, json};

use crate::present_tests::{Ui, id};
use crate::proto_editor::{Rhs, Simple, Slot, VarPart, VarSlot, pick_variable, simple};

/// Frames A (400×300) and B, a button in A that navigates to B on click, and variables `count`
/// (number), `open` and `done` (booleans), `label` (text).
fn setup() -> (Session, NodeId, NodeId, NodeId) {
    let mut s = Session::new();
    let ex = |s: &mut Session, c: &str, p: Value| s.execute(c, &p).unwrap();
    let a = id(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 400, "height": 300, "name": "A"})));
    let b = id(&ex(&mut s, "frame.create", json!({"x": 500, "y": 0, "width": 400, "height": 300, "name": "B"})));
    let btn = id(&ex(&mut s, "shape.rectangle", json!({"x": 20, "y": 20, "width": 120, "height": 40, "parent": a})));
    ex(&mut s, "variable.createCollection", json!({"name": "State"}));
    for (name, kind, value) in
        [("count", "number", json!(0)), ("open", "boolean", json!(false)), ("done", "boolean", json!(true)), ("label", "string", json!("Hi"))]
    {
        ex(&mut s, "variable.create", json!({"collection": "State", "name": name, "type": kind, "value": value}));
    }
    ex(&mut s, "proto.interaction.add", json!({"id": btn, "dest": b}));
    (s, a, b, btn)
}

fn presenter(u: &Ui) -> Value {
    u.app.inspect()["presenter"].clone()
}

fn rect_of(v: &Value) -> Rect {
    let n = |i: usize| v[i].as_f64().unwrap() as f32;
    Rect::from_min_max(pos2(n(0), n(1)), pos2(n(2), n(3)))
}

fn click(u: &mut Ui, p: Pos2) {
    u.button(p, true);
    u.button(p, false);
}

fn press(u: &mut Ui, key: Key, modifiers: Modifiers) {
    let ev = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
    u.frame(vec![ev(true), ev(false)]);
}

/// Cmd on macOS, Ctrl elsewhere, as egui reports it.
fn cmd() -> Modifiers {
    if crate::shortcuts::platform() == Platform::Mac { Modifiers::MAC_CMD | Modifiers::COMMAND } else { Modifiers::CTRL | Modifiers::COMMAND }
}

/// Hide UI (the Options menu, or Cmd/Ctrl+\ as in the editor) hides the bar above the prototype and
/// the navigation bar under it, so the prototype alone shows and takes the bar's room; the key shows
/// them again; the option carries over like the others, and the prototype still reacts meanwhile.
#[test]
fn hide_ui_hides_the_bars_and_the_key_shows_them_again() {
    let (s, a, b, _) = setup();
    let mut u = Ui::new(s);
    u.run("proto.present", json!({"start": a}));
    u.frame(vec![]);
    assert_eq!(presenter(&u)["hideUi"], json!(false), "shown by default");
    let top = |u: &Ui| rect_of(&presenter(u)["hotspots"][0]["rect"]).min.y;
    let with_bars = top(&u);
    u.run("proto.presentOptions", json!({"hideUi": true}));
    u.frame(vec![]);
    assert_eq!(presenter(&u)["hideUi"], json!(true));
    assert_eq!(u.app.inspect()["presentOptions"]["hideUi"], json!(true), "kept for the next presentation");
    let without = top(&u);
    assert!(without < with_bars, "the prototype moves up into the bar's room: {with_bars} then {without}");
    press(&mut u, Key::Backslash, cmd());
    u.frame(vec![]);
    assert_eq!(presenter(&u)["hideUi"], json!(false), "the key shows the bars again");
    assert_eq!(top(&u), with_bars);
    press(&mut u, Key::Backslash, cmd());
    u.frame(vec![]);
    assert_eq!(presenter(&u)["hideUi"], json!(true), "and hides them once more");
    assert!(u.app.ui.present_view.hide_ui, "kept for the next presentation");
    // The prototype keeps reacting with the bars hidden.
    let at = rect_of(&presenter(&u)["hotspots"][0]["rect"]).center();
    click(&mut u, at);
    assert_eq!(presenter(&u)["current"], json!(b));
}

#[test]
fn a_click_where_nothing_reacts_flashes_the_hotspots() {
    let (s, a, b, btn) = setup();
    let mut u = Ui::new(s);
    u.run("proto.present", json!({"start": a}));
    let p = presenter(&u);
    assert_eq!(p["hotspotHints"], json!(true), "on by default");
    let hot = p["hotspots"].as_array().cloned().unwrap_or_default();
    assert_eq!(hot.len(), 1, "{p}");
    assert_eq!(hot[0]["id"], json!(btn));
    let r = rect_of(&hot[0]["rect"]);
    // Below the button, inside A: nothing reacts there.
    let empty = pos2(r.center().x, r.max.y + r.height() * 2.0);
    click(&mut u, empty);
    assert_eq!(presenter(&u)["hotspotFlash"], json!(true));
    assert_eq!(presenter(&u)["current"], json!(a));
    u.frames(40, Vec::new);
    assert_eq!(presenter(&u)["hotspotFlash"], json!(false), "faded out after half a second");
    // The hotspot itself reacts instead.
    click(&mut u, r.center());
    assert_eq!(presenter(&u)["current"], json!(b));
    assert_eq!(presenter(&u)["hotspotFlash"], json!(false));
    // Turned off, nothing flashes; the option carries over.
    u.run("proto.presentOptions", json!({"hotspotHints": false}));
    assert_eq!(presenter(&u)["hotspotHints"], json!(false));
    click(&mut u, empty);
    assert_eq!(presenter(&u)["hotspotFlash"], json!(false));
    assert_eq!(u.app.inspect()["presentOptions"]["hotspotHints"], json!(false));
}

fn condition(u: &Ui, btn: NodeId, block: usize) -> String {
    let doc = u.app.session.doc().unwrap();
    let Some(Action::Conditional { blocks }) = doc.node(btn).unwrap().interactions[0].actions.get(1) else { panic!() };
    blocks[block].condition.as_ref().map(|c| c.display(&doc.variables)).unwrap_or_default()
}

/// Asserts the interaction editor shows conditional blocks and nested actions, restarts a
/// condition when a variable of another type is picked, ignores a right-hand-side variable pick
/// for a complex condition, and one undo restores the previous condition.
#[test]
fn the_interaction_editor_shows_conditionals_and_picks_their_variables() {
    let (mut s, _, b, btn) = setup();
    s.execute(
        "proto.action.add",
        &json!({"id": btn, "index": 0, "action": {"type": "conditional", "blocks": [
            {"expression": "count >= 3", "actions": [{"type": "navigate", "dest": b}, {"type": "setVariable", "variable": "count", "expression": "count + 1"}]},
            {"expression": "open and count < 2", "actions": []},
            {"actions": [{"type": "back"}]},
        ]}}),
    )
    .unwrap();
    s.execute("select.set", &json!({"ids": [btn]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Prototype;
    crate::proto_panel::open_editor(&u.ctx, Some((btn, 0)));
    // The conditional open, then its nested set variable, then the else-if as an expression.
    let open = egui::Id::unique(("proto_open_action", btn, 0usize));
    for path in [vec![1usize], vec![1, 0, 1], vec![1, 2, 0]] {
        u.ctx.data_mut(|d| d.insert_temp(open, path));
        u.frames(3, Vec::new);
        assert_eq!(crate::proto_panel::editor(&u.ctx), Some((btn, 0)), "the editor stays open");
    }
    let vars = u.app.session.doc().unwrap().variables.clone();
    let var = |n: &str| vars.get(n).unwrap().id.clone();
    let at = |path: Vec<usize>, part| VarSlot { slot: Slot { node: btn, k: 0, path }, part };
    // Another variable of another type: the condition starts over from its value.
    pick_variable(&mut u.app, &at(vec![1], VarPart::Lhs(0)), &var("open"));
    assert_eq!(condition(&u, btn, 0), "open == false");
    // Compared with another variable.
    pick_variable(&mut u.app, &at(vec![1], VarPart::Rhs(0)), &var("done"));
    assert_eq!(condition(&u, btn, 0), "open == done");
    // Same type: the rest stays.
    pick_variable(&mut u.app, &at(vec![1], VarPart::Lhs(0)), &var("done"));
    assert_eq!(condition(&u, btn, 0), "done == done");
    // A complex condition can't take a right-hand variable (it's edited as an expression).
    pick_variable(&mut u.app, &at(vec![1], VarPart::Rhs(1)), &var("done"));
    assert_eq!(condition(&u, btn, 1), "open and (count < 2)");
    // A set variable keeps its expression for a variable of the same type, else starts over.
    pick_variable(&mut u.app, &at(vec![1, 0, 1], VarPart::SetVariable), &var("label"));
    let doc = u.app.session.doc().unwrap();
    let list = &doc.node(btn).unwrap().interactions[0].actions;
    assert_eq!(
        figcraft_engine::cmd::proto_actions::action_at(list, &[1, 0, 1]),
        Some(&Action::SetVariable { variable: var("label"), value: json!("Hi"), expr: None })
    );
    // Undo steps back through the picks.
    assert!(u.app.session.undo().unwrap());
    u.frames(3, Vec::new);
    assert_eq!(condition(&u, btn, 0), "done == done");
}

/// The interaction editor open on the button's set variable action, which gives colour variable
/// `tint` the fixed #11223344: (harness, button, the action's slot).
fn color_action() -> (Ui, NodeId, Slot) {
    let (mut s, _, _, btn) = setup();
    s.execute("variable.create", &json!({"collection": "State", "name": "tint", "type": "color", "value": "#0D6EFD"})).unwrap();
    let action = json!({"type": "setVariable", "variable": "tint", "value": "#11223344"});
    s.execute("proto.action.set", &json!({"ids": [btn], "index": 0, "path": [0], "action": action})).unwrap();
    s.execute("select.set", &json!({"ids": [btn]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Prototype;
    crate::proto_panel::open_editor(&u.ctx, Some((btn, 0)));
    u.ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("proto_open_action", btn, 0usize)), vec![0usize]));
    u.frames(3, Vec::new);
    (u, btn, Slot { node: btn, k: 0, path: vec![0] })
}

/// The id of `what` of the set variable colour row at `slot`, in the file shown.
fn field(u: &Ui, slot: &Slot, what: &'static str) -> egui::Id {
    crate::proto_editor::color_field_id(u.app.session.ds().unwrap().uid, slot, what)
}

/// The fixed value of the button's set variable action.
fn set_value(u: &Ui, btn: NodeId) -> Value {
    match &u.app.session.doc().unwrap().node(btn).unwrap().interactions[0].actions[0] {
        Action::SetVariable { value, .. } => value.clone(),
        a => panic!("{a:?}"),
    }
}

/// A set variable action on a colour variable: a click on its swatch opens the colour picker for
/// the action's value, Escape closes the picker before the editor, and a hex typed without alpha
/// keeps the alpha the value had.
#[test]
fn a_set_variable_colour_opens_the_picker_and_keeps_its_alpha() {
    let (mut u, btn, slot) = color_action();
    let swatch = u.ctx.read_response(field(&u, &slot, "proto_set_swatch")).expect("the colour row shows a swatch").rect;
    click(&mut u, swatch.center());
    u.frames(2, Vec::new);
    let target = crate::colorpicker::PickerTarget::SetVariableValue { node: btn, interaction: 0, path: vec![0] };
    assert_eq!(u.app.ui.picker, Some(target.clone()));
    // The picker's colour model dropdown open: Escape closes only the dropdown.
    let shapes: Vec<egui::Shape> = u.frame_output(vec![]).shapes.into_iter().map(|c| c.shape).collect();
    click(&mut u, crate::live_tests::text_center(&shapes, "Hex"));
    u.frames(2, Vec::new);
    assert!(egui::Popup::is_any_open(&u.ctx), "the colour model dropdown opened");
    press(&mut u, Key::Escape, Modifiers::NONE);
    u.frames(2, Vec::new);
    assert!(!egui::Popup::is_any_open(&u.ctx), "Escape closes the dropdown");
    assert_eq!(u.app.ui.picker, Some(target), "and leaves the picker open");
    assert_eq!(crate::proto_panel::editor(&u.ctx), Some((btn, 0)), "and the interaction editor");
    press(&mut u, Key::Escape, Modifiers::NONE);
    u.frames(2, Vec::new);
    assert_eq!(u.app.ui.picker, None, "the next Escape closes the picker");
    assert_eq!(crate::proto_panel::editor(&u.ctx), Some((btn, 0)), "and leaves the interaction editor open");
    // Six digits typed: the colour changes, the alpha stays.
    let hex = field(&u, &slot, "proto_set_value");
    type_into(&mut u, hex.with("click"), "FF0000");
    assert_eq!(set_value(&u, btn), json!("#FF000044"));
    press(&mut u, Key::Escape, Modifiers::NONE);
    u.frames(2, Vec::new);
    assert_eq!(crate::proto_panel::editor(&u.ctx), None, "with the picker closed, Escape closes the editor");
}

/// Click the text field whose click area is `click`, replace its text with `text` and press Enter.
fn type_into(u: &mut Ui, click: egui::Id, text: &str) {
    let rect = u.ctx.read_response(click).expect("the field shows").rect;
    self::click(u, rect.center());
    let key = |k, command| Event::Key {
        key: k,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers { command, ctrl: command, ..Default::default() },
    };
    u.frame(vec![key(Key::A, true)]);
    u.frame(vec![Event::Text(text.into())]);
    u.frame(vec![key(Key::Enter, false)]);
    u.frames(2, Vec::new);
}

/// The screen reader name of widget `id`.
fn a11y_name(u: &mut Ui, id: egui::Id) -> Option<String> {
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    nodes.iter().find(|(at, _)| *at == id.accesskit_id()).and_then(|(_, n)| n.label().map(str::to_owned))
}

/// The set variable colour's hex field is named as a hex field for screen readers, shown and while
/// edited.
#[test]
fn the_set_variable_hex_field_is_named_as_a_hex_field() {
    let (mut u, _, slot) = color_action();
    u.ctx.enable_accesskit();
    u.frames(2, Vec::new);
    let hex = field(&u, &slot, "proto_set_value");
    assert_eq!(a11y_name(&mut u, hex.with("click")).as_deref(), Some(crate::i18n::tr("Hex")), "shown");
    let rect = u.ctx.read_response(hex.with("click")).expect("the hex field shows").rect;
    click(&mut u, rect.center());
    u.frame(vec![]);
    assert!(u.ctx.memory(|m| m.has_focus(hex.with("te"))), "a click starts the edit");
    assert_eq!(a11y_name(&mut u, hex.with("te")).as_deref(), Some(crate::i18n::tr("Hex")), "edited");
}

/// The picker's own Hex field: eight digits ending in FF ask for an opaque colour, six keep the
/// alpha the value had. The picker stays open across its own edits.
#[test]
fn the_pickers_hex_field_takes_an_explicit_opaque_alpha() {
    let (mut u, btn, slot) = color_action();
    let swatch = u.ctx.read_response(field(&u, &slot, "proto_set_swatch")).expect("the colour row shows a swatch").rect;
    click(&mut u, swatch.center());
    u.frames(2, Vec::new);
    assert!(u.app.ui.picker.is_some());
    let hex = egui::Id::unique("cp_hex").with("click");
    type_into(&mut u, hex, "FF0000FF");
    assert_eq!(set_value(&u, btn), json!("#FF0000"), "an explicit FF alpha is opaque");
    type_into(&mut u, hex, "00FF0080");
    assert_eq!(set_value(&u, btn), json!("#00FF0080"));
    type_into(&mut u, hex, "0000FF");
    assert_eq!(set_value(&u, btn), json!("#0000FF80"), "six digits keep the alpha");
    assert!(u.app.ui.picker.is_some(), "the picker's own edits leave it open");
}

/// Press the opacity field's label and drag right: a scrub that goes on (the button stays down).
/// The value it has reached, and where the pointer is.
fn start_opacity_scrub(u: &mut Ui, btn: NodeId, slot: &Slot) -> (Value, Pos2) {
    let lead = u.ctx.read_response(field(u, slot, "proto_set_opacity").with("lead")).expect("the opacity field shows").rect;
    let at = lead.center();
    u.frame(vec![Event::PointerMoved(at)]);
    u.button(at, true);
    for k in 1..=4 {
        u.frame(vec![Event::PointerMoved(at + egui::vec2(10.0 * k as f32, 0.0))]);
    }
    let scrubbed = set_value(u, btn);
    assert_ne!(scrubbed, json!("#11223344"), "the scrub changes the alpha as it goes");
    (scrubbed, at + egui::vec2(40.0, 0.0))
}

/// The interaction editor closing in the middle of an opacity scrub (the field never sees the
/// release): the scrub is still one undo step, apart from the edit after it.
#[test]
fn an_opacity_scrub_cut_short_is_its_own_undo_step() {
    let (mut u, btn, slot) = color_action();
    let (scrubbed, at) = start_opacity_scrub(&mut u, btn, &slot);
    assert!(crate::proto_panel::close_editor(&u.ctx));
    u.frame(vec![Event::PointerMoved(at + egui::vec2(10.0, 0.0))]);
    u.button(at + egui::vec2(10.0, 0.0), false);
    u.frames(2, Vec::new);
    u.run("proto.interaction.set", json!({"ids": [btn], "index": 0, "durationMs": 500}));
    assert!(u.app.session.undo().unwrap());
    assert_eq!(set_value(&u, btn), scrubbed, "the first undo takes back only the later edit");
    assert!(u.app.session.undo().unwrap());
    assert_eq!(set_value(&u, btn), json!("#11223344"), "the next, the whole scrub");
}

/// Delete pressed in the middle of an opacity scrub removes the interaction as a step of its own:
/// the first undo brings the interaction back with the scrubbed alpha, the next the alpha before.
#[test]
fn delete_during_an_opacity_scrub_is_its_own_undo_step() {
    let (mut u, btn, slot) = color_action();
    let (scrubbed, at) = start_opacity_scrub(&mut u, btn, &slot);
    press(&mut u, Key::Delete, Modifiers::NONE);
    assert!(u.app.session.doc().unwrap().node(btn).unwrap().interactions.is_empty(), "Delete removes the interaction");
    u.button(at, false);
    u.frames(2, Vec::new);
    assert!(u.app.session.undo().unwrap());
    assert_eq!(set_value(&u, btn), scrubbed, "the first undo brings the interaction back as the scrub left it");
    assert!(u.app.session.undo().unwrap());
    assert_eq!(set_value(&u, btn), json!("#11223344"), "the next takes back the scrub");
}

/// A key that runs nothing, pressed while an opacity scrub goes on: the whole drag is still one
/// undo step.
#[test]
fn an_unbound_key_during_an_opacity_scrub_keeps_it_one_undo_step() {
    let (mut u, btn, slot) = color_action();
    let (_, at) = start_opacity_scrub(&mut u, btn, &slot);
    press(&mut u, Key::F20, Modifiers::NONE);
    for k in 1..=3 {
        u.frame(vec![Event::PointerMoved(at + egui::vec2(10.0 * k as f32, 0.0))]);
    }
    u.button(at + egui::vec2(30.0, 0.0), false);
    u.frames(2, Vec::new);
    assert!(u.app.session.undo().unwrap());
    assert_eq!(set_value(&u, btn), json!("#11223344"), "one undo takes back the whole drag");
}

/// An arrow nudge during an opacity scrub is an undo step of its own: the first undo moves the
/// layer back and keeps the scrubbed alpha.
#[test]
fn an_arrow_nudge_during_an_opacity_scrub_is_its_own_undo_step() {
    let (mut u, btn, slot) = color_action();
    let x = |u: &Ui| u.app.session.doc().unwrap().node(btn).unwrap().transform;
    let before = x(&u);
    let (scrubbed, at) = start_opacity_scrub(&mut u, btn, &slot);
    press(&mut u, Key::ArrowRight, Modifiers::NONE);
    assert_ne!(x(&u), before, "the arrow nudges the layer");
    u.button(at, false);
    u.frames(2, Vec::new);
    assert!(u.app.session.undo().unwrap());
    assert_eq!(x(&u), before, "the first undo takes back the nudge");
    assert_eq!(set_value(&u, btn), scrubbed, "and leaves the scrub");
    assert!(u.app.session.undo().unwrap());
    assert_eq!(set_value(&u, btn), json!("#11223344"));
}

/// Undoing the deletion of the first of two interactions brings it back where the picker of the
/// second one points: the picker closes rather than edit the interaction brought back.
#[test]
fn undoing_a_deletion_closes_the_picker_of_the_interaction_it_moves() {
    let (mut u, btn, slot) = color_action();
    u.run("proto.interaction.add", json!({"id": btn, "action": {"type": "setVariable", "variable": "tint", "value": "#55667788"}}));
    press(&mut u, Key::Delete, Modifiers::NONE);
    crate::proto_panel::open_editor(&u.ctx, Some((btn, 0)));
    u.frames(3, Vec::new);
    let swatch = u.ctx.read_response(field(&u, &slot, "proto_set_swatch")).expect("the colour row shows a swatch").rect;
    click(&mut u, swatch.center());
    u.frames(2, Vec::new);
    assert!(u.app.ui.picker.is_some());
    u.run("edit.undo", json!({}));
    u.frames(2, Vec::new);
    assert_eq!(u.app.ui.picker, None, "the picker closes once another interaction has its place");
    assert_eq!(set_value(&u, btn), json!("#11223344"), "the interaction brought back is untouched");
}

/// Select the same layer in a duplicate, then reopen the original's colour action for editing.
fn duplicate_color_action(u: &mut Ui, btn: NodeId) -> u64 {
    u.run("file.duplicate", json!({}));
    u.run("select.set", json!({"ids": [btn]}));
    let copy_uid = u.app.session.ds().unwrap().uid;
    u.run("doc.switch", json!({"index": 0}));
    crate::proto_panel::open_editor(&u.ctx, Some((btn, 0)));
    u.ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("proto_open_action", btn, 0usize)), vec![0usize]));
    u.frames(3, Vec::new);
    copy_uid
}

/// Two copies of the file, the same layer selected in both: switching files closes the picker,
/// which belongs to the file it was opened in, rather than edit the same place in the other.
#[test]
fn switching_files_closes_a_set_variable_picker() {
    let (mut u, btn, slot) = color_action();
    duplicate_color_action(&mut u, btn);
    let swatch = u.ctx.read_response(field(&u, &slot, "proto_set_swatch")).expect("the colour row shows a swatch").rect;
    click(&mut u, swatch.center());
    u.frames(2, Vec::new);
    assert!(u.app.ui.picker.is_some());
    u.run("doc.switch", json!({"index": 1}));
    u.frames(2, Vec::new);
    assert_eq!(u.app.ui.picker, None, "the picker closes with its file out of view");
}

/// Two copies of the file show the same set variable colour: switching files in the middle of an
/// opacity drag leaves the other copy's value alone, however the drag goes on and ends.
#[test]
fn an_opacity_drag_across_a_file_switch_stays_in_its_file() {
    let (mut u, btn, slot) = color_action();
    let original = set_value(&u, btn);
    let copy_uid = duplicate_color_action(&mut u, btn);
    let (scrubbed, at) = start_opacity_scrub(&mut u, btn, &slot);
    press(&mut u, Key::Tab, Modifiers::CTRL);
    assert_eq!(u.app.session.ds().unwrap().uid, copy_uid, "Ctrl+Tab opens the copy during the drag");
    let end = at + egui::vec2(10.0, 0.0);
    u.frame(vec![Event::PointerMoved(end)]);
    assert!(u.ctx.read_response(field(&u, &slot, "proto_set_opacity").with("lead")).is_some(), "the copy shows the same opacity field");
    u.button(end, false);
    assert_eq!(set_value(&u, btn), original, "the copy keeps its value");
    u.run("doc.switch", json!({"index": 0}));
    assert_eq!(set_value(&u, btn), scrubbed);
    assert!(u.app.session.undo().unwrap());
    assert_eq!(set_value(&u, btn), original, "one undo restores the source opacity");
}

/// A click on the swatch and Ctrl+Tab to a copy of the file in the same frame: the picker belongs
/// to the file the click was in, so it closes rather than edit the copy.
#[test]
fn a_swatch_click_and_a_file_switch_in_one_frame_leave_the_copy_alone() {
    let (mut u, btn, slot) = color_action();
    let original = set_value(&u, btn);
    let copy_uid = duplicate_color_action(&mut u, btn);
    let at = u.ctx.read_response(field(&u, &slot, "proto_set_swatch")).expect("the colour row shows a swatch").rect.center();
    u.button(at, true);
    let tab = |pressed| Event::Key { key: Key::Tab, physical_key: None, pressed, repeat: false, modifiers: Modifiers::CTRL };
    let release = Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: Default::default() };
    u.frame(vec![Event::PointerMoved(at), release, tab(true), tab(false)]);
    assert_eq!(u.app.session.ds().unwrap().uid, copy_uid, "Ctrl+Tab opens the copy");
    u.frames(2, Vec::new);
    assert_eq!(u.app.ui.picker, None, "the picker closes with its file out of view");
    assert_eq!(set_value(&u, btn), original, "the copy keeps its value");
}

/// The picker stays open while Home is shown, and the interaction it edits is removed meanwhile:
/// back in the file, the picker closes rather than edit the interaction that took its place.
#[test]
fn removing_the_interaction_while_home_shows_closes_its_picker() {
    let (mut u, btn, slot) = color_action();
    u.run("proto.interaction.add", json!({"id": btn, "action": {"type": "setVariable", "variable": "tint", "value": "#55667788"}}));
    u.frames(2, Vec::new);
    let swatch = u.ctx.read_response(field(&u, &slot, "proto_set_swatch")).expect("the colour row shows a swatch").rect;
    click(&mut u, swatch.center());
    u.frames(2, Vec::new);
    assert!(u.app.ui.picker.is_some());
    u.app.ui.home = true;
    u.frames(2, Vec::new);
    u.run("proto.interaction.remove", json!({"id": btn, "index": 0}));
    u.frames(2, Vec::new);
    u.app.ui.home = false;
    u.frames(3, Vec::new);
    assert_eq!(u.app.ui.picker, None, "the picker closes once another interaction has its place");
    assert_eq!(set_value(&u, btn), json!("#55667788"), "the interaction that took its place is untouched");
}

/// The interaction the picker edits is replaced, while Home is shown, by one made the same way
/// with `value`: back in the file, the picker closes rather than edit the replacement.
fn replace_while_home(value: &str) {
    let (mut u, btn, slot) = color_action();
    let add = |value: &str| json!({"id": btn, "action": {"type": "setVariable", "variable": "tint", "value": value}});
    u.run("proto.interaction.remove", json!({"id": btn, "index": 0}));
    u.run("proto.interaction.add", add("#11223344"));
    crate::proto_panel::open_editor(&u.ctx, Some((btn, 0)));
    u.ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("proto_open_action", btn, 0usize)), vec![0usize]));
    u.frames(3, Vec::new);
    let swatch = u.ctx.read_response(field(&u, &slot, "proto_set_swatch")).expect("the colour row shows a swatch").rect;
    click(&mut u, swatch.center());
    u.frames(2, Vec::new);
    assert!(u.app.ui.picker.is_some());
    u.app.ui.home = true;
    u.frames(2, Vec::new);
    u.run("proto.interaction.remove", json!({"id": btn, "index": 0}));
    u.run("proto.interaction.add", add(value));
    u.app.ui.home = false;
    u.frames(3, Vec::new);
    assert_eq!(u.app.ui.picker, None, "the picker closes once another interaction has its place");
    assert_eq!(set_value(&u, btn), json!(value), "the replacement keeps its colour");
}

/// A replacement alike in all but its colour.
#[test]
fn replacing_the_interaction_with_a_like_one_closes_its_picker() {
    replace_while_home("#55667788");
}

/// A replacement identical to the interaction it replaces.
#[test]
fn replacing_the_interaction_with_an_identical_one_closes_its_picker() {
    replace_while_home("#11223344");
}

/// Run `command` with `params` through the control channel, as an agent or script would.
fn control(u: &mut Ui, command: &str, params: Value) {
    let ctx = u.ctx.clone();
    crate::control::handle(&mut u.app, &ctx, "engine.execute", &json!({"command": command, "params": params})).unwrap();
}

/// A control call that only reads, in the middle of an opacity scrub, leaves the whole drag one
/// undo step: a read-only command, the read form of one that can also edit, and a read in a file
/// whose undo history is full.
#[test]
fn a_control_read_during_an_opacity_scrub_keeps_it_one_undo_step() {
    for (command, params, full) in [
        ("node.get", json!({"id": "BTN"}), false),
        ("proto.settings", json!({}), false),
        ("node.get", json!({"id": "BTN"}), true),
        ("version.list", json!({}), false),
        ("command.batch", json!({"commands": [{"command": "version.list"}]}), false),
    ] {
        let (mut u, btn, slot) = color_action();
        if full {
            u.run("object.rename", json!({"ids": [btn], "name": "Renamed"}));
            let history = &mut u.app.session.ds_mut().unwrap().history;
            history.limit = history.undo.len();
        }
        let (scrubbed, at) = start_opacity_scrub(&mut u, btn, &slot);
        let params = if params["id"] == "BTN" { json!({"id": btn}) } else { params };
        control(&mut u, command, params);
        for k in 1..=3 {
            u.frame(vec![Event::PointerMoved(at + egui::vec2(10.0 * k as f32, 0.0))]);
        }
        assert_ne!(set_value(&u, btn), scrubbed, "the drag goes on after {command}");
        u.button(at + egui::vec2(30.0, 0.0), false);
        u.frames(2, Vec::new);
        assert!(u.app.session.undo().unwrap());
        assert_eq!(set_value(&u, btn), json!("#11223344"), "one undo takes back the whole drag ({command})");
    }
}

/// A control edit during an opacity scrub (another edit of the prototype, alone or in a batch) is
/// an undo step of its own: undoing it leaves the scrubbed opacity.
#[test]
fn a_control_call_during_an_opacity_scrub_is_its_own_undo_step() {
    for batched in [false, true] {
        let (mut u, btn, slot) = color_action();
        let (scrubbed, at) = start_opacity_scrub(&mut u, btn, &slot);
        let edit = json!({"ids": [btn], "index": 0, "durationMs": 500});
        if batched {
            control(&mut u, "command.batch", json!({"commands": [{"command": "proto.interaction.set", "params": edit}]}));
        } else {
            control(&mut u, "proto.interaction.set", edit);
        }
        u.button(at, false);
        u.frames(2, Vec::new);
        assert!(u.app.session.undo().unwrap());
        assert_eq!(set_value(&u, btn), scrubbed, "the first undo takes back only the control call (batched: {batched})");
        assert!(u.app.session.undo().unwrap());
        assert_eq!(set_value(&u, btn), json!("#11223344"), "the next, the scrub (batched: {batched})");
    }
}

/// An undo through the control channel in the middle of an opacity scrub takes back the scrub
/// first, not the step before it.
#[test]
fn a_control_undo_during_an_opacity_scrub_takes_back_the_scrub() {
    let (mut u, btn, slot) = color_action();
    let name = |u: &Ui| u.app.session.doc().unwrap().node(btn).unwrap().name.clone();
    u.run("object.rename", json!({"ids": [btn], "name": "Renamed"}));
    let (_, at) = start_opacity_scrub(&mut u, btn, &slot);
    control(&mut u, "edit.undo", json!({}));
    assert_eq!(set_value(&u, btn), json!("#11223344"), "the undo takes back the opacity");
    assert_eq!(name(&u), "Renamed", "and leaves the step before it");
    // The rest of the drag is dropped: its release doesn't write the dragged opacity back.
    u.frame(vec![Event::PointerMoved(at + egui::vec2(10.0, 0.0))]);
    u.button(at + egui::vec2(10.0, 0.0), false);
    u.frames(2, Vec::new);
    assert_eq!(set_value(&u, btn), json!("#11223344"), "the release leaves the undone opacity");
    assert!(u.app.session.undo_depth().1 > 0, "and the step to redo");
}

/// Control calls that end the gesture or travel in the history, in the middle of an opacity scrub
/// after a rename: a version preview and back, and a batch that undoes and then fails. One undo
/// after the release still takes back just the opacity, and the rename stays.
#[test]
fn a_control_call_that_ends_an_opacity_scrub_keeps_its_undo_step() {
    for preview in [true, false] {
        let (mut u, btn, slot) = color_action();
        u.run("file.saveVersion", json!({"name": "Before"}));
        u.run("object.rename", json!({"ids": [btn], "name": "Renamed"}));
        let (scrubbed, at) = start_opacity_scrub(&mut u, btn, &slot);
        let ctx = u.ctx.clone();
        let mut call = |command: &str, params: Value| {
            let _ = crate::control::handle(&mut u.app, &ctx, "engine.execute", &json!({"command": command, "params": params}));
        };
        if preview {
            call("version.preview", json!({"index": 0}));
            call("version.exitPreview", json!({}));
        } else {
            let fails = json!({"command": "node.set", "params": {"ids": [999_999], "props": {"name": "x"}}});
            call("command.batch", json!({"commands": [{"command": "edit.undo"}, fails]}));
        }
        u.button(at, false);
        u.frames(2, Vec::new);
        assert_eq!(set_value(&u, btn), scrubbed, "the scrubbed opacity stays (preview: {preview})");
        assert!(u.app.session.undo().unwrap());
        assert_eq!(set_value(&u, btn), json!("#11223344"), "one undo takes back the opacity (preview: {preview})");
        assert_eq!(u.app.session.doc().unwrap().node(btn).unwrap().name, "Renamed", "and keeps the rename (preview: {preview})");
    }
}

/// Save As in the middle of an opacity scrub adds no undo step of its own: one undo takes back
/// the opacity.
#[test]
fn save_as_during_an_opacity_scrub_adds_no_undo_step() {
    let (mut u, btn, slot) = color_action();
    let dir = std::env::temp_dir().join(format!("figcraft-scrub-save-as-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let depth = u.app.session.undo_depth().0;
    let (_, at) = start_opacity_scrub(&mut u, btn, &slot);
    control(&mut u, "file.saveAs", json!({"path": dir.join("saved.figcraft").to_string_lossy()}));
    u.button(at, false);
    u.frames(2, Vec::new);
    assert_eq!(u.app.session.undo_depth().0, depth + 1, "the scrub is the only new step");
    assert!(u.app.session.undo().unwrap());
    assert_eq!(set_value(&u, btn), json!("#11223344"));
    let _ = std::fs::remove_dir_all(dir);
}

/// A control deletion in the middle of an opacity scrub is its own step, taken back with the
/// selection it began on; the next undo takes back the opacity.
#[test]
fn a_control_deletion_during_an_opacity_scrub_restores_its_selection() {
    let (mut u, btn, slot) = color_action();
    let (scrubbed, at) = start_opacity_scrub(&mut u, btn, &slot);
    control(&mut u, "edit.delete", json!({"ids": [btn]}));
    u.button(at, false);
    u.frames(2, Vec::new);
    assert!(u.app.session.undo().unwrap());
    assert_eq!(u.app.session.selection(), vec![btn], "the deleted layer comes back selected");
    assert_eq!(set_value(&u, btn), scrubbed);
    assert!(u.app.session.undo().unwrap());
    assert_eq!(set_value(&u, btn), json!("#11223344"));
}

/// A plugin panel's poll for changes in the middle of an opacity scrub is held back (nothing to
/// report yet), and the drag goes on as one undo step.
#[test]
fn a_plugin_change_poll_during_an_opacity_scrub_waits_for_its_end() {
    let (mut u, btn, slot) = color_action();
    let (scrubbed, at) = start_opacity_scrub(&mut u, btn, &slot);
    let ctx = u.ctx.clone();
    let poll = json!({"command": "plugin.event", "params": {"id": "com.example.watch", "changes": true}});
    let got = crate::control::handle(&mut u.app, &ctx, "engine.execute", &poll);
    assert_eq!(got, Ok(Value::Null), "the poll waits for the scrub to end");
    for k in 1..=3 {
        u.frame(vec![Event::PointerMoved(at + egui::vec2(10.0 * k as f32, 0.0))]);
    }
    assert_ne!(set_value(&u, btn), scrubbed, "the drag goes on after the poll");
    u.button(at + egui::vec2(30.0, 0.0), false);
    u.frames(2, Vec::new);
    assert!(u.app.session.undo().unwrap());
    assert_eq!(set_value(&u, btn), json!("#11223344"), "one undo takes back the whole drag");
}

/// The picker opened with one layer selected closes once another layer is selected with it, rather
/// than write its colour to a layer it wasn't opened on.
#[test]
fn selecting_more_layers_closes_a_set_variable_picker() {
    let (mut u, btn, slot) = color_action();
    let other = crate::present_tests::id(&u.run("shape.rectangle", json!({"x": 200, "y": 20, "width": 40, "height": 40})));
    u.run("proto.interaction.add", json!({"id": other, "action": {"type": "setVariable", "variable": "tint", "value": "#11223344"}}));
    u.run("select.set", json!({"ids": [btn]}));
    crate::proto_panel::open_editor(&u.ctx, Some((btn, 0)));
    u.ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("proto_open_action", btn, 0usize)), vec![0usize]));
    u.frames(3, Vec::new);
    let swatch = u.ctx.read_response(field(&u, &slot, "proto_set_swatch")).expect("the colour row shows a swatch").rect;
    click(&mut u, swatch.center());
    u.frames(2, Vec::new);
    assert!(u.app.ui.picker.is_some());
    u.run("select.set", json!({"ids": [btn, other]}));
    u.frames(2, Vec::new);
    assert_eq!(u.app.ui.picker, None, "the picker closes with the selection it was opened for");
    assert_eq!(set_value(&u, other), json!("#11223344"), "the other layer keeps its colour");
}

/// A control edit replaces the colour action in the middle of an opacity scrub: the rest of the
/// drag leaves the replacement's colour alone.
#[test]
fn replacing_the_action_during_an_opacity_scrub_leaves_the_replacement_alone() {
    let (mut u, btn, slot) = color_action();
    let (_, at) = start_opacity_scrub(&mut u, btn, &slot);
    let action = json!({"type": "setVariable", "variable": "tint", "value": "#55667788"});
    control(&mut u, "proto.action.set", json!({"ids": [btn], "index": 0, "path": [0], "action": action}));
    for k in 1..=3 {
        u.frame(vec![Event::PointerMoved(at + egui::vec2(10.0 * k as f32, 0.0))]);
    }
    u.button(at + egui::vec2(30.0, 0.0), false);
    u.frames(2, Vec::new);
    assert_eq!(set_value(&u, btn), json!("#55667788"), "the replacement keeps its alpha");
}

/// A file shared live keeps its undo history with the session: a read through the control channel
/// in the middle of an opacity scrub still leaves the drag one undo step there.
#[test]
fn a_control_read_during_an_opacity_scrub_in_a_shared_file_keeps_it_one_undo_step() {
    let (mut h, btn) = crate::live_tests::Harness::new();
    let ex = |h: &mut crate::live_tests::Harness, c: &str, p: Value| h.app.session.execute(c, &p).unwrap();
    ex(&mut h, "variable.createCollection", json!({"name": "State"}));
    ex(&mut h, "variable.create", json!({"collection": "State", "name": "tint", "type": "color", "value": "#0D6EFD"}));
    ex(&mut h, "proto.interaction.add", json!({"id": btn, "action": {"type": "setVariable", "variable": "tint", "value": "#11223344"}}));
    h.joined();
    h.sync();
    ex(&mut h, "select.set", json!({"ids": [btn]}));
    h.app.ui.right_tab = crate::RightTab::Prototype;
    crate::proto_panel::open_editor(&h.ctx, Some((btn, 0)));
    h.ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("proto_open_action", btn, 0usize)), vec![0usize]));
    h.frames(3);
    let value = |h: &crate::live_tests::Harness| match &h.app.session.doc().unwrap().node(btn).unwrap().interactions[0].actions[0] {
        Action::SetVariable { value, .. } => value.clone(),
        a => panic!("{a:?}"),
    };
    let slot = Slot { node: btn, k: 0, path: vec![0] };
    let lead = crate::proto_editor::color_field_id(h.app.session.ds().unwrap().uid, &slot, "proto_set_opacity").with("lead");
    let at = h.ctx.read_response(lead).expect("the opacity field shows").rect.center();
    let button = |pressed, p| Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    h.frame(vec![Event::PointerMoved(at)]);
    h.frame(vec![Event::PointerMoved(at), button(true, at)]);
    for k in 1..=4 {
        h.frame(vec![Event::PointerMoved(at + egui::vec2(10.0 * k as f32, 0.0))]);
    }
    let scrubbed = value(&h);
    assert_ne!(scrubbed, json!("#11223344"), "the scrub changes the alpha");
    let ctx = h.ctx.clone();
    crate::control::handle(&mut h.app, &ctx, "engine.execute", &json!({"command": "node.get", "params": {"id": btn}})).unwrap();
    for k in 5..=7 {
        h.frame(vec![Event::PointerMoved(at + egui::vec2(10.0 * k as f32, 0.0))]);
    }
    assert_ne!(value(&h), scrubbed, "the drag goes on after the read");
    let end = at + egui::vec2(70.0, 0.0);
    h.frame(vec![Event::PointerMoved(end), button(false, end)]);
    h.frames(2);
    assert!(h.app.session.undo().unwrap());
    assert_eq!(value(&h), json!("#11223344"), "one undo takes back the whole drag");
}

/// Two interactions on the layer set the colour at the same place: deleting the first while its
/// colour picker is open closes the picker, so it doesn't go on to edit the second, which moves
/// into the first one's place.
#[test]
fn deleting_an_interaction_closes_its_colour_picker() {
    let (mut u, btn, slot) = color_action();
    u.run("proto.interaction.add", json!({"id": btn, "action": {"type": "setVariable", "variable": "tint", "value": "#55667788"}}));
    u.frames(2, Vec::new);
    let swatch = u.ctx.read_response(field(&u, &slot, "proto_set_swatch")).expect("the colour row shows a swatch").rect;
    click(&mut u, swatch.center());
    u.frames(2, Vec::new);
    assert!(u.app.ui.picker.is_some());
    press(&mut u, Key::Delete, Modifiers::NONE);
    u.frames(2, Vec::new);
    assert_eq!(u.app.ui.picker, None, "the picker closes with its interaction");
    assert_eq!(u.app.session.doc().unwrap().node(btn).unwrap().interactions.len(), 1);
    assert_eq!(set_value(&u, btn), json!("#55667788"), "the other interaction is untouched");
    assert!(u.app.session.undo().unwrap());
    assert_eq!(set_value(&u, btn), json!("#11223344"), "one undo brings the deleted interaction back");
}

#[test]
fn the_builder_takes_variable_operator_value_conditions() {
    let lit = |v| Simple { var: "a".into(), op: ExprOp::Less, rhs: Rhs::Value(v) };
    for s in [
        lit(VariableValue::Number(3.0)),
        Simple { var: "a".into(), op: ExprOp::Or, rhs: Rhs::Variable("b".into()) },
        Simple { var: "a".into(), op: ExprOp::Not, rhs: Rhs::Nothing },
    ] {
        assert_eq!(simple(&s.expr()), Some(s.clone()), "{s:?}");
    }
    // Anything else is edited as an expression.
    let n = |x| Expr::Value(VariableValue::Number(x));
    for e in [
        Expr::var("a"),
        Expr::op(ExprOp::Add, vec![Expr::var("a"), n(1.0)]),
        Expr::op(ExprOp::Equals, vec![n(1.0), Expr::var("a")]),
        Expr::op(ExprOp::Equals, vec![Expr::var("a"), Expr::op(ExprOp::Negate, vec![n(1.0)])]),
        Expr::op(ExprOp::Equals, vec![Expr::var("a"), n(1.0), n(1.0)]),
        Expr::op(ExprOp::Not, vec![Expr::op(ExprOp::Not, vec![Expr::var("a")])]),
    ] {
        assert_eq!(simple(&e), None, "{e:?}");
    }
}

/// Asserts invalid typed conditions keep their draft and show errors without saving, a valid
/// one clears the error and saves, and Enter does not leak to shortcuts.
#[test]
fn typed_conditions_are_checked_and_errors_show_until_fixed() {
    let (mut s, _, b, btn) = setup();
    s.execute(
        "proto.action.add",
        &json!({"id": btn, "index": 0, "action": {"type": "conditional", "blocks": [
            {"expression": "count >= 3", "actions": [{"type": "navigate", "dest": b}]},
            {"expression": "open and count < 2", "actions": []},
        ]}}),
    )
    .unwrap();
    s.execute("select.set", &json!({"ids": [btn]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Prototype;
    crate::proto_panel::open_editor(&u.ctx, Some((btn, 0)));
    u.ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("proto_open_action", btn, 0usize)), vec![1usize]));
    u.frames(3, Vec::new);
    // The else if is complex: it shows as an expression field.
    let field = Slot { node: btn, k: 0, path: vec![1] }.id("proto_cond_expr").with(1usize);
    let rect = u.ctx.read_response(field.with("click")).expect("the expression field shows").rect;
    let type_in = |u: &mut Ui, text: &str| {
        // One click starts editing with the keyboard in the field.
        click(u, rect.center());
        let key = |k, command| egui::Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers { command, ctrl: command, ..Default::default() },
        };
        u.frame(vec![key(egui::Key::A, true)]);
        u.frame(vec![egui::Event::Text(text.into())]);
        u.frame(vec![key(egui::Key::Enter, false)]);
        u.frames(2, Vec::new);
    };
    type_in(&mut u, "count +");
    assert_eq!(condition(&u, btn, 1), "open and (count < 2)", "nothing saved");
    let draft: Option<(String, String, String)> = u.ctx.data(|d| d.get_temp(field.with("draft")));
    assert_eq!(draft.map(|d| (d.1, d.2)), Some(("count +".to_string(), "Something is missing at the end".to_string())));
    type_in(&mut u, "count + 1");
    let draft: Option<(String, String, String)> = u.ctx.data(|d| d.get_temp(field.with("draft")));
    assert_eq!(draft.map(|d| d.2), Some("A condition must be true or false, not a number".to_string()));
    type_in(&mut u, "count == 1 or not open");
    assert_eq!(condition(&u, btn, 1), "(count == 1) or (not open)");
    assert_eq!(u.ctx.data(|d| d.get_temp::<(String, String, String)>(field.with("draft"))), None, "the error is gone");
    // Enter ended the field's editing without reaching the shortcuts (no vector editing of the
    // selected rectangle).
    assert!(matches!(u.app.session.doc().unwrap().node(btn).unwrap().kind, figcraft_doc::NodeKind::Rectangle));
}

#[test]
fn the_presenter_inspects_the_layer_under_the_pointer() {
    let (s, a, _, btn) = setup();
    let mut u = Ui::new(s);
    u.run("proto.present", json!({"start": a}));
    assert_eq!(presenter(&u)["inspect"], json!(false), "off by default");
    let r = rect_of(&presenter(&u)["hotspots"][0]["rect"]);
    u.run("proto.presentOptions", json!({"inspect": true}));
    u.frames(2, Vec::new);
    // The panel takes room: the prototype moves; hover the button where it is now.
    let r2 = rect_of(&presenter(&u)["hotspots"][0]["rect"]);
    assert!(r2.center().x < r.center().x, "{r:?} → {r2:?}");
    u.frame(vec![egui::Event::PointerMoved(r2.center())]);
    u.frames(1, Vec::new);
    assert_eq!(presenter(&u)["inspected"], json!(btn));
    // Elsewhere in the frame: the frame itself; outside it, the last one stays.
    u.frame(vec![egui::Event::PointerMoved(pos2(r2.center().x, r2.max.y + 30.0))]);
    assert_eq!(presenter(&u)["inspected"], json!(a));
    u.frame(vec![egui::Event::PointerMoved(pos2(5.0, 400.0))]);
    assert_eq!(presenter(&u)["inspected"], json!(a));
    assert_eq!(u.app.inspect()["presentOptions"]["inspect"], json!(true));
}

/// The inspected screen frame fills the area its drawing is clipped to: its outline and the halo
/// around it are drawn inside that area, not cut away at its edges.
#[test]
fn the_inspected_screen_keeps_its_outline_inside_the_screen() {
    let (mut s, a, _, _) = setup();
    // On a device, the presented frame draws only into its screen, which the frame fills across.
    s.execute("proto.settings", &json!({"device": "iPhone 16"})).unwrap();
    let mut u = Ui::new(s);
    u.run("proto.present", json!({"start": a}));
    u.run("proto.presentOptions", json!({"inspect": true}));
    u.frames(2, Vec::new);
    let r = rect_of(&presenter(&u)["hotspots"][0]["rect"]);
    u.frame(vec![egui::Event::PointerMoved(pos2(r.center().x, r.max.y + 30.0))]);
    assert_eq!(presenter(&u)["inspected"], json!(a));
    let out = u.frame_output(vec![]);
    let shown = out.shapes.iter().any(|c| match &c.shape {
        egui::Shape::Rect(x) => x.stroke.width == 1.5 && x.rect.width() > c.clip_rect.width() - 20.0 && c.clip_rect.contains_rect(x.rect.expand(3.5)),
        _ => false,
    });
    assert!(shown, "the screen-filling layer's outline shows inside the screen");
}

/// A layer too thin to outline inside the screen's edge (a 2-point line along the top of the
/// screen) is still outlined, as much of it as the screen shows.
#[test]
fn a_thin_layer_along_the_screens_edge_is_still_outlined() {
    let (mut s, a, _, _) = setup();
    s.execute("proto.settings", &json!({"device": "iPhone 16"})).unwrap();
    let line = id(&s.execute("shape.rectangle", &json!({"x": 200, "y": 0, "width": 100, "height": 2, "parent": a})).unwrap());
    let mut u = Ui::new(s);
    u.run("proto.present", json!({"start": a}));
    u.run("proto.presentOptions", json!({"inspect": true}));
    u.frames(2, Vec::new);
    // The button's hotspot (20, 20, 120 × 40 in the frame) places the frame on screen.
    let r = rect_of(&presenter(&u)["hotspots"][0]["rect"]);
    let k = r.width() / 120.0;
    u.frame(vec![egui::Event::PointerMoved(pos2(r.min.x + (250.0 - 20.0) * k, r.min.y + (1.0 - 20.0) * k))]);
    assert_eq!(presenter(&u)["inspected"], json!(line));
    let out = u.frame_output(vec![]);
    let shown = out.shapes.iter().any(|c| match &c.shape {
        egui::Shape::Rect(x) => x.stroke.width == 1.5 && x.rect.expand(1.5).intersect(c.clip_rect).is_positive(),
        _ => false,
    });
    assert!(shown, "the thin layer's outline shows inside the screen");
}

#[test]
fn deleting_a_prototype_interaction_removes_the_interaction_not_the_component() {
    let (s, _a, b, btn) = setup();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Prototype;
    u.run("select.set", json!({"ids": [btn]}));
    crate::proto_panel::open_editor(&u.ctx, Some((btn, 0)));
    u.frames(1, Vec::new);

    assert!(u.app.session.doc().unwrap().node(btn).is_some());
    assert_eq!(u.app.session.doc().unwrap().node(btn).unwrap().interactions.len(), 1);
    assert_eq!(crate::proto_panel::editor(&u.ctx), Some((btn, 0)));

    // Pressing Delete when an interaction is selected should delete the interaction, NOT the component.
    u.key(pos2(100.0, 100.0), egui::Key::Delete);

    assert!(u.app.session.doc().unwrap().node(btn).is_some(), "Bug #767 regression: component was deleted when deleting prototype interaction!");
    assert_eq!(u.app.session.doc().unwrap().node(btn).unwrap().interactions.len(), 0, "the interaction should be removed");
    assert_eq!(crate::proto_panel::editor(&u.ctx), None);

    // Re-add interaction and test Backspace as well.
    u.run("proto.interaction.add", json!({"id": btn, "dest": b}));
    assert_eq!(u.app.session.doc().unwrap().node(btn).unwrap().interactions.len(), 1);
    crate::proto_panel::open_editor(&u.ctx, Some((btn, 0)));
    u.frames(1, Vec::new);
    u.key(pos2(100.0, 100.0), egui::Key::Backspace);
    assert!(u.app.session.doc().unwrap().node(btn).is_some());
    assert_eq!(u.app.session.doc().unwrap().node(btn).unwrap().interactions.len(), 0);
    assert_eq!(crate::proto_panel::editor(&u.ctx), None);

    // When NO interaction is active, Delete deletes the component as normal.
    u.key(pos2(100.0, 100.0), egui::Key::Delete);
    assert!(u.app.session.doc().unwrap().node(btn).is_none(), "when no interaction is selected, Delete removes the layer");
}

/// Edit ▸ Delete from the menu bar does the same as the Delete key (#767).
#[test]
fn edit_delete_from_the_menu_removes_the_open_interaction_not_the_layer() {
    let (s, _a, _b, btn) = setup();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Prototype;
    u.run("select.set", json!({"ids": [btn]}));
    crate::proto_panel::open_editor(&u.ctx, Some((btn, 0)));
    u.frames(1, Vec::new);
    crate::menus::invoke(&mut u.app, "edit.delete");
    let doc = u.app.session.doc().unwrap();
    assert!(doc.node(btn).is_some_and(|n| n.interactions.is_empty()), "the interaction goes, the layer stays");
    assert_eq!(crate::proto_panel::editor(&u.ctx), None);
    crate::menus::invoke(&mut u.app, "edit.delete");
    assert!(u.app.session.doc().unwrap().node(btn).is_none(), "with no interaction open, Edit ▸ Delete deletes the layer");
}

#[test]
fn escape_closes_prototype_editor_and_the_next_deselects() {
    let (s, _a, _b, btn) = setup();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Prototype;
    u.run("select.set", json!({"ids": [btn]}));
    crate::proto_panel::open_editor(&u.ctx, Some((btn, 0)));
    u.frames(1, Vec::new);

    assert_eq!(crate::proto_panel::editor(&u.ctx), Some((btn, 0)));
    assert_eq!(u.app.session.selection(), vec![btn]);

    // First Escape closes the interaction editor; layer remains selected.
    u.key(pos2(100.0, 100.0), egui::Key::Escape);
    assert_eq!(crate::proto_panel::editor(&u.ctx), None);
    assert_eq!(u.app.session.selection(), vec![btn], "layer remains selected");

    // Second Escape clears the selection, not stepping out to the parent frame.
    u.key(pos2(100.0, 100.0), egui::Key::Escape);
    assert!(u.app.session.selection().is_empty(), "the second Escape deselects");
}

/// After a click in the Pages list, Delete that removes an interaction ends the list's hold on the
/// keyboard: with the layer deselected afterwards, Delete doesn't take the page (#859).
#[test]
fn deleting_an_interaction_ends_the_pages_list_focus() {
    let (s, _a, _b, btn) = setup();
    let mut u = Ui::new(s);
    let first = u.app.session.page().unwrap();
    u.run("page.add", json!({}));
    u.run("page.select", json!({"id": first}));
    // As after a click on the page's row (layers_keys_tests clicks the real row).
    u.app.ui.pages_focus = u.app.session.ds().ok().map(|d| d.uid);
    u.app.ui.right_tab = crate::RightTab::Prototype;
    u.run("select.set", json!({"ids": [btn]}));
    crate::proto_panel::open_editor(&u.ctx, Some((btn, 0)));
    u.frames(1, Vec::new);
    u.key(pos2(100.0, 100.0), egui::Key::Delete);
    assert_eq!(u.app.session.doc().unwrap().node(btn).unwrap().interactions.len(), 0);
    assert!(u.app.ui.pages_focus.is_none());
    u.run("select.none", json!({}));
    u.key(pos2(100.0, 100.0), egui::Key::Delete);
    assert_eq!(u.app.session.doc().unwrap().pages.len(), 2, "the page stays");
}
