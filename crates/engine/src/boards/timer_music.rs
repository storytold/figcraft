//! Music while a board's timer runs, kept with each person's preferences: which loop, how loud,
//! and whether it is muted. Nothing about it is in the file or goes over the network: every client
//! plays or stops its own music as the shared timer it already has (`board.timer`) runs, pauses,
//! runs out or stops.
//!
//! [`MusicPlayer`] is the play/stop state machine the interface steps every frame; the loops
//! themselves are made by the interface, which plays them through the platform's sound output.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use figcraft_doc::{BoardTimer, Document};

use crate::cmd::CommandSpec;
use crate::params::{boolean, fraction_of, get};
use crate::{Result, Session, bad, spec};

/// A loop the timer can play. Each is made by FigCraft itself from a few notes (no recordings).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Track {
    /// Slow, soft chords.
    #[default]
    Calm,
    /// A steady picked pattern over a low bass.
    Focus,
    /// A quicker, brighter tune with a light beat.
    Upbeat,
}

impl Track {
    pub const ALL: [Track; 3] = [Track::Calm, Track::Focus, Track::Upbeat];

    pub fn id(self) -> &'static str {
        match self {
            Track::Calm => "calm",
            Track::Focus => "focus",
            Track::Upbeat => "upbeat",
        }
    }

    /// Its name in English (the interface translates it).
    pub fn name(self) -> &'static str {
        match self {
            Track::Calm => "Calm",
            Track::Focus => "Focus",
            Track::Upbeat => "Upbeat",
        }
    }

    pub fn from_id(id: &str) -> Option<Track> {
        Track::ALL.into_iter().find(|t| t.id().eq_ignore_ascii_case(id.trim()))
    }
}

/// Your timer music settings.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TimerMusic {
    pub track: Track,
    /// How loud, from 0 (silent) to 1 (the loop as made).
    pub volume: f64,
    /// No music, whatever the volume.
    pub muted: bool,
}

impl Default for TimerMusic {
    fn default() -> Self {
        Self { track: Track::Calm, volume: 0.5, muted: false }
    }
}

impl TimerMusic {
    /// The volume back within 0–1 (a settings file edited by hand).
    pub fn sanitized(mut self) -> Self {
        self.volume = if self.volume.is_finite() { self.volume.clamp(0.0, 1.0) } else { Self::default().volume };
        self
    }

    /// Whether anything is heard while a timer runs.
    pub fn audible(&self) -> bool {
        !self.muted && self.volume > 0.0
    }

    pub fn to_json(&self) -> Value {
        json!({
            "track": self.track.id(),
            "volume": self.volume,
            "muted": self.muted,
            "tracks": Track::ALL.iter().map(|t| json!({"id": t.id(), "name": t.name()})).collect::<Vec<_>>(),
        })
    }
}

/// Reads the saved settings: anything unreadable is the default and a volume out of range is
/// clamped, so a settings file edited by hand never costs the other preferences.
pub(crate) fn read<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<TimerMusic, D::Error> {
    let music = serde_json::from_value::<TimerMusic>(Value::deserialize(d)?).unwrap_or_else(|e| {
        log::warn!("timer music setting is unreadable, using the default: {e}");
        TimerMusic::default()
    });
    Ok(music.sanitized())
}

const CMD: &str = "board.timerMusic";

fn music_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let mut m = if boolean(p, "reset") == Some(true) { TimerMusic::default() } else { s.prefs.timer_music };
    if let Some(v) = get(p, "track") {
        let id = v.as_str().unwrap_or_default();
        m.track = Track::from_id(id).ok_or_else(|| bad(CMD, "`track` is calm, focus or upbeat"))?;
    }
    if let Some(v) = get(p, "volume") {
        m.volume = fraction_of(v).ok_or_else(|| bad(CMD, "`volume` must be a number from 0 to 1 (or a percentage)"))?;
    }
    if let Some(v) = get(p, "muted") {
        m.muted = crate::params::bool_of(v).ok_or_else(|| bad(CMD, "`muted` must be true or false"))?;
    }
    let m = m.sanitized();
    if m != s.prefs.timer_music {
        s.prefs.timer_music = m;
        // Kept at once: a mute is still there after a crash.
        s.prefs_unsaved = true;
    }
    Ok(s.prefs.timer_music.to_json())
}

pub fn specs() -> Vec<CommandSpec> {
    vec![spec!(
        "board.timerMusic",
        "Timer music",
        "{track?: calm|focus|upbeat, volume? (0–1, or a percentage), muted?, reset? (back to the default first); omit all: just read it} → {track, volume, muted, tracks [{id, name}]}  the loop this computer plays while a board's timer runs, kept with your preferences; every client plays its own as the shared timer runs, and the desktop app and the browser play it where there is sound output",
        false,
        music_cmd
    )]
}

/// The soonest a running board timer runs out among `docs`, in milliseconds from `now`; `None`
/// when no board's timer is running (stopped, paused or run out). Music plays while this is
/// `Some`.
pub fn running_left<'a>(docs: impl IntoIterator<Item = &'a Document>, now: u64) -> Option<u64> {
    docs.into_iter()
        .filter(|d| crate::board::is_board(d))
        .filter_map(|d| match d.timer {
            Some(t @ BoardTimer::Running { .. }) => Some(t.left(now)),
            _ => None,
        })
        .filter(|left| *left > 0)
        .min()
}

/// What the sound output is told to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cue {
    /// Play `track` over and over at `volume` (0–1), in place of anything playing.
    Play { track: Track, volume: f32 },
    /// Go on with the loop playing, at this volume.
    Volume(f32),
    /// Silence.
    Stop,
}

/// The timer music's play/stop state machine. Stepped with whether a timer runs and the settings,
/// it says what the sound output has to change, and nothing while nothing changes.
#[derive(Clone, Debug, Default)]
pub struct MusicPlayer {
    /// The loop asked for and its volume, while one plays.
    playing: Option<(Track, f32)>,
    /// The sound output refused the loop playing now (none on this computer): it isn't asked
    /// again until the music stops and starts again.
    silent: bool,
}

impl MusicPlayer {
    /// The change for this moment: `running` says whether a board timer counts down.
    pub fn step(&mut self, running: bool, music: &TimerMusic) -> Option<Cue> {
        let want = (running && music.audible()).then_some((music.track, music.volume as f32));
        let cue = match (self.playing, want) {
            (None, None) => None,
            (Some(_), None) => Some(Cue::Stop),
            (None, Some((track, volume))) => Some(Cue::Play { track, volume }),
            (Some((was, _)), Some((track, volume))) if was != track => Some(Cue::Play { track, volume }),
            (Some((_, was)), Some((_, volume))) if was != volume => Some(Cue::Volume(volume)),
            (Some(_), Some(_)) => None,
        };
        self.playing = want;
        match cue {
            Some(Cue::Stop) => {
                // A refused loop never played: nothing to silence.
                let silent = std::mem::take(&mut self.silent);
                (!silent).then_some(Cue::Stop)
            }
            Some(Cue::Volume(_)) if self.silent => None,
            Some(Cue::Play { .. }) => {
                self.silent = false;
                cue
            }
            cue => cue,
        }
    }

    /// The sound output couldn't play the loop just cued (no sound output here).
    pub fn refused(&mut self) {
        if self.playing.is_some() {
            self.silent = true;
        }
    }

    /// A loop is meant to be heard now.
    pub fn playing(&self) -> bool {
        self.playing.is_some() && !self.silent
    }

    /// The sound output refused the music meant to be heard now.
    pub fn is_silent(&self) -> bool {
        self.silent
    }
}
