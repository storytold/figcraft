//! Spell check while editing text (`content::spelling`): misspelled words are found with their
//! char ranges and suggestions, added and ignored words aren't flagged, the edited text's
//! underlines follow its changes, and text in other scripts or with multi-byte chars keeps its
//! ranges right.

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn text(s: &mut Session, t: &str) -> Value {
    s.execute("text.create", &json!({"text": t, "x": 0, "y": 0})).unwrap()["id"].clone()
}

/// The misspelled words `text.spellcheck` reports for layer `id`.
fn flagged(s: &mut Session, id: &Value) -> Vec<String> {
    let r = s.execute("text.spellcheck", &json!({"id": id})).unwrap();
    r["words"].as_array().unwrap().iter().map(|w| w["word"].as_str().unwrap().to_string()).collect()
}

#[test]
fn a_misspelled_word_is_found_with_its_range_and_the_right_suggestion() {
    let mut s = Session::new();
    let id = text(&mut s, "I will recieve the parcel");
    let r = s.execute("text.spellcheck", &json!({"id": id})).unwrap();
    let words = r["words"].as_array().unwrap();
    assert_eq!(words.len(), 1, "only the misspelled word: {r}");
    let w = &words[0];
    assert_eq!(w["word"], "recieve");
    let (a, b) = (w["start"].as_u64().unwrap() as usize, w["end"].as_u64().unwrap() as usize);
    assert_eq!("I will recieve the parcel".chars().skip(a).take(b - a).collect::<String>(), "recieve");
    let sugg: Vec<&str> = w["suggestions"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
    assert!(sugg.contains(&"receive"), "{sugg:?}");
    assert!(sugg.len() <= crate::spelling::MAX_SUGGESTIONS);
    // `index` narrows it to the word there (just after it counts); a correct word gives none.
    let at = s.execute("text.spellcheck", &json!({"id": id, "index": b})).unwrap();
    assert_eq!(at["words"][0]["word"], "recieve");
    assert!(s.execute("text.spellcheck", &json!({"id": id, "index": 1})).unwrap()["words"].as_array().unwrap().is_empty());
}

#[test]
fn added_and_ignored_words_are_not_flagged() {
    let mut s = Session::new();
    let id = text(&mut s, "Zorblax met Quuxly");
    assert_eq!(flagged(&mut s, &id), ["Zorblax", "Quuxly"]);
    s.execute("text.addWord", &json!({"word": "Zorblax"})).unwrap();
    assert!(s.prefs.dictionary.contains(&"zorblax".to_string()), "kept in preferences, lowercased");
    assert!(s.prefs_unsaved, "the preferences are saved");
    s.execute("text.ignoreWord", &json!({"word": "quuxly"})).unwrap();
    assert!(flagged(&mut s, &id).is_empty(), "added and ignored words pass in any case");
    // The dictionary survives a save of the preferences; ignored words don't.
    let prefs: crate::Prefs = serde_json::from_value(serde_json::to_value(&s.prefs).unwrap()).unwrap();
    let mut again = Session::new();
    again.prefs = prefs;
    let id = text(&mut again, "Zorblax met Quuxly");
    assert_eq!(flagged(&mut again, &id), ["Quuxly"]);
    for bad in [json!({}), json!({"word": ""}), json!({"word": "two words"}), json!({"word": "a".repeat(65)})] {
        assert!(s.execute("text.addWord", &bad).is_err(), "{bad} is refused");
    }
}

#[test]
fn the_edited_text_is_underlined_and_follows_its_changes() {
    let mut s = Session::new();
    let id = text(&mut s, "a speling test");
    s.sync_spelling();
    assert!(s.misspelled().is_empty(), "nothing is underlined while no text is edited");
    s.execute("text.edit.begin", &json!({"id": id, "caret": 0})).unwrap();
    s.sync_spelling();
    assert_eq!(s.misspelled(), [(2, 9)]);
    // Picking a suggestion replaces the word as part of the edit; the underline goes.
    s.execute("text.replaceWord", &json!({"index": 4, "with": "spelling"})).unwrap();
    s.sync_spelling();
    assert!(s.misspelled().is_empty());
    let chars = s.doc().unwrap().node(id_of(&id).unwrap()).unwrap().kind.text().unwrap().characters.clone();
    assert_eq!(chars, "a spelling test");
    // Check spelling off: no underlines, and on again brings them back.
    s.execute("text.edit.insert", &json!({"text": " wrod"})).unwrap();
    s.execute("text.checkSpelling", &json!({"on": false})).unwrap();
    s.sync_spelling();
    assert!(s.misspelled().is_empty());
    assert_eq!(crate::cmd::view::checked(&s, "text.checkSpelling"), Some(false));
    s.execute("text.checkSpelling", &json!({})).unwrap();
    s.sync_spelling();
    assert_eq!(s.misspelled().len(), 1);
    assert!(s.execute("text.replaceWord", &json!({"index": 0, "with": "two\nlines"})).is_err());
}

#[test]
fn ranges_are_chars_and_other_scripts_and_addresses_are_skipped() {
    let mut s = Session::new();
    // Multi-byte chars before the word (an emoji, accents, CJK) keep its char range right.
    let t = "👋 café 日本語 Привет teh www.exampel.com";
    let id = text(&mut s, t);
    let r = s.execute("text.spellcheck", &json!({"id": id})).unwrap();
    let words = r["words"].as_array().unwrap();
    assert_eq!(words.iter().map(|w| w["word"].as_str().unwrap()).collect::<Vec<_>>(), ["teh"], "{r}");
    let (a, b) = (words[0]["start"].as_u64().unwrap() as usize, words[0]["end"].as_u64().unwrap() as usize);
    assert_eq!(t.chars().skip(a).take(b - a).collect::<String>(), "teh");
    assert!(words[0]["suggestions"].as_array().unwrap().iter().any(|w| w == "the"), "{r}");
    // Not a text layer, nothing to check, an unknown layer: refused, never a panic.
    let rect = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap()["id"].clone();
    assert!(s.execute("text.spellcheck", &json!({"id": rect})).is_err());
    assert!(s.execute("text.spellcheck", &json!({"id": 999_999})).is_err());
    s.set_selection(Vec::new());
    assert!(s.execute("text.spellcheck", &json!({})).is_err());
    assert!(s.execute("text.spellcheck", &json!({"id": id, "index": -1})).is_err());
    assert!(s.execute("text.replaceWord", &json!({"index": 0, "with": "x"})).is_err(), "not editing");
}
