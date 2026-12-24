//! Video fills: a clip made here (H.264 in an MP4, AV1, VP9 or VP8 in a WebM) reads as a video, shows its
//! first frame and plays its frames in order, looping; a WebM that can't be decoded says why.

use std::sync::Arc;

use craft_video::frame::{ColorFamily, Plane, Samples, Subsampling, VideoFrame};

use crate::video::{Clip, Player, poster, rgba, test_clip, test_mkv, test_vp8_webm, test_vp9_webm, test_webm};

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

#[test]
fn an_av1_webm_is_placed_at_its_size_with_its_first_frame() {
    let bytes = test_webm(&[40, 200]).unwrap();
    assert!(crate::video::looks_like_movie(&bytes));
    assert_eq!(crate::video::size(&bytes), Some((SIDE, SIDE)));
    assert_eq!(crate::video::webm_size(&bytes), Some(Ok((SIDE, SIDE))));
    let mut doc = figcraft_doc::Document::new("v");
    let (hash, w, h) = crate::add_image(&mut doc, bytes.clone()).unwrap();
    assert_eq!((w, h), (SIDE, SIDE), "a WebM is placed at its own size");
    assert_eq!(doc.images[&hash].bytes().as_deref().map(Vec::as_slice), Some(bytes.as_slice()), "the file is kept as it came");
    let first = poster(&bytes).unwrap();
    assert_eq!((first.width, first.height), (SIDE, SIDE));
    // Luma 40 of the limited range the clip is tagged with is this grey, the second frame's far lighter.
    let dark = ((40.0 - 16.0) * 255.0 / 219.0_f64).round() as u8;
    assert!(grey(&first).abs_diff(dark) <= 4, "the poster is the first frame: {}", grey(&first));
}

#[test]
fn an_av1_webm_plays_its_frames_in_order_and_loops() {
    let bytes = test_webm(&[30, 220, 120, 70]).unwrap();
    let mut p = Player::new(Clip::open(Arc::new(bytes)).unwrap()).unwrap();
    let at = |p: &mut Player, t: f64| grey(&p.frame_at(t).unwrap());
    let shown: Vec<u8> = [0.0, 0.12, 0.25, 0.35].iter().map(|t| at(&mut p, *t)).collect();
    assert!(shown[0] < shown[3] && shown[3] < shown[2] && shown[2] < shown[1], "{shown:?}");
    assert!(at(&mut p, 0.41).abs_diff(shown[0]) <= 3, "past its end the clip starts again");
    assert!(at(&mut p, 0.15).abs_diff(shown[1]) <= 3, "going back decodes from the start");
    // Its blocks carry no durations: each frame lasts until the next, the last one as long.
    let (secs, frame) = p.clip().timing();
    assert!((secs - 0.4).abs() < 1e-9 && (frame - 0.1).abs() < 1e-9, "{secs} {frame}");
}

/// A WebM whose one track is `codec_id` video holding `frames`.
fn webm_of(codec_id: &str, frames: Vec<Vec<u8>>) -> Vec<u8> {
    test_mkv(codec_id, Vec::new(), (SIDE, SIDE), frames.into_iter().map(|f| (f, true))).unwrap()
}

#[test]
fn a_vp9_webm_is_placed_at_its_size_with_its_first_frame() {
    let bytes = test_vp9_webm(&[40, 200]).unwrap();
    assert!(crate::video::looks_like_movie(&bytes));
    assert_eq!(crate::video::size(&bytes), Some((SIDE, SIDE)));
    assert_eq!(crate::video::webm_size(&bytes), Some(Ok((SIDE, SIDE))));
    let mut doc = figcraft_doc::Document::new("v");
    let (hash, w, h) = crate::add_image(&mut doc, bytes.clone()).unwrap();
    assert_eq!((w, h), (SIDE, SIDE), "a VP9 WebM is placed at its own size");
    assert_eq!(doc.images[&hash].bytes().as_deref().map(Vec::as_slice), Some(bytes.as_slice()), "the file is kept as it came");
    let first = poster(&bytes).unwrap();
    assert_eq!((first.width, first.height), (SIDE, SIDE));
    let dark = ((40.0 - 16.0) * 255.0 / 219.0_f64).round() as u8;
    assert!(grey(&first).abs_diff(dark) <= 6, "the poster is the first frame: {}", grey(&first));
}

#[test]
fn a_vp9_webm_plays_its_frames_in_order_and_loops() {
    let bytes = test_vp9_webm(&[30, 220, 120, 70]).unwrap();
    let mut p = Player::new(Clip::open(Arc::new(bytes)).unwrap()).unwrap();
    let at = |p: &mut Player, t: f64| grey(&p.frame_at(t).unwrap());
    let shown: Vec<u8> = [0.0, 0.12, 0.25, 0.35].iter().map(|t| at(&mut p, *t)).collect();
    assert!(shown[0] < shown[3] && shown[3] < shown[2] && shown[2] < shown[1], "{shown:?}");
    assert!(at(&mut p, 0.41).abs_diff(shown[0]) <= 3, "past its end the clip starts again");
    assert!(at(&mut p, 0.15).abs_diff(shown[1]) <= 3, "going back decodes from the start");
    let (secs, frame) = p.clip().timing();
    assert!((secs - 0.4).abs() < 1e-9 && (frame - 0.1).abs() < 1e-9, "{secs} {frame}");
}

#[test]
fn a_truncated_or_junk_vp9_webm_is_refused_without_a_panic() {
    // Junk where the frames should be: the track opens, but no frame decodes.
    let junk = webm_of("V_VP9", vec![vec![0x82, 0x49, 0x83, 0x42, 0], vec![0xff; 64], Vec::new()]);
    assert!(poster(&junk).is_none());
    let reason = crate::video::webm_size(&junk).unwrap().unwrap_err();
    assert!(reason.contains("WebM") && reason.contains("first frame"), "{reason}");
    let mut doc = figcraft_doc::Document::new("v");
    assert!(crate::add_image(&mut doc, junk).is_err());
    assert!(doc.images.is_empty());
    // Cut short at any length: refused, never a panic; what is left still plays without one.
    let whole = test_vp9_webm(&[40, 200, 90]).unwrap();
    for len in 0..whole.len() {
        let cut = &whole[..len];
        assert!(!matches!(crate::video::webm_size(cut), Some(Ok(_))), "cut at {len} of {} is placed", whole.len());
        let _ = poster(cut);
        if let Some(clip) = Clip::open(Arc::new(cut.to_vec()))
            && let Some(mut p) = Player::new(clip)
        {
            let _ = (p.frame_at(0.0), p.frame_at(0.25), p.frame_at(0.05));
        }
    }
    // Cut inside its last frame: the first frames are whole and decode, but the file is refused.
    let mut cut = whole;
    cut.truncate(cut.len() - 100);
    assert!(poster(&cut).is_some(), "its first frame is intact");
    let reason = crate::video::webm_size(&cut).unwrap().unwrap_err();
    assert!(reason.contains("cut short"), "{reason}");
    assert!(crate::add_image(&mut figcraft_doc::Document::new("v"), cut).is_err());
}

#[test]
fn a_vp8_webm_is_placed_at_its_size_with_its_first_frame_and_plays_looping() {
    let bytes = test_vp8_webm(&[30, 220, 120, 70]).unwrap();
    assert!(crate::video::looks_like_movie(&bytes));
    assert_eq!(crate::video::size(&bytes), Some((SIDE, SIDE)));
    assert_eq!(crate::video::webm_size(&bytes), Some(Ok((SIDE, SIDE))));
    let mut doc = figcraft_doc::Document::new("v");
    let (hash, w, h) = crate::add_image(&mut doc, bytes.clone()).unwrap();
    assert_eq!((w, h), (SIDE, SIDE), "a VP8 WebM is placed at its own size");
    assert_eq!(doc.images[&hash].bytes().as_deref().map(Vec::as_slice), Some(bytes.as_slice()), "the file is kept as it came");
    let first = poster(&bytes).unwrap();
    assert_eq!((first.width, first.height), (SIDE, SIDE));
    let mut p = Player::new(Clip::open(Arc::new(bytes)).unwrap()).unwrap();
    let at = |p: &mut Player, t: f64| grey(&p.frame_at(t).unwrap());
    let shown: Vec<u8> = [0.0, 0.12, 0.25, 0.35].iter().map(|t| at(&mut p, *t)).collect();
    assert!(shown[0].abs_diff(grey(&first)) <= 3, "the poster is the frame at the start: {shown:?}");
    assert!(shown[0] < shown[3] && shown[3] < shown[2] && shown[2] < shown[1], "{shown:?}");
    assert!(at(&mut p, 0.41).abs_diff(shown[0]) <= 3, "past its end the clip starts again");
    assert!(at(&mut p, 0.15).abs_diff(shown[1]) <= 3, "going back decodes from the start");
}

#[test]
fn a_junk_or_truncated_vp8_webm_is_refused_with_a_reason() {
    // Junk where the frames should be: the track opens, but no frame decodes.
    let junk = webm_of("V_VP8", vec![vec![0; 16]]);
    assert!(poster(&junk).is_none());
    let reason = crate::video::webm_size(&junk).unwrap().unwrap_err();
    assert!(reason.contains("WebM"), "{reason}");
    let mut doc = figcraft_doc::Document::new("v");
    assert!(crate::add_image(&mut doc, junk).is_err());
    // Cut short at any length: refused, never a panic.
    let whole = test_vp8_webm(&[40, 200]).unwrap();
    for len in 0..whole.len() {
        let cut = &whole[..len];
        assert!(!matches!(crate::video::webm_size(cut), Some(Ok(_))), "cut at {len} of {} is placed", whole.len());
        let _ = poster(cut);
    }
    // Cut inside its last frame: refused, though its first frame is whole.
    let mut cut = whole;
    cut.truncate(cut.len() - 20);
    assert!(poster(&cut).is_some(), "its first frame is intact");
    let reason = crate::video::webm_size(&cut).unwrap().unwrap_err();
    assert!(reason.contains("cut short"), "{reason}");
    assert!(crate::add_image(&mut doc, cut).is_err());
    assert!(doc.images.is_empty());
}

#[test]
fn a_damaged_webm_is_refused_with_a_reason() {
    let mut cut = test_webm(&[40, 200]).unwrap();
    cut.truncate(24);
    assert!(crate::video::webm_size(&cut).is_some_and(|r| r.is_err()));
    let mut doc = figcraft_doc::Document::new("v");
    assert!(crate::add_image(&mut doc, cut).is_err());
    // Not a WebM: nothing to say here.
    assert!(crate::video::webm_size(&clip(&[40])).is_none());
}

/// A `side` × `side` frame of `family` whose planes hold `samples` (one per plane), kept in 16
/// bits as the AV1 decoder keeps them, at `depth` bits, its range `full` or limited.
fn frame(family: ColorFamily, samples: &[u16], depth: u8, full: bool) -> VideoFrame {
    let side = 4;
    let planes = samples.iter().map(|v| Plane::packed(side, side, depth, Samples::U16(vec![*v; 16])).unwrap()).collect();
    let mut f = VideoFrame::new(side, side, family, Subsampling::S444, planes, None).unwrap();
    f.color.full_range = full;
    f
}

#[test]
fn gray_and_rgb_frames_show_as_well_as_ycbcr_ones() {
    // A monochrome AV1 stream decodes to gray frames: luma 40 of the limited range, and the same
    // grey at 10 bits.
    let dark = ((40.0 - 16.0) * 255.0 / 219.0_f64).round() as u8;
    for (luma, depth) in [(40, 8), (160, 10)] {
        let rgba = rgba(&frame(ColorFamily::Gray, &[luma], depth, false)).expect("a gray frame shows");
        assert_eq!(rgba.len(), 4 * 4 * 4);
        assert!(rgba[0].abs_diff(dark) <= 1 && rgba[0] == rgba[1] && rgba[1] == rgba[2] && rgba[3] == 255, "{:?}", &rgba[..4]);
    }
    // A 4:4:4 stream with the identity matrix decodes to R, G, B planes: full range as stored,
    // limited range stretched.
    let rgba_full = rgba(&frame(ColorFamily::Rgb, &[200, 100, 30], 8, true)).expect("an RGB frame shows");
    assert_eq!(&rgba_full[..4], &[200, 100, 30, 255]);
    let rgba_limited = rgba(&frame(ColorFamily::Rgb, &[235, 16, 126], 8, false)).unwrap();
    assert_eq!(&rgba_limited[..4], &[255, 0, 128, 255]);
    // A YCbCr frame kept in 16 bits still shows.
    let ycbcr = rgba(&frame(ColorFamily::YCbCr, &[40, 128, 128], 8, false)).unwrap();
    assert!(ycbcr[0].abs_diff(dark) <= 1);
}

#[test]
fn a_written_webm_plays_back_its_frames_in_order_at_their_rate() {
    use crate::video::WebmWriter;
    // Odd sides: the picture is encoded a pixel larger, its edge repeated.
    let (w, h) = (33, 17);
    let mut out = WebmWriter::new(w, h, 10).unwrap();
    assert_eq!(out.size(), (w + 1, h + 1));
    // Opaque dark, light and mid greys, then a transparent frame, which shows over white.
    for (grey, alpha) in [(40, 255), (200, 255), (120, 255), (0, 0)] {
        out.push(&[grey, grey, grey, alpha].repeat((w * h) as usize)).unwrap();
    }
    assert!(out.push(&[0; 4]).is_err(), "a frame of another size is refused");
    let bytes = out.finish().unwrap();
    assert_eq!(crate::video::webm_size(&bytes), Some(Ok((w + 1, h + 1))));
    let mut p = Player::new(Clip::open(Arc::new(bytes)).unwrap()).unwrap();
    let (secs, frame) = p.clip().timing();
    assert!((secs / frame - 4.0).abs() < 1e-6 && (frame - 0.1).abs() < 1e-6, "four frames a tenth of a second apart: {secs} {frame}");
    let shown: Vec<u8> = [0.0, 0.1, 0.2, 0.3].iter().map(|t| grey(&p.frame_at(*t).unwrap())).collect();
    assert!(shown[0] < shown[2] && shown[2] < shown[1] && shown[1] < shown[3], "{shown:?}");
    assert!(WebmWriter::new(0, 4, 10).is_err() && WebmWriter::new(4, 4, 0).is_err());
}

/// A WebM of `frames` grey 16 × 16 frames at `fps`.
fn written(frames: usize, fps: u32) -> Vec<u8> {
    let mut out = crate::video::WebmWriter::new(16, 16, fps).unwrap();
    for _ in 0..frames {
        out.push(&[90, 90, 90, 255].repeat(16 * 16)).unwrap();
    }
    out.finish().unwrap()
}

#[test]
fn a_written_webm_lasts_as_long_as_all_its_frames() {
    // One frame, a few at 10 a second, and a second at 60: the last frame's time counts too.
    for (frames, fps) in [(1, 10), (5, 10), (60, 60)] {
        let file = craft_media::matroska::open(written(frames, fps)).unwrap();
        let ticks = file.info.duration.expect("a duration");
        let secs = ticks * file.info.timestamp_scale as f64 / 1e9;
        let want = frames as f64 / f64::from(fps);
        assert!((secs - want).abs() < 0.002, "{frames} frames at {fps}: {secs} s, not {want} s");
    }
}

#[test]
fn a_written_webm_plays_a_second_at_60_and_240_frames_a_second_to_its_last_frame() {
    for fps in [60, 240] {
        // A second of dark frames, the last one light.
        let mut out = crate::video::WebmWriter::new(16, 16, fps).unwrap();
        for i in 0..fps {
            let grey = if i + 1 == fps { 220 } else { 30 };
            out.push(&[grey, grey, grey, 255].repeat(16 * 16)).unwrap();
        }
        let mut p = Player::new(Clip::open(Arc::new(out.finish().unwrap())).unwrap()).unwrap();
        let (secs, frame) = p.clip().timing();
        assert!((secs - 1.0).abs() < 1e-6 && (frame * f64::from(fps) - 1.0).abs() < 1e-6, "{fps} fps: loops after {secs} s, {frame} s a frame");
        // Halfway through the last frame it shows, not the first frame of the next loop.
        let last = grey(&p.frame_at(1.0 - 0.5 / f64::from(fps)).unwrap());
        let before = grey(&p.frame_at(1.0 - 1.5 / f64::from(fps)).unwrap());
        assert!(last > before + 100, "{fps} fps: the last frame shows at its time: {before} then {last}");
    }
}

#[test]
fn a_written_webm_keeps_saturated_colours_in_a_small_picture() {
    // Below 720 lines, where a matrix the stream doesn't signal would shift these colours.
    let colours: [[u8; 3]; 4] = [[220, 30, 30], [30, 200, 40], [30, 50, 220], [240, 200, 20]];
    let mut out = crate::video::WebmWriter::new(32, 32, 10).unwrap();
    for [r, g, b] in colours {
        out.push(&[r, g, b, 255].repeat(32 * 32)).unwrap();
    }
    let mut p = Player::new(Clip::open(Arc::new(out.finish().unwrap())).unwrap()).unwrap();
    for (i, want) in colours.iter().enumerate() {
        let shown = p.frame_at(i as f64 * 0.1 + 0.01).unwrap();
        let got = &shown.rgba[16 * 32 * 4 + 16 * 4..][..3];
        assert!(got.iter().zip(want).all(|(g, w)| g.abs_diff(*w) <= 12), "frame {i}: {got:?}, not {want:?}");
    }
}

/// An export whose length isn't a whole number of frames: the frames sit one frame apart in the
/// order they were pushed, and only the last one shown is cut, so the video ends at its length.
#[test]
fn an_encoded_video_shows_its_frames_in_order_and_ends_at_its_length() {
    let mut enc = crate::video::Mp4Encoder::new(4, 4, 10).unwrap();
    for l in [0u8, 60, 120, 180, 240] {
        enc.push(&[l, l, l, 255].repeat(16)).unwrap();
    }
    let bytes = enc.finish(450).unwrap();
    let file = craft_media::isobmff::open(&bytes).unwrap();
    let track = &file.tracks[file.track_of_kind(craft_media::isobmff::TrackKind::Video).unwrap()];
    assert_eq!(track.timescale, 10_000, "a millisecond is a whole number of ticks");
    let mut shown: Vec<(i64, u32)> = track.samples.iter().map(|s| (s.pts, s.duration)).collect();
    shown.sort_unstable();
    assert_eq!(shown, vec![(0, 1000), (1000, 1000), (2000, 1000), (3000, 1000), (4000, 500)]);
    // Played back, the frames come in the order they were pushed.
    let mut player = Player::new(Clip::open(Arc::new(bytes)).unwrap()).unwrap();
    let greys: Vec<u8> = [0.0, 0.1, 0.2, 0.3, 0.42].iter().map(|t| grey(&player.frame_at(*t).unwrap())).collect();
    assert!(greys.windows(2).all(|w| w[0] < w[1]), "{greys:?}");
}

/// One `track` of a `wav` file in a soundtrack over `ms` of the timeline, as `codec`.
fn soundtrack(wav: &[u8], track: figcraft_doc::anim::motion::AudioTrack, ms: u32, codec: crate::video::CodecId) -> crate::video::Encoded {
    let voices = [crate::audio::Voice { track, bytes: Arc::new(wav.to_vec()) }];
    crate::video::Soundtrack::encode(&voices, ms, codec).unwrap()
}

/// Files that all fail to open give no sound, and none is encoded for them, however long the
/// timeline: only a file that opens has the silence before it encoded.
#[test]
fn a_timeline_whose_files_all_fail_to_open_encodes_no_sound() {
    use crate::audio::Lost;
    use crate::video::{CodecId, Soundtrack, encoded_samples};
    use figcraft_doc::anim::motion::AudioTrack;
    let track = |start_ms| AudioTrack { start_ms, ..AudioTrack::new(0, "Tune", "abc", 1000) };
    for codec in [CodecId::Aac, CodecId::Opus] {
        let before = encoded_samples();
        let (sound, lost) = soundtrack(b"not a sound file", track(2000), 10_000, codec);
        assert!(sound.is_none() && matches!(lost.as_slice(), [(0, Lost::Unreadable(_))]), "{codec:?}: {lost:?}");
        let (sound, lost) = Soundtrack::encode(&[], 10_000, codec).unwrap();
        assert!(sound.is_none() && lost.is_empty(), "{codec:?}: no tracks, no sound");
        assert_eq!(encoded_samples(), before, "{codec:?}: nothing encoded");
        // A file that opens late on the timeline: the whole timeline is encoded after all.
        let (sound, _) = soundtrack(&crate::audio::test_wav(500, 8000), track(2000), 10_000, codec);
        assert!(sound.is_some());
        assert!(encoded_samples() - before >= u64::from(crate::audio::MIX_RATE) * 10, "{codec:?}: the silence before the track too");
    }
}

/// A track that starts seconds into the timeline, after the silence before it was held back
/// until its file opened: both formats carry the sound at its place, for the timeline's length.
#[test]
fn a_track_late_on_the_timeline_plays_at_its_place_in_both_formats() {
    use crate::video::{CodecId, DEFAULT_QUALITY, Mp4Encoder, WebmWriter};
    use figcraft_doc::anim::motion::AudioTrack;
    let wav = crate::audio::test_wav(500, 8000);
    let track = AudioTrack { start_ms: 1500, ..AudioTrack::new(0, "Tune", "abc", 500) };
    let ms = 2500;
    let frame = [90u8, 90, 90, 255].repeat(16);
    let (sound, lost) = soundtrack(&wav, track.clone(), ms, CodecId::Aac);
    assert!(lost.is_empty(), "{lost:?}");
    let mut mp4 = Mp4Encoder::with_sound(4, 4, 10, sound, DEFAULT_QUALITY).unwrap();
    let (sound, _) = soundtrack(&wav, track, ms, CodecId::Opus);
    let mut webm = WebmWriter::with_sound(4, 4, 10, sound, DEFAULT_QUALITY).unwrap();
    for _ in 0..25 {
        mp4.push(&frame).unwrap();
        webm.push(&frame).unwrap();
    }
    for (format, bytes) in [("mp4", mp4.finish(u64::from(ms)).unwrap()), ("webm", webm.finish().unwrap())] {
        let sound = crate::audio::decode(&bytes, usize::MAX, &std::sync::atomic::AtomicBool::new(false)).expect("the video's sound");
        assert_eq!(sound.frames.len(), sound.rate as usize * ms as usize / 1000, "{format}: the sound lasts as long as the timeline");
        let loudest = |from: u32, to: u32| {
            let at = |ms: u32| sound.rate as usize * ms as usize / 1000;
            sound.frames[at(from)..at(to)].iter().fold(0.0f32, |m, [l, r]| m.max(l.abs()).max(r.abs()))
        };
        let (before, during, after) = (loudest(0, 1400), loudest(1600, 1900), loudest(2100, 2500));
        assert!(during > 0.2, "{format}: the tone plays while the track does: {during}");
        assert!(before < during / 10.0 && after < during / 10.0, "{format}: quiet before and after it: {before} {during} {after}");
    }
}

fn decodes(bytes: &[u8], w: u32, h: u32, fps: u32, count: u32) -> Option<bool> {
    let clip = Clip::open(Arc::new(bytes.to_vec()))?;
    let mut decoder = super::TrackDecoder::with_options(&clip.params()?, super::DECODER).ok()?;
    let mut pictures = Vec::new();
    for (i, pts) in clip.pts().into_iter().enumerate() {
        pictures.extend(decoder.decode(&clip.read(i)?, pts).ok()?);
    }
    pictures.extend(decoder.flush().ok()?);
    Some(
        pictures.len() == count as usize
            && (clip.timing().0 - f64::from(count) / f64::from(fps)).abs() < 1e-9
            && pictures.iter().enumerate().all(|(i, p)| {
                (p.width(), p.height()) == (w, h) && p.pts.is_some_and(|pts| (pts as f64 / clip.rate - i as f64 / f64::from(fps)).abs() < 1e-9)
            }),
    )
}

/// A lower quality makes a smaller file of the same picture size, timing and frames, in both formats.
#[test]
fn a_lower_quality_video_is_smaller_with_the_same_size_timing_and_frames() {
    use crate::video::{DEFAULT_QUALITY, Mp4Encoder, WebmWriter};
    let (w, h, fps, count) = (64u32, 48u32, 10u32, 12u32);
    // Fine detail that moves every frame, so the encoder has something to give up.
    let frame = |f: u32| -> Vec<u8> {
        (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w + f * 3, i / w + f);
                let v = |k: u32| ((x * 37 + y * 91 + k * 53) ^ (x * y + k)) as u8;
                [v(0), v(1), v(2), 255]
            })
            .collect()
    };
    let mp4 = |q| {
        let mut out = Mp4Encoder::with_sound(w, h, fps, None, q).unwrap();
        (0..count).for_each(|f| out.push(&frame(f)).unwrap());
        out.finish(u64::from(count * 1000 / fps)).unwrap()
    };
    let webm = |q| {
        let mut out = WebmWriter::with_sound(w, h, fps, None, q).unwrap();
        (0..count).for_each(|f| out.push(&frame(f)).unwrap());
        out.finish().unwrap()
    };
    for (format, make) in [("mp4", &mp4 as &dyn Fn(u8) -> Vec<u8>), ("webm", &webm)] {
        let files: Vec<Vec<u8>> = [20, 50, DEFAULT_QUALITY, 95].into_iter().map(make).collect();
        assert!(
            files.windows(2).all(|p| p[0].len() < p[1].len()),
            "{format}: each quality up is larger: {:?}",
            files.iter().map(Vec::len).collect::<Vec<_>>()
        );
        assert!(files.iter().all(|bytes| decodes(bytes, w, h, fps, count) == Some(true)), "{format}: every expected picture decodes on time");
        let mut damaged = files[0].clone();
        let packet = Clip::open(Arc::new(damaged.clone())).unwrap().read(count as usize - 1).unwrap();
        let offset = damaged.windows(packet.len()).position(|data| data == packet).unwrap();
        damaged[offset..offset + packet.len()].fill(0xff);
        assert!(poster(&damaged).is_some(), "{format}: the first frame still plays");
        assert_ne!(decodes(&damaged, w, h, fps, count), Some(true), "{format}: the damaged later sample is detected");
        // Past either end is that end, not a crash.
        assert_eq!(make(0), make(1), "{format}");
        assert_eq!(make(255), make(100), "{format}");
    }
}

#[test]
fn maximum_quality_mp4_at_4k_60fps() {
    let (w, h, fps, count) = (3840, 2160, 60, 3);
    let encode = |quality| {
        let mut out = super::Mp4Encoder::with_sound(w, h, fps, None, quality).unwrap();
        let mut frame = vec![255; (w * h * 4) as usize];
        for f in 0..count {
            // Move a textured strip across the top of an otherwise static frame.
            for (i, pixel) in frame.chunks_exact_mut(4).take((w * 64) as usize).enumerate() {
                let x = i as u32 % w + f;
                let y = i as u32 / w;
                pixel[0] = ((x * 37 + y * 91) ^ (x * y)) as u8;
            }
            out.push(&frame).unwrap();
        }
        let bytes = out.finish(u64::from(count * 1000 / fps)).unwrap();
        assert_eq!(decodes(&bytes, w, h, fps, count), Some(true));
        bytes.len()
    };
    assert!(encode(super::DEFAULT_QUALITY) < encode(100));
}
