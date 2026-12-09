//! Plus darker in the PDF: the layer and what lies under it are one image with the PNG export's
//! pixels; every other blend mode stays a PDF blend mode.

use figcraft_color::{BlendMode, Color, Paint};
use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_geom::Affine;
use figcraft_render::{Alone, Pixmap, View};

use crate::draw::Exporter;
use crate::plus_darker::{Scope, own_layer};
use crate::{PdfOptions, export_pdf};

fn solid(d: &mut Document, id: NodeId, hex: &str) {
    d.get_mut(id).unwrap().fills = vec![Paint::solid(Color::from_hex(hex).unwrap())];
}

/// A red frame with blue and green stripes, and a grey ellipse pane (80..200 × 40..120) over them;
/// with `group`, the pane is in a group over a yellow rectangle.
fn scene(group: bool) -> (Document, NodeId, Option<NodeId>, NodeId) {
    let mut d = Document::new("pdf plus darker");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "Frame", 0.0, 0.0, 240.0, 160.0).unwrap();
    solid(&mut d, f, "E03030");
    for (i, x) in [30.0, 90.0, 150.0].into_iter().enumerate() {
        let s = d.create(f, NodeKind::Rectangle, "Stripe", x, 0.0, 30.0, 160.0).unwrap();
        solid(&mut d, s, if i % 2 == 0 { "2040E0" } else { "20C060" });
    }
    let g = group.then(|| d.create(f, NodeKind::Group, "G", 60.0, 30.0, 160.0, 100.0).unwrap());
    if let Some(g) = g {
        let back = d.create(g, NodeKind::Rectangle, "Back", 60.0, 30.0, 160.0, 100.0).unwrap();
        solid(&mut d, back, "F0C040");
    }
    let pane = d
        .create(g.unwrap_or(f), NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 }, "Pane", 80.0, 40.0, 120.0, 80.0)
        .unwrap();
    solid(&mut d, pane, "909090");
    (d, f, g, pane)
}

fn exporter<'a>(d: &'a Document, opts: &'a PdfOptions, frame: NodeId) -> Exporter<'a> {
    let mut ex = Exporter::new(d, opts);
    let b = figcraft_render::export_bounds(d, frame).unwrap();
    ex.page_origin = Affine::translate((-b.x0, -b.y0));
    ex.page_rect = b;
    ex.page_ids = vec![frame];
    ex
}

/// The largest channel difference between `pix` (covering `view`) and the same area of `png`
/// (the frame's export, its origin at the page's).
fn diff(pix: &Pixmap, view: &View, png: &Pixmap) -> u8 {
    let (ox, oy) = ((view.origin.0 * view.scale).round() as u32, (view.origin.1 * view.scale).round() as u32);
    let mut worst = 0;
    for y in 0..pix.height().min(png.height() - oy) {
        for x in 0..pix.width().min(png.width() - ox) {
            let i = (((y + oy) * png.width() + x + ox) * 4) as usize;
            let j = ((y * pix.width() + x) * 4) as usize;
            for c in 0..4 {
                worst = worst.max(png.data()[i + c].abs_diff(pix.data()[j + c]));
            }
        }
    }
    worst
}

/// The PDF's image of the pane against the PNG export of the frame: what the PDF shows over the
/// pane's bounds (an opaque image over vectors) against the PNG's pixels there. `green`: the most
/// green the PNG keeps at the pane's middle (grey over red; multiply keeps more than plus darker).
fn pdf_vs_png(d: &Document, frame: NodeId, pane: NodeId, green: u8) -> u8 {
    let opts = PdfOptions::default();
    let ex = exporter(d, &opts, frame);
    let (pix, view) = ex.plus_darker_pixels(pane).unwrap();
    let png = figcraft_render::render_node(d, frame, view.scale).unwrap();
    assert!(pix.pixels().iter().all(|p| p.alpha() == 255), "the image covers what lies under it");
    // Plus darker, not multiply: grey over red takes the green out (multiply leaves 24).
    let mid = ((80.0 * view.scale) as u32 * png.width() + (140.0 * view.scale) as u32) as usize * 4;
    assert!(png.data()[mid + 1] <= green, "{:?}", &png.data()[mid..mid + 4]);
    diff(&pix, &view, &png)
}

fn images(pdf: &[u8]) -> usize {
    String::from_utf8_lossy(pdf).matches("/Subtype/Image").count()
}

#[test]
fn a_plus_darker_layer_matches_the_png() {
    let (mut d, f, _, pane) = scene(false);
    d.get_mut(pane).unwrap().blend = BlendMode::PlusDarker;
    let diff = pdf_vs_png(&d, f, pane, 2);
    assert!(diff <= 3, "{diff}");
}

#[test]
fn a_plus_darker_paint_matches_the_png() {
    let (mut d, f, _, pane) = scene(false);
    d.get_mut(pane).unwrap().fills[0].blend = BlendMode::PlusDarker;
    let diff = pdf_vs_png(&d, f, pane, 2);
    assert!(diff <= 3, "{diff}");
}

#[test]
fn a_translucent_plus_darker_layer_with_a_shadow_matches_the_png() {
    let (mut d, f, _, pane) = scene(false);
    let n = d.get_mut(pane).unwrap();
    n.blend = BlendMode::PlusDarker;
    n.opacity = 0.6;
    n.effects = vec![figcraft_doc::Effect::drop_shadow()];
    // 40% of the red's green shows through (multiply would leave 34).
    let diff = pdf_vs_png(&d, f, pane, 21);
    assert!(diff <= 3, "{diff}");
}

#[test]
fn plus_darker_inside_a_layer_of_its_own_blends_with_its_content() {
    // A group at half opacity: the pane blends with the group's yellow, and the group's image goes
    // into the PDF's group, which then goes on at half opacity.
    let (mut d, f, g, pane) = scene(true);
    let g = g.unwrap();
    d.get_mut(g).unwrap().opacity = 0.5;
    d.get_mut(pane).unwrap().blend = BlendMode::PlusDarker;
    let opts = PdfOptions::default();
    let mut ex = exporter(&d, &opts, f);
    ex.scopes.push(Scope::Layer(g));
    let (pix, view) = ex.plus_darker_pixels(pane).unwrap();
    let mut plain = d.clone();
    plain.get_mut(g).unwrap().opacity = 1.0;
    let content = figcraft_render::render_alone(&plain, g, &view, Alone::Plain, false).unwrap();
    assert!(
        diff(&pix, &view, &{
            // `diff` reads the PNG from the page's origin: put the content there.
            let s = view.scale;
            let mut page = Pixmap::new(pix.width() + (view.origin.0 * s).round() as u32, pix.height() + (view.origin.1 * s).round() as u32).unwrap();
            page.draw_pixmap(
                (view.origin.0 * s).round() as i32,
                (view.origin.1 * s).round() as i32,
                content.as_ref(),
                &Default::default(),
                Default::default(),
                None,
            );
            page
        }) <= 1
    );
    // The whole export draws it as an image too.
    let pdf = export_pdf(&d, &[f], &opts).unwrap();
    assert_eq!(images(&pdf), 1);
}

#[test]
fn plus_darker_under_a_mask_blends_with_the_masked_layers() {
    // A mask with a yellow rectangle and the pane over it: the pane blends with the rectangle only
    // (the renderer draws the mask's layers by themselves first).
    let (mut d, f, _, pane) = scene(false);
    let mask = d.create(f, NodeKind::Rectangle, "Mask", 70.0, 30.0, 140.0, 100.0).unwrap();
    solid(&mut d, mask, "000000");
    d.get_mut(mask).unwrap().is_mask = true;
    let back = d.create(f, NodeKind::Rectangle, "Back", 60.0, 30.0, 160.0, 100.0).unwrap();
    solid(&mut d, back, "F0C040");
    let kids = &mut d.get_mut(f).unwrap().children;
    kids.retain(|c| *c != pane);
    kids.push(pane);
    d.get_mut(pane).unwrap().blend = BlendMode::PlusDarker;
    let opts = PdfOptions::default();
    let mut ex = exporter(&d, &opts, f);
    ex.scopes.push(Scope::Run(vec![back, pane]));
    let (pix, view) = ex.plus_darker_pixels(pane).unwrap();
    let mut alone = d.clone();
    alone.get_mut(mask).unwrap().visible = false;
    let mut run = Pixmap::new(view.width, view.height).unwrap();
    figcraft_render::render_nodes_into(&alone, &[back, pane], &view, &mut run);
    assert_eq!(pix.data(), run.data());
    assert_eq!(images(&export_pdf(&d, &[f], &opts).unwrap()), 1);
}

#[test]
fn layers_of_their_own_are_the_renderers() {
    let (mut d, _, g, pane) = scene(true);
    let g = g.unwrap();
    // A pass-through group composites onto what lies under it; a leaf has no content to scope.
    assert!(!own_layer(&d, d.node(g).unwrap()));
    assert!(!own_layer(&d, d.node(pane).unwrap()));
    d.get_mut(g).unwrap().blend = BlendMode::Normal;
    assert!(own_layer(&d, d.node(g).unwrap()));
    d.get_mut(g).unwrap().blend = BlendMode::PassThrough;
    d.get_mut(g).unwrap().opacity = 0.5;
    assert!(own_layer(&d, d.node(g).unwrap()));
}

#[test]
fn plus_darker_is_an_image_and_other_blend_modes_stay_vector() {
    let (mut d, f, _, pane) = scene(false);
    let export = |d: &Document| export_pdf(d, &[f], &PdfOptions::default()).unwrap();
    let plain = export(&d);
    assert_eq!(images(&plain), 0);
    for mode in [BlendMode::Multiply, BlendMode::Darken, BlendMode::ColorBurn, BlendMode::Screen, BlendMode::Luminosity] {
        d.get_mut(pane).unwrap().blend = mode;
        let pdf = export(&d);
        assert_eq!(images(&pdf), 0, "{mode:?}");
        assert!(String::from_utf8_lossy(&pdf).contains("/BM"), "{mode:?}");
        // The paint's blend mode too.
        d.get_mut(pane).unwrap().blend = BlendMode::PassThrough;
        d.get_mut(pane).unwrap().fills[0].blend = mode;
        let pdf = export(&d);
        assert_eq!(images(&pdf), 0, "{mode:?}");
        assert!(String::from_utf8_lossy(&pdf).contains("/BM"), "{mode:?}");
        d.get_mut(pane).unwrap().fills[0].blend = BlendMode::Normal;
    }
    d.get_mut(pane).unwrap().blend = BlendMode::PlusDarker;
    let pdf = export(&d);
    assert_eq!(images(&pdf), 1);
    assert!(!String::from_utf8_lossy(&pdf).contains("/BM"));
}
