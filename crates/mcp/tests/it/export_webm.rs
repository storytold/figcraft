//! The `export` tool's webm format: the page's Motion timeline as a video, through `motion.export`.

use crate::common::Client;
use base64::Engine as _;
use serde_json::json;

/// The loudest sample of `sound` between `from` and `to` ms.
fn loudest(sound: &figcraft_format::audio::Sound, from: f64, to: f64) -> f32 {
    let at = |ms: f64| ((ms * f64::from(sound.rate) / 1000.0) as usize).min(sound.frames.len());
    sound.frames[at(from)..at(to)].iter().fold(0.0f32, |m, [l, r]| m.max(l.abs()).max(r.abs()))
}

/// The page's trimmed audio track plays in the exported video from where it starts on the timeline.
#[test]
fn webm_carries_a_trimmed_audio_track_where_it_starts() {
    let mut c = Client::new();
    let id = c.create(json!({"type": "rectangle", "x": 0, "y": 0, "width": 20, "height": 20}));
    for (time, x) in [(0, 0.0), (400, 30.0)] {
        c.run("motion.keyframe", json!({"ids": [id], "property": "Position", "time": time, "value": {"Vec2": {"x": x, "y": 0.0}}}));
    }
    // A second of silence, then a second of tone: a trim from 1 s plays the tone, the file's start silence.
    let wav = base64::engine::general_purpose::STANDARD.encode(figcraft_format::audio::test_wav_after(1000, 1000, 8000));
    let track = c.run("motion.audio", json!({"data": wav}))["id"].clone();
    // 100 ms of the file, from 1 s into it, from 200 ms on a 400 ms timeline.
    c.run("motion.audioUpdate", json!({"id": track, "start": 200, "trimIn": 1000, "trimOut": 1100}));
    c.run("motion.timeline", json!({"duration": 400, "fps": 10}));
    let r = c.ok("export", json!({"ids": [id], "format": "webm"}));
    assert!(r["warnings"].as_array().is_some_and(Vec::is_empty), "nothing left out: {r}");
    let bytes = base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().expect("data")).expect("base64");
    let sound = figcraft_format::audio::decode(&bytes, usize::MAX, &std::sync::atomic::AtomicBool::new(false)).expect("the video's sound");
    let (before, during, after) = (loudest(&sound, 0.0, 180.0), loudest(&sound, 220.0, 280.0), loudest(&sound, 320.0, 400.0));
    assert!(during > 0.2, "the tone plays where the track sits: {during}");
    assert!(before < during / 10.0 && after < during / 10.0, "quiet around it: {before} {during} {after}");
}

#[test]
fn webm_exports_one_layers_timeline_as_a_video() {
    let mut c = Client::new();
    let id = c.create(json!({"type": "rectangle", "x": 0, "y": 0, "width": 20, "height": 20}));
    let other = c.create(json!({"type": "rectangle", "x": 40, "y": 0, "width": 20, "height": 20}));
    for (time, x) in [(0, 0.0), (300, 30.0)] {
        c.run("motion.keyframe", json!({"ids": [id], "property": "Position", "time": time, "value": {"Vec2": {"x": x, "y": 0.0}}}));
    }
    c.run("motion.timeline", json!({"duration": 300, "fps": 10}));
    let r = c.ok("export", json!({"ids": [id], "format": "webm"}));
    assert_eq!((r["format"].as_str(), r["frames"].as_u64()), (Some("webm"), Some(3)), "{r}");
    assert!(r["data"].as_str().is_some_and(|d| !d.is_empty()), "the file comes back as base64 without a path");
    assert!(c.err("export", json!({"ids": [id, other], "format": "webm"})).contains("one layer"));

    // `size` sets the resolution as for an image: 2x doubles it, 120w makes the whole video that wide.
    let one = r["width"].as_u64().unwrap();
    let double = c.ok("export", json!({"ids": [id], "format": "webm", "size": "2x"}));
    assert!(double["width"].as_u64().unwrap() >= 2 * one - 1, "{double}");
    let wide = c.ok("export", json!({"ids": [id], "format": "webm", "size": "120w", "scale": 1}));
    assert_eq!(wide["width"].as_u64(), Some(120), "size wins over scale: {wide}");
    assert!(c.err("export", json!({"ids": [id], "format": "webm", "size": "huge"})).contains("size"));
    // A scale is checked as for an image, not clamped into one.
    for scale in [json!(0), json!(-2), json!("big")] {
        assert!(c.err("export", json!({"ids": [id], "format": "webm", "scale": scale})).contains("scale"), "{scale}");
    }

    // Without `format`, a .webm path asks for the video, not a PNG under that name.
    let dir = std::env::temp_dir().join(format!("figcraft-mcp-webm-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("motion.webm");
    let r = c.ok("export", json!({"ids": [id], "path": path.to_string_lossy()}));
    assert_eq!(r["format"].as_str(), Some("webm"), "{r}");
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]), "a Matroska container, not {:?}", &bytes[..bytes.len().min(8)]);
    let _ = std::fs::remove_dir_all(&dir);
}
