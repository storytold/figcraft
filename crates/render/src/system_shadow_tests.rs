//! Shadows of a small blur radius on a page drawn as the system draws
//! ([`Document::system_drawing`]): softer than half the radius.

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, Effect, EffectKind, NodeKind, Shadow};

use crate::{Options, View, render_view, render_view_single};

/// The alpha a black shadow of `radius` leaves on the six pixels across the edge of a big white
/// box, from inside to outside of what casts it. `inner`: an inner shadow along its left side (the
/// box is outside then); otherwise a drop shadow past its right side.
fn across_edge(system: bool, radius: f64, inner: bool, fill: f32) -> [f64; 6] {
    let mut d = Document::new("small shadows");
    let page = d.first_page().unwrap();
    if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
        *system_drawing = system;
    }
    // Wide enough that the shadow of one side ends before the other.
    let side = 30.0_f64.max(radius * 5.0);
    let id = d.create(page, NodeKind::Rectangle, "Box", 10.0, 10.0, side, side).unwrap();
    let n = d.get_mut(id).unwrap();
    n.fills = vec![Paint::solid(Color::WHITE)];
    n.fills[0].opacity = fill;
    // Its edge lies ten pixels from the box's.
    let s = Shadow { color: Color::BLACK, offset: (10.0, 0.0), radius, spread: 0.0, ..Shadow::default() };
    let kind = if inner { EffectKind::InnerShadow(s) } else { EffectKind::DropShadow(s) };
    n.effects = vec![Effect { kind, visible: true }];
    let opts = Options { background: Some(Color::WHITE), ..Default::default() };
    let pix = render_view(&d, page, &View { origin: (0.0, 0.0), scale: 1.0, width: side as u32 + 30, height: side as u32 + 20 }, &opts).unwrap();
    let edge = if inner { 20 } else { side as u32 + 20 };
    std::array::from_fn(|i| 1.0 - f64::from(pix.pixel(edge - 3 + i as u32, 10 + side as u32 / 2).unwrap().red()) / 255.0)
}

/// A step averaged three times over a box `width` pixels wide, whose end pixels count in part: the
/// six pixels round it.
fn step(width: f64) -> [f64; 6] {
    let side = (width - 1.0) / 2.0;
    let (whole, part) = (side.floor() as i64, side.fract());
    let mut line: Vec<f64> = (0..400).map(|i| if i < 200 { 1.0 } else { 0.0 }).collect();
    for _ in 0..3 {
        let at = |i: i64| line[i.clamp(0, 399) as usize];
        line =
            (0..400).map(|i| ((-whole..=whole).map(|k| at(i + k)).sum::<f64>() + part * (at(i - whole - 1) + at(i + whole + 1))) / width).collect();
    }
    std::array::from_fn(|i| line[197 + i])
}

/// A shadow is averaged three times each way over one box. The radii, and the width of the box
/// measured on black shadows in the source app's exports at each.
#[test]
fn shadows_are_as_soft_as_the_systems() {
    for (radius, width) in [(1.0, 1.4), (2.0, 1.6), (4.0, 3.05), (10.0, 9.87), (30.0, 26.62)] {
        let want = step(width);
        // An opaque box's shadow is drawn from its outline, a translucent one's from its pixels.
        for fill in [1.0, 0.999] {
            let got = across_edge(true, radius, false, fill);
            let off = got.iter().zip(want).map(|(g, w)| (g - w).abs()).fold(0.0, f64::max);
            assert!(off < 0.02, "radius {radius}, fill {fill}: {got:.2?}, want {want:.2?}");
        }
    }
    // Without a radius the edge is sharp, and on another page a radius of 1 is hardly soft.
    assert_eq!(across_edge(true, 0.0, false, 1.0), [1.0, 1.0, 1.0, 0.0, 0.0, 0.0]);
    let other = across_edge(false, 1.0, false, 1.0);
    assert!(other[1] > 0.99, "{other:?}");
}

/// An inner shadow is cast by a frame round the shape no wider than its radius, so at the shape's
/// edge a soft one is a little fainter than one cast from everything outside.
#[test]
fn an_inner_shadow_is_cast_from_a_narrow_frame() {
    let at_edge = |system| {
        let mut d = Document::new("inner");
        let page = d.first_page().unwrap();
        if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
            *system_drawing = system;
        }
        let id = d.create(page, NodeKind::Rectangle, "Box", 0.0, 0.0, 200.0, 200.0).unwrap();
        let s = Shadow { color: Color::BLACK, offset: (0.0, 0.0), radius: 30.0, spread: 0.0, ..Shadow::default() };
        d.get_mut(id).unwrap().effects = vec![Effect { kind: EffectKind::InnerShadow(s), visible: true }];
        d.get_mut(id).unwrap().fills = vec![Paint::solid(Color::WHITE)];
        let pix = render_view(&d, page, &View { origin: (0.0, 0.0), scale: 1.0, width: 200, height: 200 }, &Options::default()).unwrap();
        255 - pix.pixel(0, 100).unwrap().red()
    };
    let (system, other) = (at_edge(true), at_edge(false));
    assert!(system < other && other - system < 12, "{system} and {other}");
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

/// A child's small shadow that shows past its frame's edge is in the shadow the frame casts, as
/// it is in one cast from the frame's pixels.
#[test]
fn the_tail_of_a_childs_small_shadow_casts_the_frames_shadow_too() {
    let mut d = Document::new("child");
    let page = d.first_page().unwrap();
    if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
        *system_drawing = true;
    }
    let card = d.create(page, NodeKind::Frame, "Card", 10.0, 10.0, 30.0, 30.0).unwrap();
    let child = d.create(card, NodeKind::Rectangle, "Child", 5.0, 5.0, 24.5, 10.0).unwrap();
    let shadow = |x: f64, radius: f64| {
        let s = Shadow { color: Color::BLACK, offset: (x, 0.0), radius, spread: 0.0, ..Shadow::default() };
        vec![Effect { kind: EffectKind::DropShadow(s), visible: true }]
    };
    let n = d.get_mut(card).unwrap();
    (n.fills, n.clip, n.effects) = (vec![Paint::solid(Color::WHITE)], false, shadow(30.0, 0.0));
    let n = d.get_mut(child).unwrap();
    // Counted by its bounds, the child's shadow ends a tenth of a unit inside the card.
    (n.fills, n.effects) = (vec![Paint::solid(Color::WHITE)], shadow(0.0, 0.25));
    let v = |scale: f64| View { origin: (0.0, 0.0), scale, width: (90.0 * scale) as u32, height: (50.0 * scale) as u32 };
    let opts = Options { background: Some(Color::TRANSPARENT), ..Default::default() };
    for scale in [1.0, 0.5, 2.0] {
        let new = render_view_single(&d, page, &v(scale), &opts).unwrap();
        crate::shadow::FROM_PIXELS.with(|f| f.set(true));
        let pixels = render_view_single(&d, page, &v(scale), &opts);
        crate::shadow::FROM_PIXELS.with(|f| f.set(false));
        // Past the card's shadow, which ends at 70, on the child's middle.
        let at = |p: &tiny_skia::Pixmap| p.pixel((70.0 * scale) as u32, (20.0 * scale) as u32).unwrap().alpha();
        let pixels = pixels.unwrap();
        let off = new.data().iter().zip(pixels.data()).map(|(a, b)| a.abs_diff(*b)).max();
        assert!(at(&new) > 0 && off <= Some(2), "scale {scale}: {} {off:?}", at(&new));
    }
}

/// A few pixels of a shadow, which an export can be left with at the edge of its page, are as faint as they
/// are on a large picture.
#[test]
fn a_wide_shadow_is_as_faint_on_few_pixels() {
    let middle = |side: u32| {
        let mut p = crate::Pixmap::new(side, side).unwrap();
        let at = side / 2;
        let px = p.data_mut().as_chunks_mut::<4>().0;
        px[(at * side + at) as usize] = [255; 4];
        crate::fx::part_box_blur(&mut p, 5.4);
        p.pixel(at, at).unwrap().alpha()
    };
    assert_eq!(middle(1), middle(41));
}

/// A shadow blurs in whole levels, to the nearest at each pass, and its colour is cut to whole levels before the
/// blur takes its share: a black one of radius 2 crosses a straight edge in these (as measured on such exports), and
/// a quarter of black is 63.
#[test]
fn a_shadow_crosses_an_edge_in_whole_levels() {
    let across = |color: Color| {
        let mut d = Document::new("levels");
        let page = d.first_page().unwrap();
        if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
            *system_drawing = true;
        }
        let id = d.create(page, NodeKind::Rectangle, "Box", -80.0, 0.0, 60.0, 60.0).unwrap();
        let s = Shadow { color, offset: (50.0, 0.0), radius: 2.0, spread: 0.0, ..Shadow::default() };
        let n = d.get_mut(id).unwrap();
        (n.fills, n.effects) = (vec![Paint::solid(Color::WHITE)], vec![Effect { kind: EffectKind::DropShadow(s), visible: true }]);
        let v = View { origin: (0.0, 0.0), scale: 1.0, width: 60, height: 60 };
        let p = render_view(&d, page, &v, &Options { background: Some(Color::TRANSPARENT), ..Default::default() }).unwrap();
        (26..36).map(|x| p.pixel(x, 30).unwrap().alpha()).collect::<Vec<u8>>()
    };
    assert_eq!(across(Color::BLACK), [255, 253, 236, 175, 80, 19, 2, 0, 0, 0]);
    assert_eq!(across(Color { a: 0.25, ..Color::BLACK }), [63, 63, 58, 43, 20, 5, 0, 0, 0, 0]);
}
