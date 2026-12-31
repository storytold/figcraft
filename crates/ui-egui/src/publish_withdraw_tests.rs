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
    use egui::Event;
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
    u.app.run("doc.switch", json!({"index": 0}));
    u.frame(vec![]);
    // Clicks the text `text` that `key` ranks first.
    let click_first = |u: &mut crate::layers_drag_tests::Ui, text: &str, key: fn(egui::Pos2) -> f32| {
        let shapes = crate::live_tests::flat(&u.frame_output(vec![]).shapes);
        let (_, p, size) =
            crate::live_tests::texts(&shapes).into_iter().filter(|(t, ..)| t == text).min_by(|a, b| key(a.1).total_cmp(&key(b.1))).unwrap();
        u.button(p + size / 2.0, true);
        u.button(p + size / 2.0, false);
        u.frame(vec![]);
    };
    // The form's row, not the frame's title on the canvas to its right.
    click_first(&mut u, "Card", |p| p.x);
    click_text(&mut u, "Description (optional)");
    u.frame(vec![Event::Text("Card retired".into())]);
    // The file tab (the strip on top), clicked while the description is still being typed.
    click_first(&mut u, "Two", |p| p.y);
    assert_eq!(u.app.session.docs[u.app.session.active].doc.name, "Two", "the tab switched files");
    let manifest = |u: &crate::layers_drag_tests::Ui, i: usize| u.app.session.docs[i].doc.published.as_ref().map(|p| p.manifest.clone());
    let offered = |m: &figcraft_doc::LibraryManifest, name: &str| m.components.iter().any(|c| c.name == name && c.published);

    click_text(&mut u, "Publish");
    let two = manifest(&u, 1).expect("the second file published");
    assert!(offered(&two, "Card") && offered(&two, "Badge"), "{:?}", two.components);
    assert!(two.description.is_empty(), "{:?}", two.description);
    assert!(manifest(&u, 0).is_none(), "the first file is not published");

    click_first(&mut u, "One", |p| p.y);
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

/// #4383: reopening a published file whose v1 offered only A keeps B unchecked in Assets ▸ Libraries,
/// so publishing changes without touching the checkboxes still offers only A.
#[test]
fn republish_form_keeps_previously_unselected_component_unchecked() {
    let mut s = Session::new();
    let mut ids = Vec::new();
    for (name, x) in [("A", 0), ("B", 100)] {
        let f = s.execute("frame.create", &json!({"x": x, "y": 0, "width": 60, "height": 40, "name": name})).unwrap();
        ids.push(s.execute("component.create", &json!({"ids": [f["id"]]})).unwrap()["id"].clone());
    }
    s.execute("library.publish", &json!({"include": ["A"]})).unwrap();
    // Simulate editing A and opening the Assets ▸ Libraries form in a fresh UI session.
    s.execute("node.set", &json!({"id": ids[0], "props": {"opacity": 0.78}})).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(s);
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.app.ui.libraries = true;
    u.frame(vec![]);
    click_text(&mut u, "Publish changes");
    let doc = u.app.session.doc().unwrap();
    let m = &doc.published.as_ref().unwrap().manifest;
    assert_eq!(m.version, 2, "published v2");
    let offered = |name: &str| m.components.iter().any(|c| c.name == name && c.published);
    assert!(offered("A") && !offered("B"), "B stayed unchecked on republish: {:?}", m.components);
}
