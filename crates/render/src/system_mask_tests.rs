//! What an outline mask's edge does to the layers it masks, on a page drawn as the system draws
//! ([`Document::system_drawing`]).

use figcraft_color::{BlendMode, Color, Paint};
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

/// A page drawn as the system draws, with an empty group on it.
fn group() -> (Document, NodeId, NodeId) {
    let mut d = Document::new("mask");
    let page = d.first_page().unwrap();
    if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
        *system_drawing = true;
    }
    let group = d.create(page, NodeKind::Group, "Group", 0.0, 0.0, 40.0, 40.0).unwrap();
    (d, page, group)
}

/// Makes `id` an outline mask.
fn mask(d: &mut Document, id: NodeId) {
    let n = d.get_mut(id).unwrap();
    (n.is_mask, n.mask_type) = (true, MaskType::Vector);
}

/// The pixel at (`x`, `y`) of a render on nothing without `skip`: its red, green, blue and alpha.
fn at((d, page): (&Document, NodeId), skip: &[NodeId], (x, y): (u32, u32)) -> [u8; 4] {
    let opts = Options { background: Some(Color::TRANSPARENT), lod: false, skip: skip.to_vec(), ..Default::default() };
    let p = render_view(d, page, &View { origin: (0.0, 0.0), scale: 1.0, width: 40, height: 40 }, &opts).unwrap().pixel(x, y).unwrap();
    [p.red(), p.green(), p.blue(), p.alpha()]
}

const SHOWN: [f64; 4] = [5.0, 5.0, 30.0, 30.0];

/// A layer another mask cuts is drawn by that alone, though the mask over it looks the same.
#[test]
fn a_layer_in_another_mask_is_not_drawn_again() {
    let (mut d, page, group) = group();
    let small = shape(&mut d, group, [5.0, 5.0, 10.0, 10.0], Color::WHITE);
    mask(&mut d, small);
    shape(&mut d, group, SHOWN, Color::WHITE);
    let same = shape(&mut d, group, SHOWN, Color::WHITE);
    mask(&mut d, same);
    assert_eq!(at((&d, page), &[], (10, 10))[3], 255);
    assert_eq!(at((&d, page), &[], (25, 25))[3], 0);
}

/// A mask's copy that isn't to be drawn isn't, nor is it spread over what the mask holds past its box.
#[test]
fn a_shown_masks_copy_is_drawn_as_it_is() {
    let (mut d, page, group) = group();
    let copy = shape(&mut d, group, SHOWN, Color::WHITE);
    let id = shape(&mut d, group, SHOWN, Color::WHITE);
    mask(&mut d, id);
    assert_eq!(at((&d, page), &[], (20, 20))[3], 255);
    assert_eq!(at((&d, page), &[copy], (20, 20))[3], 0);

    let (mut d, page, group) = self::group();
    let frames = [(); 2].map(|()| d.create(group, NodeKind::Frame, "Frame", 5.0, 5.0, 10.0, 10.0).unwrap());
    for id in frames {
        let n = d.get_mut(id).unwrap();
        n.fills = vec![Paint::solid(Color::WHITE)];
        n.clip = false;
    }
    shape(&mut d, frames[1], [20.0, 0.0, 10.0, 10.0], Color::WHITE);
    mask(&mut d, frames[1]);
    assert_eq!(at((&d, page), &[], (10, 10))[3], 255);
    assert_eq!(at((&d, page), &[], (30, 10))[3], 0);
}

/// Cut on its own, a masked layer still blends with those under it.
#[test]
fn a_masked_layer_blends_with_the_one_under_it() {
    let (mut d, page, group) = group();
    let id = shape(&mut d, group, SHOWN, Color::WHITE);
    mask(&mut d, id);
    shape(&mut d, group, [0.0, 0.0, 40.0, 40.0], Color::new(1.0, 0.0, 0.0, 1.0));
    let blue = shape(&mut d, group, [0.0, 0.0, 40.0, 40.0], Color::new(0.0, 0.0, 1.0, 1.0));
    d.get_mut(blue).unwrap().fills[0].blend = BlendMode::Multiply;
    assert_eq!(at((&d, page), &[], (20, 20)), [0, 0, 0, 255]);
    assert_eq!(at((&d, page), &[], (2, 2))[3], 0);
}

/// A mask set to show is as on other pages: what it masks is cut as one.
#[test]
fn a_mask_set_to_show_cuts_what_it_masks_once() {
    let (mut d, page, group) = group();
    let id = shape(&mut d, group, [10.7, 5.0, 20.0, 20.0], Color::WHITE);
    mask(&mut d, id);
    d.get_mut(id).unwrap().show_mask = true;
    for _ in 0..2 {
        shape(&mut d, group, [0.0, 0.0, 40.0, 40.0], Color::BLACK);
    }
    // Three tenths of the mask, then three tenths of what lies over it.
    let side = f64::from(at((&d, page), &[], (10, 15))[3]) / 255.0;
    assert!((side - 0.51).abs() < 0.02, "{side}");
}

/// The edge of a frame round the mask cuts such a layer as well.
#[test]
fn a_frame_cuts_a_masked_layer_that_blends() {
    let side = |blend| {
        let (mut d, page, _) = group();
        let frame = d.create(page, NodeKind::Frame, "Frame", 4.5, 4.0, 20.0, 20.0).unwrap();
        let n = d.get_mut(frame).unwrap();
        (n.fills, n.clip) = (vec![], true);
        let id = shape(&mut d, frame, [-8.0, -8.0, 40.0, 40.0], Color::WHITE);
        mask(&mut d, id);
        let over = shape(&mut d, frame, [-8.0, -8.0, 40.0, 40.0], Color::BLACK);
        d.get_mut(over).unwrap().fills.push(Paint { blend, ..Paint::solid(Color::BLACK) });
        f64::from(at((&d, page), &[], (4, 14))[3]) / 255.0
    };
    assert!((side(BlendMode::Multiply) - 0.5).abs() < 0.01, "{}", side(BlendMode::Multiply));
}

/// Without room for the layers a mask takes, the copy that shows it is still drawn.
#[test]
fn a_shown_mask_past_the_budget_shows() {
    let (mut d, page, group) = group();
    shape(&mut d, group, SHOWN, Color::WHITE);
    let id = shape(&mut d, group, SHOWN, Color::WHITE);
    mask(&mut d, id);
    shape(&mut d, group, [0.0, 0.0, 40.0, 40.0], Color::BLACK);
    let red = |limit| crate::layer_budget::within(limit, || at((&d, page), &[], (20, 20))).0;
    assert_eq!(red(u64::MAX), [0, 0, 0, 255]);
    assert_eq!(red(1), [255; 4]);
}

/// The copy that shows a mask blends with what lies under it where its fill does.
#[test]
fn a_shown_mask_blends_with_what_is_under_it() {
    let (mut d, page, group) = group();
    shape(&mut d, group, [0.0, 0.0, 40.0, 40.0], Color::new(1.0, 0.0, 0.0, 1.0));
    let copy = shape(&mut d, group, SHOWN, Color::new(0.0, 0.0, 1.0, 1.0));
    d.get_mut(copy).unwrap().fills[0].blend = BlendMode::Multiply;
    let id = shape(&mut d, group, SHOWN, Color::WHITE);
    mask(&mut d, id);
    assert_eq!(at((&d, page), &[], (20, 20)), [0, 0, 0, 255]);
}

/// What blends in a mask that shows sees through the mask's fill what lies under both.
#[test]
fn what_blends_in_a_shown_mask_sees_what_is_under_it() {
    let (mut d, page, group) = group();
    shape(&mut d, group, [0.0, 0.0, 40.0, 40.0], Color::new(1.0, 0.0, 0.0, 1.0));
    shape(&mut d, group, SHOWN, Color::new(1.0, 1.0, 1.0, 0.5));
    let id = shape(&mut d, group, SHOWN, Color::WHITE);
    mask(&mut d, id);
    let light = shape(&mut d, group, SHOWN, Color::new(0.0, 0.0, 1.0, 1.0));
    d.get_mut(light).unwrap().fills[0].blend = BlendMode::Multiply;
    // Half white over red, times blue.
    let [r, g, b, a] = at((&d, page), &[], (20, 20));
    assert!(r == 0 && g == 0 && (127..=128).contains(&b) && a == 255, "{:?}", [r, g, b, a]);
}
