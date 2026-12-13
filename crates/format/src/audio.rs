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

fn opened(bytes: &[u8]) -> Result<Decoder<'_>, String> {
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
    decode_range(bytes, 0, MAX_MS, budget, cancel).map(|(sound, _)| sound)
}

/// [`decode`], keeping only the frames from `from_ms` to `to_ms` into the file (and the one after,
/// which the last one blends into): those frames, and how far into the file the first of them is,
/// in ms. Only what is kept counts against `budget`.
pub fn decode_range(
    bytes: &[u8],
    from_ms: u32,
    to_ms: u32,
    budget: usize,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<(Sound, f64), DecodeError> {
    let mut dec = opened(bytes).map_err(DecodeError::Unreadable)?;
    let rate = dec.info().sample_rate;
    if rate == 0 {
        return Err(DecodeError::Unreadable("this sound file holds no sound".into()));
    }
    let at = |ms: u32| (u64::from(rate) * u64::from(ms.min(MAX_MS)) / 1000) as usize;
    let (first, cap) = (at(from_ms), at(to_ms).saturating_add(1).min(at(MAX_MS)));
    let mut frames = Vec::new();
    if dec.length_known() {
        let known = usize::try_from(dec.info().frames).unwrap_or(usize::MAX).min(cap).saturating_sub(first);
        if known > budget {
            return Err(DecodeError::TooBig);
        }
        frames.reserve_exact(known);
    }
    // Frames of the file read so far.
    let mut read = 0usize;
    while read < cap {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(DecodeError::Cancelled);
        }
        let Some(block) = dec.next_block().map_err(|e| DecodeError::Unreadable(format!("this sound file can't be read: {e}")))? else { break };
        let (start, end) = (first.saturating_sub(read).min(block.frames()), (cap - read).min(block.frames()));
        if frames.len() + end.saturating_sub(start) > budget {
            return Err(DecodeError::TooBig);
        }
        frames.extend((start..end).map(|i| stereo(&block.channels, i)));
        read += block.frames();
    }
    Ok((Sound { rate, frames }, first as f64 * 1000.0 / f64::from(rate)))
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

/// A track with the part of its file it needs decoded ([`decode_range`]).
pub struct Voice {
    pub track: figcraft_doc::anim::motion::AudioTrack,
    /// Shared by the tracks that play the same part of the same file.
    pub sound: std::sync::Arc<Sound>,
    /// How far into the file `sound` starts, in ms.
    pub from_ms: f64,
}

/// Frames `from .. from + frames` (at [`MIX_RATE`], from the start of the timeline) of the sound of
/// `voices`: every track's kept part at its place and volume, summed and kept within full scale,
/// as the preview plays them; as left and right planes.
pub fn mix(voices: &[Voice], from: u64, frames: usize) -> [Vec<f32>; 2] {
    let mut out = [vec![0.0f32; frames], vec![0.0f32; frames]];
    for v in voices {
        for i in 0..frames {
            let t_ms = (from + i as u64) as f64 * 1000.0 / f64::from(MIX_RATE);
            if let Some(at) = v.track.source_ms(t_ms) {
                let [l, r] = v.sound.at_ms(at - v.from_ms);
                out[0][i] += l * v.track.volume;
                out[1][i] += r * v.track.volume;
            }
        }
    }
    for plane in &mut out {
        for s in plane {
            *s = s.clamp(-1.0, 1.0);
        }
    }
    out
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
    use super::{DecodeError, MAX_MS, decode, length_ms, stereo, test_wav};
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

    #[test]
    fn a_mix_plays_each_tracks_kept_part_at_its_place_and_volume() {
        use super::{MIX_RATE, Sound, Voice, mix};
        use figcraft_doc::anim::motion::AudioTrack;
        // The second half of a 1 s file, decoded alone: steady, at 1000 frames a second.
        let half = || Sound { rate: 1000, frames: vec![[0.4, -0.4]; 501] };
        // That half, from 100 ms on the timeline, at half volume.
        let track = AudioTrack { start_ms: 100, trim_in_ms: 500, trim_out_ms: 1000, volume: 0.5, ..AudioTrack::new(0, "Tune", "abc", 1000) };
        let voice = |track: &AudioTrack| Voice { track: track.clone(), sound: std::sync::Arc::new(half()), from_ms: 500.0 };
        let at = |ms: u64| ms * u64::from(MIX_RATE) / 1000;
        let [l, r] = mix(&[voice(&track)], 0, at(700) as usize);
        assert_eq!((l[at(99) as usize], r[at(99) as usize]), (0.0, 0.0), "quiet before its start");
        let (l1, r1) = (l[at(300) as usize], r[at(300) as usize]);
        assert!(l1 > 0.0 && r1 < 0.0 && l1 < 0.4, "the trimmed-in part, quieter: {l1} {r1}");
        assert_eq!(l[at(650) as usize], 0.0, "quiet after its end");
        // A block later in the timeline is the same sound as that part of the whole.
        let [later, _] = mix(&[voice(&track)], at(300), 10);
        assert_eq!(later[0], l1);
        // Two loud tracks together stay within full scale.
        let loud = AudioTrack { volume: 1.0, ..track };
        let [sum, _] = mix(&[voice(&loud), voice(&loud), voice(&loud)], at(300), 1);
        assert_eq!(sum[0], 1.0);
    }

    #[test]
    fn a_range_keeps_only_its_part_of_the_file_within_the_budget() {
        // 2 s at 8000 frames a second: the whole file doesn't fit a budget of 1000 frames.
        let wav = test_wav(2000, 8000);
        assert_eq!(decode(&wav, 1000, &GO).err(), Some(DecodeError::TooBig));
        let (part, from_ms) = super::decode_range(&wav, 500, 600, 1000, &GO).expect("the part fits");
        assert!(part.frames.len() > 800 && part.frames.len() <= 1000, "100 ms and the frame after: {}", part.frames.len());
        assert_eq!(from_ms, 500.0);
        // The same sound as the whole file has there.
        let whole = decode(&wav, usize::MAX, &GO).unwrap();
        assert_eq!(part.at_ms(40.0), whole.at_ms(540.0));
    }

    #[test]
    fn more_channels_mix_down_to_two() {
        let ch = |v: f32| vec![v];
        assert_eq!(stereo(&[ch(0.2), ch(0.4), ch(0.6)], 0), [0.4, 0.4], "left and centre on the left");
    }
}
