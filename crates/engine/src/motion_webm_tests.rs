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

#[test]
fn a_timeline_with_audio_exports_its_pictures_and_warns_the_sound_is_left_out() {
    let (mut s, id) = moving_rectangle();
    let silent = ex(&mut s, "motion.export", json!({"node": id, "format": "webm"}));
    assert!(silent["warnings"].as_array().is_some_and(Vec::is_empty), "{silent}");
    let wav = base64::engine::general_purpose::STANDARD.encode(figcraft_format::audio::test_wav(300, 8000));
    ex(&mut s, "motion.audio", json!({"data": wav}));
    let out = ex(&mut s, "motion.export", json!({"node": id, "format": "webm"}));
    assert!(out["data"].as_str().is_some_and(|d| !d.is_empty()), "the video is still written");
    assert!(out["warnings"].to_string().contains("audio"), "the result says the sound isn't in it: {out}");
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
