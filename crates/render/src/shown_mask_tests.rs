//! A shown mask (#3061) draws as a layer under what it masks, and still masks it.

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, NodeId, NodeKind};
use tiny_skia::Pixmap;

use crate::{Options, View, render_view};

fn px(p: &Pixmap, x: u32, y: u32) -> [u8; 4] {
    let c = p.pixel(x, y).unwrap().demultiply();
    [c.red(), c.green(), c.blue(), c.alpha()]
}

/// A red mask over the left half of a group, masking a blue rectangle over its right three quarters.
fn scene() -> (Document, NodeId, NodeId, NodeId) {
    let mut d = Document::new("shown mask");
    let p = d.first_page().unwrap();
    let g = d.create(p, NodeKind::Group, "G", 0.0, 0.0, 100.0, 100.0).unwrap();
    let m = d.create(g, NodeKind::Rectangle, "Mask", 0.0, 0.0, 50.0, 100.0).unwrap();
    let n = d.get_mut(m).unwrap();
    n.fills = vec![Paint::solid(Color::from_hex("FF0000").unwrap())];
    n.is_mask = true;
    let r = d.create(g, NodeKind::Rectangle, "Content", 25.0, 0.0, 75.0, 100.0).unwrap();
    d.get_mut(r).unwrap().fills = vec![Paint::solid(Color::from_hex("0000FF").unwrap())];
    (d, p, g, m)
}

#[test]
fn a_shown_mask_draws_under_what_it_masks() {
    let (mut d, p, g, m) = scene();
    let view = View { origin: (0.0, 0.0), scale: 1.0, width: 120, height: 100 };
    let hidden = render_view(&d, p, &view, &Options::default()).unwrap();
    let hidden_bounds = d.world_render_bounds(g).unwrap();
    d.get_mut(m).unwrap().show_mask = true;
    let shown = render_view(&d, p, &view, &Options::default()).unwrap();
    let background = px(&hidden, 110, 50);
    // Where only the mask is: nothing before, the mask's red now.
    assert_eq!(px(&hidden, 10, 50), background);
    let red = px(&shown, 10, 50);
    assert!(red[0] > 200 && red[2] < 50, "{red:?}");
    // Where both are, the content covers the mask; past the mask, the content is still masked.
    assert_eq!(px(&shown, 40, 50), px(&hidden, 40, 50));
    assert_eq!(px(&shown, 80, 50), background);
    // The group's drawn area takes in the whole mask now.
    assert!(d.world_render_bounds(g).unwrap().x0 < hidden_bounds.x0);
}

#[test]
fn a_shown_mask_still_draws_when_zoomed_far_out() {
    let (mut d, p, _, m) = scene();
    // The mask covers under a device pixel: the canvas preview splats it.
    let view = View { origin: (0.0, 0.0), scale: 0.01, width: 4, height: 4 };
    let lod = Options { lod: true, ..Default::default() };
    let hidden = render_view(&d, p, &view, &lod).unwrap();
    d.get_mut(m).unwrap().show_mask = true;
    let shown = render_view(&d, p, &view, &lod).unwrap();
    assert!(px(&shown, 0, 0)[0] > px(&hidden, 0, 0)[0], "{:?} vs {:?}", px(&shown, 0, 0), px(&hidden, 0, 0));
}

/// A page holding `levels` groups each masked by a shown group mask that holds the next group, a
/// square at the bottom; and the outermost group.
fn nested_shown_masks(levels: usize) -> (Document, NodeId, NodeId) {
    let mut d = Document::new("nested shown masks");
    let p = d.first_page().unwrap();
    let top = d.create(p, NodeKind::Group, "G", 0.0, 0.0, 10.0, 10.0).unwrap();
    let mut g = top;
    for _ in 0..levels {
        let m = d.create(g, NodeKind::Group, "Mask", 0.0, 0.0, 10.0, 10.0).unwrap();
        let n = d.get_mut(m).unwrap();
        (n.is_mask, n.show_mask) = (true, true);
        let r = d.create(g, NodeKind::Rectangle, "Content", 0.0, 0.0, 10.0, 10.0).unwrap();
        d.get_mut(r).unwrap().fills = vec![Paint::solid(Color::BLACK)];
        g = d.create(m, NodeKind::Group, "G", 0.0, 0.0, 10.0, 10.0).unwrap();
    }
    let r = d.create(g, NodeKind::Rectangle, "Leaf", 0.0, 0.0, 10.0, 10.0).unwrap();
    d.get_mut(r).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    (d, p, top)
}

#[test]
fn nested_shown_masks_draw_once_per_level() {
    // Inside a mask's own drawing a shown mask only masks: drawn twice at each level, 40 levels
    // would take 2^40 draws.
    let (d, p, _) = nested_shown_masks(40);
    let view = View { origin: (0.0, 0.0), scale: 1.0, width: 16, height: 16 };
    let pix = render_view(&d, p, &view, &Options::default()).unwrap();
    assert_eq!(px(&pix, 5, 5), [0, 0, 0, 255]);
}

#[test]
fn a_shown_mask_inside_a_mask_also_masks_for_it() {
    // The scene's group made the mask of an outer group over a green rectangle: the outer mask is
    // what that group draws, the shown red mask included.
    let (mut d, p, g, m) = scene();
    d.get_mut(m).unwrap().show_mask = true;
    let view = View { origin: (0.0, 0.0), scale: 1.0, width: 120, height: 100 };
    let alone = render_view(&d, p, &view, &Options::default()).unwrap();
    let outer = d.create(p, NodeKind::Group, "Outer", 0.0, 0.0, 100.0, 100.0).unwrap();
    d.reparent(g, outer, Some(0)).unwrap();
    d.get_mut(g).unwrap().is_mask = true;
    let green = d.create(outer, NodeKind::Rectangle, "Green", 0.0, 0.0, 100.0, 100.0).unwrap();
    d.get_mut(green).unwrap().fills = vec![Paint::solid(Color::from_hex("00FF00").unwrap())];
    let masked = render_view(&d, p, &view, &Options::default()).unwrap();
    // Green shows where the shown mask draws, and where the content it masks does; not past them.
    assert_eq!(px(&masked, 10, 50), [0, 255, 0, 255]);
    assert_eq!(px(&masked, 40, 50), [0, 255, 0, 255]);
    assert_eq!(px(&masked, 80, 50), px(&alone, 80, 50));
    // Shown too, the outer mask draws as it did alone under the green.
    d.get_mut(g).unwrap().show_mask = true;
    d.get_mut(green).unwrap().opacity = 0.0;
    let shown = render_view(&d, p, &view, &Options::default()).unwrap();
    for x in [10, 40, 80] {
        assert_eq!(px(&shown, x, 50), px(&alone, x, 50), "x = {x}");
    }
}
