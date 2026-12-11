//! Motion (Beta) mode: the animation timeline under the canvas.
//!
//! State shared by the timeline and its future inspector lives in [`MotionUi`]; the timeline itself
//! is [`timeline`]. The keyframe model is `figcraft_doc::anim::motion`.

pub mod clip_popover;
pub mod easing;
#[cfg(test)]
mod fps_tests;
pub mod inspector;
pub mod sound;
mod style_menu;
pub mod timeline;

use figcraft_doc::NodeId;
use figcraft_doc::anim::motion::AnimProperty;
use std::collections::{BTreeSet, VecDeque};

use crate::FigApp;

/// A square Motion button: the hover wash while the pointer is on it (or while it is on), then one
/// of the editor's own icons — FigCraft draws them in code, so a control never falls back to a
/// placeholder square. Returns the click response.
pub(crate) fn icon_button(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    icon: crate::icons::Icon,
    key: impl std::hash::Hash + std::fmt::Debug,
    tip: &str,
    on: bool,
    t: &crate::theme::Tokens,
) -> egui::Response {
    let resp = ui.interact(rect, ui.scope_id().with(key), egui::Sense::click()).on_hover_text(tip);
    crate::a11y::button(&resp, tip);
    if on || resp.hovered() {
        ui.painter().rect_filled(rect, egui::CornerRadius::same(5), t.hover);
    }
    let color = if on { t.accent_text } else { t.icon_secondary };
    crate::icons::paint(ui.painter(), egui::Rect::from_center_size(rect.center(), egui::vec2(15.0, 15.0)), icon, color);
    resp
}

/// Each frame, before the timeline may draw: it says where it is each frame it draws (for sound
/// files dropped on it, and for [`end_frame`]).
pub fn begin_frame(app: &mut FigApp) {
    app.ui.motion.area = None;
}

/// Each frame, after everything drew. A timeline that didn't draw this frame (hidden interface,
/// narrow window, home, presenting) is no longer previewing, so its sound stops at once, and the
/// decoded files of documents that closed are let go.
pub fn end_frame(app: &mut FigApp) {
    if app.ui.motion.area.is_some() {
        return;
    }
    timeline::end_lost_audio_drag(app);
    app.ui.motion.sound.stop();
    app.ui.motion.sound.keep_files_of(app.session.docs.iter().map(|d| &*d.doc));
}

/// Opens or closes Motion mode, widening the right panel to the inspector while it is open.
///
/// Opening also puts the editor in the state Motion edits in: the right panel goes back to Design
/// and a pen or pencil becomes the move tool. The canvas reads the Prototype tab for its
/// connection handles, which would otherwise claim the clicks the Motion inspector edits with, and
/// a path is only drawn in Design (#307). The mode switcher and the control channel both come
/// through here, so `ui.set {motion: true}` lands in the same state as clicking Animation.
pub fn set_open(app: &mut FigApp, open: bool) {
    if open == app.ui.motion_open {
        return;
    }
    // A closed timeline never runs, so it cannot forget the last playback's frames or stop its
    // sound and decoded files itself.
    app.ui.motion.fps.reset();
    app.ui.motion.sound.release();
    app.ui.motion.area = None;
    if open {
        app.ui.motion_right_width = Some(app.ui.right_width);
        app.ui.right_width = inspector::WIDTH;
        app.ui.motion.playing = false;
        app.ui.right_tab = crate::RightTab::Design;
        if matches!(app.session.tool.tool, figcraft_engine::ToolId::Pen | figcraft_engine::ToolId::Pencil) {
            app.run("tool.set", serde_json::json!({"tool": "move"}));
        }
    } else if let Some(w) = app.ui.motion_right_width.take() {
        app.ui.right_width = w;
    }
    app.ui.motion_open = open;
}

/// A keyframe the timeline has selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectedKey {
    pub node: NodeId,
    pub property: AnimProperty,
    pub time_ms: u32,
}

/// A property track the timeline has picked. The layer row then stops being the selection block,
/// and only this row keeps a background (the layer-panel behaviour: picking a child drops the
/// parent's block).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectedTrack {
    pub node: NodeId,
    pub property: AnimProperty,
}

/// One selectable item in the Motion timeline. The whole timeline selection is a set of these, so a
/// parent (layer) can carry all its children at once, re-clicking any item toggles just it off, and
/// Shift extends the selection instead of replacing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SelItem {
    /// A layer row — selecting it pulls in every track and clip underneath it.
    Layer(NodeId),
    /// A property (animation track) row.
    Track(NodeId, AnimProperty),
    /// A single keyframe diamond.
    Key(NodeId, AnimProperty, u32),
    /// A segment between two keyframes, identified by its start keyframe's time.
    Segment(NodeId, AnimProperty, u32),
    /// A clip bar.
    Clip(NodeId, u32),
    /// An audio track of a page (the page, the track's id).
    Audio(NodeId, u32),
}

impl SelItem {
    /// The layer this item belongs to.
    pub fn node(self) -> NodeId {
        match self {
            SelItem::Layer(n)
            | SelItem::Track(n, _)
            | SelItem::Key(n, _, _)
            | SelItem::Segment(n, _, _)
            | SelItem::Clip(n, _)
            | SelItem::Audio(n, _) => n,
        }
    }
}

/// Which part of a clip bar a drag grabbed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipEdge {
    /// The middle: slide the whole clip (delay only, length unchanged).
    Move,
    /// The left end: move the start, keep the end.
    TrimStart,
    /// The right end: move the end, keep the start.
    TrimEnd,
}

/// A clip drag in progress: the clip as it was when the drag began, and the end grabbed. The clip
/// is recomputed from `orig` plus the pointer's total delta, so frames never accumulate drift.
#[derive(Clone, Debug)]
pub struct ClipDrag {
    pub node: NodeId,
    pub id: u32,
    pub edge: ClipEdge,
    /// Pointer x when the drag began.
    pub origin_x: f32,
    pub orig: figcraft_doc::anim::motion::Clip,
}

/// A layer-summary drag: the layer's whole motion as it was when the drag began, its span, and the
/// end grabbed. `Move` slides everything; the ends time-stretch the clips and keys about the other.
#[derive(Clone, Debug)]
pub struct LayerDrag {
    pub node: NodeId,
    pub edge: ClipEdge,
    pub origin_x: f32,
    pub lo: u32,
    pub hi: u32,
    pub orig: figcraft_doc::anim::motion::NodeMotion,
}

/// An audio track drag: the track as it was when the drag began, and the end grabbed (`Move`
/// slides it, the ends trim it).
#[derive(Clone, Debug)]
pub struct AudioDrag {
    pub page: NodeId,
    pub edge: ClipEdge,
    pub origin_x: f32,
    /// The timeline's length when the drag began, which it is drawn at until the drag ends: a
    /// track dragged past the end lengthens the timeline, and the scale must not change under the
    /// pointer.
    pub duration_ms: u32,
    pub orig: figcraft_doc::anim::motion::AudioTrack,
}

/// What an evaluated preview was built from. The canvas preview is rebuilt only when one of these
/// changes, so the same frame keeps handing the canvas the same document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preview {
    /// The open document's uid. `revision` counts per document, so two files can hold the same
    /// number; without the uid a preview built for one file would be handed to another after a
    /// tab switch.
    pub uid: u64,
    /// The document's revision, which every edit bumps.
    pub revision: u64,
    pub page: NodeId,
    /// The playhead, as raw bits (a float has no `Eq`).
    pub playhead: u64,
}

/// Timeline state kept between frames.
#[derive(Default)]
pub struct MotionUi {
    /// Height of the docked timeline, dragged by its top edge (`timeline::HEIGHT` until then).
    pub timeline_h: f32,
    /// The playhead, in milliseconds (may sit between keyframes).
    pub playhead_ms: f64,
    pub playing: bool,
    /// The full timeline selection: every selectable item currently picked. A parent (layer) carries
    /// all its children, Shift adds to it, and re-clicking any member toggles just it off.
    pub selection: BTreeSet<SelItem>,
    pub selected: Option<SelectedKey>,
    /// The property row picked in the timeline, if one is.
    pub selected_track: Option<SelectedTrack>,
    /// Layers whose property and clip rows are folded away.
    pub folded: BTreeSet<NodeId>,
    /// Vertical scroll of the timeline rows.
    pub scroll_y: f32,
    /// The playhead is being dragged in the ruler (the canvas must keep previewing).
    pub scrubbing: bool,
    /// Live duration while its edge is dragged (committed on release).
    pub drag_duration: Option<u32>,
    /// Horizontal scroll of the track (px). Only the duration drag past the right edge moves it:
    /// the further out the pointer is, the faster it scrolls, so the axis keeps extending.
    pub scroll_x: f32,
    /// The clip row clicked in the timeline, shown in the inspector.
    pub selected_clip: Option<(NodeId, u32)>,
    /// The clip whose floating settings window is open, and the row it came from (the window
    /// opens against it, and a press on it toggles instead of closing). The settings are a
    /// popover over the canvas, not a section of the right panel.
    pub clip_popover: Option<(NodeId, u32)>,
    /// The window itself, kept between frames: its height is only known after a layout, and the
    /// popover places itself on the frame after that.
    pub clip_pop: Option<crate::popover::Popover>,
    pub clip_anchor: Option<egui::Rect>,
    /// The window opened this frame: the press that opened it must not close it again.
    pub clip_just_opened: bool,
    /// The clip drag in progress (recomputed from `orig` each frame).
    pub clip_drag: Option<ClipDrag>,
    /// The layer-summary drag in progress (recomputed from `orig` each frame).
    pub layer_drag: Option<LayerDrag>,
    /// The audio track drag in progress (recomputed from `orig` each frame).
    pub audio_drag: Option<AudioDrag>,
    /// The page's audio tracks as they sound with the preview.
    pub sound: sound::Sound,
    /// Where the timeline was drawn last frame: sound files dropped there become audio tracks.
    pub area: Option<egui::Rect>,
    /// The inspector shows the easing panel for the selected segment.
    pub easing_target: bool,
    /// A drag's interaction could not open (a read-only document, or a preview): its frames skip
    /// their edit instead of failing one command per frame.
    pub edit_blocked: bool,
    /// The page evaluated at the playhead and what it was built from.
    pub preview: Option<(Preview, std::sync::Arc<figcraft_doc::Document>)>,
    /// Whether the page's code shaders read `time` and `pointer`, and what that was found for
    /// (its playhead left at 0): see [`crate::FigApp::motion_live`].
    pub live_reads: Option<(Preview, (bool, bool))>,
    /// The frames playback has drawn, for the timeline's frame-rate readout.
    pub fps: FpsMeter,
}

/// The frame rate playback actually draws at: the times (on the app's frame clock, seconds) at
/// which a new canvas image went on screen, over the last [`FpsMeter::WINDOW`]. An image is told
/// apart by the render request it answers, so UI passes that show the same image (a slow render, or
/// a pass egui reruns) count once. It only watches the frames playback asks for, so it never asks
/// for one itself.
#[derive(Default)]
pub struct FpsMeter {
    frames: VecDeque<f64>,
    /// The render request of the image last seen.
    seen: Option<u64>,
    /// When the canvas was last looked at, new image or not: a stall reads from here.
    now: f64,
}

impl FpsMeter {
    /// How far back the rate is averaged (seconds): long enough to read steadily, short enough to
    /// follow a slowdown within a second.
    pub const WINDOW: f64 = 1.0;

    /// Notes that the canvas shows the image of render request `seq` at `now`. Another request
    /// than last time is a new frame; the first one seen (the image playback started from) is
    /// not. A clock that went back starts the count again.
    pub fn tick(&mut self, seq: u64, now: f64) {
        if !now.is_finite() {
            return;
        }
        self.now = now;
        let Some(last) = self.seen.replace(seq) else { return };
        if last == seq {
            return;
        }
        if self.frames.back().is_some_and(|&t| now < t) {
            self.frames.clear();
        }
        self.frames.push_back(now);
        // The last two frames stay however far apart they are, so a slow rate still reads.
        while self.frames.len() > 2 && self.frames.front().is_some_and(|&t| now - t > Self::WINDOW) {
            self.frames.pop_front();
        }
    }

    /// Frames per second over the window, once two new images have been shown. While no new image
    /// comes, the rate falls: it is never more than one frame over the time since the last one.
    pub fn fps(&self) -> Option<f64> {
        let (first, last) = (*self.frames.front()?, *self.frames.back()?);
        let span = last - first;
        let rate = (span > 0.0).then(|| (self.frames.len() - 1) as f64 / span)?;
        let since = self.now - last;
        Some(if since > 0.0 { rate.min(1.0 / since) } else { rate })
    }

    /// Forgets every frame: playback stopped, or Motion opened or closed.
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}
