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

/// An image fill described by `alt`.
fn described(hash: &str, alt: &str) -> Paint {
    let mut p = Paint::image(hash, ImageScaleMode::Fill);
    if let PaintKind::Image(img) = &mut p.kind {
        img.alt = alt.into();
    }
    p
}

#[test]
fn an_image_a_device_bigger_than_the_window_leaves_outside_it_isnt_read() {
    use crate::present_tests::Ui;
    let mut s = Session::new();
    ex(&mut s, "proto.settings", json!({"device": "iPhone 16"}));
    let frame = id(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 393, "height": 852, "name": "A"})));
    for (y, alt) in [(150.0, "In the window"), (800.0, "Below the window")] {
        let n = id(&ex(&mut s, "shape.rectangle", json!({"x": 20, "y": y, "width": 60, "height": 40, "parent": frame})));
        s.doc_mut().unwrap().get_mut(n).unwrap().fills = vec![described("x", alt)];
    }
    let mut u = Ui::new(s);
    u.size = egui::vec2(800.0, 500.0);
    u.run("proto.present", json!({"start": frame}));
    u.run("proto.presentOptions", json!({"scale": "actual"}));
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let labels: Vec<String> =
        nodes(u.frame_output(vec![])).iter().filter(|n| n.role() == Role::Image).filter_map(|n| n.label().map(String::from)).collect();
    assert!(labels.iter().any(|l| l == "In the window"), "{labels:?}");
    assert!(!labels.iter().any(|l| l == "Below the window"), "what the window cuts off isn't read: {labels:?}");
}

#[test]
fn a_board_image_is_named_by_its_alt_text_on_the_canvas() {
    use crate::layers_drag_tests::Ui;
    let mut s = Session::new();
    ex(&mut s, "file.newBoard", json!({"name": "Ideas"}));
    let page = s.ds().unwrap().page;
    let n = image_layer(&mut s, Some(page), 0.0);
    set_alt(&mut s, n, 0, "A whiteboard sketch");
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let tree = nodes(u.frame_output(vec![]));
    let labels: Vec<_> = tree.iter().filter(|n| n.role() == Role::Image).filter_map(|n| n.label()).collect();
    assert!(labels.contains(&"A whiteboard sketch"), "a board can't be presented, so its canvas reads the image: {labels:?}");
}

/// On the very pass that hides or shows the interface, the board image is read where it shows:
/// the page doesn't move with the panels, so neither does the image's place.
#[test]
fn a_board_image_keeps_its_place_on_the_pass_the_panels_change() {
    use crate::layers_drag_tests::Ui;
    let mut s = Session::new();
    ex(&mut s, "file.newBoard", json!({"name": "Ideas"}));
    let page = s.ds().unwrap().page;
    let n = image_layer(&mut s, Some(page), 0.0);
    set_alt(&mut s, n, 0, "A whiteboard sketch");
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let place = |out| {
        let tree = nodes(out);
        let b = tree.iter().find(|n| n.role() == Role::Image && n.label() == Some("A whiteboard sketch")).and_then(|n| n.bounds());
        b.map(|b| (b.x0.round(), b.y0.round(), b.x1.round(), b.y1.round())).expect("the image is read")
    };
    let shown = place(u.frame_output(vec![]));
    for on in [true, false] {
        let rect = u.app.canvas.rect;
        u.app.run("view.toggleUi", json!({"on": on}));
        let now = place(u.frame_output(vec![]));
        assert_ne!(u.app.canvas.rect, rect, "the canvas changed on this pass");
        assert_eq!(now, shown, "hidden: {on}");
    }
}

#[test]
fn a_presented_image_without_alt_text_is_named_by_its_layer() {
    use crate::present_tests::Ui;
    let mut s = Session::new();
    let frame = id(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 400, "height": 300, "name": "A"})));
    let named = |s: &mut Session, x, name: &str| {
        let n = image_layer(s, Some(frame), x);
        s.doc_mut().unwrap().get_mut(n).unwrap().name = name.into();
        n
    };
    let hero = named(&mut s, 20.0, "Hero photo");
    // Two undescribed image fills on one layer are still one image.
    s.doc_mut().unwrap().get_mut(hero).unwrap().fills.push(Paint::image("other", ImageScaleMode::Fit));
    let logo = named(&mut s, 100.0, "Logo");
    set_alt(&mut s, logo, 0, "Company logo");
    let hidden = named(&mut s, 180.0, "Hidden photo");
    ex(&mut s, "object.toggleVisible", json!({"ids": [hidden]}));

    let mut u = Ui::new(s);
    u.run("proto.present", json!({"start": frame}));
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let labels: Vec<String> =
        nodes(u.frame_output(vec![])).iter().filter(|n| n.role() == Role::Image).filter_map(|n| n.label().map(String::from)).collect();
    assert_eq!(labels.iter().filter(|l| *l == "Hero photo").count(), 1, "{labels:?}");
    assert!(labels.iter().any(|l| l == "Company logo"), "{labels:?}");
    assert!(!labels.iter().any(|l| l == "Logo"), "alt text wins over the layer name: {labels:?}");
    assert!(!labels.iter().any(|l| l == "Hidden photo"), "a hidden layer isn't read: {labels:?}");
}

fn set_alt(s: &mut Session, n: NodeId, index: usize, alt: &str) {
    ex(s, "image.altText", json!({"ids": [n], "index": index, "alt": alt}));
}

#[test]
fn a_presented_image_is_named_by_its_alt_text_where_it_shows() {
    use crate::present_tests::Ui;
    let mut s = Session::new();
    let frame = id(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 400, "height": 300, "name": "A"})));
    // Two image fills on one layer, each described.
    let two = image_layer(&mut s, Some(frame), 20.0);
    s.doc_mut().unwrap().get_mut(two).unwrap().fills.push(Paint::image("other", ImageScaleMode::Fit));
    set_alt(&mut s, two, 0, "A red bicycle");
    set_alt(&mut s, two, 1, "A blue helmet");
    // What doesn't show: a hidden layer, a transparent layer, a transparent fill, and an image the
    // clipping frame around it cuts away.
    let hidden = image_layer(&mut s, Some(frame), 100.0);
    set_alt(&mut s, hidden, 0, "Hidden picture");
    ex(&mut s, "object.toggleVisible", json!({"ids": [hidden]}));
    let clear = image_layer(&mut s, Some(frame), 180.0);
    set_alt(&mut s, clear, 0, "Transparent layer");
    ex(&mut s, "node.set", json!({"id": clear, "props": {"opacity": 0}}));
    let clear_fill = image_layer(&mut s, Some(frame), 260.0);
    set_alt(&mut s, clear_fill, 0, "Transparent fill");
    s.doc_mut().unwrap().get_mut(clear_fill).unwrap().fills[0].opacity = 0.0;
    let window = id(&ex(&mut s, "frame.create", json!({"x": 20, "y": 200, "width": 40, "height": 40, "parent": frame, "name": "Window"})));
    s.doc_mut().unwrap().get_mut(window).unwrap().clip = true;
    let cut = image_layer(&mut s, Some(window), 300.0);
    set_alt(&mut s, cut, 0, "Clipped away");
    // A text whose characters show an image fill of their own.
    let text = id(&ex(&mut s, "text.create", json!({"text": "Hello", "x": 100, "y": 120, "parent": frame})));
    let figcraft_doc::NodeKind::Text(t) = &mut s.doc_mut().unwrap().get_mut(text).unwrap().kind else { panic!("a text") };
    t.style.fills = Some(vec![Paint::image("letters", ImageScaleMode::Fill)]);
    set_alt(&mut s, text, 0, "Sunset letters");
    // A text whose characters differ: its first two show an image of their own, the rest a solid,
    // so the image under them all (the layer's own fill) shows nowhere.
    let mixed = id(&ex(&mut s, "text.create", json!({"text": "Hello", "x": 100, "y": 160, "parent": frame})));
    let n = s.doc_mut().unwrap().get_mut(mixed).unwrap();
    n.fills = vec![described("under", "Under the letters")];
    let figcraft_doc::NodeKind::Text(t) = &mut n.kind else { panic!("a text") };
    t.style.fills = Some(vec![Paint::solid(figcraft_color::Color::BLACK)]);
    let run = figcraft_doc::text::StyleRun {
        start: 0,
        end: 2,
        style: figcraft_doc::text::TextStyle { fills: Some(vec![described("run", "First letters")]), ..t.style.clone() },
    };
    t.runs.push(run);
    // Masks: one that only masks isn't seen, one set to show is.
    let mask = image_layer(&mut s, Some(frame), 300.0);
    set_alt(&mut s, mask, 0, "Mask only");
    let shown_mask = image_layer(&mut s, Some(frame), 340.0);
    set_alt(&mut s, shown_mask, 0, "Shown mask");
    for (m, show) in [(mask, false), (shown_mask, true)] {
        let n = s.doc_mut().unwrap().get_mut(m).unwrap();
        (n.is_mask, n.show_mask) = (true, show);
    }

    let mut u = Ui::new(s);
    u.run("proto.present", json!({"start": frame}));
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let update = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    let images: Vec<_> = update.nodes.iter().filter(|(_, n)| n.role() == Role::Image).collect();
    let labels: Vec<_> = images.iter().filter_map(|(_, n)| n.label()).collect();
    for read in ["A red bicycle", "A blue helmet", "Sunset letters", "First letters", "Shown mask"] {
        assert!(labels.contains(&read), "{read:?} is read: {labels:?}");
    }
    for unread in ["Hidden picture", "Transparent layer", "Transparent fill", "Clipped away", "Under the letters", "Mask only"] {
        assert!(!labels.contains(&unread), "{unread:?} doesn't show, so isn't read: {labels:?}");
    }
    let (node_id, named) = images.iter().find(|(_, n)| n.label() == Some("A red bicycle")).expect("the bicycle");
    let b = named.bounds().expect("it has a place on screen");
    assert!(b.x1 > b.x0 && b.y1 > b.y0);
    // It belongs to the player's part of the tree, not straight to the window's root.
    let parent = update.nodes.iter().find(|(_, n)| n.children().contains(node_id)).map(|(id, _)| *id).expect("it has a parent");
    let root = update.tree.as_ref().map(|t| t.root);
    assert_ne!(Some(parent), root, "it isn't left at the window's root");
}
