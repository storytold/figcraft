//! Masks in SVG export: vector masks as clip paths, alpha and luminance masks as the mask layer
//! drawn (gradients and opacity kept), alpha ones marked `mask-type:alpha`.

use figcraft_color::{Color, ColorStop, Gradient, GradientKind, Paint};
use figcraft_doc::{Document, MaskType, NodeId, NodeKind};

use super::*;

/// A group holding a mask of `kind` (a white → clear gradient over the left half) over a red square.
fn masked(kind: MaskType) -> (Document, NodeId) {
    let mut d = Document::new("masks");
    let p = d.first_page().unwrap();
    let g = d.create(p, NodeKind::Group, "G", 0.0, 0.0, 100.0, 100.0).unwrap();
    let m = d.create(g, NodeKind::Rectangle, "M", 0.0, 0.0, 50.0, 100.0).unwrap();
    let stops = vec![ColorStop { position: 0.0, color: Color::WHITE }, ColorStop { position: 1.0, color: Color::new(0.0, 0.0, 0.0, 0.0) }];
    let node = d.get_mut(m).unwrap();
    node.fills = vec![Paint::gradient(Gradient { kind: GradientKind::Linear, stops, from: (0.0, 0.5), to: (1.0, 0.5), width: (0.0, 1.0) })];
    node.is_mask = true;
    node.mask_type = kind;
    let r = d.create(g, NodeKind::Rectangle, "R", 0.0, 0.0, 100.0, 100.0).unwrap();
    d.get_mut(r).unwrap().fills = vec![Paint::solid(Color::from_hex("FF0000").unwrap())];
    (d, g)
}

fn mask_def(svg: &str) -> &str {
    let start = svg.find("<mask").unwrap();
    let end = svg[start..].find("</mask>").unwrap();
    &svg[start..start + end]
}

#[test]
fn each_mask_type_exports_as_it_masks() {
    let export = |kind| {
        let (d, g) = masked(kind);
        export_svg(&d, &[g], &SvgOptions::default()).unwrap()
    };
    let vector = export(MaskType::Vector);
    assert!(vector.contains("<clipPath") && vector.contains("clip-path=\"url(#clip") && !vector.contains("<mask"), "{vector}");
    let luminance = export(MaskType::Luminance);
    assert!(luminance.contains("<linearGradient") && mask_def(&luminance).contains("url(#"), "{luminance}");
    assert!(!mask_def(&luminance).contains("mask-type"), "{luminance}");
    let alpha = export(MaskType::Alpha);
    assert!(mask_def(&alpha).contains("style=\"mask-type:alpha\"") && mask_def(&alpha).contains("url(#"), "{alpha}");
    // The mask layer itself isn't drawn outside its mask.
    assert_eq!(alpha.matches("url(#paint").count(), 1, "{alpha}");
}

#[test]
fn masks_survive_export_and_import() {
    for kind in [MaskType::Vector, MaskType::Luminance, MaskType::Alpha] {
        let (d, g) = masked(kind);
        let svg = export_svg(&d, &[g], &SvgOptions::default()).unwrap();
        let mut d2 = Document::new("back");
        let p = d2.first_page().unwrap();
        let f = import_svg(&mut d2, svg.as_bytes(), p, 0.0, 0.0, "x").unwrap();
        let mask = d2.subtree(f).into_iter().filter_map(|i| d2.node(i)).find(|n| n.is_mask).unwrap();
        assert_eq!(mask.mask_type, kind);
    }
}

#[test]
fn a_shown_mask_draws_under_what_it_masks() {
    let (mut d, g) = masked(MaskType::Alpha);
    let m = d.node(g).unwrap().children[0];
    d.get_mut(m).unwrap().show_mask = true;
    let svg = export_svg(&d, &[g], &SvgOptions::default()).unwrap();
    // Its paint is used in the mask and by the layer drawn before the masked group.
    assert_eq!(svg.matches("url(#paint").count(), 2, "{svg}");
    let body = &svg[..svg.find("<defs>").unwrap()];
    assert!(body.find("url(#paint").unwrap() < body.find("mask=\"url(#").unwrap(), "{svg}");
}

/// A page holding `levels` groups each masked by a shown group mask that holds the next group, a
/// square at the bottom; and the outermost group.
fn nested_shown_masks(levels: usize) -> (Document, NodeId, NodeId) {
    let mut d = Document::new("nested shown masks");
    let p = d.first_page().unwrap();
    let top = d.create(p, NodeKind::Group, "G", 0.0, 0.0, 10.0, 10.0).unwrap();
    let mut g = top;
    for _ in 0..levels {
        let m = d.create(g, NodeKind::Group, "Mask", 0.0, 0.0, 10.0, 10.0).unwrap();
        let n = d.get_mut(m).unwrap();
        (n.is_mask, n.show_mask) = (true, true);
        let r = d.create(g, NodeKind::Rectangle, "Content", 0.0, 0.0, 10.0, 10.0).unwrap();
        d.get_mut(r).unwrap().fills = vec![Paint::solid(Color::BLACK)];
        g = d.create(m, NodeKind::Group, "G", 0.0, 0.0, 10.0, 10.0).unwrap();
    }
    let r = d.create(g, NodeKind::Rectangle, "Leaf", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(r).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    (d, p, top)
}

#[test]
fn nested_shown_masks_export_once_per_level() {
    // 2^40 walks (and mask definitions) if each level's mask drew its shown masks again.
    let (d, _, g) = nested_shown_masks(40);
    let svg = export_svg(&d, &[g], &SvgOptions::default()).unwrap();
    assert!(svg.matches("<mask").count() < 40 * 40, "{} masks", svg.matches("<mask").count());
}

#[test]
fn a_shown_mask_in_a_pattern_filling_a_mask_still_draws() {
    let (mut d, g) = masked(MaskType::Alpha);
    let m = d.node(g).unwrap().children[0];
    // The pattern's source: a group holding only a shown vector mask (whose colour only its
    // visible copy draws).
    let sources = d.add_page("Sources");
    let src = d.create(sources, NodeKind::Group, "Source", 0.0, 0.0, 20.0, 20.0).unwrap();
    let r = d.create(src, NodeKind::Rectangle, "Shown", 0.0, 0.0, 20.0, 20.0).unwrap();
    let n = d.get_mut(r).unwrap();
    n.fills = vec![Paint::solid(Color::from_hex("00FF00").unwrap())];
    (n.is_mask, n.show_mask, n.mask_type) = (true, true, MaskType::Vector);
    let pattern = figcraft_color::PatternPaint::new(src.0);
    d.get_mut(m).unwrap().fills = vec![Paint { kind: figcraft_color::PaintKind::Pattern(pattern), ..Paint::solid(Color::WHITE) }];
    let svg = export_svg(&d, &[g], &SvgOptions::default()).unwrap();
    assert!(svg.contains("#00FF00"), "{svg}");
}

#[test]
fn a_shown_mask_inside_a_mask_also_masks_for_it() {
    // An outer group masked by the group holding a shown alpha mask: that mask draws in the
    // outer mask (written once, used again for its own mask).
    let (mut d, g) = masked(MaskType::Alpha);
    let m = d.node(g).unwrap().children[0];
    d.get_mut(m).unwrap().show_mask = true;
    let p = d.first_page().unwrap();
    let outer = d.create(p, NodeKind::Group, "Outer", 0.0, 0.0, 100.0, 100.0).unwrap();
    d.reparent(g, outer, Some(0)).unwrap();
    d.get_mut(g).unwrap().is_mask = true;
    let r = d.create(outer, NodeKind::Rectangle, "Green", 0.0, 0.0, 100.0, 100.0).unwrap();
    d.get_mut(r).unwrap().fills = vec![Paint::solid(Color::from_hex("00FF00").unwrap())];
    let svg = export_svg(&d, &[outer], &SvgOptions::default()).unwrap();
    assert_eq!(svg.matches("<g id=\"shown").count(), 1, "{svg}");
    assert_eq!(svg.matches("url(#paint").count(), 1, "{svg}");
    assert_eq!(svg.matches("href=\"#shown").count(), 2, "{svg}");
    // The outer mask is the one the green content goes through, and it uses the drawing.
    let green = svg.find("#00FF00").unwrap();
    let outer_mask = &svg[svg[..green].rfind("mask=\"url(#").unwrap() + 11..];
    let outer_id = &outer_mask[..outer_mask.find(')').unwrap()];
    let def = &svg[svg.find(&format!("<mask id=\"{outer_id}\"")).unwrap()..];
    let def = &def[..def.find("</mask>").unwrap()];
    assert!(def.contains("href=\"#shown"), "{svg}");
}
