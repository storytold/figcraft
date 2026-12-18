//! Dev Mode focus view: one frame shown alone, ready-for-dev navigation, clicks and Escape.

use crate::Session;
use crate::components::tests::{ex, idv};
use crate::tools::{PointerEvent, PointerKind};
use figcraft_doc::*;
use serde_json::json;

fn frame(s: &mut Session, x: f64, name: &str) -> NodeId {
    idv(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": 200, "height": 200, "name": name})))
}

fn focused(s: &Session) -> Option<NodeId> {
    s.ds().ok().and_then(crate::DocState::focused)
}

fn click(s: &mut Session, x: f64, y: f64) {
    for kind in [PointerKind::Down, PointerKind::Up] {
        let ev =
            PointerEvent { kind, x, y, sx: 0.0, sy: 0.0, shift: false, alt: false, cmd: false, ctrl: false, space: false, zoom: 1.0, pressure: None };
        s.pointer(&ev).unwrap();
    }
}

#[test]
fn focus_shows_one_frame_and_steps_through_ready_ones() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, "Login");
    let b = frame(&mut s, 300.0, "Signup");
    let plain = frame(&mut s, 600.0, "Draft");
    let pg2 = idv(&ex(&mut s, "page.add", json!({"name": "Settings"})));
    ex(&mut s, "page.select", json!({"id": pg2}));
    let c = frame(&mut s, 0.0, "Profile");
    ex(&mut s, "node.set", json!({"ids": [c], "props": {"devStatus": "readyForDev"}}));
    ex(&mut s, "select.set", json!({"ids": [a]}));
    ex(&mut s, "node.set", json!({"ids": [a, b], "props": {"devStatus": "readyForDev"}}));
    // Any top-level frame can be focused; the view fits it and selects it.
    let v = ex(&mut s, "dev.focus", json!({"id": plain}));
    assert_eq!((v["id"].clone(), v["index"].clone(), v["count"].clone()), (json!(plain), json!(null), json!(3)));
    assert_eq!(focused(&s), Some(plain));
    assert_eq!(s.selection(), vec![plain]);
    let view = s.ds().unwrap().view.clone();
    assert!((view.cx - 700.0).abs() < 1e-6, "centred on the frame");
    assert!((view.cy - (100.0 - 28.0 / view.zoom)).abs() < 1e-6, "below the focus view's bar");
    // Next / previous go through the ready-for-dev frames across pages, wrapping around.
    assert_eq!(ex(&mut s, "dev.focus", json!({"direction": "next"}))["id"], json!(a), "from outside the list: the first");
    assert_eq!(ex(&mut s, "dev.focus", json!({"direction": "next"}))["id"], json!(b));
    let v = ex(&mut s, "dev.focus", json!({"direction": "next"}));
    assert_eq!((v["id"].clone(), v["page"].clone()), (json!(c), json!(pg2)), "on to the next page");
    assert_eq!(s.page().unwrap(), pg2);
    assert_eq!(ex(&mut s, "dev.focus", json!({"direction": "next"}))["id"], json!(a), "wraps");
    assert_eq!(ex(&mut s, "dev.focus", json!({"direction": "previous"}))["id"], json!(c));
    // Leaving the page or deleting the frame ends it; dev.unfocus does too.
    let first = s.doc().unwrap().pages[0];
    ex(&mut s, "page.select", json!({"id": first}));
    assert_eq!(focused(&s), None);
    ex(&mut s, "dev.focus", json!({"id": a}));
    ex(&mut s, "edit.delete", json!({"ids": [a]}));
    assert_eq!(focused(&s), None);
    ex(&mut s, "dev.focus", json!({"id": b}));
    assert_eq!(ex(&mut s, "dev.unfocus", json!({})), json!({"focused": false}));
    assert_eq!(focused(&s), None);
    // Refused: layers inside frames, pages, nothing selected, nothing ready.
    let inner = idv(&ex(&mut s, "shape.rectangle", json!({"x": 310, "y": 10, "width": 10, "height": 10, "parent": b})));
    let page = s.page().unwrap();
    ex(&mut s, "select.set", json!({"ids": []}));
    for p in [json!({"id": inner}), json!({"id": page}), json!({}), json!({"direction": "up"})] {
        assert!(s.execute("dev.focus", &p).is_err(), "{p}");
    }
    let mut empty = Session::new();
    assert!(empty.execute("dev.focus", &json!({"direction": "next"})).is_err());
}

#[test]
fn leaving_focus_restores_the_entry_view_across_pages() {
    let mut s = Session::new();
    let first = s.page().unwrap();
    let a = frame(&mut s, 0.0, "Login");
    let second = idv(&ex(&mut s, "page.add", json!({"name": "Settings"})));
    let b = frame(&mut s, 300.0, "Profile");
    ex(&mut s, "node.set", json!({"ids": [a, b], "props": {"devStatus": "readyForDev"}}));
    ex(&mut s, "page.select", json!({"id": first}));

    for escape in [false, true] {
        let view = &mut s.ds_mut().unwrap().view;
        let entry = (-120.5, 480.0, if escape { 0.75 } else { 3.0 });
        (view.cx, view.cy, view.zoom) = entry;
        ex(&mut s, "dev.focus", json!({"id": a}));
        ex(&mut s, "dev.focus", json!({"direction": "next"}));
        assert_eq!(s.page().unwrap(), second);
        s.ds_mut().unwrap().view.vh = 900.0;
        if escape {
            s.escape().unwrap();
        } else {
            ex(&mut s, "dev.unfocus", json!({}));
        }
        assert_eq!(focused(&s), None);
        assert_eq!(s.page().unwrap(), first);
        assert!(s.selection().is_empty());
        let view = &s.ds().unwrap().view;
        assert_eq!((view.cx, view.cy, view.zoom), entry);
        assert_eq!(view.vh, 900.0);
    }
}

#[test]
fn switching_pages_by_hand_ends_focus_and_forgets_its_entry() {
    let mut s = Session::new();
    let first = s.page().unwrap();
    let a = frame(&mut s, 0.0, "Login");
    let second = idv(&ex(&mut s, "page.add", json!({"name": "Settings"})));
    let b = frame(&mut s, 300.0, "Profile");
    ex(&mut s, "node.set", json!({"ids": [a, b], "props": {"devStatus": "readyForDev"}}));
    let on_second = ex(&mut s, "comment.add", json!({"x": 900, "y": 900, "text": "Second"}))["id"].clone();
    ex(&mut s, "page.select", json!({"id": first}));
    let on_first = ex(&mut s, "comment.add", json!({"x": 900, "y": 900, "text": "First"}))["id"].clone();
    for route in ["page.select", "select.set", "comment.open"] {
        ex(&mut s, "page.select", json!({"id": first}));
        ex(&mut s, "dev.focus", json!({"id": a}));
        ex(&mut s, "dev.focus", json!({"direction": "next"}));
        let (there, back) = match route {
            "page.select" => (json!({"id": first}), json!({"id": second})),
            // The Ready for dev list selects a row, switching page.
            "select.set" => (json!({"ids": [a]}), json!({"ids": [b]})),
            _ => (json!({"id": on_first}), json!({"id": on_second})),
        };
        ex(&mut s, route, there);
        ex(&mut s, route, back);
        assert_eq!(s.page().unwrap(), second);
        assert_eq!(focused(&s), None);
        let view = s.ds().unwrap().view.clone();
        ex(&mut s, "dev.unfocus", json!({}));
        assert_eq!(s.page().unwrap(), second);
        assert_eq!(s.ds().unwrap().view, view);
        // The next focus starts from here, not from the forgotten entry.
        ex(&mut s, "dev.focus", json!({"id": a}));
        ex(&mut s, "dev.unfocus", json!({}));
        assert_eq!(s.page().unwrap(), second);
        assert_eq!(s.ds().unwrap().view, view);
    }
}

#[test]
fn a_version_preview_keeps_focus_and_its_entry_view() {
    let mut s = Session::new();
    let first = s.page().unwrap();
    let second = idv(&ex(&mut s, "page.add", json!({"name": "Settings"})));
    ex(&mut s, "file.saveVersion", json!({"name": "Before the frame"}));
    let a = frame(&mut s, 0.0, "Login");
    ex(&mut s, "node.set", json!({"ids": [a], "props": {"devStatus": "readyForDev"}}));
    ex(&mut s, "file.saveVersion", json!({"name": "With the frame"}));
    ex(&mut s, "page.select", json!({"id": first}));
    let view = &mut s.ds_mut().unwrap().view;
    let entry = (-120.5, 480.0, 3.0);
    (view.cx, view.cy, view.zoom) = entry;
    ex(&mut s, "dev.focus", json!({"id": a}));
    ex(&mut s, "view.pan", json!({"dx": 1}));
    let view = &s.ds().unwrap().view;
    let focus_view = (view.cx, view.cy, view.zoom);
    ex(&mut s, "version.preview", json!({"index": 0}));
    ex(&mut s, "view.prevPage", json!({}));
    assert_eq!(s.page().unwrap(), first);
    ex(&mut s, "view.zoom50", json!({}));
    ex(&mut s, "view.pan", json!({"dx": 5, "dy": -3}));
    let view = &s.ds().unwrap().view;
    let preview_view = (view.cx, view.cy, view.zoom);
    ex(&mut s, "version.preview", json!({"index": 1}));
    let view = &s.ds().unwrap().view;
    assert_eq!((view.cx, view.cy, view.zoom), preview_view, "switching versions keeps the preview viewport");
    assert_eq!(s.page().unwrap(), first);
    ex(&mut s, "version.exitPreview", json!({}));
    assert_eq!(s.page().unwrap(), second);
    assert_eq!(focused(&s), Some(a));
    let view = &s.ds().unwrap().view;
    assert_eq!((view.cx, view.cy, view.zoom), focus_view, "the focused frame is back where it was shown");
    ex(&mut s, "dev.unfocus", json!({}));
    assert_eq!(s.page().unwrap(), first);
    let view = &s.ds().unwrap().view;
    assert_eq!((view.cx, view.cy, view.zoom), entry);
}

#[test]
fn a_version_preview_suspends_focus_on_a_frame_it_also_holds() {
    let mut s = Session::new();
    let first = s.page().unwrap();
    let a = frame(&mut s, 0.0, "Login");
    let second = idv(&ex(&mut s, "page.add", json!({"name": "Settings"})));
    let b = frame(&mut s, 300.0, "Profile");
    ex(&mut s, "node.set", json!({"ids": [a, b], "props": {"devStatus": "readyForDev"}}));
    ex(&mut s, "file.saveVersion", json!({"name": "Both frames"}));
    ex(&mut s, "page.select", json!({"id": first}));
    let view = &mut s.ds_mut().unwrap().view;
    let entry = (-120.5, 480.0, 3.0);
    (view.cx, view.cy, view.zoom) = entry;
    ex(&mut s, "dev.focus", json!({"id": a}));
    ex(&mut s, "dev.focus", json!({"direction": "next"}));
    ex(&mut s, "version.preview", json!({"index": 0}));
    ex(&mut s, "view.prevPage", json!({}));
    ex(&mut s, "view.nextPage", json!({}));
    assert_eq!(s.page().unwrap(), second);
    assert_eq!(focused(&s), None, "the preview shows no focus view");
    s.escape().unwrap();
    ex(&mut s, "dev.unfocus", json!({}));
    assert!(s.execute("dev.focus", &json!({"id": a})).is_err(), "the preview's frames don't open in focus view");
    assert_eq!(s.page().unwrap(), second, "the preview stays where it was");
    ex(&mut s, "version.exitPreview", json!({}));
    assert_eq!(focused(&s), Some(b));
    s.escape().unwrap();
    assert_eq!(s.page().unwrap(), first);
    let view = &s.ds().unwrap().view;
    assert_eq!((view.cx, view.cy, view.zoom), entry);
}

#[test]
fn leaving_focus_skips_a_deleted_entry_page() {
    let mut s = Session::new();
    let first = s.page().unwrap();
    let target = frame(&mut s, 0.0, "Login");
    let entry = idv(&ex(&mut s, "page.add", json!({"name": "Temporary"})));
    ex(&mut s, "dev.focus", json!({"id": target}));
    ex(&mut s, "page.delete", json!({"id": entry}));
    let view = s.ds().unwrap().view.clone();
    ex(&mut s, "dev.unfocus", json!({}));
    assert_eq!(focused(&s), None);
    assert_eq!(s.page().unwrap(), first);
    assert_eq!(s.ds().unwrap().view, view);
}

#[test]
fn only_the_focused_frame_is_hit_and_escape_leaves() {
    let mut s = Session::new();
    let a = frame(&mut s, 0.0, "A");
    let b = frame(&mut s, 300.0, "B");
    let in_a = idv(&ex(&mut s, "shape.rectangle", json!({"x": 50, "y": 50, "width": 50, "height": 50, "parent": a})));
    // A layer on top of the focused frame, outside it in the tree.
    let over = idv(&ex(&mut s, "shape.rectangle", json!({"x": 40, "y": 40, "width": 80, "height": 80})));
    ex(&mut s, "dev.focus", json!({"id": a}));
    click(&mut s, 350.0, 100.0);
    assert!(s.selection().is_empty(), "frame B isn't hit");
    click(&mut s, 75.0, 75.0);
    assert_eq!(s.selection(), vec![in_a], "the layer on top of it isn't hit either");
    assert_ne!(s.selection(), vec![over]);
    // Escape: the selection goes, then out of the focus view.
    s.escape().unwrap();
    assert!(s.selection().is_empty(), "Escape selects nothing, not the parent frame");
    assert_eq!(focused(&s), Some(a));
    s.escape().unwrap();
    assert_eq!(focused(&s), None, "Escape with nothing selected leaves");
    click(&mut s, 350.0, 100.0);
    assert_eq!(s.selection(), vec![b], "everything is hit again");
    // With the focused frame itself selected, one Escape leaves the focus view.
    ex(&mut s, "dev.focus", json!({"id": a}));
    ex(&mut s, "select.set", json!({"ids": [a]}));
    assert_eq!(focused(&s), Some(a));
    s.escape().unwrap();
    assert_eq!(focused(&s), None, "Escape with the focused frame selected leaves at once");
}

#[test]
fn nested_frames_stay_out_of_the_ready_list_and_its_navigation() {
    let mut s = Session::new();
    let screen = frame(&mut s, 0.0, "Screen");
    let card = idv(&ex(&mut s, "frame.create", json!({"parent": screen, "width": 100, "height": 50, "name": "Card"})));
    // node.set refuses a status on a nested frame, and one an older file already stores is ignored.
    assert!(s.execute("node.set", &json!({"id": card, "props": {"devStatus": "readyForDev"}})).is_err());
    s.doc_mut().unwrap().node_mut(card).unwrap().dev_status = DevStatus::ReadyForDev;
    assert_eq!(ex(&mut s, "inspect.readyForDev", json!({"status": "any"}))["items"], json!([]));
    assert!(s.execute("dev.focus", &json!({"direction": "next"})).is_err(), "nothing is ready");
    ex(&mut s, "node.set", json!({"id": screen, "props": {"devStatus": "readyForDev"}}));
    let ids = |v: serde_json::Value| -> Vec<serde_json::Value> {
        v["items"].as_array().map(|a| a.iter().map(|i| i["id"].clone()).collect()).unwrap_or_default()
    };
    assert_eq!(ids(ex(&mut s, "inspect.readyForDev", json!({}))), vec![json!(screen)]);
    ex(&mut s, "dev.focus", json!({"id": screen}));
    for direction in ["next", "previous"] {
        let v = ex(&mut s, "dev.focus", json!({"direction": direction}));
        assert_eq!((v["id"].clone(), v["count"].clone()), (json!(screen), json!(1)), "{direction} wraps to the only ready frame");
    }
    // A frame directly inside a section still counts.
    let sec = idv(&ex(&mut s, "node.create", json!({"type": "section", "x": 1000, "y": 0, "width": 400, "height": 300})));
    let in_sec = idv(&ex(&mut s, "frame.create", json!({"parent": sec, "width": 100, "height": 100, "name": "In section"})));
    ex(&mut s, "node.set", json!({"ids": [sec, in_sec], "props": {"devStatus": "readyForDev"}}));
    assert_eq!(ids(ex(&mut s, "inspect.readyForDev", json!({}))), vec![json!(screen), json!(sec), json!(in_sec)]);
}
