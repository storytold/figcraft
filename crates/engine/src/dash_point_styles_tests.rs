//! A dashed stroke takes its points' own caps and joins, as a solid one does: on the canvas, in PNG,
//! SVG and PDF exports and through Outline stroke. Where a dash runs through a point with a join of
//! its own, or ends a line at a point with a cap of its own, it is drawn as the solid stroke is.

use figcraft_doc::{ExportFormat, NodeId, NodeKind};
use figcraft_geom::{BezPath, Point, Rect, Shape};
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// A V from (0, 100) up to a tip at (50, 0) and down to (100, 100), stroked 10 wide on its centre
/// with a miter; each leg is about 111.8 long, so `40, 10` fits four times with a dash centred on
/// the tip and a half dash at each end. With `styled`, the tip has a round join of its own and the
/// end a square cap.
fn vee(s: &mut Session, dashes: &[f64], styled: bool) -> NodeId {
    let id = id_of(&ex(s, "vector.create", json!({"points": [[0, 100], [50, 0], [100, 100]], "closed": false}))["id"]).unwrap();
    let mut props = json!({"strokes": ["#000000"], "strokeWeight": 10, "strokeAlign": "center", "strokeJoin": "miter"});
    if !dashes.is_empty() {
        props["dashes"] = json!(dashes);
    }
    ex(s, "node.set", json!({"ids": [id], "props": props}));
    if styled {
        ex(s, "vector.edit.begin", json!({"id": id}));
        let (tip, end) = (point_at(s, id, (50.0, 0.0)), point_at(s, id, (100.0, 100.0)));
        ex(s, "vector.edit.strokeJoin", json!({"join": "round", "vertices": [tip]}));
        ex(s, "vector.edit.strokeCap", json!({"cap": "square", "vertices": [end]}));
        ex(s, "vector.edit.end", json!({}));
    }
    id
}

fn point_at(s: &Session, id: NodeId, p: (f64, f64)) -> usize {
    let doc = s.doc().unwrap();
    let w = doc.world_transform(id);
    let NodeKind::Vector { network } = &doc.node(id).unwrap().kind else { panic!("not a vector") };
    network.vertices.iter().position(|v| (w * v.point() - Point::new(p.0, p.1)).hypot() < 1e-6).unwrap()
}

/// `id`'s painted stroke on the page, as the canvas and PNG and PDF exports draw it.
fn canvas_stroke(s: &Session, id: NodeId) -> BezPath {
    let doc = s.doc().unwrap();
    let (area, _) = figcraft_render::draw::stroke_fill(doc, doc.node(id).unwrap()).unwrap();
    doc.world_transform(id) * (*area).clone()
}

/// Where `a` and `b` cover different points of `r` (non-zero), if anywhere.
fn differs(a: &BezPath, b: &BezPath, r: Rect) -> Option<Point> {
    let step = 0.37;
    let mut y = r.y0;
    while y <= r.y1 {
        let mut x = r.x0;
        while x <= r.x1 {
            let p = Point::new(x, y);
            if (a.winding(p) != 0) != (b.winding(p) != 0) {
                return Some(p);
            }
            x += step;
        }
        y += step;
    }
    None
}

/// Around the tip (in the dash through it) and around the end (in the last dash), in a frame where
/// the V's stroke has bounds `b`.
fn regions(b: Rect) -> [(Rect, &'static str); 2] {
    [(Rect::new(b.x0 + 40.0, b.y0, b.x0 + 70.0, b.y0 + 18.0), "the tip"), (Rect::new(b.x1 - 20.0, b.y1 - 20.0, b.x1, b.y1), "the end")]
}

#[test]
fn a_dashed_stroke_draws_point_joins_and_caps_as_the_solid_one_does_on_the_canvas() {
    let mut s = Session::new();
    let dashed = vee(&mut s, &[40.0, 10.0], true);
    let solid = vee(&mut s, &[], true);
    let layer = vee(&mut s, &[40.0, 10.0], false);
    let (d, so, l) = (canvas_stroke(&s, dashed), canvas_stroke(&s, solid), canvas_stroke(&s, layer));
    // The round join reaches half the weight above the tip, the square cap past the end.
    let (bd, bs) = (d.bounding_box(), so.bounding_box());
    assert!((bd.y0 + 5.0).abs() < 0.2 && (bd.y1 - bs.y1).abs() < 1e-6 && (bd.x1 - bs.x1).abs() < 1e-6, "{bd:?} vs {bs:?}");
    for (r, what) in regions(bs) {
        assert_eq!(differs(&d, &so, r), None, "{what}: the dashed stroke is drawn as the solid one");
    }
    // Without the points' styles the tip is mitred and the end butt; the gaps stay gaps.
    assert!(l.winding(Point::new(50.0, -8.0)) != 0 && d.winding(Point::new(50.0, -8.0)) == 0, "the round join replaces the miter");
    let past_end = Point::new(100.0, 100.0) + figcraft_geom::Vec2::new(1.0, 2.0).normalize() * 3.0;
    assert!(l.winding(past_end) == 0 && d.winding(past_end) != 0, "the square cap is drawn at the end");
    // Dashes are centred every 55.9 along the V (on the tip and the middle of each leg), gaps between.
    let gap = Point::new(50.0, 0.0).lerp(Point::new(100.0, 100.0), 0.25);
    assert!(d.winding(gap) == 0 && l.winding(gap) == 0, "the dashes are where they were");
    // Elsewhere the dashes are the layer's.
    let (bl, mid) = (l.bounding_box(), Rect::new(-10.0, 30.0, 40.0, 110.0));
    assert_eq!(differs(&d, &l, mid), None, "the unset start and the dashes between draw as before: {bl:?}");
}

#[test]
fn exports_and_outline_stroke_draw_them_too() {
    let mut s = Session::new();
    let dashed = vee(&mut s, &[40.0, 10.0], true);
    let solid = vee(&mut s, &[], true);
    let doc = s.doc().unwrap().clone();
    let export = |id: NodeId, f: ExportFormat| crate::cmd::file::export_bytes(&doc, &[id], f, 1.0).unwrap();

    // SVG: an outline (one stroke join can't be written for the whole path), matching the solid one.
    let svg_path = |id: NodeId| {
        let svg = String::from_utf8(export(id, ExportFormat::Svg)).unwrap();
        assert!(!svg.contains("stroke-width"), "the stroke is written as an outline: {svg}");
        let el = svg.split("<path").find(|e| e.contains("#000000")).unwrap_or_else(|| panic!("{svg}"));
        BezPath::from_svg(el.split("d=\"").nth(1).and_then(|d| d.split('"').next()).unwrap()).unwrap()
    };
    let (d, so) = (svg_path(dashed), svg_path(solid));
    for (r, what) in regions(so.bounding_box()) {
        assert_eq!(differs(&d, &so, r), None, "SVG, {what}");
    }

    // PNG: the same pixels around the tip and the end.
    let (pd, ps) = (image::load_from_memory(&export(dashed, ExportFormat::Png)).unwrap().to_rgba8(), {
        image::load_from_memory(&export(solid, ExportFormat::Png)).unwrap().to_rgba8()
    });
    assert_eq!(pd.dimensions(), ps.dimensions());
    let (w, h) = pd.dimensions();
    let tip = (40..w.min(70)).flat_map(|x| (0..20).map(move |y| (x, y)));
    let end = (w - 18..w).flat_map(|x| (h - 18..h).map(move |y| (x, y)));
    let mut inked = 0;
    for (x, y) in tip.chain(end) {
        let (a, b) = (pd.get_pixel(x, y).0, ps.get_pixel(x, y).0);
        assert!(a.iter().zip(b).all(|(p, q)| p.abs_diff(q) <= 2), "PNG pixel ({x}, {y}): {a:?} vs {b:?}");
        inked += usize::from(a[3] > 128);
    }
    assert!(inked > 100, "the regions compared are drawn ({inked} pixels)");

    // PDF draws the stroke the canvas does.
    assert!(export(dashed, ExportFormat::Pdf).starts_with(b"%PDF"));

    // Outline stroke: the outlined shape matches the solid stroke's outline there.
    let outline = |s: &mut Session, id: NodeId| {
        let r = ex(s, "vector.outlineStroke", json!({"ids": [id]}));
        let v = id_of(&r["ids"][0]).unwrap();
        let doc = s.doc().unwrap();
        let NodeKind::Vector { network } = &doc.node(v).unwrap().kind else { panic!("not a vector") };
        doc.world_transform(v) * network.fill_path()
    };
    let (d, so) = (outline(&mut s, dashed), outline(&mut s, solid));
    for (r, what) in regions(so.bounding_box()) {
        assert_eq!(differs(&d, &so, r), None, "Outline stroke, {what}");
    }
}
