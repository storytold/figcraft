//! The publish form tells the publish what an unchecked asset the last version offered is: one to
//! stop offering, which the publish refuses to infer from `include` alone.

use figcraft_engine::Session;
use serde_json::json;

fn click_text(u: &mut crate::layers_drag_tests::Ui, text: &str) {
    let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    let at = crate::live_tests::text_center(&shapes, text);
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
}

#[test]
fn unchecking_an_offered_style_publishes_without_it() {
    let mut s = Session::new();
    for name in ["Alpha", "Beta"] {
        s.execute("style.create", &json!({"type": "paint", "name": name, "value": [{"type": "solid", "color": "#0D99FF"}]})).unwrap();
    }
    s.execute("library.publish", &json!({})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.libraries = true;
    u.frame(vec![]);
    click_text(&mut u, "Beta");
    click_text(&mut u, "Publish changes");
    let doc = u.app.session.doc().unwrap();
    let m = &doc.published.as_ref().unwrap().manifest;
    assert_eq!(m.version, 2, "published");
    let offered = |name: &str| m.styles.iter().any(|st| st.name == name && st.published);
    assert!(offered("Alpha") && !offered("Beta"), "{:?}", m.styles);
}

/// Two files whose components share ids each keep their own checked rows and description: a
/// choice made in one and left unpublished neither shows in nor publishes with the other.
#[test]
fn each_file_keeps_its_own_publish_choices() {
    use egui::{Event, Key, Modifiers};
    let mut s = Session::empty();
    let mut ids = Vec::new();
    for file in ["One", "Two"] {
        s.execute("file.new", &json!({"name": file})).unwrap();
        for name in ["Card", "Badge"] {
            let f = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 80, "height": 40, "name": name})).unwrap();
            ids.push(s.execute("component.create", &json!({"ids": [f["id"]]})).unwrap()["id"].clone());
        }
    }
    assert_eq!(ids[..2], ids[2..], "the files' components share ids");
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.libraries = true;
    let switch = |u: &mut crate::layers_drag_tests::Ui, i: usize| {
        u.app.run("doc.switch", json!({"index": i}));
        u.frame(vec![]);
    };
    switch(&mut u, 0);
    // The form's row, not the frame's title on the canvas to its right.
    let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    let (_, p, size) = crate::live_tests::texts(&shapes).into_iter().filter(|(t, ..)| t == "Card").min_by(|a, b| a.1.x.total_cmp(&b.1.x)).unwrap();
    u.button(p + size / 2.0, true);
    u.button(p + size / 2.0, false);
    u.frame(vec![]);
    click_text(&mut u, "Description (optional)");
    u.frame(vec![Event::Text("Card retired".into())]);
    u.frame(vec![Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    u.frame(vec![]);
    let manifest = |u: &crate::layers_drag_tests::Ui, i: usize| u.app.session.docs[i].doc.published.as_ref().map(|p| p.manifest.clone());
    let offered = |m: &figcraft_doc::LibraryManifest, name: &str| m.components.iter().any(|c| c.name == name && c.published);

    switch(&mut u, 1);
    click_text(&mut u, "Publish");
    let two = manifest(&u, 1).expect("the second file published");
    assert!(offered(&two, "Card") && offered(&two, "Badge"), "{:?}", two.components);
    assert!(two.description.is_empty(), "{:?}", two.description);
    assert!(manifest(&u, 0).is_none(), "the first file is not published");

    switch(&mut u, 0);
    click_text(&mut u, "Publish");
    let one = manifest(&u, 0).expect("the first file published");
    assert!(!offered(&one, "Card") && offered(&one, "Badge"), "{:?}", one.components);
    assert_eq!(one.description, "Card retired");
}

#[test]
fn the_form_names_the_guidelines_that_go_along() {
    let mut s = Session::new();
    s.execute("style.create", &json!({"type": "paint", "name": "Alpha", "value": [{"type": "solid", "color": "#0D99FF"}]})).unwrap();
    s.execute("node.create", &json!({"type": "document", "name": "Voice", "markdown": "Short sentences."})).unwrap();
    s.execute("node.create", &json!({"type": "document", "name": "_Notes", "markdown": "Not ready."})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.libraries = true;
    u.frame(vec![]);
    let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
    let texts = crate::live_tests::texts(&shapes);
    assert!(texts.iter().any(|(t, _, _)| t == "Guidelines"), "a Guidelines section");
    let hint = texts.iter().map(|(t, _, _)| t).find(|t| t.starts_with("Published with the library")).expect("the documents that go along");
    assert!(hint.contains("Voice") && !hint.contains("_Notes"), "{hint}");
}
