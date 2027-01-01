//! Edges and curves in exports of a page drawn as the system draws ([`Document::system_drawing`]).

use figcraft_color::{BlendMode, Color, Paint};
use figcraft_doc::{Document, NodeKind};

use crate::{Options, View, render_view};

/// The coverage of a black layer of `kind`, 16 × 16 at (x, 4), at each pixel of a 32 × 24 render.
fn coverage(kind: NodeKind, x: f64, blend: BlendMode, system: bool, lod: bool) -> Vec<f64> {
    let mut d = Document::new("edges");
    let page = d.first_page().unwrap();
    if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
        *system_drawing = system;
    }
    let id = d.create(page, kind, "L", x, 4.0, 16.0, 16.0).unwrap();
    d.get_mut(id).unwrap().fills = vec![Paint { blend, ..Paint::solid(Color::BLACK) }];
    let opts = Options { background: Some(Color::TRANSPARENT), lod, ..Default::default() };
    let pix = render_view(&d, page, &View { origin: (0.0, 0.0), scale: 1.0, width: 32, height: 24 }, &opts).unwrap();
    pix.pixels().iter().map(|p| f64::from(p.alpha()) / 255.0).collect()
}

/// The share of a pixel a side covers shows, whichever way the paint blends; in a quick preview and
/// on other pages, a quarter or a half of it does.
#[test]
fn a_side_within_a_pixel_covers_its_share() {
    let side = |part: f64, blend, system, lod| coverage(NodeKind::Rectangle, 5.0 - part, blend, system, lod)[12 * 32 + 4];
    for blend in [BlendMode::Normal, BlendMode::PlusLighter] {
        for part in [0.1, 0.3, 0.45, 0.6, 0.85] {
            let got = side(part, blend, true, false);
            assert!((got - part).abs() < 0.045, "{blend:?}, {part}: {got}");
            assert_eq!(side(part, blend, true, true), side(part, blend, false, true), "{blend:?}, {part}: the preview");
        }
    }
}

/// A curve is drawn as straight pieces from point to point of it, so a circle covers a little less
/// than a true one: 16 across, what one of 32 sides does.
#[test]
fn a_small_circle_is_drawn_as_straight_pieces() {
    let whole = std::f64::consts::PI;
    let sides = 16.0 * (whole / 16.0).sin();
    let circle = NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 };
    let ink = coverage(circle, 6.0, BlendMode::Normal, true, false).iter().sum::<f64>() / 64.0;
    assert!((ink - sides).abs() < (whole - sides) / 4.0, "{ink}, not {sides}");
}

/// Coverage is kept to a sixteenth of a level and rounded down. In an upright box a share that is a
/// whole level comes out the one below: half a pixel is 127, a quarter 63. In other shapes it stays.
#[test]
fn shares_of_a_pixel_round_down() {
    for (part, box_level) in [(0.5, 127), (0.25, 63), (0.75, 191), (0.3, 76), (0.1, 25)] {
        let got = coverage(NodeKind::Rectangle, 5.0 - part, BlendMode::Normal, true, false)[12 * 32 + 4] * 255.0;
        assert_eq!(got.round() as i32, box_level, "a box over {part}");
    }
    for (part, level) in [(0.5, 128), (0.25, 64), (0.3, 76), (1.0, 255)] {
        assert_eq!(crate::area::level(part), level, "a shape over {part}");
    }
}

/// Translucent paints one over the other round to the nearest level at each step, premultiplied: the
/// expected values are worked out that way, and are what Core Graphics gives for the same paints.
#[test]
fn stacked_paints_round_to_the_nearest_level() {
    let near = |v: u32| (v + 127) / 255;
    let mut d = Document::new("stack");
    let page = d.first_page().unwrap();
    if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
        *system_drawing = true;
    }
    let paints = [(0x68_u32, 0.6_f32), (0x20, 0.3), (0xF8, 0.12), (0x44, 0.45), (0x99, 0.2)];
    let id = d.create(page, NodeKind::Rectangle, "L", 0.0, 0.0, 8.0, 8.0).unwrap();
    d.get_mut(id).unwrap().fills = paints
        .iter()
        .map(|(v, a)| {
            let v = *v as f32 / 255.0;
            Paint::solid(Color { r: v, g: v, b: v, a: *a })
        })
        .collect();
    let (mut color, mut alpha) = (0, 0);
    for (v, a) in paints {
        let a8 = (a * 255.0).round() as u32;
        color = near(v * a8) + near(color * (255 - a8));
        alpha = a8 + near(alpha * (255 - a8));
    }
    let opts = Options { background: Some(Color::TRANSPARENT), ..Default::default() };
    let pix = render_view(&d, page, &View { origin: (0.0, 0.0), scale: 1.0, width: 8, height: 8 }, &opts).unwrap();
    let p = pix.pixel(4, 4).unwrap();
    assert_eq!((u32::from(p.red()), u32::from(p.alpha())), (color, alpha));
}

/// A path covers the same shares of its pixels wherever whole pixels away it is drawn.
#[test]
fn a_path_far_away_covers_as_much() {
    let mut b = tiny_skia::PathBuilder::new();
    b.move_to(0.137, 0.211);
    b.line_to(9.773, 3.419);
    b.line_to(4.331, 9.877);
    b.close();
    let path = b.finish().unwrap();
    let cover = |by: i32| {
        let xf = tiny_skia::Transform::from_row(0.977, 0.0, 0.0, 0.977, by as f32, by as f32);
        crate::area::Lines::new(&path, xf).cover((by, by), (12, 12)).iter().map(|c| crate::area::level(*c)).collect::<Vec<u8>>()
    };
    for by in [16, 1024, 8192, 100_000] {
        assert_eq!(cover(by), cover(0), "{by}");
    }
}
