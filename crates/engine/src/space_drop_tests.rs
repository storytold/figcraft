//! Space held while dragging layers keeps them in their parent: they move over a frame without
//! going into it (#3099).

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use crate::tools::{PointerEvent, PointerKind};
use figcraft_doc::NodeId;
use figcraft_geom::Point;

fn id(v: Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

fn add(s: &mut Session, cmd: &str, parent: Option<NodeId>, x: f64, y: f64, w: f64, h: f64) -> NodeId {
    let mut p = json!({"x": x, "y": y, "width": w, "height": h});
    if let Some(parent) = parent {
        p["parent"] = json!(parent);
    }
    let made = id(s.execute(cmd, &p).unwrap());
    s.execute("select.none", &json!({})).unwrap();
    made
}

fn parent(s: &Session, node: NodeId) -> NodeId {
    s.doc().unwrap().node(node).unwrap().parent.unwrap()
}

fn ev(kind: PointerKind, p: Point, space: bool) -> PointerEvent {
    PointerEvent { space, ..PointerEvent::at(kind, p.x, p.y, 1.0) }
}

/// Press at `from`, move halfway and to `to` with Space as `moving` has it, release with Space as
/// `release` has it.
fn drag(s: &mut Session, from: Point, to: Point, moving: bool, release: bool) {
    s.pointer(&ev(PointerKind::Down, from, false)).unwrap();
    s.pointer(&ev(PointerKind::Move, from.lerp(to, 0.5), moving)).unwrap();
    s.pointer(&ev(PointerKind::Move, to, moving)).unwrap();
    s.pointer(&ev(PointerKind::Up, to, release)).unwrap();
}

/// Frame A at (0, 0, 200, 200) and a rectangle on the page beside it; dragged from its centre to
/// A's centre.
fn scene(s: &mut Session) -> (NodeId, NodeId, NodeId) {
    let a = add(s, "frame.create", None, 0.0, 0.0, 200.0, 200.0);
    let r = add(s, "shape.rectangle", None, 300.0, 0.0, 50.0, 50.0);
    (a, r, s.page().unwrap())
}

const FROM: Point = Point::new(325.0, 25.0);
const TO: Point = Point::new(100.0, 100.0);

#[test]
fn space_held_through_the_drop_keeps_the_layer_on_the_page() {
    let mut s = Session::new();
    let (a, r, page) = scene(&mut s);
    let x0 = s.doc().unwrap().world_bounds(r).unwrap().x0;
    s.pointer(&ev(PointerKind::Down, FROM, false)).unwrap();
    s.pointer(&ev(PointerKind::Move, TO, true)).unwrap();
    assert!(s.tool.overlay.drop_target.is_none(), "the frame under the pointer isn't marked as the drop");
    s.pointer(&ev(PointerKind::Up, TO, true)).unwrap();
    assert_eq!(parent(&s, r), page);
    assert!(s.doc().unwrap().world_bounds(r).unwrap().x0 < x0, "the layer still moves");
    // Without Space the same drag drops it into the frame.
    s.execute("edit.undo", &json!({})).unwrap();
    drag(&mut s, FROM, TO, false, false);
    assert_eq!(parent(&s, r), a);
}

#[test]
fn space_is_read_at_the_release() {
    let mut s = Session::new();
    let (a, r, page) = scene(&mut s);
    // Let go of Space before the button: the drop goes into the frame.
    drag(&mut s, FROM, TO, true, false);
    assert_eq!(parent(&s, r), a);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(parent(&s, r), page);
    // Space pressed just before the button goes up: the layer stays on the page.
    drag(&mut s, FROM, TO, false, true);
    assert_eq!(parent(&s, r), page);
}

#[test]
fn space_keeps_a_layer_in_its_frame_when_dragged_out_or_into_another() {
    let mut s = Session::new();
    let home = add(&mut s, "frame.create", None, 400.0, 0.0, 200.0, 200.0);
    add(&mut s, "frame.create", None, 0.0, 0.0, 200.0, 200.0);
    let r = add(&mut s, "shape.rectangle", Some(home), 20.0, 20.0, 40.0, 40.0);
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    // Over the other frame, then over empty page: it stays in its own frame throughout.
    drag(&mut s, Point::new(440.0, 40.0), Point::new(100.0, 100.0), true, true);
    assert_eq!(parent(&s, r), home);
    drag(&mut s, Point::new(100.0, 100.0), Point::new(300.0, 400.0), true, true);
    assert_eq!(parent(&s, r), home);
}

/// An auto layout frame with three rectangles in it, a rectangle on the page and a frame to drag
/// over: (the auto layout frame, its first child, the page rectangle, the frame).
fn mixed_scene(s: &mut Session) -> (NodeId, NodeId, NodeId, NodeId) {
    let al = add(s, "frame.create", None, 400.0, 0.0, 200.0, 200.0);
    let c = add(s, "shape.rectangle", Some(al), 10.0, 10.0, 40.0, 40.0);
    add(s, "shape.rectangle", Some(al), 60.0, 10.0, 40.0, 40.0);
    add(s, "shape.rectangle", Some(al), 110.0, 10.0, 40.0, 40.0);
    s.execute("layout.add", &json!({"ids": [al]})).unwrap();
    s.execute("select.none", &json!({})).unwrap();
    let r = add(s, "shape.rectangle", None, 300.0, 300.0, 40.0, 40.0);
    let f = add(s, "frame.create", None, 0.0, 0.0, 200.0, 200.0);
    (al, c, r, f)
}

#[test]
fn space_keeps_each_layer_of_a_mixed_selection_in_its_own_parent() {
    for page_first in [true, false] {
        let mut s = Session::new();
        let (al, c, r, f) = mixed_scene(&mut s);
        let page = s.page().unwrap();
        let ids = if page_first { [r, c] } else { [c, r] };
        s.execute("select.set", &json!({"ids": ids})).unwrap();
        let x0 = s.doc().unwrap().world_bounds(r).unwrap().x0;
        let from = s.doc().unwrap().world_bounds(r).unwrap().center();
        // Over the frame, over the auto layout frame and over empty page, Space held throughout.
        s.pointer(&ev(PointerKind::Down, from, false)).unwrap();
        for to in [Point::new(100.0, 100.0), Point::new(500.0, 100.0), Point::new(250.0, 500.0)] {
            s.pointer(&ev(PointerKind::Move, to, true)).unwrap();
            assert_eq!(parent(&s, r), page, "page first: {page_first}, at {to:?}");
            assert_eq!(parent(&s, c), al, "page first: {page_first}, at {to:?}");
            assert!(s.tool.overlay.drop_target.is_none());
        }
        // Released 120 to the right: the page layer moves that far, and the auto layout child
        // moves within its frame, past the next two children, to the last slot.
        let to = Point::new(from.x + 120.0, from.y);
        s.pointer(&ev(PointerKind::Move, to, true)).unwrap();
        s.pointer(&ev(PointerKind::Up, to, true)).unwrap();
        assert_eq!(parent(&s, r), page, "page first: {page_first}");
        assert_eq!(parent(&s, c), al, "page first: {page_first}");
        let kids = s.doc().unwrap().node(al).unwrap().children.clone();
        assert_eq!(kids.len(), 3);
        assert_eq!(kids.last(), Some(&c), "page first: {page_first}: the auto layout child moved to the last slot");
        assert!(s.doc().unwrap().node(f).unwrap().children.is_empty());
        assert_eq!(s.doc().unwrap().world_bounds(r).unwrap().x0, x0 + 120.0, "the page layer moves");
    }
}
