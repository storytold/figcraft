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
            assert!(off < 0.02, "radius {radius}, inner {inner}, fill {fill}: {got:.2?}, want {want:.2?}");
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
    // From 16 on, one cast from an outline is drawn at half its size.
    for radius in [12.0, 16.0, 40.0] {
        for (inner, fill) in [(true, 1.0), (false, 1.0), (false, 0.999)] {
            assert_eq!(
                across_edge(true, radius, inner, fill),
                across_edge(false, radius, inner, fill),
                "radius {radius}, inner {inner}, fill {fill}"
            );
        }
    }
}

/// A shadow softer than its radius shows further out than one that isn't: a shape just past the
/// edge of what is drawn still casts it there, and one cast from a layer's pixels isn't cut.
#[test]
fn the_tail_of_a_small_shadow_is_not_cut() {
    let mut d = Document::new("tail");
    let page = d.first_page().unwrap();
    if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
        *system_drawing = true;
    }
    let kind = EffectKind::DropShadow(Shadow { color: Color::BLACK, offset: (0.0, 0.0), radius: 0.25, spread: 0.0, ..Shadow::default() });
    let group = d.create(page, NodeKind::Group, "Group", 10.0, 10.0, 30.0, 30.0).unwrap();
    let id = d.create(group, NodeKind::Rectangle, "Box", 0.0, 0.0, 30.0, 30.0).unwrap();
    d.get_mut(id).unwrap().fills = vec![Paint::solid(Color::WHITE)];
    let alpha = |d: &Document, x: f64| {
        let v = View { origin: (x, 20.0), scale: 1.0, width: 1, height: 1 };
        render_view(d, page, &v, &Options { background: Some(Color::TRANSPARENT), ..Default::default() }).unwrap().pixel(0, 0).unwrap().alpha()
    };
    for on in [id, group] {
        d.get_mut(on).unwrap().effects = vec![Effect { kind: kind.clone(), visible: true }];
        let whole = View { origin: (0.0, 0.0), scale: 1.0, width: 50, height: 50 };
        let all = render_view(&d, page, &whole, &Options { background: Some(Color::TRANSPARENT), ..Default::default() }).unwrap();
        // The pixels right of the box's right side, at 40.
        let tail: Vec<u8> = (40..43).map(|x| all.pixel(x, 20).unwrap().alpha()).collect();
        assert!(tail[1] >= 5, "{tail:?}");
        for (x, a) in (40..43).zip(&tail) {
            assert_eq!(alpha(&d, f64::from(x)), *a, "drawn by itself, {x} pixels in");
        }
        d.get_mut(on).unwrap().effects.clear();
    }
}
