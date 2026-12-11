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
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};

use figcraft_format::audio::DecodeError;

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

/// One file's decoding: on its way, done, why it can't be played, or refused for want of memory
/// when there was room for this many frames (tried again once there is more).
enum Decoded {
    Loading(Job),
    Ready(Arc<Clip>),
    Failed(String),
    NoRoom(usize),
}

/// A decoding on a thread of its own: its result, the flag that stops it, and the frames it may
/// keep.
struct Job {
    rx: Receiver<Result<Clip, DecodeError>>,
    cancel: Arc<AtomicBool>,
    room: usize,
}

impl Job {
    /// Whether its thread is still decoding (a finished one's result is dropped).
    fn running(&self) -> bool {
        matches!(self.rx.try_recv(), Err(TryRecvError::Empty))
    }
}

/// What a finished decoding leaves.
fn settled(result: Result<Clip, DecodeError>, room: usize) -> Decoded {
    match result {
        Ok(clip) => Decoded::Ready(Arc::new(clip)),
        Err(DecodeError::TooBig) => Decoded::NoRoom(room),
        Err(why) => Decoded::Failed(why.to_string()),
    }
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
    /// Reached the end of a timeline that doesn't loop, and the timeline has not read it yet.
    ended: bool,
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
                self.ended = true;
            }
        }
        out.map(|s| s.clamp(-1.0, 1.0))
    }
}

/// The timeline's sound: decoded files, the output once one is needed, and the shared mix.
pub struct Sound {
    decoded: HashMap<String, Decoded>,
    /// Decodings let go of while running: stopped, and still holding their memory until they end,
    /// so no other decoding starts beside them.
    orphans: Vec<Job>,
    /// The most decoded stereo frames kept at once, across files ([`BUDGET_FRAMES`]).
    budget: usize,
    mix: Arc<Mutex<Mix>>,
    /// The output, opened the first time a page with audio plays (or why it couldn't be).
    out: Option<Result<output::Output, String>>,
    /// The playhead as the clock last set it: any other value is a seek.
    synced: Option<u64>,
    /// Frames in a row the clock has stood still while playing.
    stalled: u32,
    /// The timeline should draw once more: a file waited for a decoding to end, a decoding ended
    /// (after its row may have drawn), or a file let go of freed memory a refused one may fit in.
    again: bool,
}

/// Stops its decodings: a closed window's timeline leaves none running on.
impl Drop for Sound {
    fn drop(&mut self) {
        self.keep_only(|_| false);
        for job in &self.orphans {
            job.cancel.store(true, Ordering::Relaxed);
        }
    }
}

/// Decodings running on their threads, in every window. A new one starts only when none runs, so
/// one stopped but not yet ended (its timeline gone with its window, say) still counts against
/// the memory budget until its thread ends.
static DECODING: AtomicUsize = AtomicUsize::new(0);

/// One running decoding, counted in [`DECODING`] until it is dropped as its thread ends.
struct Running;

impl Running {
    fn start() -> Self {
        DECODING.fetch_add(1, Ordering::SeqCst);
        Running
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        DECODING.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Frames the preview plays on a clock that stands still before the output counts as stopped.
const STALL_FRAMES: u32 = 60;

/// Decoded sound kept at most, in stereo frames: 256 MiB of samples, about 11 minutes at 48 kHz.
/// A file that doesn't fit beside the others isn't played, and says why.
const BUDGET_FRAMES: usize = (256 << 20) / size_of::<[f32; 2]>();

impl Default for Sound {
    fn default() -> Self {
        Self {
            decoded: HashMap::new(),
            orphans: Vec::new(),
            budget: BUDGET_FRAMES,
            mix: Arc::default(),
            out: None,
            synced: None,
            stalled: 0,
            again: false,
        }
    }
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
    /// and `Err` when it can't be played. One file decodes at a time, within what the budget has
    /// left, so the decoded samples never pass it; a file refused for want of memory is tried
    /// again once more is free.
    pub fn clip(&mut self, doc: &Document, source: &str) -> Result<Option<Arc<Clip>>, String> {
        self.collect();
        let room = self.room();
        let retry = match self.decoded.get(source) {
            None => true,
            Some(Decoded::NoRoom(had)) => room > *had,
            Some(_) => false,
        };
        if retry {
            if self.busy() || DECODING.load(Ordering::SeqCst) > 0 {
                self.again = true;
                return Ok(None);
            }
            self.decoded.insert(source.to_string(), decode(doc, source, room));
            self.collect();
        }
        match self.decoded.get(source) {
            Some(Decoded::Ready(clip)) => Ok(Some(clip.clone())),
            Some(Decoded::Failed(why)) => Err(why.clone()),
            Some(Decoded::NoRoom(_)) => Err(DecodeError::TooBig.to_string()),
            Some(Decoded::Loading(_)) | None => Ok(None),
        }
    }

    /// Takes in every decoding that has ended, shown or not, and drops the stopped ones that have:
    /// what is still running is then all that [`Self::busy`] sees. A file taken in asks for one
    /// more frame to draw it.
    fn collect(&mut self) {
        self.orphans.retain(Job::running);
        for entry in self.decoded.values_mut() {
            if let Decoded::Loading(job) = entry {
                *entry = match job.rx.try_recv() {
                    Ok(result) => settled(result, job.room),
                    Err(TryRecvError::Empty) => continue,
                    Err(TryRecvError::Disconnected) => Decoded::Failed("the file stopped decoding".into()),
                };
                self.again = true;
            }
        }
    }

    /// The frames the budget has left beside the decoded files.
    fn room(&self) -> usize {
        let used: usize = self.decoded.values().map(|d| if let Decoded::Ready(c) = d { c.sound.frames.len() } else { 0 }).sum();
        self.budget.saturating_sub(used)
    }

    /// One of this timeline's decodings is running, kept or let go of.
    fn busy(&self) -> bool {
        !self.orphans.is_empty() || self.decoded.values().any(|d| matches!(d, Decoded::Loading(_)))
    }

    /// The timeline should look again soon: a decoding is running, or since the last call one
    /// ended, a file waited for another's to end, or memory was freed (a refused file in view
    /// then tries again as its row draws; one out of view asks for nothing more).
    pub fn waiting(&mut self) -> bool {
        self.collect();
        std::mem::take(&mut self.again) || self.busy()
    }

    /// Keeps the decoded files `keep` says to; a running decoding let go of is stopped.
    fn keep_only(&mut self, keep: impl Fn(&str) -> bool) {
        let gone: Vec<String> = self.decoded.keys().filter(|s| !keep(s.as_str())).cloned().collect();
        for source in gone {
            match self.decoded.remove(&source) {
                Some(Decoded::Loading(job)) => {
                    job.cancel.store(true, Ordering::Relaxed);
                    self.orphans.push(job);
                }
                Some(Decoded::Ready(_)) => self.again = true,
                _ => {}
            }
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
        let mut m = locked(&self.mix);
        // The end reached between two frames is read once, so the timeline stops there too.
        let ended = std::mem::take(&mut m.ended);
        let (failed, t) = (m.failed, ((m.playing || ended) && !m.voices.is_empty()).then_some(m.clock_ms));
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
        self.keep_only(|source| tracks.iter().any(|t| t.source == source));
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
        // Ended since the timeline read the clock: it reads the end next, instead of a replay.
        let finished = m.ended && !seek;
        if !finished && (seek || !m.playing) {
            m.clock_ms = playhead;
            m.ended = false;
        }
        m.voices = voices;
        m.looping = settings.looping;
        m.duration_ms = f64::from(settings.duration_ms);
        m.playing = !finished;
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

    /// Stops the sound and lets go of every decoded file (the timeline closed).
    pub fn release(&mut self) {
        self.stop();
        self.keep_only(|_| false);
    }

    /// Lets go of the decoded files no page of `docs` (the open documents) has a track on.
    pub fn keep_files_of<'a>(&mut self, docs: impl IntoIterator<Item = &'a Document>) {
        // A stopped decoding's samples wait in its channel until it is dropped.
        self.orphans.retain(Job::running);
        if self.decoded.is_empty() {
            return;
        }
        let mut used = std::collections::HashSet::new();
        for doc in docs {
            for page in doc.pages.iter().filter_map(|p| doc.node(*p)) {
                used.extend(motion::audio_of(page).iter().map(|t| t.source.as_str()));
            }
        }
        self.keep_only(|source| used.contains(source));
    }

    /// Whether the output is asked to play.
    #[cfg(test)]
    pub fn playing(&self) -> bool {
        locked(&self.mix).playing
    }
}

/// Starts decoding the file kept under `source`: on a thread of its own, as a long file takes a
/// while; in the browser, which has no decoders, it fails at once.
fn decode(doc: &Document, source: &str, room: usize) -> Decoded {
    let Some(bytes) = doc.images.get(source).and_then(|i| i.bytes()) else {
        return Decoded::Failed("the sound file is missing from this document".into());
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = cancel.clone();
    let work = move || figcraft_format::audio::decode(&bytes, room, &stop).map(Clip::new);
    if cfg!(target_arch = "wasm32") {
        return settled(work(), room);
    }
    let (tx, rx) = mpsc::channel();
    let running = Running::start();
    let thread = move || {
        let _running = running;
        tx.send(work())
    };
    match std::thread::Builder::new().name("figcraft-audio-decode".into()).spawn(thread) {
        Ok(_) => Decoded::Loading(Job { rx, cancel, room }),
        Err(e) => Decoded::Failed(e.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::{Clip, Mix, STALL_FRAMES, Sound, Voice, locked};
    use figcraft_doc::anim::motion::{AudioTrack, TimelineSettings};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// A clip of `ms` of a constant level at 1 kHz.
    fn clip(ms: usize, level: f32) -> Arc<Clip> {
        Arc::new(Clip::new(figcraft_format::audio::Sound { rate: 1000, frames: vec![[level; 2]; ms] }))
    }

    fn mix(voices: Vec<Voice>, looping: bool) -> Mix {
        Mix { voices, clock_ms: 0.0, playing: true, ended: false, looping, duration_ms: 100.0, failed: false }
    }

    /// The output reaching the end between two frames hands the timeline that end once, so it
    /// stops there instead of running on from where it was.
    #[test]
    fn the_end_reached_between_frames_is_the_last_clock_read() {
        let mut s = Sound::default();
        s.out = Some(Ok(super::output::Output::detached()));
        *locked(&s.mix) = mix(vec![Voice { track: AudioTrack::new(0, "a", "s", 100), clip: clip(100, 0.5) }], false);
        locked(&s.mix).clock_ms = 90.0;
        assert_eq!(s.clock_ms(), Some(90.0));
        for _ in 0..20 {
            locked(&s.mix).next_frame(1000);
        }
        assert_eq!(s.clock_ms(), Some(100.0), "the end, though the output has stopped");
        assert_eq!(s.clock_ms(), None, "then the timeline's own clock");
    }

    /// The output reaching the end after the timeline read the clock, and before it hands over the
    /// frame, still ends there: the hand-over does not rewind it to replay the end.
    #[test]
    fn the_end_reached_before_the_hand_over_is_not_replayed() {
        let (session, page, sources) = with_tracks(&[100]);
        let doc = session.doc().unwrap();
        let settings = TimelineSettings { duration_ms: 100, looping: false, ..TimelineSettings::default() };
        let mut s = Sound::default();
        s.out = Some(Ok(super::output::Output::detached()));
        decoded(&mut s, doc, &sources[0]).unwrap();
        s.sync(doc, page, &settings, true, 90.0);
        let read = s.clock_ms().unwrap();
        for _ in 0..20 {
            locked(&s.mix).next_frame(1000);
        }
        s.sync(doc, page, &settings, true, read);
        assert!(!s.playing(), "not started again");
        assert_eq!(s.clock_ms(), Some(100.0), "the timeline reads the end");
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
            let mut s = Sound::default();
            s.out = Some(Ok(super::output::Output::detached()));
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

    /// A session whose page has a track on a WAV of each of `ms`, and those tracks' files.
    fn with_tracks(ms: &[u32]) -> (figcraft_engine::Session, figcraft_doc::NodeId, Vec<String>) {
        use base64::Engine as _;
        let mut session = figcraft_engine::Session::new();
        let page = session.page().unwrap();
        for ms in ms {
            let data = base64::engine::general_purpose::STANDARD.encode(figcraft_format::audio::test_wav(*ms, 8000));
            session.execute("motion.audio", &serde_json::json!({"data": data})).unwrap();
        }
        let sources = figcraft_doc::anim::motion::audio_of(session.doc().unwrap().node(page).unwrap()).iter().map(|t| t.source.clone()).collect();
        (session, page, sources)
    }

    /// `source` once its decoding has finished.
    fn decoded(s: &mut Sound, doc: &figcraft_doc::Document, source: &str) -> Result<Arc<Clip>, String> {
        for _ in 0..500 {
            if let Some(clip) = s.clip(doc, source)? {
                return Ok(clip);
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("{source} never finished decoding");
    }

    /// Only the shown page's files stay decoded, those of open documents once the timeline is
    /// gone, and nothing once it lets go.
    #[test]
    fn files_no_track_plays_are_not_kept_decoded() {
        let (session, page, sources) = with_tracks(&[100]);
        let doc = session.doc().unwrap();
        let mut s = Sound::default();
        decoded(&mut s, doc, &sources[0]).unwrap();
        assert!(decoded(&mut s, doc, "a deleted track's file").is_err());
        s.sync(doc, page, &TimelineSettings::default(), false, 0.0);
        assert_eq!(s.decoded.keys().collect::<Vec<_>>(), [&sources[0]]);
        s.keep_files_of([doc]);
        assert_eq!(s.decoded.len(), 1, "its document is still open");
        s.keep_files_of([]);
        assert!(s.decoded.is_empty(), "its document closed");
        decoded(&mut s, doc, &sources[0]).unwrap();
        s.release();
        assert!(s.decoded.is_empty());
    }

    /// Decoded sound stays within its budget: a file that doesn't fit beside the others is refused
    /// and says why, and plays once the track in its way is deleted, the timeline still open.
    #[test]
    fn decoded_sound_stays_within_its_budget() {
        let (mut session, page, sources) = with_tracks(&[100, 150]);
        let mut s = Sound::default();
        s.budget = 1500;
        let doc = session.doc().unwrap();
        let first = decoded(&mut s, doc, &sources[0]).unwrap();
        assert!(first.sound.frames.len() <= 1500);
        assert!(decoded(&mut s, doc, &sources[1]).is_err_and(|why| why.contains("memory")), "800 + 1200 frames don't fit in 1500");
        s.waiting();
        assert!(!s.waiting(), "a frame on, nothing to try again yet");

        session.execute("motion.audioDelete", &serde_json::json!({"id": 0})).unwrap();
        let doc = session.doc().unwrap();
        s.sync(doc, page, &TimelineSettings::default(), false, 0.0);
        assert!(s.waiting(), "the timeline looks again");
        assert!(decoded(&mut s, doc, &sources[1]).is_ok(), "alone it fits");
    }

    /// A decoding let go of while it runs is stopped, and no other starts until it has ended, so
    /// the two never hold memory side by side.
    #[test]
    fn a_decoding_let_go_of_is_stopped_and_counted_until_it_ends() {
        let (session, _, sources) = with_tracks(&[100]);
        let doc = session.doc().unwrap();
        let mut s = Sound::default();
        // A decoder still running, of a file no page has a track on any more.
        let (loading, tx, cancel) = job(s.budget);
        s.decoded.insert("closed".into(), super::Decoded::Loading(loading));
        s.keep_files_of([doc]);
        assert!(s.decoded.is_empty() && cancel.load(Ordering::Relaxed), "stopped once let go of");
        assert!(matches!(s.clip(doc, &sources[0]), Ok(None)) && !s.decoded.contains_key(&sources[0]), "no decoding beside it");
        assert!(s.waiting());
        drop(tx);
        assert!(decoded(&mut s, doc, &sources[0]).is_ok(), "decodes once it ended");
    }

    /// A decoder of `room` frames that the test ends by dropping (or answering through) the
    /// sender, and its stop flag.
    fn job(room: usize) -> (super::Job, std::sync::mpsc::Sender<Result<Clip, figcraft_format::audio::DecodeError>>, Arc<AtomicBool>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        (super::Job { rx, cancel: cancel.clone(), room }, tx, cancel)
    }

    /// A closed window's timeline stops every decoding it had running.
    #[test]
    fn a_timeline_dropped_while_decoding_stops_its_decoders() {
        let mut s = Sound::default();
        let (loading, _tx1, c1) = job(s.budget);
        let (orphan, _tx2, c2) = job(s.budget);
        s.decoded.insert("a".into(), super::Decoded::Loading(loading));
        s.orphans.push(orphan);
        drop(s);
        assert!(c1.load(Ordering::Relaxed) && c2.load(Ordering::Relaxed));
    }

    /// While a decoder runs anywhere (a closed window's, stopping), no timeline starts another, and
    /// the waiting one looks again.
    #[test]
    fn no_decoding_starts_beside_one_still_running_elsewhere() {
        let (session, _, sources) = with_tracks(&[100]);
        let doc = session.doc().unwrap();
        let mut s = Sound::default();
        let elsewhere = super::Running::start();
        assert!(matches!(s.clip(doc, &sources[0]), Ok(None)) && !s.decoded.contains_key(&sources[0]));
        assert!(s.waiting(), "it looks again");
        drop(elsewhere);
        assert!(decoded(&mut s, doc, &sources[0]).is_ok());
    }

    /// The last track deleted while its file decodes: the timeline looks again only until the
    /// decoder has ended.
    #[test]
    fn a_decoding_whose_track_went_is_waited_for_only_until_it_ends() {
        let (session, page, _) = with_tracks(&[]);
        let doc = session.doc().unwrap();
        let mut s = Sound::default();
        let (loading, tx, _) = job(s.budget);
        s.decoded.insert("deleted".into(), super::Decoded::Loading(loading));
        s.sync(doc, page, &TimelineSettings::default(), false, 0.0);
        assert!(s.waiting(), "still running");
        drop(tx);
        assert!(!s.waiting(), "ended: nothing to look again for");
    }

    /// A file whose row was scrolled out of view while it decoded is taken in all the same, and
    /// the next file decodes.
    #[test]
    fn a_decoding_ended_out_of_view_does_not_hold_up_the_next() {
        let (session, _, sources) = with_tracks(&[100]);
        let doc = session.doc().unwrap();
        let mut s = Sound::default();
        let (loading, tx, _) = job(s.budget);
        s.decoded.insert("scrolled away".into(), super::Decoded::Loading(loading));
        tx.send(Err(figcraft_format::audio::DecodeError::Unreadable("ended".into()))).unwrap();
        assert!(decoded(&mut s, doc, &sources[0]).is_ok());
        assert!(matches!(s.decoded.get("scrolled away"), Some(super::Decoded::Failed(_))));
    }

    /// A decoding that ends after its row drew this frame asks for one more frame, to draw its
    /// waveform, and then for none.
    #[test]
    fn a_decoding_that_ends_after_its_row_drew_asks_for_one_more_frame() {
        let mut s = Sound::default();
        let (loading, tx, _) = job(s.budget);
        s.decoded.insert("a".into(), super::Decoded::Loading(loading));
        assert!(s.waiting(), "still running");
        tx.send(Ok(Clip::new(figcraft_format::audio::Sound { rate: 1000, frames: vec![[0.5; 2]; 10] }))).unwrap();
        assert!(s.waiting(), "ended: one more frame to draw it");
        assert!(!s.waiting(), "then none");
    }

    /// Freed memory asks for one frame, in which a refused file in view tries again; one out of
    /// view, which no row asks for, keeps nothing redrawing.
    #[test]
    fn freed_memory_asks_for_one_frame_only() {
        let mut s = Sound::default();
        s.budget = 10;
        s.decoded.insert("deleted".into(), super::Decoded::Ready(clip(10, 0.5)));
        s.decoded.insert("out of view".into(), super::Decoded::NoRoom(0));
        s.keep_only(|source| source == "out of view");
        assert!(s.waiting(), "a frame to try again in");
        assert!(!s.waiting(), "no row asked: nothing more");
    }

    #[test]
    fn the_envelope_follows_the_file() {
        let c = Clip::new(figcraft_format::audio::Sound { rate: 1000, frames: [vec![[0.0; 2]; 20], vec![[-0.5, 0.25]; 20]].concat() });
        assert_eq!((c.peak_at(5.0), c.peak_at(25.0), c.peak_at(99.0), c.peak_at(-1.0)), (0.0, 0.5, 0.0, 0.0));
    }
}
