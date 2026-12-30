//! Videos in the player: video actions (play, pause, mute, skip) move a layer's playhead on the
//! player's copy, and video triggers (after video ends, video reaches a time) fire as its video
//! comes round. Videos play from when their screen shows, or their overlay opens; the player's
//! clock for them is [`Presenter::media_clock`]. No sound is played: mute is state only.

use figcraft_color::{ImagePaint, PaintKind, Playhead};
use figcraft_doc::proto::{MAX_VIDEO_SECS, VideoOp};

use super::{Document, NodeId, OverlayState, Presenter, Trigger, Value, json};

/// A video layer's playback after an action changed it. `playhead` is `None` until an action
/// moves, plays or pauses the video, and `muted` until one mutes or unmutes it: until then each
/// video fill keeps its own options for that.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Media {
    pub(super) playhead: Option<Playhead>,
    pub(super) muted: Option<bool>,
}

/// Layer `id`'s first video fill, with its length and the seconds a frame shows.
fn video(doc: &Document, id: NodeId) -> Option<(&ImagePaint, f64, f64)> {
    videos(doc, id).next().map(|(_, img, total, frame)| (img, total, frame))
}

/// Layer `id`'s video fills, each with its place among the fills, its length and the seconds a
/// frame shows.
fn videos(doc: &Document, id: NodeId) -> impl Iterator<Item = (usize, &ImagePaint, f64, f64)> {
    doc.node(id).into_iter().flat_map(|n| n.fills.iter().enumerate()).filter_map(|(k, p)| match &p.kind {
        PaintKind::Image(img) => {
            figcraft_render::images::video_timing(&img.image, doc.images.get(&img.image)).map(|(total, frame)| (k, img, total, frame))
        }
        _ => None,
    })
}

/// A seconds value from a file: finite and within a day.
fn secs(v: f64) -> f64 {
    if v.is_finite() { v.clamp(0.0, MAX_VIDEO_SECS) } else { 0.0 }
}

impl Presenter {
    /// Seconds since layer `id` showed: since its overlay opened (the topmost overlay holding it;
    /// one animating out keeps its clock), else since the screen did. Videos and animated GIFs play
    /// on this clock. (egui wakes a display frame a little before the time asked for: count a frame
    /// due within a few milliseconds as due.)
    pub(super) fn media_clock(&self, doc: &Document, id: NodeId, now: f64) -> f64 {
        let holds = |o: &&OverlayState| doc.is_ancestor(o.id, id);
        let since = self
            .overlays
            .iter()
            .rev()
            .find(holds)
            .or_else(|| self.closing.iter().rev().map(|(_, o)| o).find(holds))
            .map_or(self.arrived, |o| o.opened);
        (now - since).max(0.0) + 0.005
    }

    /// The roots shown: the screen and its open overlays.
    pub(super) fn media_roots(&self) -> Vec<NodeId> {
        std::iter::once(self.current).chain(self.overlays.iter().map(|o| o.id)).collect()
    }

    /// An overlay `root` opens (or opens again): its videos start over on its clock.
    pub(super) fn reset_media_in(&mut self, doc: &Document, root: NodeId) {
        self.media.retain(|id, _| !doc.is_ancestor(root, *id));
        self.media_seen.retain(|(id, _), _| !doc.is_ancestor(root, *id));
    }

    /// The edited document replaced the player's: playback the actions set no longer applies
    /// (the edit's options do), and the video triggers count on from where their videos are now
    /// (none fires again for an edit).
    pub(super) fn reset_media(&mut self, now: f64) {
        self.media.clear();
        self.media_seen.clear();
        let Some(doc) = self.doc.as_ref() else { return };
        let mut seen = Vec::new();
        for root in self.media_roots() {
            for id in doc.subtree(root) {
                let Some(n) = doc.node(id) else { continue };
                seen.extend((0..n.interactions.len()).filter_map(|k| Some(((id, k), self.media_count(doc, id, k, now)?))));
            }
        }
        self.media_seen.extend(seen);
    }

    /// Video fill `img` of layer `id`: its playhead and whether it is muted, as an action left the
    /// layer, else as the fill's own options start it.
    fn media_of(&self, img: &ImagePaint, id: NodeId) -> (Playhead, bool) {
        let m = self.media.get(&id);
        let playhead = m.and_then(|m| m.playhead).unwrap_or(Playhead { offset: 0.0, playing: img.video.autoplay });
        (playhead, m.and_then(|m| m.muted).unwrap_or(img.video.muted))
    }

    /// Run video action `op` on layer `dest`'s video (`n`: the seconds a skip takes). False when
    /// it has no video.
    pub(super) fn video_action(&mut self, doc: &Document, dest: NodeId, op: VideoOp, n: f64, now: f64) -> bool {
        let Some((img, total, _)) = video(doc, dest) else { return false };
        let t = self.media_clock(doc, dest, now);
        let (playhead, muted) = self.media_of(img, dest);
        let mut m = self.media.get(&dest).copied().unwrap_or_default();
        // It ran to its end and stopped there (it doesn't loop).
        let ended = !img.video.looping && playhead.time(t) >= total;
        let mut shown = img.clone();
        shown.video.playhead = Some(playhead);
        let Some((at, playing)) = figcraft_render::images::video_at(&shown, doc.images.get(&img.image), t) else { return false };
        let at = at.rem_euclid(total);
        let n = secs(n);
        let seek = |to: f64| to.clamp(0.0, total);
        let (pos, play) = match op {
            VideoOp::PlayPause => (at, !playing),
            VideoOp::Play => (at, true),
            // An ended video stays ended (Play starts it over), not held just before its end.
            VideoOp::Pause => (if ended { total } else { at }, false),
            VideoOp::SkipForward => (seek(at + n), playing),
            VideoOp::SkipBackward => (seek(at - n), playing),
            VideoOp::SkipTo => (seek(n), playing),
            VideoOp::MuteUnmute | VideoOp::Mute | VideoOp::Unmute => {
                m.muted = Some(match op {
                    VideoOp::Mute => true,
                    VideoOp::Unmute => false,
                    _ => !muted,
                });
                self.media.insert(dest, m);
                return true;
            }
        };
        // Played again, a video that stopped at its end starts over; a skip goes where it says.
        let pos = if play && ended && matches!(op, VideoOp::Play | VideoOp::PlayPause) { 0.0 } else { pos };
        m.playhead = Some(Playhead { offset: if play { pos - t } else { pos }, playing: play });
        self.media.insert(dest, m);
        // Where the action took it counts as seen: a skip past a trigger's time doesn't fire it.
        if let Some(n) = doc.node(dest) {
            for k in 0..n.interactions.len() {
                if let Some(c) = self.media_count(doc, dest, k, now) {
                    self.media_seen.insert((dest, k), c);
                }
            }
        }
        self.rev += 1;
        true
    }

    /// How many times interaction `k` of `id`, a video trigger, has come round at `now`: its
    /// video ended, or reached its time (once at most when it doesn't loop). `None` for other
    /// triggers and layers without a video.
    fn media_count(&self, doc: &Document, id: NodeId, k: usize, now: f64) -> Option<u64> {
        let mark = match doc.node(id)?.interactions.get(k)?.trigger {
            Trigger::AfterVideoEnds => None,
            Trigger::VideoTime { secs: s } => Some(secs(s)),
            _ => return None,
        };
        let (img, total, _) = video(doc, id)?;
        let mark = mark.unwrap_or(total);
        let raw = self.media_of(img, id).0.time(self.media_clock(doc, id, now)).max(0.0);
        Some(match () {
            _ if raw < mark => 0,
            _ if !img.video.looping => 1,
            _ => ((raw - mark) / total).floor().min(1e9) as u64 + 1,
        })
    }

    /// Fire the video triggers in `root`'s subtree that came round since the last look. True when
    /// one changed what shows.
    pub(super) fn fire_media(&mut self, doc: &Document, root: NodeId, now: f64) -> bool {
        let mut due = Vec::new();
        for id in doc.subtree(root) {
            let Some(n) = doc.node(id) else { continue };
            for k in 0..n.interactions.len() {
                let Some(c) = self.media_count(doc, id, k, now) else { continue };
                // A count that went back (a skip) is where it counts from now.
                if c > self.media_seen.insert((id, k), c).unwrap_or(0) {
                    due.push((id, k));
                }
            }
        }
        let mut did = false;
        for (id, k) in due {
            did |= self.fire(id, k, None, now);
        }
        did
    }

    /// The playheads the actions set, onto the display copy's video fills (a layer only muted
    /// keeps each fill playing by its own options).
    pub(super) fn apply_media(&self, d: &mut Document) {
        for (id, playhead) in self.media.iter().filter_map(|(id, m)| Some((id, m.playhead?))) {
            let Ok(n) = d.get_mut(*id) else { continue };
            for p in &mut n.fills {
                if let PaintKind::Image(img) = &mut p.kind {
                    img.video.playhead = Some(playhead);
                }
            }
        }
    }
}

impl Presenter {
    /// The video fills on the screen shown and its open overlays, for `ui.inspect`: the layer and
    /// the fill's place among its fills, where it is, whether it plays and whether it is muted
    /// (state only: no sound is played). Each fill plays by its own options until an action on
    /// its layer sets the layer's playback.
    pub(super) fn media_json(&self) -> Value {
        let Some(doc) = self.doc.as_ref() else { return Value::Null };
        let videos: Vec<Value> = self
            .media_roots()
            .into_iter()
            .flat_map(|root| doc.subtree(root))
            .flat_map(|id| {
                let t = self.media_clock(doc, id, self.clock);
                videos(doc, id).filter_map(move |(k, img, ..)| {
                    let (playhead, muted) = self.media_of(img, id);
                    let mut shown = img.clone();
                    shown.video.playhead = Some(playhead);
                    let (at, playing) = figcraft_render::images::video_at(&shown, doc.images.get(&img.image), t)?;
                    Some(json!({"id": id, "fill": k, "time": at, "playing": playing, "muted": muted, "sound": false}))
                })
            })
            .collect();
        json!(videos)
    }
}
