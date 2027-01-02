//! A pattern fill's source exports one level below the layer it fills, so one depth cap bounds
//! the whole export (#1082).

use figcraft_color::{Color, Paint, PaintKind, PatternPaint};
use figcraft_doc::{Document, NodeId, NodeKind};

use crate::tests::inflated;
use crate::{PdfOptions, export_pdf};

/// `levels` frames under `parent`, each inside the last; the outermost and the innermost.
fn chain(d: &mut Document, parent: NodeId, levels: usize) -> (NodeId, NodeId) {
    let mut at = parent;
    let mut first = None;
    for _ in 0..levels {
        at = d.create(at, NodeKind::Frame, "F", 0.0, 0.0, 100.0, 100.0).unwrap();
        d.get_mut(at).unwrap().fills.clear();
        first.get_or_insert(at);
    }
    (first.unwrap(), at)
}

/// The export of an `outer`-deep chain ending in a frame filled with a pattern of another chain,
/// `inner` deep and ending in red.
fn export(outer: usize, inner: usize) -> String {
    let mut d = Document::new("depth");
    let page = d.first_page().unwrap();
    let sources = d.add_page("Sources");
    let (source, red) = chain(&mut d, sources, inner);
    d.get_mut(red).unwrap().fills = vec![Paint::solid(Color::from_hex("FF0000").unwrap())];
    let (root, filled) = chain(&mut d, page, outer);
    d.get_mut(filled).unwrap().fills = vec![Paint { kind: PaintKind::Pattern(PatternPaint::new(source.0)), ..Paint::solid(Color::WHITE) }];
    inflated(&export_pdf(&d, &[root], &PdfOptions::default()).unwrap())
}

#[test]
fn a_pattern_source_exports_from_the_depth_of_the_layer_it_fills() {
    assert!(export(200, 40).contains("1 0 0 rg"), "within the cap");
    // It used to start again at depth 0 and export all of it.
    assert!(!export(200, 100).contains("1 0 0 rg"), "the levels past the cap are left out");
    assert!(export(1, 100).contains("1 0 0 rg"));
}

/// A frame of `layers` layers in all (itself and rectangles in it), on `parent`.
fn source_of(d: &mut Document, parent: NodeId, layers: usize) -> NodeId {
    let s = d.create(parent, NodeKind::Frame, "Source", 0.0, 0.0, 20.0, 20.0).unwrap();
    for _ in 1..layers {
        d.create(s, NodeKind::Rectangle, "Layer", 0.0, 0.0, 5.0, 5.0).unwrap();
    }
    s
}

/// A paint tiling `source` in hex layout (three tiles per cell).
fn hex(source: NodeId) -> Paint {
    let mut pt = PatternPaint::new(source.0);
    pt.tile = figcraft_color::PatternTile::HorizontalHex;
    Paint { kind: PaintKind::Pattern(pt), ..Paint::solid(Color::WHITE) }
}

/// Fill a 100 × 100 box with each of `paints`, one after another, on one page of `ex`.
fn fill_all(ex: &mut crate::draw::Exporter, paints: &[Paint]) {
    use crate::draw::{PaintFrame, PaintSize};
    use figcraft_geom::Shape as _;
    let mut pdf = krilla::Document::new();
    let mut page = pdf.start_page_with(krilla::page::PageSettings::from_wh(100.0, 100.0).unwrap());
    let mut s = page.surface();
    let path = figcraft_geom::Rect::new(0.0, 0.0, 100.0, 100.0).to_path(0.1);
    let frame = PaintFrame { size: PaintSize { width: 100.0, height: 100.0 }, transform: figcraft_geom::Affine::IDENTITY };
    for p in paints {
        ex.fill(&mut s, &path, krilla::paint::FillRule::NonZero, p, frame);
    }
    s.finish();
    page.finish();
}

#[test]
fn pattern_fills_are_charged_up_front_and_stop_at_the_limit() {
    let mut d = Document::new("pattern budget");
    let page = d.first_page().unwrap();
    let source = source_of(&mut d, page, 4);
    let opts = PdfOptions::default();
    let mut ex = crate::draw::Exporter::new(&d, &opts);
    fill_all(&mut ex, &[hex(source)]);
    let one = ex.pattern_layers.get();
    assert!(one >= 3 * 4, "every tile draws every layer: {one}");
    // Room for exactly three fills: the third is at the limit, the fourth is over it.
    ex.pattern_limit = one * 3;
    ex.pattern_layers.set(0);
    fill_all(&mut ex, &[hex(source), hex(source), hex(source)]);
    assert_eq!(ex.pattern_layers.get(), one * 3);
    assert!(!ex.patterns_left_out.get());
    fill_all(&mut ex, &[hex(source)]);
    assert_eq!(ex.pattern_layers.get(), one * 3, "a fill past the limit is not charged");
    assert!(ex.patterns_left_out.get());
}

#[test]
fn a_pattern_fill_is_charged_for_the_patterns_inside_its_source() {
    let mut d = Document::new("nested pattern budget");
    let page = d.first_page().unwrap();
    let inner = source_of(&mut d, page, 5);
    let outer = source_of(&mut d, page, 2);
    let holder = d.get(outer).unwrap().children[0];
    d.get_mut(holder).unwrap().fills = vec![hex(inner)];
    let plain = source_of(&mut d, page, 2);
    let opts = PdfOptions::default();
    let cost = |source: NodeId| {
        let mut ex = crate::draw::Exporter::new(&d, &opts);
        fill_all(&mut ex, &[hex(source)]);
        ex.pattern_layers.get()
    };
    // Each of the outer source's three tiles draws three tiles of the inner one's five layers.
    assert!(cost(outer) >= cost(plain) + 3 * 3 * 5, "{} vs {}", cost(outer), cost(plain));
}

#[test]
fn once_the_pattern_budget_is_spent_no_source_is_looked_at_and_no_image_is_made() {
    let mut d = Document::new("spent pattern budget");
    let page = d.first_page().unwrap();
    let source = source_of(&mut d, page, 4);
    // Sources with an effect are drawn as an image of the paint.
    let effects: Vec<NodeId> = (0..5)
        .map(|_| {
            let s = source_of(&mut d, page, 4);
            d.get_mut(s).unwrap().effects = vec![figcraft_doc::Effect::layer_blur()];
            s
        })
        .collect();
    let opts = PdfOptions::default();
    let mut ex = crate::draw::Exporter::new(&d, &opts);
    // The image of the first is made while there is budget left.
    fill_all(&mut ex, &[hex(effects[0])]);
    assert!(ex.backdrop_px.get() > 0, "an image of the paint was rendered");
    ex.pattern_limit = ex.pattern_layers.get();
    let (scans, pixels) = (ex.source_scans, ex.backdrop_px.get());
    let paints: Vec<Paint> = effects.iter().skip(1).map(|s| hex(*s)).chain([hex(source), hex(source)]).collect();
    fill_all(&mut ex, &paints);
    assert_eq!(ex.source_scans, scans, "the sources are not scanned again");
    assert_eq!(ex.backdrop_px.get(), pixels, "no image of a paint is rendered");
    assert!(ex.patterns_left_out.get());
}

#[test]
fn a_pattern_source_is_scanned_once() {
    let mut d = Document::new("scanned once");
    let page = d.first_page().unwrap();
    let source = source_of(&mut d, page, 4);
    let opts = PdfOptions::default();
    let mut ex = crate::draw::Exporter::new(&d, &opts);
    fill_all(&mut ex, &[hex(source)]);
    let scans = ex.source_scans;
    fill_all(&mut ex, &[hex(source), hex(source), hex(source)]);
    assert_eq!(ex.source_scans, scans);
}

#[test]
fn a_pdf_past_the_raster_pattern_allowance_is_still_written() {
    let mut d = Document::new("raster allowance");
    let page = d.first_page().unwrap();
    let frame = d.create(page, NodeKind::Frame, "Page", 0.0, 0.0, 200.0, 100.0).unwrap();
    for (i, x) in [0.0, 100.0].into_iter().enumerate() {
        // Sources with an effect are drawn by the renderer, tile by tile.
        let source = source_of(&mut d, page, 3 + i);
        d.get_mut(source).unwrap().effects = vec![figcraft_doc::Effect::layer_blur()];
        let r = d.create(frame, NodeKind::Rectangle, "Filled", x, 0.0, 100.0, 100.0).unwrap();
        d.get_mut(r).unwrap().fills = vec![hex(source)];
    }
    let opts = PdfOptions::default();
    let pages = vec![(vec![frame], figcraft_render::export_bounds(&d, frame).unwrap())];
    // An allowance none of the two different sources fits in: no tile of either is drawn.
    let work = crate::ExportWork::default();
    let (pdf, approximated) = figcraft_render::pattern::with_raster_budget(1, || crate::write_inner(&d, &pages, &opts, &work));
    assert!(approximated, "the tiles past the allowance are noted");
    assert!(pdf.unwrap().starts_with(b"%PDF"), "the export still gives a PDF");
}
