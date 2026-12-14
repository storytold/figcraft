//! Measurements kept on the canvas: placed between two layers, across a side or to the layer
//! around one, following the layers, removed, undoable, copied with what they measure, refused on
//! bad input, synced, saved (old files without them still open) and allowed in Dev Mode.

use figcraft_collab::{Change, Prop, Replica};
use figcraft_doc::{NodeId, Side};
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn ok(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn rect(s: &mut Session, x: f64, w: f64, parent: Option<NodeId>) -> NodeId {
    let mut p = json!({"x": x, "y": 20, "width": w, "height": 40});
    if let Some(parent) = parent {
        p["parent"] = json!(parent);
    }
    id_of(&ok(s, "shape.rectangle", p)["id"]).unwrap()
}

/// A frame with two rectangles 30 apart: (frame, a, b).
fn setup() -> (Session, NodeId, NodeId, NodeId) {
    let mut s = Session::new();
    let f = id_of(&ok(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 100}))["id"]).unwrap();
    let a = rect(&mut s, 20.0, 50.0, Some(f));
    let b = rect(&mut s, 100.0, 60.0, Some(f));
    (s, f, a, b)
}

fn labels(s: &mut Session, id: Option<NodeId>) -> Vec<Vec<String>> {
    let p = id.map_or(json!({}), |i| json!({"id": i}));
    ok(s, "devMode.measurements", p)
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["labels"].as_array().unwrap().iter().map(|l| l.as_str().unwrap().to_string()).collect())
        .collect()
}

#[test]
fn measurements_are_placed_follow_their_layers_and_are_removed() {
    let (mut s, f, a, b) = setup();
    let m = ok(&mut s, "devMode.addMeasurement", json!({"from": a, "to": b}));
    assert_eq!((&m["from"], &m["index"]), (&json!(a), &json!(0)));
    assert_eq!(m["lines"][0]["label"], "30", "the gap between them");
    // Across a side: the side's length; with neither, to the frame around it.
    ok(&mut s, "devMode.addMeasurement", json!({"from": b, "side": "top"}));
    ok(&mut s, "select.set", json!({"ids": [a]}));
    ok(&mut s, "devMode.addMeasurement", json!({}));
    assert_eq!(labels(&mut s, None), [vec!["30"], vec!["20", "230", "20", "40"], vec!["60"]]);
    let listed = ok(&mut s, "devMode.measurements", json!({"id": b}));
    assert_eq!(listed.as_array().unwrap().len(), 2, "from or to the layer");
    assert_eq!((&listed[1]["side"], &listed[1]["to"]), (&json!("top"), &Value::Null));
    assert_eq!(listed[0]["toName"], s.doc().unwrap().node(b).unwrap().name.as_str());
    // They follow the layers.
    ok(&mut s, "node.set", json!({"id": b, "props": {"x": 110, "width": 80}}));
    assert_eq!(labels(&mut s, Some(b)), [vec!["40"], vec!["80"]]);
    // Undo takes back an edit, and a placement.
    ok(&mut s, "edit.undo", json!({}));
    assert_eq!(labels(&mut s, Some(b)), [vec!["30"], vec!["60"]]);
    ok(&mut s, "edit.undo", json!({}));
    assert_eq!(labels(&mut s, None).len(), 2);
    ok(&mut s, "edit.redo", json!({}));
    // A deleted layer takes its measurements off the canvas; undo brings them back.
    ok(&mut s, "edit.delete", json!({"ids": [b]}));
    assert_eq!(labels(&mut s, None), [vec!["20", "230", "20", "40"]]);
    ok(&mut s, "edit.undo", json!({}));
    assert_eq!(labels(&mut s, None).len(), 3);
    // Removed one by one, or all of a layer's.
    assert_eq!(ok(&mut s, "devMode.removeMeasurement", json!({"from": a, "index": 1}))["removed"], 1);
    assert_eq!(labels(&mut s, None), [vec!["30"], vec!["60"]]);
    ok(&mut s, "devMode.addMeasurement", json!({"from": a, "side": "left"}));
    assert_eq!(ok(&mut s, "devMode.removeMeasurement", json!({"from": a}))["removed"], 2);
    assert!(s.execute("devMode.removeMeasurement", &json!({"from": a})).is_err(), "nothing left");
    assert_eq!(labels(&mut s, None), [vec!["60"]]);
    let _ = f;
}

/// The labelled line of the first measurement listed for `id`, and how many dashed lines it has.
fn first_line(s: &mut Session, id: NodeId) -> (Value, usize) {
    let listed = ok(s, "devMode.measurements", json!({"id": id}));
    let lines = listed[0]["lines"].as_array().unwrap().clone();
    let dashed = lines.iter().filter(|l| l["dashed"] == true).count();
    (lines.into_iter().find(|l| !l["label"].is_null()).unwrap(), dashed)
}

#[test]
fn edge_to_edge_measurements_move_off_the_layers_and_take_labels() {
    let (mut s, _, a, b) = setup();
    // From a's right side to b's left side: the one gap between them; to b's far side, across b.
    ok(&mut s, "devMode.addMeasurement", json!({"from": a, "side": "right", "to": b, "toSide": "left"}));
    ok(&mut s, "devMode.addMeasurement", json!({"from": a, "side": "left", "to": b, "toSide": "right"}));
    assert_eq!(labels(&mut s, Some(a)), [vec!["30"], vec!["140"]]);
    let listed = ok(&mut s, "devMode.measurements", json!({"id": a}));
    assert_eq!((&listed[0]["side"], &listed[0]["toSide"]), (&json!("right"), &json!("left")));
    // The same sides from the other end are the same measurement; sides that cross, or that line
    // up (no distance to pick or move on the canvas), are refused.
    for p in [
        json!({"from": b, "side": "left", "to": a, "toSide": "right"}),
        json!({"from": a, "side": "top", "to": b, "toSide": "top"}),
        json!({"from": a, "side": "right", "to": b, "toSide": "top"}),
        json!({"from": a, "to": b, "toSide": "left"}),
        json!({"from": a, "side": "right", "toSide": "left"}),
    ] {
        assert!(s.execute("devMode.addMeasurement", &p).is_err(), "{p}");
    }
    // Dragged off the layers: the line moves across itself, keeps its distance and dashed lines
    // lead back to where it was measured.
    let (on, dashed_on) = first_line(&mut s, a);
    ok(&mut s, "devMode.editMeasurement", json!({"from": a, "index": 0, "offset": 25}));
    let (off, dashed_off) = first_line(&mut s, a);
    assert!(off["y0"].as_f64().unwrap() > on["y0"].as_f64().unwrap(), "a level line moves down");
    assert_eq!((&off["x0"], &off["label"]), (&on["x0"], &json!("30")));
    assert!(dashed_off > dashed_on);
    // A label of its own, then the measured distance again.
    ok(&mut s, "devMode.editMeasurement", json!({"from": a, "index": 0, "label": "  Gutter "}));
    assert_eq!(labels(&mut s, Some(a))[0], ["Gutter"]);
    assert_eq!(ok(&mut s, "devMode.measurements", json!({"id": a}))[0]["label"], "Gutter");
    // It still follows the layers: the label stays, the line goes where the layers are.
    ok(&mut s, "node.set", json!({"id": b, "props": {"x": 110}}));
    assert_eq!(labels(&mut s, Some(a)), [vec!["Gutter"], vec!["150"]]);
    ok(&mut s, "devMode.editMeasurement", json!({"from": a, "index": 0, "label": null}));
    assert_eq!(labels(&mut s, Some(a))[0], ["40"]);
    // Each edit is one undo step; offset 0 puts the line back on the layers.
    ok(&mut s, "edit.undo", json!({}));
    assert_eq!(labels(&mut s, Some(a))[0], ["Gutter"]);
    ok(&mut s, "devMode.editMeasurement", json!({"from": a, "index": 0, "offset": 0, "label": ""}));
    assert_eq!(first_line(&mut s, a).1, dashed_on);
    // Refused edits leave it as it was.
    let before = s.doc().unwrap().clone();
    for p in [
        json!({"from": a, "index": 0}),
        json!({"from": a, "index": 9, "offset": 1}),
        json!({"from": a, "index": 0, "offset": "far"}),
        json!({"from": a, "index": 0, "offset": 1e9}),
        json!({"from": a, "index": 0, "label": 3}),
    ] {
        assert!(s.execute("devMode.editMeasurement", &p).is_err(), "{p}");
    }
    assert_eq!(*s.doc().unwrap(), before);
}

#[test]
fn an_edge_measurement_whose_sides_come_to_line_up_stays_as_a_marker() {
    let (mut s, _, a, b) = setup();
    ok(&mut s, "devMode.addMeasurement", json!({"from": a, "side": "right", "to": b, "toSide": "left"}));
    // b moved against a: no distance, but a marker labelled 0 that keeps its custom label.
    ok(&mut s, "node.set", json!({"id": b, "props": {"x": 70}}));
    assert_eq!(labels(&mut s, Some(a)), [vec!["0"]]);
    ok(&mut s, "devMode.editMeasurement", json!({"from": a, "index": 0, "label": "Flush", "offset": 12}));
    assert_eq!(labels(&mut s, Some(a)), [vec!["Flush"]]);
    // Apart again, the distance comes back with the label.
    ok(&mut s, "node.set", json!({"id": b, "props": {"x": 90}}));
    ok(&mut s, "devMode.editMeasurement", json!({"from": a, "index": 0, "label": null}));
    assert_eq!(labels(&mut s, Some(a)), [vec!["20"]]);
    ok(&mut s, "devMode.removeMeasurement", json!({"from": a}));
    // From a's bottom to b's top, moved 10 to the right of where it measures: its marker stays
    // there when the sides line up, and so does the line when they part again.
    ok(&mut s, "devMode.addMeasurement", json!({"from": a, "side": "bottom", "to": b, "toSide": "top", "offset": 10}));
    let x = first_line(&mut s, a).0["x0"].as_f64().unwrap();
    for y in [60.0, 90.0] {
        ok(&mut s, "node.set", json!({"id": b, "props": {"y": y}}));
        let line = first_line(&mut s, a).0;
        assert_eq!(line["x0"].as_f64(), Some(x), "at b's y {y}: {line}");
        assert_eq!(line["x0"], line["x1"]);
    }
    ok(&mut s, "node.set", json!({"id": b, "props": {"y": 60}}));
    assert_eq!(labels(&mut s, Some(a)), [vec!["0"]]);
}

#[test]
fn a_side_of_no_length_is_kept_as_a_marker_and_still_measured_to() {
    let (mut s, _, a, _) = setup();
    // A level line: its left side has no length.
    let l = id_of(&ok(&mut s, "shape.line", json!({"x": 20, "y": 80, "width": 100}))["id"]).unwrap();
    let h = s.doc().unwrap().world_bounds(l).unwrap();
    assert!(h.y1 - h.y0 <= 1e-9, "a level line: {h:?}");
    ok(&mut s, "devMode.addMeasurement", json!({"from": l, "side": "left"}));
    assert_eq!(labels(&mut s, Some(l)), [vec!["0"]], "a marker to pick");
    // And it is still a side to measure to from another layer.
    ok(&mut s, "devMode.addMeasurement", json!({"from": a, "to": l, "side": "bottom", "toSide": "top"}));
    let all = labels(&mut s, Some(a));
    assert!(all.iter().any(|ls| ls.iter().any(|t| t != "0")), "{all:?}");
}

#[test]
fn a_moved_side_of_no_length_stays_moved_the_same_way_once_it_has_length() {
    let (mut s, _, _, _) = setup();
    let l = id_of(&ok(&mut s, "shape.line", json!({"x": 20, "y": 80, "width": 100}))["id"]).unwrap();
    ok(&mut s, "devMode.addMeasurement", json!({"from": l, "side": "left"}));
    ok(&mut s, "devMode.editMeasurement", json!({"from": l, "index": 0, "offset": 30}));
    let at = |s: &mut Session| {
        let (g, _) = first_line(s, l);
        let b = s.doc().unwrap().world_bounds(l).unwrap();
        (g["x0"].as_f64().unwrap() - b.x0, g["y0"].as_f64().unwrap() - b.y0, g["x1"].as_f64().unwrap() - b.x0)
    };
    // The marker is moved right of the side, not below it.
    let (dx, dy, _) = at(&mut s);
    assert!(dx > 1.0 && dy.abs() <= 1e-6, "{dx}, {dy}");
    // Turned upright, the side has length: its line is still that far right of it.
    ok(&mut s, "node.set", json!({"id": l, "props": {"rotation": 90}}));
    let b = s.doc().unwrap().world_bounds(l).unwrap();
    assert!(b.y1 - b.y0 > 1.0, "the side has length now: {b:?}");
    let (x0, _, x1) = at(&mut s);
    assert!((x0 - dx).abs() <= 1e-6 && (x1 - dx).abs() <= 1e-6, "{x0}, {x1} against {dx}");
}

#[test]
fn a_measurement_between_two_layers_that_come_to_touch_stays_as_a_marker() {
    let (mut s, _, a, b) = setup();
    ok(&mut s, "devMode.addMeasurement", json!({"from": a, "to": b, "label": "Gap"}));
    assert_eq!(labels(&mut s, Some(a)), [vec!["Gap"]]);
    // b moved flush against a: still there, with its label, where they meet.
    ok(&mut s, "node.set", json!({"id": b, "props": {"x": 70}}));
    assert_eq!(labels(&mut s, Some(a)), [vec!["Gap"]]);
    let line = first_line(&mut s, a).0;
    assert_eq!((line["x0"].as_f64(), line["x1"].as_f64()), (Some(70.0), Some(70.0)), "{line}");
    // Its own distance once the label is reset, and the gap again once they part.
    ok(&mut s, "devMode.editMeasurement", json!({"from": a, "index": 0, "label": null}));
    assert_eq!(labels(&mut s, Some(a)), [vec!["0"]]);
    ok(&mut s, "node.set", json!({"id": b, "props": {"x": 90}}));
    assert_eq!(labels(&mut s, Some(a)), [vec!["20"]]);
}

#[test]
fn a_measurement_started_in_one_file_keeps_nothing_in_another() {
    use crate::tools::{PointerEvent, PointerKind};
    // Two files built the same way: the same layer ids.
    let mut s = Session::empty();
    let mut made = Vec::new();
    for name in ["A", "B"] {
        ok(&mut s, "file.new", json!({"name": name}));
        let f = id_of(&ok(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 100}))["id"]).unwrap();
        made.push(rect(&mut s, 20.0, 50.0, Some(f)));
    }
    assert_eq!(made[0], made[1]);
    let a = made[0];
    ok(&mut s, "doc.switch", json!({"index": 0}));
    ok(&mut s, "tool.measure", json!({}));
    // Pressed on a in A, let go (a click) after B shows.
    s.pointer(&PointerEvent::at(PointerKind::Down, 45.0, 21.0, 1.0)).unwrap();
    ok(&mut s, "doc.switch", json!({"index": 1}));
    s.pointer(&PointerEvent::at(PointerKind::Up, 45.0, 21.0, 1.0)).unwrap();
    assert!(s.docs.iter().all(|d| d.doc.node(a).is_some_and(|n| n.measurements.is_empty())), "nothing is kept in either");
    // Pressed in A, switched to B and back before the release: over all the same.
    ok(&mut s, "doc.switch", json!({"index": 0}));
    s.pointer(&PointerEvent::at(PointerKind::Down, 45.0, 21.0, 1.0)).unwrap();
    ok(&mut s, "doc.switch", json!({"index": 1}));
    ok(&mut s, "doc.switch", json!({"index": 0}));
    s.pointer(&PointerEvent::at(PointerKind::Up, 45.0, 21.0, 1.0)).unwrap();
    assert!(s.docs.iter().all(|d| d.doc.node(a).is_some_and(|n| n.measurements.is_empty())), "nothing kept after coming back");
    // So is one whose page was left and shown again.
    let page = s.page().unwrap();
    let other = id_of(&ok(&mut s, "page.add", json!({}))["id"]).unwrap();
    ok(&mut s, "page.select", json!({"id": page}));
    s.pointer(&PointerEvent::at(PointerKind::Down, 45.0, 21.0, 1.0)).unwrap();
    ok(&mut s, "page.select", json!({"id": other}));
    ok(&mut s, "page.select", json!({"id": page}));
    s.pointer(&PointerEvent::at(PointerKind::Up, 45.0, 21.0, 1.0)).unwrap();
    assert!(s.doc().unwrap().node(a).unwrap().measurements.is_empty(), "nothing kept after the page came back");
    ok(&mut s, "doc.switch", json!({"index": 1}));
    // A fresh click in B still measures there.
    s.pointer(&PointerEvent::at(PointerKind::Down, 45.0, 21.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, 45.0, 21.0, 1.0)).unwrap();
    assert_eq!(s.doc().unwrap().node(a).unwrap().measurements.len(), 1);
}

#[test]
fn the_measurement_tool_measures_what_it_is_dragged_across() {
    use crate::tools::{PointerEvent, PointerKind};
    let (mut s, f, a, b) = setup();
    let ev = |kind, x, y| PointerEvent::at(kind, x, y, 1.0);
    let drag = |s: &mut Session, from: (f64, f64), to: (f64, f64)| {
        s.pointer(&ev(PointerKind::Down, from.0, from.1)).unwrap();
        s.pointer(&ev(PointerKind::Move, to.0, to.1)).unwrap();
        s.pointer(&ev(PointerKind::Up, to.0, to.1)).unwrap();
    };
    ok(&mut s, "tool.measure", json!({}));
    // Hovering a layer shows the side a press would start at.
    s.pointer(&ev(PointerKind::Hover, 68.0, 40.0)).unwrap();
    assert_eq!(s.tool.overlay.guides.len(), 1);
    // From a's right side to b's left side.
    drag(&mut s, (68.0, 40.0), (103.0, 40.0));
    let m = &s.doc().unwrap().node(a).unwrap().measurements;
    assert_eq!((m.len(), m[0].to, m[0].side, m[0].to_side), (1, Some(b), Some(Side::Right), Some(Side::Left)));
    assert_eq!(labels(&mut s, Some(a)), [vec!["30"]]);
    assert!(s.ui_requests.iter().any(|r| r.kind == "measurement.select"), "the UI picks the new one");
    assert!(s.tool.overlay.guides.is_empty(), "the preview goes with the release");
    // A click measures the side itself; a drag off to empty canvas, to the layer around it.
    drag(&mut s, (130.0, 21.0), (130.0, 21.0));
    drag(&mut s, (45.0, 59.0), (45.0, 400.0));
    let m = s.doc().unwrap().node(a).unwrap().measurements.clone();
    assert_eq!((m[1].to, m[1].side, m[1].to_side), (Some(f), Some(Side::Bottom), Some(Side::Bottom)));
    assert_eq!(labels(&mut s, None), [vec!["30"], vec!["40"], vec!["60"]]);
    // From a's top to b's, which lines up with it: nothing to keep, and no error; nor does the
    // drag show anything to keep on the way.
    s.pointer(&ev(PointerKind::Down, 45.0, 21.0)).unwrap();
    s.pointer(&ev(PointerKind::Move, 130.0, 21.0)).unwrap();
    assert!(s.tool.overlay.guides.is_empty() && s.tool.overlay.measure_box.is_none(), "{:?}", s.tool.overlay.guides);
    s.pointer(&ev(PointerKind::Up, 130.0, 21.0)).unwrap();
    assert_eq!(s.doc().unwrap().node(a).unwrap().measurements.len(), 2);
    // One undo step each; the tool stays until another is chosen.
    ok(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc().unwrap().node(a).unwrap().measurements.len(), 1);
    assert_eq!(s.tool.tool, crate::tools::ToolId::Measure);
    // Developer Mode keeps the tool.
    assert!(crate::devinspect::dev_mode_allows("tool.measure"));
}

#[test]
fn a_measurement_whose_layer_was_undone_and_its_id_reused_keeps_nothing() {
    use crate::tools::{PointerEvent, PointerKind};
    let (mut s, f, _, b) = setup();
    let ev = |kind, x, y| PointerEvent::at(kind, x, y, 1.0);
    let c = rect(&mut s, 200.0, 40.0, Some(f));
    ok(&mut s, "tool.measure", json!({}));
    // Pressed on c; c is undone and another layer takes its id before the release.
    s.pointer(&ev(PointerKind::Down, 238.0, 40.0)).unwrap();
    ok(&mut s, "edit.undo", json!({}));
    let d = rect(&mut s, 240.0, 40.0, Some(f));
    assert_eq!(c, d, "the id is reused");
    s.pointer(&ev(PointerKind::Move, 158.0, 40.0)).unwrap();
    // Only the hover's side guide: no distance from the new layer.
    assert!(s.tool.overlay.guides.iter().all(|g| g.label.is_none()), "{:?}", s.tool.overlay.guides);
    s.pointer(&ev(PointerKind::Up, 158.0, 40.0)).unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.node(d).unwrap().measurements.is_empty() && doc.node(b).unwrap().measurements.is_empty(), "nothing is kept");
}

#[test]
fn bad_measurements_are_refused() {
    let (mut s, f, a, b) = setup();
    let page = s.page().unwrap();
    let other = id_of(&ok(&mut s, "page.add", json!({}))["id"]).unwrap();
    let far = rect(&mut s, 0.0, 10.0, Some(other));
    ok(&mut s, "page.select", json!({"id": page}));
    let top = rect(&mut s, 400.0, 10.0, None);
    ok(&mut s, "select.none", json!({}));
    for p in [
        json!({"from": a, "to": a}),
        json!({"from": a, "to": page}),
        json!({"from": a, "to": far}),
        json!({"from": a, "to": 99_999}),
        json!({"from": page, "side": "top"}),
        json!({"from": a, "to": b, "side": "top"}),
        json!({"from": a, "side": "middle"}),
        json!({"from": a, "side": "auto"}),
        json!({"from": a, "side": 3}),
        json!({"from": "x", "side": "top"}),
        json!({"from": top}),
        json!({"side": "top"}),
    ] {
        assert!(s.execute("devMode.addMeasurement", &p).is_err(), "{p}");
    }
    ok(&mut s, "devMode.addMeasurement", json!({"from": a, "to": b}));
    assert!(s.execute("devMode.addMeasurement", &json!({"from": a, "to": b})).is_err(), "already there");
    assert!(s.execute("devMode.addMeasurement", &json!({"from": b, "to": a})).is_err(), "the same two layers");
    assert!(s.execute("devMode.removeMeasurement", &json!({"from": a, "index": 5})).is_err());
    assert!(s.execute("devMode.measurements", &json!({"page": a})).is_err());
    assert_eq!(ok(&mut s, "devMode.measurements", json!({"page": other})), json!([]));
    // A layer starts a bounded number.
    for _ in 1..crate::dev_measurements::MAX_PER_LAYER {
        let t = rect(&mut s, 200.0, 5.0, Some(f));
        ok(&mut s, "devMode.addMeasurement", json!({"from": a, "to": t}));
    }
    assert!(s.execute("devMode.addMeasurement", &json!({"from": a, "side": "top"})).is_err(), "capped");
    assert_eq!(s.doc().unwrap().node(a).unwrap().measurements.len(), crate::dev_measurements::MAX_PER_LAYER);
}

#[test]
fn copies_measure_what_was_copied_with_them() {
    let (mut s, f, a, b) = setup();
    ok(&mut s, "devMode.addMeasurement", json!({"from": a, "to": b}));
    ok(&mut s, "devMode.addMeasurement", json!({"from": a, "side": "bottom"}));
    // The frame copied: the copy of `a` measures to the copy of `b`.
    ok(&mut s, "edit.duplicate", json!({"ids": [f]}));
    let copy = s.selection()[0];
    let doc = s.doc().unwrap();
    let kids = doc.node(copy).unwrap().children.clone();
    let ca = doc.node(kids[0]).unwrap();
    assert_eq!(ca.measurements.len(), 2);
    assert_eq!(ca.measurements[0].to, Some(kids[1]));
    // `a` alone copied: only its side measurement comes along.
    ok(&mut s, "edit.duplicate", json!({"ids": [a]}));
    let lone = s.selection()[0];
    let m = &s.doc().unwrap().node(lone).unwrap().measurements;
    assert_eq!((m.len(), m[0].to, m[0].side), (1, None, Some(figcraft_doc::Side::Bottom)));
}

#[test]
fn measurements_sync_save_and_old_files_open() {
    let (mut s, _, a, b) = setup();
    let before = s.doc().unwrap().clone();
    ok(&mut s, "devMode.addMeasurement", json!({"from": a, "to": b}));
    ok(&mut s, "devMode.addMeasurement", json!({"from": b, "side": "right"}));
    // A change collaborators receive.
    let d = figcraft_collab::diff(&Replica::new(before), s.doc().unwrap()).unwrap();
    assert!(d.changes.iter().any(|c| matches!(c, Change::Set { id, prop: Prop::Measurements, .. } if *id == a)), "{:?}", d.changes);
    // What agents inspect.
    assert_eq!(crate::inspect::node_json(s.doc().unwrap(), b, 0)["measurements"], json!([{"side": "right"}]));
    // Saved and opened again.
    let doc = s.doc().unwrap();
    let bytes = figcraft_format::save_bytes(doc, None).unwrap();
    let (back, _) = figcraft_format::load_bytes(&bytes).unwrap();
    assert_eq!(back.node(a).unwrap().measurements, doc.node(a).unwrap().measurements);
    assert_eq!(back.node(b).unwrap().measurements, doc.node(b).unwrap().measurements);
    // A file from before measurements (no such field) opens with none.
    fn strip(v: &mut Value) {
        match v {
            Value::Object(o) => {
                o.remove("measurements");
                o.values_mut().for_each(strip);
            }
            Value::Array(a) => a.iter_mut().for_each(strip),
            _ => {}
        }
    }
    let mut old = figcraft_format::to_json(doc).unwrap();
    assert!(old.to_string().contains("\"measurements\""));
    strip(&mut old);
    let (back, _) = figcraft_format::from_json(&old.to_string()).unwrap();
    assert!(back.node(a).unwrap().measurements.is_empty() && back.node(b).unwrap().name == doc.node(b).unwrap().name);
}

#[test]
fn dev_mode_places_measurements() {
    use crate::devinspect::dev_mode_allows;
    for id in ["devMode.addMeasurement", "devMode.removeMeasurement", "devMode.measurements"] {
        assert!(dev_mode_allows(id), "{id}");
    }
}

#[test]
fn instances_keep_their_own_measurements_across_main_edits() {
    let mut s = Session::new();
    let f = id_of(&ok(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 40}))["id"]).unwrap();
    let r = rect(&mut s, 5.0, 10.0, Some(f));
    ok(&mut s, "devMode.addMeasurement", json!({"from": r, "side": "top"}));
    let main = id_of(&ok(&mut s, "component.create", json!({"ids": [f]}))["id"]).unwrap();
    let inst = id_of(&ok(&mut s, "instance.create", json!({"component": main, "x": 200, "y": 0}))["id"]).unwrap();
    let inner = s.doc().unwrap().node(inst).unwrap().children[0];
    // The main's measurements aren't copied onto its instances.
    assert!(s.doc().unwrap().node(inner).unwrap().measurements.is_empty());
    ok(&mut s, "devMode.addMeasurement", json!({"from": inner}));
    ok(&mut s, "devMode.addMeasurement", json!({"from": inst, "side": "left"}));
    ok(&mut s, "node.set", json!({"id": r, "props": {"opacity": 0.5}}));
    ok(&mut s, "node.set", json!({"id": main, "props": {"width": 120}}));
    let doc = s.doc().unwrap();
    assert_eq!(doc.node(inner).unwrap().measurements[0].to, Some(inst), "kept across a main edit");
    assert_eq!(doc.node(inst).unwrap().measurements.len(), 1);
    assert_eq!(doc.node(r).unwrap().measurements.len(), 1);
}
