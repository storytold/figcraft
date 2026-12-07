//! Boolean operands are read the way they are drawn: an even-odd operand keeps its holes, and a
//! group operand is the union of its layers however each one winds (mirrored layers, holes),
//! as subtracts imported from other design files expect (#1768).

use crate::boolean_cache_tests::{dark, outline, render};
use figcraft_color::{Color, Paint};
use figcraft_doc::{BoolOp, Document, NodeId, NodeKind, VectorNetwork, WindingRule};
use figcraft_format::fig::kiwi::Kv;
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

#[test]
fn narrow_layers_of_a_scaled_up_group_cutter_still_cut() {
    let (mut d, _, b) = subtract();
    let g = d.create(b, NodeKind::Group, "G", 0.0, 0.0, 0.0, 0.0).unwrap();
    // 0.0008 wide in the group, 0.8 wide once the group's 1000× scale applies.
    d.create(g, NodeKind::Rectangle, "Slit", 0.04, 0.02, 0.0008, 0.06).unwrap();
    d.create(g, NodeKind::Rectangle, "Slot", 0.06, 0.02, 0.0008, 0.06).unwrap();
    d.get_mut(g).unwrap().transform = Affine::scale(1000.0);
    let area = outline(&d, b).area().abs();
    assert!((area - (100.0 * 100.0 - 2.0 * 0.8 * 60.0)).abs() < 0.5, "{area}");
}

fn f(x: f64) -> Kv<'static> {
    Kv::Float(x as f32)
}

/// A layer of a synthetic `.fig` message: id, parent (id, position), type, name, size and
/// transform (`m00`, `m02`, `m12`).
fn fig_layer(id: u64, parent: (u64, &str), ty: &'static str, name: &str, size: (f64, f64), xf: (f64, f64, f64)) -> Vec<(&'static str, Kv<'static>)> {
    let guid = |local: u64| Kv::Object(vec![("sessionID", Kv::Uint(u64::from(local != 0))), ("localID", Kv::Uint(local))]);
    vec![
        ("guid", guid(id)),
        ("parentIndex", Kv::Object(vec![("guid", guid(parent.0)), ("position", Kv::Str(parent.1.into()))])),
        ("type", Kv::Enum(ty)),
        ("name", Kv::Str(name.into())),
        ("size", Kv::Object(vec![("x", f(size.0)), ("y", f(size.1))])),
        ("transform", Kv::Object(vec![("m00", f(xf.0)), ("m01", f(0.0)), ("m02", f(xf.1)), ("m10", f(0.0)), ("m11", f(1.0)), ("m12", f(xf.2))])),
    ]
}

#[test]
fn an_imported_subtract_with_a_mirrored_layer_in_its_cutter_cuts_their_union() {
    let black = Kv::Object(vec![
        ("type", Kv::Enum("SOLID")),
        ("color", Kv::Object(vec![("r", f(0.0)), ("g", f(0.0)), ("b", f(0.0)), ("a", f(1.0))])),
        ("opacity", f(1.0)),
        ("visible", Kv::Bool(true)),
    ]);
    let mut cut = fig_layer(2, (1, "!"), "BOOLEAN_OPERATION", "Cut", (100.0, 100.0), (1.0, 0.0, 0.0));
    cut.extend([("booleanOperation", Kv::Enum("SUBTRACT")), ("fillPaints", Kv::Array(vec![black]))]);
    // The document has no parent.
    let mut document = fig_layer(0, (0, "!"), "DOCUMENT", "Document", (0.0, 0.0), (1.0, 0.0, 0.0));
    document.remove(1);
    let layers = vec![
        document,
        fig_layer(1, (0, "!"), "CANVAS", "Page", (0.0, 0.0), (1.0, 0.0, 0.0)),
        cut,
        fig_layer(3, (2, "!"), "RECTANGLE", "Base", (100.0, 100.0), (1.0, 0.0, 0.0)),
        fig_layer(4, (2, "\""), "GROUP", "Cutter", (60.0, 40.0), (1.0, 20.0, 20.0)),
        fig_layer(5, (4, "!"), "RECTANGLE", "A", (40.0, 40.0), (1.0, 0.0, 0.0)),
        // Mirrored: x 20..60 of the group, drawn the other way round from A.
        fig_layer(6, (4, "\""), "RECTANGLE", "M", (40.0, 40.0), (-1.0, 60.0, 0.0)),
    ];
    let message = Kv::Object(vec![("type", Kv::Enum("NODE_CHANGES")), ("nodeChanges", Kv::Array(layers.into_iter().map(Kv::Object).collect()))]);
    let bytes = figcraft_format::fig::pack_canvas(figcraft_format::fig::EXPORT_SCHEMA, &message).unwrap();
    let (d, _) = figcraft_format::fig::import(&bytes, "subtract").unwrap();
    let b = d.nodes().find(|n| n.name == "Cut").unwrap();
    assert!(matches!(b.kind, NodeKind::BooleanOp { op: BoolOp::Subtract }), "{:?}", b.kind);
    // A ∪ M spans x 20..80, y 20..60 of the base: all of it is cut, the overlap too.
    let area = outline(&d, b.id).area().abs();
    assert!((area - (100.0 * 100.0 - 60.0 * 40.0)).abs() < 0.5, "{area}");
    let pix = render(&d, d.first_page().unwrap());
    assert!(!dark(&pix, 50, 40) && dark(&pix, 10, 10), "where the layers overlap is cut, the rest of the base stays");
}

#[test]
fn a_cutter_that_cannot_be_cleaned_up_refuses_the_group_once() {
    let (mut d, _, b) = subtract();
    let g = d.create(b, NodeKind::Group, "G", 0.0, 0.0, 0.0, 0.0).unwrap();
    d.create(g, NodeKind::Vector { network: VectorNetwork::from_path(&crossing_bars(true)).into() }, "Bars", 0.0, 0.0, 3000.0, 3000.0).unwrap();
    let group = d.node(b).unwrap();
    // Not read the wrong way round: the group draws without its result, as a fold past the caps,
    // and nothing is folded.
    let (cleanups, steps) = (crate::boolean::operand_cleanups(), crate::boolean::boolean_steps());
    assert!(crate::node_outline(&d, group).is_none());
    assert_eq!(crate::boolean::operand_cleanups(), cleanups + 1);
    assert_eq!(crate::boolean::boolean_steps(), steps, "refused before the fold");
    let before = crate::boolean::operand_cleanups();
    assert!(crate::node_outline(&d, group).is_none());
    assert_eq!(crate::boolean::operand_cleanups(), before, "the refusal is remembered");
}

/// 750 bars 3000 long, 4 apart: across and down in one path (`both`, 2.25 million crossings, past
/// the caps), else across only.
fn crossing_bars(both: bool) -> BezPath {
    let mut bars = BezPath::new();
    for i in 0..750 {
        let at = i as f64 * 4.0;
        bars.extend(Rect::new(0.0, at, 3000.0, at + 2.0).path_elements(0.1));
        if both {
            bars.extend(Rect::new(at, 0.0, at + 2.0, 3000.0).path_elements(0.1));
        }
    }
    bars
}

#[test]
fn a_refused_nested_cutter_refuses_the_outer_subtract() {
    // Inner subtract's cutter can't be cleaned up, or the inner union's own fold is past the caps.
    for cleanup in [true, false] {
        let (mut d, _, b) = subtract();
        let op = if cleanup { BoolOp::Subtract } else { BoolOp::Union };
        let inner = d.create(b, NodeKind::BooleanOp { op }, "Inner", 0.0, 0.0, 0.0, 0.0).unwrap();
        if cleanup {
            d.create(inner, NodeKind::Rectangle, "Plate", 20.0, 20.0, 60.0, 60.0).unwrap();
            let g = d.create(inner, NodeKind::Group, "G", 0.0, 0.0, 0.0, 0.0).unwrap();
            // Moved off the other test's bars: the operand caches are shared, and that test counts
            // its own cleanup.
            let mut bars = crossing_bars(true);
            bars.apply_affine(Affine::translate((1.0, 0.0)));
            d.create(g, NodeKind::Vector { network: VectorNetwork::from_path(&bars).into() }, "Bars", 0.0, 0.0, 3000.0, 3000.0).unwrap();
        } else {
            for (name, down) in [("Across", false), ("Down", true)] {
                let mut bars = crossing_bars(false);
                if down {
                    bars.apply_affine(Affine::new([0.0, 1.0, 1.0, 0.0, 0.0, 0.0]));
                }
                d.create(inner, NodeKind::Vector { network: VectorNetwork::from_path(&bars).into() }, name, 0.0, 0.0, 3000.0, 3000.0).unwrap();
            }
        }
        // Not the base left whole as if the cutter weren't there: the whole group is refused.
        assert!(crate::node_outline(&d, d.node(inner).unwrap()).is_none(), "cleanup {cleanup}: the inner group is refused");
        assert!(crate::node_outline(&d, d.node(b).unwrap()).is_none(), "cleanup {cleanup}: so is the outer one");
    }
}
