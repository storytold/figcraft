//! Repeat on a group: its layers draw again around a circle or along a line, in PNG and SVG as on
//! the canvas, through a save and reopen; Apply makes the copies real layers in one undo step.

use figcraft_doc::{Document, NodeId};
use figcraft_engine::Session;
use figcraft_render::render_node;
use serde_json::{Value, json};

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap()
}

fn id(v: &Value) -> NodeId {
    NodeId(v.as_u64().unwrap())
}

/// A group holding one red petal and one blue dot, with `repeat`.
fn repeated(repeat: Value) -> (Session, NodeId) {
    let mut s = Session::new();
    let petal = id(&run(&mut s, "shape.ellipse", json!({"x": 90, "y": 20, "width": 20, "height": 40, "props": {"fill": "#FF0000"}}))["id"]);
    let dot = id(&run(&mut s, "shape.rectangle", json!({"x": 95, "y": 10, "width": 10, "height": 10, "props": {"fill": "#0000FF"}}))["id"]);
    let g = id(&run(&mut s, "object.group", json!({"ids": [petal, dot]}))["id"]);
    run(&mut s, "node.set", json!({"ids": [g], "props": {"repeat": repeat}}));
    (s, g)
}

/// The group exported to PNG: its size and pixels.
fn png(doc: &Document, g: NodeId) -> (u32, u32, Vec<u8>) {
    let p = render_node(doc, g, 1.0).unwrap();
    (p.width(), p.height(), p.data().to_vec())
}

/// How many channels of `a` and `b` (the same size) differ by more than anti-aliasing does.
fn changed(a: &[u8], b: &[u8]) -> usize {
    a.iter().zip(b).filter(|(x, y)| x.abs_diff(**y) > 8).count()
}

fn svg(doc: &Document, g: NodeId) -> String {
    figcraft_svg::export_svg(doc, &[g], &Default::default()).unwrap()
}

#[test]
fn a_repeat_draws_copies_and_apply_makes_them_real_in_one_undo_step() {
    for repeat in [
        json!({"kind": "radial", "count": 8, "offset": 60}),
        json!({"kind": "horizontal", "count": 4, "offset": 6}),
        json!({"kind": "vertical", "count": 3, "offset": -4}),
    ] {
        let (mut s, g) = repeated(repeat.clone());
        let doc = s.doc().unwrap().clone();
        let count = repeat["count"].as_u64().unwrap() as usize;
        let own = doc.node(g).unwrap().clone();
        let (w, h, drawn) = png(&doc, g);
        assert!(f64::from(w) * f64::from(h) > own.width * own.height * 2.0, "{repeat}: the export takes in the copies");

        // Through a save and reopen.
        let (back, _) = figcraft_format::load_bytes(&figcraft_format::save_bytes(&doc, None).unwrap()).unwrap();
        assert_eq!(back.node(g).unwrap().repeat, own.repeat, "{repeat}");
        assert_eq!(png(&back, g), (w, h, drawn.clone()), "{repeat}: the reopened file draws the same");

        let depth = s.undo_depth();
        run(&mut s, "object.applyRepeat", json!({"ids": [g]}));
        assert_eq!(s.undo_depth(), (depth.0 + 1, 0), "{repeat}: one undo step");
        let applied = s.doc().unwrap();
        let n = applied.node(g).unwrap();
        assert_eq!((n.children.len(), &n.repeat), (2 * count, &None), "{repeat}: real copies in place of the repeat");
        let (aw, ah, after) = png(applied, g);
        assert_eq!((aw, ah), (w, h), "{repeat}: the export frames the copies alike");
        assert!(changed(&after, &drawn) * 1000 < drawn.len(), "{repeat}: the copies draw where the repeat drew them");
        // The SVG draws as many shapes either way.
        let shapes = |svg: &str| svg.matches("<path").count() + svg.matches("<ellipse").count() + svg.matches("<rect").count();
        assert_eq!(shapes(&svg(&doc, g)), shapes(&svg(applied, g)), "{repeat}: the SVG draws every copy");
        assert!(shapes(&svg(&doc, g)) >= 2 * count, "{repeat}");

        run(&mut s, "edit.undo", json!({}));
        let undone = s.doc().unwrap().node(g).unwrap();
        assert_eq!((undone.children.len(), &undone.repeat), (2, &own.repeat), "{repeat}");
    }
}

#[test]
fn only_groups_take_a_repeat_and_bad_values_are_refused() {
    let (mut s, g) = repeated(json!(null));
    let petal = s.doc().unwrap().node(g).unwrap().children[0];
    let set = |s: &mut Session, ids: &[NodeId], r: Value| s.execute("node.set", &json!({"ids": ids, "props": {"repeat": r}}));
    assert!(set(&mut s, &[petal], json!({"count": 3})).is_err(), "a shape");
    assert!(set(&mut s, &[g], json!({"count": 0})).is_err());
    assert!(set(&mut s, &[g], json!({"count": 1001})).is_err());
    assert!(set(&mut s, &[g], json!({"kind": "spiral", "count": 3})).is_err());
    assert!(s.execute("object.applyRepeat", &json!({"ids": [g]})).is_err(), "nothing to apply");
    assert!(set(&mut s, &[g], json!({"count": 3})).is_ok());
    assert!(set(&mut s, &[g], json!(null)).is_ok());
    assert_eq!(s.doc().unwrap().node(g).unwrap().repeat, None);
}
