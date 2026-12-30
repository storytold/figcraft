//! A simulated local clock for watch-face previews. The caller supplies elapsed time
//! and chooses the presentation mode separately when requesting a frame.
use super::core::{Time, TimeError};
use std::time::Duration;

const NANOS_PER_MS: u128 = 1_000_000;
const DAY_NS: u128 = 86_400_000 * NANOS_PER_MS;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Speed {
    RealTime = 1,
    MinutePerSecond = 60,
    HourPerSecond = 3600,
}

/// Starts paused at 10:08:36. Seeking preserves both speed and play state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Playback {
    position_ns: u128,
    speed: Speed,
    playing: bool,
}

impl Default for Playback {
    fn default() -> Self {
        Self { position_ns: Duration::from_secs(10 * 3600 + 8 * 60 + 36).as_nanos(), speed: Speed::RealTime, playing: false }
    }
}

impl Playback {
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    pub fn play(&mut self) {
        self.playing = true;
    }

    pub fn pause(&mut self) {
        self.playing = false;
    }

    pub fn speed(&self) -> Speed {
        self.speed
    }

    pub fn set_speed(&mut self, speed: Speed) {
        self.speed = speed;
    }

    /// Invalid civil components leave the entire clock untouched.
    pub fn seek(&mut self, hour: i64, minute: i64, second: i64, millisecond: i64) -> Result<(), TimeError> {
        Time::new(hour, minute, second, millisecond)?;
        let ms = ((hour * 60 + minute) * 60 + second) * 1000 + millisecond;
        self.position_ns = ms as u128 * NANOS_PER_MS;
        Ok(())
    }

    /// Apply only the elapsed interval since the last update. Paused intervals are discarded.
    pub fn advance(&mut self, elapsed: Duration) {
        if self.playing {
            // All speeds are integers, so whole days contribute nothing even at top speed.
            // The scaled remainder is less than 3600 days, including for Duration::MAX.
            let delta = (elapsed.as_nanos() % DAY_NS) * self.speed as u128;
            self.position_ns = (self.position_ns + delta) % DAY_NS;
        }
    }

    /// Floor only the reported civil time. The next frame retains every fractional millisecond.
    pub fn time(&self) -> Result<Time, TimeError> {
        let ms = (self.position_ns / NANOS_PER_MS) as i64;
        Time::new(ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watchface_preview::core::{Candidate, Capabilities, DigitalFormat, FaceMode, HandRole, LayerId, Mode, PointMilli, Preview, Role};

    #[test]
    fn pauses_discard_elapsed_and_resume_from_the_same_fraction() {
        let mut clock = Playback::default();
        assert!(!clock.is_playing());
        assert_eq!(clock.speed(), Speed::RealTime);
        assert_eq!(clock.time(), Time::new(10, 8, 36, 0));
        clock.play();
        clock.advance(Duration::from_micros(750));
        clock.pause();
        let before = clock;
        clock.advance(Duration::MAX);
        assert_eq!(clock, before);
        clock.play();
        clock.advance(Duration::from_micros(250));
        assert_eq!(clock.time(), Time::new(10, 8, 36, 1));
    }

    #[test]
    fn seek_validates_before_changing_any_state_and_resets_fraction_only_on_success() {
        for playing in [false, true] {
            let mut clock = Playback::default();
            clock.set_speed(Speed::MinutePerSecond);
            clock.play();
            clock.advance(Duration::from_micros(10));
            if !playing {
                clock.pause();
            }
            let before = clock;
            for (h, m, s, ms, error) in [
                (-1, 0, 0, 0, TimeError::Hour),
                (24, 0, 0, 0, TimeError::Hour),
                (0, i64::MAX, 0, 0, TimeError::Minute),
                (0, 0, 60, 0, TimeError::Second),
                (0, 0, 0, i64::MIN, TimeError::Millisecond),
                (0, 0, 0, 1000, TimeError::Millisecond),
            ] {
                assert_eq!(clock.seek(h, m, s, ms), Err(error));
                assert_eq!(clock, before);
            }
            clock.seek(23, 59, 59, 999).unwrap();
            assert_eq!(clock.time(), Time::new(23, 59, 59, 999));
            assert_eq!(clock.is_playing(), playing);
            assert_eq!(clock.speed(), Speed::MinutePerSecond);
            clock.play();
            clock.advance(Duration::from_micros(10));
            assert_eq!(clock.time(), Time::new(23, 59, 59, 999));
        }
    }

    #[test]
    fn midnight_wraps_at_the_last_nanosecond() {
        let mut clock = Playback::default();
        clock.seek(23, 59, 59, 999).unwrap();
        clock.play();
        clock.advance(Duration::from_nanos(999_999));
        assert_eq!(clock.time(), Time::new(23, 59, 59, 999));
        clock.advance(Duration::from_nanos(1));
        assert_eq!(clock.time(), Time::new(0, 0, 0, 0));
    }

    #[test]
    fn speed_changes_only_affect_future_elapsed_time() {
        let mut clock = Playback::default();
        clock.seek(23, 59, 0, 0).unwrap();
        clock.play();
        clock.set_speed(Speed::MinutePerSecond);
        assert_eq!(clock.time(), Time::new(23, 59, 0, 0));
        clock.advance(Duration::from_secs(1));
        assert_eq!(clock.time(), Time::new(0, 0, 0, 0));
        clock.advance(Duration::from_secs(23));
        clock.set_speed(Speed::HourPerSecond);
        assert_eq!(clock.time(), Time::new(0, 23, 0, 0));
        clock.advance(Duration::from_secs(25));
        assert_eq!(clock.time(), Time::new(1, 23, 0, 0));
        clock.set_speed(Speed::RealTime);
        clock.advance(Duration::from_secs(1));
        assert_eq!(clock.time(), Time::new(1, 23, 1, 0));
    }

    #[test]
    fn splitting_frames_preserves_the_entire_remainder_at_each_speed() {
        for speed in [Speed::RealTime, Speed::MinutePerSecond, Speed::HourPerSecond] {
            let mut split = Playback::default();
            split.set_speed(speed);
            split.play();
            let mut whole = split;
            for ns in [333_333, 333_333, 333_335] {
                split.advance(Duration::from_nanos(ns));
            }
            whole.advance(Duration::from_nanos(1_000_001));
            assert_eq!(split, whole);
        }
    }

    #[test]
    fn maximum_duration_plus_one_nanosecond_is_two_to_the_64_seconds() {
        // Independently reduced whole-second residues of 2^64 at each speed.
        for (speed, h, m, s) in [(Speed::RealTime, 7, 0, 16), (Speed::MinutePerSecond, 12, 16, 0), (Speed::HourPerSecond, 16, 0, 0)] {
            let mut clock = Playback::default();
            clock.seek(0, 0, 0, 0).unwrap();
            clock.set_speed(speed);
            clock.play();
            clock.advance(Duration::MAX);
            clock.advance(Duration::from_nanos(1));
            assert_eq!(clock.time(), Time::new(h, m, s, 0));
        }
    }

    #[test]
    fn hybrid_frames_switch_modes_without_resetting_playback() {
        // Synthetic roles and positions. The preview owns presentation, including AOD policy.
        let point = PointMilli { x: 0, y: 0 };
        let roles =
            [Role::Hand(HandRole::Hour), Role::Hand(HandRole::Minute), Role::Hand(HandRole::Second), Role::Digital(DigitalFormat::HourMinuteSecond)];
        let layers: Vec<_> = roles
            .into_iter()
            .enumerate()
            .map(|(id, role)| Candidate { layer_id: LayerId::from_u64(id as u64 + 1), role: Some(role), pivot: point, anchor: point })
            .collect();
        let preview = Preview::bind(&layers, Capabilities { seconds: true, aod: true, battery: false, steps: false }, FaceMode::Hybrid).unwrap();
        let mut clock = Playback::default();
        clock.seek(9, 59, 59, 0).unwrap();
        clock.play();
        let active = preview.frame(clock.time().unwrap(), Mode::Active).unwrap();
        assert_eq!(active.digital.unwrap().text(), "09:59:59");
        assert!(active.hands[2].visible);
        assert_eq!(active.hands[2].angle_microdeg, 354_000_000);
        let aod = preview.frame(clock.time().unwrap(), Mode::Aod).unwrap();
        assert_eq!(aod.digital.unwrap().text(), "09:59");
        assert!(!aod.hands[2].visible);
        assert_eq!(aod.hands[2].angle_microdeg, 0);
        clock.advance(Duration::from_millis(500));
        assert_eq!(preview.frame(clock.time().unwrap(), Mode::Aod).unwrap(), aod);
        assert_eq!(preview.frame(clock.time().unwrap(), Mode::Active).unwrap().hands[2].angle_microdeg, 357_000_000);
        clock.advance(Duration::from_millis(500));
        let next = preview.frame(clock.time().unwrap(), Mode::Active).unwrap();
        assert_eq!(next.digital.unwrap().text(), "10:00:00");
        assert_eq!(next.hands.iter().map(|h| h.angle_microdeg).collect::<Vec<_>>(), [300_000_000, 0, 0]);
        assert_eq!(preview.frame(clock.time().unwrap(), Mode::Aod).unwrap().digital.unwrap().text(), "10:00");
        assert!(clock.is_playing());
    }
}
