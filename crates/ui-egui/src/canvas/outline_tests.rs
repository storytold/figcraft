//! A layer's hover and selection outline follows its geometry (#1506): a rectangle or frame with
//! rounded corners is outlined along each corner's radius and its smoothing, whatever the stroke's
//! alignment; one with square corners keeps its box. A 3D transform effect projects the outline
//! with the shape it is drawn with, while the transform box stays the flat 2D box.

use figcraft_doc::{Document, NodeId, geometry::shape_path};
use figcraft_engine::Session;
use figcraft_engine::tools::selection_box;
use figcraft_geom::kurbo::{BezPath, PathEl, Shape};
use figcraft_geom::points_bounds;
use serde_json::{Value, json};

use super::outline::outline_path;

fn layer(s: &mut Session, kind: &str, props: Value) -> NodeId {
    let v = s.execute("node.create", &json!({"type": kind, "x": 10, "y": 20, "width": 465, "height": 254})).unwrap();
    let id = NodeId(v["id"].as_u64().unwrap());
    s.execute("node.set", &json!({"id": id, "props": props})).unwrap();
    id
}

fn path_of(doc: &Document, id: NodeId) -> Option<BezPath> {
    outline_path(doc, doc.node(id).unwrap())
}

#[test]
fn rounded_corners_are_outlined_along_the_geometry_for_every_stroke_alignment() {
    let mut s = Session::new();
    for align in ["inside", "center", "outside"] {
        let props = json!({"stroke": "#000000", "strokeWeight": 12, "strokeAlign": align, "cornerSmoothing": 0.6,
            "topLeftRadius": 0, "topRightRadius": 60, "bottomRightRadius": 20, "bottomLeftRadius": 43});
        for kind in ["rectangle", "frame"] {
            let id = layer(&mut s, kind, props.clone());
            let doc = s.doc().unwrap();
            let n = doc.node(id).unwrap();
            let p = path_of(doc, id).unwrap_or_else(|| panic!("{kind}, {align}: a rounded outline"));
            assert_eq!(Some(&p), shape_path(n).as_ref(), "{kind}, {align}: the layer's own geometry");
            // The geometry's box, not grown or shrunk by the stroke.
            let b = p.bounding_box();
            assert!([b.x0, b.y0, b.x1 - 465.0, b.y1 - 254.0].iter().all(|d| d.abs() < 1e-6), "{kind}, {align}: {b:?}");
            assert!(p.elements().iter().any(|e| matches!(e, PathEl::CurveTo(..))), "{kind}, {align}: curved corners");
        }
    }
}

#[test]
fn square_corners_keep_the_box() {
    let mut s = Session::new();
    let id = layer(&mut s, "rectangle", json!({"stroke": "#000000", "strokeWeight": 4, "strokeAlign": "outside"}));
    assert!(path_of(s.doc().unwrap(), id).is_none());
}

/// How far, in screen points, layer `id`'s outline strays from its path: the largest distance from
/// the middle of one of its straight pieces to the path.
fn largest_stray(u: &crate::layers_drag_tests::Ui, id: NodeId) -> f64 {
    use figcraft_geom::kurbo::ParamCurveNearest;
    let doc = u.app.session.doc().unwrap().clone();
    let path = path_of(&doc, id).unwrap();
    let to_local = doc.world_render_transform(id).inverse();
    let zoom = u.app.session.ds().unwrap().view.zoom;
    let mut largest: f64 = 0.0;
    for shape in super::outline::outline_shapes(&u.app, &doc, id, egui::Stroke::new(1.0, egui::Color32::WHITE)) {
        let egui::Shape::Path(line) = shape else { panic!("a polyline outline") };
        for piece in line.points.windows(2) {
            let middle = to_local * u.app.to_page(piece[0] + (piece[1] - piece[0]) * 0.5);
            let d = path.segments().map(|seg| seg.nearest(middle, 1e-9).distance_sq).fold(f64::MAX, f64::min).sqrt();
            largest = largest.max(d * zoom);
        }
    }
    largest
}

/// The outline is flattened to 0.02 pt on screen at any zoom, so its straight pieces don't show:
/// each stays well within 0.1 pt of the curve (0.5 pt left straight pieces visible on an ellipse).
#[test]
fn a_selected_ellipses_outline_stays_on_the_curve_at_any_zoom() {
    let mut s = Session::new();
    let ellipse =
        NodeId(s.execute("node.create", &json!({"type": "ellipse", "x": 0, "y": 0, "width": 65, "height": 50})).unwrap()["id"].as_u64().unwrap());
    let mut u = crate::layers_drag_tests::Ui::new(s);
    for zoom in [1.0, 3.5, 16.0] {
        u.app.session.execute("view.set", &json!({"zoom": zoom, "cx": 30, "cy": 25})).unwrap();
        u.frame(vec![]);
        let stray = largest_stray(&u, ellipse);
        assert!(stray < 0.1, "at {zoom}x the outline strays {stray:.3} pt from the curve");
    }
}

/// A vector of `rows` closed bands, each `waves` cubic waves 10 pt wide along its top.
fn waves(rows: usize, waves: usize) -> String {
    let mut d = String::new();
    for r in 0..rows {
        let y = r as f64 * 10.0;
        d += &format!("M0 {y} ");
        for k in 0..waves {
            let x = k as f64 * 10.0;
            d += &format!("C{} {} {} {} {} {y} ", x + 3.3, y - 8.0, x + 6.6, y + 8.0, x + 10.0);
        }
        d += &format!("L{} {} L0 {} Z ", waves as f64 * 10.0, y + 6.0, y + 6.0);
    }
    d
}

/// Heavy vectors are flattened coarser, so hovering, panning and zooming them stays as cheap as
/// before: a vector of 5,000 curves keeps the points 0.5 pt gave it (0.02 pt gives about five times
/// as many), and one of 200 still bends as smoothly as an ellipse.
#[test]
fn a_heavy_vectors_outline_keeps_the_points_it_had() {
    use super::outline::{SMOOTH_CURVES, outline_shapes, outline_tolerance};
    let mut s = Session::new();
    let vector = |s: &mut Session, d: String| {
        NodeId(s.execute("node.create", &json!({"type": "vector", "path": d, "closed": true, "x": 0, "y": 0})).unwrap()["id"].as_u64().unwrap())
    };
    let heavy = vector(&mut s, waves(50, 100));
    let light = vector(&mut s, waves(2, SMOOTH_CURVES / 2));
    let u = crate::layers_drag_tests::Ui::new(s);
    let doc = u.app.session.doc().unwrap().clone();
    let points = |id: NodeId| -> usize {
        outline_shapes(&u.app, &doc, id, egui::Stroke::new(1.0, egui::Color32::WHITE))
            .iter()
            .map(|shape| if let egui::Shape::Path(line) = shape { line.points.len() } else { 0 })
            .sum()
    };
    let zoom = u.app.session.ds().unwrap().view.zoom;
    let mut before = 0;
    figcraft_geom::kurbo::flatten(path_of(&doc, heavy).unwrap().iter(), 0.5 / zoom, |_| before += 1);
    assert!(points(heavy) <= before, "{} points, {before} at 0.5 pt", points(heavy));
    assert_eq!(outline_tolerance(SMOOTH_CURVES), 0.02);
    assert!(largest_stray(&u, light) < 0.1, "{SMOOTH_CURVES} curves bend smoothly");
}

/// A 300 × 300 `kind` shape at the origin with a visible 3D transform `rotation`.
fn shape_with_3d(s: &mut Session, kind: &str, rotation: [f64; 3]) -> NodeId {
    let v = s.execute("node.create", &json!({"type": kind, "x": 0, "y": 0, "width": 300, "height": 300})).unwrap();
    let id = NodeId(v["id"].as_u64().unwrap());
    s.execute("effect.add", &json!({"ids": [id], "type": "transform3D"})).unwrap();
    let effect = json!({"type": "transform3D", "rotation": rotation, "depth": 0, "origin": [50, 50], "backface": true});
    s.execute("effect.set", &json!({"ids": [id], "index": 0, "effect": effect})).unwrap();
    id
}

fn square_with_3d(s: &mut Session, rotation: [f64; 3]) -> NodeId {
    shape_with_3d(s, "rectangle", rotation)
}

/// The page-space bounds of layer `id`'s solid outline, as the canvas draws it.
fn outline_bounds(u: &crate::layers_drag_tests::Ui, id: NodeId) -> figcraft_geom::Rect {
    let doc = u.app.session.doc().unwrap();
    let points =
        super::outline::outline_shapes(&u.app, doc, id, egui::Stroke::new(1.0, egui::Color32::WHITE)).into_iter().flat_map(|shape| match shape {
            egui::Shape::Path(p) => p.points.into_iter().map(|p| u.app.to_page(p)).collect::<Vec<_>>(),
            _ => Vec::new(),
        });
    points_bounds(points).expect("the layer has an outline")
}

fn assert_box_close(actual: figcraft_geom::Rect, expected: figcraft_geom::Rect, what: &str) {
    let off = [actual.x0 - expected.x0, actual.y0 - expected.y0, actual.x1 - expected.x1, actual.y1 - expected.y1];
    assert!(off.iter().all(|d| d.abs() < 0.01), "{what}: {actual:?} is not {expected:?}");
}

/// X = 45° foreshortens the solid outline about the centre. The transform box keeps the flat
/// 300 × 300 bounds, so the dashed bound, the handles and the size badge stay where they were.
#[test]
fn an_x_tilt_shortens_the_solid_outline_but_not_the_transform_box() {
    let mut s = Session::new();
    let id = square_with_3d(&mut s, [45.0, 0.0, 0.0]);
    let u = crate::layers_drag_tests::Ui::new(s);
    let flat = u.app.session.doc().unwrap().world_bounds(id).unwrap();
    let outline = outline_bounds(&u, id);
    assert!(outline.height() < flat.height() * 0.8, "the tilt shortens the outline: {outline:?} against {flat:?}");
    assert!((outline.width() - flat.width()).abs() < 0.01, "the tilt keeps the width: {outline:?} against {flat:?}");
    assert!((outline.center().y - flat.center().y).abs() < 0.01, "the tilt is about the centre: {outline:?} against {flat:?}");

    let frame = points_bounds(selection_box(u.app.session.doc().unwrap(), &[id]).unwrap()).unwrap();
    assert_box_close(frame, flat, "the transform box stays the 2D box");
    assert!(frame.height() > outline.height(), "the outline is shorter than its transform box");
}

/// Z = 45° turns the box into a diamond: its corners reach past the 2D box, and the solid outline
/// goes with them while the transform box stays axis-aligned.
#[test]
fn a_z_rotation_puts_a_solid_outline_corner_outside_the_2d_box() {
    let mut s = Session::new();
    let id = square_with_3d(&mut s, [0.0, 0.0, 45.0]);
    let u = crate::layers_drag_tests::Ui::new(s);
    let flat = u.app.session.doc().unwrap().world_bounds(id).unwrap();
    let outline = outline_bounds(&u, id);
    assert!(outline.x1 > flat.x1 + 1.0, "the diamond's right corner is outside the 2D box: {outline:?} against {flat:?}");
    assert!(outline.x0 < flat.x0 - 1.0, "the diamond's left corner is outside the 2D box: {outline:?} against {flat:?}");
    assert!(outline.y1 > flat.y1 + 1.0, "the diamond's bottom corner is outside the 2D box: {outline:?} against {flat:?}");
    assert!(outline.y0 < flat.y0 - 1.0, "the diamond's top corner is outside the 2D box: {outline:?} against {flat:?}");

    let frame = points_bounds(selection_box(u.app.session.doc().unwrap(), &[id]).unwrap()).unwrap();
    assert_box_close(frame, flat, "the transform box stays the 2D box");
    assert!(outline.x1 > frame.x1, "the outline corner is outside the transform box");
}

/// A shaped layer's outline is flattened from its own path, not its box: an ellipse's curve is
/// projected too, so an X tilt shortens it as it shortens a rectangle's box.
#[test]
fn a_shaped_outline_follows_a_3d_tilt() {
    let mut s = Session::new();
    let id = shape_with_3d(&mut s, "ellipse", [45.0, 0.0, 0.0]);
    let u = crate::layers_drag_tests::Ui::new(s);
    let flat = u.app.session.doc().unwrap().world_bounds(id).unwrap();
    let outline = outline_bounds(&u, id);
    assert!(outline.height() < flat.height() * 0.8, "the tilt shortens the ellipse's outline: {outline:?} against {flat:?}");
    assert!((outline.width() - flat.width()).abs() < 0.1, "the tilt keeps the width: {outline:?} against {flat:?}");
    assert!((outline.center().y - flat.center().y).abs() < 0.1, "the tilt is about the centre: {outline:?} against {flat:?}");
}

/// A plain layer keeps its box outline, and a default (identity) 3D effect leaves the outline and
/// the transform box where they were.
#[test]
fn a_plain_layer_keeps_the_box_outline() {
    let mut u = crate::layers_drag_tests::Ui::new(Session::new());
    let id = NodeId(u.app.session.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 300, "height": 300})).unwrap()["id"].as_u64().unwrap());
    let flat = u.app.session.doc().unwrap().world_bounds(id).unwrap();
    let before = outline_bounds(&u, id);
    assert_box_close(before, flat, "a plain layer's outline is its box");

    u.app.session.execute("effect.add", &json!({"ids": [id], "type": "transform3D"})).unwrap();
    let identity = outline_bounds(&u, id);
    assert_box_close(identity, before, "a default 3D effect changes nothing");
    let frame = points_bounds(selection_box(u.app.session.doc().unwrap(), &[id]).unwrap()).unwrap();
    assert_box_close(frame, flat, "the transform box is unchanged");
}
