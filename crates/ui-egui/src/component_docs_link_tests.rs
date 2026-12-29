//! A component's documentation link opens through the platform's opener (which isolates the new
//! tab in the browser build), and only when it passes the check that setting one does: a link
//! from a shared file or library that isn't an http(s) link the browser can open asks for nothing.
//! Driven headless through the panels: the Design panel's field sets a link and refuses a non-web
//! one, and a set's link opens from an instance of its variant, from Dev Mode and from the Assets
//! panel's menu.

use std::sync::{Arc, Mutex};

use egui::{Event, Key, Modifiers, PointerButton};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::component_panel::open_docs;
use crate::component_swap_default_tests::{centre, click, tree};
use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, has_text, texts};
use crate::{FigApp, Services};

const URL: &str = "https://design.example.com/button";
const VIEW: &str = "View documentation";

/// Records every URL the app asks the platform to open.
#[derive(Default, Clone)]
struct Opened(Arc<Mutex<Vec<String>>>);

impl Services for Opened {
    fn open_url(&mut self, url: &str) {
        self.0.lock().unwrap().push(url.to_string());
    }
}

#[test]
fn a_documentation_link_opens_through_the_platform_and_only_a_web_link() {
    let opened = Opened::default();
    let mut app = FigApp::new(Session::new(), Box::new(opened.clone()));
    for refused in ["javascript:alert(1)", "mailto:design@example.com", "file:///C:/x", "https://exa|mple.com", "https://", ""] {
        open_docs(&mut app, refused);
    }
    assert!(opened.0.lock().unwrap().is_empty(), "{:?}", opened.0.lock().unwrap());
    open_docs(&mut app, " https://design.example.com/button#usage ");
    assert_eq!(*opened.0.lock().unwrap(), ["https://design.example.com/button#usage"]);
}

fn idv(v: Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// A "Button" set of two variants and an instance of the second, with `url` on the set; the app
/// runs headless, its links going to the returned recorder.
fn button_set(url: &str) -> (Ui, Opened, NodeId, NodeId) {
    let mut s = Session::new();
    let mut v = Vec::new();
    for (i, name) in ["State=Default", "State=Hover"].into_iter().enumerate() {
        let f = idv(s.execute("frame.create", &json!({"x": 100 * i, "y": 0, "width": 80, "height": 40, "name": name})).unwrap());
        v.push(idv(s.execute("component.create", &json!({"ids": [f]})).unwrap()));
    }
    let set = idv(s.execute("component.combineVariants", &json!({"ids": v})).unwrap());
    s.execute("node.set", &json!({"id": set, "props": {"name": "Button", "docsUrl": url}})).unwrap();
    let inst = idv(s.execute("instance.create", &json!({"component": v[1], "x": 0, "y": 300})).unwrap());
    let mut u = Ui::new(s);
    let opened = Opened::default();
    u.app.services = Box::new(opened.clone());
    (u, opened, set, inst)
}

fn select(u: &mut Ui, ids: &[NodeId]) {
    u.app.session.execute("select.set", &json!({ "ids": ids })).unwrap();
    u.frame(vec![]);
}

/// Clicks the "View documentation" link or menu item drawn now (a menu indents its label).
fn click_view(u: &mut Ui) {
    let at = texts(&flat(&u.frame_output(vec![]).shapes))
        .into_iter()
        .find(|(t, ..)| t.trim() == VIEW)
        .map(|(_, p, size)| p + size / 2.0)
        .unwrap_or_else(|| panic!("no {VIEW:?} drawn"));
    click(u, at);
    u.frame(vec![]);
}

fn docs_url(u: &Ui, id: NodeId) -> String {
    u.app.session.doc().unwrap().node(id).unwrap().docs_url().to_string()
}

/// Types `text` into the Documentation link field of the selected component and presses Enter.
fn type_link(u: &mut Ui, text: &str) {
    u.ctx.enable_accesskit();
    let field = tree(u)
        .into_iter()
        .find(|n| n.label() == Some("Documentation link") && n.role() == egui::accesskit::Role::TextInput && n.bounds().is_some())
        .expect("the Documentation link field");
    click(u, centre(&field));
    u.frame(vec![Event::Text(text.into())]);
    let key = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    u.frame(vec![key(true), key(false)]);
    u.frame(vec![]);
}

#[test]
fn the_design_panel_sets_a_link_refuses_a_non_web_one_and_opens_it() {
    let (mut u, opened, set, _) = button_set("");
    select(&mut u, &[set]);
    assert!(!has_text(&flat(&u.frame_output(vec![]).shapes), VIEW), "no link to open before one is set");
    type_link(&mut u, "ftp://design.example.com/button");
    assert_eq!(docs_url(&u, set), "", "a non-web link is refused");
    assert!(u.app.ui.last_error.is_some(), "and the refusal is reported");
    type_link(&mut u, URL);
    assert_eq!(docs_url(&u, set), URL);
    click_view(&mut u);
    assert_eq!(*opened.0.lock().unwrap(), [URL]);
}

/// The set's link shows on an instance of its variant in the Design panel and Dev Mode, and in the
/// Assets panel's menu for the set, and opens from each.
#[test]
fn a_sets_link_opens_from_an_instance_dev_mode_and_the_assets_panel() {
    let (mut u, opened, _, inst) = button_set(URL);
    select(&mut u, &[inst]);
    click_view(&mut u);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    u.frame(vec![]);
    assert!(has_text(&flat(&u.frame_output(vec![]).shapes), "Component documentation"));
    click_view(&mut u);
    assert_eq!(opened.0.lock().unwrap().len(), 2, "{:?}", opened.0.lock().unwrap());

    // Nothing selected, so the only link drawn is the one in the tile's menu.
    select(&mut u, &[]);
    u.app.ui.left_tab = crate::LeftTab::Assets;
    u.frame(vec![]);
    // The tile's name, not the set's label on the canvas.
    let tile = texts(&flat(&u.frame_output(vec![]).shapes))
        .into_iter()
        .find(|(t, p, _)| t == "Button" && p.x < 320.0)
        .map(|(_, p, size)| p + size / 2.0)
        .expect("the Button tile");
    // The thumbnail, above the name.
    let tile = tile - egui::vec2(0.0, 30.0);
    for pressed in [true, false] {
        u.frame(vec![
            Event::PointerMoved(tile),
            Event::PointerButton { pos: tile, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE },
        ]);
    }
    click_view(&mut u);
    assert_eq!(*opened.0.lock().unwrap(), [URL, URL, URL]);
}
