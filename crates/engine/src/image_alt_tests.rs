//! An image fill's alt text (`image.altText`): set per fill, read without changing the document,
//! refused on layers without an image fill, and kept by a save.

use figcraft_color::{Color, ImageScaleMode, Paint, PaintKind};
use figcraft_doc::NodeId;
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

/// A layer whose fills are [image, solid, image], and a plain layer.
fn setup() -> (Session, NodeId, NodeId) {
    let mut s = Session::new();
    let rect = |s: &mut Session, x: f64| id_of(&ex(s, "shape.rectangle", json!({"x": x, "y": 0, "width": 32, "height": 32}))["id"]).unwrap();
    let (id, plain) = (rect(&mut s, 0.0), rect(&mut s, 100.0));
    s.doc_mut().unwrap().get_mut(id).unwrap().fills =
        vec![Paint::image("a", ImageScaleMode::Fill), Paint::solid(Color::DEFAULT_SHAPE), Paint::image("b", ImageScaleMode::Fill)];
    (s, id, plain)
}

fn alt(s: &Session, id: NodeId, k: usize) -> String {
    let PaintKind::Image(img) = &s.doc().unwrap().node(id).unwrap().fills[k].kind else { panic!("fill {k} is an image") };
    img.alt.clone()
}

#[test]
fn alt_text_goes_to_the_image_fills_named_and_survives_a_save() {
    let (mut s, id, _) = setup();
    assert_eq!(ex(&mut s, "image.altText", json!({"id": id}))["alt"], json!(""), "none at first");
    ex(&mut s, "image.altText", json!({"id": id, "index": 2, "alt": "  A red bicycle  "}));
    assert_eq!((alt(&s, id, 0), alt(&s, id, 2)), (String::new(), "A red bicycle".to_string()), "only fill 2, trimmed");
    assert_eq!(ex(&mut s, "image.altText", json!({"id": id, "index": 2}))["alt"], json!("A red bicycle"));
    ex(&mut s, "image.altText", json!({"id": id, "alt": "Logo"}));
    assert_eq!((alt(&s, id, 0), alt(&s, id, 2)), ("Logo".to_string(), "Logo".to_string()), "without index every image fill");

    let text = figcraft_format::to_json(s.doc().unwrap()).unwrap().to_string();
    let (back, _) = figcraft_format::from_json(&text).unwrap();
    let PaintKind::Image(img) = &back.node(id).unwrap().fills[2].kind else { panic!("an image fill") };
    assert_eq!(img.alt, "Logo", "the alt text survives a save");

    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], json!(true));
    assert_eq!(alt(&s, id, 0), "", "setting it is one undo step");
}

#[test]
fn a_texts_alt_text_goes_to_the_image_fill_its_characters_show() {
    let mut s = Session::new();
    let text = id_of(&ex(&mut s, "text.create", json!({"text": "Hello", "x": 0, "y": 0}))["id"]).unwrap();
    // The layer's own fill is a solid; every character shows one image fill of its own.
    let n = s.doc_mut().unwrap().get_mut(text).unwrap();
    n.fills = vec![Paint::solid(Color::BLACK)];
    let figcraft_doc::NodeKind::Text(t) = &mut n.kind else { panic!("a text") };
    t.style.fills = Some(vec![Paint::image("a", ImageScaleMode::Fill)]);

    ex(&mut s, "image.altText", json!({"id": text, "index": 0, "alt": "Sunset"}));
    let n = s.doc().unwrap().node(text).unwrap();
    let shown = crate::cmd::lists::character_fills(n).unwrap();
    let PaintKind::Image(img) = &shown[0].kind else { panic!("the characters still show the image: {shown:?}") };
    assert_eq!(img.alt, "Sunset", "the image the Fill section lists takes it");
    assert_eq!(ex(&mut s, "image.altText", json!({"id": text}))["alt"], json!("Sunset"), "and reads it back");
}

#[test]
fn alt_text_needs_an_image_fill_and_text() {
    let (mut s, id, plain) = setup();
    for (p, says) in [
        (json!({"id": plain, "alt": "x"}), "no image fill"),
        (json!({"id": id, "index": 1, "alt": "x"}), "isn't an image fill"),
        (json!({"id": id, "index": 3, "alt": "x"}), "has no fill 3"),
        (json!({"id": id, "alt": 5}), "alt: text"),
    ] {
        let err = s.execute("image.altText", &p).unwrap_err().to_string();
        assert!(err.contains(says), "{p}: {err}");
    }
    assert!(s.execute("image.altText", &json!({"ids": [id, plain], "alt": "x"})).is_err(), "every layer needs one");
    assert_eq!(alt(&s, id, 0), "", "a refused edit changes nothing");
}
