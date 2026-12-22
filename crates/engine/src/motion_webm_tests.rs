//! `motion.export {format: "webm"}`: the timeline as a video, read back through the format crate's
//! WebM reader.

use std::sync::Arc;

use base64::Engine as _;
use figcraft_doc::anim::motion::AnimValue;
use figcraft_format::video::{Clip, Player};
use figcraft_geom::Vec2;
use serde_json::{Value, json};

use crate::Session;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    match s.execute(cmd, &p) {
        Ok(v) => v,
        Err(e) => panic!("{cmd} {p}: {e}"),
    }
}

/// A dark 20 × 20 rectangle that moves 60 to the right over half a second, on a timeline of 10
/// frames a second, and its id.
fn moving_rectangle() -> (Session, u64) {
    let mut s = Session::new();
    let id =
        ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 20, "height": 20, "props": {"fill": "#202020"}}))["id"].as_u64().expect("id");
    for (time, x) in [(0, 0.0), (500, 60.0)] {
        ex(&mut s, "motion.keyframe", json!({"ids": [id], "property": "Position", "time": time, "value": AnimValue::Vec2(Vec2::new(x, 0.0))}));
    }
    ex(&mut s, "motion.timeline", json!({"duration": 500, "fps": 10}));
    (s, id)
}

/// The red of the top-left pixel `secs` into the video.
fn left_red(p: &mut Player, secs: f64) -> u8 {
    p.frame_at(secs).expect("a frame").rgba[0]
}

#[test]
fn a_moving_rectangle_exports_as_a_webm_of_every_frame() {
    let (mut s, id) = moving_rectangle();
    let out = ex(&mut s, "motion.export", json!({"node": id, "format": "webm"}));
    assert_eq!((out["format"].as_str(), out["frames"].as_u64(), out["fps"].as_u64()), (Some("webm"), Some(5), Some(10)));
    // The picture holds the rectangle all the way: wider than the rectangle, as tall.
    let (w, h) = (out["width"].as_u64().expect("width"), out["height"].as_u64().expect("height"));
    assert!(w > 2 * 20 && h < w, "{w} × {h}");

    let bytes = base64::engine::general_purpose::STANDARD.decode(out["data"].as_str().expect("data")).expect("base64");
    let mut p = Player::new(Clip::open(Arc::new(bytes)).expect("a WebM the reader plays")).expect("a player");
    let (secs, frame) = p.clip().timing();
    assert!((secs / frame - 5.0).abs() < 1e-6 && (frame - 0.1).abs() < 1e-6, "five frames at 10 a second: {secs} s, {frame} s each");
    // At the start the rectangle covers the left edge; by the end it has moved off it, onto white.
    let (start, end) = (left_red(&mut p, 0.0), left_red(&mut p, 0.45));
    assert!(end > start + 100, "the left edge changes from the rectangle to the background: {start} → {end}");
}

/// The loudest sample of `sound` between `from` and `to` ms.
fn loudest(sound: &figcraft_format::audio::Sound, from: f64, to: f64) -> f32 {
    let at = |ms: f64| (ms * f64::from(sound.rate) / 1000.0) as usize;
    sound.frames[at(from).min(sound.frames.len())..at(to).min(sound.frames.len())].iter().fold(0.0f32, |m, [l, r]| m.max(l.abs()).max(r.abs()))
}

/// Both video formats carry a trimmed track's sound where it plays on the timeline, and only there.
#[test]
fn a_trimmed_audio_track_plays_in_the_video_where_it_sits_on_the_timeline() {
    let (mut s, id) = moving_rectangle();
    let silent = ex(&mut s, "motion.export", json!({"node": id, "format": "mp4"}));
    assert!(silent.get("warnings").is_none(), "a page without audio answers as it did: {silent}");
    // Half a second of silence, then the tone: a trim from 500 ms plays the tone, the file's start silence.
    let wav = base64::engine::general_purpose::STANDARD.encode(figcraft_format::audio::test_wav_after(500, 1500, 8000));
    let track = ex(&mut s, "motion.audio", json!({"data": wav}))["id"].clone();
    // 200 ms of the file, from 500 ms into it, plays from 200 ms on the 500 ms timeline.
    ex(&mut s, "motion.audioUpdate", json!({"id": track, "start": 200, "trimIn": 500, "trimOut": 700}));
    // Adding the file lengthened the timeline to hold it; back to half a second.
    ex(&mut s, "motion.timeline", json!({"duration": 500, "fps": 10}));
    for format in ["mp4", "webm"] {
        let out = ex(&mut s, "motion.export", json!({"node": id, "format": format}));
        assert!(out.get("warnings").and_then(Value::as_array).is_none_or(Vec::is_empty), "nothing left out: {out}");
        let bytes = base64::engine::general_purpose::STANDARD.decode(out["data"].as_str().expect("data")).expect("base64");
        let mut p = Player::new(Clip::open(Arc::new(bytes.clone())).expect("a video the reader plays")).expect("a player");
        assert!(p.frame_at(0.0).is_some(), "{format}: the pictures still play");
        let sound = figcraft_format::audio::decode(&bytes, usize::MAX, &std::sync::atomic::AtomicBool::new(false)).expect("the video's sound");
        // Not a sample past the timeline's end: the encoder's priming and padding are both cut.
        let timeline = sound.rate as usize / 2;
        assert_eq!(sound.frames.len(), timeline, "{format}: the sound lasts exactly as long as the timeline (at {} Hz)", sound.rate);
        let (before, during, after) = (loudest(&sound, 0.0, 150.0), loudest(&sound, 250.0, 350.0), loudest(&sound, 450.0, 500.0));
        assert!(during > 0.2, "{format}: the tone plays while the track does: {during}");
        assert!(before < during / 10.0 && after < during / 10.0, "{format}: quiet before and after it: {before} {during} {after}");
    }
}

/// Both formats exported at a rate other than the timeline's play for the timeline's length with
/// the motion where the timeline has it, and the document keeps its own rate.
#[test]
fn a_video_exported_at_its_own_frame_rate_keeps_the_timelines_timing() {
    let (mut s, id) = moving_rectangle();
    ex(&mut s, "motion.timeline", json!({"duration": 2000, "fps": 30}));
    // The mean x of the dark (rectangle) pixels `secs` into the video.
    let dark_x = |p: &mut Player, secs: f64| {
        let pic = p.frame_at(secs).expect("a frame");
        let xs: Vec<f64> = pic.rgba.chunks_exact(4).enumerate().filter(|(_, px)| px[0] < 128).map(|(i, _)| (i % pic.width as usize) as f64).collect();
        assert!(!xs.is_empty(), "the rectangle is in the frame at {secs} s");
        xs.iter().sum::<f64>() / xs.len() as f64
    };
    for format in ["mp4", "webm"] {
        let play = |out: &Value| {
            let bytes = base64::engine::general_purpose::STANDARD.decode(out["data"].as_str().expect("data")).expect("base64");
            Player::new(Clip::open(Arc::new(bytes)).expect("a video the reader plays")).expect("a player")
        };
        // Exported at half the timeline's rate, then again at its own.
        let (half, own) = (
            ex(&mut s, "motion.export", json!({"node": id, "format": format, "fps": 15})),
            ex(&mut s, "motion.export", json!({"node": id, "format": format})),
        );
        assert_eq!((half["fps"].as_u64(), own["fps"].as_u64()), (Some(15), Some(30)), "{format}: the rate chosen, then the timeline's");
        assert!(half["frames"].as_u64() < own["frames"].as_u64(), "{format}: fewer frames at the lower rate");
        let (mut half, mut own) = (play(&half), play(&own));
        for (p, rate) in [(&half, 15.0), (&own, 30.0)] {
            let (secs, frame) = p.clip().timing();
            assert!((secs - 2.0).abs() < 1e-3 && (frame * rate - 1.0).abs() < 1e-3, "{format} at {rate} fps: plays 2 s, {frame} s a frame: {secs} s");
        }
        // The motion is where the timeline has it at the same time, whichever the rate.
        let (start, at) = (dark_x(&mut half, 0.01), dark_x(&mut half, 0.41));
        assert!(at > start + 30.0, "{format}: the rectangle has moved right: {start} → {at}");
        assert!((at - dark_x(&mut own, 0.41)).abs() < 2.0, "{format}: in the same place at both rates");
    }
    let page = s.ds().expect("doc").page;
    assert_eq!(s.doc().expect("doc").timelines[&page].fps, 30, "the document keeps its own rate");
    for fps in [json!(0), json!(241), json!(2.5), json!("fast"), json!(true)] {
        let err = s.execute("motion.export", &json!({"node": id, "format": "mp4", "fps": fps})).expect_err("not a video rate");
        assert!(err.to_string().contains("`fps`"), "{fps}: {err}");
    }
}

/// A silent timeline that is a whole number of frames at its own rate but not at the one chosen:
/// both formats keep the chosen cadence and end with the timeline, the last frame cut short.
#[test]
fn a_silent_video_at_a_chosen_rate_ends_with_the_timeline() {
    let (mut s, id) = moving_rectangle();
    ex(&mut s, "motion.timeline", json!({"duration": 1500, "fps": 30}));
    for format in ["mp4", "webm"] {
        let out = ex(&mut s, "motion.export", json!({"node": id, "format": format, "fps": 15}));
        let bytes = base64::engine::general_purpose::STANDARD.decode(out["data"].as_str().expect("data")).expect("base64");
        assert_eq!((out["fps"].as_u64(), out["frames"].as_u64()), (Some(15), Some(23)), "{format}: a frame every 1/15 s, the last one cut");
        let mut p = Player::new(Clip::open(Arc::new(bytes)).expect("a video the reader plays")).expect("a player");
        let (secs, _) = p.clip().timing();
        assert!((secs - 1.5).abs() < 1e-3, "{format}: ends with the timeline: {secs} s");
        // 0.4 s in (frame 6) the rectangle is where the timeline has it then, clear of the left
        // edge it covers at the start.
        let start = left_red(&mut p, 0.0);
        assert!(left_red(&mut p, 0.41) > start + 100, "{format}: the motion at its time");
    }
}

/// A timeline that ends between two frames: the picture and the sound of both formats end
/// together, at the timeline's end, so a looping player starts both over at once.
#[test]
fn picture_and_sound_end_together_between_frame_boundaries() {
    let (mut s, id) = moving_rectangle();
    let wav = base64::engine::general_purpose::STANDARD.encode(figcraft_format::audio::test_wav(1000, 8000));
    ex(&mut s, "motion.audio", json!({"data": wav}));
    // 380 ms at 24 frames a second: ten frames, the last cut short. 317 ms at 60: twenty frames,
    // the last a third of a millisecond, which must keep a duration of its own (a frame without one
    // reads as a whole frame long).
    for (ms, fps) in [(380u32, 24), (317, 60)] {
        ex(&mut s, "motion.timeline", json!({"duration": ms, "fps": fps}));
        for format in ["mp4", "webm"] {
            let out = ex(&mut s, "motion.export", json!({"node": id, "format": format}));
            let bytes = base64::engine::general_purpose::STANDARD.decode(out["data"].as_str().expect("data")).expect("base64");
            let (picture, _) = Clip::open(Arc::new(bytes.clone())).expect("a video the reader plays").timing();
            let end = f64::from(ms) / 1000.0;
            assert!((picture - end).abs() < 0.001, "{format} at {fps} fps: the picture ends with the timeline: {picture} s, not {end} s");
            let go = std::sync::atomic::AtomicBool::new(false);
            let sound = figcraft_format::audio::decode(&bytes, usize::MAX, &go).expect("the video's sound");
            assert_eq!(sound.frames.len(), sound.rate as usize * ms as usize / 1000, "{format} at {fps} fps: the sound ends with it too");
        }
    }
}

#[test]
fn a_track_whose_file_cant_be_read_is_left_out_and_named() {
    let (mut s, id) = moving_rectangle();
    let wav = base64::engine::general_purpose::STANDARD.encode(figcraft_format::audio::test_wav(300, 8000));
    let added = ex(&mut s, "motion.audio", json!({"data": wav, "name": "Tune.wav"}));
    // The file goes missing from the document (a hand-edited file, say).
    s.doc_mut().expect("doc").images.remove(added["source"].as_str().expect("source"));
    let out = ex(&mut s, "motion.export", json!({"node": id, "format": "webm"}));
    assert!(out["data"].as_str().is_some_and(|d| !d.is_empty()), "the video is still written");
    assert!(out["warnings"].to_string().contains("Tune.wav"), "the result names the track left out: {out}");
}

#[test]
fn an_odd_sized_export_reports_the_size_it_encoded() {
    let mut s = Session::new();
    let id = ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 21, "height": 13}))["id"].as_u64().expect("id");
    ex(&mut s, "motion.keyframe", json!({"ids": [id], "property": "Opacity", "time": 0, "value": {"Scalar": 0.5}}));
    ex(&mut s, "motion.timeline", json!({"duration": 100, "fps": 10}));
    let out = ex(&mut s, "motion.export", json!({"node": id, "format": "webm"}));
    let bytes = base64::engine::general_purpose::STANDARD.decode(out["data"].as_str().expect("data")).expect("base64");
    let reported = (out["width"].as_u64().expect("width") as u32, out["height"].as_u64().expect("height") as u32);
    assert_eq!(figcraft_format::video::size(&bytes), Some(reported), "the result names the video's own size");
    assert!(reported.0 > 21 && reported.1 > 13, "odd sides are encoded a pixel larger: {reported:?}");
}

/// `includeBoundingBox` still holds a sliding layer's box over the whole timeline, while `nodeBox`
/// keeps the layer's box as designed, scaled or moved, in either format.
#[test]
fn node_box_holds_the_designed_box_and_the_bounding_box_still_follows_the_slide() {
    let (mut s, id) = moving_rectangle();
    ex(&mut s, "motion.keyframe", json!({"ids": [id], "property": "Scale", "time": 0, "value": AnimValue::Vec2(Vec2::new(0.5, 0.5))}));
    ex(&mut s, "motion.keyframe", json!({"ids": [id], "property": "Scale", "time": 500, "value": AnimValue::Vec2(Vec2::new(1.0, 1.0))}));
    let size = |s: &mut Session, p: Value| {
        let out = ex(s, "motion.export", p);
        (out["width"].as_u64().expect("width"), out["height"].as_u64().expect("height"))
    };
    let (w, _) = size(&mut s, json!({"node": id, "format": "webm", "includeBoundingBox": true}));
    assert!(w > 2 * 20, "the bounding box covers the whole slide: {w}");
    for format in ["mp4", "webm"] {
        assert_eq!(size(&mut s, json!({"node": id, "format": format, "nodeBox": true})), (20, 20), "{format}: the designed box at 1×");
    }
    assert!(s.execute("motion.export", &json!({"format": "webm", "nodeBox": true})).is_err(), "nodeBox names no box without a node");
    // A page is not a layer, whether it holds one layer or more.
    let page = s.page().expect("page").0;
    for _ in 0..2 {
        let refused = s.execute("motion.export", &json!({"node": page, "format": "mp4", "nodeBox": true}));
        assert!(refused.is_err(), "a page's id is refused: {refused:?}");
        ex(&mut s, "shape.rectangle", json!({"x": 100, "y": 100, "width": 10, "height": 10}));
    }
}

/// A layer turned on the canvas exports upright at its own width and height with `nodeBox`.
#[test]
fn node_box_keeps_a_turned_layers_design_size() {
    let mut s = Session::new();
    let id = ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 30, "height": 10, "props": {"rotation": 90}}))["id"].as_u64().expect("id");
    ex(&mut s, "motion.keyframe", json!({"ids": [id], "property": "Opacity", "time": 0, "value": {"Scalar": 0.5}}));
    ex(&mut s, "motion.timeline", json!({"duration": 100, "fps": 10}));
    let turned = ex(&mut s, "motion.export", json!({"node": id, "format": "mp4"}));
    assert!(turned["height"].as_u64() > turned["width"].as_u64(), "without it, the canvas's upright box: {turned}");
    for format in ["mp4", "webm"] {
        let out = ex(&mut s, "motion.export", json!({"node": id, "format": format, "nodeBox": true}));
        assert_eq!((out["width"].as_u64(), out["height"].as_u64()), (Some(30), Some(10)), "{format}: its own width and height");
    }
}

#[test]
fn a_webm_export_beyond_the_frame_budget_is_refused() {
    let (mut s, id) = moving_rectangle();
    // Ten minutes at 240 frames a second.
    ex(&mut s, "motion.timeline", json!({"duration": 600_000, "fps": 240}));
    let err = s.execute("motion.export", &json!({"node": id, "format": "webm"})).expect_err("too many frames");
    assert!(err.to_string().contains("frame rate"), "says what to change: {err}");
    // Nothing on the page: nothing to export.
    let mut empty = Session::new();
    assert!(empty.execute("motion.export", &json!({"format": "webm"})).is_err());
}
