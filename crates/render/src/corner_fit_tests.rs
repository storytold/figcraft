//! A large corner radius beside a small one is drawn whole while the two fit along their side
//! (#3144): a 253 × 37.16 pill with radii 32, 32, 32, 4 keeps its top-left 32, past half its height.

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_geom::{Affine, Point, kurbo};

use crate::draw::{clip_covers, in_box, ring};
use crate::{Options, Pixmap, View, render_view_single};

/// The pill of the report on a white page, and its page.
fn pill() -> (Document, NodeId, NodeId) {
    let mut d = Document::new("pill");
    let page = d.first_page().unwrap();
    let f = d.create(page, NodeKind::Frame, "Pill", 0.0, 0.0, 253.0, 37.16).unwrap();
    let n = d.get_mut(f).unwrap();
    n.fills = vec![Paint::solid(Color::from_hex("FF9993").unwrap())];
    n.corners.radii = [32.0, 32.0, 32.0, 4.0];
    (d, page, f)
}

/// The first column of row `y` whose pixel is mostly the fill (its green well under the white's).
fn first_filled(p: &Pixmap, y: u32) -> Option<u32> {
    (0..p.width()).find(|x| p.data()[((y * p.width() + x) * 4 + 1) as usize] < 0xCC)
}

#[test]
fn the_top_left_corner_keeps_its_radius_in_a_4x_render() {
    let (d, page, _) = pill();
    let v = View { origin: (0.0, 0.0), scale: 4.0, width: 1012, height: 149 };
    let p = render_view_single(&d, page, &v, &Options { background: Some(Color::WHITE), ..Default::default() }).unwrap();
    // On the top row (y = 0.125 units) a 32 circle starts 32 − √(32² − 31.875²) ≈ 29.2 units in,
    // 117 pixels; clamped to half the height (18.58) it started at about 16.4, 66 pixels.
    let top = first_filled(&p, 0).unwrap();
    assert!((110..=122).contains(&top), "top row starts at pixel {top}");
    // The bottom-left 4 is kept as it was: its row starts 4 − √(4² − 3.875²) ≈ 3 units in.
    let bottom = first_filled(&p, 148).unwrap();
    assert!((8..=16).contains(&bottom), "bottom row starts at pixel {bottom}");
    // The right side's 32 + 32 doesn't fit its 37.16: both are scaled to half of it.
    let right_top = (0..p.width()).rev().find(|x| p.data()[((p.width() + x) * 4 + 1) as usize] < 0xCC).unwrap();
    assert!((940..=960).contains(&right_top), "top row on the right ends at pixel {right_top}");
}

#[test]
fn clip_and_hit_tests_follow_the_full_corner() {
    let (d, _, f) = pill();
    let n = d.node(f).unwrap();
    // (7, 7) is outside the 32 arc (35.4 from its centre) but was inside the 18.58 one (16.4 from
    // its centre), as is all of the 1 × 1 pixmap there.
    assert!(!in_box(n, Point::new(7.0, 7.0)));
    assert!(in_box(n, Point::new(12.0, 12.0)));
    assert!(in_box(n, Point::new(3.0, 35.0)), "inside the small bottom-left corner");
    assert!(!in_box(n, Point::new(0.5, 36.8)), "outside it");
    assert!(!clip_covers(n, Affine::translate((-7.0, -7.0)), (1, 1), false));
    assert!(clip_covers(n, Affine::translate((-100.0, -10.0)), (20, 20), false));
}

/// Zoomed out, a shape under a pixel across is splatted by its fill's share of its box: large
/// opposite notches or concave corners, scaled down to meet, keep the share their outline has
/// (they were counted at full size, more cut off than the box holds, and the fill vanished).
#[test]
fn zoomed_out_large_opposite_cuts_keep_their_ink() {
    use std::f64::consts::FRAC_PI_4;
    // Notches 80 → 50 each: half the box is left. Concave 80 → the diagonal's half each.
    let half_diagonal = 100.0 * std::f64::consts::SQRT_2 / 2.0;
    for (style, share) in [
        (figcraft_geom::CornerStyle::Notch, 0.5),
        (figcraft_geom::CornerStyle::Concave, 1.0 - FRAC_PI_4 * 2.0 * half_diagonal * half_diagonal / 10_000.0),
    ] {
        let mut d = Document::new("cuts");
        let page = d.first_page().unwrap();
        let r = d.create(page, NodeKind::Rectangle, "R", 0.0, 0.0, 100.0, 100.0).unwrap();
        let n = d.get_mut(r).unwrap();
        (n.fills, n.corners.radii, n.corners.style) = (vec![Paint::solid(Color::BLACK)], [80.0, 0.0, 80.0, 0.0], style);
        // 0.8 × 0.8 device pixels.
        let v = View { origin: (-200.0, -200.0), scale: 0.008, width: 6, height: 6 };
        let pix = crate::render_view(&d, page, &v, &Options { lod: true, background: Some(Color::WHITE), ..Default::default() }).unwrap();
        let ink: f64 = pix.data().chunks(4).map(|c| f64::from(255 - c[0]) / 255.0).sum();
        assert!((ink - 0.64 * share).abs() < 0.03, "{style:?}: ink {ink}, want {}", 0.64 * share);
    }
}

/// An inside or outside stroke's edges are the drawn corner offset by the weight: the radii are
/// fitted to the shape first, then moved in or out, so the band keeps its width round the corner.
#[test]
fn stroke_edges_offset_the_drawn_corner() {
    // Where each edge's path starts on the top side: its left end plus its top-left radius.
    let start = |p: &kurbo::BezPath| match p.elements().first() {
        Some(kurbo::PathEl::MoveTo(q)) => q.x,
        other => panic!("{other:?}"),
    };
    let rect = |w: f64, h: f64, radii: [f64; 4]| {
        let mut d = Document::new("ring");
        let page = d.first_page().unwrap();
        let r = d.create(page, NodeKind::Rectangle, "R", 0.0, 0.0, w, h).unwrap();
        d.get_mut(r).unwrap().corners.radii = radii;
        d.node(r).unwrap().clone()
    };
    // 100 × 40 with top-left 100 draws 40 (its left side). A 5 outside stroke's outer edge is 45
    // round the same centre, starting at 40 on the top side (offsetting the stored 100 made 50).
    let n = rect(100.0, 40.0, [100.0, 0.0, 0.0, 0.0]);
    assert!((start(&ring(&n, 0.0).unwrap()) - 40.0).abs() < 1e-9);
    assert!((start(&ring(&n, -5.0).unwrap()) - 40.0).abs() < 1e-9, "{}", start(&ring(&n, -5.0).unwrap()));
    // 200 × 40 with 60 over 10 on the left draws 40 · 6/7 and 40 / 7. A 4 inside stroke's inner
    // edge is 4 in with 40 · 6/7 − 4 (fits its 32 tall side): offsetting 60 and 10 and fitting
    // them to 32 made 32 · 56/62.
    let n = rect(200.0, 40.0, [60.0, 0.0, 0.0, 10.0]);
    let drawn = 40.0 * 6.0 / 7.0;
    assert!((start(&ring(&n, 0.0).unwrap()) - drawn).abs() < 1e-9);
    assert!((start(&ring(&n, 4.0).unwrap()) - (4.0 + drawn - 4.0)).abs() < 1e-9, "{}", start(&ring(&n, 4.0).unwrap()));
}

/// A large corner beside a sharp one, the whole of its side: moved in by an inside stroke's weight
/// it no longer fits the box moved in. The stroke keeps its width round the corner (its inner edge
/// 30 from the corner's centre) instead of refitting it to 20 round another centre.
#[test]
fn an_inside_stroke_keeps_its_width_round_a_corner_that_fills_its_side() {
    let mut d = Document::new("inside");
    let page = d.first_page().unwrap();
    let r = d.create(page, NodeKind::Rectangle, "R", 0.0, 0.0, 100.0, 40.0).unwrap();
    let n = d.get_mut(r).unwrap();
    n.corners.radii = [40.0, 0.0, 0.0, 0.0];
    n.strokes = vec![Paint::solid(Color::BLACK)];
    (n.stroke.weight, n.stroke.align) = (10.0, figcraft_doc::StrokeAlign::Inside);
    let v = View { origin: (-10.0, -10.0), scale: 4.0, width: 480, height: 240 };
    let p = render_view_single(&d, page, &v, &Options { background: Some(Color::WHITE), ..Default::default() }).unwrap();
    let dark = |x: f64, y: f64| {
        let (px, py) = (((x + 10.0) * 4.0) as u32, ((y + 10.0) * 4.0) as u32);
        p.data()[((py * p.width() + px) * 4) as usize] < 0x80
    };
    // 31.8 from the corner's centre (40, 40): in the band. A refitted 20 corner round (30, 30)
    // left it in the hole.
    assert!(dark(12.0, 25.0), "in the band round the corner");
    // 20.6 from the centre: in the hole.
    assert!(!dark(35.0, 20.0), "in the hole");
    // The straight sides are the weight: the top band, the hole under it, the right band.
    assert!(dark(70.0, 5.0) && !dark(70.0, 15.0) && dark(95.0, 20.0));
}

#[test]
fn a_stroke_follows_the_full_corner() {
    let (mut d, page, f) = pill();
    let n = d.get_mut(f).unwrap();
    n.fills.clear();
    n.strokes = vec![Paint::solid(Color::from_hex("FF9993").unwrap())];
    n.stroke.weight = 1.0;
    n.stroke.align = figcraft_doc::StrokeAlign::Inside;
    let v = View { origin: (0.0, 0.0), scale: 4.0, width: 1012, height: 149 };
    let p = render_view_single(&d, page, &v, &Options { background: Some(Color::WHITE), ..Default::default() }).unwrap();
    let top = first_filled(&p, 0).unwrap();
    assert!((110..=122).contains(&top), "the stroke's top row starts at pixel {top}");
}
