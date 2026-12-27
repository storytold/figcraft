//! Sketch styles → paints, strokes, effects, opacity, blend modes and masks.

use figcraft_doc::color::{BlendMode, ColorProfile, GradientKind, ImageScaleMode, PaintKind};
use figcraft_doc::{Document, EffectKind, NodeKind, StrokeAlign, StrokeCap, StrokeJoin};
use serde_json::{Value, json};

use super::fixture::*;
use super::import;

fn open_doc(document_json: Value, layers: Vec<Value>, files: &[(&str, &[u8])]) -> (Document, Vec<String>) {
    let z = sketch_zip("50.2", 103, document_json, &[page("P", "Page", vec![artboard("A", "Board", 0.0, 0.0, 400.0, 400.0, layers)])], files);
    import(&z, "f").unwrap()
}

fn open(layers: Vec<Value>) -> (Document, Vec<String>) {
    open_doc(document(&["P"]), layers, &[])
}

fn node<'d>(doc: &'d Document, name: &str) -> &'d figcraft_doc::Node {
    doc.nodes().find(|n| n.name == name).unwrap_or_else(|| panic!("no layer named {name}"))
}

fn r(name: &str) -> Value {
    rect(name, 0.0, 0.0, 100.0, 50.0)
}

#[test]
fn solid_and_disabled_fills() {
    let mut second = solid_fill(0.0, 0.0, 1.0, 1.0);
    second["isEnabled"] = json!(false);
    let mut half = solid_fill(1.0, 0.0, 0.0, 1.0);
    half["contextSettings"]["opacity"] = json!(0.5);
    let (doc, _) = open(vec![styled(r("Two"), "fills", json!([half, second]))]);
    let fills = &node(&doc, "Two").fills;
    assert_eq!(fills.len(), 2);
    assert!(matches!(fills[0].kind, PaintKind::Solid { color } if color.r == 1.0 && color.b == 0.0));
    assert!((fills[0].opacity - 0.5).abs() < 1e-6 && fills[0].visible);
    assert!(!fills[1].visible);
}

#[test]
fn collapsed_shape_group_takes_the_groups_style() {
    let inner = with(r("Inner"), "booleanOperation", json!(-1));
    let g = styled(shape_group("Button", 0.0, 0.0, 100.0, 50.0, vec![inner]), "fills", json!([solid_fill(1.0, 0.0, 0.0, 1.0)]));
    let (doc, _) = open(vec![g]);
    assert!(matches!(node(&doc, "Button").fills[0].kind, PaintKind::Solid { color } if color.r == 1.0 && color.g == 0.0));
}

#[test]
fn boolean_shape_group_takes_the_groups_style() {
    let a = with(rect("A", 0.0, 0.0, 50.0, 50.0), "booleanOperation", json!(-1));
    let b = with(rect("B", 10.0, 10.0, 20.0, 20.0), "booleanOperation", json!(1));
    let g = styled(shape_group("Ring", 0.0, 0.0, 50.0, 50.0, vec![a, b]), "fills", json!([solid_fill(0.0, 1.0, 0.0, 1.0)]));
    let (doc, _) = open(vec![g]);
    assert_eq!(node(&doc, "Ring").fills.len(), 1);
}

#[test]
fn gradients() {
    let stops = json!([{"_class": "gradientStop", "position": 0, "color": color(1.0, 0.0, 0.0, 1.0)},
                       {"_class": "gradientStop", "position": 1, "color": color(0.0, 0.0, 1.0, 1.0)}]);
    let grad = |ty: i64, ellipse: f64| {
        json!({"_class": "fill", "isEnabled": true, "fillType": 1, "color": color(0.0, 0.0, 0.0, 1.0),
        "gradient": {"_class": "gradient", "gradientType": ty, "from": "{0.5, 0}", "to": "{0.5, 1}", "elipseLength": ellipse, "stops": stops.clone()}})
    };
    let (doc, _) = open(vec![
        styled(r("Linear"), "fills", json!([grad(0, 0.0)])),
        styled(r("Radial"), "fills", json!([grad(1, 0.5)])),
        styled(r("Angular"), "fills", json!([grad(2, 0.0)])),
    ]);
    let g = |name: &str| match &node(&doc, name).fills[0].kind {
        PaintKind::Gradient(g) => g.clone(),
        other => panic!("{name}: {other:?}"),
    };
    let lin = g("Linear");
    assert_eq!(lin.kind, GradientKind::Linear);
    assert_eq!((lin.from, lin.to), ((0.5, 0.0), (0.5, 1.0)));
    assert_eq!(lin.stops.len(), 2);
    assert_eq!(lin.stops[1].color.b, 1.0);
    assert_eq!(g("Radial").kind, GradientKind::Radial);
    // Sketch starts an angular gradient on the right and turns clockwise, whatever its from/to.
    let ang = g("Angular");
    assert_eq!(ang.kind, GradientKind::Angular);
    assert_eq!((ang.from, ang.to, ang.width), ((0.5, 0.5), (1.0, 0.5), (0.5, 1.0)));
    // The radial gradient's width handle: half the length, across the main axis (in pixels).
    let rad = g("Radial");
    let (dx, dy) = ((rad.width.0 - rad.from.0) * 100.0, (rad.width.1 - rad.from.1) * 50.0);
    assert!(((dx * dx + dy * dy).sqrt() - 25.0).abs() < 1e-6, "{rad:?}");
}

#[test]
fn pattern_fill_modes() {
    let png = {
        let mut out = Vec::new();
        image::RgbaImage::new(2, 2).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    };
    let pat = |mode: i64| {
        json!({"_class": "fill", "isEnabled": true, "fillType": 4, "patternFillType": mode, "patternTileScale": 1,
        "image": {"_class": "MSJSONFileReference", "_ref": "images/p1.png"}})
    };
    let layers = (0..4).map(|m| styled(r(&format!("M{m}")), "fills", json!([pat(m)]))).collect();
    let (doc, _) = open_doc(document(&["P"]), layers, &[("images/p1.png", &png)]);
    let mode = |name: &str| match &node(&doc, name).fills[0].kind {
        PaintKind::Image(i) => i.scale_mode,
        other => panic!("{other:?}"),
    };
    assert_eq!(mode("M0"), ImageScaleMode::Tile);
    assert_eq!(mode("M1"), ImageScaleMode::Fill);
    assert_eq!(mode("M2"), ImageScaleMode::Crop);
    assert_eq!(mode("M3"), ImageScaleMode::Fit);
    assert_eq!(doc.images.len(), 1);
}

#[test]
fn noise_fill_warns() {
    let noise = json!({"_class": "fill", "isEnabled": true, "fillType": 5, "noiseIntensity": 0.3});
    let (_, warnings) = open(vec![styled(r("Noisy"), "fills", json!([noise]))]);
    assert!(warnings.iter().any(|w| w.contains("noise")), "{warnings:?}");
}

#[test]
fn borders() {
    let border = |pos: i64, t: f64| json!({"_class": "border", "isEnabled": true, "fillType": 0, "color": color(0.0, 0.0, 0.0, 1.0), "position": pos, "thickness": t});
    let opts = json!({"_class": "borderOptions", "isEnabled": true, "dashPattern": [4, 2], "lineCapStyle": 1, "lineJoinStyle": 2});
    let (doc, warnings) = open(vec![
        styled(r("Center"), "borders", json!([border(0, 2.0)])),
        styled(styled(r("Inside"), "borders", json!([border(1, 3.0)])), "borderOptions", opts),
        styled(r("Outside"), "borders", json!([border(2, 1.0)])),
        styled(r("Same"), "borders", json!([border(1, 2.0), border(1, 2.0)])),
    ]);
    let s = |n: &str| node(&doc, n).stroke.clone();
    assert_eq!((s("Center").align, s("Center").weight), (StrokeAlign::Center, 2.0));
    assert_eq!((s("Inside").align, s("Inside").weight), (StrokeAlign::Inside, 3.0));
    assert_eq!(s("Inside").dashes, vec![4.0, 2.0]);
    assert_eq!((s("Inside").cap_start, s("Inside").join), (StrokeCap::Round, StrokeJoin::Bevel));
    assert_eq!(s("Outside").align, StrokeAlign::Outside);
    // Borders of one width and position are several strokes of the layer.
    assert_eq!(node(&doc, "Same").strokes.len(), 2);
    assert_eq!(s("Same").weight, 2.0);
    // One border, or borders that agree, need no copies and no note.
    assert!(!doc.nodes().any(|n| n.name.ends_with("(border)")));
    assert!(!warnings.iter().any(|w| w.contains("borders")), "{warnings:?}");
}

/// Borders of other widths or positions than the first are drawn by stroked copies right above
/// the layer, in Sketch's order, each with its own width and position.
#[test]
fn borders_of_different_widths_become_stroked_copies() {
    let border = |pos: i64, t: f64, r: f64| json!({"_class": "border", "isEnabled": true, "fillType": 0, "color": color(r, 0.0, 0.0, 1.0), "position": pos, "thickness": t});
    let mut off = border(2, 9.0, 0.0);
    off["isEnabled"] = json!(false);
    let mut shadow =
        json!({"_class": "shadow", "isEnabled": true, "blurRadius": 4, "offsetX": 0, "offsetY": 2, "spread": 0, "color": color(0.0, 0.0, 0.0, 0.5)});
    shadow["contextSettings"] = json!({"_class": "graphicsContextSettings", "blendMode": 0, "opacity": 1});
    let mut card = styled(r("Card"), "fills", json!([solid_fill(0.0, 1.0, 0.0, 1.0)]));
    card = styled(
        card,
        "borders",
        json!([border(1, 1.0, 0.1), border(1, 1.0, 0.2), off, border(2, 4.0, 0.3), border(2, 4.0, 0.4), border(0, 2.0, 0.5)]),
    );
    card = styled(card, "shadows", json!([shadow]));
    card = styled(card, "contextSettings", json!({"_class": "graphicsContextSettings", "blendMode": 2, "opacity": 0.5}));
    card = styled(card, "blur", json!({"_class": "blur", "isEnabled": true, "radius": 2, "type": 0}));
    let after = r("After");
    let (doc, warnings) = open(vec![card, after]);
    let board = node(&doc, "Board");
    let names: Vec<&str> = board.children.iter().map(|c| doc.node(*c).unwrap().name.as_str()).collect();
    assert_eq!(names, ["Card", "After"]);
    // One frame in the layer's place holds the layer and its copies, and fades, blends, blurs and
    // shadows them together.
    let group = doc.node(board.children[0]).unwrap();
    assert_eq!(group.kind, NodeKind::Frame);
    assert!((group.opacity - 0.5).abs() < 1e-6 && group.blend == BlendMode::Multiply, "{group:?}");
    assert!(group.effects.len() == 2, "{:?}", group.effects);
    assert!(group.effects.iter().any(|e| matches!(e.kind, EffectKind::LayerBlur(_))), "{:?}", group.effects);
    assert!(group.effects.iter().any(|e| matches!(&e.kind, EffectKind::DropShadow(s) if s.spread == 0.0)), "{:?}", group.effects);
    let names: Vec<&str> = group.children.iter().map(|c| doc.node(*c).unwrap().name.as_str()).collect();
    assert_eq!(names, ["Card", "Card (border)", "Card (border)"], "copies right above the layer, bottom to top");
    let kids: Vec<&figcraft_doc::Node> = group.children.iter().map(|c| doc.node(*c).unwrap()).collect();
    for k in &kids {
        // At the default (whatever it is), not the layer's own: the frame fades and blends them.
        assert!(k.opacity == 1.0 && k.blend != group.blend, "{k:?}");
    }
    let red = |n: &figcraft_doc::Node| -> Vec<f32> {
        n.strokes
            .iter()
            .filter(|p| p.visible)
            .map(|p| match p.kind {
                PaintKind::Solid { color } => (color.r * 10.0).round(),
                _ => -1.0,
            })
            .collect()
    };
    // The layer: the first run (and the disabled border) and its fill.
    assert_eq!(red(kids[0]), [1.0, 2.0]);
    assert_eq!(kids[0].strokes.len(), 3);
    assert_eq!((kids[0].stroke.align, kids[0].stroke.weight), (StrokeAlign::Inside, 1.0));
    assert!(!kids[0].fills.is_empty());
    assert!(kids[0].effects.is_empty(), "{:?}", kids[0].effects);
    // The copies: one per later run, with nothing but their borders, in the layer's place.
    assert_eq!(red(kids[1]), [3.0, 4.0]);
    assert_eq!((kids[1].stroke.align, kids[1].stroke.weight), (StrokeAlign::Outside, 4.0));
    assert_eq!(red(kids[2]), [5.0]);
    assert_eq!((kids[2].stroke.align, kids[2].stroke.weight), (StrokeAlign::Center, 2.0));
    for copy in &kids[1..3] {
        assert!(copy.fills.is_empty() && copy.effects.is_empty(), "{copy:?}");
        assert_eq!((copy.transform, copy.width, copy.height), (kids[0].transform, kids[0].width, kids[0].height));
    }
    assert!(warnings.iter().any(|w| w.contains("borders") && w.contains("copies")), "{warnings:?}");
}

/// A shape group of one path draws in the group's borders, not its path's: the copies of the
/// group's borders of other widths follow the path, and the path's own borders leave no copies.
#[test]
fn single_path_shape_groups_copy_the_groups_borders() {
    let border = |pos: i64, t: f64| json!({"_class": "border", "isEnabled": true, "fillType": 0, "color": color(0.0, 0.0, 0.0, 1.0), "position": pos, "thickness": t});
    let tri = styled(
        shape_path("Path", 0.0, 0.0, 60.0, 60.0, &[(0.5, 0.0), (1.0, 1.0), (0.0, 1.0)], true),
        "borders",
        json!([border(1, 1.0), border(2, 4.0)]),
    );
    let g = styled(shape_group("Tri", 0.0, 0.0, 60.0, 60.0, vec![tri]), "borders", json!([border(1, 2.0), border(2, 6.0)]));
    let (doc, _) = open(vec![g]);
    let wrap = doc.node(node(&doc, "Board").children[0]).unwrap();
    assert_eq!(wrap.kind, NodeKind::Frame, "{wrap:?}");
    let kids: Vec<&figcraft_doc::Node> = wrap.children.iter().map(|c| doc.node(*c).unwrap()).collect();
    assert_eq!(kids.len(), 2, "the path and one copy");
    for (k, (align, weight)) in kids.iter().zip([(StrokeAlign::Inside, 2.0), (StrokeAlign::Outside, 6.0)]) {
        assert!(matches!(k.kind, NodeKind::Vector { .. }), "{}: drawn along the path, {:?}", k.name, k.kind);
        assert_eq!((k.stroke.align, k.stroke.weight), (align, weight), "{}", k.name);
    }
}

#[test]
fn shadows_and_blurs() {
    let shadow = json!({"_class": "shadow", "isEnabled": true, "blurRadius": 8, "offsetX": 2, "offsetY": 4, "spread": 1, "color": color(0.0, 0.0, 0.0, 0.5),
        "contextSettings": {"_class": "graphicsContextSettings", "blendMode": 0, "opacity": 1}});
    let mut off = shadow.clone();
    off["isEnabled"] = json!(false);
    let blur = |ty: i64| json!({"_class": "blur", "isEnabled": true, "radius": 6, "type": ty});
    let (doc, warnings) = open(vec![
        styled(styled(r("Shadowed"), "shadows", json!([shadow, off])), "innerShadows", json!([shadow])),
        styled(r("Blurred"), "blur", blur(0)),
        styled(r("Frosted"), "blur", blur(3)),
        styled(r("Moving"), "blur", blur(1)),
    ]);
    let fx = &node(&doc, "Shadowed").effects;
    assert_eq!(fx.len(), 3);
    match &fx[0].kind {
        EffectKind::DropShadow(s) => assert_eq!((s.offset, s.radius, s.spread, s.color.a), ((2.0, 4.0), 8.0, 1.0, 0.5)),
        other => panic!("{other:?}"),
    }
    assert!(!fx[1].visible);
    assert!(matches!(fx[2].kind, EffectKind::InnerShadow(_)));
    assert!(matches!(node(&doc, "Blurred").effects[0].kind, EffectKind::LayerBlur(_)));
    assert!(matches!(node(&doc, "Frosted").effects[0].kind, EffectKind::BackgroundBlur(_)));
    // Motion blur: drawn as a plain blur of half the radius.
    assert!(matches!(node(&doc, "Moving").effects[0].kind, EffectKind::LayerBlur(_)));
    assert!(warnings.iter().any(|w| w.contains("motion")), "{warnings:?}");
}

#[test]
fn shadows_keep_their_blend_mode() {
    let shadow = |mode: i64| {
        json!({"_class": "shadow", "isEnabled": true, "blurRadius": 4, "offsetX": 0, "offsetY": 1, "spread": -2, "color": color(0.2, 0.2, 0.2, 1.0),
        "contextSettings": {"_class": "graphicsContextSettings", "blendMode": mode, "opacity": 1}})
    };
    // Sketch 2025 and newer mark inner shadows in the one `shadows` list.
    let mut marked = shadow(17);
    marked["isInnerShadow"] = json!(true);
    let (doc, _) = open(vec![styled(styled(r("Lit"), "shadows", json!([shadow(16), marked])), "innerShadows", json!([shadow(2)]))]);
    let blends: Vec<BlendMode> = node(&doc, "Lit")
        .effects
        .iter()
        .map(|e| match &e.kind {
            EffectKind::DropShadow(s) | EffectKind::InnerShadow(s) => s.blend,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(blends, [BlendMode::PlusDarker, BlendMode::PlusLighter, BlendMode::Multiply]);
}

#[test]
fn opacity_and_blend() {
    let modes = [
        BlendMode::Normal,
        BlendMode::Darken,
        BlendMode::Multiply,
        BlendMode::ColorBurn,
        BlendMode::Lighten,
        BlendMode::Screen,
        BlendMode::ColorDodge,
        BlendMode::Overlay,
        BlendMode::SoftLight,
        BlendMode::HardLight,
        BlendMode::Difference,
        BlendMode::Exclusion,
        BlendMode::Hue,
        BlendMode::Saturation,
        BlendMode::Color,
        BlendMode::Luminosity,
        BlendMode::PlusDarker,
        BlendMode::PlusLighter,
    ];
    let layers = (0..modes.len())
        .map(|i| styled(r(&format!("B{i}")), "contextSettings", json!({"_class": "graphicsContextSettings", "opacity": 0.3, "blendMode": i})))
        .collect();
    let (doc, _) = open(layers);
    for (i, m) in modes.iter().enumerate() {
        let n = node(&doc, &format!("B{i}"));
        assert!((n.opacity - 0.3).abs() < 1e-6);
        // A normal layer passes through like any other.
        if i > 0 {
            assert_eq!(n.blend, *m, "mode {i}");
        }
    }
}

#[test]
fn clipping_mask_chain() {
    let mask = with(r("Mask"), "hasClippingMask", json!(true));
    let a = r("A");
    let b = with(r("B"), "shouldBreakMaskChain", json!(true));
    let c = r("C");
    let (doc, _) = open(vec![group("G", 0.0, 0.0, 100.0, 50.0, vec![mask, a, b, c])]);
    let m = node(&doc, "Mask");
    assert!(m.is_mask);
    // The mask and what it clips share a group of their own, so B and C stay unclipped.
    let holder = m.parent.unwrap();
    let kids: Vec<&str> = doc.node(holder).unwrap().children.iter().map(|c| doc.node(*c).unwrap().name.as_str()).collect();
    assert_eq!(kids, ["Mask", "A"]);
    assert_ne!(node(&doc, "B").parent, Some(holder));
    let bb = doc.world_bounds(node(&doc, "A").id).unwrap();
    assert_eq!((bb.x0, bb.y0), (0.0, 0.0));
}

/// Borders inside a mask lie over what the mask clips, also where that goes on to the end of its group, and no longer under
/// it: a translucent one would show twice.
#[test]
fn borders_of_a_mask_lie_over_what_it_clips() {
    let line = |position: i64| json!({"_class": "border", "isEnabled": true, "fillType": 0, "thickness": 1, "position": position, "color": color(0.0, 0.0, 0.0, 0.5)});
    let borders = |mask: Value, positions: &[i64]| {
        let mask = with(mask, "hasClippingMask", json!(true));
        let mask = styled(mask, "borders", positions.iter().map(|p| line(*p)).collect());
        open(vec![group("G", 0.0, 0.0, 100.0, 50.0, vec![mask, r("A")])]).0
    };
    let over = |doc: &Document| doc.nodes().filter(|n| n.name.ends_with("(border)")).map(|n| n.id).collect::<Vec<_>>();
    // On its centre, inside, outside, and two of them.
    for positions in [&[0][..], &[1], &[2], &[2, 1]] {
        let doc = borders(r("Mask"), positions);
        let ids = over(&doc);
        assert_eq!(ids.len(), positions.len(), "{positions:?}");
        let holder = doc.node(ids[0]).unwrap().parent;
        let siblings = &doc.node(holder.unwrap()).unwrap().children;
        assert!(siblings.ends_with(&ids), "{positions:?}: under what is clipped");
        assert_ne!(holder, node(&doc, "A").parent, "{positions:?}: clipped by the mask too");
        assert!(ids.iter().map(|id| doc.node(*id).unwrap()).all(|n| (n.strokes.len(), n.fills.len(), n.is_mask) == (1, 0, false)), "{positions:?}");
        assert_eq!(node(&doc, "Mask (drawn)").strokes.len(), 0, "{positions:?}: drawn twice");
    }
    // A combined shape keeps what it is made of.
    let part = |id: &str, x: f64| with(rect(id, x, 0.0, 60.0, 50.0), "booleanOperation", json!(1));
    let doc = borders(shape_group("Mask", 0.0, 0.0, 100.0, 50.0, vec![part("One", 0.0), part("Two", 40.0)]), &[1]);
    let [id] = over(&doc)[..] else { panic!("{:?}", over(&doc)) };
    assert_eq!(doc.node(id).unwrap().children.len(), 2);
}

/// What a mask's border does beside being drawn stays as it is: it casts the shadow, and a layer blur takes it in.
#[test]
fn borders_of_a_mask_with_effects() {
    let shadow = json!([{"_class": "shadow", "isEnabled": true, "blurRadius": 4, "offsetX": 0, "offsetY": 2, "spread": 1, "color": color(0.0, 0.0, 0.0, 0.3)}]);
    let mask = |fill: f64, border: f64, position: i64| {
        let line = json!([{"_class": "border", "isEnabled": true, "fillType": 0, "thickness": 3, "position": position, "color": color(0.0, 0.0, 0.0, border)}]);
        let mask = styled(styled(r("Mask"), "borders", line), "fills", json!([solid_fill(1.0, 1.0, 1.0, fill)]));
        with(mask, "hasClippingMask", json!(true))
    };
    let import = |mask: Value| open(vec![group("G", 0.0, 0.0, 100.0, 50.0, vec![mask, r("A")])]).0;
    let counts = |doc: &Document| (node(doc, "Mask (drawn)").strokes.len(), doc.nodes().filter(|n| n.name.ends_with("(border)")).count());
    let spread = |doc: &Document| {
        node(doc, "Mask (drawn)").effects.iter().find_map(|e| match &e.kind {
            figcraft_doc::EffectKind::DropShadow(s) => Some(s.spread),
            _ => None,
        })
    };
    // Over a fill the shadow is cast as far out as the border reaches: not at all, by half of it, by all of it.
    for (position, reaches) in [(1, 1.0), (0, 2.5), (2, 4.0)] {
        let doc = import(styled(mask(1.0, 1.0, position), "shadows", shadow.clone()));
        assert_eq!((counts(&doc), spread(&doc)), ((0, 1), Some(reaches)), "position {position}");
    }
    // Without one that shows, the border casts it: it is there under the clipped layers too, but where it would show twice.
    for (border, drawn) in [(1.0, (1, 1)), (0.5, (1, 0))] {
        let doc = import(styled(mask(0.0, border, 1), "shadows", shadow.clone()));
        assert_eq!((counts(&doc), spread(&doc)), (drawn, Some(1.0)), "border of {border}");
    }
    // So it is past the edge of a translucent fill, whose shadow is as faint as it is; inside the edge it casts nothing.
    for (position, drawn) in [(2, (1, 1)), (1, (0, 1))] {
        let doc = import(styled(mask(0.5, 1.0, position), "shadows", shadow.clone()));
        assert_eq!((counts(&doc), spread(&doc)), (drawn, Some(1.0)), "position {position}");
    }
    // One wider on one side isn't as wide as a shadow all round.
    for (top, expected) in [(3, ((1, 1), Some(1.0))), (0, ((0, 1), Some(4.0)))] {
        let mut sides = styled(mask(1.0, 1.0, 2), "shadows", shadow.clone());
        sides["style"]["borders"][0]["sides"] = json!({"topInset": top, "rightInset": 0, "bottomInset": 0, "leftInset": 0});
        let doc = import(sides);
        assert_eq!((counts(&doc), spread(&doc)), expected, "{top} less at the top");
    }
    // Neither is one with dashes.
    let mut dashes = styled(mask(1.0, 1.0, 2), "shadows", shadow.clone());
    dashes["style"]["borderOptions"] =
        json!({"_class": "borderOptions", "isEnabled": true, "dashPattern": [4, 4], "lineCapStyle": 0, "lineJoinStyle": 0});
    let doc = import(dashes);
    assert_eq!((counts(&doc), spread(&doc)), ((1, 1), Some(1.0)));
    // A text's fill can be that of a later run.
    let runs = [(0, 1, "Helvetica", 20.0, [0.0, 0.0, 0.0, 0.0]), (1, 1, "Helvetica", 20.0, [0.0, 0.0, 0.0, 1.0])];
    let line = json!([{"_class": "border", "isEnabled": true, "fillType": 0, "thickness": 1, "position": 1, "color": color(0.0, 0.0, 0.0, 0.5)}]);
    let mut letters = styled(styled(text("Mask", 0.0, 0.0, 100.0, 50.0, "ab", &runs), "borders", line), "shadows", shadow.clone());
    letters["hasClippingMask"] = json!(true);
    assert_eq!(counts(&import(letters)), (0, 1));
    // Blurred with the mask, it stays with it.
    let blur = json!({"_class": "blur", "isEnabled": true, "radius": 2, "type": 0});
    assert_eq!(counts(&import(styled(mask(1.0, 1.0, 1), "blur", blur))), (1, 0));
}

/// The borders move over what a mask clips together, with all the import makes for that, or not at all.
#[test]
fn borders_of_a_mask_within_the_budget() {
    let line =
        |t: f64| json!({"_class": "border", "isEnabled": true, "fillType": 0, "thickness": t, "position": 1, "color": color(0.0, 0.0, 0.0, 1.0)});
    let masks = |mask: Value| with(styled(mask, "borders", json!([line(1.0), line(4.0)])), "hasClippingMask", json!(true));
    let part = |id: &str, x: f64| with(rect(id, x, 0.0, 60.0, 50.0), "booleanOperation", json!(1));
    let mut faded = r("Mask");
    faded["style"]["contextSettings"] = json!({"_class": "graphicsContextSettings", "blendMode": 0, "opacity": 0.5});
    let combined = shape_group("Mask", 0.0, 0.0, 100.0, 50.0, vec![part("One", 0.0), part("Two", 40.0)]);
    // One whose borders stay under it too, for its shadow.
    let mut dashed = styled(r("Mask"), "fills", json!([solid_fill(1.0, 1.0, 1.0, 1.0)]));
    dashed["style"]["borderOptions"] =
        json!({"_class": "borderOptions", "isEnabled": true, "dashPattern": [4, 4], "lineCapStyle": 0, "lineJoinStyle": 0});
    dashed["style"]["shadows"] = json!([{"_class": "shadow", "isEnabled": true, "blurRadius": 4, "offsetX": 0, "offsetY": 2, "spread": 0, "color": color(0.0, 0.0, 0.0, 0.3)}]);
    for (kind, mask) in [("plain", r("Mask")), ("faded", faded), ("combined", combined), ("dashed", dashed)] {
        let mut mask = masks(mask);
        if kind == "dashed" {
            mask["style"]["borders"].as_array_mut().unwrap().iter_mut().for_each(|b| b["position"] = json!(2));
        }
        let layers = vec![group("G", 0.0, 0.0, 100.0, 50.0, vec![mask, r("A")])];
        let z = sketch_zip("2026.3.1", 196, document(&["P"]), &[page("P", "Page", layers)], &[]);
        let mut moved = 0;
        for limit in 4..24 {
            let (doc, _) = super::import_within_nodes(&z, "f", limit).unwrap();
            let over = doc.nodes().filter(|n| n.name.ends_with("(border)")).count();
            let mask = doc.nodes().find(|n| n.is_mask);
            let copy = doc.nodes().find(|n| n.name.starts_with("Mask") && !n.is_mask && !n.strokes.is_empty());
            // Both over what is clipped, or, with room for the mask at all, still there under it.
            if over < 2 {
                assert!(mask.is_none() || copy.is_some(), "{kind}, {limit}: no border at all");
                continue;
            }
            // The two over it, and for the shadow the two under it, one of them the copy's own.
            let stroked = doc.nodes().filter(|n| !n.is_mask && !n.strokes.is_empty()).count();
            assert_eq!((over, stroked), if kind == "dashed" { (3, 4) } else { (2, 2) }, "{kind}, {limit}");
            moved += 1;
        }
        assert!(moved > 0 && moved < 20, "{kind}: {moved}");
    }
}

#[test]
fn display_p3_document() {
    let mut d = document(&["P"]);
    d["colorSpace"] = json!(2);
    let (doc, _) = open_doc(d, vec![], &[]);
    assert_eq!(doc.color_profile, ColorProfile::DisplayP3);
}

#[test]
fn style_on_frames_and_text_kinds_untouched() {
    // An artboard keeps its background when its style has no fills.
    let (doc, _) = open(vec![]);
    assert!(matches!(node(&doc, "Board").kind, NodeKind::Frame));
    assert_eq!(node(&doc, "Board").fills.len(), 1);
}

#[test]
fn shape_group_masks_clip() {
    // Sketch 51 and older: the mask is a shape group.
    let inner = with(r("Outline"), "booleanOperation", json!(-1));
    let mask = with(shape_group("Card", 0.0, 0.0, 100.0, 50.0, vec![inner]), "hasClippingMask", json!(true));
    let a = rect("A", 0.0, 0.0, 300.0, 300.0);
    let b = with(r("B"), "shouldBreakMaskChain", json!(true));
    let (doc, _) = open(vec![group("G", 0.0, 0.0, 300.0, 300.0, vec![mask, a, b])]);
    let m = node(&doc, "Card");
    assert!(m.is_mask);
    let holder = doc.node(m.parent.unwrap()).unwrap();
    let kids: Vec<&str> = holder.children.iter().map(|c| doc.node(*c).unwrap().name.as_str()).collect();
    assert_eq!(kids, ["Card", "A"]);
}

#[test]
fn masked_icon_keeps_its_geometry() {
    let oval = {
        let mut o = with(rect("Path", 0.0, 0.0, 67.0, 67.0), "booleanOperation", json!(-1));
        o["_class"] = json!("oval");
        o
    };
    let mask = styled(
        with(shape_group("Circle", 0.0, 0.0, 67.0, 67.0, vec![oval]), "hasClippingMask", json!(true)),
        "fills",
        json!([solid_fill(0.9, 0.9, 0.9, 1.0)]),
    );
    let p = |id: &str, x: f64, y: f64, w: f64, h: f64, op: i64| {
        with(shape_path(id, x, y, w, h, &[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0)], true), "booleanOperation", json!(op))
    };
    let content = styled(
        shape_group(
            "Body",
            12.0,
            12.0,
            45.0,
            62.0,
            vec![p("P1", 9.0, 9.0, 22.0, 22.0, -1), p("P2", 25.0, 15.0, 20.0, 15.0, 0), p("P3", 0.0, 17.0, 31.0, 45.0, 0)],
        ),
        "fills",
        json!([solid_fill(0.5, 0.5, 0.5, 1.0)]),
    );
    let (doc, _) = open(vec![group("Icon", 152.0, 20.0, 67.0, 67.0, vec![mask, content])]);
    let b = doc.world_bounds(node(&doc, "Circle").id).unwrap();
    assert_eq!((b.x0, b.y0, b.width(), b.height()), (152.0, 20.0, 67.0, 67.0), "mask");
    let b = doc.world_bounds(node(&doc, "Body").id).unwrap();
    assert!((b.x0 - 164.0).abs() < 1e-6 && (b.y0 - 41.0).abs() < 1e-6 && (b.width() - 45.0).abs() < 1e-6, "body {b:?}");
    assert!(matches!(node(&doc, "Circle").kind, NodeKind::Ellipse { .. }));
}

#[test]
fn two_styled_masks_each_draw() {
    let fill = json!([solid_fill(0.5, 0.5, 0.5, 1.0)]);
    let m1 = styled(with(r("Mask1"), "hasClippingMask", json!(true)), "fills", fill.clone());
    let m2 = styled(with(rect("Mask2", 200.0, 0.0, 100.0, 50.0), "hasClippingMask", json!(true)), "fills", fill);
    let (doc, _) = open(vec![group("G", 0.0, 0.0, 300.0, 50.0, vec![m1, r("A"), m2, rect("B", 200.0, 0.0, 10.0, 10.0)])]);
    // The drawn copy of the second mask isn't inside the first mask's group.
    let copy = doc.nodes().find(|n| n.name == "Mask2 (drawn)").unwrap();
    let first_group = node(&doc, "Mask1").parent.unwrap();
    assert_ne!(copy.parent, Some(first_group));
}

#[test]
fn bitmap_color_controls_become_filters() {
    let png = {
        let mut out = Vec::new();
        image::RgbaImage::new(2, 2).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    };
    let mut bitmap = r("Photo");
    bitmap["_class"] = json!("bitmap");
    bitmap["image"] = json!({"_class": "MSJSONFileReference", "_ref": "images/a.png"});
    bitmap["style"]["colorControls"] =
        json!({"_class": "colorControls", "isEnabled": true, "brightness": 0, "contrast": 1, "hue": 0.5, "saturation": 0});
    let (doc, warnings) = open_doc(document(&["P"]), vec![bitmap], &[("images/a.png", &png)]);
    let PaintKind::Image(img) = &node(&doc, "Photo").fills[0].kind else { panic!("no image") };
    assert_eq!(img.filters.saturation, -1.0);
    assert_eq!(img.filters.contrast, 0.0);
    assert!(warnings.iter().any(|w| w.contains("hue")), "{warnings:?}");
}

/// An alpha mask (`clippingMaskMode` 1) only masks: Sketch doesn't draw its fill under the content.
#[test]
fn alpha_masks_draw_no_copy() {
    let fill = json!([solid_fill(0.0, 0.0, 0.0, 1.0)]);
    let m = styled(with(with(r("Fade"), "hasClippingMask", json!(true)), "clippingMaskMode", json!(1)), "fills", fill);
    let (doc, _) = open(vec![group("G", 0.0, 0.0, 100.0, 50.0, vec![m, r("Photo")])]);
    assert!(!doc.nodes().any(|n| n.name == "Fade (drawn)"));
    assert_eq!(node(&doc, "Fade").mask_type, figcraft_doc::MaskType::Alpha);
}

/// A progressive opacity (Fade: `contextSettings.isProgressive` with a gradient) becomes an alpha
/// mask of that gradient over the layer, in a group in the layer's place.
#[test]
fn fades_become_alpha_masks() {
    let fade = json!({"_class": "graphicsContextSettings", "blendMode": 0, "opacity": 1, "isProgressive": true,
        "gradient": {"_class": "gradient", "gradientType": 0, "from": "{0.5, 0}", "to": "{0.5, 1}", "stops": [
            {"_class": "gradientStop", "position": 0, "color": color(0.0, 0.0, 0.0, 1.0)}, {"_class": "gradientStop", "position": 1, "color": color(0.0, 0.0, 0.0, 0.0)}]}});
    let l = styled(rect("Photo", 30.0, 40.0, 100.0, 50.0), "contextSettings", fade);
    let (doc, _) = open(vec![group("G", 0.0, 0.0, 200.0, 200.0, vec![l])]);
    // The group takes the layer's name too.
    let photo = doc.nodes().find(|n| n.name == "Photo" && matches!(n.kind, NodeKind::Rectangle)).unwrap();
    let wrap = doc.node(photo.parent.unwrap()).unwrap();
    assert_eq!(wrap.name, "Photo");
    assert!(matches!(wrap.kind, NodeKind::Group), "{:?}", wrap.kind);
    let mask = doc.node(wrap.children[0]).unwrap();
    assert!(mask.is_mask && mask.mask_type == figcraft_doc::MaskType::Alpha);
    assert!(matches!(mask.fills[0].kind, PaintKind::Gradient(_)));
    assert_eq!(doc.world_bounds(mask.id), doc.world_bounds(photo.id));
    let b = doc.world_bounds(photo.id).unwrap();
    assert_eq!((b.x0, b.y0, b.width(), b.height()), (30.0, 40.0, 100.0, 50.0));
}

/// Sketch's linear gradients run square in pixels: on a 200×100 layer, from the top left to the
/// bottom right, the stripes are at right angles to that line in pixels, not in the layer's 0–1.
#[test]
fn linear_gradients_are_square_in_pixels() {
    let g = json!({"_class": "fill", "isEnabled": true, "fillType": 1, "color": color(0.0, 0.0, 0.0, 1.0),
        "gradient": {"_class": "gradient", "gradientType": 0, "from": "{0, 0}", "to": "{1, 1}", "stops": [
            {"_class": "gradientStop", "position": 0, "color": color(0.0, 0.0, 0.0, 1.0)}, {"_class": "gradientStop", "position": 1, "color": color(1.0, 1.0, 1.0, 1.0)}]}});
    let (doc, _) = open(vec![styled(rect("Wide", 0.0, 0.0, 200.0, 100.0), "fills", json!([g]))]);
    let PaintKind::Gradient(g) = &node(&doc, "Wide").fills[0].kind else { panic!("not a gradient") };
    // The line runs (200, 100) in pixels; square to it, (−100, 200), is (−0.5, 2) in 0–1.
    let (wx, wy) = ((g.width.0 - g.from.0) * 200.0, (g.width.1 - g.from.1) * 100.0);
    assert!((wx * 200.0 + wy * 100.0).abs() < 1e-6, "{g:?}");
}

// Rules below were read off Sketch's own renders (sketchtool) of files built for each case.

/// Sketch's blur radius is the blur's standard deviation (Gaussian, background and motion blurs);
/// FigCraft's radius is twice it. A zoom blur stays a plain blur of half its radius.
#[test]
fn blur_radii_are_deviations() {
    let blur = |ty: i64| json!({"_class": "blur", "isEnabled": true, "radius": 6, "type": ty});
    let (doc, _) = open(vec![
        styled(r("Gaussian"), "blur", blur(0)),
        styled(r("Motion"), "blur", blur(1)),
        styled(r("Zoom"), "blur", blur(2)),
        styled(r("Background"), "blur", blur(3)),
    ]);
    let radius = |name: &str| match &node(&doc, name).effects[0].kind {
        EffectKind::LayerBlur(b) | EffectKind::BackgroundBlur(b) => b.radius,
        other => panic!("{name}: {other:?}"),
    };
    assert_eq!(radius("Gaussian"), 12.0);
    assert_eq!(radius("Motion"), 12.0);
    assert_eq!(radius("Zoom"), 3.0);
    assert_eq!(radius("Background"), 12.0);
}

/// Sketch's colour controls scale by the contrast about mid-grey, then add the brightness; the
/// filters give the same tone curve.
#[test]
fn bitmap_brightness_adds_after_contrast() {
    let png = {
        let mut out = Vec::new();
        image::RgbaImage::new(2, 2).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    };
    for (brightness, contrast) in [(-0.24, 1.0), (0.2, 1.0), (-0.2, 1.3), (0.1, 0.7), (-0.75, 1.0), (0.45, 1.0)] {
        let mut bitmap = r("Photo");
        bitmap["_class"] = json!("bitmap");
        bitmap["image"] = json!({"_class": "MSJSONFileReference", "_ref": "images/a.png"});
        bitmap["style"]["colorControls"] =
            json!({"_class": "colorControls", "isEnabled": true, "brightness": brightness, "contrast": contrast, "hue": 0, "saturation": 1});
        let (doc, _) = open_doc(document(&["P"]), vec![bitmap], &[("images/a.png", &png)]);
        let PaintKind::Image(img) = &node(&doc, "Photo").fills[0].kind else { panic!("no image") };
        let (e, c) = (2f64.powf(f64::from(img.filters.exposure) * 2.0), 1.0 + f64::from(img.filters.contrast));
        // Past FigCraft's ranges the slope stays exact and only the offset gives.
        assert!((e * c - contrast).abs() < 1e-4, "{brightness} {contrast}: slope {}", e * c);
        if !(-0.5..=0.375).contains(&brightness) {
            continue;
        }
        for v in [0.1, 0.4, 0.6, 0.9] {
            let figcraft = (v * e - 0.5) * c + 0.5;
            let sketch = (v - 0.5) * contrast + 0.5 + brightness;
            assert!((figcraft - sketch).abs() < 1e-4, "{brightness} {contrast} at {v}: {figcraft} vs {sketch}");
        }
    }
}

/// A bitmap's own image lies under its style's fills: a disabled fill leaves it showing, an
/// enabled one covers it.
#[test]
fn bitmap_image_under_its_fills() {
    let png = {
        let mut out = Vec::new();
        image::RgbaImage::new(2, 2).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    };
    let bitmap = |name: &str, enabled: bool| {
        let mut b = r(name);
        b["_class"] = json!("bitmap");
        b["image"] = json!({"_class": "MSJSONFileReference", "_ref": "images/a.png"});
        let mut f = solid_fill(1.0, 0.0, 0.0, 1.0);
        f["isEnabled"] = json!(enabled);
        styled(b, "fills", json!([f]))
    };
    let (doc, _) = open_doc(document(&["P"]), vec![bitmap("Off", false), bitmap("On", true)], &[("images/a.png", &png)]);
    for (name, solid_visible) in [("Off", false), ("On", true)] {
        let fills = &node(&doc, name).fills;
        assert_eq!(fills.len(), 2, "{name}");
        assert!(matches!(fills[0].kind, PaintKind::Image(_)) && fills[0].visible, "{name}");
        assert!(matches!(fills[1].kind, PaintKind::Solid { .. }), "{name}");
        assert_eq!(fills[1].visible, solid_visible, "{name}");
    }
}

/// An outline mask's opacity fades the mask (its drawn copy) and what it clips together; an alpha
/// mask's opacity is its alpha already, so nothing more fades.
#[test]
fn faded_masks_fade_what_they_clip() {
    let fill = json!([solid_fill(0.8, 0.8, 0.8, 1.0)]);
    let faded = |name: &str, mode: i64| {
        let mut m = styled(with(with(r(name), "hasClippingMask", json!(true)), "clippingMaskMode", json!(mode)), "fills", fill.clone());
        m["style"]["contextSettings"] = json!({"_class": "graphicsContextSettings", "blendMode": 0, "opacity": 0.5});
        m
    };
    let (doc, _) = open(vec![
        group("G1", 0.0, 0.0, 100.0, 50.0, vec![faded("Outline", 0), r("Clipped")]),
        group("G2", 0.0, 100.0, 100.0, 50.0, vec![faded("Alpha", 1), r("Faded")]),
    ]);
    let holder = doc.node(node(&doc, "Outline").parent.unwrap()).unwrap();
    assert!((holder.opacity - 0.5).abs() < 1e-6, "{}", holder.opacity);
    let kids: Vec<&str> = holder.children.iter().map(|c| doc.node(*c).unwrap().name.as_str()).collect();
    assert_eq!(kids, ["Outline (drawn)", "Outline", "Clipped"]);
    assert!((node(&doc, "Outline (drawn)").opacity - 1.0).abs() < 1e-6);
    assert!((node(&doc, "Clipped").opacity - 1.0).abs() < 1e-6);
    let alpha_parent = doc.node(node(&doc, "Alpha").parent.unwrap()).unwrap();
    assert!((alpha_parent.opacity - 1.0).abs() < 1e-6, "{}", alpha_parent.opacity);
}

/// `colorInterpolation` 1 mixes a gradient in OKLab, 2 in OKLCH; FigCraft gets sRGB stops along
/// the same colours (values from Sketch's render of this gradient), and a note.
#[test]
fn oklab_gradients_become_srgb_stops() {
    let stops = json!([{"_class": "gradientStop", "position": 0, "color": color(0.357, 0.294, 1.0, 1.0)},
                       {"_class": "gradientStop", "position": 1, "color": color(1.0, 0.478, 0.349, 1.0)}]);
    let grad = |mode: i64| {
        json!({"_class": "fill", "isEnabled": true, "fillType": 1, "color": color(0.0, 0.0, 0.0, 1.0),
        "gradient": {"_class": "gradient", "gradientType": 0, "colorInterpolation": mode, "from": "{0, 0.5}", "to": "{1, 0.5}", "stops": stops.clone()}})
    };
    let (doc, warnings) = open(vec![
        styled(r("Srgb"), "fills", json!([grad(0)])),
        styled(r("Oklab"), "fills", json!([grad(1)])),
        styled(r("Oklch"), "fills", json!([grad(2)])),
    ]);
    let middle = |name: &str| {
        let PaintKind::Gradient(g) = &node(&doc, name).fills[0].kind else { panic!("{name}: no gradient") };
        let mid = g.stops.iter().find(|s| (s.position - 0.5).abs() < 1e-6).map(|s| [s.color.r, s.color.g, s.color.b]);
        (g.stops.len(), mid)
    };
    assert_eq!(middle("Srgb"), (2, None));
    let near = |got: Option<[f32; 3]>, want: [f32; 3]| got.is_some_and(|g| g.iter().zip(want).all(|(a, b)| (a * 255.0 - b).abs() <= 2.0));
    let (n, mid) = middle("Oklab");
    assert_eq!(n, 17);
    assert!(near(mid, [170.0, 116.0, 184.0]), "{mid:?}");
    let (_, mid) = middle("Oklch");
    assert!(near(mid, [214.0, 75.0, 186.0]), "{mid:?}");
    assert!(warnings.iter().any(|w| w.contains("OKLab")), "{warnings:?}");
}

/// Sketch keeps a shadow's blur as typed and draws at most 100 of it.
#[test]
fn a_shadow_blurs_by_a_hundred_at_most() {
    let shadow = |blur: f64| json!([{"_class": "shadow", "isEnabled": true, "blurRadius": blur, "offsetX": 0, "offsetY": 30, "spread": 0, "color": color(0.0, 0.0, 0.0, 0.3)}]);
    let (doc, _) = open(vec![styled(r("Wide"), "shadows", shadow(146.0)), styled(r("Under"), "shadows", shadow(90.0))]);
    let blur = |name: &str| node(&doc, name).effects.iter().find_map(|e| if let EffectKind::DropShadow(s) = &e.kind { Some(s.radius) } else { None });
    assert_eq!((blur("Wide"), blur("Under")), (Some(100.0), Some(90.0)));
}
