//! The browser build has no sound decoders (#2720), like its video fills: this stands in for
//! `audio.rs` with the same names and no decoding. A file saved on the desktop with timeline audio
//! keeps the sound files through the browser, and its tracks show there, silent.

/// The browser offers no sound files to add.
pub const EXTENSIONS: &[&str] = &[];

/// The longest file the timeline takes.
pub const MAX_MS: u32 = figcraft_doc::anim::motion::TimelineSettings::MAX_DURATION_MS;

/// Why a sound file isn't added in the browser.
pub const UNAVAILABLE: &str = "timeline audio requires the desktop app; the browser version can't read sound files";

/// A sound file decoded for playback; never made in the browser.
#[derive(Debug)]
pub struct Sound {
    pub rate: u32,
    pub frames: Vec<[f32; 2]>,
}

impl Sound {
    /// Silence: nothing plays in the browser.
    pub fn at_ms(&self, _ms: f64) -> [f32; 2] {
        [0.0; 2]
    }
}

/// No sound file's length is read in the browser.
pub fn length_ms(_bytes: &[u8]) -> Result<u32, String> {
    Err(UNAVAILABLE.into())
}

/// No sound file is decoded in the browser.
pub fn decode(_bytes: &[u8], _budget: usize, _cancel: &std::sync::atomic::AtomicBool) -> Result<Sound, DecodeError> {
    Err(DecodeError::Unreadable(UNAVAILABLE.into()))
}

/// Why [`decode`] gave no sound (in the browser: always unreadable).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DecodeError {
    Unreadable(String),
    TooBig,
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
