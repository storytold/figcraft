//! Keyboard shortcuts driven through egui headless: number keys for opacity (two quick digits make
//! an exact percentage), Shift+0/1/2 zoom, alignment and Shift+E/Shift+D panel keys, Cmd/Ctrl+K on
//! the canvas and while editing text, text formatting keys while editing, and the hold-Z zoom tool.
//! Every binding's keys also reach it as a control channel `ui.input` key on each platform. The
//! driven modifiers are Cmd/Alt/Shift only, which mean the same on every platform.

use egui::{Event, Key, Modifiers, pos2};
use figcraft_doc::{NodeId, TextDecoration};
use figcraft_engine::Session;
use figcraft_engine::keymap::{self, KEYS, Platform};
use serde_json::json;

use crate::RightTab;
use crate::layers_drag_tests::Ui;

fn id(v: serde_json::Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// The keys the user chose are the whole process's here, not each test's: a test that changes them, or presses a key
/// another test changes, holds this while it runs, so a Reset all in one never lands in the middle of another.
pub(crate) fn user_keys() -> std::sync::MutexGuard<'static, ()> {
    static USER_KEYS: std::sync::Mutex<()> = std::sync::Mutex::new(());
    USER_KEYS.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn press(u: &mut Ui, key: Key, modifiers: Modifiers) {
    u.frame(vec![
        Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers },
        Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers },
    ]);
}

fn opacity(u: &Ui, id: NodeId) -> f32 {
    u.app.session.doc().unwrap().node(id).unwrap().opacity
}

fn zoom(u: &Ui) -> f64 {
    u.app.session.ds().unwrap().view.zoom
}

/// Longer than the window for a second opacity digit.
fn pause(u: &mut Ui) {
    for _ in 0..60 {
        u.frame(vec![]);
    }
}

/// Two rectangles, both selected.
fn setup() -> (Ui, NodeId, NodeId) {
    let mut s = Session::new();
    let a = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap());
    let b = id(s.execute("shape.rectangle", &json!({"x": 100, "y": 30, "width": 20, "height": 20})).unwrap());
    s.execute("select.set", &json!({"ids": [a, b]})).unwrap();
    (Ui::new(s), a, b)
}

#[test]
fn every_shortcut_reaches_something_the_app_runs() {
    for b in KEYS {
        assert!(crate::menus::available(b.id), "{} is bound but nothing runs it", b.id);
    }
}

/// Every binding's own keys, sent as a control channel `ui.input` key, are keys it fires on, on
/// each platform: on macOS a Cmd shortcut used to arrive with Ctrl held as well, which the exact
/// comparison there never matched (#2361).
#[test]
fn every_shortcuts_keys_sent_as_control_input_reach_it_on_each_platform() {
    for platform in [Platform::Mac, Platform::Other] {
        for b in KEYS {
            for spec in b.keys(platform) {
                let Some((m, key)) = keymap::parse(spec) else { continue };
                let event = json!({"key": key, "shift": m.shift, "alt": m.alt, "cmd": m.cmd, "ctrl": m.ctrl});
                let got = crate::shortcuts::mods(crate::control::synthetic_mods(platform, &event));
                assert!(keymap::matches(spec, platform, key, got), "{spec} ({}) sent as control input on {platform:?}", b.id);
            }
        }
    }
}

#[test]
fn number_keys_set_opacity_and_two_quick_digits_an_exact_percentage() {
    let (mut u, a, b) = setup();
    press(&mut u, Key::Num5, Modifiers::NONE);
    assert_eq!((opacity(&u, a), opacity(&u, b)), (0.5, 0.5));
    pause(&mut u);
    // 4 then 5 straight after: 45%.
    press(&mut u, Key::Num4, Modifiers::NONE);
    assert_eq!(opacity(&u, a), 0.4);
    press(&mut u, Key::Num5, Modifiers::NONE);
    assert_eq!(opacity(&u, a), 0.45);
    // A pause starts over: 0 alone is 100%.
    pause(&mut u);
    press(&mut u, Key::Num0, Modifiers::NONE);
    assert_eq!(opacity(&u, a), 1.0);
    // Off in Preferences: digits do nothing.
    u.app.run("pref.numberKeysOpacity", json!({"on": false}));
    pause(&mut u);
    press(&mut u, Key::Num3, Modifiers::NONE);
    assert_eq!(opacity(&u, a), 1.0);
}

#[test]
fn shift_three_zooms_to_selection_or_fits_the_page() {
    let (mut u, _, b) = setup();
    u.app.run("select.set", json!({"ids": [b]}));
    press(&mut u, Key::Num3, Modifiers::SHIFT);
    let selected = zoom(&u);
    u.app.run("select.none", json!({}));
    press(&mut u, Key::Num3, Modifiers::SHIFT);
    let page = zoom(&u);
    assert!(page < selected);
    press(&mut u, Key::Num1, Modifiers::SHIFT);
    assert_eq!(zoom(&u), page);
}

#[test]
fn shift_digits_zoom() {
    let (mut u, _, b) = setup();
    u.app.run("view.set", json!({"zoom": 0.5}));
    press(&mut u, Key::Num0, Modifiers::SHIFT);
    assert_eq!(zoom(&u), 1.0, "Shift+0: 100%");
    // Shift+1 arrives as `!` on most layouts.
    press(&mut u, Key::Exclamationmark, Modifiers::SHIFT);
    let fit = zoom(&u);
    assert!(fit > 1.0, "Shift+1 fits the two small rectangles: {fit}");
    u.app.run("select.set", json!({"ids": [b]}));
    press(&mut u, Key::Num2, Modifiers::SHIFT);
    assert!(zoom(&u) > fit, "Shift+2 fits the smaller selection");
    let v = &u.app.session.ds().unwrap().view;
    // Centred in the canvas above the bottom toolbar: the page centre sits half the toolbar's strip lower.
    // The strip is the canvas's bottom edge less the pill's top, worked out here, not read back.
    let strip = f64::from(u.app.canvas.rect.max.y - crate::toolbar::pill_rect(u.app.canvas.rect, u.app.canvas.rect, 0.0).min.y);
    assert!(strip > 20.0 && strip < 200.0, "the pill is a toolbar's height: {strip}");
    assert!((v.bottom_inset - strip).abs() < 1e-3, "the app gives the engine the pill's strip: {} vs {strip}", v.bottom_inset);
    let expect_cy = 40.0 + strip / 2.0 / v.zoom;
    assert_eq!(v.cx, 110.0, "centred on it");
    assert!((v.cy - expect_cy).abs() < 1e-9, "centred above the toolbar: {} vs {expect_cy}", v.cy);
    // `+` and `-` step the zoom.
    let z = zoom(&u);
    press(&mut u, Key::Minus, Modifiers::NONE);
    let out = zoom(&u);
    assert!(out < z, "- zooms out");
    press(&mut u, Key::Plus, Modifiers::SHIFT);
    assert!(zoom(&u) > out, "+ zooms in");
}

#[test]
fn alignment_keys() {
    let (mut u, a, b) = setup();
    let x = |u: &Ui, id: NodeId| u.app.session.doc().unwrap().world_bounds(id).unwrap();
    press(&mut u, Key::D, Modifiers::ALT);
    assert_eq!((x(&u, a).x1, x(&u, b).x1), (120.0, 120.0), "Alt+D aligns right edges");
    press(&mut u, Key::W, Modifiers::ALT);
    assert_eq!((x(&u, a).y0, x(&u, b).y0), (0.0, 0.0), "Alt+W aligns tops");
    press(&mut u, Key::V, Modifiers::ALT);
    assert_eq!((x(&u, a).center().y, x(&u, b).center().y), (20.0, 20.0), "Alt+V centres vertically");
}

#[test]
fn panel_keys_and_cmd_k() {
    let (mut u, _, _) = setup();
    press(&mut u, Key::E, Modifiers::SHIFT);
    assert_eq!(u.app.ui.right_tab, RightTab::Prototype, "Shift+E: Prototype");
    press(&mut u, Key::E, Modifiers::SHIFT);
    assert_eq!(u.app.ui.right_tab, RightTab::Design, "and back to Design");
    press(&mut u, Key::D, Modifiers::SHIFT);
    assert_eq!(u.app.ui.right_tab, RightTab::Inspect, "Shift+D: Dev Mode");
    press(&mut u, Key::D, Modifiers::SHIFT);
    assert_eq!(u.app.ui.right_tab, RightTab::Design);
    let collapsed = u.app.ui.left_collapsed;
    let minimized = |u: &Ui| u.app.session.ds().unwrap().view.ui_minimized;
    press(&mut u, Key::Backslash, Modifiers::SHIFT | Modifiers::COMMAND);
    assert!(minimized(&u), "Shift+Cmd+\\ minimizes the interface");
    assert_eq!(u.app.ui.left_collapsed, collapsed, "without collapsing the left sidebar for good");
    press(&mut u, Key::Backslash, Modifiers::SHIFT | Modifiers::COMMAND);
    assert!(!minimized(&u), "and back");
    press(&mut u, Key::K, Modifiers::COMMAND);
    assert!(u.app.ui.palette.is_some(), "Cmd+K opens Actions on the canvas");
}

#[test]
fn text_keys_while_editing() {
    let mut s = Session::new();
    let t = id(s.execute("text.create", &json!({"text": "Hello", "x": 0, "y": 0})).unwrap());
    s.execute("select.set", &json!({"ids": [t]})).unwrap();
    let mut u = Ui::new(s);
    press(&mut u, Key::Enter, Modifiers::NONE);
    assert!(u.app.session.ds().unwrap().text_edit.is_some(), "Enter edits the text");
    press(&mut u, Key::A, Modifiers::COMMAND);
    press(&mut u, Key::U, Modifiers::COMMAND);
    let style = |u: &Ui| u.app.session.doc().unwrap().node(t).unwrap().kind.text().unwrap().style_at(1).clone();
    assert_eq!(style(&u).decoration, TextDecoration::Underline, "Cmd+U underlines the selection");
    let size = style(&u).font_size;
    press(&mut u, Key::Period, Modifiers::SHIFT | Modifiers::COMMAND);
    assert!(style(&u).font_size > size, "Cmd+Shift+> grows the text");
    // Plain letters type; Cmd+K doesn't open Actions while editing.
    press(&mut u, Key::K, Modifiers::COMMAND);
    assert!(u.app.ui.palette.is_none());
    assert!(u.app.session.ds().unwrap().text_edit.is_some(), "still editing");
}

#[test]
fn hold_z_zoom_tool() {
    let (mut u, _, _) = setup();
    u.app.run("view.set", json!({"zoom": 1.0}));
    let p = pos2(700.0, 450.0);
    let held = Modifiers::NONE;
    u.frame(vec![Event::PointerMoved(p), Event::Key { key: Key::Z, physical_key: None, pressed: true, repeat: false, modifiers: held }]);
    let before = u.app.to_page(p);
    u.button(p, true);
    u.button(p, false);
    assert_eq!(zoom(&u), 2.0, "a click with Z held zooms in a step");
    let after = u.app.to_page(p);
    assert!((before.x - after.x).abs() < 0.01 && (before.y - after.y).abs() < 0.01, "about the pointer");
    assert_eq!(u.app.session.selection().len(), 2, "the click didn't reach the move tool");
    u.frame(vec![Event::Key { key: Key::Z, physical_key: None, pressed: false, repeat: false, modifiers: held }]);
    u.button(p, true);
    u.button(p, false);
    assert_eq!(zoom(&u), 2.0, "released: clicks select again");
}

#[test]
fn shortcuts_panel_opens_switches_tabs_and_searches() {
    let (mut u, _, _) = setup();
    // Ctrl+Shift+? (Control on macOS too).
    press(&mut u, Key::Questionmark, Modifiers { ctrl: true, command: !cfg!(target_os = "macos"), shift: true, ..Modifiers::NONE });
    assert!(u.app.ui.shortcuts_panel, "Ctrl+Shift+? opens the panel");
    for g in figcraft_engine::keymap::Group::ALL {
        u.app.ui.shortcuts_tab = g;
        u.frame(vec![]);
    }
    u.app.ui.shortcuts_query = "zoom".into();
    u.frame(vec![]);
    u.app.ui.shortcuts_query = "no such shortcut".into();
    u.frame(vec![]);
    u.app.run("help.shortcuts", json!({}));
    assert!(!u.app.ui.shortcuts_panel, "the command toggles it");
}

#[test]
fn shortcuts_panel_does_not_show_on_the_home_screen() {
    let mut u = Ui::new(Session::empty());
    u.app.ui.home = true;
    u.app.ui.shortcuts_panel = true;
    u.frame(vec![]);
    assert!(!u.app.ui.shortcuts_panel, "the panel closes on the home screen");
}

/// The strip the bottom toolbar covers is given to the engine while the toolbar shows and is zero
/// when the interface is hidden.
#[test]
fn the_toolbar_strip_is_zero_when_the_interface_is_hidden() {
    let (mut u, _, _) = setup();
    u.frame(vec![]);
    u.frame(vec![]);
    assert!(u.app.session.ds().unwrap().view.bottom_inset > 0.0, "shown");
    u.app.session.ds_mut().unwrap().view.ui_hidden = true;
    u.frame(vec![]);
    assert_eq!(u.app.session.ds().unwrap().view.bottom_inset, 0.0, "hidden");
}

/// Puts these commands' default keys back when the test ends, a failing one too.
struct DefaultKeys<'a>(&'a mut Ui, &'static [&'static str]);

impl Drop for DefaultKeys<'_> {
    fn drop(&mut self) {
        for id in self.1 {
            self.0.app.run("pref.shortcut", json!({"id": id, "reset": true}));
        }
    }
}

/// A copy event (Cmd/Ctrl+C delivered on its own, without its key) runs what the chord does in the
/// file in front: a design file's binding in a design file, never on a board.
#[test]
fn a_copy_event_runs_the_chords_binding_for_the_file_in_front() {
    let _keys = user_keys();
    let mut s = Session::new();
    let mut variants = Vec::new();
    let mut bgs = Vec::new();
    for (k, name) in ["Size=S", "Size=L"].into_iter().enumerate() {
        let f = id(s.execute("frame.create", &json!({"x": k * 200, "y": 0, "width": 120, "height": 40, "name": name})).unwrap());
        bgs.push(id(s
            .execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 120, "height": 40, "parent": f, "props": {"name": "Bg"}}))
            .unwrap()));
        variants.push(id(s.execute("component.create", &json!({"ids": [f]})).unwrap()));
    }
    s.execute("component.combineVariants", &json!({"ids": variants})).unwrap();
    s.execute("select.set", &json!({"ids": [bgs[0]]})).unwrap();
    let mut u = Ui::new(s);
    let u = DefaultKeys(&mut u, &["select.matchingVariants", "edit.copy"]);
    u.0.app.run("pref.shortcut", json!({"id": "select.matchingVariants", "keys": ["Cmd+C"], "replace": true})).unwrap();

    u.0.frame_with(vec![Event::Copy], Modifiers::COMMAND);
    assert_eq!(u.0.app.session.selection(), bgs, "in a design file the chord's design binding ran");
    assert!(u.0.app.session.clipboard.nodes.is_empty(), "and nothing was copied");

    u.0.app.run("file.newBoard", json!({})).unwrap();
    let sticky = id(u.0.app.session.execute("board.sticky", &json!({"x": 0, "y": 0})).unwrap());
    u.0.app.session.execute("select.set", &json!({"ids": [sticky]})).unwrap();
    u.0.frame(vec![]);
    u.0.frame_with(vec![Event::Copy], Modifiers::COMMAND);
    assert_eq!(u.0.app.session.selection(), [sticky], "on a board the design binding stays out");
    assert!(!u.0.app.session.clipboard.nodes.is_empty(), "and the copy event copies");
}
