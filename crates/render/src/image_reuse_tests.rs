//! An image is decoded from its bytes as few times as the cache allows: a smaller copy for the
//! canvas comes from a larger one already decoded (an export's copy is still exact), and an image's
//! opacity is remembered once it has been seen in full. Adjustments looked up in the table of
//! colours met give what computing them gives.

use std::sync::Arc;

use figcraft_color::{ColorProfile, ImageFilters, ImageScaleMode, Paint, PaintKind};
use figcraft_doc::ImageData;
use tiny_skia::Pixmap;

use super::*;

/// A `w` × `h` PNG with fine stripes and a gradient, as image data under no other test's key.
fn striped(w: u32, h: u32) -> (Vec<u8>, ImageData) {
    let img = image::RgbaImage::from_fn(w, h, |x, y| {
        let v = if (x / 2 + y / 3) % 2 == 0 { 230 } else { 20 };
        image::Rgba([v, (x * 255 / w) as u8, (y * 255 / h) as u8, 255])
    });
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let data = ImageData::new(Arc::new(png.clone()), w, h);
    (png, data)
}

fn filters() -> ImageFilters {
    ImageFilters { exposure: 0.3, contrast: 0.2, saturation: -0.4, ..ImageFilters::default() }
}

#[test]
fn a_smaller_copy_is_made_from_a_larger_one_without_decoding_again() {
    let hash = "reuse-smaller";
    let (png, data) = striped(1200, 800);
    let f = filters();
    let large = images::shown(hash, Some(&data), &f, ColorProfile::Srgb, 600.0).unwrap();
    let small = images::shown(hash, Some(&data), &f, ColorProfile::Srgb, 150.0).unwrap();
    assert_eq!(crate::image_stats::decodes_of(hash), 1, "the smaller copy decoded the image again");
    assert!(small.width() < large.width() && small.height() < large.height());

    // It has the size of a copy decoded at that size, and its pixels on average: averaged twice,
    // fine stripes land a little differently on the pixels than averaged once.
    let (mut direct, _) = images::decode_within(&png, ColorProfile::Srgb, 16_384, u64::MAX).unwrap();
    images::apply_filters(&mut direct, &f);
    let (dw, dh) = images::thumbnail_size(direct.width(), direct.height(), small.width().max(small.height())).unwrap();
    assert_eq!((small.width(), small.height()), (dw, dh));
    let direct = images::thumbnail_u8((direct.width(), direct.height()), (dw, dh), false, direct.data().to_vec()).unwrap();
    let mean = small.data().iter().zip(&direct).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>() / direct.len() as f64;
    assert!(mean <= 2.0, "the copy is {mean:.2} levels off a copy decoded at that size on average");
}

#[test]
fn a_shadowed_image_is_looked_at_in_full_once() {
    let hash = "reuse-opaque";
    let (_, data) = striped(900, 600);
    let mut d = figcraft_doc::Document::new("opaque");
    d.images.insert(hash.into(), data);
    let PaintKind::Image(img) = Paint::image(hash, ImageScaleMode::Fill).kind else { panic!("not an image paint") };
    assert!(paint::fills_box_opaque(&d, &img, 90.0, 60.0));
    images::forget(hash);
    assert!(paint::fills_box_opaque(&d, &img, 90.0, 60.0), "the answer changed once the image left the cache");
    assert_eq!(crate::image_stats::decodes_of(hash), 1, "the image was decoded in full again for its opacity");
}

#[test]
fn adjustments_from_the_table_of_colours_are_the_ones_computed() {
    // Over the table's threshold, with many repeated colours, many unique ones and partial alpha.
    let (w, h) = (400u32, 300u32);
    let mut p = Pixmap::new(w, h).unwrap();
    for (i, px) in p.data_mut().as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let i = i as u32;
        let a = if i.is_multiple_of(7) { 128 } else { 255 } as u32;
        let c = |v: u32| ((v % 256) * a / 255) as u8;
        *px = if i.is_multiple_of(3) { [c(40), c(90), c(200), a as u8] } else { [c(i), c(i / 3), c(i / 11), a as u8] };
    }
    let f = filters();
    let mut by_table = p.clone();
    images::apply_filters(&mut by_table, &f);
    let one_by_one = images::adjusted_one_by_one(&p, &f);
    assert_eq!(by_table.data(), one_by_one.data());
    assert_ne!(by_table.data(), p.data(), "the adjustments changed nothing");
}

#[test]
fn an_export_stays_exact_after_the_canvas_showed_a_larger_copy() {
    let hash = "reuse-exact";
    let (png, data) = striped(1200, 800);
    let f = filters();
    images::shown(hash, Some(&data), &f, ColorProfile::Srgb, 600.0).unwrap();
    let exported = images::filtered(hash, Some(&data), &f, ColorProfile::Srgb, 150.0).unwrap();
    let (mut direct, _) = images::decode_within(&png, ColorProfile::Srgb, 16_384, u64::MAX).unwrap();
    images::apply_filters(&mut direct, &f);
    let side = exported.width().max(exported.height());
    let (dw, dh) = images::thumbnail_size(direct.width(), direct.height(), side).unwrap();
    let direct = images::thumbnail_u8((direct.width(), direct.height()), (dw, dh), false, direct.data().to_vec()).unwrap();
    assert_eq!(exported.data(), &direct[..], "an export's copy depends on what the canvas showed before");
}

#[test]
fn an_export_passes_by_a_canvas_copy_under_the_same_key() {
    // Smaller than every display side, so the canvas and an export ask for the same side (50).
    let hash = "reuse-same-key";
    let (png, data) = striped(200, 120);
    let f = filters();
    images::shown(hash, Some(&data), &f, ColorProfile::Srgb, 100.0).unwrap();
    let shown = images::shown(hash, Some(&data), &f, ColorProfile::Srgb, 40.0).unwrap();
    let exported = images::filtered(hash, Some(&data), &f, ColorProfile::Srgb, 40.0).unwrap();
    assert_eq!((shown.width(), shown.height()), (exported.width(), exported.height()), "not the same key");
    let (mut direct, _) = images::decode_within(&png, ColorProfile::Srgb, 16_384, u64::MAX).unwrap();
    images::apply_filters(&mut direct, &f);
    let (dw, dh) = images::thumbnail_size(direct.width(), direct.height(), exported.width().max(exported.height())).unwrap();
    let direct = images::thumbnail_u8((direct.width(), direct.height()), (dw, dh), false, direct.data().to_vec()).unwrap();
    assert_ne!(shown.data(), &direct[..], "the canvas copy is exact: this test shows nothing");
    assert_eq!(exported.data(), &direct[..], "an export took the canvas's averaged copy");
}

#[test]
fn an_exported_fit_image_passes_by_the_border_the_canvas_padded() {
    // A Fit image leaves part of its box bare, so it draws padded. In a 200 × 200 box it shows
    // 200 px wide at scale 1: first 100 px on the canvas, then 40 px on the canvas and in an
    // export, which ask for the same side (50).
    let hash = "reuse-padded";
    let (png, data) = striped(200, 120);
    let mut d = figcraft_doc::Document::new("padded");
    d.images.insert(hash.into(), data);
    let paint = Paint::image(hash, ImageScaleMode::Fit);
    let pixmap = |scale: f64, preview: bool| match paint::prepare_at(&paint, 200.0, 200.0, scale, &d, 0.0, preview) {
        Some(paint::Prepared::Pattern { pixmap, .. }) => pixmap,
        _ => panic!("the image didn't draw as a pattern"),
    };
    pixmap(0.5, true);
    let shown = pixmap(0.2, true);
    let exported = pixmap(0.2, false);
    assert_eq!((shown.width(), shown.height()), (exported.width(), exported.height()), "not the same key");
    let (direct, _) = images::decode_within(&png, ColorProfile::Srgb, 16_384, u64::MAX).unwrap();
    let side = exported.width().max(exported.height()) - 2;
    let (dw, dh) = images::thumbnail_size(direct.width(), direct.height(), side).unwrap();
    let small = images::thumbnail_u8((direct.width(), direct.height()), (dw, dh), false, direct.data().to_vec()).unwrap();
    let direct = images::pad(&Pixmap::from_vec(small, tiny_skia::IntSize::from_wh(dw, dh).unwrap()).unwrap()).unwrap();
    assert_ne!(shown.data(), direct.data(), "the canvas copy is exact: this test shows nothing");
    assert_eq!(exported.data(), direct.data(), "an export drew the border the canvas padded");
}
