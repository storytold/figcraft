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
