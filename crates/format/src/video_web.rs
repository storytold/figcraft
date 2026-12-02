//! The browser build has no video fills (#2720): the H.264 decoder and MP4 reader are about
//! 0.3 MB of the page's one wasm file, which has to stay under Cloudflare's 25 MiB per-file cap.
//! This stands in for `video.rs` with the same names and no decoding. A file saved on the desktop
//! with a video fill keeps the video's bytes through the browser, like any image the browser
//! can't read, and plays again on the desktop.

use std::sync::Arc;

/// The largest side of a video that plays.
pub const MAX_SIDE: u32 = 8192;

/// The browser offers no video files to place.
pub const EXTENSIONS: [&str; 0] = [];

/// Why a video doesn't place in the browser.
pub const UNAVAILABLE: &str = "video fills require the desktop app; the browser version can't play videos";

pub use crate::movie::is_movie;

/// A video's file; never made in the browser.
pub struct Clip(());

impl Clip {
    /// No video opens in the browser.
    pub fn open(_bytes: Arc<Vec<u8>>) -> Option<Clip> {
        None
    }

    /// Seconds one loop takes, and seconds per frame; none here.
    pub fn timing(&self) -> (f64, f64) {
        (0.0, f64::INFINITY)
    }
}

/// No video's size is known in the browser.
pub fn size(_bytes: &[u8]) -> Option<(u32, u32)> {
    None
}

/// A frame as straight RGBA, with its size.
#[derive(Clone)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
}

/// A clip being played; never made in the browser.
pub struct Player {
    clip: Clip,
}

impl Player {
    pub fn new(_clip: Clip) -> Option<Player> {
        None
    }

    pub fn clip(&self) -> &Clip {
        &self.clip
    }

    pub fn frame_at(&mut self, _secs: f64) -> Option<Picture> {
        None
    }
}

/// No video has a first frame in the browser.
pub fn poster(_bytes: &[u8]) -> Option<Picture> {
    None
}
