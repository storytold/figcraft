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

/// A WAV file of `ms` of a 440 Hz tone at `rate`, for tests.
#[cfg(any(test, feature = "test-support"))]
pub fn test_wav(ms: u32, rate: u32) -> Vec<u8> {
    let frames = (u64::from(rate) * u64::from(ms) / 1000) as usize;
    let tone: Vec<f32> = (0..frames).map(|i| (i as f32 * 440.0 * std::f32::consts::TAU / rate as f32).sin() * 0.5).collect();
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
    fn more_channels_mix_down_to_two() {
        let ch = |v: f32| vec![v];
        assert_eq!(stereo(&[ch(0.2), ch(0.4), ch(0.6)], 0), [0.4, 0.4], "left and centre on the left");
    }
}
