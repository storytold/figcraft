//! An embed (the browser build at `<web>embed#join=<view link>`): it joins at once, shows the
//! file's canvas with nothing to edit with (no tabs, toolbar or panels, and they can't be brought
//! back; the pointer and keys only look around), framed on the layer the link names, or with
//! `#play` its prototype; it refuses a link that could change the file, and an address without a
//! link only says so.

use egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2};
use figcraft_engine::live::{Access, Event as LiveEvent, Status};
use serde_json::json;

use crate::live_tests::{Harness, has_text};
use crate::present_tests::id;

const LINK: &str = "figcraft://join?host=127.0.0.1:47900&file=f&token=t";

/// Embed the file behind `link` with `access`, its prototype if `play`; joined and synced.
fn embed(h: &mut Harness, link: &str, access: Access, play: bool) {
    h.app.session.execute("select.set", &json!({"ids": []})).unwrap();
    crate::view_only::embed(&mut h.app, Some(link), play, None);
    assert!(has_text(&h.frames(2), "Opening the file…"), "until the file is here");
    assert!(h.app.ui.live.join.is_none() && h.app.ui.live.joining.is_none(), "no Join dialog: the link is joined at once");
    h.welcome_as(access);
    h.sync_as(access);
    h.frames(3);
}

/// The window embedding a file with a frame to start at behind `LINK`.
fn embedded(access: Access, play: bool) -> Harness {
    let (mut h, _) = Harness::new();
    h.app.session.execute("frame.create", &json!({"x": 400, "y": 0, "width": 200, "height": 200, "name": "Start"})).unwrap();
    embed(&mut h, LINK, access, play);
    h
}

fn note(h: &Harness) -> String {
    h.app.inspect()["viewOnly"]["note"].as_str().unwrap_or_default().to_string()
}

fn key(key: Key, modifiers: Modifiers) -> Vec<Event> {
    [true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }).into()
}

fn press(p: Pos2, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton { pos: p, button, pressed, modifiers: Modifiers::NONE }
}

#[test]
fn the_canvas_shows_with_nothing_to_edit_with() {
    let mut h = embedded(Access::View, false);
    assert!(note(&h).is_empty(), "{}", note(&h));
    assert!(h.app.session.live_shared(), "the joined file is in front");
    let shapes = h.frames(2);
    assert!(!has_text(&shapes, "Share") && !has_text(&shapes, "Layers"), "no toolbar or panels");
    assert!(h.app.session.ds().unwrap().view.ui_hidden);
    h.app.run("view.toggleUi", json!({}));
    h.frames(2);
    assert!(h.app.session.ds().unwrap().view.ui_hidden, "the interface can't be shown again");
    assert!(h.app.ui.present.is_none());
}

#[test]
fn a_frame_far_from_the_rest_is_framed_then_let_go() {
    let (mut h, _) = Harness::new();
    let frame =
        |h: &mut Harness, x: i32, y: i32| id(&h.app.session.execute("frame.create", &json!({"x": x, "y": y, "width": 200, "height": 200})).unwrap());
    frame(&mut h, -6000, 3000);
    frame(&mut h, 0, -5000);
    let far = frame(&mut h, 6000, 5000);
    embed(&mut h, &format!("{LINK}&node={}", far.0), Access::View, false);
    h.frames(3);
    let ds = h.app.session.ds().unwrap();
    assert!((6000.0..=6200.0).contains(&ds.view.cx) && (5000.0..=5200.0).contains(&ds.view.cy), "on the frame the link names");
    assert!(ds.view.zoom >= 1.0, "zoomed to that frame, not the whole page");
    assert!(ds.selection.is_empty(), "and nothing is selected");
}

#[test]
fn the_pointer_and_keys_only_look_around() {
    let mut h = embedded(Access::View, false);
    let before = h.app.session.doc().unwrap().clone();
    let tool = h.app.session.tool.tool;
    let zoom = h.app.session.ds().unwrap().view.zoom;
    let (a, b) = (pos2(500.0, 400.0), pos2(700.0, 550.0));
    for button in [PointerButton::Secondary, PointerButton::Primary] {
        h.frame(vec![Event::PointerMoved(a), press(a, button, true)]);
        h.frame(vec![Event::PointerMoved(b)]);
        h.frame(vec![press(b, button, false)]);
        assert!(h.app.ui.context_menu.is_none(), "{button:?}: no context menu");
    }
    for pressed in [true, false] {
        h.frame(vec![Event::PointerMoved(a), press(a, PointerButton::Secondary, pressed)]);
    }
    h.frames(2);
    assert!(h.app.ui.context_menu.is_none(), "a right click opens no context menu");
    for (k, m) in [
        (Key::A, Modifiers::COMMAND),
        (Key::R, Modifiers::NONE),
        (Key::F10, Modifiers::SHIFT),
        (Key::Delete, Modifiers::NONE),
        (Key::D, Modifiers::COMMAND),
    ] {
        h.frame(key(k, m));
        h.frame(vec![Event::Text(format!("{k:?}").to_lowercase())]);
    }
    h.frames(2);
    assert!(h.app.ui.context_menu.is_none(), "no context menu from the keyboard");
    assert!(h.app.session.selection().is_empty(), "nothing was selected");
    assert_eq!(h.app.session.tool.tool, tool, "no tool was picked");
    assert!(h.app.session.doc().unwrap() == &before, "the file is unchanged");
    h.frame(vec![Event::PointerMoved(a), Event::Zoom(2.0)]);
    assert!(h.app.session.ds().unwrap().view.zoom > zoom, "zooming still works");
}

#[test]
fn a_kept_measurement_is_read_but_not_edited_from_the_keyboard() {
    use egui::accesskit::{Action, ActionRequest, Role, TreeId};
    let (mut h, _) = Harness::new();
    let s = &mut h.app.session;
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 200, "name": "Start"})).unwrap());
    let a = id(&s.execute("shape.rectangle", &json!({"x": 40, "y": 60, "width": 120, "height": 80, "parent": f})).unwrap());
    s.execute("devMode.addMeasurement", &json!({"from": a, "side": "top"})).unwrap();
    embed(&mut h, LINK, Access::View, false);
    h.ctx.enable_accesskit();
    h.frames(2);
    // Read: the measurement is there for assistive technology, named by its label.
    let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    let (node, _) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::ListBoxOption && n.label().is_some_and(|l| l.contains("measurement")))
        .expect("the measurement's node");
    let node = *node;
    // Focused there, Enter opens no label field and Delete removes nothing.
    let focus = ActionRequest { action: Action::Focus, target_tree: TreeId::ROOT, target_node: node, data: None };
    h.frame(vec![Event::AccessKitActionRequest(focus)]);
    h.frames(1);
    let tree = h.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    assert_eq!(tree.focus, node, "the measurement has the keyboard");
    let before = h.app.session.doc().unwrap().clone();
    for k in [Key::Enter, Key::Delete] {
        h.frame(key(k, Modifiers::NONE));
        h.frames(1);
    }
    let shapes = h.frames(2);
    assert!(crate::dev_mode::label_line(&h.app).is_none(), "no label field");
    assert!(!has_text(&shapes, "Remove measurement"), "no menu");
    assert!(h.app.session.doc().unwrap() == &before, "the file is unchanged");
    assert!(h.app.session.selection().is_empty(), "nothing was selected");
}

#[test]
fn play_starts_the_prototype() {
    let h = embedded(Access::View, true);
    assert!(note(&h).is_empty(), "{}", note(&h));
    assert!(h.app.ui.present.is_some(), "the presenter plays the joined file");
}

#[test]
fn a_prototype_stops_when_its_link_is_revoked() {
    let mut h = embedded(Access::View, true);
    assert!(h.app.ui.present.is_some());
    h.send(vec![LiveEvent::Status(Status::Failed { reason: "The link was revoked.".into() })]);
    let shapes = h.frames(3);
    assert!(h.app.ui.present.is_none(), "the presenter ended");
    assert!(!note(&h).is_empty() && has_text(&shapes, &note(&h)), "and says why");
}

#[test]
fn a_link_that_could_edit_is_left() {
    for access in [Access::Edit, Access::Comment] {
        let h = embedded(access, false);
        assert!(note(&h).contains("Only a view link"), "{access:?}: {}", note(&h));
        assert!(!h.app.session.live_shared(), "{access:?}: the session was left");
    }
}

#[test]
fn an_address_without_a_link_only_says_so() {
    for link in [None, Some(" ")] {
        let (mut h, _) = Harness::new();
        crate::view_only::embed(&mut h.app, link, false, None);
        let shapes = h.frames(3);
        assert!(has_text(&shapes, "This address names no file to show."), "{link:?}");
        assert!(h.app.ui.live.join.is_none() && h.app.ui.live.joining.is_none(), "{link:?}: nothing joined");
        assert!(!has_text(&shapes, "Layers") && !has_text(&shapes, "Share"), "{link:?}: no editor");
    }
}
