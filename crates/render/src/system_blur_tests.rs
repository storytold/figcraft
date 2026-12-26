//! A background blur on a page the system's own graphics draw ([`Document::system_drawing`]): it
//! takes in only what lies inside its layer's box, and goes in the place of the sharp pixels.

use figcraft_color::{Color, Paint};
use figcraft_doc::{Blur, Document, Effect, EffectKind, NodeId, NodeKind};

use super::*;

/// A 100 × 60 frame with `under` over its left half and, on top, a pane at (`x`, 0) 100 − `x` wide
/// with a background blur and no paint.
fn scene(system: bool, under: Color, x: f64) -> (Document, NodeId) {
    let mut d = Document::new("blur");
    let page = d.first_page().unwrap();
    if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
        *system_drawing = system;
    }
    let f = d.create(page, NodeKind::Frame, "Frame", 0.0, 0.0, 100.0, 60.0).unwrap();
    d.get_mut(f).unwrap().fills = vec![];
    let r = d.create(f, NodeKind::Rectangle, "Under", 0.0, 0.0, if x > 0.0 { x } else { 100.0 }, 60.0).unwrap();
    d.get_mut(r).unwrap().fills = vec![Paint::solid(under)];
    let pane = d.create(f, NodeKind::Rectangle, "Pane", x, 0.0, 100.0 - x, 60.0).unwrap();
    let n = d.get_mut(pane).unwrap();
    n.fills = vec![];
    n.effects = vec![Effect { kind: EffectKind::BackgroundBlur(Blur::uniform(16.0)), visible: true }];
    (d, f)
}

fn alpha(p: &Pixmap, x: u32, y: u32) -> u8 {
    p.pixel(x, y).unwrap().alpha()
}

#[test]
fn a_blur_over_a_translucent_layer_takes_its_place() {
    let half = Color::new(0.0, 0.0, 0.0, 0.5);
    let (d, f) = scene(true, half, 0.0);
    let p = render_node(&d, f, 1.0).unwrap();
    // As much of one colour all over, up to the edges: blurred, it is the same.
    for (x, y) in [(0, 0), (99, 59), (3, 30), (50, 30), (50, 1)] {
        assert!(alpha(&p, x, y).abs_diff(128) <= 1, "({x}, {y}): {}", alpha(&p, x, y));
    }
    // Any other page draws the blurred copy over the sharp pixels.
    let (d, f) = scene(false, half, 0.0);
    assert!(alpha(&render_node(&d, f, 1.0).unwrap(), 50, 30) > 180);
}

#[test]
fn a_blur_takes_in_nothing_from_beside_its_layer() {
    let black = Color::new(0.0, 0.0, 0.0, 1.0);
    let (d, f) = scene(true, black, 50.0);
    let p = render_node(&d, f, 1.0).unwrap();
    assert_eq!((alpha(&p, 49, 30), alpha(&p, 50, 30), alpha(&p, 55, 30)), (255, 0, 0));
    let (d, f) = scene(false, black, 50.0);
    assert!(alpha(&render_node(&d, f, 1.0).unwrap(), 51, 30) > 60, "elsewhere it does");
}

#[test]
fn a_blur_at_the_edge_of_the_canvas_doesnt_fade_there() {
    let (d, f) = scene(true, Color::new(0.0, 0.0, 0.0, 0.5), 0.0);
    let page = d.page_of(f).unwrap();
    let white = Options { background: Some(Color::new(1.0, 1.0, 1.0, 1.0)), ..Options::default() };
    // The view starts and ends inside the layer.
    let view = View { origin: (20.0, 10.0), scale: 1.0, width: 60, height: 40 };
    let p = render_view(&d, page, &view, &white).unwrap();
    for (x, y) in [(0, 0), (59, 39), (30, 20)] {
        let c = p.pixel(x, y).unwrap();
        assert!(c.alpha() == 255 && c.red().abs_diff(127) <= 2, "({x}, {y}): {c:?}");
    }
}
