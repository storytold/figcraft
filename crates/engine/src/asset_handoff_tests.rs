//! `file.exportAssets`: originals stay byte for byte, names come from content, exports repeat cleanly.

use std::path::PathBuf;
use std::sync::Arc;

use base64::Engine as _;
use serde_json::{Value, json};

use crate::Session;
use crate::file_access::{Roots, confined};

fn session() -> Session {
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    s
}

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("figcraft-assets-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::canonicalize(dir).unwrap()
}

/// An image file in `format`, with a little metadata re-encoding would lose: `seed` varies it.
fn image_bytes(format: image::ImageFormat, seed: u8) -> Vec<u8> {
    let img = image::RgbImage::from_fn(16, 8, |x, y| image::Rgb([x as u8 * 16, y as u8 * 32, seed]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), format).unwrap();
    out
}

fn place(s: &mut Session, bytes: &[u8]) -> u64 {
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    s.execute("image.place", &json!({"data": data})).unwrap()["id"].as_u64().unwrap()
}

fn assets(v: &Value) -> &Vec<Value> {
    v["assets"].as_array().unwrap()
}

fn export(s: &mut Session, params: Value) -> Value {
    s.execute("file.exportAssets", &params).unwrap()
}

#[test]
fn images_are_the_files_own_bytes_named_by_their_content() {
    let (mut s, dir) = (session(), folder("original"));
    for format in [image::ImageFormat::Png, image::ImageFormat::Jpeg] {
        let bytes = image_bytes(format, 7);
        let id = place(&mut s, &bytes);
        let v = export(&mut s, json!({"ids": [id], "dir": dir}));
        let a = &assets(&v)[0];
        assert_eq!(a["source"], "original");
        let hash = figcraft_format::image_hash(&bytes);
        assert!(a["file"].as_str().unwrap().starts_with(&hash[..16]), "{a}");
        assert_eq!(std::fs::read(a["path"].as_str().unwrap()).unwrap(), bytes, "not re-encoded");
        assert_eq!((a["width"].as_u64(), a["height"].as_u64()), (Some(16), Some(8)));
    }
}

#[test]
fn the_same_image_twice_is_one_file_listing_both_layers() {
    let (mut s, dir) = (session(), folder("dedupe"));
    let bytes = image_bytes(image::ImageFormat::Png, 1);
    let (a, b) = (place(&mut s, &bytes), place(&mut s, &bytes));
    let v = export(&mut s, json!({"ids": [a, b], "dir": dir}));
    assert_eq!(assets(&v).len(), 1);
    assert_eq!(assets(&v)[0]["layers"].as_array().unwrap().len(), 2);
    assert_eq!(v["written"], 1);
}

#[test]
fn exporting_again_writes_nothing_and_names_dont_move() {
    let (mut s, dir) = (session(), folder("again"));
    let id = place(&mut s, &image_bytes(image::ImageFormat::Png, 2));
    let first = export(&mut s, json!({"ids": [id], "dir": dir}));
    let path = assets(&first)[0]["path"].as_str().unwrap().to_string();
    let when = std::fs::metadata(&path).unwrap().modified().unwrap();
    let second = export(&mut s, json!({"ids": [id], "dir": dir}));
    assert_eq!((second["written"].as_u64(), second["reused"].as_u64()), (Some(0), Some(1)));
    assert_eq!(assets(&second)[0]["file"], assets(&first)[0]["file"]);
    assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), when);
}

#[test]
fn a_damaged_file_at_the_name_is_put_right() {
    let (mut s, dir) = (session(), folder("damaged"));
    let bytes = image_bytes(image::ImageFormat::Png, 3);
    let id = place(&mut s, &bytes);
    let v = export(&mut s, json!({"ids": [id], "dir": dir}));
    let path = assets(&v)[0]["path"].as_str().unwrap().to_string();
    std::fs::write(&path, vec![0u8; bytes.len()]).unwrap();
    assert_eq!(export(&mut s, json!({"ids": [id], "dir": dir}))["written"], 1);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

#[test]
fn listing_writes_nothing() {
    let mut s = session();
    let id = place(&mut s, &image_bytes(image::ImageFormat::Png, 4));
    let v = export(&mut s, json!({"ids": [id]}));
    assert_eq!(assets(&v).len(), 1);
    assert!(assets(&v)[0].get("path").is_none() && v.get("written").is_none());
}

#[test]
fn a_vector_is_svg_and_says_so() {
    let (mut s, dir) = (session(), folder("vector"));
    let id =
        s.execute("node.create", &json!({"type": "star", "width": 24, "height": 24, "props": {"fill": "#112233"}})).unwrap()["id"].as_u64().unwrap();
    let v = export(&mut s, json!({"ids": [id], "dir": dir}));
    let a = &assets(&v)[0];
    assert_eq!((a["source"].as_str(), a["format"].as_str()), (Some("vector"), Some("svg")));
    assert!(std::fs::read_to_string(a["path"].as_str().unwrap()).unwrap().contains("<svg"));
    let listed = export(&mut s, json!({"ids": [id], "fallback": {"format": "svg", "scale": 2}}));
    assert_eq!(assets(&listed).len(), 1);
    assert_eq!(assets(&listed)[0]["layers"], a["layers"]);
    assert_eq!(a["layers"].as_array().unwrap().len(), 1);
}

#[test]
fn a_layers_export_settings_are_a_render_and_its_image_stays_original() {
    let (mut s, dir) = (session(), folder("settings"));
    let bytes = image_bytes(image::ImageFormat::Png, 5);
    let id = place(&mut s, &bytes);
    s.execute("export.add", &json!({"ids": [id]})).unwrap();
    let v = export(&mut s, json!({"ids": [id], "dir": dir}));
    let sources: Vec<&str> = assets(&v).iter().map(|a| a["source"].as_str().unwrap()).collect();
    assert!(sources.contains(&"original") && sources.contains(&"rendered"), "{v}");
}

#[test]
fn what_a_layer_does_to_its_image_is_listed() {
    let mut s = session();
    let id = place(&mut s, &image_bytes(image::ImageFormat::Png, 6));
    s.execute("image.adjust", &json!({"ids": [id], "preset": "vivid"})).unwrap();
    let v = export(&mut s, json!({"ids": [id]}));
    assert!(assets(&v)[0]["adjustments"][0]["changes"]["filters"].is_object(), "{v}");
}

#[test]
fn an_image_the_file_lacks_is_skipped_with_a_reason() {
    let mut s = session();
    let id = place(&mut s, &image_bytes(image::ImageFormat::Png, 8));
    let doc = s.doc_mut().unwrap();
    let key = doc.images.keys().next().unwrap().clone();
    doc.images.insert(key, figcraft_doc::ImageData::new(Arc::new(vec![]), 0, 0));
    let v = export(&mut s, json!({"ids": [id]}));
    assert!(assets(&v).is_empty());
    assert_eq!(v["skipped"][0]["id"], id);
    assert!(v["skipped"][0]["why"].as_str().unwrap().contains("doesn't hold"));
}

#[test]
fn hidden_layers_stay_out() {
    let (mut s, dir) = (session(), folder("hidden"));
    let id = frame_with_image(&mut s, 0, &image_bytes(image::ImageFormat::Png, 9));
    s.execute("node.set", &json!({"ids": [id], "props": {"visible": false}})).unwrap();
    assert!(assets(&export(&mut s, json!({"ids": [id]}))).is_empty());
    assert!(assets(&export(&mut s, json!({"ids": [id], "fallback": {}, "dir": dir}))).is_empty());
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 0);
}

#[test]
fn nothing_is_written_outside_the_project() {
    let (mut s, inside, outside) = (session(), folder("inside"), folder("outside"));
    let id = place(&mut s, &image_bytes(image::ImageFormat::Png, 10));
    let roots = Arc::new(Roots::new(&[], &[inside.to_string_lossy().into_owned()]).unwrap());
    let refused = confined(Some(&roots), || s.execute("file.exportAssets", &json!({"ids": [id], "dir": outside})));
    assert!(refused.unwrap_err().to_string().contains("automation path rejected"));
    assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, inside.join("out")).unwrap();
        assert!(confined(Some(&roots), || s.execute("file.exportAssets", &json!({"ids": [id], "dir": inside.join("out/deep")}))).is_err());
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    }
    let ok = confined(Some(&roots), || s.execute("file.exportAssets", &json!({"ids": [id], "dir": inside.join("public/figcraft")})));
    assert_eq!(ok.unwrap()["written"], 1);
}

#[test]
fn junk_is_refused_without_a_panic() {
    let mut s = session();
    for p in [json!({"dir": ""}), json!({"dir": "   "}), json!({"dir": 3})] {
        assert!(s.execute("file.exportAssets", &p).is_err(), "{p}");
    }
    assert!(assets(&export(&mut s, json!({}))).is_empty());
}

#[test]
fn a_malformed_target_is_refused_rather_than_read_as_the_selection() {
    let mut s = session();
    let id = place(&mut s, &image_bytes(image::ImageFormat::Png, 11));
    s.execute("select.set", &json!({"ids": [id]})).unwrap();
    for p in [json!({"id": "not-an-id"}), json!({"id": true}), json!({"ids": [id, "nope"]}), json!({"ids": "1"}), json!({"ids": [999_999]})] {
        assert!(s.execute("file.exportAssets", &p).is_err(), "{p}");
    }
}

#[test]
fn avif_source_survives_reopening() {
    // A 4 x 4 blue square generated with FFmpeg's color source and libaom-av1.
    let bytes = base64::engine::general_purpose::STANDARD.decode("AAAAIGZ0eXBhdmlmAAAAAGF2aWZtaWYxbWlhZk1BMUIAAAD5bWV0YQAAAAAAAAAvaGRscgAAAAAAAAAAcGljdAAAAAAAAAAAAAAAAFBpY3R1cmVIYW5kbGVyAAAAAA5waXRtAAAAAAABAAAAHmlsb2MAAAAARAAAAQABAAAAAQAAASEAAAAgAAAAKGlpbmYAAAAAAAEAAAAaaW5mZQIAAAAAAQAAYXYwMUNvbG9yAAAAAGppcHJwAAAAS2lwY28AAAAUaXNwZQAAAAAAAAAEAAAABAAAABBwaXhpAAAAAAMICAgAAAAMYXYxQ4EADAAAAAATY29scm5jbHgAAgACAAIAAAAAF2lwbWEAAAAAAAAAAQABBAECgwQAAAAobWRhdAoJAAAAAI+bXzAIMhMQAMAAAAKAAAAAsBNRPxROfLRg").unwrap();
    let dir = folder("avif");
    let mut s = session();
    let id = place(&mut s, &bytes);
    let saved = dir.join("photo.figcraft");
    s.execute("file.save", &json!({"path": saved})).unwrap();
    let mut s = Session::empty();
    s.execute("file.open", &json!({"path": saved})).unwrap();
    assert_eq!(crate::asset_handoff::original_ext(s.doc().unwrap(), figcraft_doc::NodeId(id), 0), Some("avif"));
    let path = dir.join("photo.avif");
    let reply = s.execute("file.exportImage", &json!({"id": id, "path": path})).unwrap();
    assert_eq!(reply["format"], "avif");
    assert_eq!((reply["width"].as_u64(), reply["height"].as_u64()), (Some(4), Some(4)));
    assert!(reply.get("data").is_none());
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}

#[test]
fn inspect_lists_and_exports_a_texts_shared_image_fill() {
    let mut s = session();
    let bytes = image_bytes(image::ImageFormat::Jpeg, 17);
    let image = place(&mut s, &bytes);
    let fills = s.doc().unwrap().get(figcraft_doc::NodeId(image)).unwrap().fills.clone();
    let text = s.execute("text.create", &json!({"text": "word"})).unwrap()["id"].clone();
    s.execute("text.style", &json!({"id": text, "start": 0, "end": 4, "textFills": fills})).unwrap();
    let id = figcraft_doc::NodeId(text.as_u64().unwrap());
    let doc = s.doc().unwrap();
    let listed = crate::devinspect::assets(doc, &[id]);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].kind, crate::devinspect::AssetKind::Image);
    assert_eq!(crate::asset_handoff::original_ext(doc, id, 0), Some("jpg"));
    let path = folder("text-source").join("text.jpg");
    s.execute("file.exportImage", &json!({"id": id, "index": 0, "path": path})).unwrap();
    assert_eq!(std::fs::read(path).unwrap(), bytes);
    assert_eq!(export(&mut s, json!({"id": id}))["assets"][0]["format"], "jpg");

    // The JPEG still paints the spans on either side of a solid character.
    s.execute("text.style", &json!({"id": id, "start": 1, "end": 2, "textFills": [{"type": "solid", "color": "#ff0000"}]})).unwrap();
    let doc = s.doc().unwrap();
    let mixed = crate::devinspect::assets(doc, &[id]);
    assert_eq!(mixed.len(), 1);
    assert_eq!(mixed[0].exports, ["PNG 1x"]);
    assert_eq!(crate::asset_handoff::original_ext(doc, id, 0), None);
    let handed = export(&mut s, json!({"id": id}));
    assert_eq!(assets(&handed).len(), 1);
    let original = &assets(&handed)[0];
    assert_eq!(original["hash"], figcraft_format::image_hash(&bytes));
    assert_eq!(original["layers"].as_array().unwrap().len(), 1);
}

#[test]
fn original_export_requires_a_path_and_an_image() {
    let mut s = session();
    let dir = folder("invalid-original");
    let id = place(&mut s, &image_bytes(image::ImageFormat::Png, 18));
    for p in [json!({"ids": [id]}), json!({"ids": [id], "path": ""}), json!({"ids": [id], "path": 3})] {
        assert!(s.execute("file.exportImage", &p).is_err(), "{p}");
    }
    let rect = s.execute("node.create", &json!({"type": "rectangle", "width": 10, "height": 10})).unwrap();
    assert!(s.execute("file.exportImage", &json!({"ids": [rect["id"]], "path": dir.join("none.png")})).is_err(), "no image fill");
}

/// A rotation is reported as the renderer draws it: whole quarter turns, `rem_euclid(4)` of them.
#[test]
fn a_rotation_is_reported_as_it_is_drawn() {
    let mut s = session();
    let id = place(&mut s, &image_bytes(image::ImageFormat::Png, 12));
    let rotated = |s: &mut Session, quarter_turns: i32| {
        let node = s.doc_mut().unwrap().get_mut(figcraft_doc::NodeId(id)).unwrap();
        if let Some(figcraft_color::PaintKind::Image(i)) = node.fills.first_mut().map(|p| &mut p.kind) {
            i.rotation = quarter_turns;
        }
        export(s, json!({"ids": [id]}))["assets"][0]["adjustments"].clone()
    };
    assert!(rotated(&mut s, 4).is_null(), "four quarter turns draw unrotated");
    assert_eq!(rotated(&mut s, -1)[0]["changes"]["rotation"], 270);
    assert_eq!(rotated(&mut s, 1)[0]["changes"]["rotation"], 90);
    assert_eq!(rotated(&mut s, 30_000_001)[0]["changes"]["rotation"], 90, "no overflow");
    assert!(rotated(&mut s, i32::MIN).is_null(), "i32::MIN is whole turns");
}

/// A 100 × 50 frame holding `bytes`, at `x`.
fn frame_with_image(s: &mut Session, x: i32, bytes: &[u8]) -> u64 {
    let frame = s.execute("node.create", &json!({"type": "frame", "x": x, "y": 0, "width": 100, "height": 50})).unwrap()["id"].as_u64().unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    s.execute("image.place", &json!({"data": data, "parent": frame, "x": 0, "y": 0, "width": 100, "height": 50})).unwrap();
    frame
}

#[test]
fn a_fallback_renders_requested_layers_without_settings_next_to_their_parts() {
    let (mut s, dir) = (session(), folder("fallback"));
    let photo = image_bytes(image::ImageFormat::Jpeg, 9);
    let plain = frame_with_image(&mut s, 0, &photo);
    let configured = s.execute("node.create", &json!({"type": "frame", "x": 200, "width": 40, "height": 40})).unwrap()["id"].as_u64().unwrap();
    s.execute("export.add", &json!({"ids": [configured], "setting": {"size": "1x", "format": "svg"}})).unwrap();
    let params = json!({"ids": [plain, configured], "dir": dir, "fallback": {"format": "png", "scale": 2}});

    let first = export(&mut s, params.clone());
    let of = |layer: u64, source: &str| {
        assets(&first).iter().find(|a| a["source"] == source && a["layers"].as_array().unwrap().iter().any(|l| l["id"] == layer)).cloned()
    };
    let composite = of(plain, "rendered").expect("the plain frame rendered");
    let png = image::open(composite["path"].as_str().unwrap()).unwrap();
    assert_eq!((png.width(), png.height()), (200, 100), "at the fallback scale");
    let composite = png.to_rgba8();
    let jpeg = image::load_from_memory(&photo).unwrap().to_rgb8();
    for (x, y) in [(2, 2), (13, 5)] {
        let pixel = composite.get_pixel((2 * x + 1) * 200 / 32, (2 * y + 1) * 100 / 16);
        let expected = jpeg.get_pixel(x, y);
        assert_eq!(pixel[3], 255);
        assert!((0..3).all(|i| pixel[i].abs_diff(expected[i]) < 24), "{pixel:?} at ({x}, {y}), expected {expected:?}");
    }
    let original = assets(&first).iter().find(|a| a["source"] == "original").expect("the photo itself");
    assert_eq!(std::fs::read(original["path"].as_str().unwrap()).unwrap(), photo);
    assert!(of(configured, "vector").is_some(), "its own setting: {first}");
    assert!(of(configured, "rendered").is_none(), "no fallback for a layer with settings: {first}");
    assert_eq!(first["written"], 3, "{first}");

    let second = export(&mut s, params);
    assert_eq!((second["written"].as_u64(), second["reused"].as_u64()), (Some(0), Some(3)));
}

#[test]
fn xml_fallback_lists_the_omitted_photo_on_the_rendered_layer() {
    let mut s = session();
    let frame = frame_with_image(&mut s, 0, &image_bytes(image::ImageFormat::Jpeg, 9));
    let listed = export(&mut s, json!({"ids": [frame], "fallback": {"format": "xml"}}));
    let xml = assets(&listed).iter().find(|a| a["format"] == "xml").unwrap();
    let layer = &xml["layers"][0];
    assert_eq!(layer["id"], frame);
    assert!(layer["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("image fills were left out")));
    assert!(assets(&listed).iter().any(|a| a["source"] == "original" && a["format"] == "jpg"));
}

#[test]
fn only_named_roots_receive_a_fallback_render() {
    let mut s = session();
    let frame = frame_with_image(&mut s, 0, &image_bytes(image::ImageFormat::Jpeg, 17));
    s.execute("select.set", &json!({"ids": [frame]})).unwrap();
    for params in [json!({"fallback": {}}), json!({"ids": null, "fallback": {}})] {
        let listed = export(&mut s, params);
        assert_eq!(assets(&listed).len(), 1);
        assert_eq!(assets(&listed)[0]["source"], "original");
    }
    for params in [json!({"id": frame, "fallback": {}}), json!({"ids": [frame, frame], "fallback": {}})] {
        let listed = export(&mut s, params);
        let rendered = assets(&listed).iter().find(|a| a["source"] == "rendered").unwrap();
        assert_eq!(rendered["layers"].as_array().unwrap().len(), 1);
        assert_eq!(rendered["layers"][0]["id"], frame);
    }
}

#[test]
fn fallback_roots_share_the_layer_limit_with_discovered_assets() {
    let mut s = session();
    let mut ids = Vec::new();
    let limit = crate::devinspect::MAX_ASSETS;
    for _ in 0..=limit {
        let frame = s.execute("node.create", &json!({"type": "frame", "width": 2, "height": 2})).unwrap();
        ids.push(frame["id"].clone());
    }
    let data = base64::engine::general_purpose::STANDARD.encode(image_bytes(image::ImageFormat::Jpeg, 7));
    s.execute("image.place", &json!({"parent": ids[0], "data": data, "width": 2})).unwrap();
    let listed = export(&mut s, json!({"ids": ids, "fallback": {}}));
    assert_eq!(listed["truncated"]["maxAssets"], limit);
    let layers: Vec<_> = assets(&listed).iter().flat_map(|a| a["layers"].as_array().unwrap()).map(|l| &l["id"]).collect();
    assert_eq!(layers.len(), limit);
    assert!(ids[..limit].iter().all(|id| layers.contains(&id)));
    assert!(!layers.contains(&&ids[limit]));
}

#[test]
fn a_full_frame_keeps_its_requested_render_in_a_dry_run() {
    let mut s = session();
    let frame = s.execute("node.create", &json!({"type": "frame", "width": 2, "height": 2})).unwrap()["id"].clone();
    let data = base64::engine::general_purpose::STANDARD.encode(image_bytes(image::ImageFormat::Jpeg, 7));
    let limit = crate::devinspect::MAX_ASSETS;
    for _ in 0..limit {
        s.execute("image.place", &json!({"parent": frame, "data": data, "width": 2})).unwrap();
    }
    let listed = export(&mut s, json!({"ids": [frame], "fallback": {}}));
    assert_eq!(listed["truncated"]["maxAssets"], limit);
    let png = assets(&listed).iter().find(|a| a["format"] == "png").unwrap();
    assert_eq!(png["layers"][0]["id"], frame);
    let photo = assets(&listed).iter().find(|a| a["source"] == "original").unwrap();
    assert_eq!(photo["layers"].as_array().unwrap().len(), limit - 1);
}

#[test]
fn without_a_fallback_a_plain_frame_gives_only_its_parts_and_a_bad_one_is_refused() {
    let mut s = session();
    let plain = frame_with_image(&mut s, 0, &image_bytes(image::ImageFormat::Png, 10));
    let v = export(&mut s, json!({"ids": [plain]}));
    assert!(assets(&v).iter().all(|a| a["source"] == "original"), "{v}");
    for bad in [json!({"scale": 0}), json!({"format": "gifx"}), json!("png")] {
        assert!(s.execute("file.exportAssets", &json!({"ids": [plain], "fallback": bad})).is_err(), "{bad}");
    }
}
