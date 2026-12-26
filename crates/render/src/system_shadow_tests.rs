//! Shadows of a small blur radius on a page drawn as the system draws
//! ([`Document::system_drawing`]): softer than half the radius.

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, Effect, EffectKind, NodeKind, Shadow};

use crate::{Options, View, render_view};

/// The alpha a black shadow of `radius` leaves on the six pixels across the edge of a big white
/// box, from inside to outside of what casts it. `inner`: an inner shadow along its left side (the
/// box is outside then); otherwise a drop shadow past its right side.
fn across_edge(system: bool, radius: f64, inner: bool, fill: f32) -> [f64; 6] {
    let mut d = Document::new("small shadows");
    let page = d.first_page().unwrap();
    if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
        *system_drawing = system;
    }
    let id = d.create(page, NodeKind::Rectangle, "Box", 10.0, 10.0, 30.0, 30.0).unwrap();
    let n = d.get_mut(id).unwrap();
    n.fills = vec![Paint::solid(Color::WHITE)];
    n.fills[0].opacity = fill;
    // Its edge lies ten pixels from the box's.
    let s = Shadow { color: Color::BLACK, offset: (10.0, 0.0), radius, spread: 0.0, ..Shadow::default() };
    let kind = if inner { EffectKind::InnerShadow(s) } else { EffectKind::DropShadow(s) };
    n.effects = vec![Effect { kind, visible: true }];
    let opts = Options { background: Some(Color::WHITE), ..Default::default() };
    let pix = render_view(&d, page, &View { origin: (0.0, 0.0), scale: 1.0, width: 60, height: 50 }, &opts).unwrap();
    let edge = if inner { 20 } else { 50 };
    std::array::from_fn(|i| 1.0 - f64::from(pix.pixel(edge - 3 + i as u32, 25).unwrap().red()) / 255.0)
}

/// A step blurred by a Gaussian of variance `var`: its mean over each of the six pixels round it.
fn step(var: f64) -> [f64; 6] {
    let density = |x: f64| (-x * x / (2.0 * var)).exp() / (2.0 * std::f64::consts::PI * var).sqrt();
    let below = |x: f64| (0..4000).map(|i| x - (f64::from(i) + 0.5) * 0.005).map(density).sum::<f64>() * 0.005;
    std::array::from_fn(|i| 1.0 - below(i as f64 - 2.5))
}

#[test]
fn small_shadows_are_as_soft_as_the_systems() {
    // Radii, and the deviation of the system's blur at each.
    for (radius, sigma) in [(1.0, 0.83), (2.0, 1.04), (4.0, 1.47)] {
        let want = step(sigma * sigma);
        // An opaque box's shadow is drawn from its outline, a translucent one's from its pixels.
        for (inner, fill) in [(true, 1.0), (false, 1.0), (false, 0.999)] {
            let got = across_edge(true, radius, inner, fill);
            let off = got.iter().zip(want).map(|(g, w)| (g - w).abs()).fold(0.0, f64::max);
            // The layer such a one is cast from ends a little past the radius, and its tail with it.
            let most = if fill < 1.0 { 0.035 } else { 0.02 };
            assert!(off < most, "radius {radius}, inner {inner}, fill {fill}: {got:.2?}, want {want:.2?}");
        }
    }
    // Without a radius the edge is sharp, and on another page a radius of 1 is hardly soft.
    assert_eq!(across_edge(true, 0.0, false, 1.0), [1.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
    let other = across_edge(false, 1.0, false, 1.0);
    assert!(other[1] > 0.99, "{other:?}");
}

/// Past the small radii both pages draw the same shadow.
#[test]
fn larger_shadows_are_the_same_on_every_page() {
    for inner in [false, true] {
        assert_eq!(across_edge(true, 12.0, inner, 1.0), across_edge(false, 12.0, inner, 1.0));
    }
}
