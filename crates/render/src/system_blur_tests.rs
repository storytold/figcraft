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

/// The blur is a true Gaussian of half the radius, to a level either way, drawn at half its size
/// where it is wide. Three averages, as elsewhere, are further off.
#[test]
fn a_blur_the_system_draws_is_a_gaussian() {
    let across = |system: bool, radius: f64| {
        let (mut d, f) = scene(system, Color::BLACK, 0.0);
        let page = d.page_of(f).unwrap();
        let find = |d: &Document, name: &str| d.ids().find(|i| d.node(*i).is_some_and(|n| n.name == name)).unwrap();
        // Black from the middle on, on white, all of it under the pane.
        let (under, pane) = (find(&d, "Under"), find(&d, "Pane"));
        for id in [f, pane] {
            let n = d.get_mut(id).unwrap();
            (n.width, n.height) = (400.0, 400.0);
        }
        let n = d.get_mut(under).unwrap();
        (n.width, n.height) = (400.0, 400.0);
        n.transform = Affine::translate((200.0, 0.0));
        d.get_mut(pane).unwrap().effects = vec![Effect { kind: EffectKind::BackgroundBlur(Blur::uniform(radius)), visible: true }];
        let opts = Options { background: Some(Color::WHITE), lod: false, ..Options::default() };
        let p = render_view(&d, page, &View { origin: (0.0, 0.0), scale: 1.0, width: 400, height: 400 }, &opts).unwrap();
        (0..400).map(|x| f64::from(p.pixel(x, 200).unwrap().red())).collect::<Vec<_>>()
    };
    let furthest = |system: bool, radius: f64| {
        let sigma = radius / 2.0;
        let weights: Vec<f64> = (-400..=400).map(|i| (-0.5 * (f64::from(i) / sigma).powi(2)).exp()).collect();
        let sum: f64 = weights.iter().sum();
        let want = |x: i32| 255.0 * (-400..=400).zip(&weights).filter(|(i, _)| x + i < 200).map(|(_, w)| w / sum).sum::<f64>();
        across(system, radius).iter().zip(0..).map(|(got, x)| (got - want(x)).abs()).fold(0.0, f64::max)
    };
    for radius in [8.0, 24.0, 60.0] {
        let (system, other) = (furthest(true, radius), furthest(false, radius));
        assert!(system < 1.6 && system < other, "radius {radius}: {system:.2}, elsewhere {other:.2}");
    }
}

/// The widest blur there is, on a few pixels: it neither overflows nor works through all the pixels its
/// larger ones would take up.
#[test]
fn the_widest_blur_is_quick_and_keeps_the_colour() {
    let mut p = Pixmap::new(48, 32).unwrap();
    p.fill(tiny_skia::Color::from_rgba8(200, 100, 50, 255));
    for (sigma, origin) in [(crate::fx::MAX_SIGMA, (0.0, 0.0)), (crate::fx::MAX_SIGMA, (-7.0, 13.0)), (9.5, (0.0, 0.0)), (9.5, (-7.0, 13.0))] {
        let mut b = p.clone();
        crate::fx::system_blur(&mut b, sigma, origin, 4);
        // Nothing lies past the pixels, so it fades, at the widest to nothing; the colour stays.
        let shown: Vec<_> = b.pixels().iter().filter(|px| px.alpha() > 40).collect();
        assert_eq!(shown.is_empty(), sigma > 10.0, "{sigma}");
        for px in shown {
            let share = f32::from(px.red()) / f32::from(px.alpha());
            assert!((share - 200.0 / 255.0).abs() < 0.03, "{px:?}");
        }
    }
}

/// A blur that runs past what an export keeps of the page goes on from the edge of that.
#[test]
fn a_blur_past_the_page_an_export_keeps_doesnt_fade_at_its_edge() {
    let (d, f) = scene(true, Color::new(0.0, 0.0, 0.0, 1.0), 0.0);
    let pane = d.node(f).unwrap().children[1];
    let view = View { origin: (0.0, 0.0), scale: 1.0, width: 100, height: 60 };
    let p = backdrop::effects_beneath(&d, &[f], pane, &view, Some(figcraft_geom::Rect::new(0.0, 0.0, 50.0, 60.0))).unwrap();
    assert!(alpha(&p, 48, 30) > 250, "{}", alpha(&p, 48, 30));
}
