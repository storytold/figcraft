//! A frame that doesn't clip its content ignores its drop shadows' spread (#2777): the shadow is its
//! outline as it is, only moved by the offset; a rectangle and a clipping frame grow (or shrink) it.

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, Effect, EffectKind, NodeId, NodeKind, Shadow};

use crate::{Pixmap, View, render_node, render_nodes_into};

/// A sharp black drop shadow, `dx` to the right, grown by `spread`.
fn shadow(dx: f64, spread: f64) -> Effect {
    let s = Shadow { color: Color::BLACK, offset: (dx, 0.0), radius: 0.0, spread, ..Shadow::default() };
    Effect { kind: EffectKind::DropShadow(s), visible: true }
}

/// A white 160 × 120 layer of `kind` at (100, 100), radius 24, with a child inside it when it's a
/// frame, clipping its content or not, casting `fx`.
fn layer(kind: NodeKind, clip: bool, fx: Vec<Effect>) -> (Document, NodeId) {
    let mut d = Document::new("spread");
    let p = d.first_page().unwrap();
    let frame = kind.is_frame_like();
    let n = d.create(p, kind, "L", 100.0, 100.0, 160.0, 120.0).unwrap();
    if frame {
        let c = d.create(n, NodeKind::Rectangle, "C", 40.0, 30.0, 40.0, 40.0).unwrap();
        d.get_mut(c).unwrap().fills = vec![Paint::solid(Color::from_hex("FF0000").unwrap())];
    }
    let node = d.get_mut(n).unwrap();
    (node.fills, node.clip, node.effects) = (vec![Paint::solid(Color::WHITE)], clip, fx);
    node.corners.radii = [24.0; 4];
    (d, n)
}

/// The alpha at page point (`x`, `y`) of node `id` drawn on a transparent view of the page.
fn alpha(d: &Document, id: NodeId, x: u32, y: u32) -> u8 {
    let mut pix = Pixmap::new(400, 400).unwrap();
    render_nodes_into(d, &[id], &View { origin: (0.0, 0.0), scale: 1.0, width: 400, height: 400 }, &mut pix);
    pix.pixel(x, y).unwrap().alpha()
}

#[test]
fn an_unclipped_frames_shadow_ignores_its_spread() {
    // (why, kind, clip, whether the spread shows)
    let rows = [
        ("a rectangle", NodeKind::Rectangle, false, true),
        ("a frame that clips", NodeKind::Frame, true, true),
        ("a frame that doesn't clip", NodeKind::Frame, false, false),
        (
            "a component that doesn't clip",
            NodeKind::Component { description: String::new(), props: Default::default(), prop_order: Vec::new(), docs_url: String::new() },
            false,
            false,
        ),
    ];
    for (why, kind, clip, spreads) in rows {
        // Grown by 6: a ring above the top edge (y 100), across from the corners.
        let (d, n) = layer(kind.clone(), clip, vec![shadow(0.0, 6.0)]);
        assert_eq!(alpha(&d, n, 180, 96) > 0, spreads, "{why}: the ring above the layer");
        // Moved 10 left and shrunk by 4: past the left edge (x 100) from x 94 if it shrinks, from
        // x 90 if it doesn't.
        let (d, n) = layer(kind, clip, vec![shadow(-10.0, -4.0)]);
        assert_eq!(alpha(&d, n, 92, 160) == 0, spreads, "{why}: the shadow moved to the left");
        assert!(alpha(&d, n, 96, 160) > 0, "{why}: the shadow shows left of the layer");
    }
}

/// An unclipped frame's export takes in no room for a spread it doesn't draw; clipping its content
/// brings the spread, and the room, back.
#[test]
fn an_unclipped_frames_export_leaves_out_the_spread() {
    let size = |clip: bool, spread: f64| {
        let (d, n) = layer(NodeKind::Frame, clip, vec![shadow(0.0, spread)]);
        let p = render_node(&d, n, 1.0).unwrap();
        (p.width(), p.height())
    };
    assert_eq!(size(false, 20.0), size(false, 0.0));
    assert!(size(true, 20.0) > size(true, 0.0), "{:?}", size(true, 20.0));
}
