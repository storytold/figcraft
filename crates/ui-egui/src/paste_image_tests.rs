//! Pasting an image copied in another app (#663, #492). On the desktop, egui-winit swallows a plain
//! Cmd/Ctrl+V, press and release, and sends a paste event for text or an image paste event for an
//! image. The browser sends the press and a paste event (`web_clipboard_tests`).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, vec2};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::{FigApp, Services};

/// What the system clipboard holds when a paste chord is pressed (#716).
#[derive(Clone, Copy, Debug)]
enum Held {
    /// FigCraft's own copy (its SVG text).
    Ours,
    /// Text copied in another app.
    Text,
    /// An image copied in another app.
    Image,
}

const HELD: [Held; 3] = [Held::Ours, Held::Text, Held::Image];

#[derive(Default)]
struct Clip {
    file: Option<std::path::PathBuf>,
    text: Option<String>,
    html: Option<String>,
    svg: Option<String>,
    svg_reads: usize,
    image: Option<(u32, u32, Vec<u8>)>,
    png: Option<Vec<u8>>,
}

/// The desktop clipboard.
struct Desktop(Rc<RefCell<Clip>>);

impl Services for Desktop {
    fn clipboard_set_text(&mut self, s: &str) {
        *self.0.borrow_mut() = Clip { text: Some(s.into()), ..Clip::default() };
    }
    fn clipboard_get_text(&mut self) -> Option<String> {
        self.0.borrow().text.clone()
    }
    fn clipboard_get_html(&mut self) -> Option<String> {
        self.0.borrow().html.clone()
    }
    fn clipboard_get_svg(&mut self, prefix: Option<&str>) -> Option<String> {
        let mut clip = self.0.borrow_mut();
        clip.svg_reads += 1;
        clip.svg.as_ref().filter(|s| prefix.is_none_or(|p| s.len() > p.len() && s.starts_with(p))).cloned()
    }
    fn clipboard_get_image(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        self.0.borrow().image.clone()
    }
    fn clipboard_image_file(&mut self) -> Option<std::path::PathBuf> {
        self.0.borrow().file.clone()
    }
    fn clipboard_get_png(&mut self) -> Option<Vec<u8>> {
        self.0.borrow().png.clone()
    }
}

struct Win {
    ctx: egui::Context,
    app: FigApp,
    time: f64,
    clip: Rc<RefCell<Clip>>,
    shapes: Vec<Shape>,
}

impl Win {
    fn new() -> Self {
        let mut s = Session::new();
        s.execute("shape.rectangle", &json!({"x": 10, "y": 10, "width": 100, "height": 50})).unwrap();
        s.execute("select.none", &json!({})).unwrap();
        let ctx = crate::framework::headless_context();
        let clip = Rc::new(RefCell::new(Clip::default()));
        let app = FigApp::new(s, Box::new(Desktop(clip.clone())));
        let mut w = Self { ctx, app, time: 0.0, clip, shapes: Vec::new() };
        for _ in 0..3 {
            w.frame(vec![]);
        }
        w
    }

    fn frame(&mut self, events: Vec<Event>) {
        self.frame_with(events, false);
    }

    /// `take_v`: something ahead of the app (a prototype's key trigger) consumes a V press.
    fn frame_with(&mut self, events: Vec<Event>, take_v: bool) {
        self.time += 1.0 / 60.0;
        let input =
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), time: Some(self.time), events, ..Default::default() };
        let app = &mut self.app;
        app.before_input(&self.ctx);
        let mut out = self.ctx.run_ui(input, |ui| {
            if take_v {
                ui.ctx().input_mut(|i| i.consume_key(Modifiers::NONE, Key::V));
            }
            app.ui(ui);
        });
        out.textures_delta.clear();
        self.shapes = out.shapes.into_iter().map(|s| s.shape).collect();
    }

    fn copy_image_elsewhere(&mut self) {
        *self.clip.borrow_mut() = Clip { image: Some((2, 2, vec![255; 16])), ..Clip::default() };
    }

    /// Plain Cmd/Ctrl+V as egui-winit delivers it: no key events, just a paste event for text or
    /// an image paste event for an image.
    fn cmd_v(&mut self) {
        let clip = self.clip.borrow();
        let text = clip.text.clone().filter(|t| !t.is_empty());
        let image = clip.image.is_some() || clip.png.is_some();
        drop(clip);
        let event = text.map(Event::Paste).or(image.then(|| Event::PasteImage(Arc::default())));
        self.frame(event.into_iter().collect());
        self.frame(vec![]);
    }

    /// A Cmd/Ctrl+V chord with its modifiers, as egui-winit delivers it: with Shift or Alt the V
    /// comes as any other key.
    fn chord(&mut self, m: Modifiers) {
        self.frame(vec![Event::ModifiersChanged(m)]);
        if m.shift || m.alt {
            self.frame(vec![key(Key::V, true, m)]);
            self.frame(vec![key(Key::V, false, m)]);
        } else {
            self.cmd_v();
        }
        self.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
    }

    /// A red rectangle A copied in FigCraft, and a grey rectangle B selected; then `held` on the
    /// system clipboard. Returns (A, B).
    fn copy_a_select_b(&mut self, held: Held) -> (NodeId, NodeId) {
        let s = &mut self.app.session;
        let a = s.doc().unwrap().nodes().find(|n| n.name == "Rectangle").unwrap().id;
        s.execute("fill.set", &json!({"ids": [a.0], "color": "#e53935"})).unwrap();
        let b = s.execute("shape.rectangle", &json!({"x": 400, "y": 250, "width": 100, "height": 50})).unwrap();
        let b = NodeId(b["id"].as_u64().unwrap());
        s.execute("select.set", &json!({"ids": [a.0]})).unwrap();
        crate::menus::invoke(&mut self.app, "edit.copy");
        self.app.session.execute("edit.copyProperties", &json!({})).unwrap();
        self.app.session.execute("select.set", &json!({"ids": [b.0]})).unwrap();
        match held {
            Held::Ours => {}
            Held::Text => self.clip.borrow_mut().text = Some("hello from another app".into()),
            Held::Image => self.copy_image_elsewhere(),
        }
        (a, b)
    }

    fn fill(&self, id: NodeId) -> String {
        let n = figcraft_engine::inspect::node_json(self.app.session.doc().unwrap(), id, 0);
        n["fills"][0]["color"].as_str().unwrap_or_default().to_string()
    }

    /// Top-lefts of the rectangles other than `b`.
    fn rects_besides(&self, b: NodeId) -> Vec<(i64, i64)> {
        let doc = self.app.session.doc().unwrap();
        let mut at: Vec<_> = doc
            .nodes()
            .filter(|n| n.name == "Rectangle" && n.id != b)
            .filter_map(|n| doc.world_bounds(n.id))
            .map(|r| (r.x0.round() as i64, r.y0.round() as i64))
            .collect();
        at.sort();
        at
    }

    fn named(&self, name: &str) -> usize {
        self.app.session.doc().unwrap().nodes().filter(|n| n.name == name).count()
    }

    fn texts(&self) -> usize {
        self.app.session.doc().unwrap().nodes().filter(|n| matches!(n.kind, figcraft_doc::NodeKind::Text(_))).count()
    }

    fn rects(&self) -> usize {
        self.named("Rectangle")
    }
}

// egui sets `command` for Cmd on macOS and for Ctrl elsewhere; macOS Ctrl is a separate key.
const CMD: Modifiers = if cfg!(target_os = "macos") { Modifiers::COMMAND } else { Modifiers::COMMAND.plus(Modifiers::CTRL) };

fn key(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: Some(key), pressed, repeat: false, modifiers }
}

#[test]
fn cmd_v_pastes_an_image_copied_elsewhere() {
    let mut w = Win::new();
    w.copy_image_elsewhere();
    w.cmd_v();
    assert_eq!(w.named("Pasted image"), 1, "the image was pasted from its paste event");
    w.app.session.execute("select.none", &json!({})).unwrap();
    w.cmd_v();
    assert_eq!(w.named("Pasted image"), 2, "and again");
}

#[test]
fn a_copied_image_file_pastes_its_contents_even_when_the_clipboard_offers_a_filename_and_icon() {
    let mut w = Win::new();
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/app-icon/figcraft-48.png");
    *w.clip.borrow_mut() =
        Clip { file: Some(file.clone()), text: Some("figcraft-48.png".into()), image: Some((2, 2, vec![255; 16])), ..Clip::default() };
    w.cmd_v();
    let doc = w.app.session.doc().unwrap();
    assert_eq!(w.named("Pasted image"), 1);
    let stored = doc.images.values().next().expect("an image on the canvas");
    assert_eq!(stored.bytes().as_deref().map(Vec::as_slice), Some(std::fs::read(file).unwrap().as_slice()));
}

#[test]
fn cmd_v_fills_a_selected_oval_without_adding_a_layer() {
    let mut w = Win::new();
    let oval =
        NodeId(w.app.session.execute("shape.ellipse", &json!({"x": 200, "y": 100, "width": 120, "height": 80})).unwrap()["id"].as_u64().unwrap());
    let before = w.app.session.doc().unwrap().node_count();
    let original_fill = w.app.session.doc().unwrap().node(oval).unwrap().fills.clone();
    w.copy_image_elsewhere();
    w.cmd_v();

    let doc = w.app.session.doc().unwrap();
    let node = doc.node(oval).unwrap();
    assert_eq!(doc.node_count(), before);
    assert!(matches!(node.kind, figcraft_doc::NodeKind::Ellipse { .. }));
    // Added on top: the oval's own fill stays under it.
    assert_eq!(node.fills.len(), original_fill.len() + 1);
    assert_eq!(node.fills[..original_fill.len()], original_fill[..]);
    assert!(matches!(node.fills.last().unwrap().kind, figcraft_color::PaintKind::Image(_)));
    assert_eq!((node.width, node.height), (120.0, 80.0));
    assert_eq!(w.app.session.selection(), vec![oval]);
    let png = figcraft_engine::cmd::file::export_bytes(doc, &[oval], figcraft_doc::ExportFormat::Png, 1.0).unwrap();
    let pixels = image::load_from_memory(&png).unwrap().to_rgba8();
    assert_eq!(pixels.get_pixel(0, 0)[3], 0, "the picture stays inside the oval");
    assert_eq!(pixels.get_pixel(60, 40)[3], 255, "the oval contains the picture");

    w.app.session.undo().unwrap();
    assert_eq!(w.app.session.doc().unwrap().node(oval).unwrap().fills, original_fill);
}

#[test]
fn pasting_an_image_keeps_the_other_fills_variables() {
    let mut w = Win::new();
    let oval =
        NodeId(w.app.session.execute("shape.ellipse", &json!({"x": 200, "y": 100, "width": 120, "height": 80})).unwrap()["id"].as_u64().unwrap());
    w.app.session.execute("variable.createCollection", &json!({"name": "Theme"})).unwrap();
    w.app.session.execute("variable.create", &json!({"collection": "Theme", "name": "brand", "type": "color", "value": "#FF0000"})).unwrap();
    w.app.session.execute("variable.bind", &json!({"ids": [oval.0], "field": "fill", "variable": "brand"})).unwrap();
    assert!(!w.app.session.doc().unwrap().node(oval).unwrap().bound.is_empty());

    w.copy_image_elsewhere();
    w.cmd_v();
    let node = w.app.session.doc().unwrap().node(oval).unwrap();
    assert!(matches!(node.fills.last().unwrap().kind, figcraft_color::PaintKind::Image(_)));
    assert!(matches!(node.fills[0].kind, figcraft_color::PaintKind::Solid { .. }));
    assert!(!node.bound.is_empty(), "the colour fill under the image keeps its variable");
}

/// An image layer copied in FigCraft pastes as a layer, a selected shape or not.
#[test]
fn an_image_layer_copied_in_figcraft_pastes_as_a_layer() {
    let mut w = Win::new();
    w.copy_image_elsewhere();
    w.cmd_v();
    let source = w.app.session.selection()[0];
    crate::menus::invoke(&mut w.app, "edit.copy");

    let oval =
        NodeId(w.app.session.execute("shape.ellipse", &json!({"x": 200, "y": 100, "width": 120, "height": 80})).unwrap()["id"].as_u64().unwrap());
    let fills = w.app.session.doc().unwrap().node(oval).unwrap().fills.clone();
    let before = w.app.session.doc().unwrap().node_count();
    w.cmd_v();

    let doc = w.app.session.doc().unwrap();
    assert_eq!(doc.node_count(), before + 1);
    assert!(doc.contains(source));
    assert_eq!(doc.node(oval).unwrap().fills, fills);
    assert_ne!(w.app.session.selection(), vec![oval]);
    assert_eq!(w.clip.borrow().svg_reads, 0, "FigCraft's copy stays in the layer clipboard");
}

#[test]
fn text_pastes_once_from_its_paste_event() {
    let mut w = Win::new();
    *w.clip.borrow_mut() = Clip { text: Some("hello from another app".into()), ..Clip::default() };
    w.cmd_v();
    assert_eq!(w.texts(), 1, "the paste event pasted the text once");
    assert_eq!(w.clip.borrow().svg_reads, 0, "ordinary external text needs no SVG flavor");
    assert_eq!(w.rects(), 1);
}

#[test]
fn text_pastes_once_when_another_key_is_let_go_first() {
    let mut w = Win::new();
    *w.clip.borrow_mut() = Clip { text: Some("hello".into()), ..Clip::default() };
    // Cmd+A then Cmd+V typed fast: A comes up after V went down.
    w.frame(vec![key(Key::A, true, CMD)]);
    w.frame(vec![Event::Paste("hello".into())]);
    w.frame(vec![key(Key::A, false, CMD)]);
    w.frame(vec![key(Key::V, false, CMD)]);
    w.frame(vec![]);
    assert_eq!(w.texts(), 1);
    assert_eq!(w.rects(), 1);
}

#[test]
fn a_v_press_consumed_elsewhere_does_not_paste() {
    let mut w = Win::new();
    w.copy_image_elsewhere();
    w.frame_with(vec![key(Key::V, true, Modifiers::NONE)], true);
    w.frame(vec![key(Key::V, false, Modifiers::NONE)]);
    w.frame(vec![]);
    assert_eq!(w.named("Pasted image"), 0);
}

#[test]
fn the_browser_sequence_pastes_once() {
    let mut w = Win::new();
    w.copy_image_elsewhere();
    w.frame(vec![key(Key::V, true, CMD)]);
    w.frame(vec![key(Key::V, false, CMD)]);
    w.frame(vec![]);
    assert_eq!(w.named("Pasted image"), 1);
}

#[test]
fn v_alone_pastes_nothing() {
    let mut w = Win::new();
    w.copy_image_elsewhere();
    w.frame(vec![key(Key::V, true, Modifiers::NONE)]);
    w.frame(vec![key(Key::V, false, Modifiers::NONE)]);
    assert_eq!(w.named("Pasted image"), 0);
}

#[test]
fn a_paste_event_from_another_key_does_not_block_the_next_cmd_v() {
    let mut w = Win::new();
    *w.clip.borrow_mut() = Clip { text: Some("text".into()), ..Clip::default() };
    // Shift+Insert on Windows.
    w.frame(vec![Event::Paste("text".into())]);
    w.frame(vec![key(Key::Insert, false, Modifiers::SHIFT)]);
    w.app.session.execute("select.none", &json!({})).unwrap();
    w.copy_image_elsewhere();
    w.cmd_v();
    assert_eq!(w.named("Pasted image"), 1);
}

#[test]
fn a_v_press_lost_to_another_window_does_not_block_the_next_cmd_v() {
    let mut w = Win::new();
    w.copy_image_elsewhere();
    w.frame(vec![key(Key::V, true, Modifiers::NONE), Event::WindowFocused(false)]);
    w.frame(vec![Event::WindowFocused(true)]);
    w.cmd_v();
    assert_eq!(w.named("Pasted image"), 1);
}

#[test]
fn v_held_while_the_window_was_away_pastes_nothing_on_release() {
    let mut w = Win::new();
    w.copy_image_elsewhere();
    // Pressed in another window: only the focus and the release arrive here.
    w.frame(vec![Event::WindowFocused(true)]);
    w.frame(vec![key(Key::V, false, Modifiers::NONE)]);
    w.frame(vec![]);
    assert_eq!(w.named("Pasted image"), 0);
    w.cmd_v();
    assert_eq!(w.named("Pasted image"), 1, "the next Cmd+V still pastes");
}

#[test]
fn cmd_v_in_a_panel_field_does_not_paste_on_the_canvas() {
    let mut w = Win::new();
    w.copy_image_elsewhere();
    w.frame(vec![]);
    w.app.field_focus = true;
    w.frame(vec![key(Key::V, false, CMD)]);
    w.frame(vec![]);
    assert_eq!(w.named("Pasted image"), 0);
}

#[test]
fn paste_here_prefers_a_newer_image_over_copied_layers() {
    let mut w = Win::new();
    w.app.session.execute("select.all", &json!({})).unwrap();
    crate::menus::invoke(&mut w.app, "edit.copy");
    assert!(!w.app.session.clipboard.nodes.is_empty(), "layers copied");
    w.app.session.execute("select.none", &json!({})).unwrap();
    w.copy_image_elsewhere();
    let at = Pos2::new(900.0, 600.0);
    for pressed in [true, false] {
        w.frame(vec![
            Event::PointerMoved(at),
            Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Modifiers::NONE },
        ]);
    }
    w.frame(vec![]);
    let item = crate::live_tests::text_center(&w.shapes, "Paste here");
    for pressed in [true, false] {
        w.frame(vec![
            Event::PointerMoved(item),
            Event::PointerButton { pos: item, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE },
        ]);
    }
    w.frame(vec![]);
    assert_eq!(w.named("Pasted image"), 1, "the newer image was pasted");
    assert_eq!(w.rects(), 1, "not the copied rectangle");
    let p = w.app.to_page(at);
    let doc = w.app.session.doc().unwrap();
    let img = doc.nodes().find(|n| n.name == "Pasted image").unwrap();
    let b = doc.world_bounds(img.id).unwrap();
    assert!((b.x0 - p.x).abs() < 0.01 && (b.y0 - p.y).abs() < 0.01, "top-left where the menu opened: {b:?} vs {p:?}");
}

#[test]
fn shift_cmd_v_pastes_over_the_selection_whatever_the_clipboard_holds() {
    for held in HELD {
        let mut w = Win::new();
        let (_, b) = w.copy_a_select_b(held);
        w.chord(CMD.plus(Modifiers::SHIFT));
        assert_eq!(w.rects_besides(b), [(10, 10), (400, 250)], "{held:?}: A's copy at B's top-left, nothing else");
        assert_eq!(w.texts(), 0, "{held:?}: no text pasted");
        assert_eq!(w.named("Pasted image"), 0, "{held:?}: no image pasted");
    }
}

#[test]
fn alt_cmd_v_pastes_properties_whatever_the_clipboard_holds() {
    for held in HELD {
        let mut w = Win::new();
        let (_, b) = w.copy_a_select_b(held);
        w.chord(CMD.plus(Modifiers::ALT));
        assert_eq!(w.fill(b), "#E53935", "{held:?}: B took A's fill");
        assert_eq!(w.rects_besides(b), [(10, 10)], "{held:?}: no layer pasted");
        assert_eq!(w.texts(), 0, "{held:?}: no text pasted");
        assert_eq!(w.named("Pasted image"), 0, "{held:?}: no image pasted");
    }
}

#[test]
fn a_chord_let_go_within_one_frame_still_reads_its_modifiers() {
    let mut w = Win::new();
    let (_, b) = w.copy_a_select_b(Held::Text);
    let m = CMD.plus(Modifiers::SHIFT);
    w.frame(vec![
        Event::ModifiersChanged(m),
        key(Key::V, true, m),
        Event::Paste("hello from another app".into()),
        key(Key::V, false, m),
        Event::ModifiersChanged(Modifiers::NONE),
    ]);
    w.frame(vec![]);
    assert_eq!(w.rects_besides(b), [(10, 10), (400, 250)]);
    assert_eq!(w.texts(), 0);
}

#[test]
fn cmd_let_go_before_v_still_pastes_over() {
    let mut w = Win::new();
    let (_, b) = w.copy_a_select_b(Held::Image);
    let m = CMD.plus(Modifiers::SHIFT);
    w.frame(vec![Event::ModifiersChanged(m), key(Key::V, true, m)]);
    w.frame(vec![Event::ModifiersChanged(Modifiers::SHIFT)]);
    w.frame(vec![key(Key::V, false, Modifiers::SHIFT)]);
    w.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
    assert_eq!(w.rects_besides(b), [(10, 10), (400, 250)], "pasted over, not flipped or a plain paste");
    assert_eq!(w.named("Pasted image"), 0);
}

#[test]
fn a_held_chord_pastes_over_once() {
    let mut w = Win::new();
    let (_, b) = w.copy_a_select_b(Held::Text);
    let m = CMD.plus(Modifiers::SHIFT);
    w.frame(vec![Event::ModifiersChanged(m), key(Key::V, true, m)]);
    // Auto-repeat: the browser sends a paste event for every repeated press.
    for _ in 0..3 {
        w.frame(vec![Event::Key { key: Key::V, physical_key: Some(Key::V), pressed: true, repeat: true, modifiers: m }]);
        w.frame(vec![Event::Paste("hello from another app".into())]);
    }
    w.frame(vec![key(Key::V, false, m)]);
    w.frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
    assert_eq!(w.rects_besides(b), [(10, 10), (400, 250)]);
    assert_eq!(w.texts(), 0);
}

#[test]
fn shift_insert_still_pastes_text() {
    let mut w = Win::new();
    let (_, b) = w.copy_a_select_b(Held::Text);
    w.frame(vec![Event::ModifiersChanged(Modifiers::SHIFT), Event::Paste("hello from another app".into())]);
    w.frame(vec![key(Key::Insert, false, Modifiers::SHIFT), Event::ModifiersChanged(Modifiers::NONE)]);
    assert_eq!(w.texts(), 1);
    assert_eq!(w.rects_besides(b), [(10, 10)]);
}

#[test]
fn cmd_v_after_a_paste_chord_is_a_plain_paste_again() {
    let mut w = Win::new();
    let (_, b) = w.copy_a_select_b(Held::Text);
    w.chord(CMD.plus(Modifiers::SHIFT));
    w.chord(CMD);
    assert_eq!(w.texts(), 1, "the text was pasted by the plain Cmd+V");
    assert_eq!(w.rects_besides(b), [(10, 10), (400, 250)], "Shift+Cmd+V pasted over once");
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xEDB8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn retina_screenshot(width: u32, height: u32) -> Vec<u8> {
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(width, height).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let png = png.into_inner();
    let after_header = 8 + 8 + 13 + 4;
    let mut chunk = b"pHYs".to_vec();
    chunk.extend(5669u32.to_be_bytes());
    chunk.extend(5669u32.to_be_bytes());
    chunk.push(1);
    let mut out = png[..after_header].to_vec();
    out.extend(9u32.to_be_bytes());
    out.extend(&chunk);
    out.extend(crc32(&chunk).to_be_bytes());
    out.extend(&png[after_header..]);
    out
}

#[test]
fn a_retina_screenshot_on_the_clipboard_pastes_at_its_point_size_centred() {
    let mut w = Win::new();
    *w.clip.borrow_mut() = Clip { png: Some(retina_screenshot(800, 600)), image: Some((2, 2, vec![255; 16])), ..Clip::default() };
    w.cmd_v();
    let doc = w.app.session.doc().unwrap();
    let pasted = doc.nodes().find(|n| n.name == "Pasted image").expect("pasted");
    assert_eq!((pasted.width, pasted.height), (400.0, 300.0), "points, not the 800 x 600 pixels");
    let view = &w.app.session.ds().unwrap().view;
    let at = doc.world_bounds(pasted.id).unwrap();
    assert_eq!((at.x0, at.y0), ((view.cx - 200.0).round(), (view.cy - 150.0).round()));
}

#[test]
fn a_paste_scaled_to_the_zoom_level_stays_centred() {
    let image = || Clip { image: Some((20, 10, vec![255; 800])), ..Clip::default() };
    let svg = || Clip {
        text: Some(r#"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10"/></svg>"#.into()),
        ..Clip::default()
    };
    for (name, clip) in [("Pasted image", image()), ("Pasted SVG", svg())] {
        for zoom in [0.5, 128.0] {
            let mut w = Win::new();
            w.app.session.execute("pref.importAssetsAtZoom", &json!({"on": true})).unwrap();
            let view = &mut w.app.session.ds_mut().unwrap().view;
            (view.zoom, view.cx, view.cy) = (zoom, 0.5, 0.5);
            *w.clip.borrow_mut() = Clip { image: clip.image.clone(), text: clip.text.clone(), ..Clip::default() };
            w.cmd_v();
            let doc = w.app.session.doc().unwrap();
            let pasted = doc.nodes().find(|n| n.name == name).expect("pasted");
            let at = doc.world_bounds(pasted.id).unwrap();
            assert_eq!((at.width() * zoom, at.height() * zoom), (20.0, 10.0), "{name}: its size on the screen at {zoom}");
            let off = (at.center() - figcraft_geom::Point::new(0.5, 0.5)) * zoom;
            assert!(off.hypot() < 1.0, "{name} at {zoom}: off by {off:?} on the screen");
        }
    }
}

#[test]
fn an_unreadable_png_on_the_clipboard_falls_back_to_the_decoded_image() {
    let mut w = Win::new();
    *w.clip.borrow_mut() = Clip { png: Some(b"\x89PNG\r\n\x1a\nnot an image".to_vec()), image: Some((2, 2, vec![255; 16])), ..Clip::default() };
    w.cmd_v();
    let doc = w.app.session.doc().unwrap();
    let pasted = doc.nodes().find(|n| n.name == "Pasted image").expect("pasted from the decoded image");
    assert_eq!((pasted.width, pasted.height), (2.0, 2.0));
}

#[test]
fn a_clipboard_png_past_the_byte_limit_falls_back_to_the_decoded_image() {
    let mut w = Win::new();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(4, 4).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let mut png = png.into_inner();
    png.resize(crate::MAX_CLIPBOARD_PNG_BYTES + 1, 0);
    *w.clip.borrow_mut() = Clip { png: Some(png), image: Some((2, 2, vec![255; 16])), ..Clip::default() };
    w.cmd_v();
    let doc = w.app.session.doc().unwrap();
    let pasted = doc.nodes().find(|n| n.name == "Pasted image").expect("pasted from the decoded image");
    assert_eq!((pasted.width, pasted.height), (2.0, 2.0));
}

#[test]
fn a_clipboard_png_with_a_cut_off_body_falls_back_to_the_decoded_image() {
    let mut w = Win::new();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbaImage::new(4, 4).write_to(&mut png, image::ImageFormat::Png).unwrap();
    let png = png.into_inner();
    let cut_off = png[..png.len() - 20].to_vec();
    assert_eq!(image::ImageReader::new(std::io::Cursor::new(&cut_off)).with_guessed_format().unwrap().into_dimensions().unwrap(), (4, 4));
    *w.clip.borrow_mut() = Clip { png: Some(cut_off), image: Some((2, 2, vec![255; 16])), ..Clip::default() };
    w.cmd_v();
    let doc = w.app.session.doc().unwrap();
    let pasted = doc.nodes().find(|n| n.name == "Pasted image").expect("pasted from the decoded image");
    assert_eq!((pasted.width, pasted.height), (2.0, 2.0));
}

/// SVG code copied in an editor or a web page often comes with a picture of it on the clipboard:
/// the code wins and pastes as editable layers, not as a flat image (#2195).
#[test]
fn svg_code_copied_with_a_picture_of_it_pastes_as_vectors() {
    let vectors = |w: &Win| w.app.session.doc().unwrap().nodes().filter(|n| matches!(n.kind, figcraft_doc::NodeKind::Vector { .. })).count();
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24"><path d="M0 0H24V24Z" fill="#f00"/></svg>"##;
    for (image, png) in [(Some((2, 2, vec![255; 16])), None), (None, Some(retina_screenshot(48, 48)))] {
        let mut w = Win::new();
        *w.clip.borrow_mut() = Clip { text: Some(svg.into()), image, png, ..Clip::default() };
        let before = vectors(&w);
        w.cmd_v();
        assert_eq!(w.named("Pasted image"), 0, "the picture beside the code is not what pastes");
        assert!(vectors(&w) > before, "the code's path pastes as a vector");
    }
}

/// Tab-indented SVG code pasted on a board imports as vectors: its tabs don't make it a table (#2195).
#[test]
fn tab_indented_svg_code_on_a_board_pastes_as_vectors() {
    let vectors = |w: &Win| w.app.session.doc().unwrap().nodes().filter(|n| matches!(n.kind, figcraft_doc::NodeKind::Vector { .. })).count();
    let svg = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\">\n\t<path d=\"M0 0H24V24Z\" fill=\"#f00\"/>\n\t<path d=\"M0 0H12V12Z\" fill=\"#00f\"/>\n</svg>\n";
    assert!(figcraft_engine::board_table::spreadsheet_cells(svg).is_some(), "the markup alone reads as cells");
    let mut w = Win::new();
    w.app.session.execute("file.newBoard", &json!({})).unwrap();
    w.frame(vec![]);
    *w.clip.borrow_mut() = Clip { text: Some(svg.into()), image: Some((2, 2, vec![255; 16])), ..Clip::default() };
    let before = vectors(&w);
    w.cmd_v();
    assert_eq!(w.named("Pasted image"), 0, "the picture beside the code is not what pastes");
    assert!(vectors(&w) > before, "the code's paths paste as vectors, not as a table");
}

/// Markup cut off part way: it starts like SVG but doesn't import.
const BROKEN_SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"24\" height=\"24\">\n\t<path d=\"M0 0H24V24Z\"/>\n\t<path d=";

/// SVG code that doesn't import leaves the picture beside it to paste, without an error (#2195).
#[test]
fn broken_svg_code_copied_with_a_picture_pastes_the_picture() {
    let mut w = Win::new();
    *w.clip.borrow_mut() = Clip { text: Some(BROKEN_SVG.into()), image: Some((2, 2, vec![255; 16])), ..Clip::default() };
    w.cmd_v();
    assert_eq!(w.named("Pasted image"), 1, "the picture pastes when the code doesn't import");
    assert!(w.app.ui.last_error.is_none(), "no error for the code: {:?}", w.app.ui.last_error);
}

/// Tab-indented SVG code that doesn't import still makes the table its cells read as on a board (#2195).
#[test]
fn broken_tab_indented_svg_code_on_a_board_still_makes_a_table() {
    assert!(figcraft_engine::board_table::spreadsheet_cells(BROKEN_SVG).is_some(), "the markup reads as cells");
    let tables = |w: &Win| w.app.session.doc().unwrap().nodes().filter(|n| n.board == Some(figcraft_doc::BoardItem::Table)).count();
    let mut w = Win::new();
    w.app.session.execute("file.newBoard", &json!({})).unwrap();
    w.frame(vec![]);
    *w.clip.borrow_mut() = Clip { text: Some(BROKEN_SVG.into()), ..Clip::default() };
    w.cmd_v();
    assert_eq!(tables(&w), 1, "the cells make a table when the code doesn't import");
    assert!(w.app.ui.last_error.is_none(), "no error for the code: {:?}", w.app.ui.last_error);
}

/// Generated here from an original deterministic pixel pattern. Its data URI crosses craft-ui's
/// text-field limit in the middle of the image rather than in ignorable whitespace.
#[test]
fn a_multi_megabyte_svg_paste_keeps_the_raster_and_its_pattern_fill() {
    use base64::Engine as _;
    use figcraft_color::PaintKind;
    let mut seed = 19u32;
    let raster = image::RgbImage::from_fn(1024, 640, |_, _| {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        let [red, green, blue, _] = seed.to_le_bytes();
        image::Rgb([red, green, blue])
    });
    let mut png = std::io::Cursor::new(Vec::new());
    raster.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let png = png.into_inner();
    let data = base64::engine::general_purpose::STANDARD.encode(&png);
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="160" height="50">
        <defs><image id="sample" width="1024" height="640" xlink:href="data:image/png;base64,{data}"/>
        <pattern id="tile" width="1" height="1" patternContentUnits="objectBoundingBox">
        <use xlink:href="#sample" transform="translate(-0.25,0) scale(0.001953125 0.0015625)"/></pattern></defs>
        <use transform="scale(0.078125)" xlink:href="#sample"/>
        <rect id="patterned" x="80" width="80" height="50" fill="url(#tile)"/></svg>"##
    );
    assert!(svg.len() > 2_500_000);
    let mut w = Win::new();
    // Only the OS event supplies the source. A second clipboard read cannot repair it.
    w.frame(vec![Event::Paste(svg)]);
    let doc = w.app.session.doc().unwrap();
    let mut images = doc.nodes().flat_map(|n| &n.fills).filter_map(|p| match &p.kind {
        PaintKind::Image(fill) => doc.images.get(&fill.image)?.bytes(),
        _ => None,
    });
    assert_eq!(images.by_ref().filter(|bytes| bytes.as_slice() == png).count(), 2, "direct and pattern instances keep the original image");
    let patterned = doc.nodes().find(|n| n.name == "patterned").expect("editable rectangle");
    let PaintKind::Image(fill) = &patterned.fills[0].kind else { panic!("source image fill") };
    let crop = fill.crop.expect("the tile crops its wider source");
    assert!((crop[0] - 0.5).abs() < 1e-4 && (crop[4] - 0.125).abs() < 1e-4, "the source is cropped to its intended bounds: {crop:?}");
    assert_eq!(w.clip.borrow().svg_reads, 0);
}

#[test]
fn a_cut_off_external_svg_can_be_completed_from_its_native_or_html_flavor() {
    let prefix = r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="12">
<rect id="cut"#;
    let full = format!("{prefix}out\" width=\"16\" height=\"12\"/></svg>");
    let html_full = full.replace('\n', "\r\n");
    for native in [false, true] {
        let mut w = Win::new();
        *w.clip.borrow_mut() = Clip {
            text: Some(prefix.into()),
            svg: native.then(|| full.clone()),
            html: (!native).then(|| format!("<html><body><!--StartFragment-->{html_full}<!--EndFragment--></body></html>")),
            image: Some((2, 2, vec![255; 16])),
            ..Clip::default()
        };
        w.cmd_v();
        assert_eq!(w.named("cutout"), 1);
        assert_eq!(w.named("Pasted image"), 0);
    }
}

#[test]
fn incomplete_svg_does_not_take_an_unrelated_drawing_from_html() {
    let mut w = Win::new();
    *w.clip.borrow_mut() = Clip {
        text: Some(BROKEN_SVG.into()),
        html: Some(r#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect id="unrelated" width="8" height="8"/></svg>"#.into()),
        image: Some((2, 2, vec![255; 16])),
        ..Clip::default()
    };
    w.cmd_v();
    assert_eq!(w.named("unrelated"), 0);
    assert_eq!(w.named("Pasted image"), 1);
}

#[test]
fn an_oversized_css_event_reaches_its_final_declaration_on_the_design_canvas() {
    let mut w = Win::new();
    let padding = " ".repeat(craft_ui::runtime::egui::input::INPUT_TEXT_LIMIT);
    let css = format!("/* Swatch */\nwidth: 93px;\n/*{padding}*/\nheight: 41px;\nbackground-color: #126341;");
    w.frame(vec![Event::Paste(css)]);
    let doc = w.app.session.doc().unwrap();
    let swatch = doc.nodes().find(|n| n.name == "Swatch").expect("pasted CSS layer");
    assert_eq!((swatch.width, swatch.height), (93.0, 41.0));
    assert_eq!(w.texts(), 0);
}

#[test]
fn a_child_selector_keeps_the_full_css_event() {
    let mut w = Win::new();
    let padding = " ".repeat(craft_ui::runtime::egui::input::INPUT_TEXT_LIMIT);
    w.frame(vec![Event::Paste(format!(".card > .title {{ width:20px;{padding}height:43px; }}"))]);
    let doc = w.app.session.doc().unwrap();
    let title = doc.nodes().find(|n| n.name == ".card > .title").expect("pasted CSS layer");
    assert_eq!((title.width, title.height), (20., 43.));
    assert_eq!(w.texts(), 0);
}

#[test]
fn same_prefix_canvas_pastes_keep_their_own_full_document() {
    let mut w = Win::new();
    let limit = craft_ui::runtime::egui::input::INPUT_TEXT_LIMIT;
    let mut prefix = String::from("opacity: .5; width: 20px;");
    prefix.push_str(&" ".repeat(limit - prefix.len()));
    let full = format!("{prefix}height: 43px;");
    w.frame(vec![Event::Paste(prefix), Event::Paste(full)]);
    let heights: Vec<_> = w.app.session.doc().unwrap().nodes().filter(|n| n.name == "CSS layer").map(|n| n.height as u32).collect();
    assert_eq!(heights, [100, 43]);
}

#[test]
fn invalid_css_beyond_the_field_limit_stays_text() {
    let mut w = Win::new();
    let padding = " ".repeat(craft_ui::runtime::egui::input::INPUT_TEXT_LIMIT);
    w.frame(vec![Event::Paste(format!("width: 20px;{padding}not-a-declaration"))]);
    assert_eq!(w.named("CSS layer"), 0);
    assert_eq!(w.texts(), 1);
}

#[test]
fn an_oversized_svg_ignored_by_a_field_cannot_complete_a_later_paste() {
    let mut w = Win::new();
    let padding = " ".repeat(craft_ui::runtime::egui::input::INPUT_TEXT_LIMIT);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="12"><!--{padding}--><rect id="deferred" width="16" height="12"/></svg>"#
    );
    let prefix = svg[..craft_ui::runtime::egui::input::INPUT_TEXT_LIMIT].to_owned();
    w.app.field_focus = true;
    w.frame(vec![Event::Paste(svg)]);
    assert_eq!(w.named("deferred"), 0);
    w.frame(vec![]);
    w.frame(vec![Event::Paste(prefix)]);
    assert_eq!(w.named("deferred"), 0, "the field's full source expired with its input pass");
    assert!(w.app.ui.last_error.is_some(), "a later canvas paste sees only its own broken SVG");
}

#[test]
fn a_damaged_svg_in_dev_mode_never_reads_the_repair_flavor() {
    let mut w = Win::new();
    w.app.ui.right_tab = crate::RightTab::Inspect;
    w.frame(vec![Event::Paste(BROKEN_SVG.into())]);
    assert_eq!(w.clip.borrow().svg_reads, 0);
    assert!(w.app.ui.toast.as_ref().is_some_and(|(s, _)| s.contains("Developer Mode")));
}

#[test]
fn native_cut_and_paste_preserves_a_tree_too_deep_for_svg() {
    use figcraft_doc::{Node, NodeKind};
    let mut w = Win::new();
    let doc = w.app.session.doc_mut().unwrap();
    let root = doc.alloc_id();
    doc.insert(Node::new(root, NodeKind::Frame, "Deep cut", 4., 4.), doc.pages[0], None).unwrap();
    let mut parent = root;
    for _ in 0..=figcraft_render::MAX_EXPORT_DEPTH {
        let id = doc.alloc_id();
        doc.insert(Node::new(id, NodeKind::Frame, "Level", 4., 4.), parent, None).unwrap();
        parent = id;
    }
    w.app.session.execute("select.set", &json!({"ids":[root.0]})).unwrap();
    crate::menus::invoke(&mut w.app, "edit.cut");
    assert!(!w.app.session.doc().unwrap().contains(root));
    assert!(w.clip.borrow().text.as_deref().unwrap().starts_with("figcraft://clipboard/"));
    w.cmd_v();
    assert_eq!(w.named("Deep cut"), 1);
    assert_eq!(w.named("Level"), figcraft_render::MAX_EXPORT_DEPTH + 1);
}
