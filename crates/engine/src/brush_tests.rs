//! Brushes and pen pressure through the session: `stroke.brush`, rendering and outlining brush
//! strokes, and the Pencil recording pressure (and its brush) into the stroke it draws.

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use crate::tools::{PointerEvent, PointerKind, pressure_profile};
use figcraft_doc::{NodeId, NodeKind};
use figcraft_geom::Point;
use figcraft_geom::kurbo::{BezPath, PathEl, Shape as _, Vec2};

fn id(v: Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

/// A 200-long horizontal vector with a 10 px black stroke.
fn line(s: &mut Session) -> NodeId {
    let v = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 0, "y": 0})).unwrap());
    s.execute("node.set", &json!({"id": v, "props": {"strokes": ["#000000"], "strokeWeight": 10, "strokeAlign": "center"}})).unwrap();
    v
}

/// The alpha of the page's layers at page point (`x`, `y`), rendered at 1x without the page colour.
fn alpha(s: &Session, x: f64, y: f64) -> u8 {
    let doc = s.doc().unwrap();
    let view = figcraft_render::View { origin: (x - 1.0, y - 1.0), scale: 1.0, width: 3, height: 3 };
    let mut pix = figcraft_render::Pixmap::new(3, 3).unwrap();
    figcraft_render::render_nodes_into(doc, &doc.node(s.page().unwrap()).unwrap().children, &view, &mut pix);
    pix.data()[(3 + 1) * 4 + 3]
}

#[test]
fn brushes_draw_along_the_stroke_and_outline_to_vectors() {
    let mut s = Session::new();
    let v = line(&mut s);
    assert_eq!(alpha(&s, 15.0, 0.0), 255, "a plain stroke covers the line");
    assert!(s.execute("stroke.brush", &json!({"ids": [v], "preset": "glitter"})).is_err());
    // Dots every 2 weights: centres at 10, 30, 50 … with gaps between.
    s.execute("stroke.brush", &json!({"ids": [v], "preset": "dots", "spacing": 2})).unwrap();
    assert_eq!(alpha(&s, 10.0, 0.0), 255);
    assert_eq!(alpha(&s, 20.0, 0.0), 0, "the gap between two dots");
    let b = s.execute("node.get", &json!({"id": v})).unwrap()["brush"].clone();
    assert_eq!((b["preset"].as_str(), b["spacing"].as_f64()), (Some("dots"), Some(2.0)), "{b}");
    // A stretch brush tapers to a point at both ends.
    s.execute("stroke.brush", &json!({"ids": [v], "preset": "taper"})).unwrap();
    assert_eq!(alpha(&s, 100.0, 2.0), 255);
    assert_eq!(alpha(&s, 2.0, 3.0), 0);
    // Outline stroke turns the brush into a filled vector.
    s.execute("vector.outlineStroke", &json!({"ids": [v]})).unwrap();
    let doc = s.doc().unwrap();
    let outlined = doc.nodes().find(|n| matches!(n.kind, NodeKind::Vector { .. }) && !n.fills.is_empty()).expect("an outlined vector");
    assert!(outlined.strokes.is_empty() || outlined.stroke.brush.is_none());
    assert_eq!(alpha(&s, 100.0, 2.0), 255, "looks the same after outlining");
    // Removing the brush: a plain stroke again.
    let mut s = Session::new();
    let v = line(&mut s);
    s.execute("stroke.brush", &json!({"ids": [v], "preset": "dots", "spacing": 2})).unwrap();
    s.execute("stroke.brush", &json!({"ids": [v], "preset": null})).unwrap();
    assert_eq!(alpha(&s, 20.0, 0.0), 255);
    // Exports draw it too.
    s.execute("stroke.brush", &json!({"ids": [v], "preset": "stars"})).unwrap();
    let doc = s.doc().unwrap();
    assert!(figcraft_svg::export_svg(doc, &[v], &figcraft_svg::SvgOptions::default()).unwrap().contains("<path"));
    assert!(figcraft_pdf::export_nodes_pdf(doc, &[v]).is_ok());
}

#[test]
fn a_reversed_brush_draws_from_the_end_and_survives_a_reopen() {
    let mut s = Session::new();
    let v = line(&mut s);
    // The ink brush starts blunt and ends in a long thin tail.
    s.execute("node.set", &json!({"id": v, "props": {"brush": "ink"}})).unwrap();
    let svg = |s: &Session| figcraft_svg::export_svg(s.doc().unwrap(), &[v], &figcraft_svg::SvgOptions::default()).unwrap();
    let forward = svg(&s);
    assert!(alpha(&s, 4.0, 1.0) > 200 && alpha(&s, 196.0, 1.0) == 0, "forward: blunt at the start");
    s.execute("node.set", &json!({"id": v, "props": {"brush": {"preset": "ink", "reversed": true}}})).unwrap();
    assert!(alpha(&s, 196.0, 1.0) > 200 && alpha(&s, 4.0, 1.0) == 0, "reversed: blunt at the end");
    assert_eq!(s.execute("node.get", &json!({"id": v})).unwrap()["brush"]["reversed"], json!(true));
    assert_ne!(svg(&s), forward, "SVG draws it reversed too");
    assert!(figcraft_pdf::export_nodes_pdf(s.doc().unwrap(), &[v]).is_ok());
    // Saved and opened again: still reversed.
    let bytes = figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
    let (doc, _) = figcraft_format::load_bytes(&bytes).unwrap();
    assert!(doc.node(v).and_then(|n| n.stroke.brush.as_ref()).is_some_and(|b| b.reversed));
    // `stroke.brush` takes it as well.
    s.execute("stroke.brush", &json!({"ids": [v], "preset": "ink"})).unwrap();
    assert!(alpha(&s, 4.0, 1.0) > 200, "a fresh brush runs forward");
    s.execute("stroke.brush", &json!({"ids": [v], "preset": "ink", "reversed": true})).unwrap();
    assert!(alpha(&s, 196.0, 1.0) > 200);
}

#[test]
fn pressure_becomes_a_width_profile() {
    let pts: Vec<Point> = (0..=10).map(|i| Point::new(f64::from(i) * 10.0, 0.0)).collect();
    assert!(pressure_profile(&pts, &[None; 11]).is_none(), "a mouse: a plain stroke");
    let light_to_hard: Vec<Option<f32>> = (0..=10).map(|i| Some(i as f32 / 10.0)).collect();
    let prof = pressure_profile(&pts, &light_to_hard).unwrap();
    assert_eq!(prof.len(), 11);
    assert_eq!(prof.first(), Some(&[0.0, 0.1]), "no pressure still draws a hairline");
    assert_eq!(prof.get(5), Some(&[0.5, 1.0]), "medium pressure: the stroke weight");
    assert_eq!(prof.last(), Some(&[1.0, 2.0]));
    assert!(pressure_profile(&[Point::ZERO, Point::ZERO], &[Some(0.5), Some(0.5)]).is_none(), "no length");
}

#[test]
fn the_pencil_records_pressure_and_its_brush() {
    let mut s = Session::new();
    s.execute("tool.set", &json!({"tool": "pencil"})).unwrap();
    assert!(s.execute("tool.pencilBrush", &json!({"preset": "nope"})).is_err());
    s.execute("tool.pencilBrush", &json!({"preset": "taper"})).unwrap();
    let ev = |kind, x: f64, p: f32| PointerEvent { pressure: Some(p), ..PointerEvent::at(kind, x, 50.0 + (x / 20.0).sin() * 10.0, 1.0) };
    s.pointer(&ev(PointerKind::Down, 0.0, 0.2)).unwrap();
    for i in 1..=40 {
        s.pointer(&ev(PointerKind::Move, f64::from(i) * 5.0, 0.2 + 0.02 * i as f32)).unwrap();
    }
    s.pointer(&ev(PointerKind::Up, 200.0, 1.0)).unwrap();
    let doc = s.doc().unwrap();
    let n = doc.nodes().find(|n| matches!(n.kind, NodeKind::Vector { .. })).expect("a pencil stroke");
    let prof = n.stroke.profile().expect("pressure recorded");
    assert!(prof.scale_at(0.0) < 0.5 && prof.scale_at(1.0) > 1.9, "light to hard: {prof:?}");
    assert_eq!(n.stroke.brush.as_ref().map(|b| b.preset.as_str()), Some("taper"));
    // A mouse (no pressure) draws a plain uniform stroke.
    s.execute("tool.pencilBrush", &json!({"preset": null})).unwrap();
    let before = s.doc().unwrap().nodes().count();
    s.pointer(&PointerEvent::at(PointerKind::Down, 0.0, 200.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, 50.0, 220.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, 100.0, 200.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, 100.0, 200.0, 1.0)).unwrap();
    let doc = s.doc().unwrap();
    assert_eq!(doc.nodes().count(), before + 1);
    let last = doc.nodes().filter(|n| matches!(n.kind, NodeKind::Vector { .. })).max_by_key(|n| n.id).unwrap();
    assert!(last.stroke.profile().is_none() && last.stroke.brush.is_none());
}

/// Cmd/Ctrl-click with the Pencil on a stroke picks up its colour, weight and brush instead of
/// drawing, so the next stroke matches it; a plain stroke clears the brush.
#[test]
fn a_cmd_click_with_the_pencil_picks_up_a_strokes_style() {
    let mut s = Session::new();
    let v = line(&mut s);
    s.execute("node.set", &json!({"id": v, "props": {"strokes": ["#FF0000"], "strokeWeight": 6}})).unwrap();
    s.execute("stroke.brush", &json!({"ids": [v], "preset": "ink"})).unwrap();
    s.execute("tool.set", &json!({"tool": "pencil"})).unwrap();
    let cmd = |kind, x, y| PointerEvent { cmd: true, ..PointerEvent::at(kind, x, y, 1.0) };
    let before = s.doc().unwrap().nodes().count();
    s.pointer(&cmd(PointerKind::Down, 100.0, 1.0)).unwrap();
    s.pointer(&cmd(PointerKind::Up, 100.0, 1.0)).unwrap();
    assert_eq!(s.doc().unwrap().nodes().count(), before, "the pickup draws nothing");
    // The next stroke, drawn without Cmd, has the picked-up style.
    let draw = |s: &mut Session, y: f64| {
        for (kind, x) in [(PointerKind::Down, 0.0), (PointerKind::Move, 50.0), (PointerKind::Move, 100.0), (PointerKind::Up, 100.0)] {
            s.pointer(&PointerEvent::at(kind, x, y + x / 5.0, 1.0)).unwrap();
        }
        s.doc().unwrap().nodes().filter(|n| matches!(n.kind, NodeKind::Vector { .. })).max_by_key(|n| n.id).unwrap().clone()
    };
    let drawn = draw(&mut s, 200.0);
    assert_ne!(drawn.id, v);
    assert_eq!(drawn.strokes.first().and_then(|p| p.solid_color()).map(|c| c.to_hex()), Some("FF0000".into()));
    assert_eq!(drawn.stroke.weight, 6.0);
    assert_eq!(drawn.stroke.brush.as_ref().map(|b| b.preset.as_str()), Some("ink"));
    // Picking up a plain stroke clears the brush.
    s.pointer(&cmd(PointerKind::Down, 50.0, 210.0)).unwrap();
    s.pointer(&cmd(PointerKind::Up, 50.0, 210.0)).unwrap();
    assert!(s.tool.pencil_brush.is_some(), "a brushed stroke keeps the brush");
    s.execute("stroke.brush", &json!({"ids": [drawn.id], "preset": null})).unwrap();
    s.pointer(&cmd(PointerKind::Down, 50.0, 210.0)).unwrap();
    s.pointer(&cmd(PointerKind::Up, 50.0, 210.0)).unwrap();
    assert!(s.tool.pencil_brush.is_none(), "a plain stroke clears the brush");
    assert!(draw(&mut s, 600.0).stroke.brush.is_none());
}

/// The pickup takes a stroke only where it is painted: not inside a filled shape, but on the
/// border of an unfilled frame nested in another; it takes the top solid paint under a gradient,
/// and keeps a weight beyond the Pencil's range to that range.
#[test]
fn the_pencil_picks_up_only_a_painted_stroke() {
    let mut s = Session::new();
    let create = |s: &mut Session, p: Value| id(s.execute("node.create", &p).unwrap());
    let shape = create(
        &mut s,
        json!({"type": "rectangle", "x": 0, "y": 0, "width": 100, "height": 100,
            "props": {"fills": ["#00FF00"], "strokes": ["#0000FF"], "strokeWeight": 4, "strokeAlign": "center"}}),
    );
    let outer = create(&mut s, json!({"type": "frame", "x": 300, "y": 0, "width": 300, "height": 300, "props": {"fills": ["#FFFFFF"]}}));
    create(
        &mut s,
        json!({"type": "frame", "parent": outer, "x": 50, "y": 50, "width": 100, "height": 100,
            "props": {"fills": [], "strokes": ["#00FFFF"], "strokeWeight": 3, "strokeAlign": "center"}}),
    );
    s.execute("tool.set", &json!({"tool": "pencil"})).unwrap();
    let pick = |s: &mut Session, x: f64, y: f64| {
        s.tool.pencil_ink = Default::default();
        for kind in [PointerKind::Down, PointerKind::Up] {
            s.pointer(&PointerEvent { cmd: true, ..PointerEvent::at(kind, x, y, 1.0) }).unwrap();
        }
        (s.tool.pencil_ink.color.map(|c| c.to_hex()), s.tool.pencil_ink.weight)
    };
    let untouched = (None, crate::tools::Ink::default().weight);
    assert_eq!(pick(&mut s, 50.0, 50.0), untouched, "inside a filled shape, away from its border");
    assert_eq!(pick(&mut s, 0.0, 50.0), (Some("0000FF".into()), 4.0), "on its border");
    assert_eq!(pick(&mut s, 350.0, 100.0), (Some("00FFFF".into()), 3.0), "the nested frame's border");
    assert_eq!(pick(&mut s, 400.0, 100.0), untouched, "inside the nested frame");
    // A gradient over a solid paint: the solid one's colour; a weight past 100: 100.
    s.execute(
        "node.set",
        &json!({"id": shape, "props": {"strokes": ["#FF0000", {"type": "linearGradient", "stops": ["#0000FF", "#00FF00"]}], "strokeWeight": 150}}),
    )
    .unwrap();
    assert_eq!(pick(&mut s, 0.0, 50.0), (Some("FF0000".into()), *crate::board::INK_WEIGHTS.end()));
}

/// The pickup sees through what doesn't show or doesn't hide: a layer or stroke paint with no
/// opacity, an opaque layer in a see-through frame, a translucent gradient; and takes nothing a
/// rounded clipping frame or a mask leaves out.
#[test]
fn the_pencil_picks_up_through_what_is_see_through() {
    let mut s = Session::new();
    let create = |s: &mut Session, p: Value| id(s.execute("node.create", &p).unwrap());
    let line = |s: &mut Session, at: Value, props: Value| {
        let v = id(s.execute("vector.create", &at).unwrap());
        s.execute("node.set", &json!({"id": v, "props": props})).unwrap();
        v
    };
    let stroked = |paint: Value| json!({"strokes": [paint], "strokeWeight": 6, "strokeAlign": "center"});
    // A red line under a line with no opacity, a line whose paint has none, a white rectangle in
    // a half see-through frame and a translucent gradient.
    let flat = json!({"path": "M0 0 L200 0", "x": 0, "y": 0});
    line(&mut s, flat.clone(), stroked(json!("#FF0000")));
    let mut hidden = stroked(json!("#0000FF"));
    hidden.as_object_mut().unwrap().insert("opacity".into(), json!(0));
    line(&mut s, flat.clone(), hidden);
    line(&mut s, flat, stroked(json!({"type": "solid", "color": "#00FF00", "opacity": 0})));
    let faint = create(&mut s, json!({"type": "frame", "x": 40, "y": -50, "width": 40, "height": 100, "props": {"fills": [], "opacity": 0.5}}));
    create(
        &mut s,
        json!({"type": "rectangle", "parent": faint, "x": 0, "y": 0, "width": 40, "height": 100, "props": {"fills": ["#FFFFFF"], "strokes": []}}),
    );
    let gradient = json!({"type": "linearGradient", "stops": ["#FFFFFF", "#FFFFFF00"]});
    create(&mut s, json!({"type": "rectangle", "x": 100, "y": -50, "width": 40, "height": 100, "props": {"fills": [gradient], "strokes": []}}));
    // A round clipping frame holding a line from its corner.
    let round = create(
        &mut s,
        json!({"type": "frame", "x": 0, "y": 300, "width": 100, "height": 100, "props": {"fills": [], "cornerRadius": 50, "clip": true}}),
    );
    line(&mut s, json!({"path": "M0 0 L20 20", "x": 0, "y": 0, "parent": round}), stroked(json!("#00FFFF")));
    // A line masked by a filled square at its left end.
    let mask =
        create(&mut s, json!({"type": "rectangle", "x": 0, "y": 600, "width": 50, "height": 50, "props": {"fills": ["#000000"], "strokes": []}}));
    let masked = line(&mut s, json!({"path": "M0 0 L200 0", "x": 0, "y": 620}), stroked(json!("#FF8000")));
    s.execute("object.mask", &json!({"ids": [mask, masked]})).unwrap();
    s.execute("tool.set", &json!({"tool": "pencil"})).unwrap();
    let pick = |s: &mut Session, x: f64, y: f64| {
        s.tool.pencil_ink = Default::default();
        for kind in [PointerKind::Down, PointerKind::Up] {
            s.pointer(&PointerEvent { cmd: true, ..PointerEvent::at(kind, x, y, 1.0) }).unwrap();
        }
        s.tool.pencil_ink.color.map(|c| c.to_hex())
    };
    assert_eq!(pick(&mut s, 20.0, 0.0), Some("FF0000".into()), "under the lines with no opacity");
    assert_eq!(pick(&mut s, 60.0, 0.0), Some("FF0000".into()), "under an opaque layer in a see-through frame");
    assert_eq!(pick(&mut s, 120.0, 0.0), Some("FF0000".into()), "under a translucent gradient");
    assert_eq!(pick(&mut s, 3.0, 303.0), None, "the corner the round frame clips away");
    assert_eq!(pick(&mut s, 18.0, 318.0), Some("00FFFF".into()), "inside the round frame");
    assert_eq!(pick(&mut s, 150.0, 620.0), None, "where the mask hides the line");
    assert_eq!(pick(&mut s, 20.0, 620.0), Some("FF8000".into()), "where the mask shows it");
}

/// The pickup takes a stroke only where the canvas shows it: not under the opaque part of a
/// gradient or image (but through their transparent parts), not under an opaque layer in the same
/// half see-through frame, not through a black luminance mask or a transparent alpha mask; and a
/// stroke painted with a fully transparent gradient doesn't stand in the way.
#[test]
fn the_pencil_picks_up_only_what_the_canvas_shows() {
    use base64::Engine as _;
    let mut s = Session::new();
    let create = |s: &mut Session, p: Value| id(s.execute("node.create", &p).unwrap());
    let line = |s: &mut Session, at: Value, paint: Value| {
        let v = id(s.execute("vector.create", &at).unwrap());
        s.execute("node.set", &json!({"id": v, "props": {"strokes": [paint], "strokeWeight": 6, "strokeAlign": "center"}})).unwrap();
        v
    };
    // Two lines under a gradient opaque in its top half and an image opaque in its top half.
    line(&mut s, json!({"path": "M0 0 L400 0", "x": 0, "y": 20}), json!("#FF0000"));
    line(&mut s, json!({"path": "M0 0 L400 0", "x": 0, "y": 90}), json!("#AA0000"));
    let fade = json!({"type": "linearGradient", "stops": ["#FFFFFF", "#FFFFFF", "#FFFFFF00"]});
    create(&mut s, json!({"type": "rectangle", "x": 80, "y": 0, "width": 40, "height": 100, "props": {"fills": [fade], "strokes": []}}));
    let mut png = figcraft_render::Pixmap::new(40, 100).unwrap();
    for (i, px) in png.data_mut().chunks_exact_mut(4).enumerate() {
        px.copy_from_slice(if i < 40 * 50 { &[255; 4] } else { &[0; 4] });
    }
    let data = base64::engine::general_purpose::STANDARD.encode(figcraft_render::encode_png(&png).unwrap());
    s.execute("image.place", &json!({"data": data, "x": 300, "y": 0})).unwrap();
    // A line under an opaque rectangle, both in a frame at half opacity.
    let faint = create(&mut s, json!({"type": "frame", "x": 0, "y": 300, "width": 200, "height": 100, "props": {"fills": [], "opacity": 0.5}}));
    line(&mut s, json!({"path": "M0 0 L200 0", "x": 0, "y": 50, "parent": faint}), json!("#00AA00"));
    create(
        &mut s,
        json!({"type": "rectangle", "parent": faint, "x": 50, "y": 0, "width": 100, "height": 100, "props": {"fills": ["#FFFFFF"], "strokes": []}}),
    );
    // Lines under a black luminance mask and a transparent alpha mask.
    for (y, fill, kind) in [(500, json!("#000000"), "luminance"), (700, json!({"type": "solid", "color": "#000000", "opacity": 0}), "alpha")] {
        let mask =
            create(&mut s, json!({"type": "rectangle", "x": 0, "y": y, "width": 200, "height": 100, "props": {"fills": [fill], "strokes": []}}));
        let masked = line(&mut s, json!({"path": "M0 0 L200 0", "x": 0, "y": y + 50}), json!("#0000AA"));
        s.execute("object.mask", &json!({"ids": [mask, masked]})).unwrap();
        s.execute("node.set", &json!({"id": mask, "props": {"maskType": kind}})).unwrap();
    }
    // A line under a line stroked with a fully transparent gradient.
    line(&mut s, json!({"path": "M0 0 L200 0", "x": 0, "y": 900}), json!("#AA00AA"));
    line(&mut s, json!({"path": "M0 0 L200 0", "x": 0, "y": 900}), json!({"type": "linearGradient", "stops": ["#FF000000", "#00FF0000"]}));
    s.execute("tool.set", &json!({"tool": "pencil"})).unwrap();
    let pick = |s: &mut Session, x: f64, y: f64| {
        s.tool.pencil_ink = Default::default();
        for kind in [PointerKind::Down, PointerKind::Up] {
            s.pointer(&PointerEvent { cmd: true, ..PointerEvent::at(kind, x, y, 1.0) }).unwrap();
        }
        s.tool.pencil_ink.color.map(|c| c.to_hex())
    };
    assert_eq!(pick(&mut s, 100.0, 20.0), None, "under the gradient's opaque part");
    assert_eq!(pick(&mut s, 100.0, 90.0), Some("AA0000".into()), "under its transparent part");
    assert_eq!(pick(&mut s, 320.0, 20.0), None, "under the image's opaque pixels");
    assert_eq!(pick(&mut s, 320.0, 90.0), Some("AA0000".into()), "under its transparent pixels");
    assert_eq!(pick(&mut s, 100.0, 350.0), None, "under an opaque layer in the same see-through frame");
    assert_eq!(pick(&mut s, 20.0, 350.0), Some("00AA00".into()), "beside it");
    assert_eq!(pick(&mut s, 100.0, 550.0), None, "inside a black luminance mask");
    assert_eq!(pick(&mut s, 100.0, 750.0), None, "inside a transparent alpha mask");
    assert_eq!(pick(&mut s, 100.0, 900.0), Some("AA00AA".into()), "under a fully transparent gradient stroke");
}

/// The pickup takes the upper of two strokes of the same colour, never a hidden mask's own stroke
/// (though it widens what the mask shows), and in the focus view sees only the focused layer.
#[test]
fn the_pencil_picks_up_a_stroke_over_its_own_colour_but_no_mask() {
    let mut s = Session::new();
    let create = |s: &mut Session, p: Value| id(s.execute("node.create", &p).unwrap());
    let line = |s: &mut Session, at: Value, weight: f64| {
        let v = id(s.execute("vector.create", &at).unwrap());
        s.execute("node.set", &json!({"id": v, "props": {"strokes": ["#FF0000"], "strokeWeight": weight, "strokeAlign": "center"}})).unwrap();
        v
    };
    // A 6 px red line over a 12 px red line.
    line(&mut s, json!({"path": "M0 0 L200 0", "x": 0, "y": 0}), 12.0);
    line(&mut s, json!({"path": "M0 0 L200 0", "x": 0, "y": 0}), 6.0);
    // A square masking a green rectangle, the mask stroked blue 10 px wide.
    let mask = create(
        &mut s,
        json!({"type": "rectangle", "x": 0, "y": 300, "width": 100, "height": 100,
            "props": {"fills": ["#000000"], "strokes": ["#0000FF"], "strokeWeight": 10, "strokeAlign": "center"}}),
    );
    let content =
        create(&mut s, json!({"type": "rectangle", "x": -20, "y": 280, "width": 160, "height": 140, "props": {"fills": ["#00FF00"], "strokes": []}}));
    s.execute("object.mask", &json!({"ids": [mask, content]})).unwrap();
    // A frame holding a line, covered by an opaque rectangle outside it.
    let frame = create(&mut s, json!({"type": "frame", "x": 0, "y": 600, "width": 200, "height": 100, "props": {"fills": []}}));
    line(&mut s, json!({"path": "M0 0 L200 0", "x": 0, "y": 50, "parent": frame}), 4.0);
    create(&mut s, json!({"type": "rectangle", "x": 0, "y": 600, "width": 200, "height": 100, "props": {"fills": ["#FFFFFF"], "strokes": []}}));
    s.execute("tool.set", &json!({"tool": "pencil"})).unwrap();
    let pick = |s: &mut Session, x: f64, y: f64| {
        s.tool.pencil_ink = Default::default();
        for kind in [PointerKind::Down, PointerKind::Up] {
            s.pointer(&PointerEvent { cmd: true, ..PointerEvent::at(kind, x, y, 1.0) }).unwrap();
        }
        (s.tool.pencil_ink.color.map(|c| c.to_hex()), s.tool.pencil_ink.weight)
    };
    assert_eq!(pick(&mut s, 100.0, 0.0), (Some("FF0000".into()), 6.0), "the upper of two red lines");
    let untouched = (None, crate::tools::Ink::default().weight);
    assert_eq!(pick(&mut s, 100.0, 350.0), untouched, "on the hidden mask's stroke");
    assert_eq!(pick(&mut s, 100.0, 650.0), untouched, "the line under the rectangle");
    s.ds_mut().unwrap().focus = Some(frame);
    assert_eq!(pick(&mut s, 100.0, 650.0), (Some("FF0000".into()), 4.0), "the line in the focus view of its frame");
}

/// The pickup takes the stroke the canvas shows on top: only the sides a border paints, a boolean
/// group's stroke around its result, not a stroke under an opaque layer, and a clipping frame's
/// border over its child's.
#[test]
fn the_pencil_picks_up_the_stroke_shown_on_top() {
    let mut s = Session::new();
    let create = |s: &mut Session, p: Value| id(s.execute("node.create", &p).unwrap());
    let stroked = |hex: &str, weight: f64| json!({"strokes": [hex], "strokeWeight": weight, "strokeAlign": "center"});
    // A bottom border only.
    let mut bottom = stroked("#FF00FF", 4.0);
    bottom.as_object_mut().unwrap().extend([
        ("fills".into(), json!([])),
        ("strokeTopWeight".into(), json!(0)),
        ("strokeRightWeight".into(), json!(0)),
        ("strokeLeftWeight".into(), json!(0)),
    ]);
    create(&mut s, json!({"type": "rectangle", "x": 0, "y": 0, "width": 100, "height": 100, "props": bottom}));
    // Two filled rectangles united, the union stroked.
    let solid = json!({"fills": ["#808080"], "strokes": []});
    let a = create(&mut s, json!({"type": "rectangle", "x": 200, "y": 0, "width": 100, "height": 100, "props": solid}));
    let b = create(&mut s, json!({"type": "rectangle", "x": 250, "y": 0, "width": 100, "height": 100, "props": solid}));
    let union = id(s.execute("bool.union", &json!({"ids": [a, b]})).unwrap());
    s.execute("node.set", &json!({"id": union, "props": stroked("#00FF00", 4.0)})).unwrap();
    // A red line, partly under an opaque white rectangle drawn after it.
    let line = id(s.execute("vector.create", &json!({"path": "M0 0 L200 0", "x": 0, "y": 500})).unwrap());
    s.execute("node.set", &json!({"id": line, "props": stroked("#FF0000", 6.0)})).unwrap();
    create(&mut s, json!({"type": "rectangle", "x": 50, "y": 450, "width": 100, "height": 100, "props": {"fills": ["#FFFFFF"], "strokes": []}}));
    // A clipping frame with a border, and a bordered child on its left edge.
    let mut frame = stroked("#000080", 10.0);
    frame.as_object_mut().unwrap().extend([("fills".into(), json!(["#FFFFFF"])), ("clip".into(), json!(true))]);
    let outer = create(&mut s, json!({"type": "frame", "x": 400, "y": 400, "width": 200, "height": 200, "props": frame}));
    let mut child = stroked("#008000", 10.0);
    child.as_object_mut().unwrap().insert("fills".into(), json!([]));
    create(&mut s, json!({"type": "rectangle", "parent": outer, "x": 0, "y": 0, "width": 100, "height": 100, "props": child}));
    s.execute("tool.set", &json!({"tool": "pencil"})).unwrap();
    let pick = |s: &mut Session, x: f64, y: f64| {
        s.tool.pencil_ink = Default::default();
        for kind in [PointerKind::Down, PointerKind::Up] {
            s.pointer(&PointerEvent { cmd: true, ..PointerEvent::at(kind, x, y, 1.0) }).unwrap();
        }
        s.tool.pencil_ink.color.map(|c| c.to_hex())
    };
    assert_eq!(pick(&mut s, 50.0, 0.0), None, "the unpainted top side");
    assert_eq!(pick(&mut s, 50.0, 100.0), Some("FF00FF".into()), "the painted bottom side");
    assert_eq!(pick(&mut s, 350.0, 50.0), Some("00FF00".into()), "the union's outline");
    assert_eq!(pick(&mut s, 300.0, 50.0), None, "an operand's edge inside the union");
    assert_eq!(pick(&mut s, 100.0, 500.0), None, "the line under the opaque rectangle");
    assert_eq!(pick(&mut s, 20.0, 500.0), Some("FF0000".into()), "the line where it shows");
    assert_eq!(pick(&mut s, 400.0, 450.0), Some("000080".into()), "the frame's border over its child's");
    assert_eq!(pick(&mut s, 500.0, 450.0), Some("008000".into()), "the child's border inside the frame");
}

/// The Pencil draws black on a light page and white on a dark page or inside a dark frame, the
/// rule new text follows (#1741; Figma: "in black, unless you're sketching on a dark canvas or
/// frame"), and the stroke in progress previews in that colour.
#[test]
fn the_pencil_draws_white_on_a_dark_background() {
    use figcraft_color::Color;
    let mut s = Session::new();
    s.execute("tool.set", &json!({"tool": "pencil"})).unwrap();
    // A stroke from (x, y); its colour, and the preview colour the overlay carried while drawing.
    let stroke = |s: &mut Session, x: f64, y: f64| {
        s.pointer(&PointerEvent::at(PointerKind::Down, x, y, 1.0)).unwrap();
        s.pointer(&PointerEvent::at(PointerKind::Move, x + 40.0, y + 10.0, 1.0)).unwrap();
        let preview = s.tool.overlay.pen_color;
        s.pointer(&PointerEvent::at(PointerKind::Move, x + 80.0, y, 1.0)).unwrap();
        s.pointer(&PointerEvent::at(PointerKind::Up, x + 80.0, y, 1.0)).unwrap();
        assert!(s.tool.overlay.pen_color.is_none(), "no preview colour after the stroke");
        let doc = s.doc().unwrap();
        let last = doc.nodes().filter(|n| matches!(n.kind, NodeKind::Vector { .. })).max_by_key(|n| n.id).unwrap();
        (last.strokes.first().and_then(|p| p.solid_color()).unwrap(), preview)
    };
    assert_eq!(stroke(&mut s, 0.0, 0.0), (Color::BLACK, Some(Color::BLACK)), "a light page");
    s.execute("page.setBackground", &json!({"color": "#1E1E1E"})).unwrap();
    assert_eq!(stroke(&mut s, 0.0, 100.0), (Color::WHITE, Some(Color::WHITE)), "a dark page");
    // A dark frame on a light page, and a light frame on a dark page.
    s.execute("page.setBackground", &json!({"color": "#F5F5F5"})).unwrap();
    s.execute("node.create", &json!({"type": "frame", "x": 300, "y": 300, "width": 200, "height": 200, "props": {"fills": ["#202020"]}})).unwrap();
    assert_eq!(stroke(&mut s, 320.0, 320.0), (Color::WHITE, Some(Color::WHITE)), "inside a dark frame");
    s.execute("page.setBackground", &json!({"color": "#1E1E1E"})).unwrap();
    s.execute("node.create", &json!({"type": "frame", "x": 600, "y": 300, "width": 200, "height": 200, "props": {"fills": ["#FFFFFF"]}})).unwrap();
    assert_eq!(stroke(&mut s, 620.0, 320.0), (Color::BLACK, Some(Color::BLACK)), "inside a light frame on a dark page");
    // A frame without a fill, or with a see-through one, is looked through to what is behind it.
    s.execute("node.create", &json!({"type": "frame", "x": 900, "y": 300, "width": 200, "height": 200, "props": {"fills": []}})).unwrap();
    assert_eq!(stroke(&mut s, 920.0, 320.0), (Color::WHITE, Some(Color::WHITE)), "a frame without a fill on a dark page");
    s.execute("node.create", &json!({"type": "frame", "x": 1200, "y": 300, "width": 200, "height": 200, "props": {"fills": ["#FFFFFF40"]}})).unwrap();
    assert_eq!(stroke(&mut s, 1220.0, 320.0), (Color::WHITE, Some(Color::WHITE)), "a mostly transparent light frame on a dark page");
    // The threshold is Color::is_dark: white reads better than black from #757575 down.
    for (bg, want) in [("#767676", Color::BLACK), ("#757575", Color::WHITE)] {
        s.execute("page.setBackground", &json!({"color": bg})).unwrap();
        assert_eq!(stroke(&mut s, 0.0, 600.0).0, want, "on {bg}");
    }
}

/// A Pencil stroke stays where it was drawn: the fitted curve shot far off the stroke, a spike
/// (#1741, its second point), where the stroke went out and back to the very point it left and
/// where samples ran on nearly straight. Pointer pixels become fractional page points, so going
/// back to a pixel lands on exactly the same point. Both sample runs are ones kurbo's fit took
/// hundreds of units off.
///
/// Each stroke is drawn in a fresh session, with the Pencil and with the Marker and Highlighter
/// of a board, whose ink comes from the same fit. Every point along the stroke drawn must lie
/// within 1.5 (twice the fit's accuracy) of the polyline through the samples.
#[test]
fn the_pencil_keeps_its_stroke_where_it_was_drawn() {
    let (p, q) = ((86.043_565_719_086_97, -173.744_402_349_100_94), (87.851_850_739_335_35, -179.202_846_445_954_52));
    let back = [(80.0, -160.0), p, q, p, (95.0, -185.0)];
    let straight = [
        (204.0, -198.0),
        (209.598_690_794_015_5, -204.909_328_119_739_88),
        (211.277_914_263_870_97, -207.190_974_020_753_4),
        (214.246_506_828_720_84, -211.228_827_590_623_24),
        (218.0, -214.0),
    ];
    for tool in ["pencil", "marker", "highlighter"] {
        for (what, samples) in [("out and back", &back[..]), ("nearly straight", &straight[..])] {
            let what = format!("{tool}, {what}");
            let mut s = if tool == "pencil" { Session::new() } else { crate::board_tests::board() };
            s.execute("tool.set", &json!({"tool": tool})).unwrap();
            let before: Vec<NodeId> = s.doc().unwrap().nodes().map(|n| n.id).collect();
            let (first, last) = (samples[0], samples[samples.len() - 1]);
            s.pointer(&PointerEvent::at(PointerKind::Down, first.0, first.1, 1.0)).unwrap();
            for (x, y) in &samples[1..] {
                s.pointer(&PointerEvent::at(PointerKind::Move, *x, *y, 1.0)).unwrap();
            }
            s.pointer(&PointerEvent::at(PointerKind::Up, last.0, last.1, 1.0)).unwrap();
            // The layer the stroke made, and only it.
            let doc = s.doc().unwrap();
            let made: Vec<&figcraft_doc::Node> =
                doc.nodes().filter(|n| !before.contains(&n.id) && matches!(n.kind, NodeKind::Vector { .. })).collect();
            let [n] = made[..] else { panic!("{what}: {} vectors made", made.len()) };
            let NodeKind::Vector { network } = &n.kind else { panic!("{what}: not a vector") };
            let drawn = doc.world_transform(n.id) * network.stroke_path();
            let polyline = figcraft_geom::BezPath::from_vec(
                samples
                    .iter()
                    .enumerate()
                    .map(|(k, (x, y))| if k == 0 { PathEl::MoveTo(Point::new(*x, *y)) } else { PathEl::LineTo(Point::new(*x, *y)) })
                    .collect(),
            );
            let d = crate::vector_behaviour_tests::strays(&drawn, &polyline);
            assert!(d <= 1.5, "{what}: the stroke strays {d} from the samples: {}", drawn.to_svg());
            let samples_box = figcraft_geom::points_bounds(samples.iter().map(|(x, y)| Point::new(*x, *y))).unwrap();
            let node_box = doc.world_bounds(n.id).unwrap();
            if tool == "pencil" {
                assert!(samples_box.inflate(1.5, 1.5).contains_rect(node_box), "{what}: the layer {node_box:?}, the samples {samples_box:?}");
            }
            // The turn is a point of the stroke, where it was drawn.
            if samples == back {
                let xf = doc.world_transform(n.id);
                assert!(
                    network.vertices.iter().any(|v| (xf * Point::new(v.x, v.y) - Point::new(q.0, q.1)).hypot() < 1e-6),
                    "{what}: no point at the turn"
                );
            }
        }
    }
}

/// A path bending at (300, 400), a third of the way along, drawn with a 60 px ribbon brush (a full
/// weight wide there and at its ends); with `styled`, its start point has a round cap of its own
/// and the bend a round join of its own.
fn bent_ribbon(styled: bool) -> (Session, NodeId) {
    let mut s = Session::new();
    let v = id(s.execute("vector.create", &json!({"points": [[0, 0], [300, 400], [1300, 400]], "closed": false})).unwrap());
    s.execute("node.set", &json!({"ids": [v], "props": {"strokes": ["#000000"], "strokeWeight": 60, "strokeAlign": "center"}})).unwrap();
    s.execute("stroke.brush", &json!({"ids": [v], "preset": "ribbon"})).unwrap();
    if styled {
        s.execute("vector.edit.begin", &json!({"id": v})).unwrap();
        s.execute("vector.edit.strokeCap", &json!({"cap": "round", "vertices": [0]})).unwrap();
        s.execute("vector.edit.strokeJoin", &json!({"join": "round", "vertices": [1]})).unwrap();
        s.execute("vector.edit.end", &json!({})).unwrap();
    }
    (s, v)
}

/// Every path drawn in a PDF's compressed streams, in the coordinates it is drawn in.
fn pdf_paths(pdf: &[u8]) -> BezPath {
    use std::io::Read;
    let mut content = String::new();
    let find = |h: &[u8], n: &[u8]| h.windows(n.len()).position(|w| w == n);
    let mut i = 0;
    while let Some(off) = pdf.get(i..).and_then(|rest| find(rest, b"stream")) {
        let mut start = i + off + 6;
        while matches!(pdf.get(start), Some(b'\r' | b'\n')) {
            start += 1;
        }
        let Some(end) = pdf.get(start..).and_then(|rest| find(rest, b"endstream")) else { break };
        let mut buf = Vec::new();
        if flate2::read::ZlibDecoder::new(&pdf[start..start + end]).read_to_end(&mut buf).is_ok() {
            content.push_str(&String::from_utf8_lossy(&buf));
            content.push('\n');
        }
        i = start + end + 9;
    }
    let mut path = BezPath::new();
    let mut nums: Vec<f64> = Vec::new();
    for tok in content.split_whitespace() {
        if let Ok(v) = tok.parse::<f64>() {
            nums.push(v);
            continue;
        }
        let n = nums.len();
        match (tok, n) {
            ("m", 2..) => path.move_to((nums[n - 2], nums[n - 1])),
            ("l", 2..) => path.line_to((nums[n - 2], nums[n - 1])),
            ("c", 6..) => path.curve_to((nums[n - 6], nums[n - 5]), (nums[n - 4], nums[n - 3]), (nums[n - 2], nums[n - 1])),
            ("h", _) => path.close_path(),
            _ => {}
        }
        nums.clear();
    }
    path
}

/// A point's own cap and join on a stretch brush show on the canvas, in SVG and PDF (whose paths
/// keep the layer's own coordinates), and after Outline stroke; without them none of it is drawn.
#[test]
fn a_brush_draws_its_points_caps_and_joins_everywhere() {
    // Out of the bend, past where its two halves meet without a join but within the round join;
    // and behind the start, within the round cap.
    let out = Vec2::new(-0.8, 1.6).normalize();
    let join = Point::new(300.0, 400.0) + out * 28.4;
    let cap = Point::new(0.0, 0.0) + Vec2::new(-0.6, -0.8) * 15.0;
    for styled in [false, true] {
        let (mut s, v) = bent_ribbon(styled);
        let want = |w: i32| (w != 0) == styled;
        for (q, what) in [(join, "join"), (cap, "cap")] {
            assert_eq!(alpha(&s, q.x, q.y) == 255, styled, "canvas {what}, styled {styled}");
            assert_eq!(alpha(&s, q.x, q.y) == 0, !styled, "canvas {what}, styled {styled}");
        }
        let doc = s.doc().unwrap();
        let svg = figcraft_svg::export_svg(doc, &[v], &figcraft_svg::SvgOptions::default()).unwrap();
        let d = svg.split(" d=\"").nth(1).and_then(|x| x.split('"').next()).unwrap();
        let svg_path = BezPath::from_svg(d).unwrap();
        let pdf = pdf_paths(&figcraft_pdf::export_nodes_pdf(doc, &[v]).unwrap());
        for (q, what) in [(join, "join"), (cap, "cap")] {
            assert!(want(svg_path.winding(q)), "SVG {what}, styled {styled}");
            assert!(want(pdf.winding(q)), "PDF {what}, styled {styled}");
        }
        s.execute("vector.outlineStroke", &json!({"ids": [v]})).unwrap();
        for (q, what) in [(join, "join"), (cap, "cap")] {
            assert_eq!(alpha(&s, q.x, q.y) == 255, styled, "outlined {what}, styled {styled}");
        }
    }
}
