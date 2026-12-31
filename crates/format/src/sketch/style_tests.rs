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

fn hue_bitmap(name: &str, radians: f64) -> Value {
    let mut layer = r(name);
    layer["_class"] = json!("bitmap");
    layer["image"] = json!({"_class": "MSJSONFileReference", "_ref": "images/shared"});
    layer["style"]["colorControls"] = json!({"_class": "colorControls", "isEnabled": true, "hue": radians});
    layer
}

#[test]
fn bitmap_hue_is_local_to_the_paint_and_survives_reopen_and_export() {
    use std::f64::consts::{PI, TAU};

    // A third of a turn cycles the RGB channels. Alpha and grey pixels stay put.
    let mut source = image::RgbaImage::new(4, 1);
    source.put_pixel(0, 0, image::Rgba([255, 0, 0, 255]));
    source.put_pixel(1, 0, image::Rgba([121, 62, 33, 107]));
    source.put_pixel(2, 0, image::Rgba([80, 80, 80, 255]));
    source.put_pixel(3, 0, image::Rgba([41, 12, 72, 0]));
    let mut png = Vec::new();
    source.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let mut off = hue_bitmap("Disabled", PI);
    off["style"]["colorControls"]["isEnabled"] = json!(false);
    let mut adjusted = hue_bitmap("Adjusted", TAU / 3.0);
    adjusted["style"]["colorControls"]["saturation"] = json!(1.25);
    adjusted["style"]["colorControls"]["contrast"] = json!(0.8);
    adjusted["style"]["colorControls"]["brightness"] = json!(0.1);
    let pattern = json!({"isEnabled": true, "fillType": 4, "image": {"_ref": "images/shared"}});
    adjusted["style"]["fills"] = json!([pattern]);
    let layers = vec![
        adjusted,
        hue_bitmap("Original", 0.0),
        hue_bitmap("Positive", TAU / 3.0),
        hue_bitmap("Negative", -TAU / 3.0),
        hue_bitmap("Half", PI),
        hue_bitmap("Back", -PI),
        hue_bitmap("Full", TAU),
        off,
    ];
    let (doc, warnings) = open_doc(document(&["P"]), layers, &[("images/shared", &png)]);
    let paint = |name, index: usize| {
        let PaintKind::Image(img) = &node(&doc, name).fills[index].kind else { panic!("no image on {name}") };
        img
    };
    let original = &paint("Original", 0).image;
    assert_eq!(doc.images[original].bytes().unwrap().as_slice(), png);
    assert_eq!(&paint("Disabled", 0).image, original);
    assert_eq!(&paint("Full", 0).image, original);
    assert_eq!(&paint("Adjusted", 1).image, original, "a pattern above the bitmap is a separate paint");
    assert_eq!(paint("Adjusted", 0).image, paint("Positive", 0).image);
    assert_eq!(paint("Half", 0).image, paint("Back", 0).image);
    let filters = paint("Adjusted", 0).filters;
    assert!(filters.saturation > 0.0 && filters.contrast < 0.0 && filters.exposure > 0.0);

    let check = |doc: &Document| {
        let pixels = |name| {
            let PaintKind::Image(img) = &node(doc, name).fills[0].kind else { panic!("no image on {name}") };
            image::load_from_memory(&doc.images[&img.image].bytes().unwrap()).unwrap().to_rgba8()
        };
        assert_eq!(pixels("Original"), source);
        let positive = pixels("Positive");
        assert_eq!(positive.get_pixel(0, 0).0, [0, 255, 0, 255]);
        assert_eq!(positive.get_pixel(1, 0).0, [33, 121, 62, 107]);
        assert_eq!(positive.get_pixel(2, 0), source.get_pixel(2, 0));
        assert_eq!(positive.get_pixel(3, 0).0[3], 0);
        assert_eq!(pixels("Negative").get_pixel(0, 0).0, [0, 0, 255, 255]);
        assert_eq!(pixels("Half").get_pixel(0, 0).0, [0, 255, 255, 255]);
    };
    check(&doc);
    assert!(warnings.iter().any(|w| w.contains("hue") && w.contains("pixels")), "{warnings:?}");
    let (saved, _) = crate::load_bytes(&crate::save_bytes(&doc, None).unwrap()).unwrap();
    check(&saved);
    let (export, _) = crate::fig::export(&saved, None).unwrap();
    check(&crate::fig::import(&export, "reopened.fig").unwrap().0);
}

#[test]
fn bitmap_hue_keeps_sixteen_bit_precision_without_an_unused_copy() {
    let source = image::ImageBuffer::from_pixel(1, 1, image::Rgba([50001u16, 15002, 3003, 38004]));
    let mut png = Vec::new();
    source.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let (doc, _) = open_doc(document(&["P"]), vec![hue_bitmap("Photo", std::f64::consts::TAU / 3.0)], &[("images/shared", &png)]);
    let PaintKind::Image(img) = &node(&doc, "Photo").fills[0].kind else { panic!("no image") };
    let adjusted = image::load_from_memory(&doc.images[&img.image].bytes().unwrap()).unwrap().to_rgba16();
    assert_eq!(adjusted.get_pixel(0, 0).0, [3003, 50001, 15002, 38004]);
    assert_eq!(doc.images.len(), 1);
}

#[test]
fn bitmap_hue_zero_turns_do_not_reencode_or_warn() {
    let mut png = Vec::new();
    image::RgbImage::new(1, 1).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let layers = vec![hue_bitmap("Zero", 0.0), hue_bitmap("Full", -std::f64::consts::TAU)];
    let (doc, warnings) = open_doc(document(&["P"]), layers, &[("images/shared", &png)]);
    assert!(!warnings.iter().any(|w| w.contains("hue")), "{warnings:?}");
    assert_eq!(doc.images.len(), 1);
    assert_eq!(doc.images.values().next().unwrap().bytes().unwrap().as_slice(), png);
}

#[test]
fn bitmap_hue_keeps_an_animation_intact_and_reports_what_was_skipped() {
    let mut gif = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut gif);
        let frames = [[255, 0, 0, 255], [0, 255, 0, 255]].map(|rgba| image::Frame::new(image::RgbaImage::from_pixel(2, 1, image::Rgba(rgba))));
        encoder.encode_frames(frames).unwrap();
    }
    let (doc, warnings) = open_doc(document(&["P"]), vec![hue_bitmap("Animation", 1.0)], &[("images/shared", &gif)]);
    let PaintKind::Image(img) = &node(&doc, "Animation").fills[0].kind else { panic!("no image") };
    assert_eq!(doc.images[&img.image].bytes().unwrap().as_slice(), gif);
    assert!(warnings.iter().any(|w| w.contains("hue") && w.contains("skipped")), "{warnings:?}");
}

#[test]
fn bitmap_hue_keeps_a_heif_sequence_with_a_decodable_primary_still() {
    use craft_heif::testdata::{Spec, build};
    use craft_image_codecs::{DecodeOptions, Format, Limits, decode_with, detect};
    use craft_media::isobmff::{HevcConfig, SampleEntry, boxes::find};

    // At 32 × 32 each image is one coded picture, also usable as a track sample.
    let picture = |y| build(&Spec::new(32, 32, &|_, _| [y, 90, 170]));
    let still = picture(90);
    let other = picture(150);
    let meta = find(&still, b"meta").unwrap();
    let iprp = find(&meta[4..], b"iprp").unwrap();
    let props = find(iprp, b"ipco").unwrap();
    let config = HevcConfig::parse(find(props, b"hvcC").unwrap()).unwrap();
    let samples = [&still, &other].map(|image| (find(image, b"mdat").unwrap(), true));
    let track = image_sequence(&still, SampleEntry::hevc(config, 32, 32), samples);
    let mut branded = track.clone();
    branded[20..24].copy_from_slice(b"msf1");
    let mut declared = still.clone();
    declared[20..24].copy_from_slice(b"hevc");

    // The movie alone must protect the source, without relying on a sequence
    // brand or on the decoder running out of room for the primary picture.
    let limits = Limits { max_pixels: 32 * 32, max_alloc: 64 * 1024, ..Default::default() };
    for (src, keep) in [(still, false), (track, true), (branded, true), (declared, true)] {
        assert_eq!(detect(&src), Some(Format::Heif));
        let decoded = decode_with(&src, &DecodeOptions { keep_orientation: false, limits }).unwrap();
        assert_eq!(decoded.dimensions(), (32, 32));
        let (doc, warnings) = open_doc(document(&["P"]), vec![hue_bitmap("Photo", 1.0)], &[("images/shared", &src)]);
        let PaintKind::Image(img) = &node(&doc, "Photo").fills[0].kind else { panic!("no image") };
        let bytes = doc.images[&img.image].bytes().unwrap();
        assert_eq!(doc.images.len(), 1);
        if keep {
            assert_eq!(bytes.as_slice(), src);
        } else {
            assert_eq!(detect(&bytes), Some(Format::Png));
        }
        assert_eq!(warnings.iter().any(|w| w.contains("hue") && w.contains("skipped")), keep, "{warnings:?}");
        assert_eq!(warnings.iter().any(|w| w.contains("hue") && w.contains("applied")), !keep, "{warnings:?}");
    }
}

#[test]
fn bitmap_hue_does_not_replace_an_undecodable_image() {
    // The dimensions still probe correctly, but the IDAT stream cannot be decoded.
    let mut broken = Vec::new();
    image::RgbaImage::new(2, 1).write_to(&mut std::io::Cursor::new(&mut broken), image::ImageFormat::Png).unwrap();
    let data = broken.windows(4).position(|w| w == b"IDAT").unwrap() + 4;
    broken[data] = 0;
    let (doc, warnings) = open_doc(document(&["P"]), vec![hue_bitmap("Broken", 1.0)], &[("images/shared", &broken)]);
    let PaintKind::Image(img) = &node(&doc, "Broken").fills[0].kind else { panic!("no image") };
    assert_eq!(doc.images[&img.image].bytes().unwrap().as_slice(), broken);
    assert!(warnings.iter().any(|w| w.contains("hue") && w.contains("skipped")), "{warnings:?}");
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
