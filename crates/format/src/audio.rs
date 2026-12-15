//! Sound files on the Motion timeline: their length when one is added, and their samples for the
//! preview to play. The file itself is kept as it was given; this only reads it. Decoded in pure
//! Rust by craft-libs' `craft-audio` (on `craft-media`'s containers); the browser build leaves
//! the decoders out (`audio_web.rs`).

use craft_audio::{DecodeOptions, Decoder};

/// The extensions of the sound files the timeline takes, lower case and without the dot.
pub const EXTENSIONS: &[&str] = craft_audio::DECODE_EXTENSIONS;

/// The longest file the timeline takes: as long as the longest timeline. Its decoded samples stay
/// in memory while the preview plays, so the cap is also what bounds them.
pub const MAX_MS: u32 = figcraft_doc::anim::motion::TimelineSettings::MAX_DURATION_MS;

/// A sound file decoded for playback: stereo frames at the file's own rate (a mono file plays on
/// both sides, more channels are mixed down to two).
#[derive(Debug)]
pub struct Sound {
    pub rate: u32,
    pub frames: Vec<[f32; 2]>,
}

impl Sound {
    /// The sound at `ms` into the file, between its two nearest frames (silence past its end), so
    /// it plays at any output rate.
    pub fn at_ms(&self, ms: f64) -> [f32; 2] {
        let at = ms * f64::from(self.rate) / 1000.0;
        if at.is_nan() || at < 0.0 {
            return [0.0; 2];
        }
        let (i, f) = (at as usize, at.fract() as f32);
        let Some(&[l0, r0]) = self.frames.get(i) else { return [0.0; 2] };
        let [l1, r1] = self.frames.get(i + 1).copied().unwrap_or([l0, r0]);
        [l0 + (l1 - l0) * f, r0 + (r1 - r0) * f]
    }
}

#[cfg(test)]
thread_local! {
    /// Decoders opened on this thread, for tests that check when files are opened.
    static OPENS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Decoders opened on this thread so far.
#[cfg(test)]
pub(crate) fn opens() -> usize {
    OPENS.with(std::cell::Cell::get)
}

fn opened(bytes: &[u8]) -> Result<Decoder<'_>, String> {
    #[cfg(test)]
    OPENS.with(|n| n.set(n.get() + 1));
    Decoder::from_bytes(bytes, None, &DecodeOptions::default()).map_err(|e| format!("this sound file can't be read: {e}"))
}

/// Length of sound file `bytes` in ms, or why the timeline can't take it.
pub fn length_ms(bytes: &[u8]) -> Result<u32, String> {
    let info = opened(bytes)?.probe().map_err(|e| format!("this sound file can't be read: {e}"))?;
    if info.sample_rate == 0 || info.frames == 0 {
        return Err("this sound file holds no sound".into());
    }
    let ms = (info.frames as f64 * 1000.0 / f64::from(info.sample_rate)).ceil();
    if ms > f64::from(MAX_MS) {
        return Err(format!("this sound file is longer than the longest timeline ({} minutes)", MAX_MS / 60_000));
    }
    Ok(ms as u32)
}

/// Why [`decode`] gave no sound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    /// The file can't be read as sound, and never will be.
    Unreadable(String),
    /// The samples would pass the budget they were given.
    TooBig,
    /// Stopped on request.
    Cancelled,
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreadable(why) => f.write_str(why),
            Self::TooBig => f.write_str("there isn't enough memory left for this sound beside the page's other tracks"),
            Self::Cancelled => f.write_str("decoding was stopped"),
        }
    }
}

/// The samples of sound file `bytes`, block by block, mixed down to stereo; at most [`MAX_MS`],
/// refused rather than kept past `budget` frames, and stopped between blocks once `cancel` is set.
pub fn decode(bytes: &[u8], budget: usize, cancel: &std::sync::atomic::AtomicBool) -> Result<Sound, DecodeError> {
    let mut dec = opened(bytes).map_err(DecodeError::Unreadable)?;
    let rate = dec.info().sample_rate;
    if rate == 0 {
        return Err(DecodeError::Unreadable("this sound file holds no sound".into()));
    }
    let cap = (u64::from(rate) * u64::from(MAX_MS) / 1000) as usize;
    let mut frames = Vec::new();
    if dec.length_known() {
        let known = usize::try_from(dec.info().frames).unwrap_or(usize::MAX).min(cap);
        if known > budget {
            return Err(DecodeError::TooBig);
        }
        frames.reserve_exact(known);
    }
    while frames.len() < cap {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(DecodeError::Cancelled);
        }
        let Some(block) = dec.next_block().map_err(|e| DecodeError::Unreadable(format!("this sound file can't be read: {e}")))? else { break };
        let n = block.frames().min(cap - frames.len());
        if frames.len() + n > budget {
            return Err(DecodeError::TooBig);
        }
        frames.extend((0..n).map(|i| stereo(&block.channels, i)));
    }
    Ok(Sound { rate, frames })
}

/// Frame `i` of planar `channels` as left and right: the even channels (left, centre…) on the
/// left, the odd ones on the right, a single channel on both.
fn stereo(channels: &[Vec<f32>], i: usize) -> [f32; 2] {
    if let [mono] = channels {
        return [mono[i]; 2];
    }
    let mut sum = [0.0f32; 2];
    let mut count = [0.0f32; 2];
    for (c, ch) in channels.iter().enumerate() {
        sum[c % 2] += ch[i];
        count[c % 2] += 1.0;
    }
    [sum[0] / count[0].max(1.0), sum[1] / count[1].max(1.0)]
}

/// The rate a video's sound is mixed and encoded at: 48 kHz, which Opus requires and AAC takes.
pub const MIX_RATE: u32 = 48_000;

/// A timeline's audio track and the bytes of its sound file, for a video's sound ([`Mixer`]).
pub struct Voice {
    pub track: figcraft_doc::anim::motion::AudioTrack,
    pub bytes: std::sync::Arc<Vec<u8>>,
}

/// Mixes the timeline's tracks block by block for a video's sound, each file decoded as the
/// timeline reaches it: only the few samples around where each track plays are held, however long
/// the tracks are or how many there are.
pub struct Mixer<'a> {
    streams: Vec<Stream<'a>>,
}

/// Why a track isn't, or isn't all, in a video's sound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lost {
    /// Its file can't be read: the track is left out.
    Unreadable(String),
    /// Its file can't be read past a point: the track stops there.
    CutShort(String),
    /// Its file ends before the trimmed part starts: the track is silent.
    Silent,
}

impl std::fmt::Display for Lost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreadable(why) => write!(f, "is not in the video: {why}"),
            Self::CutShort(why) => write!(f, "stops early in the video: {why}"),
            Self::Silent => f.write_str("is silent in the video: its file ends before the part it plays"),
        }
    }
}

/// One voice's file, decoded as its track plays: opened when the timeline reaches the track and
/// let go of once its trimmed part has played.
struct Stream<'a> {
    voice: usize,
    track: &'a figcraft_doc::anim::motion::AudioTrack,
    bytes: &'a [u8],
    rate: u32,
    /// Whether the file has been opened for the track (it may have been let go of since).
    started: bool,
    /// While the track plays: the file being decoded, `None` once it has ended (or can't be read
    /// further).
    dec: Option<Decoder<'a>>,
    /// The file's frame `held[0]` is.
    base: u64,
    held: std::collections::VecDeque<[f32; 2]>,
    /// Why the file stopped before its end.
    failed: Option<String>,
    /// Whether the track has played any of its file.
    heard: bool,
    /// Whether the file ended before the track's trimmed part did.
    short: bool,
}

impl Stream<'_> {
    /// Opens the file, the first time it is opened at all, where the track's trimmed part starts,
    /// rather than decoding the file up to it; a file that can't seek is read from its start.
    fn start(&mut self) {
        self.started = true;
        let opened = opened(self.bytes).and_then(|mut dec| {
            self.rate = dec.info().sample_rate;
            if self.rate == 0 {
                return Err("this sound file holds no sound".to_string());
            }
            let first = u64::from(self.rate) * u64::from(self.track.trim_in_ms) / 1000;
            match dec.seek(first) {
                Ok(base) if base <= first => Ok((dec, base)),
                _ => opened(self.bytes).map(|dec| (dec, 0)),
            }
        });
        match opened {
            Ok((dec, base)) => (self.dec, self.base) = (Some(dec), base),
            Err(why) => self.failed = Some(why),
        }
    }

    /// Lets go of the file and its samples once the track has played.
    fn stop(&mut self) {
        self.dec = None;
        self.held = Default::default();
    }

    /// The file's frame `i`, decoding on until it is held; `None` before what is held or past the
    /// file's end.
    fn frame(&mut self, i: u64) -> Option<[f32; 2]> {
        while self.base + self.held.len() as u64 <= i {
            // Let go of what is before `i` and the frame before it (which `i` may blend from)
            // before decoding on.
            while self.base + 1 < i && !self.held.is_empty() {
                self.held.pop_front();
                self.base += 1;
            }
            let dec = self.dec.as_mut()?;
            match dec.next_block() {
                Ok(Some(block)) => self.held.extend((0..block.frames()).map(|f| stereo(&block.channels, f))),
                Ok(None) => self.dec = None,
                Err(e) => {
                    self.failed = Some(format!("this sound file can't be read: {e}"));
                    self.dec = None;
                }
            }
        }
        let at = usize::try_from(i.checked_sub(self.base)?).ok()?;
        self.held.get(at).copied()
    }

    /// The sound `ms` into the file, between its two nearest frames (silence past its end), as
    /// [`Sound::at_ms`] has it; the frames before those two are let go, as the timeline only
    /// moves on.
    fn at_ms(&mut self, ms: f64) -> [f32; 2] {
        let at = ms * f64::from(self.rate) / 1000.0;
        // A file that couldn't be opened (no rate) plays nothing.
        if self.rate == 0 || at.is_nan() || at < 0.0 {
            return [0.0; 2];
        }
        let (i, f) = (at as u64, at.fract() as f32);
        while self.base < i && !self.held.is_empty() {
            self.held.pop_front();
            self.base += 1;
        }
        let Some([l0, r0]) = self.frame(i) else {
            // Past the file's end after playing some of it: the track stops early, unless only by
            // the rounding of the file's length up to a whole ms, which is less than one.
            let missing_ms = i as f64 * 1000.0 / f64::from(self.rate);
            self.short |= self.heard && missing_ms <= f64::from(self.track.trim_out_ms) - 1.0;
            return [0.0; 2];
        };
        self.heard = true;
        // The frame after only blends; the file ending there cuts nothing short.
        let [l1, r1] = self.frame(i + 1).unwrap_or([l0, r0]);
        [l0 + (l1 - l0) * f, r0 + (r1 - r0) * f]
    }
}

impl<'a> Mixer<'a> {
    /// A mixer of `voices`. No file is opened here: each is opened, and checked, once the
    /// timeline reaches its track; [`Mixer::finish`] names those that can't be read.
    pub fn new(voices: &'a [Voice]) -> Self {
        let streams = voices
            .iter()
            .enumerate()
            .map(|(voice, v)| Stream {
                voice,
                track: &v.track,
                bytes: &v.bytes,
                rate: 0,
                started: false,
                dec: None,
                base: 0,
                held: Default::default(),
                failed: None,
                heard: false,
                short: false,
            })
            .collect();
        Mixer { streams }
    }

    /// Frames `from .. from + frames` (at [`MIX_RATE`], from the start of the timeline): every
    /// track's kept part at its place and volume, summed and kept within full scale, as the preview
    /// plays them; as left and right planes. Blocks are mixed in order.
    pub fn mix(&mut self, from: u64, frames: usize) -> [Vec<f32>; 2] {
        let mut out = [vec![0.0f32; frames], vec![0.0f32; frames]];
        let ms = |frame: u64| frame as f64 * 1000.0 / f64::from(MIX_RATE);
        for s in &mut self.streams {
            for i in 0..frames {
                if let Some(at) = s.track.source_ms(ms(from + i as u64)) {
                    if !s.started {
                        s.start();
                    }
                    let [l, r] = s.at_ms(at);
                    out[0][i] += l * s.track.volume;
                    out[1][i] += r * s.track.volume;
                }
            }
            // The track's trimmed part has played by the end of this block.
            if s.started && ms(from + frames as u64) >= f64::from(s.track.end_ms()) {
                s.stop();
            }
        }
        for plane in &mut out {
            for s in plane {
                *s = s.clamp(-1.0, 1.0);
            }
        }
        out
    }

    /// Whether any track reached so far has a file that opened and either played or hasn't failed
    /// yet: until then, everything mixed is silence and no track will be named as heard.
    pub fn sounding(&self) -> bool {
        self.streams.iter().any(|s| s.started && (s.heard || s.failed.is_none()))
    }

    /// Frames of the files held, across the voices.
    #[cfg(test)]
    fn held(&self) -> usize {
        self.streams.iter().map(|s| s.held.len()).sum()
    }

    /// Files open for decoding, across the voices.
    #[cfg(test)]
    fn open(&self) -> usize {
        self.streams.iter().filter(|s| s.dec.is_some()).count()
    }

    /// Once the timeline is mixed to the end: the voices (by their index) not, or not all, in it,
    /// and why. A track that started before the end and never found its file's samples is silent;
    /// one whose file ended before its trimmed part did stops early.
    pub fn finish(self) -> Vec<(usize, Lost)> {
        let mut lost = Vec::new();
        for s in self.streams {
            match s.failed {
                Some(why) if s.heard => lost.push((s.voice, Lost::CutShort(why))),
                Some(why) => lost.push((s.voice, Lost::Unreadable(why))),
                None if !s.heard => lost.push((s.voice, Lost::Silent)),
                None if s.short => lost.push((s.voice, Lost::CutShort("its file ends before the part it plays does".into()))),
                None => {}
            }
        }
        lost.sort_by_key(|(voice, _)| *voice);
        lost
    }
}

/// A WAV file of `ms` of a 440 Hz tone at `rate`, for tests.
#[cfg(any(test, feature = "test-support"))]
pub fn test_wav(ms: u32, rate: u32) -> Vec<u8> {
    test_wav_after(0, ms, rate)
}

/// A WAV file at `rate` that is silent for `silent_ms`, then plays `ms` of a 440 Hz tone, for
/// tests that tell a part of a file from its start.
#[cfg(any(test, feature = "test-support"))]
pub fn test_wav_after(silent_ms: u32, ms: u32, rate: u32) -> Vec<u8> {
    let at = |ms: u32| (u64::from(rate) * u64::from(ms) / 1000) as usize;
    let (quiet, frames) = (at(silent_ms), at(silent_ms) + at(ms));
    let tone: Vec<f32> =
        (0..frames).map(|i| if i < quiet { 0.0 } else { (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5 }).collect();
    let buf = craft_audio::AudioBuffer { sample_rate: rate, channels: vec![tone] };
    craft_audio::encode(&buf, &craft_audio::EncodeOptions::default()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{DecodeError, Lost, MAX_MS, MIX_RATE, Mixer, Voice, decode, length_ms, opens, stereo, test_wav, test_wav_after};
    use figcraft_doc::anim::motion::AudioTrack;
    use std::sync::atomic::AtomicBool;

    static GO: AtomicBool = AtomicBool::new(false);

    #[test]
    fn a_wav_reads_its_length_and_plays_its_tone() {
        let wav = test_wav(1500, 8000);
        assert_eq!(length_ms(&wav), Ok(1500));
        let sound = decode(&wav, usize::MAX, &GO).unwrap();
        assert_eq!((sound.rate, sound.frames.len()), (8000, 12_000));
        let [l, r] = sound.at_ms(1.0);
        assert!(l != 0.0 && l == r, "a mono tone on both sides: {l} {r}");
        assert_eq!(sound.at_ms(1500.0), [0.0; 2], "silence past the end");
        assert_eq!(sound.at_ms(-1.0), [0.0; 2]);
    }

    #[test]
    fn what_is_not_sound_is_refused_with_a_reason() {
        for bytes in [&b""[..], b"not a sound file at all", &[0u8; 64]] {
            assert!(length_ms(bytes).is_err());
            assert!(matches!(decode(bytes, usize::MAX, &GO), Err(DecodeError::Unreadable(_))));
        }
    }

    #[test]
    fn a_file_longer_than_the_longest_timeline_is_refused() {
        let wav = test_wav(MAX_MS + 1000, 100);
        assert!(length_ms(&wav).is_err_and(|e| e.contains("longer")));
    }

    #[test]
    fn a_file_past_the_memory_budget_is_refused() {
        let wav = test_wav(1000, 8000);
        assert!(decode(&wav, 8000, &GO).is_ok_and(|s| s.frames.len() <= 8000));
        assert_eq!(decode(&wav, 7999, &GO).err(), Some(DecodeError::TooBig));
    }

    #[test]
    fn a_cancelled_decode_stops() {
        assert_eq!(decode(&test_wav(1000, 8000), usize::MAX, &AtomicBool::new(true)).err(), Some(DecodeError::Cancelled));
    }

    fn voice(track: &AudioTrack, wav: &[u8]) -> Voice {
        Voice { track: track.clone(), bytes: std::sync::Arc::new(wav.to_vec()) }
    }

    #[test]
    fn a_mix_plays_each_tracks_kept_part_at_its_place_and_volume() {
        // Silent for half a second, then a tone: the trim keeps only the tone.
        let wav = test_wav_after(500, 500, 8000);
        // That half, from 100 ms on the timeline, at half volume.
        let track = AudioTrack { start_ms: 100, trim_in_ms: 500, trim_out_ms: 1000, volume: 0.5, ..AudioTrack::new(0, "Tune", "abc", 1000) };
        let at = |ms: u64| (ms * u64::from(MIX_RATE) / 1000) as usize;
        let voices = [voice(&track, &wav)];
        let mut mixer = Mixer::new(&voices);
        let [l, r] = mixer.mix(0, at(700));
        let loudest = |from: u64, to: u64| l[at(from)..at(to)].iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert_eq!(loudest(0, 100), 0.0, "quiet before its start");
        assert!(loudest(110, 590) > 0.2 && loudest(110, 590) <= 0.25, "the trimmed-in tone, at half volume");
        assert_eq!(l, r, "a mono file on both sides");
        assert_eq!(loudest(600, 700), 0.0, "quiet after its end");
        assert!(mixer.finish().is_empty());
        // Loud tracks together stay within full scale.
        let loud = AudioTrack { volume: 1.0, ..track };
        let voices = [voice(&loud, &wav), voice(&loud, &wav), voice(&loud, &wav)];
        let [sum, _] = Mixer::new(&voices).mix(0, at(700));
        assert!(sum.iter().all(|s| s.abs() <= 1.0) && sum.iter().any(|s| s.abs() > 0.99));
    }

    /// Mixed block by block from a file decoded as it plays, a track sounds as it does from the
    /// whole file decoded at once, between frames too, at a rate that doesn't divide the mix's.
    #[test]
    fn a_streamed_track_sounds_as_the_whole_file_does() {
        let wav = test_wav(1000, 22_050);
        let whole = decode(&wav, usize::MAX, &GO).unwrap();
        let track = AudioTrack { start_ms: 30, trim_in_ms: 19, trim_out_ms: 900, ..AudioTrack::new(0, "Tune", "abc", 1000) };
        let voices = [voice(&track, &wav)];
        let mut mixer = Mixer::new(&voices);
        // Short blocks, so many of them meet between two of the file's frames.
        let block = 77;
        for n in 0..(MIX_RATE as u64 / block) {
            let from = n * block;
            let [l, _] = mixer.mix(from, block as usize);
            for (i, got) in l.iter().enumerate() {
                let t_ms = (from + i as u64) as f64 * 1000.0 / f64::from(MIX_RATE);
                let want = track.source_ms(t_ms).map_or(0.0, |ms| whole.at_ms(ms)[0]);
                assert!((got - want).abs() < 1e-6, "at {t_ms} ms: {got} against {want}");
            }
        }
    }

    /// However long the track, only the samples around where it plays are held.
    #[test]
    fn a_long_track_is_mixed_without_holding_its_file() {
        let wav = test_wav(10_000, 8000);
        let track = AudioTrack::new(0, "Tune", "abc", 10_000);
        let voices = [voice(&track, &wav)];
        let mut mixer = Mixer::new(&voices);
        let mut most = 0;
        for second in 0..10 {
            mixer.mix(second * u64::from(MIX_RATE), MIX_RATE as usize);
            most = most.max(mixer.held());
        }
        assert!(most > 0 && most < 8000, "less than a second of the file held at a time: {most}");
    }

    #[test]
    fn tracks_that_cant_play_are_named_with_why() {
        let wav = test_wav(500, 8000);
        let track = |trim_in_ms| AudioTrack { trim_in_ms, trim_out_ms: 1000, ..AudioTrack::new(0, "Tune", "abc", 1000) };
        // A file that isn't sound; one whose trim starts past its real end; one whose trim runs on
        // past it; one whose trim runs on a whole ms past it; one that plays all its trim.
        let trimmed_to = |trim_out_ms| AudioTrack { trim_out_ms, ..track(0) };
        let voices = [
            Voice { track: track(0), bytes: std::sync::Arc::new(b"not a sound file".to_vec()) },
            voice(&track(700), &wav),
            voice(&track(0), &wav),
            voice(&trimmed_to(501), &wav),
            voice(&trimmed_to(500), &wav),
        ];
        let mut mixer = Mixer::new(&voices);
        mixer.mix(0, MIX_RATE as usize);
        let lost = mixer.finish();
        assert!(matches!(lost.as_slice(), [(0, Lost::Unreadable(_)), (1, Lost::Silent), (2, Lost::CutShort(_)), (3, Lost::CutShort(_))]), "{lost:?}");
        // A file whose length rounds up to the trim's end by less than a ms (11047 frames at
        // 22,050 Hz: 500.997 ms, 501 as its length) cuts nothing short.
        let odd = test_wav(501, 22_050);
        assert_eq!(length_ms(&odd), Ok(501));
        let voices = [voice(&trimmed_to(501), &odd)];
        let mut mixer = Mixer::new(&voices);
        mixer.mix(0, MIX_RATE as usize);
        assert!(mixer.finish().is_empty());
        // A timeline that ends before the file does cuts nothing short.
        let voices = [voice(&track(0), &wav)];
        let mut mixer = Mixer::new(&voices);
        mixer.mix(0, MIX_RATE as usize * 2 / 5);
        assert!(mixer.finish().is_empty());
    }

    /// Short trims one after another of one file: each track's file is open only while it plays.
    #[test]
    fn a_tracks_file_is_open_only_while_it_plays() {
        let wav = test_wav(2000, 8000);
        let voices: Vec<Voice> = (0..10)
            .map(|n| {
                voice(
                    &AudioTrack { start_ms: n * 100, trim_in_ms: n * 100, trim_out_ms: n * 100 + 100, ..AudioTrack::new(0, "Tune", "abc", 2000) },
                    &wav,
                )
            })
            .collect();
        // Counted where decoders are opened, so a file opened and let go of shows too.
        let before = opens();
        let mut mixer = Mixer::new(&voices);
        assert_eq!(opens() - before, 0, "none opened before the timeline reaches them");
        let block = MIX_RATE as usize / 20;
        let mut most = 0;
        for n in 0..20 {
            mixer.mix(n * block as u64, block);
            most = most.max(mixer.open());
            // Each 50 ms block reaches at most one more track, starting every 100 ms; none later,
            // and each file is opened once.
            assert_eq!(opens() - before, n as usize / 2 + 1, "opened only once reached, after block {n}");
        }
        assert_eq!(most, 1, "one open at a time");
        assert_eq!((mixer.open(), mixer.held()), (0, 0), "all let go once played");
        assert!(mixer.finish().is_empty());
    }

    #[test]
    fn more_channels_mix_down_to_two() {
        let ch = |v: f32| vec![v];
        assert_eq!(stereo(&[ch(0.2), ch(0.4), ch(0.6)], 0), [0.4, 0.4], "left and centre on the left");
    }
}
