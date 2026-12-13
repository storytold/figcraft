//! The `export` tool's webm format: the page's Motion timeline as a video, through `motion.export`.

use crate::common::Client;
use serde_json::json;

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
