//! The PDF export draws background blur and glass from what lies under the layer on the page, the
//! way the PNG export does: the images it places match the PNG's pixels.

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, Effect, EffectKind, Glass, NodeId, NodeKind};
use figcraft_geom::{Affine, Rect};

use crate::PdfOptions;
use crate::draw::Exporter;

fn solid(d: &mut Document, id: NodeId, hex: &str) {
    d.get_mut(id).unwrap().fills = vec![Paint::solid(Color::from_hex(hex).unwrap())];
}

/// A red clipping frame with stripes and a transparent pane (80..200 × 40..120) with `effect`.
pub(crate) fn scene(effect: EffectKind) -> (Document, NodeId, NodeId) {
    let mut d = Document::new("pdf backdrop");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "Frame", 0.0, 0.0, 240.0, 160.0).unwrap();
    solid(&mut d, f, "E03030");
    d.get_mut(f).unwrap().clip = true;
    for (i, x) in [30.0, 90.0, 150.0].into_iter().enumerate() {
        let s = d.create(f, NodeKind::Rectangle, "Stripe", x, 0.0, 30.0, 160.0).unwrap();
        solid(&mut d, s, if i % 2 == 0 { "2040E0" } else { "20C060" });
    }
    let pane = d.create(f, NodeKind::Rectangle, "Pane", 80.0, 40.0, 120.0, 80.0).unwrap();
    let n = d.get_mut(pane).unwrap();
    n.fills = vec![];
    n.effects = vec![Effect { kind: effect, visible: true }];
    (d, f, pane)
}

/// The PDF's backdrop image of `pane` and the PNG export of `frame` at the same scale: the largest
/// channel difference over the pane's inside (2 page units in from its edges).
pub(crate) fn pdf_vs_png(d: &Document, frame: NodeId, pane: NodeId) -> u8 {
    let opts = PdfOptions::default();
    let mut ex = Exporter::new(d, &opts);
    let b = figcraft_render::export_bounds(d, frame).unwrap();
    ex.page_origin = Affine::translate((-b.x0, -b.y0));
    ex.page_rect = b;
    ex.page_ids = vec![frame];
    let (pix, view) = ex.backdrop_pixels(pane).unwrap();
    let png = figcraft_render::render_node(d, frame, view.scale).unwrap();
    let k = view.scale;
    let inside = Rect::new(82.0, 42.0, 198.0, 118.0);
    let mut worst = 0;
    for y in (inside.y0 * k) as u32..(inside.y1 * k) as u32 {
        for x in (inside.x0 * k) as u32..(inside.x1 * k) as u32 {
            // Pixel (x, y) of the PNG (origin at the frame's corner) in the backdrop image.
            let (bx, by) = (x - (view.origin.0 * k).round() as u32, y - (view.origin.1 * k).round() as u32);
            let i = ((y * png.width() + x) * 4) as usize;
            let j = ((by * pix.width() + bx) * 4) as usize;
            for c in 0..4 {
                worst = worst.max(png.data()[i + c].abs_diff(pix.data()[j + c]));
            }
        }
    }
    worst
}

#[test]
fn pdf_background_blur_matches_the_png() {
    let (d, f, pane) = scene(EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(12.0)));
    let diff = pdf_vs_png(&d, f, pane);
    assert!(diff <= 3, "{diff}");
}

#[test]
fn pdf_glass_matches_the_png() {
    let (d, f, pane) = scene(EffectKind::Glass(Glass::default()));
    let diff = pdf_vs_png(&d, f, pane);
    assert!(diff <= 3, "{diff}");
}

#[test]
fn pdf_places_the_backdrop_image() {
    let images = |d: &Document, f: NodeId| {
        let pdf = crate::export_pdf(d, &[f], &PdfOptions::default()).unwrap();
        String::from_utf8_lossy(&pdf).matches("/Subtype/Image").count()
    };
    let (mut d, f, pane) = scene(EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(12.0)));
    let with = images(&d, f);
    d.get_mut(pane).unwrap().effects.clear();
    let without = images(&d, f);
    assert!(with > without, "{with} / {without}");
    // Glass with a layer blur on top: the backdrop image goes under the rasterised layer (an image
    // of its own).
    d.get_mut(pane).unwrap().effects = vec![Effect::glass(), Effect::layer_blur()];
    let both = images(&d, f);
    d.get_mut(pane).unwrap().effects = vec![Effect::layer_blur()];
    assert!(both > images(&d, f), "{both}");
}

#[test]
fn backdrop_renders_stop_once_the_export_budget_is_spent() {
    let (d, f, pane) = scene(EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(12.0)));
    let opts = PdfOptions::default();
    let mut ex = Exporter::new(&d, &opts);
    let b = figcraft_render::export_bounds(&d, f).unwrap();
    ex.page_origin = Affine::translate((-b.x0, -b.y0));
    ex.page_rect = b;
    ex.page_ids = vec![f];
    assert!(ex.backdrop_pixels(pane).is_some());
    let charged = ex.backdrop_px.get();
    assert!(charged > 0, "a backdrop render uses some of the budget");
    // Room for all but one pixel of a second, identical render.
    ex.backdrop_px.set(crate::draw::MAX_BACKDROP_PIXELS - charged + 1);
    assert!(ex.backdrop_pixels(pane).is_none(), "no more backdrop renders once the budget is used");
    assert!(ex.backdrop_left_out.get(), "the export records that a backdrop effect was left out");
}

/// An exporter for the page of `f` in `d`.
fn on_page<'a>(d: &'a Document, opts: &'a PdfOptions, f: NodeId) -> Exporter<'a> {
    let mut ex = Exporter::new(d, opts);
    let b = figcraft_render::export_bounds(d, f).unwrap();
    ex.page_origin = Affine::translate((-b.x0, -b.y0));
    ex.page_rect = b;
    ex.page_ids = vec![f];
    ex
}

#[test]
fn a_tiny_layer_with_a_large_blur_is_charged_for_the_area_drawn_under_it() {
    let (mut d, f, pane) = scene(EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(200.0)));
    let n = d.get_mut(pane).unwrap();
    (n.width, n.height) = (2.0, 2.0);
    let opts = PdfOptions::default();
    let ex = on_page(&d, &opts, f);
    let view = ex.raster_view(figcraft_render::backdrop::shape_bounds(&d, pane).unwrap()).unwrap();
    assert!(ex.backdrop_pixels(pane).is_some());
    let layer = u64::from(view.width) * u64::from(view.height);
    assert!(ex.backdrop_px.get() > 1000 * layer, "{} pixels charged for a layer of {layer}", ex.backdrop_px.get());
}

#[test]
fn many_tiny_backdrops_stop_once_the_layers_they_walk_are_spent() {
    let (d, f, pane) = scene(EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(4.0)));
    let opts = PdfOptions::default();
    let mut ex = on_page(&d, &opts, f);
    // Each render walks the whole page, however few pixels it draws: room for three.
    ex.backdrop_layer_limit = ex.page_layer_count() * 3;
    let drawn = (0..10).filter(|_| ex.backdrop_pixels(pane).is_some()).count();
    assert_eq!(drawn as u64, ex.backdrop_layer_limit / ex.page_layer_count());
    assert!(ex.backdrop_left_out.get());
    assert!(ex.backdrop_px.get() < crate::draw::MAX_BACKDROP_PIXELS / 1000, "the pixel budget is far from spent");
    let walked = ex.backdrop_layers.get();
    assert!(ex.backdrop_pixels(pane).is_none());
    assert_eq!(ex.backdrop_layers.get(), walked, "a refused render counts nothing");
}

#[test]
fn a_plus_darker_glass_layer_is_not_rendered_once_a_budget_is_spent() {
    let (mut d, f, pane) = scene(EffectKind::Glass(Glass::default()));
    d.get_mut(pane).unwrap().blend = figcraft_color::BlendMode::PlusDarker;
    let opts = PdfOptions::default();
    let mut ex = on_page(&d, &opts, f);
    assert!(ex.plus_darker_pixels(pane).is_some());
    assert!(ex.backdrop_px.get() > 0 && ex.backdrop_layers.get() > 0, "both renders are charged");
    assert!(!ex.backdrop_left_out.get());
    // Pixels: none of a second render fits.
    let px = ex.backdrop_px.get();
    ex.backdrop_px.set(crate::draw::MAX_BACKDROP_PIXELS - px + 1);
    assert!(ex.plus_darker_pixels(pane).is_none());
    assert!(ex.backdrop_left_out.get(), "the layer is left to be drawn as vectors");
    // Layers walked: the same.
    ex.backdrop_px.set(0);
    assert!(ex.plus_darker_pixels(pane).is_some());
    ex.backdrop_layer_limit = ex.backdrop_layers.get();
    assert!(ex.plus_darker_pixels(pane).is_none());
}

#[test]
fn plus_darker_layers_past_the_allowance_stop_walking_the_scene() {
    let (mut d, f, pane) = scene(EffectKind::Glass(Glass::default()));
    d.get_mut(pane).unwrap().blend = figcraft_color::BlendMode::PlusDarker;
    let opts = PdfOptions::default();
    let mut ex = on_page(&d, &opts, f);
    ex.backdrop_layer_limit = ex.page_layer_count() * 5;
    // Pixels for the least a render charges, not for what it needs around its area: each
    // refusal is after the scans, which are counted.
    let view = ex.raster_view(figcraft_render::raster_bounds(&d, pane).unwrap()).unwrap();
    let least = u64::from(view.width) * u64::from(view.height) * 2;
    ex.backdrop_px.set(crate::draw::MAX_BACKDROP_PIXELS - least);
    for _ in 0..20 {
        assert!(ex.plus_darker_pixels(pane).is_none());
    }
    let walked = ex.backdrop_layers.get();
    assert!(walked > 0, "the scans are counted");
    assert!(ex.plus_darker_pixels(pane).is_none());
    assert_eq!(ex.backdrop_layers.get(), walked, "no scans once the layers are spent");
}
