//! `motion.export {format: "mp4"}`: the timeline as H.264 video, read back with the format crate's
//! own reader.
#![cfg(not(target_arch = "wasm32"))]

use base64::Engine as _;
use figcraft_doc::NodeId;
use figcraft_doc::anim::motion::AnimValue;
use figcraft_format::video::{Clip, Picture, Player};
use figcraft_geom::Vec2;
use serde_json::{Value, json};
use std::sync::Arc;

use crate::Session;
use crate::params::id_of;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    match s.execute(cmd, &p) {
        Ok(v) => v,
        Err(e) => panic!("{cmd} {p}: {e}"),
    }
}

/// A page with an odd-sized rectangle (the video pads it to even sides) and a 450 ms timeline at
/// 10 fps: five frames, the last one cut to 50 ms.
fn page_with_rect() -> (Session, NodeId) {
    let mut s = Session::new();
    let r = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 41, "height": 21}))["id"]).expect("id");
    ex(&mut s, "motion.timeline", json!({"duration": 450, "fps": 10}));
    (s, r)
}

fn decode(out: &Value) -> Clip {
    let bytes = base64::engine::general_purpose::STANDARD.decode(out["data"].as_str().expect("data")).expect("base64");
    Clip::open(Arc::new(bytes)).expect("an MP4 the reader plays")
}

/// The first and last frames of `clip`.
fn ends(clip: Clip) -> (Picture, Picture) {
    let (secs, _) = clip.timing();
    let mut player = Player::new(clip).expect("player");
    let first = player.frame_at(0.0).expect("first frame");
    (first, player.frame_at(secs - 0.01).expect("last frame"))
}

fn slide(s: &mut Session, r: NodeId) {
    for (time, x) in [(0, 0.0), (400, 200.0)] {
        ex(s, "motion.keyframe", json!({"ids": [r.0], "property": "Position", "time": time, "value": AnimValue::Vec2(Vec2::new(x, 0.0))}));
    }
}

/// The mean x of the picture's drawn (not white) pixels.
fn drawn_x(p: &Picture) -> f64 {
    let xs: Vec<f64> = p.rgba.chunks_exact(4).enumerate().filter(|(_, px)| px[0] < 240).map(|(i, _)| (i % p.width as usize) as f64).collect();
    assert!(!xs.is_empty(), "the rectangle is in the frame");
    xs.iter().sum::<f64>() / xs.len() as f64
}

#[test]
fn a_sliding_rectangle_plays_across_the_video_for_the_timelines_length() {
    let (mut s, r) = page_with_rect();
    slide(&mut s, r);
    let out = ex(&mut s, "motion.export", json!({"format": "mp4"}));
    assert_eq!(out["frames"], 5);
    let clip = decode(&out);
    let (secs, per_frame) = clip.timing();
    assert!((secs - 0.45).abs() < 1e-6, "lasts the timeline's 450 ms, not five whole frames: {secs}");
    assert_eq!((secs / per_frame).round(), 5.0, "one frame per timeline frame");
    let (first, last) = ends(clip);
    assert_eq!(
        (out["width"].as_u64(), out["height"].as_u64()),
        (Some(u64::from(first.width)), Some(u64::from(first.height))),
        "the size it says is the video's"
    );
    assert!(first.width > 200, "the area holds the whole slide: {}", first.width);
    assert!(drawn_x(&last) > drawn_x(&first) + 100.0, "the rectangle has moved right");
}

#[test]
fn a_layer_in_a_moving_frame_moves_with_it() {
    let mut s = Session::new();
    let f = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 60, "height": 40}))["id"]).expect("frame");
    let r = id_of(&ex(&mut s, "shape.rectangle", json!({"parent": f.0, "x": 10, "y": 10, "width": 20, "height": 20}))["id"]).expect("rect");
    ex(&mut s, "motion.timeline", json!({"duration": 500, "fps": 10}));
    slide(&mut s, f);
    let (first, last) = ends(decode(&ex(&mut s, "motion.export", json!({"format": "mp4", "node": r.0}))));
    assert!(drawn_x(&last) > drawn_x(&first) + 100.0, "the rectangle has moved right with its frame");
}

#[test]
fn a_lower_quality_makes_a_smaller_video_of_the_same_frames_and_a_bad_one_is_refused() {
    let (mut s, r) = page_with_rect();
    slide(&mut s, r);
    for format in ["mp4", "webm"] {
        let out = |s: &mut Session, quality: Value| ex(s, "motion.export", json!({"format": format, "quality": quality}));
        let (low, high) = (out(&mut s, json!(10)), out(&mut s, json!("95")));
        let len = |v: &Value| v["data"].as_str().expect("data").len();
        assert!(len(&low) < len(&high), "{format}: {} then {}", len(&low), len(&high));
        let shape = |v: &Value| (v["frames"].clone(), v["width"].clone(), v["height"].clone(), decode(v).timing());
        assert_eq!(shape(&low), shape(&high), "{format}");
        let default = ex(&mut s, "motion.export", json!({"format": format}));
        assert_eq!(default["data"], out(&mut s, json!(80))["data"], "{format}: 80 is the default");
        for bad in [json!("best"), json!(0), json!(101), json!(50.5)] {
            let err = s.execute("motion.export", &json!({"format": format, "quality": bad})).expect_err("not a quality");
            assert!(err.to_string().contains("quality"), "{err}");
        }
    }
}

#[test]
fn nothing_animated_or_too_much_to_render_is_refused_with_a_reason() {
    let (mut s, r) = page_with_rect();
    let err = s.execute("motion.export", &json!({"format": "mp4"})).expect_err("an empty timeline");
    assert!(err.to_string().contains("animation"), "{err}");
    slide(&mut s, r);
    for p in [json!({"format": "mp4", "scale": 0}), json!({"format": "mp4", "scale": 40})] {
        assert!(s.execute("motion.export", &p).is_err(), "{p}");
    }
    // Refused up front, before a single frame is drawn.
    ex(&mut s, "motion.timeline", json!({"duration": 600_000, "fps": 240}));
    let err = s.execute("motion.export", &json!({"format": "mp4"})).expect_err("too many frames");
    assert!(err.to_string().contains("frames"), "{err}");
    ex(&mut s, "motion.timeline", json!({"duration": 60_000, "fps": 60}));
    let err = s.execute("motion.export", &json!({"format": "mp4", "scale": 20})).expect_err("too many pixels");
    assert!(err.to_string().contains("pixels"), "{err}");
}
