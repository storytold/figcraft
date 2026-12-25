//! Paste into several frames (gap 35): with several frames selected, or `targets` given, each frame
//! gets a copy where a paste into it alone puts it; several copied layers are spread over them.

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use figcraft_doc::NodeId;

fn ex(s: &mut Session, c: &str, p: Value) -> Value {
    s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"))
}

fn frame(s: &mut Session, x: f64) -> NodeId {
    id_of(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": 200, "height": 200}))["id"]).unwrap()
}

fn rect(s: &mut Session, parent: NodeId, x: f64, size: f64) -> NodeId {
    id_of(&ex(s, "shape.rectangle", json!({"x": x, "y": 30, "width": size, "height": size, "parent": parent}))["id"]).unwrap()
}

fn ids(v: &Value) -> Vec<NodeId> {
    v["ids"].as_array().unwrap().iter().filter_map(id_of).collect()
}

/// The pasted layer's top-left relative to its parent frame, and its width.
fn placed(s: &Session, i: NodeId) -> (NodeId, f64, f64, f64) {
    let doc = s.doc().unwrap();
    let parent = doc.node(i).unwrap().parent.unwrap();
    let (b, f) = (doc.world_bounds(i).unwrap(), doc.world_bounds(parent).unwrap());
    (parent, b.x0 - f.x0, b.y0 - f.y0, b.width())
}

/// A source frame with a 30-wide layer at x 20 and a 10-wide one at x 100, and three empty frames.
fn setup(s: &mut Session) -> (NodeId, NodeId, [NodeId; 3]) {
    let src = frame(s, 0.0);
    let (a, b) = (rect(s, src, 20.0, 30.0), rect(s, src, 100.0, 10.0));
    (a, b, [frame(s, 1000.0), frame(s, 1300.0), frame(s, 1600.0)])
}

#[test]
fn one_copy_goes_into_each_selected_frame_where_a_single_frame_paste_puts_it() {
    let mut s = Session::new();
    let (a, _, frames) = setup(&mut s);
    ex(&mut s, "edit.copy", json!({"ids": [a]}));
    s.set_selection(vec![frames[0]]);
    let single = ids(&ex(&mut s, "edit.paste", json!({})));
    let want = placed(&s, single[0]);
    assert!(s.undo().unwrap());
    s.set_selection(frames.to_vec());
    let pasted = ids(&ex(&mut s, "edit.paste", json!({})));
    assert_eq!(pasted.len(), 3);
    for (i, f) in pasted.iter().zip(frames) {
        assert_eq!(placed(&s, *i), (f, want.1, want.2, want.3), "each frame's copy sits as the single-frame paste does");
    }
    assert_eq!(s.selection(), pasted, "the copies are selected");
    assert!(s.undo().unwrap(), "one undo step");
    let doc = s.doc().unwrap();
    assert!(pasted.iter().all(|i| !doc.contains(*i)) && frames.iter().all(|f| doc.node(*f).unwrap().children.is_empty()));
}

#[test]
fn several_copied_layers_are_spread_over_the_frames_in_order() {
    let mut s = Session::new();
    let (a, b, frames) = setup(&mut s);
    ex(&mut s, "edit.copy", json!({"ids": [a, b]}));
    s.set_selection(frames.to_vec());
    let pasted = ids(&ex(&mut s, "edit.paste", json!({})));
    let got: Vec<(NodeId, f64)> = pasted.iter().map(|i| placed(&s, *i)).map(|(f, _, _, w)| (f, w)).collect();
    // More frames than layers: the order repeats.
    assert_eq!(got, vec![(frames[0], 30.0), (frames[1], 10.0), (frames[2], 30.0)]);
    // Each keeps its place from the copied frame, as if copied alone.
    assert_eq!(placed(&s, pasted[1]).1, 100.0);
}

#[test]
fn layers_left_over_go_into_the_last_frame() {
    let mut s = Session::new();
    let (a, b, frames) = setup(&mut s);
    ex(&mut s, "edit.copy", json!({"ids": [a, b]}));
    s.set_selection(vec![frames[0]]);
    let pasted = ids(&ex(&mut s, "edit.paste", json!({"targets": [frames[1], frames[2]]})));
    let doc = s.doc().unwrap();
    assert_eq!(pasted.len(), 2);
    assert!(doc.node(frames[0]).unwrap().children.is_empty(), "the selection isn't a target when `targets` is given");
    assert_eq!(doc.node(frames[1]).unwrap().children.len(), 1);
    assert_eq!(doc.node(frames[2]).unwrap().children.len(), 1);

    let c = rect(&mut s, frames[0], 150.0, 5.0);
    ex(&mut s, "edit.copy", json!({"ids": [a, b, c]}));
    let pasted = ids(&ex(&mut s, "edit.paste", json!({"targets": [frames[1], frames[2]]})));
    let parents: Vec<NodeId> = pasted.iter().map(|i| placed(&s, *i).0).collect();
    assert_eq!(parents, vec![frames[1], frames[2], frames[2]]);
}

#[test]
fn targets_that_are_not_frames_or_come_with_a_place_are_refused() {
    let mut s = Session::new();
    let (a, _, frames) = setup(&mut s);
    ex(&mut s, "edit.copy", json!({"ids": [a]}));
    for p in
        [json!({"targets": [frames[0], a]}), json!({"targets": []}), json!({"targets": [frames[0]], "x": 0, "y": 0}), json!({"targets": [999_999]})]
    {
        assert!(s.execute("edit.paste", &p).is_err(), "{p}");
    }
    assert!(frames.iter().all(|f| s.doc().unwrap().node(*f).unwrap().children.is_empty()), "nothing was pasted");
}

#[test]
fn several_layers_that_are_not_all_frames_paste_once_as_before() {
    let mut s = Session::new();
    let (a, b, frames) = setup(&mut s);
    ex(&mut s, "edit.copy", json!({"ids": [a]}));
    s.set_selection(vec![frames[0], b]);
    let pasted = ids(&ex(&mut s, "edit.paste", json!({})));
    assert_eq!(pasted.len(), 1);
    assert_eq!(s.doc().unwrap().node(pasted[0]).unwrap().parent, Some(s.page().unwrap()));
}

#[test]
fn pasting_between_sections_keeps_the_offset_with_the_section_or_its_child_selected() {
    let mut s = Session::new();
    let mut section = |x| id_of(&ex(&mut s, "node.create", json!({"type":"section","x":x,"y":0,"width":200,"height":200}))["id"]).unwrap();
    let (from, to) = (section(0), section(280));
    let source = rect(&mut s, from, 20.0, 30.0);
    let sibling = rect(&mut s, to, 90.0, 20.0);
    let (_, x, y, width) = placed(&s, source);
    ex(&mut s, "edit.copy", json!({"ids":[source]}));
    for target in [to, sibling] {
        s.set_selection(vec![target]);
        let pasted = ids(&ex(&mut s, "edit.paste", json!({})));
        assert_eq!(placed(&s, pasted[0]), (to, x, y, width));
        assert!(s.undo().unwrap());
    }
}

#[test]
fn copying_a_selected_section_does_not_nest_its_copy_inside_it() {
    let mut s = Session::new();
    let section = id_of(&ex(&mut s, "node.create", json!({"type":"section","width":200,"height":200}))["id"]).unwrap();
    s.set_selection(vec![section]);
    ex(&mut s, "edit.copy", json!({}));
    let pasted = ids(&ex(&mut s, "edit.paste", json!({})));
    assert_eq!(s.doc().unwrap().node(pasted[0]).unwrap().parent, Some(s.page().unwrap()));
}
