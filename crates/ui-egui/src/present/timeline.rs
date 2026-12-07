//! The Motion timeline in the player: the keyframes and clips of the layers on the screen shown
//! (and on its open overlays) play on the player's display copy, from when that screen shows (an
//! overlay's from when it opens), with the evaluation the canvas preview uses. The timeline is the
//! page's: it steps at its fps and holds its last frame at its end, or starts over when it loops.
//! Navigating to another screen leaves the old one's timeline; showing it again starts it over. The
//! file never changes: only the copy that is drawn is animated.

use figcraft_doc::anim::motion::{TimelineSettings, animated_nodes, evaluate_node};
use serde_json::{Value, json};

use super::{Document, NodeId, Presenter};

/// A root shown with animated layers: the root, its animated layers, its page's timeline and the
/// milliseconds since it showed.
struct Playing {
    root: NodeId,
    layers: Vec<NodeId>,
    settings: TimelineSettings,
    elapsed_ms: f64,
}

/// Where a timeline is `elapsed_ms` after it started: the frame it shows (on its fps grid; a
/// timeline that doesn't loop stops counting at its end), the timeline time of that frame, and the
/// seconds until the next frame (None once a timeline that doesn't loop has ended).
pub(super) fn timeline_frame(settings: &TimelineSettings, elapsed_ms: f64) -> (u64, f64, Option<f64>) {
    let settings = settings.sanitized();
    let frame_ms = 1000.0 / f64::from(settings.fps);
    let duration = f64::from(settings.duration_ms);
    let elapsed = if elapsed_ms.is_finite() { elapsed_ms.max(0.0) } else { 0.0 };
    // A clock landing on a frame boundary within rounding shows that frame.
    let mut index = (elapsed / frame_ms + 1e-6).floor().min(u64::MAX as f64 / 2.0) as u64;
    let last = (duration / frame_ms).ceil() as u64;
    if !settings.looping && index >= last {
        index = last;
        return (index, duration, None);
    }
    let raw = index as f64 * frame_ms;
    let t = if settings.looping { raw.rem_euclid(duration) } else { raw.min(duration) };
    let next = ((index + 1) as f64 * frame_ms - elapsed).max(0.0) / 1000.0;
    (index, t, Some(next))
}

impl Presenter {
    /// The roots shown (the screen, its open overlays and those closing) with animated layers.
    fn playing(&self, doc: &Document) -> Vec<Playing> {
        let roots = std::iter::once((self.current, self.arrived))
            .chain(self.overlays.iter().map(|o| (o.id, o.opened)))
            .chain(self.closing.iter().map(|(_, o)| (o.id, o.opened)));
        roots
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
    /// so the display copy and the textures drawn from it follow.
    pub(super) fn step_timelines(&mut self) {
        let frames: Vec<(NodeId, u64)> = match self.doc.as_ref() {
            Some(doc) => self.playing(doc).iter().map(|pl| (pl.root, timeline_frame(&pl.settings, pl.elapsed_ms).0)).collect(),
            None => Vec::new(),
        };
        if frames != self.timeline_frames {
            self.timeline_frames = frames;
            self.rev += 1;
        }
    }

    /// Seconds until a timeline shown moves to its next frame (None: none plays on).
    pub(super) fn next_timeline_frame(&self) -> Option<f64> {
        let doc = self.doc.as_ref()?;
        self.playing(doc).iter().filter_map(|pl| timeline_frame(&pl.settings, pl.elapsed_ms).2).reduce(f64::min)
    }

    /// `doc` with the timelines shown evaluated at the player's clock (None when nothing shown is
    /// animated).
    pub(super) fn animate(&self, doc: &Document) -> Option<Document> {
        let playing = self.playing(doc);
        if playing.is_empty() {
            return None;
        }
        let mut out = doc.clone();
        for pl in &playing {
            let (_, t, _) = timeline_frame(&pl.settings, pl.elapsed_ms);
            for id in &pl.layers {
                if let (Some(base), Some(o)) = (doc.node(*id), out.node_mut(*id)) {
                    evaluate_node(base, t).apply_to(base, o);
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
