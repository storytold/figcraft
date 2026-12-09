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
