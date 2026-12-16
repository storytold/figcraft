//! A repeated group's copies in the PDF: rendered back, the page has the PNG export's pixels.

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, NodeKind, Repeat, RepeatKind};

use crate::plus_darker_tests::pdf_vs_png;

#[test]
fn a_repeated_group_draws_its_copies_as_the_png_does() {
    let mut d = Document::new("pdf repeat");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "Frame", 0.0, 0.0, 240.0, 240.0).unwrap();
    d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::from_hex("FFFFFF").unwrap())];
    let g = d.create(f, NodeKind::Group, "G", 110.0, 20.0, 20.0, 40.0).unwrap();
    let petal = d.create(g, NodeKind::Rectangle, "Petal", 0.0, 0.0, 20.0, 40.0).unwrap();
    d.get_mut(petal).unwrap().fills = vec![Paint::solid(Color::from_hex("E03030").unwrap())];
    let (plain, png) = pdf_vs_png(&d, f);
    assert!(plain <= 3, "{plain}");
    // Across the circle from the group, in the PNG's pixels.
    let k = crate::PdfOptions::default().raster_scale;
    let across = ((120.0 * k) as u32, (200.0 * k) as u32);
    let blank = png.at(across.0, across.1);

    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Radial, count: 8, offset: 80.0 }));
    let (diff, png) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
    assert_ne!(png.at(across.0, across.1), blank, "the copy across the circle is drawn");
}

#[test]
fn copies_with_effects_drawn_as_images_land_where_the_png_draws_them() {
    use figcraft_doc::{Blur, Effect, EffectKind, Noise, Shadow};
    for (what, effect) in [
        ("layer blur", EffectKind::LayerBlur(Blur::uniform(4.0))),
        ("drop shadow", EffectKind::DropShadow(Shadow { offset: (4.0, 6.0), radius: 4.0, ..Shadow::default() })),
        // Grain falls by the layer: each copy keeps the grain the repeat draws. (A turned layer's
        // texture scatters a little differently in the PDF than in the PNG, repeated or not.)
        ("noise", EffectKind::Noise(Noise { size: 2.0, density: 0.5, ..Noise::default() })),
    ] {
        let mut d = Document::new("pdf repeat effects");
        let p = d.first_page().unwrap();
        let f = d.create(p, NodeKind::Frame, "Frame", 0.0, 0.0, 240.0, 240.0).unwrap();
        d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::from_hex("FFFFFF").unwrap())];
        let g = d.create(f, NodeKind::Group, "G", 105.0, 20.0, 30.0, 40.0).unwrap();
        let petal = d.create(g, NodeKind::Rectangle, "Petal", 0.0, 0.0, 30.0, 40.0).unwrap();
        let n = d.get_mut(petal).unwrap();
        n.fills = vec![Paint::solid(Color::from_hex("E03030").unwrap())];
        n.effects = vec![Effect { kind: effect, visible: true }];
        d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Radial, count: 6, offset: 80.0 }));
        let (diff, _) = pdf_vs_png(&d, f);
        assert!(diff <= 3, "{what}: {diff}");
    }
}

/// A white 240 × 240 frame, and beside it a group of a red bar and a blue dot repeated in a row
/// with the copies overlapping it (so they reach past its box): returns the frame and the group.
fn page_with_a_repeated_source() -> (Document, figcraft_doc::NodeId, figcraft_doc::NodeId) {
    let mut d = Document::new("pdf repeat pattern");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "Frame", 0.0, 0.0, 240.0, 240.0).unwrap();
    d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::from_hex("FFFFFF").unwrap())];
    let g = d.create(p, NodeKind::Group, "Source", 400.0, 0.0, 20.0, 20.0).unwrap();
    let bar = d.create(g, NodeKind::Rectangle, "Bar", 0.0, 0.0, 6.0, 20.0).unwrap();
    d.get_mut(bar).unwrap().fills = vec![Paint::solid(Color::from_hex("E03030").unwrap())];
    let dot = d.create(g, NodeKind::Rectangle, "Dot", 14.0, 14.0, 6.0, 6.0).unwrap();
    d.get_mut(dot).unwrap().fills = vec![Paint::solid(Color::from_hex("3030E0").unwrap())];
    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: -10.0 }));
    (d, f, g)
}

/// A pattern of `source` with a gap between tiles.
fn spaced_pattern(source: figcraft_doc::NodeId) -> Paint {
    let mut p = Paint::pattern(source.0);
    if let figcraft_color::PaintKind::Pattern(pt) = &mut p.kind {
        pt.spacing = (10.0, 10.0);
    }
    p
}

/// A repeated group tiled by a pattern, on a layer's fill and on a text's own fill, draws in the
/// PDF as in the PNG: each cell is the group's own box, its copies drawn into it.
#[test]
fn a_repeated_pattern_source_tiles_as_the_png_does() {
    use figcraft_doc::TextData;
    for what in ["a rectangle", "a text"] {
        let (mut d, f, g) = page_with_a_repeated_source();
        let filled = if what == "a rectangle" {
            let r = d.create(f, NodeKind::Rectangle, "Filled", 20.0, 20.0, 200.0, 200.0).unwrap();
            d.get_mut(r).unwrap().fills = vec![spaced_pattern(g)];
            r
        } else {
            let mut td = TextData::new("H");
            td.style.font_size = 200.0;
            td.style.fills = Some(vec![spaced_pattern(g)]);
            // A machine without fonts draws no text.
            figcraft_text::scan_system_fonts();
            if figcraft_text::layout(&td, None, None).width <= 0.0 {
                continue;
            }
            d.create(f, NodeKind::Text(td.into()), "Filled", 20.0, 0.0, 200.0, 240.0).unwrap()
        };
        let (diff, _) = pdf_vs_png(&d, f);
        assert!(diff <= 3, "{what}: {diff}");
        // The copies show in the cells.
        let mut single = d.clone();
        single.get_mut(g).unwrap().repeat = None;
        let png = |d: &Document| figcraft_render::render_node(d, filled, 1.0).unwrap().data().to_vec();
        assert_ne!(png(&d), png(&single), "{what}: the copies are drawn in the pattern");
    }
}

/// Noise and texture on the repeated group itself fall in the PDF where the PNG draws them.
#[test]
fn grain_on_a_repeated_group_lands_where_the_png_draws_it() {
    use figcraft_doc::{Effect, EffectKind, Noise, Texture};
    for (what, effect) in
        [("noise", EffectKind::Noise(Noise { size: 2.0, density: 0.5, ..Noise::default() })), ("texture", EffectKind::Texture(Texture::default()))]
    {
        let mut d = Document::new("pdf repeat grain");
        let p = d.first_page().unwrap();
        let f = d.create(p, NodeKind::Frame, "Frame", 0.0, 0.0, 240.0, 240.0).unwrap();
        d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::from_hex("FFFFFF").unwrap())];
        let g = d.create(f, NodeKind::Group, "G", 105.0, 20.0, 30.0, 40.0).unwrap();
        let petal = d.create(g, NodeKind::Rectangle, "Petal", 0.0, 0.0, 30.0, 40.0).unwrap();
        d.get_mut(petal).unwrap().fills = vec![Paint::solid(Color::from_hex("E03030").unwrap())];
        let n = d.get_mut(g).unwrap();
        n.effects = vec![Effect { kind: effect, visible: true }];
        n.repeat = Some(Box::new(Repeat { kind: RepeatKind::Radial, count: 6, offset: 80.0 }));
        // What the PDF and SVG writers draw from: the copies made, the group's grain where it was.
        let exported = d.with_repeats_applied(&[f]).unwrap();
        let png = |d: &Document| figcraft_render::render_node(d, f, crate::PdfOptions::default().raster_scale).unwrap().data().to_vec();
        assert_eq!(png(&exported), png(&d), "{what}: the copies made draw as the repeat does");
        // (A texture over turned layers scatters a little differently in a PDF, repeated or not.)
        if what == "noise" {
            let (diff, _) = pdf_vs_png(&d, f);
            assert!(diff <= 3, "{what}: {diff}");
        }
    }
}

/// A white 240 × 240 frame holding a group repeated three times in a row: returns the frame and
/// the group, without its layers.
fn frame_with_a_repeated_group() -> (Document, figcraft_doc::NodeId, figcraft_doc::NodeId) {
    let mut d = Document::new("pdf repeat");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "Frame", 0.0, 0.0, 240.0, 240.0).unwrap();
    d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::from_hex("FFFFFF").unwrap())];
    let g = d.create(f, NodeKind::Group, "G", 10.0, 20.0, 60.0, 60.0).unwrap();
    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: 10.0 }));
    (d, f, g)
}

/// A hidden mask in a repeated group still ends the run of the mask below it: what is above it
/// stays unmasked in the PDF as in the PNG.
#[test]
fn a_hidden_mask_in_a_repeat_still_ends_the_masks_run() {
    let (mut d, f, g) = frame_with_a_repeated_group();
    let round = NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 };
    let layers = [
        (round, "Mask", "000000", true, true),
        (NodeKind::Rectangle, "Masked", "E03030", false, true),
        (NodeKind::Rectangle, "Hidden mask", "000000", true, false),
        (NodeKind::Rectangle, "Above", "3030E0", false, true),
    ];
    for (i, (kind, name, hex, mask, visible)) in layers.into_iter().enumerate() {
        // The square above sits lower right, where the circle doesn't reach.
        let at = if i == 3 { 20.0 } else { 0.0 };
        let id = d.create(g, kind, name, at, at, 40.0, 40.0).unwrap();
        let n = d.get_mut(id).unwrap();
        n.fills = vec![Paint::solid(Color::from_hex(hex).unwrap())];
        (n.is_mask, n.visible) = (mask, visible);
    }
    let (diff, png) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
    // The corner of the square above, outside the circle, is drawn.
    let k = crate::PdfOptions::default().raster_scale;
    assert_ne!(png.at((68.0 * k) as u32, (78.0 * k) as u32), png.at((230.0 * k) as u32, (230.0 * k) as u32));
}

/// A layer in a repeat tiling a pattern whose repeated source is in a hidden group beside it: each
/// copy of the layer tiles the copy of the source made with it, drawn with its copies too.
#[test]
fn copies_tiling_a_copied_repeated_source_draw_as_the_png_does() {
    let (mut d, f, g) = frame_with_a_repeated_group();
    let filled = d.create(g, NodeKind::Rectangle, "Filled", 0.0, 0.0, 60.0, 60.0).unwrap();
    let hidden = d.create(g, NodeKind::Group, "Hidden", 0.0, 0.0, 20.0, 20.0).unwrap();
    d.get_mut(hidden).unwrap().visible = false;
    let source = d.create(hidden, NodeKind::Group, "Source", 0.0, 0.0, 20.0, 20.0).unwrap();
    for (name, hex, (x, y, w, h)) in [("Bar", "E03030", (0.0, 0.0, 6.0, 20.0)), ("Dot", "3030E0", (14.0, 14.0, 6.0, 6.0))] {
        let id = d.create(source, NodeKind::Rectangle, name, x, y, w, h).unwrap();
        d.get_mut(id).unwrap().fills = vec![Paint::solid(Color::from_hex(hex).unwrap())];
    }
    d.get_mut(source).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: -10.0 }));
    d.get_mut(filled).unwrap().fills = vec![spaced_pattern(source)];
    let (diff, _) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
}

/// A repeated subtraction whose cutter is fully transparent still cuts in each copy: the outline
/// follows the shown operands however transparent, in the PDF as in the PNG.
#[test]
fn a_transparent_cutter_in_a_repeat_still_cuts() {
    let (mut d, f, g) = frame_with_a_repeated_group();
    let bo = d.create(g, NodeKind::BooleanOp { op: figcraft_doc::BoolOp::Subtract }, "Cut", 0.0, 0.0, 60.0, 60.0).unwrap();
    d.get_mut(bo).unwrap().fills = vec![Paint::solid(Color::from_hex("E03030").unwrap())];
    d.create(bo, NodeKind::Rectangle, "Base", 0.0, 0.0, 60.0, 60.0).unwrap();
    let cutter = d.create(bo, NodeKind::Rectangle, "Cutter", 20.0, 20.0, 20.0, 20.0).unwrap();
    d.get_mut(cutter).unwrap().opacity = 0.0;
    let (diff, png) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
    // The hole in the first copy shows the frame's white, beside the red.
    let k = crate::PdfOptions::default().raster_scale;
    assert_ne!(png.at((40.0 * k) as u32, (50.0 * k) as u32), png.at((15.0 * k) as u32, (25.0 * k) as u32));
}

/// A repeated vector mask with a fully transparent layer: that layer's shape still lets what is
/// masked show, in the PDF as in the PNG.
#[test]
fn a_transparent_layer_of_a_repeated_vector_mask_still_masks() {
    let (mut d, f, g) = frame_with_a_repeated_group();
    let mask = d.create(g, NodeKind::Group, "Mask", 0.0, 0.0, 60.0, 60.0).unwrap();
    for (name, x, opacity) in [("Solid", 0.0, 1.0), ("Clear", 30.0, 0.0)] {
        let id = d.create(mask, NodeKind::Rectangle, name, x, 0.0, 30.0, 60.0).unwrap();
        let n = d.get_mut(id).unwrap();
        (n.fills, n.opacity) = (vec![Paint::solid(Color::from_hex("000000").unwrap())], opacity);
    }
    let m = d.get_mut(mask).unwrap();
    (m.is_mask, m.mask_type) = (true, figcraft_doc::MaskType::Vector);
    let masked = d.create(g, NodeKind::Rectangle, "Masked", 0.0, 0.0, 60.0, 60.0).unwrap();
    d.get_mut(masked).unwrap().fills = vec![Paint::solid(Color::from_hex("E03030").unwrap())];
    let (diff, png) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
    // Red shows under the transparent half of the first copy's mask.
    let k = crate::PdfOptions::default().raster_scale;
    assert_ne!(png.at((55.0 * k) as u32, (50.0 * k) as u32), png.at((230.0 * k) as u32, (230.0 * k) as u32));
}

/// An unfilled frame in a repeated vector mask holding only a hidden layer adds nothing to the
/// outline: what is masked stays hidden there, in the PDF as in the PNG.
#[test]
fn an_unfilled_frame_of_hidden_layers_in_a_repeated_vector_mask_masks_nothing() {
    let (mut d, f, g) = frame_with_a_repeated_group();
    let mask = d.create(g, NodeKind::Group, "Mask", 0.0, 0.0, 60.0, 60.0).unwrap();
    let solid = d.create(mask, NodeKind::Rectangle, "Solid", 0.0, 0.0, 30.0, 60.0).unwrap();
    d.get_mut(solid).unwrap().fills = vec![Paint::solid(Color::from_hex("000000").unwrap())];
    let empty = d.create(mask, NodeKind::Frame, "Unfilled", 30.0, 0.0, 30.0, 60.0).unwrap();
    d.get_mut(empty).unwrap().fills.clear();
    let hidden = d.create(empty, NodeKind::Rectangle, "Hidden", 0.0, 0.0, 30.0, 60.0).unwrap();
    d.get_mut(hidden).unwrap().visible = false;
    let m = d.get_mut(mask).unwrap();
    (m.is_mask, m.mask_type) = (true, figcraft_doc::MaskType::Vector);
    let masked = d.create(g, NodeKind::Rectangle, "Masked", 0.0, 0.0, 60.0, 60.0).unwrap();
    d.get_mut(masked).unwrap().fills = vec![Paint::solid(Color::from_hex("E03030").unwrap())];
    let (diff, png) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
    // Nothing shows in the frame's place in the first copy.
    let k = crate::PdfOptions::default().raster_scale;
    assert_eq!(png.at((55.0 * k) as u32, (50.0 * k) as u32), png.at((230.0 * k) as u32, (230.0 * k) as u32));
}

/// A fully transparent alpha mask inside a repeated vector mask still shapes its outline: what
/// is masked shows there, in the PDF as in the PNG.
#[test]
fn a_clear_alpha_mask_in_a_repeated_vector_mask_still_masks() {
    let (mut d, f, g) = frame_with_a_repeated_group();
    let mask = d.create(g, NodeKind::Group, "Mask", 0.0, 0.0, 60.0, 60.0).unwrap();
    let solid = d.create(mask, NodeKind::Rectangle, "Solid", 0.0, 0.0, 30.0, 60.0).unwrap();
    d.get_mut(solid).unwrap().fills = vec![Paint::solid(Color::from_hex("000000").unwrap())];
    let clear = d.create(mask, NodeKind::Group, "Clear", 30.0, 0.0, 30.0, 60.0).unwrap();
    let shape = d.create(clear, NodeKind::Rectangle, "Shape", 0.0, 0.0, 30.0, 60.0).unwrap();
    d.get_mut(shape).unwrap().fills = vec![Paint::solid(Color::from_hex("000000").unwrap())];
    let c = d.get_mut(clear).unwrap();
    (c.is_mask, c.opacity) = (true, 0.0);
    let m = d.get_mut(mask).unwrap();
    (m.is_mask, m.mask_type) = (true, figcraft_doc::MaskType::Vector);
    let masked = d.create(g, NodeKind::Rectangle, "Masked", 0.0, 0.0, 60.0, 60.0).unwrap();
    d.get_mut(masked).unwrap().fills = vec![Paint::solid(Color::from_hex("E03030").unwrap())];
    let (diff, png) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
    // Red shows where the clear mask's shape lies in the first copy.
    let k = crate::PdfOptions::default().raster_scale;
    assert_ne!(png.at((55.0 * k) as u32, (50.0 * k) as u32), png.at((230.0 * k) as u32, (230.0 * k) as u32));
}

/// A layer named for export by itself stays in the expanded copy when hidden, beside a repeat
/// elsewhere on the page that is expanded: the export goes ahead.
#[test]
fn a_hidden_layer_asked_for_beside_its_page_still_exports() {
    let (mut d, f, g) = frame_with_a_repeated_group();
    let p = d.first_page().unwrap();
    d.create(g, NodeKind::Rectangle, "R", 0.0, 0.0, 20.0, 20.0).unwrap();
    let hidden = d.create(f, NodeKind::Rectangle, "Hidden", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(hidden).unwrap().visible = false;
    assert!(crate::export_nodes_pdf(&d, &[p, hidden]).is_ok());
}

/// A repeated group that is both an operand of a union and the source of a pattern beside it, with
/// a layer that a clear mask hides: in the PDF as in the PNG, that layer still shapes the union's
/// outline in every copy, and the pattern's tile doesn't paint it.
#[test]
fn a_repeated_operand_tiled_as_a_pattern_draws_both_uses_as_the_png_does() {
    let mut d = Document::new("pdf repeat operand and source");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "Frame", 0.0, 0.0, 240.0, 240.0).unwrap();
    d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::from_hex("FFFFFF").unwrap())];
    let bo = d.create(f, NodeKind::BooleanOp { op: figcraft_doc::BoolOp::Union }, "Union", 10.0, 20.0, 60.0, 60.0).unwrap();
    d.get_mut(bo).unwrap().fills = vec![Paint::solid(Color::from_hex("E03030").unwrap())];
    let g = d.create(bo, NodeKind::Group, "G", 0.0, 0.0, 60.0, 60.0).unwrap();
    // Under the mask, so painted in the tiles.
    let dot = d.create(g, NodeKind::Rectangle, "Dot", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(dot).unwrap().fills = vec![Paint::solid(Color::from_hex("30A030").unwrap())];
    let mask = d.create(g, NodeKind::Rectangle, "Clear mask", 0.0, 0.0, 10.0, 10.0).unwrap();
    let m = d.get_mut(mask).unwrap();
    (m.fills, m.is_mask, m.opacity) = (vec![Paint::solid(Color::BLACK)], true, 0.0);
    let hidden = d.create(g, NodeKind::Rectangle, "Hidden", 30.0, 30.0, 20.0, 20.0).unwrap();
    d.get_mut(hidden).unwrap().fills = vec![Paint::solid(Color::from_hex("3030E0").unwrap())];
    d.get_mut(g).unwrap().repeat = Some(Box::new(Repeat { kind: RepeatKind::Horizontal, count: 3, offset: 10.0 }));
    let filled = d.create(f, NodeKind::Rectangle, "Filled", 0.0, 120.0, 240.0, 120.0).unwrap();
    d.get_mut(filled).unwrap().fills = vec![Paint::pattern(g.0)];
    let (diff, png) = pdf_vs_png(&d, f);
    assert!(diff <= 3, "{diff}");
    let k = crate::PdfOptions::default().raster_scale;
    let at = |x: f64, y: f64| png.at((x * k) as u32, (y * k) as u32);
    let white = at(235.0, 100.0);
    // The hidden layer's place in the last copy is part of the union.
    assert_ne!(at(10.0 + 140.0 + 40.0, 60.0), white, "the union keeps the hidden layer's outline");
    // Without the hidden layer the tiles draw the same: it isn't painted there.
    let mut without = d.clone();
    without.remove(hidden).unwrap();
    let tiles = |d: &Document| figcraft_render::render_node(d, filled, k).unwrap().data().to_vec();
    assert_eq!(tiles(&d), tiles(&without), "the tile doesn't paint what the clear mask hides");
    assert_ne!(at(5.0, 125.0), white, "the tile paints the layer under the mask");
}
