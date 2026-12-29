//! A presentation in an OS window of its own beside the editor: `proto.present {window: true}`
//! or the presenter's Options ▸ Open in new window opens it, it follows edits made in the editor
//! and the presentation options, plays its prototype with the window's own input (clicks, keys,
//! controllers), changes and comments on its own file whichever file is in front, closing it ends
//! it, a presentation whose file closed stays in its tab, and a one-window build presents in a tab
//! instead.
//!
//! The headless context draws no other windows by itself: [`Second`] stands in for the platform's
//! renderer, so the presentation's window draws with input of its own, as on the desktop.

use std::sync::atomic::{AtomicU32, Ordering};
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
    /// Another window has the focus (the system's controllers go to the focused one).
    unfocused: bool,
    shapes: Vec<ClippedShape>,
    /// The screen-reader tree it published last, while one runs.
    tree: Option<egui::accesskit::TreeUpdate>,
}

#[derive(Clone, Default)]
pub(crate) struct Second(Arc<Mutex<Pending>>);

impl Second {
    /// Draws other windows the way the desktop app does: each immediate viewport runs a pass of
    /// its own with its own input.
    pub(crate) fn install(u: &Ui) -> Self {
        u.ctx.set_embed_viewports(false);
        let second = Second::default();
        let state = second.clone();
        egui::Context::set_immediate_viewport_renderer(move |ctx, viewport| {
            let (events, close, focused) = {
                let mut s = state.0.lock().unwrap();
                (std::mem::take(&mut s.events), std::mem::take(&mut s.close), !s.unfocused)
            };
            let id = viewport.ids.this;
            let mut input = RawInput { viewport_id: id, screen_rect: Some(SIZE), events, focused, ..Default::default() };
            let events = if close { vec![ViewportEvent::Close] } else { vec![] };
            input.viewports.insert(id, ViewportInfo { events, focused: Some(focused), ..Default::default() });
            let mut draw = viewport.viewport_ui_cb;
            let mut out = ctx.run_ui(input, |ui| draw(ui));
            out.textures_delta.clear();
            let mut s = state.0.lock().unwrap();
            s.shapes = out.shapes;
            s.tree = out.platform_output.accesskit_update;
        });
        second
    }

    /// Runs a frame of the app (and so of the second window) with `events` in the second window.
    pub(crate) fn frame(&self, u: &mut Ui, events: Vec<Event>) {
        self.0.lock().unwrap().events = events;
        u.frame(vec![]);
    }

    /// The screen-reader tree the second window published in its last frame, while one runs.
    pub(crate) fn tree(&self) -> egui::accesskit::TreeUpdate {
        self.0.lock().unwrap().tree.take().expect("the window's own AccessKit update")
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
        let at = self.painted(label).unwrap_or_else(|| panic!("no {label:?} painted"));
        self.click(u, at);
    }

    /// Where the second window last painted the text `label`.
    fn painted(&self, label: &str) -> Option<Pos2> {
        find_painted(&self.0.lock().unwrap().shapes, label)
    }

    fn type_text(&self, u: &mut Ui, text: &str) {
        self.frame(u, vec![Event::Text(text.into())]);
    }

    fn focus(&self, on: bool) {
        self.0.lock().unwrap().unfocused = !on;
    }

    /// The system asks the window to close.
    fn close(&self, u: &mut Ui) {
        self.0.lock().unwrap().close = true;
        u.frames(2, Vec::new);
    }
}

/// The middle of the text `label` in `shapes`, topmost first.
fn find_painted(shapes: &[ClippedShape], label: &str) -> Option<Pos2> {
    fn find(shape: &Shape, label: &str) -> Option<Pos2> {
        match shape {
            // Menu items pad their text where a check mark would go.
            Shape::Text(t) if t.galley.text().trim() == label => Some(t.galley.rect.translate(t.pos.to_vec2()).center()),
            Shape::Vec(v) => v.iter().find_map(|s| find(s, label)),
            _ => None,
        }
    }
    shapes.iter().rev().find_map(|c| find(&c.shape, label))
}

/// The middle of the text `label` painted on screen.
fn painted(u: &mut Ui, label: &str) -> Pos2 {
    painted_maybe(u, label).unwrap_or_else(|| panic!("no {label:?} painted"))
}

fn painted_maybe(u: &mut Ui, label: &str) -> Option<Pos2> {
    let out = u.frame_output(vec![]);
    find_painted(&out.shapes, label)
}

/// Controllers as the system reports them: the buttons held (bit i: standard index i).
struct Pads(Arc<AtomicU32>);

impl crate::Services for Pads {
    fn gamepad_held(&mut self) -> u32 {
        self.0.load(Ordering::Relaxed)
    }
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

/// With a screen reader running the presentation still opens in a window of its own, which
/// publishes its own screen-reader tree: its frame buttons are named there.
#[test]
fn with_a_screen_reader_running_the_window_publishes_its_own_tree() {
    let (mut u, a, ..) = setup();
    let second = Second::install(&u);
    u.ctx.enable_accesskit();
    u.run("proto.present", json!({"window": true}));
    second.frame(&mut u, vec![]);
    assert_eq!(window(&u)["current"], json!(a), "the presentation is in its window");
    assert!(!presenting(&u), "not in a tab");
    let tree = second.tree();
    for name in ["Previous frame", "Next frame"] {
        assert!(tree.nodes.iter().any(|(_, n)| n.role() == egui::accesskit::Role::Button && n.label() == Some(name)), "{name} is named");
    }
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

/// A device change its file refuses (an earlier version is on the canvas) says why in the window,
/// which may cover the editor, in the UI language; the notifications keep the engine's English.
#[test]
fn a_refused_device_change_says_why_in_the_window() {
    let (mut u, a, ..) = setup();
    u.run("file.saveVersion", json!({"name": "Before"}));
    u.run("version.preview", json!({"index": 0}));
    let second = Second::install(&u);
    u.run("proto.present", json!({"window": true, "start": a}));
    second.frame(&mut u, vec![]);
    let err = u.app.session.execute("proto.settings", &json!({"device": "iPhone 17", "responsive": true})).unwrap_err();
    let shown = crate::i18n::engine_error(&err);
    second.click_label(&mut u, "iPhone 16");
    second.click_label(&mut u, "iPhone 17  402×874");
    second.frame(&mut u, vec![]);
    assert!(second.painted(&shown).is_some(), "the window says why: {shown:?}");
    assert!(u.app.ui.toast.is_none(), "the editor's window has no toast to show");
    assert!(painted_maybe(&mut u, &shown).is_none());
    assert_eq!(u.app.inspect()["notices"]["items"][0]["text"], json!(err.to_string()));
}

#[test]
fn cross_page_playback_keeps_its_settings_page_when_the_start_moves() {
    let (mut u, second, a, b, _) = in_window();
    let owner = u.app.session.page().unwrap();
    let device = window(&u)["device"].clone();
    let other = id(&u.run("page.add", json!({"name": "Screens"})));
    u.run("object.moveToPage", json!({"ids": [b], "page": other}));
    let archive = id(&u.run("page.add", json!({"name": "Archive"})));
    u.run("proto.interaction.add", json!({"id": a, "trigger": {"type": "keyPress", "key": "K"}, "dest": b}));
    second.key(&mut u, Key::K);
    u.run("object.moveToPage", json!({"ids": [a], "page": archive}));
    assert_eq!(window(&u)["current"], json!(b));
    assert_eq!(window(&u)["device"], device);
    second.click_label(&mut u, "iPhone 16");
    second.click_label(&mut u, "iPhone 17  402×874");
    let doc = u.app.session.doc().unwrap();
    assert_eq!(crate::present::page_settings(doc, owner).device().unwrap().name, "iPhone 17");
    assert!(crate::present::page_settings(doc, archive).device().is_none());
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
    // The change is the presented page's, not the editor's: the file's undo takes it back.
    u.run("edit.undo", json!({"scope": "file"}));
    assert_eq!(settings(&u, presented), picked, "undo takes back the last change on the presented page");
    assert_eq!(editor(&u), (other, vec![layer]), "and leaves the editor where it was");
    assert_eq!(window(&u)["current"], json!(a));
}

#[test]
fn controller_buttons_play_in_the_focused_window_and_leave_the_editor_alone() {
    let (mut u, a, b, card) = setup();
    let instant = json!({"type": "instant"});
    let to_b = json!({"type": "navigate", "dest": b});
    u.run("proto.interaction.add", json!({"id": a, "trigger": {"type": "keyPress", "key": "Gamepad A"}, "action": to_b, "transition": instant}));
    u.run(
        "proto.interaction.add",
        json!({"id": b, "trigger": {"type": "keyPress", "key": "Gamepad B"}, "action": {"type": "back"}, "transition": instant}),
    );
    let held = Arc::new(AtomicU32::new(0));
    u.app.services = Box::new(Pads(held.clone()));
    let second = Second::install(&u);
    u.run("proto.present", json!({"window": true, "start": a}));
    second.frame(&mut u, vec![]);
    assert_eq!(window(&u)["gamepad"], json!(true));
    let editor = |u: &Ui| {
        let ds = u.app.session.ds().unwrap();
        (ds.selection.clone(), ds.revision, ds.doc.world_bounds(card))
    };
    let before = editor(&u);
    let press = |u: &mut Ui, bits: u32| {
        held.store(bits, Ordering::Relaxed);
        for _ in 0..3 {
            second.frame(u, vec![]);
        }
        held.store(0, Ordering::Relaxed);
        second.frame(u, vec![]);
    };
    // While another window has the focus, the controller is that window's.
    second.focus(false);
    press(&mut u, 0b01);
    assert_eq!(window(&u)["current"], json!(a), "a window without the focus takes no buttons");
    second.focus(true);
    press(&mut u, 0b01);
    assert_eq!(window(&u)["current"], json!(b), "the focused window plays Gamepad A");
    // The control channel's buttons reach it too.
    let ctx = u.ctx.clone();
    crate::control::handle(&mut u.app, &ctx, "ui.input", &json!({"events": [{"gamepad": "B"}]})).unwrap();
    second.frame(&mut u, vec![]);
    second.frame(&mut u, vec![]);
    assert_eq!(window(&u)["current"], json!(a), "Gamepad B from the control channel");
    assert_eq!(editor(&u), before, "the editor's selection and file are as they were");
    assert!(!presenting(&u));
}

#[test]
fn the_window_comments_on_its_own_file_apart_from_the_editor() {
    let (mut u, second, ..) = in_window();
    u.run("file.new", json!({}));
    let front = u.app.session.ds().unwrap().uid;
    assert!(second.painted("Comments").is_some(), "the window's bar has the comment mode");
    second.key(&mut u, Key::C);
    assert_eq!(window(&u)["comments"], json!(true), "C turns it on in the window");
    // The presented frame sits in the middle of the room the comments sidebar leaves.
    second.click(&mut u, pos2((SIZE.width() - crate::present::COMMENTS_W) / 2.0, SIZE.center().y));
    let draft = |u: &Ui| u.app.ui.present_window.as_ref().unwrap().comments.draft.is_some();
    assert!(draft(&u), "a click on the presented frame starts a comment in the window");
    assert!(u.app.ui.comments.draft.is_none(), "and not in the editor");
    second.type_text(&mut u, "Looks good");
    second.key(&mut u, Key::Enter);
    let comments = |u: &Ui, k: usize| u.app.session.docs[k].doc.comments.len();
    assert_eq!((comments(&u, 0), comments(&u, 1)), (1, 0), "posted on the presented file only");
    assert_eq!(u.app.session.ds().unwrap().uid, front, "the editor keeps the file in front");
    assert!(u.app.ui.comments.open.is_none(), "the editor opened no thread");
    // Escape closes what is open, then leaves the comment mode; the presentation goes on.
    for _ in 0..3 {
        if window(&u)["comments"] == json!(false) {
            break;
        }
        second.key(&mut u, Key::Escape);
    }
    assert_eq!(window(&u)["comments"], json!(false));
    assert!(!window(&u).is_null());
}

#[test]
fn a_tab_whose_file_closed_offers_no_window() {
    let (mut u, a, ..) = setup();
    u.ctx.set_embed_viewports(false);
    u.run("proto.present", json!({"start": a}));
    u.app.session.execute("file.close", &json!({"index": 0, "force": true})).unwrap();
    u.app.handle_ui_requests();
    u.frames(2, Vec::new);
    assert!(presenting(&u), "the presentation plays on without its file");
    let options = painted(&mut u, "Options");
    click(&mut u, options);
    assert!(painted_maybe(&mut u, "Hide UI").is_some(), "the Options menu is open");
    assert!(painted_maybe(&mut u, "Open in new window").is_none(), "a window could not follow a closed file");
    assert!(window(&u).is_null());
    assert!(presenting(&u));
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
