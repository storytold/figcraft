//! Video fills: a clip made here (H.264 in an MP4) reads as a video, shows its first frame and
//! plays its frames in order, looping.

use std::sync::Arc;

use crate::video::{Clip, Player, poster, test_clip};

const SIDE: u32 = 32;

fn clip(lumas: &[u8]) -> Vec<u8> {
    test_clip(lumas).unwrap()
}

/// The grey a frame shows (its first pixel's red).
fn grey(p: &crate::video::Picture) -> u8 {
    p.rgba[0]
}

#[test]
fn a_clip_reads_as_a_video_of_its_size_and_an_image_does_not() {
    let bytes = clip(&[40, 200]);
    assert_eq!(crate::video::size(&bytes), Some((SIDE, SIDE)));
    let mut doc = figcraft_doc::Document::new("v");
    let (_, w, h) = crate::add_image(&mut doc, bytes).unwrap();
    assert_eq!((w, h), (SIDE, SIDE), "a video is placed at its own size");
    assert!(crate::video::size(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").is_none());
    // A HEIF photo starts as a movie does, with no video track.
    assert!(poster(b"\0\0\0\x18ftypheic\0\0\0\0mif1heic").is_none());
}

#[test]
fn the_poster_is_the_first_frame_and_playing_goes_through_the_frames_and_loops() {
    let bytes = clip(&[30, 220, 120, 70]);
    let first = poster(&bytes).unwrap();
    assert_eq!((first.width, first.height), (SIDE, SIDE));
    let mut p = Player::new(Clip::open(Arc::new(bytes)).unwrap()).unwrap();
    let at = |p: &mut Player, t: f64| grey(&p.frame_at(t).unwrap());
    let shown: Vec<u8> = [0.0, 0.12, 0.25, 0.35].iter().map(|t| at(&mut p, *t)).collect();
    assert!(shown[0].abs_diff(grey(&first)) <= 3, "the poster is the frame at the start: {shown:?}");
    // In the order they were made: dark, light, mid, darker.
    assert!(shown[0] < shown[3] && shown[3] < shown[2] && shown[2] < shown[1], "{shown:?}");
    // Past its end the clip starts again, and going back decodes from the start.
    assert!(at(&mut p, 0.41).abs_diff(shown[0]) <= 3);
    assert!(at(&mut p, 0.15).abs_diff(shown[1]) <= 3);
    let (secs, frame) = p.clip().timing();
    assert!((secs - 0.4).abs() < 1e-9 && (frame - 0.1).abs() < 1e-9);
}

#[test]
fn a_damaged_clip_is_not_a_video() {
    let mut bytes = clip(&[40, 200]);
    bytes.truncate(bytes.len() / 3);
    assert!(poster(&bytes).is_none_or(|p| p.width == SIDE));
    assert!(Clip::open(Arc::new(b"\0\0\0\x08ftypisom".to_vec())).is_none());
}
