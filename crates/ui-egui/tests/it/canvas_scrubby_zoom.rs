//! Cmd/Ctrl + Space + primary drag performs scrubby zoom around the drag's starting point,
//! releases cleanly even off the canvas, leaves plain Space panning intact, and preserves the
//! Windows/Linux Ctrl + Space tap shortcut (`select.area`).

use egui::{Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2};
use figcraft_engine::Session;
use figcraft_ui_egui::{FigApp, NoServices};
use serde_json::json;

struct Frames {
    ctx: egui::Context,
    app: FigApp,
    time: f64,
}

impl Frames {
    fn new() -> Self {
        let mut session = Session::new();
        session.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 300, "height": 200})).unwrap();
        let mut f = Frames { ctx: figcraft_ui_egui::framework::headless_context(), app: FigApp::new(session, Box::new(NoServices)), time: 0.0 };
        for _ in 0..3 {
            f.frame(vec![], Modifiers::NONE);
        }
        f
    }

    fn frame(&mut self, mut events: Vec<Event>, modifiers: Modifiers) {
        self.time += 1.0 / 60.0;
        events.insert(0, Event::ModifiersChanged(modifiers));
        let input =
            RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), time: Some(self.time), events, ..Default::default() };
        self.app.before_input(&self.ctx);
        let mut output = self.ctx.run_ui(input, |ui| self.app.ui(ui));
        output.textures_delta.clear();
    }

    fn zoom(&self) -> f64 {
        self.app.session.ds().unwrap().view.zoom
    }

    fn cx(&self) -> f64 {
        self.app.session.ds().unwrap().view.cx
    }
}

fn cmd_mods() -> Modifiers {
    if cfg!(target_os = "macos") { Modifiers::MAC_CMD | Modifiers::COMMAND } else { Modifiers::CTRL | Modifiers::COMMAND }
}

fn button(pos: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers }
}

fn space(pressed: bool, modifiers: Modifiers) -> Event {
    Event::Key { key: Key::Space, physical_key: None, pressed, repeat: false, modifiers }
}

#[test]
fn scrubby_zoom_drags_in_and_out_around_start_anchor() {
    let mut u = Frames::new();
    let rect = u.app.canvas.rect;
    // Pick an off-center point so anchor preservation actually shifts (cx, cy) as zoom changes.
    let start = Pos2::new(rect.min.x + 220.0, rect.min.y + 180.0);
    let drag_in = Pos2::new(start.x + 104.0, start.y);
    let drag_out = Pos2::new(start.x - 54.0, start.y);
    let m = cmd_mods();

    u.frame(vec![Event::PointerMoved(start)], Modifiers::NONE);
    let zoom0 = u.zoom();
    let anchor0 = u.app.to_page(start);

    u.frame(vec![space(true, m)], m);
    u.frame(vec![button(start, true, m)], m);
    u.frame(vec![Event::PointerMoved(drag_in)], m);

    let zoomed_in = u.zoom();
    assert!(zoomed_in > zoom0 * 3.5, "dragging right zooms in smoothly: {zoom0} -> {zoomed_in}");
    let anchor_in = u.app.to_page(start);
    assert!(
        (anchor_in.x - anchor0.x).abs() < 1e-3 && (anchor_in.y - anchor0.y).abs() < 1e-3,
        "page point under drag start stays anchored while zooming in: {anchor0:?} vs {anchor_in:?}"
    );

    u.frame(vec![Event::PointerMoved(drag_out)], m);
    let zoomed_out = u.zoom();
    assert!(zoomed_out < zoom0 * 0.6, "dragging left zooms out smoothly: {zoom0} -> {zoomed_out}");
    let anchor_out = u.app.to_page(start);
    assert!(
        (anchor_out.x - anchor0.x).abs() < 1e-3 && (anchor_out.y - anchor0.y).abs() < 1e-3,
        "page point under drag start stays anchored while zooming out: {anchor0:?} vs {anchor_out:?}"
    );

    u.frame(vec![button(drag_out, false, m)], m);
    u.frame(vec![space(false, m)], Modifiers::NONE);
    let settled = u.zoom();
    u.frame(vec![Event::PointerMoved(drag_in)], Modifiers::NONE);
    assert_eq!(u.zoom(), settled, "pointer motion after release must not keep zooming");
}

#[test]
fn scrubby_zoom_released_over_panel_ends_cleanly() {
    let mut u = Frames::new();
    let rect = u.app.canvas.rect;
    let start = Pos2::new(rect.min.x + 220.0, rect.center().y);
    let dragged = Pos2::new(start.x + 80.0, rect.center().y);
    let outside = Pos2::new(rect.min.x - 100.0, rect.center().y);
    let m = cmd_mods();

    u.frame(vec![Event::PointerMoved(start)], Modifiers::NONE);
    let zoom0 = u.zoom();
    u.frame(vec![space(true, m)], m);
    u.frame(vec![button(start, true, m)], m);
    u.frame(vec![Event::PointerMoved(dragged)], m);
    assert!(u.zoom() > zoom0, "scrubby zoom started");

    u.frame(vec![Event::PointerMoved(outside)], m);
    u.frame(vec![button(outside, false, m)], m);
    u.frame(vec![space(false, m)], Modifiers::NONE);
    let released_zoom = u.zoom();

    u.frame(vec![Event::PointerMoved(start)], Modifiers::NONE);
    u.frame(vec![Event::PointerMoved(dragged)], Modifiers::NONE);
    assert_eq!(u.zoom(), released_zoom, "returning to canvas after off-canvas release must not zoom");
}

#[test]
fn plain_space_drag_still_pans_without_zooming() {
    let mut u = Frames::new();
    let rect = u.app.canvas.rect;
    let start = Pos2::new(rect.min.x + 200.0, rect.center().y);
    let dragged = Pos2::new(rect.min.x + 400.0, rect.center().y);

    u.frame(vec![Event::PointerMoved(start)], Modifiers::NONE);
    let (cx0, zoom0) = (u.cx(), u.zoom());
    u.frame(vec![space(true, Modifiers::NONE)], Modifiers::NONE);
    u.frame(vec![button(start, true, Modifiers::NONE)], Modifiers::NONE);
    u.frame(vec![Event::PointerMoved(dragged)], Modifiers::NONE);
    u.frame(vec![button(dragged, false, Modifiers::NONE)], Modifiers::NONE);
    u.frame(vec![space(false, Modifiers::NONE)], Modifiers::NONE);

    assert_ne!(u.cx(), cx0, "plain Space + drag still pans the canvas");
    assert_eq!(u.zoom(), zoom0, "plain Space + drag must not change zoom");
}

#[test]
fn ctrl_space_tap_opens_select_area_while_drag_zooms_without_opening_it() {
    let mut u = Frames::new();
    let prev_os = u.ctx.os();
    u.ctx.set_os(egui::os::OperatingSystem::Windows);
    // Run one empty frame so `shortcuts::note_platform` picks up Windows/Linux keymap.
    u.frame(vec![], Modifiers::NONE);

    let win_ctrl = Modifiers::CTRL | Modifiers::COMMAND;
    let rect = u.app.canvas.rect;
    let start = Pos2::new(rect.min.x + 220.0, rect.center().y);
    let dragged = Pos2::new(start.x + 80.0, rect.center().y);

    // 1. Hold Ctrl+Space and drag: zooms without opening the keyboard selection box.
    u.frame(vec![Event::PointerMoved(start)], Modifiers::NONE);
    let zoom0 = u.zoom();
    u.frame(vec![space(true, win_ctrl)], win_ctrl);
    assert!(u.app.ui.key_box.is_none(), "holding Ctrl+Space must not open key_box before release");
    u.frame(vec![button(start, true, win_ctrl)], win_ctrl);
    u.frame(vec![Event::PointerMoved(dragged)], win_ctrl);
    u.frame(vec![button(dragged, false, win_ctrl)], win_ctrl);
    u.frame(vec![space(false, win_ctrl)], Modifiers::NONE);
    assert!(u.zoom() > zoom0, "Ctrl+Space + drag zoomed the canvas");
    assert!(u.app.ui.key_box.is_none(), "scrubby zoom drag must not trigger select.area on release");

    // 2. A desktop clipboard event (without Event::Key) cancels the pending Ctrl+Space tap.
    u.frame(vec![space(true, win_ctrl)], win_ctrl);
    u.frame(vec![Event::Copy], win_ctrl);
    u.frame(vec![space(false, win_ctrl)], Modifiers::NONE);
    assert!(u.app.ui.key_box.is_none(), "clipboard event while holding Ctrl+Space cancels select.area");

    // 3. Focusing a panel text field while holding Ctrl+Space cancels the pending tap.
    let field_id = egui::Id::unique("panel_field");
    u.frame(vec![space(true, win_ctrl)], win_ctrl);
    u.ctx.memory_mut(|m| m.request_focus(field_id));
    u.frame(vec![], win_ctrl);
    u.frame(vec![space(false, win_ctrl)], Modifiers::NONE);
    u.ctx.memory_mut(|m| m.surrender_focus(field_id));
    u.frame(vec![space(false, win_ctrl)], Modifiers::NONE);
    assert!(u.app.ui.key_box.is_none(), "focusing a panel field cancels the pending Ctrl+Space tap");

    // 4. Synthetic Space release (and modifier clear) emitted before WindowFocused(false) when
    // switching windows on Windows/X11 must cancel without opening key_box.
    u.frame(vec![space(true, win_ctrl)], win_ctrl);
    u.frame(vec![Event::ModifiersChanged(Modifiers::NONE), space(false, Modifiers::NONE), Event::WindowFocused(false)], Modifiers::NONE);
    assert!(u.app.ui.key_box.is_none(), "synthetic Space release before WindowFocused(false) must not open select.area");

    // 5. Tap Ctrl+Space (even if Ctrl releases before Space): still opens `select.area`.
    u.frame(vec![space(true, win_ctrl)], win_ctrl);
    u.frame(vec![Event::ModifiersChanged(Modifiers::NONE)], Modifiers::NONE);
    u.frame(vec![space(false, Modifiers::NONE)], Modifiers::NONE);
    assert!(u.app.ui.key_box.is_some(), "tapping Ctrl+Space still opens the keyboard selection box");

    u.ctx.set_os(prev_os);
}

#[test]
fn scrubby_zoom_same_frame_events_and_cursor_on_modifier_release() {
    let mut u = Frames::new();
    let rect = u.app.canvas.rect;
    let start = Pos2::new(rect.min.x + 220.0, rect.min.y + 180.0);
    let moved = Pos2::new(start.x + 54.0, start.y);
    let moved_more = Pos2::new(start.x + 104.0, start.y);
    let m = cmd_mods();

    // 1. Same-frame press + move anchors at the press point (`start`) and zooms to `moved`.
    // (`embed::before_input` may defer the post-press move to the next frame.)
    u.frame(vec![Event::PointerMoved(start)], Modifiers::NONE);
    let zoom0 = u.zoom();
    let anchor0 = u.app.to_page(start);
    u.frame(vec![space(true, m)], m);
    u.frame(vec![button(start, true, m), Event::PointerMoved(moved)], m);
    u.frame(vec![], m);
    let zoom_after_press_move = u.zoom();
    assert!(zoom_after_press_move > zoom0 * 1.9, "same-frame press+move zooms from press origin: {zoom0} -> {zoom_after_press_move}");
    let anchor1 = u.app.to_page(start);
    assert!(
        (anchor1.x - anchor0.x).abs() < 1e-3 && (anchor1.y - anchor0.y).abs() < 1e-3,
        "same-frame press+move stays anchored at press point: {anchor0:?} vs {anchor1:?}"
    );

    // 2. Releasing Cmd/Ctrl mid-drag while keeping Space held keeps the zoom cursor (not grab).
    u.frame(vec![Event::PointerMoved(moved)], Modifiers::NONE);
    let cursor = u.app.canvas.cursor.map(|c| c.name()).unwrap_or_default();
    assert_eq!(cursor, "zoom-in", "cursor stays zoom-in while scrubby drag is active");

    // 3. Same-frame move + release applies the final release position before clearing the drag.
    u.frame(vec![Event::PointerMoved(moved_more), button(moved_more, false, Modifiers::NONE)], Modifiers::NONE);
    let zoom_after_release = u.zoom();
    assert!(
        zoom_after_release > zoom_after_press_move * 1.9,
        "same-frame move+release applies final drag position: {zoom_after_press_move} -> {zoom_after_release}"
    );
    u.frame(vec![space(false, Modifiers::NONE)], Modifiers::NONE);
    u.frame(vec![Event::PointerMoved(start)], Modifiers::NONE);
    assert_eq!(u.zoom(), zoom_after_release, "motion after release must not keep zooming");
}

#[test]
fn scrubby_zoom_starts_when_space_releases_in_press_frame_and_stops_on_page_switch() {
    let mut u = Frames::new();
    let page1 = u.app.session.page().unwrap().0;
    let page2 = u.app.session.execute("page.add", &json!({"name": "Page 2"})).unwrap()["id"].as_u64().unwrap();
    u.app.session.execute("page.select", &json!({"id": page1})).unwrap();
    let rect = u.app.canvas.rect;
    let start = Pos2::new(rect.min.x + 220.0, rect.center().y);
    let dragged = Pos2::new(start.x + 54.0, rect.center().y);
    let dragged_more = Pos2::new(start.x + 104.0, rect.center().y);
    let m = cmd_mods();

    // 1. Space released later in the same frame as the primary press still starts scrubby zoom.
    u.frame(vec![Event::PointerMoved(start)], Modifiers::NONE);
    let zoom0 = u.zoom();
    u.frame(vec![space(true, m)], m);
    u.frame(vec![button(start, true, m), space(false, m)], m);
    u.frame(vec![Event::PointerMoved(dragged)], Modifiers::NONE);
    assert!(u.zoom() > zoom0 * 1.9, "press while Space was down still zooms after same-frame Space release");

    // 2. Switching pages mid-drag cancels scrubby zoom so the new page's view is not overwritten.
    u.app.session.execute("page.select", &json!({"id": page2})).unwrap();
    let page2_zoom = u.zoom();
    let page2_cx = u.cx();
    u.frame(vec![Event::PointerMoved(dragged_more)], Modifiers::NONE);
    assert_eq!(u.zoom(), page2_zoom, "switching pages mid-drag must not apply old scrubby zoom to the new page");
    assert_eq!(u.cx(), page2_cx, "switching pages mid-drag must not move the new page's view centre");
    u.frame(vec![button(dragged_more, false, Modifiers::NONE)], Modifiers::NONE);
}

#[test]
fn scrubby_zoom_takes_priority_over_prototype_handle_while_plain_drag_connects() {
    let mut session = Session::new();
    let a = figcraft_engine::params::id_of(&session.execute("frame.create", &json!({"x": 0, "y": 0, "width": 150, "height": 150})).unwrap()["id"])
        .unwrap();
    session.execute("frame.create", &json!({"x": 260, "y": 0, "width": 150, "height": 150})).unwrap();
    session.execute("select.set", &json!({"ids": [a.0]})).unwrap();
    let mut u = Frames { ctx: figcraft_ui_egui::framework::headless_context(), app: FigApp::new(session, Box::new(NoServices)), time: 0.0 };
    u.app.ui.right_tab = figcraft_ui_egui::RightTab::Prototype;
    for _ in 0..3 {
        u.frame(vec![], Modifiers::NONE);
    }

    // 1. Cmd/Ctrl+Space drag starting on the selected frame's connection handle zooms instead of
    // creating a prototype interaction.
    let handle = u.app.to_screen(150.0, 75.0) + vec2(11.0, 0.0);
    let target = u.app.to_screen(335.0, 75.0);
    let m = cmd_mods();
    u.frame(vec![Event::PointerMoved(handle)], Modifiers::NONE);
    let zoom0 = u.zoom();
    let anchor0 = u.app.to_page(handle);
    u.frame(vec![space(true, m)], m);
    u.frame(vec![button(handle, true, m)], m);
    u.frame(vec![Event::PointerMoved(target)], m);
    u.frame(vec![button(target, false, m)], m);
    u.frame(vec![space(false, m)], Modifiers::NONE);

    assert!(u.zoom() > zoom0, "chorded drag from prototype handle zooms the canvas");
    let anchor1 = u.app.to_page(handle);
    assert!(
        (anchor1.x - anchor0.x).abs() < 1e-3 && (anchor1.y - anchor0.y).abs() < 1e-3,
        "chorded drag from prototype handle stays anchored: {anchor0:?} vs {anchor1:?}"
    );
    assert!(u.app.session.doc().unwrap().node(a).unwrap().interactions.is_empty(), "chorded zoom must not create a prototype interaction");

    // 2. A plain drag from the same connection handle still creates a prototype connection.
    let handle2 = u.app.to_screen(150.0, 75.0) + vec2(11.0, 0.0);
    let target2 = u.app.to_screen(335.0, 75.0);
    u.frame(vec![Event::PointerMoved(handle2)], Modifiers::NONE);
    u.frame(vec![button(handle2, true, Modifiers::NONE)], Modifiers::NONE);
    u.frame(vec![Event::PointerMoved(target2)], Modifiers::NONE);
    u.frame(vec![button(target2, false, Modifiers::NONE)], Modifiers::NONE);
    assert!(!u.app.session.doc().unwrap().node(a).unwrap().interactions.is_empty(), "plain drag from prototype handle still creates a connection");
}
