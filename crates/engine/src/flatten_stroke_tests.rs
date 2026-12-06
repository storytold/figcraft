//! A flattened layer is one shape: an inside or outside stroke follows the outline of everything
//! it fills, not each of the shapes it was made from (#2982).

use figcraft_doc::{NodeId, NodeKind};
use figcraft_geom::{Point, Shape};
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn made(s: &mut Session, cmd: &str, p: Value) -> NodeId {
    id_of(&s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))["id"]).unwrap()
}

fn stroked_at(s: &Session, id: NodeId, at: Point) -> bool {
    let doc = s.doc().unwrap();
    let n = doc.node(id).unwrap();
    let (area, rule) = figcraft_render::stroke_fill(doc, n).unwrap();
    let local = n.transform.inverse() * at;
    let w = area.winding(local);
    if rule == figcraft_render::FillRule::EvenOdd { w % 2 != 0 } else { w != 0 }
}

#[test]
fn flattened_overlapping_shapes_stroke_their_shared_outline() {
    for align in ["outside", "inside"] {
        let mut s = Session::new();
        let a = made(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 100, "height": 100}));
        let b = made(&mut s, "shape.rectangle", json!({"x": 0, "y": 30, "width": 100, "height": 100}));
        let v = made(&mut s, "vector.flatten", json!({"ids": [a, b]}));
        assert!(matches!(s.doc().unwrap().node(v).unwrap().kind, NodeKind::Vector { .. }));
        s.execute("node.set", &json!({"id": v, "props": {"stroke": "#000000", "strokeWeight": 10, "strokeAlign": align}})).unwrap();
        // Where the shapes overlap, neither one's edge is an edge of the layer.
        for at in [Point::new(50.0, 27.0), Point::new(50.0, 33.0), Point::new(50.0, 97.0), Point::new(50.0, 103.0)] {
            assert!(!stroked_at(&s, v, at), "{align}: no stroke inside the shared fill at {at:?}");
        }
        // The layer's own outline is stroked.
        let edge = if align == "inside" { Point::new(50.0, 3.0) } else { Point::new(50.0, -3.0) };
        assert!(stroked_at(&s, v, edge), "{align}: the outline is stroked");
    }
}

#[test]
fn a_flattened_layer_is_filled_where_its_shapes_meet_under_an_inside_stroke() {
    let mut s = Session::new();
    let a = made(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 100, "height": 100}));
    let b = made(&mut s, "shape.rectangle", json!({"x": 0, "y": 30, "width": 100, "height": 100}));
    let v = made(&mut s, "vector.flatten", json!({"ids": [a, b]}));
    s.execute("node.set", &json!({"id": v, "props": {"fills": ["#ff0000"], "stroke": "#000000", "strokeWeight": 10, "strokeAlign": "inside"}}))
        .unwrap();
    let pix = figcraft_render::render_node(s.doc().unwrap(), v, 1.0).unwrap();
    let at = |x: u32, y: u32| pix.pixel(x, y).unwrap().demultiply();
    for y in [28, 30, 32, 98, 100, 102] {
        let p = at(50, y);
        assert_eq!((p.red(), p.alpha()), (255, 255), "the fill shows where an edge lies under the other shape, at y {y}");
    }
}

#[test]
fn a_flattened_layer_drops_per_side_weights_it_cannot_draw() {
    // Flattening makes a new vector; editing the path turns the rectangle itself into one.
    for (cmd, new) in [("vector.flatten", true), ("vector.edit.begin", false)] {
        let mut s = Session::new();
        let r = made(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 100, "height": 100}));
        s.execute("node.set", &json!({"id": r, "props": {"stroke": "#000000", "strokeWeight": 4, "strokeSides": [0, 0, 10, 0]}})).unwrap();
        let v = if new { made(&mut s, cmd, json!({"ids": [r]})) } else { s.execute(cmd, &json!({"id": r})).map(|_| r).unwrap() };
        let n = s.doc().unwrap().node(v).unwrap();
        assert!(matches!(n.kind, NodeKind::Vector { .. }), "{cmd}: the layer is a vector");
        // A vector draws one weight all round; keeping the sides would show weights the canvas ignores (#3086).
        assert_eq!((n.stroke.sides, n.stroke.weight), (None, 4.0), "{cmd}");
    }
}

#[test]
fn a_side_bound_to_a_variable_stays_off_once_the_path_is_edited() {
    let mut s = Session::new();
    let f = made(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 200}));
    let r = made(&mut s, "node.create", json!({"type": "rectangle", "parent": f, "x": 10, "y": 10, "width": 50, "height": 50}));
    s.execute("node.set", &json!({"ids": [r], "props": {"strokes": ["#000000"], "strokeWeight": 2}})).unwrap();
    let c =
        s.execute("variable.createCollection", &json!({"name": "Borders", "modes": ["Thin", "Thick"]})).unwrap()["id"].as_str().unwrap().to_string();
    s.execute("variable.create", &json!({"collection": c, "name": "border/top", "type": "number", "values": {"Thin": 1, "Thick": 6}})).unwrap();
    s.execute("variable.bind", &json!({"ids": [r], "field": "strokeTopWeight", "variable": "border/top"})).unwrap();
    s.execute("vector.edit.begin", &json!({"id": r})).unwrap();
    s.execute("variable.setMode", &json!({"ids": [f], "collection": c, "mode": "Thick"})).unwrap();
    let n = s.doc().unwrap().node(r).unwrap();
    assert_eq!((n.stroke.sides, n.stroke.weight), (None, 2.0), "a mode change sets no side the vector can't draw");
}
