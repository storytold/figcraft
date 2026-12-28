//! Programmatic gestures never replace the user's system clipboard: keys and clicks injected
//! through the control channel (`ui.input`, `ui.menu.invoke`, …) may copy inside FigCraft but the
//! OS clipboard is the user's. The app's text, image and design clipboard setters drop writes
//! while the frame's input is synthetic.

use std::sync::{Arc, Mutex};

use egui::{Event, Pos2, RawInput, Rect, vec2};
use figcraft_doc::{NodeId, NodeKind};
use figcraft_engine::Session;
use serde_json::json;

use crate::control::ControlRequest;
use crate::{FigApp, Services};

#[derive(Default)]
struct Recorded {
    text: Vec<String>,
    svg_names: Vec<String>,
    /// Native design writes attempted: `(html, alt_text)`.
    designs: Vec<(String, String)>,
    supports_design: bool,
    /// Whether the test platform accepts native design HTML.
    accept_design: bool,
    /// The HTML flavour the system clipboard holds, when one was accepted.
    last_html: Option<String>,
    pngs: usize,
    /// What the system clipboard holds now (the last text written).
    last_text: Option<String>,
}

/// The system clipboard of the test machine.
struct Clipboard(Arc<Mutex<Recorded>>);

impl Services for Clipboard {
    /// Record a system-clipboard text write in the test clipboard service.
    fn clipboard_set_text(&mut self, s: &str) {
        let mut r = self.0.lock().unwrap();
        r.text.push(s.to_string());
        r.last_text = Some(s.to_string());
        r.last_html = None;
    }
    fn clipboard_set_svg(&mut self, svg: &str, name: &str) {
        self.0.lock().unwrap().svg_names.push(name.into());
        self.clipboard_set_text(svg);
    }
    fn clipboard_supports_design(&self) -> bool {
        self.0.lock().unwrap().supports_design
    }
    fn clipboard_set_design(&mut self, html: &str, alt_text: &str, svg: Option<(&str, &str)>) -> bool {
        let mut r = self.0.lock().unwrap();
        r.designs.push((html.to_string(), alt_text.to_string()));
        if r.accept_design {
            r.last_html = Some(html.to_string());
            r.last_text = Some(alt_text.to_string());
            if let Some((_, name)) = svg {
                r.svg_names.push(name.into());
            }
        }
        r.accept_design
    }
    /// Return the test system clipboard's last text.
    fn clipboard_get_text(&mut self) -> Option<String> {
        self.0.lock().unwrap().last_text.clone()
    }
    /// Return the test system clipboard's HTML flavour.
    fn clipboard_get_html(&mut self) -> Option<String> {
        self.0.lock().unwrap().last_html.clone()
    }
    /// Count a PNG clipboard write in the test clipboard service.
    fn clipboard_set_png(&mut self, _w: u32, _h: u32, _rgba: &[u8]) {
        self.0.lock().unwrap().pngs += 1;
    }
}

struct Win {
    ctx: egui::Context,
    app: FigApp,
    time: f64,
    recorded: Arc<Mutex<Recorded>>,
}

impl Win {
    /// Create a test window over a session containing one selected rectangle.
    fn new() -> Self {
        let mut s = Session::new();
        s.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 100, "height": 50})).unwrap();
        let mut win = Self::with_session(s);
        let _ = win.app.run("select.all", json!({}));
        win
    }

    /// Build a test window around `s` with a recording clipboard service and run three frames.
    fn with_session(s: Session) -> Self {
        let recorded = Arc::new(Mutex::new(Recorded::default()));
        let app = FigApp::new(s, Box::new(Clipboard(recorded.clone())));
        let mut win = Self { ctx: crate::framework::headless_context(), app, time: 0.0, recorded };
        for _ in 0..3 {
            win.frame(vec![]);
        }
        win
    }

    /// Run one production UI frame with `events` at the next 60 Hz test time.
    fn frame(&mut self, events: Vec<Event>) {
        self.time += 1.0 / 60.0;
        self.app.clock.set_test_now(Some(self.time));
        let input =
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), time: Some(self.time), events, ..Default::default() };
        let app = &mut self.app;
        app.before_input(&self.ctx);
        let mut out = self.ctx.run_ui(input, |ui| app.ui(ui));
        out.textures_delta.clear();
    }

    /// Return the recorded `(text writes, PNG writes)` count.
    fn writes(&self) -> (usize, usize) {
        let r = self.recorded.lock().unwrap();
        (r.text.len(), r.pngs)
    }
}

/// Asserts that a control-channel copy shortcut writes no system clipboard, still runs the
/// command and is acknowledged.
#[test]
fn a_synthetic_copy_shortcut_leaves_the_system_clipboard_alone() {
    let mut w = Win::new();
    assert!(!w.app.session.selection().is_empty(), "something to copy");
    let (tx, rx) = std::sync::mpsc::channel();
    w.app.control_queue.push(ControlRequest {
        roots: None,
        id: json!(1),
        method: "ui.input".into(),
        // Shift+Cmd+C: `edit.copyAsPng`, which wrote the OS clipboard directly before the fence.
        params: json!({"events": [{"key": "C", "shift": true, "cmd": true}]}),
        reply: tx,
        state: Default::default(),
    });
    w.frame(vec![]);
    let events = crate::windows::take_input(&mut w.app, egui::ViewportId::ROOT);
    assert!(!events.is_empty(), "the injected shortcut");
    w.frame(events);
    assert_eq!(w.writes(), (0, 0), "a control-channel gesture never replaces the user's clipboard");
    assert!(
        w.app.ui.toast.as_ref().is_some_and(|(m, _)| m.contains("Copied")),
        "the command itself ran (only its OS clipboard write is fenced): {:?}",
        w.app.ui.toast
    );
    assert!(rx.try_recv().is_ok(), "the batch is acknowledged");
}

/// Asserts copy commands run under the synthetic-control fence write nothing, while the same
/// command afterwards writes once.
#[test]
fn a_copy_command_invoked_for_a_synthetic_click_still_keeps_the_clipboard() {
    let mut w = Win::new();
    // What a synthetic pointer click on Copy runs, fenced as `control::drain`/`background` fence it.
    w.app.control_synthetic = true;
    crate::menus::invoke(&mut w.app, "edit.copyAsCss");
    crate::menus::invoke(&mut w.app, "edit.copyAsText");
    assert_eq!(w.writes(), (0, 0));
    w.app.control_synthetic = false;
    // A user's own copy still writes.
    crate::menus::invoke(&mut w.app, "edit.copyAsCss");
    assert_eq!(w.writes(), (1, 0));
}

/// Asserts Copy as SwiftUI and Copy as Compose put the selected layer's code in that language, as
/// `inspect.code` (and Developer Mode) give it, on the clipboard, and copy nothing with nothing selected.
#[test]
fn copy_as_native_code_copies_what_developer_mode_shows() {
    let mut w = Win::new();
    for (id, language) in [("edit.copyAsSwiftUi", "swiftui"), ("edit.copyAsCompose", "compose")] {
        let want = w.app.session.execute("inspect.code", &json!({"language": language})).unwrap()["code"].as_str().unwrap_or_default().to_string();
        assert!(!want.is_empty(), "{language} has code");
        crate::menus::invoke(&mut w.app, id);
        assert_eq!(w.recorded.lock().unwrap().last_text.as_deref(), Some(want.as_str()), "{id}");
    }
    let copied = w.recorded.lock().unwrap().text.clone();
    assert_ne!(copied[0], copied[1], "each entry copies its own language");
    let _ = w.app.run("select.none", json!({}));
    let before = w.writes();
    crate::menus::invoke(&mut w.app, "edit.copyAsSwiftUi");
    assert_eq!(w.writes(), before, "nothing selected, nothing copied");
}

/// Asserts a real `ui.menu.invoke` of Copy link is fenced from the system clipboard, while the
/// same menu item invoked by the user writes the selected layer's link.
#[test]
fn a_synthetic_ui_menu_invoke_copy_link_keeps_the_clipboard_then_a_user_copy_writes_the_link() {
    let mut w = Win::new();
    let selected = *w.app.session.selection().first().expect("a selected layer");
    let link = format!("figcraft://node/{}", selected.0);

    let (tx, rx) = std::sync::mpsc::channel();
    w.app.control_queue.push(ControlRequest {
        roots: None,
        id: json!(1),
        method: "ui.menu.invoke".into(),
        params: json!({"id": "edit.copyLink"}),
        reply: tx,
        state: Default::default(),
    });
    w.frame(vec![]);
    let reply = rx.try_recv().expect("the menu invocation is acknowledged");
    assert_eq!(reply.id, json!(1));
    assert!(reply.result.is_ok(), "the menu item ran: {:?}", reply.result);
    assert_eq!(w.writes(), (0, 0), "a synthetic menu invocation never replaces the user's clipboard");
    assert_eq!(w.app.ui.toast.as_ref().map(|t| t.0.as_str()), Some("Link copied"));
    assert!(!w.app.control_synthetic, "the fence ends with the frame");

    crate::menus::invoke(&mut w.app, "edit.copyLink");
    assert_eq!(w.writes(), (1, 0), "the user's invocation writes exactly one text clipboard entry");
    let recorded = w.recorded.lock().unwrap();
    assert_eq!(recorded.text, vec![link.clone()]);
    assert_eq!(recorded.last_text.as_deref(), Some(link.as_str()));
}

/// Return the characters of a text node in the test window.
fn edit_text(w: &Win, id: NodeId) -> String {
    match &w.app.session.doc().unwrap().node(id).unwrap().kind {
        NodeKind::Text(t) => t.characters.clone(),
        _ => panic!("not text"),
    }
}

/// Asserts a synthetic Cut deletes the selected text, keeps the edit session active, writes
/// no system clipboard, and ends its fence with the frame.
#[test]
fn a_synthetic_cut_deletes_the_selection_but_leaves_the_users_clipboard_alone() {
    let mut s = Session::new();
    let id = NodeId(s.execute("text.create", &json!({"text": "abc", "x": 40, "y": 40})).unwrap()["id"].as_u64().unwrap());
    let mut w = Win::with_session(s);
    figcraft_engine::textedit::begin(&mut w.app.session, id, Some(3), false).unwrap();
    figcraft_engine::textedit::set_caret(&mut w.app.session, 0, true).unwrap();

    // A control-channel gesture is fenced from the OS clipboard, but its Cut still edits the
    // document: the selection is deleted exactly as a user's Cut would delete it.
    w.app.push_control_input(vec![Event::Cut]);
    let events = crate::windows::take_input(&mut w.app, egui::ViewportId::ROOT);
    assert_eq!(events, [Event::Cut], "the production input path owns the synthetic frame");
    w.frame(events);
    assert_eq!(w.writes(), (0, 0), "a synthetic cut never writes the user's clipboard");
    assert_eq!(edit_text(&w, id), "", "the selected text is deleted");
    assert!(w.app.session.ds().unwrap().text_edit.is_some(), "the edit session stays active");
    assert!(!w.app.control_synthetic, "the fence ends with the frame");
}

/// Asserts a programmatic copy leaves the system clipboard alone and invalidates the stale
/// mirror, so a later user paste uses the system text rather than the programmatic layers.
#[test]
fn a_programmatic_copy_does_not_let_a_stale_mirror_hide_the_users_paste() {
    let mut s = Session::new();
    let hello = figcraft_doc::NodeId(s.execute("text.create", &json!({"text": "hello", "x": 10, "y": 10})).unwrap()["id"].as_u64().unwrap());
    let other = figcraft_doc::NodeId(s.execute("text.create", &json!({"text": "other", "x": 10, "y": 80})).unwrap()["id"].as_u64().unwrap());
    s.execute("select.set", &json!({"ids": [hello]})).unwrap();
    let mut w = Win::with_session(s);

    // The user copies the "hello" text layer: the OS clipboard and `last_copy` become "hello".
    crate::menus::invoke(&mut w.app, "edit.copy");
    assert_eq!(w.app.ui.last_copy.as_deref(), Some("hello"));
    assert_eq!(w.writes().0, 1, "the user's copy reaches the system clipboard");

    // A control-channel copy changes the engine clipboard to "other" but never writes the system
    // clipboard. The stale "hello" mirror must not claim the programmatic selection is ours.
    let _ = w.app.run("select.set", json!({"ids": [other]}));
    w.app.control_synthetic = true;
    crate::menus::invoke(&mut w.app, "edit.copy");
    w.app.control_synthetic = false;
    assert_eq!(w.writes().0, 1, "the programmatic copy leaves the system clipboard alone");
    assert_eq!(w.app.ui.last_copy, None, "the old system-clipboard mirror is invalidated");

    // The user pastes: the system clipboard's own text wins over the programmatic layers.
    crate::menus::paste(&mut w.app, Some("hello"), None);
    let doc = w.app.session.doc().unwrap();
    let texts: Vec<String> = doc
        .pages
        .iter()
        .filter_map(|p| doc.node(*p))
        .flat_map(|p| p.children.iter().copied())
        .filter_map(|id| doc.node(id).and_then(|n| n.kind.text().map(|t| t.characters.clone())))
        .collect();
    assert_eq!(texts.iter().filter(|t| t.as_str() == "hello").count(), 2, "the user's text was pasted");
    assert_eq!(texts.iter().filter(|t| t.as_str() == "other").count(), 1, "the programmatic selection was not pasted");
}

#[test]
fn a_synthetic_copy_for_ai_keeps_the_clipboard_then_a_user_copy_writes() {
    let mut s = Session::new();
    s.execute("comment.add", &json!({"x": 10, "y": 10, "text": "Fix the padding", "author": "You"})).unwrap();
    let mut w = Win::with_session(s);
    w.app.control_synthetic = true;
    crate::comments::copy_for_ai(&mut w.app, None);
    assert_eq!(w.writes(), (0, 0), "synthetic input must not replace the user's clipboard");
    w.app.control_synthetic = false;
    crate::comments::copy_for_ai(&mut w.app, None);
    assert_eq!(w.writes(), (1, 0), "the user's copy writes once");
    let recorded = w.recorded.lock().unwrap();
    assert!(recorded.last_text.as_deref().is_some_and(|t| t.contains("Fix the padding")), "{:?}", recorded.last_text);
}

#[test]
fn design_copies_offer_a_named_file_and_literal_svg_text_stays_plain() {
    let mut w = Win::new();
    let id = w.app.session.selection()[0];
    w.app.session.doc_mut().unwrap().get_mut(id).unwrap().name = "Swatch / 雪".into();
    w.app.control_synthetic = true;
    crate::menus::invoke(&mut w.app, "edit.copyAsSvg");
    w.app.control_synthetic = false;
    assert!(w.recorded.lock().unwrap().svg_names.is_empty());
    for cmd in ["edit.copy", "edit.copyAsSvg", "edit.cut"] {
        crate::menus::invoke(&mut w.app, cmd);
    }
    assert_eq!(w.recorded.lock().unwrap().svg_names, ["Swatch / 雪"; 3]);
    let literal = "<svg><circle/></svg>";
    let t = w.app.session.execute("text.create", &json!({"text": literal})).unwrap();
    w.app.session.execute("select.set", &json!({"ids": [t["id"]]})).unwrap();
    for cmd in ["edit.copy", "edit.copyAsText", "edit.cut"] {
        crate::menus::invoke(&mut w.app, cmd);
        assert_eq!(w.app.services.clipboard_get_text().as_deref(), Some(literal));
    }
    assert_eq!(w.recorded.lock().unwrap().svg_names.len(), 3);
}

#[test]
fn native_design_copy_keeps_the_svg_fallback() {
    let mut w = Win::new();
    crate::menus::invoke(&mut w.app, "edit.copy");
    {
        let mut r = w.recorded.lock().unwrap();
        assert!(r.designs.is_empty(), "unsupported platforms keep the SVG path");
        assert_eq!(r.svg_names.len(), 1);
        r.supports_design = true;
        r.svg_names.clear();
    }
    w.recorded.lock().unwrap().accept_design = true;
    crate::menus::invoke(&mut w.app, "edit.copy");
    {
        let r = w.recorded.lock().unwrap();
        assert_eq!(r.designs.len(), 1, "the native design HTML was written");
        let (html, alt) = &r.designs[0];
        assert!(html.contains("data-metadata=\"<!--(figmeta)"), "{html:.120}");
        assert!(figcraft_engine::cmd::edit::design_clipboard_buffer(html).is_some(), "canvas payload present");
        assert!(figcraft_engine::looks_like_svg(alt), "native HTML keeps the SVG text fallback");
        assert_eq!(r.svg_names.len(), 1, "native HTML keeps the named SVG");
        assert_eq!(r.last_text.as_deref(), Some(alt.as_str()));
    }
    assert_eq!(w.app.ui.last_copy, w.recorded.lock().unwrap().last_text);
    assert_eq!(w.app.ui.last_copy_generation, w.app.session.clipboard.layers_generation);

    // The platform refusing the HTML leaves the SVG mirror as before.
    w.recorded.lock().unwrap().accept_design = false;
    crate::menus::invoke(&mut w.app, "edit.copy");
    {
        let r = w.recorded.lock().unwrap();
        assert_eq!(r.designs.len(), 2, "native write was attempted");
        assert_eq!(r.svg_names.len(), 2, "SVG mirror took over");
        assert!(r.last_text.as_deref().is_some_and(|t| t.starts_with("<svg")), "{:?}", r.last_text);
    }

    // Cut mirrors the same native HTML.
    w.recorded.lock().unwrap().accept_design = true;
    crate::menus::invoke(&mut w.app, "edit.cut");
    {
        let r = w.recorded.lock().unwrap();
        assert_eq!(r.designs.len(), 3, "cut writes native design HTML too");
        assert!(figcraft_engine::looks_like_svg(&r.designs[2].1));
        assert_eq!(r.svg_names.len(), 3);
    }
    let page = w.app.session.page().unwrap();
    assert!(w.app.session.doc().unwrap().node(page).unwrap().children.is_empty(), "cut removed the layer");

    // Synthetic input is fenced from the native design flavour too.
    let _ = w.app.run("shape.rectangle", json!({"x": 10, "y": 10, "width": 100, "height": 50}));
    let _ = w.app.run("select.all", json!({}));
    w.app.control_synthetic = true;
    crate::menus::invoke(&mut w.app, "edit.copy");
    w.app.control_synthetic = false;
    assert_eq!(w.recorded.lock().unwrap().designs.len(), 3, "synthetic copy leaves the system clipboard alone");

    let label = w.app.session.execute("text.create", &json!({"text": "Editable label"})).unwrap();
    w.app.session.execute("select.set", &json!({"ids": [label["id"]]})).unwrap();
    crate::menus::invoke(&mut w.app, "edit.copy");
    let r = w.recorded.lock().unwrap();
    assert_eq!(r.designs[3].1, "Editable label");
    assert_eq!(r.svg_names.len(), 3, "text-only copies do not claim an SVG file");
}

/// Asserts a paste of FigCraft's own design copy keeps using the engine clipboard (images and
/// bindings intact) instead of re-importing the HTML mirror.
#[test]
fn a_self_paste_of_a_native_design_copy_uses_the_engine_clipboard() {
    let mut w = Win::new();
    w.recorded.lock().unwrap().supports_design = true;
    w.recorded.lock().unwrap().accept_design = true;
    crate::menus::invoke(&mut w.app, "edit.copy");
    let before = w.app.session.clipboard.layers_generation;
    assert_eq!(w.recorded.lock().unwrap().designs.len(), 1);
    assert!(w.app.services.clipboard_get_html().is_some(), "the mirror is on the system clipboard");
    let page = w.app.session.page().unwrap();
    assert_eq!(w.app.session.doc().unwrap().node(page).unwrap().children.len(), 1);

    // The platform hands over the plain-text flavour written with the HTML.
    let alt = w.app.services.clipboard_get_text();
    crate::menus::paste(&mut w.app, alt.as_deref(), None);
    assert_eq!(w.app.session.doc().unwrap().node(page).unwrap().children.len(), 2, "the copy pasted");
    assert_eq!(w.app.session.clipboard.layers_generation, before, "engine paste, not the HTML mirror");
    assert_eq!(w.app.ui.last_copy.as_deref(), alt.as_deref());

    w.recorded.lock().unwrap().last_text = None;
    crate::menus::paste(&mut w.app, Some(""), None);
    assert_eq!(w.app.session.doc().unwrap().node(page).unwrap().children.len(), 3);
    assert_eq!(w.app.session.clipboard.layers_generation, before);
}

#[test]
fn another_design_copy_with_the_same_text_is_not_a_self_paste() {
    let mut w = Win::new();
    let first = w.app.session.execute("text.create", &json!({"text": "Same label", "name": "First label"})).unwrap();
    w.app.session.execute("select.set", &json!({"ids": [first["id"]]})).unwrap();
    {
        let mut r = w.recorded.lock().unwrap();
        r.supports_design = true;
        r.accept_design = true;
    }
    crate::menus::invoke(&mut w.app, "edit.copy");
    let text = w.app.services.clipboard_get_text().unwrap();
    assert_eq!(text, "Same label");
    let mut other = Session::new();
    other.execute("text.create", &json!({"text": text, "name": "Second label"})).unwrap();
    other.execute("edit.copy", &json!({})).unwrap();
    w.recorded.lock().unwrap().last_html = figcraft_engine::cmd::edit::clipboard_design_html(&other);

    crate::menus::paste(&mut w.app, Some(&text), None);
    let [pasted] = w.app.session.selection()[..] else { panic!("expected one pasted layer") };
    assert_eq!(w.app.session.doc().unwrap().node(pasted).unwrap().name, "Second label");
    assert_ne!(w.app.ui.last_copy_generation, w.app.session.clipboard.layers_generation);
}
