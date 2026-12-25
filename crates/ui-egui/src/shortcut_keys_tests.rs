//! The documented shortcuts the keymap table can't check by lookup alone, driven through egui
//! headless: arrows pan with nothing selected, the keyboard box selection key and Cmd/Ctrl+arrows
//! drawing it out, list indentation while editing text, symbols another keyboard layout types with
//! Shift, the presentation keys (Space and N forward, C comments, F full screen), Alt+R for the
//! rotation origin, Enter placing a shape with its tool chosen, Cmd/Ctrl+= and - zooming the
//! canvas, not the interface, Shift+Cmd/Ctrl+' saying whether it snaps to the pixel grid, and the
//! other View toggles saying their state while actions with nothing selected stay quiet.

use egui::{Event, Key, Modifiers, ViewportCommand, ViewportId};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use figcraft_engine::keymap::Platform;
use serde_json::json;

use crate::layers_drag_tests::Ui;

fn id(v: serde_json::Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

fn press_with(u: &mut Ui, key: Key, physical_key: Option<Key>, modifiers: Modifiers) -> egui::FullOutput {
    let ev = |pressed| Event::Key { key, physical_key, pressed, repeat: false, modifiers };
    u.frame_with(vec![ev(true), ev(false)], modifiers)
}

pub(crate) fn press(u: &mut Ui, key: Key, modifiers: Modifiers) -> egui::FullOutput {
    press_with(u, key, None, modifiers)
}

/// Cmd on macOS, Ctrl elsewhere, as egui reports it.
pub(crate) fn cmd() -> Modifiers {
    if crate::shortcuts::platform() == Platform::Mac { Modifiers::MAC_CMD | Modifiers::COMMAND } else { Modifiers::CTRL | Modifiers::COMMAND }
}

fn view(u: &Ui) -> (f64, f64, f64) {
    let v = &u.app.session.ds().unwrap().view;
    (v.cx, v.cy, v.zoom)
}

#[test]
fn arrows_pan_the_view_when_nothing_is_selected() {
    let mut s = Session::new();
    let r = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap());
    let mut u = Ui::new(s);
    u.app.run("select.set", json!({"ids": []}));
    u.app.run("view.set", json!({"zoom": 2.0, "cx": 0, "cy": 0}));
    press(&mut u, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(view(&u), (32.0, 0.0, 2.0), "64 screen pixels at 200% are 32 document pixels");
    press(&mut u, Key::ArrowUp, Modifiers::SHIFT);
    assert_eq!(view(&u), (32.0, -160.0, 2.0), "Shift: 320 screen pixels, 160 document pixels");
    // With a selection the arrows nudge it and the view stays.
    u.app.run("select.set", json!({"ids": [r]}));
    press(&mut u, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(view(&u), (32.0, -160.0, 2.0));
    assert_eq!(u.app.session.doc().unwrap().world_bounds(r).unwrap().x0, 1.0);
}

/// With a shape or frame tool chosen and nothing selected, the arrows show the placement crosshair
/// in the middle of the view and move it (Shift: the large nudge) instead of panning, and Enter
/// places the object there (Accessibility at Figma, #1839).
#[test]
fn arrows_show_and_move_the_placement_crosshair_with_a_shape_tool() {
    let mut u = Ui::new(Session::new());
    u.app.run("select.set", json!({"ids": []}));
    u.app.run("view.set", json!({"zoom": 2.0, "cx": 100, "cy": 50}));
    u.app.run("tool.rectangle", json!({}));
    press(&mut u, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(view(&u), (100.0, 50.0, 2.0), "no pan: the crosshair shows instead");
    assert_eq!(u.app.session.tool.place_at.map(|p| (p.x, p.y)), Some((100.0, 50.0)), "in the middle of the view");
    press(&mut u, Key::ArrowDown, Modifiers::SHIFT);
    assert_eq!(u.app.session.tool.place_at.map(|p| (p.x, p.y)), Some((100.0, 60.0)), "moved by the large nudge");
    press(&mut u, Key::Enter, Modifiers::NONE);
    let sel = u.app.session.selection();
    let b = u.app.session.doc().unwrap().world_bounds(sel[0]).unwrap();
    assert_eq!((b.center().x, b.center().y), (100.0, 60.0), "placed at the crosshair");
    assert!(u.app.session.tool.place_at.is_none(), "which goes with the placement");
    assert_eq!(view(&u), (100.0, 50.0, 2.0));
}

#[test]
fn keyboard_box_selection_key_and_cmd_arrows() {
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap();
    let mut u = Ui::new(s);
    // Alt+Space on macOS, Ctrl+Space on Windows and Linux (Alt+Space is the window menu there).
    let m = if crate::shortcuts::platform() == Platform::Mac { Modifiers::ALT } else { cmd() };
    press(&mut u, Key::Space, m);
    let b = u.app.ui.key_box.expect("the box shows");
    let toast = u.app.ui.toast.clone().map(|t| t.0).unwrap_or_default();
    let cmd_arrows = format!("{}+arrows", crate::toolbar::pretty_shortcut("Cmd"));
    assert!(toast.contains("Shift+arrows") && toast.contains(&cmd_arrows), "the toast names both ways to size it: {toast}");
    let zoom = view(&u).2;
    press(&mut u, Key::ArrowRight, cmd());
    let grown = u.app.ui.key_box.unwrap();
    assert_eq!((grown[0], grown[2]), (b[0], b[2] + 10.0 / zoom), "Cmd/Ctrl+arrows draw the box out");
    press(&mut u, Key::ArrowRight, cmd() | Modifiers::SHIFT);
    assert_eq!(u.app.ui.key_box.unwrap()[2], grown[2] + 50.0 / zoom, "with Shift farther");
    press(&mut u, Key::ArrowRight, Modifiers::NONE);
    assert_eq!(u.app.ui.key_box.unwrap()[0], b[0] + 10.0 / zoom, "plain arrows move it");
    press(&mut u, Key::Escape, Modifiers::NONE);
    assert!(u.app.ui.key_box.is_none());
}

#[test]
fn cmd_brackets_indent_lists_while_editing() {
    let mut s = Session::new();
    let t = id(s.execute("text.create", &json!({"text": "One", "x": 0, "y": 0})).unwrap());
    s.execute("select.set", &json!({"ids": [t]})).unwrap();
    let mut u = Ui::new(s);
    press(&mut u, Key::Enter, Modifiers::NONE);
    press(&mut u, Key::Num8, cmd() | Modifiers::SHIFT);
    let indent = |u: &Ui| u.app.session.doc().unwrap().node(t).unwrap().kind.text().unwrap().para_list(0).indent;
    assert_eq!(indent(&u), 0);
    press(&mut u, Key::CloseBracket, cmd());
    assert_eq!(indent(&u), 1, "Cmd/Ctrl+] nests the item");
    press(&mut u, Key::OpenBracket, cmd());
    assert_eq!(indent(&u), 0, "Cmd/Ctrl+[ moves it out");
    assert!(u.app.session.ds().unwrap().text_edit.is_some(), "still editing");
}

#[test]
fn symbols_typed_with_shift_on_other_layouts_count_without_it() {
    let mut s = Session::new();
    let f = id(s.execute("node.create", &json!({"type": "frame", "x": 0, "y": 0, "width": 100, "height": 100})).unwrap());
    let r = id(s.execute("node.create", &json!({"type": "rectangle", "parent": f, "x": 10, "y": 10, "width": 10, "height": 10})).unwrap());
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = Ui::new(s);
    // `\` typed as Shift+7 (the key's own symbol differs): Select parent, as `\` on a US keyboard.
    press_with(&mut u, Key::Backslash, Some(Key::Num7), Modifiers::SHIFT);
    assert_eq!(u.app.session.selection(), vec![f]);
    // On the key that is `\` everywhere, Shift+\ stays another chord (unbound).
    u.app.run("select.set", json!({"ids": [r]}));
    press_with(&mut u, Key::Backslash, Some(Key::Backslash), Modifiers::SHIFT);
    assert_eq!(u.app.session.selection(), vec![r]);
}

#[test]
fn presentation_keys() {
    let mut s = Session::new();
    let a = id(s.execute("node.create", &json!({"type": "frame", "name": "A", "x": 0, "y": 0, "width": 300, "height": 200})).unwrap());
    let b = id(s.execute("node.create", &json!({"type": "frame", "name": "B", "x": 400, "y": 0, "width": 300, "height": 200})).unwrap());
    let mut u = Ui::new(s);
    u.app.run("proto.present", json!({"start": a}));
    u.frame(vec![]);
    let current = |u: &Ui| u.app.inspect()["presenter"]["current"].clone();
    assert_eq!(current(&u), json!(a));
    press(&mut u, Key::N, Modifiers::NONE);
    assert_eq!(current(&u), json!(b), "N: next frame");
    press(&mut u, Key::ArrowLeft, Modifiers::NONE);
    assert_eq!(current(&u), json!(a));
    press(&mut u, Key::Space, Modifiers::NONE);
    assert_eq!(current(&u), json!(b), "Space: next frame");
    let out = press(&mut u, Key::F, Modifiers::NONE);
    let cmds = out.viewport_output.get(&ViewportId::ROOT).map(|v| v.commands.clone()).unwrap_or_default();
    assert!(cmds.contains(&ViewportCommand::Fullscreen(true)), "F: full screen, {cmds:?}");
    let comments = u.app.ui.present_view.comments;
    press(&mut u, Key::C, Modifiers::NONE);
    assert_eq!(u.app.ui.present_view.comments, !comments, "C: comments");
    assert!(u.app.ui.present.is_some(), "still presenting");
}

#[test]
fn multiplayer_cursors_key_hides_and_shows_others_cursors() {
    use crate::live_tests::{Harness, cursor};
    use figcraft_engine::live::Event as LiveEvent;
    let (mut h, _) = Harness::new();
    h.frames(3);
    h.joined();
    let page = h.page();
    h.send(vec![LiveEvent::Presence(1, cursor(page, 400.0, 300.0))]);
    h.frames(2);
    assert_eq!(h.app.ui.live.shown(), vec![1], "Hana's cursor shows");
    let m =
        if crate::shortcuts::platform() == Platform::Mac { Modifiers::ALT | Modifiers::MAC_CMD | Modifiers::COMMAND } else { Modifiers::ALT | cmd() };
    let ev = |pressed| Event::Key { key: Key::Backslash, physical_key: None, pressed, repeat: false, modifiers: m };
    h.frame(vec![ev(true), ev(false)]);
    h.frames(1);
    assert!(h.app.ui.live.shown().is_empty(), "Alt+Cmd+backslash hides it");
    h.app.run("view.multiplayerCursors", json!({}));
    h.frames(2);
    assert_eq!(h.app.ui.live.shown(), vec![1], "and shows it again");
}

#[test]
fn alt_r_shows_the_rotation_origin_and_escape_hides_it() {
    let mut s = Session::new();
    let r = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap());
    s.execute("select.set", &json!({"ids": [r]})).unwrap();
    let mut u = Ui::new(s);
    press(&mut u, Key::R, Modifiers::ALT);
    let at = u.app.session.ds().unwrap().origin_handle().expect("Alt+R shows the origin");
    assert!((at.x - 20.0).abs() < 1e-9 && (at.y - 20.0).abs() < 1e-9, "{at:?}");
    assert_eq!(u.app.session.tool.tool, figcraft_engine::ToolId::Move, "R alone would pick the Rectangle tool");
    press(&mut u, Key::Escape, Modifiers::NONE);
    assert!(u.app.session.ds().unwrap().origin_handle().is_none());
    assert_eq!(u.app.session.selection(), vec![r], "the first Escape only hides it");
    press(&mut u, Key::R, Modifiers::ALT);
    press(&mut u, Key::R, Modifiers::ALT);
    assert!(u.app.session.ds().unwrap().origin_handle().is_none(), "Alt+R again hides it too");
}

#[test]
fn enter_with_a_shape_tool_places_one_in_the_middle_of_the_view() {
    let mut u = Ui::new(Session::new());
    u.app.run("view.set", json!({"zoom": 1.0, "cx": 200, "cy": 100}));
    press(&mut u, Key::R, Modifiers::NONE);
    press(&mut u, Key::Enter, Modifiers::NONE);
    let sel = u.app.session.selection();
    assert_eq!(sel.len(), 1, "placed and selected");
    let b = u.app.session.doc().unwrap().world_bounds(sel[0]).unwrap();
    assert!((b.center().x - 200.0).abs() < 1e-9 && (b.center().y - 100.0).abs() < 1e-9 && (b.width() - 100.0).abs() < 1e-9, "{b:?}");
    // With the Move tool back, Enter on the shape edits it as before.
    press(&mut u, Key::Enter, Modifiers::NONE);
    assert!(u.app.session.ds().unwrap().vector_edit.is_some());
}

#[test]
fn full_screen_key_and_command_toggle_the_window() {
    let mut u = Ui::new(Session::new());
    let fullscreen = |out: &egui::FullOutput| -> Vec<ViewportCommand> {
        out.viewport_output.get(&ViewportId::ROOT).map(|v| v.commands.clone()).unwrap_or_default()
    };
    // F11 (Windows and Linux) or Ctrl+Cmd+F (macOS) asks the window to fill the screen.
    let out = if crate::shortcuts::platform() == Platform::Mac {
        press(&mut u, Key::F, Modifiers::MAC_CMD | Modifiers::COMMAND | Modifiers::CTRL)
    } else {
        press(&mut u, Key::F11, Modifiers::NONE)
    };
    assert!(fullscreen(&out).contains(&ViewportCommand::Fullscreen(true)), "full screen key, {:?}", fullscreen(&out));
    // `on: false` leaves it, whatever the window reports.
    u.app.run("view.fullscreen", json!({"on": false}));
    let out = u.frame_output(vec![]);
    assert!(fullscreen(&out).contains(&ViewportCommand::Fullscreen(false)), "{:?}", fullscreen(&out));
    // Junk parameters are ignored, not fatal.
    u.app.run("view.fullscreen", json!({"on": "yes"}));
    u.frame(vec![]);
}

#[test]
fn cmd_plus_and_minus_zoom_the_canvas_not_the_interface() {
    let mut u = Ui::new(Session::new());
    u.app.run("view.set", json!({"zoom": 1.0, "cx": 0, "cy": 0}));
    press(&mut u, Key::Equals, cmd());
    // egui applies a new zoom factor at the start of the next frame.
    u.frame(vec![]);
    assert!(view(&u).2 > 1.0, "Cmd/Ctrl+= zooms the canvas in: {}", view(&u).2);
    assert_eq!(u.ctx.zoom_factor(), 1.0, "and leaves the interface at its size");
    press(&mut u, Key::Minus, cmd());
    press(&mut u, Key::Minus, cmd());
    u.frame(vec![]);
    assert!(view(&u).2 < 1.0, "Cmd/Ctrl+- zooms the canvas out: {}", view(&u).2);
    assert_eq!(u.ctx.zoom_factor(), 1.0);
}

/// "Press ⌘Command ⌥Option ↑/ ↓ on Mac or Control Alt ↑/↓ on Windows to rotate an object one
/// degree at a time" and with Shift "15 degrees at a time" (Accessibility at Figma). The keys
/// turned the selection's size before; Cmd/Ctrl+arrows without Alt still resize.
#[test]
fn cmd_alt_arrows_rotate_a_degree_and_fifteen_with_shift() {
    let mut s = Session::new();
    let r = id(s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap());
    let mut u = Ui::new(s);
    u.app.run("select.set", json!({"ids": [r]}));
    let rot = |u: &Ui| figcraft_geom::rotation_degrees(u.app.session.doc().unwrap().node(r).unwrap().transform);
    let size = |u: &Ui| {
        let n = u.app.session.doc().unwrap().node(r).unwrap().clone();
        (n.width, n.height)
    };
    press(&mut u, Key::ArrowDown, cmd() | Modifiers::ALT);
    assert!((rot(&u) - 1.0).abs() < 1e-6, "one degree: {}", rot(&u));
    press(&mut u, Key::ArrowDown, cmd() | Modifiers::ALT | Modifiers::SHIFT);
    assert!((rot(&u) - 16.0).abs() < 1e-6, "fifteen more: {}", rot(&u));
    press(&mut u, Key::ArrowUp, cmd() | Modifiers::ALT);
    assert!((rot(&u) - 15.0).abs() < 1e-6, "one back: {}", rot(&u));
    assert_eq!(size(&u), (40.0, 40.0), "no resize");
    press(&mut u, Key::ArrowDown, cmd());
    assert_eq!(size(&u), (40.0, 41.0), "Cmd/Ctrl+arrows alone still resize");
    // Two layers turned together: the turns go about the page-aligned selection box's centre.
    let c = id(u.app.session.execute("shape.rectangle", &json!({"x": 200, "y": 0, "width": 40, "height": 40})).unwrap());
    let d = id(u.app.session.execute("shape.rectangle", &json!({"x": 300, "y": 60, "width": 30, "height": 20})).unwrap());
    u.app.run("select.set", json!({"ids": [c, d]}));
    u.app.run("transform.rotate", json!({"degrees": 30}));
    let box_centre = |u: &Ui| {
        let q = figcraft_engine::tools::selection_box(u.app.session.doc().unwrap(), &[c, d]).unwrap();
        figcraft_geom::Point::new(q.iter().map(|p| p.x).sum::<f64>() / 4.0, q.iter().map(|p| p.y).sum::<f64>() / 4.0)
    };
    let layer_centre = |u: &Ui, n: figcraft_doc::NodeId| {
        let doc = u.app.session.doc().unwrap();
        let b = doc.world_bounds(n).unwrap();
        figcraft_geom::Point::new((b.x0 + b.x1) * 0.5, (b.y0 + b.y1) * 0.5)
    };
    let pivot = box_centre(&u);
    let before_centres = [layer_centre(&u, c), layer_centre(&u, d)];
    press(&mut u, Key::ArrowDown, cmd() | Modifiers::ALT);
    for (i, n) in [c, d].into_iter().enumerate() {
        let got_rot = figcraft_geom::rotation_degrees(u.app.session.doc().unwrap().node(n).unwrap().transform);
        assert!((got_rot - 31.0).abs() < 1e-6, "layer {i}: {got_rot}");
        let want = figcraft_geom::translation(figcraft_geom::rotate_about(
            figcraft_geom::Affine::translate((before_centres[i].x, before_centres[i].y)),
            pivot,
            1.0,
        ));
        let got = layer_centre(&u, n);
        assert!((got.x - want.x).abs() < 1e-6 && (got.y - want.y).abs() < 1e-6, "layer {i}: {got:?} vs {want:?}");
    }
    press(&mut u, Key::ArrowUp, cmd() | Modifiers::ALT);
    for (i, n) in [c, d].into_iter().enumerate() {
        let got_rot = figcraft_geom::rotation_degrees(u.app.session.doc().unwrap().node(n).unwrap().transform);
        assert!((got_rot - 30.0).abs() < 1e-6, "layer {i} back: {got_rot}");
    }
    // While points are being edited the chord does nothing to the layer.
    u.app.run("select.set", json!({"ids": [r]}));
    let rot_before = rot(&u);
    u.app.run("vector.edit.begin", json!({"id": r}));
    press(&mut u, Key::ArrowDown, cmd() | Modifiers::ALT);
    assert!((rot(&u) - rot_before).abs() < 1e-6, "no turn while editing points");
    u.app.run("vector.edit.end", json!({}));
}

#[test]
fn shift_cmd_quote_says_whether_snapping_to_the_pixel_grid_is_on() {
    let mut u = Ui::new(Session::new());
    let toast = |u: &Ui| u.app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
    let snap = |u: &Ui| u.app.session.ds().unwrap().view.snap_pixel;
    press(&mut u, Key::Quote, cmd() | Modifiers::SHIFT);
    assert!(!snap(&u));
    assert_eq!(toast(&u), "Snap to pixel grid off");
    press(&mut u, Key::Quote, cmd() | Modifiers::SHIFT);
    assert!(snap(&u));
    assert_eq!(toast(&u), "Snap to pixel grid on");
}

/// Settings that may not show on the canvas say which way they went; an action that needs a
/// selection, run with nothing selected, does nothing and says nothing (#3479).
#[test]
fn view_toggles_say_their_state_and_nothing_selected_stays_quiet() {
    let mut u = Ui::new(Session::new());
    let toast = |u: &Ui| u.app.ui.toast.as_ref().map(|t| t.0.clone());
    for &(cmd, on, off) in crate::app::TOGGLE_NOTES {
        assert_ne!(on, off, "{cmd}");
        u.app.run(cmd, json!({"on": true}));
        assert_eq!(toast(&u).as_deref(), Some(on), "{cmd} on");
        u.app.run(cmd, json!({"on": false}));
        assert_eq!(toast(&u).as_deref(), Some(off), "{cmd} off");
    }
    u.app.ui.toast = None;
    assert!(u.app.session.selection().is_empty());
    for cmd in ["vector.flatten", "object.group"] {
        assert!(u.app.run(cmd, json!({})).is_none(), "{cmd} refused");
        assert_eq!(toast(&u), None, "{cmd} with nothing selected says nothing");
    }
    // Alt+R (the rotation origin) acts only on the selection and takes no `ids`.
    press(&mut u, Key::R, Modifiers::ALT);
    assert!(u.app.session.ds().unwrap().origin_handle().is_none());
    assert_eq!(toast(&u), None, "Alt+R with nothing selected says nothing");
    assert!(u.app.ui.last_error.is_none());
    // Other refusals still say why.
    u.app.run("vector.flatten", json!({"ids": [999_999]}));
    assert!(toast(&u).is_some());
}

#[test]
fn command_space_drag_zooms_around_the_press_without_selecting_or_panning() {
    let mut s = Session::new();
    s.execute("shape.rectangle", &json!({"width": 100, "height": 80})).unwrap();
    let mut u = Ui::new(s);
    let anchor = u.app.canvas.rect.center() + egui::vec2(-60.0, 40.0);
    let page = u.app.to_page(anchor);
    let before = view(&u);
    let selected = u.app.session.selection();
    let space = |pressed| Event::Key { key: Key::Space, physical_key: None, pressed, repeat: false, modifiers: cmd() };
    let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: cmd() };
    u.frame_with(vec![Event::PointerMoved(anchor), space(true)], cmd());
    u.frame_with(vec![button(anchor, true)], cmd());
    let right = anchor + egui::vec2(160.0, 20.0);
    u.frame_with(vec![Event::PointerMoved(right)], cmd());
    assert!(view(&u).2 > before.2);
    assert!(u.app.to_screen(page.x, page.y).distance(anchor) < 0.01);
    u.frame_with(vec![Event::PointerMoved(anchor)], cmd());
    assert_eq!(view(&u), before);
    let left = anchor - egui::vec2(100.0, 0.0);
    u.frame_with(vec![Event::PointerMoved(left), button(left, false), space(false), Event::PointerMoved(right)], cmd());
    let released = view(&u);
    assert!(released.2 < before.2);
    assert!(u.app.to_screen(page.x, page.y).distance(anchor) < 0.01);
    u.frame(vec![Event::PointerMoved(anchor)]);
    assert_eq!(view(&u), released);
    assert_eq!(u.app.session.selection(), selected);
    assert!(u.app.ui.key_box.is_none());
}
