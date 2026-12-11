//! An exported `.fig` file names the font that draws the characters a text's own font lacks
//! (#2524): Inter has no Arabic letters, and each app's own stand-in for them has its own width,
//! so the same line wraps elsewhere. Read back through the real import.

use base64::Engine as _;
use figcraft_doc::{Document, TextData};
use serde_json::json;

use crate::Session;

const ARABIC: &str = "Noto Sans Arabic";

fn export_and_read_back(characters: &str) -> (TextData, TextData, Vec<String>) {
    let mut s = Session::new();
    s.execute("text.create", &json!({"text": characters, "x": 0, "y": 0})).unwrap();
    let r = s.execute("file.export", &json!({"format": "fig"})).unwrap();
    let bytes = base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap()).unwrap();
    let (back, _) = crate::cmd::file::load_bytes(&bytes, "fallback.fig").unwrap();
    let warnings = r["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str().map(String::from)).collect();
    (only_text(s.doc().unwrap()), only_text(&back), warnings)
}

fn only_text(doc: &Document) -> TextData {
    doc.nodes().find_map(|n| n.kind.text().cloned()).unwrap()
}

fn arabic_built_in() -> bool {
    figcraft_text::find_face(ARABIC, "Regular").is_some_and(|f| f.family == ARABIC)
}

#[test]
fn characters_the_font_lacks_name_the_font_that_draws_them() {
    if !arabic_built_in() {
        eprintln!("no Noto Sans Arabic; skipping");
        return;
    }
    // The fallbacks a desktop has beside the built-in ones (Arial has Arabic letters too).
    figcraft_text::scan_system_fonts();
    // "salam" between two Latin words.
    let (here, there, warnings) = export_and_read_back("Hi سلام you");
    assert_eq!(there.style_at(0).font_family, here.style.font_family);
    assert_eq!(there.style_at(3).font_family, ARABIC);
    assert_eq!(there.style_at(10).font_family, here.style.font_family);
    assert!(warnings.iter().any(|w| w.contains(ARABIC)), "{warnings:?}");
    // Only the written file changes.
    assert!(here.runs.is_empty(), "{here:?}");
}

#[test]
fn a_text_its_font_covers_is_written_as_it_is() {
    let (here, there, warnings) = export_and_read_back("Hello there");
    assert_eq!(there.style.font_family, here.style.font_family);
    assert!(there.runs.is_empty(), "{there:?}");
    assert!(!warnings.iter().any(|w| w.contains("lacks")), "{warnings:?}");
}

#[test]
fn a_styled_text_wholly_in_a_fallback_font_keeps_its_style() {
    if !arabic_built_in() {
        eprintln!("no Noto Sans Arabic; skipping");
        return;
    }
    let mut s = Session::new();
    let id = s.execute("text.create", &json!({"text": "سلام", "x": 0, "y": 0})).unwrap()["id"].clone();
    s.execute("style.create", &json!({"type": "text", "name": "Body", "from": id})).unwrap();
    let (bytes, warnings) = crate::cmd::file::fig_bytes(s.doc().unwrap()).unwrap();
    let (back, _) = crate::cmd::file::load_bytes(&bytes, "styled.fig").unwrap();
    assert!(back.nodes().any(|n| n.styles.text.is_some()), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("text style")), "{warnings:?}");
}
