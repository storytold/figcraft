use super::*;
use crate::tools::{PointerEvent, PointerKind};
use figcraft_doc::{ListStyle, TextAutoResize, TextCase, TextDecoration};
use serde_json::json;

fn setup(text: &str) -> (Session, NodeId) {
    let mut s = Session::new();
    let r = s.execute("text.create", &json!({"text": text, "x": 0, "y": 0, "props": {"fontSize": 24}})).unwrap();
    let id = crate::params::id_of(&r["id"]).unwrap();
    (s, id)
}

fn data(s: &Session, id: NodeId) -> TextData {
    s.doc().unwrap().node(id).unwrap().kind.text().unwrap().clone()
}

fn sel(s: &Session) -> (usize, usize) {
    let te = s.ds().unwrap().text_edit.clone().unwrap();
    (te.anchor, te.caret)
}

#[test]
fn whole_editing_session_is_one_undo_step() {
    let (mut s, id) = setup("Hello");
    let undo_before = s.ds().unwrap().history.undo.len();
    begin(&mut s, id, Some(5), false).unwrap();
    insert(&mut s, " big").unwrap();
    insert(&mut s, " world").unwrap();
    key(&mut s, "Backspace", false, false, false).unwrap();
    // Styling a range mid-session joins the same step.
    set_caret(&mut s, 0, false).unwrap();
    set_caret(&mut s, 5, true).unwrap();
    s.execute("text.bold", &json!({})).unwrap();
    s.execute("text.alignCenter", &json!({})).unwrap();
    end(&mut s).unwrap();
    let t = data(&s, id);
    assert_eq!(t.characters, "Hello big worl");
    assert_eq!(t.style_at(0).font_style, "Bold");
    assert_eq!(t.style_at(6).font_style, "Regular");
    assert_eq!(s.ds().unwrap().history.undo.len(), undo_before + 1);
    s.undo().unwrap();
    let t = data(&s, id);
    assert_eq!(t.characters, "Hello");
    assert!(t.runs.is_empty());
    assert_eq!(t.align_h, figcraft_doc::TextAlignH::Left);
}

#[test]
fn typing_replaces_selection_and_paste_is_plain() {
    let (mut s, id) = setup("Hello world");
    begin(&mut s, id, None, false).unwrap();
    assert_eq!(sel(&s), (0, 11), "begin without caret selects all");
    select_word(&mut s, 7).unwrap();
    assert_eq!(sel(&s), (6, 11));
    insert(&mut s, "there").unwrap();
    assert_eq!(data(&s, id).characters, "Hello there");
    assert_eq!(sel(&s), (11, 11));
    // Pasted text: CRLF / CR / Unicode separators become newlines, other controls are dropped.
    insert(&mut s, "\r\na\rb\u{2029}c\u{0}\u{7}\td").unwrap();
    assert_eq!(data(&s, id).characters, "Hello there\na\nb\nc\td");
    insert(&mut s, "\u{1}").unwrap();
    assert_eq!(data(&s, id).characters, "Hello there\na\nb\nc\td");
    // Select the line (paragraph) then type over it.
    select_line(&mut s, 0).unwrap();
    assert_eq!(sel(&s), (0, 11));
    insert(&mut s, "Hi").unwrap();
    assert_eq!(data(&s, id).characters, "Hi\na\nb\nc\td");
    assert_eq!(selected_text(&s).as_deref(), Some(""));
    end(&mut s).unwrap();
}

#[test]
fn word_selection_classes() {
    let (mut s, id) = setup("foo,  bar_baz!\nnext");
    begin(&mut s, id, Some(0), false).unwrap();
    select_word(&mut s, 1).unwrap();
    assert_eq!(sel(&s), (0, 3));
    // Right after a word's last char selects the word.
    select_word(&mut s, 13).unwrap();
    assert_eq!(sel(&s), (6, 13));
    // A run of spaces.
    select_word(&mut s, 4).unwrap();
    assert_eq!(sel(&s), (4, 6));
    select_line(&mut s, 16).unwrap();
    assert_eq!(sel(&s), (15, 19));
    select_line(&mut s, 999).unwrap();
    assert_eq!(sel(&s), (15, 19));
    select_word(&mut s, 999).unwrap();
    assert_eq!(sel(&s), (15, 19));
    set_caret(&mut s, 999, false).unwrap();
    assert_eq!(sel(&s), (19, 19), "carets clamp to the text");
}

/// Thai vowels and tone marks belong to their letter's word: Alt+Arrow, Alt+Backspace and
/// double-click don't stop at them.
#[test]
fn thai_marks_belong_to_their_word() {
    let (mut s, id) = setup("กี่ปี น้ำ");
    begin(&mut s, id, Some(0), false).unwrap();
    key(&mut s, "Right", false, true, false).unwrap();
    assert_eq!(sel(&s), (5, 5), "past กี่ปี, not at its tone mark");
    select_word(&mut s, 1).unwrap();
    assert_eq!(sel(&s), (0, 5), "double-click on the vowel selects the word");
    select_word(&mut s, 8).unwrap();
    assert_eq!(sel(&s), (6, 9));
    set_caret(&mut s, 9, false).unwrap();
    key(&mut s, "Left", false, true, false).unwrap();
    assert_eq!(sel(&s), (6, 6));
    key(&mut s, "Backspace", false, true, false).unwrap();
    assert_eq!(data(&s, id).characters, "น้ำ", "the whole word before the caret goes, marks and all");
    end(&mut s).unwrap();
}

#[test]
fn keyboard_navigation_and_extension() {
    let (mut s, id) = setup("one two\nthree");
    begin(&mut s, id, Some(0), false).unwrap();
    key(&mut s, "Right", false, true, false).unwrap(); // Alt+Right: end of word
    assert_eq!(sel(&s), (3, 3));
    key(&mut s, "Right", true, true, false).unwrap(); // Shift+Alt+Right extends
    assert_eq!(sel(&s), (3, 7));
    key(&mut s, "Left", false, false, false).unwrap(); // collapses to the start
    assert_eq!(sel(&s), (3, 3));
    key(&mut s, "Right", false, false, true).unwrap(); // Cmd+Right: line end
    assert_eq!(sel(&s), (7, 7));
    key(&mut s, "Down", true, false, true).unwrap(); // Shift+Cmd+Down: to the end
    assert_eq!(sel(&s), (7, 13));
    key(&mut s, "Left", false, false, true).unwrap(); // Cmd+Left from the collapsed start
    assert_eq!(sel(&s), (0, 0));
    key(&mut s, "Delete", false, true, false).unwrap(); // Alt+Delete: word forward
    assert_eq!(data(&s, id).characters, " two\nthree");
    key(&mut s, "SelectAll", false, false, false).unwrap();
    assert_eq!(sel(&s), (0, 10));
    end(&mut s).unwrap();
}

#[test]
fn backspace_removes_only_the_final_thai_mark() {
    let (mut s, id) = setup("น้ำ");
    begin(&mut s, id, Some(3), false).unwrap();

    key(&mut s, "Backspace", false, false, false).unwrap();

    assert_eq!(data(&s, id).characters, "น้");
}

fn ev(kind: PointerKind, x: f64, y: f64, shift: bool) -> PointerEvent {
    let mut e = PointerEvent::at(kind, x, y, 1.0);
    e.shift = shift;
    e
}

/// Asserts double-clicking a text layer selects all text, a second double-click selects the
/// word without changing the editing session, and drag and Shift+click extend the
/// selection.
#[test]
fn pointer_double_click_drag_and_shift_click() {
    let (mut s, id) = setup("Hello world");
    let Some((l, _)) = figcraft_text::layout_node(s.doc().unwrap().node(id).unwrap()) else { return };
    if l.glyphs.is_empty() {
        return; // no fonts
    }
    let y = l.lines[0].top + l.lines[0].height / 2.0;
    let x_of = |i: usize| l.caret(i).0;
    // Double-click inside "world" edits with all the text selected; another one there
    // selects the word.
    let mid = (x_of(7) + x_of(8)) / 2.0;
    s.pointer(&ev(PointerKind::Down, mid, y, false)).unwrap();
    s.pointer(&ev(PointerKind::Up, mid, y, false)).unwrap();
    s.pointer(&ev(PointerKind::DoubleClick, mid, y, false)).unwrap();
    assert_eq!(sel(&s), (0, 11));
    let epoch = s.ds().unwrap().text_edit.as_ref().unwrap().editing_session;
    s.pointer(&ev(PointerKind::Down, mid, y, false)).unwrap();
    s.pointer(&ev(PointerKind::DoubleClick, mid, y, false)).unwrap();
    s.pointer(&ev(PointerKind::Up, mid, y, false)).unwrap();
    assert_eq!(sel(&s), (6, 11));
    assert_eq!(
        s.ds().unwrap().text_edit.as_ref().unwrap().editing_session,
        epoch,
        "a double-click inside the edit is an ordinary edit: same IME replacement epoch"
    );
    // Drag-select from the start of "Hello" to the middle.
    s.pointer(&ev(PointerKind::Down, x_of(0) + 0.5, y, false)).unwrap();
    assert_eq!(sel(&s), (0, 0));
    s.pointer(&ev(PointerKind::Move, (x_of(3) + x_of(4)) / 2.0 - 1.0, y, false)).unwrap();
    s.pointer(&ev(PointerKind::Up, (x_of(3) + x_of(4)) / 2.0 - 1.0, y, false)).unwrap();
    assert_eq!(sel(&s), (0, 3));
    // Shift+click extends.
    s.pointer(&ev(PointerKind::Down, x_of(9) + 0.5, y, true)).unwrap();
    s.pointer(&ev(PointerKind::Up, x_of(9) + 0.5, y, true)).unwrap();
    assert_eq!(sel(&s), (0, 9));
    insert(&mut s, "J").unwrap();
    assert_eq!(data(&s, id).characters, "Jld");
}

#[test]
fn text_commands_apply_to_edited_range() {
    let (mut s, id) = setup("Hello world");
    begin(&mut s, id, Some(0), false).unwrap();
    set_caret(&mut s, 6, true).unwrap(); // "Hello "
    for (cmd, p) in [
        ("text.underline", json!({})),
        ("text.italic", json!({})),
        ("text.sizeUp", json!({})),
        ("text.trackingUp", json!({})),
        ("text.lineHeightUp", json!({})),
        ("text.caseSmallCaps", json!({})),
        ("text.link", json!({"url": "https://example.com"})),
    ] {
        s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"));
    }
    let t = data(&s, id);
    let (a, b) = (t.style_at(0), t.style_at(8));
    assert_eq!(a.decoration, TextDecoration::Underline);
    assert!(a.italic() && !b.italic());
    assert_eq!(a.font_size, 25.0);
    assert_eq!(b.font_size, 24.0);
    assert_eq!(a.case, TextCase::SmallCaps);
    assert_eq!(a.link.as_deref(), Some("https://example.com"));
    assert!(b.link.is_none());
    // text.style with an explicit range (what the panel sends).
    s.execute("text.style", &json!({"id": id, "start": 6, "end": 11, "fontSize": 40, "textCase": "upper"})).unwrap();
    let t = data(&s, id);
    assert_eq!(t.style_at(8).font_size, 40.0);
    assert_eq!(t.style_at(8).case, TextCase::Upper);
    // Paragraph commands hit the edited node.
    s.execute("text.listStyle", &json!({"style": "numbered"})).unwrap();
    assert_eq!(data(&s, id).list, ListStyle::Numbered);
    // Every Text-menu command runs while editing.
    for item in crate::catalog::MENU.iter().filter(|i| i.id.starts_with("text.")) {
        // Replace math with result refuses text that isn't math, and editing goes on.
        if item.id == "text.calculate" {
            assert!(s.execute(item.id, &json!({})).is_err());
            assert!(crate::textedit::selected_range(&s).is_some());
            continue;
        }
        let p = if item.id == "text.link" { json!({"url": "u"}) } else { json!({}) };
        if crate::find_command(item.id).is_some() {
            s.execute(item.id, &p).unwrap_or_else(|e| panic!("{}: {e}", item.id));
        }
    }
    end(&mut s).unwrap();
}

#[test]
fn paragraph_and_feature_commands_on_nodes() {
    let (mut s, id) = setup("Hello");
    let ids = json!([id]);
    s.execute("text.setFeatures", &json!({"ids": ids, "features": {"liga": false, "tnum": true}})).unwrap();
    assert_eq!(data(&s, id).features.get("liga"), Some(&false));
    s.execute("text.setFeatures", &json!({"ids": ids, "features": {"liga": null, "ss01": 1}})).unwrap();
    let f = data(&s, id).features;
    assert_eq!(f.get("liga"), None);
    assert_eq!(f.get("ss01"), Some(&true));
    assert_eq!(f.get("tnum"), Some(&true));
    s.execute("text.setFeatures", &json!({"ids": ids, "features": {"zero": true}, "replace": true})).unwrap();
    assert_eq!(data(&s, id).features.len(), 1);
    assert!(s.execute("text.setFeatures", &json!({"ids": ids, "features": {"ligatures": true}})).is_err());
    assert!(s.execute("text.setFeatures", &json!({"ids": ids, "features": {"liga": "yes"}})).is_err());
    assert!(s.execute("text.setFeatures", &json!({"ids": ids})).is_err());
    s.execute("node.set", &json!({"id": id, "props": {"features": {"calt": false}}})).unwrap();
    assert_eq!(data(&s, id).features.len(), 1);
    s.execute("text.paragraphIndent", &json!({"ids": ids, "indent": 16})).unwrap();
    s.execute("text.paragraphSpacing", &json!({"ids": ids, "spacing": 8})).unwrap();
    s.execute("text.maxLines", &json!({"ids": ids, "lines": 2})).unwrap();
    s.execute("text.decoration", &json!({"ids": ids, "decoration": "strikethrough"})).unwrap();
    s.execute("text.case", &json!({"ids": ids, "case": "smallCaps"})).unwrap();
    s.execute("text.listStyle", &json!({"ids": ids, "style": "bulleted"})).unwrap();
    let t = data(&s, id);
    assert_eq!((t.paragraph_indent, t.paragraph_spacing, t.max_lines), (16.0, 8.0, 2));
    assert_eq!(t.auto_resize, TextAutoResize::WidthAndHeight, "max lines keep an auto-width text auto width");
    assert_eq!(t.style.decoration, TextDecoration::Strikethrough);
    assert_eq!(t.style.case, TextCase::SmallCaps);
    assert_eq!(t.list, ListStyle::Bulleted);
    assert!(s.execute("text.listStyle", &json!({"ids": ids, "style": "zigzag"})).is_err());
    assert!(s.execute("text.paragraphIndent", &json!({"ids": ids, "indent": "NaN"})).is_err());
    s.execute("node.set", &json!({"id": id, "props": {"textCase": "smallCaps", "paragraphIndent": 4, "maxLines": 0}})).unwrap();
    assert_eq!(data(&s, id).paragraph_indent, 4.0);
}

fn preedit_state(s: &Session) -> Option<Preedit> {
    s.ds().unwrap().text_edit.clone().unwrap().preedit
}

#[test]
fn ime_composition_is_shown_but_not_in_the_document_until_committed() {
    let (mut s, id) = setup("Hello world");
    let undo_before = s.ds().unwrap().history.undo.len();
    begin(&mut s, id, Some(5), false).unwrap();
    let doc_before = s.ds().unwrap().doc.clone();
    s.execute("text.edit.preedit", &json!({"text": "にほ", "cursor": 1})).unwrap();
    assert_eq!(preedit_state(&s), Some(Preedit { text: "にほ".into(), cursor: 1 }));
    assert!(std::sync::Arc::ptr_eq(&doc_before, &s.ds().unwrap().doc), "composing leaves the document alone");
    let (shown, range, cursor) = preedit_doc(&s).unwrap();
    assert_eq!(shown.node(id).unwrap().kind.text().unwrap().characters, "Helloにほ world");
    assert_eq!((range, cursor), ((5, 7), 6));
    let info = s.execute("text.edit.selection", &json!({})).unwrap();
    assert_eq!(info["preedit"]["text"], "にほ");
    // Updating the composition replaces it; an empty one cancels it.
    preedit(&mut s, "にほん", None).unwrap();
    assert_eq!(preedit_doc(&s).unwrap().2, 8);
    preedit(&mut s, "", None).unwrap();
    assert!(preedit_state(&s).is_none() && preedit_doc(&s).is_none());
    assert_eq!(data(&s, id).characters, "Hello world");
    // Commit puts the final text at the caret.
    preedit(&mut s, "にほん", None).unwrap();
    s.execute("text.edit.insert", &json!({"text": "日本"})).unwrap();
    assert!(preedit_state(&s).is_none());
    assert_eq!(data(&s, id).characters, "Hello日本 world");
    assert_eq!(sel(&s), (7, 7));
    // Composing over a selection shows in its place, the document keeping the selected text;
    // moving the caret abandons the composition and takes nothing.
    set_caret(&mut s, 7, false).unwrap();
    set_caret(&mut s, 13, true).unwrap();
    preedit(&mut s, "x", None).unwrap();
    assert_eq!(data(&s, id).characters, "Hello日本 world");
    let (shown, range, _) = preedit_doc(&s).unwrap();
    assert_eq!((shown.node(id).unwrap().kind.text().unwrap().characters.as_str(), range), ("Hello日本x", (7, 8)));
    set_caret(&mut s, 0, false).unwrap();
    assert!(preedit_state(&s).is_none());
    assert_eq!(data(&s, id).characters, "Hello日本 world");
    // Ending the edit drops an uncommitted composition; the session stays one undo step.
    set_caret(&mut s, 13, true).unwrap();
    preedit(&mut s, "zz", None).unwrap();
    end(&mut s).unwrap();
    assert_eq!(data(&s, id).characters, "Hello日本 world");
    assert_eq!(s.ds().unwrap().history.undo.len(), undo_before + 1);
    // Not editing: an error, not a crash.
    assert!(preedit(&mut s, "a", None).is_err());
}

#[test]
fn variable_font_axes_as_commands_and_props() {
    let (mut s, id) = setup("Hello world");
    let ids = json!([id]);
    s.execute("text.setVariations", &json!({"ids": ids, "variations": {"wght": 550, "wdth": 85}})).unwrap();
    let st = data(&s, id).style;
    assert_eq!((st.variations.get("wght"), st.variations.get("wdth")), (Some(&550.0), Some(&85.0)));
    assert_eq!(st.weight(), 550);
    // null removes one axis; replace clears the rest.
    s.execute("text.setVariations", &json!({"ids": ids, "variations": {"wdth": null}})).unwrap();
    assert_eq!(data(&s, id).style.variations.len(), 1);
    s.execute("text.setVariations", &json!({"ids": ids, "variations": {"opsz": 14}, "replace": true})).unwrap();
    assert_eq!(data(&s, id).style.variations.keys().collect::<Vec<_>>(), ["opsz"]);
    // Undo restores the previous values.
    s.undo().unwrap();
    assert_eq!(data(&s, id).style.variations.keys().collect::<Vec<_>>(), ["wght"]);
    // Junk is rejected.
    assert!(s.execute("text.setVariations", &json!({"ids": ids, "variations": {"weight": 500}})).is_err());
    assert!(s.execute("text.setVariations", &json!({"ids": ids, "variations": {"wght": "bold"}})).is_err());
    assert!(s.execute("text.setVariations", &json!({"ids": ids})).is_err());
    // node.set props (whole text or a range) replace the custom values.
    s.execute("node.set", &json!({"id": id, "props": {"fontVariations": {"wght": 300}, "start": 6, "end": 11}})).unwrap();
    let t = data(&s, id);
    assert_eq!(t.style_at(0).variations.get("wght"), Some(&550.0));
    assert_eq!(t.style_at(7).variations.get("wght"), Some(&300.0));
    s.execute("node.set", &json!({"id": id, "props": {"variationSettings": null}})).unwrap();
    assert!(data(&s, id).runs.is_empty() && data(&s, id).style.variations.is_empty());
    // Picking a named style (Bold, weight steps) drops the custom weight but keeps width.
    s.execute("text.setVariations", &json!({"ids": ids, "variations": {"wght": 650, "wdth": 90}})).unwrap();
    s.execute("text.bold", &json!({"ids": ids})).unwrap();
    let st = data(&s, id).style;
    assert_eq!(st.font_style, "Bold", "650 is lighter than bold, so Bold applies");
    assert!(!st.variations.contains_key("wght"));
    assert_eq!(st.variations.get("wdth"), Some(&90.0));
    // While editing, the command styles the selected range only.
    begin(&mut s, id, Some(0), false).unwrap();
    set_caret(&mut s, 5, true).unwrap();
    s.execute("text.setVariations", &json!({"variations": {"wdth": 75}})).unwrap();
    end(&mut s).unwrap();
    let t = data(&s, id);
    assert_eq!(t.style_at(0).variations.get("wdth"), Some(&75.0));
    assert_eq!(t.style_at(8).variations.get("wdth"), Some(&90.0));
    // The axes query answers without fonts too.
    let r = s.execute("text.fonts", &json!({"family": "Inter", "axes": true})).unwrap();
    assert!(r.is_null() || r["axes"].is_array());
}

/// No text command panics on junk parameters while a text is being edited.
#[test]
fn text_commands_survive_junk_while_editing() {
    let junk = [
        json!({}),
        json!(null),
        json!({"index": -5, "features": {"": 1}}),
        json!({"index": 1e300, "style": 3, "case": null}),
        json!([1]),
        json!({"variations": {"wght": "heavy", "toolong": 1}, "text": "\u{0}\u{7}", "cursor": 1e300}),
        json!({"variations": {"wght": 1e300, "opsz": -1e300}, "replace": "yes", "text": "日本語", "cursor": -1}),
    ];
    // `text.rescanFonts` takes no params and walks the font folders: one walk per junk is slow.
    for spec in crate::cmd::all_commands().iter().filter(|c| c.id.starts_with("text.") && c.id != "text.rescanFonts") {
        for j in &junk {
            let (mut s, id) = setup("Hi there\nyou");
            begin(&mut s, id, Some(2), false).unwrap();
            set_caret(&mut s, 5, true).unwrap();
            if let Err(EngineError::Internal { cmd, msg }) = s.execute(spec.id, j) {
                panic!("{cmd} panicked on {j}: {msg}");
            }
        }
    }
}

/// Asserts surrounding text is logical UTF-8 text with byte offsets and keeps a reversed
/// selection reversed.
#[test]
fn ime_surrounding_uses_logical_utf8_bytes_and_keeps_selection_direction() {
    let (mut s, id) = setup("café😀e\u{301}x");
    begin(&mut s, id, Some(8), false).unwrap();
    set_caret(&mut s, 8, false).unwrap();
    set_caret(&mut s, 5, true).unwrap(); // anchor after the emoji, caret before it
    let ime = ime_surrounding(&s).unwrap();
    assert_eq!(ime.text, "café😀e\u{301}x");
    assert_eq!((ime.cursor, ime.anchor), (9, 13), "char 5 and char 8 as UTF-8 bytes");
    assert!(ime.cursor < ime.anchor, "the reversed selection stays reversed");
    assert_eq!(ime.owner.node, id);
    assert_eq!(ime.owner.document, s.ds().unwrap().uid);
}

/// Asserts an active composition is excluded from surrounding text and an empty text layer
/// reports an available, empty payload.
#[test]
fn ime_surrounding_excludes_the_composition_and_empty_text_is_available() {
    let (mut s, id) = setup("Hi");
    begin(&mut s, id, Some(2), false).unwrap();
    preedit(&mut s, "にほ", Some(1)).unwrap();
    let ime = ime_surrounding(&s).unwrap();
    assert_eq!(ime.text, "Hi", "the composition is not committed text");
    assert_eq!((ime.cursor, ime.anchor), (2, 2));
    end(&mut s).unwrap();

    let (mut s, id) = setup("");
    begin(&mut s, id, Some(0), false).unwrap();
    let ime = ime_surrounding(&s).unwrap();
    assert_eq!((ime.text.as_str(), ime.cursor, ime.anchor), ("", 0, 0), "an empty layer is available, not unavailable");
}

/// Asserts surrounding text is capped at `MAX_IME_SURROUNDING_BYTES`, an exactly budget-sized
/// selection is describable, and one byte more is `SelectionTooWide`.
#[test]
fn ime_surrounding_is_bounded_and_a_too_wide_selection_is_explicitly_unavailable() {
    let long = "a".repeat(5000);
    let (mut s, id) = setup(&long);
    begin(&mut s, id, Some(5000), false).unwrap();
    let ime = ime_surrounding(&s).unwrap();
    assert_eq!(ime.text.len(), MAX_IME_SURROUNDING_BYTES);
    assert_eq!((ime.cursor, ime.anchor), (MAX_IME_SURROUNDING_BYTES, MAX_IME_SURROUNDING_BYTES));

    // Exactly the budget is still describable; one more byte is not.
    set_caret(&mut s, 1000, false).unwrap();
    set_caret(&mut s, 5000, true).unwrap();
    let ime = ime_surrounding(&s).unwrap();
    assert_eq!(ime.text.len(), 4000);
    assert_eq!((ime.cursor, ime.anchor), (4000, 0));
    set_caret(&mut s, 999, false).unwrap();
    set_caret(&mut s, 5000, true).unwrap();
    assert_eq!(ime_surrounding(&s), Err(ImeSurroundingUnavailable::SelectionTooWide));
}

/// Asserts edits and caret moves keep the same IME owner, while ending and beginning a new
/// edit session changes the generation.
#[test]
fn ime_owner_is_stable_through_edits_and_the_session_changes_on_begin() {
    let (mut s, id) = setup("Hello");
    begin(&mut s, id, Some(0), false).unwrap();
    let first = ime_surrounding(&s).unwrap().owner;
    insert(&mut s, "x").unwrap();
    set_caret(&mut s, 2, false).unwrap();
    assert_eq!(ime_surrounding(&s).unwrap().owner, first, "edits and caret moves keep the owner");
    end(&mut s).unwrap();
    begin(&mut s, id, Some(0), false).unwrap();
    let replaced = ime_surrounding(&s).unwrap().owner;
    assert_eq!(replaced.node, id);
    assert_ne!(replaced.editing_session, first.editing_session, "a new edit session is a replacement epoch");
}

/// Asserts byte deletion around a reversed selection removes whole characters on both
/// sides, keeps the selected text and direction, and a final no-op leaves the text alone.
#[test]
fn ime_delete_surrounding_bytes_keeps_the_reversed_selection_and_deletes_around_it() {
    let (mut s, id) = setup("ab你好cd");
    begin(&mut s, id, Some(4), false).unwrap();
    set_caret(&mut s, 4, false).unwrap();
    set_caret(&mut s, 2, true).unwrap(); // reversed: caret before 你, anchor after 好
    assert!(delete_surrounding_bytes(&mut s, 1, 1).unwrap());
    // "b" (whole character before the selection) and "c" (whole character after it) go; the
    // selected "你好" stays for the paired commit, and the reversed direction is preserved.
    assert_eq!(data(&s, id).characters, "a你好d");
    assert_eq!(sel(&s), (3, 1)); // (anchor, caret), still reversed
    assert!(delete_surrounding_bytes(&mut s, 1, 1).unwrap());
    assert_eq!(data(&s, id).characters, "你好");
    assert_eq!(sel(&s), (2, 0)); // (anchor, caret), still reversed
    assert!(!delete_surrounding_bytes(&mut s, 1, 1).unwrap(), "nothing is left around the selection");
    assert_eq!(data(&s, id).characters, "你好", "a no-op delete does not touch the text");
}

/// Asserts character deletion keeps and shifts the selection, and a no-op delete leaves an
/// active composition and the revision untouched.
#[test]
fn ime_delete_surrounding_chars_keeps_the_selection_and_ignores_a_no_op() {
    let (mut s, id) = setup("ab你好cd");
    begin(&mut s, id, Some(2), false).unwrap();
    set_caret(&mut s, 4, true).unwrap(); // "你好"
    assert!(delete_surrounding_chars(&mut s, 1, 1).unwrap());
    assert_eq!(data(&s, id).characters, "a你好d");
    assert_eq!(sel(&s), (1, 3), "the selection is kept, shifted by the deleted prefix");
    set_caret(&mut s, 0, false).unwrap();
    // A composition in progress survives a delete that finds nothing to remove.
    preedit(&mut s, "x", None).unwrap();
    let revision = s.ds().unwrap().revision;
    assert!(!delete_surrounding_chars(&mut s, 1, 0).unwrap());
    assert_eq!(s.ds().unwrap().text_edit.as_ref().and_then(|te| te.preedit.as_ref()).map(|p| p.text.as_str()), Some("x"));
    assert_eq!(s.ds().unwrap().revision, revision, "a no-op does not bump the revision");
    assert!(!delete_surrounding_bytes(&mut s, 1, 0).unwrap());
    assert_eq!(s.ds().unwrap().text_edit.as_ref().and_then(|te| te.preedit.as_ref()).map(|p| p.text.as_str()), Some("x"));
    assert_eq!(s.ds().unwrap().revision, revision);
}

/// Asserts a text layer in another document has a different IME owner.
#[test]
fn ime_owner_identity_changes_with_the_document() {
    let (mut s, id) = setup("Hi");
    begin(&mut s, id, Some(2), false).unwrap();
    let first = ime_surrounding(&s).unwrap().owner;
    end(&mut s).unwrap();
    s.execute("file.new", &json!({"name": "Second"})).unwrap();
    let r = s.execute("text.create", &json!({"text": "There", "x": 0, "y": 0})).unwrap();
    let other = crate::params::id_of(&r["id"]).unwrap();
    begin(&mut s, other, Some(5), false).unwrap();
    let second = ime_surrounding(&s).unwrap().owner;
    assert_ne!(second.document, first.document, "another document is another IME owner");
    assert_eq!(second.node, other);
}

/// Asserts a space committed after a line-start `-` becomes a bulleted list and reports
/// `Transformed`; a plain `"x"` commit reports `Plain`, and an empty commit reports `Nothing`.
#[test]
fn ime_commit_reports_list_autoformat_as_an_application_transformation() {
    let (mut s, id) = setup("-");
    begin(&mut s, id, Some(1), false).unwrap();
    assert_eq!(insert_ime_commit(&mut s, " ").unwrap(), ImeInsertion::Transformed);
    assert_eq!(data(&s, id).characters, "");
    assert_eq!(data(&s, id).para_list(0).list, ListStyle::Bulleted);
    assert_eq!(insert_ime_commit(&mut s, "x").unwrap(), ImeInsertion::Plain);
    assert_eq!(insert_ime_commit(&mut s, "").unwrap(), ImeInsertion::Nothing);
}

/// Asserts CRLF normalization reports `Transformed`, control-only input reports `Nothing`,
/// and bare newline/CR commits are ignored while a live composition remains.
#[test]
fn ime_commit_normalisation_is_a_transformation_and_a_bare_newline_is_ignored() {
    let (mut s, id) = setup("Hi");
    begin(&mut s, id, Some(2), false).unwrap();
    // CRLF is inserted as LF, but the editor changed the commit: application-origin.
    assert_eq!(insert_ime_commit(&mut s, "a\r\nb").unwrap(), ImeInsertion::Transformed);
    assert_eq!(data(&s, id).characters, "Hia\nb");
    // Control characters are dropped; the commit itself is a no-op.
    assert_eq!(insert_ime_commit(&mut s, "\u{0}\u{7}").unwrap(), ImeInsertion::Nothing);
    assert_eq!(data(&s, id).characters, "Hia\nb");
    // Stock `TextEdit` ignores a bare newline/CR commit; typing Enter still inserts one.
    // (It also leaves a live composition alone, unlike the non-ignored commit below.)
    preedit(&mut s, "x", None).unwrap();
    assert_eq!(insert_ime_commit(&mut s, "\n").unwrap(), ImeInsertion::Nothing);
    assert_eq!(insert_ime_commit(&mut s, "\r").unwrap(), ImeInsertion::Nothing);
    assert_eq!(preedit_state(&s).map(|p| p.text), Some("x".into()));
    preedit(&mut s, "", None).unwrap();
    assert_eq!(data(&s, id).characters, "Hia\nb");
    insert(&mut s, "\n").unwrap();
    assert_eq!(data(&s, id).characters, "Hia\nb\n");
}

/// Asserts an empty or control-only IME commit ends a live composition (bumping the revision
/// once), inserts nothing, and is a harmless no-op when no composition is active.
#[test]
fn an_empty_ime_commit_ends_the_composition_without_inserting_text() {
    let (mut s, id) = setup("Hello");
    begin(&mut s, id, Some(5), false).unwrap();
    preedit(&mut s, "にほ", None).unwrap();
    assert_eq!(preedit_state(&s).map(|p| p.text), Some("にほ".into()));
    let revision = s.ds().unwrap().revision;
    assert_eq!(insert_ime_commit(&mut s, "").unwrap(), ImeInsertion::Nothing);
    assert_eq!(s.ds().unwrap().revision, revision + 1, "ending a live composition bumps the revision");
    assert!(preedit_state(&s).is_none(), "an empty commit ends the composition");
    assert!(preedit_doc(&s).is_none());
    assert_eq!(data(&s, id).characters, "Hello", "and inserts nothing");

    // A control-only commit normalises to empty and ends the composition too.
    preedit(&mut s, "x", None).unwrap();
    let revision = s.ds().unwrap().revision;
    assert_eq!(insert_ime_commit(&mut s, "\u{0}\u{7}").unwrap(), ImeInsertion::Nothing);
    assert_eq!(s.ds().unwrap().revision, revision + 1, "clearing a live composition bumps the revision");
    assert!(preedit_state(&s).is_none());
    assert_eq!(data(&s, id).characters, "Hello");

    // With no composition (and not even while editing) an empty commit stays a harmless no-op.
    let revision = s.ds().unwrap().revision;
    assert_eq!(insert_ime_commit(&mut s, "").unwrap(), ImeInsertion::Nothing);
    assert_eq!(s.ds().unwrap().revision, revision);
    end(&mut s).unwrap();
    assert_eq!(insert_ime_commit(&mut s, "").unwrap(), ImeInsertion::Nothing);
}

#[test]
fn rich_text_pastes_its_runs_and_drops_a_link_to_a_style_this_file_lacks() {
    let (mut s, id) = setup("ab");
    begin(&mut s, id, Some(2), false).unwrap();
    let mut bold = data(&s, id).style.clone();
    bold.font_style = "Bold".into();
    bold.style_id = Some("from another file".into());
    let plain = data(&s, id).style.clone();
    insert_rich(&mut s, &RichText { text: "XY".into(), spans: vec![(0, 1, bold), (1, 2, plain)], images: Default::default() }).unwrap();
    let t = data(&s, id);
    assert_eq!(t.characters, "abXY");
    assert_eq!(t.style_at(2).font_style, "Bold");
    assert_eq!(t.style_at(2).style_id, None, "a link to a style this file doesn't have");
    assert_eq!(t.style_at(3).font_style, "Regular");
    assert_eq!(sel(&s), (4, 4));
    set_caret(&mut s, 2, false).unwrap();
    set_caret(&mut s, 4, true).unwrap();
    let copied = selected_rich_text(&s).unwrap();
    assert_eq!(copied.text, "XY");
    assert_eq!(copied.spans.iter().map(|(a, b, st)| (*a, *b, st.font_style.as_str())).collect::<Vec<_>>(), [(0, 1, "Bold"), (1, 2, "Regular")]);
}

#[test]
fn copied_characters_bring_the_image_their_fill_uses_into_another_file() {
    let (mut source, id) = setup("ab");
    let data = figcraft_doc::ImageData::new(std::sync::Arc::new(vec![1, 2, 3]), 2, 2);
    {
        let doc = source.doc_mut().unwrap();
        doc.images.insert("pic".into(), data.clone());
        doc.get_mut(id).unwrap().fills = vec![figcraft_color::Paint::image("pic", figcraft_color::ImageScaleMode::Fill)];
    }
    begin(&mut source, id, Some(0), false).unwrap();
    set_caret(&mut source, 2, true).unwrap();
    let copied = selected_rich_text(&source).unwrap();
    let (mut s, target) = setup("cd");
    begin(&mut s, target, Some(2), false).unwrap();
    insert_rich(&mut s, &copied).unwrap();
    assert_eq!(s.doc().unwrap().images.get("pic"), Some(&data), "the run's image fill resolves here");
}

#[test]
fn copied_text_layers_join_one_per_line_with_their_runs_in_place() {
    let (mut s, first) = setup("ab");
    let second = crate::params::id_of(&s.execute("text.create", &json!({"text": "cdé", "x": 0, "y": 50})).unwrap()["id"]).unwrap();
    let joined = layers_rich_text(s.doc().unwrap(), &[first, second]).unwrap();
    assert_eq!(joined.text, "ab\ncdé");
    assert_eq!(joined.spans.iter().map(|(a, b, _)| (*a, *b)).collect::<Vec<_>>(), [(0, 2), (3, 6)]);
}

#[test]
fn typing_into_several_text_layers_edits_each_from_its_own_caret_in_one_undo_step() {
    let (mut s, a) = setup("One");
    let texts = ["Second", "Third layer"].map(|t| {
        let r = s.execute("text.create", &json!({"text": t, "x": 0, "y": 100})).unwrap();
        crate::params::id_of(&r["id"]).unwrap()
    });
    let [b, c] = texts;
    let undo_before = s.ds().unwrap().history.undo.len();
    s.execute("text.edit.begin", &json!({"ids": [a, b, c]})).unwrap();
    s.execute("text.edit.key", &json!({"key": "End"})).unwrap();
    s.execute("text.edit.insert", &json!({"text": " word"})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Backspace"})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Escape"})).unwrap();
    assert!(s.ds().unwrap().text_edit.is_none());
    for (id, was) in [(a, "One"), (b, "Second"), (c, "Third layer")] {
        assert_eq!(data(&s, id).characters, format!("{was} wor"));
    }
    assert_eq!(s.ds().unwrap().history.undo.len(), undo_before + 1);
    s.undo().unwrap();
    for (id, was) in [(a, "One"), (b, "Second"), (c, "Third layer")] {
        assert_eq!(data(&s, id).characters, was);
    }
}

fn texts(s: &mut Session, words: &[&str]) -> Vec<NodeId> {
    words
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let r = s.execute("text.create", &json!({"text": t, "x": 0, "y": 100 * i, "props": {"fontSize": 24}})).unwrap();
            crate::params::id_of(&r["id"]).unwrap()
        })
        .collect()
}

/// A main component's text and its instance's, edited together, each take the word once: the
/// main component's edit doesn't reach the instance before the instance types it too.
#[test]
fn a_main_component_and_its_instance_edited_together_each_type_once() {
    let mut s = Session::new();
    let frame = crate::params::id_of(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 100})).unwrap()["id"]).unwrap();
    let text = crate::params::id_of(&s.execute("text.create", &json!({"text": "Card", "parent": frame, "x": 0, "y": 0})).unwrap()["id"]).unwrap();
    let comp = crate::params::id_of(&s.execute("component.create", &json!({"ids": [frame]})).unwrap()["id"]).unwrap();
    let inst = crate::params::id_of(&s.execute("instance.create", &json!({"component": comp, "x": 300, "y": 0})).unwrap()["id"]).unwrap();
    let doc = s.doc().unwrap();
    let copy = doc.subtree(inst).into_iter().find(|d| doc.node(*d).is_some_and(|n| n.kind.text().is_some())).unwrap();
    s.execute("text.edit.begin", &json!({"ids": [text, copy]})).unwrap();
    s.execute("text.edit.key", &json!({"key": "End"})).unwrap();
    s.execute("text.edit.insert", &json!({"text": "!"})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Escape"})).unwrap();
    assert_eq!(data(&s, text).characters, "Card!");
    assert_eq!(data(&s, copy).characters, "Card!");
}

/// Emptying every layer and ending with Escape through the commands is one step: undo brings back
/// the text, not empty layers. Undo while editing ends the session and takes it back alone.
#[test]
fn undo_after_or_during_several_layers_edit_takes_back_the_session_alone() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["One", "Two"]);
    let depth = s.ds().unwrap().history.undo.len();
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Delete"})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Escape"})).unwrap();
    assert!(ids.iter().all(|id| s.doc().unwrap().node(*id).is_none()), "emptied layers go");
    assert_eq!(s.ds().unwrap().history.undo.len(), depth + 1);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(data(&s, ids[0]).characters, "One");
    assert_eq!(data(&s, ids[1]).characters, "Two");
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    s.execute("text.edit.insert", &json!({"text": "X"})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.ds().unwrap().text_edit.is_none());
    assert_eq!(data(&s, ids[0]).characters, "One", "the session alone was taken back");
    assert_eq!(data(&s, ids[1]).characters, "Two");
    assert_eq!(s.ds().unwrap().history.undo.len(), depth, "the earlier steps stay");
}

/// With the undo history full, emptying the layers and ending with Escape is still one step.
#[test]
fn emptying_several_layers_with_a_full_history_is_one_step() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["One", "Two"]);
    let ds = s.ds_mut().unwrap();
    ds.history.limit = ds.history.undo.len();
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Delete"})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Escape"})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(data(&s, ids[0]).characters, "One");
    assert_eq!(data(&s, ids[1]).characters, "Two");
}

/// Emptying every text layer of a group and ending with Escape takes the group too, in one step:
/// one undo brings back the group with its text.
#[test]
fn emptying_a_groups_text_layers_is_one_step_with_the_group() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["One", "Two"]);
    let group = crate::params::id_of(&s.execute("object.group", &json!({"ids": ids})).unwrap()["id"]).unwrap();
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Delete"})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Escape"})).unwrap();
    assert!(s.doc().unwrap().node(group).is_none(), "the emptied group went");
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(s.doc().unwrap().node(group).is_some_and(|g| g.children == ids));
    assert_eq!(data(&s, ids[0]).characters, "One");
    assert_eq!(data(&s, ids[1]).characters, "Two");
}

/// List indenting says it changed something when only a layer edited with the first one is a list.
#[test]
fn list_indent_reports_a_change_in_any_edited_layer() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["Plain", "Item"]);
    begin(&mut s, ids[1], Some(0), false).unwrap();
    insert(&mut s, "-").unwrap();
    insert(&mut s, " ").unwrap();
    end(&mut s).unwrap();
    assert_ne!(data(&s, ids[1]).para_list(0).list, ListStyle::None);
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    assert_eq!(s.execute("text.listIndent", &json!({})).unwrap()["changed"], true);
    assert_eq!(data(&s, ids[1]).para_list(0).indent, 1);
}

/// A batch that ends a running edit takes it back from where the session began.
#[test]
fn a_batch_ending_the_edit_undoes_the_whole_session() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["One", "Two"]);
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    s.execute("text.edit.key", &json!({"key": "End"})).unwrap();
    s.execute("text.edit.insert", &json!({"text": "!"})).unwrap();
    s.execute("command.batch", &json!({"commands": [{"command": "text.edit.end", "params": {}}]})).unwrap();
    assert_eq!(data(&s, ids[1]).characters, "Two!");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(data(&s, ids[0]).characters, "One");
    assert_eq!(data(&s, ids[1]).characters, "Two");
}

/// A batch that starts another session, left open, keeps the step of the one it ended: two undos
/// take back the second session, then the first.
#[test]
fn a_batch_starting_another_session_keeps_the_first_ones_step() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["One", "Two"]);
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    s.execute("text.edit.key", &json!({"key": "End"})).unwrap();
    s.execute("text.edit.insert", &json!({"text": "!"})).unwrap();
    s.execute("command.batch", &json!({"commands": [{"command": "text.edit.begin", "params": {"ids": ids}}]})).unwrap();
    s.execute("text.edit.key", &json!({"key": "End"})).unwrap();
    s.execute("text.edit.insert", &json!({"text": "?"})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Escape"})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(data(&s, ids[1]).characters, "Two!");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(data(&s, ids[0]).characters, "One");
    assert_eq!(data(&s, ids[1]).characters, "Two");
}

/// A batch ending the edit of a new text left empty adds no step that would bring it back.
#[test]
fn a_batch_ending_an_unused_new_text_adds_no_step() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["Hi"]);
    begin(&mut s, ids[0], Some(0), true).unwrap();
    key(&mut s, "SelectAll", false, false, false).unwrap();
    key(&mut s, "Delete", false, false, false).unwrap();
    let depth = s.ds().unwrap().history.undo.len();
    s.execute("command.batch", &json!({"commands": [{"command": "text.edit.end", "params": {}}]})).unwrap();
    assert!(s.doc().unwrap().node(ids[0]).is_none());
    assert_eq!(s.ds().unwrap().history.undo.len(), depth);
}

/// A batch that fails after ending the edit brings the session back, still undoable as one step.
#[test]
fn a_failed_batch_brings_back_the_running_session() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["One", "Two"]);
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    s.execute("text.edit.key", &json!({"key": "End"})).unwrap();
    s.execute("text.edit.insert", &json!({"text": "!"})).unwrap();
    let commands = json!({"commands": [{"command": "text.edit.end", "params": {}}, {"command": "no.such.command", "params": {}}]});
    assert!(s.execute("command.batch", &commands).is_err());
    assert_eq!(s.ds().unwrap().text_edit.as_ref().map(|te| te.others.len()), Some(1));
    s.execute("text.edit.key", &json!({"key": "Escape"})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(data(&s, ids[0]).characters, "One");
    assert_eq!(data(&s, ids[1]).characters, "Two");
}

/// A request to edit no text layer is refused without ending the running session.
#[test]
fn a_refused_begin_keeps_the_running_session() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["One", "Two"]);
    let frame = crate::params::id_of(&s.execute("frame.create", &json!({"x": 0, "y": 400, "width": 50, "height": 50})).unwrap()["id"]).unwrap();
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    s.execute("text.edit.insert", &json!({"text": "X"})).unwrap();
    let depth = s.ds().unwrap().history.undo.len();
    assert!(s.execute("text.edit.begin", &json!({"ids": [frame]})).is_err());
    assert_eq!(s.ds().unwrap().text_edit.as_ref().map(|te| te.others.len()), Some(1));
    assert_eq!(s.ds().unwrap().history.undo.len(), depth);
    s.execute("text.edit.key", &json!({"key": "Escape"})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(data(&s, ids[0]).characters, "One");
    assert_eq!(data(&s, ids[1]).characters, "Two");
}

/// A request for a main component's copy in an instance is refused while the main component's text
/// is being emptied: ending that edit removes it and, with it, the copy.
#[test]
fn a_begin_on_a_copy_the_ending_edit_removes_keeps_the_running_session() {
    let mut s = Session::new();
    let id = |v: serde_json::Value| crate::params::id_of(&v["id"]).unwrap();
    let frame = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 100})).unwrap());
    let text = id(s.execute("text.create", &json!({"text": "Card", "parent": frame, "x": 0, "y": 0})).unwrap());
    let comp = id(s.execute("component.create", &json!({"ids": [frame]})).unwrap());
    let inst = id(s.execute("instance.create", &json!({"component": comp, "x": 300, "y": 0})).unwrap());
    let doc = s.doc().unwrap();
    let copy = doc.subtree(inst).into_iter().find(|d| doc.node(*d).is_some_and(|n| n.kind.text().is_some())).unwrap();
    s.execute("text.edit.begin", &json!({"ids": [text]})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Delete"})).unwrap();
    let depth = s.undo_depth();
    assert!(s.execute("text.edit.begin", &json!({"ids": [copy]})).is_err());
    assert_eq!(s.ds().unwrap().text_edit.as_ref().map(|te| te.id), Some(text), "the running session goes on");
    assert_eq!(s.undo_depth(), depth);
    assert!(s.doc().unwrap().node(text).is_some());
}

/// A batch that ends an edit on one page and starts typing on another keeps the first step to its
/// own page: undo on that page takes it back and leaves the other page's typing.
#[test]
fn a_batch_ending_an_edit_keeps_its_step_to_its_page() {
    let mut s = Session::new();
    let first = s.ds().unwrap().page;
    let a = texts(&mut s, &["One"])[0];
    s.execute("page.add", &json!({"name": "Other"})).unwrap();
    let b = texts(&mut s, &["Two"])[0];
    s.execute("view.prevPage", &json!({})).unwrap();
    assert_eq!(s.ds().unwrap().page, first);
    s.execute("text.edit.begin", &json!({"ids": [a]})).unwrap();
    s.execute("text.edit.key", &json!({"key": "End"})).unwrap();
    s.execute("text.edit.insert", &json!({"text": "!"})).unwrap();
    let commands = json!({"commands": [
        {"command": "text.edit.begin", "params": {"ids": [b]}},
        {"command": "text.edit.key", "params": {"key": "End"}},
        {"command": "text.edit.insert", "params": {"text": "?"}},
    ]});
    s.execute("command.batch", &commands).unwrap();
    s.execute("text.edit.key", &json!({"key": "Escape"})).unwrap();
    if s.ds().unwrap().page != first {
        s.execute("view.prevPage", &json!({})).unwrap();
    }
    assert_eq!(s.execute("edit.undo", &json!({})).unwrap()["undone"], true);
    assert_eq!(data(&s, a).characters, "One");
    assert_eq!(data(&s, b).characters, "Two?", "the other page's typing stays");
}

/// In a live session a batch that ends a running edit still makes the typing one step of your own.
#[test]
fn a_batch_ending_the_edit_in_a_live_session_is_one_step() {
    let mut room = crate::collab_live_tests::Room::new(crate::collab_tests::base(), 1, 7);
    let ids = texts(room.s(0), &["One", "Two"]);
    room.settle();
    let depth = room.s(0).undo_depth().0;
    let s = room.s(0);
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    s.execute("text.edit.key", &json!({"key": "End"})).unwrap();
    s.execute("text.edit.insert", &json!({"text": "!"})).unwrap();
    s.execute("command.batch", &json!({"commands": [{"command": "text.edit.end", "params": {}}]})).unwrap();
    room.settle();
    room.check();
    assert_eq!(room.s(0).undo_depth().0, depth + 1);
    room.s(0).execute("edit.undo", &json!({})).unwrap();
    room.settle();
    room.check();
    assert_eq!(data(room.s(0), ids[0]).characters, "One");
    assert_eq!(data(room.s(0), ids[1]).characters, "Two");
}

/// In a live session a batch that ends one session and types in the next keeps them apart: two
/// undos take back the second session, then the first.
#[test]
fn a_batch_starting_another_session_in_a_live_session_keeps_two_steps() {
    let mut room = crate::collab_live_tests::Room::new(crate::collab_tests::base(), 1, 8);
    let ids = texts(room.s(0), &["One", "Two"]);
    room.settle();
    let s = room.s(0);
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    s.execute("text.edit.key", &json!({"key": "End"})).unwrap();
    s.execute("text.edit.insert", &json!({"text": "!"})).unwrap();
    let commands = json!({"commands": [
        {"command": "text.edit.begin", "params": {"ids": ids}},
        {"command": "text.edit.key", "params": {"key": "End"}},
        {"command": "text.edit.insert", "params": {"text": "?"}},
    ]});
    s.execute("command.batch", &commands).unwrap();
    s.execute("text.edit.key", &json!({"key": "Escape"})).unwrap();
    room.settle();
    room.check();
    room.s(0).execute("edit.undo", &json!({})).unwrap();
    room.settle();
    assert_eq!(data(room.s(0), ids[0]).characters, "One!");
    room.s(0).execute("edit.undo", &json!({})).unwrap();
    room.settle();
    room.check();
    assert_eq!(data(room.s(0), ids[0]).characters, "One");
    assert_eq!(data(room.s(0), ids[1]).characters, "Two");
}

/// Narrowing to an instance's copy of an emptied main component text, which goes with the main
/// component's text, ends the edit instead of editing a removed layer.
#[test]
fn narrowing_to_a_copy_removed_with_its_main_ends_the_edit() {
    let mut s = Session::new();
    let id = |v: serde_json::Value| crate::params::id_of(&v["id"]).unwrap();
    let frame = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 100})).unwrap());
    let text = id(s.execute("text.create", &json!({"text": "Card", "parent": frame, "x": 0, "y": 0})).unwrap());
    let comp = id(s.execute("component.create", &json!({"ids": [frame]})).unwrap());
    let inst = id(s.execute("instance.create", &json!({"component": comp, "x": 300, "y": 0})).unwrap());
    let doc = s.doc().unwrap();
    let copy = doc.subtree(inst).into_iter().find(|d| doc.node(*d).is_some_and(|n| n.kind.text().is_some())).unwrap();
    s.execute("text.edit.begin", &json!({"ids": [text, copy]})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Delete"})).unwrap();
    assert!(!edit_only(&mut s, copy).unwrap());
    assert!(s.doc().unwrap().node(copy).is_none(), "the copy went with its main component's text");
    assert!(s.ds().unwrap().text_edit.is_none(), "the edit ended");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(data(&s, text).characters, "Card");
}

/// A click into one of the edited layers puts the caret at the character clicked, even when the
/// layers left empty above it go and the auto layout moves it up.
#[test]
fn a_click_narrowing_the_edit_places_the_caret_where_it_was_clicked() {
    let mut s = Session::new();
    let id = |v: serde_json::Value| crate::params::id_of(&v["id"]).unwrap();
    let frame = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 300})).unwrap());
    let ids: Vec<NodeId> = ["One", "Two words"]
        .iter()
        .enumerate()
        .map(|(i, t)| id(s.execute("text.create", &json!({"text": t, "parent": frame, "x": 0, "y": 60 * i, "props": {"fontSize": 24}})).unwrap()))
        .collect();
    s.execute("layout.add", &json!({"ids": [frame]})).unwrap();
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    // Only the first layer's text stays selected; Delete empties it and leaves the second.
    if let Some(o) = s.ds_mut().unwrap().text_edit.as_mut().and_then(|te| te.others.first_mut()) {
        o.anchor = o.caret;
    }
    s.execute("text.edit.key", &json!({"key": "Delete"})).unwrap();
    assert_eq!(data(&s, ids[1]).characters, "Two words");
    let doc = s.doc().unwrap();
    let Some((l, _)) = figcraft_text::layout_node(doc.node(ids[1]).unwrap()) else { return };
    if l.glyphs.is_empty() {
        return; // no fonts
    }
    let Some(b) = doc.world_bounds(ids[1]) else { return };
    let (x, y) = (b.x0 + 0.5, (b.y0 + b.y1) / 2.0);
    s.pointer(&ev(PointerKind::Down, x, y, false)).unwrap();
    s.pointer(&ev(PointerKind::Up, x, y, false)).unwrap();
    assert!(s.doc().unwrap().node(ids[0]).is_none(), "the emptied layer went");
    let moved = s.doc().unwrap().world_bounds(ids[1]).is_some_and(|nb| (nb.x0, nb.y0) != (b.x0, b.y0));
    assert!(moved, "the auto layout moved the clicked layer");
    let te = s.ds().unwrap().text_edit.clone().expect("still editing");
    assert_eq!((te.id, te.caret), (ids[1], 0), "the caret is where the click was");
}

/// `text.edit.begin {id}` while several layers are edited ends that edit first: the layers left
/// empty go, and the new layer is edited alone.
#[test]
fn beginning_one_layer_ends_a_several_layers_edit_with_its_cleanup() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["One", "Two", "Three"]);
    s.execute("text.edit.begin", &json!({"ids": [ids[0], ids[1]]})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Delete"})).unwrap();
    s.execute("text.edit.begin", &json!({"id": ids[2]})).unwrap();
    assert!(s.doc().unwrap().node(ids[0]).is_none() && s.doc().unwrap().node(ids[1]).is_none(), "the emptied layers went");
    let te = s.ds().unwrap().text_edit.clone().expect("editing");
    assert_eq!(te.id, ids[2]);
    assert!(te.others.is_empty());
}

/// `text.edit.cut` removes only selected characters: a layer with only a caret keeps its text.
#[test]
fn cut_command_removes_only_selected_characters() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["One", "Two"]);
    assert!(s.execute("text.edit.cut", &json!({})).is_err(), "nothing is being edited");
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    if let Some(o) = s.ds_mut().unwrap().text_edit.as_mut().and_then(|te| te.others.first_mut()) {
        o.anchor = o.caret;
    }
    let r = s.execute("text.edit.cut", &json!({})).unwrap();
    assert_eq!((r["text"].as_str(), r["cut"].as_bool()), (Some("One"), Some(true)));
    assert_eq!(data(&s, ids[0]).characters, "");
    assert_eq!(data(&s, ids[1]).characters, "Two");
}

/// `text.edit.cut` reports the cut when only a layer edited alongside the first had a selection.
#[test]
fn cut_command_reports_a_cut_made_only_in_another_layer() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["A", "BC"]);
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Home"})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Right"})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Right", "shift": true})).unwrap();
    let r = s.execute("text.edit.cut", &json!({})).unwrap();
    assert_eq!((r["text"].as_str(), r["cut"].as_bool()), (Some("C"), Some(true)));
    assert_eq!(data(&s, ids[0]).characters, "A");
    assert_eq!(data(&s, ids[1]).characters, "B");
}

/// Start a composition through the command, as automation and the IME input path do.
fn compose(s: &mut Session, text: &str) {
    s.execute("text.edit.preedit", &json!({"text": text})).unwrap();
}

/// Composing over every layer's selected text shows the composition in place of the first one's
/// selection and leaves the document alone; cancelling it, by an empty composition, an empty
/// commit or ending the edit, takes nothing.
#[test]
fn a_cancelled_composition_over_several_layers_keeps_their_text() {
    for cancel in ["preedit", "commit", "end"] {
        let mut s = Session::new();
        let ids = texts(&mut s, &["One", "Two"]);
        s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
        compose(&mut s, "に");
        assert_eq!((data(&s, ids[0]).characters, data(&s, ids[1]).characters), ("One".into(), "Two".into()), "the document keeps the text");
        let (shown, _, _) = preedit_doc(&s).unwrap();
        assert_eq!(shown.node(ids[0]).unwrap().kind.text().unwrap().characters, "に", "the composition shows in the selection's place");
        match cancel {
            "preedit" => compose(&mut s, ""),
            "commit" => assert_eq!(insert_ime_commit(&mut s, "").unwrap(), ImeInsertion::Nothing),
            _ => {}
        }
        if cancel != "end" {
            assert!(preedit_state(&s).is_none());
            assert_eq!(sel(&s), (0, 3), "{cancel}: the selection stays");
        }
        end(&mut s).unwrap();
        assert_eq!(data(&s, ids[0]).characters, "One", "{cancel}");
        assert_eq!(data(&s, ids[1]).characters, "Two", "{cancel}");
    }
}

/// A committed composition replaces every layer's selection, as typing does.
#[test]
fn a_committed_composition_replaces_each_layers_selection() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["One", "Two"]);
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    compose(&mut s, "に");
    assert_eq!(insert_ime_commit(&mut s, "日").unwrap(), ImeInsertion::Plain);
    assert_eq!(data(&s, ids[0]).characters, "日");
    assert_eq!(data(&s, ids[1]).characters, "日");
}

/// The IME sees the text as shown while composing over a selection: the selection gone and the
/// caret where the composition goes.
#[test]
fn ime_surrounding_while_composing_over_a_selection_leaves_it_out() {
    let (mut s, id) = setup("Hello world");
    begin(&mut s, id, Some(5), false).unwrap();
    set_caret(&mut s, 11, true).unwrap();
    compose(&mut s, "x");
    let got = ime_surrounding(&s).unwrap();
    assert_eq!((got.text.as_str(), got.cursor, got.anchor), ("Hello", 5, 5));
}

/// A click into one of several layers while composing over their selected text abandons the
/// composition and takes nothing: no layer goes as emptied.
#[test]
fn a_click_during_a_composition_over_several_layers_keeps_their_text() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["One", "Two"]);
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    compose(&mut s, "に");
    let b = s.doc().unwrap().world_bounds(ids[1]).expect("the layer has bounds");
    let (x, y) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
    s.pointer(&ev(PointerKind::Down, x, y, false)).unwrap();
    s.pointer(&ev(PointerKind::Up, x, y, false)).unwrap();
    assert_eq!(s.ds().unwrap().text_edit.as_ref().map(|te| te.id), Some(ids[1]), "editing goes on in the clicked layer");
    end(&mut s).unwrap();
    assert_eq!(data(&s, ids[0]).characters, "One");
    assert_eq!(data(&s, ids[1]).characters, "Two");
}

/// A caret move while composing over several layers' selected text abandons the composition and
/// takes nothing.
#[test]
fn a_caret_move_during_a_composition_over_several_layers_keeps_their_text() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["One", "Two"]);
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    compose(&mut s, "に");
    s.execute("text.edit.key", &json!({"key": "Right"})).unwrap();
    assert!(preedit_state(&s).is_none());
    s.execute("text.edit.key", &json!({"key": "Escape"})).unwrap();
    assert_eq!(data(&s, ids[0]).characters, "One");
    assert_eq!(data(&s, ids[1]).characters, "Two");
}

/// A batch that ends the edit during a composition and then fails leaves every layer's text as it
/// was, whether the composition is then cancelled or the edit ends.
#[test]
fn a_failed_batch_during_a_composition_keeps_the_text() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["One", "Two"]);
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    compose(&mut s, "に");
    let commands = json!({"commands": [{"command": "text.edit.end", "params": {}}, {"command": "no.such.command", "params": {}}]});
    assert!(s.execute("command.batch", &commands).is_err());
    compose(&mut s, "");
    end(&mut s).unwrap();
    assert_eq!(data(&s, ids[0]).characters, "One");
    assert_eq!(data(&s, ids[1]).characters, "Two");
}

/// Starting to edit one of the layers during a composition over several is checked against their
/// text, which the composition leaves in place: neither request is refused.
#[test]
fn beginning_during_a_composition_keeps_the_layers() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["One", "Two"]);
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    compose(&mut s, "に");
    s.execute("text.edit.begin", &json!({"ids": [ids[0]]})).unwrap();
    assert_eq!(s.ds().unwrap().text_edit.as_ref().map(|te| te.id), Some(ids[0]));
    assert_eq!(data(&s, ids[1]).characters, "Two");
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    compose(&mut s, "に");
    s.execute("text.edit.begin", &json!({"id": ids[1]})).unwrap();
    assert_eq!(s.ds().unwrap().text_edit.as_ref().map(|te| te.id), Some(ids[1]));
    assert_eq!(data(&s, ids[0]).characters, "One");
}

/// A file saved while composing over several layers' selected text holds the text as committed.
#[test]
fn a_save_during_a_composition_writes_the_committed_text() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["One", "Two"]);
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    compose(&mut s, "に");
    let bytes = crate::cmd::file::FileSnapshot::of(s.ds().unwrap()).encode().unwrap();
    let (doc, _) = figcraft_format::load_bytes(&bytes).unwrap();
    for (id, was) in [(ids[0], "One"), (ids[1], "Two")] {
        assert_eq!(doc.node(id).and_then(|n| n.kind.text()).map(|t| t.characters.as_str()), Some(was));
    }
}

/// An IME's byte-counted delete takes the same number of characters from every layer: one
/// two-byte character in the first is one character in the others.
#[test]
fn ime_byte_delete_takes_the_same_characters_from_every_layer() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["Café", "Cafe"]);
    begin_many(&mut s, &ids).unwrap();
    key(&mut s, "End", false, false, false).unwrap();
    assert!(delete_surrounding_bytes(&mut s, 2, 0).unwrap());
    assert_eq!(data(&s, ids[0]).characters, "Caf");
    assert_eq!(data(&s, ids[1]).characters, "Caf");
}

/// Starting a session while a new, still empty text is edited ends that edit first: the new
/// layer goes, and the session's edits stay undoable.
#[test]
fn a_session_started_from_an_empty_new_text_keeps_its_edits_undoable() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["Hi", "Second"]);
    begin(&mut s, ids[0], Some(0), true).unwrap();
    key(&mut s, "SelectAll", false, false, false).unwrap();
    key(&mut s, "Delete", false, false, false).unwrap();
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    assert!(s.doc().unwrap().node(ids[0]).is_none(), "the empty new layer went");
    s.execute("text.edit.key", &json!({"key": "End"})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Backspace"})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Escape"})).unwrap();
    assert_eq!(data(&s, ids[1]).characters, "Secon");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(data(&s, ids[1]).characters, "Second");
}

/// A command that ends the edit and then changes the document keeps its own step: undo takes back
/// the calculation, then the typing.
#[test]
fn a_command_that_ends_the_edit_and_edits_keeps_its_own_step() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["2+3", "4+4"]);
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    s.execute("text.edit.key", &json!({"key": "End"})).unwrap();
    s.execute("text.edit.insert", &json!({"text": "*2"})).unwrap();
    s.execute("text.edit.end", &json!({})).unwrap();
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    s.execute("text.edit.key", &json!({"key": "End"})).unwrap();
    s.execute("text.edit.insert", &json!({"text": "+1"})).unwrap();
    s.execute("text.calculate", &json!({"ids": ids})).unwrap();
    assert!(s.ds().unwrap().text_edit.is_none());
    assert_eq!(data(&s, ids[0]).characters, "9");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(data(&s, ids[0]).characters, "2+3*2+1", "the calculation alone is taken back");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(data(&s, ids[0]).characters, "2+3*2");
}

/// Instance labels emptied together keep their place as empty text (an instance's layers can't be
/// removed); ending through the command works and one undo brings the text back.
#[test]
fn emptied_instance_labels_stay_as_empty_text() {
    let mut s = Session::new();
    let id = |v: serde_json::Value| crate::params::id_of(&v["id"]).unwrap();
    let frame = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 100})).unwrap());
    s.execute("text.create", &json!({"text": "Label", "parent": frame, "x": 0, "y": 0})).unwrap();
    let comp = id(s.execute("component.create", &json!({"ids": [frame]})).unwrap());
    let labels: Vec<NodeId> = (0..2)
        .map(|i| {
            let inst = id(s.execute("instance.create", &json!({"component": comp, "x": 300, "y": 150 * i})).unwrap());
            let doc = s.doc().unwrap();
            doc.subtree(inst).into_iter().find(|d| doc.node(*d).is_some_and(|n| n.kind.text().is_some())).unwrap()
        })
        .collect();
    s.execute("text.edit.begin", &json!({"ids": labels})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Delete"})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Escape"})).unwrap();
    for l in &labels {
        assert_eq!(data(&s, *l).characters, "");
    }
    s.execute("edit.undo", &json!({})).unwrap();
    for l in &labels {
        assert_eq!(data(&s, *l).characters, "Label");
    }
}

/// Clicking into one of the edited layers removes the others left empty, as ending the edit does,
/// within the same undo step.
#[test]
fn clicking_into_one_edited_layer_removes_the_others_left_empty() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["A", "Longer"]);
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    s.execute("text.edit.key", &json!({"key": "End"})).unwrap();
    s.execute("text.edit.key", &json!({"key": "Backspace"})).unwrap();
    edit_only(&mut s, ids[1]).unwrap();
    assert!(s.doc().unwrap().node(ids[0]).is_none(), "the emptied layer went");
    s.execute("text.edit.key", &json!({"key": "Escape"})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(data(&s, ids[0]).characters, "A");
    assert_eq!(data(&s, ids[1]).characters, "Longer");
}

/// Cut copies every layer's selection, one per line, and deletes only selected characters: a
/// layer with just a caret keeps its text.
#[test]
fn cut_in_several_layers_copies_each_selection_and_keeps_caret_only_layers() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["Alpha", "Beta", "Gamma"]);
    begin_many(&mut s, &ids).unwrap();
    if let Some(te) = s.ds_mut().unwrap().text_edit.as_mut() {
        te.others[1].anchor = te.others[1].caret;
    }
    assert_eq!(selected_text(&s).as_deref(), Some("Alpha\nBeta"));
    assert!(delete_selection(&mut s).unwrap());
    assert_eq!(data(&s, ids[0]).characters, "");
    assert_eq!(data(&s, ids[1]).characters, "");
    assert_eq!(data(&s, ids[2]).characters, "Gamma");
}

/// A click in another of the layers being edited goes on editing that one alone, in the same
/// session.
#[test]
fn a_click_in_another_edited_layer_edits_that_one_alone() {
    let mut s = Session::new();
    let ids = texts(&mut s, &["Alpha", "Beta"]);
    s.execute("text.edit.begin", &json!({"ids": ids})).unwrap();
    let Some(b) = s.doc().unwrap().world_bounds(ids[1]) else { return };
    let (x, y) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
    s.pointer(&ev(PointerKind::Down, x, y, false)).unwrap();
    s.pointer(&ev(PointerKind::Up, x, y, false)).unwrap();
    let te = s.ds().unwrap().text_edit.clone().expect("still editing");
    assert_eq!(te.id, ids[1]);
    assert!(te.others.is_empty());
    insert(&mut s, "!").unwrap();
    assert_eq!(data(&s, ids[0]).characters, "Alpha");
    assert!(data(&s, ids[1]).characters.contains('!'));
}

/// A click inside one edited layer edits that one, even where it is also within the hit
/// padding of another edited layer just above it.
#[test]
fn a_click_inside_an_adjacent_edited_layer_edits_that_layer_not_its_neighbour() {
    let mut s = Session::new();
    let a = texts(&mut s, &["Alpha"])[0];
    let Some(ab) = s.doc().unwrap().world_bounds(a) else { return };
    let r = s.execute("text.create", &json!({"text": "Beta", "x": 0, "y": ab.y1 + 1.0, "props": {"fontSize": 24}})).unwrap();
    let b = crate::params::id_of(&r["id"]).unwrap();
    s.execute("text.edit.begin", &json!({"ids": [a, b]})).unwrap();
    let Some(bb) = s.doc().unwrap().world_bounds(b) else { return };
    // Inside the second layer, and within the first one's padding below its bottom edge.
    let (x, y) = ((bb.x0 + bb.x1) / 2.0, bb.y0 + 1.0);
    assert!(bb.contains(figcraft_geom::Point::new(x, y)) && ab.inflate(4.0, 4.0).contains(figcraft_geom::Point::new(x, y)));
    s.pointer(&ev(PointerKind::Down, x, y, false)).unwrap();
    s.pointer(&ev(PointerKind::Up, x, y, false)).unwrap();
    let te = s.ds().unwrap().text_edit.clone().expect("still editing");
    assert_eq!(te.id, b, "the clicked layer is the one edited");
    insert(&mut s, "!").unwrap();
    assert_eq!(data(&s, a).characters, "Alpha");
    assert!(data(&s, b).characters.contains('!'));
}

/// Emptied together, an edited layer an instance's slot needs for its minimum stays, and says
/// why, while another emptied layer goes; one undo puts both texts back.
#[test]
fn an_emptied_layer_a_slot_needs_stays_while_the_others_go() {
    use crate::components::tests::{copy_of, ex, idv, kids};
    use crate::tools::ToolId;
    let mut s = Session::new();
    let (c, _, content, _) = crate::slot_tests::slot_card(&mut s);
    ex(&mut s, "component.editProperty", json!({"id": c, "name": "Content", "minItems": 1}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 400, "y": 0})));
    let islot = copy_of(&s, i, content);
    let Some(b) = s.doc().unwrap().world_bounds(islot) else { return };
    let (x, y) = (b.x1 - 30.0, b.center().y);
    s.set_tool(ToolId::Text);
    s.pointer(&PointerEvent::at(PointerKind::Down, x, y, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, x, y, 1.0)).unwrap();
    insert(&mut s, "Hi").unwrap();
    end(&mut s).unwrap();
    let held = kids(&s, islot);
    ex(&mut s, "edit.delete", json!({"ids": [held[0]]}));
    let needed = kids(&s, islot)[0];
    let other = texts(&mut s, &["Alpha"])[0];
    s.execute("text.edit.begin", &json!({"ids": [other, needed]})).unwrap();
    key(&mut s, "Backspace", false, false, false).unwrap();
    s.message = None;
    end(&mut s).unwrap();
    assert!(s.doc().unwrap().node(other).is_none(), "the other emptied layer goes");
    assert_eq!(kids(&s, islot), vec![needed], "the slot keeps the text it needs");
    assert!(s.message.as_deref().is_some_and(|m| m.contains("at least 1 layer")), "{:?}", s.message);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(data(&s, other).characters, "Alpha");
    assert!(!data(&s, needed).characters.is_empty());
}

/// Two variants' "Label" texts ("Small", "Large") with editing matching layers in all variants on.
fn two_variant_labels(s: &mut Session) -> [NodeId; 2] {
    use crate::components::tests::{ex, idv, kids};
    let mut variants = Vec::new();
    for (k, word) in ["Small", "Large"].into_iter().enumerate() {
        let f = idv(&ex(s, "frame.create", json!({"x": k as f64 * 200.0, "y": 0, "width": 120, "height": 40, "name": format!("Size={word}")})));
        ex(s, "text.create", json!({"text": word, "x": 10, "y": 10, "parent": f, "props": {"name": "Label"}}));
        variants.push(idv(&ex(s, "component.create", json!({"ids": [f]}))));
    }
    ex(s, "component.combineVariants", json!({"ids": variants.clone()}));
    ex(s, "component.multiEditVariants", json!({"on": true}));
    [kids(s, variants[0])[0], kids(s, variants[1])[0]]
}

/// With matching layers in all variants edited together, two variants' labels edited in one
/// session each keep their own typing, through the commands and when the edit ends, and one undo
/// puts both back.
#[test]
fn variant_labels_edited_together_keep_their_own_text() {
    let mut s = Session::new();
    let [small, large] = two_variant_labels(&mut s);
    let steps = s.ds().unwrap().history.undo.len();
    s.execute("text.edit.begin", &json!({"ids": [small, large]})).unwrap();
    s.execute("text.edit.key", &json!({"key": "End"})).unwrap();
    s.execute("text.edit.insert", &json!({"text": "!"})).unwrap();
    assert_eq!((data(&s, small).characters, data(&s, large).characters), ("Small!".into(), "Large!".into()));
    s.execute("text.edit.end", &json!({})).unwrap();
    assert_eq!((data(&s, small).characters, data(&s, large).characters), ("Small!".into(), "Large!".into()));
    assert_eq!(s.ds().unwrap().history.undo.len(), steps + 1, "one undo step");
    s.undo().unwrap();
    assert_eq!((data(&s, small).characters, data(&s, large).characters), ("Small".into(), "Large".into()));

    // On the canvas too.
    begin_many(&mut s, &[small, large]).unwrap();
    key(&mut s, "End", false, false, false).unwrap();
    insert(&mut s, "?").unwrap();
    end(&mut s).unwrap();
    assert_eq!((data(&s, small).characters, data(&s, large).characters), ("Small?".into(), "Large?".into()));
}

/// A click that narrows the edit to one variant's label leaves the other label as it was typed
/// when the edit ends, and one undo puts both back.
#[test]
fn variant_labels_keep_their_own_text_after_a_click_narrows_the_edit() {
    let mut s = Session::new();
    let [small, large] = two_variant_labels(&mut s);
    let steps = s.ds().unwrap().history.undo.len();
    s.execute("text.edit.begin", &json!({"ids": [small, large]})).unwrap();
    s.execute("text.edit.key", &json!({"key": "End"})).unwrap();
    s.execute("text.edit.insert", &json!({"text": "!"})).unwrap();
    let Some(b) = s.doc().unwrap().world_bounds(large) else { return };
    let (x, y) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
    s.pointer(&ev(PointerKind::Down, x, y, false)).unwrap();
    s.pointer(&ev(PointerKind::Up, x, y, false)).unwrap();
    let te = s.ds().unwrap().text_edit.clone().expect("still editing");
    assert!(te.id == large && te.others.is_empty(), "the click narrows the edit to the large label");
    s.execute("text.edit.insert", &json!({"text": "?"})).unwrap();
    assert_eq!(data(&s, small).characters, "Small!", "typing in the large label leaves the small one as typed");
    s.execute("text.edit.end", &json!({})).unwrap();
    assert_eq!(data(&s, small).characters, "Small!");
    // "?" goes where the click put the caret.
    let typed = data(&s, large).characters;
    assert!(typed.contains('?') && typed.replace('?', "") == "Large!", "{typed}");
    assert_eq!(s.ds().unwrap().history.undo.len(), steps + 1, "one undo step");
    s.undo().unwrap();
    assert_eq!((data(&s, small).characters, data(&s, large).characters), ("Small".into(), "Large".into()));
}

#[test]
fn variant_labels_keep_their_own_text_when_the_narrowed_edit_is_begun_again() {
    let mut s = Session::new();
    let [small, large] = two_variant_labels(&mut s);
    let steps = s.ds().unwrap().history.undo.len();
    s.execute("text.edit.begin", &json!({"ids": [small, large]})).unwrap();
    s.execute("text.edit.key", &json!({"key": "End"})).unwrap();
    s.execute("text.edit.insert", &json!({"text": "!"})).unwrap();
    let Some(b) = s.doc().unwrap().world_bounds(large) else { return };
    let (x, y) = ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0);
    s.pointer(&ev(PointerKind::Down, x, y, false)).unwrap();
    s.pointer(&ev(PointerKind::Up, x, y, false)).unwrap();
    // Only moving the caret, through the command, within the same undo step.
    s.execute("text.edit.begin", &json!({"id": large, "caret": 6})).unwrap();
    s.execute("text.edit.end", &json!({})).unwrap();
    assert_eq!((data(&s, small).characters, data(&s, large).characters), ("Small!".into(), "Large!".into()));
    assert_eq!(s.ds().unwrap().history.undo.len(), steps + 1, "one undo step");
    s.undo().unwrap();
    assert_eq!((data(&s, small).characters, data(&s, large).characters), ("Small".into(), "Large".into()));
}
