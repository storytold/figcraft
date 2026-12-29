//! Animated GIFs: frames and their timing, the caps on decoding, junk input, and the first frame
//! everywhere but the presenter.

use std::sync::Arc;

use figcraft_color::{ColorProfile, ImageFilters, ImageScaleMode, Paint};
use figcraft_doc::{Document, ImageData, NodeKind};
use image::codecs::gif::{GifEncoder, Repeat};
use image::{Delay, Frame, RgbaImage};

use crate::images::{self, MAX_FRAMES};

const RED: [u8; 4] = [255, 0, 0, 255];
const GREEN: [u8; 4] = [0, 255, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// A synthetic animated GIF: one solid `w`×`h` frame per (colour, delay in ms).
fn gif(frames: &[([u8; 4], u32)], w: u32, h: u32) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new(&mut out);
        enc.set_repeat(Repeat::Infinite).unwrap();
        let frames =
            frames.iter().map(|(c, ms)| Frame::from_parts(RgbaImage::from_pixel(w, h, image::Rgba(*c)), 0, 0, Delay::from_numer_denom_ms(*ms, 1)));
        enc.encode_frames(frames).unwrap();
    }
    out
}

fn data(bytes: Vec<u8>) -> ImageData {
    ImageData::new(Arc::new(bytes), 4, 4)
}

#[test]
fn frames_keep_their_delays_and_loop() {
    let bytes = gif(&[(RED, 100), (GREEN, 200), (BLUE, 0)], 4, 4);
    let frames = images::decode_frames(&bytes).unwrap();
    let secs: Vec<f64> = frames.iter().map(|f| f.1).collect();
    assert_eq!(secs, vec![0.1, 0.2, 0.1], "a 0 ms delay plays as 100 ms");
    let a = images::animation("gif-timing", Some(&data(bytes)), &ImageFilters::default(), ColorProfile::Srgb).unwrap();
    assert_eq!(a.len(), 3);
    let at = |t: f64| {
        let (i, next) = a.at(t);
        (i, (next * 1000.0).round())
    };
    assert_eq!(at(0.0), (0, 100.0));
    assert_eq!(at(0.15), (1, 150.0));
    assert_eq!(at(0.35), (2, 50.0));
    assert_eq!(at(0.45), (0, 50.0), "loops after 400 ms");
    assert_eq!(at(f64::NAN), (0, 100.0));
}

#[test]
fn stills_and_junk_never_animate() {
    let still = gif(&[(RED, 100)], 4, 4);
    assert!(images::decode_frames(&still).is_none(), "one frame is a still");
    let png = crate::encode_png(&tiny_skia::Pixmap::new(2, 2).unwrap()).unwrap();
    assert!(images::decode_frames(&png).is_none());
    let moving = gif(&[(RED, 100), (GREEN, 100)], 8, 8);
    for n in 0..moving.len() {
        // Every truncation decodes to something or nothing, never a panic.
        let _ = images::decode_frames(&moving[..n]);
        let _ = images::decode(&moving[..n]);
    }
    let mut junk = b"GIF89a".to_vec();
    junk.extend((0..200u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8));
    assert!(images::decode_frames(&junk).is_none());
}

#[test]
fn decoding_is_capped() {
    let many: Vec<([u8; 4], u32)> = (0..MAX_FRAMES + 5).map(|i| (if i % 2 == 0 { RED } else { GREEN }, 100)).collect();
    assert_eq!(images::decode_frames(&gif(&many, 1, 1)).unwrap().len(), MAX_FRAMES);
    // A canvas so big that one frame is past the byte cap doesn't play (its first frame is still
    // the image, where the renderer can decode it).
    let mut huge = gif(&[(RED, 100), (GREEN, 100)], 1, 1);
    huge[6..10].copy_from_slice(&[0x28, 0x23, 0x28, 0x23]);
    assert!(images::decode_frames(&huge).is_none());
}

#[test]
fn a_large_partial_frame_plays_when_two_whole_frames_fit() {
    // Canvas 4000 x 3000 (48 MB a frame, two fit the cap) with a 3500 x 2800 second frame: the
    // decoder's canvas, composited output and partial frame together need more than the cap.
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new(&mut out);
        enc.set_repeat(Repeat::Infinite).unwrap();
        let frame = |w, h, c| Frame::from_parts(RgbaImage::from_pixel(w, h, image::Rgba(c)), 0, 0, Delay::from_numer_denom_ms(100, 1));
        enc.encode_frames([frame(4000, 3000, RED), frame(3500, 2800, GREEN)]).unwrap();
    }
    assert_eq!(images::decode_frames(&out).map(|f| f.len()), Some(2));
}

#[test]
fn the_first_frame_draws_unless_time_moves_on() {
    let mut d = Document::new("t");
    let page = d.add_page("Page 1");
    let id = d.create(page, NodeKind::Rectangle, "GIF", 0.0, 0.0, 4.0, 4.0).unwrap();
    let bytes = gif(&[(RED, 100), (GREEN, 100)], 4, 4);
    let hash = "gif-first-frame".to_string();
    d.images.insert(hash.clone(), data(bytes));
    d.get_mut(id).unwrap().fills = vec![Paint::image(hash, ImageScaleMode::Fill)];
    let centre = |p: tiny_skia::Pixmap| {
        let c = p.pixel(2, 2).unwrap();
        [c.red(), c.green(), c.blue()]
    };
    assert_eq!(centre(crate::render_node(&d, id, 1.0).unwrap()), [255, 0, 0], "exports and the canvas: the first frame");
    assert_eq!(
        centre(crate::render_node_at(&d, id, 1.0, crate::Live { time: 0.15, pointer: None }).unwrap()),
        [0, 255, 0],
        "the presenter, 150 ms in"
    );
    let (frame, next) = images::animation_clock(&d, page, 0.15).unwrap();
    assert!(frame != images::animation_clock(&d, page, 0.05).unwrap().0 && (next - 0.05).abs() < 1e-9);
    d.get_mut(id).unwrap().visible = false;
    assert!(images::animation_clock(&d, page, 0.15).is_none(), "hidden layers don't keep the presenter awake");
}

/// A pattern plays the GIF in its source, wherever that lies, so the frame it fills has a clock
/// too; patterns that draw each other don't keep it looking.
#[test]
fn a_gif_in_a_pattern_source_moves_the_clock_of_the_layer_it_fills() {
    let mut d = Document::new("t");
    let page = d.add_page("Page 1");
    let mut rect = |d: &mut Document, x: f64| d.create(page, NodeKind::Rectangle, "R", x, 0.0, 4.0, 4.0).unwrap();
    let (gif_layer, between, filled) = (rect(&mut d, 0.0), rect(&mut d, 10.0), rect(&mut d, 20.0));
    let hash = "gif-in-pattern".to_string();
    d.images.insert(hash.clone(), data(gif(&[(RED, 100), (GREEN, 100)], 4, 4)));
    d.get_mut(gif_layer).unwrap().fills = vec![Paint::image(hash, ImageScaleMode::Fill)];
    d.get_mut(between).unwrap().fills = vec![Paint::pattern(gif_layer.0), Paint::pattern(filled.0)];
    d.get_mut(filled).unwrap().fills = vec![Paint::pattern(between.0)];
    let clock = |d: &Document, t| images::animation_clock(d, filled, t);
    let (frame, next) = clock(&d, 0.15).expect("it moves");
    assert!(frame != clock(&d, 0.05).unwrap().0 && (next - 0.05).abs() < 1e-9);
    d.get_mut(filled).unwrap().fills[0].visible = false;
    assert!(clock(&d, 0.15).is_none(), "a hidden pattern doesn't");
}

#[test]
fn a_frame_descriptor_bigger_than_the_canvas_is_refused_before_it_is_allocated() {
    // A 4 × 4 canvas whose first frame descriptor claims 16,383 × 16,383 (a gigabyte of RGBA):
    // the decoder's limits refuse the frame buffer instead of allocating it.
    let mut bytes = gif(&[(RED, 100), (GREEN, 100)], 4, 4);
    let at = bytes.windows(9).position(|w| w == [0x2c, 0, 0, 0, 0, 4, 0, 4, 0]).expect("an image descriptor for a 4 × 4 frame");
    let (w, h) = ((16_383u16).to_le_bytes(), (16_383u16).to_le_bytes());
    bytes[at + 5..at + 9].copy_from_slice(&[w[0], w[1], h[0], h[1]]);
    let start = std::time::Instant::now();
    assert!(images::decode_frames(&bytes).is_none());
    assert!(start.elapsed() < std::time::Duration::from_secs(5), "{:?}", start.elapsed());
}

#[test]
fn animated_gif_preserves_alpha_and_converts_to_display_p3() {
    let bytes = gif(&[([0, 0, 0, 0], 100), (RED, 100)], 4, 4);
    let frames = images::decode_frames(&bytes).unwrap();
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[0].0.pixel(2, 2).unwrap().alpha(), 0);
    assert_eq!(frames[1].0.pixel(2, 2).unwrap().alpha(), 255);

    let anim = images::animation("gif-alpha-p3", Some(&data(bytes)), &ImageFilters::default(), ColorProfile::DisplayP3).unwrap();
    assert_eq!(anim.len(), 2);
    let mut d = Document::new("t");
    d.color_profile = ColorProfile::DisplayP3;
    let page = d.add_page("Page 1");
    let id = d.create(page, NodeKind::Rectangle, "GIF", 0.0, 0.0, 4.0, 4.0).unwrap();
    let p3_bytes = gif(&[([0, 0, 0, 0], 100), (RED, 100)], 4, 4);
    d.images.insert("gif-alpha-p3-doc".to_string(), data(p3_bytes));
    d.get_mut(id).unwrap().fills = vec![Paint::image("gif-alpha-p3-doc", ImageScaleMode::Fill)];
    let f0 = crate::render_node(&d, id, 1.0).unwrap();
    assert_eq!(f0.pixel(2, 2).unwrap().alpha(), 0);
    let f1 = crate::render_node_at(&d, id, 1.0, crate::Live { time: 0.15, pointer: None }).unwrap();
    let px = f1.pixel(2, 2).unwrap();
    assert!(px.red() < 250 && px.green() > 30 && px.alpha() == 255, "converted to P3: {px:?}");
}

#[test]
fn zero_size_gif_is_refused() {
    let mut bytes = gif(&[(RED, 100), (GREEN, 100)], 4, 4);
    bytes[6..10].copy_from_slice(&[0, 0, 0, 0]);
    assert!(images::dimensions(&bytes).is_none());
    assert!(images::decode(&bytes).is_none());
    assert!(images::decode_frames(&bytes).is_none());
}
