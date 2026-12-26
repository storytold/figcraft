//! Drop shadows cast from the layer's outline, filled solid ([`Shadow::from_outline`]), beside others.

use base64::Engine;
use figcraft_color::{BlendMode, Color, Paint};
use figcraft_doc::{Document, Effect, EffectKind, NodeKind, Shadow};

use crate::{SvgOptions, export_svg};

/// A half transparent frame that shows its child outside it, with these shadows (cast from the
/// outline or not, spread), as SVG.
fn svg(shadows: &[(bool, f64)]) -> String {
    let mut d = Document::new("solid");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Section { contents_hidden: false }, "F", 0.0, 0.0, 160.0, 120.0).unwrap();
    let c = d.create(f, NodeKind::Rectangle, "C", 140.0, 30.0, 40.0, 40.0).unwrap();
    d.get_mut(c).unwrap().fills = vec![Paint::solid(Color::WHITE)];
    let shadow = |&(from_outline, spread): &(bool, f64)| {
        let s = Shadow { color: Color::BLACK, offset: (0.0, 4.0), radius: 0.0, spread, from_outline, ..Shadow::default() };
        Effect { kind: EffectKind::DropShadow(s), visible: true }
    };
    let n = d.get_mut(f).unwrap();
    (n.fills, n.effects) = (vec![Paint::solid(Color::WHITE)], shadows.iter().map(shadow).collect());
    n.fills[0].opacity = 0.5;
    export_svg(&d, &[f], &SvgOptions::default()).unwrap()
}

/// How many shadows come from the layer's pixels.
fn from_pixels(svg: &str) -> usize {
    svg.matches("<feOffset").count()
}

#[test]
fn a_shadow_from_the_outline_is_drawn_as_that_outline() {
    for spread in [0.0, 3.0] {
        let svg = svg(&[(true, spread)]);
        assert_eq!(from_pixels(&svg), 0, "spread {spread}: {svg}");
        assert!(svg.contains(r##"fill="#000000""##), "the outline, filled: {svg}");
    }
}

/// A shadow that isn't marked is cast from the pixels, children and all, whatever another one does.
#[test]
fn other_shadows_beside_it_still_come_from_the_pixels() {
    for spread in [0.0, 3.0] {
        assert_eq!(from_pixels(&svg(&[(false, spread)])), 1);
        assert_eq!(from_pixels(&svg(&[(false, spread), (true, 2.0)])), 1, "spread {spread}");
        assert_eq!(from_pixels(&svg(&[(true, 0.0), (false, spread)])), 1, "spread {spread}");
    }
}

/// Under a blurred layer that hides it, a shadow is drawn in the layer's filter, whose pixels are
/// what hides it; it is still cast from the outline, spread, not from those pixels.
#[test]
fn a_shadow_hidden_by_a_blurred_layer_is_cut_out_by_its_pixels() {
    for (show_behind, pixels, spread, kind) in [
        (false, 1, 0.0, NodeKind::Rectangle),
        (true, 0, 0.0, NodeKind::Rectangle),
        (false, 1, 3.0, NodeKind::Rectangle),
        (false, 1, 3.0, NodeKind::Frame),
    ] {
        let mut d = Document::new("blurred");
        let p = d.first_page().unwrap();
        let r = d.create(p, kind, "R", 0.25, 0.0, 40.0, 40.0).unwrap();
        let n = d.get_mut(r).unwrap();
        let s = Shadow { color: Color::BLACK, offset: (0.0, 4.0), from_outline: true, show_behind, spread, ..Shadow::default() };
        let blur = figcraft_doc::Blur { radius: 6.0, ..Default::default() };
        n.effects = [EffectKind::DropShadow(s), EffectKind::LayerBlur(blur)].map(|kind| Effect { kind, visible: true }).into();
        n.fills = vec![Paint::solid(Color::WHITE)];
        n.fills[0].opacity = 0.5;
        let bounds = Some(figcraft_geom::Rect::new(-60.0, -60.0, 100.0, 100.0));
        let svg = export_svg(&d, &[r], &SvgOptions { bounds, ..SvgOptions::default() }).unwrap();
        assert_eq!(
            (from_pixels(&svg), svg.matches(r#"operator="out""#).count()),
            (pixels, pixels),
            "shows behind {show_behind}, spread {spread}: {svg}"
        );
        if !show_behind {
            let offset = svg.split_once("<feOffset in=\"").unwrap().1.split_once('"').unwrap().0;
            let image = svg.split("<feImage ").find(|i| i.contains(&format!("result=\"{offset}\""))).expect("the shadow is cast from an image");
            let b64 = image.split_once("base64,").unwrap().1.split_once('"').unwrap().0;
            let image = String::from_utf8(base64::engine::general_purpose::STANDARD.decode(b64).unwrap()).unwrap();
            assert!(image.contains(r##"fill="#000000""##), "the outline, opaque: {image}");
            let view = image.split_once("viewBox=\"").unwrap().1.split_once('"').unwrap().0;
            assert!(!view.contains('.'), "on whole units: {image}");
            assert_eq!(image.contains(r#"stroke-width="6""#), spread > 0.0, "grown by the spread: {image}");
        }
    }
}

/// Round a translucent fill one even-odd path shows the shadow, as on the canvas; an opaque one is
/// cut out of it.
#[test]
fn a_shadow_round_a_translucent_fill_shows_through_one_path() {
    for (opacity, inside) in [(0.5, 1), (1.0, 0)] {
        let mut d = Document::new("translucent");
        let p = d.first_page().unwrap();
        let r = d.create(p, NodeKind::Rectangle, "R", 0.0, 0.0, 40.0, 40.0).unwrap();
        let n = d.get_mut(r).unwrap();
        let s = Shadow { color: Color::BLACK, offset: (0.0, 0.0), radius: 0.0, spread: 0.5, from_outline: true, ..Shadow::default() };
        n.effects = vec![Effect { kind: EffectKind::DropShadow(s), visible: true }];
        n.fills = vec![Paint::solid(Color::WHITE)];
        n.fills[0].opacity = opacity;
        let svg = export_svg(&d, &[r], &SvgOptions::default()).unwrap();
        let count = |op: &str| svg.matches(&format!("in2=\"cover\" operator=\"{op}\"")).count();
        assert_eq!((count("in"), count("out")), (inside, 1 - inside), "a fill at {opacity}: {svg}");
        // The images' sides are on whole units.
        let image = svg.split_once("<feImage ").unwrap().1;
        assert!(image.contains(r#"x="-2" y="-2""#) || image.contains(r#"x="-1" y="-1""#), "{image}");
    }
}

/// A filter can't blend with what is under the layer, so a shadow with a blend mode stays apart
/// from it, cut out by an image of the blurred layer's pixels.
#[test]
fn a_blended_shadow_hidden_by_a_blurred_layer_keeps_its_blend_mode() {
    for spread in [0.0, 3.0] {
        let mut d = Document::new("blended");
        let p = d.first_page().unwrap();
        let r = d.create(p, NodeKind::Rectangle, "R", 0.0, 0.0, 40.0, 40.0).unwrap();
        let n = d.get_mut(r).unwrap();
        let blend = figcraft_color::BlendMode::Multiply;
        let s = Shadow { color: Color::BLACK, offset: (0.0, 4.0), from_outline: true, show_behind: false, spread, blend, ..Shadow::default() };
        let blur = figcraft_doc::Blur { radius: 6.0, ..Default::default() };
        n.effects = [EffectKind::DropShadow(s), EffectKind::LayerBlur(blur)].map(|kind| Effect { kind, visible: true }).into();
        n.fills = vec![Paint::solid(Color::WHITE)];
        let bounds = Some(figcraft_geom::Rect::new(-60.0, -60.0, 100.0, 100.0));
        let svg = export_svg(&d, &[r], &SvgOptions { bounds, ..SvgOptions::default() }).unwrap();
        assert!(svg.contains("mix-blend-mode:multiply") && from_pixels(&svg) == 0, "spread {spread}: {svg}");
        let cover = svg.split("<feImage ").find(|i| i.contains(r#"result="cover""#)).expect("cut out by an image");
        let b64 = cover.split_once("base64,").unwrap().1.split_once('"').unwrap().0;
        let image = String::from_utf8(base64::engine::general_purpose::STANDARD.decode(b64).unwrap()).unwrap();
        let png = image.split_once("base64,").expect("of pixels").1.split_once('"').unwrap().0;
        let png = base64::engine::general_purpose::STANDARD.decode(png).unwrap();
        let pix = figcraft_render::Pixmap::decode_png(&png).unwrap();
        let (w, h) = (pix.width(), pix.height());
        assert!(pix.pixel(w / 2, h / 2).unwrap().alpha() > 250, "the layer");
        // Black would be the shadow; the blurred layer is white, and fades out.
        assert!(pix.pixels().iter().all(|p| p.red() == p.alpha()) && pix.pixels().iter().any(|p| (1..200).contains(&p.alpha())));
    }
}

/// A white square with these shadows (fill, blend mode, showing behind, cast from the outline),
/// each cast right of it, blurred or not, as SVG.
fn stacked(layer: BlendMode, blurred: bool, shadows: &[(&str, BlendMode, bool, bool)]) -> String {
    let mut d = Document::new("stacked");
    let p = d.first_page().unwrap();
    let r = d.create(p, NodeKind::Rectangle, "R", 0.0, 0.0, 40.0, 40.0).unwrap();
    let n = d.get_mut(r).unwrap();
    (n.blend, n.opacity, n.fills) = (layer, 0.5, vec![Paint::solid(Color::WHITE)]);
    for &(color, blend, show_behind, from_outline) in shadows {
        let color = Color::from_hex(color).unwrap();
        let s = Shadow { color, offset: (60.0, 0.0), radius: 0.0, spread: 0.0, blend, show_behind, from_outline, ..Shadow::default() };
        n.effects.push(Effect { kind: EffectKind::DropShadow(s), visible: true });
    }
    if blurred {
        n.effects.push(Effect { kind: EffectKind::LayerBlur(figcraft_doc::Blur { radius: 6.0, ..Default::default() }), visible: true });
    }
    let bounds = Some(figcraft_geom::Rect::new(-60.0, -60.0, 160.0, 100.0));
    export_svg(&d, &[r], &SvgOptions { bounds, ..SvgOptions::default() }).unwrap()
}

/// Shadows lie over one another in the order of the effects: those of a blurred layer are all
/// drawn in its filter, or none is.
#[test]
fn a_blurred_layers_shadows_keep_their_order() {
    let (normal, multiply) = (BlendMode::Normal, BlendMode::Multiply);
    for second in [("#0000ff", multiply, false, true), ("#0000ff", normal, true, true)] {
        let svg = stacked(BlendMode::PassThrough, true, &[("#ff0000", normal, false, true), second]);
        let (red, blue) = (svg.rfind("#FF0000"), svg.rfind("#0000FF"));
        assert!(red.is_some() && red < blue, "{svg}");
        assert_eq!(from_pixels(&svg), 0, "{svg}");
    }
    // One cast from the pixels is in the filter, and so are the others then.
    for second in [("#0000ff", normal, false, true), ("#0000ff", normal, true, true)] {
        assert_eq!(from_pixels(&stacked(BlendMode::PassThrough, true, &[("#ff0000", normal, false, false), second])), 2);
    }
}

/// Under a layer that is a group (a blend mode of its own, Normal included) blended shadows blend
/// among themselves, not with what is under the layer; a pass-through layer's do.
#[test]
fn blended_shadows_are_a_group_under_a_layer_that_is_one() {
    for blurred in [false, true] {
        for (layer, grouped) in [(BlendMode::Normal, true), (BlendMode::PassThrough, false)] {
            let svg = stacked(layer, blurred, &[("#ff0000", BlendMode::Multiply, false, true), ("#0000ff", BlendMode::Multiply, false, true)]);
            let group = svg.find(r#"<g opacity="0.5" style="isolation:isolate">"#);
            assert_eq!(group.is_some(), grouped, "{layer:?}, blurred {blurred}: {svg}");
            assert_eq!(svg.matches("mix-blend-mode:multiply").count(), 2);
            // The group carries the layer's opacity, or each shadow does.
            assert_eq!(svg.matches(r#"<g opacity="1" style="mix-blend-mode:multiply""#).count(), if grouped { 2 } else { 0 }, "{svg}");
        }
    }
}
