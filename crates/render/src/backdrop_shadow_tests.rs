//! A drop shadow under a layer with a background blur (#255): the shadow is cast by what the layer
//! paints (a translucent fill casts a faint one), not by the blurred backdrop drawn through its
//! shape, and the blur reads what lies under the layer with its own shadow there, so a shadow
//! that shows behind transparent areas is seen, blurred, through the layer.

use figcraft_color::{BlendMode, Color, Paint};
use figcraft_doc::{Blur, Document, Effect, EffectKind, NodeId, NodeKind, Shadow};

use super::*;

/// A white 240 × 200 frame with blue and green stripes and, on top, a pane at (60, 40) 120 × 80
/// filled 20% black, with a hard black drop shadow 40 down (below it and under its lower half)
/// and, when `blur`, a background blur.
fn scene(show_behind: bool, blur: bool) -> (Document, NodeId) {
    let mut d = Document::new("shadow behind blur");
    let p = d.first_page().unwrap();
    let f = d.create(p, NodeKind::Frame, "Frame", 0.0, 0.0, 240.0, 200.0).unwrap();
    d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::from_hex("FFFFFF").unwrap())];
    for (i, x) in [20.0, 80.0, 140.0, 200.0].into_iter().enumerate() {
        let s = d.create(f, NodeKind::Rectangle, "Stripe", x, 0.0, 20.0, 200.0).unwrap();
        d.get_mut(s).unwrap().fills = vec![Paint::solid(Color::from_hex(if i % 2 == 0 { "2040E0" } else { "20C060" }).unwrap())];
    }
    let pane = d.create(f, NodeKind::Rectangle, "Pane", 60.0, 40.0, 120.0, 80.0).unwrap();
    let n = d.get_mut(pane).unwrap();
    n.fills = vec![Paint::solid(Color::new(0.0, 0.0, 0.0, 0.2))];
    let shadow = Shadow { color: Color::new(0.0, 0.0, 0.0, 1.0), offset: (0.0, 40.0), radius: 0.0, show_behind, ..Shadow::default() };
    n.effects = vec![Effect { kind: EffectKind::DropShadow(shadow), visible: true }];
    if blur {
        n.effects.push(Effect { kind: EffectKind::BackgroundBlur(Blur::uniform(8.0)), visible: true });
    }
    (d, f)
}

fn px(p: &Pixmap, x: u32, y: u32) -> [u8; 4] {
    let i = ((y * p.width() + x) * 4) as usize;
    [p.data()[i], p.data()[i + 1], p.data()[i + 2], p.data()[i + 3]]
}

/// The largest channel difference between `a` and `b` over the shadow below the pane
/// (60..180 × 122..160).
fn max_diff_below_pane(a: &Pixmap, b: &Pixmap) -> u8 {
    let mut worst = 0;
    for y in 122..160 {
        for x in 60..180 {
            worst = worst.max(px(a, x, y).iter().zip(px(b, x, y)).map(|(c, d)| c.abs_diff(d)).max().unwrap());
        }
    }
    worst
}

#[test]
fn a_background_blur_doesnt_change_the_shadow_its_layer_casts() {
    for show_behind in [false, true] {
        let (with_blur, f) = scene(show_behind, true);
        let (without, _) = scene(show_behind, false);
        let got = render_node(&with_blur, f, 1.0).unwrap();
        let want = render_node(&without, f, 1.0).unwrap();
        let diff = max_diff_below_pane(&got, &want);
        assert!(diff <= 2, "show behind {show_behind}: the shadow below the pane differs by {diff}");
        // A 20% fill casts a faint shadow: the white between the stripes stays light.
        let light = px(&got, 120, 140);
        assert!(light[0] > 180, "show behind {show_behind}: {light:?}");
    }
}

#[test]
fn a_shadow_showing_behind_is_seen_through_the_background_blur() {
    let (d, f) = scene(true, true);
    let got = render_node(&d, f, 1.0).unwrap();
    // Between the stripes, the pane's top (no shadow under it) and its lower half (its own shadow
    // under it, from y = 80).
    let (top, low) = (px(&got, 120, 50), px(&got, 120, 110));
    assert!(top[0] > low[0] + 20, "the shadow under the pane doesn't show through: top {top:?}, lower half {low:?}");
    // Hidden behind the layer, it doesn't.
    let (d, f) = scene(false, true);
    let got = render_node(&d, f, 1.0).unwrap();
    let (top, low) = (px(&got, 120, 50), px(&got, 120, 110));
    assert!(top[0].abs_diff(low[0]) <= 2, "a hidden shadow shows: top {top:?}, lower half {low:?}");
}

/// The system blurs what is under a layer before the layer's shadow: along the pane's lower edge
/// the blur shows no trace of the shadow just past it, and the shadow there is all it was.
#[test]
fn the_system_blurs_the_backdrop_before_it_draws_the_shadow() {
    let draw = |system: bool, blur: bool, shadow: bool, faded: bool| {
        let (mut d, f) = scene(false, blur);
        let page = d.first_page().unwrap();
        if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
            *system_drawing = system;
        }
        let pane = *d.node(f).unwrap().children.last().unwrap();
        if !shadow {
            d.get_mut(pane).unwrap().effects.remove(0);
        }
        // One whose fill blends with the blur under it, together at part of their strength.
        if faded {
            let n = d.get_mut(pane).unwrap();
            (n.opacity, n.blend, n.fills[0].blend) = (0.7, BlendMode::PassThrough, BlendMode::Multiply);
        }
        render_node(&d, f, 1.0).unwrap()
    };
    for faded in [false, true] {
        let trace = |system| px(&draw(system, true, false, faded), 120, 118)[0].abs_diff(px(&draw(system, true, true, faded), 120, 118)[0]);
        assert!(trace(false) > 4, "faded {faded}: elsewhere the blur takes the shadow in");
        assert_eq!(trace(true), 0, "faded {faded}");
        assert!(max_diff_below_pane(&draw(true, true, true, faded), &draw(true, false, true, faded)) <= 2, "faded {faded}");
    }
}

/// Between that blur and the content: a shadow that shows behind a faded pane whose fill blends
/// with the blur darkens it as much as one drawn on the canvas under it, no more past its edge.
#[test]
fn the_system_draws_a_shadow_behind_a_faded_pane_over_its_blur() {
    let draw = |shadow: bool, blur: bool, fill: f32| {
        let (mut d, f) = scene(true, blur);
        let page = d.first_page().unwrap();
        if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
            *system_drawing = true;
        }
        let pane = *d.node(f).unwrap().children.last().unwrap();
        let n = d.get_mut(pane).unwrap();
        n.fills = vec![Paint { blend: BlendMode::Multiply, opacity: fill, ..Paint::solid(Color::WHITE) }];
        (n.opacity, n.blend) = (0.7, BlendMode::PassThrough);
        if !shadow {
            n.effects.remove(0);
        }
        render_node(&d, f, 1.0).unwrap()
    };
    // Black as strong as the fill that casts it: over the blur in the pane's lower half, at the
    // pane's 70%, and as without the blur below it.
    for fill in [1.0, 0.8] {
        let (with, without) = (draw(true, true, fill), draw(false, true, fill));
        let at = |p: &Pixmap, y| f64::from(px(p, 120, y)[0]);
        assert!((at(&with, 50) - at(&without, 50)).abs() <= 1.0, "fill {fill}: no shadow there");
        let (shown, want) = (at(&with, 100), at(&without, 100) - 0.7 * f64::from(fill) * at(&draw(false, true, 0.0), 100));
        assert!((shown - want).abs() < 8.0, "fill {fill}: {shown} in the shadow, not {want}");
        assert!(max_diff_below_pane(&with, &draw(true, false, fill)) <= 2, "fill {fill}");
    }
}

/// What is kept of the blur for a shadow behind the layer counts for the layers' budget; past it
/// the shadow goes onto the canvas alone, and nothing else is left out.
#[test]
fn a_blur_kept_for_a_shadow_behind_it_counts_for_the_budget() {
    let draw = |show_behind: bool, limit: u64| {
        let (mut d, f) = scene(show_behind, true);
        let page = d.first_page().unwrap();
        if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
            *system_drawing = true;
        }
        let pane = *d.node(f).unwrap().children.last().unwrap();
        let n = d.get_mut(pane).unwrap();
        (n.opacity, n.blend, n.fills[0].blend) = (0.7, BlendMode::PassThrough, BlendMode::Multiply);
        crate::layer_budget::within(limit, || render_node(&d, f, 1.0).unwrap())
    };
    let (hidden, least) = draw(false, crate::layer_budget::BUDGET);
    let (behind, most) = draw(true, crate::layer_budget::BUDGET);
    // Two pixmaps as large as the pane at least.
    assert!(most >= least + 2 * 120 * 80 * 4, "{least} without, {most} with");
    let (tight, held) = draw(true, least);
    assert!(held <= least && px(&tight, 120, 50) == px(&hidden, 120, 50), "the pane is drawn");
    assert!(max_diff_below_pane(&tight, &behind) <= 2, "and its shadow below it");
}
