//! Videos in the player: video actions (play, pause, mute, skip) move a layer's playhead on the
//! player's copy, and video triggers (after video ends, video reaches a time) fire as its video
//! comes round. Videos play from when their screen shows; the player's clock for them is
//! [`Presenter::media_clock`]. No sound is played: mute is state only.

use figcraft_color::{ImagePaint, PaintKind, Playhead};
use figcraft_doc::proto::{MAX_VIDEO_SECS, VideoOp};

use super::{Document, NodeId, Presenter, Trigger, Value, json};

/// A video layer's playback after an action changed it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Media {
    pub(super) playhead: Playhead,
    pub(super) muted: bool,
}

/// Layer `id`'s first video fill, with its length and the seconds a frame shows.
fn video(doc: &Document, id: NodeId) -> Option<(&ImagePaint, f64, f64)> {
    doc.node(id)?.fills.iter().find_map(|p| match &p.kind {
        PaintKind::Image(img) => {
            figcraft_render::images::video_timing(&img.image, doc.images.get(&img.image)).map(|(total, frame)| (img, total, frame))
        }
        _ => None,
    })
}

/// A seconds value from a file: finite and within a day.
fn secs(v: f64) -> f64 {
    if v.is_finite() { v.clamp(0.0, MAX_VIDEO_SECS) } else { 0.0 }
}

impl Presenter {
    /// Seconds since the screen showed: videos and animated GIFs play on this clock. (egui wakes a
    /// display frame a little before the time asked for: count a frame due within a few
    /// milliseconds as due.)
    pub(super) fn media_clock(&self, now: f64) -> f64 {
        (now - self.arrived).max(0.0) + 0.005
    }

    /// Layer `id`'s playback: as an action left it, else as its first video fill starts.
    fn media_of(&self, img: &ImagePaint, id: NodeId) -> Media {
        self.media.get(&id).copied().unwrap_or(Media { playhead: Playhead { offset: 0.0, playing: img.video.autoplay }, muted: img.video.muted })
    }

    /// Run video action `op` on layer `dest`'s video (`n`: the seconds a skip takes). False when
    /// it has no video.
    pub(super) fn video_action(&mut self, doc: &Document, dest: NodeId, op: VideoOp, n: f64, now: f64) -> bool {
        let Some((img, total, frame)) = video(doc, dest) else { return false };
        let t = self.media_clock(now);
        let mut m = self.media_of(img, dest);
        let mut shown = img.clone();
        shown.video.playhead = Some(m.playhead);
        let Some((at, playing)) = figcraft_render::images::video_at(&shown, doc.images.get(&img.image), t) else { return false };
        let at = at.rem_euclid(total);
        let n = secs(n);
        let seek = |to: f64| to.clamp(0.0, total);
        let (pos, play) = match op {
            VideoOp::PlayPause => (at, !playing),
            VideoOp::Play => (at, true),
            VideoOp::Pause => (at, false),
            VideoOp::SkipForward => (seek(at + n), playing),
            VideoOp::SkipBackward => (seek(at - n), playing),
            VideoOp::SkipTo => (seek(n), playing),
            VideoOp::MuteUnmute | VideoOp::Mute | VideoOp::Unmute => {
                m.muted = match op {
                    VideoOp::Mute => true,
                    VideoOp::Unmute => false,
                    _ => !m.muted,
                };
                self.media.insert(dest, m);
                return true;
            }
        };
        // Played again, a video that stopped at its end starts over.
        let pos = if play && !img.video.looping && pos >= total - frame { 0.0 } else { pos };
        m.playhead = Playhead { offset: if play { pos - t } else { pos }, playing: play };
        self.media.insert(dest, m);
        // Where the action took it counts as seen: a skip past a trigger's time doesn't fire it.
        if let Some(n) = doc.node(dest) {
            for k in 0..n.interactions.len() {
                if let Some(c) = self.media_count(doc, dest, k, t) {
                    self.media_seen.insert((dest, k), c);
                }
            }
        }
        self.rev += 1;
        true
    }

    /// How many times interaction `k` of `id`, a video trigger, has come round at clock `t`: its
    /// video ended, or reached its time (once at most when it doesn't loop). `None` for other
    /// triggers and layers without a video.
    fn media_count(&self, doc: &Document, id: NodeId, k: usize, t: f64) -> Option<u64> {
        let mark = match doc.node(id)?.interactions.get(k)?.trigger {
            Trigger::AfterVideoEnds => None,
            Trigger::VideoTime { secs: s } => Some(secs(s)),
            _ => return None,
        };
        let (img, total, _) = video(doc, id)?;
        let mark = mark.unwrap_or(total);
        let raw = self.media_of(img, id).playhead.time(t).max(0.0);
        Some(match () {
            _ if raw < mark => 0,
            _ if !img.video.looping => 1,
            _ => ((raw - mark) / total).floor().min(1e9) as u64 + 1,
        })
    }

    /// Fire the video triggers in `root`'s subtree that came round since the last look. True when
    /// one changed what shows.
    pub(super) fn fire_media(&mut self, doc: &Document, root: NodeId, now: f64) -> bool {
        let t = self.media_clock(now);
        let mut due = Vec::new();
        for id in doc.subtree(root) {
            let Some(n) = doc.node(id) else { continue };
            for k in 0..n.interactions.len() {
                let Some(c) = self.media_count(doc, id, k, t) else { continue };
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

    /// The playheads the actions set, onto the display copy's video fills.
    pub(super) fn apply_media(&self, d: &mut Document) {
        for (id, m) in &self.media {
            let Ok(n) = d.get_mut(*id) else { continue };
            for p in &mut n.fills {
                if let PaintKind::Image(img) = &mut p.kind {
                    img.video.playhead = Some(m.playhead);
                }
            }
        }
    }
}

impl Presenter {
    /// The videos on the screen shown, for `ui.inspect`: where each is, whether it plays and whether
    /// it is muted (state only: no sound is played).
    pub(super) fn media_json(&self) -> Value {
        let Some(doc) = self.doc.as_ref() else { return Value::Null };
        let t = self.media_clock(self.clock);
        let videos: Vec<Value> = doc
            .subtree(self.current)
            .into_iter()
            .filter_map(|id| {
                let (img, ..) = video(doc, id)?;
                let m = self.media_of(img, id);
                let mut shown = img.clone();
                shown.video.playhead = Some(m.playhead);
                let (at, playing) = figcraft_render::images::video_at(&shown, doc.images.get(&img.image), t)?;
                Some(json!({"id": id, "time": at, "playing": playing, "muted": m.muted, "sound": false}))
            })
            .collect();
        json!(videos)
    }
}
