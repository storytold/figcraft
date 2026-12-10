//! The browser build has no video fills (#2720): the H.264 decoder and MP4 reader are about
//! 0.3 MB of the page's one wasm file, which has to stay under Cloudflare's 25 MiB per-file cap.
//! This stands in for `video.rs` with the same names and no decoding. A file saved on the desktop
//! with a video fill keeps the video's bytes through the browser, like any image the browser
//! can't read, and plays again on the desktop. The WebM reader is left out too: a WebM is refused
//! with the same message as an MP4.

use std::sync::Arc;

/// The largest side of a video that plays.
pub const MAX_SIDE: u32 = 8192;

/// The browser offers no video files to place.
pub const EXTENSIONS: [&str; 0] = [];

/// Why a video doesn't place in the browser.
pub const UNAVAILABLE: &str = "video fills require the desktop app; the browser version can't play videos";

#[doc(inline)]
pub use crate::movie::looks_like_movie;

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

/// Why no video is written in the browser: it has no video encoder.
pub const NO_ENCODER: &str = "video export requires the desktop app; the browser version has no video encoder";

/// Why this build writes no video: [`NO_ENCODER`].
pub fn no_encoder() -> Option<&'static str> {
    Some(NO_ENCODER)
}

/// A WebM being written; never made in the browser.
pub struct WebmWriter(());

impl WebmWriter {
    /// Refused: see [`NO_ENCODER`].
    pub fn new(_width: u32, _height: u32, _fps: u32) -> Result<WebmWriter, String> {
        Err(NO_ENCODER.into())
    }

    pub fn size(&self) -> (u32, u32) {
        (0, 0)
    }

    pub fn push(&mut self, _rgba: &[u8]) -> Result<(), String> {
        Err(NO_ENCODER.into())
    }

    pub fn finish(self) -> Result<Vec<u8>, String> {
        Err(NO_ENCODER.into())
    }
}

#[cfg(test)]
impl Clip {
    fn for_tests() -> Clip {
        Clip(())
    }
}

#[cfg(test)]
impl Player {
    fn for_tests() -> Player {
        Player { clip: Clip::for_tests() }
    }
}

#[cfg(test)]
impl WebmWriter {
    fn for_tests() -> WebmWriter {
        WebmWriter(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Clip, EXTENSIONS, MAX_SIDE, Picture, Player, UNAVAILABLE, looks_like_movie, poster, size};
    use std::sync::Arc;

    const MP4: &[u8] = b"\0\0\0\x18ftypisom\0\0\x02\0isomiso2";

    #[test]
    fn the_browser_stub_decodes_nothing() {
        assert!(EXTENSIONS.is_empty());
        const { assert!(MAX_SIDE > 0) };
        assert!(UNAVAILABLE.contains("desktop app"));
        assert!(looks_like_movie(MP4));
        // A WebM's EBML header: `add_image` refuses it with `UNAVAILABLE` as it does an MP4.
        assert!(looks_like_movie(b"\x1a\x45\xdf\xa3\x9f\x42\x86\x81\x01"));
        assert!(Clip::open(Arc::new(MP4.to_vec())).is_none());
        assert!(size(MP4).is_none());
        assert!(poster(MP4).is_none());
        assert_eq!(super::no_encoder(), Some(super::NO_ENCODER));
        assert_eq!(super::WebmWriter::new(16, 16, 30).err().as_deref(), Some(super::NO_ENCODER), "no video is written");
        let mut writer = super::WebmWriter::for_tests();
        assert_eq!(writer.size(), (0, 0));
        assert!(writer.push(&[0; 4]).is_err() && writer.finish().is_err());
        assert!(Player::new(Clip::for_tests()).is_none());
        let clip = Clip::for_tests();
        assert_eq!(clip.timing(), (0.0, f64::INFINITY));
        let mut player = Player::for_tests();
        assert!(player.frame_at(0.0).is_none());
        let _ = player.clip();
        let picture = Picture { width: 1, height: 2, rgba: Arc::new(vec![1, 2, 3, 4]) };
        assert_eq!((picture.width, picture.height, picture.rgba.len()), (1, 2, 4));
    }
}
