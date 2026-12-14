use super::*;
use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, Effect, NodeKind, Region, Segment, VectorNetwork, Vertex, WindingRule};

#[test]
fn export_basic_shapes() {
    let mut d = Document::new("t");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "Card", 0.0, 0.0, 200.0, 100.0).unwrap();
    let r = d.create(f, NodeKind::Rectangle, "R", 10.0, 10.0, 50.0, 50.0).unwrap();
    d.get_mut(r).unwrap().fills = vec![Paint::solid(Color::from_hex("FF0000").unwrap())];
    d.get_mut(r).unwrap().effects.push(Effect::drop_shadow());
    let svg = export_svg(&d, &[f], &SvgOptions::default()).unwrap();
    assert!(svg.starts_with("<svg width=\"200\" height=\"100\""));
    assert!(svg.contains("#FF0000"));
    assert!(svg.contains("<filter"));
    assert!(svg.contains("clip-path"));
    // Round-trip through import.
    let mut d2 = Document::new("t2");
    let p2 = d2.first_page().unwrap();
    let frame = import_svg(&mut d2, svg.as_bytes(), p2, 0.0, 0.0, "Imported").unwrap();
    assert!(!d2.subtree(frame).is_empty());
    assert!(d2.validate().is_empty());
}

#[test]
fn export_vector_region_paints_independently() {
    let mut d = Document::new("regions");
    let p = d.first_page().unwrap();
    let network = VectorNetwork {
        vertices: [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0), (10.0, 0.0), (20.0, 0.0), (20.0, 10.0), (10.0, 10.0)]
            .into_iter()
            .map(|(x, y)| Vertex::new(x, y))
            .collect(),
        segments: (0..8).map(|i| Segment::line(i, (i + 1) % 4 + (i / 4) * 4)).collect(),
        regions: vec![
            Region {
                loops: vec![vec![0, 1, 2, 3]],
                winding: WindingRule::NonZero,
                fills: Some(vec![Paint::solid(Color::from_hex("FF0000").unwrap())]),
                ..Default::default()
            },
            Region {
                loops: vec![vec![4, 5, 6, 7]],
                winding: WindingRule::NonZero,
                fills: Some(vec![Paint::solid(Color::from_hex("0000FF").unwrap())]),
                ..Default::default()
            },
            Region { loops: vec![vec![0, 1, 2, 3]], winding: WindingRule::NonZero, fills: Some(Vec::new()), ..Default::default() },
        ],
    };
    let id = d.create(p, NodeKind::Vector { network: network.into() }, "V", 0.0, 0.0, 20.0, 10.0).unwrap();
    let svg = export_svg(&d, &[id], &SvgOptions::default()).unwrap();
    assert!(svg.contains("#FF0000") && svg.contains("#0000FF"), "{svg}");
    assert_eq!(svg.matches("<path ").count(), 2, "empty region emits no path");
}

#[test]
fn import_rejects_garbage() {
    let mut d = Document::new("t");
    let p = d.first_page().unwrap();
    assert!(import_svg(&mut d, b"not svg", p, 0.0, 0.0, "x").is_err());
}

#[test]
fn region_gradient_export_keeps_the_original_paint_box() {
    use figcraft_color::{Gradient, GradientKind};
    use figcraft_doc::RegionPaintSpace;
    use figcraft_geom::{Affine, Rect, Shape};
    let mut d = Document::new("region gradient");
    let page = d.first_page().unwrap();
    let mut network = VectorNetwork::from_path(&Rect::new(20.0, 10.0, 80.0, 40.0).to_path(0.1));
    network.regions[0].fills = Some(vec![Paint::gradient(Gradient::default_for(GradientKind::Linear, Color::BLACK))]);
    network.regions[0].paint_space = Some(RegionPaintSpace { width: 60.0, height: 30.0, transform: Affine::translate((20.0, 10.0)) });
    let id = d.create(page, NodeKind::Vector { network: network.into() }, "V", 0.0, 0.0, 120.0, 100.0).unwrap();
    let svg = export_svg(&d, &[id], &SvgOptions::default()).unwrap();
    assert!(svg.contains("x1=\"30\" y1=\"0\" x2=\"30\" y2=\"30\""), "{svg}");
}

#[test]
fn import_gradient_and_groups() {
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
      <defs><linearGradient id="g"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient></defs>
      <g id="grp"><rect x="10" y="10" width="30" height="30" fill="url(#g)" stroke="#000" stroke-width="2"/></g>
      <circle cx="70" cy="25" r="20" fill="#0f0" fill-opacity="0.5"/></svg>"##;
    let mut d = Document::new("t");
    let p = d.first_page().unwrap();
    let f = import_svg(&mut d, svg, p, 0.0, 0.0, "x").unwrap();
    let kinds: Vec<&str> = d.subtree(f).iter().map(|i| d.node(*i).unwrap().kind.type_name()).collect();
    assert!(kinds.contains(&"GROUP"));
    assert!(kinds.contains(&"RECTANGLE") && kinds.contains(&"ELLIPSE"), "{kinds:?}");
}

/// #325: a frame with children inside a clipping frame keeps its own paint inside the clip. The
/// clip path is in page coordinates, so it must sit on a group around the transformed path, never
/// on the path itself (where it would be read after the path's transform, offset by it).
#[test]
fn nested_frame_paint_is_clipped_in_page_space() {
    let mut d = Document::new("t");
    let p = d.first_page().unwrap();
    let page = d.create(p, NodeKind::Frame, "Page", 0.0, 0.0, 400.0, 300.0).unwrap();
    d.get_mut(page).unwrap().fills = vec![Paint::solid(Color::from_hex("FFFFFF").unwrap())];
    let card = d.create(page, NodeKind::Frame, "Card", 40.0, 60.0, 300.0, 120.0).unwrap();
    let c = d.get_mut(card).unwrap();
    c.fills = vec![Paint::solid(Color::from_hex("DDDDDD").unwrap())];
    c.corners.radii = [12.0; 4];
    c.clip = true;
    let badge = d.create(card, NodeKind::Frame, "Badge", 200.0, 40.0, 80.0, 40.0).unwrap();
    let b = d.get_mut(badge).unwrap();
    b.fills = vec![Paint::solid(Color::from_hex("1E6F8E").unwrap())];
    b.strokes = vec![Paint::solid(Color::from_hex("AA0000").unwrap())];
    b.stroke.weight = 2.0;
    let dot = d.create(badge, NodeKind::Rectangle, "Dot", 10.0, 10.0, 20.0, 20.0).unwrap();
    d.get_mut(dot).unwrap().fills = vec![Paint::solid(Color::from_hex("FFFFFF").unwrap())];
    for simplify_stroke in [true, false] {
        let svg = export_svg(&d, &[page], &SvgOptions { simplify_stroke, ..SvgOptions::default() }).unwrap();
        for tag in svg.split('<').filter(|t| t.contains(" clip-path=")) {
            assert!(!tag.contains(" transform="), "clip-path on a transformed element: <{tag}\n{svg}");
        }
        // The card's clip: its rounded outline starts after the top-left radius.
        let def = svg.find("<path d=\"M52 60").unwrap();
        let open = svg[..def].rfind("<clipPath id=\"").unwrap() + "<clipPath id=\"".len();
        let card_clip = &svg[open..open + svg[open..].find('"').unwrap()];
        let wrapped = format!("<g clip-path=\"url(#{card_clip})\">");
        for color in ["#1E6F8E", "#AA0000"] {
            let at = svg.find(color).unwrap_or_else(|| panic!("{color} missing\n{svg}"));
            let path = svg[..at].rfind("<path").unwrap();
            assert!(svg[..path].ends_with(&wrapped), "{color} not in the card's clip\n{svg}");
        }
    }
}

/// "ab" in black with a green second character, as outlines and as live text.
fn two_colour_text() -> (Document, figcraft_doc::NodeId) {
    use figcraft_doc::{StyleRun, TextData};
    figcraft_text::scan_system_fonts();
    let mut d = Document::new("t");
    let page = d.first_page().unwrap();
    let mut text = TextData::new("ab");
    text.style.font_size = 24.0;
    let mut style = text.style.clone();
    style.fills = Some(vec![Paint::solid(Color::from_hex("00FF00").unwrap())]);
    text.runs.push(StyleRun { start: 1, end: 2, style });
    text.normalize();
    let id = d.create(page, NodeKind::Text(text.into()), "Text", 0.0, 0.0, 100.0, 40.0).unwrap();
    d.get_mut(id).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    (d, id)
}

#[test]
fn text_run_fill_survives_outlined_export() {
    let (d, id) = two_colour_text();
    let svg = export_svg(&d, &[id], &SvgOptions { outline_text: true, ..SvgOptions::default() }).unwrap();
    assert!(svg.contains("#000000") && svg.contains("#00FF00"), "{svg}");
    assert_eq!(svg.matches("<path ").count(), 2, "{svg}");
}

#[test]
fn a_dynamic_text_stroke_wobbles_as_the_canvas_strokes_it_a_style_at_a_time() {
    for frequency in [20.0, 100.0] {
        let (mut d, id) = two_colour_text();
        let n = d.get_mut(id).unwrap();
        n.strokes = vec![Paint::solid(Color::from_hex("FF0000").unwrap())];
        n.stroke.dynamic = Some(Box::new(figcraft_doc::DynamicStroke { frequency, wiggle: 2.0, smoothing: 0.5 }));
        // Centred in a taller box, so the layout sits lower in the layer.
        n.height = 80.0;
        if let NodeKind::Text(t) = &mut n.kind {
            t.auto_resize = figcraft_doc::TextAutoResize::None;
            t.align_v = figcraft_doc::TextAlignV::Middle;
        }
        let n = d.node(id).unwrap();
        let svg = export_svg(&d, &[id], &SvgOptions { outline_text: true, ..SvgOptions::default() }).unwrap();
        // An element's attribute (the first follows "<path ", split away).
        let attr = |p: &str, name: &str| format!(" {p}").split(&format!(" {name}=\"")).nth(1).and_then(|s| s.split('"').next()).map(str::to_owned);
        let strokes: Vec<&str> = svg.split("<path ").filter(|p| p.contains("#FF0000")).collect();
        let written: Vec<String> = strokes.iter().filter_map(|p| attr(p, "d")).collect();
        // The canvas strokes each style's glyphs in the layout's space, in style order, then moves
        // them down.
        let (layout, dy) = figcraft_text::layout_node(n).unwrap();
        assert!(dy > 1.0, "the layout sits lower: {dy}");
        let styles: std::collections::BTreeSet<usize> = layout.glyphs.iter().map(|g| g.style).collect();
        assert!(styles.len() > 1, "mixed styles");
        let drawn: Vec<String> = styles
            .iter()
            .map(|k| {
                let mut glyphs = BezPath::new();
                layout.glyphs.iter().filter(|g| g.style == *k).for_each(|g| glyphs.extend(g.path()));
                path_d(&figcraft_render::draw::stroke_area(n, &glyphs, true))
            })
            .collect();
        assert_eq!(written, drawn, "frequency {frequency}");
        // Moved down by the layout's offset in the transform, so its paint moves with it.
        let matrix =
            |m: String| -> Vec<f64> { m.trim_start_matches("matrix(").trim_end_matches(')').split(' ').map(|v| v.parse().unwrap()).collect() };
        let fill = svg.split("<path ").find(|p| p.contains("#000000")).and_then(|p| attr(p, "transform")).map(matrix).unwrap();
        for s in &strokes {
            let m = attr(s, "transform").map(matrix).unwrap();
            assert!((m[5] - fill[5] - dy).abs() < 1e-3 && m[..5] == fill[..5], "{m:?} against {fill:?} and {dy}");
        }
    }
}

#[test]
fn text_run_fill_survives_live_text_export() {
    let (d, id) = two_colour_text();
    let svg = export_svg(&d, &[id], &SvgOptions { outline_text: false, ..SvgOptions::default() }).unwrap();
    assert!(svg.contains("#000000"), "{svg}");
    assert!(svg.contains("fill=\"#00FF00\"") && svg.contains(">b</tspan>") && svg.contains(">a</tspan>"), "{svg}");
}

#[test]
fn title_case_does_not_restart_words_across_fill_runs_in_live_text() {
    use figcraft_doc::{StyleRun, TextCase, TextData};
    figcraft_text::scan_system_fonts();
    let mut d = Document::new("t");
    let page = d.first_page().unwrap();
    let mut text = TextData::new("hello");
    text.style.font_size = 24.0;
    text.style.case = TextCase::Title;
    let mut style = text.style.clone();
    style.fills = Some(vec![Paint::solid(Color::from_hex("00FF00").unwrap())]);
    text.runs.push(StyleRun { start: 2, end: 3, style });
    text.normalize();
    let id = d.create(page, NodeKind::Text(text.into()), "Text", 0.0, 0.0, 200.0, 40.0).unwrap();
    d.get_mut(id).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    let svg = export_svg(&d, &[id], &SvgOptions { outline_text: false, ..SvgOptions::default() }).unwrap();
    assert!(svg.contains(">He</tspan>") && svg.contains(">l</tspan>") && svg.contains(">lo</tspan>"), "{svg}");
}

/// Control characters in text (a pasted vertical-tab soft break, U+0001) are not allowed in XML:
/// live-text export must leave them out so the SVG still parses, for plain and per-run spans.
#[test]
fn live_text_export_drops_xml_forbidden_control_characters() {
    use figcraft_doc::{StyleRun, TextData};
    figcraft_text::scan_system_fonts();
    for styled in [false, true] {
        let mut d = Document::new("t");
        let page = d.first_page().unwrap();
        let mut text = TextData::new("line one\u{b}line two\u{1}");
        text.style.font_size = 24.0;
        if styled {
            let mut style = text.style.clone();
            style.fills = Some(vec![Paint::solid(Color::from_hex("00FF00").unwrap())]);
            text.runs.push(StyleRun { start: 5, end: 12, style });
            text.normalize();
        }
        let id = d.create(page, NodeKind::Text(text.into()), "Text", 0.0, 0.0, 600.0, 40.0).unwrap();
        d.get_mut(id).unwrap().fills = vec![Paint::solid(Color::BLACK)];
        let svg = export_svg(&d, &[id], &SvgOptions { outline_text: false, ..SvgOptions::default() }).unwrap();
        assert!(!svg.contains('\u{b}') && !svg.contains('\u{1}'), "{svg:?}");
        assert!(svg.contains("line") && svg.contains("two"), "{svg}");
        let mut d2 = Document::new("t2");
        let p2 = d2.first_page().unwrap();
        assert!(import_svg(&mut d2, svg.as_bytes(), p2, 0.0, 0.0, "x").is_ok(), "{svg:?}");
    }
}

/// #1124: a font family and a layer name (written as an id) with characters XML forbids leave them
/// out too, whatever text itself does, so the file parses.
#[test]
fn ids_and_font_families_drop_xml_forbidden_control_characters() {
    use figcraft_doc::TextData;
    figcraft_text::scan_system_fonts();
    let forbidden = ['\u{0}', '\u{1}', '\u{8}', '\u{b}', '\u{c}', '\u{e}', '\u{1f}', '\u{fffe}', '\u{ffff}'];
    let junk: String = forbidden.iter().flat_map(|c| ['x', *c]).collect();
    let mut d = Document::new("t");
    let page = d.first_page().unwrap();
    let mut text = TextData::new(format!("a{junk}b"));
    text.style.font_size = 24.0;
    text.style.font_family = format!("Font{junk}<&\"");
    let id = d.create(page, NodeKind::Text(text.into()), &format!("Layer{junk}"), 0.0, 0.0, 600.0, 40.0).unwrap();
    d.get_mut(id).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    let svg = export_svg(&d, &[id], &SvgOptions { outline_text: false, include_ids: true, ..SvgOptions::default() }).unwrap();
    assert!(!svg.contains(forbidden), "{svg:?}");
    assert!(svg.contains("font-family=\"Fontxxxxxxxxx&lt;&amp;&quot;\""), "{svg}");
    let mut d2 = Document::new("t2");
    let p2 = d2.first_page().unwrap();
    assert!(import_svg(&mut d2, svg.as_bytes(), p2, 0.0, 0.0, "x").is_ok(), "{svg:?}");
}

#[test]
fn side_strokes_on_rounded_corners_export_as_their_area() {
    // border-l-4 rounded-r-lg: the stroke path is the 4 px bar (60 px tall), drawn even-odd.
    use figcraft_geom::Shape;
    let mut d = Document::new("t");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "F", 0.0, 0.0, 120.0, 60.0).unwrap();
    let n = d.get_mut(f).unwrap();
    n.corners.radii = [0.0, 8.0, 8.0, 0.0];
    n.strokes = vec![Paint::solid(Color::from_hex("FF0000").unwrap())];
    n.stroke.align = figcraft_doc::StrokeAlign::Inside;
    n.stroke.sides = Some([0.0, 0.0, 0.0, 4.0]);
    // The side weight alone paints the bar, whatever the overall weight (#3572).
    for weight in [1.0, 0.0] {
        d.get_mut(f).unwrap().stroke.weight = weight;
        let svg = export_svg(&d, &[f], &SvgOptions::default()).unwrap();
        let stroke = svg.split("<path").find(|e| e.contains("#FF0000")).unwrap();
        assert!(stroke.contains("fill-rule=\"evenodd\""), "{stroke}");
        let data = stroke.split("d=\"").nth(1).and_then(|s| s.split('"').next()).unwrap();
        let area = figcraft_geom::BezPath::from_svg(data).unwrap().area().abs();
        assert!((area - 240.0).abs() < 0.01, "{area}");
    }
}

#[test]
fn point_joins_equal_to_the_layer_join_keep_a_plain_stroke() {
    use figcraft_doc::{StrokeJoin, VectorNetwork};
    use figcraft_geom::kurbo::Point;
    let svg_with = |join: StrokeJoin| {
        let mut network = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(50.0, 50.0), Point::new(100.0, 0.0)], false);
        for v in &mut network.vertices {
            v.join = Some(StrokeJoin::Miter);
        }
        if let Some(v) = network.vertices.get_mut(1) {
            v.join = Some(join);
        }
        let mut d = Document::new("t");
        let p = d.first_page().unwrap();
        let v = d.create(p, NodeKind::Vector { network: network.into() }, "V", 0.0, 0.0, 100.0, 50.0).unwrap();
        let n = d.get_mut(v).unwrap();
        n.strokes = vec![Paint::solid(Color::from_hex("000000").unwrap())];
        n.stroke.weight = 2.0;
        n.stroke.join = StrokeJoin::Miter;
        export_svg(&d, &[v], &SvgOptions::default()).unwrap()
    };
    assert!(svg_with(StrokeJoin::Miter).contains("stroke-width=\"2\""), "equal joins stay a stroke");
    assert!(!svg_with(StrokeJoin::Round).contains("stroke-width="), "a differing join is drawn as an outline");
}

#[test]
fn a_brush_stroke_exports_its_points_caps_and_joins() {
    use figcraft_doc::{Brush, StrokeCap, StrokeJoin, VectorNetwork};
    use figcraft_geom::kurbo::Point;
    let svg_with = |styled: bool| {
        let mut network = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(30.0, 40.0), Point::new(130.0, 40.0)], false);
        if styled {
            network.vertices[0].cap = Some(StrokeCap::Round);
            network.vertices[1].join = Some(StrokeJoin::Round);
        }
        let mut d = Document::new("t");
        let p = d.first_page().unwrap();
        let v = d.create(p, NodeKind::Vector { network: network.into() }, "V", 0.0, 0.0, 130.0, 40.0).unwrap();
        let n = d.get_mut(v).unwrap();
        n.strokes = vec![Paint::solid(Color::from_hex("000000").unwrap())];
        n.stroke.weight = 10.0;
        n.stroke.brush = Some(Brush::new("ribbon"));
        export_svg(&d, &[v], &SvgOptions::default()).unwrap()
    };
    assert_ne!(svg_with(true), svg_with(false));
}

#[test]
fn unique_id_is_linear_for_repeated_names() {
    let d = Document::new("t");
    let opts = SvgOptions::default();
    let mut w = W {
        doc: &d,
        roots: &[],
        page: Affine::IDENTITY,
        defs: SvgWriter::fragment(),
        body: SvgWriter::fragment(),
        next: 0,
        opts: &opts,
        mask: None,
        clip: None,
        used_ids: Default::default(),
        next_suffix: Default::default(),
        images: Default::default(),
    };
    assert_eq!(w.unique_id("a"), "a");
    assert_eq!(w.unique_id("a_3"), "a_3");
    assert_eq!(w.unique_id("a"), "a_2");
    assert_eq!(w.unique_id("a"), "a_4");
    // Unique as written, without what XML leaves out.
    assert_eq!(w.unique_id("b\u{fffe}"), "b");
    assert_eq!(w.unique_id("b\u{ffff}"), "b_2");
    let start = std::time::Instant::now();
    for _ in 0..30_000 {
        w.unique_id("Rectangle");
    }
    assert_eq!(w.unique_id("Rectangle"), "Rectangle_30001");
    assert!(start.elapsed() < std::time::Duration::from_secs(2), "unique_id is quadratic: {:?}", start.elapsed());
}

#[test]
fn layer_ids_never_clash_with_generated_ids() {
    let mut d = Document::new("t");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "clip1", 0.0, 0.0, 100.0, 100.0).unwrap();
    d.get_mut(f).unwrap().clip = true;
    d.create(f, NodeKind::Rectangle, "R", 0.0, 0.0, 50.0, 50.0).unwrap();
    let svg = export_svg(&d, &[f], &SvgOptions { include_ids: true, ..SvgOptions::default() }).unwrap();
    assert_eq!(svg.matches("id=\"clip1\"").count(), 1, "{svg}");
}

#[test]
fn a_filled_open_curve_is_closed_for_its_fill() {
    // SVG fills an open subpath as if closed: one curve and the line back enclose an area.
    let mut d = Document::new("t");
    let p = d.first_page().unwrap();
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50"><path fill="#000000" d="M0 0C0 50 100 50 100 0"/></svg>"##;
    import_svg(&mut d, svg.as_bytes(), p, 0.0, 0.0, "x").unwrap();
    let loops = |n: &figcraft_doc::Node| match &n.kind {
        NodeKind::Vector { network } => network.regions.iter().map(|r| r.loops.len()).sum::<usize>(),
        _ => 0,
    };
    assert_eq!(d.nodes().map(loops).sum::<usize>(), 1);
}

#[test]
fn matrix_keeps_small_scale_precision() {
    assert_eq!(matrix(Affine::scale(0.0375)), "matrix(0.0375 0 0 0.0375 0 0)");
    assert_eq!(matrix(Affine::scale(0.0001)), "matrix(0.0001 0 0 0.0001 0 0)");
}

#[test]
fn matrix_snaps_rotation_noise_and_tiny_values() {
    let r = Affine::rotate(std::f64::consts::FRAC_PI_2);
    assert_eq!(matrix(r), "matrix(0 1 -1 0 0 0)");
    assert_eq!(matrix(Affine::scale(1e-320)), "matrix(0 0 0 0 0 0)");
}

/// A dashed stroke's `<path>`s in `svg`, each as (dash pattern, dash offset).
fn dash_attrs(svg: &str) -> Vec<(String, Option<String>)> {
    let attr = |e: &str, name: &str| e.split(&format!(" {name}=\"")).nth(1).and_then(|r| r.split('"').next()).map(str::to_string);
    svg.split("<path").filter_map(|e| Some((attr(e, "stroke-dasharray")?, attr(e, "stroke-dashoffset")))).collect()
}

/// A page with one centred dashed stroke along `network`'s path or around a rectangle.
fn dashed(kind: NodeKind, dashes: Vec<f64>) -> String {
    let mut d = Document::new("dashes");
    let p = d.first_page().unwrap();
    let n = d.create(p, kind, "Dashed", 0.0, 0.0, 100.0, 50.0).unwrap();
    let node = d.get_mut(n).unwrap();
    node.fills.clear();
    node.strokes = vec![Paint::solid(Color::from_hex("000000").unwrap())];
    node.stroke.align = figcraft_doc::StrokeAlign::Center;
    node.stroke.dashes = dashes;
    export_svg(&d, &[n], &SvgOptions { simplify_stroke: true, ..SvgOptions::default() }).unwrap()
}

/// A dash offset written out comes back as the same offset, on a closed rectangle and an open line,
/// with round caps (where an offset into a gap can't be written into the pattern itself).
#[test]
fn a_dash_offset_survives_export_and_import() {
    for kind in [NodeKind::Rectangle, NodeKind::Line] {
        for offset in [3.0, 13.0, -4.0, -5.0, 15.0] {
            let mut d = Document::new("dash offset");
            let p = d.first_page().unwrap();
            let h = if kind == NodeKind::Line { 0.0 } else { 60.0 };
            let n = d.create(p, kind.clone(), "Shape", 0.0, 0.0, 100.0, h).unwrap();
            let node = d.get_mut(n).unwrap();
            node.strokes = vec![Paint::solid(Color::from_hex("000000").unwrap())];
            node.stroke.align = figcraft_doc::StrokeAlign::Center;
            (node.stroke.cap_start, node.stroke.cap_end) = (figcraft_doc::StrokeCap::Round, figcraft_doc::StrokeCap::Round);
            (node.stroke.dashes, node.stroke.dash_offset) = (vec![10.0, 10.0], offset);
            let svg = export_svg(&d, &[n], &SvgOptions { simplify_stroke: true, ..SvgOptions::default() }).unwrap();
            let mut d2 = Document::new("t");
            let p2 = d2.first_page().unwrap();
            let f = import_svg(&mut d2, svg.as_bytes(), p2, 0.0, 0.0, "x").unwrap();
            let back = d2.subtree(f).into_iter().filter_map(|i| d2.node(i)).find(|n| !n.strokes.is_empty()).expect("a stroked layer");
            assert_eq!(back.stroke.dashes, vec![10.0, 10.0], "{kind:?} {offset}: {svg}");
            assert!(
                (back.stroke.dash_offset - f64::rem_euclid(offset, 20.0)).abs() < 1e-3,
                "{kind:?} {offset}: {} from {svg}",
                back.stroke.dash_offset
            );
        }
    }
}

/// Two overlapping loops of one translucent stroke with dashes on corners are painted once, as the
/// canvas paints them: one outline, not an element per loop whose overlaps would darken.
#[test]
fn overlapping_corner_dashed_loops_export_as_one_outline() {
    let square = |x: f64| [Vertex::new(x, 0.0), Vertex::new(x + 60.0, 0.0), Vertex::new(x + 60.0, 60.0), Vertex::new(x, 60.0)];
    let mut d = Document::new("loops");
    let p = d.first_page().unwrap();
    let vertices: Vec<Vertex> = square(0.0).into_iter().chain(square(20.0)).collect();
    let segments = (0..2).flat_map(|s| (0..4).map(move |i| Segment::line(s * 4 + i, s * 4 + (i + 1) % 4))).collect();
    let net = VectorNetwork { vertices, segments, ..Default::default() };
    let n = d.create(p, NodeKind::Vector { network: net.into() }, "Loops", 0.0, 0.0, 80.0, 60.0).unwrap();
    let node = d.get_mut(n).unwrap();
    node.fills.clear();
    let mut black = Paint::solid(Color::from_hex("000000").unwrap());
    black.opacity = 0.5;
    node.strokes = vec![black];
    node.stroke.align = figcraft_doc::StrokeAlign::Center;
    (node.stroke.weight, node.stroke.dashes, node.stroke.dash_corners) = (4.0, vec![10.0, 10.0], true);
    let svg = export_svg(&d, &[n], &SvgOptions { simplify_stroke: true, ..SvgOptions::default() }).unwrap();
    assert!(!svg.contains("stroke-dasharray"), "{svg}");
    assert_eq!(svg.matches("<path").count(), 1, "one painted shape: {svg}");
}

/// An open path with dashes centred on its bend, sides of unequal length, draws the same after a
/// trip through SVG: its dashes stay where they were, the one on the bend included.
#[test]
fn corner_centred_dashes_on_an_open_path_survive_export_and_import() {
    let mut d = Document::new("corner dashes");
    let p = d.first_page().unwrap();
    let net = VectorNetwork {
        vertices: vec![Vertex::new(0.0, 0.0), Vertex::new(173.0, 0.0), Vertex::new(173.0, 47.0)],
        segments: vec![Segment::line(0, 1), Segment::line(1, 2)],
        ..Default::default()
    };
    let n = d.create(p, NodeKind::Vector { network: net.into() }, "Bent", 20.0, 20.0, 173.0, 47.0).unwrap();
    let node = d.get_mut(n).unwrap();
    node.fills.clear();
    node.strokes = vec![Paint::solid(Color::from_hex("000000").unwrap())];
    node.stroke.align = figcraft_doc::StrokeAlign::Center;
    (node.stroke.weight, node.stroke.dashes, node.stroke.dash_corners) = (4.0, vec![10.0, 10.0], true);
    let svg = export_svg(&d, &[n], &SvgOptions { simplify_stroke: true, ..SvgOptions::default() }).unwrap();
    let mut d2 = Document::new("back");
    let p2 = d2.first_page().unwrap();
    let f = import_svg(&mut d2, svg.as_bytes(), p2, 0.0, 0.0, "x").unwrap();
    // The file starts where the stroke does: at the layer's left (its first dash starts on its
    // first point) and half the weight above it. The import puts that at the page's origin.
    assert!(d2.node(f).is_some());
    let draw = |d: &Document, x: f64, y: f64| {
        let v = figcraft_render::View { origin: (x - 10.0, y - 10.0), scale: 1.0, width: 220, height: 90 };
        figcraft_render::render_view_single(d, d.first_page().unwrap(), &v, &figcraft_render::Options::default()).unwrap()
    };
    let (a, z) = (draw(&d, 20.0, 18.0), draw(&d2, 0.0, 0.0));
    // The black stroke on the page's light background.
    let dark = |px: &[u8]| px[0] < 100;
    let inked = a.data().chunks(4).filter(|px| dark(px)).count();
    assert!(inked > 200, "the original draws its dashes: {inked}");
    let differ = a.data().chunks(4).zip(z.data().chunks(4)).filter(|(x, y)| dark(x) != dark(y)).count();
    assert!(differ < inked / 50, "{differ} of {inked} pixels moved: {svg}");
}

/// The red channel the imported `svg` draws at each of `points` on the page.
fn red_at(svg: &str, points: &[(f64, f64)]) -> Vec<u8> {
    let mut d = Document::new("t");
    let p = d.first_page().unwrap();
    import_svg(&mut d, svg.as_bytes(), p, 0.0, 0.0, "x").unwrap();
    let v = figcraft_render::View { origin: (0.0, 0.0), scale: 1.0, width: 200, height: 200 };
    let px = figcraft_render::render_view_single(&d, p, &v, &figcraft_render::Options::default()).unwrap();
    points.iter().map(|(x, y)| px.data().get(((*y as usize) * 200 + *x as usize) * 4).copied().unwrap_or(255)).collect()
}

/// Whether the imported `svg` draws black ink at each of `points` on the page.
fn inked_at(svg: &str, points: &[(f64, f64)]) -> Vec<bool> {
    red_at(svg, points).into_iter().map(|r| r < 100).collect()
}

/// A `stroke-dashoffset` on an open line the pattern doesn't fit, and on a path with a closed and
/// an open subpath, still starts each line in a dash where the file does.
#[test]
fn an_imported_dash_offset_starts_each_line_where_the_file_does() {
    let svg = |d: &str| {
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><path d="{d}" fill="none" stroke="#000" stroke-width="4" stroke-dasharray="10 10" stroke-dashoffset="2"/></svg>"##
        )
    };
    // 30 long: the file starts 2 into its first dash.
    assert_eq!(inked_at(&svg("M10 20 L40 20"), &[(11.5, 20.5)]), vec![true], "an open line that is fitted");
    // A triangle from (10, 60) and a line from (70, 60): both start in a dash.
    assert_eq!(
        inked_at(&svg("M10 60 L50 60 L30 90 Z M70 60 L100 60"), &[(11.5, 60.5), (71.5, 60.5)]),
        vec![true, true],
        "a closed and an open subpath"
    );
    // A triangle that comes back to its start without a close is a loop on its layer, which runs
    // the pattern from its start: 2 in is in the first dash.
    assert_eq!(inked_at(&svg("M10 140 L50 140 L50 170 L10 140"), &[(11.5, 140.5)]), vec![true], "a loop without a close");
    // A rectangle traced from its top-right corner starts its right edge in a dash; one from the
    // top-left would reach that edge 47 in, in a gap.
    assert_eq!(inked_at(&svg("M57 100 L57 130 L10 130 L10 100 Z"), &[(57.5, 102.5)]), vec![true], "a rectangle started at another corner");
}

/// Overlapping dashed runs that need different offsets keep a translucent stroke painted once,
/// as the file paints its one stroke: where both runs have a dash is no darker than one run.
#[test]
fn overlapping_runs_of_a_translucent_dashed_stroke_paint_once() {
    // Runs 40 and 30 long on the same line, both in a dash at the start.
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><path d="M10 100 L50 100 M10 100 L40 100" fill="none" stroke="#000" stroke-opacity="0.5" stroke-width="4" stroke-dasharray="10 10" stroke-dashoffset="2"/><path d="M10 150 L50 150" fill="none" stroke="#000" stroke-opacity="0.5" stroke-width="4"/></svg>"##;
    // The file's own dashes on both runs: 10 to 18 and 28 to 38 are dashes, 18 to 28 a gap.
    let [both, gap, again, one] = red_at(svg, &[(11.5, 100.5), (21.5, 100.5), (31.5, 100.5), (11.5, 150.5)])[..] else { panic!() };
    assert!(one < 200, "the plain stroke draws there: {one}");
    assert!(both.abs_diff(one) < 12 && again.abs_diff(one) < 12, "both runs {both} and {again}, one stroke {one}");
    assert!(gap > 230, "the gap the file has stays a gap: {gap}");
}

/// An outlined dashed stroke (its runs need different offsets) is dashed as the file dashes it:
/// stretched with the path by a non-uniform scale, with round dots for zero-length dashes, and
/// not at all where every run falls in a gap.
#[test]
fn outlined_dashed_strokes_follow_the_files_dashing() {
    let doc = |body: &str| format!(r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200">{body}</svg>"##);
    // Runs of 20 and 15 stretched to 40 and 30: the first dash, 0 to 8, is 10 to 26 on the page,
    // and 8 to 18 a gap.
    let stretched = doc(
        r##"<g transform="scale(2 1)"><path d="M5 100 L25 100 M5 100 L20 100" fill="none" stroke="#000" stroke-width="4" stroke-dasharray="10 10" stroke-dashoffset="2"/></g>"##,
    );
    assert_eq!(inked_at(&stretched, &[(23.5, 100.5), (30.5, 100.5)]), vec![true, false], "the dashes stretch with the path");
    // Dot, gap, dash, gap, 2 in: a dash from 18 to 23 (its caps to 16 and 25), a dot at 28, a gap
    // before 16.
    let dash_dot = doc(
        r##"<path d="M10 100 L50 100 M10 100 L40 100" fill="none" stroke="#000" stroke-width="4" stroke-linecap="round" stroke-dasharray="0 10 5 5" stroke-dashoffset="2"/>"##,
    );
    assert_eq!(inked_at(&dash_dot, &[(28.5, 100.5), (20.5, 100.5), (12.5, 100.5)]), vec![true, true, false], "a dot, a dash and a gap");
    // Runs of 20 and 30, 20 into [10, 100]: both lie in the gap.
    let gapped = doc(
        r##"<path d="M10 100 L30 100 M10 100 L40 100" fill="none" stroke="#000" stroke-width="4" stroke-dasharray="10 100" stroke-dashoffset="20"/>"##,
    );
    assert_eq!(inked_at(&gapped, &[(12.5, 100.5), (25.5, 100.5), (38.5, 100.5)]), vec![false; 3], "nothing painted");
}

/// A negative offset that lands on a zero-length dash starts each run with a dot of its cap, as
/// the file does, with round and with square caps.
#[test]
fn a_dot_the_offset_lands_on_starts_the_runs() {
    for cap in ["round", "square"] {
        // Runs of 30 and 45: 10 back into dash, gap, dot, gap is the dot, then a gap to 10.
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><path d="M10 100 L40 100 M10 100 L55 100" fill="none" stroke="#000" stroke-width="4" stroke-linecap="{cap}" stroke-dasharray="10 10 0 10" stroke-dashoffset="-10"/></svg>"##
        );
        assert_eq!(inked_at(&svg, &[(9.5, 100.5), (15.5, 100.5), (25.5, 100.5)]), vec![true, false, true], "{cap}: the dot, a gap, a dash");
    }
}

/// An offset that ends a dash right at a line's start leaves the dash's cap there, as the file
/// draws it, with round and with square caps (runs of 8 and 12, so the stroke is outlined).
#[test]
fn a_dash_the_offset_ends_at_the_start_keeps_its_cap() {
    for cap in ["round", "square"] {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><path d="M10 100 L18 100 M10 100 L22 100" fill="none" stroke="#000" stroke-width="4" stroke-linecap="{cap}" stroke-dasharray="10 100" stroke-dashoffset="10"/></svg>"##
        );
        assert_eq!(inked_at(&svg, &[(9.5, 100.5), (14.5, 100.5)]), vec![true, false], "{cap}: the cap, then the gap");
    }
}

/// The same on a single line, which would otherwise become an editable line whose fitted pattern
/// has no lone cap: the cap at the start, and nothing of the gap up to the far end.
#[test]
fn a_single_line_the_offset_starts_on_a_dash_end_keeps_its_cap() {
    for cap in ["round", "square"] {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><path d="M10 100 L30 100" fill="none" stroke="#000" stroke-width="4" stroke-linecap="{cap}" stroke-dasharray="10 30" stroke-dashoffset="10"/></svg>"##
        );
        assert_eq!(
            inked_at(&svg, &[(9.5, 100.5), (15.5, 100.5), (25.5, 100.5), (29.5, 100.5)]),
            vec![true, false, false, false],
            "{cap}: the cap, then the gap"
        );
    }
}

/// A gap that ends right at a line's end leaves it empty: the next dash would start there, past
/// the line, and draws no cap (runs of 5 and 30, so the stroke is outlined).
#[test]
fn a_dash_starting_at_a_lines_end_draws_no_cap() {
    for cap in ["round", "square"] {
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><path d="M10 100 L15 100 M10 150 L40 150" fill="none" stroke="#000" stroke-width="4" stroke-linecap="{cap}" stroke-dasharray="10 10" stroke-dashoffset="15"/></svg>"##
        );
        assert_eq!(inked_at(&svg, &[(15.5, 100.5), (12.5, 100.5), (20.5, 150.5)]), vec![false, false, true], "{cap}: the short run stays empty");
    }
}

/// Zero-length dashes with square caps on a single line, which stays an editable stroke, draw as
/// square dots, as in the file.
#[test]
fn square_dots_of_an_editable_stroke_are_drawn() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><path d="M10 100 L60 100" fill="none" stroke="#000" stroke-width="4" stroke-linecap="square" stroke-dasharray="0 10"/></svg>"##;
    assert_eq!(inked_at(svg, &[(20.5, 100.5), (15.5, 100.5)]), vec![true, false], "a dot, then a gap");
}

/// A dashed stroke whose lines all fall in a gap paints nothing, whether it is one line, runs that
/// take the same offset or the outline of a filled shape (whose fill stays).
#[test]
fn a_stroke_wholly_in_a_gap_paints_nothing() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200"><path d="M10 20 L30 20" fill="none" stroke="#000" stroke-width="4" stroke-dasharray="10 100" stroke-dashoffset="20"/><path d="M10 50 L30 50 M10 60 L30 60" fill="none" stroke="#000" stroke-width="4" stroke-dasharray="10 100" stroke-dashoffset="20"/><path d="M10 150 L30 150 L30 170 L10 170 Z" fill="#000" stroke="#00F" stroke-width="4" stroke-dasharray="1 1000" stroke-dashoffset="500"/></svg>"##;
    let red = red_at(svg, &[(12.5, 20.5), (28.5, 20.5), (12.5, 50.5), (28.5, 60.5), (8.5, 160.5), (20.5, 160.5)]);
    assert!(red[..5].iter().all(|r| *r > 200), "no stroke drawn: {red:?}");
    assert!(red[5] < 100, "the fill stays: {red:?}");
}

/// The `stroke-linecap` a dashed or solid line with a round start cap and `dash_cap` writes.
fn linecap(dashes: Vec<f64>, dash_cap: Option<figcraft_doc::StrokeCap>) -> Option<String> {
    let mut d = Document::new("dash cap");
    let p = d.first_page().unwrap();
    let n = d.create(p, NodeKind::Line, "Line", 0.0, 0.0, 100.0, 0.0).unwrap();
    let node = d.get_mut(n).unwrap();
    node.strokes = vec![Paint::solid(Color::from_hex("000000").unwrap())];
    node.stroke.align = figcraft_doc::StrokeAlign::Center;
    (node.stroke.cap_start, node.stroke.cap_end) = (figcraft_doc::StrokeCap::Round, figcraft_doc::StrokeCap::Round);
    (node.stroke.dashes, node.stroke.dash_cap) = (dashes, dash_cap);
    let svg = export_svg(&d, &[n], &SvgOptions { simplify_stroke: true, ..SvgOptions::default() }).unwrap();
    assert!(svg.contains("stroke-width"), "a stroke, not an outline: {svg}");
    svg.split(" stroke-linecap=\"").nth(1).and_then(|r| r.split('"').next()).map(str::to_string)
}

#[test]
fn a_dash_cap_writes_the_line_cap_of_a_dashed_stroke() {
    use figcraft_doc::StrokeCap::{None as Butt, Square};
    assert_eq!(linecap(vec![4.0, 4.0], None).as_deref(), Some("round"), "unset: the end point cap");
    assert_eq!(linecap(vec![4.0, 4.0], Some(Square)).as_deref(), Some("square"));
    assert_eq!(linecap(vec![4.0, 4.0], Some(Butt)), None);
    assert_eq!(linecap(vec![], Some(Square)).as_deref(), Some("round"), "solid: it doesn't apply");
}

/// A viewer draws what the canvas does: an open line's dashes fitted and started half a dash in.
#[test]
fn a_dashed_line_exports_as_the_canvas_draws_it() {
    let line = Segment::line(0, 1);
    let open = VectorNetwork { vertices: vec![Vertex::new(0.0, 0.0), Vertex::new(107.0, 0.0)], segments: vec![line], ..Default::default() };
    let svg = dashed(NodeKind::Vector { network: open.into() }, vec![10.0, 10.0]);
    assert_eq!(dash_attrs(&svg), [("10.7 10.7".to_string(), Some("5.35".to_string()))], "{svg}");
}

#[test]
fn a_closed_dashed_path_exports_its_pattern_as_it_is() {
    let svg = dashed(NodeKind::Rectangle, vec![10.0, 7.0]);
    assert_eq!(dash_attrs(&svg), [("10 7".to_string(), None)], "{svg}");
}

/// Each subpath fits the pattern to its own length, so each is a `<path>` of its own.
#[test]
fn each_subpath_of_a_dashed_vector_exports_its_own_fit() {
    let two = VectorNetwork {
        vertices: vec![Vertex::new(0.0, 0.0), Vertex::new(100.0, 0.0), Vertex::new(0.0, 20.0), Vertex::new(107.0, 20.0)],
        segments: vec![Segment::line(0, 1), Segment::line(2, 3)],
        ..Default::default()
    };
    let svg = dashed(NodeKind::Vector { network: two.into() }, vec![10.0, 10.0]);
    assert_eq!(dash_attrs(&svg).len(), 2, "{svg}");
}

/// What export writes opens as the same line, the offset not counted twice.
#[test]
fn an_exported_dashed_line_opens_as_the_same_line() {
    let src = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="20"><line x2="107" stroke="#000" stroke-dasharray="10.7 10.7" stroke-dashoffset="5.35"/></svg>"##;
    let mut d = Document::new("back");
    let p = d.first_page().unwrap();
    let frame = import_svg(&mut d, src.as_bytes(), p, 0.0, 0.0, "Back").unwrap();
    let dashes: Vec<Vec<f64>> =
        d.subtree(frame).iter().filter_map(|i| d.node(*i)).filter(|n| !n.stroke.dashes.is_empty()).map(|n| n.stroke.dashes.clone()).collect();
    assert!(matches!(dashes.as_slice(), [d] if d.len() == 2 && d.iter().all(|v| (v - 10.7).abs() < 1e-4)), "{dashes:?}");
}

/// An ellipse drawn the other way round (a sweep of −2π) is as whole as one drawn forwards: its
/// stroke inside or outside exports as a stroke, the same as the forward one's.
#[test]
fn a_whole_ellipse_drawn_backwards_keeps_its_simple_stroke() {
    let export = |sweep: f64, align: figcraft_doc::StrokeAlign| {
        let mut d = Document::new("backwards");
        let p = d.first_page().unwrap();
        let n = d.create(p, NodeKind::Ellipse { start: 0.0, sweep, inner: 0.0 }, "Ellipse", 0.0, 0.0, 100.0, 60.0).unwrap();
        let node = d.get_mut(n).unwrap();
        node.fills.clear();
        node.strokes = vec![Paint::solid(Color::from_hex("000000").unwrap())];
        (node.stroke.weight, node.stroke.align) = (8.0, align);
        export_svg(&d, &[n], &SvgOptions { simplify_stroke: true, ..SvgOptions::default() }).unwrap()
    };
    for align in [figcraft_doc::StrokeAlign::Inside, figcraft_doc::StrokeAlign::Outside] {
        let (forwards, backwards) = (export(std::f64::consts::TAU, align), export(-std::f64::consts::TAU, align));
        assert!(forwards.contains("stroke-width=\"8\""), "{align:?}: {forwards}");
        assert_eq!(backwards, forwards, "{align:?}");
    }
}

/// A simplified inside or outside stroke on a rectangle whose large corner reaches past half its
/// shorter side (#3144) follows the corner the fill draws, shifted by half the weight, rather than
/// one cut to half the side.
#[test]
fn a_simple_stroke_follows_a_corner_past_half_the_side() {
    // 100 × 40 with top-left 30 draws 30, past the half height of 20. The stroke is drawn centred
    // on the box grown (outside) or shrunk (inside) by 2, so its corner is 32 or 28; cut to half
    // the side it was 22 or 18.
    for (align, d, radius) in [(figcraft_doc::StrokeAlign::Outside, 2.0, 32.0), (figcraft_doc::StrokeAlign::Inside, -2.0, 28.0)] {
        let mut doc = Document::new("corner");
        let p = doc.first_page().unwrap();
        let n = doc.create(p, NodeKind::Rectangle, "R", 0.0, 0.0, 100.0, 40.0).unwrap();
        let node = doc.get_mut(n).unwrap();
        node.fills.clear();
        node.strokes = vec![Paint::solid(Color::from_hex("000000").unwrap())];
        (node.stroke.weight, node.stroke.align, node.corners.radii) = (4.0, align, [30.0, 0.0, 0.0, 0.0]);
        let svg = export_svg(&doc, &[n], &SvgOptions { simplify_stroke: true, ..SvgOptions::default() }).unwrap();
        assert!(svg.contains("stroke-width=\"4\""), "{align:?}: a simple stroke\n{svg}");
        let path = svg.split("<path").find(|t| t.contains("stroke-width")).unwrap();
        let data = path.split(" d=\"").nth(1).and_then(|s| s.split('"').next()).unwrap();
        let bez = BezPath::from_svg(data).unwrap();
        // The corner's arc passes 45° round, `radius` out from its centre (x0 + radius, y0 + radius).
        let (x0, y0) = (-d, -d);
        let (cx, cy) = (x0 + radius, y0 + radius);
        use figcraft_geom::kurbo::ParamCurveNearest;
        let mid = figcraft_geom::Point::new(cx - radius * std::f64::consts::FRAC_1_SQRT_2, cy - radius * std::f64::consts::FRAC_1_SQRT_2);
        let near = bez.segments().map(|s| s.nearest(mid, 1e-6).distance_sq.sqrt()).fold(f64::INFINITY, f64::min);
        assert!(near < 0.05, "{align:?}: the stroke passes {near} from the {radius} corner's middle\n{data}");
    }
}

/// A corner that fills its whole side, beside a sharp one: an inside stroke's middle line, moved
/// in by half the weight, no longer fits the box moved in, and refitted it would leave the corner.
/// It exports as the stroke's outline instead, whose band keeps its width round the corner.
#[test]
fn an_inside_stroke_on_a_corner_that_fills_its_side_exports_as_an_outline() {
    let mut doc = Document::new("corner");
    let p = doc.first_page().unwrap();
    let n = doc.create(p, NodeKind::Rectangle, "R", 0.0, 0.0, 100.0, 40.0).unwrap();
    let node = doc.get_mut(n).unwrap();
    node.fills.clear();
    node.strokes = vec![Paint::solid(Color::from_hex("000000").unwrap())];
    (node.stroke.weight, node.stroke.align, node.corners.radii) = (10.0, figcraft_doc::StrokeAlign::Inside, [40.0, 0.0, 0.0, 0.0]);
    let svg = export_svg(&doc, &[n], &SvgOptions { simplify_stroke: true, ..SvgOptions::default() }).unwrap();
    assert!(!svg.contains("stroke-width"), "not a simple stroke\n{svg}");
    let path = svg.split("<path").nth(1).unwrap();
    let data = path.split(" d=\"").nth(1).and_then(|s| s.split('"').next()).unwrap();
    let bez = BezPath::from_svg(data).unwrap();
    let even_odd = path.contains("evenodd");
    let inside = |x: f64, y: f64| {
        let w = figcraft_geom::Shape::winding(&bez, figcraft_geom::Point::new(x, y));
        if even_odd { w % 2 != 0 } else { w != 0 }
    };
    // 31.8 from the corner's centre (40, 40): in the band; 20.6 from it: in the hole.
    assert!(inside(12.0, 25.0), "in the band round the corner\n{data}");
    assert!(!inside(35.0, 20.0), "in the hole\n{data}");
    assert!(inside(70.0, 5.0) && !inside(70.0, 15.0), "the top band is the weight\n{data}");
}

#[test]
fn shared_xml_escaping_keeps_markup_controls_and_attribute_whitespace() {
    let input = "A<&\"'\t\n\r\u{1}\u{fffe}🦊";
    assert_eq!(super::esc(input), "A&lt;&amp;&quot;'&#9;&#10;&#13;🦊");
    let markup = format!("<svg label=\"{}\"/>", super::esc(input));
    let root = craft_xml::parse(markup.as_bytes()).unwrap();
    assert_eq!(root.attr("label"), Some("A<&\"'\t\n\r🦊"));
    for c in ['\0', '\u{b}', '\u{fffe}', '\u{ffff}'] {
        assert!(!super::xml_char(c));
    }
}

#[test]
fn path_writer_preserves_compact_rounding_and_all_commands() {
    let mut p = BezPath::new();
    p.move_to((-0.0, -0.0004));
    p.line_to((1.2345, -1.2345));
    p.quad_to((2.0004, 2.0006), (3.0, 4.0));
    p.curve_to((5.0, 6.0), (7.0, 8.0), (9.0, 10.0));
    p.close_path();
    p.move_to((11.0, 12.0));
    let d = path_d(&p);
    assert_eq!(d, "M0 0L1.235 -1.235Q2 2.001 3 4C5 6 7 8 9 10ZM11 12");
    let parsed = BezPath::from_svg(&d).unwrap();
    assert_eq!(path_d(&parsed), d);
    assert_eq!(path_d(&BezPath::new()), "");
}

#[test]
fn path_writer_preserves_nonfinite_coordinate_policy() {
    let mut p = BezPath::new();
    p.move_to((f64::NAN, f64::INFINITY));
    p.line_to((f64::NEG_INFINITY, -0.000_49));
    assert_eq!(path_d(&p), "M0 0L0 0");
}

#[test]
fn shared_path_writer_matches_legacy_bytes_across_coordinate_boundaries() {
    use figcraft_geom::kurbo::PathEl::*;
    use std::fmt::Write as _;
    // Frozen pre-cutover serializer: byte compatibility, including the legacy finite-overflow
    // spelling, is separate from changing Fig's coordinate validity policy.
    fn legacy(p: &BezPath) -> String {
        let mut s = String::new();
        for el in p.elements() {
            match *el {
                MoveTo(a) => {
                    let _ = write!(s, "M{} {}", num(a.x), num(a.y));
                }
                LineTo(a) => {
                    let _ = write!(s, "L{} {}", num(a.x), num(a.y));
                }
                QuadTo(a, b) => {
                    let _ = write!(s, "Q{} {} {} {}", num(a.x), num(a.y), num(b.x), num(b.y));
                }
                CurveTo(a, b, c) => {
                    let _ = write!(s, "C{} {} {} {} {} {}", num(a.x), num(a.y), num(b.x), num(b.y), num(c.x), num(c.y));
                }
                ClosePath => s.push('Z'),
            }
        }
        s
    }
    let values = [
        0.0,
        -0.0,
        0.00049,
        -0.00049,
        0.0005,
        -0.0005,
        1.2345,
        -1.2345,
        1e-30,
        -1e20,
        f64::MAX,
        f64::MIN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::NAN,
    ];
    for a in values {
        for b in values {
            let mut p = BezPath::new();
            p.move_to((a, b));
            p.line_to((b, a));
            p.quad_to((a, b), (b, a));
            p.curve_to((b, a), (a, b), (b, a));
            p.close_path();
            p.move_to((b, a));
            assert_eq!(path_d(&p), legacy(&p));
        }
    }
}

/// A text in a family no machine has, with the line breaks a file saved for a box 10% narrower
/// than the stand-in sets its first line (`tall`: a truncating box 5% shorter than the stand-in
/// sets its lines, as the file saved it). None on a machine without fonts.
fn stand_in_text(tall: bool) -> Option<(Document, NodeId, f64)> {
    use figcraft_doc::{TextAutoResize, TextData};
    figcraft_text::scan_system_fonts();
    let mut d = Document::new("t");
    let page = d.first_page()?;
    let mut t = TextData::new("Lorem ipsum a");
    t.style.font_family = "Figcraft Missing Test Family".into();
    t.style.font_size = 20.0;
    t.auto_resize = if tall { TextAutoResize::Truncate } else { TextAutoResize::None };
    let one_line = TextData { characters: "Lorem ipsum".into(), auto_resize: TextAutoResize::WidthAndHeight, ..t.clone() };
    let w = figcraft_text::layout(&one_line, None, None).width * 0.9;
    if w <= 0.0 {
        return None;
    }
    t.save_breaks(vec![12], w);
    let h = figcraft_text::layout(&t, Some(w), None).height * if tall { 0.95 } else { 1.0 };
    t.save_breaks_in(vec![12], w, h);
    let id = d.create(page, NodeKind::Text(t.into()), "Text", 0.0, 0.0, w, h).ok()?;
    d.get_mut(id).ok()?.fills = vec![Paint::solid(Color::BLACK)];
    Some((d, id, w))
}

#[test]
fn live_text_a_stand_in_condensed_keeps_to_its_box() {
    let Some((d, id, w)) = stand_in_text(false) else { return };
    let svg = export_svg(&d, &[id], &SvgOptions { outline_text: false, ..SvgOptions::default() }).unwrap();
    assert!(svg.contains("lengthAdjust=\"spacingAndGlyphs\""), "{svg}");
    let lengths: Vec<f64> = svg.split("textLength=\"").skip(1).filter_map(|s| s.split('"').next()?.parse().ok()).collect();
    // The first line's text ends in the space it wrapped after, which hangs past the box on any
    // line (under half an em at 20 px); its visible text ends at the box.
    assert!(!lengths.is_empty() && lengths.iter().all(|l| *l <= w + 10.0), "{lengths:?} in a box {w} wide");
    // Unhinted, the stand-in sets "Lorem ipsum" alone 10% wider than the box.
    assert!(lengths[0] < w / 0.9, "{lengths:?}: condensed");
}

#[test]
fn live_text_drawn_closer_together_is_outlined() {
    let Some((d, id, _)) = stand_in_text(true) else { return };
    let svg = export_svg(&d, &[id], &SvgOptions { outline_text: false, ..SvgOptions::default() }).unwrap();
    assert!(!svg.contains("<tspan") && svg.contains("<path "), "{svg}");
}
