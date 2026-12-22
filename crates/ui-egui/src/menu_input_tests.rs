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
        ("vector.simplify", MenuInput::Simplify(SIMPLIFY_DEFAULT)),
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
    let wave = |x: f64| ((x / 60.0).sin() * 30.0, (x / 60.0).cos() * 0.5);
    let mut d = String::from("M0 0");
    for i in 0..40 {
        let (x0, x1) = (f64::from(i) * 20.0, f64::from(i + 1) * 20.0);
        let ((y0, d0), (y1, d1)) = (wave(x0), wave(x1));
        let h = 20.0 / 3.0;
        d += &format!(" C{} {} {} {} {x1} {y1}", x0 + h, y0 + d0 * h, x1 - h, y1 - d1 * h);
    }
    let id = s.execute("vector.create", &json!({"path": d})).unwrap()["id"].clone();
    s.execute("select.set", &json!({"ids": [id.clone()]})).unwrap();
    serde_json::from_value(id).unwrap()
}

fn points(s: &Session, id: NodeId) -> usize {
    let figcraft_doc::NodeKind::Vector { network } = &s.doc().unwrap().node(id).unwrap().kind else { panic!("vector") };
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

/// The dialog itself: the slider sets the amount, and Simplify runs the command at it and closes.
#[test]
fn simplify_dialog_applies_the_amount_on_its_slider() {
    let mut s = Session::new();
    let id = wavy_vector(&mut s);
    let before = points(&s, id);
    let mut ui = Ui::new(s);
    menus::invoke(&mut ui.app, "vector.simplify");
    ui.ctx.enable_accesskit();
    // The window is laid out on its first frame and drawn from the next.
    ui.frame(vec![]);
    ui.frame(vec![]);
    let find = |ui: &mut Ui, role: Role| {
        let nodes = ui.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes;
        let (_, node) = nodes.into_iter().find(|(_, n)| n.role() == role && n.label() == Some("Simplify")).expect("the dialog's control");
        node.bounds().expect("where it is drawn")
    };
    let slider = find(&mut ui, Role::Slider);
    click(&mut ui, pos2((slider.x1 - 1.0) as f32, f64::midpoint(slider.y0, slider.y1) as f32));
    let Some(MenuInput::Simplify(amount)) = ui.app.ui.menu_input else { panic!("the dialog stays open") };
    assert!(amount > 95.0, "the slider's end is the most: {amount}");
    assert_eq!(points(&ui.app.session, id), before, "nothing runs before Simplify");
    let button = find(&mut ui, Role::Button);
    click(&mut ui, pos2(f64::midpoint(button.x0, button.x1) as f32, f64::midpoint(button.y0, button.y1) as f32));
    assert!(ui.app.ui.menu_input.is_none(), "the dialog closes");
    assert!(ui.app.ui.last_error.is_none());
    let after = points(&ui.app.session, id);
    assert!(after < before, "{after} points left of {before}");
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
