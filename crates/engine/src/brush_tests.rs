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

/// Saving never replaces a brush by accident: two shapes of one name, or one shape saved stretched
/// and then scattered, make brushes of their own; a name given that is saved already is refused
/// unless `replace` says to replace it.
#[test]
fn saving_a_brush_of_a_name_already_saved_makes_a_new_one() {
    let mut s = Session::new();
    let star = |s: &mut Session, x: i32| {
        id(s.execute("node.create", &json!({"type": "star", "x": x, "y": 0, "width": 40, "height": 40, "name": "Star"})).unwrap())
    };
    let (a, b) = (star(&mut s, 0), star(&mut s, 100));
    let name = |s: &mut Session, p: Value| s.execute("stroke.saveBrush", &p).unwrap()["name"].as_str().unwrap().to_string();
    assert_eq!(name(&mut s, json!({"ids": [a]})), "Star");
    assert_eq!(name(&mut s, json!({"ids": [b]})), "Star 2");
    assert_eq!(name(&mut s, json!({"ids": [a], "scatter": true})), "Star 3");
    let saved = |s: &Session| s.doc().unwrap().brushes.iter().map(|b| (b.name.clone(), b.scatter)).collect::<Vec<_>>();
    let three = vec![("Star".to_string(), false), ("Star 2".to_string(), false), ("Star 3".to_string(), true)];
    assert_eq!(saved(&s), three);
    assert!(s.execute("stroke.saveBrush", &json!({"ids": [b], "name": "Star", "scatter": true})).is_err(), "taken");
    assert_eq!(saved(&s), three, "nothing replaced");
    s.execute("stroke.saveBrush", &json!({"ids": [b], "name": "Star", "scatter": true, "replace": true})).unwrap();
    assert_eq!(saved(&s).first(), Some(&("Star".to_string(), true)), "replaced when asked");
    assert_eq!(saved(&s).len(), 3);
}

/// A star saved as a brush is kept in the file, listed after the built-in ones and drawn along a
/// stroke the same on the canvas and in PNG, SVG and PDF, before and after a save and reopen; the
/// stroke keeps drawing it once the saved brush is deleted.
#[test]
fn a_brush_from_a_star_draws_everywhere_and_survives_a_reopen() {
    use figcraft_doc::ExportFormat;
    let mut s = Session::new();
    let v = line(&mut s);
    let star = id(s.execute("node.create", &json!({"type": "star", "x": 500, "y": 500, "width": 40, "height": 40, "name": "Star"})).unwrap());
    // An open line has no outline to make a brush of, and a built-in id stays the built-in brush.
    assert!(s.execute("stroke.saveBrush", &json!({"ids": [v]})).is_err());
    assert!(s.execute("stroke.saveBrush", &json!({"ids": [star], "name": "dots"})).is_err());
    let saved = s.execute("stroke.saveBrush", &json!({"ids": [star], "scatter": true})).unwrap();
    assert_eq!(saved["name"], "Star");
    let list = s.execute("stroke.brushes", &json!({})).unwrap();
    assert_eq!(list["saved"], json!([{"name": "Star", "scatter": true}]));
    assert_eq!(list["builtIn"].as_array().map(Vec::len), Some(figcraft_pathops::brush::PRESETS.len()));
    s.execute("stroke.brush", &json!({"ids": [v], "preset": "Star", "spacing": 2})).unwrap();

    // Page points over the stroke that the canvas paints fully or not at all, each with whether it is painted.
    let samples = |s: &Session| -> Vec<(Point, bool)> {
        (0..=60)
            .flat_map(|i| (0..=12).map(move |j| Point::new(f64::from(i) * 0.5, f64::from(j) - 6.0)))
            .filter_map(|q| match alpha(s, q.x, q.y) {
                255 => Some((q, true)),
                0 => Some((q, false)),
                _ => None,
            })
            .collect()
    };
    let check = |s: &Session| {
        let doc = s.doc().unwrap();
        let painted = samples(s);
        assert!(painted.iter().any(|(_, p)| *p) && painted.iter().any(|(_, p)| !*p), "a star with gaps around it");
        let svg = String::from_utf8(crate::cmd::file::export_bytes(doc, &[v], ExportFormat::Svg, 1.0).unwrap()).unwrap();
        let d = svg.split(" d=\"").nth(1).and_then(|x| x.split('"').next()).unwrap();
        let svg_path = BezPath::from_svg(d).unwrap();
        let pdf = pdf_paths(&crate::cmd::file::export_bytes(doc, &[v], ExportFormat::Pdf, 1.0).unwrap());
        for (q, p) in &painted {
            // `alpha` reads the pixel whose top-left corner is `q`.
            let centre = *q + Vec2::new(0.5, 0.5);
            assert_eq!(svg_path.winding(centre) != 0, *p, "SVG at {centre:?}");
            assert_eq!(pdf.winding(centre) != 0, *p, "PDF at {centre:?}");
        }
        // The PNG covers as much as the SVG's stars (spaced apart, so their areas add up).
        let png = image::load_from_memory(&crate::cmd::file::export_bytes(doc, &[v], ExportFormat::Png, 1.0).unwrap()).unwrap().to_rgba8();
        let covered: f64 = png.pixels().map(|p| f64::from(p[3]) / 255.0).sum();
        let area = svg_path.area().abs();
        assert!((covered - area).abs() < area * 0.05, "PNG {covered} against {area}");
        painted
    };
    let before = check(&s);
    // Not the dots it is fitted like: the star leaves gaps a dot covers.
    let mut dots = Session::new();
    let d = line(&mut dots);
    dots.execute("stroke.brush", &json!({"ids": [d], "preset": "dots", "spacing": 2})).unwrap();
    let count = |v: &[(Point, bool)]| v.iter().filter(|(_, p)| *p).count();
    assert!(count(&samples(&dots)) > count(&before), "a star covers less than a dot");

    // Saved and reopened: the brush is still listed and the stroke draws the same.
    let bytes = crate::cmd::file::file_bytes(s.ds().unwrap()).unwrap();
    let (doc, _) = figcraft_format::load_bytes(&bytes).unwrap();
    let mut back = Session::with_document(doc);
    assert_eq!(back.execute("stroke.brushes", &json!({})).unwrap()["saved"], list["saved"]);
    assert_eq!(check(&back), before);
    // Deleting the saved brush leaves the strokes drawn with it as they are.
    back.execute("stroke.deleteBrush", &json!({"name": "Star"})).unwrap();
    assert!(back.execute("stroke.deleteBrush", &json!({"name": "Star"})).is_err());
    assert!(back.execute("stroke.brush", &json!({"ids": [v], "preset": "Star"})).is_err(), "no longer saved");
    assert_eq!(check(&back), before);
}

/// A vector's filled areas make the brush by their own fill rules: an even-odd square with a square
/// inside keeps its hole. Text and lines make no brush.
#[test]
fn a_brush_keeps_the_holes_of_a_vectors_filled_areas() {
    let mut s = Session::new();
    let v = id(s
        .execute("vector.create", &json!({"path": "M0 0 L100 0 L100 100 L0 100 Z M30 30 L70 30 L70 70 L30 70 Z", "x": 0, "y": 0, "name": "Ring"}))
        .unwrap());
    let shape = |s: &mut Session, even_odd: bool| {
        let rule = if even_odd { figcraft_doc::WindingRule::EvenOdd } else { figcraft_doc::WindingRule::NonZero };
        if let NodeKind::Vector { network } = &mut s.doc_mut().unwrap().get_mut(v).unwrap().kind {
            for r in &mut network.regions {
                r.winding = rule;
            }
        }
        s.execute("stroke.saveBrush", &json!({"ids": [v], "name": "Ring", "replace": true})).unwrap();
        let saved = s.doc().unwrap().brushes.iter().find(|b| b.name == "Ring").cloned().unwrap();
        let brush = figcraft_doc::Brush { custom: Some(Box::new(saved)), ..figcraft_doc::Brush::new("Ring") };
        figcraft_pathops::brush::unit(&brush).unwrap().1
    };
    // Brush units: the square spans x 0..1 and y -0.5..0.5, the inner one x 0.3..0.7 and y -0.2..0.2.
    let (ring, solid) = (shape(&mut s, true), shape(&mut s, false));
    assert_ne!(ring.winding(Point::new(0.1, 0.0)), 0);
    assert_eq!(ring.winding(Point::new(0.5, 0.0)), 0, "the even-odd hole stays a hole");
    assert_ne!(solid.winding(Point::new(0.5, 0.0)), 0, "non-zero fills it");
    // Each square an area of its own: without paints of their own the layer fills them together by
    // one rule, so the inner one still cuts a hole in the outer.
    if let NodeKind::Vector { network } = &mut s.doc_mut().unwrap().get_mut(v).unwrap().kind {
        let r = network.regions.remove(0);
        assert_eq!(r.loops.len(), 2);
        network.regions = r.loops.iter().map(|l| figcraft_doc::Region { loops: vec![l.clone()], ..r.clone() }).collect();
    }
    let (ring, solid) = (shape(&mut s, true), shape(&mut s, false));
    assert_eq!(ring.winding(Point::new(0.5, 0.0)), 0, "two even-odd areas: the hole stays a hole");
    assert_ne!(ring.winding(Point::new(0.1, 0.0)), 0);
    assert_ne!(solid.winding(Point::new(0.5, 0.0)), 0, "non-zero fills it");

    let text = id(s.execute("text.create", &json!({"x": 0, "y": 200, "text": "Brush"})).unwrap());
    let line = id(s.execute("vector.create", &json!({"path": "M0 0 L100 0", "x": 0, "y": 300})).unwrap());
    for layer in [text, line] {
        assert!(s.execute("stroke.saveBrush", &json!({"ids": [layer], "name": "Nope"})).is_err());
    }
}

/// The brush shape a vector layer `v` saves as, in brush units (stretched).
fn saved_unit(s: &mut Session, v: NodeId) -> BezPath {
    s.execute("stroke.saveBrush", &json!({"ids": [v], "name": "Test", "replace": true})).unwrap();
    let saved = s.doc().unwrap().brushes.iter().find(|b| b.name == "Test").cloned().unwrap();
    figcraft_pathops::brush::unit(&figcraft_doc::Brush { custom: Some(Box::new(saved)), ..figcraft_doc::Brush::new("Test") }).unwrap().1
}

/// A hole far narrower than a document unit in a tiny vector stays a hole: scaled to brush size
/// it is a tenth of the brush wide.
#[test]
fn a_narrow_hole_in_a_small_vector_stays_in_its_brush() {
    let mut s = Session::new();
    let path = "M0 0 L0.01 0 L0.01 0.01 L0 0.01 Z M0.0046 0.001 L0.0054 0.001 L0.0054 0.009 L0.0046 0.009 Z";
    let v = id(s.execute("vector.create", &json!({"path": path, "x": 0, "y": 0})).unwrap());
    if let NodeKind::Vector { network } = &mut s.doc_mut().unwrap().get_mut(v).unwrap().kind {
        for r in &mut network.regions {
            r.winding = figcraft_doc::WindingRule::EvenOdd;
        }
    }
    let unit = saved_unit(&mut s, v);
    assert_ne!(unit.winding(Point::new(0.2, 0.0)), 0, "the square");
    assert_eq!(unit.winding(Point::new(0.5, 0.0)), 0, "the hole");
}

/// Areas painted with nothing that shows (hidden, at no opacity, or a colour with no alpha) are
/// no part of the brush;
/// a vector whose areas show nothing at all makes no brush.
#[test]
fn transparent_areas_are_left_out_of_a_brush() {
    use figcraft_color::{Color, Paint};
    let mut s = Session::new();
    let path = "M0 0 L40 0 L40 100 L0 100 Z M60 0 L100 0 L100 100 L60 100 Z";
    let v = id(s.execute("vector.create", &json!({"path": path, "x": 0, "y": 0})).unwrap());
    let clear = Paint { opacity: 0.0, ..Paint::solid(Color::BLACK) };
    let hidden = Paint { visible: false, ..Paint::solid(Color::BLACK) };
    // On and at full opacity, but its colour has no alpha.
    let no_alpha = Paint { kind: figcraft_color::PaintKind::Solid { color: Color::new(0.0, 0.0, 0.0, 0.0) }, ..Paint::solid(Color::BLACK) };
    let set = |s: &mut Session, fills: Vec<Paint>, right: Option<Vec<Paint>>| {
        let n = s.doc_mut().unwrap().get_mut(v).unwrap();
        n.fills = fills;
        let NodeKind::Vector { network } = &mut n.kind else { panic!("a vector") };
        let r = network.regions.iter().find(|r| r.loops.len() == 2).cloned();
        if let Some(r) = r {
            network.regions = r.loops.iter().map(|l| figcraft_doc::Region { loops: vec![l.clone()], ..r.clone() }).collect();
        }
        // The right square (x 60..100) has paints of its own.
        let first_x = |r: &figcraft_doc::Region| {
            let seg = r.loops.first().and_then(|l| l.first()).and_then(|k| network.segments.get(*k));
            seg.and_then(|seg| network.vertices.get(seg.a)).map_or(0.0, |p| p.x)
        };
        let right_side = network.regions.iter().position(|r| first_x(r) > 50.0);
        let k = right_side.expect("the right square is an area of its own");
        network.regions[k].fills = right;
    };
    for paint in [clear, hidden, no_alpha] {
        set(&mut s, vec![Paint::solid(Color::BLACK)], Some(vec![paint.clone()]));
        let unit = saved_unit(&mut s, v);
        // Fitted to the left square alone, which then spans the whole brush, gap and all.
        assert_ne!(unit.winding(Point::new(0.5, 0.0)), 0, "only the left square is fitted, {paint:?}");
        // Nothing that shows anywhere: no brush.
        set(&mut s, vec![paint.clone()], None);
        assert!(s.execute("stroke.saveBrush", &json!({"ids": [v], "name": "Nothing"})).is_err(), "{paint:?}");
        assert!(!s.doc().unwrap().brushes.iter().any(|b| b.name == "Nothing"));
    }
}

/// A name made from a long layer name, cut where a space falls, comes back without the space, so
/// passing it back with `replace` replaces that brush rather than saving another.
#[test]
fn a_name_cut_from_a_long_layer_name_round_trips() {
    let mut s = Session::new();
    let name = format!("{} {}", "a".repeat(figcraft_doc::MAX_BRUSH_NAME - 7), "b".repeat(20));
    let star = id(s.execute("node.create", &json!({"type": "star", "x": 0, "y": 0, "width": 40, "height": 40, "name": name})).unwrap());
    let saved = s.execute("stroke.saveBrush", &json!({"ids": [star]})).unwrap()["name"].as_str().unwrap().to_string();
    assert_eq!(saved, saved.trim(), "{saved:?}");
    s.execute("stroke.saveBrush", &json!({"ids": [star], "name": saved, "scatter": true, "replace": true})).unwrap();
    let brushes = &s.doc().unwrap().brushes;
    assert_eq!(brushes.iter().map(|b| (b.name.as_str(), b.scatter)).collect::<Vec<_>>(), [(saved.as_str(), true)]);
}

/// Options that can't be read are refused rather than read as their defaults: nothing is saved or
/// replaced.
#[test]
fn malformed_save_brush_options_are_refused() {
    let mut s = Session::new();
    let star = id(s.execute("node.create", &json!({"type": "star", "x": 0, "y": 0, "width": 40, "height": 40, "name": "Star"})).unwrap());
    s.execute("stroke.saveBrush", &json!({"ids": [star], "name": "Sparkle", "scatter": true})).unwrap();
    let before = s.doc().unwrap().brushes.clone();
    for bad in [
        json!({"ids": [star], "name": "Sparkle", "replace": true, "scatter": "sometimes"}),
        json!({"ids": [star], "name": "Sparkle", "replace": "please"}),
        json!({"ids": [star], "name": {"text": "Other"}}),
        json!({"ids": [star], "name": 7}),
    ] {
        assert!(s.execute("stroke.saveBrush", &bad).is_err(), "{bad}");
        assert_eq!(s.doc().unwrap().brushes, before, "{bad}");
    }
    // Left out or null, an option takes its default.
    s.execute("stroke.saveBrush", &json!({"ids": [star], "name": null, "scatter": null})).unwrap();
    assert_eq!(s.doc().unwrap().brushes.last().map(|b| (b.name.as_str(), b.scatter)), Some(("Star", false)));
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
