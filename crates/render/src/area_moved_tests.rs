//! A dragged glass pane drawn where it started but reading what lies under it where it is now
//! (`render_area_moved`, the canvas's drag sprite) looks as the pane rendered there does.

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, Effect, EffectKind, Glass, NodeId, NodeKind};
use figcraft_geom::{Affine, Rect};

use crate::{render_area_moved, render_area_over};

/// Stripes under a 200 × 120 glass pane at (100, 60): (document, page layers, pane).
fn pane_over_stripes() -> (Document, Vec<NodeId>, NodeId) {
    let mut d = Document::new("glass");
    let p = d.first_page().unwrap();
    let colours = ["E03030", "2040E0", "20C060", "F0C830"].map(|h| Color::from_hex(h).unwrap());
    for i in 0..16u32 {
        let s = d.create(p, NodeKind::Rectangle, "Stripe", f64::from(i) * 25.0, 0.0, 25.0, 300.0).unwrap();
        d.get_mut(s).unwrap().fills = vec![Paint::solid(colours[i as usize % 4])];
    }
    let pane = d.create(p, NodeKind::Rectangle, "Glass", 0.0, 0.0, 200.0, 120.0).unwrap();
    let n = d.get_mut(pane).unwrap();
    n.transform = Affine::translate((100.0, 60.0));
    n.corners.radii = [20.0; 4];
    n.fills = vec![Paint::solid(Color { a: 0.1, ..Color::WHITE })];
    n.effects = vec![Effect { kind: EffectKind::Glass(Glass::default()), visible: true }];
    let layers = d.node(p).unwrap().children.clone();
    (d, layers, pane)
}

#[test]
fn a_pane_moved_back_shows_what_lies_under_it_where_it_is() {
    let (d, layers, pane) = pane_over_stripes();
    let at = Rect::new(100.0, 60.0, 300.0, 180.0);
    // Half a stripe: the stripes under the pane change colour.
    let by = (12.5, 5.0);
    let mut moved = d.clone();
    moved.get_mut(pane).unwrap().transform = Affine::translate((100.0 + by.0, 60.0 + by.1));
    let there = render_area_over(&moved, &[pane], &layers, Rect::new(at.x0 + by.0, at.y0 + by.1, at.x1 + by.0, at.y1 + by.1), 2.0).unwrap();
    let sprite = render_area_moved(&d, &[pane], &layers, at, 2.0, by).unwrap();
    let here = render_area_over(&d, &[pane], &layers, at, 2.0).unwrap();
    assert_eq!((sprite.width(), sprite.height()), (there.width(), there.height()));
    let differ = |a: &tiny_skia::Pixmap, b: &tiny_skia::Pixmap| a.data().iter().zip(b.data()).filter(|(x, y)| x.abs_diff(**y) > 2).count();
    assert!(differ(&here, &there) > 1000, "the backdrop where it is differs from where it started");
    assert_eq!(differ(&sprite, &there), 0, "drawn where it started, it shows the pane as it looks where it is");
}
