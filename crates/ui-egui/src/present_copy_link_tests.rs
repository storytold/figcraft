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
fn cmd_l_in_the_popped_out_preview_copies_the_link_and_says_so_in_that_window() {
    let (mut u, a, b, _) = setup();
    u.ctx.set_embed_viewports(false);
    let copied = std::sync::Arc::new(std::sync::Mutex::new(None));
    u.app.services = Box::new(Clipboard(copied.clone()));
    u.run("proto.preview", json!({"start": b, "window": true}));
    assert_eq!(u.app.inspect()["previewWindow"], json!(true));
    assert_eq!(u.preview()["current"], json!(b));
    cmd_l(&mut u, pos2(700.0, 500.0));
    let link = copied.lock().unwrap().clone().expect("a link on the clipboard");
    assert_eq!(link, figcraft_engine::cmd::proto::present_link(b));
    // The toast shows in the preview's own window, not in the editor's.
    let toast = |u: &crate::present_tests::Ui| u.app.ui.preview.as_ref().and_then(|p| p.toast.as_ref()).map(|t| t.0.clone());
    assert_eq!(toast(&u).as_deref(), Some("Link copied"));
    assert!(u.app.ui.toast.is_none(), "the editor's window shows no toast");
    // It goes after the toast's time, as the editor's do.
    u.frames((crate::clock::TOAST_SECS * 60.0) as usize + 2, Vec::new);
    assert_eq!(toast(&u), None);
    // The link presents from the pane's frame (B), not from the selected layer's (A).
    assert_eq!(u.run("proto.present", json!({"link": link}))["start"], json!(b));
    u.key(pos2(700.0, 500.0), Key::Escape);
    assert_eq!(u.run("proto.present", json!({}))["start"], json!(a));
}
