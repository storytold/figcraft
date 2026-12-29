//! A dragged glass pane drawn where it started but reading what lies under it where it is now
//! (`render_area_moved`, the canvas's drag sprite) looks as the pane rendered there does.

use figcraft_geom::{Affine, Rect};

use crate::glass_bench_tests::scene;
use crate::{render_area_moved, render_area_over};

#[test]
fn a_pane_moved_back_shows_what_lies_under_it_where_it_is() {
    // A 600 × 360 glass pane at (300, 220) over 50-wide stripes.
    let (d, p, pane, _) = scene();
    let layers = d.node(p).unwrap().children.clone();
    let at = Rect::new(300.0, 220.0, 900.0, 580.0);
    // Half a stripe: the stripes under the pane change colour.
    let by = (25.0, 5.0);
    let mut moved = d.clone();
    moved.get_mut(pane).unwrap().transform = Affine::translate((300.0 + by.0, 220.0 + by.1));
    let there = render_area_over(&moved, &[pane], &layers, Rect::new(at.x0 + by.0, at.y0 + by.1, at.x1 + by.0, at.y1 + by.1), 1.0).unwrap();
    let sprite = render_area_moved(&d, &[pane], &layers, at, 1.0, by).unwrap();
    let here = render_area_over(&d, &[pane], &layers, at, 1.0).unwrap();
    assert_eq!((sprite.width(), sprite.height()), (there.width(), there.height()));
    let differ = |a: &tiny_skia::Pixmap, b: &tiny_skia::Pixmap| a.data().iter().zip(b.data()).filter(|(x, y)| x.abs_diff(**y) > 2).count();
    assert!(differ(&here, &there) > 1000, "the backdrop where it is differs from where it started");
    assert_eq!(differ(&sprite, &there), 0, "drawn where it started, it shows the pane as it looks where it is");
}

#[test]
fn a_layer_dragged_with_the_pane_shows_through_it() {
    // The white card under the pane, selected and dragged with it: the first of the layers drawn.
    let (d, p, pane, card) = scene();
    let layers = d.node(p).unwrap().children.clone();
    let at = Rect::new(300.0, 220.0, 900.0, 580.0);
    let by = (25.0, 5.0);
    let mut moved = d.clone();
    for (id, x, y) in [(card, 420.0, 300.0), (pane, 300.0, 220.0)] {
        moved.get_mut(id).unwrap().transform = Affine::translate((x + by.0, y + by.1));
    }
    let shifted = Rect::new(at.x0 + by.0, at.y0 + by.1, at.x1 + by.0, at.y1 + by.1);
    let there = render_area_over(&moved, &[card, pane], &layers, shifted, 1.0).unwrap();
    let sprite = render_area_moved(&d, &[card, pane], &layers, at, 1.0, by).unwrap();
    let pane_only = render_area_moved(&d, &[pane], &layers, at, 1.0, by).unwrap();
    let differ = |a: &tiny_skia::Pixmap, b: &tiny_skia::Pixmap| a.data().iter().zip(b.data()).filter(|(x, y)| x.abs_diff(**y) > 2).count();
    assert!(differ(&sprite, &pane_only) > 1000, "the card moving with the pane changes what it shows");
    assert_eq!(differ(&sprite, &there), 0, "and the pane shows it as it does where both are");
}
