//! Menu and Actions entries that need an input must collect it in the UI, not send `{}` to the
//! engine (which would show a parameter error or silently use a default).

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, pos2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::dialogs::{MenuInput, SIMPLIFY_DEFAULT, simplify_tolerance};
use crate::layers_drag_tests::Ui;
use crate::menus;

#[test]
fn preference_actions_open_preferences_without_changing_values() {
    let mut ui = Ui::new(Session::new());
    ui.app.session.prefs.language = "en".into();
    ui.app.session.prefs.publish_server = "wss://example.test/".into();
    ui.app.session.prefs.accent = "#0D99FF".into();
    ui.app.session.prefs.tool_foreground = "#123456".into();
    let before = ui.app.session.prefs.clone();
    for id in ["pref.language", "pref.userName", "pref.publishServer", "pref.nudge", "pref.accentColor", "pref.toolForeground"] {
        ui.app.ui.preferences = false;
        menus::invoke(&mut ui.app, id);
        assert!(ui.app.ui.preferences, "{id} did not open Preferences");
        assert!(ui.app.ui.last_error.is_none(), "{id} showed an error");
        assert_eq!(ui.app.session.prefs.language, before.language);
        assert_eq!(ui.app.session.prefs.publish_server, before.publish_server);
        assert_eq!(ui.app.session.prefs.nudge_small, before.nudge_small);
        assert_eq!(ui.app.session.prefs.nudge_big, before.nudge_big);
        assert_eq!(ui.app.session.prefs.accent, before.accent);
        assert_eq!(ui.app.session.prefs.tool_foreground, before.tool_foreground);
    }
    // Programmatic callers still need the actual argument.
    assert!(ui.app.session.execute("pref.language", &json!({})).is_err());
}

#[test]
fn menu_entries_collect_required_arguments_before_running() {
    let mut ui = Ui::new(Session::new());
    for (id, expected) in [
        ("text.link", MenuInput::Link(String::new())),
        ("vector.offset", MenuInput::Offset(0.0)),
        ("vector.simplify", MenuInput::Simplify { amount: SIMPLIFY_DEFAULT, preview: SIMPLIFY_DEFAULT }),
        ("object.moveToPage", MenuInput::MoveToPage),
        ("motion.fromStates", MenuInput::MotionFromStates),
    ] {
        ui.app.ui.menu_input = None;
        menus::invoke(&mut ui.app, id);
        assert_eq!(ui.app.ui.menu_input, Some(expected), "{id}");
        assert!(ui.app.ui.last_error.is_none(), "{id} showed an error");
    }
    ui.frame(vec![]);
    assert!(ui.app.ui.last_error.is_none());
}

/// The Simplify amount opens at the command's own default tolerance, runs from fine to coarse, and
/// stays in range whatever is typed.
#[test]
fn simplify_amount_maps_to_a_tolerance() {
    let near = |a: f64, b: f64| (a - b).abs() < 1e-12;
    assert!(near(simplify_tolerance(SIMPLIFY_DEFAULT), 0.5));
    assert!(near(simplify_tolerance(0.0), 0.05));
    assert!(near(simplify_tolerance(100.0), 5.0));
    let steps: Vec<f64> = (0..=100).map(|a| simplify_tolerance(f64::from(a))).collect();
    assert!(steps.windows(2).all(|w| w[0] < w[1]), "more simplifies more");
    assert!(near(simplify_tolerance(-20.0), simplify_tolerance(0.0)));
    assert!(near(simplify_tolerance(1e9), simplify_tolerance(100.0)));
    assert!(near(simplify_tolerance(f64::NAN), simplify_tolerance(SIMPLIFY_DEFAULT)));
    assert!(near(simplify_tolerance(f64::INFINITY), simplify_tolerance(SIMPLIFY_DEFAULT)));
}

/// A wave 60 high in 40 smooth cubics, each with its own point, made the session's selection.
fn wavy_vector(s: &mut Session) -> NodeId {
    wavy_vector_in(s, json!({}))
}

/// [`wavy_vector`] with more `vector.create` parameters (`parent`).
fn wavy_vector_in(s: &mut Session, mut params: serde_json::Value) -> NodeId {
    let wave = |x: f64| ((x / 60.0).sin() * 30.0, (x / 60.0).cos() * 0.5);
    let mut d = String::from("M0 0");
    for i in 0..40 {
        let (x0, x1) = (f64::from(i) * 20.0, f64::from(i + 1) * 20.0);
        let ((y0, d0), (y1, d1)) = (wave(x0), wave(x1));
        let h = 20.0 / 3.0;
        d += &format!(" C{} {} {} {} {x1} {y1}", x0 + h, y0 + d0 * h, x1 - h, y1 - d1 * h);
    }
    params["path"] = d.into();
    let id = s.execute("vector.create", &params).unwrap()["id"].clone();
    s.execute("select.set", &json!({"ids": [id.clone()]})).unwrap();
    serde_json::from_value(id).unwrap()
}

fn points(s: &Session, id: NodeId) -> usize {
    document_points(s.doc().unwrap(), id)
}

fn document_points(doc: &figcraft_doc::Document, id: NodeId) -> usize {
    let figcraft_doc::NodeKind::Vector { network } = &doc.node(id).unwrap().kind else { panic!("vector") };
    network.vertices.len()
}

/// A higher amount leaves fewer points on a wavy path than a lower one.
#[test]
fn simplify_amount_changes_how_much_is_simplified() {
    let simplified = |amount: f64| {
        let mut s = Session::new();
        let id = wavy_vector(&mut s);
        s.execute("vector.simplify", &json!({"tolerance": simplify_tolerance(amount)})).unwrap();
        points(&s, id)
    };
    let (least, most) = (simplified(0.0), simplified(100.0));
    assert!(most < least, "most leaves {most} points, least {least}");
    assert!(most >= 2, "the path keeps its ends");
}

/// The toolbar dialog previews each amount on the canvas and accepts it as one undoable edit.
#[test]
fn simplify_dialog_applies_the_amount_on_its_slider() {
    let mut s = Session::new();
    let id = wavy_vector(&mut s);
    let before = points(&s, id);
    let undo_steps = s.ds().unwrap().history.undo.len();
    let mut ui = Ui::new(s);
    ui.app.ui.left_collapsed = true;
    menus::invoke(&mut ui.app, "vector.simplify");
    ui.ctx.enable_accesskit();
    // The window is laid out on its first frame and drawn from the next.
    ui.frame(vec![]);
    ui.frame(vec![]);
    let bar = crate::toolbar::bar_rect(&ui.app, &ui.ctx);
    let dialog = ui.ctx.memory(|m| m.area_rect(egui::Id::unique("simplify_dialog"))).unwrap();
    assert!((dialog.center().x - bar.center().x).abs() < 1.0);
    assert!(dialog.bottom() < bar.top() && bar.top() - dialog.bottom() < bar.height());
    let slider = control_bounds(&mut ui, Role::Slider, "Simplify");
    let y = f64::midpoint(slider.y0, slider.y1) as f32;
    click(&mut ui, pos2(slider.x0 as f32 + 1.0, y));
    let fine = document_points(&ui.app.render_preview().unwrap(), id);
    ui.advance_clock(1.0); // A separate click, outside the slider's double-click reset interval.
    click(&mut ui, pos2((slider.x1 - 1.0) as f32, y));
    let Some(MenuInput::Simplify { amount, .. }) = ui.app.ui.menu_input else { panic!("the dialog stays open") };
    assert!(amount > 95.0, "the slider's end is the most: {amount}");
    assert_eq!(points(&ui.app.session, id), before, "nothing runs before Simplify");
    let coarse = document_points(&ui.app.render_preview().unwrap(), id);
    assert!(coarse < fine);
    let field = control_bounds(&mut ui, Role::SpinButton, "Simplify");
    click(&mut ui, pos2(f64::midpoint(field.x0, field.x1) as f32, f64::midpoint(field.y0, field.y1) as f32));
    ui.frame(vec![Event::Text("0".into())]);
    let typed = document_points(&ui.app.render_preview().unwrap(), id);
    assert!(typed > coarse, "typing previews before the field loses focus");
    assert_eq!(points(&ui.app.session, id), before);
    assert_eq!(ui.app.session.ds().unwrap().history.undo.len(), undo_steps);
    let button = control_bounds(&mut ui, Role::Button, "Accept");
    click(&mut ui, pos2(f64::midpoint(button.x0, button.x1) as f32, f64::midpoint(button.y0, button.y1) as f32));
    assert!(ui.app.ui.menu_input.is_none(), "the dialog closes");
    assert!(ui.app.ui.last_error.is_none());
    let after = points(&ui.app.session, id);
    assert_eq!(after, typed);
    assert_eq!(ui.app.session.ds().unwrap().history.undo.len(), undo_steps + 1);
    ui.app.session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(points(&ui.app.session, id), before);
    menus::invoke(&mut ui.app, "vector.simplify");
    ui.frame(vec![]);
    assert!(ui.app.render_preview().is_some());
    ui.frame(vec![Event::Key { key: egui::Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    assert!(ui.app.render_preview().is_none());
    assert_eq!(points(&ui.app.session, id), before);
}

fn control_bounds(ui: &mut Ui, role: Role, label: &str) -> egui::accesskit::Rect {
    let nodes = ui.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let (_, node) = nodes.into_iter().find(|(_, n)| n.role() == role && n.label() == Some(label)).expect("the dialog's control");
    node.bounds().expect("where it is drawn")
}

fn open_simplify_at(ui: &mut Ui, at: f64) {
    menus::invoke(&mut ui.app, "vector.simplify");
    ui.app.ui.menu_input = Some(MenuInput::Simplify { amount: at, preview: at });
}

#[test]
fn simplify_closes_its_preview_and_refuses_to_reopen_on_a_view_link() {
    let (mut h, _) = crate::live_tests::Harness::new();
    let id = wavy_vector(&mut h.app.session);
    let before = points(&h.app.session, id);
    menus::invoke(&mut h.app, "vector.simplify");
    assert!(document_points(&h.app.render_preview().unwrap(), id) < before);

    crate::live_server_tests::joined(&mut h, figcraft_engine::live::Access::View);
    h.app.session.execute("select.set", &json!({"ids": [id]})).unwrap();
    assert!(h.app.render_preview().is_none());
    assert!(h.app.ui.menu_input.is_none());
    assert_eq!(points(&h.app.session, id), before);

    h.app.ui.toast = None;
    menus::invoke(&mut h.app, "vector.simplify");
    assert!(h.app.ui.menu_input.is_none());
    assert_eq!(crate::online_tests::toast(&h), crate::i18n::engine_reason(h.app.session.active_read_only().unwrap()));
}

#[test]
fn simplify_explains_why_an_earlier_version_cannot_be_edited() {
    let mut s = Session::new();
    let id = wavy_vector(&mut s);
    s.execute("file.saveVersion", &json!({"name": "Wave"})).unwrap();
    let mut ui = Ui::new(s);
    menus::invoke(&mut ui.app, "vector.simplify");
    assert!(ui.app.render_preview().is_some());
    ui.app.run("version.preview", json!({"index": 0}));
    ui.app.run("select.set", json!({"ids": [id]}));
    assert!(ui.app.render_preview().is_none());
    assert!(ui.app.ui.menu_input.is_none());
    assert_eq!(ui.app.ui.toast.as_ref().unwrap().0, crate::i18n::engine_reason(figcraft_engine::PREVIEW_READ_ONLY));
}

/// Simplifying a vector inside a main component previews its instances as Accept leaves them.
#[test]
fn simplify_preview_shows_instances_following_their_main_component() {
    let mut s = Session::new();
    let frame = s.execute("node.create", &json!({"type": "frame", "x": 0, "y": 0, "width": 900, "height": 100})).unwrap()["id"].clone();
    let id = wavy_vector_in(&mut s, json!({"parent": frame}));
    let main = s.execute("component.create", &json!({"ids": [frame]})).unwrap()["id"].clone();
    let inst = s.execute("instance.create", &json!({"component": main, "x": 0, "y": 300})).unwrap()["id"].clone();
    let inst: NodeId = serde_json::from_value(inst).unwrap();
    let copy = s.doc().unwrap().node(inst).unwrap().children[0];
    s.execute("select.set", &json!({"ids": [id]})).unwrap();
    let before = points(&s, copy);
    let mut ui = Ui::new(s);
    open_simplify_at(&mut ui, 100.0);
    ui.ctx.enable_accesskit();
    ui.frame(vec![]);
    ui.frame(vec![]);
    let preview = ui.app.render_preview().unwrap();
    assert!(document_points(&preview, copy) < before);
    assert_eq!(points(&ui.app.session, copy), before);
    let button = control_bounds(&mut ui, Role::Button, "Accept");
    click(&mut ui, pos2(f64::midpoint(button.x0, button.x1) as f32, f64::midpoint(button.y0, button.y1) as f32));
    for node in [id, copy] {
        let network = figcraft_engine::vectoredit::network;
        assert_eq!(network(ui.app.session.doc().unwrap(), node).unwrap(), network(&preview, node).unwrap());
    }
}

#[test]
fn simplify_preview_keeps_animated_opacity_at_the_playhead() {
    use figcraft_doc::anim::motion::{AnimProperty, AnimValue};

    let mut s = Session::new();
    let id = wavy_vector(&mut s);
    s.execute("variable.createCollection", &json!({"name": "Theme"})).unwrap();
    s.execute("variable.create", &json!({"collection": "Theme", "name": "fade", "type": "number", "value": 25})).unwrap();
    s.execute("variable.bind", &json!({"ids": [id], "field": "opacity", "variable": "fade"})).unwrap();
    let mut ui = Ui::new(s);
    crate::motion::set_open(&mut ui.app, true);
    ui.app.ui.motion.playhead_ms = 500.0;
    crate::motion::inspector::commit_anim_value(&mut ui.app, id, AnimProperty::Opacity, AnimValue::Scalar(0.75));
    let animated = ui.app.render_preview().unwrap();
    assert_ne!(animated.node(id).unwrap().opacity, ui.app.session.doc().unwrap().node(id).unwrap().opacity);

    open_simplify_at(&mut ui, 100.0);
    ui.ctx.enable_accesskit();
    ui.frame(vec![]);
    ui.frame(vec![]);
    let button = control_bounds(&mut ui, Role::Button, "Accept");
    let preview = ui.app.render_preview().unwrap();
    assert!(document_points(&preview, id) < document_points(&animated, id));
    click(&mut ui, pos2(f64::midpoint(button.x0, button.x1) as f32, f64::midpoint(button.y0, button.y1) as f32));
    assert!(ui.app.ui.menu_input.is_none());
    let accepted = ui.app.render_preview().unwrap();
    assert_eq!(preview.node(id).unwrap().opacity, accepted.node(id).unwrap().opacity);
    assert_eq!(accepted.node(id).unwrap().opacity, animated.node(id).unwrap().opacity);
    assert_eq!(document_points(&preview, id), document_points(&accepted, id));
}

/// In vector edit mode the previewed points are not handles: a drag on one changes nothing until
/// the dialog closes.
#[test]
fn simplify_preview_in_vector_edit_mode_keeps_points_still() {
    let mut s = Session::new();
    let id = wavy_vector(&mut s);
    s.execute("vector.edit.begin", &json!({"id": id})).unwrap();
    let mut ui = Ui::new(s);
    ui.frame(vec![]);
    let network = |ui: &Ui| figcraft_engine::vectoredit::network(ui.app.session.doc().unwrap(), id).unwrap().clone();
    let drag = |ui: &mut Ui| {
        let v = network(ui).vertices[0];
        let w = ui.app.session.doc().unwrap().world_transform(id) * figcraft_geom::Point::new(v.x, v.y);
        let from = ui.app.to_screen(w.x, w.y);
        let to = from + egui::vec2(40.0, 40.0);
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        ui.frame(vec![Event::PointerMoved(from)]);
        ui.frame(vec![button(from, true)]);
        ui.frame(vec![Event::PointerMoved(from + egui::vec2(20.0, 20.0))]);
        ui.frame(vec![Event::PointerMoved(to)]);
        ui.frame(vec![button(to, false)]);
    };
    ui.app.session.execute("vector.edit.select", &json!({"vertices": [1]})).unwrap();
    let key = |ui: &mut Ui, key| {
        for pressed in [true, false] {
            ui.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]);
        }
    };
    let before = network(&ui);
    let undo_steps = ui.app.session.ds().unwrap().history.undo.len();
    open_simplify_at(&mut ui, 100.0);
    ui.frame(vec![]);
    assert!(document_points(&ui.app.render_preview().unwrap(), id) < before.vertices.len());
    drag(&mut ui);
    assert!(network(&ui) == before, "the preview's points don't move the vector's");
    assert_eq!(ui.app.session.ds().unwrap().vector_edit.as_ref().unwrap().vertices, vec![1]);
    for shortcut in [egui::Key::ArrowRight, egui::Key::Delete] {
        key(&mut ui, shortcut);
        assert!(network(&ui) == before, "{shortcut:?} leaves the selected anchor alone");
        assert_eq!(ui.app.session.ds().unwrap().history.undo.len(), undo_steps);
    }
    key(&mut ui, egui::Key::Escape);
    assert!(ui.app.ui.menu_input.is_none());
    key(&mut ui, egui::Key::ArrowRight);
    assert!(network(&ui) != before, "the selected point can be nudged again");
    let before = network(&ui);
    drag(&mut ui);
    assert!(network(&ui) != before, "with the dialog closed the same drag moves the point");
}

fn click(ui: &mut Ui, p: Pos2) {
    for pressed in [true, false] {
        ui.frame(vec![Event::PointerMoved(p), Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }
    ui.frame(vec![]);
}

/// Keyframes from two states is in the Actions palette though it needs its frames, and its dialog
/// keys the selected frame's layers towards the frame picked.
#[test]
fn keyframes_from_two_states_asks_for_the_target_frame() {
    let rows = menus::command_sections("two states");
    assert!(rows.iter().flat_map(|(_, r)| r).any(|r| r.key == "command:motion.fromStates"), "the palette offers it");
    let mut s = Session::new();
    let mut make = |cmd: &str, p: serde_json::Value| s.execute(cmd, &p).unwrap()["id"].as_u64().unwrap();
    let from = make("frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 200, "name": "Start"}));
    let to = make("frame.create", json!({"x": 300, "y": 0, "width": 200, "height": 200, "name": "End"}));
    make("shape.rectangle", json!({"parent": from, "x": 10, "y": 10, "width": 20, "height": 20, "props": {"name": "Card"}}));
    make("shape.rectangle", json!({"parent": to, "x": 400, "y": 10, "width": 20, "height": 20, "props": {"name": "Card"}}));
    s.execute("select.set", &json!({"ids": [from]})).unwrap();
    let mut ui = Ui::new(s);
    menus::invoke(&mut ui.app, "motion.fromStates");
    ui.ctx.enable_accesskit();
    ui.frame(vec![]);
    ui.frame(vec![]);
    let nodes = ui.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let end =
        nodes.iter().find(|(_, n)| n.role() == Role::Button && n.label() == Some("End")).and_then(|(_, n)| n.bounds()).expect("the other frame");
    assert!(!nodes.iter().any(|(_, n)| n.role() == Role::Button && n.label() == Some("Start")), "the selected frame is the start");
    click(&mut ui, pos2(f64::midpoint(end.x0, end.x1) as f32, f64::midpoint(end.y0, end.y1) as f32));
    assert!(ui.app.ui.menu_input.is_none(), "the dialog closes");
    assert!(ui.app.ui.last_error.is_none());
    assert!(ui.app.ui.motion_open, "the timeline opens");
    // The keyed card is selected, so the timeline lists it with its new Position row.
    let page = ui.app.session.page().unwrap();
    let rows = crate::motion::timeline::row_labels(&ui.app, page);
    assert_eq!(rows, ["Card", "Position"], "the timeline shows the new keys");
    let doc = ui.app.session.doc().unwrap();
    assert!(doc.subtree(NodeId(from)).iter().any(|id| !doc.node(*id).unwrap().motion.is_empty()), "the card is keyed");
}

#[test]
fn palette_entries_with_existing_pickers_show_them() {
    let mut ui = Ui::new(Session::new());
    menus::invoke(&mut ui.app, "tool.set");
    assert_eq!(ui.app.ui.tool_flyout, Some("move"));
    ui.app.ui.left_collapsed = true;
    menus::invoke(&mut ui.app, "page.select");
    assert!(!ui.app.ui.left_collapsed);
    assert!(ui.app.ui.pages_open);
    menus::invoke(&mut ui.app, "file.openRecent");
    assert!(ui.app.ui.home);
    assert_eq!(ui.app.ui.home_view.section, crate::home::Section::Recents);
    assert!(ui.app.ui.last_error.is_none());
}

#[test]
fn batch_rename_opens_its_existing_dialog() {
    let mut session = Session::new();
    let id = session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap()["id"].clone();
    session.execute("select.set", &json!({"ids": [id]})).unwrap();
    let mut ui = Ui::new(session);
    menus::invoke(&mut ui.app, "object.batchRename");
    assert_eq!(ui.app.ui.batch_rename.as_ref().map(|d| d.ids.len()), Some(1));
    assert!(ui.app.ui.last_error.is_none());
}

/// Asserts `file.rename` opens the left panel's inline file-name editor (not a dialog),
/// focuses it, and commits the typed name on Enter.
#[test]
fn rename_file_edits_the_file_name_in_place() {
    let mut ui = Ui::new(Session::new());
    ui.app.ui.left_collapsed = true;
    menus::invoke(&mut ui.app, "file.rename");
    assert!(!ui.app.ui.left_collapsed, "the left panel shows the file name");
    assert!(ui.app.ui.menu_input.is_none(), "no dialog");
    ui.frame(vec![]);
    ui.frame(vec![]);
    assert!(!ui.app.ui.rename_file, "the rename started");
    assert!(ui.ctx.memory(|m| m.has_focus(egui::Id::unique("filename").with("te"))), "the file name's editor has the keyboard");
    ui.frame(vec![egui::Event::Text("Brand kit".into())]);
    ui.frame(vec![egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
    assert_eq!(ui.app.session.doc().unwrap().name, "Brand kit");
    assert!(ui.app.ui.last_error.is_none());
}

/// Asserts Dev Mode refuses the left panel's file name field the same way as File ▸ Rename: a
/// click explains why instead of opening an editor, and the file keeps its name.
#[test]
fn dev_mode_refuses_the_file_name_field_like_the_menu() {
    let mut ui = Ui::new(Session::new());
    ui.app.ui.right_tab = crate::RightTab::Inspect;
    ui.frame(vec![]);
    // Inside the header's file name field: below the 40 pt tab bar, left panel after the 56 pt
    // rail, header inset 14 pt, field y 14..34 within the header.
    let at = pos2(110.0, 64.0);
    ui.button(at, true);
    ui.button(at, false);
    ui.frame(vec![]);
    assert!(ui.app.ui.toast.as_ref().is_some_and(|(m, _)| m.contains("Shift+D")), "the click refuses with the Dev Mode message");
    assert!(!ui.ctx.memory(|m| m.has_focus(egui::Id::unique("filename").with("te"))), "no editor opens");
    ui.frame(vec![Event::Text("Renamed in Dev Mode".into())]);
    ui.frame(vec![Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]);
    assert_eq!(ui.app.session.doc().unwrap().name, "Untitled", "the file name is unchanged");
}
