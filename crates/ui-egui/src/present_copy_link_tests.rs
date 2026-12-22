//! Cmd/Ctrl+L in the presenter copies a link to the prototype from the frame on screen (#2508),
//! and so does Cmd/Ctrl+L over the preview pane, from the frame the pane shows.

use egui::{Key, pos2};
use serde_json::json;

use crate::present_tests::setup;

/// The system clipboard, as a test sees it.
struct Clipboard(std::sync::Arc<std::sync::Mutex<Option<String>>>);

impl crate::Services for Clipboard {
    fn clipboard_set_text(&mut self, s: &str) {
        *self.0.lock().unwrap() = Some(s.to_string());
    }
}

#[test]
fn cmd_l_copies_a_link_that_presents_the_frame_on_screen() {
    let (mut u, a, b, _) = setup();
    let copied = std::sync::Arc::new(std::sync::Mutex::new(None));
    u.app.services = Box::new(Clipboard(copied.clone()));
    u.run("proto.present", json!({"start": b}));
    let k = |pressed| egui::Event::Key { key: Key::L, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
    u.frame(vec![egui::Event::PointerMoved(pos2(700.0, 500.0)), k(true), k(false)]);
    let link = copied.lock().unwrap().clone().expect("a link on the clipboard");
    assert!(u.app.ui.present.is_some(), "the presentation stays open");
    // The link presents from that frame again, not from the selected layer's (A).
    u.key(pos2(700.0, 500.0), Key::Escape);
    assert_eq!(u.run("proto.present", json!({}))["start"], json!(a));
    u.key(pos2(700.0, 500.0), Key::Escape);
    assert_eq!(u.run("proto.present", json!({"link": link}))["start"], json!(b));
}

/// Press Cmd/Ctrl+L with the pointer at `at` (moved there a frame before).
fn cmd_l(u: &mut crate::present_tests::Ui, at: egui::Pos2) {
    let k = |pressed| egui::Event::Key { key: Key::L, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
    u.frame(vec![egui::Event::PointerMoved(at)]);
    u.frame(vec![k(true), k(false)]);
}

#[test]
fn cmd_l_over_the_preview_pane_copies_a_link_that_presents_the_frame_it_shows() {
    let (mut u, a, b, _) = setup();
    let copied = std::sync::Arc::new(std::sync::Mutex::new(None));
    u.app.services = Box::new(Clipboard(copied.clone()));
    u.run("proto.preview", json!({"start": b}));
    assert_eq!(u.preview()["current"], json!(b));
    let at = u.pane().center();
    cmd_l(&mut u, at);
    let link = copied.lock().unwrap().clone().expect("a link on the clipboard");
    assert_eq!(link, figcraft_engine::cmd::proto::present_link(b));
    assert_eq!(u.app.ui.toast.as_ref().map(|t| t.0.as_str()), Some("Link copied"));
    assert!(u.app.ui.preview.is_some() && u.app.ui.present.is_none(), "the pane stays open, nothing presents");
    // The link presents from the pane's frame (B), not from the selected layer's (A).
    assert_eq!(u.run("proto.present", json!({"link": link}))["start"], json!(b));
    u.key(pos2(700.0, 500.0), Key::Escape);
    assert_eq!(u.run("proto.present", json!({}))["start"], json!(a));
}

#[test]
fn cmd_l_away_from_the_pane_is_the_editors_shortcut() {
    let (mut u, _, b, _) = setup();
    let copied = std::sync::Arc::new(std::sync::Mutex::new(None));
    u.app.services = Box::new(Clipboard(copied.clone()));
    u.run("proto.preview", json!({"start": b}));
    let pane = u.pane();
    cmd_l(&mut u, pos2(pane.min.x - 200.0, pane.center().y));
    let present = figcraft_engine::cmd::proto::present_link(b);
    assert_ne!(copied.lock().unwrap().as_deref(), Some(present.as_str()), "the pane leaves the key to the editor");
}

#[test]
fn cmd_l_in_the_pane_waits_while_text_is_being_edited() {
    let (mut u, _, b, _) = setup();
    let t = u.run("text.create", json!({"text": "Title", "x": 1000, "y": 20}))["id"].clone();
    u.run("text.edit.begin", json!({"id": t}));
    let copied = std::sync::Arc::new(std::sync::Mutex::new(None));
    u.app.services = Box::new(Clipboard(copied.clone()));
    u.run("proto.preview", json!({"start": b}));
    let at = u.pane().center();
    cmd_l(&mut u, at);
    let present = figcraft_engine::cmd::proto::present_link(b);
    assert_ne!(copied.lock().unwrap().as_deref(), Some(present.as_str()), "typing keeps the key");
}

#[test]
fn cmd_l_copies_the_frame_on_screen_as_it_is_pressed_when_the_prototype_moves_on_in_that_frame() {
    let (mut u, a, b, _) = setup();
    // A press anywhere on B goes to A at once.
    let hot = u.run("node.create", json!({"type": "rectangle", "parent": b, "x": 0, "y": 0, "width": 393, "height": 852}))["id"].clone();
    let it = json!({"id": hot, "trigger": {"type": "mouseDown"}, "action": {"type": "navigate", "dest": a}, "transition": {"type": "instant"}});
    u.run("proto.interaction.add", it);
    let copied = std::sync::Arc::new(std::sync::Mutex::new(None));
    u.app.services = Box::new(Clipboard(copied.clone()));
    u.run("proto.preview", json!({"start": b}));
    assert_eq!(u.preview()["current"], json!(b));
    let at = u.pane().center();
    u.frame(vec![egui::Event::PointerMoved(at)]);
    let k = |pressed| egui::Event::Key { key: Key::L, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
    let press = egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: true, modifiers: egui::Modifiers::COMMAND };
    u.frame(vec![k(true), k(false), press]);
    assert_eq!(u.preview()["current"], json!(a), "the press moved the prototype on in the key's frame");
    let link = copied.lock().unwrap().clone().expect("a link on the clipboard");
    assert_eq!(link, figcraft_engine::cmd::proto::present_link(b), "the link is to the frame on screen as the key was pressed");
}

/// The preview's own OS window, driven as a native build drives an immediate viewport: a pass of
/// its own, with its own input, inside each pass of the editor's window.
#[derive(Default)]
struct PreviewWindow {
    /// Input for its next pass.
    events: Vec<egui::Event>,
    /// The texts its last pass drew.
    texts: Vec<String>,
    passes: usize,
}

/// The texts `out` draws.
fn texts(out: &egui::FullOutput) -> Vec<String> {
    fn walk(shape: &egui::Shape, into: &mut Vec<String>) {
        match shape {
            egui::Shape::Text(t) => into.push(t.galley.text().to_string()),
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, into)),
            _ => {}
        }
    }
    let mut into = Vec::new();
    out.shapes.iter().for_each(|c| walk(&c.shape, &mut into));
    into
}

#[test]
fn cmd_l_in_the_popped_out_preview_copies_the_link_and_says_so_in_that_window() {
    let (mut u, a, b, _) = setup();
    u.ctx.set_embed_viewports(false);
    let window = std::sync::Arc::new(std::sync::Mutex::new(PreviewWindow::default()));
    let w = window.clone();
    egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| {
        let time = ctx.input(|i| i.time);
        let events = std::mem::take(&mut w.lock().unwrap().events);
        let mut input = egui::RawInput {
            viewport_id: viewport.ids.this,
            screen_rect: Some(egui::Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(360.0, 640.0))),
            time: Some(time),
            events,
            ..Default::default()
        };
        input.viewports.insert(viewport.ids.this, egui::ViewportInfo { focused: Some(true), ..Default::default() });
        let mut draw = viewport.viewport_ui_cb;
        let mut out = ctx.run_ui(input, |ui| draw(ui));
        out.textures_delta.clear();
        let mut w = w.lock().unwrap();
        w.texts = texts(&out);
        w.passes += 1;
    });
    let copied = std::sync::Arc::new(std::sync::Mutex::new(None));
    u.app.services = Box::new(Clipboard(copied.clone()));
    u.run("proto.preview", json!({"start": b, "window": true}));
    assert_eq!(u.app.inspect()["previewWindow"], json!(true));
    assert_eq!(u.preview()["current"], json!(b));
    let passes = window.lock().unwrap().passes;
    assert!(passes > 0, "the preview draws in a window of its own");
    // Cmd/Ctrl+L pressed in that window, the pointer anywhere: the editor's window gets no key.
    let k = |pressed| egui::Event::Key { key: Key::L, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
    window.lock().unwrap().events = vec![egui::Event::PointerMoved(pos2(180.0, 320.0)), k(true), k(false)];
    let mut editor = texts(&u.frame_output(vec![]));
    let link = copied.lock().unwrap().clone().expect("a link on the clipboard");
    assert_eq!(link, figcraft_engine::cmd::proto::present_link(b));
    // The toast shows in the preview's window (from the next pass: egui sizes a new area unseen
    // first, as it does the editor's toasts), and not in the editor's.
    editor.extend(texts(&u.frame_output(vec![])));
    assert!(window.lock().unwrap().texts.iter().any(|t| t == "Link copied"), "{:?}", window.lock().unwrap().texts);
    assert!(!editor.iter().any(|t| t == "Link copied"));
    assert!(u.app.ui.toast.is_none(), "the editor's window has no toast to show");
    // It stays its time there, then goes, as the editor's toasts do.
    u.frames((crate::clock::TOAST_SECS * 60.0) as usize - 10, Vec::new);
    assert!(window.lock().unwrap().texts.iter().any(|t| t == "Link copied"));
    u.frames(12, Vec::new);
    assert!(!window.lock().unwrap().texts.iter().any(|t| t == "Link copied"));
    assert!(window.lock().unwrap().passes > passes);
    // The link presents from the pane's frame (B), not from the selected layer's (A).
    assert_eq!(u.run("proto.present", json!({"link": link}))["start"], json!(b));
    u.key(pos2(700.0, 500.0), Key::Escape);
    assert_eq!(u.run("proto.present", json!({}))["start"], json!(a));
}
