//! Accessibility: names, roles and states for the custom-painted widgets (the AccessKit tree a
//! screen reader reads), and the keyboard navigation mode.
//!
//! Keyboard navigation: F6 / Shift+F6 move the keyboard between the regions of the window (the
//! toolbar, the layers panel, the canvas and the properties panel); Tab / Shift+Tab follow the
//! framework's one Tab order over every control the window draws, across regions; Enter or Space
//! activate the control; the arrows move along the toolbar and through the layer rows; a menu or
//! flyout opened from the keyboard takes it, and gives it back to its button when it closes; a press
//! on the canvas, Escape, and a file that opens or comes to the front give the canvas the keyboard,
//! where every shortcut works as usual (Tab selects the next layer). A focus ring shows the control
//! with the keyboard until the next pointer press.
//!
//! The regions' controls come from what the last frame drew (egui keeps every widget's rectangle
//! and sense), so panels don't register their controls. Widget names are only built while a screen
//! reader asks for the tree (egui runs the node writers only then).
//!
//! Locking: egui runs the node writers (`accesskit_node_builder`) and the `ctx.data`, `ctx.input`,
//! `ctx.memory` and `ctx.viewport` closures with its context locked. Nothing in them may call the
//! context again (a nested call deadlocks; debug builds panic after 10 s): read what they need
//! first, as everything here does (`a11y_tests` runs every path with the tree on).

use crate::controls::EditorUi as _;
use craft_ui::runtime::overlay::{self, OpenFilter};
use egui::accesskit::{self, Role, Toggled};
use egui::{Context, CornerRadius, Event, FocusDirection, Id, Key, LayerId, Modifiers, Order, Pos2, Rect, Response, Stroke, StrokeKind, Ui};
use figcraft_engine::keymap;

use crate::FigApp;
use crate::i18n::tr;
use crate::theme::Tokens;

/// The commands F6 and Shift+F6 are bound to.
pub const NEXT_REGION: &str = "view.nextRegion";
pub const PREVIOUS_REGION: &str = "view.previousRegion";

/// A part of the window F6 moves the keyboard to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Region {
    Toolbar,
    Layers,
    #[default]
    Canvas,
    Properties,
}

impl Region {
    /// In F6 order.
    pub const ALL: [Region; 4] = [Region::Toolbar, Region::Layers, Region::Canvas, Region::Properties];

    pub fn id(self) -> &'static str {
        match self {
            Region::Toolbar => "toolbar",
            Region::Layers => "layers",
            Region::Canvas => "canvas",
            Region::Properties => "properties",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.id().eq_ignore_ascii_case(s))
    }

    fn index(self) -> usize {
        self as usize
    }

    /// This region's entry of a per-region array.
    fn of<T>(self, a: &[T; 4]) -> &T {
        let [t, l, c, p] = a;
        match self {
            Region::Toolbar => t,
            Region::Layers => l,
            Region::Canvas => c,
            Region::Properties => p,
        }
    }

    fn of_mut<T>(self, a: &mut [T; 4]) -> &mut T {
        let [t, l, c, p] = a;
        match self {
            Region::Toolbar => t,
            Region::Layers => l,
            Region::Canvas => c,
            Region::Properties => p,
        }
    }
}

/// What a frame drew that the next frame's keyboard navigation needs.
#[derive(Clone, Copy, Default)]
struct Drawn {
    /// Where each region is (None: not shown).
    rects: [Option<Rect>; 4],
    /// The control F6 lands on in each region (the active tool, the selected layer's row).
    preferred: [Option<Id>; 4],
    /// The canvas widget.
    canvas: Option<Id>,
    /// An open popup the app draws itself: (the control that opened it, the popup's area id).
    popup: Option<(Id, Id)>,
    /// A layer row had the keyboard.
    row_focused: bool,
}

/// Where the keyboard goes on the next frame.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Move {
    /// By this many regions (F6, Shift+F6).
    Step(i32),
    /// To this region.
    To(Region),
}

/// Keyboard navigation state (in [`crate::UiState`]).
#[derive(Default)]
pub struct Nav {
    /// The region with the keyboard.
    pub region: Region,
    /// Keyboard mode: the keyboard moved the focus since the last pointer press (the ring shows).
    pub keyboard: bool,
    last: Drawn,
    next: Drawn,
    pending: Option<Move>,
    /// Frames left to give the selected layer's row the keyboard (the arrows moved the selection,
    /// and its row may only be laid out a frame later).
    refocus: u8,
    /// The control that opened the popup the keyboard went into, and the popup's layer.
    opener: Option<(Id, LayerId)>,
    /// A control the keyboard moved to: the properties panel scrolls it into view.
    scroll_to: Option<Id>,
    /// The file the canvas last showed (its uid).
    shown: Option<u64>,
    /// A file opened or came to the front, and its canvas has yet to ask for the keyboard.
    wants_canvas: bool,
    /// What had the keyboard as the last frame ended; the outer none is a last frame with no
    /// regions (the home screen, the presenter).
    focus_at_end: Option<Option<Id>>,
}

impl Nav {
    /// Move the keyboard `step` regions on (`view.nextRegion` / `view.previousRegion`).
    pub fn step(&mut self, step: i32) {
        self.pending = Some(match self.pending {
            Some(Move::Step(s)) => Move::Step(s.saturating_add(step)),
            _ => Move::Step(step),
        });
    }

    /// Give `region` the keyboard (control channel `ui.set {focusRegion}`).
    pub fn go(&mut self, region: Region) {
        self.pending = Some(Move::To(region));
    }

    /// The region the point `p` is in (the toolbar floats over the canvas; the side panels scroll,
    /// so a control scrolled below a panel's bottom still belongs to it).
    fn region_at(&self, p: Pos2) -> Option<Region> {
        let rect = |r: Region| *r.of(&self.last.rects);
        if rect(Region::Toolbar).is_some_and(|r| r.contains(p)) {
            return Some(Region::Toolbar);
        }
        for r in [Region::Layers, Region::Properties] {
            if rect(r).is_some_and(|rect| rect.x_range().contains(p.x) && p.y >= rect.min.y) {
                return Some(r);
            }
        }
        rect(Region::Canvas).filter(|r| r.contains(p)).map(|_| Region::Canvas)
    }

    fn shown(&self, r: Region) -> bool {
        r == Region::Canvas || r.of(&self.last.rects).is_some()
    }
}

// ---------------------------------------------------------------------------------------------
// What the panels tell navigation while they draw.

/// `ui` draws (part of) `region` this frame; it is also a container named `label` for screen
/// readers. Call it before the region's widgets.
pub fn region(nav: &mut Nav, ui: &Ui, region: Region, role: Role, label: &str) {
    area(nav, region, ui.max_rect());
    container(ui, role, label);
}

/// `region` covers `rect` this frame (added to what it already covers).
pub fn area(nav: &mut Nav, region: Region, rect: Rect) {
    let slot = region.of_mut(&mut nav.next.rects);
    *slot = Some(slot.map_or(rect, |s| s.union(rect)));
}

/// A container node named `label` holding `ui`'s widgets (call before them).
pub fn container(ui: &Ui, role: Role, label: &str) {
    let r = ui.max_rect();
    ui.ctx().accesskit_node_builder(ui.unique_id(), |n| {
        n.set_role(role);
        n.set_label(label);
        n.set_bounds(bounds(r));
    });
}

/// `ui`'s container node covers `rect` (a container smaller than its `Ui`: the toolbar).
pub fn container_bounds(ui: &Ui, rect: Rect) {
    ui.ctx().accesskit_node_builder(ui.unique_id(), |n| n.set_bounds(bounds(rect)));
}

/// F6 into `region` lands on `id` (the active tool, the selected layer's row).
pub fn prefer(nav: &mut Nav, region: Region, id: Id) {
    *region.of_mut(&mut nav.next.preferred) = Some(id);
}

/// The canvas widget: a press on it, F6 and Escape give it the keyboard (shortcuts keep working
/// while it has it); screen readers read it as "Canvas" with `describe()` (what is selected) as its
/// description.
pub fn canvas(nav: &mut Nav, resp: &Response, describe: impl FnOnce() -> String) {
    nav.next.canvas = Some(resp.id);
    area(nav, Region::Canvas, resp.rect);
    shared(&resp.ctx, |s| s.canvas = Some(resp.id));
    canvas_keys(&resp.ctx, resp.id);
    node(resp, tr("Canvas"), |n| {
        n.set_role(Role::Group);
        n.set_description(describe());
    });
}

/// While the canvas has the keyboard, Escape is a shortcut there.
fn canvas_keys(ctx: &Context, canvas: Id) {
    ctx.memory_mut(|m| m.set_focus_lock_filter(canvas, egui::EventFilter { escape: true, ..Default::default() }));
}

/// An open popup drawn by the app itself (egui `Area` `area`), opened from `opener`: a keyboard
/// user who opened it moves into it.
pub fn popup(nav: &mut Nav, opener: Id, area: Id) {
    nav.next.popup = Some((opener, area));
}

/// A layer row: while it has the keyboard, the arrows move through the layers.
pub fn layer_row(nav: &mut Nav, resp: &Response) {
    if resp.has_focus() {
        nav.next.row_focused = true;
    }
}

/// The properties panel's scroll area: scroll the control the keyboard just moved to into view.
/// Call at the end of the scroll area's contents.
pub fn scroll_focus(nav: &mut Nav, ui: &Ui) {
    if let Some(id) = nav.scroll_to.take()
        && let Some(r) = ui.ctx().read_response(id)
        && nav.region_at(r.rect.center()) == Some(Region::Properties)
        && !ui.clip_rect().contains_rect(r.rect)
    {
        r.scroll_to_me(None);
    }
}

// ---------------------------------------------------------------------------------------------
// State the widget helpers read from the context (they only see a `Ui` or a `Response`).

#[derive(Clone, Default)]
struct Shared {
    canvas: Option<Id>,
    /// A control on the canvas that keeps the canvas's keys while it has the keyboard (the option
    /// the arrows reach in the board text's @mention picker: typing goes on in the text).
    canvas_part: Option<Id>,
    /// The root `Ui::scope_id` of the frame. A resizable panel's real `__resize` widget is
    /// `root_scope.with(<panel salt>).with("__resize")`; FigCraft's panels are fixed, so its own
    /// `panel_edge` and `pages_edge` IDs are the ones to exclude today.
    root_scope: Option<Id>,
    keyboard: bool,
    /// The focused widget showed its focus itself this frame (no ring needed).
    ring: Option<Id>,
    /// The focused widget's ring goes round this rectangle (clipped to the second) instead of the
    /// widget: a control made of several widgets, a row whose visible part is inset.
    ring_rect: Option<(Id, Rect, Rect)>,
    /// The focused control's name (`ui.inspect` › `focus.control`).
    name: String,
}

/// Run `f` on the running window's temporary `Shared` accessibility state.
fn shared<R>(ctx: &Context, f: impl FnOnce(&mut Shared) -> R) -> R {
    let id = Id::unique(("figcraft_a11y", ctx.viewport_id()));
    ctx.data_mut(|d| f(d.get_temp_mut_or_default::<Shared>(id)))
}

/// The canvas's widget id, once it has been drawn.
pub fn canvas_id(ctx: &Context) -> Option<Id> {
    shared(ctx, |s| s.canvas)
}

/// Whether a widget other than the canvas has the keyboard (a field, a focused button): the
/// canvas shortcuts stay off then.
pub fn field_focused(ctx: &Context) -> bool {
    let (canvas, part) = shared(ctx, |s| (s.canvas, s.canvas_part));
    ctx.memory(|m| m.focused()).is_some_and(|f| Some(f) != canvas && Some(f) != part)
}

/// Set (or with None, clear) the control on the canvas that keeps the canvas's keys while it has
/// the keyboard ([`field_focused`] is false for it).
pub fn set_canvas_part(ctx: &Context, id: Option<Id>) {
    shared(ctx, |s| s.canvas_part = id);
}

/// The frame number a field last spent its Escape on.
fn escape_spent_id() -> Id {
    Id::unique("figcraft_a11y_escape_spent")
}

/// Marks this frame's Escape as spent by a field ending its edit: the popover the field sits in
/// leaves it alone, so Escape steps out of the field first and out of the popover next.
pub fn spend_escape(ui: &Ui) {
    let frame = ui.ctx().cumulative_frame_nr();
    ui.ctx().data_mut(|d| d.insert_temp(escape_spent_id(), frame));
}

/// Whether a field spent this frame's Escape (its edit ended, not the popover around it).
pub fn escape_spent(ctx: &Context) -> bool {
    ctx.data(|d| d.get_temp::<u64>(escape_spent_id())).is_some_and(|f| f == ctx.cumulative_frame_nr())
}

/// The name of the control with the keyboard (empty when unnamed or nothing has it).
pub fn focused_name(ctx: &Context) -> String {
    if ctx.memory(|m| m.focused()).is_none() {
        return String::new();
    }
    shared(ctx, |s| s.name.clone())
}

/// Whether a screen reader reads the tree this frame: spelled-out values (colours, zoom) are only
/// built then.
pub fn active(ctx: &Context) -> bool {
    ctx.viewport(|v| v.this_pass.accesskit_state.is_some())
}

/// Keyboard mode is on (the focus ring shows).
pub fn keyboard(ctx: &Context) -> bool {
    shared(ctx, |s| s.keyboard)
}

// ---------------------------------------------------------------------------------------------
// Frame hooks.

/// Before the panels draw: pointer presses, the focused control's region, and the navigation
/// keys (F6, arrows, Escape), which are taken out of the input when they move the keyboard.
pub fn begin(app: &mut FigApp, ctx: &Context, root_scope: Id) {
    app.ui.nav.last = std::mem::take(&mut app.ui.nav.next);
    // Before the keys: a panel edge derived from the root scope must already be excluded.
    shared(ctx, |s| s.root_scope = Some(root_scope));
    keys(app, ctx);
    let keyboard = app.ui.nav.keyboard;
    shared(ctx, |s| {
        s.keyboard = keyboard;
        s.ring = None;
        s.ring_rect = None;
        // Written again by the focused control as it draws.
        s.name.clear();
    });
}

fn keys(app: &mut FigApp, ctx: &Context) {
    // A press hides the ring, and the keyboard goes to the region pressed in.
    let press = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten());
    if let Some(p) = press {
        let nav = &mut app.ui.nav;
        nav.keyboard = false;
        nav.opener = None;
        nav.refocus = 0;
        if ctx.layer_id_at(p).is_none_or(|l| l == LayerId::background())
            && let Some(r) = nav.region_at(p)
        {
            nav.region = r;
        }
    }
    let focused = ctx.memory(|m| m.focused());
    let at_end = app.ui.nav.focus_at_end.take();
    let widget = focused.and_then(|id| last_widget(ctx, id));
    let on_background = widget.is_none_or(|w| w.layer_id == LayerId::background());
    // The control with the keyboard decides the region (a click into a field, a Tab in a panel);
    // a press elsewhere takes the keyboard from it later this frame.
    if let Some(w) = widget.filter(|_| on_background && press.is_none())
        && let Some(r) = app.ui.nav.region_at(w.rect.center())
    {
        app.ui.nav.region = r;
    }
    // Dialogs, the Actions palette and the presenter keep egui's own keyboard handling.
    if blocked(app) {
        app.ui.nav.pending = None;
        return;
    }
    if widget.is_some() && on_background && press.is_none() {
        tabbed(&mut app.ui.nav, ctx, at_end, focused);
    }
    // F6 / Shift+F6 (and the commands they run); an open modal keeps the keyboard.
    if !ctx.memory(|m| m.top_modal_layer().is_some())
        && let Some((id, key, m)) = binding_pressed(ctx, &[NEXT_REGION, PREVIOUS_REGION])
    {
        ctx.input_mut(|i| i.consume_key(m, key));
        app.ui.nav.step(if id == NEXT_REGION { 1 } else { -1 });
    }
    if let Some(mv) = app.ui.nav.pending.take() {
        let to = match mv {
            Move::To(r) => r,
            Move::Step(s) => next_region(&app.ui.nav, s),
        };
        // egui's own Tab and arrow moves would undo the move.
        ctx.memory_mut(|m| m.move_focus(FocusDirection::None));
        enter(app, ctx, to);
        return;
    }
    popups(app, ctx, focused, widget);
    if !on_background {
        return;
    }
    let region = app.ui.nav.region;
    // The modifiers each key was pressed with (not the ones held when the frame began).
    let pressed = |k: Key, m: Modifiers| {
        ctx.input(|i| {
            i.events.iter().any(|e| matches!(e, Event::Key { key, pressed: true, modifiers, .. } if *key == k && modifiers.matches_exact(m)))
        })
    };
    // egui moves the focus with the arrows too; here they belong to fields (steps), the toolbar
    // and the layer rows.
    let arrows = [Key::ArrowLeft, Key::ArrowRight, Key::ArrowUp, Key::ArrowDown];
    if focused.is_some() && arrows.iter().any(|k| ctx.input(|i| i.key_pressed(*k))) {
        ctx.memory_mut(|m| m.move_focus(FocusDirection::None));
    }
    let in_region =
        focused.is_some_and(|f| widget.is_some_and(|w| app.ui.nav.region_at(w.rect.center()) == Some(region)) && Some(f) != app.ui.nav.last.canvas);
    match region {
        Region::Toolbar if in_region => {
            // The arrows move on screen: a mirrored toolbar runs from right to left.
            let ahead = if app.ui.mirrored { -1 } else { 1 };
            for (k, step) in [(Key::ArrowLeft, -ahead), (Key::ArrowRight, ahead)] {
                if pressed(k, Modifiers::NONE) {
                    ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
                    app.ui.nav.keyboard = true;
                    step_within(app, ctx, region, step);
                }
            }
            for (k, last) in [(Key::Home, false), (Key::End, true)] {
                if pressed(k, Modifiers::NONE) {
                    ctx.input_mut(|i| i.consume_key(Modifiers::NONE, k));
                    app.ui.nav.keyboard = true;
                    let list = focusables(ctx, &app.ui.nav, region);
                    if let Some(id) = if last { list.last() } else { list.first() } {
                        focus(app, ctx, id.0);
                    }
                }
            }
        }
        Region::Layers if in_region && app.ui.nav.last.row_focused => {
            // The canvas shortcuts are off while a row has the keyboard: rename (F2, Cmd/Ctrl+R)
            // and the context menu (Shift+F10) work on its layer here.
            if let Some((id, key, m)) = binding_pressed(ctx, &["object.rename", "view.contextMenu"]) {
                ctx.input_mut(|i| i.consume_key(m, key));
                crate::shortcuts::run_binding(app, id);
            }
            for k in arrows {
                let shift = matches!(k, Key::ArrowUp | Key::ArrowDown) && pressed(k, Modifiers::SHIFT);
                if (pressed(k, Modifiers::NONE) || shift) && crate::layers::key_nav(app, k, shift) {
                    ctx.input_mut(|i| i.consume_key(if shift { Modifiers::SHIFT } else { Modifiers::NONE }, k));
                    app.ui.nav.keyboard = true;
                    app.ui.nav.refocus = 3;
                }
            }
        }
        _ => {}
    }
    // Escape gives the keyboard back to the canvas (a popup it closes keeps it where it was; a layer
    // rename it cancels gives it back to the row).
    if region != Region::Canvas
        && app.ui.rename.is_none()
        && pressed(Key::Escape, Modifiers::NONE)
        && !egui::Popup::is_any_open(ctx)
        && app.ui.nav.opener.is_none()
        && !menus_open(app)
    {
        // From the keyboard the canvas takes it; after the pointer (Escape in a field) only the
        // region changes.
        if app.ui.nav.keyboard {
            enter(app, ctx, Region::Canvas);
        } else {
            app.ui.nav.region = Region::Canvas;
        }
        return;
    }
    // In keyboard mode the canvas keeps the keyboard.
    if app.ui.nav.keyboard
        && region == Region::Canvas
        && ctx.memory(|m| m.focused()).is_none()
        && let Some(c) = app.ui.nav.last.canvas
    {
        ctx.memory_mut(|m| m.request_focus(c));
    }
}

/// Tab from one control to another turns keyboard mode on. The framework takes the key out of egui's
/// input and moves the focus before the frame, while the app and a press move it as a frame draws:
/// only Tab leaves the focus on another control than the last frame ended with. A closing dialog or
/// menu, in a layer of its own, gives the focus back between frames too.
fn tabbed(nav: &mut Nav, ctx: &Context, at_end: Option<Option<Id>>, focused: Option<Id>) {
    let (Some(before), Some(id)) = (at_end, focused) else { return };
    let from_region = before.is_none_or(|b| last_widget(ctx, b).is_some_and(|w| w.layer_id == LayerId::background()));
    if before == focused || !from_region || nav.last.canvas == focused {
        return;
    }
    nav.keyboard = true;
    if nav.region == Region::Properties {
        nav.scroll_to = Some(id);
    }
}

/// The first of the commands `ids` a key pressed this frame is bound to (canvas keys), with the key.
pub(crate) fn binding_pressed(ctx: &Context, ids: &[&str]) -> Option<(&'static str, Key, Modifiers)> {
    ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            Event::Key { key, physical_key, pressed: true, modifiers, .. } => {
                crate::shortcuts::lookup(keymap::Context::Canvas, *key, *physical_key, *modifiers)
                    .filter(|b| ids.contains(&b.id))
                    .map(|b| (b.id, *key, *modifiers))
            }
            _ => None,
        })
    })
}

/// A layer rename from the keyboard ended: the selected layer's row takes the keyboard again.
pub fn refocus_row(nav: &mut Nav) {
    if nav.keyboard {
        nav.region = Region::Layers;
        nav.refocus = 3;
    }
}

/// Open the context menu from the keyboard (Shift+F10, `view.contextMenu`): for the selection, at
/// its layer row when the layers panel has the keyboard, else on the canvas below the selection
/// (the middle of the canvas with nothing selected). The menu takes the keyboard (keyboard mode),
/// and gives it back to the row or the canvas when it closes. Call after the panels drew.
pub fn context_menu(app: &mut FigApp, ctx: &Context) {
    let nav = &app.ui.nav;
    let rect_of = |id: Id| ctx.viewport(|v| v.this_pass.widgets.get(id).or_else(|| v.prev_pass.widgets.get(id)).map(|w| w.rect));
    let row = (app.ui.layers_focus || nav.region == Region::Layers)
        .then(|| Region::Layers.of(&nav.next.preferred).or(*Region::Layers.of(&nav.last.preferred)))
        .flatten()
        .and_then(|id| Some((id, rect_of(id)?)));
    let (opener, pos, region) = match row {
        Some((id, r)) => (Some(id), egui::pos2(r.min.x + 40.0, r.max.y), Region::Layers),
        None => {
            let canvas = app.canvas.rect;
            let below = app.session.ds().ok().and_then(|ds| {
                let b = ds.selection.iter().filter_map(|i| ds.doc.world_bounds(*i)).reduce(|a, b| a.union(b))?;
                Some(egui::pos2(app.to_screen(b.x0, b.y1).x, app.to_screen(b.x0, b.y1).y + 8.0))
            });
            let pos = below.filter(|p| canvas.contains(*p)).unwrap_or(canvas.center());
            (nav.next.canvas.or(nav.last.canvas), pos, Region::Canvas)
        }
    };
    app.ui.context_menu = Some((pos, app.session.selection()));
    let nav = &mut app.ui.nav;
    nav.keyboard = true;
    nav.region = region;
    nav.opener = None;
    if let Some(id) = opener {
        ctx.memory_mut(|m| m.request_focus(id));
    }
    ctx.request_repaint();
}

/// After everything drew: the layer row the arrows moved to takes the keyboard, and the focus ring.
pub fn end(app: &mut FigApp, ctx: &Context) {
    // A popup registered before it closed later in the frame (Escape) isn't open any more.
    if !menus_open(app) {
        app.ui.nav.next.popup = None;
    }
    focus_canvas(app, ctx);
    let nav = &mut app.ui.nav;
    if nav.refocus > 0 {
        nav.refocus -= 1;
        if let Some(id) = *Region::Layers.of(&nav.next.preferred) {
            if ctx.memory(|m| m.focused()) != Some(id) {
                ctx.memory_mut(|m| m.request_focus(id));
            }
            nav.refocus = 0;
        }
        ctx.request_repaint();
    }
    nav.focus_at_end = Some(ctx.memory(|m| m.focused()));
    if nav.keyboard {
        ring(ctx);
    }
}

/// The canvas asks for the keyboard when its file opened or came to the front, and while nothing has
/// it in a mode that needs Tab. It waits for a
/// dialog, menu or popup to close, and leaves the keyboard with a text field and with a floating
/// window's control.
fn focus_canvas(app: &mut FigApp, ctx: &Context) {
    let Some(canvas) = app.ui.nav.next.canvas else { return };
    let Ok(uid) = app.session.ds().map(|d| d.uid) else { return };
    let nav = &mut app.ui.nav;
    if nav.last.canvas.is_none() || nav.shown != Some(uid) {
        nav.shown = Some(uid);
        nav.wants_canvas = true;
    }
    let focused = ctx.memory(|m| m.focused());
    let needed = nav.wants_canvas || (focused.is_none() && tab_mode(app));
    if !needed || overlay_open(app, ctx) {
        return;
    }
    let layer = focused.map(|id| ctx.viewport(|v| v.this_pass.widgets.get(id).map(|w| w.layer_id)));
    // A field that takes the keyboard as it opens is drawn in the next pass.
    if layer == Some(None) {
        ctx.request_repaint();
        return;
    }
    app.ui.nav.wants_canvas = false;
    if !ctx.text_edit_focused() && layer.flatten().is_none_or(|l| l == LayerId::background()) {
        ctx.memory_mut(|m| m.request_focus(canvas));
        canvas_keys(ctx, canvas);
        ctx.request_repaint();
    }
}

/// A mode on the canvas in which Tab has work: the keyboard selection box, pick select, text editing.
fn tab_mode(app: &FigApp) -> bool {
    app.ui.key_box.is_some() || app.ui.pick.is_some() || app.session.ds().is_ok_and(|d| d.text_edit.is_some())
}

/// A dialog, the palette, the presenter, a menu or a popup is open, or a closing menu is about to
/// give the keyboard back to its button.
pub(crate) fn overlay_open(app: &FigApp, ctx: &Context) -> bool {
    blocked(app)
        || menus_open(app)
        || app.ui.nav.opener.is_some()
        || crate::dialogs::open(&app.ui)
        || egui::Popup::is_any_open(ctx)
        || ctx.memory(|m| m.top_modal_layer().is_some())
        || overlay::any_open(ctx, OpenFilter::Modal)
}

/// Dialogs, the palette, the presenter and the home screen have no regions.
pub(crate) fn blocked(app: &FigApp) -> bool {
    let u = &app.ui;
    u.palette.is_some()
        || u.about
        || u.preferences
        || u.variables.is_some()
        || u.export_preview
        || u.color_profile.is_some()
        || u.present.is_some()
        || u.home
        || u.find.is_some()
        || !app.has_files()
}

/// Menus the app draws itself (Escape closes them, and the keyboard stays put).
fn menus_open(app: &FigApp) -> bool {
    app.ui.main_menu || app.ui.tool_flyout.is_some() || app.ui.context_menu.is_some() || app.ui.notices.is_open()
}

/// The region `step` regions on from the current one, skipping regions not shown.
fn next_region(nav: &Nav, step: i32) -> Region {
    // A full turn at most each way.
    let step = step.clamp(-4, 4);
    let n = Region::ALL.len() as i32;
    let cur = nav.region.index() as i32;
    let dir = step.signum();
    let mut i = cur;
    let mut left = step.abs();
    for _ in 0..(n * step.abs().max(1)) {
        if left == 0 {
            break;
        }
        i = (i + dir).rem_euclid(n);
        if Region::ALL.get(i as usize).is_some_and(|r| nav.shown(*r)) {
            left -= 1;
        }
    }
    Region::ALL.get(i as usize).copied().unwrap_or_default()
}

/// Give `region` the keyboard: the canvas, or the region's preferred control, else its first.
/// Open menus close.
fn enter(app: &mut FigApp, ctx: &Context, region: Region) {
    egui::Popup::close_all(ctx);
    app.ui.main_menu = false;
    app.ui.tool_flyout = None;
    app.ui.context_menu = None;
    let nav = &mut app.ui.nav;
    nav.region = region;
    nav.keyboard = true;
    nav.opener = None;
    nav.refocus = 0;
    if region == Region::Canvas {
        match nav.last.canvas {
            Some(c) => ctx.memory_mut(|m| m.request_focus(c)),
            None => drop_focus(ctx),
        }
        ctx.request_repaint();
        return;
    }
    let list = focusables(ctx, nav, region);
    let target = region.of(&nav.last.preferred).filter(|p| list.iter().any(|(id, _)| id == p)).or_else(|| list.first().map(|w| w.0));
    match target {
        Some(id) => focus(app, ctx, id),
        None => drop_focus(ctx),
    }
}

fn drop_focus(ctx: &Context) {
    ctx.memory_mut(|m| {
        if let Some(f) = m.focused() {
            m.surrender_focus(f);
        }
    });
}

fn focus(app: &mut FigApp, ctx: &Context, id: Id) {
    ctx.memory_mut(|m| m.request_focus(id));
    if app.ui.nav.region == Region::Properties {
        app.ui.nav.scroll_to = Some(id);
    }
    ctx.request_repaint();
}

/// The toolbar's arrows: the next or previous control in the region, wrapping.
fn step_within(app: &mut FigApp, ctx: &Context, region: Region, step: i32) {
    let list = focusables(ctx, &app.ui.nav, region);
    let n = list.len() as i32;
    if n == 0 {
        return;
    }
    let focused = ctx.memory(|m| m.focused());
    let cur = focused.and_then(|f| list.iter().position(|(id, _)| *id == f));
    let Some(cur) = cur else {
        let first = if step > 0 { list.first() } else { list.last() };
        if let Some((id, _)) = first {
            focus(app, ctx, *id);
        }
        return;
    };
    let next = (cur as i32 + step.signum()).rem_euclid(n);
    if let Some((id, _)) = list.get(next as usize) {
        focus(app, ctx, *id);
    }
}

/// The controls of `region` the last frame drew, in drawing order (the panels' edges, which resize
/// them, are left out).
fn focusables(ctx: &Context, nav: &Nav, region: Region) -> Vec<(Id, Rect)> {
    let canvas = nav.last.canvas;
    // Both the real resize widgets (should a panel ever become resizable) and FigCraft's own
    // custom panel and pages-list edges, which must never enter the F6/Tab order.
    let mut edges = vec![Id::unique(("panel_edge", "left")), Id::unique(("panel_edge", "right")), Id::unique("pages_edge")];
    if let Some(root) = shared(ctx, |s| s.root_scope) {
        edges.push(root.with("left_panel").with("__resize"));
        edges.push(root.with("right_panel").with("__resize"));
    }
    ctx.viewport(|v| {
        v.prev_pass
            .widgets
            .get_layer(LayerId::background())
            .filter(|w| {
                w.enabled
                    && w.sense.is_focusable()
                    && w.rect.is_positive()
                    && w.rect.is_finite()
                    && Some(w.id) != canvas
                    && !edges.contains(&w.id)
                    && nav.region_at(w.rect.center()) == Some(region)
            })
            .map(|w| (w.id, w.rect))
            .collect()
    })
}

fn last_widget(ctx: &Context, id: Id) -> Option<egui::WidgetRect> {
    ctx.viewport(|v| v.prev_pass.widgets.get(id).copied())
}

/// The first control of `layer` the last frame drew (not the area itself: egui's `Area` senses
/// clicks on its background as `<area id>.with("move")`).
pub(crate) fn first_in(ctx: &Context, layer: LayerId) -> Option<Id> {
    let background = layer.id.with("move");
    ctx.viewport(|v| {
        v.prev_pass.widgets.get_layer(layer).find(|w| w.enabled && w.sense.is_focusable() && w.rect.is_positive() && w.id != background).map(|w| w.id)
    })
}

/// Preferred first item when the popup menu containing `resp` opens from the keyboard.
pub(crate) fn initial_focus(resp: &Response) {
    resp.ctx.data_mut(|d| d.insert_temp(resp.layer_id.id.with("a11y_initial_focus"), resp.id));
}

/// A menu opened from the keyboard takes it (its preferred initial item, else its first item);
/// when the keyboard leaves the menu (Escape, or a pick that closes it), the control that opened
/// it gets it back.
fn popups(app: &mut FigApp, ctx: &Context, focused: Option<Id>, widget: Option<egui::WidgetRect>) {
    let nav = &mut app.ui.nav;
    if let Some((opener, layer)) = nav.opener {
        let in_menu = widget.is_some_and(|w| w.layer_id == layer);
        let popup_open = egui::Popup::is_id_open(ctx, layer.id);
        if focused.is_none() || (widget.is_none() && !popup_open) {
            // While an egui Popup is still open (for example on the first Escape inside a submenu,
            // before the submenu handler restores focus to its parent row), keep the recorded
            // opener so the eventual root dismissal still returns focus to the opener button.
            if popup_open {
                ctx.request_repaint();
                return;
            }
            nav.opener = None;
            if last_widget(ctx, opener).is_some() {
                ctx.memory_mut(|m| m.request_focus(opener));
                ctx.request_repaint();
            }
        } else if !in_menu && !popup_open && first_in(ctx, layer).is_none() {
            nav.opener = None;
        }
        return;
    }
    if !nav.keyboard {
        return;
    }
    let Some(f) = focused.filter(|_| widget.is_some_and(|w| w.layer_id == LayerId::background())) else { return };
    let layer = match nav.last.popup {
        Some((opener, area)) if opener == f => LayerId::new(Order::Foreground, area),
        _ => {
            // egui's `Popup::default_response_id` of the control (the menus `menu_popup` opens).
            let id = f.with("popup");
            if !egui::Popup::is_id_open(ctx, id) {
                return;
            }
            LayerId::new(Order::Foreground, id)
        }
    };
    let preferred = ctx
        .data(|d| d.get_temp::<Id>(layer.id.with("a11y_initial_focus")))
        .filter(|&id| last_widget(ctx, id).is_some_and(|w| w.layer_id == layer && w.enabled && w.sense.is_focusable()));
    if let Some(first) = preferred.or_else(|| first_in(ctx, layer)) {
        ctx.data_mut(|d| d.remove::<Id>(layer.id.with("a11y_initial_focus")));
        ctx.memory_mut(|m| m.request_focus(first));
        nav.opener = Some((f, layer));
        ctx.request_repaint();
    }
}

/// The focus ring around the focused control (unless it showed its focus itself).
fn ring(ctx: &Context) {
    let Some(id) = ctx.memory(|m| m.focused()) else { return };
    let (own, canvas, custom) = shared(ctx, |s| (s.ring == Some(id), s.canvas == Some(id), s.ring_rect.filter(|r| r.0 == id)));
    if own {
        return;
    }
    let Some(w) = ctx.viewport(|v| v.this_pass.widgets.get(id).copied()) else { return };
    let painter = ctx.layer_painter(w.layer_id);
    let (rect, painter) = match custom {
        Some((_, rect, clip)) => (rect.expand(1.0), painter.with_clip_rect(clip)),
        None if canvas => (w.rect.shrink(3.0), painter),
        None => (w.interact_rect.expand(1.0), painter),
    };
    if rect.is_positive() {
        paint_ring(&painter, rect);
    }
}

fn paint_ring(painter: &egui::Painter, rect: Rect) {
    let t = Tokens::get(painter.ctx());
    painter.rect_stroke(rect, CornerRadius::same(6), Stroke::new(2.0, t.focus), StrokeKind::Outside);
}

/// The focus ring goes round `rect` (inside `ui`'s clip) while `resp` has the keyboard: a control
/// made of several widgets (a number field's label and value), a row whose visible part is inset.
pub fn ring_around(ui: &Ui, rect: Rect, resp: &Response) {
    if resp.has_focus() {
        let clip = ui.clip_rect().expand(4.0);
        shared(&resp.ctx, |s| s.ring_rect = Some((resp.id, rect, clip)));
    }
}

/// `resp` shows its focus itself (a highlighted menu row): no ring around it.
pub fn own_focus(resp: &Response) {
    if resp.has_focus() {
        shared(&resp.ctx, |s| s.ring = Some(resp.id));
    }
}

// ---------------------------------------------------------------------------------------------
// Names, roles and states.

fn bounds(r: Rect) -> accesskit::Rect {
    accesskit::Rect { x0: r.min.x.into(), y0: r.min.y.into(), x1: r.max.x.into(), y1: r.max.y.into() }
}

fn toggled(on: bool) -> Toggled {
    if on { Toggled::True } else { Toggled::False }
}

/// Write `resp`'s node: its bounds, `label`, then `fill`. Also remembers the focused control's name.
fn node(resp: &Response, label: &str, fill: impl FnOnce(&mut accesskit::Node)) {
    remember(resp, label);
    let r = resp.rect;
    resp.ctx.accesskit_node_builder(resp.id, |n| {
        n.set_bounds(bounds(r));
        if !label.is_empty() {
            n.set_label(label);
        }
        fill(n);
    });
}

/// Keep the focused control's name for `ui.inspect`.
fn remember(resp: &Response, name: &str) {
    if resp.has_focus() && !name.is_empty() {
        shared(&resp.ctx, |s| {
            if s.name != name {
                s.name.clear();
                s.name.push_str(name);
            }
        });
    }
}

/// A tooltip's name and key: "Rectangle  R" is the name "Rectangle" and the key "R" (tooltips
/// put two spaces before the key).
pub fn split_tip(tip: &str) -> (&str, Option<&str>) {
    match tip.split_once("  ") {
        Some((name, key)) if !key.trim().is_empty() => (name.trim_end(), Some(key.trim())),
        _ => (tip, None),
    }
}

/// The same hover cue as an egui button, including when AccessKit is off. A disabled
/// custom button may still sense hover for its tooltip. Leave drag and tool cursors alone.
fn clickable(resp: &Response, label: &str, fill: impl FnOnce(&mut accesskit::Node)) {
    if resp.hovered() && resp.contains_pointer() && resp.enabled() && resp.sense.senses_click() && !resp.sense.senses_drag() {
        resp.ctx.output_mut(|out| {
            if out.cursor_icon == egui::CursorIcon::Default {
                out.cursor_icon = egui::CursorIcon::PointingHand;
            }
        });
    }
    node(resp, label, fill);
}

/// A button named by its tooltip ("Align left  ⌥A": the name and the key).
pub fn button(resp: &Response, tip: &str) {
    let (name, key) = split_tip(tip);
    clickable(resp, name, |n| {
        n.set_role(Role::Button);
        if let Some(k) = key {
            n.set_keyboard_shortcut(k);
        }
    });
}

/// A button named by `label` as it is: no key is split off (a file name may hold two spaces).
pub fn named_button(resp: &Response, label: &str) {
    clickable(resp, label, |n| n.set_role(Role::Button));
}

/// A column header that sorts its table when clicked, `sorted` = Some(descending) while the
/// table is sorted by it.
pub fn column_header(resp: &Response, label: &str, sorted: Option<bool>) {
    clickable(resp, label, |n| {
        n.set_role(Role::ColumnHeader);
        n.add_action(accesskit::Action::Click);
        if let Some(descending) = sorted {
            n.set_sort_direction(if descending { accesskit::SortDirection::Descending } else { accesskit::SortDirection::Ascending });
        }
    });
}

/// A link, named by its text.
pub fn link(resp: &Response, label: &str) {
    clickable(resp, label, |n| n.set_role(Role::Link));
}

/// A button opening a menu or flyout, `expanded` while it is open.
pub fn menu_button(resp: &Response, label: &str, expanded: bool) {
    clickable(resp, label, |n| {
        n.set_role(Role::Button);
        n.set_has_popup(accesskit::HasPopup::Menu);
        n.set_expanded(expanded);
    });
}

/// A button that shows or hides what is under it, `expanded` while that shows.
pub fn disclosure(resp: &Response, label: &str, expanded: bool) {
    clickable(resp, label, |n| {
        n.set_role(Role::Button);
        n.set_expanded(expanded);
    });
}

/// A toggle button (a tool, a segment), pressed when `on`.
pub fn toggle(resp: &Response, tip: &str, on: bool) {
    let (name, key) = split_tip(tip);
    clickable(resp, name, |n| {
        n.set_role(Role::Button);
        n.set_toggled(toggled(on));
        if let Some(k) = key {
            n.set_keyboard_shortcut(k);
        }
    });
}

/// Give text a name. An input keeps its editing role when named by its caption.
pub fn label(resp: &Response, text: &str) {
    node(resp, text, |n| {
        if !matches!(n.role(), Role::TextInput | Role::MultilineTextInput) {
            n.set_role(Role::Label);
        }
    });
}

/// A heading over a group of controls (a Preferences section), for a screen reader's list of headings.
pub fn heading(resp: &Response, text: &str) {
    node(resp, text, |n| n.set_role(Role::Heading));
}

/// Give an indeterminate progress indicator the name of its visible status message.
pub fn progress(resp: &Response, label: &str) {
    node(resp, label, |n| {
        n.set_role(Role::ProgressIndicator);
        n.set_busy();
    });
}

/// A status shown in place (a badge), with what it means.
pub fn status(resp: &Response, label: &str, description: &str) {
    node(resp, label, |n| {
        n.set_role(Role::Status);
        n.set_description(description);
    });
}

/// A message screen readers speak when it appears or changes (a polite live region), without
/// taking the keyboard: a toast.
pub fn announce(resp: &Response, text: &str) {
    node(resp, text, |n| {
        n.set_role(Role::Status);
        n.set_live(accesskit::Live::Polite);
    });
}

/// A tab, selected when it's the one shown.
pub fn tab(resp: &Response, label: &str, selected: bool) {
    clickable(resp, label, |n| {
        n.set_role(Role::Tab);
        n.set_selected(selected);
    });
}

pub fn checkbox(resp: &Response, label: &str, on: bool) {
    checkbox_tri(resp, label, Some(on));
}

/// A checkbox that can be mixed (`None`, announced as "mixed" rather than unchecked).
pub fn checkbox_tri(resp: &Response, label: &str, state: Option<bool>) {
    clickable(resp, label, |n| {
        n.set_role(Role::CheckBox);
        n.set_toggled(match state {
            Some(on) => toggled(on),
            None => Toggled::Mixed,
        });
    });
}

pub fn radio(resp: &Response, label: &str, on: bool) {
    clickable(resp, label, |n| {
        n.set_role(Role::RadioButton);
        n.set_toggled(toggled(on));
    });
}

/// A number field: its value (`suffix` after it), or `empty` ("Mixed", "Auto") without one.
pub fn number(resp: &Response, label: &str, value: Option<f64>, suffix: &str, empty: &str) {
    node(resp, label, |n| {
        n.set_role(Role::SpinButton);
        match value {
            Some(v) => {
                n.set_numeric_value(v);
                n.set_value(format!("{}{suffix}", crate::widgets::fmt_num_local(v)));
            }
            None => n.set_value(empty),
        }
    });
}

/// An area drawn in with the pointer (a sketch), named by `label`, `description` saying what's in it.
pub fn drawing(resp: &Response, label: &str, description: &str) {
    node(resp, label, |n| {
        n.set_role(Role::Canvas);
        n.set_description(description);
    });
}

/// A picture described by `label`.
pub fn image(resp: &Response, label: &str) {
    node(resp, label, |n| n.set_role(Role::Image));
}

/// A picture drawn without a widget of its own (an image in a presented prototype), node `id` at
/// `rect`, described by `label`, in `ui`'s container.
pub fn image_at(ui: &Ui, id: Id, rect: Rect, label: &str) {
    ui.ctx().register_accesskit_parent(id, ui.unique_id());
    ui.ctx().accesskit_node_builder(id, |n| {
        n.set_role(Role::Image);
        n.set_label(label);
        n.set_bounds(bounds(rect));
    });
}

/// Each image fill that shows in `root` (a presented screen, a board page) as an [`image_at`] node
/// named by its alt text, where it shows: `to_screen` places a page rectangle, `clip` is what is in
/// view. A layer whose shown images have no alt text is, with `layer_names`, one image named as the
/// Layers panel names the layer (an unnamed one by its kind); without it they are decoration and
/// left out. What doesn't show isn't read:
/// hidden or fully transparent layers and what they hold, invisible or fully transparent fills,
/// masks that only mask (and what they hold), and what clipping frames or `clip` cut away. A text's
/// fills are what its characters show.
pub fn image_alts(
    ui: &Ui,
    doc: &figcraft_doc::Document,
    root: figcraft_doc::NodeId,
    clip: Rect,
    layer_names: bool,
    to_screen: impl Fn(figcraft_geom::Rect) -> Rect,
) {
    // Each shown layer's clip on the page (None: nothing clips it), as the prototype hotspots work it out.
    let mut clips: std::collections::HashMap<figcraft_doc::NodeId, Option<figcraft_geom::Rect>> = std::collections::HashMap::new();
    for id in doc.subtree(root) {
        let Some(n) = doc.node(id) else { continue };
        let parent_clip = match n.parent.filter(|_| id != root) {
            Some(p) => match clips.get(&p) {
                Some(c) => *c,
                // The parent doesn't show.
                None => continue,
            },
            None => None,
        };
        if !n.visible || n.opacity <= 0.0 || (n.is_mask && !n.show_mask) {
            continue;
        }
        let shown = doc.world_bounds(id).map(|b| parent_clip.map_or(b, |c| c.intersect(b)));
        clips.insert(id, if n.clip && n.kind.is_frame_like() { shown.or(parent_clip) } else { parent_clip });
        let Some(rect) = shown.map(|b| to_screen(b).intersect(clip)).filter(|r| r.is_positive()) else { continue };
        // A text's fills are what its characters show: each different list its runs show, once.
        let mut lists = vec![];
        if let figcraft_doc::NodeKind::Text(t) = &n.kind {
            for (.., st) in t.spans() {
                let f = st.fills.as_ref().unwrap_or(&n.fills);
                if !lists.contains(&f) {
                    lists.push(f);
                }
            }
        }
        if lists.is_empty() {
            lists.push(&n.fills);
        }
        // The first shown image without alt text, and whether any shown image has it.
        let (mut undescribed, mut described) = (None, false);
        for (j, fills) in lists.into_iter().enumerate() {
            for (k, f) in fills.iter().enumerate() {
                if let figcraft_color::PaintKind::Image(img) = &f.kind
                    && f.visible
                    && f.opacity > 0.0
                {
                    if img.alt.is_empty() {
                        undescribed.get_or_insert((j, k));
                    } else {
                        described = true;
                        image_at(ui, ui.scope_id().with(("image_alt", id, j, k)), rect, &img.alt);
                    }
                }
            }
        }
        if layer_names
            && !described
            && let Some((j, k)) = undescribed
        {
            let name = if n.name.is_empty() { tr(n.kind.label()) } else { &n.name };
            image_at(ui, ui.scope_id().with(("image_alt", id, j, k)), rect, name);
        }
    }
}

/// A board's objects as nodes a screen reader reads in reading order: stickies, shapes, text,
/// connectors (and what they join) and code blocks, each named by its text, said as what it is,
/// selected or not, and "locked" when it is. Sections are regions named by their name, holding
/// their objects (none while their contents are hidden). Hidden and fully transparent objects
/// aren't read. `to_screen` places a page rectangle.
pub fn board_objects(
    ui: &Ui,
    doc: &figcraft_doc::Document,
    page: figcraft_doc::NodeId,
    selection: &[figcraft_doc::NodeId],
    to_screen: impl Fn(figcraft_geom::Rect) -> Rect,
) {
    board_level(ui, doc, page, ui.unique_id(), selection, &to_screen);
}

/// `parent`'s readable children, in reading order, as nodes in `container`.
fn board_level(
    ui: &Ui,
    doc: &figcraft_doc::Document,
    parent: figcraft_doc::NodeId,
    container: Id,
    selection: &[figcraft_doc::NodeId],
    to_screen: &dyn Fn(figcraft_geom::Rect) -> Rect,
) {
    let mut shown = vec![];
    readable(doc, parent, &mut shown);
    for (id, (role, kind, name, description), b) in reading_order(shown) {
        let node = ui.scope_id().with(("board_object", id));
        // Locked itself or inside a locked layer, as the canvas treats it.
        let (selected, locked) = (selection.contains(&id), figcraft_engine::tools::locked_in(doc, id));
        // Platform adapters report selection only for list and tree items, so it's also said.
        let description = [description.as_str(), if selected { tr("selected") } else { "" }, if locked { tr("locked") } else { "" }]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        ui.ctx().register_accesskit_parent(node, container);
        ui.ctx().accesskit_node_builder(node, |n| {
            n.set_role(role);
            n.set_label(name);
            n.set_bounds(bounds(to_screen(b)));
            n.set_selected(selected);
            if !kind.is_empty() {
                n.set_role_description(kind);
            }
            if !description.is_empty() {
                n.set_description(description);
            }
        });
        if role == Role::Region && matches!(doc.node(id).map(|n| &n.kind), Some(figcraft_doc::NodeKind::Section { contents_hidden: false })) {
            board_level(ui, doc, id, node, selection, to_screen);
        }
    }
}

/// A board object as it's read: its layer, how it reads, and where it is on the page.
type Readable = (figcraft_doc::NodeId, (Role, &'static str, String, String), figcraft_geom::Rect);

/// Adds `parent`'s shown board objects to `out`, with those in its shown groups and frames, which
/// read as part of `parent`.
fn readable(doc: &figcraft_doc::Document, parent: figcraft_doc::NodeId, out: &mut Vec<Readable>) {
    use figcraft_doc::NodeKind;
    let Some(p) = doc.node(parent) else { return };
    for &c in &p.children {
        let Some(n) = doc.node(c).filter(|n| n.visible && n.opacity > 0.0) else { continue };
        if let Some(object) = board_object(doc, c, n) {
            if let Some(b) = shown_bounds(doc, c) {
                out.push((c, object, b));
            }
        } else if matches!(n.board, None | Some(figcraft_doc::BoardItem::Stack { .. })) && matches!(n.kind, NodeKind::Group | NodeKind::Frame) {
            // A sticky stack's notes read one by one, as they do when it's fanned out.
            readable(doc, c, out);
        }
    }
}

/// Where layer `id` shows on the page: its bounds within every frame around it that clips its
/// content. None: it's clipped away entirely.
fn shown_bounds(doc: &figcraft_doc::Document, id: figcraft_doc::NodeId) -> Option<figcraft_geom::Rect> {
    let mut b = doc.world_bounds(id)?;
    for a in doc.ancestors(id) {
        if !doc.node(a).is_some_and(|n| n.clip && !n.is_page()) {
            continue;
        }
        let c = doc.world_bounds(a)?;
        // Not by area: a straight connector has none, yet shows inside the frame.
        if b.x0 >= c.x1 || b.x1 <= c.x0 || b.y0 >= c.y1 || b.y1 <= c.y0 {
            return None;
        }
        b = figcraft_geom::Rect::new(b.x0.max(c.x0), b.y0.max(c.y0), b.x1.min(c.x1), b.y1.min(c.y1));
    }
    Some(b)
}

/// How a screen reader reads board layer `id`: its role, what it is (empty: the role says it), its
/// name (its text, else what it is) and description. None: not a board object that is read.
fn board_object(doc: &figcraft_doc::Document, id: figcraft_doc::NodeId, n: &figcraft_doc::Node) -> Option<(Role, &'static str, String, String)> {
    use figcraft_doc::{BoardItem, End, NodeKind};
    let text = shown_text(doc, id);
    let (role, kind, description) = match (&n.board, &n.kind) {
        (Some(BoardItem::Sticky { author }), _) => {
            (Role::Note, tr("Sticky note"), if author.is_empty() { String::new() } else { crate::i18n::trf("by {name}", &[("name", author)]) })
        }
        (Some(BoardItem::Shape { shape, .. }), _) => (Role::Group, tr("Shape"), tr(shape.label()).to_string()),
        (Some(BoardItem::CodeBlock { language }), _) => (Role::Code, tr("Code block"), tr(language.label()).to_string()),
        (Some(BoardItem::Connector(c)), _) => {
            let end = |e: &End| match e {
                End::Node { node, .. } if !is_shown(doc, *node) || shown_bounds(doc, *node).is_none() => tr("a hidden object").to_string(),
                End::Node { node, .. } => {
                    Some(shown_text(doc, *node)).filter(|t| !t.is_empty()).or_else(|| doc.node(*node).map(|n| n.name.clone())).unwrap_or_default()
                }
                End::Point { .. } => tr("a point").to_string(),
            };
            let (from, to) = (end(&c.from), end(&c.to));
            let label = figcraft_engine::board::label_of(doc, id).map(|l| shown_text(doc, l)).unwrap_or_default();
            let description = crate::i18n::trf("from {from} to {to}", &[("from", &from), ("to", &to)]);
            return Some((Role::Group, tr("Connector"), if label.is_empty() { tr("Connector").to_string() } else { label }, description));
        }
        (None, NodeKind::Section { contents_hidden }) => {
            let hidden = if *contents_hidden { tr("contents hidden").to_string() } else { String::new() };
            return Some((Role::Region, "", n.name.clone(), hidden));
        }
        // An empty text shows nothing.
        (None, NodeKind::Text(_)) if !text.is_empty() => (Role::Label, "", String::new()),
        _ => return None,
    };
    let name = if text.is_empty() { kind.to_string() } else { text };
    Some((role, kind, name, description))
}

/// The text board layer `id` shows: its own characters for a text, else its object's text (a
/// sticky's note, a shape's or label's text); empty when it has none or it's hidden.
fn shown_text(doc: &figcraft_doc::Document, id: figcraft_doc::NodeId) -> String {
    let t = figcraft_engine::board::text_of(doc, id).unwrap_or(id);
    match doc.node(t).filter(|_| is_shown(doc, t)).map(|n| &n.kind) {
        Some(figcraft_doc::NodeKind::Text(d)) => d.characters.trim().to_string(),
        _ => String::new(),
    }
}

/// Whether layer `id` shows: it and its parents are visible and not fully transparent, and no
/// section it is in hides its contents.
fn is_shown(doc: &figcraft_doc::Document, id: figcraft_doc::NodeId) -> bool {
    let shows = |n: &figcraft_doc::Node| n.visible && n.opacity > 0.0;
    doc.node(id).is_some_and(shows)
        && doc
            .ancestors(id)
            .into_iter()
            .all(|a| doc.node(a).is_some_and(|n| shows(n) && !matches!(n.kind, figcraft_doc::NodeKind::Section { contents_hidden: true })))
}

/// `items` in reading order: rows top to bottom, each left to right. An item whose top is above the
/// middle of (or level with the top of) every item already in its row reads in that row, so a sticky a little lower than the
/// one beside it still reads after it, while two stickies one above the other stay in separate rows
/// even when a tall object beside them spans both.
fn reading_order<T>(mut items: Vec<(figcraft_doc::NodeId, T, figcraft_geom::Rect)>) -> Vec<(figcraft_doc::NodeId, T, figcraft_geom::Rect)> {
    items.sort_by(|a, b| a.2.y0.total_cmp(&b.2.y0));
    let mut rows: Vec<Vec<_>> = vec![];
    for item in items {
        match rows.last_mut() {
            // Same top: same row, even with no height (a straight connector).
            Some(row) if row.iter().all(|f: &(_, _, figcraft_geom::Rect)| item.2.y0 < (f.2.y0 + f.2.y1) / 2.0 || item.2.y0 == f.2.y0) => {
                row.push(item)
            }
            _ => rows.push(vec![item]),
        }
    }
    rows.into_iter()
        .flat_map(|mut row| {
            row.sort_by(|a, b| a.2.x0.total_cmp(&b.2.x0));
            row
        })
        .collect()
}

/// A slider over `min`..=`max` at `value` (None = mixed).
pub fn slider(resp: &Response, label: &str, value: Option<f64>, min: f64, max: f64) {
    node(resp, label, |n| {
        n.set_role(Role::Slider);
        n.set_min_numeric_value(min);
        n.set_max_numeric_value(max);
        if let Some(v) = value {
            n.set_numeric_value(v);
            n.set_value(crate::widgets::fmt_num_local(v));
        }
    });
}

/// A slider over `min`..=`max` at `value` advertising AccessKit `SetValue`, `Increment`, and
/// `Decrement` actions. Returns the new clamped value when an assistive-technology action arrives.
pub fn slider_actions(resp: &Response, label: &str, value: f64, min: f64, max: f64, step: f64) -> Option<f64> {
    node(resp, label, |n| {
        n.set_role(Role::Slider);
        n.set_min_numeric_value(min);
        n.set_max_numeric_value(max);
        n.set_numeric_value(value);
        n.set_value(crate::widgets::fmt_num_local(value));
        n.add_action(accesskit::Action::SetValue);
        n.add_action(accesskit::Action::Increment);
        n.add_action(accesskit::Action::Decrement);
    });
    let target_node = resp.id.accesskit_id();
    let mut out = None;
    resp.ctx.input_mut(|i| {
        i.events.retain(|ev| {
            let Event::AccessKitActionRequest(req) = ev else {
                return true;
            };
            if req.target_node != target_node {
                return true;
            }
            match req.action {
                accesskit::Action::SetValue => {
                    let next = match &req.data {
                        Some(accesskit::ActionData::NumericValue(v)) => Some(*v),
                        Some(accesskit::ActionData::Value(s)) => s.trim().parse::<f64>().ok(),
                        _ => None,
                    }
                    .filter(|v| v.is_finite());
                    if let Some(v) = next {
                        out = Some(v.clamp(min, max));
                    }
                    false
                }
                accesskit::Action::Increment => {
                    out = Some((out.unwrap_or(value) + step).clamp(min, max));
                    false
                }
                accesskit::Action::Decrement => {
                    out = Some((out.unwrap_or(value) - step).clamp(min, max));
                    false
                }
                _ => true,
            }
        });
    });
    out
}

/// A text field showing `value`.
pub fn text(resp: &Response, label: &str, value: &str) {
    node(resp, label, |n| {
        n.set_role(Role::TextInput);
        n.set_value(value);
    });
}

/// A dropdown showing `value`, open when `expanded`.
pub fn combo(resp: &Response, label: &str, value: &str, expanded: bool) {
    // An unlabelled dropdown goes by what it shows.
    if label.is_empty() {
        remember(resp, value);
    }
    clickable(resp, label, |n| {
        n.set_role(Role::ComboBox);
        n.set_value(value);
        n.set_expanded(expanded);
    });
}

/// Whether the menu `resp` opens ([`crate::right::menu_popup`]) is open.
pub fn menu_open(resp: &Response) -> bool {
    egui::Popup::is_id_open(&resp.ctx, egui::Popup::default_response_id(resp))
}

/// A menu item, a checkable one when `checked` is set. `trail` is what the row shows at its right:
/// a key (`Shift+Cmd+K`, said the platform's way) or other text (a size), its description.
pub fn menu_item(resp: &Response, label: &str, trail: &str, checked: Option<bool>) {
    clickable(resp, label, |n| {
        match checked {
            Some(on) => {
                n.set_role(Role::MenuItemCheckBox);
                n.set_toggled(toggled(on));
            }
            None => n.set_role(Role::MenuItem),
        }
        if keymap::parse(trail).is_some() {
            n.set_keyboard_shortcut(keymap::display(trail, crate::shortcuts::platform()));
        } else if !trail.is_empty() {
            n.set_description(trail);
        }
    });
}

/// A menu item opening a submenu.
pub fn submenu(resp: &Response, label: &str, open: bool) {
    clickable(resp, label, |n| {
        n.set_role(Role::MenuItem);
        n.set_has_popup(accesskit::HasPopup::Menu);
        n.set_expanded(open);
    });
}

/// `resp` can't be used now (a menu item whose command doesn't apply).
pub fn disabled(resp: &Response) {
    node(resp, "", |n| n.set_disabled());
}

/// `resp`'s node also says `text` (a menu row's state, e.g. "locked"), after any description
/// already set (joined with ", ").
pub fn describe(resp: &Response, text: &str) {
    node(resp, "", |n| {
        let d = match n.description() {
            Some(old) if !old.is_empty() => format!("{old}, {text}"),
            _ => text.to_string(),
        };
        n.set_description(d);
    });
}

/// What a layer row says besides its name.
pub struct RowInfo<'a> {
    /// The layer's type ("Frame", "Text").
    pub kind: &'a str,
    /// Nesting depth (0: on the page).
    pub depth: usize,
    pub selected: bool,
    /// Open or closed when the layer has children.
    pub expanded: Option<bool>,
    pub hidden: bool,
    pub locked: bool,
}

/// A layer row in the layers tree.
pub fn tree_item(resp: &Response, name: &str, info: &RowInfo) {
    node(resp, name, |n| {
        n.set_role(Role::TreeItem);
        n.set_level(info.depth + 1);
        n.set_selected(info.selected);
        if let Some(open) = info.expanded {
            n.set_expanded(open);
        }
        let mut d = info.kind.to_string();
        for (on, word) in [(info.hidden, tr("hidden")), (info.locked, tr("locked"))] {
            if on {
                d.push_str(", ");
                d.push_str(word);
            }
        }
        n.set_description(d);
    });
}

/// An item of a list with one current item (a page).
pub fn list_item(resp: &Response, label: &str, selected: bool) {
    clickable(resp, label, |n| {
        n.set_role(Role::ListBoxOption);
        n.set_selected(selected);
    });
}

/// A colour swatch showing `value` ("#FF0000", "Linear gradient").
pub fn color(resp: &Response, label: &str, value: &str) {
    clickable(resp, label, |n| {
        n.set_role(Role::ColorWell);
        n.set_value(value);
    });
}

/// Tooltips that also name the control for screen readers.
pub trait Tip {
    /// The tooltip, and for a clickable control its name (and key: "Align left  ⌥A").
    fn tip(self, tip: impl AsRef<str>) -> Self;
}

impl Tip for Response {
    fn tip(self, tip: impl AsRef<str>) -> Self {
        if self.sense.senses_click() {
            button(&self, tip.as_ref());
        }
        self.on_hover_ui(move |ui| {
            ui.caption(tip.as_ref());
        })
    }
}
