//! The tab bar's notifications (#2946), drawn headless: the bell names its unread count and opens
//! the list, a message's Copy puts its text on the clipboard (never from an injected click),
//! closing marks them read and Clear all empties the list; the control channel does the same.

use std::sync::{Arc, Mutex};

use egui::Key;
use egui::Pos2;
use egui::accesskit::HasPopup;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::plugins_browse_tests::{centre, click, named};

/// Services whose system clipboard is a string.
struct Clipboard(Arc<Mutex<Option<String>>>);

impl crate::Services for Clipboard {
    fn clipboard_set_text(&mut self, s: &str) {
        *self.0.lock().unwrap() = Some(s.to_owned());
    }
}

fn at(u: &mut Ui, label: &str) -> Pos2 {
    centre(named(u, label).first().unwrap_or_else(|| panic!("{label} shows")))
}

/// The nodes labelled `label` in reading order: depth first from the root, each parent's children in their order.
/// (The update's node list is in no order: egui collects it from a hash map keyed by widget id.)
fn read_in_order(u: &mut Ui, label: &str) -> Vec<egui::accesskit::Node> {
    let update = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    let nodes: std::collections::HashMap<_, _> = update.nodes.into_iter().collect();
    let (mut found, mut next) = (Vec::new(), vec![update.tree.expect("the tree").root]);
    while let Some(id) = next.pop() {
        let Some(node) = nodes.get(&id) else { continue };
        if node.label() == Some(label) {
            found.push(node.clone());
        }
        next.extend(node.children().iter().rev().copied());
    }
    found
}

fn press_key(u: &mut Ui, key: Key) {
    let e = |pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    u.frame(vec![e(true), e(false)]);
}

#[test]
fn the_bell_lists_missed_messages_copies_one_and_clears_them() {
    let mut u = Ui::new(Session::new());
    u.app.run("file.new", json!({}));
    u.ctx.enable_accesskit();
    u.app.toast("First thing");
    u.app.toast("Second thing");
    u.frame(vec![]);

    let expanded = |u: &mut Ui| named(u, "Notifications, 2 unread").first().map(|n| (n.has_popup(), n.is_expanded()));
    assert_eq!(expanded(&mut u), Some((Some(HasPopup::Menu), Some(false))), "the bell opens a popup, closed for now");
    let bell = at(&mut u, "Notifications, 2 unread");
    click(&mut u, bell);
    assert!(u.app.ui.notices.is_open());
    assert_eq!(expanded(&mut u), Some((Some(HasPopup::Menu), Some(true))), "and says when its list is open");

    let clipboard = Arc::new(Mutex::new(None));
    u.app.services = Box::new(Clipboard(clipboard.clone()));
    // The newest message is the top row: its Copy is the first a screen reader reaches.
    let copies: Vec<Pos2> = read_in_order(&mut u, "Copy").iter().map(centre).collect();
    let [copy, older] = copies[..] else { panic!("a Copy link for each message, in reading order: {copies:?}") };
    assert!(copy.y < older.y, "the Copy read first is the top one: {copy:?}, then {older:?}");
    u.app.control_synthetic = true;
    click(&mut u, copy);
    assert_eq!(*clipboard.lock().unwrap(), None, "an injected click leaves the system clipboard alone");
    u.app.control_synthetic = false;
    click(&mut u, copy);
    assert_eq!(clipboard.lock().unwrap().as_deref(), Some("Second thing"), "the newest message's Copy copies its text");
    click(&mut u, older);
    assert_eq!(clipboard.lock().unwrap().as_deref(), Some("First thing"), "and the older one's Copy copies its own");

    // The bell again closes the list, and what it showed is read.
    click(&mut u, bell);
    assert!(!u.app.ui.notices.is_open());
    assert_eq!(u.app.ui.notices.unread(), 0);
    assert!(!named(&mut u, "Notifications").is_empty(), "with nothing unread the bell is named plainly");

    click(&mut u, bell);
    let clear = at(&mut u, "Clear all");
    click(&mut u, clear);
    assert_eq!(u.app.ui.notices.inspect()["items"], json!([]));
}

#[test]
fn the_keyboard_moves_into_the_list_and_back_to_the_bell() {
    let mut u = Ui::new(Session::new());
    u.app.run("file.new", json!({}));
    u.app.toast("Saved");
    u.frame(vec![]);
    u.app.ui.nav.keyboard = true;
    u.ctx.memory_mut(|m| m.request_focus(crate::notices::bell_id()));
    u.frame(vec![]);
    press_key(&mut u, Key::Enter);
    u.frame(vec![]);
    u.frame(vec![]);
    assert!(u.app.ui.notices.is_open());
    let focused = u.ctx.memory(|m| m.focused());
    assert!(focused.is_some_and(|f| f != crate::notices::bell_id()), "opening the list moves the keyboard into it");
    press_key(&mut u, Key::Escape);
    u.frame(vec![]);
    u.frame(vec![]);
    assert!(!u.app.ui.notices.is_open());
    assert_eq!(u.ctx.memory(|m| m.focused()), Some(crate::notices::bell_id()), "closing it returns the keyboard to the bell");
}

#[test]
fn the_control_channel_opens_closes_and_clears_the_list() {
    let mut u = Ui::new(Session::new());
    u.app.toast("Saved");
    let ctx = u.ctx.clone();
    let set = |u: &mut Ui, v| crate::control::handle(&mut u.app, &ctx, "ui.set", &json!({"notices": v}));
    let open = set(&mut u, json!(true)).unwrap();
    assert_eq!(open["notices"]["open"], json!(true));
    assert_eq!(open["notices"]["items"][0]["text"], json!("Saved"));
    let closed = set(&mut u, json!(false)).unwrap();
    assert_eq!(closed["notices"]["unread"], json!(0), "closing marks them read");
    u.app.toast("Exported");
    assert_eq!(set(&mut u, json!(false)).unwrap()["notices"]["unread"], json!(0), "closing a closed list marks them read too");
    assert!(set(&mut u, json!(3)).is_err(), "anything else is refused");
    let cleared = set(&mut u, json!("clear")).unwrap();
    assert_eq!(cleared["notices"]["items"], json!([]));
}
