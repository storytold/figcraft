//! The Motion timeline in the player: the keyframes and clips of the layers on the screen shown
//! (and on its open overlays) play on the player's display copy, from when that screen shows (an
//! overlay's from when it opens), with the evaluation the canvas preview uses. The timeline is the
//! page's: it steps at its fps and holds its last frame at its end, or starts over when it loops.
//! Navigating to another screen leaves the old one's timeline; showing it again starts it over. The
//! file never changes: only the copy that is drawn is animated.

use figcraft_doc::anim::motion::{TimelineSettings, animated_nodes, evaluate_node};
use figcraft_engine::cmd::animation::LaidOutText;
use serde_json::{Value, json};

use super::scroll::clamp_scroll;
use super::{Document, NodeId, Presenter, Scroller};

/// A root shown with animated layers: the root, its animated layers, its page's timeline and the
/// milliseconds since it showed.
struct Playing {
    root: NodeId,
    layers: Vec<NodeId>,
    settings: TimelineSettings,
    elapsed_ms: f64,
}

/// Where a timeline is `elapsed_ms` after it started: the frame it shows (on its fps grid; a
/// timeline that doesn't loop shows its end at its duration and stops counting there), the timeline time of that frame, and the
/// seconds until the next frame (None once a timeline that doesn't loop has ended). A looping
/// timeline's frames count from the start of each time round, so every round shows the same
/// frames from its first, even when the duration isn't a whole number of frames.
pub(super) fn timeline_frame(settings: &TimelineSettings, elapsed_ms: f64) -> (u64, f64, Option<f64>) {
    let settings = settings.sanitized();
    let frame_ms = 1000.0 / f64::from(settings.fps);
    let duration = f64::from(settings.duration_ms);
    let elapsed = if elapsed_ms.is_finite() { elapsed_ms.max(0.0) } else { 0.0 };
    if settings.looping {
        // The frames of one round: those that start before its end.
        let per_round = ((duration / frame_ms - 1e-6).ceil() as u64).max(1);
        let round = (elapsed / duration + 1e-9).floor().min(u64::MAX as f64 / 2.0 / per_round as f64);
        let within = (elapsed - round * duration).max(0.0);
        let index = ((within / frame_ms + 1e-6).floor() as u64).min(per_round - 1);
        let next_at = ((index + 1) as f64 * frame_ms).min(duration);
        return (round as u64 * per_round + index, index as f64 * frame_ms, Some((next_at - within).max(0.0) / 1000.0));
    }
    // A clock landing on a frame boundary (or the end) within rounding shows that frame.
    let at = elapsed / frame_ms + 1e-6;
    let end = duration / frame_ms;
    if at >= end {
        // The end is a frame of its own, shown at the duration even off the fps grid.
        return (end.ceil() as u64, duration, None);
    }
    let index = at.floor() as u64;
    let next_at = ((index + 1) as f64 * frame_ms).min(duration);
    (index, index as f64 * frame_ms, Some((next_at - elapsed).max(0.0) / 1000.0))
}

impl Presenter {
    /// The roots shown (the screen, its open overlays and those closing) with animated layers.
    fn playing(&self, doc: &Document) -> Vec<Playing> {
        let roots = std::iter::once((self.current, self.timeline_since))
            .chain(self.overlays.iter().map(|o| (o.id, o.opened)))
            .chain(self.closing.iter().map(|(_, o)| (o.id, o.opened)));
        // An overlay reopened while it still closes plays from its reopening: the first entry wins.
        let mut seen = std::collections::HashSet::new();
        roots
            .filter(|(root, _)| seen.insert(*root))
            .filter_map(|(root, since)| {
                let layers = animated_nodes(doc, root);
                if layers.is_empty() {
                    return None;
                }
                let settings = doc.page_of(root).and_then(|pg| doc.timelines.get(&pg)).copied().unwrap_or_default();
                Some(Playing { root, layers, settings, elapsed_ms: (self.clock - since).max(0.0) * 1000.0 })
            })
            .collect()
    }

    /// Moves the timelines on to the player's clock: a new frame of any of them is a new revision,
    /// so the animated document, the display copy and the textures drawn from it follow.
    pub(super) fn step_timelines(&mut self) {
        let frames: Vec<(NodeId, u64)> = match self.doc.as_ref() {
            Some(doc) => self.playing(doc).iter().map(|pl| (pl.root, timeline_frame(&pl.settings, pl.elapsed_ms).0)).collect(),
            None => Vec::new(),
        };
        if frames != self.timeline_frames {
            self.timeline_frames = frames;
            self.animated = self.doc.as_ref().and_then(|d| self.animate(d));
            self.rev += 1;
            self.timeline_rev = self.rev;
        }
    }

    /// Keeps scroll offsets inside the ranges of the frames as they show now (a frame the timeline
    /// shrinks, or that comes to fit the window, scrolls back), except one a drag, fling or Scroll
    /// To moves, which may pass its ends until it settles.
    pub(super) fn clamp_settled_scroll(&mut self) {
        let Some(base) = self.base() else { return };
        let live = |f: NodeId| {
            self.drag_scroll.is_some_and(|(t, _)| t == Scroller::Frame(f))
                || self.fling.is_some_and(|fl| fl.target == Scroller::Frame(f))
                || self.scroll_anim.as_ref().is_some_and(|sa| sa.frames.iter().any(|(m, ..)| *m == f))
        };
        let clamped: Vec<(NodeId, (f64, f64))> =
            self.scroll.iter().filter(|(f, _)| !live(**f)).map(|(f, s)| (*f, clamp_scroll(*s, self.range(base, *f)))).collect();
        self.scroll.extend(clamped);
    }

    /// The player's document as it shows now, before scrolling and the screen's clip: with the
    /// Motion timelines at their current frame. Fit, panning and scroll ranges measure this.
    pub(super) fn base(&self) -> Option<&Document> {
        self.animated.as_ref().or(self.doc.as_ref())
    }

    /// Seconds until a timeline shown moves to its next frame (None: none plays on).
    pub(super) fn next_timeline_frame(&self) -> Option<f64> {
        let doc = self.doc.as_ref()?;
        self.playing(doc).iter().filter_map(|pl| timeline_frame(&pl.settings, pl.elapsed_ms).2).reduce(f64::min)
    }

    /// `doc` with the timelines shown evaluated at the player's clock (None when nothing shown is
    /// animated).
    fn animate(&self, doc: &Document) -> Option<Document> {
        let playing = self.playing(doc);
        if playing.is_empty() {
            return None;
        }
        let mut out = doc.clone();
        for pl in &playing {
            let (_, t, _) = timeline_frame(&pl.settings, pl.elapsed_ms);
            for id in &pl.layers {
                if let (Some(base), Some(o)) = (doc.node(*id), out.node_mut(*id)) {
                    evaluate_node(base, t).apply_to_measured(base, o, &LaidOutText);
                }
            }
        }
        Some(out)
    }

    /// The timelines shown, for `ui.inspect`: each root playing and its timeline time (ms).
    pub(super) fn timelines_json(&self) -> Value {
        let Some(doc) = self.doc.as_ref() else { return json!([]) };
        let shown: Vec<Value> = self
            .playing(doc)
            .iter()
            .map(|pl| json!({"root": pl.root, "timeMs": timeline_frame(&pl.settings, pl.elapsed_ms).1, "loop": pl.settings.looping}))
            .collect();
        json!(shown)
    }
}
