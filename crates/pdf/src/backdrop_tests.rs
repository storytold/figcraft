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

/// The PDF draws a mask with a background blur as the PNG export does (#4406): cut by the page's edge, with a
/// layer blur too, reading an earlier layer of its mask group (a translucent one too), with plus darker, and in an auto
/// layout that paints its first child on top, where what it masks isn't under it.
#[test]
fn a_masks_backdrop_effects_mask_as_in_the_png() {
    let blur = || Effect { kind: EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(12.0)), visible: true };
    type Setup = fn(&mut Document, NodeId, NodeId);
    /// The mask in a mask group over a white rectangle, on a transparent page.
    fn grouped(d: &mut Document, f: NodeId, m: NodeId) -> NodeId {
        d.get_mut(f).unwrap().fills.clear();
        d.get_mut(m).unwrap().is_mask = false;
        let side = d.create(f, NodeKind::Rectangle, "Side", 60.0, 40.0, 40.0, 80.0).unwrap();
        solid(d, side, "FFFFFF");
        let g = d.create(f, NodeKind::Group, "Mask group", 0.0, 0.0, 1.0, 1.0).unwrap();
        d.reparent(side, g, None).unwrap();
        d.reparent(m, g, None).unwrap();
        d.reparent(g, f, Some(0)).unwrap();
        d.get_mut(g).unwrap().is_mask = true;
        g
    }
    // Each with the coverage it reaches at least.
    let cases: [(&str, u8, Setup); 8] = [
        ("inside the page", 200, |_, _, _| {}),
        ("over the page's edge", 200, |d, _, m| d.get_mut(m).unwrap().width = 200.0),
        ("with a layer blur", 200, |d, _, m| d.get_mut(m).unwrap().effects.push(Effect::layer_blur())),
        ("in a mask group", 200, |d, f, m| _ = grouped(d, f, m)),
        ("in a translucent mask group", 100, |d, f, m| {
            let g = grouped(d, f, m);
            d.get_mut(g).unwrap().opacity = 0.5;
        }),
        ("with plus darker", 200, |d, _, m| d.get_mut(m).unwrap().blend = figcraft_color::BlendMode::PlusDarker),
        ("over its frame's own strokes, on a transparent page", 200, |d, f, _| {
            let n = d.get_mut(f).unwrap();
            (n.strokes, n.clip) = (std::mem::take(&mut n.fills), false);
            (n.stroke.weight, n.stroke.align) = (60.0, figcraft_doc::StrokeAlign::Inside);
        }),
        ("first child on top, on a transparent page", 40, |d, f, _| {
            let n = d.get_mut(f).unwrap();
            n.fills.clear();
            n.layout = Some(figcraft_doc::AutoLayout { reverse_z: true, ..Default::default() });
        }),
    ];
    for (why, least, setup) in cases {
        let (mut d, f, mask) = scene(EffectKind::Glass(Glass::default()));
        for c in d.node(f).unwrap().children.clone() {
            if c != mask {
                d.remove(c).unwrap();
            }
        }
        let n = d.get_mut(mask).unwrap();
        n.fills = vec![Paint::solid(Color { a: 0.2, ..Color::WHITE })];
        (n.effects, n.is_mask) = (vec![blur()], true);
        setup(&mut d, f, mask);
        let content = d.create(f, NodeKind::Rectangle, "Content", 0.0, 0.0, 240.0, 160.0).unwrap();
        solid(&mut d, content, "0000FF");
        let opts = PdfOptions::default();
        let mut ex = Exporter::new(&d, &opts);
        (ex.page_rect, ex.page_ids) = (Rect::new(0.0, 0.0, 240.0, 160.0), vec![f]);
        let id = d.node(f).unwrap().children[0];
        let (pix, view) = ex.mask_pixels(id, 1, false).unwrap();
        let png = figcraft_render::render_node(&d, f, view.scale).unwrap();
        // Blue through the mask: as much as the mask's alpha, over the red page or nothing.
        let (ox, oy) = ((view.origin.0 * view.scale).round() as u32, (view.origin.1 * view.scale).round() as u32);
        let mut seen = [255, 0];
        for (x, y) in (2..view.width - 2).step_by(3).flat_map(|x| (2..view.height - 2).step_by(3).map(move |y| (x, y))) {
            let (got, want) = (pix.pixel(x, y).unwrap().alpha(), png.pixel(x + ox, y + oy).unwrap());
            let want = if want.alpha() == 255 { 255 - ((u32::from(want.red()) * 255) / 0xE0).min(255) as u8 } else { want.alpha() };
            assert!(got.abs_diff(want) <= 4, "{why}: at ({x}, {y}) the PDF masks with {got}, the PNG with {want}");
            seen = [seen[0].min(got), seen[1].max(got)];
        }
        assert!(seen[1] > least, "{why}: the blur masks too: {seen:?}");
        let (diff, _) = crate::plus_darker_tests::pdf_vs_png(&d, f);
        assert!(diff <= 4, "{why}: the exported PDF is {diff} off the PNG");
    }
}

/// A group's inner shadow lies over its layers, so a mask in it doesn't read that.
#[test]
fn a_mask_doesnt_read_its_groups_inner_shadow() {
    let (mut d, f, mask) = scene(EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(4.0)));
    let g = d.create(f, NodeKind::Group, "Group", 0.0, 0.0, 1.0, 1.0).unwrap();
    let under = d.create(g, NodeKind::Rectangle, "Under", 80.0, 40.0, 120.0, 80.0).unwrap();
    solid(&mut d, under, "FFFFFF");
    d.reparent(mask, g, None).unwrap();
    let n = d.get_mut(mask).unwrap();
    (n.is_mask, n.mask_type) = (true, figcraft_doc::MaskType::Luminance);
    let content = d.create(g, NodeKind::Rectangle, "Content", 80.0, 40.0, 120.0, 80.0).unwrap();
    solid(&mut d, content, "0000FF");
    let mut shadow = Effect::inner_shadow();
    if let EffectKind::InnerShadow(s) = &mut shadow.kind {
        (s.offset, s.radius, s.color) = ((40.0, 0.0), 0.0, Color { a: 0.5, ..Color::BLACK });
    }
    d.get_mut(g).unwrap().effects = vec![shadow];
    let (diff, _) = crate::plus_darker_tests::pdf_vs_png(&d, f);
    assert!(diff <= 4, "{diff}");
}

/// A mask reads its group's drop shadow only where that is drawn before the group's layers: in a pass-through group with
/// a layer that blends with what lies under the group.
#[test]
fn a_mask_reads_its_groups_drop_shadow_as_in_the_png() {
    use figcraft_color::BlendMode;
    for blend in [BlendMode::Normal, BlendMode::PassThrough] {
        let (mut d, f, mask) = scene(EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(4.0)));
        for c in d.node(f).unwrap().children.clone() {
            if c != mask {
                d.remove(c).unwrap();
            }
        }
        d.get_mut(f).unwrap().fills.clear();
        let g = d.create(f, NodeKind::Group, "Group", 0.0, 0.0, 1.0, 1.0).unwrap();
        // Its shadow falls under the mask.
        let side = d.create(g, NodeKind::Rectangle, "Side", 0.0, 40.0, 50.0, 80.0).unwrap();
        solid(&mut d, side, "FFFFFF");
        d.reparent(mask, g, None).unwrap();
        let n = d.get_mut(mask).unwrap();
        (n.fills, n.is_mask) = (vec![Paint::solid(Color { a: 0.2, ..Color::WHITE })], true);
        let content = d.create(g, NodeKind::Rectangle, "Content", 80.0, 40.0, 120.0, 80.0).unwrap();
        solid(&mut d, content, "0000FF");
        d.get_mut(content).unwrap().blend = BlendMode::Screen;
        let mut shadow = Effect::drop_shadow();
        if let EffectKind::DropShadow(s) = &mut shadow.kind {
            (s.offset, s.radius, s.color, s.show_behind) = ((120.0, 0.0), 0.0, Color::BLACK, true);
        }
        let n = d.get_mut(g).unwrap();
        (n.effects, n.blend) = (vec![shadow], blend);
        let (diff, _) = crate::plus_darker_tests::pdf_vs_png(&d, f);
        assert!(diff <= 4, "{blend:?}: {diff}");
    }
}

/// A frame's fill goes on into the print bleed under a mask with a background blur, so the blur doesn't fade at the trim.
#[test]
fn a_masks_background_blur_doesnt_fade_at_the_trim() {
    let (mut d, f, mask) = scene(EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(12.0)));
    let n = d.get_mut(mask).unwrap();
    (n.transform, n.is_mask) = (Affine::translate((170.0, 40.0)), true);
    let content = d.create(f, NodeKind::Rectangle, "Content", 0.0, 0.0, 300.0, 160.0).unwrap();
    solid(&mut d, content, "0000FF");
    let opts = PdfOptions { print: figcraft_doc::PrintSettings { bleed: 10.0, ..Default::default() }, ..Default::default() };
    let back = crate::plus_darker_tests::rendered_back(&crate::export_pdf(&d, &[f], &opts).unwrap(), 2.0);
    let at = |x: f64| back.at(((x + 10.0) * 2.0) as u32, 180);
    for x in [200.0, 238.0, 241.0, 248.0] {
        assert!(at(x)[2] >= 250 && at(x)[0] <= 5, "at {x}: {:?}", at(x));
    }
}

/// A mask's own background blur masks too, as on the canvas: its image is drawn in the soft mask (#4406).
#[test]
fn pdf_draws_a_masks_background_blur() {
    let (mut d, f, pane) = scene(EffectKind::BackgroundBlur(figcraft_doc::Blur::uniform(12.0)));
    d.get_mut(pane).unwrap().is_mask = true;
    let content = d.create(f, NodeKind::Rectangle, "Content", 0.0, 0.0, 240.0, 160.0).unwrap();
    solid(&mut d, content, "FFFFFF");
    let images = |d: &Document| {
        let pdf = crate::export_pdf(d, &[f], &PdfOptions::default()).unwrap();
        String::from_utf8_lossy(&pdf).matches("/Subtype/Image").count()
    };
    let with = images(&d);
    d.get_mut(pane).unwrap().effects.clear();
    let without = images(&d);
    assert!(with > without, "{with} / {without}");
}
