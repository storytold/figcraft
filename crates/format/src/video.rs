//! Video fills. A video is kept as an image is: its file's bytes, by hash, in the document's
//! images, painted by an image fill on any layer that takes one. Its first frame is the picture
//! everywhere (the canvas, exports, thumbnails); the presenter plays it, muted and looping, through
//! a [`Player`].
//!
//! Read: MP4 and MOV files with an H.264 video track; their sound is not played.
//! shortcut: H.264 only; turn on craft-video's `hevc-decode` when HEVC phone videos matter.

use std::collections::VecDeque;
use std::sync::Arc;

use craft_color::{Matrix, Range, Ycbcr8};
use craft_media::isobmff::{self, CodecConfig, Mp4File, Track, TrackKind};
use craft_video::frame::{ColorFamily, VideoFrame};
use craft_video::{TrackDecoder, TrackDecoderOptions};

/// The largest side of a video that plays.
pub const MAX_SIDE: u32 = 8192;

/// Whether `bytes` start like an MP4 or MOV file. HEIF and AVIF photos start with `ftyp` too:
/// those naming a photo brand first are told apart here, from the first 12 bytes, and any other
/// still by [`Clip::open`] (a still has no H.264 track).
pub fn looks_like_movie(bytes: &[u8]) -> bool {
    match bytes.get(4..8) {
        Some(b"ftyp") => !matches!(bytes.get(8..12), Some(b"heic" | b"heix" | b"heim" | b"heis" | b"mif1" | b"avif" | b"avci")),
        Some(b"moov" | b"mdat" | b"free" | b"wide") => true,
        _ => false,
    }
}

/// The file extensions a video is placed from.
pub const EXTENSIONS: [&str; 3] = ["mp4", "mov", "m4v"];

/// A video file's H.264 track: where its samples are and how long it runs.
pub struct Clip {
    bytes: Arc<Vec<u8>>,
    file: Mp4File,
    track: usize,
}

/// A track's picture size in pixels, as it describes it.
fn track_size(t: &Track) -> (u32, u32) {
    t.video().map_or((0, 0), |v| (u32::from(v.width), u32::from(v.height)))
}

/// The movie in `bytes` and its video track, when that is H.264 that plays; `None` for anything
/// else (an image, a film without an H.264 track, or one larger than [`MAX_SIDE`]).
fn playable(bytes: &[u8]) -> Option<(Mp4File, usize)> {
    if !looks_like_movie(bytes) {
        return None;
    }
    let file = isobmff::open(bytes).ok()?;
    let track = file.track_of_kind(TrackKind::Video)?;
    let t = file.tracks.get(track)?;
    let (w, h) = track_size(t);
    let plays = matches!(t.codec(), Some(CodecConfig::Avc(_)))
        && !t.samples.is_empty()
        && t.timescale > 0
        && (1..=MAX_SIDE).contains(&w)
        && (1..=MAX_SIDE).contains(&h);
    plays.then_some((file, track))
}

impl Clip {
    /// The video in `bytes` (see [`playable`]).
    pub fn open(bytes: Arc<Vec<u8>>) -> Option<Clip> {
        let (file, track) = playable(&bytes)?;
        Some(Clip { bytes, file, track })
    }

    fn track(&self) -> Option<&Track> {
        self.file.tracks.get(self.track)
    }

    /// Seconds one loop takes, and seconds per frame (the average: a variable frame rate is
    /// counted at its mean rate).
    pub fn timing(&self) -> (f64, f64) {
        let Some(t) = self.track() else { return (0.0, f64::INFINITY) };
        let total: u64 = t.samples.iter().map(|s| u64::from(s.duration)).sum();
        let secs = total as f64 / f64::from(t.timescale);
        (secs, secs / t.samples.len() as f64)
    }
}

/// The size of the video in `bytes`, when it is one that plays.
pub fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    let (file, track) = playable(bytes)?;
    file.tracks.get(track).map(track_size)
}

/// A frame as straight RGBA, with its size.
#[derive(Clone)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
}

/// A clip decoded front to back: the frame showing, and the frames decoded past it.
pub struct Player {
    clip: Clip,
    decoder: TrackDecoder,
    /// The next sample to decode (decode order).
    next: usize,
    /// Decoded frames not yet shown, in presentation order.
    queue: VecDeque<VideoFrame>,
    /// The frame showing and its presentation time.
    shown: Option<(i64, Picture)>,
}

impl Player {
    pub fn new(clip: Clip) -> Option<Player> {
        let params = clip.track()?.codec_params();
        // One thread: the presenter asks for one frame at a time, and the browser has no others.
        let decoder = TrackDecoder::with_options(&params, TrackDecoderOptions { threads: Some(1), draft: false }).ok()?;
        Some(Player { clip, decoder, next: 0, queue: VecDeque::new(), shown: None })
    }

    pub fn clip(&self) -> &Clip {
        &self.clip
    }

    /// The frame showing `secs` into the clip (it loops); `None` when not even its first frame
    /// decodes. Going on decodes from the last frame shown; going back starts again at the top.
    pub fn frame_at(&mut self, secs: f64) -> Option<Picture> {
        let (total, _) = self.clip.timing();
        let secs = if secs.is_finite() && secs > 0.0 && total > 0.0 { secs.rem_euclid(total) } else { 0.0 };
        let track = self.clip.track()?;
        let first = track.samples.iter().map(|s| s.pts).min().unwrap_or(0);
        let target = first.saturating_add((secs * f64::from(track.timescale)) as i64);
        if self.shown.as_ref().is_some_and(|(pts, _)| *pts > target) {
            self.restart();
        }
        let mut due = None;
        loop {
            while let Some(f) = self.queue.pop_front_if(|f| f.pts.unwrap_or(i64::MIN) <= target) {
                due = Some(f);
            }
            // A frame later than `target` waits in the queue: the one before it is due.
            if !self.queue.is_empty() || !self.feed() {
                break;
            }
        }
        if let Some(f) = due {
            let picture = Picture { width: f.width(), height: f.height(), rgba: Arc::new(rgba(&f)?) };
            self.shown = Some((f.pts.unwrap_or(target), picture));
        }
        self.shown.as_ref().map(|(_, p)| p.clone())
    }

    /// Decode the next sample into the queue (past the last, what the decoder still holds); false
    /// when nothing is left.
    fn feed(&mut self) -> bool {
        let Some(track) = self.clip.track() else { return false };
        let Some(sample) = track.samples.get(self.next) else {
            let rest = if self.next == track.samples.len() { self.decoder.flush().unwrap_or_default() } else { Vec::new() };
            self.next = track.samples.len() + 1;
            let any = !rest.is_empty();
            self.queue.extend(rest);
            return any;
        };
        let (index, pts) = (self.next, sample.pts);
        self.next += 1;
        // A damaged sample is passed over: the decoder picks up again at a later key frame.
        if let Ok(data) = self.clip.file.read_sample(self.clip.bytes.as_slice(), self.clip.track, index)
            && let Ok(frames) = self.decoder.decode(&data, pts)
        {
            self.queue.extend(frames);
        }
        true
    }

    fn restart(&mut self) {
        // A decoder that can't reset is made again; failing that, the clip holds its frame.
        if self.decoder.reset().is_err()
            && let Some(params) = self.clip.track().map(Track::codec_params)
            && let Ok(d) = TrackDecoder::with_options(&params, TrackDecoderOptions { threads: Some(1), draft: false })
        {
            self.decoder = d;
        }
        self.next = 0;
        self.queue.clear();
        self.shown = None;
    }
}

/// An 8-bit Y'CbCr frame as straight RGBA. Its colour tags pick the matrix and range; untagged
/// pictures are taken as BT.601 below 720 lines and BT.709 from there, as players take them.
fn rgba(f: &VideoFrame) -> Option<Vec<u8>> {
    let ([y, cb, cr], ColorFamily::YCbCr, 8) = (f.planes(), f.family(), f.bit_depth()) else { return None };
    let fallback = if f.height() >= 720 { Matrix::Bt709 } else { Matrix::Bt601 };
    let range = if f.color.full_range { Range::Full } else { Range::Limited };
    let conv = Ycbcr8::new(Matrix::from_code(f.color.matrix).unwrap_or(fallback), range);
    let s = f.subsampling();
    let mut out = Vec::with_capacity(f.width() as usize * f.height() as usize * 4);
    for row in 0..f.height() {
        let (luma, blue, red) = (y.row_u8(row)?, cb.row_u8(row >> s.y)?, cr.row_u8(row >> s.y)?);
        for (x, l) in luma.iter().enumerate() {
            let c = x >> s.x;
            let [r, g, b] = conv.ycbcr_to_rgb(*l, *blue.get(c)?, *red.get(c)?);
            out.extend_from_slice(&[r, g, b, 255]);
        }
    }
    Some(out)
}

/// The first frame of the video in `bytes`; `None` for anything else.
pub fn poster(bytes: &[u8]) -> Option<Picture> {
    // Only a video is copied for the player, which keeps its bytes.
    let (file, track) = playable(bytes)?;
    Player::new(Clip { bytes: Arc::new(bytes.to_vec()), file, track })?.frame_at(0.0)
}

/// An MP4 of one grey 32 × 32 frame per `lumas` entry at 10 frames a second, for tests: B-frames
/// included, so frames leave the decoder in another order than they enter it.
#[cfg(any(test, feature = "test-support"))]
pub fn test_clip(lumas: &[u8]) -> Option<Vec<u8>> {
    use craft_media::isobmff::{AvcConfig, Brand, Mp4Writer, SampleEntry, TrackConfig, WriteSample, WriterOptions};
    use craft_video::h264::{Encoder, EncoderConfig, PacketFormat, YuvFrame};
    const SIDE: u16 = 32;
    let side = usize::from(SIDE);
    let mut cfg = EncoderConfig::new(u32::from(SIDE), u32::from(SIDE), 10, 1);
    cfg.format = PacketFormat::LengthPrefixed;
    let mut enc = Encoder::new(cfg).ok()?;
    let avcc = AvcConfig::parse(&enc.avcc()).ok()?;
    let mut mux = Mp4Writer::new(std::io::Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).ok()?;
    let track = mux.add_track(TrackConfig::new(SampleEntry::avc(avcc, SIDE, SIDE), 10)).ok()?;
    let chroma = vec![128u8; side * side / 4];
    let mut packets = Vec::new();
    for (i, l) in (0..).zip(lumas) {
        let y = vec![*l; side * side];
        packets.extend(enc.encode(&YuvFrame { y: &y, u: &chroma, v: &chroma, y_stride: side, uv_stride: side / 2 }, i).ok()?);
    }
    packets.extend(enc.flush());
    for p in &packets {
        let composition_offset = i32::try_from(p.pts - p.dts).ok()?;
        mux.write_sample(track, WriteSample { data: &p.data, duration: 1, composition_offset, is_sync: p.keyframe }).ok()?;
    }
    Some(mux.finish().ok()?.into_inner())
}
