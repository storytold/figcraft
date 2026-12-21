//! Video fills. A video is kept as an image is: its file's bytes, by hash, in the document's
//! images, painted by an image fill on any layer that takes one. Its first frame is the picture
//! everywhere (the canvas, exports, thumbnails); the presenter plays it, muted and looping, through
//! a [`Player`].
//!
//! Read: MP4 and MOV files with an H.264 video track, and WebM files whose video track one of the
//! decoders here reads (VP9, VP8, AV1, or H.264); their sound is not played. A WebM whose video
//! can't be decoded (damaged, cut short, or in a codec not built in) is refused with the reason
//! ([`webm_size`]).
//! shortcut: H.264, VP9, VP8 and AV1 only; turn on craft-video's `hevc-decode` when HEVC phone
//! videos matter.

use std::collections::VecDeque;
use std::sync::Arc;

use craft_color::{Matrix, Range, Ycbcr8};
use craft_media::CodecParams;
use craft_media::isobmff::{self, CodecConfig, Mp4File, Track, TrackKind};
use craft_media::matroska::{self, MkvFile};
use craft_video::frame::{ColorFamily, Plane, VideoFrame};
use craft_video::{TrackDecoder, TrackDecoderOptions, VideoError};

use crate::audio::{Lost, MIX_RATE, Mixer, Voice};
use crate::movie::looks_like_webm;

#[cfg(test)]
#[path = "video_tests.rs"]
mod video_tests;

/// The codecs a [`Soundtrack`] is encoded as.
pub use craft_audio::CodecId;

/// The largest side of a video that plays.
pub const MAX_SIDE: u32 = 8192;

#[doc(inline)]
pub use crate::movie::looks_like_movie;

/// The file extensions a video is placed from.
pub const EXTENSIONS: [&str; 4] = ["mp4", "mov", "m4v", "webm"];

/// One thread: the presenter asks for one frame at a time, and the browser has no others.
const DECODER: TrackDecoderOptions = TrackDecoderOptions { threads: Some(1), draft: false };

/// The container a clip's samples are read from.
enum Movie {
    /// MP4 or MOV.
    Mp4(Mp4File),
    /// WebM (or another Matroska file).
    Mkv(Box<MkvFile>),
}

/// A video file's video track: where its samples are and how long it runs.
pub struct Clip {
    bytes: Arc<Vec<u8>>,
    movie: Movie,
    track: usize,
    /// The track's ticks per second.
    rate: f64,
    /// The earliest presentation time, in ticks.
    first: i64,
    /// Seconds one loop takes, and seconds per frame ([`Clip::timing`]).
    timing: (f64, f64),
}

/// A track's picture size in pixels, as it describes it.
fn track_size(t: &Track) -> (u32, u32) {
    t.video().map_or((0, 0), |v| (u32::from(v.width), u32::from(v.height)))
}

/// A WebM track's picture size in pixels, as it describes it.
fn mkv_track_size(t: &matroska::Track) -> (u32, u32) {
    t.video.as_ref().map_or((0, 0), |v| (v.pixel_width, v.pixel_height))
}

/// Whether a picture of this size plays.
fn fits(w: u32, h: u32) -> bool {
    (1..=MAX_SIDE).contains(&w) && (1..=MAX_SIDE).contains(&h)
}

/// The reason a decoder gives for not reading a track, without the error kind in front.
fn reason(e: &VideoError) -> String {
    match e {
        VideoError::Unsupported(m) | VideoError::Malformed(m) => m.clone(),
        e => e.to_string(),
    }
}

/// The WebM in `bytes` and its video track, when that plays; else why not.
fn open_webm(bytes: &[u8]) -> Result<(MkvFile, usize), String> {
    let file = matroska::open(bytes).map_err(|e| e.to_string())?;
    let track = file.track_of_kind(matroska::TrackKind::Video).ok_or("it has no video track")?;
    let t = file.tracks.get(track).ok_or("it has no video track")?;
    let (w, h) = mkv_track_size(t);
    if !fits(w, h) {
        return Err(format!("its video is {w} × {h} pixels; videos up to {MAX_SIDE} pixels a side play"));
    }
    if t.samples.is_empty() || !t.frames_readable() || t.timebase.0 == 0 || t.timebase.1 == 0 {
        return Err("its video has no frames that can be read".to_string());
    }
    TrackDecoder::with_options(&t.codec_params(), DECODER).map_err(|e| reason(&e))?;
    Ok((file, track))
}

/// The movie in `bytes` and its video track, when that plays; `None` for anything else (an image,
/// an MP4 or MOV without an H.264 track, a WebM whose video can't be decoded, or a video larger
/// than [`MAX_SIDE`]).
fn playable(bytes: &[u8]) -> Option<(Movie, usize)> {
    if !looks_like_movie(bytes) {
        return None;
    }
    if looks_like_webm(bytes) {
        let (file, track) = open_webm(bytes).ok()?;
        return Some((Movie::Mkv(Box::new(file)), track));
    }
    let file = isobmff::open(bytes).ok()?;
    let track = file.track_of_kind(TrackKind::Video)?;
    let t = file.tracks.get(track)?;
    let (w, h) = track_size(t);
    let plays = matches!(t.codec(), Some(CodecConfig::Avc(_))) && !t.samples.is_empty() && t.timescale > 0 && fits(w, h);
    plays.then_some((Movie::Mp4(file), track))
}

/// Whether the demuxer found the file cut short or a cluster of its frames damaged. It plays what
/// it could read; a file placed new is refused instead, so it doesn't stop partway through.
fn cut_short(file: &MkvFile) -> bool {
    file.warnings.iter().any(|w| w.contains("truncated") || w.starts_with("damaged cluster"))
}

/// For a WebM in `bytes`, read once: its picture size when it plays (it is whole and its first
/// frame decodes), else why it can't be placed (the demuxer's or the decoder's reason: that this
/// build has no decoder for its codec, say). `None` for anything that isn't a WebM.
pub fn webm_size(bytes: &[u8]) -> Option<Result<(u32, u32), String>> {
    if !looks_like_webm(bytes) {
        return None;
    }
    let size = open_webm(bytes).and_then(|(file, track)| {
        if cut_short(&file) {
            return Err("the file is cut short or damaged".to_string());
        }
        let size = file.tracks.get(track).map_or((0, 0), mkv_track_size);
        // Frames the decoder takes but can't read (damaged or junk data) would place a blank fill.
        let first = Player::new(Clip::new(Arc::new(bytes.to_vec()), Movie::Mkv(Box::new(file)), track)).and_then(|mut p| p.frame_at(0.0));
        first.map(|_| size).ok_or_else(|| "its first frame can't be decoded".to_string())
    });
    Some(size.map_err(|e| format!("this WebM video can't be played: {e}")))
}

impl Clip {
    /// The video in `bytes` (see [`playable`]).
    pub fn open(bytes: Arc<Vec<u8>>) -> Option<Clip> {
        let (movie, track) = playable(&bytes)?;
        Some(Clip::new(bytes, movie, track))
    }

    /// A clip of `movie`'s `track`, its timing worked out once for all its playing.
    fn new(bytes: Arc<Vec<u8>>, movie: Movie, track: usize) -> Clip {
        let mut clip = Clip { bytes, movie, track, rate: 0.0, first: 0, timing: (0.0, f64::INFINITY) };
        clip.rate = clip.ticks_per_second();
        clip.first = clip.pts().into_iter().min().unwrap_or(0);
        let durations = clip.durations();
        if clip.rate > 0.0 && !durations.is_empty() {
            let secs = durations.iter().sum::<f64>() / clip.rate;
            clip.timing = (secs, secs / durations.len() as f64);
        }
        clip
    }

    /// The samples' presentation times in the track's ticks, in decode order.
    fn pts(&self) -> Vec<i64> {
        match &self.movie {
            Movie::Mp4(f) => f.tracks.get(self.track).map(|t| t.samples.iter().map(|s| s.pts).collect()),
            Movie::Mkv(f) => f.tracks.get(self.track).map(|t| t.samples.iter().map(|s| s.pts).collect()),
        }
        .unwrap_or_default()
    }

    /// The track's ticks per second.
    fn ticks_per_second(&self) -> f64 {
        match &self.movie {
            Movie::Mp4(f) => f.tracks.get(self.track).map_or(0.0, |t| f64::from(t.timescale)),
            Movie::Mkv(f) => f.tracks.get(self.track).map_or(0.0, |t| t.timebase.1 as f64 / t.timebase.0 as f64),
        }
    }

    /// What the decoder needs to know of the track.
    fn params(&self) -> Option<CodecParams> {
        match &self.movie {
            Movie::Mp4(f) => f.tracks.get(self.track).map(Track::codec_params),
            Movie::Mkv(f) => f.tracks.get(self.track).map(matroska::Track::codec_params),
        }
    }

    /// Sample `index` (decode order); `None` past the last and for one that can't be read.
    fn read(&self, index: usize) -> Option<Vec<u8>> {
        match &self.movie {
            Movie::Mp4(f) => f.read_sample(self.bytes.as_slice(), self.track, index).ok(),
            Movie::Mkv(f) => f.read_sample(self.bytes.as_slice(), self.track, index).ok(),
        }
    }

    /// The samples' durations in ticks, in decode order. A WebM frame often carries none: it
    /// then lasts until the next frame, and the last one as long as the frames do on average.
    fn durations(&self) -> Vec<f64> {
        match &self.movie {
            Movie::Mp4(f) => f.tracks.get(self.track).map(|t| t.samples.iter().map(|s| f64::from(s.duration)).collect()).unwrap_or_default(),
            Movie::Mkv(f) => {
                let Some(t) = f.tracks.get(self.track) else { return Vec::new() };
                let mut order: Vec<i64> = t.samples.iter().map(|s| s.pts).collect();
                order.sort_unstable();
                let span = match (order.first(), order.last()) {
                    (Some(a), Some(b)) => (*b as f64) - (*a as f64),
                    _ => 0.0,
                };
                let mean = if order.len() > 1 { span / (order.len() - 1) as f64 } else { 0.0 };
                let until_next = |pts: i64| {
                    let at = order.partition_point(|p| *p <= pts);
                    order.get(at).map_or(mean, |next| (*next as f64) - (pts as f64))
                };
                t.samples.iter().map(|s| if s.duration > 0 { s.duration as f64 } else { until_next(s.pts) }).collect()
            }
        }
    }

    /// Seconds one loop takes, and seconds per frame (the average: a variable frame rate is
    /// counted at its mean rate).
    pub fn timing(&self) -> (f64, f64) {
        self.timing
    }
}

/// The size of the video in `bytes`, when it is one that plays.
pub fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    match playable(bytes)? {
        (Movie::Mp4(file), track) => file.tracks.get(track).map(track_size),
        (Movie::Mkv(file), track) => file.tracks.get(track).map(mkv_track_size),
    }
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
    /// The samples' presentation times, in decode order.
    pts: Vec<i64>,
    /// The next sample to decode (decode order).
    next: usize,
    /// Decoded frames not yet shown, in presentation order.
    queue: VecDeque<VideoFrame>,
    /// The frame showing and its presentation time.
    shown: Option<(i64, Picture)>,
}

impl Player {
    pub fn new(clip: Clip) -> Option<Player> {
        let decoder = TrackDecoder::with_options(&clip.params()?, DECODER).ok()?;
        let pts = clip.pts();
        Some(Player { clip, decoder, pts, next: 0, queue: VecDeque::new(), shown: None })
    }

    pub fn clip(&self) -> &Clip {
        &self.clip
    }

    /// The frame showing `secs` into the clip (it loops); `None` when not even its first frame
    /// decodes. Going on decodes from the last frame shown; going back starts again at the top.
    pub fn frame_at(&mut self, secs: f64) -> Option<Picture> {
        let (total, _) = self.clip.timing();
        let secs = if secs.is_finite() && secs > 0.0 && total > 0.0 { secs.rem_euclid(total) } else { 0.0 };
        let target = self.clip.first.saturating_add((secs * self.clip.rate) as i64);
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
        let count = self.pts.len();
        let Some(pts) = self.pts.get(self.next).copied() else {
            let rest = if self.next == count { self.decoder.flush().unwrap_or_default() } else { Vec::new() };
            self.next = count + 1;
            let any = !rest.is_empty();
            self.queue.extend(rest);
            return any;
        };
        let index = self.next;
        self.next += 1;
        // A damaged sample is passed over: the decoder picks up again at a later key frame.
        if let Some(data) = self.clip.read(index)
            && let Ok(frames) = self.decoder.decode(&data, pts)
        {
            self.queue.extend(frames);
        }
        true
    }

    fn restart(&mut self) {
        // A decoder that can't reset is made again; failing that, the clip holds its frame.
        if self.decoder.reset().is_err()
            && let Some(params) = self.clip.params()
            && let Ok(d) = TrackDecoder::with_options(&params, DECODER)
        {
            self.decoder = d;
        }
        self.next = 0;
        self.queue.clear();
        self.shown = None;
    }
}

/// A row of a plane's samples, read as 8-bit ones.
enum Row<'a> {
    U8(&'a [u8]),
    /// Samples kept in 16 bits (as the AV1 decoder keeps even 8-bit ones), and the bits to drop.
    U16(&'a [u16], u8),
}

impl<'a> Row<'a> {
    fn of(plane: &'a Plane, y: u32) -> Option<Row<'a>> {
        match plane.row_u8(y) {
            Some(r) => Some(Row::U8(r)),
            None => Some(Row::U16(plane.row_u16(y)?, plane.bit_depth().checked_sub(8)?)),
        }
    }

    fn len(&self) -> usize {
        match self {
            Row::U8(r) => r.len(),
            Row::U16(r, _) => r.len(),
        }
    }

    fn get(&self, i: usize) -> Option<u8> {
        match self {
            Row::U8(r) => r.get(i).copied(),
            Row::U16(r, shift) => r.get(i).map(|v| u8::try_from(v >> shift).unwrap_or(u8::MAX)),
        }
    }
}

/// A frame of 8 to 16 bits as straight 8-bit RGBA, in each of the forms decoders give: Y'CbCr, gray
/// (a monochrome stream) and RGB (an AV1 4:4:4 stream with the identity matrix, say). A Y'CbCr
/// frame's colour tags pick the matrix and range; untagged pictures are taken as BT.601 below 720
/// lines and BT.709 from there, as players take them. Gray and RGB frames go by their range.
pub(crate) fn rgba(f: &VideoFrame) -> Option<Vec<u8>> {
    if !(8..=16).contains(&f.bit_depth()) {
        return None;
    }
    let fallback = if f.height() >= 720 { Matrix::Bt709 } else { Matrix::Bt601 };
    let range = if f.color.full_range { Range::Full } else { Range::Limited };
    let conv = Ycbcr8::new(Matrix::from_code(f.color.matrix).unwrap_or(fallback), range);
    // Limited-range RGB levels stretched to the full range.
    let level = |v: u8| if f.color.full_range { v } else { u8::try_from(((i32::from(v) - 16).clamp(0, 219) * 255 + 109) / 219).unwrap_or(u8::MAX) };
    let s = f.subsampling();
    let mut out = Vec::with_capacity(f.width() as usize * f.height() as usize * 4);
    for row in 0..f.height() {
        match (f.family(), f.planes()) {
            (ColorFamily::YCbCr, [y, cb, cr]) => {
                let (luma, blue, red) = (Row::of(y, row)?, Row::of(cb, row >> s.y)?, Row::of(cr, row >> s.y)?);
                for x in 0..luma.len() {
                    let c = x >> s.x;
                    let [r, g, b] = conv.ycbcr_to_rgb(luma.get(x)?, blue.get(c)?, red.get(c)?);
                    out.extend_from_slice(&[r, g, b, 255]);
                }
            }
            (ColorFamily::Gray, [y]) => {
                let luma = Row::of(y, row)?;
                for x in 0..luma.len() {
                    // Neutral chroma: the same grey under any matrix.
                    let [r, g, b] = conv.ycbcr_to_rgb(luma.get(x)?, 128, 128);
                    out.extend_from_slice(&[r, g, b, 255]);
                }
            }
            (ColorFamily::Rgb, [r, g, b]) => {
                let (r, g, b) = (Row::of(r, row)?, Row::of(g, row)?, Row::of(b, row)?);
                for x in 0..r.len() {
                    out.extend_from_slice(&[level(r.get(x)?), level(g.get(x)?), level(b.get(x)?), 255]);
                }
            }
            _ => return None,
        }
    }
    Some(out)
}

/// The first frame of the video in `bytes`; `None` for anything else.
pub fn poster(bytes: &[u8]) -> Option<Picture> {
    // Only a video is copied for the player, which keeps its bytes.
    let (movie, track) = playable(bytes)?;
    Player::new(Clip::new(Arc::new(bytes.to_vec()), movie, track))?.frame_at(0.0)
}

/// A video's sound: the timeline's audio tracks mixed to stereo at [`MIX_RATE`] and encoded, ready
/// for a container (AAC for an MP4, Opus for a WebM).
pub struct Soundtrack {
    packets: Vec<craft_audio::EncodedPacket>,
    /// AAC's AudioSpecificConfig, or Opus's `OpusHead`.
    extradata: Vec<u8>,
    /// Decoded samples before the first one of the timeline, which the container skips.
    priming: u32,
    /// Samples of the timeline the sound covers.
    frames: u64,
}

/// A timeline's encoded sound ([`Soundtrack::encode`]), `None` when no track's file can be read,
/// and the tracks (by their voice's index) not, or not all, in it, with why.
pub type Encoded = (Option<Soundtrack>, Vec<(usize, Lost)>);

/// Mixed and encoded a second at a time, so a long timeline's sound is never held unencoded.
const SOUND_BLOCK: usize = MIX_RATE as usize;
/// Samples in one Opus packet from craft-audio's encoder (20 ms at 48 kHz).
const OPUS_PACKET: u64 = 960;

impl Soundtrack {
    /// The sound of `voices` (each track with its file) over the first `duration_ms` of the
    /// timeline, as `codec` ([`CodecId::Aac`](craft_audio::CodecId::Aac) or
    /// [`CodecId::Opus`](craft_audio::CodecId::Opus)), each file decoded as the timeline reaches
    /// it; `None` when no voice's file can be read. Also the voices (by index) not, or not all, in
    /// it, and why.
    pub fn encode(voices: &[Voice], duration_ms: u32, codec: craft_audio::CodecId) -> Result<Encoded, String> {
        let mut mixer = Mixer::new(voices);
        let options = craft_audio::EncodeOptions::default();
        let mut enc = craft_audio::PacketEncoder::new(codec, &options, MIX_RATE, 2).map_err(|e| e.to_string())?;
        let frames = u64::from(duration_ms) * u64::from(MIX_RATE) / 1000;
        let mut packets = Vec::new();
        // Opus packets are whole 20 ms frames, and a WebM has no edit to cut the last one short:
        // the sound leads with as much silence as makes the stream end on a whole packet, and the
        // stream's pre-skip (and the track's CodecDelay) skips that silence with the encoder's own
        // delay, so a reader plays exactly the timeline's length. An MP4's edit list cuts AAC's.
        let lead = match codec {
            craft_audio::CodecId::Opus => (OPUS_PACKET - (u64::from(enc.priming()) + frames) % OPUS_PACKET) % OPUS_PACKET,
            _ => 0,
        };
        // Until a track's file opens, all that is mixed is silence: it is only counted, and encoded
        // once one does (or at the end, when the timeline has sound at all), so a timeline whose
        // files all fail to open encodes nothing.
        let mut silent = lead;
        let mut sounding = false;
        let mut at = 0;
        while at < frames {
            let n = (frames - at).min(SOUND_BLOCK as u64) as usize;
            let block = mixer.mix(at, n);
            sounding |= mixer.sounding();
            if !sounding {
                silent += n as u64;
            } else {
                encode_silence(&mut enc, &mut packets, &mut silent)?;
                packets.extend(encoded(&mut enc, &block, n)?);
            }
            at += n as u64;
        }
        // Files are only opened as the timeline reaches their tracks: when none could be, the
        // mixed silence is no sound at all.
        let lost = mixer.finish();
        if lost.iter().filter(|(_, why)| matches!(why, Lost::Unreadable(_))).count() == voices.len() {
            return Ok((None, lost));
        }
        encode_silence(&mut enc, &mut packets, &mut silent)?;
        packets.extend(enc.finish().map_err(|e| e.to_string())?);
        let priming = enc.priming() + lead as u32;
        let mut extradata = enc.extradata();
        if lead > 0 {
            // `OpusHead`'s pre-skip (RFC 7845 §5.1): a little-endian u16 after the magic, version and channels.
            let skip = u16::try_from(priming).map_err(|e| e.to_string())?;
            extradata.get_mut(10..12).ok_or("the Opus stream header is too short")?.copy_from_slice(&skip.to_le_bytes());
        }
        Ok((Some(Soundtrack { packets, extradata, priming, frames }), lost))
    }

    /// Samples of the encoded stream after the timeline's last one (none for Opus, whose stream
    /// is made to end on a whole packet).
    pub fn padding(&self) -> u64 {
        let coded: u64 = self.packets.iter().map(|p| u64::from(p.duration)).sum();
        coded.saturating_sub(u64::from(self.priming) + self.frames)
    }

    /// Where packet `p` is stored, in ns from the start of the encoded stream (the priming
    /// included, as a container's timestamps count it).
    fn stored_ns(p: &craft_audio::EncodedPacket) -> u64 {
        (u128::from(p.pts) * 1_000_000_000 / u128::from(MIX_RATE)) as u64
    }
}

#[cfg(test)]
thread_local! {
    /// Samples given to sound encoders on this thread, for tests that check what is encoded.
    static ENCODED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Samples given to sound encoders on this thread so far.
#[cfg(test)]
pub(crate) fn encoded_samples() -> u64 {
    ENCODED.with(std::cell::Cell::get)
}

/// The packets `enc` gives for `n` samples of stereo `planes`.
fn encoded<P: AsRef<[f32]>>(enc: &mut craft_audio::PacketEncoder, planes: &[P], n: usize) -> Result<Vec<craft_audio::EncodedPacket>, String> {
    #[cfg(test)]
    ENCODED.with(|e| e.set(e.get() + n as u64));
    enc.encode(planes, n).map_err(|e| e.to_string())
}

/// Encodes `silent` samples of silence into `packets`, a block at a time, and counts them off.
fn encode_silence(enc: &mut craft_audio::PacketEncoder, packets: &mut Vec<craft_audio::EncodedPacket>, silent: &mut u64) -> Result<(), String> {
    if *silent == 0 {
        return Ok(());
    }
    let quiet = vec![0.0f32; (*silent).min(SOUND_BLOCK as u64) as usize];
    while *silent > 0 {
        let n = (*silent).min(quiet.len() as u64) as usize;
        packets.extend(encoded(enc, &[&quiet[..n], &quiet[..n]], n)?);
        *silent -= n as u64;
    }
    Ok(())
}

/// The quality a video is written at when none is chosen, on the scale the writers take: 1 to 100,
/// a lower one compressing more, for a smaller file of the same size, length and frames. It is
/// VP9's own default, and gives H.264 its own default rate factor.
pub const DEFAULT_QUALITY: u8 = 80;

/// Keep the default CRF of 23 at quality 80. Above it, spread the remaining steps
/// up to the finest rate the encoder's level permits for this picture size and frame rate.
#[cfg(any(test, feature = "mp4-encode"))]
fn set_mp4_quality(cfg: &mut craft_video::h264::EncoderConfig, quality: u8) {
    use craft_video::h264::RateControl;
    let (q, default) = (f32::from(quality.clamp(1, 100)), f32::from(DEFAULT_QUALITY));
    let crf = if q > default {
        let finest = (0..23)
            .find(|&crf| {
                cfg.rate = RateControl::Crf(f32::from(crf));
                cfg.level_idc().is_ok()
            })
            .unwrap_or(23u8);
        23.0 - (23.0 - f32::from(finest)) * (q - default) / (100.0 - default)
    } else {
        23.0 + 28.0 * (default - q) / (default - 1.0)
    };
    cfg.rate = RateControl::Crf(crf);
}

/// A WebM being written: VP9 video of frames drawn as RGBA, at a fixed frame rate, with the
/// timeline's sound as Opus when it has one.
pub struct WebmWriter {
    encoder: craft_video::vp9::Vp9Encoder,
    mux: matroska::MkvWriter<std::io::Cursor<Vec<u8>>>,
    /// The frames' size as drawn, and as encoded (each side rounded up to even, for 4:2:0 chroma).
    drawn: (usize, usize),
    coded: (u32, u32),
    /// Nanoseconds one frame shows.
    frame_ns: u64,
    frames: u64,
    /// The sound, and how many of its packets are written: each goes in before the first frame
    /// that shows after it starts, so the file holds picture and sound side by side.
    sound: Option<(Soundtrack, usize)>,
    /// The last frame encoded (its time, whether it is a key frame, its data), written when the
    /// next one comes or at [`finish`](Self::finish), which knows how long it shows.
    held: Option<(i64, bool, Vec<u8>)>,
    /// Nanoseconds a timestamp tick lasts.
    tick_ns: u64,
    /// When the last frame stops showing: the end of the timeline, else a whole frame after it starts.
    end_ns: Option<u64>,
}

impl WebmWriter {
    /// A video of `width` × `height` frames (at most [`MAX_SIDE`] a side) at `fps` frames a second.
    pub fn new(width: u32, height: u32, fps: u32) -> Result<WebmWriter, String> {
        Self::with_sound(width, height, fps, None, DEFAULT_QUALITY)
    }

    /// [`new`](Self::new) at `quality` (1 to 100, see [`DEFAULT_QUALITY`]), the video carrying `sound` (encoded as Opus) as its second track.
    pub fn with_sound(width: u32, height: u32, fps: u32, sound: Option<Soundtrack>, quality: u8) -> Result<WebmWriter, String> {
        Self::for_timeline(width, height, fps, sound, None, quality)
    }

    /// [`with_sound`](Self::with_sound) for a timeline `millis` long (else as long as the sound,
    /// or whole frames): the last frame ends with it, cut short when it ends between frames, with
    /// or without sound.
    pub fn for_timeline(
        width: u32,
        height: u32,
        fps: u32,
        sound: Option<Soundtrack>,
        millis: Option<u64>,
        quality: u8,
    ) -> Result<WebmWriter, String> {
        if !fits(width, height) {
            return Err(format!("a {width} × {height} video is too large; videos up to {MAX_SIDE} pixels a side can be written"));
        }
        if fps == 0 {
            return Err("a video needs a frame rate".into());
        }
        let even = |n: u32| n + n % 2;
        let (w, h) = (even(width), even(height));
        let config =
            craft_video::vp9::EncoderConfig { width: w, height: h, frame_rate: f64::from(fps), quality: quality.clamp(1, 100), ..Default::default() };
        let encoder = craft_video::vp9::Vp9Encoder::new(config);
        let frame_ns = (1e9 / f64::from(fps)).round() as u64;
        let mut spec = matroska::TrackSpec::new(matroska::TrackKind::Video, "V_VP9");
        spec.video_size = Some((w, h));
        // Every frame shows this long, the last one included, so the file's duration counts it.
        spec.default_duration_ns = Some(frame_ns);
        let mut tracks = vec![spec];
        let end_ns = millis.map(|ms| ms.saturating_mul(1_000_000)).or_else(|| sound.as_ref().map(|s| s.frames * 1_000_000_000 / u64::from(MIX_RATE)));
        // One tick a frame: millisecond ticks would round 1/60 or 1/240 s, and a reader adding the
        // rounded frames up would loop early or late. Sound comes in packets of 20 ms, and the
        // last frame shows only until the timeline ends, as little as a thousandth of a frame (a
        // timeline is whole ms, a frame 1000/fps ms): then a frame is a thousand ticks, so the
        // shortest last frame is still a tick long (a cluster then holds at most 30 frames).
        let between = sound.is_some() || millis.is_some_and(|ms| ms.saturating_mul(u64::from(fps)) % 1000 != 0);
        let timestamp_scale = if between { (frame_ns / 1000).max(1) } else { frame_ns };
        if let Some(sound) = &sound {
            // A WebM can't cut a packet short (this writer has no DiscardPadding): the stream must
            // end with the timeline, as `Soundtrack::encode` makes an Opus one.
            if sound.padding() > 0 {
                return Err("the sound would play past the end of the timeline".into());
            }
            let mut opus = matroska::TrackSpec::new(matroska::TrackKind::Audio, "A_OPUS");
            opus.codec_private = sound.extradata.clone();
            opus.audio = Some((f64::from(MIX_RATE), 2, None));
            opus.codec_delay_ns = u64::from(sound.priming) * 1_000_000_000 / u64::from(MIX_RATE);
            // What a decoder plays before the point it seeks to, as the Opus mapping asks.
            opus.seek_pre_roll_ns = 80_000_000;
            tracks.push(opus);
        }
        let opts = matroska::MuxOptions { doc_type: "webm".into(), timestamp_scale, ..matroska::MuxOptions::default() };
        let mux = matroska::MkvWriter::new(std::io::Cursor::new(Vec::new()), tracks, opts).map_err(|e| e.to_string())?;
        let sound = sound.map(|s| (s, 0));
        Ok(WebmWriter {
            encoder,
            mux,
            drawn: (width as usize, height as usize),
            coded: (w, h),
            frame_ns,
            frames: 0,
            sound,
            held: None,
            tick_ns: timestamp_scale,
            end_ns,
        })
    }

    /// Writes the sound's packets that are stored before `until_ns` (all of them with `None`).
    fn write_sound(&mut self, until_ns: Option<u64>) -> Result<(), String> {
        let Some((sound, written)) = &mut self.sound else { return Ok(()) };
        let delay = u64::from(sound.priming) * 1_000_000_000 / u64::from(MIX_RATE);
        while let Some(p) = sound.packets.get(*written) {
            let stored = Soundtrack::stored_ns(p);
            if until_ns.is_some_and(|until| stored > until) {
                break;
            }
            let pts = i64::try_from(stored).map_err(|e| e.to_string())? - i64::try_from(delay).map_err(|e| e.to_string())?;
            self.mux.write_frame(1, pts, true, &p.data, None).map_err(|e| e.to_string())?;
            *written += 1;
        }
        Ok(())
    }

    /// The picture size encoded: the size asked for, each odd side one pixel larger.
    pub fn size(&self) -> (u32, u32) {
        self.coded
    }

    /// The next frame: `width` × `height` straight RGBA pixels, row by row; what isn't opaque
    /// shows over white.
    pub fn push(&mut self, rgba: &[u8]) -> Result<(), String> {
        let ((dw, dh), (w, h)) = (self.drawn, self.coded);
        if rgba.len() != dw * dh * 4 {
            return Err(format!("a frame of {} bytes isn't a {dw} × {dh} picture", rgba.len()));
        }
        // Opaque over white at the coded size, an odd last row and column repeated.
        let mut opaque = Vec::with_capacity(w as usize * h as usize * 4);
        for y in 0..h as usize {
            let row = &rgba[y.min(dh - 1) * dw * 4..][..dw * 4];
            for x in 0..w as usize {
                let p = &row[x.min(dw - 1) * 4..][..4];
                let a = u32::from(p[3]);
                let over = |c: u8| ((u32::from(c) * a + 255 * (255 - a) + 127) / 255) as u8;
                opaque.extend_from_slice(&[over(p[0]), over(p[1]), over(p[2]), 255]);
            }
        }
        // BT.709, the matrix the encoder signals in the stream, at limited range.
        let (luma, cb, cr) = craft_video::vp9::rgba_to_yuv420(&opaque, w, h, false);
        let data = self.encoder.encode_yuv420(&luma, &cb, &cr);
        // A profile 0 frame header: frame marker, profile, show_existing_frame, then frame_type (0: key).
        let key = data.first().is_some_and(|b| b & 0b0000_1100 == 0);
        let at = self.frames.saturating_mul(self.frame_ns);
        // The frame before shows a whole frame: one follows it.
        if let Some((pts, key, data)) = self.held.take() {
            self.mux.write_frame(0, pts, key, &data, Some(self.frame_ns)).map_err(|e| e.to_string())?;
        }
        self.write_sound(Some(at))?;
        self.held = Some((i64::try_from(at).map_err(|e| e.to_string())?, key, data));
        self.frames += 1;
        Ok(())
    }

    /// The finished file. The last frame shows until the timeline ends (as long as its sound, or
    /// [`for_timeline`](Self::for_timeline)'s length; a timeline between frame boundaries cuts it
    /// short), so picture and sound end together and a looping player starts both over at once.
    pub fn finish(mut self) -> Result<Vec<u8>, String> {
        if let Some((pts, key, data)) = self.held.take() {
            // At least a tick, so the block keeps a duration of its own (a reader would take a
            // frame without one for a whole frame).
            let shows =
                self.end_ns.map_or(self.frame_ns, |end| end.saturating_sub(u64::try_from(pts).unwrap_or(0)).clamp(self.tick_ns, self.frame_ns));
            self.mux.write_frame(0, pts, key, &data, Some(shows)).map_err(|e| e.to_string())?;
        }
        self.write_sound(None)?;
        Ok(self.mux.finish().map_err(|e| e.to_string())?.into_inner())
    }
}

/// Writes straight RGBA pictures, one per frame at a fixed rate, as an H.264 MP4. The stream is
/// 4:2:0 BT.709 limited range, tagged so; an MP4 has no alpha, so pictures are shown over white.
/// An odd side is coded one pixel larger, its last row or column repeated.
#[cfg(any(test, feature = "mp4-encode"))]
pub struct Mp4Encoder {
    enc: craft_video::h264::Encoder,
    packets: Vec<craft_video::h264::Packet>,
    /// The pictures' size, and the coded size (even sides).
    size: (usize, usize),
    coded: (usize, usize),
    fps: u32,
    frames: i64,
    conv: Ycbcr8,
    /// The timeline's sound (AAC), written beside the pictures.
    sound: Option<Soundtrack>,
}

#[cfg(any(test, feature = "mp4-encode"))]
impl Mp4Encoder {
    /// An encoder of `width × height` pictures (each side 1 ..= [`MAX_SIDE`]) at `fps` frames a second.
    pub fn new(width: u32, height: u32, fps: u32) -> Result<Mp4Encoder, String> {
        Self::with_sound(width, height, fps, None, DEFAULT_QUALITY)
    }

    /// [`new`](Self::new) at `quality` (1 to 100, see [`DEFAULT_QUALITY`]), the video carrying `sound` (encoded as AAC) as its second track.
    pub fn with_sound(width: u32, height: u32, fps: u32, sound: Option<Soundtrack>, quality: u8) -> Result<Mp4Encoder, String> {
        use craft_video::h264::{Encoder, EncoderConfig, PacketFormat};
        if !fits(width, height) {
            return Err(format!("a video is {width} × {height} pixels; it can be up to {MAX_SIDE} pixels a side"));
        }
        if fps == 0 {
            return Err("a video needs at least one frame a second".into());
        }
        let even = |side: u32| (side as usize).next_multiple_of(2);
        let coded = (even(width), even(height));
        let mut cfg = EncoderConfig::new(coded.0 as u32, coded.1 as u32, fps, 1);
        cfg.format = PacketFormat::LengthPrefixed;
        // No reordering: samples are written in presentation order, so the last one written is the
        // last shown, the one `finish` cuts to the video's length.
        cfg.bframes = 0;
        set_mp4_quality(&mut cfg, quality);
        let enc = Encoder::new(cfg).map_err(|e| e.to_string())?;
        let conv = Ycbcr8::new(Matrix::Bt709, Range::Limited);
        Ok(Mp4Encoder { enc, packets: Vec::new(), size: (width as usize, height as usize), coded, fps, frames: 0, conv, sound })
    }

    /// Adds the next frame: `rgba` holds `width × height` straight RGBA pixels, row by row.
    pub fn push(&mut self, rgba: &[u8]) -> Result<(), String> {
        let ((w, h), (cw, ch)) = (self.size, self.coded);
        if rgba.len() != w * h * 4 {
            return Err(format!("a frame of {w} × {h} pixels takes {} bytes, not {}", w * h * 4, rgba.len()));
        }
        // Over white, at the picture's edge for the padding.
        let px = |x: usize, y: usize| -> [u8; 3] {
            let i = (y.min(h - 1) * w + x.min(w - 1)) * 4;
            let a = u32::from(rgba[i + 3]);
            std::array::from_fn(|c| ((u32::from(rgba[i + c]) * a + 255 * (255 - a) + 127) / 255) as u8)
        };
        let (mut luma, mut blue, mut red) = (vec![0u8; cw * ch], vec![0u8; cw * ch / 4], vec![0u8; cw * ch / 4]);
        for by in (0..ch).step_by(2) {
            for bx in (0..cw).step_by(2) {
                let mut sum = [0u32; 3];
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let [r, g, b] = px(bx + dx, by + dy);
                    luma[(by + dy) * cw + bx + dx] = self.conv.rgb_to_ycbcr(r, g, b)[0];
                    sum = [sum[0] + u32::from(r), sum[1] + u32::from(g), sum[2] + u32::from(b)];
                }
                let [_, cb, cr] = self.conv.rgb_to_ycbcr(((sum[0] + 2) / 4) as u8, ((sum[1] + 2) / 4) as u8, ((sum[2] + 2) / 4) as u8);
                let c = by / 2 * (cw / 2) + bx / 2;
                (blue[c], red[c]) = (cb, cr);
            }
        }
        let frame = craft_video::h264::YuvFrame { y: &luma, u: &blue, v: &red, y_stride: cw, uv_stride: cw / 2 };
        self.packets.extend(self.enc.encode(&frame, self.frames).map_err(|e| e.to_string())?);
        self.frames += 1;
        Ok(())
    }

    /// The size of the pictures the video holds (the coded size: even sides).
    pub fn size(&self) -> (u32, u32) {
        (self.coded.0 as u32, self.coded.1 as u32)
    }

    /// The MP4 file of the frames pushed, playing for `millis`: each frame lasts one frame of the
    /// rate and the last one ends there (kept within its own frame: cut short, never lengthened
    /// past it nor shortened to nothing).
    pub fn finish(mut self, millis: u64) -> Result<Vec<u8>, String> {
        use craft_media::isobmff::{AvcConfig, Brand, Edit, Mp4Writer, SampleEntry, TrackConfig, WriteSample, WriterOptions};
        // Ticks of a frame: the track counts `fps × 1000` a second, so a millisecond is `fps` ticks.
        const FRAME: u64 = 1000;
        if self.frames == 0 {
            return Err("a video needs at least one frame".into());
        }
        self.packets.extend(self.enc.flush());
        let err = |e: &dyn std::fmt::Display| e.to_string();
        let full = self.frames as u64 * FRAME;
        let total = millis.saturating_mul(u64::from(self.fps)).clamp(full - FRAME + 1, full);
        let last = u32::try_from(total - (full - FRAME)).map_err(|e| err(&e))?;
        let avcc = AvcConfig::parse(&self.enc.avcc()).map_err(|e| err(&e))?;
        let side = |s: usize| u16::try_from(s).map_err(|e| err(&e));
        let entry = SampleEntry::avc(avcc, side(self.coded.0)?, side(self.coded.1)?);
        let mut mux = Mp4Writer::new(std::io::Cursor::new(Vec::new()), WriterOptions::new(Brand::Mp4)).map_err(|e| err(&e))?;
        let timescale = self.fps.checked_mul(FRAME as u32).ok_or("the frame rate is too high")?;
        let track = mux.add_track(TrackConfig::new(entry, timescale)).map_err(|e| err(&e))?;
        // The sound plays from its first sample after the encoder's priming, for as long as the
        // video (the movie counts milliseconds), so the padding of its last packet is not heard.
        let sound = match &self.sound {
            Some(sound) => {
                let mut cfg = TrackConfig::new(SampleEntry::aac(sound.extradata.clone(), 2, MIX_RATE), MIX_RATE);
                cfg.edits = vec![Edit { segment_duration: millis, media_time: i64::from(sound.priming), media_rate: 0x1_0000 }];
                // AAC's pre-roll: some players take the priming from the edit only with it.
                cfg.roll_distance = Some(-1);
                Some((sound, mux.add_track(cfg).map_err(|e| err(&e))?))
            }
            None => None,
        };
        let mut heard = 0;
        let count = self.packets.len();
        // Without reordering, frame n is the n-th packet: shown when it is decoded, at n frames.
        for (i, p) in self.packets.iter().enumerate() {
            // The sound that starts before this frame goes in first, so the two are side by side.
            if let Some((sound, audio)) = sound {
                let frame_at = u128::from(i as u64) * u128::from(MIX_RATE) / u128::from(self.fps);
                while let Some(a) = sound.packets.get(heard).filter(|a| u128::from(a.pts) <= frame_at + u128::from(sound.priming)) {
                    mux.write_sample(audio, WriteSample { data: &a.data, duration: a.duration, composition_offset: 0, is_sync: true })
                        .map_err(|e| err(&e))?;
                    heard += 1;
                }
            }
            let duration = if i + 1 == count { last } else { FRAME as u32 };
            mux.write_sample(track, WriteSample { data: &p.data, duration, composition_offset: 0, is_sync: p.keyframe }).map_err(|e| err(&e))?;
        }
        if let Some((sound, audio)) = sound {
            for a in &sound.packets[heard..] {
                mux.write_sample(audio, WriteSample { data: &a.data, duration: a.duration, composition_offset: 0, is_sync: true })
                    .map_err(|e| err(&e))?;
            }
        }
        Ok(mux.finish().map_err(|e| err(&e))?.into_inner())
    }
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

/// A WebM with an AV1 track of one grey 32 × 32 frame per `lumas` entry at 10 frames a second,
/// for tests. Its blocks carry no durations, as many WebM files' don't.
#[cfg(any(test, feature = "test-support"))]
pub fn test_webm(lumas: &[u8]) -> Option<Vec<u8>> {
    use craft_video::av1::{Encoder, EncoderConfig, Frame};
    const SIDE: u32 = 32;
    let mut enc = Encoder::new(EncoderConfig::new(SIDE, SIDE, 10, 1)).ok()?;
    let side = SIDE as usize;
    let chroma = vec![128u16; side * side / 4];
    let mut frames = Vec::new();
    for l in lumas {
        let y = vec![u16::from(*l); side * side];
        frames.push(enc.encode(&Frame { y: &y, u: &chroma, v: &chroma, y_stride: side, uv_stride: side / 2 }).ok()?);
    }
    test_mkv("V_AV1", enc.av1c(), (SIDE, SIDE), frames.into_iter().map(|p| (p.data, p.keyframe)))
}

/// A WebM with a VP9 track of one grey 32 × 32 frame per `lumas` entry at 10 frames a second,
/// for tests. Its blocks carry no durations.
#[cfg(any(test, feature = "test-support"))]
pub fn test_vp9_webm(lumas: &[u8]) -> Option<Vec<u8>> {
    use craft_video::vp9::{EncoderConfig, Vp9Encoder};
    const SIDE: u32 = 32;
    let mut enc = Vp9Encoder::new(EncoderConfig { width: SIDE, height: SIDE, ..EncoderConfig::default() });
    let chroma = vec![128u8; (SIDE * SIDE / 4) as usize];
    let mut frames = Vec::new();
    for l in lumas {
        let data = enc.encode_yuv420(&vec![*l; (SIDE * SIDE) as usize], &chroma, &chroma);
        // A profile 0 frame header: frame marker, profile, show_existing_frame, then frame_type (0: key).
        let key = data.first().is_some_and(|b| b & 0b0000_1100 == 0);
        frames.push((data, key));
    }
    test_mkv("V_VP9", Vec::new(), (SIDE, SIDE), frames)
}

/// A WebM with a VP8 track of one grey 32 × 32 frame per `lumas` entry at 10 frames a second,
/// each a key frame, for tests. Its blocks carry no durations.
#[cfg(any(test, feature = "test-support"))]
pub fn test_vp8_webm(lumas: &[u8]) -> Option<Vec<u8>> {
    use craft_video::vp8::{Vp8Params, encode_rgba};
    const SIDE: u32 = 32;
    let mut frames = Vec::new();
    for l in lumas {
        let rgba: Vec<u8> = std::iter::repeat_n([*l, *l, *l, 255], (SIDE * SIDE) as usize).flatten().collect();
        frames.push((encode_rgba(&rgba, SIDE, SIDE, &Vp8Params::default()).ok()?.data, true));
    }
    test_mkv("V_VP8", Vec::new(), (SIDE, SIDE), frames)
}

/// A WebM of one video track of Matroska codec `codec_id` (`V_VP9`, say), its codec private
/// data and picture size, holding `frames` (data, key frame) 100 ms apart, for tests.
#[cfg(any(test, feature = "test-support"))]
pub fn test_mkv(codec_id: &str, private: Vec<u8>, size: (u32, u32), frames: impl IntoIterator<Item = (Vec<u8>, bool)>) -> Option<Vec<u8>> {
    let mut spec = matroska::TrackSpec::new(matroska::TrackKind::Video, codec_id);
    spec.codec_private = private;
    spec.video_size = Some(size);
    let opts = matroska::MuxOptions { doc_type: "webm".into(), ..matroska::MuxOptions::default() };
    let mut mux = matroska::MkvWriter::new(std::io::Cursor::new(Vec::new()), vec![spec], opts).ok()?;
    for (i, (data, key)) in (0..).zip(frames) {
        mux.write_frame(0, i * 100_000_000, key, &data, None).ok()?;
    }
    Some(mux.finish().ok()?.into_inner())
}
