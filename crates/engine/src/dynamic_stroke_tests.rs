//! Dynamic strokes through the session: `node.set` turns the wobble on and off, the canvas draws
//! it away from the path, exports outline it as the canvas draws it, and a saved file reopens with it.

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use figcraft_doc::NodeId;

fn id(v: Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

/// The alpha of the page's layers at page point (`x`, `y`), rendered at 1x.
fn alpha(s: &Session, x: f64, y: f64) -> u8 {
    let doc = s.doc().unwrap();
    let view = figcraft_render::View { origin: (x - 1.0, y - 1.0), scale: 1.0, width: 3, height: 3 };
    let mut pix = figcraft_render::Pixmap::new(3, 3).unwrap();
    figcraft_render::render_nodes_into(doc, &doc.node(s.page().unwrap()).unwrap().children, &view, &mut pix);
    pix.data()[(3 + 1) * 4 + 3]
}

/// The points along the line the stroke leaves uncovered.
fn gaps(s: &Session) -> usize {
    (0..200).step_by(4).filter(|x| alpha(s, f64::from(*x) + 2.0, 0.0) == 0).count()
}

#[test]
fn a_dynamic_stroke_wobbles_off_its_path_and_survives_a_reopen() {
    let mut s = Session::new();
    let v = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 0, "y": 0})).unwrap());
    s.execute("node.set", &json!({"id": v, "props": {"strokes": ["#000000"], "strokeWeight": 2, "strokeAlign": "center"}})).unwrap();
    assert_eq!(gaps(&s), 0, "a plain stroke covers its path");
    assert!(s.execute("node.set", &json!({"id": v, "props": {"dynamicStroke": 3}})).is_err());
    s.execute("node.set", &json!({"id": v, "props": {"dynamicStroke": {"frequency": 5, "wiggle": 8}}})).unwrap();
    let wobbly = gaps(&s);
    assert!(wobbly > 0, "the wobble leaves the path");
    let d = s.execute("node.get", &json!({"id": v})).unwrap()["dynamicStroke"].clone();
    assert_eq!((d["frequency"].as_f64(), d["wiggle"].as_f64()), (Some(5.0), Some(8.0)), "{d}");

    // Exports outline the wobble instead of writing a straight stroke.
    let doc = s.doc().unwrap();
    let svg = figcraft_svg::export_svg(doc, &[v], &figcraft_svg::SvgOptions::default()).unwrap();
    assert!(svg.contains("<path") && !svg.contains("stroke-width"), "{svg}");
    assert!(figcraft_pdf::export_nodes_pdf(doc, &[v]).is_ok());

    // A saved file reopens wobbling the same.
    let bytes = figcraft_format::save_bytes(doc, None).unwrap();
    let (reopened, _) = figcraft_format::load_bytes(&bytes).unwrap();
    assert_eq!(reopened.node(v).unwrap().stroke.dynamic, doc.node(v).unwrap().stroke.dynamic);
    let again = Session::with_document(reopened);
    assert_eq!(gaps(&again), wobbly, "the reopened file draws the same wobble");

    s.execute("node.set", &json!({"id": v, "props": {"dynamicStroke": null}})).unwrap();
    assert_eq!(gaps(&s), 0, "off: the stroke follows its path again");
}

#[test]
fn a_dynamic_line_is_picked_where_its_wobble_draws_it() {
    let mut s = Session::new();
    let line = id(s.execute("shape.line", &json!({"x": 0, "y": 100, "width": 200})).unwrap());
    s.execute(
        "node.set",
        &json!({"id": line, "props": {"strokes": ["#000000"], "strokeWeight": 2, "dynamicStroke": {"frequency": 5, "wiggle": 20}}}),
    )
    .unwrap();
    // A point the stroke paints well away from the straight line (past its weight and the tolerance).
    let far = (0..200)
        .flat_map(|x| (8..22).flat_map(move |dy| [(x, 100 + dy), (x, 100 - dy)]))
        .find(|(x, y)| alpha(&s, f64::from(*x), f64::from(*y)) > 200)
        .expect("the wobble strays from the line");
    let doc = s.doc().unwrap();
    let at = figcraft_geom::kurbo::Point::new(f64::from(far.0), f64::from(far.1));
    assert_eq!(figcraft_doc::geometry::hit_leaf(doc, s.page().unwrap(), at, 1.0, None), Some(line), "picked at {far:?}");
}
