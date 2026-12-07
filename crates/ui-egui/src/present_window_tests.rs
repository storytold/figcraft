//! A presentation in an OS window of its own beside the editor: `proto.present {window: true}`
//! or the presenter's Options ▸ Open in new window opens it, it follows edits made in the editor
//! and the presentation options, plays its prototype with the window's own input, changes its own
//! file's device whichever file is in front, closing it ends it, and a one-window build presents
//! in a tab instead.
//!
//! The headless context draws no other windows by itself: [`Second`] stands in for the platform's
//! renderer, so the presentation's window draws with input of its own, as on the desktop.

use std::sync::{Arc, Mutex};

use egui::epaint::ClippedShape;
use egui::{Event, Key, Pos2, RawInput, Rect, Shape, ViewportEvent, ViewportInfo, pos2};
use figcraft_doc::proto::PrototypeSettings;
use serde_json::{Value, json};

use crate::present_tab_tests::{click, presenting};
use crate::present_tests::{Ui, id, setup};

fn window(u: &Ui) -> Value {
    u.app.inspect()["presentWindow"].clone()
}

/// The size of the presentation's window in these tests.
const SIZE: Rect = Rect { min: Pos2::ZERO, max: pos2(800.0, 600.0) };

/// The second window: what it gets at its next frame (input events, and whether the system asks
/// it to close: its close button, Alt+F4) and what it painted last.
#[derive(Default)]
struct Pending {
    events: Vec<Event>,
    close: bool,
    shapes: Vec<ClippedShape>,
}

#[derive(Clone, Default)]
struct Second(Arc<Mutex<Pending>>);

impl Second {
    /// Draws other windows the way the desktop app does: each immediate viewport runs a pass of
    /// its own with its own input.
    fn install(u: &Ui) -> Self {
        u.ctx.set_embed_viewports(false);
        let second = Second::default();
        let state = second.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| {
            let (events, close) = {
                let mut s = state.0.lock().unwrap();
                (std::mem::take(&mut s.events), std::mem::take(&mut s.close))
            };
            let id = viewport.ids.this;
            let mut input = RawInput { viewport_id: id, screen_rect: Some(SIZE), events, ..Default::default() };
            let events = if close { vec![ViewportEvent::Close] } else { vec![] };
            input.viewports.insert(id, ViewportInfo { events, focused: Some(true), ..Default::default() });
            let mut draw = viewport.viewport_ui_cb;
            let mut out = ctx.run_ui(input, |ui| draw(ui));
            out.textures_delta.clear();
            state.0.lock().unwrap().shapes = out.shapes;
        });
        second
    }

    /// Runs a frame of the app (and so of the second window) with `events` in the second window.
    fn frame(&self, u: &mut Ui, events: Vec<Event>) {
        self.0.lock().unwrap().events = events;
        u.frame(vec![]);
    }

    fn key(&self, u: &mut Ui, key: Key) {
        let k = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() };
        self.frame(u, vec![k(true), k(false)]);
    }

    fn click(&self, u: &mut Ui, at: Pos2) {
        let button = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        self.frame(u, vec![Event::PointerMoved(at), button(true)]);
        self.frame(u, vec![button(false)]);
        self.frame(u, vec![]);
    }

    /// Clicks the text `label` painted in the second window.
    fn click_label(&self, u: &mut Ui, label: &str) {
        self.frame(u, vec![]);
        let at = find_painted(&self.0.lock().unwrap().shapes, label);
        self.click(u, at);
    }

    /// The system asks the window to close.
    fn close(&self, u: &mut Ui) {
        self.0.lock().unwrap().close = true;
        u.frames(2, Vec::new);
    }
}

/// The middle of the text `label` in `shapes`, topmost first.
fn find_painted(shapes: &[ClippedShape], label: &str) -> Pos2 {
    fn find(shape: &Shape, label: &str) -> Option<Pos2> {
        match shape {
            // Menu items pad their text where a check mark would go.
            Shape::Text(t) if t.galley.text().trim() == label => Some(t.galley.rect.translate(t.pos.to_vec2()).center()),
            Shape::Vec(v) => v.iter().find_map(|s| find(s, label)),
            _ => None,
        }
    }
    shapes.iter().rev().find_map(|c| find(&c.shape, label)).unwrap_or_else(|| panic!("no {label:?} painted"))
}

/// The middle of the text `label` painted on screen (found without the AccessKit tree, which
/// counts as a screen reader running and keeps the presentation in the main window).
fn painted(u: &mut Ui, label: &str) -> Pos2 {
    let out = u.frame_output(vec![]);
    find_painted(&out.shapes, label)
}

/// The prototype settings of open file `k`'s page on screen.
fn settings_of(u: &Ui, k: usize) -> PrototypeSettings {
    let ds = &u.app.session.docs[k];
    crate::present::page_settings(&ds.doc, ds.page)
}

/// Presents the fixture in a window drawn by [`Second`].
fn in_window() -> (Ui, Second, figcraft_doc::NodeId, figcraft_doc::NodeId, figcraft_doc::NodeId) {
    let (mut u, a, b, card) = setup();
    let second = Second::install(&u);
    u.run("proto.present", json!({"window": true}));
    second.frame(&mut u, vec![]);
    (u, second, a, b, card)
}

#[test]
fn the_prototype_plays_in_its_own_window_while_the_editor_stays_usable() {
    let (mut u, second, a, b, card) = in_window();
    assert_eq!(window(&u)["current"], json!(a), "the selected layer's frame plays in the window");
    assert!(!presenting(&u), "the main window keeps the editor");
    assert_eq!(u.app.inspect()["presentTabs"], json!([]));
    // The editor still edits, and the window shows the edits.
    u.run("node.set", json!({"id": a, "props": {"name": "Home"}}));
    assert_eq!(window(&u)["name"], "Home");
    let before = u.app.session.doc().unwrap().world_bounds(card).unwrap();
    u.run("node.set", json!({"id": card, "props": {"x": before.x0 + 10.0}}));
    assert!(u.app.session.doc().unwrap().world_bounds(card).unwrap().x0 > before.x0, "the editor moved the layer");
    u.run("select.set", json!({"ids": [b]}));
    assert_eq!(window(&u)["current"], json!(a), "selecting in the editor leaves the presentation where it is");
    // The window's Close button ends the presentation.
    second.click_label(&mut u, "Close");
    assert!(window(&u).is_null());
    assert!(!presenting(&u));
}

#[test]
fn escape_or_the_system_closing_the_window_ends_the_presentation() {
    let (mut u, second, ..) = in_window();
    second.key(&mut u, Key::Escape);
    assert!(window(&u).is_null(), "Escape in the window");
    u.run("proto.present", json!({"window": true}));
    second.frame(&mut u, vec![]);
    assert!(!window(&u).is_null());
    second.close(&mut u);
    assert!(window(&u).is_null(), "the window's own close button or Alt+F4");
    assert!(!presenting(&u));
}

#[test]
fn the_window_takes_the_prototypes_clicks_and_keys() {
    let (mut u, a, b, _) = setup();
    let second = Second::install(&u);
    let hot = id(&u.run("node.create", json!({"type": "rectangle", "parent": a, "x": 0, "y": 0, "width": 393, "height": 80})));
    u.run("proto.interaction.add", json!({"id": hot, "dest": b}));
    let to_a = json!({"type": "navigate", "dest": a});
    u.run("proto.interaction.add", json!({"id": b, "trigger": {"type": "keyPress", "key": "K"}, "action": to_a}));
    u.run("proto.present", json!({"window": true, "start": a}));
    second.frame(&mut u, vec![]);
    let spot = window(&u)["hotspots"][0]["rect"].clone();
    let r: Vec<f32> = spot.as_array().expect("a hotspot in the window").iter().map(|v| v.as_f64().unwrap() as f32).collect();
    second.click(&mut u, pos2((r[0] + r[2]) / 2.0, (r[1] + r[3]) / 2.0));
    for _ in 0..60 {
        second.frame(&mut u, vec![]);
    }
    assert_eq!(window(&u)["current"], json!(b), "a click in the window plays the prototype");
    second.key(&mut u, Key::K);
    for _ in 0..60 {
        second.frame(&mut u, vec![]);
    }
    assert_eq!(window(&u)["current"], json!(a), "so does a key pressed in it");
    assert!(!presenting(&u), "the editor stays in the main window");
}

#[test]
fn presentation_options_reach_the_window() {
    let (mut u, second, ..) = in_window();
    u.run("proto.presentOptions", json!({"scale": "actual", "hotspotHints": false, "deviceFrame": false}));
    for _ in 0..3 {
        second.frame(&mut u, vec![]);
    }
    let w = window(&u);
    assert_eq!((w["scale"].clone(), w["hotspotHints"].clone(), w["deviceFrame"].clone()), (json!("actual"), json!(false), json!(false)));
    let kept = &u.app.inspect()["presentOptions"];
    assert_eq!((kept["scale"].clone(), kept["hotspotHints"].clone()), (json!("actual"), json!(false)), "the window keeps them, not its old ones");
}

#[test]
fn the_window_changes_its_own_files_device_while_another_file_is_in_front() {
    let (mut u, second, ..) = in_window();
    u.run("file.new", json!({}));
    let front = u.app.session.ds().unwrap().uid;
    let front_before = settings_of(&u, 1);
    second.click_label(&mut u, "iPhone 16");
    second.click_label(&mut u, "iPhone 17  402×874");
    assert_eq!(window(&u)["device"], "iPhone 17", "the presented page shows the device");
    assert_eq!(settings_of(&u, 0).device().map(|d| d.name), Some("iPhone 17"), "saved in the presented file");
    let picked = settings_of(&u, 0);
    second.click_label(&mut u, "Options");
    second.click_label(&mut u, "Fixed size");
    assert_ne!(settings_of(&u, 0), picked, "Fixed size changes the presented file");
    second.click_label(&mut u, "Options");
    second.click_label(&mut u, "Responsive");
    assert_eq!(settings_of(&u, 0), picked, "and Responsive changes it back");
    assert_eq!(u.app.session.ds().unwrap().uid, front, "the editor keeps the file in front");
    assert_eq!(settings_of(&u, 1), front_before, "and leaves its settings alone");
    assert!(!u.app.session.ds().unwrap().is_dirty());
    assert!(!presenting(&u));
}

#[test]
fn the_windows_settings_leave_the_editors_page_and_selection_on_another_page_alone() {
    let (mut u, second, a, ..) = in_window();
    let presented = u.app.session.ds().unwrap().page;
    let other = id(&u.run("page.add", json!({"name": "Second"})));
    u.run("page.select", json!({"id": other}));
    let layer = id(&u.run("node.create", json!({"type": "rectangle", "x": 0, "y": 0, "width": 50, "height": 50})));
    u.run("select.set", json!({"ids": [layer]}));
    let settings = |u: &Ui, page| crate::present::page_settings(&u.app.session.ds().unwrap().doc, page);
    let other_before = settings(&u, other);
    let editor = |u: &Ui| {
        let ds = u.app.session.ds().unwrap();
        (ds.page, ds.selection.clone())
    };
    second.click_label(&mut u, "iPhone 16");
    second.click_label(&mut u, "iPhone 17  402×874");
    assert_eq!(settings(&u, presented).device().map(|d| d.name), Some("iPhone 17"), "the presented page has it");
    let picked = settings(&u, presented);
    second.click_label(&mut u, "Options");
    second.click_label(&mut u, "Fixed size");
    assert_ne!(settings(&u, presented), picked);
    assert_eq!(editor(&u), (other, vec![layer]), "the editor stays on its page with its selection");
    assert_eq!(settings(&u, other), other_before, "the page on screen keeps its settings");
    u.run("edit.undo", json!({}));
    assert_eq!(settings(&u, presented), picked, "undo takes back the last change on the presented page");
    assert_eq!(editor(&u), (other, vec![layer]), "and leaves the editor where it was");
    assert_eq!(window(&u)["current"], json!(a));
}

#[test]
fn a_presentation_tab_moves_into_a_window_from_its_options() {
    let (mut u, _, b, _) = setup();
    u.ctx.set_embed_viewports(false);
    u.run("proto.present", json!({"start": b}));
    assert!(presenting(&u));
    let options = painted(&mut u, "Options");
    click(&mut u, options);
    let item = painted(&mut u, "Open in new window");
    click(&mut u, item);
    assert!(!presenting(&u), "the tab closed back to the editor");
    assert_eq!(u.app.inspect()["presentTabs"], json!([]));
    assert_eq!(window(&u)["current"], json!(b), "the same prototype plays on in the window");
}

#[test]
fn closing_its_file_ends_the_presentation_in_a_window() {
    let (mut u, ..) = setup();
    u.ctx.set_embed_viewports(false);
    u.run("proto.present", json!({"window": true}));
    assert!(!window(&u).is_null());
    u.app.session.execute("file.new", &json!({})).unwrap();
    u.app.handle_ui_requests();
    u.frame(vec![]);
    assert!(!window(&u).is_null(), "another file in front leaves it playing");
    u.app.session.execute("file.close", &json!({"index": 0, "force": true})).unwrap();
    u.app.handle_ui_requests();
    u.frame(vec![]);
    assert!(window(&u).is_null());
}

#[test]
fn a_one_window_build_presents_in_a_tab_and_says_so() {
    let (mut u, a, ..) = setup();
    u.run("proto.present", json!({"window": true}));
    assert!(window(&u).is_null());
    assert!(presenting(&u), "a presentation tab instead");
    assert_eq!(u.app.inspect()["presenter"]["current"], json!(a));
    assert!(u.app.ui.toast.as_ref().is_some_and(|t| !t.0.is_empty()), "a message says why");
}
