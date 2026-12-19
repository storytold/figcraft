//! Copy and paste as the browser does them: Cmd+C arrives as a copy event and the copy reaches the
//! system clipboard only through egui's output; Cmd+V arrives as the key and a paste event holding
//! whatever the system clipboard has. A copy that never reached the clipboard pasted the text that
//! was there before as a text layer instead of the copied layers.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use egui::{Event, Key, Modifiers, OutputCommand, Pos2, RawInput, Rect, vec2};
use figcraft_doc::NodeKind;
use figcraft_engine::Session;
use serde_json::json;

use crate::{FigApp, Services, egui_copy_png, egui_copy_text};

/// The browser shell's clipboard: writes go out as egui output commands.
struct Browser(egui::Context);

impl Services for Browser {
    fn clipboard_set_text(&mut self, s: &str) {
        egui_copy_text(&self.0, s);
    }
    fn clipboard_set_png(&mut self, w: u32, h: u32, rgba: &[u8]) {
        egui_copy_png(&self.0, w, h, rgba);
    }
}

struct Page {
    ctx: egui::Context,
    app: FigApp,
    time: f64,
    /// The system clipboard's text.
    clipboard: String,
}

impl Page {
    fn new() -> Self {
        let mut s = Session::new();
        let r = s.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 100, "height": 50})).unwrap();
        s.execute("select.set", &json!({"ids": [r["id"]]})).unwrap();
        let ctx = crate::framework::headless_context();
        let app = FigApp::new(s, Box::new(Browser(ctx.clone())));
        let mut p = Self { ctx, app, time: 0.0, clipboard: "text copied in another app".into() };
        for _ in 0..3 {
            p.frame(vec![]);
        }
        p
    }

    /// One frame; copies in its output land on the clipboard, as eframe writes them.
    fn frame(&mut self, events: Vec<Event>) -> Vec<OutputCommand> {
        self.frame_then(events, |_| {})
    }

    /// One frame that runs `then` after the app's own UI (a menu item clicked during the frame).
    fn frame_then(&mut self, events: Vec<Event>, then: impl FnOnce(&mut FigApp)) -> Vec<OutputCommand> {
        self.time += 1.0 / 60.0;
        let input =
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), time: Some(self.time), events, ..Default::default() };
        let app = &mut self.app;
        let mut then = Some(then);
        app.before_input(&self.ctx);
        let mut out = self.ctx.run_ui(input, |ui| {
            app.ui(ui);
            if let Some(f) = then.take() {
                f(app);
            }
        });
        out.textures_delta.clear();
        for c in &out.platform_output.commands {
            if let OutputCommand::CopyText(t) = c {
                self.clipboard = t.clone();
            }
        }
        out.platform_output.commands
    }

    fn key(key: Key, pressed: bool) -> Event {
        Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers: Modifiers::MAC_CMD | Modifiers::COMMAND }
    }

    fn copy(&mut self) {
        self.frame(vec![Self::key(Key::C, true), Event::Copy]);
        self.frame(vec![Self::key(Key::C, false)]);
    }

    fn paste(&mut self) {
        let text = self.clipboard.clone();
        self.frame(vec![Self::key(Key::V, true), Event::Paste(text)]);
        self.frame(vec![Self::key(Key::V, false)]);
    }

    /// Cmd+V with `m` added, as the browser delivers it: the key press, then the paste event.
    fn chord(&mut self, m: Modifiers) {
        let m = m | Modifiers::MAC_CMD | Modifiers::COMMAND;
        let v = |pressed| Event::Key { key: Key::V, physical_key: Some(Key::V), pressed, repeat: false, modifiers: m };
        let text = self.clipboard.clone();
        self.frame(vec![Event::ModifiersChanged(m), v(true), Event::Paste(text)]);
        self.frame(vec![v(false)]);
        self.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
    }

    /// Copy the selected rectangle A (made red) and its properties, then select a new rectangle B.
    fn copy_a_select_b(&mut self) -> figcraft_doc::NodeId {
        self.app.session.execute("fill.set", &json!({"color": "#e53935"})).unwrap();
        self.copy();
        self.app.session.execute("edit.copyProperties", &json!({})).unwrap();
        let b = self.app.session.execute("shape.rectangle", &json!({"x": 400, "y": 250, "width": 100, "height": 50})).unwrap();
        self.app.session.execute("select.set", &json!({"ids": [b["id"]]})).unwrap();
        figcraft_doc::NodeId(b["id"].as_u64().unwrap())
    }

    fn count(&self, kind: fn(&NodeKind) -> bool) -> usize {
        self.app.session.doc().unwrap().nodes().filter(|n| kind(&n.kind)).count()
    }
}

fn rect(k: &NodeKind) -> bool {
    matches!(k, NodeKind::Rectangle)
}

fn text(k: &NodeKind) -> bool {
    matches!(k, NodeKind::Text(_))
}

#[test]
fn cmd_c_then_cmd_v_pastes_the_copied_layers() {
    let mut p = Page::new();
    p.copy();
    assert_ne!(p.clipboard, "text copied in another app", "the copy reached the system clipboard");
    p.paste();
    assert_eq!(p.count(rect), 2, "the rectangle was pasted");
    assert_eq!(p.count(text), 0, "no text layer from the clipboard's old text");
    p.paste();
    assert_eq!(p.count(rect), 3, "and again");
}

#[test]
fn clipboard_svg_keeps_exact_layer_names_on_copy_cut_and_copy_as_svg() {
    let mut p = Page::new();
    let rect = p.app.session.selection()[0];
    let doc = p.app.session.doc_mut().unwrap();
    doc.name = "Unrelated document name".into();
    let frame = doc.create(doc.first_page().unwrap(), NodeKind::Frame, "clip1", 100.0, 0.0, 100.0, 100.0).unwrap();
    doc.get_mut(frame).unwrap().clip = true;
    let name = "Étude / <灯> & \"ink\"";
    doc.get_mut(rect).unwrap().name = name.into();
    let hidden = doc.create(frame, NodeKind::Rectangle, name, 0.0, 0.0, 40.0, 40.0).unwrap();
    doc.get_mut(hidden).unwrap().visible = false;
    p.app.session.execute("select.set", &json!({"ids": [frame]})).unwrap();
    p.frame_then(vec![], |app| crate::menus::invoke(app, "edit.copyAsSvg"));
    let svg = &p.clipboard;
    assert!(svg.split('>').next().unwrap().contains("id=\"clip1\""), "single selection names the viewport");
    assert_eq!(svg.matches("id=\"clip1\"").count(), 1, "the clipping frame and the viewport have unique ids");
    let clip_id = svg.split("<clipPath id=\"").nth(1).unwrap().split('"').next().unwrap();
    assert!(svg.contains(&format!("clip-path=\"url(#{clip_id})\"")), "the hidden child's clipping reference still resolves");
    assert!(!svg.contains("Unrelated document name"));

    p.app.session.execute("select.set", &json!({"ids": [frame, rect]})).unwrap();
    p.copy();
    let svg = p.clipboard.clone();
    assert!(svg.split('>').next().unwrap().contains("id=\"Selection\""));
    assert!(svg.contains("data-name=\"clip1\""));
    let label = "data-name=\"Étude / &lt;灯&gt; &amp; &quot;ink&quot;\"";
    assert_eq!(svg.matches(label).count(), 2, "duplicate labels on separate layers");
    assert!(svg.contains(&format!("{label} display=\"none\"")), "hidden layer stays hidden");

    for action in ["edit.copyAsSvg", "edit.cut"] {
        p.clipboard.clear();
        p.frame_then(vec![], |app| crate::menus::invoke(app, action));
        assert_eq!(p.clipboard, svg, "{action} writes the selection's named SVG before removal");
    }
    assert!(p.app.session.doc().unwrap().node(frame).is_none());
    p.paste();
    let pasted = p.app.session.doc().unwrap();
    assert_eq!(pasted.nodes().filter(|n| n.name == name).count(), 2);
    assert!(pasted.nodes().any(|n| n.name == name && !n.visible), "the app's own paste restores native layers");
}

#[test]
fn text_copied_elsewhere_after_our_copy_still_pastes_as_text() {
    let mut p = Page::new();
    p.copy();
    p.clipboard = "hello from another app".into();
    p.paste();
    assert_eq!(p.count(rect), 1);
    assert_eq!(p.count(text), 1, "newer text from elsewhere becomes a text layer");
}

/// #3024: several frames copied together mirror a large SVG, and some clipboards hand back only
/// its beginning. That cut-off SVG is still our copy: the frames paste, not a failed SVG import.
#[test]
fn a_cut_off_svg_of_several_copied_frames_pastes_the_frames() {
    let mut p = Page::new();
    let mut frames = Vec::new();
    for i in 0..3 {
        let f = p.app.session.execute("node.create", &json!({"type": "frame", "x": i * 300, "y": 200, "width": 200, "height": 200})).unwrap();
        p.app.session.execute("node.create", &json!({"type": "rectangle", "parent": f["id"], "x": 10, "y": 10, "width": 50, "height": 50})).unwrap();
        frames.push(f["id"].clone());
    }
    p.app.session.execute("select.set", &json!({"ids": frames})).unwrap();
    p.frame(vec![]);
    p.copy();
    let full = p.clipboard.clone();
    assert!(full.contains("<svg") && full.len() > 600, "the frames' SVG was mirrored: {full}");
    let cut = (full.len() / 2..).find(|i| full.is_char_boundary(*i)).unwrap();
    p.clipboard = full[..cut].to_string();
    let frame = |k: &NodeKind| matches!(k, NodeKind::Frame);
    p.paste();
    assert_eq!(p.count(frame), 6, "the three frames were pasted, not an SVG import");
    assert_eq!(p.count(rect), 7, "with their contents");
    assert!(p.app.ui.toast.is_none(), "no import error: {:?}", p.app.ui.toast);
}

#[test]
fn copying_text_layers_puts_their_text_on_the_clipboard() {
    // #808: other apps get a text layer's text, not its SVG; FigCraft still pastes the layers.
    let mut p = Page::new();
    let a = p.app.session.execute("text.create", &json!({"text": "Hello", "x": 0, "y": 200})).unwrap();
    let b = p.app.session.execute("text.create", &json!({"text": "World", "x": 0, "y": 300})).unwrap();
    p.app.session.execute("select.set", &json!({"ids": [a["id"], b["id"]]})).unwrap();
    p.frame(vec![]);
    p.copy();
    assert_eq!(p.clipboard, "Hello\nWorld", "one line per text layer");
    p.paste();
    assert_eq!(p.count(text), 4, "the copied text layers were pasted, not one layer of their text");
    let r = p.app.session.doc().unwrap().nodes().find(|n| rect(&n.kind)).map(|n| n.id.0).unwrap();
    p.app.session.execute("select.set", &json!({"ids": [r, a["id"]]})).unwrap();
    p.copy();
    assert!(p.clipboard.contains("<svg"), "a selection with other layers stays SVG");
    assert!(p.clipboard.contains("<text") && p.clipboard.contains("Hello"));
    let regular = p.clipboard.clone();
    p.frame_then(vec![], |app| crate::menus::invoke(app, "edit.copyAsSvg"));
    assert!(!p.clipboard.contains("<text"), "explicit SVG copy keeps outlines");
    p.frame_then(vec![], |app| crate::menus::invoke(app, "edit.cut"));
    assert_eq!(p.clipboard, regular, "cut exports the same editable layers before removal");
}

#[test]
fn shift_cmd_v_pastes_over_once_and_no_text() {
    for foreign in [false, true] {
        let mut p = Page::new();
        let b = p.copy_a_select_b();
        if foreign {
            p.clipboard = "hello from another app".into();
        }
        p.chord(Modifiers::SHIFT);
        assert_eq!(p.count(rect), 3, "foreign text {foreign}: one copy pasted over B");
        assert_eq!(p.count(text), 0, "foreign text {foreign}: the paste event pasted nothing");
        let doc = p.app.session.doc().unwrap();
        let over = doc.nodes().filter(|n| n.id != b).filter_map(|n| doc.world_bounds(n.id)).any(|r| r.x0 == 400.0 && r.y0 == 250.0);
        assert!(over, "foreign text {foreign}: the copy sits at B's top-left");
    }
}

#[test]
fn alt_cmd_v_pastes_properties_once_and_no_text() {
    for foreign in [false, true] {
        let mut p = Page::new();
        let b = p.copy_a_select_b();
        if foreign {
            p.clipboard = "hello from another app".into();
        }
        p.chord(Modifiers::ALT);
        assert_eq!(p.count(rect), 2, "foreign text {foreign}: no layer pasted");
        assert_eq!(p.count(text), 0, "foreign text {foreign}: the paste event pasted nothing");
        let fill = figcraft_engine::inspect::node_json(p.app.session.doc().unwrap(), b, 0)["fills"][0]["color"].clone();
        assert_eq!(fill, "#E53935", "foreign text {foreign}: B took A's fill");
    }
}

#[test]
fn a_chord_tapped_within_one_frame_runs_once() {
    let mut p = Page::new();
    p.copy_a_select_b();
    let m = Modifiers::SHIFT | Modifiers::MAC_CMD | Modifiers::COMMAND;
    let v = |pressed| Event::Key { key: Key::V, physical_key: Some(Key::V), pressed, repeat: false, modifiers: m };
    let clip = p.clipboard.clone();
    p.frame(vec![Event::ModifiersChanged(m), v(true), Event::Paste(clip), v(false), Event::ModifiersChanged(Modifiers::NONE)]);
    p.frame(vec![]);
    assert_eq!(p.count(rect), 3, "one copy pasted over B");
    assert_eq!(p.count(text), 0);
}

#[test]
fn copy_as_png_puts_an_image_on_the_clipboard() {
    let mut p = Page::new();
    let out = p.frame_then(vec![], |app| crate::menus::invoke(app, "edit.copyAsPng"));
    let img = out.iter().find_map(|c| if let OutputCommand::CopyImage(i) = c { Some(i.clone()) } else { None });
    let img = img.expect("an image was copied");
    assert!(img.size[0] > 0 && img.size[1] > 0);
}

#[test]
fn a_mismatched_image_buffer_is_dropped() {
    let ctx = crate::framework::headless_context();
    for (w, h, rgba) in [(4, 4, &[0u8; 10][..]), (u32::MAX, u32::MAX, &[][..])] {
        let mut out = ctx.run_ui(RawInput::default(), |ui| egui_copy_png(ui.ctx(), w, h, rgba));
        out.textures_delta.clear();
        assert!(out.platform_output.commands.is_empty(), "{w}x{h}");
    }
}

/// The system clipboard's text read, counted so a test can assert when it ran. The desktop's
/// arboard read blocks the window thread up to `CLIPBOARD_TIMEOUT`; against the app's own Wayland
/// source (a self-paste) it waits the full timeout — the whole UI freezes for seconds (#2021) —
/// and its result is discarded in favour of the paste event's text. A paste whose platform event
/// already carries the clipboard text must never perform that synchronous re-read.
struct CountingReads {
    /// How often the synchronous text read was asked for.
    reads: Arc<AtomicUsize>,
}

impl Services for CountingReads {
    fn clipboard_get_text(&mut self) -> Option<String> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        None
    }
}

#[test]
fn a_paste_event_its_own_text_never_triggers_the_synchronous_text_read() {
    // The platform (the desktop's async clipboard bridge, or the browser) already read the
    // clipboard and handed the text with the paste event.
    let reads = Arc::new(AtomicUsize::new(0));
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 100, "height": 50})).unwrap();
    let mut p = Page {
        ctx: crate::framework::headless_context(),
        app: FigApp::new(s, Box::new(CountingReads { reads: reads.clone() })),
        time: 0.0,
        clipboard: String::new(),
    };
    for _ in 0..3 {
        p.frame(vec![]);
    }

    // The desktop delivers the copied layers' SVG as the paste event's text.
    let text = "<svg width=\"100\" height=\"50\"><rect/></svg>";
    p.frame(vec![Page::key(Key::V, true), Event::Paste(text.to_string())]);
    p.frame(vec![Page::key(Key::V, false)]);
    assert_eq!(reads.load(Ordering::Relaxed), 0, "the text came with the paste event: no blocking re-read of the system clipboard");

    // Even a second paste must not re-read: the clipboard still holds the pasted text.
    p.frame(vec![Page::key(Key::V, true), Event::Paste(text.to_string())]);
    p.frame(vec![Page::key(Key::V, false)]);
    assert_eq!(reads.load(Ordering::Relaxed), 0, "still the event's text: no blocking re-read");
}

/// Alt+Shift+Cmd+C as a copy event, alone, after its key press or after the held key's repeat, and
/// with the modifiers let go later in the same frame, and with only the key press telling the
/// modifiers (no modifier change event): Copy as SVG writes the SVG to the clipboard once, and
/// neither Copy properties (Alt+Cmd+C) nor a plain Copy takes the chord.
#[test]
fn alt_shift_cmd_c_copies_svg_once() {
    let m = Modifiers::ALT | Modifiers::SHIFT | Modifiers::MAC_CMD | Modifiers::COMMAND;
    for key in [None, Some(false), Some(true)] {
        for (release, announce) in [(false, true), (true, true), (false, false)] {
            if !announce && key.is_none() {
                continue;
            }
            let case =
                format!("key press {key:?} (Some(true): a repeat), modifiers let go in the frame: {release}, modifier change event: {announce}");
            let mut p = Page::new();
            let mut events = if announce { vec![Event::ModifiersChanged(m)] } else { vec![] };
            // egui marks a press a repeat only while the key is down, so C goes down a frame
            // before, and only the repeat frame is checked.
            if key == Some(true) {
                p.frame(
                    [events.clone(), vec![Event::Key { key: Key::C, physical_key: Some(Key::C), pressed: true, repeat: false, modifiers: m }]]
                        .concat(),
                );
                p.clipboard.clear();
                p.app.ui.toast = None;
            }
            if let Some(repeat) = key {
                events.push(Event::Key { key: Key::C, physical_key: Some(Key::C), pressed: true, repeat, modifiers: m });
            }
            events.push(Event::Copy);
            if release {
                events.push(Event::ModifiersChanged(Modifiers::NONE));
            }
            let out = p.frame(events);
            let copies = out.iter().filter(|c| matches!(c, OutputCommand::CopyText(_))).count();
            assert_eq!(copies, 1, "one clipboard write ({case})");
            assert!(p.clipboard.contains("<svg"), "the clipboard holds SVG ({case}): {}", p.clipboard);
            assert!(p.app.ui.toast.as_ref().is_some_and(|(t, _)| t.contains("SVG")), "{case}: {:?}", p.app.ui.toast);
        }
    }
}

/// A key event tells the modifiers with no modifier change event, and the copy event comes a frame
/// later: it still runs the chord that key event told (Copy as SVG), not a plain Copy.
#[test]
fn a_key_events_modifiers_carry_to_a_later_frames_copy_event() {
    let m = Modifiers::ALT | Modifiers::SHIFT | Modifiers::MAC_CMD | Modifiers::COMMAND;
    let mut p = Page::new();
    p.frame(vec![Event::Key { key: Key::C, physical_key: Some(Key::C), pressed: false, repeat: false, modifiers: m }]);
    p.frame(vec![Event::Copy]);
    assert!(p.app.ui.toast.as_ref().is_some_and(|(t, _)| t.contains("SVG")), "Copy as SVG ran: {:?}", p.app.ui.toast);
}

/// Two copy chords in one frame, Copy as SVG by its key press and Copy as PNG by its copy event
/// alone, in either order: each copy event runs its own chord, and the SVG press's event doesn't
/// run it a second time.
#[test]
fn two_copy_chords_in_one_frame_each_run_once() {
    let cmd = Modifiers::MAC_CMD | Modifiers::COMMAND;
    let svg = Modifiers::ALT | Modifiers::SHIFT | cmd;
    let png = Modifiers::SHIFT | cmd;
    let svg_press = || {
        [
            Event::ModifiersChanged(svg),
            Event::Key { key: Key::C, physical_key: Some(Key::C), pressed: true, repeat: false, modifiers: svg },
            Event::Copy,
        ]
    };
    let png_event = || [Event::ModifiersChanged(png), Event::Copy];
    for svg_first in [true, false] {
        let mut p = Page::new();
        let events = if svg_first { [&svg_press()[..], &png_event()[..]].concat() } else { [&png_event()[..], &svg_press()[..]].concat() };
        let out = p.frame(events);
        let texts = out.iter().filter(|c| matches!(c, OutputCommand::CopyText(_))).count();
        let images = out.iter().filter(|c| matches!(c, OutputCommand::CopyImage(_))).count();
        assert_eq!((texts, images), (1, 1), "one SVG and one PNG write (SVG first: {svg_first})");
        assert!(p.clipboard.contains("<svg"), "the text written is the SVG (SVG first: {svg_first}): {}", p.clipboard);
    }
}
