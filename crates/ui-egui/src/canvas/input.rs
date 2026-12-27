use super::{FigApp, Point, PointerKind, Pos2, Rect, Ui, json, pointer_event};

/// What a hover was found in: the event (where, the modifiers, the zoom) and what decides what it
/// hits (the file and page, their revision, the selection, the tool and modes). The same again finds
/// the same, so it isn't sent again.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HoverKey {
    event: figcraft_engine::tools::PointerEvent,
    doc: Option<(u64, figcraft_engine::doc::NodeId, u64)>,
    scale_frame: Option<u64>,
    selection: Vec<figcraft_engine::doc::NodeId>,
    tool: figcraft_engine::ToolId,
    modes: [bool; 3],
}

impl HoverKey {
    fn of(app: &FigApp, event: figcraft_engine::tools::PointerEvent) -> Self {
        let ds = app.session.ds().ok();
        HoverKey {
            event,
            scale_frame: super::scale_handle_doc(app).map(|_| app.canvas.tex_seq),
            doc: ds.map(|d| (d.uid, d.page, d.revision)),
            selection: ds.map(|d| d.selection.clone()).unwrap_or_default(),
            tool: app.session.tool.tool,
            modes: [app.session.tool.dev_mode, ds.is_some_and(|d| d.vector_edit.is_some()), ds.is_some_and(|d| d.text_edit.is_some())],
        }
    }
}

/// Whether a button that pans the canvas is held: the middle button, or a mouse's side buttons
/// (4 and 5), which the incumbent treats the same way (#1758). Space + primary pans too, handled
/// with the Space key.
fn pan_button_down(i: &egui::InputState) -> bool {
    use egui::PointerButton::{Extra1, Extra2, Middle};
    [Middle, Extra1, Extra2].into_iter().any(|b| i.pointer.button_down(b))
}

/// The pointer left the canvas (or something over it took the pointer): nothing is hovered there.
fn left(app: &mut FigApp) {
    app.canvas.last_hover = None;
    app.session.pointer_left();
}

/// The zoom tool while Z is held (Alt: zoom out): a click zooms a step about the pointer, a drag
/// zooms to the dragged area. Takes the pointer from the other tools while it's active.
fn zoom_tool(app: &mut FigApp, ui: &Ui, resp: &egui::Response, pos: Pos2, mods: egui::Modifiers, typing: bool) -> bool {
    let held = !typing && !mods.command && ui.input(|i| i.key_down(egui::Key::Z));
    app.canvas.zoom_tool = held.then_some(mods.alt);
    let Some(start) = app.canvas.zoom_drag.or_else(|| (held && resp.hovered() && ui.input(|i| i.pointer.primary_pressed())).then_some(pos)) else {
        return held;
    };
    app.canvas.zoom_drag = Some(start);
    let area = Rect::from_two_pos(start, pos);
    if ui.input(|i| i.pointer.primary_down()) {
        return true;
    }
    app.canvas.zoom_drag = None;
    let (a, b) = (app.to_page(area.min), app.to_page(area.max));
    let params = if area.width() > 4.0 && area.height() > 4.0 {
        json!({"x": a.x, "y": a.y, "width": b.x - a.x, "height": b.y - a.y})
    } else {
        let p = app.to_page(pos);
        json!({"x": p.x, "y": p.y, "out": mods.alt})
    };
    app.run("view.zoomAt", params);
    true
}

/// What touchpad motion reported in points is multiplied by on Linux (#3218): winit passes the
/// raw finger distance through 1:1, where a mouse wheel's lines already scroll about a notch.
/// The canvas alone scales it, so panels and number fields keep the device's own deltas.
#[cfg(target_os = "linux")]
const LINUX_TOUCHPAD_GAIN: f32 = 4.0;

/// egui's own wheel smoothing, kept separate for the two device classes on Linux. The aggregate
/// `smooth_scroll_delta` cannot be split after egui has combined their residual motion.
#[cfg(target_os = "linux")]
#[derive(Default)]
pub(crate) struct WheelInput {
    mouse: egui::InputState,
    touchpad: egui::InputState,
    updated_pass: Option<u64>,
    /// A finger scroll gesture is open: `Start` was seen and no `End`/`Cancel` since.
    touchpad_gesture: bool,
    /// When the last touchpad-gesture event arrived; a gesture without `End` expires after this.
    touchpad_gesture_time: Option<f64>,
    /// Whether the most recent wheel event came from a mouse; the kind holds until the next event.
    last_was_mouse: Option<bool>,
}

#[cfg(target_os = "linux")]
impl WheelInput {
    /// A finger gesture whose `End` never arrives ends after a second of silence, so a later
    /// pixel-only mouse wheel is not mistaken for its tail. egui's 1 s resting-finger timeout
    /// applies only to a source it knows is a trackpad (macOS); on Linux, whose source is always
    /// `Unknown`, egui falls back to 0.15 s, which would end a resting finger's gesture and hand
    /// its continuation to the mouse state as a pixel-only wheel. This keeps the full second.
    const GESTURE_TIMEOUT: f64 = 1.0;

    /// Whether a wheel event belongs to the mouse. egui-winit reports every non-macOS source as
    /// `Unknown`, and winit keeps the Wayland axis source for its own phase policy: wheel,
    /// wheel-tilt and continuous sources, and any discrete step, report `Move` and never `Start`
    /// (storytold/winit `5506b1a9`, "W13"), so pixel (`Point`) events arrive as `Unknown` too.
    /// Only a `Start` opens a finger gesture: a pixel-only mouse wheel reports `Move` without
    /// one, while finger motion continues inside an open gesture. `End`/`Cancel` close it. A
    /// `continuous`-source device (a pointing stick or button-based scroll, not a finger
    /// touchpad) never reports `Start`, so it cannot be told from a pixel-only wheel. A compositor
    /// that sends no `wl_pointer.axis_source` at all cannot be told apart either: its pixel-only
    /// wheels emit the same `Start`…`Move` stream as a finger gesture and send no `axis_stop`, so
    /// they take the touchpad gain; see [`Self::GESTURE_TIMEOUT`] for a gesture whose `End`
    /// never arrives.
    fn is_mouse_event(&mut self, source: egui::MouseWheelSource, unit: egui::MouseWheelUnit, phase: egui::TouchPhase, time: f64) -> bool {
        match source {
            egui::MouseWheelSource::Wheel => true,
            egui::MouseWheelSource::Trackpad | egui::MouseWheelSource::Momentum => false,
            egui::MouseWheelSource::Unknown if unit != egui::MouseWheelUnit::Point => true,
            egui::MouseWheelSource::Unknown => match phase {
                egui::TouchPhase::Start => {
                    self.touchpad_gesture = true;
                    self.touchpad_gesture_time = Some(time);
                    false
                }
                egui::TouchPhase::End | egui::TouchPhase::Cancel => {
                    self.touchpad_gesture = false;
                    self.touchpad_gesture_time = None;
                    false
                }
                egui::TouchPhase::Move => {
                    if self.touchpad_gesture {
                        self.touchpad_gesture_time = Some(time);
                    }
                    !self.touchpad_gesture
                }
            },
        }
    }

    fn update(&mut self, ctx: &egui::Context) -> (egui::Vec2, egui::Vec2) {
        let pass = ctx.cumulative_pass_nr();
        // A first pass can be laid out more than once; advance once per egui pass. Later passes
        // have no events left, but still advance the smoothing residual just as egui does.
        if self.updated_pass != Some(pass) {
            let (raw, pixels_per_point) = ctx.input(|i| (i.raw.clone(), i.pixels_per_point));
            let options = ctx.options(|o| o.input_options);
            let immediate = ctx.requested_repaint_last_pass();
            let time = raw.time.unwrap_or(f64::NEG_INFINITY);
            if self.touchpad_gesture && self.touchpad_gesture_time.is_some_and(|last| time - last > Self::GESTURE_TIMEOUT) {
                self.touchpad_gesture = false;
                self.touchpad_gesture_time = None;
            }
            let mut mouse_events = Vec::new();
            let mut touchpad_events = Vec::new();
            let mut latest = None;
            for event in &raw.events {
                if let egui::Event::MouseWheel { source, unit, phase, .. } = event {
                    let mouse = self.is_mouse_event(*source, *unit, *phase, time);
                    latest = Some(mouse);
                    if mouse {
                        mouse_events.push(event.clone());
                    } else {
                        touchpad_events.push(event.clone());
                    }
                }
            }
            if latest.is_some() {
                self.last_was_mouse = latest;
            }
            self.mouse = std::mem::take(&mut self.mouse).begin_pass(
                egui::RawInput { events: mouse_events, ..raw.clone() },
                immediate,
                pixels_per_point,
                options,
            );
            self.touchpad = std::mem::take(&mut self.touchpad).begin_pass(
                egui::RawInput { events: touchpad_events, ..raw },
                immediate,
                pixels_per_point,
                options,
            );
            self.updated_pass = Some(pass);
        }
        // egui's repaint decision sees only the aggregate residual, which opposing devices can
        // cancel. Keep the canvas awake while either separate smoothing state is still active.
        if self.mouse.is_scrolling() || self.touchpad.is_scrolling() {
            ctx.request_repaint();
        }
        (self.mouse.smooth_scroll_delta, self.touchpad.smooth_scroll_delta)
    }
}

/// The wheel's scroll and the zoom for this frame. With Preferences ▸ Scroll wheel zoom on, a
/// mouse wheel zooms and Cmd/Ctrl+wheel scrolls ([`swap_wheel`]); Shift+wheel still scrolls
/// sideways, and trackpads, pinches and touch screens are left as they are.
fn wheel_zoom(app: &mut FigApp, ctx: &egui::Context, zoom: f32, shift: bool) -> (egui::Vec2, f32) {
    let (wheel, pinch) = ctx.input(|i| {
        let pinch = i.multi_touch().is_some() || i.events.iter().any(|e| matches!(e, egui::Event::Zoom(_)));
        (i.smooth_scroll_delta, pinch)
    });
    let speed = ctx.options(|o| o.input_options.scroll_zoom_speed);
    // egui spreads a wheel step over a few frames: the kind holds until the next scroll event.
    // On Linux `WheelInput` classifies the events with the touch phase and keeps the kind itself.
    #[cfg(not(target_os = "linux"))]
    if let Some(mouse) = ctx.input(|i| {
        i.events.iter().rev().find_map(|e| match e {
            egui::Event::MouseWheel { unit, source, .. } => Some(is_mouse_wheel(*source, *unit)),
            _ => None,
        })
    }) {
        app.canvas.wheel_is_mouse = mouse;
    }
    // Only the canvas scales point deltas, and only where it consumes them: a pointer crossing
    // onto or off the canvas within a frame cannot accelerate a panel's or a field's scroll.
    #[cfg(target_os = "linux")]
    let wheel = {
        let (mouse, touchpad) = app.canvas.wheel_input.update(ctx);
        if let Some(is_mouse) = app.canvas.wheel_input.last_was_mouse {
            app.canvas.wheel_is_mouse = is_mouse;
        }
        let plain_pan = !pinch && (zoom - 1.0).abs() <= 1e-6 && (!app.session.prefs.scroll_wheel_zoom || !app.canvas.wheel_is_mouse);
        if plain_pan {
            mouse + touchpad * LINUX_TOUCHPAD_GAIN
        } else {
            // Keep egui's aggregate for zoom, pinch and mouse-wheel zoom. In particular, a
            // touchpad residual must not change the zoom or the mouse wheel's swapped rate.
            wheel
        }
    };
    let invert = app.session.prefs.invert_zoom && !pinch;
    if !app.session.prefs.scroll_wheel_zoom || !app.canvas.wheel_is_mouse || pinch {
        return (wheel, if invert { invert_zoom_factor(zoom) } else { zoom });
    }
    let (scroll, zoom) = swap_wheel(wheel, zoom, shift, speed);
    (scroll, if invert { invert_zoom_factor(zoom) } else { zoom })
}

/// The zoom factor for the opposite direction (Preferences ▸ Invert zoom direction): its
/// reciprocal. A factor that is zero, negative or not finite is left as it is.
pub(crate) fn invert_zoom_factor(zoom: f32) -> f32 {
    if zoom.is_finite() && zoom > 0.0 { 1.0 / zoom } else { zoom }
}

/// Whether a scroll event came from a mouse wheel. Only macOS says which device scrolled; elsewhere
/// a wheel scrolls by lines and a trackpad by points, which is the best guess there is. The Linux
/// canvas refines that guess with the touch phase in `WheelInput`, so a pixel-only mouse wheel
/// is not mistaken for a trackpad.
pub(crate) fn is_mouse_wheel(source: egui::MouseWheelSource, unit: egui::MouseWheelUnit) -> bool {
    match source {
        egui::MouseWheelSource::Wheel => true,
        egui::MouseWheelSource::Unknown => unit != egui::MouseWheelUnit::Point,
        _ => false,
    }
}

/// Scroll wheel zoom on a mouse wheel's frame: egui reads Cmd/Ctrl+wheel as `zoom`, which becomes
/// a scroll down (across with Shift: `ViewState::scroll`), and a plain
/// `wheel` scroll becomes a zoom at egui's own Cmd/Ctrl+wheel rate (`speed`). Shift+wheel is
/// left a sideways scroll.
pub(crate) fn swap_wheel(wheel: egui::Vec2, zoom: f32, shift: bool, speed: f32) -> (egui::Vec2, f32) {
    if zoom > 0.0 && (zoom - 1.0).abs() > 1e-6 && speed > 0.0 {
        return (egui::vec2(0.0, zoom.ln() / speed), 1.0);
    }
    if !shift && wheel != egui::Vec2::ZERO {
        return (egui::Vec2::ZERO, (speed * (wheel.x + wheel.y)).exp());
    }
    (wheel, zoom)
}

fn import_dropped(app: &mut FigApp, ctx: &egui::Context, hover_pos: Option<egui::Pos2>) {
    let dropped = ctx.input(|i| i.raw.dropped_files.clone());
    let mut refused = false;
    // The first image goes to the colour picker that shows an image; the rest to the canvas.
    let mut well = crate::colorpicker::image_drop_target(app, ctx).map(|(_, params)| params);
    // Else the first picture let go on the selected mind map node goes above its text.
    let mut node = mind_drop_target(app, hover_pos);
    for f in dropped {
        let path = f.path().to_path_buf();
        if crate::is_document(&path) {
            crate::pending_open::open_dropped(app, &f);
            continue;
        }
        if refused || crate::menus::dev_mode_refuses(app, "file.import") {
            refused = true;
            continue;
        }
        // macOS reports no pointer while a file is dragged in from another app, so a quick drop
        // comes with no position: the file then lands in the middle of the view, not at 0, 0.
        let pt = app.to_page(hover_pos.unwrap_or_else(|| app.canvas.rect.center()));
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "dropped.png".into());
        let ext = std::path::Path::new(&name).extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).unwrap_or_default();
        let picture = crate::colorpicker::IMAGE_FILES.contains(&ext.as_str());
        // A CSV becomes a table, never a picker's image.
        let to_well = if ext == "csv" { None } else { well.take() };
        let (command, mut params) = match (to_well, node.filter(|_| picture)) {
            (Some(params), _) => ("image.replace", params),
            (None, Some(n)) => {
                node = None;
                ("board.mindMapImage", json!({"id": n}))
            }
            (None, None) => ("file.import", json!({"name": name, "x": pt.x, "y": pt.y})),
        };
        let read = if path.exists() {
            params["path"] = json!(path.to_string_lossy());
            params.as_object_mut().map(|o| o.remove("name"));
            None
        } else {
            Some(crate::dropped_bytes(&f, &name))
        };
        let Some(target) =
            app.session.ds().ok().map(|doc| crate::pending_open::ImportTarget { uid: doc.uid, page: doc.page, name: doc.doc.name.clone() })
        else {
            continue;
        };
        app.ui.pending_opens.push(crate::pending_open::PendingOpen { label: name, params, command, target: Some(target), read, opened: None });
    }
}

/// The one selected layer, when it is a mind map node on a board and a drop at `hover` (the screen
/// point) lands on it.
pub(crate) fn mind_drop_target(app: &FigApp, hover: Option<Pos2>) -> Option<figcraft_engine::doc::NodeId> {
    let at = app.to_page(hover?);
    let ds = app.session.ds().ok()?;
    let [node] = ds.selection[..] else { return None };
    if !figcraft_engine::board::is_board(&ds.doc) || !matches!(ds.doc.node(node)?.board, Some(figcraft_engine::doc::BoardItem::MindNode { .. })) {
        return None;
    }
    ds.doc.world_bounds(node)?.contains(at).then_some(node)
}

/// A press ends the keyboard selection box and pick select.
fn end_keyboard_box(app: &mut FigApp, ctx: &egui::Context) {
    if ctx.input(|i| i.pointer.any_pressed()) {
        app.ui.key_box = None;
        app.ui.pick = None;
    }
}

/// Zoom (pinch, Cmd/Ctrl+scroll; a plain mouse wheel with Scroll wheel zoom) about the pointer at
/// `pos`; other scrolls pan.
fn zoom_or_scroll(app: &mut FigApp, pos: Pos2, zoom_delta: f32, scroll: egui::Vec2, shift: bool) {
    if (zoom_delta - 1.0).abs() > 1e-4 {
        let anchor = app.to_page(pos);
        if let Ok(ds) = app.session.ds_mut() {
            let z = ds.view.zoom * f64::from(zoom_delta);
            ds.view.set_zoom_at(z, (anchor.x, anchor.y));
            ds.revision += 1;
        }
    } else if scroll != egui::Vec2::ZERO
        && let Ok(ds) = app.session.ds_mut()
    {
        ds.view.scroll(f64::from(scroll.x), f64::from(scroll.y), shift);
        ds.revision += 1;
    }
}

/// The canvas of an embed ([`crate::view_only`]): only looking around. The wheel, pinches and
/// scrolls zoom and pan as on any canvas, and a drag with any button pans; nothing reaches the
/// tools, so nothing is selected, edited or opens a menu.
pub(super) fn navigate(app: &mut FigApp, ui: &Ui, resp: &egui::Response) {
    let ctx = ui.ctx().clone();
    let (mods, pan, zoom_delta, hover_pos) =
        ctx.input(|i| (i.modifiers, i.multi_touch().map_or(egui::Vec2::ZERO, |m| m.translation_delta), i.zoom_delta(), i.pointer.hover_pos()));
    let (wheel, zoom_delta) = wheel_zoom(app, &ctx, zoom_delta, mods.shift);
    let down = ctx.input(|i| pan_button_down(i) || i.pointer.primary_down());
    let Some(pos) = hover_pos.filter(|p| app.canvas.rect.contains(*p)) else {
        if !down {
            app.canvas.middle_pan = None;
        }
        return;
    };
    if resp.hovered() {
        zoom_or_scroll(app, pos, zoom_delta, wheel + pan, mods.shift);
    }
    if (down && resp.hovered()) || app.canvas.middle_pan.is_some() {
        pan_view(app, &ctx, pos, &mods, down);
    }
}

/// One frame of a pan (the middle or a side button held, or Space + drag): the view follows the
/// pointer from where the pan began, and the pan ends once no button that pans is held.
fn pan_view(app: &mut FigApp, ctx: &egui::Context, pos: Pos2, mods: &egui::Modifiers, middle_down: bool) {
    if let Ok(ds) = app.session.ds_mut() {
        match app.canvas.middle_pan {
            None => app.canvas.middle_pan = Some((pos, ds.view.cx, ds.view.cy)),
            Some((p0, cx, cy)) => {
                let z = ds.view.zoom.max(1e-6);
                ds.view.cx = cx - f64::from(pos.x - p0.x) / z;
                ds.view.cy = cy - f64::from(pos.y - p0.y) / z;
                ds.revision += 1;
            }
        }
    }
    // A primary drag under way when the pan began ends when its button is let go, pan or
    // not: the engine gets its release here, as it does over the canvas or off it.
    if app.canvas.dragging && !ctx.input(|i| i.pointer.primary_down()) {
        app.canvas.dragging = false;
        send(app, ctx, PointerKind::Up, pos, mods);
    }
    if !middle_down && !ctx.input(|i| i.pointer.primary_down()) {
        app.canvas.middle_pan = None;
    }
}

/// A press on the canvas takes the keyboard from a panel field before the panels draw, so the
/// field commits to the layers it was edited for. Drawn after the panels, the press would first
/// select another layer, and the field would commit to that one (or into the move the press
/// starts, which an unmoved release puts back).
pub(crate) fn release_fields_for_press(ctx: &egui::Context) {
    let Some(canvas) = crate::a11y::canvas_id(ctx).and_then(|id| ctx.read_response(id)) else { return };
    let press = ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. } => Some(*pos),
            _ => None,
        })
    });
    let on_canvas = press.is_some_and(|p| canvas.rect.contains(p) && ctx.layer_id_at(p) == Some(canvas.layer_id));
    if on_canvas && crate::a11y::field_focused(ctx) {
        ctx.memory_mut(|m| {
            if let Some(f) = m.focused() {
                m.surrender_focus(f);
            }
        });
    }
}

/// A vector edit click that added a point at a segment's midpoint waits out the double-click time
/// (a double-click there selects the island instead, adding nothing): then the point is kept.
fn settle_click(app: &mut FigApp, ctx: &egui::Context) {
    if !app.session.click_pending() {
        app.canvas.click_pending_since = None;
        return;
    }
    let now = ctx.input(|i| i.time);
    let since = *app.canvas.click_pending_since.get_or_insert(now);
    let window = ctx.memory(|m| m.options.input_options.max_double_click_delay);
    if now - since < window {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(window - (now - since)));
        return;
    }
    app.canvas.click_pending_since = None;
    if let Err(e) = app.session.settle_click() {
        app.toast(e.to_string());
    }
}

/// Whether Space was down when the primary button went up this frame (None: it didn't), from the
/// order of the frame's events: the last Space event before the release says, or else the state
/// the frame began with.
fn space_at_release(i: &egui::InputState) -> Option<bool> {
    let release =
        i.events.iter().position(|e| matches!(e, egui::Event::PointerButton { button: egui::PointerButton::Primary, pressed: false, .. }))?;
    // Space's event: (down after it, down before it; a key repeat was down already).
    let space = |e: &egui::Event| match e {
        egui::Event::Key { key: egui::Key::Space, pressed, repeat, .. } => Some((*pressed, *repeat || !*pressed)),
        _ => None,
    };
    Some(match i.events[..release].iter().rev().find_map(space) {
        Some((down, _)) => down,
        // None before the release: as it was before the first one after it, or as it is now.
        None => i.events[release..].iter().find_map(space).map_or_else(|| i.key_down(egui::Key::Space), |(_, before)| before),
    })
}

/// The pointer and keys on the canvas. False when something on it with a cursor of its own has
/// the pointer (a comment pin, a ruler guide, a gradient or padding handle): the tool's cursor
/// then doesn't show.
pub(super) fn input(app: &mut FigApp, ui: &mut Ui, resp: &egui::Response) -> bool {
    settle_click(app, ui.ctx());
    #[cfg(target_os = "linux")]
    // Prototype gestures can return before wheel_zoom; keep their residuals advancing while the
    // canvas is captured. The pass guard makes the later wheel_zoom call reuse this update.
    let _ = app.canvas.wheel_input.update(ui.ctx());
    if crate::proto_canvas::input(app, ui, resp) {
        // A prototype gesture is a press on the canvas too: the Pages list gives up the keyboard.
        app.ui.pages_focus = None;
        // And it ends the keyboard selection box and pick select, as any canvas press does.
        end_keyboard_box(app, ui.ctx());
        return true;
    }
    let ctx = ui.ctx().clone();
    // Two fingers pan as well as pinch (a touch screen has no scroll wheel).
    let (mods, pan, zoom_delta, hover_pos, space) = ctx.input(|i| {
        let pan = i.multi_touch().map_or(egui::Vec2::ZERO, |m| m.translation_delta);
        (i.modifiers, pan, i.zoom_delta(), i.pointer.hover_pos(), i.key_down(egui::Key::Space))
    });
    let (wheel, zoom_delta) = wheel_zoom(app, &ctx, zoom_delta, mods.shift);
    let scroll = wheel + pan;
    let editing_text = app.session.ds().map(|d| d.text_edit.is_some()).unwrap_or(false);
    let typing_elsewhere = crate::a11y::field_focused(&ctx);
    // A drop takes Space as it was when the button went up, even where Space went down or up later
    // in the same frame.
    let space_keep = ctx.input(space_at_release).unwrap_or(space) && !editing_text && !typing_elsewhere;
    let space = space && !editing_text && !typing_elsewhere;
    // Space pressed while layers are being moved keeps them in their parent instead of panning.
    let moving = app.canvas.dragging && app.session.tool.moves_layers();
    app.canvas.space_pan = space && !moving;
    app.canvas.space_keep = space_keep && moving;
    if !app.canvas.dragging && crate::selection_spacing::input(app, &ctx, hover_pos, resp.hovered(), app.canvas.space_pan) {
        return false;
    }
    // Dropped files import onto the canvas, behind a card while they do ([`crate::pending_open`]);
    // a dropped document opens as a file of its own, as on the home screen. Dev Mode imports
    // nothing into the design, and says so once for the whole drop.
    import_dropped(app, &ctx, hover_pos);
    // The press and the release carry their own positions: both in one frame (a quick click or a
    // slow frame) would otherwise send the press from the hover position the pointer ended at. The
    // release also carries the keys held as the button went up: a key let go or a move later in the
    // same frame (Alt after an Alt-drag) must not change what the drop does. The press keeps its
    // own keys too: a Cmd or Ctrl let go later in that frame still picks a table cell.
    let (press, release) = ctx.input(|i| {
        let (mut press, mut release) = (None, None);
        for e in &i.events {
            if let egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers } = e {
                if *pressed {
                    press = Some((*pos, *modifiers));
                } else {
                    release = Some((*pos, *modifiers));
                }
            }
        }
        (press, release)
    });
    let release_mods = release.map_or(mods, |(_, m)| m);
    let Some(pos) = hover_pos.filter(|p| app.canvas.rect.contains(*p)) else {
        // A drag released off the canvas, or off the window, ends where the button went up, else
        // where the pointer was last seen.
        if app.canvas.dragging && !ctx.input(|i| i.pointer.primary_down()) {
            app.canvas.dragging = false;
            let at = release.map(|(p, _)| p).or(hover_pos).or_else(|| app.canvas.last_pointer.map(|p| app.to_screen(p.x, p.y)));
            if let Some(at) = at {
                send(app, &ctx, PointerKind::Up, at, &release_mods);
            }
        }
        pan_past_edge(app, &ctx, &mods);
        // Leaving the canvas: nothing is hovered there any more.
        if !app.canvas.dragging && std::mem::take(&mut app.canvas.hovering) {
            left(app);
        }
        // A pan whose button was released off the canvas is over.
        if !ctx.input(|i| pan_button_down(i) || i.pointer.primary_down()) {
            app.canvas.middle_pan = None;
        }
        // So is a handle drag.
        crate::handles::end_released_drag(app, &ctx);
        return true;
    };
    // A press on the canvas gives the keyboard back to it (arrows nudge again).
    if resp.hovered() && ctx.input(|i| i.pointer.any_pressed()) {
        app.ui.layers_focus = false;
        app.ui.pages_focus = None;
        app.ui.key_box = None;
        app.ui.pick = None;
    }
    if resp.hovered() {
        zoom_or_scroll(app, pos, zoom_delta, scroll, mods.shift);
    }
    if zoom_tool(app, ui, resp, pos, mods, editing_text || typing_elsewhere)
        || crate::stamp_wheel::open(app)
        || crate::stamp_wheel::streaming(app, &ctx)
    {
        return true;
    }
    // Middle-button (or side-button) / space panning.
    let middle_down = ctx.input(pan_button_down);
    if (middle_down || (app.canvas.space_pan && ctx.input(|i| i.pointer.primary_down()))) && resp.hovered() || app.canvas.middle_pan.is_some() {
        pan_view(app, &ctx, pos, &mods, middle_down);
        return true;
    }
    // Images waiting to be placed take the pointer from the tools.
    if crate::place_queue::input(app, &ctx, resp, pos) {
        return true;
    }
    // A handle drag whose button went up ends first, wherever on the canvas the pointer is: over a
    // ruler or a comment pin, which take the pointer below, or over something drawn above the
    // canvas (the colour picker, a card). The handle had the press, so it has the release too.
    if crate::handles::end_released_drag(app, &ctx) {
        return false;
    }
    if !app.canvas.dragging && (resp.hovered() || app.ui.comments.dragging()) && crate::comments::input(app, &ctx, pos) {
        return false;
    }
    if !app.canvas.dragging && resp.hovered() && crate::guides::input(app, &ctx, pos) {
        return false;
    }
    let handle_cursor = if !app.canvas.dragging && resp.hovered() {
        match crate::handles::input(app, &ctx, pos) {
            crate::handles::Input::Captured => return false,
            crate::handles::Input::Hover(cursor) => Some(cursor),
            crate::handles::Input::Ignored => None,
        }
    } else {
        None
    };
    if resp.secondary_clicked() {
        open_context_menu(app, pos, mods.command);
        return true;
    }
    if crop_mode_multi_click(app, resp, pos, &mods) {
        return true;
    }
    // A third quick click is counted as a triple, not a double (a click elsewhere in between still
    // leaves its time in the sequence): it means the same here — edit, enter, open — unless a
    // vector or text is being edited, where a triple already has its own meaning. A triple on
    // empty canvas still means a double in vector edit mode: the double-click that entered edit
    // mode counts on, so leaving it right away would otherwise take a fourth click or a pause.
    let ds = app.session.ds().ok();
    let editing = ds.is_some_and(|d| d.vector_edit.is_some() || d.text_edit.is_some());
    // Only a triple click asks (it walks the parts' render bounds).
    let empty_canvas = || {
        ds.is_some_and(|d| {
            let Some(ve) = d.vector_edit.as_ref().filter(|v| v.anchor.is_none() && d.text_edit.is_none()) else {
                return false;
            };
            let p = app.to_page(pos);
            let tol = 6.0 / d.view.zoom.max(1e-6);
            ve.parts().iter().all(|part| d.doc.world_render_bounds(part.id).is_none_or(|b| !b.inflate(tol * 4.0, tol * 4.0).contains(p)))
        })
    };
    if resp.double_clicked() || (resp.triple_clicked() && (!editing || empty_canvas())) {
        // The click's own keys: a Cmd/Ctrl let go later in the frame still picks a table cell.
        let (at, m) = press.or(release).unwrap_or((pos, mods));
        let ev = pointer_event(app, PointerKind::DoubleClick, at, &m);
        if let Err(e) = app.session.pointer(&ev) {
            app.toast_engine(&e);
        }
        app.canvas.dragging = false;
        return true;
    }
    let primary_pressed = ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Primary));
    let primary_down = ctx.input(|i| i.pointer.primary_down());
    let primary_released = ctx.input(|i| i.pointer.button_released(egui::PointerButton::Primary));
    let kind = if primary_pressed && resp.hovered() {
        app.canvas.dragging = true;
        app.ui.context_menu = None;
        app.ui.tool_flyout = None;
        Some(PointerKind::Down)
    } else if app.canvas.dragging && primary_released {
        app.canvas.dragging = false;
        Some(PointerKind::Up)
    } else if app.canvas.dragging && primary_down {
        Some(PointerKind::Move)
    } else if resp.hovered() {
        app.canvas.hovering = true;
        Some(PointerKind::Hover)
    } else {
        // Something over the canvas took the pointer.
        if std::mem::take(&mut app.canvas.hovering) {
            left(app);
        }
        None
    };
    note_pressure(app, &ctx, kind);
    // A drag held near the edge pans before the move goes out, so it lands on the document point
    // now under the pointer (and the pan goes on while the pointer is still: it asks for frames).
    if kind == Some(PointerKind::Move) && super::autopan::wanted(app, &ctx) {
        super::autopan::pan(app, &ctx, pos);
    }
    if let Some(k) = kind {
        let release_at = release.map_or(pos, |(p, _)| p);
        match k {
            PointerKind::Down => {
                let (at, m) = press.unwrap_or((pos, mods));
                send(app, &ctx, k, at, &m);
            }
            PointerKind::Up => send(app, &ctx, k, release_at, &release_mods),
            _ => send(app, &ctx, k, pos, &mods),
        }
        // The pointer also let go within this frame (a quick click, or a slow frame): the tools get
        // the release too, so the press's gesture ends — a quick click with a shape tool still
        // draws and returns to Move, and a double-click right after drawing finds the Move tool.
        if matches!(k, PointerKind::Down) && primary_released {
            app.canvas.dragging = false;
            send(app, &ctx, PointerKind::Up, release_at, &release_mods);
        }
    }
    frame_for_ink_hold(app, &ctx);
    // Padding hover changes the cursor without skipping the normal hover and context-menu paths.
    if let Some(cursor) = handle_cursor {
        ctx.set_cursor_icon(cursor);
        false
    } else {
        true
    }
}

/// Keep this frame's pen pressure for the press under way. Pen pressure comes with touch events (a
/// pen on Windows, a stylus in a browser) or, from a browser pen that sends pointer events, from the
/// shell (`CanvasState::set_pen_pressure`); a touch force wins, so a stylus sending both is counted
/// once. A mouse, macOS and Linux tablets report none and draw at the stroke weight. A press starts
/// afresh (a mouse press after a pen that hovered, or pressed something other than the canvas, has
/// none), its moves update it, and so does its release (a move and the release in one frame end the
/// stroke at the move's pressure), which then clears it (`send`).
fn note_pressure(app: &mut FigApp, ctx: &egui::Context, kind: Option<PointerKind>) {
    let force = ctx.input(|i| {
        i.events.iter().rev().find_map(|e| match e {
            egui::Event::Touch { force: Some(f), .. } if f.is_finite() && *f > 0.0 => Some(f.clamp(0.0, 1.0)),
            _ => None,
        })
    });
    let force = force.or(app.canvas.pen_force.take());
    match kind {
        Some(PointerKind::Down) => app.canvas.pressure = force,
        Some(PointerKind::Move | PointerKind::Up) if force.is_some() => app.canvas.pressure = force,
        _ => {}
    }
}

/// A marker or highlighter stroke resting under the held button turns into a shape after a moment
/// (#2641): a frame then sends the move that does it, though the pointer is still.
fn frame_for_ink_hold(app: &FigApp, ctx: &egui::Context) {
    if let Some(wait) = app.session.ink_hold_wait() {
        ctx.request_repaint_after(wait);
    }
}

/// Pointer event `kind` at screen point `pos`, to the tools.
/// A drag held past the edge pans toward it, the layer or box going with the pointer.
fn pan_past_edge(app: &mut FigApp, ctx: &egui::Context, mods: &egui::Modifiers) {
    if super::autopan::wanted(app, ctx)
        && let Some(at) = ctx.input(|i| i.pointer.latest_pos())
        && super::autopan::pan(app, ctx, at)
    {
        send(app, ctx, PointerKind::Move, at, mods);
    }
}

/// A double- or triple-click in crop mode stays in crop mode (it would edit the points), and is
/// taken here. Its last press may have begun a resize on a side of the layer: its release ends that.
fn crop_mode_multi_click(app: &mut FigApp, resp: &egui::Response, pos: Pos2, mods: &egui::Modifiers) -> bool {
    if app.ui.crop.is_none() || !(resp.double_clicked() || resp.triple_clicked()) {
        return false;
    }
    if std::mem::take(&mut app.canvas.dragging) {
        send(app, &resp.ctx, PointerKind::Up, pos, mods);
    }
    true
}

pub(super) fn send(app: &mut FigApp, ctx: &egui::Context, kind: PointerKind, pos: Pos2, m: &egui::Modifiers) {
    let ev = pointer_event(app, kind, pos, m);
    // A hover where nothing changed since the last one finds what that one found (the state is
    // taken after it ran: what it set, such as the hovered layer, is part of it).
    let hover = kind == PointerKind::Hover;
    if hover && app.canvas.last_hover.as_ref().is_some_and(|k| *k == HoverKey::of(app, ev.clone())) {
        return;
    }
    if kind == PointerKind::Up {
        app.canvas.pressure = None;
    }
    // The tool clears its marquee on release. Keep its fixed corner and use the actual
    // release point, which may differ from the last move.
    let marquee = (kind == PointerKind::Up && app.ui.right_tab == crate::RightTab::Prototype && app.ui.present.is_none())
        .then(|| {
            let [x0, y0, x1, y1] = app.session.tool.overlay.marquee?;
            let ds = app.session.ds().ok()?;
            if !app.session.tool.autopans(ds.view.zoom) {
                return None;
            }
            let last = app.canvas.last_pointer?;
            let start = app.to_screen(if last.x == x0 { x1 } else { x0 }, if last.y == y0 { y1 } else { y0 });
            Some(Rect::from_two_pos(start, pos))
        })
        .flatten();
    app.canvas.last_pointer = Some(Point::new(ev.x, ev.y));
    // A gesture something else committed under the held button (a colour picker closing on this
    // press) leaves the rest of its drag with nothing to edit: that is not worth saying.
    let displayed = super::scale_handle_doc(app).cloned();
    if let Err(e) = app.session.pointer_with_scale_handles(&ev, displayed.as_deref())
        && !matches!(e, figcraft_engine::EngineError::NoGesture)
    {
        app.toast_engine(&e);
    }
    if let Some(rect) = marquee {
        crate::proto_canvas::marquee(app, ctx, rect);
    }
    // The release ends a crop resize of the layer (#3347): it went to the tool with Cmd/Ctrl.
    if kind == PointerKind::Up {
        app.canvas.crop_resize = false;
    }
    app.canvas.last_hover = hover.then(|| HoverKey::of(app, ev));
    app.handle_ui_requests();
}

/// Right-click at screen `pos`: select what's under the pointer (`deep`: the nested layer), then
/// open the context menu there. A frame's name label counts as the frame, as on a press, so a
/// label drawn over its section picks the frame, not the section behind it. A layer that is
/// already selected keeps the whole selection.
pub fn open_context_menu(app: &mut FigApp, pos: Pos2, deep: bool) {
    let p = app.to_page(pos);
    if let Ok(ds) = app.session.ds() {
        let (doc, page, sel, zoom) = (ds.doc.clone(), ds.page, ds.selection.clone(), ds.view.zoom.max(1e-6));
        // A frame's name label is the frame, as on a press, even where it sits over a section.
        let label = figcraft_engine::tools::label_at(&doc, page, &app.session.tool.labels, p);
        // A locked layer is picked too: the menu's Lock/Unlock then unlocks it.
        let opts = figcraft_doc::geometry::HitOpts { deep, locked: true };
        let hit = app.session.hit_pick_opts(&doc, page, p, 2.0 / zoom, opts);
        let target = label.or_else(|| hit.map(|leaf| figcraft_doc::geometry::select_target(&doc, leaf, &sel, deep)));
        if let Some(target) = target
            && !sel.contains(&target)
        {
            app.session.set_selection(vec![target]);
        }
    }
    app.ui.context_menu = Some((pos, app.session.selection()));
    app.ui.context_menu_shown = false;
}

#[cfg(all(test, target_os = "linux"))]
mod wheel_input_tests {
    use super::WheelInput;
    use egui::{Event, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, RawInput, Rect, TouchPhase, Vec2, vec2};

    fn wheel(source: MouseWheelSource, unit: MouseWheelUnit, dy: f32) -> Event {
        wheel_phase(source, unit, dy, TouchPhase::Move)
    }

    fn wheel_phase(source: MouseWheelSource, unit: MouseWheelUnit, dy: f32, phase: TouchPhase) -> Event {
        Event::MouseWheel { unit, source, delta: vec2(0.0, dy), phase, modifiers: Modifiers::NONE }
    }

    fn input(time: f64, events: Vec<Event>) -> RawInput {
        RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))), time: Some(time), events, ..Default::default() }
    }

    fn frame(ctx: &egui::Context, wheels: &mut WheelInput, time: f64, events: Vec<Event>) -> (egui::FullOutput, Vec2, Vec2, Vec2) {
        let mut observed = (Vec2::ZERO, Vec2::ZERO, Vec2::ZERO);
        let mut out = ctx.run_ui(input(time, events), |ui| {
            let ctx = ui.ctx();
            let (mouse, touchpad) = wheels.update(ctx);
            observed = (mouse, touchpad, ctx.input(|i| i.smooth_scroll_delta));
        });
        out.textures_delta.clear();
        (out, observed.0, observed.1, observed.2)
    }

    fn repaint_delay(out: &egui::FullOutput) -> std::time::Duration {
        out.viewport_output.get(&egui::ViewportId::ROOT).map_or(std::time::Duration::MAX, |v| v.repaint_delay)
    }

    #[test]
    fn separate_mouse_smoothing_matches_egui_on_every_layout_pass() {
        let ctx = egui::Context::default();
        let mut wheels = WheelInput::default();
        let mut deltas = Vec::new();
        let mut out = ctx.run_ui(input(1.0, vec![wheel(MouseWheelSource::Unknown, MouseWheelUnit::Line, -1.0)]), |ui| {
            let ctx = ui.ctx();
            let (mouse, touchpad) = wheels.update(ctx);
            deltas.push((mouse, touchpad, ctx.input(|i| i.smooth_scroll_delta)));
            if ctx.current_pass_index() == 0 {
                ctx.request_discard("test wheel layout pass");
            }
        });
        out.textures_delta.clear();

        assert_eq!(deltas.len(), 2, "the test must exercise a discarded pass");
        for (mouse, touchpad, aggregate) in deltas {
            assert_eq!(touchpad, Vec2::ZERO);
            assert!((mouse - aggregate).length() < 1e-5, "separate mouse smoothing must follow egui on every pass: {mouse} vs {aggregate}");
        }
    }

    #[test]
    fn opposing_device_residuals_keep_requesting_repaints() {
        let ctx = egui::Context::default();
        let mut wheels = WheelInput::default();
        // A `Trackpad`-sourced point event stays touchpad motion without a gesture `Start` and
        // leaves the same smoothing residual egui gives an unknown point event of this size.
        let events =
            vec![wheel(MouseWheelSource::Unknown, MouseWheelUnit::Line, -1.0), wheel(MouseWheelSource::Trackpad, MouseWheelUnit::Point, 40.0)];
        let (_, mouse, _, aggregate) = frame(&ctx, &mut wheels, 1.0, events);
        assert!(aggregate.abs().max_elem() < 1e-5, "the aggregate residual must cancel for this test: {aggregate}");
        assert!(mouse != Vec2::ZERO, "the mouse residual must remain: {mouse}");

        frame(&ctx, &mut wheels, 1.0 + 1.0 / 60.0, vec![]);
        let (out, mouse, _, _) = frame(&ctx, &mut wheels, 1.0 + 2.0 / 60.0, vec![]);
        assert!(mouse != Vec2::ZERO, "the separate mouse state still has motion: {mouse}");
        assert_eq!(repaint_delay(&out), std::time::Duration::ZERO, "a pending device residual must request another frame");
    }

    #[test]
    fn pixel_only_point_wheel_is_mouse_but_a_finger_gesture_is_touchpad() {
        let ctx = egui::Context::default();
        let mut wheels = WheelInput::default();
        // A pixel-only wheel: point deltas with `Move` and no open gesture.
        let (_, mouse, touchpad, _) = frame(&ctx, &mut wheels, 1.0, vec![wheel(MouseWheelSource::Unknown, MouseWheelUnit::Point, -6.0)]);
        assert!(mouse != Vec2::ZERO, "a pixel-only wheel stays at gain 1: {mouse}");
        assert_eq!(touchpad, Vec2::ZERO);
        assert_eq!(wheels.last_was_mouse, Some(true));

        // A finger gesture starts with `Start`, which carries the gesture's first delta the way
        // winit sends it (egui's smoothing ignores a `Start` delta; only the phase opens the
        // gesture), and continues with `Move`.
        let (_, mouse, touchpad, _) = frame(
            &ctx,
            &mut wheels,
            1.0 + 1.0 / 60.0,
            vec![
                wheel_phase(MouseWheelSource::Unknown, MouseWheelUnit::Point, -3.0, TouchPhase::Start),
                wheel(MouseWheelSource::Unknown, MouseWheelUnit::Point, -6.0),
            ],
        );
        assert_eq!(mouse, Vec2::ZERO);
        assert!(touchpad != Vec2::ZERO, "finger motion belongs to the touchpad state: {touchpad}");
        assert_eq!(wheels.last_was_mouse, Some(false));

        // `End` closes the gesture; the next bare `Move` is a pixel-only wheel again.
        frame(&ctx, &mut wheels, 1.0 + 2.0 / 60.0, vec![wheel_phase(MouseWheelSource::Unknown, MouseWheelUnit::Point, 0.0, TouchPhase::End)]);
        let (_, mouse, touchpad, _) = frame(&ctx, &mut wheels, 1.0 + 3.0 / 60.0, vec![wheel(MouseWheelSource::Unknown, MouseWheelUnit::Point, -6.0)]);
        assert!(mouse != Vec2::ZERO, "after End the pixel wheel is at gain 1: {mouse}");
        assert_eq!(touchpad, Vec2::ZERO);
        assert_eq!(wheels.last_was_mouse, Some(true));
    }

    #[test]
    fn a_finger_gesture_without_end_expires() {
        let ctx = egui::Context::default();
        let mut wheels = WheelInput::default();
        frame(
            &ctx,
            &mut wheels,
            1.0,
            vec![
                wheel_phase(MouseWheelSource::Unknown, MouseWheelUnit::Point, 0.0, TouchPhase::Start),
                wheel(MouseWheelSource::Unknown, MouseWheelUnit::Point, -6.0),
            ],
        );
        // Less than a second of silence: the gesture is still open.
        let (_, mouse, touchpad, _) = frame(&ctx, &mut wheels, 1.5, vec![wheel(MouseWheelSource::Unknown, MouseWheelUnit::Point, -6.0)]);
        assert_eq!(mouse, Vec2::ZERO);
        assert!(touchpad != Vec2::ZERO, "a short pause does not end the gesture: {touchpad}");
        // After the timeout a bare `Move` is a pixel-only wheel again.
        let (_, mouse, touchpad, _) = frame(&ctx, &mut wheels, 3.0, vec![wheel(MouseWheelSource::Unknown, MouseWheelUnit::Point, -6.0)]);
        assert!(mouse != Vec2::ZERO, "the expired gesture no longer accelerates: {mouse}");
        assert_eq!(touchpad, Vec2::ZERO);
    }

    #[test]
    fn prototype_drag_advances_the_mouse_smoothing_state() {
        let mut session = figcraft_engine::Session::new();
        let frame =
            crate::present_tests::id(&session.execute("frame.create", &serde_json::json!({"x": 0, "y": 0, "width": 200, "height": 150})).unwrap());
        session.execute("select.set", &serde_json::json!({"ids": [frame]})).unwrap();
        let mut ui = crate::layers_drag_tests::Ui::new(session);
        ui.app.ui.right_tab = crate::RightTab::Prototype;
        ui.app.run("view.zoomSelection", serde_json::json!({})).unwrap();
        for _ in 0..2 {
            ui.frame(vec![]);
        }
        let wheel_at = ui.app.canvas.rect.center();
        ui.frame(vec![egui::Event::PointerMoved(wheel_at), wheel(MouseWheelSource::Unknown, MouseWheelUnit::Line, -3.0)]);
        let before = ui.app.canvas.wheel_input.mouse.smooth_scroll_delta;
        assert!(before.length() > 0.0, "the wheel must leave a smoothing residual: {before}");

        // The wheel pans the frame, so find its handle again before starting the drag.
        let doc = ui.app.session.doc().unwrap().clone();
        let (_, at) = *crate::canvas::proto_canvas::handles(&ui.app, &doc, &[frame]).first().unwrap();
        ui.button(at, true);
        assert!(crate::canvas::proto_canvas::drag_active(&ui.ctx), "the press must capture the prototype drag");
        let during = ui.app.canvas.wheel_input.mouse.smooth_scroll_delta;
        assert!(during.length() < before.length(), "the prototype drag must not freeze the residual: {before} → {during}");
        for _ in 0..10 {
            ui.frame(vec![]);
        }
        let later = ui.app.canvas.wheel_input.mouse.smooth_scroll_delta;
        assert!(later.length() < during.length(), "the residual must keep advancing during the drag: {during} → {later}");
        ui.button(at, false);
    }
}
