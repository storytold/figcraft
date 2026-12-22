//! A linear gradient's width handle sits square to its axis on screen: the default one's bands run
//! across the shape (they were skewed), and moving an end keeps them so (the fill could vanish
//! when the stale handle ended up on the axis).

use crate::{Color, Gradient, GradientKind};

/// The axis and the width handle's direction in a `w`×`h` box, as screen vectors.
fn axes(g: &Gradient, w: f64, h: f64) -> ((f64, f64), (f64, f64)) {
    let d = |p: (f64, f64)| ((p.0 - g.from.0) * w, (p.1 - g.from.1) * h);
    (d(g.to), d(g.width))
}

fn square(g: &Gradient, w: f64, h: f64) -> bool {
    let (a, k) = axes(g, w, h);
    let dot = a.0 * k.0 + a.1 * k.1;
    let cross = a.0 * k.1 - a.1 * k.0;
    dot.abs() < 1e-9 && cross.abs() > 1e-9
}

#[test]
fn the_default_linear_gradient_runs_top_to_bottom_with_square_bands() {
    let g = Gradient::default_for(GradientKind::Linear, Color::BLACK);
    assert_eq!((g.from, g.to), ((0.5, 0.0), (0.5, 1.0)));
    for (w, h) in [(120.0, 80.0), (80.0, 120.0), (1.0, 1.0)] {
        assert!(square(&g, w, h), "{w}×{h}: {g:?}");
    }
}

#[test]
fn moving_an_end_keeps_the_bands_square_in_the_box() {
    let mut g = Gradient::default_for(GradientKind::Linear, Color::BLACK);
    // Dragging the start to the left edge's middle put the old handle on the axis.
    g.from = (0.0, 0.5);
    g.to = (1.0, 0.5);
    g.square_linear_width(120.0, 80.0);
    assert!(square(&g, 120.0, 80.0), "{g:?}");
    g.to = (1.0, 1.0);
    g.square_linear_width(120.0, 80.0);
    assert!(square(&g, 120.0, 80.0), "a diagonal on a wide box: {g:?}");
    // A degenerate box falls back to the unit box rather than dividing by zero.
    g.square_linear_width(0.0, f64::NAN);
    assert!(g.width.0.is_finite() && g.width.1.is_finite());
}

fn close(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 1e-9
}

#[test]
fn rotate_90_turns_a_linear_gradient_about_the_middle_of_its_axis() {
    // It turned about the start, so the gradient slid out of the box instead of turning in place.
    let mut g = Gradient::default_for(GradientKind::Linear, Color::BLACK);
    g.rotate_90();
    assert!(close(g.from, (1.0, 0.5)) && close(g.to, (0.0, 0.5)), "{g:?}");
    assert!(square(&g, 1.0, 1.0), "{g:?}");
    // An off-centre axis keeps its own midpoint, and four turns bring it back.
    g.from = (0.1, 0.2);
    g.to = (0.5, 0.4);
    g.square_linear_width(1.0, 1.0);
    let start = g.clone();
    g.rotate_90();
    assert!(close(((g.from.0 + g.to.0) / 2.0, (g.from.1 + g.to.1) / 2.0), (0.3, 0.3)), "{g:?}");
    for _ in 0..3 {
        g.rotate_90();
    }
    assert!(close(g.from, start.from) && close(g.to, start.to) && close(g.width, start.width), "{g:?}");
}

#[test]
fn rotate_90_keeps_a_radial_gradient_on_its_centre() {
    let mut g = Gradient::default_for(GradientKind::Radial, Color::BLACK);
    g.from = (0.3, 0.6);
    g.to = (0.3, 0.9);
    g.width = (0.5, 0.6);
    g.rotate_90();
    assert!(close(g.from, (0.3, 0.6)), "{g:?}");
    assert!(close(g.to, (0.0, 0.6)) && close(g.width, (0.3, 0.8)), "{g:?}");
}

/// HSB brightness in whole percent, the way the colour picker shows it.
fn brightness(c: Color) -> i32 {
    (crate::Hsb::from_color(c).b * 100.0).round() as i32
}

#[test]
fn the_default_gradient_from_a_solid_is_opaque_and_shifts_the_brightness_by_40() {
    // Above 50% brightness the end stop is 40 points darker; at or below, 40 points lighter.
    for (hex, start, end) in
        [("FF0000", 100, 60), ("0D99FF", 100, 60), ("33AA55", 67, 27), ("808080", 50, 10), ("000000", 0, 40), ("1A4D7F", 50, 90), ("4D0000", 30, 70)]
    {
        let base = Color::from_hex(hex).unwrap();
        let g = Gradient::default_for(GradientKind::Linear, base);
        let (a, b) = (g.stops[0].color, g.stops[1].color);
        assert_eq!((g.stops[0].position, g.stops[1].position), (0.0, 1.0));
        assert_eq!(a.to_hex(), hex, "{hex}: the start is the colour itself");
        assert_eq!((a.a, b.a), (1.0, 1.0), "{hex}: both stops are opaque");
        assert_eq!((brightness(a), brightness(b)), (start, end), "{hex}: {b:?}");
        let (ha, hb) = (crate::Hsb::from_color(a), crate::Hsb::from_color(b));
        assert!((ha.h - hb.h).abs() < 0.5 && (ha.s - hb.s).abs() < 0.01, "{hex}: same hue and saturation, {ha:?} {hb:?}");
    }
}

#[test]
fn the_default_gradient_ignores_the_solids_opacity_and_bad_input() {
    let g = Gradient::default_for(GradientKind::Radial, Color::new(1.0, 1.0, 1.0, 0.3));
    assert_eq!((g.stops[0].color.a, g.stops[1].color.a), (1.0, 1.0));
    assert_eq!(g.stops[1].color.to_hex(), "999999");
    let g = Gradient::default_for(GradientKind::Linear, Color { r: f32::NAN, g: 2.0, b: -1.0, a: f32::NAN });
    for s in &g.stops {
        let c = s.color;
        assert!([c.r, c.g, c.b, c.a].iter().all(|v| (0.0..=1.0).contains(v)), "{c:?}");
    }
}
