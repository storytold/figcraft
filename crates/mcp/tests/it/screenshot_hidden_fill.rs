//! A screenshot shows the design as the canvas draws it: a fill hidden from exports is in the
//! screenshot, while an export of the same layer leaves it out.

use crate::common;

use base64::Engine as _;
use common::Client;
use serde_json::{Value, json};

/// The top-left pixel of the image a tool call returned.
fn corner(result: &Value) -> [u8; 4] {
    assert_eq!(result["isError"], false, "{result}");
    let image = result["content"].as_array().unwrap().iter().find(|block| block["type"] == "image").unwrap();
    let bytes = base64::engine::general_purpose::STANDARD.decode(image["data"].as_str().unwrap()).unwrap();
    image::load_from_memory(&bytes).unwrap().to_rgba8().get_pixel(1, 1).0
}

#[test]
fn a_screenshot_keeps_a_fill_an_export_leaves_out() {
    let mut c = Client::new();
    let frame = c.create(json!({"type": "frame", "x": 0, "y": 0, "width": 40, "height": 40}));
    c.create(json!({"type": "rectangle", "parent": frame, "x": 10, "y": 10, "width": 20, "height": 20, "props": {"fill": "#0000FF"}}));
    c.run("node.set", json!({"ids": [frame], "props": {"fills": [{"type": "solid", "color": "#FF0000", "showInExport": false}]}}));
    assert_eq!(corner(&c.call("screenshot", json!({"ids": [frame]}))), [255, 0, 0, 255], "the screenshot shows the fill");
    assert_eq!(corner(&c.call("export", json!({"ids": [frame], "format": "png"})))[3], 0, "the export leaves it out");
}
