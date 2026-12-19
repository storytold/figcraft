//! Characters a text's own font lacks, and the `.fig` export (#2524). Inter has no Arabic letters;
//! the app that opens the file picks its own fallback for them, so the export says which font
//! draws them here, and drawing Arabic with a Noto font keeps that the likeliest match.

use serde_json::json;

use crate::Session;

fn built_in(family: &str) -> bool {
    figcraft_text::find_face(family, "Regular").is_some_and(|f| f.family == family)
}

/// What the export says about fallback fonts, for one text layer: its notes, and a check that none
/// of it is among the warnings (what was left out, which `--strict` refuses to write).
fn fallback_warnings(characters: &str, family: &str) -> Vec<String> {
    let mut s = Session::new();
    let id = s.execute("text.create", &json!({"text": characters, "x": 0, "y": 0})).unwrap()["id"].clone();
    s.execute("node.set", &json!({"id": id, "props": {"fontFamily": family}})).unwrap();
    let r = s.execute("file.export", &json!({"format": "fig"})).unwrap();
    let lacking = |key: &str| -> Vec<String> {
        r[key].as_array().into_iter().flatten().filter_map(|w| w.as_str()).filter(|w| w.contains("font lacks")).map(String::from).collect()
    };
    assert!(lacking("warnings").is_empty(), "{:?}", r["warnings"]);
    lacking("notes")
}

#[test]
fn arabic_comes_from_the_built_in_noto_face_ahead_of_system_fonts() {
    if !built_in("Noto Sans Arabic") {
        eprintln!("no Noto Sans Arabic; skipping");
        return;
    }
    // The fallbacks a desktop has beside the built-in ones (Arial has Arabic letters too).
    figcraft_text::scan_system_fonts();
    // "salam" between two Latin words: the built-in Noto face draws it, not a system font.
    let warnings = fallback_warnings("Hi سلام you", "Inter");
    assert!(warnings.iter().any(|w| w.contains("Noto Sans Arabic")), "{warnings:?}");
    assert!(warnings.iter().all(|w| !w.contains("Arial")), "{warnings:?}");
    // The Latin words stay with Inter: no fallback is named for text it covers.
    assert!(fallback_warnings("Hi there", "Inter").is_empty());
}

#[test]
fn text_in_the_library_store_is_not_in_the_warning() {
    let mut s = Session::new();
    let id = s.execute("text.create", &json!({"text": "Hi سلام", "x": 0, "y": 0})).unwrap()["id"].clone();
    let text = crate::NodeId(id.as_u64().unwrap());
    let doc = s.doc_mut().unwrap();
    // Out of the pages, into the store a library import keeps its layers in: the file has no such text.
    let store = doc.ensure_library_store();
    doc.reparent(text, store, None).unwrap();
    assert!(crate::cmd::file::fig_notes(doc).is_empty());
}

#[test]
fn colour_emoji_are_named_when_the_texts_font_lacks_them() {
    if !built_in("Inter") {
        eprintln!("no Inter; skipping");
        return;
    }
    figcraft_text::scan_system_fonts();
    if !figcraft_text::EMOJI_FAMILIES.iter().any(|f| figcraft_text::find_face(f, "Regular").is_some()) {
        eprintln!("no colour emoji font; skipping");
        return;
    }
    let notes = fallback_warnings("Hi 😀 there", "Inter");
    assert!(notes.iter().any(|w| figcraft_text::EMOJI_FAMILIES.iter().any(|f| w.contains(f))), "{notes:?}");
}

#[test]
fn a_fallback_font_is_named_in_a_warning() {
    if !built_in("Figtree") || !built_in("Inter") {
        eprintln!("no Figtree or Inter; skipping");
        return;
    }
    // Figtree has no Greek letters; Inter, the first fallback, has.
    let warnings = fallback_warnings("Hi αβγ", "Figtree");
    assert!(warnings.iter().any(|w| w.contains("Inter")), "{warnings:?}");
    assert!(fallback_warnings("Hi there", "Figtree").is_empty());
}
