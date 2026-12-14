use super::{FigApp, Point, PointerKind, Pos2, Rect, Ui, json, pointer_event};

/// What a hover was found in: the event (where, the modifiers, the zoom) and what decides what it
/// hits (the file and page, their revision, the selection, the tool and modes). The same again finds
/// the same, so it isn't sent again.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HoverKey {
    event: figcraft_engine::tools::PointerEvent,
    doc: Option<(u64, figcraft_engine::doc::NodeId, u64)>,
    selection: Vec<figcraft_engine::doc::NodeId>,
    tool: figcraft_engine::ToolId,
    modes: [bool; 3],
}

impl HoverKey {
    fn of(app: &FigApp, event: figcraft_engine::tools::PointerEvent) -> Self {
        let ds = app.session.ds().ok();
        HoverKey {
            event,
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

/// The wheel's scroll and the zoom for this frame. With Preferences ▸ Scroll wheel zoom on, a
/// mouse wheel zooms and Cmd/Ctrl+wheel scrolls ([`swap_wheel`]); Shift+wheel still scrolls
/// sideways, and trackpads, pinches and touch screens are left as they are.
fn wheel_zoom(app: &mut FigApp, ctx: &egui::Context, zoom: f32, shift: bool) -> (egui::Vec2, f32) {
    let (wheel, latest, pinch) = ctx.input(|i| {
        let latest = i.events.iter().rev().find_map(|e| match e {
            egui::Event::MouseWheel { unit, source, .. } => Some(is_mouse_wheel(*source, *unit)),
            _ => None,
        });
        let pinch = i.multi_touch().is_some() || i.events.iter().any(|e| matches!(e, egui::Event::Zoom(_)));
        (i.smooth_scroll_delta, latest, pinch)
    });
    let speed = ctx.options(|o| o.input_options.scroll_zoom_speed);
    // egui spreads a wheel step over a few frames: the kind holds until the next scroll event.
    if let Some(mouse) = latest {
        app.canvas.wheel_is_mouse = mouse;
    }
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
/// a wheel scrolls by lines and a trackpad by points, which is the best guess there is.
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
        pan_view(app, &ctx, pos, &mods, down, None);
    }
}

/// One frame of a pan (the middle or a side button held, or Space + drag): the view follows the
/// pointer from where the pan began, and the pan ends once no button that pans is held. A primary
/// drag the pan began over ends with `release` (where the button went up and the modifiers held
/// then) when this frame has one, in the view as the pan had it then.
fn pan_view(app: &mut FigApp, ctx: &egui::Context, pos: Pos2, mods: &egui::Modifiers, middle_down: bool, release: Option<(Pos2, egui::Modifiers)>) {
    // A primary drag under way when the pan began ends when its button is let go, pan or
    // not: the engine gets its release here, as it does over the canvas or off it. The view is
    // panned to where the pointer was let go first, so the release lands on what was under it
    // then, however the pointer moved on before the frame ended.
    if app.canvas.dragging && !ctx.input(|i| i.pointer.primary_down()) {
        app.canvas.dragging = false;
        let (at, m) = release.unwrap_or((pos, *mods));
        if app.canvas.middle_pan.is_some() {
            pan_to(app, at);
        }
        send(app, PointerKind::Up, at, &m);
    }
    pan_to(app, pos);
    if !middle_down && !ctx.input(|i| i.pointer.primary_down()) {
        app.canvas.middle_pan = None;
    }
}

/// The view of a pan with the pointer at `pos`: moved by as much as the pointer since the pan
/// began (which begins here, when none is under way).
fn pan_to(app: &mut FigApp, pos: Pos2) {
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

/// Where the primary button last went down and up this frame, each with the modifiers held then.
#[derive(Clone, Copy, Default)]
pub(super) struct ButtonEvents {
    pub(super) press: Option<(Pos2, egui::Modifiers)>,
    pub(super) release: Option<(Pos2, egui::Modifiers)>,
}

/// This frame's primary press and release, the modifiers at each followed through the frame's
/// events from `held` (as the last frame ended). A frame whose events change no modifier held the
/// same ones throughout. A button event's own modifiers are not taken: a shell may leave them out.
pub(super) fn button_events(i: &egui::InputState, held: egui::Modifiers) -> ButtonEvents {
    let changes =
        i.events.iter().any(|e| matches!(e, egui::Event::ModifiersChanged(_) | egui::Event::Key { .. } | egui::Event::WindowFocused(false)));
    let mut now = if changes { held } else { i.modifiers };
    let mut out = ButtonEvents::default();
    for e in &i.events {
        match e {
            egui::Event::ModifiersChanged(m) | egui::Event::Key { modifiers: m, .. } => now = *m,
            egui::Event::WindowFocused(false) => now = egui::Modifiers::NONE,
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, .. } => {
                *(if *pressed { &mut out.press } else { &mut out.release }) = Some((*pos, now));
            }
            _ => {}
        }
    }
    out
}

/// A callout or kept measurement held by the pointer: settled by this frame's release when there
/// is one (off the canvas: where it was last on it), or else moved to where the pointer is. True
/// when the overlay took the frame.
fn overlay_press(app: &mut FigApp, ctx: &egui::Context, hover_pos: Option<Pos2>) -> bool {
    match crate::dev_mode::released_at(ctx) {
        Some(at) if app.canvas.rect.contains(at) => {
            crate::dev_mode::input(app, ctx, at);
            true
        }
        Some(_) => {
            crate::dev_mode::end_released(app, ctx);
            true
        }
        None => hover_pos.filter(|p| app.canvas.rect.contains(*p)).is_some_and(|pos| crate::dev_mode::input(app, ctx, pos)),
    }
}

/// The pointer and keys on the canvas. False when something on it with a cursor of its own has
/// the pointer (a comment pin, a ruler guide, a gradient or padding handle): the tool's cursor
/// then doesn't show.
pub(super) fn input(app: &mut FigApp, ui: &mut Ui, resp: &egui::Response) -> bool {
    let buttons = ui.ctx().input(|i| button_events(i, app.canvas.held));
    app.canvas.buttons = buttons;
    app.canvas.held = ui.ctx().input(|i| i.modifiers);
    settle_click(app, ui.ctx());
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
    // A callout or kept measurement being dragged has the pointer until it is let go, over a
    // spacing handle, a comment pin or anything else on the canvas. Let go this frame, it goes
    // where it was let go (off the canvas: where it was last on it), wherever the pointer went next,
    // before anything the pointer is over now can take the frame.
    if !app.canvas.dragging && crate::dev_mode::pressing(app) && overlay_press(app, &ctx, hover_pos) {
        return false;
    }
    if !app.canvas.dragging && crate::selection_spacing::input(app, &ctx, hover_pos, resp.hovered(), app.canvas.space_pan) {
        return false;
    }
    // Dropped files import onto the canvas, behind a card while they do ([`crate::pending_open`]);
    // a dropped document opens as a file of its own, as on the home screen. Dev Mode imports
    // nothing into the design, and says so once for the whole drop.
    import_dropped(app, &ctx, hover_pos);
    let Some(pos) = hover_pos.filter(|p| app.canvas.rect.contains(*p)) else {
        // A drag released off the canvas, or off the window, ends where it was let go this frame
        // (on the canvas too, before the pointer left it), or else where the pointer was last seen.
        if app.canvas.dragging && !ctx.input(|i| i.pointer.primary_down()) {
            app.canvas.dragging = false;
            let last = || hover_pos.or_else(|| app.canvas.last_pointer.map(|p| app.to_screen(p.x, p.y))).map(|at| (at, mods));
            if let Some((at, m)) = buttons.release.or_else(last) {
                // In the view a pan under way had when it was let go, as over the canvas.
                if app.canvas.middle_pan.is_some() {
                    pan_to(app, at);
                }
                send(app, PointerKind::Up, at, &m);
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
        // So is a handle drag, and a callout or measurement dragged off it.
        crate::handles::end_released_drag(app, &ctx);
        crate::dev_mode::end_released(app, &ctx);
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
        pan_view(app, &ctx, pos, &mods, middle_down, buttons.release);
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
    // Annotation callouts and kept measurements: picked, dragged, relabelled, removed.
    if !app.canvas.dragging && resp.hovered() && crate::dev_mode::input(app, &ctx, pos) {
        // They have the pointer: what the tool showed for it before (a hover distance, the layer
        // it would pick) goes, as when it leaves the canvas.
        left(app);
        if let Ok(ds) = app.session.ds_mut()
            && ds.hover.is_some()
        {
            ds.hover = None;
        }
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
        let ev = pointer_event(app, PointerKind::DoubleClick, pos, &mods);
        if let Err(e) = app.session.pointer(&ev) {
            app.toast(e.to_string());
        }
        app.canvas.dragging = false;
        return true;
    }
    let primary_pressed = ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Primary));
    let primary_down = ctx.input(|i| i.pointer.primary_down());
    let primary_released = ctx.input(|i| i.pointer.button_released(egui::PointerButton::Primary));
    // The press and the release carry their own positions and modifiers: both in one frame (a
    // quick click or a slow frame) would otherwise send the press from the hover position the
    // pointer ended at, and a modifier let go after the release would change what it lands on.
    let (press, release) = (buttons.press, buttons.release);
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
        // A release goes where the button went up, not where the pointer went next in the frame
        // (a measurement ends on the layer it was let go over).
        let (at, m) = match k {
            PointerKind::Down => press.unwrap_or((pos, mods)),
            PointerKind::Up => release.unwrap_or((pos, mods)),
            _ => (pos, mods),
        };
        send(app, k, at, &m);
        // The pointer also let go within this frame (a quick click, or a slow frame): the tools get
        // the release too, so the press's gesture ends — a quick click with a shape tool still
        // draws and returns to Move, and a double-click right after drawing finds the Move tool.
        if matches!(k, PointerKind::Down) && primary_released {
            app.canvas.dragging = false;
            let (at, m) = release.unwrap_or((pos, mods));
            send(app, PointerKind::Up, at, &m);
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
        send(app, PointerKind::Move, at, mods);
    }
}

/// A double- or triple-click in crop mode stays in crop mode (it would edit the points), and is
/// taken here. Its last press may have begun a resize on a side of the layer: its release ends that.
fn crop_mode_multi_click(app: &mut FigApp, resp: &egui::Response, pos: Pos2, mods: &egui::Modifiers) -> bool {
    if app.ui.crop.is_none() || !(resp.double_clicked() || resp.triple_clicked()) {
        return false;
    }
    if std::mem::take(&mut app.canvas.dragging) {
        send(app, PointerKind::Up, pos, mods);
    }
    true
}

/// A press the canvas overlays held (a kept measurement's line over a layer, with the Measurement
/// tool) that became a drag: the tool gets it after all, pressed where on the page, at the zoom
/// and with the modifiers it went down with (`from`, however the view moved or zoomed since, so
/// it hits what it would have then) and moved to `to` (its last point on the canvas, in the view
/// now) with `m` held, then let go where and with the modifiers `release` has when it was (off the
/// canvas too), as if it had had it all along.
pub(crate) fn hand_press_to_tool(
    app: &mut FigApp,
    from: (Point, f64, egui::Modifiers),
    to: Pos2,
    m: &egui::Modifiers,
    release: Option<(Pos2, egui::Modifiers)>,
) {
    app.canvas.dragging = true;
    app.ui.context_menu = None;
    let start = app.to_screen(from.0.x, from.0.y);
    let mut down = pointer_event(app, PointerKind::Down, start, &from.2);
    (down.x, down.y, down.zoom) = (from.0.x, from.0.y, from.1);
    send_event(app, down);
    send(app, PointerKind::Move, to, &release.map_or(*m, |r| r.1));
    if let Some((at, r)) = release {
        app.canvas.dragging = false;
        send(app, PointerKind::Up, at, &r);
    }
}

fn send(app: &mut FigApp, kind: PointerKind, pos: Pos2, m: &egui::Modifiers) {
    send_event(app, pointer_event(app, kind, pos, m));
}

fn send_event(app: &mut FigApp, ev: figcraft_engine::tools::PointerEvent) {
    let kind = ev.kind;
    // A hover where nothing changed since the last one finds what that one found (the state is
    // taken after it ran: what it set, such as the hovered layer, is part of it).
    let hover = kind == PointerKind::Hover;
    if hover && app.canvas.last_hover.as_ref().is_some_and(|k| *k == HoverKey::of(app, ev.clone())) {
        return;
    }
    if kind == PointerKind::Up {
        app.canvas.pressure = None;
    }
    app.canvas.last_pointer = Some(Point::new(ev.x, ev.y));
    // A gesture something else committed under the held button (a colour picker closing on this
    // press) leaves the rest of its drag with nothing to edit: that is not worth saying.
    if let Err(e) = app.session.pointer(&ev)
        && !matches!(e, figcraft_engine::EngineError::NoGesture)
    {
        app.toast(e.to_string());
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
