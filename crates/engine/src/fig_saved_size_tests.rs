//! An opened `.fig` keeps the size its file saved for auto-size text (#2934): the file measured it
//! with its own fonts, and ours, a slightly different version, would move the text and the frames
//! around it on the next edit. The saved size holds until the text itself changes.

use base64::Engine as _;
use figcraft_doc::NodeId;
use serde_json::{Value, json};

use crate::Session;

fn id(v: &Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// A file with `text` (auto `resize`) at a size its fonts gave it, 3 px wider and 2 px taller than
/// ours, beside a rectangle; opened in a new session. Returns the session, the text and the rectangle.
fn opened(resize: &str) -> (Session, NodeId, NodeId) {
    let mut s = Session::new();
    let text = id(&s.execute("text.create", &json!({"text": "A label that keeps its saved width", "x": 0, "y": 0})).unwrap());
    s.execute("node.set", &json!({"id": text, "props": {"textAutoResize": resize}})).unwrap();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 100, "width": 50, "height": 20})).unwrap();
    // Another font version set the text a little wider and taller.
    let n = s.doc_mut().unwrap().node_mut(text).unwrap();
    (n.width, n.height) = (n.width + 3.0, n.height + 2.0);
    let exported = s.execute("file.export", &json!({"format": "fig"})).unwrap();
    // One file per call: tests run in parallel.
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let k = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("figcraft-saved-size-{}-{k}.fig", std::process::id()));
    std::fs::write(&path, base64::engine::general_purpose::STANDARD.decode(exported["data"].as_str().unwrap()).unwrap()).unwrap();
    let mut opened = Session::new();
    opened.execute("file.open", &json!({"path": path.to_string_lossy()})).unwrap();
    let _ = std::fs::remove_file(&path);
    let doc = opened.doc().unwrap();
    let find = |name: &str| doc.nodes().find(|n| n.kind.type_name() == name).unwrap().id;
    let (text, rect) = (find("TEXT"), find("RECTANGLE"));
    (opened, text, rect)
}

fn size(s: &Session, id: NodeId) -> (f64, f64) {
    let n = s.doc().unwrap().node(id).unwrap();
    (n.width, n.height)
}

#[test]
fn an_unrelated_edit_keeps_the_saved_size_of_auto_size_text() {
    for resize in ["widthAndHeight", "height"] {
        let (mut s, text, rect) = opened(resize);
        let saved = size(&s, text);
        s.execute("node.set", &json!({"id": rect, "props": {"name": "Renamed"}})).unwrap();
        s.execute("node.set", &json!({"id": text, "props": {"name": "Renamed text"}})).unwrap();
        assert_eq!(size(&s, text), saved, "{resize}");
        // Asked to measure again (a font arrived), it still takes the file's size.
        s.execute("text.refit", &json!({})).unwrap();
        assert_eq!(size(&s, text), saved, "{resize}: refit");
    }
}

#[test]
fn editing_the_text_measures_it_again() {
    for resize in ["widthAndHeight", "height"] {
        let (mut s, text, _) = opened(resize);
        let saved = size(&s, text);
        s.execute("text.set", &json!({"id": text, "text": "A label that keeps its saved width!"})).unwrap();
        let edited = size(&s, text);
        assert_ne!(edited, saved, "{resize}: edited text takes our measure");
        // Typing the saved text back brings the saved size back: it is the file's measure of it.
        s.execute("text.set", &json!({"id": text, "text": "A label that keeps its saved width"})).unwrap();
        assert_eq!(size(&s, text), saved, "{resize}: the saved text again");
    }
}

#[test]
fn an_auto_height_text_measures_again_at_another_width() {
    let (mut s, text, _) = opened("height");
    let (w, h) = size(&s, text);
    s.execute("node.set", &json!({"id": text, "props": {"width": w + 40.0}})).unwrap();
    assert_ne!(size(&s, text).1, h, "a wider box takes our height");
}
