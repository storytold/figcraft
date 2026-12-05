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
