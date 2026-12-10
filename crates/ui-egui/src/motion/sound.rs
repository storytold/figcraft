//! The sound of a page's audio tracks, played with the Motion preview.
//!
//! Each file is decoded once, off the UI thread, into a [`Clip`]: its samples for playback and a
//! coarse envelope the timeline draws as a waveform. While the preview plays, a [`Mix`] shared
//! with the sound output sums the tracks under its own clock, and that clock moves the playhead,
//! so picture and sound stay together; a seek in the timeline moves the clock instead.
//!
//! Sound plays where this build has a sound output (`sound_output.rs`: the desktop app on Windows
//! and macOS). Elsewhere the tracks still show, and [`Sound::silent_reason`] says why they are quiet.

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};

use figcraft_doc::anim::motion::{self, AudioTrack, TimelineSettings};
use figcraft_doc::{Document, NodeId};

use crate::i18n::tr;

#[cfg(any(windows, target_os = "macos"))]
#[path = "sound_output.rs"]
mod output;

/// No sound output in this build: every call says so.
#[cfg(not(any(windows, target_os = "macos")))]
mod output {
    pub const SUPPORTED: bool = false;
    pub struct Output;
    impl Output {
        pub fn open(_mix: std::sync::Arc<std::sync::Mutex<super::Mix>>) -> Result<Output, String> {
            Err("this build plays no sound".into())
        }
        #[cfg(test)]
        pub fn detached() -> Output {
            Output
        }
    }
}

/// The envelope's resolution: one peak per this many ms of the file.
pub const PEAK_MS: f64 = 10.0;

/// A sound file decoded for playback, with its envelope for drawing.
pub struct Clip {
    pub sound: figcraft_format::audio::Sound,
    /// The loudest sample (0–1) of each [`PEAK_MS`] of the file.
    pub peaks: Vec<f32>,
}

impl Clip {
    fn new(sound: figcraft_format::audio::Sound) -> Self {
        let per = ((f64::from(sound.rate) * PEAK_MS / 1000.0) as usize).max(1);
        let peaks = sound.frames.chunks(per).map(|c| c.iter().fold(0.0f32, |m, [l, r]| m.max(l.abs()).max(r.abs())).min(1.0)).collect();
        Self { sound, peaks }
    }

    /// The envelope at `ms` into the file (0 past its end).
    pub fn peak_at(&self, ms: f64) -> f32 {
        if ms.is_nan() || ms < 0.0 {
            return 0.0;
        }
        self.peaks.get((ms / PEAK_MS) as usize).copied().unwrap_or(0.0)
    }
}

/// One file's decoding: on its way, done, or why it can't be played.
enum Decoded {
    Loading(Receiver<Result<Clip, String>>),
    Ready(Arc<Clip>),
    Failed(String),
}

/// One track as the output plays it.
struct Voice {
    track: AudioTrack,
    clip: Arc<Clip>,
}

/// What the sound output plays: the tracks, and the timeline time of the next frame it makes.
#[derive(Default)]
pub struct Mix {
    voices: Vec<Voice>,
    /// Timeline time (ms) of the next frame.
    clock_ms: f64,
    playing: bool,
    looping: bool,
    duration_ms: f64,
    /// Set by the output when its stream fails while playing.
    pub failed: bool,
}

impl Mix {
    /// The next output frame, left and right, at `rate` frames a second; the clock moves on one
    /// frame, and wraps (looping) or stops at the end of the timeline as the preview does.
    pub fn next_frame(&mut self, rate: u32) -> [f32; 2] {
        if !self.playing {
            return [0.0; 2];
        }
        let mut out = [0.0f32; 2];
        for v in &self.voices {
            if let Some(at) = v.track.source_ms(self.clock_ms) {
                let [l, r] = v.clip.sound.at_ms(at);
                out[0] += l * v.track.volume;
                out[1] += r * v.track.volume;
            }
        }
        self.clock_ms += 1000.0 / f64::from(rate.max(1));
        let end = self.duration_ms.max(1.0);
        if self.clock_ms >= end {
            if self.looping {
                self.clock_ms = self.clock_ms.rem_euclid(end);
            } else {
                self.clock_ms = end;
                self.playing = false;
            }
        }
        out.map(|s| s.clamp(-1.0, 1.0))
    }
}

/// The timeline's sound: decoded files, the output once one is needed, and the shared mix.
#[derive(Default)]
pub struct Sound {
    decoded: HashMap<String, Decoded>,
    mix: Arc<Mutex<Mix>>,
    /// The output, opened the first time a page with audio plays (or why it couldn't be).
    out: Option<Result<output::Output, String>>,
    /// The playhead as the clock last set it: any other value is a seek.
    synced: Option<u64>,
    /// Frames in a row the clock has stood still while playing.
    stalled: u32,
}

/// Frames the preview plays on a clock that stands still before the output counts as stopped.
const STALL_FRAMES: u32 = 60;

fn locked(mix: &Mutex<Mix>) -> std::sync::MutexGuard<'_, Mix> {
    mix.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Sound {
    /// Why the audio tracks are silent here, when they are (translated): a build without sound
    /// output, or no output to play on.
    pub fn silent_reason(&self) -> Option<&'static str> {
        if !output::SUPPORTED {
            return Some(if cfg!(target_arch = "wasm32") { tr("Silent in the browser") } else { tr("Silent in this build") });
        }
        matches!(self.out, Some(Err(_))).then(|| tr("Silent: no sound output"))
    }

    /// The decoded file kept under `source`, once it is ready; starts decoding it the first time,
    /// and `Err` when it can't be played.
    pub fn clip(&mut self, doc: &Document, source: &str) -> Result<Option<Arc<Clip>>, String> {
        let entry = self.decoded.entry(source.to_string()).or_insert_with(|| decode(doc, source));
        if let Decoded::Loading(rx) = entry {
            *entry = match rx.try_recv() {
                Ok(Ok(clip)) => Decoded::Ready(Arc::new(clip)),
                Ok(Err(why)) => Decoded::Failed(why),
                Err(TryRecvError::Empty) => return Ok(None),
                Err(TryRecvError::Disconnected) => Decoded::Failed("the file stopped decoding".into()),
            };
        }
        match entry {
            Decoded::Ready(clip) => Ok(Some(clip.clone())),
            Decoded::Failed(why) => Err(why.clone()),
            Decoded::Loading(_) => Ok(None),
        }
    }

    /// The playhead the sound's clock has reached, while it plays the preview: the timeline takes
    /// it instead of its own frame clock.
    /// An output that failed or stopped moving the clock is dropped and labelled silent, and the
    /// timeline goes back to its own clock.
    pub fn clock_ms(&mut self) -> Option<f64> {
        if !matches!(self.out, Some(Ok(_))) {
            return None;
        }
        let m = locked(&self.mix);
        let (failed, t) = (m.failed, (m.playing && !m.voices.is_empty()).then_some(m.clock_ms));
        drop(m);
        let Some(t) = t.filter(|_| !failed) else {
            self.stalled = 0;
            if failed {
                self.lost();
            }
            return None;
        };
        self.stalled = if self.synced == Some(t.to_bits()) { self.stalled + 1 } else { 0 };
        if self.stalled > STALL_FRAMES {
            self.lost();
            return None;
        }
        self.synced = Some(t.to_bits());
        Some(t)
    }

    /// The output stopped playing: close it and say the tracks are silent.
    fn lost(&mut self) {
        self.out = Some(Err("the sound output stopped".into()));
        self.stop();
    }

    /// Hands the output what to play this frame: the page's tracks while the preview plays from
    /// `playhead`, nothing once it stops.
    pub fn sync(&mut self, doc: &Document, page: NodeId, settings: &TimelineSettings, playing: bool, playhead: f64) {
        let tracks = doc.node(page).map(motion::audio_of).unwrap_or_default();
        // Only the shown page's files stay decoded: a deleted track, another page or a closed
        // file gives its samples back.
        self.decoded.retain(|source, _| tracks.iter().any(|t| t.source == *source));
        if !playing || tracks.is_empty() {
            self.stop();
            return;
        }
        let voices: Vec<Voice> =
            tracks.iter().filter_map(|t| self.clip(doc, &t.source).ok().flatten().map(|clip| Voice { track: t.clone(), clip })).collect();
        if self.out.is_none() && output::SUPPORTED {
            self.out = Some(output::Output::open(self.mix.clone()));
        }
        let seek = self.synced != Some(playhead.to_bits());
        let mut m = locked(&self.mix);
        if seek || !m.playing {
            m.clock_ms = playhead;
        }
        m.voices = voices;
        m.looping = settings.looping;
        m.duration_ms = f64::from(settings.duration_ms);
        m.playing = true;
        drop(m);
        self.synced = Some(playhead.to_bits());
    }

    /// Stops the sound (the preview stopped, or the timeline closed).
    pub fn stop(&mut self) {
        let mut m = locked(&self.mix);
        m.playing = false;
        m.voices.clear();
        drop(m);
        self.synced = None;
        self.stalled = 0;
    }

    /// Stops the sound and lets go of every decoded file (the timeline closed, or no file is open).
    pub fn release(&mut self) {
        self.stop();
        self.decoded.clear();
    }

    /// Whether the output is asked to play.
    #[cfg(test)]
    pub fn playing(&self) -> bool {
        locked(&self.mix).playing
    }
}

/// Starts decoding the file kept under `source`: on a thread of its own, as a long file takes a
/// while; in the browser, which has no decoders, it fails at once.
fn decode(doc: &Document, source: &str) -> Decoded {
    let Some(bytes) = doc.images.get(source).and_then(|i| i.bytes()) else {
        return Decoded::Failed("the sound file is missing from this document".into());
    };
    let job = move || figcraft_format::audio::decode(&bytes).map(Clip::new);
    if cfg!(target_arch = "wasm32") {
        return match job() {
            Ok(clip) => Decoded::Ready(Arc::new(clip)),
            Err(why) => Decoded::Failed(why),
        };
    }
    let (tx, rx) = mpsc::channel();
    match std::thread::Builder::new().name("figcraft-audio-decode".into()).spawn(move || tx.send(job())) {
        Ok(_) => Decoded::Loading(rx),
        Err(e) => Decoded::Failed(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::{Clip, Mix, STALL_FRAMES, Sound, Voice, locked};
    use figcraft_doc::anim::motion::{AudioTrack, TimelineSettings};
    use std::sync::Arc;

    /// A clip of `ms` of a constant level at 1 kHz.
    fn clip(ms: usize, level: f32) -> Arc<Clip> {
        Arc::new(Clip::new(figcraft_format::audio::Sound { rate: 1000, frames: vec![[level; 2]; ms] }))
    }

    fn mix(voices: Vec<Voice>, looping: bool) -> Mix {
        Mix { voices, clock_ms: 0.0, playing: true, looping, duration_ms: 100.0, failed: false }
    }

    #[test]
    fn a_track_sounds_only_over_its_span_at_its_volume() {
        let track = AudioTrack { start_ms: 10, trim_in_ms: 0, trim_out_ms: 20, volume: 0.5, ..AudioTrack::new(0, "a", "s", 50) };
        let mut m = mix(vec![Voice { track, clip: clip(50, 0.8) }], false);
        let out: Vec<f32> = (0..40).map(|_| m.next_frame(1000)[0]).collect();
        assert!(out[..10].iter().all(|s| *s == 0.0), "quiet before its start");
        assert!(out[10..30].iter().all(|s| (*s - 0.4).abs() < 1e-6), "at half volume over its span");
        assert!(out[30..].iter().all(|s| *s == 0.0), "quiet after its trimmed end");
    }

    #[test]
    fn tracks_add_up_without_clipping_past_full_scale() {
        let track = AudioTrack::new(0, "a", "s", 100);
        let mut m = mix(vec![Voice { track: track.clone(), clip: clip(100, 0.7) }, Voice { track, clip: clip(100, 0.7) }], false);
        assert_eq!(m.next_frame(1000), [1.0; 2]);
    }

    #[test]
    fn the_clock_loops_or_stops_at_the_end_like_the_preview() {
        let mut looping = mix(Vec::new(), true);
        let mut once = mix(Vec::new(), false);
        for _ in 0..150 {
            looping.next_frame(1000);
            once.next_frame(1000);
        }
        assert!(looping.playing && (looping.clock_ms - 50.0).abs() < 1e-6, "{}", looping.clock_ms);
        assert!(!once.playing && once.clock_ms == 100.0);
        assert_eq!(once.next_frame(1000), [0.0; 2], "silent once stopped");
    }

    /// An output whose stream fails, or whose clock stops moving, no longer drives the playhead,
    /// and the tracks say they are silent.
    #[test]
    fn an_output_that_fails_or_stalls_hands_the_clock_back_and_says_it_is_silent() {
        for fails in [true, false] {
            let mut s = Sound { out: Some(Ok(super::output::Output::detached())), ..Sound::default() };
            *locked(&s.mix) = mix(vec![Voice { track: AudioTrack::new(0, "a", "s", 100), clip: clip(100, 0.5) }], true);
            for t in [10.0, 20.0] {
                locked(&s.mix).clock_ms = t;
                assert_eq!(s.clock_ms(), Some(t), "a working output keeps the time");
            }
            if fails {
                locked(&s.mix).failed = true;
            } else {
                for _ in 0..=STALL_FRAMES {
                    s.clock_ms();
                }
            }
            assert_eq!(s.clock_ms(), None, "the timeline's own clock again (fails: {fails})");
            assert!(s.silent_reason().is_some() && !s.playing(), "fails: {fails}");
        }
    }

    /// Only the shown page's files stay decoded, and nothing once the timeline lets go.
    #[test]
    fn files_no_track_plays_are_not_kept_decoded() {
        use base64::Engine as _;
        let mut session = figcraft_engine::Session::new();
        let page = session.page().unwrap();
        let data = base64::engine::general_purpose::STANDARD.encode(figcraft_format::audio::test_wav(100, 8000));
        session.execute("motion.audio", &serde_json::json!({"data": data})).unwrap();
        let doc = session.doc().unwrap();
        let source = figcraft_doc::anim::motion::audio_of(doc.node(page).unwrap())[0].source.clone();
        let mut s = Sound::default();
        let _ = s.clip(doc, &source);
        let _ = s.clip(doc, "a deleted track's file");
        s.sync(doc, page, &TimelineSettings::default(), false, 0.0);
        assert_eq!(s.decoded.keys().collect::<Vec<_>>(), [&source]);
        s.release();
        assert!(s.decoded.is_empty());
    }

    #[test]
    fn the_envelope_follows_the_file() {
        let c = Clip::new(figcraft_format::audio::Sound { rate: 1000, frames: [vec![[0.0; 2]; 20], vec![[-0.5, 0.25]; 20]].concat() });
        assert_eq!((c.peak_at(5.0), c.peak_at(25.0), c.peak_at(99.0), c.peak_at(-1.0)), (0.0, 0.5, 0.0, 0.0));
    }
}
