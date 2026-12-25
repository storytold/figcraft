//! `file.open {data, whole: true}`: a file that lost content opens nothing; a repaired one opens.

use base64::Engine as _;
use serde_json::{Value, json};

use crate::{EngineError, Session};

/// A file with an image, a version, a branch and a published library, and a member of each.
fn file() -> (Vec<u8>, [String; 4]) {
    let mut s = Session::new();
    let mut run = |cmd: &str, p: Value| s.execute(cmd, &p).unwrap();
    let layer = run("node.create", json!({"type": "rectangle"}))["id"].clone();
    run("component.create", json!({"ids": [layer]}));
    run("library.publish", json!({}));
    let version = run("file.saveVersion", json!({"name": "First"}))["id"].as_str().unwrap().to_string();
    let branch = run("branch.create", json!({"name": "Try"}))["id"].as_str().unwrap().to_string();
    let image = image::RgbaImage::from_pixel(40, 40, image::Rgba([1, 2, 3, 255]));
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let (hash, _, _) = figcraft_format::add_image(s.docs[0].doc_mut(), png.into_inner()).unwrap();
    let members =
        [format!("images/{hash}"), format!("versions/{version}.json"), format!("branches/{branch}/head.json"), "library/document.json".into()];
    (super::file_bytes(&s.docs[0]).unwrap(), members)
}

fn open(s: &mut Session, bytes: &[u8], whole: bool) -> crate::Result<Value> {
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    s.execute("file.open", &json!({"data": data, "name": "Poster.figcraft", "whole": whole}))
}

#[test]
fn a_file_that_lost_content_opens_nothing() {
    let (bytes, members) = file();
    let mut s = Session::empty();
    open(&mut s, &bytes, true).expect("an intact file opens");
    for member in members {
        let mut damaged = bytes.clone();
        let at = damaged.windows(member.len()).position(|w| w == member.as_bytes()).unwrap() + member.len();
        // Past any extra field of the member's header, in its data.
        damaged[at + 40..at + 80].fill(0);
        let tabs = s.docs.len();
        let refused = open(&mut s, &damaged, true);
        assert!(matches!(refused, Err(EngineError::Incomplete(_))), "{member}: {refused:?}");
        assert_eq!(s.docs.len(), tabs, "{member}: a tab opened");
        open(&mut s, &damaged, false).expect("it opens as before without `whole`");
        assert_eq!(s.docs.len(), tabs + 1);
    }
}

#[test]
fn a_file_whose_content_is_all_there_opens_whatever_else_is_wrong_with_it() {
    let mut s = Session::new();
    let layer = s.execute("node.create", &json!({"type": "rectangle"})).unwrap()["id"].clone();
    s.execute("effect.add", &json!({"ids": [layer], "effect": {"type": "shader", "pattern": "code", "source": "sin(x"}})).unwrap();
    let bytes = super::file_bytes(s.ds().unwrap()).unwrap();
    let opened = open(&mut s, &bytes, true).unwrap();
    assert!(!opened["repairs"].as_array().unwrap().is_empty(), "the shader is reported");
}

#[test]
fn a_file_repaired_without_losing_anything_opens() {
    let mut json = figcraft_format::to_json(&Session::new().docs[0].doc).unwrap();
    let pages = json["pages"].as_array_mut().unwrap();
    pages.push(pages[0].clone());
    let mut s = Session::empty();
    let opened = open(&mut s, json.to_string().as_bytes(), true).unwrap();
    assert!(!opened["repairs"].as_array().unwrap().is_empty(), "the page listed twice is reported");
}

#[test]
fn a_file_whose_repair_removes_layers_opens_nothing_with_whole() {
    let mut s = Session::new();
    let mut run = |p: Value| s.execute("node.create", &p).unwrap()["id"].clone();
    let frame = run(json!({"type": "frame"}));
    let other = run(json!({"type": "frame"}));
    let child = run(json!({"type": "rectangle", "parent": frame}));
    let mut json = figcraft_format::to_json(&s.docs[0].doc).unwrap();
    // The frame lists the rectangle, which says another frame is its parent.
    json["nodes"][child.to_string()]["parent"] = other;
    let mut s = Session::empty();
    let refused = open(&mut s, json.to_string().as_bytes(), true);
    assert!(matches!(refused, Err(EngineError::Incomplete(_))), "{refused:?}");
    assert!(s.docs.is_empty(), "a tab opened");
    open(&mut s, json.to_string().as_bytes(), false).expect("it opens as before without `whole`");
}
