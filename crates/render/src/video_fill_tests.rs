//! Video fills: the first frame everywhere, the presenter plays the clip, and its clock says when
//! the next frame is due.

use figcraft_color::{ImageScaleMode, Paint};
use figcraft_doc::{Document, NodeKind};

use crate::images;

/// The grey at the centre of `p`.
fn centre(p: &tiny_skia::Pixmap) -> u8 {
    p.pixel(16, 16).unwrap().red()
}

#[test]
fn a_video_fill_shows_its_first_frame_and_plays_in_the_presenter() {
    shows_its_first_frame_and_plays(figcraft_format::video::test_clip(&[30, 220, 120]).unwrap());
}

#[test]
fn an_av1_webm_fill_shows_its_first_frame_and_plays_in_the_presenter() {
    shows_its_first_frame_and_plays(figcraft_format::video::test_webm(&[30, 220, 120]).unwrap());
}

/// `bytes`, a clip of a dark, a light and a mid grey frame at 10 frames a second, fills a layer.
fn shows_its_first_frame_and_plays(bytes: Vec<u8>) {
    let mut d = Document::new("t");
    let page = d.add_page("Page 1");
    let id = d.create(page, NodeKind::Rectangle, "Video", 0.0, 0.0, 32.0, 32.0).unwrap();
    let (hash, w, h) = figcraft_format::add_image(&mut d, bytes).unwrap();
    assert_eq!((w, h), (32, 32));
    assert!(images::is_video(&hash, d.images.get(&hash)), "the layers panel marks it with the video icon");
    d.get_mut(id).unwrap().fills = vec![Paint::image(hash, ImageScaleMode::Fill)];

    let still = centre(&crate::render_node(&d, id, 1.0).unwrap());
    assert!(still < 60, "exports and the canvas show the first frame: {still}");
    let playing = centre(&crate::render_node_at(&d, id, 1.0, crate::Live { time: 0.15, pointer: None }).unwrap());
    assert!(playing > 180, "the presenter, 150 ms in, shows the second frame: {playing}");
    let looped = centre(&crate::render_node_at(&d, id, 1.0, crate::Live { time: 0.32, pointer: None }).unwrap());
    assert!(looped.abs_diff(still) <= 3, "past its end the clip starts again: {looped}");

    let (frame, next) = images::animation_clock(&d, page, 0.15).unwrap();
    assert!(frame != images::animation_clock(&d, page, 0.05).unwrap().0, "the clock moves with the frames");
    assert!(next > 0.0 && next <= 0.1, "the next frame is due within a frame: {next}");
    d.get_mut(id).unwrap().visible = false;
    assert!(images::animation_clock(&d, page, 0.15).is_none(), "hidden layers don't keep the presenter awake");
}
