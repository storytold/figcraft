//! `inspect.exportUno`: the Uno code of a layer written to a folder with every PNG asset it
//! refers to, at the path the code uses.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde_json::{Value, json};

use crate::Session;
use crate::components::tests::{ex, idv};
use figcraft_doc::NodeId;

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("figcraft-uno-export-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::canonicalize(dir).unwrap()
}

fn image_data(format: image::ImageFormat, seed: u8) -> String {
    let img = image::RgbImage::from_fn(16, 8, |x, y| image::Rgb([x as u8 * 16, y as u8 * 32, seed]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, format).unwrap();
    base64::engine::general_purpose::STANDARD.encode(out.into_inner())
}

fn place(s: &mut Session, parent: NodeId, name: &str, format: image::ImageFormat, seed: u8) -> NodeId {
    let data = image_data(format, seed);
    idv(&ex(s, "image.place", json!({"data": data, "parent": parent, "x": 0, "y": 0, "width": 40, "height": 20, "name": name})))
}

fn frame(s: &mut Session, name: &str) -> NodeId {
    idv(&ex(s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 100, "name": name})))
}

/// Every `Assets/<name>.png` the code refers to, as a path in the folder.
fn referenced(code: &str) -> BTreeSet<String> {
    code.split("ms-appx:///").skip(1).filter_map(|rest| rest.split('"').next()).map(str::to_string).collect()
}

fn paths(r: &Value) -> Vec<String> {
    r["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap().to_string()).collect()
}

/// A frame with image fills (a PNG, a JPEG and two layers with the same name) and a vector a path
/// can't draw.
fn hero(s: &mut Session) -> NodeId {
    let f = frame(s, "Hero");
    place(s, f, "Photo", image::ImageFormat::Png, 1);
    place(s, f, "Photo", image::ImageFormat::Png, 2);
    place(s, f, "Banner", image::ImageFormat::Jpeg, 3);
    let star = idv(&ex(s, "node.create", json!({"type": "star", "parent": f, "name": "Badge", "x": 100, "y": 0, "width": 40, "height": 40})));
    ex(s, "node.set", json!({"id": star, "props": {"fills": ["#FF0000", "#00FF00"]}}));
    f
}

#[test]
fn every_asset_path_in_the_code_exists_in_the_folder_as_a_png() {
    let (mut s, dir) = (Session::new(), folder("all"));
    let f = hero(&mut s);
    let r = ex(&mut s, "inspect.exportUno", json!({"id": f, "dir": dir}));
    assert_eq!(r["skipped"].as_array().map(Vec::len), Some(0), "{r}");
    let code = std::fs::read_to_string(dir.join("HeroView.cs")).unwrap();
    let shown = ex(&mut s, "inspect.code", json!({"id": f, "language": "uno"}))["code"].as_str().unwrap().to_string();
    assert_eq!(code, shown, "the file is the code the Inspect tab shows");
    let refs = referenced(&code);
    assert_eq!(refs.len(), 4, "two photos, a banner and the badge: {code}");
    for r in &refs {
        let bytes = std::fs::read(dir.join(r)).unwrap_or_else(|_| panic!("{r} is missing"));
        assert_eq!(image::guess_format(&bytes).ok(), Some(image::ImageFormat::Png), "{r}");
    }
    // Nothing is written that the code doesn't refer to.
    let pngs = std::fs::read_dir(dir.join("Assets")).unwrap().count();
    assert_eq!(pngs, refs.len());
}

#[test]
fn a_png_fill_is_the_files_own_bytes_and_other_formats_become_png() {
    let (mut s, dir) = (Session::new(), folder("sources"));
    let f = hero(&mut s);
    let r = ex(&mut s, "inspect.exportUno", json!({"id": f, "dir": dir}));
    let by_source = |src: &str| r["files"].as_array().unwrap().iter().filter(|x| x["source"] == src).count();
    assert_eq!((by_source("code"), by_source("original"), by_source("converted"), by_source("rendered")), (1, 2, 1, 1), "{r}");
    let photo = std::fs::read(dir.join("Assets/photo.png")).unwrap();
    let original = base64::engine::general_purpose::STANDARD.decode(image_data(image::ImageFormat::Png, 1)).unwrap();
    assert_eq!(photo, original, "not re-encoded");
}

#[test]
fn a_rendered_layer_leaves_its_opacity_to_the_code() {
    let (mut s, dir) = (Session::new(), folder("opacity"));
    let f = hero(&mut s);
    let badge = *s.doc().unwrap().node(f).unwrap().children.last().unwrap();
    ex(&mut s, "node.set", json!({"id": badge, "props": {"opacity": 0.5}}));
    ex(&mut s, "inspect.exportUno", json!({"id": f, "dir": dir}));
    let code = std::fs::read_to_string(dir.join("HeroView.cs")).unwrap();
    assert!(code.contains(".Opacity(0.5)"), "{code}");
    let png = image::load_from_memory(&std::fs::read(dir.join("Assets/badge.png")).unwrap()).unwrap().to_rgba8();
    assert!(png.pixels().any(|p| p[3] == 255), "the picture is drawn opaque");
}

/// A wide star with two fills (a path can't draw it, so it is an image) in `parent`.
fn wide_badge(s: &mut Session, parent: NodeId) -> NodeId {
    let star = idv(&ex(s, "node.create", json!({"type": "star", "parent": parent, "name": "Badge", "x": 10, "y": 10, "width": 80, "height": 20})));
    ex(s, "node.set", json!({"id": star, "props": {"fills": ["#FF0000", "#00FF00"]}}));
    star
}

fn badge_png(dir: &Path) -> image::RgbaImage {
    image::load_from_memory(&std::fs::read(dir.join("Assets/badge.png")).unwrap()).unwrap().to_rgba8()
}

#[test]
fn a_rendered_layer_leaves_the_turns_of_the_frames_around_it_to_the_code() {
    let (mut s, dir) = (Session::new(), folder("turned"));
    let f = frame(&mut s, "Turned");
    wide_badge(&mut s, f);
    ex(&mut s, "node.set", json!({"id": f, "props": {"rotation": 90}}));
    ex(&mut s, "inspect.exportUno", json!({"id": f, "dir": dir}));
    let code = std::fs::read_to_string(dir.join("TurnedView.cs")).unwrap();
    assert!(code.contains("RotateTransform"), "the code turns the frame: {code}");
    let png = badge_png(&dir);
    assert!(png.width() > png.height() * 2, "drawn as wide as the layer, not turned with its frame: {}x{}", png.width(), png.height());
}

#[test]
fn a_hidden_layer_a_component_property_shows_is_drawn() {
    let (mut s, dir) = (Session::new(), folder("hidden"));
    let f = frame(&mut s, "Card");
    let star = wide_badge(&mut s, f);
    let c = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    ex(&mut s, "component.addProperty", json!({"id": star, "name": "Show badge", "type": "boolean", "default": false}));
    ex(&mut s, "node.set", json!({"id": star, "props": {"visible": false}}));
    let r = ex(&mut s, "inspect.exportUno", json!({"id": c, "dir": dir}));
    let code = std::fs::read_to_string(dir.join(r["files"][0]["path"].as_str().unwrap())).unwrap();
    assert!(code.contains("showBadge ? Visibility.Visible") && code.contains("Assets/badge.png"), "{code}");
    assert!(badge_png(&dir).pixels().any(|p| p[3] == 255), "the picture holds the badge");
}

#[test]
fn asset_names_are_unique_and_safe_on_every_file_system() {
    let mut s = Session::new();
    let f = frame(&mut s, "Con");
    for (i, name) in ["CON", "con", "Aux / Nul", "..\\..\\evil"].into_iter().enumerate() {
        place(&mut s, f, name, image::ImageFormat::Png, i as u8);
    }
    let r = ex(&mut s, "inspect.exportUno", json!({"id": f}));
    let all = paths(&r);
    let unique: BTreeSet<String> = all.iter().map(|p| p.to_lowercase()).collect();
    assert_eq!(unique.len(), all.len(), "{all:?}");
    for p in &all {
        let file = Path::new(p).file_name().and_then(|n| n.to_str()).unwrap();
        assert!(!crate::file_access::device_name(file), "{p}");
        assert!(p.split('/').all(|seg| !seg.is_empty() && seg != ".." && !seg.contains('\\')), "{p}");
        assert!(r["files"].as_array().unwrap().iter().any(|x| x["path"] == p.as_str() && x["data"].is_string()), "no folder: the files come back");
    }
}

#[test]
fn without_a_folder_the_files_can_come_back_as_one_zip() {
    let mut s = Session::new();
    let f = hero(&mut s);
    let r = ex(&mut s, "inspect.exportUno", json!({"id": f, "zip": true}));
    let zip = base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap()).unwrap();
    for p in paths(&r) {
        assert!(zip.windows(p.len()).any(|w| w == p.as_bytes()), "{p} in the zip");
        assert!(r["files"].as_array().unwrap().iter().all(|x| x.get("data").is_none()));
    }
}

#[test]
fn a_bad_folder_or_layer_is_refused() {
    let mut s = Session::new();
    let f = frame(&mut s, "Box");
    assert!(s.execute("inspect.exportUno", &json!({"id": f, "dir": 3})).is_err());
    assert!(s.execute("inspect.exportUno", &json!({"id": 999_999})).is_err());
}

#[test]
fn annotation_comments_follow_uno_exports_without_renaming_the_file() {
    let mut s = Session::new();
    let f = frame(&mut s, "Hero");
    ex(&mut s, "annotation.add", json!({"id": f, "label": "partial class Unrelated"}));
    let plain = ex(&mut s, "inspect.exportUno", json!({"id": f}));
    let annotated = ex(&mut s, "inspect.exportUno", json!({"id": f, "includeAnnotations": true}));
    assert_eq!(paths(&plain), paths(&annotated));
    let bytes = base64::engine::general_purpose::STANDARD.decode(annotated["files"][0]["data"].as_str().unwrap()).unwrap();
    let snippet = ex(&mut s, "inspect.code", json!({"id": f, "language": "uno", "includeAnnotations": true}));
    let code = String::from_utf8(bytes).unwrap();
    assert!(code.contains("partial class Unrelated"));
    assert_eq!(code, snippet["code"]);
}
