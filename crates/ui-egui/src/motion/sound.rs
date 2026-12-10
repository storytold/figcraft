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
}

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
    pub fn clock_ms(&mut self) -> Option<f64> {
        if !matches!(self.out, Some(Ok(_))) {
            return None;
        }
        let m = locked(&self.mix);
        let t = (m.playing && !m.voices.is_empty()).then_some(m.clock_ms)?;
        drop(m);
        self.synced = Some(t.to_bits());
        Some(t)
    }

    /// Hands the output what to play this frame: the page's tracks while the preview plays from
    /// `playhead`, nothing once it stops.
    pub fn sync(&mut self, doc: &Document, page: NodeId, settings: &TimelineSettings, playing: bool, playhead: f64) {
        let tracks = doc.node(page).map(motion::audio_of).unwrap_or_default();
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
        locked(&self.mix).playing = false;
        self.synced = None;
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
    use super::{Clip, Mix, Voice};
    use figcraft_doc::anim::motion::AudioTrack;
    use std::sync::Arc;

    /// A clip of `ms` of a constant level at 1 kHz.
    fn clip(ms: usize, level: f32) -> Arc<Clip> {
        Arc::new(Clip::new(figcraft_format::audio::Sound { rate: 1000, frames: vec![[level; 2]; ms] }))
    }

    fn mix(voices: Vec<Voice>, looping: bool) -> Mix {
        Mix { voices, clock_ms: 0.0, playing: true, looping, duration_ms: 100.0 }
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

    #[test]
    fn the_envelope_follows_the_file() {
        let c = Clip::new(figcraft_format::audio::Sound { rate: 1000, frames: [vec![[0.0; 2]; 20], vec![[-0.5, 0.25]; 20]].concat() });
        assert_eq!((c.peak_at(5.0), c.peak_at(25.0), c.peak_at(99.0), c.peak_at(-1.0)), (0.0, 0.5, 0.0, 0.0));
    }
}
