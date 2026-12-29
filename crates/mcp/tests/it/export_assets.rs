//! `export_assets`: the original bytes land in the folder asked for, and nothing is written without one.

use base64::Engine as _;
use serde_json::json;

use crate::common::Client;

fn image_bytes(format: image::ImageFormat) -> Vec<u8> {
    let img = image::RgbImage::from_fn(8, 4, |x, y| image::Rgb([x as u8 * 30, y as u8 * 60, 7]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), format).unwrap();
    out
}

fn folder(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("figcraft-mcp-assets-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn originals_are_written_where_asked_and_listed_without_a_folder() {
    let mut c = Client::new();
    let bytes = image_bytes(image::ImageFormat::Png);
    let placed = c.ok("run_command", json!({"command": "image.place", "params": {"data": base64::engine::general_purpose::STANDARD.encode(&bytes)}}));
    let id = placed["id"].clone();
    let listed = c.ok("export_assets", json!({"ids": [id], "dryRun": true}));
    assert_eq!(listed["assets"][0]["source"], "original");
    assert!(listed["assets"][0].get("path").is_none(), "a dry run writes nothing");
    let refused = c.call("export_assets", json!({"ids": [id]}));
    assert_eq!(refused["isError"], true, "no folder, no write: {refused}");
    let dir = folder("written");
    let done = c.ok("export_assets", json!({"ids": [id], "dir": dir}));
    let path = done["assets"][0]["path"].as_str().unwrap().to_string();
    assert_eq!(std::fs::read(&path).unwrap(), bytes, "byte for byte");
    assert_eq!(c.ok("export_assets", json!({"ids": [id], "dir": dir}))["written"], 0, "nothing new the second time");
}

#[test]
fn fallback_hands_over_the_composite_photo_and_configured_vector() {
    let mut c = Client::new();
    let tools = c.rpc("tools/list", json!({}));
    let tool = tools["result"]["tools"].as_array().unwrap().iter().find(|t| t["name"] == "export_assets").unwrap();
    let fallback = &tool["inputSchema"]["properties"]["fallback"]["properties"];
    assert_eq!(fallback["format"]["type"], "string");
    assert_eq!(fallback["scale"]["type"], "number");

    let frame = c.create(json!({"type": "frame", "width": 100, "height": 50}));
    let photo = image_bytes(image::ImageFormat::Jpeg);
    let data = base64::engine::general_purpose::STANDARD.encode(&photo);
    c.run("image.place", json!({"parent": frame, "data": data, "width": 100}));
    let configured = c.create(json!({"type": "frame", "x": 200, "width": 40, "height": 40}));
    c.run("export.add", json!({"id": configured, "setting": {"size": "1x", "format": "svg"}}));
    let args = json!({"ids": [frame, configured], "dir": folder("fallback"), "fallback": {"format": "png", "scale": 2}});
    let first = c.ok("export_assets", args.clone());
    assert_eq!(first["written"], 3);
    let assets = first["assets"].as_array().unwrap();
    let asset = |format| assets.iter().find(|a| a["format"].as_str() == Some(format)).unwrap();
    assert_eq!(image::image_dimensions(asset("png")["path"].as_str().unwrap()).unwrap(), (200, 100));
    assert_eq!(std::fs::read(asset("jpg")["path"].as_str().unwrap()).unwrap(), photo);
    assert_eq!(asset("svg")["layers"][0]["id"], configured);
    let again = c.ok("export_assets", args);
    assert_eq!(again["assets"], first["assets"]);
    assert_eq!(again["written"], 0);
    assert_eq!(again["reused"], 3);
}
