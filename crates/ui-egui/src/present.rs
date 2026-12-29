//! The prototype player: presents a frame full-window ([`show`]) or in the preview pane floating
//! over the canvas ([`show_pane`]), and follows its interactions. Both run the same [`player`].
//!
//! The player works on its own copy of the document (interactive components, variables and scroll
//! offsets change it without touching the user's file) and copies the editor's document again
//! whenever it changes, so the preview pane follows edits live. On a device, the presented frame
//! is sized to the device's screen ([`fit_viewport`]): a frame bigger than the screen scrolls
//! through its whole size (as in Figma, with no overflow setting), while content past the frame's
//! own edges scrolls only as its overflow allows and is otherwise clipped. A responsive prototype's frame is instead resized to the screen
//! (the device's, else the player's whole area) and laid out again, its constraints and auto layout
//! responding (`figcraft_engine::cmd::proto::respond`, on the player's copy, from the design each
//! time). Device bodies are drawn in code in the device's colour. Every frame is rendered through
//! `figcraft_render::render_node`
//! into a texture. Smart animate interpolates a temporary document between the outgoing and
//! incoming states ([`smart_interpolate`]) and renders it each animation frame; the other
//! transitions move or fade the two cached textures ([`transition_frames`]).
//!
//! The full-window presenter sizes the prototype by its [`PresentView`] (fit, fit width, fill or
//! actual size; Z cycles them); a prototype bigger than the window pans. Scrolling keeps its
//! momentum after a drag or the wheel lets go ([`fling_axis`]), and a drag past the end of a
//! scroll range stretches ([`rubber_band`]) and springs back on release.
//!
//! A page's Motion timeline plays on the display copy from when a screen shows (`timeline`).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use egui::{Align2, Color32, CornerRadius, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use figcraft_color::{Color, Paint, PaintKind};
use figcraft_doc::proto::{
    Action, Device, DeviceColor, Direction, Easing, KeyMods, Overflow, OverlayAnchor, OverlayPosition, PrototypeSettings, ScrollPosition, Transition,
    Trigger, match_layers,
};
use figcraft_doc::{Document, HConstraint, Node, NodeId, NodeKind, VConstraint};
use figcraft_geom::{Affine, Point};
use serde_json::{Value, json};

use crate::FigApp;
use crate::a11y::Tip;
use crate::i18n::{tr, tr_noop};
use crate::icons::{self, Icon};
use crate::theme::{Tokens, regular, semibold};
use crate::widgets;

mod actions;
mod chrome;
mod detail;
mod device;
mod draw;
mod flow_text;
mod input;
mod layout;
mod media;
mod navigate;
mod player;
mod scroll;
mod timeline;
mod transition;

#[cfg(test)]
mod picture_tests;

#[cfg(test)]
use chrome::choose_device;
#[cfg(test)]
pub(crate) use chrome::{COMMENTS_W, side_layout};
pub use chrome::{Pane, PresentTab, PresentWindow, open_window, pane_id, show, show_pane, show_window};
#[cfg(test)]
pub(crate) use chrome::{own_title_bar, pane_captions, pane_title_bar, pane_window};
#[cfg(test)]
use figcraft_doc::proto::name_path;
pub(crate) use flow_text::flow_description_plain;
pub use layout::Place;
#[cfg(test)]
use layout::{FULL, layout};
pub use navigate::flow_frames;
#[cfg(test)]
use navigate::next_delay;
pub use scroll::{apply_scroll, fit_viewport, fling_axis, page_settings, raise_fixed, rubber_band, scroll_range, scroll_range_in, viewport};
pub use transition::{FramePlacement, direction_vec, lerp_transform, overlay_rect, smart_interpolate, transition_frames};

/// A mouse trigger waiting out its delay: interaction `k` of `node`, hit at `rect` while `root`
/// (the screen or the top overlay) showed; due at `due` on the player's clock.
#[derive(Clone, Copy, Debug)]
struct Waiting {
    node: NodeId,
    k: usize,
    rect: Option<Rect>,
    root: NodeId,
    due: f64,
}

/// A key or controller button held down in the player: its name (and the keyboard's key, none for
/// a controller button), the modifiers held as it went down, since when (the player's clock), and
/// the key/gamepad presses with a hold time it has fired.
#[derive(Clone, Debug)]
struct Held {
    name: String,
    key: Option<egui::Key>,
    mods: KeyMods,
    since: f64,
    fired: Vec<(NodeId, usize)>,
    /// The prototype took it as it went down (it has a press or release on it then; a controller
    /// button always): only then do its hold times and release play, and its repeats are the
    /// player's too. One that went down as the editor's stays the editor's until let go of.
    owned: bool,
}

/// A key or controller button going down or up in the player: its name, the keyboard's key and
/// modifiers (none for a controller button), and when (the player's clock).
#[derive(Clone, Debug)]
struct KeyEvent {
    name: String,
    key: Option<(egui::Key, egui::Modifiers)>,
    down: bool,
    at: f64,
    /// The prototype took it from the editor as it arrived (a controller button always is). One
    /// left to the editor then is never played by the prototype later, so a key can't act twice.
    claimed: bool,
}

/// A page in the player's history (what Back returns to, and how).
#[derive(Clone, Debug)]
pub struct Visit {
    pub frame: NodeId,
    pub transition: Transition,
    pub dur: f64,
    pub easing: Easing,
}

/// An open overlay.
#[derive(Clone, Debug)]
pub struct OverlayState {
    pub id: NodeId,
    pub position: OverlayPosition,
    pub close_on_outside: bool,
    pub background: Option<Color>,
    /// The layer that opened it, in page units of the presented frame (so it follows the frame
    /// when the window resizes or the view pans).
    pub anchor: Option<figcraft_geom::Rect>,
    /// Manual position: the overlay's top-left from the anchor's (page units).
    pub offset: Option<[f64; 2]>,
    pub anchor_to: OverlayAnchor,
    opened: f64,
    transition: Transition,
    dur: f64,
    easing: Easing,
}

#[derive(Clone)]
struct FrameTex {
    /// The player's revision, the pixel scale and the frames its animated GIFs show.
    key: (u64, u64, u64),
    tex: egui::TextureHandle,
    /// Page-space rect the texture covers.
    bounds: figcraft_geom::Rect,
    /// The document a whole-frame texture was drawn from: a later revision that draws the frame the
    /// same way keeps the texture ([`same_picture`]). None for a detail.
    doc: Option<Arc<Document>>,
    /// The text layout generation the texture was drawn with (see [`layout_generation`]).
    fonts: u64,
    /// The presenter's texture counter when the texture was last drawn or kept (see [`Presenter::evict_textures`]).
    used: u64,
}

/// A transition in progress from a captured state to the current one.
struct Anim {
    from_doc: Document,
    from_frame: NodeId,
    from_tex: Option<FrameTex>,
    transition: Transition,
    start: f64,
    dur: f64,
    easing: Easing,
    /// Started by a drag: while the pointer stays down the transition follows it (where the drag
    /// began, the unit vector it moves along and the distance that completes it, screen points).
    follow: Option<(Pos2, Vec2, f32)>,
    /// A frame of it has been drawn (a Smart Animate's clock starts once its first frame is ready).
    shown: bool,
    /// A Smart Animate whose frames are rendered whole: too much of the screen changes to redraw
    /// only that (see [`draw::patched_frame`]).
    whole: bool,
}

/// What a wheel or drag scrolls: a frame with overflow (offsets in page units), or the whole view
/// when the prototype is bigger than the window (offsets in screen points).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scroller {
    Frame(NodeId),
    View,
}

/// Scrolling that keeps going after the wheel or the pointer let go, slowing down; past the end of
/// the range (only after a drag, `bounce`) it springs back.
#[derive(Clone, Copy, Debug)]
struct Fling {
    target: Scroller,
    /// Units per second.
    vel: (f64, f64),
    /// How quickly it slows down (1/s).
    decay: f64,
    bounce: bool,
    /// When it last moved (UI clock, seconds).
    at: f64,
}

/// How the full-window presenter sizes the prototype.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PresentScale {
    /// Scaled down to fit the window (never above 100%).
    #[default]
    Fit,
    /// Scaled to the window's width; what's taller pans.
    FitWidth,
    /// Scaled to cover the whole window; what overflows pans.
    Fill,
    /// At 100%.
    Actual,
}

impl PresentScale {
    const ALL: [PresentScale; 4] = [PresentScale::Fit, PresentScale::FitWidth, PresentScale::Fill, PresentScale::Actual];

    /// Its id in commands (`proto.presentOptions {scale}`).
    pub fn id(self) -> &'static str {
        match self {
            PresentScale::Fit => "fit",
            PresentScale::FitWidth => "fitWidth",
            PresentScale::Fill => "fill",
            PresentScale::Actual => "actual",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|x| x.id() == s)
    }

    /// The options the presenter offers, in the order Z cycles them: on a device there's no Fit
    /// width (the device fits, fills the window or shows at 100%).
    pub fn options(device: bool) -> &'static [PresentScale] {
        if device { &[PresentScale::Fit, PresentScale::Fill, PresentScale::Actual] } else { &Self::ALL }
    }

    pub fn label(self, device: bool) -> &'static str {
        match (self, device) {
            (PresentScale::Fit, false) => tr("Fit to window"),
            (PresentScale::FitWidth, _) => tr("Fit width"),
            (PresentScale::Fill, false) => tr("Fill window"),
            (PresentScale::Actual, false) => tr("Actual size (100%)"),
            (PresentScale::Fit, true) => tr("Fit device to window"),
            (PresentScale::Fill, true) => tr("Zoom device to fill window"),
            (PresentScale::Actual, true) => tr("Device at 100%"),
        }
    }

    /// The option after this one (Z), wrapping round.
    pub fn next(self, device: bool) -> Self {
        let opts = Self::options(device);
        let i = opts.iter().position(|x| *x == self);
        opts.get(i.map_or(0, |i| (i + 1) % opts.len())).copied().unwrap_or_default()
    }
}

/// The full-window presenter's options (kept for later presentations; the preview pane always
/// fits, with the device drawn).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PresentView {
    pub scale: PresentScale,
    /// Draw the device's body around its screen.
    pub device_frame: bool,
    /// The comment mode (C, Shift+C): pins on the presented frame, a click there places a comment,
    /// and the comments sidebar lists the threads on the flow's screens.
    pub comments: bool,
    /// A click where nothing reacts flashes the hotspots (the layers with interactions).
    pub hotspot_hints: bool,
    /// A panel beside the prototype shows the Inspect properties of the layer under the pointer.
    pub inspect: bool,
    /// Hide UI: the bar above the prototype and the navigation bar under it are gone, so the
    /// prototype shows alone (Cmd/Ctrl+\, the editor's Show/Hide UI key, brings them back).
    pub hide_ui: bool,
}

impl Default for PresentView {
    fn default() -> Self {
        Self { scale: PresentScale::Fit, device_frame: true, comments: false, hotspot_hints: true, inspect: false, hide_ui: false }
    }
}

/// How long the hotspot hints take to fade out (seconds).
const FLASH_SECS: f64 = 0.5;

/// A frame scrolling from one offset to another.
type ScrollMove = (NodeId, (f64, f64), (f64, f64));

/// "Scroll to" in progress: each moving frame with its offsets from and to.
struct ScrollAnim {
    frames: Vec<ScrollMove>,
    start: f64,
    dur: f64,
    easing: Easing,
}

#[derive(Clone)]
struct Snapshot {
    current: NodeId,
    doc: Document,
    overlays: Vec<OverlayState>,
    history: Vec<Visit>,
    scroll: HashMap<NodeId, (f64, f64)>,
    /// When each instance last changed variant: a temporary change that reverts restores it, so
    /// the variant shown again keeps its After delay deadline.
    swapped: HashMap<NodeId, f64>,
    /// The After delays that had fired: a temporary variant change clears the swapped instance's,
    /// and the revert puts them back so a delay that already ran doesn't run again.
    delays_fired: HashSet<(NodeId, usize)>,
}

/// A "while hovering / while pressing" state that reverts when the pointer leaves / lifts.
struct Temp {
    rect: Rect,
    press: bool,
    snap: Snapshot,
    transition: Transition,
    dur: f64,
    easing: Easing,
}

pub struct Presenter {
    pub current: NodeId,
    pub history: Vec<Visit>,
    pub overlays: Vec<OverlayState>,
    /// Overlays playing their opening transition backwards after being closed (closed at, state).
    closing: Vec<(f64, OverlayState)>,
    /// Scroll offsets of frames with overflow (page units).
    pub scroll: HashMap<NodeId, (f64, f64)>,
    /// Milliseconds the last smart-animate frame took to build and render.
    pub render_ms: f64,
    start: NodeId,
    /// The page that owns this run's settings, even if the editor moves its starting frame.
    settings_page: Option<NodeId>,
    original: Option<Document>,
    /// The player's document as designed, with what the prototype changed (variables set,
    /// variants changed); `doc` is it laid out for the screen.
    design: Option<Document>,
    /// The player's document as presented: `design` with the presented frame resized to `fit`.
    doc: Option<Document>,
    /// The screen a responsive prototype's frame is resized to (None: frames keep their size).
    fit: Option<(f64, f64)>,
    rev: u64,
    display: Option<(u64, Document)>,
    scroll_anim: Option<ScrollAnim>,
    anim: Option<Anim>,
    anim_tex: Option<egui::TextureHandle>,
    /// The last frame of a Smart Animate inside one screen (see [`draw::patched_frame`]).
    anim_patch: Option<draw::Patched>,
    /// The fraction of the device resolution smart-animate frames are rendered at, so a heavy
    /// frame still renders within [`draw::ANIM_FRAME_MS`] and the motion keeps its in-between
    /// frames (see [`draw::next_anim_detail`]). Kept from one transition to the next.
    anim_detail: f64,
    /// Tests: the milliseconds a smart-animate frame takes at a resolution, in place of the
    /// measured time.
    #[cfg(test)]
    anim_cost: Option<fn(f64) -> f64>,
    /// Tests: every image the player uploads to draw, in order: a smart-animate frame (None) or a
    /// screen's texture.
    #[cfg(test)]
    uploaded: Vec<(Option<NodeId>, egui::ColorImage)>,
    temp: Option<Temp>,
    textures: HashMap<NodeId, FrameTex>,
    /// Counts the whole-frame textures drawn or kept, for the least recently used to be let go.
    texture_tick: u64,
    /// The part of the presented frame in view, drawn at device scale over the (capped) whole-frame
    /// texture; `bounds` is the page area it covers.
    detail: Option<(NodeId, FrameTex)>,
    /// The last detail asked of `detail_worker`. Until it arrives the capped texture shows (or the
    /// last detail at that scale still covering the view).
    detail_asked: Option<detail::Asked>,
    detail_worker: Option<detail::DetailWorker>,
    /// The page area in view and the pixel scale it was drawn at last frame: a change is motion,
    /// which the detail waits out.
    last_view: Option<(figcraft_geom::Rect, f64)>,
    /// Where the pointer is this frame on the page of each root shown (the screen and its open
    /// overlays, each placed on its own): what their code shaders read as `pointer`.
    pointers: Vec<(NodeId, Point)>,
    /// Small current-screen preview in the full-window bar, cached until its content changes.
    bar_thumb: Option<(NodeId, usize, egui::TextureHandle)>,
    arrived: f64,
    delays_fired: HashSet<(NodeId, usize)>,
    /// When the screen's Motion timeline started: when it showed, also when a temporary change put
    /// it back.
    timeline_since: f64,
    /// The frame each Motion timeline shown is at (root, frame index): a new one is a new revision.
    timeline_frames: Vec<(NodeId, u64)>,
    /// The revision the timelines last moved to a new frame in: a detail drawn before it shows an
    /// earlier frame of the animation.
    timeline_rev: u64,
    /// `doc` with the Motion timelines shown at their current frame (None: nothing shown animates).
    animated: Option<Document>,
    /// Video layers whose playback an action changed (videos start over when a screen shows).
    media: HashMap<NodeId, media::Media>,
    /// How many times each video trigger (layer, interaction) had come round at the last look.
    media_seen: HashMap<(NodeId, usize), u64>,
    /// When each instance last changed variant (Change to): its After delay timers count from then.
    swapped: HashMap<NodeId, f64>,
    /// Mouse triggers waiting out their delay.
    waiting: Vec<Waiting>,
    hovered: Vec<NodeId>,
    /// A finger drives the pointer (since the last touch, until a mouse moves).
    touch: bool,
    /// The pointer had a position last frame.
    had_pointer: bool,
    press: Option<Pos2>,
    dragged: bool,
    flash_until: f64,
    /// The active screen's hotspots as last laid out (screen rects).
    hot: Vec<(NodeId, Rect)>,
    /// The time of the last frame played.
    clock: f64,
    /// The layer the Inspect panel shows (the last one under the pointer).
    inspected: Option<NodeId>,
    /// The links the last frame's actions opened, whether the viewer's own click, press, drag or
    /// key fired each, and whether it opens in a new tab; the frame-end queues them behind the
    /// notice, but for one the viewer fired while choosing to skip the notice (#1096).
    urls: Vec<(String, bool, bool)>,
    /// A link waiting for the viewer to open it ([`link_notice`]), whether "Don't show this
    /// again" is ticked (`None` when the notice doesn't offer it: the viewer didn't fire the link,
    /// so skipping the notice wouldn't cover it, or they skip it already), and whether it opens in
    /// a new tab.
    link_notice: Option<(String, Option<bool>, bool)>,
    /// The editor's document as last copied (the player copies it again when it changes).
    source: Option<Arc<Document>>,
    /// Scrolling by dragging: what it scrolls and its offset when the drag began.
    drag_scroll: Option<(Scroller, (f64, f64))>,
    /// How the full-window presenter sizes the prototype.
    pub view: PresentView,
    /// How far the view is panned when the prototype is bigger than the window (points; None:
    /// centred across, at the top).
    pan: Option<(f64, f64)>,
    /// How far the view can pan, and the zoom it shows at (from the last layout).
    pan_range: (f64, f64),
    /// Without a device, the part of the presented frame the window shows (page units) when the
    /// frame is bigger: the window is then its screen (from the last layout).
    window: Option<(f64, f64)>,
    zoom: f64,
    /// Scrolling that carries on after the input let go.
    fling: Option<Fling>,
    /// The wheel's last target and its speed (units/s), while it turns.
    wheel: Option<(Scroller, (f64, f64))>,
    /// The frame shown last in each section (navigating to a section returns there).
    sections: HashMap<NodeId, NodeId>,
    /// The frame shown last, where it was placed and what it could draw into (comment pins go there).
    shown: Option<(NodeId, Place, Rect)>,
    /// Last frame painted visibly, including an incoming screen partway through a transition.
    visible_frame: Option<NodeId>,
    /// Controller buttons pressed (true) and let go of (false) since the last frame, in order (as
    /// key trigger names), for the next frame.
    pub pads: Vec<(String, bool)>,
    /// Keys and controller buttons going down and up, in order, that the player hasn't played yet
    /// (one interaction fires a frame: the rest wait for the next).
    key_queue: Vec<KeyEvent>,
    /// The keys and controller buttons held down, for key/gamepad hold times and releases.
    held: Vec<Held>,
    /// The prototype has gamepad triggers: the player polls the controllers.
    uses_pads: bool,
    /// The controller buttons held at the last poll (bit i: standard layout index i).
    pads_held: u32,
    /// Clicks on widgets' clickable parts and values typed into their fields, in the order they
    /// happened, for [`Presenter::click_widgets`].
    widget_events: Vec<WidgetEvent>,
    /// The widget field being typed in (a click on it starts it).
    field_edit: Option<FieldEdit>,
    /// The timers widgets asked for on the player's copy (those that fire while presenting).
    widget_timers: figcraft_engine::widgets::CopyTimers,
}

/// What the player hands a widget's plugin after the frame.
#[derive(Clone, Debug, PartialEq)]
enum WidgetEvent {
    /// A click on a clickable part: the widget and its target.
    Click(NodeId, String),
    /// A value typed into a field: the field's text layer and the value.
    Text(NodeId, String),
    /// Typing starts in a field once what came before it ran: the widget, the field's name and
    /// which of its layers (see [`figcraft_engine::widgets::field_place`]), found again in the
    /// widget as those callbacks redrew it.
    Edit(NodeId, String, usize),
}

/// A widget's editable field typed in in the prototype: a text box over it, with the field's
/// placeholder, length and single line. Ending it sends the value to the widget's plugin on the
/// prototype's own copy, as a click on a widget does.
pub(crate) struct FieldEdit {
    /// The field's text layer.
    layer: NodeId,
    value: String,
    /// The value it had: ending with it unchanged calls nothing, as on the canvas.
    was: String,
    options: figcraft_engine::widgets::FieldOptions,
    /// The box takes the keyboard on its first frame.
    focus: bool,
    /// The box had the keyboard at the end of the last frame (its Escape is then its own).
    had_focus: bool,
}

impl FieldEdit {
    /// Typing into field `layer` of `doc`, as it is now.
    fn new(doc: &Document, layer: NodeId) -> Self {
        let value = figcraft_engine::widgets::field_value(doc, layer).unwrap_or_default();
        FieldEdit { layer, was: value.clone(), value, options: figcraft_engine::widgets::field_limits(doc, layer), focus: true, had_focus: false }
    }

    /// What ending it hands to the widget: the field and its new value, when it changed.
    fn ended(self) -> Option<WidgetEvent> {
        (self.value != self.was).then_some(WidgetEvent::Text(self.layer, self.value))
    }
}

impl Presenter {
    /// End typing in a widget's field: its value, when it changed, goes to the plugin after
    /// what happened before it and before what comes after. Typing still waiting to start (see
    /// [`WidgetEvent::Edit`]) ends unstarted.
    fn end_field_edit(&mut self) {
        self.widget_events.retain(|e| !matches!(e, WidgetEvent::Edit(..)));
        if let Some(ended) = self.field_edit.take().and_then(FieldEdit::ended) {
            self.widget_events.push(ended);
        }
    }
}

impl Presenter {
    /// The frame the presentation started from (Restart goes back there).
    pub fn start(&self) -> NodeId {
        self.start
    }

    pub fn new(start: NodeId) -> Self {
        Self {
            current: start,
            history: Vec::new(),
            overlays: Vec::new(),
            closing: Vec::new(),
            scroll: HashMap::new(),
            render_ms: 0.0,
            start,
            settings_page: None,
            original: None,
            design: None,
            doc: None,
            fit: None,
            rev: 0,
            display: None,
            scroll_anim: None,
            anim: None,
            anim_tex: None,
            anim_patch: None,
            anim_detail: 1.0,
            #[cfg(test)]
            anim_cost: None,
            #[cfg(test)]
            uploaded: Vec::new(),
            temp: None,
            textures: HashMap::new(),
            texture_tick: 0,
            detail: None,
            detail_asked: None,
            detail_worker: None,
            last_view: None,
            pointers: Vec::new(),
            bar_thumb: None,
            arrived: -1.0,
            delays_fired: HashSet::new(),
            timeline_since: -1.0,
            timeline_frames: Vec::new(),
            timeline_rev: 0,
            animated: None,
            media: HashMap::new(),
            media_seen: HashMap::new(),
            swapped: HashMap::new(),
            waiting: Vec::new(),
            hovered: Vec::new(),
            touch: false,
            had_pointer: false,
            press: None,
            dragged: false,
            flash_until: 0.0,
            hot: Vec::new(),
            clock: 0.0,
            inspected: None,
            urls: Vec::new(),
            link_notice: None,
            source: None,
            drag_scroll: None,
            view: PresentView::default(),
            pan: None,
            pan_range: (0.0, 0.0),
            window: None,
            zoom: 1.0,
            fling: None,
            wheel: None,
            sections: HashMap::new(),
            shown: None,
            visible_frame: None,
            pads: Vec::new(),
            key_queue: Vec::new(),
            held: Vec::new(),
            uses_pads: false,
            pads_held: 0,
            widget_events: Vec::new(),
            field_edit: None,
            widget_timers: figcraft_engine::widgets::CopyTimers::default(),
        }
    }

    /// Stop scrolling motion (a fling, the wheel's coast, a drag).
    fn stop_scrolling(&mut self) {
        self.fling = None;
        self.wheel = None;
        self.drag_scroll = None;
    }

    /// Size the prototype another way; the view starts over at its top.
    pub fn set_scale(&mut self, scale: PresentScale) {
        self.view.scale = scale;
        self.pan = None;
        self.stop_scrolling();
    }

    /// A new device changes the viewport and may relayout every frame. Start at its top instead
    /// of carrying scroll offsets or a drag from the old screen into the new one.
    fn reset_for_device(&mut self) {
        self.pan = None;
        self.scroll.clear();
        self.scroll_anim = None;
        self.press = None;
        self.dragged = false;
        self.stop_scrolling();
        self.rev += 1;
    }

    /// Screen rect `r` in page units of the frame shown last.
    fn page_rect(&self, r: Option<Rect>) -> Option<figcraft_geom::Rect> {
        let (r, (_, place, _)) = (r?, self.shown?);
        let (a, b) = (place.page(r.min), place.page(r.max));
        Some(figcraft_geom::Rect::new(a.x, a.y, b.x, b.y))
    }
}

/// If no layer on the screen opened the overlay, the screen places it.
pub fn anchored_overlay_rect(
    pos: OverlayPosition,
    anchor_to: OverlayAnchor,
    base: Rect,
    size: Vec2,
    anchor: Option<Rect>,
    offset: Option<Vec2>,
) -> Rect {
    let on_trigger =
        anchor.and_then(|a| anchor_to.offset(pos, [f64::from(a.width()), f64::from(a.height())], [f64::from(size.x), f64::from(size.y)]));
    match on_trigger {
        Some([x, y]) => overlay_rect(OverlayPosition::Manual, base, size, anchor, Some(vec2(x as f32, y as f32))),
        None => overlay_rect(pos, base, size, anchor, offset),
    }
}

#[cfg(test)]
mod variables_tests;

#[cfg(test)]
mod behaviour_tests;

#[cfg(test)]
mod tail_tests;

#[cfg(test)]
mod delay_tests;
#[cfg(test)]
mod media_tests;

#[cfg(test)]
mod key_hold_tests;

#[cfg(test)]
mod afterdelay_chain_tests;

#[cfg(test)]
mod overlay_anchor_tests;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod flow_picker_tests;

#[cfg(test)]
mod touch_tests;

#[cfg(test)]
mod timeline_tests;

#[cfg(test)]
mod xd_links_tests;
