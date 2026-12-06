//! Boolean operands are read the way they are drawn: an even-odd operand keeps its holes, and a
//! group operand is the union of its layers however each one winds (mirrored layers, holes),
//! as subtracts imported from other design files expect (#1768).

use crate::boolean_cache_tests::{dark, outline, render};
use figcraft_color::{Color, Paint};
use figcraft_doc::{BoolOp, Document, NodeId, NodeKind, VectorNetwork, WindingRule};
use figcraft_geom::Affine;
use figcraft_geom::kurbo::{BezPath, Rect, Shape};

/// A subtract over a black 100 × 100 base square at the page origin: the document, its page
/// and the boolean group.
fn subtract() -> (Document, NodeId, NodeId) {
    let mut d = Document::new("t");
    let p = d.first_page().unwrap();
    let b = d.create(p, NodeKind::BooleanOp { op: BoolOp::Subtract }, "B", 0.0, 0.0, 0.0, 0.0).unwrap();
    d.get_mut(b).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    d.create(b, NodeKind::Rectangle, "Base", 0.0, 0.0, 100.0, 100.0).unwrap();
    (d, p, b)
}

/// A 60 × 60 ring with a 20 × 20 hole: both loops drawn the same way, filled even-odd.
fn even_odd_ring() -> VectorNetwork {
    let mut ring: BezPath = Rect::new(0.0, 0.0, 60.0, 60.0).to_path(0.1);
    ring.extend(Rect::new(20.0, 20.0, 40.0, 40.0).to_path(0.1).elements().iter().copied());
    let mut net = VectorNetwork::from_path(&ring);
    for r in &mut net.regions {
        r.winding = WindingRule::EvenOdd;
    }
    net
}

#[test]
fn an_even_odd_cutter_keeps_its_hole() {
    let (mut d, p, b) = subtract();
    d.create(b, NodeKind::Vector { network: even_odd_ring().into() }, "Ring", 20.0, 20.0, 60.0, 60.0).unwrap();
    // The ring's area (60² − 20²) is cut; its hole leaves the base showing through.
    let area = outline(&d, b).area().abs();
    assert!((area - (100.0 * 100.0 - (60.0 * 60.0 - 20.0 * 20.0))).abs() < 0.5, "{area}");
    let pix = render(&d, p);
    assert!(dark(&pix, 50, 50), "the hole of the cutter shows the base");
    assert!(!dark(&pix, 30, 30) && dark(&pix, 10, 10));
}

#[test]
fn an_even_odd_base_keeps_its_hole() {
    let (mut d, _, b) = subtract();
    let base = d.node(b).unwrap().children[0];
    d.remove(base).unwrap();
    d.create(b, NodeKind::Vector { network: even_odd_ring().into() }, "Ring", 0.0, 0.0, 60.0, 60.0).unwrap();
    d.create(b, NodeKind::Rectangle, "Cut", 50.0, 0.0, 10.0, 60.0).unwrap();
    // The ring less its right-hand 10-wide strip; the hole stays open.
    let area = outline(&d, b).area().abs();
    assert!((area - (60.0 * 60.0 - 20.0 * 20.0 - 10.0 * 60.0)).abs() < 0.5, "{area}");
}

#[test]
fn a_group_cutter_removes_the_union_of_its_layers() {
    let (mut d, p, b) = subtract();
    let g = d.create(b, NodeKind::Group, "G", 0.0, 0.0, 0.0, 0.0).unwrap();
    d.create(g, NodeKind::Rectangle, "A", 20.0, 20.0, 40.0, 40.0).unwrap();
    // Mirrored in place: it covers x 40..80, drawn the other way round from A.
    let m = d.create(g, NodeKind::Rectangle, "M", 40.0, 20.0, 40.0, 40.0).unwrap();
    let t = d.node(m).unwrap().transform;
    d.get_mut(m).unwrap().transform = t * Affine::new([-1.0, 0.0, 0.0, 1.0, 40.0, 0.0]);
    d.fit_to_children(g).unwrap();
    // A ∪ M spans x 20..80, y 20..60: the overlap is cut too.
    let area = outline(&d, b).area().abs();
    assert!((area - (100.0 * 100.0 - 60.0 * 40.0)).abs() < 0.5, "{area}");
    assert!(!dark(&render(&d, p), 50, 40), "where the layers overlap is cut");
}

#[test]
fn a_nested_subtract_cuts_a_ring() {
    let (mut d, p, b) = subtract();
    let inner = d.create(b, NodeKind::BooleanOp { op: BoolOp::Subtract }, "Ring", 0.0, 0.0, 0.0, 0.0).unwrap();
    d.create(inner, NodeKind::Rectangle, "Outer", 20.0, 20.0, 60.0, 60.0).unwrap();
    d.create(inner, NodeKind::Rectangle, "Inner", 40.0, 40.0, 20.0, 20.0).unwrap();
    d.fit_to_children(inner).unwrap();
    let area = outline(&d, b).area().abs();
    assert!((area - (100.0 * 100.0 - (60.0 * 60.0 - 20.0 * 20.0))).abs() < 0.5, "{area}");
    let pix = render(&d, p);
    assert!(dark(&pix, 50, 50) && !dark(&pix, 30, 30));
}
