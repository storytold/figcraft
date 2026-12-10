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
}
