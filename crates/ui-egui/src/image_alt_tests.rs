//! Alt text on image fills: the Design panel's field under an image fill row, reached and typed in
//! by keyboard, and the presented prototype naming its images by their alt text for screen readers.

use egui::accesskit::{Node, Role};
use egui::{Event, Key, Modifiers};
use figcraft_color::{ImageScaleMode, Paint, PaintKind};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::a11y::focused_name;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn id(v: &Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// A rectangle in `parent` filled with an image (not in the file: it only needs to be an image fill).
fn image_layer(s: &mut Session, parent: Option<NodeId>, x: f64) -> NodeId {
    let n = id(&ex(s, "shape.rectangle", json!({"x": x, "y": 20, "width": 60, "height": 40, "parent": parent})));
    s.doc_mut().unwrap().get_mut(n).unwrap().fills = vec![Paint::image("missing", ImageScaleMode::Fill)];
    n
}

fn alt(s: &Session, n: NodeId) -> String {
    let PaintKind::Image(img) = &s.doc().unwrap().node(n).unwrap().fills[0].kind else { panic!("an image fill") };
    img.alt.clone()
}

fn nodes(out: egui::FullOutput) -> Vec<Node> {
    out.platform_output.accesskit_update.expect("an AccessKit update").nodes.into_iter().map(|(_, n)| n).collect()
}

#[test]
fn the_alt_text_field_works_by_keyboard() {
    use crate::layers_drag_tests::Ui;
    let mut s = Session::new();
    let n = image_layer(&mut s, None, 0.0);
    ex(&mut s, "select.set", json!({"ids": [n]}));
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let tree = nodes(u.frame_output(vec![]));
    assert!(tree.iter().any(|n| n.role() == Role::TextInput && n.label() == Some("Alt text")), "the image fill row has an Alt text field");

    let press = |u: &mut Ui, key: Key, modifiers: Modifiers| {
        let e = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        u.frame_with(vec![e(true), e(false)], modifiers);
        u.frame(vec![]);
    };
    // F6 from the canvas gives the properties panel the keyboard; Tab walks its controls.
    press(&mut u, Key::F6, Modifiers::NONE);
    for _ in 0..80 {
        if focused_name(&u.ctx) == "Alt text" {
            break;
        }
        press(&mut u, Key::Tab, Modifiers::NONE);
    }
    assert_eq!(focused_name(&u.ctx), "Alt text", "Tab reaches the field");
    press(&mut u, Key::Enter, Modifiers::NONE);
    u.frame(vec![Event::Text("A red bicycle".into())]);
    press(&mut u, Key::Enter, Modifiers::NONE);
    assert_eq!(alt(&u.app.session, n), "A red bicycle", "Enter starts the edit and commits it");
}

#[test]
fn a_presented_image_is_named_by_its_alt_text() {
    use crate::present_tests::Ui;
    let mut s = Session::new();
    let frame = id(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 200, "name": "A"})));
    let (named, hidden) = (image_layer(&mut s, Some(frame), 20.0), image_layer(&mut s, Some(frame), 180.0));
    ex(&mut s, "image.altText", json!({"ids": [named], "alt": "A red bicycle"}));
    ex(&mut s, "image.altText", json!({"ids": [hidden], "alt": "Hidden picture"}));
    ex(&mut s, "object.toggleVisible", json!({"ids": [hidden]}));
    let mut u = Ui::new(s);
    u.run("proto.present", json!({"start": frame}));
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let images: Vec<Node> = nodes(u.frame_output(vec![])).into_iter().filter(|n| n.role() == Role::Image).collect();
    let labels: Vec<_> = images.iter().filter_map(|n| n.label()).collect();
    assert!(!labels.contains(&"Hidden picture"), "a hidden image isn't read: {labels:?}");
    let named = images.iter().find(|n| n.label() == Some("A red bicycle")).unwrap_or_else(|| panic!("the image is read by its alt text: {labels:?}"));
    let b = named.bounds().expect("it has a place on screen");
    assert!(b.x1 > b.x0 && b.y1 > b.y0);
}
