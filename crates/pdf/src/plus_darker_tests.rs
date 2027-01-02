//! Plus darker in the PDF: exported files, rendered back, have the PNG export's pixels; every
//! other blend mode stays a PDF blend mode.

use figcraft_color::{BlendMode, Color, Paint};
use figcraft_doc::{Blur, Document, Effect, EffectKind, MaskType, NodeId, NodeKind};

use crate::plus_darker::{own_layer, unblend, within_budget};
use crate::{PdfOptions, export_pdf};

fn solid(d: &mut Document, id: NodeId, hex: &str) {
    d.get_mut(id).unwrap().fills = vec![Paint::solid(Color::from_hex(hex).unwrap())];
}

/// A red frame with blue and green stripes, and a grey ellipse pane (80..200 × 40..120) over them;
/// with `group`, the pane is in a group over a yellow rectangle (60..220 × 30..130).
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

/// Premultiplied RGBA8 pixels.
pub(crate) struct Pixels {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Pixels {
    pub(crate) fn at(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [self.rgba[i], self.rgba[i + 1], self.rgba[i + 2], self.rgba[i + 3]]
    }
}

/// The first page of `pdf` rendered back at `scale` pixels per point, over nothing.
pub(crate) fn rendered_back(pdf: &[u8], scale: f32) -> Pixels {
    use craft_pdf::raster::{Options, RenderCache, render};
    let file = craft_pdf::open_slice(pdf, None).unwrap();
    let options = Options { scale: [scale, scale], background: [0; 4], ..Default::default() };
    let r = render(&file.pages()[0], &RenderCache::new(), &Default::default(), &options).unwrap();
    assert!(r.diagnostics.is_empty(), "{:?}", r.diagnostics);
    Pixels { width: r.width, height: r.height, rgba: r.bytes().to_vec() }
}

/// `frame` exported to PDF and rendered back against its PNG export at the PDF's raster scale:
/// the largest channel difference over the pixels away from edges (where the PNG's neighbours
/// are within 2 of it: the two rasterisers smooth edges differently), and the PNG.
pub(crate) fn pdf_vs_png(d: &Document, frame: NodeId) -> (u8, Pixels) {
    let opts = PdfOptions::default();
    let scale = opts.raster_scale;
    let pdf = export_pdf(d, &[frame], &opts).unwrap();
    let back = rendered_back(&pdf, scale as f32);
    let png = figcraft_render::render_node(d, frame, scale).unwrap();
    let png = Pixels { width: png.width(), height: png.height(), rgba: png.data().to_vec() };
    assert_eq!((back.width, back.height), (png.width, png.height));
    let (mut worst, mut compared) = (0, 0);
    for y in 1..png.height - 1 {
        for x in 1..png.width - 1 {
            let p = png.at(x, y);
            let smooth = (0..9).all(|k| {
                let q = png.at(x + k % 3 - 1, y + k / 3 - 1);
                (0..4).all(|c| p[c].abs_diff(q[c]) <= 2)
            });
            if smooth {
                compared += 1;
                let b = back.at(x, y);
                worst = (0..4).fold(worst, |w, c| w.max(p[c].abs_diff(b[c])));
            }
        }
    }
    // Most of the page is compared: only edges are left out.
    assert!(compared * 10 > (png.width * png.height) as usize * 8, "{compared}");
    (worst, png)
}

/// The PNG's pixel at page point (x, y).
fn png_at(png: &Pixels, x: f64, y: f64) -> [u8; 4] {
    let k = PdfOptions::default().raster_scale;
    png.at((x * k) as u32, (y * k) as u32)
}

fn images(pdf: &[u8]) -> usize {
    String::from_utf8_lossy(pdf).matches("/Subtype/Image").count()
}

#[test]
fn a_plus_darker_layer_matches_the_png() {
    let (mut d, f, _, pane) = scene(false);
    d.get_mut(pane).unwrap().blend = BlendMode::PlusDarker;
    let (diff, png) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
    // Plus darker, not multiply: grey over red takes the green out (multiply leaves 24).
    assert!(png_at(&png, 140.0, 80.0)[1] <= 2, "{:?}", png_at(&png, 140.0, 80.0));
}

#[test]
fn a_plus_darker_paint_matches_the_png() {
    let (mut d, f, _, pane) = scene(false);
    d.get_mut(pane).unwrap().fills[0].blend = BlendMode::PlusDarker;
    let (diff, png) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
    assert!(png_at(&png, 140.0, 80.0)[1] <= 2);
}

#[test]
fn a_translucent_plus_darker_layer_with_a_shadow_matches_the_png() {
    let (mut d, f, _, pane) = scene(false);
    let n = d.get_mut(pane).unwrap();
    n.blend = BlendMode::PlusDarker;
    n.opacity = 0.6;
    n.effects = vec![Effect::drop_shadow()];
    let (diff, _) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
}

#[test]
fn plus_darker_over_a_translucent_backdrop_matches_the_png() {
    // Half-transparent frame and stripes: what lies under the pane is drawn once, not again
    // under the pane's image (where the ellipse leaves its box's corners, they stay half clear).
    let (mut d, f, _, pane) = scene(false);
    for id in std::iter::once(f).chain(d.node(f).unwrap().children.clone()) {
        let p = &mut d.get_mut(id).unwrap().fills[0];
        p.opacity = 0.5;
    }
    d.get_mut(pane).unwrap().blend = BlendMode::PlusDarker;
    d.get_mut(pane).unwrap().opacity = 0.8;
    let (diff, png) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
    assert!(png_at(&png, 82.0, 42.0)[3] < 200, "the corner is translucent: {:?}", png_at(&png, 82.0, 42.0));
}

#[test]
fn plus_darker_inside_a_layer_of_its_own_matches_the_png() {
    // A group at half opacity: the pane blends with the group's yellow, and the group goes on at
    // half opacity over the stripes.
    let (mut d, f, g, pane) = scene(true);
    d.get_mut(g.unwrap()).unwrap().opacity = 0.5;
    d.get_mut(pane).unwrap().blend = BlendMode::PlusDarker;
    let (diff, _) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
}

#[test]
fn plus_darker_in_a_pass_through_group_with_shadows_matches_the_png() {
    // Shadows alone don't make a pass-through group a layer of its own: the pane blends with what
    // lies under the group (through the yellow, when `clear`).
    for (effect, clear) in [(Effect::drop_shadow(), false), (Effect::inner_shadow(), false), (Effect::inner_shadow(), true)] {
        let (mut d, f, g, pane) = scene(true);
        let g = g.unwrap();
        d.get_mut(g).unwrap().effects = vec![effect];
        let back = d.node(g).unwrap().children[0];
        if clear {
            d.get_mut(back).unwrap().fills[0].opacity = 0.5;
        }
        // A group's inner shadow is some levels off in the PDF with a normal pane already: plus
        // darker adds nothing to that.
        let (without, _) = pdf_vs_png(&d, f);
        d.get_mut(pane).unwrap().blend = BlendMode::PlusDarker;
        let (diff, _) = pdf_vs_png(&d, f);
        assert!(diff <= without.max(3), "{diff} (normal: {without}) {:?} {clear}", d.node(g).unwrap().effects);
    }
}

#[test]
fn plus_darker_in_a_group_with_a_background_blur_matches_the_png() {
    let (mut d, f, g, pane) = scene(true);
    let g = g.unwrap();
    // The yellow half clear, so the blurred stripes show through it.
    d.get_mut(g).unwrap().effects = vec![Effect { kind: EffectKind::BackgroundBlur(Blur::uniform(8.0)), visible: true }];
    let back = d.node(g).unwrap().children[0];
    d.get_mut(back).unwrap().fills[0].opacity = 0.5;
    let (without, _) = pdf_vs_png(&d, f);
    d.get_mut(pane).unwrap().blend = BlendMode::PlusDarker;
    let (diff, _) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff} (without plus darker: {without})");
}

#[test]
fn a_blurring_plus_darker_layer_in_a_translucent_group_matches_the_png() {
    // The pane's background blur reads the stripes under the group, not only the group's yellow.
    let (mut d, f, g, pane) = scene(true);
    d.get_mut(g.unwrap()).unwrap().opacity = 0.5;
    let back = d.node(g.unwrap()).unwrap().children[0];
    d.get_mut(back).unwrap().fills[0].opacity = 0.5;
    let n = d.get_mut(pane).unwrap();
    n.fills[0].opacity = 0.6;
    n.effects = vec![Effect { kind: EffectKind::BackgroundBlur(Blur::uniform(8.0)), visible: true }];
    let (normal, _) = pdf_vs_png(&d, f);
    d.get_mut(pane).unwrap().blend = BlendMode::PlusDarker;
    let (diff, _) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff} (normal: {normal})");
}

#[test]
fn plus_darker_over_a_blurring_layer_in_a_translucent_group_matches_the_png() {
    // A half-clear blurring panel under the pane in the group: what the pane blends with is the
    // panel's blur of the stripes under the group.
    let (mut d, f, g, pane) = scene(true);
    let g = g.unwrap();
    d.get_mut(g).unwrap().opacity = 0.5;
    let back = d.node(g).unwrap().children[0];
    let b = d.get_mut(back).unwrap();
    b.fills[0].opacity = 0.5;
    b.effects = vec![Effect { kind: EffectKind::BackgroundBlur(Blur::uniform(8.0)), visible: true }];
    let (normal, _) = pdf_vs_png(&d, f);
    d.get_mut(pane).unwrap().blend = BlendMode::PlusDarker;
    let (diff, _) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff} (normal: {normal})");
}

#[test]
fn plus_darker_over_a_blurring_layer_under_a_mask_matches_the_png() {
    // The mask's layers: a half-clear blurring panel and the pane over it.
    let (mut d, f, _, pane) = scene(false);
    let mask = d.create(f, NodeKind::Rectangle, "Mask", 70.0, 30.0, 140.0, 100.0).unwrap();
    solid(&mut d, mask, "000000");
    d.get_mut(mask).unwrap().is_mask = true;
    let back = d.create(f, NodeKind::Rectangle, "Back", 60.0, 30.0, 160.0, 100.0).unwrap();
    solid(&mut d, back, "F0C040");
    let b = d.get_mut(back).unwrap();
    b.fills[0].opacity = 0.5;
    b.effects = vec![Effect { kind: EffectKind::BackgroundBlur(Blur::uniform(8.0)), visible: true }];
    let kids = &mut d.get_mut(f).unwrap().children;
    kids.retain(|c| *c != pane);
    kids.push(pane);
    let (normal, _) = pdf_vs_png(&d, f);
    d.get_mut(pane).unwrap().blend = BlendMode::PlusDarker;
    let (diff, _) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff} (normal: {normal})");
}

#[test]
fn a_blurring_plus_darker_layer_under_a_blurring_mask_matches_the_png() {
    // The mask's own blur masks too: the pane's blur reads the grey under it as the mask lets it through (whole).
    let (mut d, f, _, pane) = scene(false);
    solid(&mut d, f, "FFFFFF");
    let blur = |r| vec![Effect { kind: EffectKind::BackgroundBlur(Blur::uniform(r)), visible: true }];
    let mask = d.create(f, NodeKind::Rectangle, "Mask", 20.0, 20.0, 200.0, 120.0).unwrap();
    solid(&mut d, mask, "FFFFFF");
    let m = d.get_mut(mask).unwrap();
    m.fills[0].opacity = 0.2;
    (m.is_mask, m.effects) = (true, blur(8.0));
    let back = d.create(f, NodeKind::Rectangle, "Back", 20.0, 20.0, 200.0, 120.0).unwrap();
    solid(&mut d, back, "B0B0B0");
    d.reparent(pane, f, None).unwrap();
    let n = d.get_mut(pane).unwrap();
    n.fills.clear();
    (n.effects, n.blend) = (blur(4.0), BlendMode::PlusDarker);
    let (diff, _) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
}

#[test]
fn a_mask_blurs_from_further_than_a_plus_darker_layer_it_masks() {
    // On a clear page, the mask's wide blur reaches a red block beside the small pane, whose own blur doesn't.
    let (mut d, f, _, pane) = scene(false);
    for c in d.node(f).unwrap().children.clone() {
        if c != pane {
            d.remove(c).unwrap();
        }
    }
    d.get_mut(f).unwrap().fills.clear();
    let blur = |r| vec![Effect { kind: EffectKind::BackgroundBlur(Blur::uniform(r)), visible: true }];
    let block = d.create(f, NodeKind::Rectangle, "Block", 0.0, 0.0, 90.0, 160.0).unwrap();
    solid(&mut d, block, "E03030");
    let mask = d.create(f, NodeKind::Rectangle, "Mask", 0.0, 0.0, 240.0, 160.0).unwrap();
    solid(&mut d, mask, "FFFFFF");
    let m = d.get_mut(mask).unwrap();
    m.fills[0].opacity = 0.2;
    (m.is_mask, m.effects) = (true, blur(40.0));
    let back = d.create(f, NodeKind::Rectangle, "Back", 0.0, 0.0, 240.0, 160.0).unwrap();
    solid(&mut d, back, "B0B0B0");
    d.reparent(pane, f, None).unwrap();
    let n = d.get_mut(pane).unwrap();
    (n.transform, n.width, n.height) = (figcraft_geom::Affine::translate((100.0, 60.0)), 40.0, 40.0);
    n.fills.clear();
    (n.effects, n.blend) = (blur(2.0), BlendMode::PlusDarker);
    let (diff, _) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
}

#[test]
fn a_blurring_plus_darker_layer_under_a_partly_clear_mask_matches_the_png() {
    // The pane's blur reads the half-clear yellow as the mask lets it through (half), over the
    // stripes: an alpha mask at half opacity, and a mid-grey luminance mask.
    for (kind, hex, opacity) in [(MaskType::Alpha, "000000", 0.5), (MaskType::Luminance, "808080", 1.0)] {
        let (mut d, f, _, pane) = scene(false);
        let mask = d.create(f, NodeKind::Rectangle, "Mask", 70.0, 30.0, 140.0, 100.0).unwrap();
        solid(&mut d, mask, hex);
        let m = d.get_mut(mask).unwrap();
        m.fills[0].opacity = opacity;
        m.is_mask = true;
        m.mask_type = kind;
        let back = d.create(f, NodeKind::Rectangle, "Back", 60.0, 30.0, 160.0, 100.0).unwrap();
        solid(&mut d, back, "F0C040");
        d.get_mut(back).unwrap().fills[0].opacity = 0.5;
        let kids = &mut d.get_mut(f).unwrap().children;
        kids.retain(|c| *c != pane);
        kids.push(pane);
        let n = d.get_mut(pane).unwrap();
        n.fills[0].opacity = 0.6;
        n.effects = vec![Effect { kind: EffectKind::BackgroundBlur(Blur::uniform(8.0)), visible: true }];
        let (normal, _) = pdf_vs_png(&d, f);
        d.get_mut(pane).unwrap().blend = BlendMode::PlusDarker;
        let (diff, _) = pdf_vs_png(&d, f);
        assert!(diff <= 3, "{kind:?}: {diff} (normal: {normal})");
    }
}

#[test]
fn a_blurring_plus_darker_layer_in_a_translucent_group_under_a_partly_clear_mask_matches_the_png() {
    // The pane's blur reads the group's half-clear yellow at the group's opacity, through the
    // mask's half coverage, over the stripes.
    for (kind, hex, opacity) in [(MaskType::Alpha, "000000", 0.5), (MaskType::Luminance, "808080", 1.0)] {
        let (mut d, f, g, pane) = scene(true);
        let g = g.unwrap();
        let mask = d.create(f, NodeKind::Rectangle, "Mask", 70.0, 30.0, 140.0, 100.0).unwrap();
        solid(&mut d, mask, hex);
        let m = d.get_mut(mask).unwrap();
        m.fills[0].opacity = opacity;
        m.is_mask = true;
        m.mask_type = kind;
        // The mask under the group: the group is what it applies to.
        let kids = &mut d.get_mut(f).unwrap().children;
        kids.retain(|c| *c != mask);
        let at = kids.iter().position(|c| *c == g).unwrap();
        kids.insert(at, mask);
        d.get_mut(g).unwrap().opacity = 0.7;
        // A mostly clear pane over the yellow, so its blur shows.
        let n = d.get_mut(pane).unwrap();
        n.fills[0].opacity = 0.2;
        n.effects = vec![Effect { kind: EffectKind::BackgroundBlur(Blur::uniform(8.0)), visible: true }];
        let (normal, _) = pdf_vs_png(&d, f);
        d.get_mut(pane).unwrap().blend = BlendMode::PlusDarker;
        let (diff, _) = pdf_vs_png(&d, f);
        assert!(diff <= 3, "{kind:?}: {diff} (normal: {normal})");
    }
}

#[test]
fn a_blurring_plus_darker_layer_in_nested_translucent_groups_matches_the_png() {
    // The pane in a group at 0.7 inside the yellow's group at 0.5: its blur reads the inner group
    // over the outer group's yellow before the outer group goes onto the stripes at half opacity.
    let (mut d, f, g, pane) = scene(true);
    let g = g.unwrap();
    d.get_mut(g).unwrap().opacity = 0.5;
    let inner = d.create(g, NodeKind::Group, "Inner", 0.0, 0.0, 160.0, 100.0).unwrap();
    d.reparent(pane, inner, None).unwrap();
    d.get_mut(inner).unwrap().opacity = 0.7;
    let n = d.get_mut(pane).unwrap();
    n.fills[0].opacity = 0.2;
    n.effects = vec![Effect { kind: EffectKind::BackgroundBlur(Blur::uniform(8.0)), visible: true }];
    let (normal, _) = pdf_vs_png(&d, f);
    d.get_mut(pane).unwrap().blend = BlendMode::PlusDarker;
    let (diff, _) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff} (normal: {normal})");
}

#[test]
fn a_deep_nest_of_translucent_groups_stays_within_the_budget() {
    // The blurring pane ten translucent groups deep: its backdrop holds a surface per group.
    let (mut d, f, g, pane) = scene(true);
    let mut outer = g.unwrap();
    for _ in 0..10 {
        let inner = d.create(outer, NodeKind::Group, "Inner", 0.0, 0.0, 160.0, 100.0).unwrap();
        d.get_mut(inner).unwrap().opacity = 0.9;
        outer = inner;
    }
    d.reparent(pane, outer, None).unwrap();
    let n = d.get_mut(pane).unwrap();
    n.blend = BlendMode::PlusDarker;
    n.effects = vec![Effect { kind: EffectKind::BackgroundBlur(Blur::uniform(8.0)), visible: true }];
    let export = || export_pdf(&d, &[f], &PdfOptions::default()).unwrap();
    let (_, whole) = within_budget(u64::MAX, export);
    assert!(whole > 0);
    // With room for less than that, the pane is still an image, drawn within the budget.
    let (pdf, held) = within_budget(whole / 2, export);
    assert!(held <= whole / 2, "{held} of {whole}");
    assert!(images(&pdf) > 0);
}

#[test]
fn plus_darker_under_a_mask_matches_the_png() {
    // A mask with a yellow rectangle and the pane over it: the pane blends with the rectangle only
    // (the mask's layers are drawn by themselves first).
    let (mut d, f, _, pane) = scene(false);
    let mask = d.create(f, NodeKind::Rectangle, "Mask", 70.0, 30.0, 140.0, 100.0).unwrap();
    solid(&mut d, mask, "000000");
    d.get_mut(mask).unwrap().is_mask = true;
    let back = d.create(f, NodeKind::Rectangle, "Back", 100.0, 30.0, 120.0, 100.0).unwrap();
    solid(&mut d, back, "F0C040");
    let kids = &mut d.get_mut(f).unwrap().children;
    kids.retain(|c| *c != pane);
    kids.push(pane);
    d.get_mut(pane).unwrap().blend = BlendMode::PlusDarker;
    let (diff, _) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
}

#[test]
fn plus_darker_in_a_luminance_mask_matches_the_png() {
    // The mask's second fill darkens its first by plus darker: its luminance, and so how much of
    // the yellow shows, is the renderer's.
    let (mut d, f, _, pane) = scene(false);
    let mask = d.create(f, NodeKind::Rectangle, "Mask", 70.0, 30.0, 140.0, 100.0).unwrap();
    let n = d.get_mut(mask).unwrap();
    n.fills = vec![Paint::solid(Color::from_hex("E0E0E0").unwrap()), Paint::solid(Color::from_hex("A0A0A0").unwrap())];
    n.fills[1].blend = BlendMode::PlusDarker;
    n.is_mask = true;
    n.mask_type = MaskType::Luminance;
    let back = d.create(f, NodeKind::Rectangle, "Back", 60.0, 30.0, 160.0, 100.0).unwrap();
    solid(&mut d, back, "F0C040");
    d.get_mut(f).unwrap().children.retain(|c| *c != pane);
    let (diff, _) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
}

#[test]
fn a_pattern_with_plus_darker_in_its_source_matches_the_png() {
    // The source: a yellow tile with a grey dot over it by plus darker, on another page. The
    // renderer draws the pattern (an image), not a PDF tiling pattern of its vectors.
    use figcraft_color::{PaintKind, PatternPaint};
    let (mut d, f, _, pane) = scene(false);
    let sources = d.add_page("Sources");
    let tile = d.create(sources, NodeKind::Frame, "Tile", 0.0, 0.0, 20.0, 20.0).unwrap();
    solid(&mut d, tile, "F0C040");
    let dot = d.create(tile, NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 }, "Dot", 2.0, 2.0, 16.0, 16.0).unwrap();
    solid(&mut d, dot, "909090");
    d.get_mut(dot).unwrap().blend = BlendMode::PlusDarker;
    d.get_mut(pane).unwrap().fills = vec![Paint { kind: PaintKind::Pattern(PatternPaint::new(tile.0)), ..Paint::solid(Color::WHITE) }];
    let pdf = export_pdf(&d, &[f], &PdfOptions::default()).unwrap();
    assert!(!String::from_utf8_lossy(&pdf).contains("PatternType"));
    // Only away from the dots' edges, which are many and small here.
    let opts = PdfOptions::default();
    let back = rendered_back(&pdf, opts.raster_scale as f32);
    let png = figcraft_render::render_node(&d, f, opts.raster_scale).unwrap();
    let k = opts.raster_scale;
    // Middles of a dot and of a tile corner (yellow), well inside the pane.
    for (x, y) in [(150.0, 70.0), (141.0, 61.0)] {
        let (px, py) = ((x * k) as u32, (y * k) as u32);
        let i = ((py * png.width() + px) * 4) as usize;
        let p = &png.data()[i..i + 4];
        let b = back.at(px, py);
        assert!((0..4).all(|c| p[c].abs_diff(b[c]) <= 3), "({x}, {y}): {p:?} / {b:?}");
    }
}

#[test]
fn plus_darker_over_a_blurring_layer_on_the_page_matches_the_png() {
    // A frosted pane under the grey one: near the grey pane's top its blur reads the band just
    // above it.
    let (mut d, f, _, pane) = scene(false);
    let band = d.create(f, NodeKind::Rectangle, "Band", 0.0, 30.0, 240.0, 10.0).unwrap();
    solid(&mut d, band, "F0F0F0");
    let glass = d.create(f, NodeKind::Rectangle, "Glass", 80.0, 34.0, 120.0, 86.0).unwrap();
    solid(&mut d, glass, "FFFFFF");
    let n = d.get_mut(glass).unwrap();
    n.fills[0].opacity = 0.3;
    n.effects = vec![Effect { kind: EffectKind::BackgroundBlur(Blur::uniform(8.0)), visible: true }];
    d.reparent(pane, f, None).unwrap();
    d.get_mut(pane).unwrap().blend = BlendMode::PlusDarker;
    let (diff, _) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
}

#[test]
fn plus_darker_reaches_into_the_print_bleed() {
    let bleed = |d: &Document, f: NodeId| {
        let opts = PdfOptions { print: figcraft_doc::PrintSettings { bleed: 10.0, ..Default::default() }, ..Default::default() };
        rendered_back(&export_pdf(d, &[f], &opts).unwrap(), 2.0)
    };
    // The sheet's pixel at frame point (x, y).
    let at = |p: &Pixels, x: f64, y: f64| p.at(((x + 10.0) * 2.0) as u32, ((y + 10.0) * 2.0) as u32);
    let close = |a: [u8; 4], b: [u8; 4]| (0..4).all(|c| a[c].abs_diff(b[c]) <= 3);
    // The pane runs past the frame's right edge: in the bleed it darkens the frame's fill as
    // inside the trim (both over red).
    let (mut d, f, _, pane) = scene(false);
    let n = d.get_mut(pane).unwrap();
    n.transform = figcraft_geom::Affine::translate((170.0, 40.0));
    n.blend = BlendMode::PlusDarker;
    let back = bleed(&d, f);
    let (inside, past) = (at(&back, 200.0, 80.0), at(&back, 245.0, 80.0));
    assert!(close(inside, past) && inside[3] == 255 && inside[1] <= 2, "{inside:?} {past:?}");
    // Wholly in the bleed, the same.
    d.get_mut(pane).unwrap().transform = figcraft_geom::Affine::translate((242.0, 40.0));
    let only = at(&bleed(&d, f), 245.0, 80.0);
    assert!(close(only, past), "{only:?} {past:?}");
    // In an auto layout drawn last child first, the frame's fill still lies under every child.
    d.get_mut(pane).unwrap().transform = figcraft_geom::Affine::translate((170.0, 40.0));
    d.get_mut(f).unwrap().layout = Some(figcraft_doc::AutoLayout { reverse_z: true, ..Default::default() });
    let back = bleed(&d, f);
    let (inside, past) = (at(&back, 200.0, 80.0), at(&back, 245.0, 80.0));
    assert!(close(inside, past) && inside[3] == 255 && inside[1] <= 2, "reversed: {inside:?} {past:?}");
    // With a mask and a yellow rectangle it masks drawn last (one run, reversed as a whole, so
    // under the pane, now the first child): the yellow shows only through the mask, above the
    // pane's middle, which still darkens the red there.
    let mask = d.create(f, NodeKind::Rectangle, "Mask", 160.0, 30.0, 90.0, 30.0).unwrap();
    solid(&mut d, mask, "000000");
    d.get_mut(mask).unwrap().is_mask = true;
    let yellow = d.create(f, NodeKind::Rectangle, "Back", 160.0, 30.0, 90.0, 100.0).unwrap();
    solid(&mut d, yellow, "F0C040");
    d.reparent(pane, f, Some(0)).unwrap();
    let back = bleed(&d, f);
    let (masked, past) = (at(&back, 200.0, 80.0), at(&back, 245.0, 80.0));
    assert!(close(masked, inside) && close(past, inside), "reversed runs: {masked:?} {past:?} (want {inside:?})");
    // A mask with nothing over it, drawn last child, so first: it masks nothing, the pane included.
    let lone = d.create(f, NodeKind::Rectangle, "Lone mask", 0.0, 140.0, 20.0, 20.0).unwrap();
    solid(&mut d, lone, "000000");
    d.get_mut(lone).unwrap().is_mask = true;
    let back = bleed(&d, f);
    let (lonely, past) = (at(&back, 200.0, 80.0), at(&back, 245.0, 80.0));
    assert!(close(lonely, inside) && close(past, inside), "lone mask: {lonely:?} {past:?} (want {inside:?})");
    // A plus-darker frame fills its bleed too.
    let (mut d, f, ..) = scene(false);
    d.get_mut(f).unwrap().blend = BlendMode::PlusDarker;
    let back = bleed(&d, f);
    assert!(close(at(&back, -5.0, 80.0), at(&back, 5.0, 80.0)) && at(&back, -5.0, 80.0)[3] == 255, "{:?}", at(&back, -5.0, 80.0));
}

#[test]
fn the_image_is_what_the_layer_changes() {
    let px = |c: [u8; 4]| {
        let mut p = figcraft_render::Pixmap::new(1, 1).unwrap();
        p.data_mut().copy_from_slice(&c);
        p
    };
    let s = |under: [u8; 4], with: [u8; 4]| -> [u8; 4] { unblend(&px(under), &px(with)).unwrap().data().try_into().unwrap() };
    // Unchanged: nothing.
    assert_eq!(s([100, 50, 20, 128], [100, 50, 20, 128]), [0; 4]);
    // Over a translucent pixel, the opacity the alpha asks for: drawn normally over it, the image
    // gives what was asked.
    let (b, r) = ([60, 60, 60, 128], [100, 40, 40, 192]);
    let o = s(b, r);
    let back = |c: usize| u32::from(o[c]) + (u32::from(b[c]) * (255 - u32::from(o[3])) + 127) / 255;
    for c in 0..4 {
        assert!(back(c).abs_diff(u32::from(r[c])) <= 1, "{o:?}");
    }
    // Over an opaque pixel: as little as the colours ask for.
    assert_eq!(s([200, 200, 200, 255], [100, 100, 100, 255])[3], 128);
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
    // Shadows only (one blending by a mode of its own, so not cast straight onto the canvas):
    // with something blending inside, drawn straight onto what lies under it.
    d.get_mut(g).unwrap().opacity = 1.0;
    let mut shadow = Effect::drop_shadow();
    if let EffectKind::DropShadow(s) = &mut shadow.kind {
        s.blend = BlendMode::Multiply;
    }
    d.get_mut(g).unwrap().effects = vec![shadow];
    assert!(own_layer(&d, d.node(g).unwrap()));
    d.get_mut(pane).unwrap().blend = BlendMode::PlusDarker;
    assert!(!own_layer(&d, d.node(g).unwrap()));
    // A group's inner shadow is cast from its layers' pixels: it keeps its layer.
    d.get_mut(g).unwrap().effects = vec![Effect::inner_shadow()];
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
    assert!(images(&pdf) >= 1);
    assert!(!String::from_utf8_lossy(&pdf).contains("/BM"));
}
