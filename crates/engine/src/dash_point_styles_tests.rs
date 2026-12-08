//! A dashed stroke takes its points' own caps and joins, as a solid one does: on the canvas, in PNG,
//! SVG and PDF exports and through Outline stroke. Where a dash runs through a point with a join of
//! its own, or ends a line at a point with a cap of its own, it is drawn as the solid stroke is.

use figcraft_doc::{ExportFormat, NodeId, NodeKind};
use figcraft_geom::{Affine, BezPath, Point, Rect, Shape};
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

/// The areas a PDF fills black, in its page space turned y-down: its content streams read for
/// paths, the transforms they are drawn under and the fill colour.
fn pdf_black(pdf: &[u8]) -> BezPath {
    use std::io::Read;
    let find = |h: &[u8], n: &[u8]| h.windows(n.len()).position(|w| w == n);
    let mut content = String::new();
    let mut i = 0;
    while let Some(off) = pdf.get(i..).and_then(|h| find(h, b"stream")) {
        let mut start = i + off + 6;
        start += usize::from(pdf.get(start) == Some(&b'\r'));
        start += usize::from(pdf.get(start) == Some(&b'\n'));
        let Some(end) = pdf.get(start..).and_then(|h| find(h, b"endstream")) else { break };
        let mut buf = Vec::new();
        if flate2::read::ZlibDecoder::new(&pdf[start..start + end]).read_to_end(&mut buf).is_ok() {
            content.push_str(&String::from_utf8_lossy(&buf));
            content.push('\n');
        }
        i = start + end + 9;
    }
    let (mut out, mut cur) = (BezPath::new(), BezPath::new());
    let (mut ctm, mut black, mut saved) = (Affine::IDENTITY, false, Vec::new());
    let mut n: Vec<f64> = Vec::new();
    for tok in content.split_whitespace() {
        if let Ok(v) = tok.parse::<f64>() {
            n.push(v);
            continue;
        }
        let p = |k: usize| Point::new(n[n.len() - k], n[n.len() - k + 1]);
        match tok {
            "q" => saved.push((ctm, black)),
            "Q" => (ctm, black) = saved.pop().unwrap_or((ctm, black)),
            "cm" if n.len() >= 6 => {
                ctm *= Affine::new([n[n.len() - 6], n[n.len() - 5], n[n.len() - 4], n[n.len() - 3], n[n.len() - 2], n[n.len() - 1]])
            }
            "m" if n.len() >= 2 => cur.move_to(p(2)),
            "l" if n.len() >= 2 => cur.line_to(p(2)),
            "c" if n.len() >= 6 => cur.curve_to(p(6), p(4), p(2)),
            "v" if n.len() >= 4 => {
                let from = cur.elements().last().and_then(|e| e.end_point()).unwrap_or(p(4));
                cur.curve_to(from, p(4), p(2));
            }
            "y" if n.len() >= 4 => cur.curve_to(p(4), p(2), p(2)),
            "h" => cur.close_path(),
            "re" if n.len() >= 4 => {
                let (o, w, h) = (p(4), n[n.len() - 2], n[n.len() - 1]);
                cur.extend(figcraft_geom::kurbo::Shape::path_elements(&Rect::new(o.x, o.y, o.x + w, o.y + h), 0.1));
            }
            "rg" | "g" | "sc" | "scn" => black = !n.is_empty() && n.iter().all(|v| *v == 0.0),
            "k" => black = n == [0.0, 0.0, 0.0, 1.0],
            "f" | "f*" | "F" | "b" | "b*" | "B" | "B*" | "n" | "S" | "s" => {
                if black && !matches!(tok, "n" | "S" | "s") {
                    out.extend((Affine::FLIP_Y * ctm * std::mem::take(&mut cur)).elements().iter().copied());
                }
                cur = BezPath::new();
            }
            _ => {}
        }
        n.clear();
    }
    out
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

    // PDF: the black outlines it fills, put in the canvas's frame, match the solid stroke's there.
    let (d, so) = (pdf_black(&export(dashed, ExportFormat::Pdf)), pdf_black(&export(solid, ExportFormat::Pdf)));
    let canvas = canvas_stroke(&s, solid).bounding_box();
    let (bp, bd) = (so.bounding_box(), d.bounding_box());
    assert!(bp.width() > 0.0 && (bd.x0 - bp.x0).abs() < 1e-3 && (bd.y0 - bp.y0).abs() < 1e-3, "PDF outlines: {bd:?} vs {bp:?}");
    let to_canvas = Affine::translate((canvas.x0, canvas.y0)) * Affine::scale(canvas.width() / bp.width()) * Affine::translate((-bp.x0, -bp.y0));
    let (d, so) = (to_canvas * d, to_canvas * so);
    for (r, what) in regions(canvas) {
        assert_eq!(differs(&d, &so, r), None, "PDF, {what}");
    }
    assert!(d.winding(Point::new(50.0, -3.0)) != 0 && d.winding(Point::new(53.5, -4.0)) == 0, "PDF: the tip is round");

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
