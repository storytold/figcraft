//! Alt in vector edit mode: on a point (Move tool, or a pen not drawing a path) the cursor is the
//! pen with a minus and a click deletes the point, its neighbours joined; on a Bezier handle the
//! cursor is an outlined arrow and a drag moves that handle alone, where without Alt it is a filled
//! arrow and the handle across the point follows. Alt-hover with the Move tool measures from the
//! selected points to the hovered point or segment.

use serde_json::json;

use super::tests::{ex, net, vertex_at};
use super::*;
use crate::tools::{Cursor, PenCursor, PointerEvent, PointerKind};

fn at(kind: PointerKind, x: f64, y: f64, alt: bool) -> PointerEvent {
    let mut e = PointerEvent::at(kind, x, y, 1.0);
    e.alt = alt;
    e
}

fn hover(s: &mut Session, x: f64, y: f64, alt: bool) -> Cursor {
    s.pointer(&at(PointerKind::Hover, x, y, alt)).unwrap();
    s.tool.overlay.cursor
}

fn click(s: &mut Session, x: f64, y: f64, alt: bool) {
    s.pointer(&at(PointerKind::Down, x, y, alt)).unwrap();
    s.pointer(&at(PointerKind::Up, x, y, alt)).unwrap();
}

fn drag(s: &mut Session, from: (f64, f64), to: (f64, f64), alt: bool) {
    s.pointer(&at(PointerKind::Down, from.0, from.1, alt)).unwrap();
    s.pointer(&at(PointerKind::Move, (from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0, alt)).unwrap();
    s.pointer(&at(PointerKind::Move, to.0, to.1, alt)).unwrap();
    s.pointer(&at(PointerKind::Up, to.0, to.1, alt)).unwrap();
}

/// A 100 × 100 square at the origin in edit mode, with `tool`.
fn square(s: &mut Session, tool: &str) -> NodeId {
    let id = crate::params::id_of(&ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 100, "height": 100}))["id"]).unwrap();
    ex(s, "vector.edit.begin", json!({"id": id}));
    ex(s, "vector.edit.tool", json!({"tool": tool}));
    id
}

#[test]
fn alt_on_a_point_deletes_it_with_its_neighbours_joined() {
    for tool in ["move", "pen"] {
        let mut s = Session::new();
        let id = square(&mut s, tool);
        assert_ne!(hover(&mut s, 100.0, 0.0, false), Cursor::Pen(PenCursor::Delete), "{tool}: without Alt");
        assert_eq!(hover(&mut s, 100.0, 0.0, true), Cursor::Pen(PenCursor::Delete), "{tool}: Alt on a point");
        click(&mut s, 100.0, 0.0, true);
        let n = net(&s, id);
        assert_eq!(n.vertices.len(), 3, "{tool}: the point is gone");
        assert_eq!(n.segments.len(), 3, "{tool}: its neighbours are joined");
        assert!(n.vertices.iter().all(|v| (v.x, v.y) != (100.0, 0.0)), "{tool}");
        assert!(s.ds().unwrap().vector_edit.is_some(), "{tool}: still editing");
        s.undo().unwrap();
        assert_eq!(net(&s, id).vertices.len(), 4, "{tool}: one undo step");
    }
}

#[test]
fn a_handle_shows_an_arrow_and_alt_drags_it_alone() {
    let mut s = Session::new();
    let r = ex(&mut s, "vector.create", json!({"points": [[0, 0], [50, 50], [100, 0]], "closed": false}));
    let id = crate::params::id_of(&r["id"]).unwrap();
    ex(&mut s, "vector.edit.begin", json!({"id": id}));
    ex(&mut s, "vector.edit.tool", json!({"tool": "bend"}));
    let w = s.doc().unwrap().world_transform(id);
    let n = net(&s, id);
    let v = vertex_at(&n, n.vertices[1].x, n.vertices[1].y);
    let p = w * n.vertices[v].point();
    click(&mut s, p.x, p.y, false);
    ex(&mut s, "vector.edit.tool", json!({"tool": "move"}));
    ex(&mut s, "vector.edit.select", json!({"vertices": [v]}));
    let n = net(&s, id);
    let [(s0, st0), (s1, st1)] = n.incident(v)[..] else { panic!("two handles: {n:?}") };
    let end = |n: &VectorNetwork, sg: usize, st: bool| {
        let h = n.handle(sg, st).unwrap();
        w * figcraft_geom::Point::new(n.vertices[v].x + h.0, n.vertices[v].y + h.1)
    };
    let e0 = end(&n, s0, st0);
    assert_eq!(hover(&mut s, e0.x, e0.y, false), Cursor::Handle { one: false });
    assert_eq!(hover(&mut s, e0.x, e0.y, true), Cursor::Handle { one: true });
    // Alt: only the handle taken moves.
    let other = n.handle(s1, st1).unwrap();
    drag(&mut s, (e0.x, e0.y), (e0.x, e0.y - 20.0), true);
    let n = net(&s, id);
    assert_ne!(end(&n, s0, st0), e0, "the handle moved");
    assert_eq!(n.handle(s1, st1).unwrap(), other, "the one across the point stayed");
    // That broke the point's mirroring: without Alt a drag now moves this handle alone too.
    let e1 = end(&n, s0, st0);
    assert_eq!(hover(&mut s, e1.x, e1.y, false), Cursor::Handle { one: true }, "no mirroring left");
    // Without Alt the handle across the point follows, on one line with the handle taken.
    s.undo().unwrap();
    let n = net(&s, id);
    let before = n.handle(s1, st1).unwrap();
    drag(&mut s, (e0.x, e0.y), (e0.x, e0.y - 20.0), false);
    let n = net(&s, id);
    let (a, b) = (n.handle(s0, st0).unwrap(), n.handle(s1, st1).unwrap());
    assert_ne!(b, before, "the handle across the point followed");
    assert!((a.0 * b.1 - a.1 * b.0).abs() < 1e-6 && a.0 * b.0 + a.1 * b.1 < 0.0, "on one line through the point: {a:?} {b:?}");
    // Shift-click the other handle too: a press on either drags both, so even Alt shows the
    // filled arrow.
    let (e0, e1) = (end(&n, s0, st0), end(&n, s1, st1));
    s.pointer(&{
        let mut e = at(PointerKind::Down, e1.x, e1.y, false);
        e.shift = true;
        e
    })
    .unwrap();
    s.pointer(&at(PointerKind::Up, e1.x, e1.y, false)).unwrap();
    assert_eq!(hover(&mut s, e0.x, e0.y, true), Cursor::Handle { one: false }, "two handles selected");
    let other = net(&s, id).handle(s1, st1).unwrap();
    drag(&mut s, (e0.x, e0.y), (e0.x + 15.0, e0.y), true);
    assert_ne!(net(&s, id).handle(s1, st1).unwrap(), other, "the other selected handle moved too");
}

/// The labelled lines Alt-hover shows, as (horizontal length, vertical length) of each.
fn measured(s: &Session) -> Vec<(f64, f64)> {
    s.tool.overlay.guides.iter().filter(|g| g.label.is_some()).map(|g| ((g.x1 - g.x0).abs(), (g.y1 - g.y0).abs())).collect()
}

#[test]
fn alt_hover_measures_from_the_selected_point_to_a_point_or_segment() {
    let mut s = Session::new();
    let id = square(&mut s, "move");
    let corner = vertex_at(&net(&s, id), 0.0, 0.0);
    ex(&mut s, "vector.edit.select", json!({"vertices": [corner]}));
    hover(&mut s, 100.0, 100.0, false);
    assert!(measured(&s).is_empty(), "nothing without Alt");
    // To the opposite corner: across and down, as far as it lies each way.
    hover(&mut s, 100.0, 100.0, true);
    let m = measured(&s);
    assert!(m.contains(&(100.0, 0.0)) && m.contains(&(0.0, 100.0)) && m.len() == 2, "{m:?}");
    // To the place under the pointer on the right side's segment.
    hover(&mut s, 100.0, 40.0, true);
    let m = measured(&s);
    assert!(m.iter().any(|(dx, dy)| *dy == 0.0 && (*dx - 100.0).abs() < 1e-6), "{m:?}");
    assert!(m.iter().any(|(dx, dy)| *dx == 0.0 && (*dy - 40.0).abs() < 1.0), "{m:?}");
    // Over the selected point itself, or with nothing selected: no lines.
    hover(&mut s, 0.0, 0.0, true);
    assert!(measured(&s).is_empty(), "over the selected point");
    ex(&mut s, "vector.edit.select", json!({"vertices": []}));
    hover(&mut s, 100.0, 100.0, true);
    assert!(measured(&s).is_empty(), "nothing selected");
}

#[test]
fn the_pen_drags_a_handle_too() {
    let mut s = Session::new();
    let r = ex(&mut s, "vector.create", json!({"points": [[0, 0], [50, 50], [100, 0]], "closed": false}));
    let id = crate::params::id_of(&r["id"]).unwrap();
    ex(&mut s, "vector.edit.begin", json!({"id": id}));
    ex(&mut s, "vector.edit.tool", json!({"tool": "bend"}));
    let w = s.doc().unwrap().world_transform(id);
    let p = w * net(&s, id).vertices[1].point();
    click(&mut s, p.x, p.y, false);
    ex(&mut s, "vector.edit.select", json!({"vertices": [1]}));
    ex(&mut s, "vector.edit.tool", json!({"tool": "pen"}));
    let n = net(&s, id);
    let (sg, st) = n.incident(1)[0];
    let h = n.handle(sg, st).unwrap();
    let e = w * figcraft_geom::Point::new(n.vertices[1].x + h.0, n.vertices[1].y + h.1);
    assert_eq!(hover(&mut s, e.x, e.y, false), Cursor::Handle { one: false }, "the pen over a handle");
    assert_eq!(hover(&mut s, e.x, e.y, true), Cursor::Handle { one: true });
    drag(&mut s, (e.x, e.y), (e.x, e.y - 20.0), false);
    let n = net(&s, id);
    assert_ne!(n.handle(sg, st).unwrap(), h, "the handle moved");
    assert_eq!(n.vertices.len(), 3, "no point was added");
}
