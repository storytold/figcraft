//! Cmd/Ctrl+L in the presenter copies a link to the prototype from the frame on screen (#2508).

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
