//! What an outline mask's edge does to the layers it masks, on a page drawn as the system draws
//! ([`Document::system_drawing`]).

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, MaskType, NodeId, NodeKind};
use tiny_skia::Pixmap;

use crate::{Options, View, render_view};

fn shape(d: &mut Document, parent: NodeId, [x, y, w, h]: [f64; 4], color: Color) -> NodeId {
    let id = d.create(parent, NodeKind::Rectangle, "Shape", x, y, w, h).unwrap();
    d.get_mut(id).unwrap().fills = vec![Paint::solid(color)];
    id
}

/// A group in which an outline mask at `mask`, its corners `round`, masks `over` boxes that reach past it. The mask
/// `shows` by a copy of it right under it, as an imported one does.
fn masked(system: bool, mask: [f64; 4], round: f64, shows: bool, over: usize) -> Pixmap {
    let mut d = Document::new("mask");
    let page = d.first_page().unwrap();
    if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
        *system_drawing = system;
    }
    let group = d.create(page, NodeKind::Group, "Group", 0.0, 0.0, 40.0, 40.0).unwrap();
    for is_mask in [false, true] {
        if shows || is_mask {
            let id = shape(&mut d, group, mask, Color::WHITE);
            let n = d.get_mut(id).unwrap();
            n.corners.radii = [round; 4];
            (n.is_mask, n.mask_type) = (is_mask, MaskType::Vector);
        }
    }
    for _ in 0..over {
        shape(&mut d, group, [0.0, 0.0, 40.0, 40.0], Color::BLACK);
    }
    let opts = Options { background: Some(Color::TRANSPARENT), lod: false, ..Default::default() };
    render_view(&d, page, &View { origin: (0.0, 0.0), scale: 1.0, width: 40, height: 40 }, &opts).unwrap()
}

fn alpha(p: &Pixmap) -> Vec<u8> {
    p.pixels().iter().map(|p| p.alpha()).collect()
}

/// The mask's own edge covers its share of a pixel, and takes that share of each layer on its own: 0.3 of one, 0.51
/// of two. On other pages both are cut once.
#[test]
fn an_outline_mask_cuts_each_layer_on_its_own() {
    let side = |system, over| f64::from(masked(system, [10.7, 5.0, 20.0, 20.0], 0.0, false, over).pixel(10, 15).unwrap().alpha()) / 255.0;
    assert!((side(true, 1) - 0.3).abs() < 0.01, "{}", side(true, 1));
    assert!((side(true, 2) - 0.51).abs() < 0.01, "{}", side(true, 2));
    assert_eq!(side(false, 1), side(false, 2));
}

/// Where the mask shows, its fill and what lies over it are cut once, together: along its round corners no more
/// shows than of the mask alone.
#[test]
fn a_mask_that_shows_is_cut_together_with_what_it_masks() {
    let at = [5.0, 5.0, 30.0, 30.0];
    let (plain, over) = (masked(true, at, 12.0, true, 0), masked(true, at, 12.0, true, 1));
    assert!(alpha(&plain).iter().any(|a| (1..255).contains(a)));
    let off = alpha(&plain).iter().zip(alpha(&over)).map(|(a, b)| a.abs_diff(b)).max().unwrap();
    assert!(off <= 1, "{off}");
    assert_eq!(over.pixel(20, 20).unwrap().red(), 0);
    let other = masked(false, at, 12.0, true, 1);
    assert!(alpha(&plain).iter().zip(alpha(&other)).any(|(a, b)| a.abs_diff(b) > 20));
}
