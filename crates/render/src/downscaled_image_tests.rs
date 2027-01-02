//! Downscaled images (#2664): an image shown at half its pixels or fewer is drawn from a copy
//! averaged down to under twice that size, so one-pixel detail blends into an even grey instead of
//! aliasing into moiré bands, on the canvas and in exports alike.

use std::sync::Arc;

use figcraft_color::{ImageScaleMode, Paint, PaintKind};
use figcraft_doc::{Document, ImageData, NodeId, NodeKind};
use figcraft_geom::Affine;

use crate::{Options, Pixmap, View, encode_png, render_view};

/// The image's side: smaller than every canvas copy, so the canvas draws it from itself too.
const SIDE: u32 = 200;

/// A `SIDE` × `SIDE` checkerboard of one-pixel black and white squares filling a box its size: the
/// document, its page and the box.
fn checkerboard_doc() -> (Document, NodeId, NodeId) {
    let mut img = Pixmap::new(SIDE, SIDE).unwrap();
    for (i, c) in (0u32..).zip(img.data_mut().chunks_exact_mut(4)) {
        let black = (i % SIDE + i / SIDE).is_multiple_of(2);
        c.copy_from_slice(if black { &[0, 0, 0, 255] } else { &[255, 255, 255, 255] });
    }
    let mut d = Document::new("downscaled");
    let page = d.first_page().unwrap();
    d.images.insert("fine".into(), ImageData::new(Arc::new(encode_png(&img).unwrap()), SIDE, SIDE));
    let r = d.create(page, NodeKind::Rectangle, "Image", 0.0, 0.0, f64::from(SIDE), f64::from(SIDE)).unwrap();
    d.get_mut(r).unwrap().fills = vec![Paint::image("fine", ImageScaleMode::Fill)];
    (d, page, r)
}

/// The darkest and lightest red over the image's pixels (but a 2-pixel rim, where it meets the
/// background) drawn at `scale` from `origin`.
fn red_range(d: &Document, page: NodeId, scale: f64, origin: (f64, f64), opts: &Options) -> (u8, u8) {
    let side = (f64::from(SIDE) * scale).floor() as u32;
    let pix = render_view(d, page, &View { origin, scale, width: side, height: side }, opts).unwrap();
    let inner = 2..side - 2;
    inner
        .clone()
        .flat_map(|y| inner.clone().map(move |x| (x, y)))
        .map(|(x, y)| pix.pixel(x, y).unwrap().red())
        .fold((255, 0), |(lo, hi), r| (lo.min(r), hi.max(r)))
}

#[test]
fn an_image_shown_at_half_its_size_or_less_blends_its_fine_detail_evenly() {
    let (d, page, _) = checkerboard_doc();
    let canvas = Options { lod: true, magnified_image_pixels: true, ..Default::default() };
    for (name, opts) in [("export", Options::default()), ("canvas", canvas)] {
        for scale in [0.5, 0.37, 0.23] {
            for origin in [(0.0, 0.0), (0.3, 0.7)] {
                let (lo, hi) = red_range(&d, page, scale, origin, &opts);
                assert!(lo >= 104 && hi <= 151, "{name} at {scale} from {origin:?}: reds {lo}..={hi}, not an even mid-grey");
            }
        }
    }
}

#[test]
fn an_adjusted_image_shown_smaller_averages_its_adjusted_pixels() {
    let (mut d, page, r) = checkerboard_doc();
    // Exposure brightens grey but leaves black black and white white.
    if let PaintKind::Image(img) = &mut d.get_mut(r).unwrap().fills[0].kind {
        img.filters.exposure = 1.0;
    }
    let canvas = Options { lod: true, magnified_image_pixels: true, ..Default::default() };
    for (name, opts) in [("export", Options::default()), ("canvas", canvas)] {
        let (lo, hi) = red_range(&d, page, 0.37, (0.3, 0.7), &opts);
        assert!(lo >= 104 && hi <= 151, "{name}: reds {lo}..={hi}, not the even mid-grey of black and white");
    }
}

#[test]
fn a_crop_stretching_one_axis_keeps_the_pixels_that_axis_shows() {
    // The whole image in a 400 × 2 box: each column two device pixels wide, the rows squeezed 100
    // to 1, so the view's row (at row 50's centre) shows every column black or white in turn.
    let (mut d, page, r) = checkerboard_doc();
    let node = d.get_mut(r).unwrap();
    node.width = f64::from(2 * SIDE);
    node.height = 2.0;
    if let PaintKind::Image(img) = &mut node.fills[0].kind {
        img.scale_mode = ImageScaleMode::Crop;
        img.crop = Some([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
    }
    let pix = render_view(&d, page, &View { origin: (0.0, 0.005), scale: 1.0, width: 2 * SIDE, height: 1 }, &Options::default()).unwrap();
    let reds: Vec<u8> = (0..2 * SIDE).map(|x| pix.pixel(x, 0).unwrap().red()).collect();
    let (lo, hi) = reds[4..reds.len() - 4].iter().fold((255, 0), |(lo, hi), &r| (lo.min(r), hi.max(r)));
    assert!(hi - lo > 64, "columns {lo}..={hi}: blended away, though each shows two device pixels wide");
}

/// A one-image document: `img` (`w` × `h`, under `key`: the cache is shared by every test) in a box
/// its size, scaled as `mode`.
fn image_doc(key: &str, img: &Pixmap, mode: ImageScaleMode) -> (Document, NodeId) {
    let (w, h) = (img.width(), img.height());
    let mut d = Document::new("downscaled");
    let page = d.first_page().unwrap();
    d.images.insert(key.into(), ImageData::new(Arc::new(encode_png(img).unwrap()), w, h));
    let r = d.create(page, NodeKind::Rectangle, "Image", 0.0, 0.0, f64::from(w), f64::from(h)).unwrap();
    d.get_mut(r).unwrap().fills = vec![Paint::image(key, mode)];
    (d, page)
}

#[test]
fn a_thin_image_shown_smaller_still_fills_its_box() {
    // 200 × 3 at 0.5x: its copy is 100 × 2, proportions a third off from the image's.
    let mut img = Pixmap::new(200, 3).unwrap();
    img.fill(tiny_skia::Color::BLACK);
    let (d, page) = image_doc("thin", &img, ImageScaleMode::Fit);
    let pix = render_view(&d, page, &View { origin: (0.0, 0.0), scale: 0.5, width: 100, height: 1 }, &Options::default()).unwrap();
    let reds: Vec<u8> = (0..100).map(|x| pix.pixel(x, 0).unwrap().red()).collect();
    assert!(reds[1..99].iter().all(|&r| r < 8), "the box's row isn't all image (black): {reds:?}");
}

#[test]
fn a_transparent_image_shown_smaller_keeps_its_colour() {
    // Opaque red columns between transparent ones: averaged, a half-transparent pure red (light red
    // over the page's white).
    let mut img = Pixmap::new(200, 8).unwrap();
    for (i, c) in (0u32..).zip(img.data_mut().chunks_exact_mut(4)) {
        c.copy_from_slice(if (i % 200).is_multiple_of(2) { &[255, 0, 0, 255] } else { &[0, 0, 0, 0] });
    }
    let (d, page) = image_doc("half-clear", &img, ImageScaleMode::Fill);
    let pix = render_view(&d, page, &View { origin: (0.0, 0.0), scale: 0.37, width: 74, height: 2 }, &Options::default()).unwrap();
    for x in 2..72 {
        let c = pix.pixel(x, 1).unwrap();
        assert!(c.red() >= 245 && (100..=155).contains(&c.green()) && c.green().abs_diff(c.blue()) <= 4, "x {x}: {c:?}, not half red over white");
    }
}

#[test]
fn a_layer_squeezed_on_one_axis_keeps_the_pixels_its_other_axis_shows() {
    // The checkerboard's layer squeezed 100 to 1 vertically: each column one device pixel wide, so
    // the view's row (at row 50's centre) shows every column black or white in turn.
    let (mut d, page, r) = checkerboard_doc();
    d.get_mut(r).unwrap().transform = Affine::scale_non_uniform(1.0, 0.01);
    let pix = render_view(&d, page, &View { origin: (0.0, 0.005), scale: 1.0, width: SIDE, height: 1 }, &Options::default()).unwrap();
    let reds: Vec<u8> = (0..SIDE).map(|x| pix.pixel(x, 0).unwrap().red()).collect();
    let (lo, hi) = reds[4..reds.len() - 4].iter().fold((255, 0), |(lo, hi), &r| (lo.min(r), hi.max(r)));
    assert!(hi - lo > 64, "columns {lo}..={hi}: blended away, though each shows a device pixel wide");
}

/// The system scales an image down with a curve that reaches past the area under a pixel: either
/// side of an edge between dark and light takes in a little of the other, where an average has
/// none. At half the size and less the pixels are averaged by twos first (an even grey for a
/// one-pixel checkerboard). Enlarged, the pixel either side of an edge takes an eighth of the other
/// one, not the quarter it lies towards it. Only in exports.
#[test]
fn an_export_of_a_page_drawn_as_the_system_draws_scales_images_as_the_system_does() {
    // Dark, then light from the middle on.
    let mut img = Pixmap::new(80, 8).unwrap();
    for (i, c) in (0u32..).zip(img.data_mut().chunks_exact_mut(4)) {
        c.copy_from_slice(if i % 80 < 40 { &[64, 64, 64, 255] } else { &[192, 192, 192, 255] });
    }
    let (mut d, page) = image_doc("step", &img, ImageScaleMode::Fill);
    let row = |d: &Document, scale: f64, lod| {
        let (width, height) = ((80.0 * scale) as u32, (8.0 * scale) as u32);
        let pix = render_view(d, page, &View { origin: (0.0, 0.0), scale, width, height }, &Options { lod, ..Default::default() }).unwrap();
        (0..width).map(|x| pix.pixel(x, height / 2).unwrap().red()).collect::<Vec<u8>>()
    };
    let averaged = row(&d, 0.75, false);
    assert_eq!(averaged[28..32], [64, 64, 192, 192]);
    let on_canvas = row(&d, 0.75, true);
    if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
        *system_drawing = true;
    }
    let smaller = row(&d, 0.75, false);
    let taken = [i32::from(smaller[29]) - 64, 192 - i32::from(smaller[30])];
    assert!((2..32).contains(&taken[0]) && taken[0] == taken[1], "{smaller:?}");
    assert!(smaller[..26].iter().all(|r| *r == 64) && smaller[34..].iter().all(|r| *r == 192), "{smaller:?}");
    assert_eq!(row(&d, 0.75, true), on_canvas, "the canvas");
    let larger = row(&d, 2.0, false);
    assert_eq!(larger[78..82], [64, 80, 176, 192]);

    let (mut d, page, _) = checkerboard_doc();
    if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
        *system_drawing = true;
    }
    for scale in [0.5, 0.37, 0.23] {
        let (lo, hi) = red_range(&d, page, scale, (0.3, 0.7), &Options::default());
        assert!(lo >= 126 && hi <= 129, "at {scale}: reds {lo}..={hi}");
    }
}

/// Only the halves an image is brought down through take room from the layers' budget: shown at
/// three quarters, a large image has none, and a budget with room for the pixels drawn is enough.
#[test]
fn an_image_shown_over_half_its_size_needs_no_room_for_halves() {
    let img = Pixmap::new(400, 400).unwrap();
    let area = tiny_skia::IntRect::from_xywh(0, 0, 10, 10).unwrap();
    let clip = tiny_skia::Rect::from_xywh(0.0, 0.0, 10.0, 10.0).unwrap();
    let draw = |scale: f32, limit: u64| {
        let m = tiny_skia::Transform::from_scale(scale, scale);
        crate::layer_budget::within(limit, || crate::resample::system(&img, m, area, clip, false).is_some())
    };
    // What it draws, and the rows of its first pass.
    let (drawn, held) = draw(0.75, 10 * 40 * 4);
    assert!(drawn && held < 200 * 200, "{held}");
    // At a quarter: a half and then its half, with the first let go once the second is made.
    let halves = (200 * 200 + 100 * 100) * 4;
    assert_eq!(draw(0.25, halves), (true, halves));
    assert!(!draw(0.25, halves - 1).0);
}

/// `img` on a page drawn as the system draws, exported at `scale` on nothing, a pixel past its size.
fn system_export(key: &str, img: &Pixmap, mode: ImageScaleMode, scale: f64) -> Pixmap {
    let (mut d, page) = image_doc(key, img, mode);
    if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
        *system_drawing = true;
    }
    let side = |v: u32| (f64::from(v) * scale).ceil() as u32 + 1;
    let opts = Options { background: Some(figcraft_color::Color::TRANSPARENT), ..Default::default() };
    render_view(&d, page, &View { origin: (0.0, 0.0), scale, width: side(img.width()), height: side(img.height()) }, &opts).unwrap()
}

/// The system scales the image itself: one fitted in its box has no soft edge of its own there.
#[test]
fn a_fitted_image_scaled_as_the_system_does_is_opaque_to_its_edges() {
    let mut img = Pixmap::new(4, 4).unwrap();
    img.fill(tiny_skia::Color::BLACK);
    let alphas = |mode| system_export("four", &img, mode, 0.75).pixels().iter().map(|p| p.alpha()).collect::<Vec<u8>>();
    let whole = [255, 255, 255, 0];
    assert_eq!(alphas(ImageScaleMode::Fit), [whole, whole, whole, [0; 4]].concat());
    assert_eq!(alphas(ImageScaleMode::Fit), alphas(ImageScaleMode::Fill));

    // In a wider box it ends inside it, between pixels: half of each pixel there.
    let (mut d, page) = image_doc("four", &img, ImageScaleMode::Fit);
    if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
        *system_drawing = true;
    }
    let r = d.node(page).unwrap().children[0];
    d.get_mut(r).unwrap().width = 8.0;
    let opts = Options { background: Some(figcraft_color::Color::TRANSPARENT), ..Default::default() };
    let pix = render_view(&d, page, &View { origin: (0.0, 0.0), scale: 0.75, width: 6, height: 1 }, &opts).unwrap();
    assert_eq!(pix.pixels().iter().map(|p| p.alpha()).collect::<Vec<u8>>(), [0, 128, 255, 255, 128, 0]);
}

/// Halving an image, an odd last row or column is a pixel of its own: nine pixels come to the same
/// five as ten whose last two are alike. Not at half its size, though: nine pixels take five there,
/// which is more than half, so it is scaled from its own.
#[test]
fn an_image_of_odd_size_is_halved_from_its_own_pixels() {
    let side = |n: usize| {
        let mut img = Pixmap::new(n as u32, n as u32).unwrap();
        for (i, c) in img.data_mut().chunks_exact_mut(4).enumerate() {
            let v = if i % n >= 8 || i / n >= 8 { 255 } else { 0 };
            c.copy_from_slice(&[v, v, v, 255]);
        }
        img
    };
    let (area, clip) = (tiny_skia::IntRect::from_xywh(0, 0, 4, 4).unwrap(), tiny_skia::Rect::from_xywh(0.0, 0.0, 4.0, 4.0).unwrap());
    let shown = |img: &Pixmap| {
        let k = 4.0 / img.width() as f32;
        crate::resample::system(img, tiny_skia::Transform::from_scale(k, k), area, clip, false).unwrap()
    };
    assert_eq!(shown(&side(9)).data(), shown(&side(10)).data());
    let half = |img: &Pixmap| system_export("half", img, ImageScaleMode::Fill, 0.5).pixel(3, 1).unwrap().red();
    assert_ne!(half(&side(9)), 64, "three eighths of the way to the last of five halves would be a quarter of it");
}

/// The half an image is drawn from counts for the budget with the odd row and column it keeps.
#[test]
fn the_half_of_an_odd_image_counts_whole() {
    let mut img = Pixmap::new(9, 9).unwrap();
    img.fill(tiny_skia::Color::WHITE);
    let (area, clip) = (tiny_skia::IntRect::from_xywh(0, 0, 1, 1).unwrap(), tiny_skia::Rect::from_xywh(0.0, 0.0, 1.0, 1.0).unwrap());
    let small = tiny_skia::Transform::from_scale(0.4, 0.4);
    // Five by five pixels of it, a pass over at most five rows, and the one drawn.
    for (limit, fits) in [(103, false), (5 * 5 * 4 + 2 * 5 * 4 + 4, true)] {
        let (drawn, held) = crate::layer_budget::within(limit, || crate::resample::system(&img, small, area, clip, false).is_some());
        assert_eq!(drawn, fits, "{limit} bytes, {held} held");
    }
}

/// A turned image isn't scaled as the system does, so the whole of it isn't read for that: only
/// the copy it is drawn from.
#[test]
fn a_turned_image_is_drawn_from_its_small_copy_alone() {
    let mut img = Pixmap::new(256, 256).unwrap();
    img.fill(tiny_skia::Color::WHITE);
    for (key, turn, sides) in [("system-turned", 0.3, vec![64]), ("system-straight", 0.0, vec![16_384])] {
        let (mut d, page) = image_doc(key, &img, ImageScaleMode::Fill);
        if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
            *system_drawing = true;
        }
        let id = d.node(page).unwrap().children[0];
        let n = d.get_mut(id).unwrap();
        n.transform *= Affine::rotate(turn);
        render_view(&d, page, &View { origin: (0.0, 0.0), scale: 0.2, width: 60, height: 60 }, &Options::default()).unwrap();
        assert_eq!(crate::images::cached_sides(key), sides, "{key}");
    }
}

/// Halved, two by two pixels come to their average down to a whole level: 10, 11, 11 and 11 to 10.
#[test]
fn halved_pixels_round_down() {
    let mut img = Pixmap::new(4, 4).unwrap();
    for (i, c) in img.data_mut().chunks_exact_mut(4).enumerate() {
        let v = if i % 2 == 0 && (i / 4) % 2 == 0 { 10 } else { 11 };
        c.copy_from_slice(&[v, v, v, 255]);
    }
    let pix = system_export("quads", &img, ImageScaleMode::Fill, 0.5);
    assert_eq!(pix.pixel(0, 0).unwrap().red(), 10);
    assert_eq!(pix.pixel(1, 1).unwrap().red(), 10);
}

/// A tile is scaled to whole pixels, rounded up, and laid side by side: one 3 pixels wide at half its
/// size takes 2, and so does each after it.
#[test]
fn tiles_are_whole_pixels_wide() {
    let mut img = Pixmap::new(3, 3).unwrap();
    for (i, c) in img.data_mut().chunks_exact_mut(4).enumerate() {
        c.copy_from_slice(if i % 3 == 0 { &[0, 0, 0, 255] } else { &[255, 255, 255, 255] });
    }
    let (mut d, page) = image_doc("tiles", &img, ImageScaleMode::Tile);
    if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
        *system_drawing = true;
    }
    let r = d.node(page).unwrap().children[0];
    d.get_mut(r).unwrap().width = 24.0;
    let pix = render_view(&d, page, &View { origin: (0.0, 0.0), scale: 0.5, width: 12, height: 1 }, &Options::default()).unwrap();
    let reds: Vec<u8> = (0..12).map(|x| pix.pixel(x, 0).unwrap().red()).collect();
    assert!(reds.chunks(2).all(|two| two == &reds[..2]), "{reds:?}");
    assert!(reds[0] < reds[1], "{reds:?}");
}

/// A stroke round a box that its image covers shows the image's edge past it, as the canvas does.
#[test]
fn a_stroke_shows_the_edge_of_the_image_it_goes_round() {
    let mut img = Pixmap::new(8, 8).unwrap();
    img.fill(tiny_skia::Color::from_rgba8(40, 90, 200, 255));
    let (mut d, page) = image_doc("round", &img, ImageScaleMode::Fill);
    if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
        *system_drawing = true;
    }
    let id = d.node(page).unwrap().children[0];
    let n = d.get_mut(id).unwrap();
    n.strokes = std::mem::take(&mut n.fills);
    (n.stroke.weight, n.stroke.align) = (2.0, figcraft_doc::StrokeAlign::Outside);
    let export = crate::render_node(&d, id, 1.0).unwrap();
    for (x, y) in [(0, 6), (6, 0), (11, 6), (6, 11)] {
        let p = export.pixel(x, y).unwrap();
        assert_eq!([p.red(), p.green(), p.blue(), p.alpha()], [40, 90, 200, 255], "{x}, {y}");
    }
}
