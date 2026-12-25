//! Prototype presentation settings through the session: the device's rotation (saved in the
//! file), the presenter's scale options and explicit variable modes set back to Auto.

use figcraft_doc::proto::{DeviceRotation, PrototypeSettings};
use figcraft_doc::{NodeId, NodeKind};
use serde_json::json;

use crate::Session;
use crate::params::id_of;

fn settings(s: &Session) -> PrototypeSettings {
    let doc = s.doc().unwrap();
    match &doc.node(s.page().unwrap()).unwrap().kind {
        NodeKind::Page { prototype, .. } => prototype.clone(),
        _ => panic!("not a page"),
    }
}

#[test]
fn device_rotation_turns_phones_and_tablets_and_is_saved() {
    let mut s = Session::new();
    s.execute("proto.settings", &json!({"device": "iPhone 16"})).unwrap();
    assert_eq!(settings(&s).rotation, DeviceRotation::Portrait);
    assert_eq!(settings(&s).device().map(|d| (d.width, d.height)), Some((393.0, 852.0)));
    // Landscape swaps the screen's sides.
    s.execute("proto.settings", &json!({"rotation": "landscape"})).unwrap();
    assert!(settings(&s).landscape());
    assert_eq!(settings(&s).device().map(|d| (d.width, d.height)), Some((852.0, 393.0)));
    // Undoable, and degrees work too.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(settings(&s).rotation, DeviceRotation::Portrait);
    s.execute("proto.settings", &json!({"rotation": 90})).unwrap();
    assert!(settings(&s).landscape());
    // Laptops and desktops don't turn: the rotation is kept but doesn't apply.
    s.execute("proto.settings", &json!({"device": "MacBook Air"})).unwrap();
    assert_eq!(settings(&s).rotation, DeviceRotation::Landscape);
    assert!(!settings(&s).landscape());
    assert_eq!(settings(&s).device().map(|d| (d.width, d.height)), Some((1280.0, 832.0)));
    // Junk is refused and changes nothing.
    for bad in [json!("sideways"), json!(45), json!(true), json!({}), json!(f64::MAX)] {
        assert!(s.execute("proto.settings", &json!({"rotation": bad})).is_err(), "{bad}");
    }
    assert_eq!(settings(&s).rotation, DeviceRotation::Landscape);
    // Saved in the file and read back; files without it open in portrait.
    s.execute("proto.settings", &json!({"device": "iPad mini"})).unwrap();
    let bytes = figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
    let (doc, _) = figcraft_format::load_bytes(&bytes).unwrap();
    let NodeKind::Page { prototype, .. } = &doc.node(doc.pages[0]).unwrap().kind else { panic!("not a page") };
    assert_eq!(prototype.device().map(|d| (d.width, d.height)), Some((1133.0, 744.0)));
    let old: PrototypeSettings = serde_json::from_value(json!({"device": "iPhone 16"})).unwrap();
    assert_eq!(old.rotation, DeviceRotation::Portrait);
}

#[test]
fn present_options_ask_the_ui_and_check_their_values() {
    let mut s = Session::new();
    s.ui_requests.clear();
    s.execute("proto.presentOptions", &json!({"scale": "fitWidth", "deviceFrame": false})).unwrap();
    let r = s.ui_requests.last().unwrap();
    assert_eq!((r.kind.as_str(), &r.data), ("present.options", &json!({"scale": "fitWidth", "deviceFrame": false})));
    for scale in crate::cmd::proto::PRESENT_SCALES {
        s.execute("proto.presentOptions", &json!({"scale": scale})).unwrap();
    }
    assert!(s.execute("proto.presentOptions", &json!({"scale": "huge"})).is_err());
    assert!(s.execute("proto.presentOptions", &json!({"deviceFrame": "yes"})).is_err());
    assert!(s.execute("proto.presentOptions", &json!({})).is_err(), "nothing to set");
    // It's a viewing option: the document doesn't change.
    assert!(!s.ds().unwrap().is_dirty());
}

#[test]
fn explicit_variable_modes_go_back_to_auto() {
    let mut s = Session::new();
    let id = |v: serde_json::Value| id_of(&v["id"]).unwrap();
    let f = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    let r = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10, "parent": f})).unwrap());
    s.execute("variable.createCollection", &json!({"name": "Tokens", "modes": ["Light", "Dark"]})).unwrap();
    s.execute("variable.create", &json!({"collection": "Tokens", "name": "size", "type": "number", "value": 20})).unwrap();
    s.execute("variable.set", &json!({"variable": "size", "mode": "Dark", "value": 40})).unwrap();
    s.execute("variable.bind", &json!({"ids": [r], "field": "width", "variable": "size"})).unwrap();
    let width = |s: &Session| s.doc().unwrap().node(r).unwrap().width;
    s.execute("variable.setMode", &json!({"ids": [f], "collection": "Tokens", "mode": "Dark"})).unwrap();
    assert_eq!(width(&s), 40.0);
    // Auto: the frame inherits the page's mode again, and the layer follows.
    s.execute("variable.setMode", &json!({"ids": [f], "collection": "Tokens", "mode": null})).unwrap();
    assert!(s.doc().unwrap().node(f).unwrap().var_modes.is_empty());
    assert_eq!(width(&s), 20.0);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(width(&s), 40.0);
    // The page set to Dark: Auto inherits it.
    let page = s.page().unwrap();
    s.execute("variable.setMode", &json!({"ids": [page], "collection": "Tokens", "mode": "Dark"})).unwrap();
    s.execute("variable.setMode", &json!({"ids": [f], "collection": "Tokens", "mode": "Light"})).unwrap();
    assert_eq!(width(&s), 20.0);
    s.execute("variable.setMode", &json!({"ids": [f], "collection": "Tokens", "mode": null})).unwrap();
    assert_eq!(width(&s), 40.0);
    assert!(s.execute("variable.setMode", &json!({"ids": [f], "collection": "Tokens", "mode": "Dusk"})).is_err());
    assert!(s.execute("variable.setMode", &json!({"ids": [f], "collection": "Tokens"})).is_err(), "a mode, or null for Auto");
}

/// #2027: an unknown device is refused with the devices to pick from, as an unknown colour is, and
/// nothing changes; a known one is taken whatever its case and stored as the picker names it; the
/// settings read back from `proto.settings` without parameters.
#[test]
fn unknown_devices_are_refused_and_settings_read_back() {
    let mut s = Session::new();
    let before = settings(&s);
    for junk in [json!("Pixel Nonexistent"), json!(""), json!(42), json!(["iPhone 16"])] {
        let err = s.execute("proto.settings", &json!({"device": junk, "responsive": true})).unwrap_err().to_string();
        assert!(err.contains("unknown device") && err.contains("iPhone 17|") && err.contains("Custom size"), "{junk}: {err}");
        assert_eq!(settings(&s), before, "{junk}: nothing changes");
    }
    let set = s.execute("proto.settings", &json!({"device": " iphone 16 ", "color": "black"})).unwrap();
    assert_eq!(settings(&s).device, "iPhone 16", "stored as the picker names it");
    assert_eq!((&set["device"], &set["color"]), (&json!("iPhone 16"), &json!("Black")));
    let read = s.execute("proto.settings", &json!({})).unwrap();
    assert_eq!(read, set, "a call without parameters reads the settings");
    assert_eq!((&read["ok"], &read["rotation"], &read["responsive"]), (&json!(true), &json!("portrait"), &json!(false)));
    assert_eq!(read["screen"], json!({"width": 393.0, "height": 852.0}));
    assert!(read["background"].as_str().is_some_and(|c| c.starts_with('#')), "{read}");
    // "None" and "Custom size" in any case; no device has no screen or colour.
    s.execute("proto.settings", &json!({"device": "custom SIZE", "width": 800, "height": 600})).unwrap();
    assert_eq!(settings(&s).device, PrototypeSettings::CUSTOM_DEVICE);
    let none = s.execute("proto.settings", &json!({"device": "none"})).unwrap();
    assert_eq!((&none["device"], &none["screen"], &none["color"]), (&json!("None"), &json!(null), &json!(null)));
    assert_eq!(none["customSize"], json!({"width": 800.0, "height": 600.0}));
}

/// A translucent background reads back with its opacity: written again as read, it stays
/// translucent.
#[test]
fn a_translucent_background_round_trips_through_proto_settings() {
    let mut s = Session::new();
    s.execute("proto.settings", &json!({"background": "#33669980"})).unwrap();
    let read = s.execute("proto.settings", &json!({})).unwrap();
    let stored = settings(&s).background;
    assert!(stored.a < 1.0);
    s.execute("proto.settings", &json!({"background": read["background"]})).unwrap();
    assert_eq!(settings(&s).background.to_rgba8(), stored.to_rgba8(), "{read}");
}

fn background_of(s: &Session, page: NodeId) -> figcraft_color::Color {
    page_background(s.doc().unwrap(), page)
}

fn page_background(doc: &figcraft_doc::Document, page: NodeId) -> figcraft_color::Color {
    match &doc.node(page).unwrap().kind {
        NodeKind::Page { prototype, .. } => prototype.background,
        _ => panic!("not a page"),
    }
}

/// In a live session, a read from outside a held background gesture sends nothing: the others
/// see the colour once the drag ends, and one undo takes the whole drag back, for everyone.
#[test]
fn live_a_read_beside_a_held_background_gesture_sends_nothing_and_leaves_it_one_step() {
    let mut room = crate::collab_live_tests::Room::new(Session::new().doc().unwrap().clone(), 2, 7);
    room.settle();
    let p = room.s(0);
    let page = p.page().unwrap();
    let (before, depth) = (background_of(p, page), p.undo_depth().0);
    let (read, going) = beside_held_background(p, "proto.settings", json!({}));
    assert_eq!(read.unwrap()["background"], json!("#33669980"), "the read sees the live colour");
    assert!(going, "the gesture goes on");
    room.settle();
    assert_eq!(page_background(&room.server.document(), page), before, "nothing went out");
    let p = room.s(0);
    p.execute("proto.settings", &json!({"background": "#33669940"})).unwrap();
    p.commit_interaction().unwrap();
    assert_eq!(p.undo_depth().0, depth + 1, "the drag is one step");
    room.settle();
    assert_eq!(page_background(&room.server.document(), page).to_css_hex(), "#33669940");
    room.s(0).execute("edit.undo", &json!({})).unwrap();
    room.settle();
    assert_eq!(page_background(&room.server.document(), page), before, "one undo takes the drag back");
    assert_eq!(background_of(room.s(1), page), before, "for everyone");
}

/// In a live session, an edit or an undo from outside a held background gesture: the gesture
/// goes out as its own step first, so the edit undoes alone and the undo takes back the drag.
#[test]
fn live_an_edit_or_undo_beside_a_held_background_gesture_keeps_the_gesture_its_own_step() {
    for undo in [false, true] {
        let mut s = Session::new();
        let rect = id_of(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"]).unwrap();
        let mut room = crate::collab_live_tests::Room::new(s.doc().unwrap().clone(), 1, 9);
        room.settle();
        let p = room.s(0);
        // The rectangle made in the session, an undo step of the person's.
        p.execute("node.set", &json!({"id": rect, "props": {"name": "Mine"}})).unwrap();
        let page = p.page().unwrap();
        let (before, pages) = (background_of(p, page), p.doc().unwrap().pages.len());
        let (command, params) = if undo { ("edit.undo", json!({})) } else { ("page.add", json!({})) };
        let (r, going) = beside_held_background(p, command, params);
        r.unwrap();
        assert!(!going, "the gesture is over (undo: {undo})");
        if undo {
            assert_eq!(background_of(p, page), before, "undo took back the drag");
            assert_eq!(p.doc().unwrap().node(rect).unwrap().name, "Mine", "and left the edit before it");
        } else {
            let held = background_of(p, page);
            p.execute("edit.undo", &json!({"scope": "file"})).unwrap();
            assert_eq!((p.doc().unwrap().pages.len(), background_of(p, page)), (pages, held), "undo takes back the new page alone");
            p.execute("edit.undo", &json!({"scope": "file"})).unwrap();
            assert_eq!(background_of(p, page), before, "then the drag");
        }
        room.settle();
        assert_eq!(page_background(&room.server.document(), page), before, "undo: {undo}");
    }
}

/// In a live session, a version shown from outside a held background gesture: the gesture waits
/// through the preview and goes out as its own step after it, so one undo takes back the drag and
/// leaves the edit before it, for everyone.
#[test]
fn live_a_version_preview_beside_a_held_background_gesture_keeps_the_gesture_its_own_step() {
    let mut s = Session::new();
    let rect = id_of(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"]).unwrap();
    let mut room = crate::collab_live_tests::Room::new(s.doc().unwrap().clone(), 2, 11);
    room.settle();
    let p = room.s(0);
    p.execute("file.saveVersion", &json!({"name": "Before"})).unwrap();
    p.execute("node.set", &json!({"id": rect, "props": {"name": "Mine"}})).unwrap();
    let page = p.page().unwrap();
    let before = background_of(p, page);
    let (r, going) = beside_held_background(p, "version.preview", json!({"index": 0}));
    r.unwrap();
    assert!(!going, "the gesture is over");
    p.execute("version.exitPreview", &json!({})).unwrap();
    assert_eq!(background_of(p, page).to_css_hex(), "#33669980", "the drag is back");
    room.settle();
    assert_eq!(page_background(&room.server.document(), page).to_css_hex(), "#33669980", "and went out");
    room.s(0).execute("edit.undo", &json!({})).unwrap();
    room.settle();
    for i in 0..2 {
        let p = room.s(i);
        assert_eq!(background_of(p, page), before, "one undo takes back the drag ({i})");
        assert_eq!(p.doc().unwrap().node(rect).unwrap().name, "Mine", "and leaves the edit before it ({i})");
    }
}

/// Hold a gesture on the prototype background of the page shown, run `command` from outside it
/// and resume the gesture: the command's result and whether the gesture goes on.
fn beside_held_background(s: &mut Session, command: &str, params: serde_json::Value) -> (crate::Result<serde_json::Value>, bool) {
    let (uid, page) = (s.ds().unwrap().uid, s.page().unwrap());
    s.begin_interaction("Prototype background").unwrap();
    s.execute("proto.settings", &json!({"background": "#33669980"})).unwrap();
    let aside = s.set_held_gesture_aside(uid, page).expect("a gesture held");
    let r = s.execute(command, &params);
    (r, s.resume_held_gesture(aside))
}

/// A read from outside a held background gesture sees the live colour and leaves the gesture
/// going: what follows is still its one undo step.
#[test]
fn a_read_beside_a_held_background_gesture_leaves_it_one_step() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    let (before, steps) = (background_of(&s, page), s.ds().unwrap().history.undo.len());
    let (read, going) = beside_held_background(&mut s, "proto.settings", json!({}));
    assert_eq!(read.unwrap()["background"], json!("#33669980"), "the read sees the live colour");
    assert!(going && s.ds().unwrap().interaction.is_some(), "the gesture goes on");
    s.execute("proto.settings", &json!({"background": "#33669940"})).unwrap();
    s.commit_interaction().unwrap();
    assert_eq!(s.ds().unwrap().history.undo.len(), steps + 1, "one step");
    s.undo().unwrap();
    assert_eq!(background_of(&s, page), before);
}

/// An edit from outside a held background gesture, alone or in a batch, is a step of its own
/// after the gesture's: undo takes it back first, then the gesture. A batch that fails leaves the
/// gesture going, and still one step.
#[test]
fn an_outside_edit_beside_a_held_background_gesture_is_its_own_step() {
    let add = json!({"command": "page.add", "params": {}});
    let cases = [
        ("page.add", json!({}), true),
        ("command.batch", json!({"commands": [add.clone()]}), true),
        ("command.batch", json!({"commands": [add, {"command": "no.such", "params": {}}]}), false),
    ];
    for (command, params, ok) in cases {
        let mut s = Session::new();
        let page = s.page().unwrap();
        let (before, steps, pages) = (background_of(&s, page), s.ds().unwrap().history.undo.len(), s.doc().unwrap().pages.len());
        let (r, going) = beside_held_background(&mut s, command, params.clone());
        let held = background_of(&s, page);
        assert_eq!(r.is_ok(), ok, "{params}");
        assert_eq!(going, !ok, "a failed request leaves the gesture going: {params}");
        if going {
            s.commit_interaction().unwrap();
        }
        let added = usize::from(ok);
        assert_eq!(s.doc().unwrap().pages.len(), pages + added, "{params}");
        assert_eq!(s.ds().unwrap().history.undo.len(), steps + 1 + added, "separate steps: {params}");
        if ok {
            s.undo().unwrap();
            assert_eq!((s.doc().unwrap().pages.len(), background_of(&s, page)), (pages, held), "undo takes back the edit alone: {params}");
        }
        s.undo().unwrap();
        assert_eq!(background_of(&s, page), before, "then the gesture: {params}");
    }
}

/// Undo from outside a held background gesture takes back the gesture, not the edit before it.
#[test]
fn an_outside_undo_beside_a_held_background_gesture_takes_back_the_gesture() {
    let mut s = Session::new();
    let page = s.page().unwrap();
    let rect = id_of(&s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"]).unwrap();
    let before = background_of(&s, page);
    let (r, going) = beside_held_background(&mut s, "edit.undo", json!({}));
    r.unwrap();
    assert!(!going, "the gesture is over");
    assert_eq!(background_of(&s, page), before);
    assert!(s.doc().unwrap().node(rect).is_some(), "the edit before the gesture stays");
}
