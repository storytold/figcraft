//! How an export frames and samples a layer, as the reference tool's exports do (measured on its
//! renders of the same scenes): a drop shadow counts as far as its blur radius (its faint tail past
//! that stays out), a layer inside that draws nothing doesn't count, and an image shown smaller
//! than its pixels comes out as the average of the image under each pixel, wherever it falls
//! between pixels.

use std::sync::Arc;

use figcraft_color::{BlendMode, Color, ImageScaleMode, Paint};
use figcraft_doc::{Document, Effect, EffectKind, ImageData, NodeKind, Shadow};

use super::paint_behaviour_tests::page;
use crate::{Pixmap, encode_png, export_bounds, render_node};

fn shadow(radius: f64, offset: (f64, f64)) -> Effect {
    let color = Color { a: 0.3, ..Color::BLACK };
    Effect { kind: EffectKind::DropShadow(Shadow { color, offset, radius, blend: BlendMode::Normal, ..Shadow::default() }), visible: true }
}

#[test]
fn a_shadow_reaches_into_the_export_as_far_as_its_blur_radius() {
    let (mut d, p) = page();
    let b = d.create(p, NodeKind::Frame, "Button", 100.0, 100.0, 44.0, 44.0).unwrap();
    let n = d.get_mut(b).unwrap();
    (n.fills, n.effects) = (vec![Paint::solid(Color::WHITE)], vec![shadow(16.0, (0.0, 4.0))]);
    let r = export_bounds(&d, b).unwrap();
    // 44 + 2 × 16 square, moved down by the offset: 76 × 76, as the reference tool exports it.
    assert_eq!((r.x0, r.y0, r.x1, r.y1), (84.0, 88.0, 160.0, 164.0));
}

#[test]
fn a_layer_that_draws_nothing_stays_out_of_the_export() {
    let (mut d, p) = page();
    let f = d.create(p, NodeKind::Frame, "Illustration", 0.0, 0.0, 300.0, 225.0).unwrap();
    let n = d.get_mut(f).unwrap();
    (n.fills, n.clip) = (vec![Paint::solid(Color::WHITE)], false);
    // A placeholder far larger than the frame, its image taken out (no fills).
    let ph = d.create(f, NodeKind::Rectangle, "image 15", -445.0, -438.0, 1448.0, 1086.0).unwrap();
    d.get_mut(ph).unwrap().fills.clear();
    let r = export_bounds(&d, f).unwrap();
    assert_eq!((r.x0, r.y0, r.x1, r.y1), (0.0, 0.0, 300.0, 225.0));
    // A shader whose code can't be drawn draws nothing either.
    let broken = figcraft_doc::Shader { pattern: figcraft_doc::ShaderPattern::Code, source: "0.5 + ".into(), ..Default::default() };
    d.get_mut(ph).unwrap().effects = vec![Effect { kind: EffectKind::Shader(broken), visible: true }];
    let r = export_bounds(&d, f).unwrap();
    assert_eq!((r.x0, r.y0, r.x1, r.y1), (0.0, 0.0, 300.0, 225.0));
    // Given a fill, it counts.
    d.get_mut(ph).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    assert!(export_bounds(&d, f).unwrap().width() > 1000.0);
}

/// `page` drawn as the system's own graphics draw it, or not.
fn set_system_drawing(d: &mut Document, page: figcraft_doc::NodeId, on: bool) {
    if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
        *system_drawing = on;
    }
}

#[test]
fn a_page_drawn_as_the_system_draws_exports_whole_page_pixels() {
    let (mut d, p) = page();
    let r = d.create(p, NodeKind::Rectangle, "Between pixels", 10.5, 20.25, 60.0, 40.0).unwrap();
    d.get_mut(r).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    let size = |d: &Document| render_node(d, r, 1.0).map(|x| (x.width(), x.height())).unwrap();
    assert_eq!(size(&d), (60, 40), "another page exports from the layer's own corner");
    set_system_drawing(&mut d, p, true);
    let pix = render_node(&d, r, 1.0).unwrap();
    assert_eq!((pix.width(), pix.height()), (61, 41));
    // The layer keeps its place in the image: half of the first column is its own.
    let a = |x, y| pix.pixel(x, y).unwrap().alpha();
    assert!((100..156).contains(&a(0, 20)) && a(1, 20) == 255 && (100..156).contains(&a(60, 20)), "{} {} {}", a(0, 20), a(1, 20), a(60, 20));
}

#[test]
fn an_unpainted_frame_adds_nothing_to_an_export_of_a_page_drawn_as_the_system_draws() {
    let (mut d, p) = page();
    let f = d.create(p, NodeKind::Frame, "Card", 0.0, 0.0, 100.0, 60.0).unwrap();
    let n = d.get_mut(f).unwrap();
    (n.fills, n.clip) = (vec![Paint::solid(Color::WHITE)], false);
    let holder = d.create(f, NodeKind::Frame, "Holder", 50.0, 10.0, 80.0, 20.0).unwrap();
    let n = d.get_mut(holder).unwrap();
    (n.fills, n.clip) = (vec![], false);
    let label = d.create(holder, NodeKind::Rectangle, "Label", 5.0, 5.0, 20.0, 10.0).unwrap();
    d.get_mut(label).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    assert_eq!(export_bounds(&d, f).unwrap().x1, 130.0);
    set_system_drawing(&mut d, p, true);
    assert_eq!(export_bounds(&d, f).unwrap().x1, 100.0);
    // Exported by itself, it is its box; painted, it counts.
    assert_eq!(export_bounds(&d, holder).unwrap().width(), 80.0);
    d.get_mut(holder).unwrap().fills = vec![Paint::solid(Color::WHITE)];
    assert_eq!(export_bounds(&d, f).unwrap().x1, 130.0);
    // Unpainted again, but a mask: what lies in the outline of its layers shows.
    let n = d.get_mut(holder).unwrap();
    (n.fills, n.is_mask, n.mask_type) = (vec![], true, figcraft_doc::MaskType::Vector);
    let photo = d.create(f, NodeKind::Rectangle, "Photo", 50.0, 10.0, 80.0, 20.0).unwrap();
    d.get_mut(photo).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    assert_eq!(export_bounds(&d, f).unwrap().x1, 100.0, "the frame's own box is no part of its outline");
    // What it masks with counts, painted or not; by opacity, only what is painted masks.
    d.get_mut(label).unwrap().transform = figcraft_geom::Affine::translate((50.0, 5.0));
    assert_eq!(export_bounds(&d, f).unwrap().x1, 120.0);
    d.get_mut(label).unwrap().fills.clear();
    assert_eq!(export_bounds(&d, f).unwrap().x1, 120.0);
    d.get_mut(holder).unwrap().mask_type = figcraft_doc::MaskType::Alpha;
    assert_eq!(export_bounds(&d, f).unwrap().x1, 100.0);
}

/// One that clips adds what of its layers shows in it, and no more; so does what a mask without a
/// paint of its own clips.
#[test]
fn an_unpainted_frame_that_clips_adds_what_shows_in_it() {
    let (mut d, p) = page();
    set_system_drawing(&mut d, p, true);
    let f = d.create(p, NodeKind::Frame, "Card", 0.0, 0.0, 100.0, 60.0).unwrap();
    let n = d.get_mut(f).unwrap();
    (n.fills, n.clip) = (vec![Paint::solid(Color::WHITE)], false);
    let holder = d.create(f, NodeKind::Frame, "Holder", 80.0, 10.0, 80.0, 20.0).unwrap();
    let n = d.get_mut(holder).unwrap();
    (n.fills, n.clip) = (vec![], true);
    let label = d.create(holder, NodeKind::Rectangle, "Label", 5.0, 5.0, 20.0, 10.0).unwrap();
    d.get_mut(label).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    assert_eq!(export_bounds(&d, f).unwrap().x1, 105.0);
    d.get_mut(label).unwrap().width = 200.0;
    assert_eq!(export_bounds(&d, f).unwrap().x1, 160.0, "cut off at its box");
    d.get_mut(label).unwrap().width = 20.0;
    let mask = d.create(holder, NodeKind::Rectangle, "Mask", 0.0, 0.0, 80.0, 20.0).unwrap();
    let n = d.get_mut(mask).unwrap();
    (n.fills, n.is_mask, n.mask_type) = (vec![], true, figcraft_doc::MaskType::Vector);
    d.get_mut(holder).unwrap().children = vec![mask, label];
    assert_eq!(export_bounds(&d, f).unwrap().x1, 105.0, "what the mask clips, not the mask");
}

/// A layer exports every pixel it is in, however little of one; a side that arithmetic left a
/// billionth (or a file's rounding less than a hundredth) off a pixel's is on it.
#[test]
fn a_hair_of_a_layer_exports_the_pixels_it_is_in() {
    let (mut d, p) = page();
    set_system_drawing(&mut d, p, true);
    for (x, w, want) in [
        (10.9995, 0.0004, (10.0, 11.0)),
        (0.9995, 0.001, (0.0, 2.0)),
        (3.0005, 19.9995, (3.0, 23.0)),
        (10.0, 1.02, (10.0, 12.0)),
        (9.98, 1.02, (9.0, 11.0)),
        (10.0, 1.005, (10.0, 11.0)),
        (10.0 - 1e-9, 1.0 + 2e-9, (10.0, 11.0)),
        (8000.0 + 1e-5, 466.0, (8000.0, 8466.0)),
        (8000.0 - 1e-5, 466.0, (8000.0, 8466.0)),
    ] {
        let r = d.create(p, NodeKind::Rectangle, "R", x, 0.0, w, 40.0).unwrap();
        d.get_mut(r).unwrap().fills = vec![Paint::solid(Color::BLACK)];
        let b = export_bounds(&d, r).unwrap();
        assert_eq!((b.x0, b.x1), want, "{x}, {w}");
    }
}

/// A 160 × 160 white image with one black column of pixels (x = 81), on a 100 × 100 layer at
/// `(x, 0)` in a white 120 × 100 frame; returns the frame.
fn line_at(x: f64) -> (Document, figcraft_doc::NodeId) {
    let mut img = Pixmap::new(160, 160).unwrap();
    for (i, c) in img.data_mut().chunks_exact_mut(4).enumerate() {
        let v = if i % 160 == 81 { 0 } else { 255 };
        c.copy_from_slice(&[v, v, v, 255]);
    }
    let (mut d, p) = page();
    d.images.insert("line".into(), ImageData::new(Arc::new(encode_png(&img).unwrap()), 160, 160));
    let f = d.create(p, NodeKind::Frame, "Frame", 0.0, 0.0, 120.0, 100.0).unwrap();
    d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::WHITE)];
    let r = d.create(f, NodeKind::Rectangle, "Image", x, 0.0, 100.0, 100.0).unwrap();
    d.get_mut(r).unwrap().fills = vec![Paint::image("line", ImageScaleMode::Fill)];
    (d, f)
}

#[test]
fn an_image_shown_smaller_exports_the_average_of_what_each_pixel_covers() {
    // Shown at 0.625 of its size, the line is 0.625 of a pixel wide, at x + 50.625. The pixels it
    // crosses share its black by how much of it each covers (sampled at pixel centres instead, it
    // comes out a whole pixel dark or too faint). Above half its size: the image itself is
    // averaged, not a smaller copy (see `downscaled_image_tests`).
    for at in [0.0, 10.5, 7.3, 3.9, 0.6] {
        let (d, f) = line_at(at);
        let pix = render_node(&d, f, 1.0).unwrap();
        let w = pix.width() as usize;
        let ink = |x: usize| 255.0 - f64::from(pix.data()[(50 * w + x) * 4]);
        let (l, r) = (at + 50.625, at + 51.25);
        for x in 0..w {
            let covered = (r.min(x as f64 + 1.0) - l.max(x as f64)).max(0.0);
            assert!((ink(x) - 255.0 * covered).abs() < 3.0, "layer at x {at}: pixel {x} holds {} of black", ink(x));
        }
    }
}

/// Where a shape's edge cuts a pixel, an image fitted to that edge fades it once (by the shape's
/// coverage), not again for the image area past the edge.
#[test]
fn a_fitted_image_shown_smaller_fades_the_shapes_edge_once() {
    let mut img = Pixmap::new(8, 8).unwrap();
    img.fill(tiny_skia::Color::from_rgba8(0, 0, 0, 255));
    let (mut d, p) = page();
    d.images.insert("black".into(), ImageData::new(Arc::new(encode_png(&img).unwrap()), 8, 8));
    let f = d.create(p, NodeKind::Frame, "Frame", 0.0, 0.0, 8.0, 8.0).unwrap();
    d.get_mut(f).unwrap().fills = vec![Paint::solid(Color::WHITE)];
    // 4 wide, so the image shows at half its size, fitted edge to edge across.
    let r = d.create(f, NodeKind::Rectangle, "Image", 0.25, 0.0, 4.0, 6.0).unwrap();
    d.get_mut(r).unwrap().fills = vec![Paint::image("black", ImageScaleMode::Fit)];
    let pix = render_node(&d, f, 1.0).unwrap();
    let w = pix.width() as usize;
    let ink = |x: usize| 255.0 - f64::from(pix.data()[(3 * w + x) * 4]);
    assert!((ink(0) - 255.0 * 0.75).abs() < 4.0, "the first pixel, three quarters covered, holds {}", ink(0));
    assert!(ink(1) > 250.0, "the next, inside, holds {}", ink(1));
}

/// Text painted only through its runs' fills draws something, so it counts for the export.
#[test]
fn text_painted_by_its_runs_counts_for_the_export() {
    let (mut d, p) = page();
    let mut td = figcraft_doc::TextData::new("Hi");
    td.runs = vec![figcraft_doc::StyleRun {
        start: 0,
        end: 2,
        style: figcraft_doc::TextStyle { fills: Some(vec![Paint::solid(Color::BLACK)]), ..td.style.clone() },
    }];
    let t = d.create(p, NodeKind::Text(td.into()), "T", 0.0, 0.0, 40.0, 20.0).unwrap();
    let n = d.get_mut(t).unwrap();
    n.fills.clear();
    assert!(!n.draws_nothing());
    let NodeKind::Text(td) = &mut n.kind else { panic!("not text") };
    td.runs.clear();
    assert!(n.draws_nothing(), "without the runs' fills, nothing");
}

/// Each layer in such a frame counts for what shows of it, however deep it is, not for the gap to one
/// that is cut off.
#[test]
fn layers_cut_off_by_an_unpainted_frame_leave_no_gap() {
    let (mut d, p) = page();
    set_system_drawing(&mut d, p, true);
    let f = d.create(p, NodeKind::Frame, "Card", 0.0, 0.0, 10.0, 60.0).unwrap();
    let n = d.get_mut(f).unwrap();
    (n.fills, n.clip) = (vec![Paint::solid(Color::WHITE)], false);
    let holder = d.create(f, NodeKind::Frame, "Holder", 0.0, 10.0, 100.0, 20.0).unwrap();
    let n = d.get_mut(holder).unwrap();
    (n.fills, n.clip) = (vec![], true);
    let inner = d.create(holder, NodeKind::Frame, "Inner", 0.0, 0.0, 100.0, 20.0).unwrap();
    let n = d.get_mut(inner).unwrap();
    (n.fills, n.clip) = (vec![], false);
    for x in [10.0, 110.0] {
        let label = d.create(inner, NodeKind::Rectangle, "Label", x, 5.0, 20.0, 10.0).unwrap();
        d.get_mut(label).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    }
    assert_eq!(export_bounds(&d, f).unwrap().x1, 30.0);
}

/// An unpainted frame that masks does so by the outline of what it holds, whether it clips or not.
#[test]
fn a_clipping_frame_that_masks_counts_for_its_outline() {
    let (mut d, p) = page();
    set_system_drawing(&mut d, p, true);
    let f = d.create(p, NodeKind::Frame, "Card", 0.0, 0.0, 40.0, 60.0).unwrap();
    let n = d.get_mut(f).unwrap();
    (n.fills, n.clip) = (vec![Paint::solid(Color::WHITE)], false);
    let mask = d.create(f, NodeKind::Frame, "Mask", 50.0, 10.0, 80.0, 20.0).unwrap();
    let shape = d.create(mask, NodeKind::Rectangle, "Shape", 5.0, 0.0, 20.0, 20.0).unwrap();
    d.get_mut(shape).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    let n = d.get_mut(mask).unwrap();
    (n.fills, n.clip, n.is_mask, n.mask_type) = (vec![], true, true, figcraft_doc::MaskType::Vector);
    let content = d.create(f, NodeKind::Rectangle, "Content", 50.0, 10.0, 80.0, 20.0).unwrap();
    d.get_mut(content).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    assert_eq!(export_bounds(&d, f).unwrap().x1, 75.0);
}
