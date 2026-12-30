//! Audio tracks: sound files placed on a page's timeline.
//!
//! The file itself is kept as it was given, by its content hash, in the document's media store
//! (`Document::images`, where video fills keep theirs too). A track says which part of the file
//! plays ([`AudioTrack::trim_in_ms`] to [`AudioTrack::trim_out_ms`]), where on the timeline that
//! part starts ([`AudioTrack::start_ms`]) and how loud it plays. Tracks belong to the page: they
//! sit in its [`NodeKind::Page`], so a layer carries nothing for them.

use serde::{Deserialize, Serialize};

use crate::{Node, NodeKind, Shared};

/// How a page keeps its tracks: one pointer, so pages without audio keep [`NodeKind`] compact.
pub type PageAudio = Shared<Vec<AudioTrack>>;

/// A page's audio tracks (none for any other node).
pub fn audio_of(node: &Node) -> &[AudioTrack] {
    match &node.kind {
        NodeKind::Page { audio, .. } => audio,
        _ => &[],
    }
}

/// A page's audio tracks to edit (`None` for any other node).
pub fn audio_of_mut(node: &mut Node) -> Option<&mut Vec<AudioTrack>> {
    match &mut node.kind {
        NodeKind::Page { audio, .. } => Some(&mut **audio),
        _ => None,
    }
}

/// An id no track of `tracks` has.
pub fn next_audio_id(tracks: &[AudioTrack]) -> u32 {
    match tracks.iter().map(|a| a.id).max() {
        None => 0,
        Some(top) if top < u32::MAX => top + 1,
        // The highest id is taken: the lowest free one (at most one past the number of tracks).
        Some(_) => (0..=u32::MAX).find(|id| tracks.iter().all(|a| a.id != *id)).unwrap_or(u32::MAX),
    }
}

/// Reads a page's tracks as a file or a collaborator stored them, each kept inside its file and
/// under an id of its own.
pub fn read_audio<'de, D: serde::Deserializer<'de>>(d: D) -> Result<PageAudio, D::Error> {
    let stored = Vec::<AudioTrack>::deserialize(d)?;
    let mut tracks: Vec<AudioTrack> = Vec::with_capacity(stored.len());
    for mut t in stored {
        if tracks.iter().any(|o| o.id == t.id) {
            t.id = next_audio_id(&tracks);
        }
        t.sanitize();
        tracks.push(t);
    }
    Ok(tracks.into())
}

/// Whether a page has no tracks (they are then left out of the file).
pub fn no_audio(audio: &PageAudio) -> bool {
    audio.is_empty()
}

fn full_volume() -> f32 {
    1.0
}

fn is_full_volume(v: &f32) -> bool {
    *v == 1.0
}

/// One audio file on a page's timeline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AudioTrack {
    /// Unique among the page's audio tracks; the `motion.audio*` commands address a track by it.
    pub id: u32,
    /// The file's name, shown on the track.
    pub name: String,
    /// The content hash the file's bytes are kept under in the document's media store.
    pub source: String,
    /// Length of the whole file, in ms.
    pub length_ms: u32,
    /// Where on the timeline the kept part starts playing.
    #[serde(default)]
    pub start_ms: u32,
    /// Where in the file the kept part starts.
    #[serde(default)]
    pub trim_in_ms: u32,
    /// Where in the file the kept part ends.
    pub trim_out_ms: u32,
    /// Gain, 0 (silent) to 1 (as recorded).
    #[serde(default = "full_volume", skip_serializing_if = "is_full_volume")]
    pub volume: f32,
}

impl AudioTrack {
    /// A track playing all of a `length_ms` file from the start of the timeline.
    pub fn new(id: u32, name: impl Into<String>, source: impl Into<String>, length_ms: u32) -> Self {
        let mut t = Self { id, name: name.into(), source: source.into(), length_ms, start_ms: 0, trim_in_ms: 0, trim_out_ms: length_ms, volume: 1.0 };
        t.sanitize();
        t
    }

    /// Keeps the trim inside the file with at least 1 ms played, and the volume in 0..=1.
    pub fn sanitize(&mut self) {
        self.length_ms = self.length_ms.max(1);
        self.trim_out_ms = self.trim_out_ms.clamp(1, self.length_ms);
        self.trim_in_ms = self.trim_in_ms.min(self.trim_out_ms - 1);
        self.volume = if self.volume.is_finite() { self.volume.clamp(0.0, 1.0) } else { 1.0 };
    }

    /// How long the kept part plays, in ms (at least 1 once sanitized).
    pub fn played_ms(&self) -> u32 {
        self.trim_out_ms.saturating_sub(self.trim_in_ms)
    }

    /// Where on the timeline the kept part stops.
    pub fn end_ms(&self) -> u32 {
        self.start_ms.saturating_add(self.played_ms())
    }

    /// The time in the file that plays at timeline time `t_ms`, or `None` while the track is quiet.
    pub fn source_ms(&self, t_ms: f64) -> Option<f64> {
        let into = t_ms - f64::from(self.start_ms);
        (into >= 0.0 && into < f64::from(self.played_ms())).then(|| f64::from(self.trim_in_ms) + into)
    }

    /// The track moved so its kept part starts at `start_ms`.
    pub fn moved_to(&self, start_ms: u32) -> Self {
        Self { start_ms, ..self.clone() }
    }

    /// The track with its start on the timeline trimmed to `at_ms`: the part of the file before it
    /// is cut (or brought back), and the end stays where it is.
    pub fn trimmed_start(&self, at_ms: u32) -> Self {
        // Earliest: the file's own start; latest: 1 ms before the end.
        let lo = self.start_ms.saturating_sub(self.trim_in_ms);
        let hi = self.end_ms().saturating_sub(1).max(lo);
        let at = at_ms.clamp(lo, hi);
        let mut t = self.clone();
        t.trim_in_ms = (i64::from(self.trim_in_ms) + i64::from(at) - i64::from(self.start_ms)).clamp(0, i64::from(u32::MAX)) as u32;
        t.start_ms = at;
        t.sanitize();
        t
    }

    /// The track with its end on the timeline trimmed to `at_ms`, the start kept.
    pub fn trimmed_end(&self, at_ms: u32) -> Self {
        let mut t = self.clone();
        let played = at_ms.saturating_sub(self.start_ms).max(1);
        t.trim_out_ms = self.trim_in_ms.saturating_add(played);
        t.sanitize();
        t
    }
}

#[cfg(test)]
mod tests {
    use super::AudioTrack;

    fn track() -> AudioTrack {
        // A 3 s file, its second second played from 500 ms on the timeline.
        AudioTrack { start_ms: 500, trim_in_ms: 1000, trim_out_ms: 2000, ..AudioTrack::new(0, "Tune", "abc", 3000) }
    }

    #[test]
    fn a_track_plays_its_kept_part_from_its_start() {
        let t = track();
        assert_eq!((t.played_ms(), t.end_ms()), (1000, 1500));
        assert_eq!(t.source_ms(499.0), None, "quiet before its start");
        assert_eq!(t.source_ms(500.0), Some(1000.0), "the trim in plays first");
        assert_eq!(t.source_ms(1250.0), Some(1750.0));
        assert_eq!(t.source_ms(1500.0), None, "quiet from its end");
    }

    #[test]
    fn trimming_the_start_keeps_the_end_and_the_sound_under_it() {
        let t = track();
        let later = t.trimmed_start(800);
        assert_eq!((later.start_ms, later.trim_in_ms, later.end_ms()), (800, 1300, t.end_ms()));
        assert_eq!(later.source_ms(1000.0), t.source_ms(1000.0), "the same sound at the same time");
        // Back past the file's own start: it stops there.
        let earliest = t.trimmed_start(0);
        assert_eq!((earliest.start_ms, earliest.trim_in_ms, earliest.end_ms()), (0, 500, t.end_ms()));
        // Past the end: 1 ms is left.
        assert_eq!(t.trimmed_start(9000).played_ms(), 1);
    }

    #[test]
    fn trimming_the_end_keeps_the_start_inside_the_file() {
        let t = track();
        assert_eq!(t.trimmed_end(1000).trim_out_ms, 1500);
        assert_eq!(t.trimmed_end(99_999).trim_out_ms, 3000, "no further than the file's end");
        let shortest = t.trimmed_end(0);
        assert_eq!((shortest.start_ms, shortest.played_ms()), (500, 1));
    }

    #[test]
    fn stored_tracks_read_back_inside_their_files_under_ids_of_their_own() {
        let json = r#"[{"id":1,"name":"a","source":"s","length_ms":3000,"trim_in_ms":5000,"trim_out_ms":9000,"volume":7.5},
            {"id":1,"name":"b","source":"s","length_ms":0,"trim_out_ms":0}]"#;
        let tracks = super::read_audio(&mut serde_json::Deserializer::from_str(json)).unwrap();
        assert!(tracks.iter().all(|t| t.trim_out_ms <= t.length_ms && t.trim_in_ms < t.trim_out_ms && t.volume <= 1.0), "{tracks:?}");
        assert_ne!(tracks[0].id, tracks[1].id);
    }

    #[test]
    fn tracks_sharing_the_highest_id_still_get_ids_of_their_own() {
        let json = r#"[{"id":4294967295,"name":"a","source":"s","length_ms":10,"trim_out_ms":10},
            {"id":4294967295,"name":"b","source":"s","length_ms":10,"trim_out_ms":10},
            {"id":0,"name":"c","source":"s","length_ms":10,"trim_out_ms":10}]"#;
        let tracks = super::read_audio(&mut serde_json::Deserializer::from_str(json)).unwrap();
        let ids: std::collections::HashSet<u32> = tracks.iter().map(|t| t.id).collect();
        assert_eq!(ids.len(), tracks.len(), "{tracks:?}");
    }
}
