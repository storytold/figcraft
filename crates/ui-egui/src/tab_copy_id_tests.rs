//! A file tab's menu copies the file's link (`figcraft://file/<id>`), which an agent's call takes
//! as its `document`, so a user can paste it into a prompt to point the agent at that file and no
//! other (#2295). Shift+F10 opens the menu of the focused tab.

use std::sync::{Arc, Mutex};

use egui::accesskit::{Action, ActionRequest, Role, TreeId};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2};
use figcraft_engine::Session;
use serde_json::json;

use crate::present_tests::Ui;

/// The system clipboard, as a test sees it.
struct Clipboard(Arc<Mutex<Option<String>>>);

impl crate::Services for Clipboard {
    fn clipboard_set_text(&mut self, s: &str) {
        *self.0.lock().unwrap() = Some(s.to_string());
    }
}

fn click(u: &mut Ui, at: Pos2, button: PointerButton) {
    for pressed in [true, false] {
        u.frame(vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button, pressed, modifiers: Default::default() }]);
    }
}

/// The middle of the control labelled `label` on screen, if any.
fn find(u: &mut Ui, label: &str) -> Option<Pos2> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let update = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    update.nodes.into_iter().map(|(_, n)| n).find(|n| n.label().is_some_and(|l| l.trim() == label)).and_then(|n| {
        let b = n.bounds()?;
        Some(pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
    })
}

#[test]
fn a_file_tabs_copy_file_id_names_that_file_for_an_agent() {
    let mut u = Ui::new(Session::new());
    u.run("file.new", json!({"name": "Front"}));
    let copied = Arc::new(Mutex::new(None));
    u.app.services = Box::new(Clipboard(copied.clone()));
    let behind = u.app.session.docs[0].uid;
    // The first file's tab, behind the one in front; in a single window too (no Open in new window).
    click(&mut u, pos2(100.0, 20.0), PointerButton::Secondary);
    assert!(find(&mut u, "Open in new window").is_none(), "one window: the tab can't move out");
    let item = find(&mut u, "Copy file ID").expect("the tab's menu offers Copy file ID");
    click(&mut u, item, PointerButton::Primary);
    let id = copied.lock().unwrap().clone().expect("the id on the clipboard");
    assert_eq!(u.app.ui.toast.as_ref().map(|t| t.0.as_str()), Some("File ID copied"));
    assert_eq!(u.app.session.ds().unwrap().doc.name, "Front", "the tab in front stays in front");
    // Pasted back as it was copied, it names the file whose tab was clicked, not the one in front,
    // also when the other file was saved under the id's digits.
    u.app.session.docs[1].path = Some(behind.to_string());
    assert_eq!(u.app.session.document_uid(&json!(id)).unwrap(), behind);
    let listed = u.app.session.execute("doc.list", &json!({})).unwrap();
    assert_eq!(listed[0]["id"], json!(behind), "the id doc.list gives is the one in the link");
}

fn key(u: &mut Ui, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        u.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers }]);
    }
}

#[test]
fn the_keyboard_opens_a_focused_tabs_menu_and_copies_its_file_id() {
    let mut u = Ui::new(Session::new());
    u.run("file.new", json!({"name": "Front"}));
    let copied = Arc::new(Mutex::new(None));
    u.app.services = Box::new(Clipboard(copied.clone()));
    let behind = u.app.session.docs[0].uid;
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    let tree = u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update");
    let (tab, node) = tree
        .nodes
        .iter()
        .find(|(_, n)| n.role() == Role::Tab && n.bounds().is_some_and(|b| b.x0 < 100.0 && 100.0 < b.x1 && b.y0 < 20.0 && 20.0 < b.y1))
        .expect("the first file's tab");
    let below = node.bounds().unwrap().y1 as f32;
    u.frame(vec![Event::AccessKitActionRequest(ActionRequest { action: Action::Focus, target_tree: TreeId::ROOT, target_node: *tab, data: None })]);
    assert!(find(&mut u, "Copy file ID").is_none(), "closed until asked for");
    key(&mut u, Key::F10, Modifiers::SHIFT);
    let item = find(&mut u, "Copy file ID").expect("Shift+F10 on the tab opens its menu");
    assert!(item.y > below, "below the tab, not at the pointer");
    assert!(u.app.ui.context_menu.is_none(), "not the canvas menu");
    // The menu's first row has the keyboard (the tab group rows follow it): Enter picks it.
    assert_eq!(crate::a11y::focused_name(&u.ctx), "Copy file ID");
    key(&mut u, Key::Enter, Modifiers::NONE);
    u.frame(vec![]);
    let id = copied.lock().unwrap().clone().expect("the id on the clipboard");
    assert_eq!(u.app.session.document_uid(&json!(id)).unwrap(), behind);
    assert!(find(&mut u, "Copy file ID").is_none(), "the menu closed");
}

#[test]
fn file_copy_file_id_is_an_action_for_the_file_in_front() {
    let mut u = Ui::new(Session::new());
    u.run("file.new", json!({"name": "Front"}));
    let copied = Arc::new(Mutex::new(None));
    u.app.services = Box::new(Clipboard(copied.clone()));
    let front = u.app.session.ds().unwrap().uid;
    // In the File menu and so in the Actions palette, where the keyboard reaches it.
    assert!(crate::menus::available("file.copyId"));
    crate::menus::invoke(&mut u.app, "file.copyId");
    let id = copied.lock().unwrap().clone().expect("the link on the clipboard");
    assert_eq!(u.app.session.document_uid(&json!(id)).unwrap(), front);
    assert_eq!(u.app.ui.toast.as_ref().map(|t| t.0.as_str()), Some("File ID copied"));
}
