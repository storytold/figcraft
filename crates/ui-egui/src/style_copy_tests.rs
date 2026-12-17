//! Copying a style from the Local styles list into another file: Copy style in a style's menu puts
//! its definition on the system clipboard, and Cmd/Ctrl+V in another file adds it to that file's
//! styles as a style of its own, with no layer.

use std::cell::RefCell;
use std::rc::Rc;

use egui::{Event, Modifiers, PointerButton, Pos2};
use figcraft_doc::{Effect, Style};
use figcraft_engine::Session;
use serde_json::json;

use crate::Services;
use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, text_center};

/// The test machine's system clipboard.
struct Clip(Rc<RefCell<Option<String>>>);

impl Services for Clip {
    fn clipboard_set_text(&mut self, s: &str) {
        *self.0.borrow_mut() = Some(s.to_string());
    }
    fn clipboard_get_text(&mut self) -> Option<String> {
        self.0.borrow().clone()
    }
}

/// A click with `button` at `p` and the frames after it; the shapes of the last.
fn click(u: &mut Ui, p: Pos2, button: PointerButton) -> Vec<egui::Shape> {
    for _ in 0..3 {
        u.frame(vec![Event::PointerMoved(p)]);
    }
    for pressed in [true, false] {
        u.frame(vec![Event::PointerButton { pos: p, button, pressed, modifiers: Modifiers::NONE }]);
    }
    flat(&u.frame_output(vec![]).shapes)
}

/// Show file `name`, as clicking its tab does.
fn switch(u: &mut Ui, name: &str) {
    let i = u.app.session.docs.iter().position(|d| d.doc.name == name).unwrap();
    u.app.run("doc.switch", json!({"index": i}));
    u.frame(vec![]);
}

/// Copy style from the menu of the Local styles row showing `label`, in the file shown.
fn copy_style(u: &mut Ui, label: &str) {
    let shapes = flat(&u.frame_output(vec![]).shapes);
    let menu = click(u, text_center(&shapes, label), PointerButton::Secondary);
    click(u, text_center(&menu, "Copy style"), PointerButton::Primary);
}

/// Cmd/Ctrl+V with the system clipboard's text, as the desktop shell delivers it.
fn paste(u: &mut Ui, clip: &Rc<RefCell<Option<String>>>) {
    let text = clip.borrow().clone().unwrap_or_default();
    u.frame(vec![Event::Paste(text)]);
    u.frame(vec![]);
}

fn styles(u: &Ui) -> Vec<Style> {
    u.app.session.doc().unwrap().styles.clone()
}

/// File "Source" with an effect style of two shadows, a text style with paragraph settings and a
/// colour style, and file "Target" (shown) with a style of its own; the system clipboard.
fn setup() -> (Ui, Rc<RefCell<Option<String>>>) {
    let mut s = Session::empty();
    s.execute("file.new", &json!({"name": "Source"})).unwrap();
    let shadows = vec![Effect::of_type("dropShadow").unwrap(), Effect::of_type("innerShadow").unwrap()];
    s.execute("style.create", &json!({"type": "effect", "name": "Elevation", "value": shadows})).unwrap();
    let text = json!({"fontFamily": "Inter", "fontSize": 32, "paragraphSpacing": 12, "listStyle": "numbered"});
    s.execute("style.create", &json!({"type": "text", "name": "Heading", "description": "Titles", "value": text})).unwrap();
    s.execute("style.create", &json!({"type": "paint", "name": "Brand/Primary", "value": [{"type": "solid", "color": "#0D99FF"}]})).unwrap();
    s.execute("file.new", &json!({"name": "Target"})).unwrap();
    s.execute("style.create", &json!({"type": "paint", "name": "Existing", "value": [{"type": "solid", "color": "#000000"}]})).unwrap();
    let mut u = Ui::new(s);
    let clip = Rc::new(RefCell::new(None));
    u.app.services = Box::new(Clip(clip.clone()));
    u.frame(vec![]);
    (u, clip)
}

#[test]
fn a_copied_style_pastes_into_another_file_as_an_independent_style_at_the_end() {
    let (mut u, clip) = setup();
    let nodes_before = u.app.session.doc().unwrap().ids().count();
    for label in ["Elevation", "Heading", "Primary"] {
        switch(&mut u, "Source");
        copy_style(&mut u, label);
        switch(&mut u, "Target");
        paste(&mut u, &clip);
        assert!(u.app.ui.last_error.is_none(), "{label}: {:?}", u.app.ui.last_error);
    }
    switch(&mut u, "Source");
    let source = styles(&u);
    switch(&mut u, "Target");
    let target = styles(&u);
    assert_eq!(target.len(), 4, "each paste adds one style");
    assert_eq!(target[0].name, "Existing", "pasted styles go after the file's own");
    for (src, dst) in source.iter().zip(&target[1..]) {
        assert_eq!((&dst.name, &dst.description, &dst.kind), (&src.name, &src.description, &src.kind), "the definition comes over whole, in order");
    }
    assert_eq!(u.app.session.doc().unwrap().ids().count(), nodes_before, "a pasted style makes no layer");

    // Editing the pasted copy leaves the source's style as it was.
    u.app.run("style.update", json!({"style": target[1].id, "value": [Effect::of_type("layerBlur").unwrap()]}));
    assert_ne!(styles(&u)[1].kind, source[0].kind);
    switch(&mut u, "Source");
    assert_eq!(styles(&u), source);
}

#[test]
fn a_copied_style_is_never_pasted_as_a_text_layer() {
    let (mut u, clip) = setup();
    switch(&mut u, "Source");
    copy_style(&mut u, "Elevation");
    let nodes = u.app.session.doc().unwrap().ids().count();
    paste(&mut u, &clip);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(doc.ids().count(), nodes, "no layer");
    assert_eq!(doc.styles.iter().filter(|s| s.name == "Elevation").count(), 2, "pasted into its own file, it is a second style");
}
