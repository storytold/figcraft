//! Drawing extras: text on a path (commands, resize, undo, SVG round trip) and pattern fills
//! (tiles render live from their source, copies keep their own source, exports).

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use figcraft_color::PaintKind;
use figcraft_doc::{NodeId, NodeKind};

fn id(v: Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

fn text_path(s: &Session, t: NodeId) -> Option<figcraft_doc::TextPath> {
    match &s.doc().unwrap().node(t)?.kind {
        NodeKind::Text(td) => td.path.as_deref().cloned(),
        _ => None,
    }
}

/// The RGBA of `node` rendered at 1x, at (`x`, `y`) of its box.
fn pixel(s: &Session, node: NodeId, x: u32, y: u32) -> [u8; 4] {
    let pix = figcraft_render::render_node(s.doc().unwrap(), node, 1.0).unwrap();
    let i = ((y * pix.width() + x) * 4) as usize;
    let d = pix.data();
    [d[i], d[i + 1], d[i + 2], d[i + 3]]
}

#[test]
fn text_goes_onto_a_path_and_off_again() {
    let mut s = Session::new();
    let t = id(s.execute("text.create", &json!({"text": "Around", "x": 0, "y": 0})).unwrap());
    let v = id(s.execute("vector.create", &json!({"path": "M0 0 C50 -50 150 -50 200 0", "x": 40, "y": 100})).unwrap());
    // Without a path selected it says what's missing.
    assert!(s.execute("text.onPath", &json!({"ids": [t]})).is_err());
    let (vxf, vw) = s.doc().map(|d| d.node(v).map(|n| (n.transform, n.width))).unwrap().unwrap();
    let r = s.execute("text.onPath", &json!({"ids": [t, v], "start": 0.25})).unwrap();
    assert_eq!(id(r), t);
    let doc = s.doc().unwrap();
    assert!(doc.node(v).is_none(), "the path layer became the text's path");
    let n = doc.node(t).unwrap();
    assert_eq!((n.transform, n.width), (vxf, vw), "in the path's place");
    assert_eq!(s.selection(), vec![t]);
    let tp = text_path(&s, t).unwrap();
    assert_eq!((tp.start, tp.flip), (0.25, false));
    s.execute("text.pathOptions", &json!({"ids": [t], "flip": true, "start": 7})).unwrap();
    let tp = text_path(&s, t).unwrap();
    assert_eq!((tp.start, tp.flip), (1.0, true), "start clamps into 0..1");
    // Resizing scales the path with the box.
    let w = s.doc().unwrap().node(t).unwrap().width;
    s.execute("transform.resize", &json!({"ids": [t], "width": w * 2.0})).unwrap();
    let bb = figcraft_geom::Shape::bounding_box(&text_path(&s, t).unwrap().path());
    assert!((bb.width() - w * 2.0).abs() < 1.0, "{bb:?}");
    s.execute("text.removeFromPath", &json!({"ids": [t]})).unwrap();
    assert!(text_path(&s, t).is_none());
    for _ in 0..4 {
        s.execute("edit.undo", &json!({})).unwrap();
    }
    assert!(s.doc().unwrap().node(v).is_some() && text_path(&s, t).is_none(), "undo brings the path back");
}

/// A click (press and release) at (`x`, `y`) at 100%.
fn click(s: &mut Session, x: f64, y: f64) {
    use crate::tools::{PointerEvent, PointerKind};
    s.pointer(&PointerEvent::at(PointerKind::Down, x, y, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, x, y, 1.0)).unwrap();
}

fn editing(s: &Session) -> Option<NodeId> {
    s.ds().unwrap().text_edit.as_ref().map(|te| te.id)
}

#[test]
fn the_text_on_a_path_tool_types_new_text_onto_the_path_it_clicks() {
    let mut s = Session::new();
    let v = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 40, "y": 100, "props": {"fill": "#FF0000"}})).unwrap());
    s.execute("effect.add", &json!({"ids": [v], "type": "dropShadow"})).unwrap();
    let (vxf, vw, fills, effects) = {
        let n = s.doc().unwrap().node(v).unwrap();
        (n.transform, n.width, n.fills.clone(), n.effects.clone())
    };
    assert!(!fills.is_empty() && !effects.is_empty());
    s.set_tool(crate::tools::ToolId::TextOnPath);
    // Away from the path a click does nothing.
    click(&mut s, 140.0, 160.0);
    assert!(editing(&s).is_none() && s.doc().unwrap().node(v).is_some(), "only a path takes text");
    // A quarter of the way along, a few pixels off the line.
    click(&mut s, 90.0, 103.0);
    let t = editing(&s).expect("typing starts on the path");
    assert!(s.doc().unwrap().node(v).is_none(), "the path layer became the text's path");
    crate::textedit::insert(&mut s, "Along").unwrap();
    crate::textedit::end(&mut s).unwrap();
    let doc = s.doc().unwrap();
    let n = doc.node(t).unwrap();
    assert_eq!((n.transform, n.width), (vxf, vw), "in the path's place");
    assert_eq!(n.kind.text().map(|t| t.characters.as_str()), Some("Along"));
    assert_eq!((&n.fills, &n.effects), (&fills, &effects), "the path's fill and effects carry over to the text");
    let tp = text_path(&s, t).unwrap();
    assert!((tp.start - 0.25).abs() < 0.01, "the text starts where the path was clicked: {}", tp.start);
    assert_eq!(s.tool.tool, crate::tools::ToolId::Move, "back to Move after placing, as with the Text tool");
    s.execute("edit.undo", &json!({})).unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.node(v).is_some() && doc.node(t).is_none(), "one undo step brings the path back");
}

/// Text typed onto a path and deleted (an agent's batch) ends its editing session there: a later
/// edit is a step of its own, and a gesture cancelled afterwards takes none of them back (#3925).
#[test]
fn deleting_text_typed_onto_a_path_ends_its_editing_session() {
    let mut s = Session::new();
    let r = id(s.execute("shape.rectangle", &json!({"x": 300, "y": 0, "width": 10, "height": 10})).unwrap());
    s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 40, "y": 100})).unwrap();
    s.set_tool(crate::tools::ToolId::TextOnPath);
    click(&mut s, 90.0, 103.0);
    let t = editing(&s).expect("typing starts on the path");
    crate::textedit::insert(&mut s, "Along").unwrap();
    s.execute("command.batch", &json!({"commands": [{"command": "edit.delete", "params": {"ids": [t]}}]})).unwrap();
    s.execute("node.set", &json!({"id": r, "props": {"name": "Later"}})).unwrap();
    assert!(s.ds().unwrap().interaction.is_none(), "no gesture is left to hold the file's edits");
    s.begin_interaction("Move").unwrap();
    s.cancel_interaction().unwrap();
    assert_eq!(s.doc().unwrap().node(r).unwrap().name, "Later");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_ne!(s.doc().unwrap().node(r).unwrap().name, "Later", "the rename is a step of its own");
    s.execute("edit.undo", &json!({})).unwrap();
    let text = s.doc().unwrap().node(t).and_then(|n| n.kind.text().map(|d| d.characters.clone()));
    assert_eq!(text.as_deref(), Some("Along"), "undoing the delete brings the typed text back");
}

/// An empty new text being typed in (made with the Text tool, or put on a path), filled and left by
/// a batch: the batch's text stays, without the path given back beside it, and undo and redo take
/// the batch back and make it again (#3925).
#[test]
fn a_batch_that_fills_an_empty_text_being_edited_and_leaves_it_keeps_its_text() {
    use crate::tools::ToolId;
    for tool in [ToolId::Text, ToolId::TextOnPath] {
        let mut s = Session::new();
        let v = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 40, "y": 100})).unwrap());
        s.set_tool(tool);
        let (x, y) = if tool == ToolId::Text { (400.0, 300.0) } else { (90.0, 103.0) };
        click(&mut s, x, y);
        let t = editing(&s).expect("typing starts");
        let batch = json!({"commands": [
            {"command": "text.set", "params": {"id": t, "characters": "Filled"}},
            {"command": "select.none", "params": {}},
        ]});
        s.execute("command.batch", &batch).unwrap();
        let text = |s: &Session| s.doc().unwrap().node(t).and_then(|n| n.kind.text().map(|d| d.characters.clone()));
        assert!(editing(&s).is_none() && s.ds().unwrap().interaction.is_none(), "{tool:?}: editing ended");
        assert_eq!(text(&s).as_deref(), Some("Filled"), "{tool:?}: the batch's text stays");
        let doc = s.doc().unwrap();
        assert_eq!(doc.node(v).is_some(), tool == ToolId::Text, "{tool:?}: the path stays the text's");
        assert_eq!(doc.validate(), Vec::<String>::new(), "{tool:?}");
        s.execute("edit.undo", &json!({})).unwrap();
        assert_ne!(text(&s).as_deref(), Some("Filled"), "{tool:?}: undo takes the batch back");
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(text(&s).as_deref(), Some("Filled"), "{tool:?}: redo makes it again");
        assert_eq!(s.doc().unwrap().node(v).is_some(), tool == ToolId::Text, "{tool:?}");
    }
}

/// An empty new text box in a frame, left by a batch that renames the frame or moves the box to
/// another frame: the box goes, the batch's rename stays, the file stays sound, and undo and redo
/// take the batch back and make it again (#3925).
#[test]
fn a_batch_that_leaves_an_empty_text_box_keeps_its_own_edits() {
    for moves in [false, true] {
        let mut s = Session::new();
        let f = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 300})).unwrap());
        let g = id(s.execute("frame.create", &json!({"x": 400, "y": 0, "width": 300, "height": 300})).unwrap());
        s.set_tool(crate::tools::ToolId::Text);
        click(&mut s, 100.0, 100.0);
        let t = editing(&s).expect("typing starts");
        assert_eq!(s.doc().unwrap().node(t).and_then(|n| n.parent), Some(f));
        let edit = if moves {
            json!({"command": "node.reparent", "params": {"ids": [t], "parent": g}})
        } else {
            json!({"command": "node.set", "params": {"id": f, "props": {"name": "Renamed"}}})
        };
        s.execute("command.batch", &json!({"commands": [edit, {"command": "select.none", "params": {}}]})).unwrap();
        assert!(editing(&s).is_none() && s.ds().unwrap().interaction.is_none(), "{moves}: editing ended");
        let check = |s: &Session, done: bool| {
            let doc = s.doc().unwrap();
            assert!(doc.node(t).is_none(), "{moves}, {done}: the empty box is gone");
            assert_eq!(doc.validate(), Vec::<String>::new(), "{moves}, {done}");
            if !moves {
                assert_eq!(doc.node(f).unwrap().name == "Renamed", done, "{done}: the rename");
            }
        };
        check(&s, true);
        s.undo().unwrap();
        check(&s, false);
        s.redo().unwrap();
        check(&s, true);
    }
}

/// An agent's edit made while an empty new text box is typed in, then the box left empty: undoing
/// the edit takes it back without bringing the box back (#3925).
#[test]
fn undoing_an_agents_edit_leaves_an_emptied_text_box_gone() {
    let mut s = Session::new();
    let r = id(s.execute("shape.rectangle", &json!({"x": 400, "y": 400, "width": 10, "height": 10})).unwrap());
    s.set_tool(crate::tools::ToolId::Text);
    click(&mut s, 100.0, 100.0);
    let t = editing(&s).expect("typing starts");
    s.execute_as(Some("Claude"), "edit.delete", &json!({"ids": [r]})).unwrap();
    crate::textedit::end(&mut s).unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.node(t).is_none() && doc.node(r).is_none());
    s.undo().unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.node(r).is_some(), "undo takes the deletion back");
    assert!(doc.node(t).is_none(), "and leaves the empty box gone");
    assert_eq!(doc.validate(), Vec::<String>::new());
    s.redo().unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.node(r).is_none() && doc.node(t).is_none());
}

/// An empty new text box beside layers A and B, left by a batch that sends B to the back: the box
/// goes and B stays behind A, and undo and redo take the reorder back and make it again (#3925).
#[test]
fn a_batch_that_leaves_an_empty_text_box_keeps_its_reorder() {
    let mut s = Session::new();
    let a = id(s.execute("shape.rectangle", &json!({"x": 400, "y": 400, "width": 10, "height": 10})).unwrap());
    let b = id(s.execute("shape.rectangle", &json!({"x": 500, "y": 400, "width": 10, "height": 10})).unwrap());
    s.set_tool(crate::tools::ToolId::Text);
    click(&mut s, 100.0, 100.0);
    let t = editing(&s).expect("typing starts");
    let back = json!({"command": "arrange.back", "params": {"ids": [b]}});
    s.execute("command.batch", &json!({"commands": [back, {"command": "select.none", "params": {}}]})).unwrap();
    let b_behind = |s: &Session| {
        let doc = s.doc().unwrap();
        assert!(doc.node(t).is_none(), "the empty box is gone");
        assert_eq!(doc.validate(), Vec::<String>::new());
        doc.index_in_parent(b) < doc.index_in_parent(a)
    };
    assert!(b_behind(&s), "the batch's reorder stays");
    s.undo().unwrap();
    assert!(!b_behind(&s), "undo takes it back");
    s.redo().unwrap();
    assert!(b_behind(&s), "redo makes it again");
}

/// An agent ungroups a frame holding a frame with a layer in it while another text is typed: the
/// inner frame keeps its layer whether the typing is dropped or kept, and undo and redo take the
/// ungroup back and make it again (#3925).
#[test]
fn an_agents_ungroup_while_typing_keeps_the_layers_it_moved_out() {
    for drop in [false, true] {
        let mut s = Session::new();
        let f = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 300})).unwrap());
        let g = id(s.execute("frame.create", &json!({"parent": f, "x": 10, "y": 10, "width": 200, "height": 200})).unwrap());
        let r = id(s.execute("shape.rectangle", &json!({"parent": g, "x": 20, "y": 20, "width": 10, "height": 10})).unwrap());
        let t = id(s.execute("text.create", &json!({"text": "Hi", "x": 500, "y": 500})).unwrap());
        s.execute("text.edit.begin", &json!({"id": t})).unwrap();
        s.execute_as(Some("Claude"), "object.ungroup", &json!({"ids": [f]})).unwrap();
        if drop {
            s.drop_gesture().unwrap();
        }
        crate::textedit::end(&mut s).unwrap();
        let check = |s: &Session, done: bool| {
            let doc = s.doc().unwrap();
            assert_eq!(doc.validate(), Vec::<String>::new(), "{drop}, {done}");
            assert_eq!(doc.node(r).and_then(|n| n.parent), Some(g), "{drop}, {done}: the layer stays in the inner frame");
            assert_eq!(doc.node(f).is_none(), done, "{drop}, {done}: the ungroup");
        };
        check(&s, true);
        s.undo().unwrap();
        check(&s, false);
        s.redo().unwrap();
        check(&s, true);
    }
}

/// An agent renames new text being put on a path, then the text is left empty, also with the
/// typing dropped first (entering Dev Mode): the path comes back, and undo and redo go through
/// sound files (#3925).
#[test]
fn an_agents_rename_of_empty_text_on_a_path_still_gives_the_path_back() {
    for drop in [false, true] {
        let mut s = Session::new();
        let v = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 40, "y": 100})).unwrap());
        s.set_tool(crate::tools::ToolId::TextOnPath);
        click(&mut s, 90.0, 103.0);
        let t = editing(&s).expect("typing starts on the path");
        s.execute_as(Some("Claude"), "node.set", &json!({"id": t, "props": {"name": "Agent's"}})).unwrap();
        if drop {
            s.drop_gesture().unwrap();
        }
        s.execute("text.edit.end", &json!({})).unwrap();
        let state = |s: &Session| {
            let doc = s.doc().unwrap();
            assert_eq!(doc.validate(), Vec::<String>::new(), "{drop}");
            (doc.node(v).is_some(), doc.node(t).is_some())
        };
        assert_eq!(state(&s), (true, false), "{drop}: the path comes back");
        // Back through the rename and the text put on the path, to the path.
        for want in [(false, true), (false, true), (true, false)] {
            s.undo().unwrap();
            assert_eq!(state(&s), want, "{drop}");
        }
        for want in [(false, true), (false, true), (true, false)] {
            s.redo().unwrap();
            assert_eq!(state(&s), want, "{drop}");
        }
    }
}

/// An agent renames new text being put on a path, then renames another layer, and the text is
/// left empty: every undo step keeps the text or the path, never neither (#3925).
#[test]
fn an_agents_later_edit_keeps_empty_text_on_a_path_it_renamed() {
    let mut s = Session::new();
    let r = id(s.execute("shape.rectangle", &json!({"x": 400, "y": 400, "width": 10, "height": 10})).unwrap());
    let v = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 40, "y": 100})).unwrap());
    s.set_tool(crate::tools::ToolId::TextOnPath);
    click(&mut s, 90.0, 103.0);
    let t = editing(&s).expect("typing starts on the path");
    s.execute_as(Some("Claude"), "node.set", &json!({"id": t, "props": {"name": "Agent's"}})).unwrap();
    s.execute_as(Some("Claude"), "node.set", &json!({"id": r, "props": {"name": "Renamed"}})).unwrap();
    s.execute("text.edit.end", &json!({})).unwrap();
    let state = |s: &Session| {
        let doc = s.doc().unwrap();
        assert_eq!(doc.validate(), Vec::<String>::new());
        let named = |n: NodeId, name: &str| doc.node(n).is_some_and(|n| n.name == name);
        (doc.node(v).is_some(), doc.node(t).is_some(), named(t, "Agent's"), named(r, "Renamed"))
    };
    // The path given back, the rectangle's rename, the text's rename, the text put on the path.
    let steps =
        [(true, false, false, true), (false, true, true, true), (false, true, true, false), (false, true, false, false), (true, false, false, false)];
    assert_eq!(state(&s), steps[0]);
    for want in &steps[1..] {
        s.undo().unwrap();
        assert_eq!(state(&s), *want, "undo");
    }
    for want in steps[..4].iter().rev() {
        s.redo().unwrap();
        assert_eq!(state(&s), *want, "redo");
    }
}

/// Empty text on a path, left by a batch that ungroups the frame it is in or reorders it behind
/// another layer, and ends the edit or not: the path comes back where the batch left the text,
/// and undo and redo take the batch back and make it again (#3925).
#[test]
fn a_batch_that_moves_empty_text_on_a_path_gives_the_path_back_where_it_left_the_text() {
    for (ungroup, end) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut s = Session::new();
        let f = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 300})).unwrap());
        let v = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 40, "y": 100, "parent": f})).unwrap());
        let b = id(s.execute("shape.rectangle", &json!({"parent": f, "x": 10, "y": 200, "width": 10, "height": 10})).unwrap());
        let world = s.doc().unwrap().world_transform(v);
        s.set_tool(crate::tools::ToolId::TextOnPath);
        click(&mut s, 90.0, 103.0);
        let t = editing(&s).expect("typing starts on the path");
        let edit = if ungroup {
            json!({"command": "object.ungroup", "params": {"ids": [f]}})
        } else {
            json!({"command": "arrange.back", "params": {"ids": [b]}})
        };
        let leave = if end { "text.edit.end" } else { "select.none" };
        s.execute("command.batch", &json!({"commands": [edit, {"command": leave, "params": {}}]})).unwrap();
        assert!(editing(&s).is_none() && s.ds().unwrap().interaction.is_none(), "{ungroup}, {leave}: editing ended");
        let check = |s: &Session, done: bool| {
            let doc = s.doc().unwrap();
            assert_eq!(doc.validate(), Vec::<String>::new(), "{ungroup}, {leave}, {done}");
            assert!(doc.node(t).is_none(), "{ungroup}, {leave}, {done}: the empty text is gone");
            let path = doc.node(v).expect("the path is back");
            let moved = doc.world_transform(v).as_coeffs().iter().zip(world.as_coeffs()).any(|(a, b)| (a - b).abs() > 1e-6);
            assert!(!moved, "{ungroup}, {leave}, {done}: where it was on the canvas");
            assert_eq!(path.parent == Some(f), !(ungroup && done), "{ungroup}, {leave}, {done}: the ungroup");
            assert_eq!(path.parent, doc.node(b).unwrap().parent, "{ungroup}, {leave}, {done}");
            assert_eq!(doc.index_in_parent(b) < doc.index_in_parent(v), !ungroup && done, "{ungroup}, {leave}, {done}: the reorder");
        };
        check(&s, true);
        s.undo().unwrap();
        check(&s, false);
        s.redo().unwrap();
        check(&s, true);
    }
}

/// Empty text on a path, left by a batch that ends the edit and then deletes the path it gave back,
/// also when the batch then edits another text and leaves it: the deletion stays, and undo brings
/// the path back and redo deletes it again (#3925).
#[test]
fn a_batch_that_deletes_the_path_empty_text_gave_back_keeps_it_deleted() {
    for other in [false, true] {
        let mut s = Session::new();
        let there = id(s.execute("text.create", &json!({"text": "There", "x": 500, "y": 500})).unwrap());
        let v = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 40, "y": 100})).unwrap());
        s.set_tool(crate::tools::ToolId::TextOnPath);
        click(&mut s, 90.0, 103.0);
        let t = editing(&s).expect("typing starts on the path");
        let mut commands = vec![json!({"command": "text.edit.end", "params": {}}), json!({"command": "edit.delete", "params": {"ids": [v]}})];
        if other {
            commands.push(json!({"command": "text.edit.begin", "params": {"id": there}}));
            commands.push(json!({"command": "select.none", "params": {}}));
        }
        s.execute("command.batch", &json!({"commands": commands})).unwrap();
        assert!(editing(&s).is_none() && s.ds().unwrap().interaction.is_none(), "{other}: editing ended");
        let path = |s: &Session| {
            let doc = s.doc().unwrap();
            assert_eq!(doc.validate(), Vec::<String>::new(), "{other}");
            assert!(doc.node(t).is_none(), "{other}: the empty text is gone");
            doc.node(v).is_some()
        };
        assert!(!path(&s), "{other}: the deletion stays");
        s.undo().unwrap();
        assert!(path(&s), "{other}: undo brings the path back");
        s.redo().unwrap();
        assert!(!path(&s), "{other}: redo deletes it again");
    }
}

/// An agent sends a layer behind empty text being put on a path, then the text is left, also with
/// the typing dropped first (entering Dev Mode): the path comes back in the text's new place, and
/// undo and redo take the reorder back and make it again (#3925).
#[test]
fn an_agents_reorder_beside_empty_text_on_a_path_stays_when_it_is_left() {
    for drop in [false, true] {
        let mut s = Session::new();
        let v = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 40, "y": 100})).unwrap());
        let b = id(s.execute("shape.rectangle", &json!({"x": 400, "y": 400, "width": 10, "height": 10})).unwrap());
        s.set_tool(crate::tools::ToolId::TextOnPath);
        click(&mut s, 90.0, 103.0);
        let t = editing(&s).expect("typing starts on the path");
        s.execute_as(Some("Claude"), "arrange.back", &json!({"ids": [b]})).unwrap();
        if drop {
            s.drop_gesture().unwrap();
        }
        s.execute("text.edit.end", &json!({})).unwrap();
        let b_behind = |s: &Session| {
            let doc = s.doc().unwrap();
            assert_eq!(doc.validate(), Vec::<String>::new(), "{drop}");
            assert!(doc.node(t).is_none() && doc.node(v).is_some(), "{drop}: the path is back");
            doc.index_in_parent(b) < doc.index_in_parent(v)
        };
        assert!(b_behind(&s), "{drop}: the reorder stays");
        s.undo().unwrap();
        assert!(!b_behind(&s), "{drop}: undo takes it back");
        s.redo().unwrap();
        assert!(b_behind(&s), "{drop}: redo makes it again");
    }
}

/// A new text box an agent filled while it is edited, then cleared and left: taking it away is a
/// step of its own, so undo brings the agent's text back, the next undo the box's making, and redo
/// makes both again (#3925).
#[test]
fn clearing_new_text_an_agent_filled_is_an_undo_step() {
    let mut s = Session::new();
    s.set_tool(crate::tools::ToolId::Text);
    click(&mut s, 100.0, 100.0);
    let t = editing(&s).expect("typing starts");
    s.execute_as(Some("Claude"), "text.set", &json!({"id": t, "characters": "Agent's"})).unwrap();
    crate::textedit::set_caret(&mut s, 0, false).unwrap();
    crate::textedit::set_caret(&mut s, 7, true).unwrap();
    crate::textedit::key(&mut s, "Backspace", false, false, false).unwrap();
    crate::textedit::end(&mut s).unwrap();
    let text = |s: &Session| s.doc().unwrap().node(t).and_then(|n| n.kind.text().map(|d| d.characters.clone()));
    assert_eq!(text(&s), None, "the cleared box is gone");
    s.undo().unwrap();
    assert_eq!(text(&s).as_deref(), Some("Agent's"), "undo brings the agent's text back");
    s.undo().unwrap();
    assert_eq!(text(&s), None, "then takes the box away");
    s.redo().unwrap();
    assert_eq!(text(&s).as_deref(), Some("Agent's"));
    s.redo().unwrap();
    assert_eq!(text(&s), None);
}

/// An agent sets the text of new text being put on a path while it is edited, then the typing is
/// dropped (entering Dev Mode): the agent's text stays, and undo and redo take back and make again
/// the text on the path and the agent's text apart (#3925).
#[test]
fn an_agents_text_in_new_text_on_a_path_stays_when_the_typing_is_dropped() {
    let mut s = Session::new();
    let v = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 40, "y": 100})).unwrap());
    s.set_tool(crate::tools::ToolId::TextOnPath);
    click(&mut s, 90.0, 103.0);
    let t = editing(&s).expect("typing starts on the path");
    s.execute_as(Some("Claude"), "text.set", &json!({"id": t, "characters": "Agent's"})).unwrap();
    s.drop_gesture().unwrap();
    crate::textedit::end(&mut s).unwrap();
    let state = |s: &Session| {
        let doc = s.doc().unwrap();
        assert_eq!(doc.validate(), Vec::<String>::new());
        (doc.node(v).is_some(), doc.node(t).and_then(|n| n.kind.text().map(|d| d.characters.clone())))
    };
    assert_eq!(state(&s), (false, Some("Agent's".into())), "the agent's text stays");
    s.undo().unwrap();
    assert_eq!(state(&s), (false, Some(String::new())), "undo takes the agent's text back");
    s.undo().unwrap();
    assert_eq!(state(&s), (true, None), "then the text on the path");
    s.redo().unwrap();
    s.redo().unwrap();
    assert_eq!(state(&s), (false, Some("Agent's".into())));
}

/// Empty text put on a path in a frame, then the frame or its page deleted by a batch: the path is
/// not given back with nothing above it, the file stays sound, and undo brings the frame back
/// whole, path in it (#3925).
#[test]
fn deleting_the_frame_or_page_of_empty_text_on_a_path_keeps_the_file_sound() {
    for page in [false, true] {
        let mut s = Session::new();
        let first = s.page().unwrap();
        s.execute("page.add", &json!({"name": "Other"})).unwrap();
        s.execute("page.select", &json!({"id": first})).unwrap();
        let f = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 300})).unwrap());
        let v = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 40, "y": 100, "parent": f})).unwrap());
        s.set_tool(crate::tools::ToolId::TextOnPath);
        click(&mut s, 90.0, 103.0);
        let t = editing(&s).expect("typing starts on the path");
        let delete =
            if page { json!({"command": "page.delete", "params": {"id": first}}) } else { json!({"command": "edit.delete", "params": {"ids": [f]}}) };
        s.execute("command.batch", &json!({"commands": [delete]})).unwrap();
        let doc = s.doc().unwrap();
        assert!([f, v, t].iter().all(|n| doc.node(*n).is_none()), "{page}: all of it is gone");
        assert_eq!(doc.validate(), Vec::<String>::new(), "{page}");
        s.undo().unwrap();
        let doc = s.doc().unwrap();
        assert!(doc.node(v).is_some_and(|n| n.parent == Some(f)), "{page}: the frame is back, path in it");
        assert!(doc.node(t).is_none(), "{page}: the empty text stays gone");
        assert_eq!(doc.validate(), Vec::<String>::new(), "{page}");
    }
}

/// Text put on a path in a main component and left empty, by a click on the canvas or the end
/// command, also after an agent renamed the text: the instance's copy of the path comes back as it
/// was, its own fill too, without an undo step of its own when nothing else made one (#3925).
#[test]
fn empty_text_on_a_main_components_path_keeps_the_instances_override() {
    for (command, renamed) in [(false, false), (true, false), (false, true), (true, true)] {
        let case = format!("{command}, {renamed}");
        let mut s = Session::new();
        let f = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 300})).unwrap());
        let v = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 40, "y": 100, "parent": f})).unwrap());
        let comp = id(s.execute("component.create", &json!({"ids": [f]})).unwrap());
        let inst = id(s.execute("instance.create", &json!({"component": comp, "x": 400, "y": 0})).unwrap());
        let copy = |s: &Session| s.doc().unwrap().subtree(inst).into_iter().find(|n| s.doc().unwrap().node(*n).is_some_and(|n| n.source == Some(v)));
        let c = copy(&s).expect("the instance copies the path");
        s.execute("node.set", &json!({"id": c, "props": {"fill": "#00FF00"}})).unwrap();
        let (was, steps) = (s.doc().unwrap().node(c).unwrap().clone(), s.undo_labels(100).len());
        assert!(was.overrides.contains("fills"));
        s.set_tool(crate::tools::ToolId::TextOnPath);
        click(&mut s, 90.0, 103.0);
        let t = editing(&s).expect("typing starts on the path");
        assert!(s.doc().unwrap().node(v).is_none(), "{case}: the text took the path's place");
        if renamed {
            s.execute_as(Some("Claude"), "node.set", &json!({"id": t, "props": {"name": "Agent's"}})).unwrap();
        }
        if command {
            s.execute("text.edit.end", &json!({})).unwrap();
        } else {
            click(&mut s, 900.0, 900.0);
        }
        assert!(editing(&s).is_none(), "{case}: editing ended");
        let own_copy = |s: &Session| {
            let doc = s.doc().unwrap();
            assert_eq!(doc.validate(), Vec::<String>::new(), "{case}");
            assert!(doc.node(v).is_some() && doc.node(t).is_none(), "{case}: the path is back");
            assert_eq!(copy(s), Some(c), "{case}: the instance's own copy is back");
            let n = doc.node(c).unwrap();
            assert!(n.fills == was.fills && n.overrides.contains("fills"), "{case}: with its own fill");
        };
        own_copy(&s);
        // The text put on the path, the agent's rename and the path given back are steps once the
        // rename made the text one a step holds.
        let added = if renamed { 3 } else { 0 };
        assert_eq!(s.undo_labels(100).len(), steps + added, "{case}: undo steps");
        for _ in 0..added {
            s.undo().unwrap();
        }
        own_copy(&s);
        for _ in 0..added {
            s.redo().unwrap();
        }
        own_copy(&s);
        // A later edit of the main rebuilds its instance.
        s.execute("node.set", &json!({"id": v, "props": {"name": "Line"}})).unwrap();
        own_copy(&s);
    }
}

/// An agent makes another instance of a main component while empty text is put on the main's
/// path, then the text is left by a click on the canvas: every instance has its copy of the path
/// back, the new one too, also through undo and redo (#3925).
#[test]
fn empty_text_on_a_main_components_path_gives_the_path_back_to_new_instances() {
    let mut s = Session::new();
    let f = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 300})).unwrap());
    let v = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 40, "y": 100, "parent": f})).unwrap());
    let comp = id(s.execute("component.create", &json!({"ids": [f]})).unwrap());
    let first = id(s.execute("instance.create", &json!({"component": comp, "x": 400, "y": 0})).unwrap());
    s.set_tool(crate::tools::ToolId::TextOnPath);
    click(&mut s, 90.0, 103.0);
    let t = editing(&s).expect("typing starts on the path");
    let second = id(s.execute_as(Some("Claude"), "instance.create", &json!({"component": comp, "x": 800, "y": 0})).unwrap());
    let steps = s.undo_labels(100).len();
    click(&mut s, 900.0, 900.0);
    assert!(editing(&s).is_none(), "editing ended");
    assert_eq!(s.undo_labels(100).len(), steps, "no undo step besides the agent's");
    let copies = |s: &Session, inst: NodeId| {
        let doc = s.doc().unwrap();
        let sources: Vec<_> = doc.subtree(inst).into_iter().filter_map(|n| doc.node(n).and_then(|n| n.source)).collect();
        (sources.contains(&v), sources.contains(&t))
    };
    let check = |s: &Session, made: bool| {
        let doc = s.doc().unwrap();
        assert_eq!(doc.validate(), Vec::<String>::new(), "{made}");
        assert!(doc.node(v).is_some() && doc.node(t).is_none(), "{made}: the path is back");
        assert_eq!(copies(s, first), (true, false), "{made}: the first instance copies the path");
        assert_eq!(doc.node(second).is_some(), made, "{made}: the agent's instance");
        if made {
            assert_eq!(copies(s, second), (true, false), "the agent's instance copies the path");
        }
    };
    check(&s, true);
    s.undo().unwrap();
    check(&s, false);
    s.redo().unwrap();
    check(&s, true);
}

/// A comment pinned to a path, then text put on the path and left empty: the comment stays pinned
/// to the path where it was, without an undo step, and goes with the path when it moves (#3925).
#[test]
fn empty_text_on_a_path_keeps_the_comments_pinned_to_it() {
    let mut s = Session::new();
    let v = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 40, "y": 100})).unwrap());
    let c = s.execute("comment.add", &json!({"x": 140, "y": 100, "text": "On the line", "anchor": v})).unwrap()["id"].as_u64().unwrap();
    let pin = |s: &Session| s.doc().unwrap().comment(c).cloned().unwrap();
    let (was, steps) = (pin(&s), s.undo_labels(100).len());
    assert_eq!(was.anchor, Some(v));
    s.set_tool(crate::tools::ToolId::TextOnPath);
    click(&mut s, 90.0, 103.0);
    assert!(editing(&s).is_some() && s.doc().unwrap().node(v).is_none(), "the text took the path's place");
    click(&mut s, 900.0, 900.0);
    assert!(editing(&s).is_none() && s.doc().unwrap().node(v).is_some(), "the path is back");
    assert_eq!(pin(&s), was, "the comment is pinned to the path as it was");
    assert_eq!(s.undo_labels(100).len(), steps, "no undo step");
    let at = pin(&s).position(s.doc().unwrap());
    s.execute("node.set", &json!({"id": v, "props": {"x": 140}})).unwrap();
    let moved = pin(&s).position(s.doc().unwrap());
    assert!((moved.0 - at.0 - 100.0).abs() < 1e-6 && (moved.1 - at.1).abs() < 1e-6, "the comment goes with the path: {at:?} → {moved:?}");
}

/// Text put on a path and left empty by going to another page, by editing a text there, or by
/// following an agent there, gives the path back without an undo step, as ending the edit does
/// (#3925).
#[test]
fn text_on_a_path_left_empty_by_leaving_its_page_puts_the_path_back() {
    let mut s = Session::new();
    let first = s.page().unwrap();
    let other = id(s.execute("page.add", &json!({"name": "Other"})).unwrap());
    let far = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap());
    let there = id(s.execute("text.create", &json!({"text": "There", "x": 0, "y": 50})).unwrap());
    s.execute("page.select", &json!({"id": first})).unwrap();
    let v = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 40, "y": 100})).unwrap());
    for how in ["page", "edit", "follow"] {
        let follow = how == "follow";
        if follow {
            // The agent at work on this page, followed.
            s.execute_as(Some("Claude"), "node.set", &json!({"id": v, "props": {"name": "Line"}})).unwrap();
            s.execute("agent.follow", &json!({"on": true})).unwrap();
        }
        let (before, steps) = (s.doc().unwrap().clone(), s.undo_labels(100).len());
        s.set_tool(crate::tools::ToolId::TextOnPath);
        click(&mut s, 90.0, 103.0);
        assert!(editing(&s).is_some() && s.doc().unwrap().node(v).is_none(), "{how}: the text took the path's place");
        let left = match how {
            "follow" => s.execute_as(Some("Claude"), "node.set", &json!({"id": far, "props": {"name": "Agent's"}})),
            "edit" => s.execute("text.edit.begin", &json!({"id": there})),
            _ => s.execute("page.select", &json!({"id": other})),
        };
        left.unwrap();
        let ds = s.ds().unwrap();
        assert_eq!(ds.page, other, "{how}");
        assert_eq!(editing(&s), (how == "edit").then_some(there), "{how}: editing ended");
        assert_eq!(ds.interaction.is_some(), how == "edit", "{how}: only the other text's editing is open");
        let doc = s.doc().unwrap();
        assert!(doc.node(v).is_some_and(|n| doc.page_of(n.id) == Some(first)), "{how}: the path is back");
        assert_eq!(doc.node_count(), before.node_count(), "{how}: and the empty text gone");
        // Only the agent's edit is a step.
        assert_eq!(s.undo_labels(100).len(), steps + usize::from(follow), "{how}");
        if follow {
            s.execute("edit.undo", &json!({})).unwrap();
            assert_eq!(*s.doc().unwrap(), before, "undo takes back the agent's edit alone");
        }
        s.execute("page.select", &json!({"id": first})).unwrap();
    }
}

#[test]
fn a_shape_in_front_whose_path_is_away_from_the_click_does_not_hide_the_path_behind() {
    let mut s = Session::new();
    let back = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 40, "y": 100})).unwrap());
    // A filled square over the line: the click is inside it, 20 or more from its outline.
    let front = id(s.execute("shape.rectangle", &json!({"x": 60, "y": 80, "width": 100, "height": 60})).unwrap());
    s.set_tool(crate::tools::ToolId::TextOnPath);
    click(&mut s, 90.0, 100.0);
    assert!(editing(&s).is_some(), "typing starts on the path behind");
    let doc = s.doc().unwrap();
    assert!(doc.node(back).is_none() && doc.node(front).is_some(), "the clicked path took the text");
}

#[test]
fn a_path_scaled_more_one_way_is_reached_where_it_shows() {
    let mut s = Session::new();
    let v = id(s.execute("vector.create", &json!({"path": "M0 0 L100 100", "x": 0, "y": 0})).unwrap());
    // Ten times wider than tall: on the page the line runs from (0, 0) to (1000, 100).
    s.doc_mut().unwrap().get_mut(v).unwrap().transform = figcraft_geom::Affine::scale_non_uniform(10.0, 1.0);
    s.set_tool(crate::tools::ToolId::TextOnPath);
    // 5 below the line on the page, halfway along it.
    click(&mut s, 500.0, 55.0);
    let t = editing(&s).expect("typing starts on the path");
    let tp = text_path(&s, t).unwrap();
    assert!((tp.start - 0.5).abs() < 0.01, "{}", tp.start);
    // A layer shown at a tenth of its size: its outline is still reached 5 screen pixels away.
    let mut s = Session::new();
    let r = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 1000, "height": 1000})).unwrap());
    s.doc_mut().unwrap().get_mut(r).unwrap().transform = figcraft_geom::Affine::scale(0.1);
    s.set_tool(crate::tools::ToolId::TextOnPath);
    click(&mut s, 105.0, 50.0);
    assert!(editing(&s).is_some() && s.doc().unwrap().node(r).is_none(), "typing starts on the small square's path");
}

#[test]
fn paths_a_mask_or_a_turned_clipping_frame_hides_take_no_text() {
    let mut s = Session::new();
    // A square masked by a circle in its top-left corner: its right edge doesn't show.
    let m = id(s.execute("shape.ellipse", &json!({"x": 0, "y": 0, "width": 50, "height": 50})).unwrap());
    let r = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    s.execute("object.mask", &json!({"ids": [m, r]})).unwrap();
    // A clipping frame turned 45°, with a line outside it: inside the frame's bounding box, but clipped.
    let f = id(s.execute("frame.create", &json!({"x": 300, "y": 0, "width": 100, "height": 100, "props": {"clip": true}})).unwrap());
    let l = id(s.execute("vector.create", &json!({"path": "M0 0 L40 0", "x": -60, "y": 50, "parent": f})).unwrap());
    s.execute("node.set", &json!({"id": f, "props": {"rotation": 45}})).unwrap();
    let hidden = s.doc().unwrap().world_transform(l) * figcraft_geom::Point::new(20.0, 0.0);
    let frame_box = s.doc().unwrap().world_bounds(f).unwrap();
    assert!(frame_box.contains(hidden), "the line's middle is inside the frame's bounding box");
    s.set_tool(crate::tools::ToolId::TextOnPath);
    for (x, y) in [(100.0, 50.0), (hidden.x, hidden.y)] {
        click(&mut s, x, y);
        assert!(editing(&s).is_none(), "nothing shows at ({x}, {y})");
    }
    let doc = s.doc().unwrap();
    assert!(doc.node(r).is_some() && doc.node(l).is_some());
}

#[test]
fn text_on_a_stroke_only_path_gets_the_usual_fill() {
    let mut s = Session::new();
    let v = id(s.execute("vector.create", &json!({"path": "M0 0 C50 -50 150 -50 200 0", "x": 40, "y": 100, "props": {"fills": []}})).unwrap());
    assert!(!s.doc().unwrap().node(v).unwrap().fills.iter().any(|f| f.visible), "a path with a stroke only");
    s.set_tool(crate::tools::ToolId::TextOnPath);
    click(&mut s, 40.0, 100.0);
    let t = editing(&s).expect("typing starts on the path");
    assert!(s.doc().unwrap().node(t).unwrap().fills.iter().any(|f| f.visible), "the text can be seen");
}

/// The top visible fill of `id` as a solid colour.
fn fill_color(s: &Session, id: NodeId) -> Option<figcraft_color::Color> {
    s.doc().unwrap().node(id)?.fills.iter().rev().find(|f| f.visible)?.solid_color()
}

#[test]
fn text_on_a_shape_as_light_as_the_page_can_be_seen() {
    // #3352: a new rectangle's grey on a light page. The text took that grey and could not be
    // seen, and the shape it replaced was gone.
    let mut s = Session::new();
    let page = s.ds().unwrap().page;
    let NodeKind::Page { background, .. } = s.doc().unwrap().node(page).unwrap().kind else { panic!("a page") };
    let r = id(s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 200, "height": 100})).unwrap());
    let grey = fill_color(&s, r).unwrap();
    assert!(grey.contrast(background) < 3.0, "the shape's fill hardly shows on the page");
    s.set_tool(crate::tools::ToolId::TextOnPath);
    click(&mut s, 150.0, 100.0);
    let t = editing(&s).expect("typing starts on the path");
    let ink = fill_color(&s, t).expect("the text has a fill");
    assert!(ink.contrast(background) >= 3.0, "the text stands out from the page: {ink:?} on {background:?}");
    crate::textedit::insert(&mut s, "Along").unwrap();
    crate::textedit::end(&mut s).unwrap();
    // Where the glyphs lay out (CI has no fonts), they show on the page along the path.
    let n = s.doc().unwrap().node(t).unwrap().clone();
    if figcraft_text::layout_node(&n).is_some_and(|(l, _)| !l.glyphs.is_empty()) {
        let view = figcraft_render::View { origin: (90.0, 70.0), scale: 1.0, width: 220, height: 50 };
        let pix = figcraft_render::render_view(s.doc().unwrap(), page, &view, &Default::default()).unwrap();
        let bg = [background.r, background.g, background.b].map(|c| (c * 255.0).round() as i32);
        let inked = figcraft_render::to_rgba8(&pix).chunks(4).filter(|p| (0..3).any(|i| (i32::from(p[i]) - bg[i]).abs() > 96)).count();
        assert!(inked > 0, "the typed text is drawn where the rectangle's top edge was");
    }
    // The same grey inside a dark frame reads, and goes to the text.
    let f = id(s.execute("frame.create", &json!({"x": 400, "y": 0, "width": 300, "height": 300, "props": {"fill": "#1E1E1E"}})).unwrap());
    let r = id(s.execute("shape.rectangle", &json!({"x": 50, "y": 50, "width": 200, "height": 100, "parent": f})).unwrap());
    let top = s.doc().unwrap().world_bounds(r).unwrap();
    s.set_tool(crate::tools::ToolId::TextOnPath);
    click(&mut s, top.center().x, top.y0);
    let t = editing(&s).expect("typing starts on the path in the frame");
    assert!(s.doc().unwrap().node(r).is_none(), "the rectangle in the frame took the text");
    assert_eq!(fill_color(&s, t), Some(grey), "a fill that reads goes to the text");
    // `text.onPath` (the Design panel's Put text on path): the text keeps its own fill.
    let text = id(s.execute("text.create", &json!({"text": "Around", "x": 0, "y": 400})).unwrap());
    let own = fill_color(&s, text);
    let r = id(s.execute("shape.rectangle", &json!({"x": 100, "y": 400, "width": 200, "height": 100})).unwrap());
    s.execute("text.onPath", &json!({"ids": [text, r]})).unwrap();
    assert_eq!(fill_color(&s, text), own, "the text keeps a fill it can be read in");
}

#[test]
fn text_on_a_path_judges_the_fills_as_they_draw() {
    // Text put with the tool on a rectangle at (100, y) filled with `fills`, typed and finished.
    let on_rect = |s: &mut Session, y: f64, fills: Value| {
        let r = id(s.execute("shape.rectangle", &json!({"x": 100, "y": y, "width": 200, "height": 50})).unwrap());
        s.execute("node.set", &json!({"id": r, "fills": fills})).unwrap();
        let paints = s.doc().unwrap().node(r).unwrap().fills.clone();
        s.set_tool(crate::tools::ToolId::TextOnPath);
        click(s, 150.0, y);
        let t = editing(s).expect("typing starts on the path");
        crate::textedit::insert(s, "Along").unwrap();
        crate::textedit::end(s).unwrap();
        (paints, s.doc().unwrap().node(t).unwrap().fills.clone())
    };
    let mut s = Session::new();
    // A red that a see-through fill above doesn't hide still shows: the stack goes to the text.
    let (paints, text) = on_rect(&mut s, 100.0, json!(["#FF0000", {"type": "solid", "color": "#FFFFFF", "opacity": 0}]));
    assert_eq!(text, paints, "a red under a see-through fill goes to the text");
    // A gradient at no opacity isn't drawn: the text gets the usual fill instead.
    let (paints, text) = on_rect(&mut s, 300.0, json!([{"type": "linearGradient", "stops": ["#FF0000", "#0000FF"], "opacity": 0}]));
    assert!(matches!(paints.as_slice(), [p] if p.solid_color().is_none() && p.opacity == 0.0), "a gradient at no opacity: {paints:?}");
    assert_ne!(text, paints, "a fill that isn't drawn doesn't go to the text");
    assert!(text.iter().any(|f| f.visible && f.opacity > 0.0), "the text has a fill that is drawn");
    // A gradient covered by an opaque fill of the page's colour doesn't show either.
    let (paints, text) = on_rect(&mut s, 500.0, json!([{"type": "linearGradient", "stops": ["#FF0000", "#0000FF"]}, "#F5F5F5"]));
    assert!(matches!(paints.as_slice(), [g, _] if g.solid_color().is_none()), "a gradient under a solid: {paints:?}");
    assert_ne!(text, paints, "a covered gradient doesn't make the fills show");
    // Uncovered, a gradient shows.
    let gradient = json!([{"type": "linearGradient", "stops": ["#FF0000", "#0000FF"]}]);
    let (paints, text) = on_rect(&mut s, 700.0, gradient);
    assert_eq!(text, paints, "a gradient on top goes to the text");
    // A gradient whose stops are all transparent draws nothing.
    let clear = json!([{"type": "linearGradient", "stops": ["#FF000000", "#0000FF00"]}]);
    let (paints, text) = on_rect(&mut s, 900.0, clear);
    assert!(matches!(paints.as_slice(), [g] if g.solid_color().is_none()), "a clear gradient: {paints:?}");
    assert_ne!(text, paints, "a gradient with clear stops doesn't go to the text");
    // A gradient as light as the page, or one drawn at a trace of opacity, can't be seen either.
    for (y, fills) in [
        (1300.0, json!([{"type": "linearGradient", "stops": ["#FFFFFF", "#FAFAFA"]}])),
        (1500.0, json!([{"type": "linearGradient", "stops": ["#FF0000", "#0000FF"], "opacity": 0.02}])),
    ] {
        let (paints, text) = on_rect(&mut s, y, fills);
        assert!(matches!(paints.as_slice(), [g] if g.solid_color().is_none()), "a gradient: {paints:?}");
        assert_ne!(text, paints, "a gradient that hardly shows on the page doesn't go to the text");
    }
    // Black lightening a white page draws white: a blended fill isn't taken on trust.
    let (paints, text) = on_rect(&mut s, 1100.0, json!([{"type": "solid", "color": "#000000", "blend": "lighten"}]));
    assert_eq!(paints.first().map(|p| p.blend), Some(figcraft_color::BlendMode::Lighten));
    assert_ne!(text, paints, "a blended fill doesn't go to the text");
}

#[test]
fn text_on_a_path_judges_its_fills_against_the_layers_below_it() {
    let mut s = Session::new();
    // A black rectangle under the shape, on the light page.
    s.execute("shape.rectangle", &json!({"x": 50, "y": 50, "width": 300, "height": 300, "props": {"fill": "#000000"}})).unwrap();
    let white = id(s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 200, "height": 50, "props": {"fill": "#FFFFFF"}})).unwrap());
    let paints = s.doc().unwrap().node(white).unwrap().fills.clone();
    s.set_tool(crate::tools::ToolId::TextOnPath);
    click(&mut s, 150.0, 100.0);
    let t = editing(&s).expect("typing starts on the white shape's path");
    assert_eq!(s.doc().unwrap().node(t).unwrap().fills, paints, "white shows on the black below it: it goes to the text");
    crate::textedit::insert(&mut s, "Along").unwrap();
    crate::textedit::end(&mut s).unwrap();
    // A near-black shape there: its fill doesn't show, and the text is white, not the page's black.
    s.execute("shape.rectangle", &json!({"x": 100, "y": 250, "width": 200, "height": 50, "props": {"fill": "#050505"}})).unwrap();
    s.set_tool(crate::tools::ToolId::TextOnPath);
    click(&mut s, 150.0, 250.0);
    let t = editing(&s).expect("typing starts on the dark shape's path");
    assert_eq!(fill_color(&s, t), Some(figcraft_color::Color::WHITE), "readable on the black below the path");
}

#[test]
fn text_on_the_top_edge_of_a_dark_layer_judges_the_page_its_glyphs_stand_on() {
    // A white shape over a black one of the same box: its top edge is the black's, and the glyphs
    // stand above it, on the light page, where white could not be seen.
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 200, "height": 100, "props": {"fill": "#000000"}})).unwrap();
    let white = id(s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 200, "height": 100, "props": {"fill": "#FFFFFF"}})).unwrap());
    let paints = s.doc().unwrap().node(white).unwrap().fills.clone();
    s.set_tool(crate::tools::ToolId::TextOnPath);
    click(&mut s, 150.0, 100.0);
    let t = editing(&s).expect("typing starts on the white shape's top edge");
    assert_ne!(s.doc().unwrap().node(t).unwrap().fills, paints, "white on the light page stays behind");
    assert!(fill_color(&s, t).is_some_and(|c| c.is_dark()), "dark text on the light page above the edge");
}

#[test]
fn text_on_a_gradient_judges_the_part_of_it_the_glyphs_take() {
    // A black-to-white gradient top to bottom on a path along the bottom of its box (a short
    // stroke marks the top), on a black layer: the glyphs stand just above that line, where the
    // gradient paints near white, so it reads there though its black end wouldn't.
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"x": 50, "y": 50, "width": 300, "height": 300, "props": {"fill": "#000000"}})).unwrap();
    let r = id(s.execute("vector.create", &json!({"path": "M0 100 L200 100 M0 0 L1 0", "x": 100, "y": 100})).unwrap());
    let gradient = json!([{"type": "linearGradient", "stops": ["#000000", "#FFFFFF"]}]);
    s.execute("node.set", &json!({"id": r, "fills": gradient})).unwrap();
    let paints = s.doc().unwrap().node(r).unwrap().fills.clone();
    assert!(matches!(paints.as_slice(), [g] if g.solid_color().is_none()), "a gradient: {paints:?}");
    let t = id(s.execute("text.create", &json!({"text": "Along", "x": 0, "y": 400, "props": {"fill": "#000000"}})).unwrap());
    s.execute("text.onPath", &json!({"text": t, "path": r})).unwrap();
    assert_eq!(s.doc().unwrap().node(t).unwrap().fills, paints, "the gradient's light end, where the glyphs go, goes to the text");
}

#[test]
fn text_already_written_is_judged_where_it_reaches_on_a_closed_gradient() {
    // A white-to-black gradient top to bottom on a rectangle over a black layer: short text along
    // its top edge stands on the gradient's white, though round the rest of the outline the black
    // end would not show.
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"x": 50, "y": 50, "width": 300, "height": 300, "props": {"fill": "#000000"}})).unwrap();
    let r = id(s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 200, "height": 100})).unwrap());
    s.execute("node.set", &json!({"id": r, "fills": [{"type": "linearGradient", "stops": ["#FFFFFF", "#000000"]}]})).unwrap();
    let doc = s.doc().unwrap();
    let rect = doc.node(r).unwrap();
    let shows = |width: f64| crate::tools::fills_show_on(rect, &crate::tools::colours_along(doc, rect, 0.0, false, 12.0, 0.0, width));
    assert!(!shows(0.0), "with no text yet the whole outline counts, and the black end doesn't show");
    assert!(shows(40.0), "text 40 long along the top edge stands on the white");
    // `text.onPath` measures the text it puts there (where a font lays it out: CI has no fonts).
    let paints = rect.fills.clone();
    let t = id(s.execute("text.create", &json!({"text": "Hi", "x": 0, "y": 400, "props": {"fill": "#000000"}})).unwrap());
    let laid_out = figcraft_text::layout_node(s.doc().unwrap().node(t).unwrap()).is_some_and(|(l, _)| !l.glyphs.is_empty());
    s.execute("text.onPath", &json!({"text": t, "path": r})).unwrap();
    if laid_out {
        assert_eq!(s.doc().unwrap().node(t).unwrap().fills, paints, "the gradient, white where the text is, goes to it");
    }
}

#[test]
fn text_on_a_path_judges_what_is_drawn_along_the_path() {
    let mut s = Session::new();
    // A near-black square over a black circle of the same box: along the square's outline the
    // page shows, not the circle, so the text isn't made white.
    s.execute("shape.ellipse", &json!({"x": 100, "y": 100, "width": 200, "height": 200, "props": {"fill": "#000000"}})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 200, "height": 200, "props": {"fill": "#050505"}})).unwrap();
    s.set_tool(crate::tools::ToolId::TextOnPath);
    click(&mut s, 120.0, 100.0);
    let t = editing(&s).expect("typing starts on the square's path");
    assert!(fill_color(&s, t).is_some_and(|c| c.is_dark()), "dark text on the light page around the circle");
}

#[test]
fn text_on_a_path_partly_over_another_layer_judges_the_whole_path() {
    // A new shape's grey with most of its outline over a black rectangle: along the rest the grey
    // is the page's colour, so it doesn't go to the text, and the text reads where typing starts.
    let typed_at = |x: f64, y: f64| {
        let mut s = Session::new();
        s.execute("shape.rectangle", &json!({"x": 400, "y": 380, "width": 390, "height": 140, "props": {"fill": "#000000"}})).unwrap();
        let r = id(s.execute("shape.rectangle", &json!({"x": 550, "y": 400, "width": 300, "height": 100})).unwrap());
        let shape_grey = fill_color(&s, r).unwrap();
        s.set_tool(crate::tools::ToolId::TextOnPath);
        click(&mut s, x, y);
        let t = editing(&s).expect("typing starts on the grey shape's path");
        let ink = fill_color(&s, t).unwrap();
        assert_ne!(ink, shape_grey, "grey that hardly shows along part of the path stays behind");
        ink
    };
    assert!(!typed_at(560.0, 400.0).is_dark(), "typing starts over the black: light text");
    assert!(typed_at(850.0, 450.0).is_dark(), "typing starts over the page: dark text");
    // Just before the black ends: the first glyphs go over the black, the page comes a word later.
    assert!(!typed_at(755.0, 400.0).is_dark(), "the first glyphs go over the black: light text");
}

#[test]
fn text_on_a_scaled_shape_judges_where_its_scaled_glyphs_go() {
    // The grey shape at half size: the text, scaled with it, has its first glyphs (6 on the page)
    // over the black, which ends 15 past the click; twice that size would reach the page.
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"x": 400, "y": 380, "width": 390, "height": 140, "props": {"fill": "#000000"}})).unwrap();
    let r = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 600, "height": 200})).unwrap());
    s.doc_mut().unwrap().get_mut(r).unwrap().transform = figcraft_geom::Affine::new([0.5, 0.0, 0.0, 0.5, 550.0, 400.0]);
    s.set_tool(crate::tools::ToolId::TextOnPath);
    click(&mut s, 775.0, 400.0);
    let t = editing(&s).expect("typing starts on the scaled shape's path");
    assert!(!fill_color(&s, t).unwrap().is_dark(), "the first glyphs go over the black: light text");
}

#[test]
fn centred_and_right_aligned_text_on_a_path_judges_where_its_glyphs_go() {
    // A black line ending past a black rectangle; the text starts at its end. Left-aligned it runs
    // off the end over the page; centred or right-aligned it reaches back over the rectangle.
    let on_path = |align: &str| {
        let mut s = Session::new();
        s.execute("shape.rectangle", &json!({"x": 100, "y": 550, "width": 120, "height": 100, "props": {"fill": "#000000"}})).unwrap();
        let v = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 40, "y": 600, "props": {"fill": "#000000"}})).unwrap());
        let t = id(s.execute("text.create", &json!({"text": "Along the line here", "x": 0, "y": 0, "props": {"fill": "#0000FF"}})).unwrap());
        s.execute(align, &json!({"ids": [t]})).unwrap();
        let mut on = s.doc().unwrap().node(t).unwrap().clone();
        if let NodeKind::Text(td) = &mut on.kind {
            td.path = Some(Box::new(figcraft_doc::TextPath::new(&figcraft_geom::BezPath::new())));
        }
        let width = figcraft_text::layout_node(&on).map_or(0.0, |(l, _)| l.width);
        s.execute("text.onPath", &json!({"text": t, "path": v, "start": 1.0})).unwrap();
        (fill_color(&s, t).unwrap(), width)
    };
    let blue = figcraft_color::Color::from_rgba8(0, 0, 255, 255);
    assert_eq!(on_path("text.alignLeft").0, figcraft_color::Color::BLACK, "off the end, over the page, the line's black goes to the text");
    // Without a font nothing lays out and the text has no width to reach back with (CI has no fonts).
    for align in ["text.alignCenter", "text.alignRight"] {
        let (ink, width) = on_path(align);
        if width > 60.0 {
            assert_eq!(ink, blue, "{align}: its glyphs reach over the black, so the line's black stays behind");
        }
    }
}

#[test]
fn text_on_a_flipped_path_judges_the_part_it_runs_along() {
    // A black line whose last stretch lies over a black rectangle. From 0.9 the text runs over that
    // stretch; flipped, it runs from the other end, over the page.
    let on_path = |flip: bool| {
        let mut s = Session::new();
        s.execute("shape.rectangle", &json!({"x": 200, "y": 550, "width": 100, "height": 100, "props": {"fill": "#000000"}})).unwrap();
        let v = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 40, "y": 600, "props": {"fill": "#000000"}})).unwrap());
        let t = id(s.execute("text.create", &json!({"text": "Hi", "x": 0, "y": 0, "props": {"fill": "#0000FF"}})).unwrap());
        s.execute("text.onPath", &json!({"text": t, "path": v, "start": 0.9, "flip": flip})).unwrap();
        fill_color(&s, t).unwrap()
    };
    let blue = figcraft_color::Color::from_rgba8(0, 0, 255, 255);
    assert_eq!(on_path(false), blue, "over the black, the line's black stays behind");
    assert_eq!(on_path(true), figcraft_color::Color::BLACK, "flipped, over the page, the line's black goes to the text");
}

#[test]
fn text_on_a_path_left_empty_puts_the_path_back_without_an_undo_step() {
    let mut s = Session::new();
    let r = id(s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 100, "height": 100})).unwrap());
    let locked = id(s.execute("shape.rectangle", &json!({"x": 400, "y": 100, "width": 100, "height": 100, "props": {"locked": true}})).unwrap());
    let before = (s.doc().unwrap().clone(), s.undo_labels(100).len());
    s.set_tool(crate::tools::ToolId::TextOnPath);
    click(&mut s, 400.0, 150.0);
    assert!(editing(&s).is_none(), "a locked layer's path doesn't take text");
    // Inside the square, away from its outline, nothing happens either.
    click(&mut s, 150.0, 150.0);
    assert!(editing(&s).is_none());
    click(&mut s, 100.0, 150.0);
    assert!(editing(&s).is_some() && s.doc().unwrap().node(r).is_none());
    crate::textedit::end(&mut s).unwrap();
    assert_eq!(*s.doc().unwrap(), before.0, "the square is back as it was");
    assert_eq!(s.undo_labels(100).len(), before.1, "no undo step");
    assert!(s.doc().unwrap().node(locked).is_some());
    // A double-click on the path, then nothing typed: the same (with this tool and the Text tool).
    use crate::tools::{PointerEvent, PointerKind, ToolId};
    for tool in [ToolId::TextOnPath, ToolId::Text] {
        s.set_tool(tool);
        click(&mut s, 100.0, 150.0);
        s.pointer(&PointerEvent::at(PointerKind::DoubleClick, 100.0, 150.0, 1.0)).unwrap();
        assert!(editing(&s).is_some(), "{tool:?}");
        crate::textedit::end(&mut s).unwrap();
        assert_eq!(*s.doc().unwrap(), before.0, "{tool:?}: the file is back as it was");
        assert_eq!(s.undo_labels(100).len(), before.1, "{tool:?}: no undo step");
    }
    // An agent deletes another layer meanwhile: the path still comes back, and the deletion stays,
    // as an undo step of its own (#3925).
    let other = id(s.execute("shape.rectangle", &json!({"x": 700, "y": 100, "width": 50, "height": 50})).unwrap());
    let steps = s.undo_labels(100).len();
    s.set_tool(ToolId::TextOnPath);
    click(&mut s, 100.0, 150.0);
    assert!(editing(&s).is_some());
    s.execute_as(Some("Claude"), "command.batch", &json!({"commands": [{"command": "edit.delete", "params": {"ids": [other]}}]})).unwrap();
    crate::textedit::end(&mut s).unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.node(r).is_some() && doc.node(other).is_none(), "the square is back and the deletion stays");
    assert_eq!(s.undo_labels(100).len(), steps + 1, "one step, the deletion's");
    s.execute("edit.undo", &json!({})).unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.node(other).is_some() && doc.node(r).is_some(), "undo takes the deletion back alone");
}

#[test]
fn scaling_text_scales_its_path() {
    let mut s = Session::new();
    let t = id(s.execute("text.create", &json!({"text": "Around", "x": 0, "y": 0})).unwrap());
    let v = id(s.execute("vector.create", &json!({"path": "M0 0 C50 -50 150 -50 200 0", "x": 40, "y": 100})).unwrap());
    s.execute("text.onPath", &json!({"ids": [t, v]})).unwrap();
    let w0 = figcraft_geom::Shape::bounding_box(&text_path(&s, t).unwrap().path()).width();
    s.execute("transform.scale", &json!({"ids": [t], "factor": 2.0})).unwrap();
    let w1 = figcraft_geom::Shape::bounding_box(&text_path(&s, t).unwrap().path()).width();
    assert!((w1 - w0 * 2.0).abs() < 1.0, "path width {w0} -> {w1}");
}

#[test]
fn svg_text_paths_import_as_text_on_a_path() {
    // SVG text is parsed with Inter standing in for every family (CI has no fonts).
    if figcraft_text::find_face("Inter", "Regular").is_none() {
        eprintln!("no Inter; skipping");
        return;
    }
    let mut s = Session::new();
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100"><path id="p" d="M10 80 Q100 0 190 80" fill="none"/><text font-size="12"><textPath href="#p" startOffset="50%" text-anchor="middle">Curved words</textPath></text></svg>"##;
    let doc = s.doc_mut().unwrap();
    let page = doc.current_page.unwrap();
    figcraft_svg::import_svg(doc, svg, page, 0.0, 0.0, "curve").unwrap();
    let texts: Vec<_> = s.doc().unwrap().nodes().filter_map(|n| n.kind.text().cloned()).collect();
    let t = texts.iter().find(|t| t.characters == "Curved words").expect("a text layer");
    let tp = t.path.as_ref().expect("on a path");
    assert!((tp.start - 0.5).abs() < 0.01, "{}", tp.start);
    assert_eq!(t.align_h, figcraft_doc::TextAlignH::Center);
}

/// A text layer with its own green fill bound to `ink` and a layer blur, and a curve; the
/// variables `ink` and `shadow` exist.
fn text_and_curve(s: &mut Session, path_props: Value) -> (NodeId, NodeId) {
    let t = id(s.execute("text.create", &json!({"text": "Around", "x": 0, "y": 0})).unwrap());
    let v = id(s.execute("vector.create", &json!({"path": "M0 0 C50 -50 150 -50 200 0", "x": 40, "y": 100, "props": path_props})).unwrap());
    s.execute("variable.createCollection", &json!({"name": "Paint"})).unwrap();
    for (name, value) in [("ink", "#00FF00"), ("shadow", "#FF000080")] {
        s.execute("variable.create", &json!({"collection": "Paint", "name": name, "type": "color", "value": value})).unwrap();
    }
    s.execute("variable.bind", &json!({"ids": [t], "field": "fills/0/color", "variable": "ink"})).unwrap();
    s.execute("effect.add", &json!({"ids": [t], "type": "layerBlur"})).unwrap();
    (t, v)
}

#[test]
fn text_put_on_a_filled_path_takes_its_fill_and_effects() {
    let mut s = Session::new();
    let (t, v) = text_and_curve(&mut s, json!({"fill": "#FF0000"}));
    let brand = s.execute("style.create", &json!({"type": "paint", "name": "Brand", "value": "#3366FF"})).unwrap()["id"].clone();
    s.execute("style.apply", &json!({"ids": [v], "style": brand})).unwrap();
    s.execute("effect.add", &json!({"ids": [v], "type": "dropShadow"})).unwrap();
    s.execute("variable.bind", &json!({"ids": [v], "field": "effects/0/color", "variable": "shadow"})).unwrap();
    let path = s.doc().unwrap().node(v).unwrap().clone();
    let text = s.doc().unwrap().node(t).unwrap().clone();
    assert!(path.styles.fill.is_some() && path.bound.contains_key("effects/0/color"));
    s.execute("text.onPath", &json!({"ids": [t, v]})).unwrap();
    let n = s.doc().unwrap().node(t).unwrap();
    // "the vector object's fill and effects are automatically transferred to the text layer"
    assert_eq!((&n.fills, &n.styles.fill), (&path.fills, &path.styles.fill), "the path's fill and its style");
    assert_eq!((&n.effects, &n.styles.effect), (&path.effects, &path.styles.effect), "the path's effects");
    assert_eq!(n.bound, path.bound, "the path's bindings replace the text's fill binding");
    s.execute("edit.undo", &json!({})).unwrap();
    let n = s.doc().unwrap().node(t).unwrap();
    assert_eq!((&n.fills, &n.styles.fill), (&text.fills, &text.styles.fill), "undo gives the text its own fill back");
    assert_eq!((&n.effects, &n.styles.effect), (&text.effects, &text.styles.effect), "undo gives the text its own effects back");
    assert_eq!(n.bound, text.bound, "undo gives the text its own fill binding back");
}

#[test]
fn text_put_on_a_stroke_only_path_keeps_its_own_fill_and_effects() {
    let mut s = Session::new();
    let (t, v) = text_and_curve(&mut s, json!({"fills": []}));
    let text = s.doc().unwrap().node(t).unwrap().clone();
    assert!(!text.fills.is_empty() && !text.effects.is_empty());
    s.execute("text.onPath", &json!({"ids": [t, v]})).unwrap();
    let n = s.doc().unwrap().node(t).unwrap();
    assert_eq!((&n.fills, &n.effects, &n.bound), (&text.fills, &text.effects, &text.bound), "a path with no fill or effects to give");
}

#[test]
fn text_put_on_a_path_with_an_empty_effect_style_keeps_its_own_effects() {
    let mut s = Session::new();
    let (t, v) = text_and_curve(&mut s, json!({"fills": []}));
    let none = s.execute("style.create", &json!({"type": "effect", "name": "None", "value": []})).unwrap()["id"].clone();
    s.execute("style.apply", &json!({"ids": [v], "style": none})).unwrap();
    let path = s.doc().unwrap().node(v).unwrap().clone();
    assert!(path.effects.is_empty() && path.styles.effect.is_some());
    let text = s.doc().unwrap().node(t).unwrap().clone();
    s.execute("text.onPath", &json!({"ids": [t, v]})).unwrap();
    let n = s.doc().unwrap().node(t).unwrap();
    assert_eq!((&n.effects, &n.styles.effect), (&text.effects, &text.styles.effect), "a path whose effect style draws no effects");
}

#[test]
fn text_put_on_a_path_takes_a_fill_binding_made_through_fills() {
    let mut s = Session::new();
    let (t, v) = text_and_curve(&mut s, json!({"fill": "#FF0000"}));
    s.execute("variable.bind", &json!({"ids": [v], "field": "fills", "variable": "shadow"})).unwrap();
    s.execute("variable.bind", &json!({"ids": [t], "field": "fills", "variable": "ink"})).unwrap();
    let path = s.doc().unwrap().node(v).unwrap().clone();
    assert!(path.bound.contains_key("fills"));
    s.execute("text.onPath", &json!({"ids": [t, v]})).unwrap();
    let n = s.doc().unwrap().node(t).unwrap();
    assert_eq!(n.bound, path.bound, "the path's `fills` binding replaces the text's");
    assert_eq!(n.fills, path.fills);
}

#[test]
fn pattern_fills_tile_their_source_live() {
    let mut s = Session::new();
    let tile = id(s.execute("shape.rectangle", &json!({"x": 500, "y": 0, "width": 10, "height": 10})).unwrap());
    s.execute("fill.set", &json!({"ids": [tile], "color": "#FF0000"})).unwrap();
    let r = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    s.execute("fill.set", &json!({"ids": [r], "color": "#FFFFFF"})).unwrap();
    s.execute("fill.add", &json!({"ids": [r]})).unwrap();
    assert!(s.execute("fill.pattern", &json!({"ids": [r], "source": r})).is_err(), "not itself");
    s.execute("fill.pattern", &json!({"ids": [r], "source": tile, "spacing": [10, 10]})).unwrap();
    assert!(matches!(&s.doc().unwrap().node(r).unwrap().fills[1].kind, PaintKind::Pattern(p) if p.source == tile.0 && p.spacing == (10.0, 10.0)));
    assert_eq!(pixel(&s, r, 5, 5), [255, 0, 0, 255]);
    assert_eq!(pixel(&s, r, 15, 5), [255, 255, 255, 255], "the gap shows the fill below");
    assert_eq!(pixel(&s, r, 45, 45), [255, 0, 0, 255]);
    // Live: recolouring the source recolours the tiles.
    s.execute("fill.set", &json!({"ids": [tile], "color": "#0000FF"})).unwrap();
    assert_eq!(pixel(&s, r, 5, 5), [0, 0, 255, 255]);
    // Half-shifted rows.
    s.execute("fill.pattern", &json!({"ids": [r], "source": tile, "spacing": [10, 10], "tile": "horizontalHex"})).unwrap();
    assert_eq!(pixel(&s, r, 15, 25), [0, 0, 255, 255]);
    assert_eq!(pixel(&s, r, 5, 25), [255, 255, 255, 255]);
    // A copy of the source together with the layer tiles the copied source.
    s.execute("object.group", &json!({"ids": [tile, r]})).unwrap();
    s.execute("edit.duplicate", &json!({})).unwrap();
    let doc = s.doc().unwrap();
    let sources: Vec<u64> = doc
        .nodes()
        .flat_map(|n| n.fills.iter())
        .filter_map(|p| match &p.kind {
            PaintKind::Pattern(pt) => Some(pt.source),
            _ => None,
        })
        .collect();
    assert_eq!(sources.len(), 2);
    assert_ne!(sources[0], sources[1], "each copy tiles its own source");
    // Exports: SVG as a <pattern> of vectors, PDF without failing.
    let svg = figcraft_svg::export_svg(doc, &[r], &figcraft_svg::SvgOptions::default()).unwrap();
    assert!(svg.contains("<pattern") && svg.contains("fill=\"url(#pattern"), "{svg}");
    assert!(figcraft_pdf::export_nodes_pdf(doc, &[r]).is_ok());
}

#[test]
fn a_pattern_of_itself_draws_nothing_instead_of_recursing() {
    let mut s = Session::new();
    let r = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap());
    // Hand-written (the command refuses this): the layer tiles itself.
    s.execute("fill.set", &json!({"ids": [r], "paint": {"type": "pattern", "source": r.0, "scale": 0.25}})).unwrap();
    let doc = s.doc().unwrap();
    assert!(figcraft_render::render_node(doc, r, 1.0).is_some());
    assert!(figcraft_svg::export_svg(doc, &[r], &figcraft_svg::SvgOptions::default()).is_some());
    assert!(figcraft_pdf::export_nodes_pdf(doc, &[r]).is_ok());
}

#[test]
fn the_text_on_a_path_tool_carries_a_fill_bound_through_fills() {
    let mut s = Session::new();
    let v = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 40, "y": 100, "props": {"fill": "#FF0000"}})).unwrap());
    s.execute("variable.createCollection", &json!({"name": "Paint"})).unwrap();
    s.execute("variable.create", &json!({"collection": "Paint", "name": "ink", "type": "color", "value": "#00FF00"})).unwrap();
    s.execute("variable.bind", &json!({"ids": [v], "field": "fills", "variable": "ink"})).unwrap();
    let bound = s.doc().unwrap().node(v).unwrap().bound.clone();
    assert!(bound.contains_key("fills"));
    s.set_tool(crate::tools::ToolId::TextOnPath);
    click(&mut s, 90.0, 103.0);
    let t = editing(&s).expect("typing starts on the path");
    assert_eq!(s.doc().unwrap().node(t).unwrap().bound, bound, "the fill keeps following its variable");
}

#[test]
fn bad_point_is_rejected() {
    let mut s = Session::new();
    assert!(s.execute("vector.create", &json!({"points": [[0, 0], ["abc", 5], [100, 100]], "closed": false})).is_err());
    assert!(s.execute("vector.create", &json!({"points": [[0, 0], [1], [100, 100]]})).is_err());
    assert!(s.execute("vector.create", &json!({"points": [[0, 0], 7, [100, 100]]})).is_err());
    assert!(s.execute("vector.create", &json!({"points": [[0, 0], [50, 5], [100, 100]]})).is_ok());
}
