//! Effects in the PDF: inner shadow images go over the fills and under the children and strokes
//! (the renderer's order); progressive blurs are drawn by the renderer like the PNG export.

use super::*;
use crate::backdrop_tests::{pdf_vs_png, scene};
use crate::tests::inflated;
use figcraft_color::{Color, Paint};
use figcraft_doc::{Blur, BlurType, Effect, EffectKind, NodeKind, Shadow, StrokeAlign};

const FILL: &str = "0.2 0.4 0.8 rg";
const CHILD: &str = "1 0 0 rg";
const STROKE: &str = "0 1 0 rg";

/// A blue 100 × 100 `kind` with a green inside stroke and an inner shadow (and a red child when a
/// frame); the page content stream.
fn content(kind: NodeKind) -> String {
    let mut d = Document::new("pdf order");
    let p = d.first_page().unwrap();
    let r = d.create(p, kind, "R", 0.0, 0.0, 100.0, 100.0).unwrap();
    let n = d.get_mut(r).unwrap();
    n.fills = vec![Paint::solid(Color::from_hex("3366CC").unwrap())];
    n.strokes = vec![Paint::solid(Color::from_hex("00FF00").unwrap())];
    n.stroke.weight = 10.0;
    n.stroke.align = StrokeAlign::Inside;
    n.effects = vec![Effect { kind: EffectKind::InnerShadow(Shadow::default()), visible: true }];
    if n.kind.is_frame_like() {
        let c = d.create(r, NodeKind::Rectangle, "C", 20.0, 20.0, 40.0, 40.0).unwrap();
        d.get_mut(c).unwrap().fills = vec![Paint::solid(Color::from_hex("FF0000").unwrap())];
    }
    inflated(&export_pdf(&d, &[r], &PdfOptions::default()).unwrap())
}

#[test]
fn inner_shadows_go_over_fills_and_under_strokes() {
    let c = content(NodeKind::Rectangle);
    let (fill, shadow, stroke) = (c.find(FILL).unwrap(), c.find(" Do").unwrap(), c.find(STROKE).unwrap());
    assert!(fill < shadow && shadow < stroke, "{c}");
}

#[test]
fn a_frames_children_go_over_its_inner_shadow() {
    let c = content(NodeKind::Frame);
    let (fill, shadow, child, stroke) = (c.find(FILL).unwrap(), c.find(" Do").unwrap(), c.find(CHILD).unwrap(), c.find(STROKE).unwrap());
    assert!(fill < shadow && shadow < child && child < stroke, "{c}");
}

#[test]
fn pdf_progressive_background_blur_matches_the_png() {
    let b = Blur { radius: 16.0, blur_type: BlurType::Progressive, start_radius: 2.0, start: (0.0, 0.5), end: (1.0, 0.5), ..Blur::default() };
    let (d, f, pane) = scene(EffectKind::BackgroundBlur(b));
    let diff = pdf_vs_png(&d, f, pane);
    assert!(diff <= 3, "{diff}");
}

#[test]
fn progressive_layer_blur_is_rasterised() {
    let images = |d: &Document, id| count_images(&export_pdf(d, &[id], &PdfOptions::default()).unwrap());
    let (mut d, f, pane) = scene(EffectKind::LayerBlur(Blur::uniform(0.0)));
    d.get_mut(pane).unwrap().fills = vec![Paint::solid(Color::WHITE)];
    let plain = images(&d, f);
    let b = Blur { radius: 12.0, blur_type: BlurType::Progressive, ..Blur::default() };
    d.get_mut(pane).unwrap().effects = vec![Effect { kind: EffectKind::LayerBlur(b), visible: true }];
    assert!(images(&d, f) > plain);
}

#[test]
fn a_shader_layer_is_the_renderers_image_with_its_transparency() {
    // A half-transparent blue rectangle: vector without the shader, the renderer's image with it
    // (the pixels the PNG export draws), its coverage kept as the image's soft mask.
    let mut d = Document::new("pdf shader");
    let p = d.first_page().unwrap();
    let r = d.create(p, NodeKind::Rectangle, "R", 0.0, 0.0, 100.0, 100.0).unwrap();
    d.get_mut(r).unwrap().fills = vec![Paint::solid(Color::from_hex("3366CC80").unwrap())];
    let plain = export_pdf(&d, &[r], &PdfOptions::default()).unwrap();
    d.get_mut(r).unwrap().effects = vec![Effect { kind: EffectKind::Shader(figcraft_doc::Shader::default()), visible: true }];
    let shaded = export_pdf(&d, &[r], &PdfOptions::default()).unwrap();
    assert!(inflated(&plain).contains(FILL), "the plain layer is vector");
    assert!(!inflated(&shaded).contains(FILL), "the shaded layer isn't drawn as vector too");
    // The colour image and its soft mask (an image of its own).
    assert_eq!(count_images(&shaded), count_images(&plain) + 2);
    assert!(String::from_utf8_lossy(&shaded).contains("/SMask"), "the image keeps the layer's transparency");
    // The same pattern written as code is the same PDF; code that can't be drawn leaves it vector.
    let code = |source: &str| {
        let s = figcraft_doc::Shader { pattern: figcraft_doc::ShaderPattern::Code, source: source.into(), ..figcraft_doc::Shader::default() };
        vec![Effect { kind: EffectKind::Shader(s), visible: true }]
    };
    d.get_mut(r).unwrap().effects = code("0.5 + 0.5 * sin(tau * x)");
    assert!(export_pdf(&d, &[r], &PdfOptions::default()).unwrap() == shaded);
    d.get_mut(r).unwrap().effects = code("0.5 + ");
    assert!(export_pdf(&d, &[r], &PdfOptions::default()).unwrap() == plain);
}

#[test]
fn a_pattern_source_with_code_that_cant_be_drawn_stays_vector() {
    use figcraft_color::{PaintKind, PatternPaint};
    let mut d = Document::new("pdf pattern");
    let page = d.first_page().unwrap();
    let sources = d.add_page("Sources");
    let src = d.create(sources, NodeKind::Rectangle, "Cell", 0.0, 0.0, 20.0, 20.0).unwrap();
    d.get_mut(src).unwrap().fills = vec![Paint::solid(Color::from_hex("3366CC").unwrap())];
    let r = d.create(page, NodeKind::Rectangle, "R", 0.0, 0.0, 100.0, 100.0).unwrap();
    d.get_mut(r).unwrap().fills = vec![Paint { kind: PaintKind::Pattern(PatternPaint::new(src.0)), ..Paint::solid(Color::WHITE) }];
    let plain = export_pdf(&d, &[r], &PdfOptions::default()).unwrap();
    let broken = figcraft_doc::Shader { pattern: figcraft_doc::ShaderPattern::Code, source: "0.5 + ".into(), ..figcraft_doc::Shader::default() };
    d.get_mut(src).unwrap().effects = vec![Effect { kind: EffectKind::Shader(broken), visible: true }];
    assert_eq!(count_images(&export_pdf(&d, &[r], &PdfOptions::default()).unwrap()), count_images(&plain));
}

#[test]
fn a_shader_over_a_backdrop_effect_is_one_image_with_the_backdrop_in_it() {
    // On the canvas the shader recolours the blur or glass in its layer: the PDF holds the pane
    // as one image (and its soft mask), as many as a shaded pane alone, with no backdrop apart.
    let images = |back: Option<EffectKind>| {
        let (mut d, f, pane) = scene(EffectKind::Shader(figcraft_doc::Shader::default()));
        let n = d.get_mut(pane).unwrap();
        n.fills = vec![Paint::solid(Color::from_hex("FFFFFF40").unwrap())];
        if let Some(b) = back {
            n.effects.insert(0, Effect { kind: b, visible: true });
        }
        count_images(&export_pdf(&d, &[f], &PdfOptions::default()).unwrap())
    };
    let alone = images(None);
    for back in [EffectKind::BackgroundBlur(Blur::uniform(8.0)), EffectKind::Glass(figcraft_doc::Glass::default())] {
        assert_eq!(images(Some(back.clone())), alone, "{back:?}");
    }
}

fn count_images(pdf: &[u8]) -> usize {
    String::from_utf8_lossy(pdf).matches("/Subtype/Image").count()
}
