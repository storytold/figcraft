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

/// The canvas's alpha over `w` by `h` page units from `origin`, at 1x.
fn canvas(doc: &figcraft_doc::Document, ids: &[NodeId], origin: (f64, f64), w: u32, h: u32) -> Vec<u8> {
    let view = figcraft_render::View { origin, scale: 1.0, width: w, height: h };
    let mut pix = figcraft_render::Pixmap::new(w, h).unwrap();
    figcraft_render::render_nodes_into(doc, ids, &view, &mut pix);
    pix.data().chunks(4).map(|p| p[3]).collect()
}

/// Pixels whose alpha differs by more than antialiasing does, and the pixels either one inks.
fn differ(a: &[u8], b: &[u8]) -> (usize, usize) {
    let differ = a.iter().zip(b).filter(|(x, y)| x.abs_diff(**y) > 96).count();
    (differ, a.iter().zip(b).filter(|(x, y)| **x > 0 || **y > 0).count())
}

/// A closed shape with a wobbling stroke, its paint well past its box.
fn wobbly_shape() -> (Session, NodeId) {
    let mut s = Session::new();
    let r = id(s.execute("shape.ellipse", &json!({"x": 10, "y": 20, "width": 120, "height": 60})).unwrap());
    s.execute(
        "node.set",
        &json!({"id": r, "props": {"fills": [], "strokes": ["#000000"], "strokeWeight": 3, "strokeAlign": "center", "dynamicStroke": {"frequency": 8, "wiggle": 6}}}),
    )
    .unwrap();
    (s, r)
}

#[test]
fn png_export_draws_a_dynamic_stroke_as_the_canvas_does() {
    let (s, r) = wobbly_shape();
    let doc = s.doc().unwrap();
    let b = figcraft_render::export_bounds(doc, r).unwrap();
    let png = figcraft_render::render_node(doc, r, 1.0).unwrap();
    let (w, h) = (png.width(), png.height());
    // The canvas over a margin around the export: the export holds all of the wobble.
    let m = 20;
    let wide = canvas(doc, &[r], (b.x0 - f64::from(m), b.y0 - f64::from(m)), w + 2 * m, h + 2 * m);
    let inside: Vec<u8> = (0..h).flat_map(|y| (0..w).map(move |x| ((y + m) * (w + 2 * m) + x + m) as usize)).map(|i| wide[i]).collect();
    let exported: Vec<u8> = png.data().chunks(4).map(|p| p[3]).collect();
    let (differ, inked) = differ(&exported, &inside);
    assert!(inked > 500 && differ * 100 < inked, "{differ} of {inked} pixels differ");
    let outside = wide.iter().filter(|a| **a > 0).count() - inside.iter().filter(|a| **a > 0).count();
    assert_eq!(outside, 0, "the canvas draws past the exported image");
}

#[test]
fn svg_export_outlines_a_dynamic_stroke_as_the_canvas_draws_it() {
    let (s, r) = wobbly_shape();
    let doc = s.doc().unwrap();
    let svg = figcraft_svg::export_svg(doc, &[r], &figcraft_svg::SvgOptions::default()).unwrap();
    let d = svg.split(" d=\"").nth(1).and_then(|p| p.split('"').next()).unwrap();
    let written = figcraft_geom::BezPath::from_svg(d).unwrap();
    let (drawn, _) = figcraft_render::stroke_fill(doc, doc.node(r).unwrap()).unwrap();
    assert_eq!(written.elements().len(), drawn.elements().len(), "{svg}");
    let (wb, db) = (figcraft_geom::Shape::bounding_box(&written), figcraft_geom::Shape::bounding_box(&*drawn));
    let near = |a: f64, b: f64| (a - b).abs() < 0.01;
    assert!(near(wb.x0, db.x0) && near(wb.y0, db.y0) && near(wb.x1, db.x1) && near(wb.y1, db.y1), "{wb:?} against {db:?}");
    // The outline strays past the shape's box, as on the canvas.
    assert!(db.width() > 120.0 + 3.0, "{db:?}");
}

#[test]
fn outline_stroke_keeps_a_centred_mixed_style_texts_wobble() {
    use figcraft_doc::{NodeKind, StyleRun, TextAlignV, TextAutoResize, TextData};
    figcraft_text::scan_system_fonts();
    let mut doc = figcraft_doc::Document::new("t");
    let page = doc.first_page().unwrap();
    let mut text = TextData::new("ab");
    text.style.font_size = 24.0;
    let mut style = text.style.clone();
    style.font_size = 40.0;
    text.runs.push(StyleRun { start: 1, end: 2, style });
    text.normalize();
    text.auto_resize = TextAutoResize::None;
    text.align_v = TextAlignV::Middle;
    let t = doc.create(page, NodeKind::Text(text.into()), "Text", 0.0, 0.0, 120.0, 120.0).unwrap();
    let n = doc.get_mut(t).unwrap();
    n.fills.clear();
    n.strokes = vec![figcraft_color::Paint::solid(figcraft_color::Color::BLACK)];
    n.stroke.weight = 2.0;
    n.stroke.dynamic = Some(Box::new(figcraft_doc::DynamicStroke { frequency: 20.0, wiggle: 3.0, smoothing: 0.5 }));
    let (_, dy) = figcraft_text::layout_node(doc.node(t).unwrap()).unwrap();
    assert!(dy > 1.0, "the layout sits lower: {dy}");
    let mut s = Session::with_document(doc);
    let before = canvas(s.doc().unwrap(), &[t], (-20.0, -20.0), 160, 160);
    let out = s.execute("vector.outlineStroke", &json!({"ids": [t]})).unwrap();
    let v = id_of(&out["ids"][0]).unwrap();
    let after = canvas(s.doc().unwrap(), &[v], (-20.0, -20.0), 160, 160);
    let (differ, inked) = differ(&before, &after);
    assert!(inked > 200 && differ * 50 < inked, "{differ} of {inked} pixels differ");
}
