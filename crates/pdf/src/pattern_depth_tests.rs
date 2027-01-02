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

/// An `outer`-deep chain ending in a frame filled with a pattern of another chain,
/// `inner` deep and ending in red.
fn fixture(outer: usize, inner: usize) -> (Document, NodeId, NodeId) {
    let mut d = Document::new("depth");
    let page = d.first_page().unwrap();
    let sources = d.add_page("Sources");
    let (source, red) = chain(&mut d, sources, inner);
    d.get_mut(red).unwrap().fills = vec![Paint::solid(Color::from_hex("FF0000").unwrap())];
    let (root, filled) = chain(&mut d, page, outer);
    d.get_mut(filled).unwrap().fills = vec![Paint { kind: PaintKind::Pattern(PatternPaint::new(source.0)), ..Paint::solid(Color::WHITE) }];
    (d, root, source)
}

fn export(outer: usize, inner: usize) -> String {
    let (d, root, _) = fixture(outer, inner);
    inflated(&export_pdf(&d, &[root], &PdfOptions::default()).unwrap())
}

#[test]
fn a_pattern_source_exports_from_the_depth_of_the_layer_it_fills() {
    assert!(export(200, 40).contains("1 0 0 rg"), "within the cap");
    // It used to start again at depth 0 and export all of it.
    assert!(!export(200, 100).contains("1 0 0 rg"), "the levels past the cap are left out");
    assert!(export(1, 100).contains("1 0 0 rg"));
}

#[test]
fn pdf_skips_a_pattern_source_that_is_already_active() {
    let (d, root, source) = fixture(1, 1);
    let red = || Some(inflated(&export_pdf(&d, &[root], &PdfOptions::default()).unwrap()).contains("1 0 0 rg"));
    assert_eq!(figcraft_render::pattern::nested_source(root.0, red), Some(true));
    assert_eq!(figcraft_render::pattern::nested_source(source.0, red), Some(false));
}

/// A 100 × 100 frame on `parent` with a 10 × 10 square of `colour` in its corner.
fn tile(d: &mut Document, parent: NodeId, colour: &str) -> NodeId {
    let f = d.create(parent, NodeKind::Frame, "Tile", 0.0, 0.0, 100.0, 100.0).unwrap();
    d.get_mut(f).unwrap().fills.clear();
    let sq = d.create(f, NodeKind::Rectangle, "Square", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(sq).unwrap().fills = vec![Paint::solid(Color::from_hex(colour).unwrap())];
    f
}

/// A child of `frame` filled with a pattern of `source`.
fn fill_child_with(d: &mut Document, frame: NodeId, source: NodeId) {
    let c = d.create(frame, NodeKind::Frame, "Child", 40.0, 40.0, 60.0, 60.0).unwrap();
    d.get_mut(c).unwrap().fills = vec![Paint { kind: PaintKind::Pattern(PatternPaint::new(source.0)), ..Paint::solid(Color::WHITE) }];
}

#[test]
fn pdf_draws_a_child_filled_with_its_own_parent_once() {
    let mut d = Document::new("cycle");
    let page = d.first_page().unwrap();
    let f = tile(&mut d, page, "FF0000");
    fill_child_with(&mut d, f, f);
    let pdf = inflated(&export_pdf(&d, &[f], &PdfOptions::default()).unwrap());
    // The parent's own square, and its copy in the child's pattern: no copy inside that copy.
    assert_eq!(pdf.matches("1 0 0 rg").count(), 2, "{pdf}");
}

#[test]
fn pdf_draws_a_pattern_source_that_holds_another_pattern() {
    let mut d = Document::new("distinct");
    let page = d.first_page().unwrap();
    let sources = d.add_page("Sources");
    let blue = tile(&mut d, sources, "0000FF");
    let red = tile(&mut d, sources, "FF0000");
    fill_child_with(&mut d, red, blue);
    let top = tile(&mut d, page, "00FF00");
    fill_child_with(&mut d, top, red);
    let pdf = inflated(&export_pdf(&d, &[top], &PdfOptions::default()).unwrap());
    assert_eq!((pdf.matches("0 1 0 rg").count(), pdf.matches("1 0 0 rg").count(), pdf.matches("0 0 1 rg").count()), (1, 1, 1), "{pdf}");
}
