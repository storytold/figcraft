//! Menu and Actions entries that need an input must collect it in the UI, not send `{}` to the
//! engine (which would show a parameter error or silently use a default).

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
    let before = ui.app.session.prefs.clone();
    for id in ["pref.language", "pref.userName", "pref.publishServer", "pref.nudge"] {
        ui.app.ui.preferences = false;
        menus::invoke(&mut ui.app, id);
        assert!(ui.app.ui.preferences, "{id} did not open Preferences");
        assert!(ui.app.ui.last_error.is_none(), "{id} showed an error");
        assert_eq!(ui.app.session.prefs.language, before.language);
        assert_eq!(ui.app.session.prefs.publish_server, before.publish_server);
        assert_eq!(ui.app.session.prefs.nudge_small, before.nudge_small);
        assert_eq!(ui.app.session.prefs.nudge_big, before.nudge_big);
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
    assert!((simplify_tolerance(SIMPLIFY_DEFAULT) - 0.5).abs() < 1e-12);
    assert!((simplify_tolerance(0.0) - 0.05).abs() < 1e-12);
    assert!((simplify_tolerance(100.0) - 5.0).abs() < 1e-12);
    let steps: Vec<f64> = (0..=100).map(|a| simplify_tolerance(f64::from(a))).collect();
    assert!(steps.windows(2).all(|w| w[0] < w[1]), "more simplifies more");
    assert_eq!(simplify_tolerance(-20.0), simplify_tolerance(0.0));
    assert_eq!(simplify_tolerance(1e9), simplify_tolerance(100.0));
    assert_eq!(simplify_tolerance(f64::NAN), simplify_tolerance(SIMPLIFY_DEFAULT));
    assert_eq!(simplify_tolerance(f64::INFINITY), simplify_tolerance(SIMPLIFY_DEFAULT));
}

/// A higher amount leaves fewer points on a wavy path than a lower one.
#[test]
fn simplify_amount_changes_how_much_is_simplified() {
    // A wave 60 high in 40 smooth cubics, each with its own point.
    let wave = |x: f64| ((x / 60.0).sin() * 30.0, (x / 60.0).cos() * 0.5);
    let mut d = String::from("M0 0");
    for i in 0..40 {
        let (x0, x1) = (f64::from(i) * 20.0, f64::from(i + 1) * 20.0);
        let ((y0, d0), (y1, d1)) = (wave(x0), wave(x1));
        let h = 20.0 / 3.0;
        d += &format!(" C{} {} {} {} {x1} {y1}", x0 + h, y0 + d0 * h, x1 - h, y1 - d1 * h);
    }
    let points = |amount: f64| {
        let mut s = Session::new();
        let id = s.execute("vector.create", &json!({"path": d})).unwrap()["id"].clone();
        s.execute("vector.simplify", &json!({"ids": [id.clone()], "tolerance": simplify_tolerance(amount)})).unwrap();
        let id = serde_json::from_value(id).unwrap();
        let figcraft_doc::NodeKind::Vector { network } = &s.doc().unwrap().node(id).unwrap().kind else { panic!("vector") };
        network.vertices.len()
    };
    let (least, most) = (points(0.0), points(100.0));
    assert!(most < least, "most leaves {most} points, least {least}");
    assert!(most >= 2, "the path keeps its ends");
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
