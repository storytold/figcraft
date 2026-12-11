//! Live boolean editing: selecting operands on the canvas, results that follow an operand during a
//! drag or a point edit (one undo step each), per-operand operations from the boolean commands
//! and `node.set`, the operands outlined on the canvas, flatten, inspect and junk parameters.

use serde_json::{Value, json};

use crate::Session;
use crate::booleans::{distinct_op, operand_op, outlined_operands, shown_op};
use crate::params::id_of;
use crate::tools::{PointerEvent, PointerKind};
use figcraft_doc::{BoolOp, NodeId, NodeKind};
use figcraft_geom::Shape;

pub(crate) fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

pub(crate) fn ev(kind: PointerKind, x: f64, y: f64, cmd: bool) -> PointerEvent {
    PointerEvent { cmd, ..PointerEvent::at(kind, x, y, 1.0) }
}

pub(crate) fn click(s: &mut Session, x: f64, y: f64, cmd: bool) {
    s.pointer(&ev(PointerKind::Down, x, y, cmd)).unwrap();
    s.pointer(&ev(PointerKind::Up, x, y, cmd)).unwrap();
}

/// A layer's filled area (a boolean group's result; none of these have holes).
pub(crate) fn area(s: &Session, id: NodeId) -> f64 {
    let doc = s.doc().unwrap();
    figcraft_render::node_outline(doc, doc.node(id).unwrap()).unwrap().0.area().abs()
}

/// A 100 × 100 square at the origin minus one at (50, 50): (group, bottom, top), nothing
/// selected, snapping off.
fn subtract(s: &mut Session) -> (NodeId, NodeId, NodeId) {
    let a = id_of(&ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 100, "height": 100}))["id"]).unwrap();
    let b = id_of(&ex(s, "shape.rectangle", json!({"x": 50, "y": 50, "width": 100, "height": 100}))["id"]).unwrap();
    let g = id_of(&ex(s, "bool.subtract", json!({"ids": [a, b]}))["id"]).unwrap();
    ex(s, "select.none", json!({}));
    let ds = s.ds_mut().unwrap();
    ds.view.snap_objects = false;
    ds.view.snap_pixel = false;
    (g, a, b)
}

#[test]
fn clicks_select_the_group_and_reach_operands() {
    let mut s = Session::new();
    let (g, a, b) = subtract(&mut s);
    assert!((area(&s, g) - 7500.0).abs() < 1.0);
    click(&mut s, 20.0, 20.0, false);
    assert_eq!(s.selection(), vec![g], "a click selects the group");
    click(&mut s, 20.0, 20.0, true);
    assert_eq!(s.selection(), vec![a], "Cmd-click selects the operand");
    // With an operand selected, a click on another picks it.
    click(&mut s, 120.0, 120.0, false);
    assert_eq!(s.selection(), vec![b]);
    // A double click goes into the group, then into vector edit mode on the operand.
    ex(&mut s, "select.set", json!({"ids": [g]}));
    s.pointer(&ev(PointerKind::DoubleClick, 120.0, 120.0, false)).unwrap();
    assert_eq!(s.selection(), vec![b], "double click: the operand under the pointer");
    s.pointer(&ev(PointerKind::DoubleClick, 120.0, 120.0, false)).unwrap();
    let ve = s.ds().unwrap().vector_edit.clone().expect("vector edit on the operand");
    assert_eq!(ve.id, b);
    assert!(matches!(s.doc().unwrap().node(b).unwrap().kind, NodeKind::Vector { .. }));
    assert_eq!(s.doc().unwrap().node(b).unwrap().parent, Some(g), "still an operand");
    assert!((area(&s, g) - 7500.0).abs() < 1.0, "converting it changes nothing");
    // The canvas outlines every operand of the group while one is edited.
    assert_eq!(outlined_operands(s.doc().unwrap(), &s.selection(), Some(b)), vec![a, b]);
    assert!(outlined_operands(s.doc().unwrap(), &[g], None).is_empty(), "not for the group itself");
}

#[test]
fn moving_an_operand_updates_the_result_during_the_drag() {
    let mut s = Session::new();
    let (g, a, _) = subtract(&mut s);
    ex(&mut s, "select.set", json!({"ids": [a]}));
    s.pointer(&ev(PointerKind::Down, 20.0, 20.0, false)).unwrap();
    s.pointer(&ev(PointerKind::Move, 30.0, 20.0, false)).unwrap();
    s.pointer(&ev(PointerKind::Move, 40.0, 20.0, false)).unwrap();
    // Mid-drag: A spans 20..120, so the cut is 70 × 50.
    assert!((area(&s, g) - 6500.0).abs() < 1.0, "live: {}", area(&s, g));
    s.pointer(&ev(PointerKind::Up, 40.0, 20.0, false)).unwrap();
    let doc = s.doc().unwrap();
    assert!((area(&s, g) - 6500.0).abs() < 1.0, "after: {} {:?} {:?}", area(&s, g), doc.world_bounds(a), doc.node(g).unwrap().children);
    // The group's box follows its operands.
    let gb = s.doc().unwrap().world_bounds(g).unwrap();
    assert!((gb.x0 - 20.0).abs() < 1e-6, "{gb:?}");
    // One undo step for the drag.
    s.undo().unwrap();
    assert!((area(&s, g) - 7500.0).abs() < 1.0);
    assert!((s.doc().unwrap().world_bounds(a).unwrap().x0).abs() < 1e-6);
}

#[test]
fn editing_an_operands_points_updates_the_result_live() {
    let mut s = Session::new();
    let (g, a, _) = subtract(&mut s);
    ex(&mut s, "vector.edit.begin", json!({"id": a}));
    // Drag A's top-left corner 50 to the left: A becomes a 12,500 trapezoid, the cut stays.
    s.pointer(&ev(PointerKind::Down, 0.0, 0.0, false)).unwrap();
    s.pointer(&ev(PointerKind::Move, -25.0, 0.0, false)).unwrap();
    s.pointer(&ev(PointerKind::Move, -50.0, 0.0, false)).unwrap();
    assert!((area(&s, g) - 10000.0).abs() < 1.0, "live: {}", area(&s, g));
    s.pointer(&ev(PointerKind::Up, -50.0, 0.0, false)).unwrap();
    assert!((area(&s, g) - 10000.0).abs() < 1.0);
    s.undo().unwrap();
    assert!((area(&s, g) - 7500.0).abs() < 1.0, "one undo step: {}", area(&s, g));
}

#[test]
fn boolean_commands_set_operand_and_group_operations() {
    let mut s = Session::new();
    let (g, a, b) = subtract(&mut s);
    let c = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 200, "y": 0, "width": 50, "height": 50}))["id"]).unwrap();
    ex(&mut s, "node.reparent", json!({"ids": [c], "parent": g}));
    assert_eq!(s.doc().unwrap().node(c).unwrap().parent, Some(g));
    // Subtracting the top operand removes it; uniting it adds its 2,500.
    assert!((area(&s, g) - 7500.0).abs() < 1.0);
    let r = ex(&mut s, "bool.union", json!({"ids": [c]}));
    assert_eq!(r["operation"], json!("union"));
    assert_eq!(operand_op(s.doc().unwrap(), c), Some(BoolOp::Union));
    assert_eq!(distinct_op(s.doc().unwrap(), c), Some(BoolOp::Union));
    assert!((area(&s, g) - 10000.0).abs() < 1.0, "{}", area(&s, g));
    assert_eq!(s.ds().unwrap().doc.node(g).unwrap().children.len(), 3, "no new group");
    // Undo is one step; the operand follows the group again when set to its operation.
    s.undo().unwrap();
    assert!((area(&s, g) - 7500.0).abs() < 1.0);
    s.redo().unwrap();
    ex(&mut s, "bool.subtract", json!({"ids": [c]}));
    assert_eq!(s.doc().unwrap().node(c).unwrap().bool_op, None);
    // The controls show the selection's operation.
    ex(&mut s, "bool.intersect", json!({"ids": [b]}));
    assert_eq!(shown_op(s.doc().unwrap(), &[b]), Some(BoolOp::Intersect));
    assert_eq!(shown_op(s.doc().unwrap(), &[b, c]), None, "mixed");
    assert_eq!(shown_op(s.doc().unwrap(), &[g]), Some(BoolOp::Subtract));
    // (A ∩ B) − C: the 2,500 overlap.
    assert!((area(&s, g) - 2500.0).abs() < 1.0, "{}", area(&s, g));
    // One boolean group selected: its operation changes and every operand follows it.
    ex(&mut s, "bool.union", json!({"ids": [g]}));
    let doc = s.doc().unwrap();
    assert!(matches!(doc.node(g).unwrap().kind, NodeKind::BooleanOp { op: BoolOp::Union }));
    assert_eq!(doc.node(g).unwrap().name, "Union", "a default name follows the operation");
    assert!([a, b, c].iter().all(|i| doc.node(*i).unwrap().bool_op.is_none()));
    assert!((area(&s, g) - 20000.0).abs() < 1.0, "{}", area(&s, g));
    // Anything else is wrapped in a new group, whose operands follow it.
    let d = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 400, "y": 0, "width": 10, "height": 10}))["id"]).unwrap();
    let r = ex(&mut s, "bool.exclude", json!({"ids": [g, d]}));
    let outer = id_of(&r["id"]).unwrap();
    assert_ne!(outer, g);
    assert_eq!(s.doc().unwrap().node(g).unwrap().parent, Some(outer));
    // Flatten bakes the mixed result.
    ex(&mut s, "bool.subtract", json!({"ids": [c]}));
    let before = area(&s, g);
    let r = ex(&mut s, "bool.flatten", json!({"ids": [g]}));
    let flat = id_of(&r["id"]).unwrap();
    assert!((before - 17500.0).abs() < 1.0, "(A ∪ B) − C, C off to the side: {before}");
    assert!((area(&s, flat) - before).abs() < 2.0, "{} vs {before}", area(&s, flat));
}

#[test]
fn node_set_and_inspect_carry_operand_operations() {
    let mut s = Session::new();
    let (g, a, b) = subtract(&mut s);
    ex(&mut s, "node.set", json!({"id": b, "props": {"booleanOperation": "intersect"}}));
    assert_eq!(s.doc().unwrap().node(b).unwrap().bool_op, Some(BoolOp::Intersect));
    let n = ex(&mut s, "node.get", json!({"id": b}));
    assert_eq!(n["operandOperation"], json!("intersect"));
    ex(&mut s, "node.set", json!({"id": b, "props": {"operandOperation": null}}));
    assert_eq!(s.doc().unwrap().node(b).unwrap().bool_op, None);
    assert!(ex(&mut s, "node.get", json!({"id": b})).get("operandOperation").is_none());
    // On the group, booleanOperation is its own.
    ex(&mut s, "node.set", json!({"id": g, "props": {"booleanOperation": "exclude"}}));
    assert!(matches!(s.doc().unwrap().node(g).unwrap().kind, NodeKind::BooleanOp { op: BoolOp::Exclude }));
    // Errors: outside boolean groups, bad names.
    let lone = id_of(&ex(&mut s, "shape.ellipse", json!({"x": 300, "y": 300, "width": 10, "height": 10}))["id"]).unwrap();
    assert!(s.execute("node.set", &json!({"id": lone, "props": {"booleanOperation": "union"}})).is_err());
    assert!(s.execute("node.set", &json!({"id": a, "props": {"operandOperation": "sideways"}})).is_err());
    // Ungrouping releases the operands' own operations.
    ex(&mut s, "node.set", json!({"id": b, "props": {"operandOperation": "union"}}));
    ex(&mut s, "object.ungroup", json!({"ids": [g]}));
    assert_eq!(s.doc().unwrap().node(b).unwrap().bool_op, None);
}

#[test]
fn boolean_commands_survive_junk() {
    let junk = [
        json!({}),
        json!(null),
        json!({"ids": "x"}),
        json!({"ids": [999_999]}),
        json!({"ids": [1e300, -1]}),
        json!({"id": {"nested": true}}),
        json!({"props": {"booleanOperation": [1, 2]}}),
    ];
    for cmd in ["bool.union", "bool.subtract", "bool.intersect", "bool.exclude", "bool.flatten", "node.set"] {
        for j in &junk {
            let mut s = Session::new();
            let (g, _, b) = subtract(&mut s);
            ex(&mut s, "select.set", json!({"ids": [b]}));
            if let Err(crate::EngineError::Internal { cmd, msg }) = s.execute(cmd, j) {
                panic!("{cmd} panicked on {j}: {msg}");
            }
            if let Some(n) = s.doc().unwrap().node(g) {
                let _ = figcraft_render::node_outline(s.doc().unwrap(), n);
            }
        }
    }
    // node.set with junk operations on an operand.
    let mut s = Session::new();
    let (_, _, b) = subtract(&mut s);
    for v in [json!(7), json!({"op": "union"}), json!(""), json!(true)] {
        assert!(s.execute("node.set", &json!({"id": b, "props": {"operandOperation": v}})).is_err(), "{v}");
    }
}

/// A 200 × 100 image layer at the origin, its colour changing along both axes.
fn image_layer(s: &mut Session) -> NodeId {
    use base64::Engine as _;
    let image = image::RgbaImage::from_fn(200, 100, |x, y| image::Rgba([x as u8, (y * 2) as u8, 120, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(bytes.into_inner());
    id_of(&ex(s, "file.import", json!({"data": data, "name": "photo.png", "x": 0, "y": 0}))["id"]).unwrap()
}

/// The colour drawn at each page point of `points` when `ids` alone are drawn.
fn colours_at(s: &Session, ids: &[NodeId], points: &[(f64, f64)]) -> Vec<[u8; 4]> {
    let area = figcraft_geom::Rect::new(-100.0, -100.0, 400.0, 400.0);
    let pix = figcraft_render::render_area(s.doc().unwrap(), ids, area, 1.0).unwrap();
    let at = |x: f64, y: f64| pix.pixel((x - area.x0) as u32, (y - area.y0) as u32);
    points.iter().map(|(x, y)| at(*x, *y).map_or([0; 4], |c| [c.red(), c.green(), c.blue(), c.alpha()])).collect()
}

/// A cut mask's image stays where it was: the group's box is only final once its operands stop
/// masking, and the picture is cropped to that box. In a layout a turned circle gets a cut area for
/// a cutter inside it; outside one, a cutter reaching past a mask grows the group.
#[test]
fn a_cut_mask_keeps_its_image_where_it_was() {
    // (in an auto layout frame, the cutter's x, y, width and height from the circle's centre)
    for (laid_out, [x, y, w, h]) in [(true, [-10.0, -10.0, 20.0, 20.0]), (false, [20.0, -10.0, 150.0, 20.0])] {
        let why = format!("laid out {laid_out}");
        let mut s = Session::new();
        let image = image_layer(&mut s);
        let fills = s.doc().unwrap().node(image).unwrap().fills.clone();
        ex(&mut s, "node.set", json!({"id": image, "props": {"visible": false}}));
        let mut circle = json!({"x": 0, "y": 0, "width": 100, "height": 100});
        if laid_out {
            let frame = ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 400, "height": 200, "props": {"layout": "horizontal"}}));
            circle["parent"] = json!(id_of(&frame["id"]).unwrap().0);
        }
        let circle = id_of(&ex(&mut s, "shape.ellipse", circle)["id"]).unwrap();
        ex(&mut s, "node.set", json!({"id": circle, "props": {"fills": fills, "rotation": 45}}));
        let centre = s.doc().unwrap().world_bounds(circle).unwrap().center();
        let points = [(-30.0, 0.0), (0.0, -30.0), (0.0, 30.0), (-20.0, 20.0)].map(|(dx, dy)| (centre.x + dx, centre.y + dy));
        let before = colours_at(&s, &[circle], &points);
        assert!(before.iter().all(|c| c[3] == 255), "{why}: the points are on the picture: {before:?}");
        ex(&mut s, "node.set", json!({"id": circle, "props": {"isMask": true}}));
        let cutter = ex(&mut s, "shape.rectangle", json!({"x": centre.x + x, "y": centre.y + y, "width": w, "height": h}));
        let cutter = id_of(&cutter["id"]).unwrap();
        let g = id_of(&ex(&mut s, "bool.subtractEach", json!({"ids": [cutter, circle]}))["ids"][0]).unwrap();
        assert!(s.doc().unwrap().node(g).unwrap().is_mask, "{why}");
        // Drawn as a plain layer, to look at its pixels.
        ex(&mut s, "node.set", json!({"id": g, "props": {"isMask": false}}));
        let after = colours_at(&s, &[g], &points);
        for ((p, b), a) in points.iter().zip(&before).zip(&after) {
            let close = b.iter().zip(a).all(|(b, a)| b.abs_diff(*a) <= 3);
            assert!(close, "{why}: at {p:?} the result shows the picture as it was: {b:?} became {a:?}");
        }
    }
}

/// How the image layer of a case is drawn before the boolean operation.
#[derive(Clone, Copy, Debug)]
enum Picture {
    Plain,
    /// Turned a quarter: the group turns the image itself, and its crop stays upright.
    Turned,
    /// Tiled at half size: the grid starts at the layer's corner.
    Tiled,
    /// Turned a quarter and tiled at half size.
    TurnedTiled,
    /// Turned 30°: the group's crop turns the image, which crop mode can't edit.
    Tilted,
    /// Turned 30° and tiled at half size.
    TiltedTiled,
    /// Flipped horizontally: the group's crop mirrors the image, which crop mode can't edit.
    Mirrored,
    /// Turned a quarter and flipped horizontally: a mirrored crop, whatever the image's turn.
    TurnedMirrored,
}

impl Picture {
    /// Turn, flip and tile `image` as the case asks.
    fn apply(self, s: &mut Session, image: NodeId) {
        let turn = match self {
            Picture::Turned | Picture::TurnedTiled | Picture::TurnedMirrored => 90,
            Picture::Tilted | Picture::TiltedTiled => 30,
            Picture::Plain | Picture::Tiled | Picture::Mirrored => 0,
        };
        if turn != 0 {
            ex(s, "node.set", json!({"ids": [image], "props": {"rotation": turn}}));
        }
        if matches!(self, Picture::Mirrored | Picture::TurnedMirrored) {
            ex(s, "object.flipH", json!({"ids": [image]}));
        }
        if matches!(self, Picture::Tiled | Picture::TurnedTiled | Picture::TiltedTiled) {
            let mut fills = s.doc().unwrap().node(image).unwrap().fills.clone();
            let figcraft_doc::color::PaintKind::Image(img) = &mut fills[0].kind else { panic!("an image fill") };
            (img.scale_mode, img.scale) = (figcraft_doc::color::ImageScaleMode::Tile, 0.5);
            ex(s, "node.set", json!({"ids": [image], "props": {"fills": fills}}));
        }
    }
}

/// #3423: a boolean group that takes an image layer's look keeps the picture where it was on the
/// page, though its box grows to cover a shape reaching past the image: subtracting a shape from
/// the image (also as a cut of each layer, an image turned a quarter or 30° or flipped, and a tiled
/// one, turned or not, whose group starts elsewhere) and intersecting the image above a shape. Crop
/// mode then edits the quarter-turned image and refuses the ones turned at an angle or mirrored.
#[test]
fn boolean_groups_keep_an_image_where_it_was() {
    // (command, image on top of the shape, picture, the ellipse's x, y, width and height and the
    // points inside the result, both from the image's top-left corner on the page)
    let plain_cut = [(20.0, 20.0), (100.0, 50.0), (60.0, 80.0)];
    let cases = [
        ("bool.subtract", false, Picture::Plain, [150.0, 20.0, 100.0, 60.0], plain_cut),
        ("bool.intersect", true, Picture::Plain, [150.0, 20.0, 100.0, 60.0], [(165.0, 50.0), (185.0, 40.0), (190.0, 60.0)]),
        ("bool.subtractEach", false, Picture::Plain, [150.0, 20.0, 100.0, 60.0], plain_cut),
        ("bool.subtract", false, Picture::Turned, [50.0, 20.0, 100.0, 60.0], [(10.0, 40.0), (50.0, 120.0), (30.0, 160.0)]),
        ("bool.subtract", false, Picture::Tiled, [-50.0, -20.0, 100.0, 60.0], [(120.0, 50.0), (180.0, 20.0), (100.0, 85.0)]),
        ("bool.subtract", false, Picture::TurnedTiled, [-50.0, -20.0, 100.0, 60.0], [(80.0, 60.0), (20.0, 120.0), (60.0, 170.0)]),
        ("bool.subtract", false, Picture::Tilted, [180.0, 120.0, 100.0, 60.0], [(111.0, 93.0), (90.0, 90.0), (130.0, 100.0)]),
        ("bool.subtract", false, Picture::TiltedTiled, [180.0, 120.0, 100.0, 60.0], [(111.0, 93.0), (90.0, 90.0), (130.0, 100.0)]),
        ("bool.subtract", false, Picture::Mirrored, [150.0, 20.0, 100.0, 60.0], plain_cut),
        ("bool.subtract", false, Picture::TurnedMirrored, [50.0, 20.0, 100.0, 60.0], [(10.0, 40.0), (50.0, 120.0), (30.0, 160.0)]),
    ];
    for (cmd, image_on_top, picture, [x, y, w, h], points) in cases {
        let why = format!("{cmd} on a {picture:?} image");
        let mut s = Session::new();
        // An image on top is made last, so its shape goes by where an untouched image lands.
        let ellipse = |s: &mut Session, (ox, oy): (f64, f64)| {
            id_of(&ex(s, "shape.ellipse", json!({"x": ox + x, "y": oy + y, "width": w, "height": h}))["id"]).unwrap()
        };
        let under = image_on_top.then(|| ellipse(&mut s, (0.0, 0.0)));
        let image = image_layer(&mut s);
        picture.apply(&mut s, image);
        let corner = s.doc().unwrap().world_bounds(image).unwrap().origin();
        let shape = under.unwrap_or_else(|| ellipse(&mut s, (corner.x, corner.y)));
        let points: Vec<(f64, f64)> = points.iter().map(|(px, py)| (corner.x + px, corner.y + py)).collect();
        let before = colours_at(&s, &[image], &points);
        assert!(before.iter().all(|c| c[3] == 255), "{why}: the points are on the picture: {before:?}");
        let out = ex(&mut s, cmd, json!({"ids": [image, shape]}));
        let g = id_of(&out["id"]).or_else(|| id_of(&out["ids"][0])).unwrap();
        let after = colours_at(&s, &[g], &points);
        for ((p, b), a) in points.iter().zip(&before).zip(&after) {
            let close = b.iter().zip(a).all(|(b, a)| b.abs_diff(*a) <= 3);
            assert!(close, "{why}: at {p:?} the result shows the picture as it was: {b:?} became {a:?}");
        }
        let crop = s.execute("image.crop", &json!({"ids": [g]}));
        match picture {
            Picture::Turned => {
                assert!(crop.is_ok(), "{why}: crop mode edits the group's image: {crop:?}");
                let doc = s.doc().unwrap();
                let n = doc.node(g).unwrap();
                let figcraft_doc::color::PaintKind::Image(img) = &n.fills[0].kind else { panic!("an image fill") };
                let data = doc.images.get(&img.image).unwrap();
                let c = img.effective_crop(f64::from(data.width), f64::from(data.height), n.width, n.height);
                let (x0, y0, x1, y1) = figcraft_doc::color::ImagePaint::crop_rect(c);
                assert!(figcraft_doc::color::ImagePaint::is_upright(c), "{why}: an upright crop for the handles: {c:?}");
                assert!(x0 < x1 && y0 < y1 && x1 - x0 <= 1.0 + 1e-9 && y1 - y0 <= 1.0 + 1e-9, "{why}: the handles' box is inside the group's");
            }
            Picture::Tilted | Picture::Mirrored | Picture::TurnedMirrored => {
                assert!(crop.is_err(), "{why}: crop mode would lose the turn or the reflection")
            }
            _ => {}
        }
    }
}
