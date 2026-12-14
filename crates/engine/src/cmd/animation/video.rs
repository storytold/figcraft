//! `motion.export {format: "mp4" | "webm"}`: a page's Motion timeline as video, H.264 in an MP4 or
//! VP9 in a WebM. Each frame is the timeline evaluated at that frame's time and drawn as a PNG
//! export of the same layers would draw it, over one area that holds every frame, so moving layers
//! stay in the picture. [`Frames`] is that step, shared by both formats. The page's audio tracks
//! are mixed as the preview plays them and carried as AAC in an MP4, Opus in a WebM.

use super::LaidOutText;
use super::smil::{export_setting, exported};
use crate::cmd::file::{backdrop_layers, drawn_layers, export_area};
use crate::params::{num, string};
use crate::{EngineError, Result, Session, bad};
use figcraft_doc::anim::motion::{self, TimelineSettings};
use figcraft_doc::{Document, ExportSetting, ExportSize, NodeId};
use figcraft_format::audio::{self, DecodeError, Voice};
use figcraft_format::video::{CodecId, MAX_SIDE, Mp4Encoder, Soundtrack, WebmWriter};
use figcraft_geom::Rect;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

const CMD: &str = "motion.export";
/// The most frames one video renders (a minute at 60 frames a second).
pub const MAX_FRAMES: u32 = 3600;
/// The most pixels one video renders over all its frames (about 16 seconds of 1080p at 60 frames
/// a second), so a long or huge export is refused up front instead of stalling.
pub const MAX_PIXELS: u64 = 2_000_000_000;

/// A video of a page's timeline and what it holds.
pub struct Video {
    pub bytes: Vec<u8>,
    pub frames: u32,
    pub fps: u32,
    /// How long it plays: the timeline's duration.
    pub duration_ms: u32,
    /// The encoded picture's size.
    pub width: u32,
    pub height: u32,
    /// What the video leaves out: audio tracks whose files can't be read or don't fit in memory.
    pub warnings: Vec<String>,
}

pub(super) fn export(s: &mut Session, p: &Value) -> Result<Value> {
    Job::prepare(s, p)?.run(&|_, _| {})
}

/// A `motion.export {format: "mp4" | "webm"}` call read on the session's thread, with a snapshot of
/// its document, so the slow part ([`Job::run`]) can run on another thread (the window runs its own
/// exports and its control channel's there) and answer what the command would have.
pub struct Job {
    doc: Arc<Document>,
    page: NodeId,
    ids: Vec<NodeId>,
    webm: bool,
    setting: ExportSetting,
    scale: Option<f64>,
    path: Option<PathBuf>,
}

impl Job {
    /// Refuses what [`Session::execute`] would before running the command.
    pub fn prepare(s: &Session, p: &Value) -> Result<Job> {
        crate::cmd::refuse_unknown_params(CMD, p)?;
        crate::board::refuse_on_board(s, CMD)?;
        let (page, ids) = exported(s, p)?;
        let webm = string(p, "format").is_some_and(|f| f.trim().eq_ignore_ascii_case("webm"));
        // A WebM reads file.export's PNG options, and as there `size` (parsed into them) wins over `scale`.
        let (setting, sized) =
            if webm { (export_setting(p, "png")?, p.get("size").is_some_and(|v| !v.is_null())) } else { (ExportSetting::default(), false) };
        let scale = (!sized).then(|| num(p, "scale").unwrap_or(1.0));
        Ok(Job { doc: Arc::clone(&s.ds()?.doc), page, ids, webm, setting, scale, path: string(p, "path").map(PathBuf::from) })
    }

    /// The job, writing its video to `path`.
    pub fn write_to(self, path: PathBuf) -> Job {
        Job { path: Some(path), ..self }
    }

    /// The video, written to `path` (under the file access roots of the thread it runs on) or
    /// returned as base64 `data`: the command's result. `progress` hears (frames drawn, frames in
    /// all) after each frame.
    pub fn run(self, progress: &dyn Fn(u32, u32)) -> Result<Value> {
        let (doc, page, ids) = (&self.doc, self.page, &self.ids);
        let v = if self.webm {
            webm(doc, page, ids, self.setting, self.scale, progress)?
        } else {
            mp4(doc, page, ids, self.scale.unwrap_or(1.0), progress)?
        };
        let mut r = json!({"format": if self.webm { "webm" } else { "mp4" }, "frames": v.frames, "fps": v.fps, "width": v.width, "height": v.height});
        if self.webm {
            r["warnings"] = json!(v.warnings);
        } else {
            r["duration"] = json!(v.duration_ms);
            // An MP4 answers as it always has, and names a track left out only when there is one.
            if !v.warnings.is_empty() {
                r["warnings"] = json!(v.warnings);
            }
        }
        deliver(self.path, &v.bytes, r)
    }

    /// Whether a command call is `motion.export` with `format: "mp4"` or `"webm"`.
    pub fn is_call(cmd: &str, p: &Value) -> bool {
        cmd == CMD && string(p, "format").is_some_and(|f| ["mp4", "webm"].iter().any(|v| f.trim().eq_ignore_ascii_case(v)))
    }
}

/// `r` with the video written to `path` (and its `path` and `bytes`), else with it as base64 `data`.
fn deliver(path: Option<PathBuf>, bytes: &[u8], mut r: Value) -> Result<Value> {
    match path {
        Some(path) => {
            crate::file_access::write(&path, bytes)?;
            r["path"] = json!(path.to_string_lossy());
            r["bytes"] = json!(bytes.len());
        }
        None => {
            use base64::Engine as _;
            r["data"] = json!(base64::engine::general_purpose::STANDARD.encode(bytes));
        }
    }
    Ok(r)
}

/// `ids` (on `page`: its top-level layers, or one layer) as an MP4 of the page's timeline at
/// `scale`; refused with the reason when nothing they show is animated or past the budgets.
/// `progress` hears (frames drawn, frames in all) after each frame.
pub fn mp4(doc: &Document, page: NodeId, ids: &[NodeId], scale: f64, progress: &dyn Fn(u32, u32)) -> Result<Video> {
    let frames = Frames::new(doc, page, ids, ExportSetting::default(), Some(scale))?;
    let timeline = frames.timeline;
    let (sound, warnings) = soundtrack(doc, page, timeline.duration_ms, CodecId::Aac, SOUND_BUDGET_FRAMES)?;
    let mut video = Mp4Encoder::with_sound(frames.width, frames.height, timeline.fps, sound).map_err(EngineError::Other)?;
    for i in 0..frames.count {
        video.push(&frames.render(i)?).map_err(EngineError::Other)?;
        progress(i + 1, frames.count);
    }
    let (width, height) = video.size();
    let bytes = video.finish(u64::from(timeline.duration_ms)).map_err(EngineError::Other)?;
    Ok(Video { bytes, frames: frames.count, fps: timeline.fps, duration_ms: timeline.duration_ms, width, height, warnings })
}

/// `ids` (on `page`) drawn with `setting` as a VP9 WebM of the page's timeline at `scale`, else at
/// the setting's size of the area the frames cover, with the page's sound as Opus; refused as
/// [`mp4`] is. `progress` hears (frames drawn, frames in all) after each frame.
pub fn webm(doc: &Document, page: NodeId, ids: &[NodeId], setting: ExportSetting, scale: Option<f64>, progress: &dyn Fn(u32, u32)) -> Result<Video> {
    let frames = Frames::new(doc, page, ids, setting, scale)?;
    let timeline = frames.timeline;
    let (sound, warnings) = soundtrack(doc, page, timeline.duration_ms, CodecId::Opus, SOUND_BUDGET_FRAMES)?;
    let encode_err = |e: String| EngineError::Other(format!("WebM export failed: {e}"));
    let mut out = WebmWriter::with_sound(frames.width, frames.height, timeline.fps, sound).map_err(encode_err)?;
    for i in 0..frames.count {
        out.push(&frames.render(i)?).map_err(encode_err)?;
        progress(i + 1, frames.count);
    }
    // The size encoded: an odd side is a pixel larger than the render.
    let (width, height) = out.size();
    let bytes = out.finish().map_err(encode_err)?;
    Ok(Video { bytes, frames: frames.count, fps: timeline.fps, duration_ms: timeline.duration_ms, width, height, warnings })
}

/// The most decoded stereo frames an export keeps at once, across the page's sound files: as much
/// as the preview keeps (256 MiB).
const SOUND_BUDGET_FRAMES: usize = (256 << 20) / size_of::<[f32; 2]>();

/// Decoded samples of part of a sound file, and how far into the file they start (ms).
type Voiced = (Arc<audio::Sound>, f64);

/// The sound of `page`'s audio tracks over the first `duration_ms` of its timeline, encoded as
/// `codec`: `None` when no track plays in that time. Of each file, only the parts heard in the
/// video are decoded and kept, all of them within `budget` frames: the parts its tracks play,
/// those that overlap joined into one, so tracks that play the same part, or one inside
/// another's, share its samples whatever their order. When a joined part doesn't fit, each of its
/// tracks, in order, decodes only what of its own part no earlier track's holds, and plays the rest
/// from those. A track whose file can't be read, or whose part doesn't fit beside the others', is
/// left out and named in the warnings.
fn soundtrack(doc: &Document, page: NodeId, duration_ms: u32, codec: CodecId, budget: usize) -> Result<(Option<Soundtrack>, Vec<String>)> {
    let tracks = doc.node(page).map(motion::audio_of).unwrap_or_default();
    // Each track heard in the video (a track that starts at or after the end of the timeline
    // isn't), with the part of its file (ms) that plays before the timeline ends.
    let heard: Vec<(&motion::AudioTrack, u32, u32)> = tracks
        .iter()
        .filter(|t| t.start_ms < duration_ms)
        .map(|t| (t, t.trim_in_ms, t.trim_in_ms.saturating_add(t.played_ms().min(duration_ms - t.start_ms))))
        .collect();
    // The parts to decode: per file, the tracks' parts with those that overlap joined.
    let mut parts: Vec<(&str, u32, u32)> = heard.iter().map(|(t, from, to)| (t.source.as_str(), *from, *to)).collect();
    parts.sort_unstable();
    let mut joined: Vec<(&str, u32, u32)> = Vec::new();
    for (source, from, to) in parts {
        match joined.last_mut() {
            Some((s, _, end)) if *s == source && from <= *end => *end = (*end).max(to),
            _ => joined.push((source, from, to)),
        }
    }
    // Whether each joined part was decoded whole (or why not), tried when a track first needs it.
    let mut tried: Vec<Option<std::result::Result<(), DecodeError>>> = vec![None; joined.len()];
    // The parts of files decoded so far (ms): whole joined parts, or, where those don't fit, the
    // pieces of tracks' parts that no earlier piece holds.
    let mut pieces: Vec<(&str, u32, u32, Voiced)> = Vec::new();
    let (mut voices, mut warnings) = (Vec::new(), Vec::new());
    let mut room = budget;
    // `from` to `to` ms of `source`, decoded within what `room` has left, which it then takes; of
    // those frames, `shared` (at the ends) are held by pieces next to it already and aren't charged.
    let decode = |room: &mut usize, source: &str, from: u32, to: u32, shared: usize| -> std::result::Result<Voiced, DecodeError> {
        let missing = || DecodeError::Unreadable("the sound file is missing from this document".into());
        let bytes = doc.images.get(source).and_then(|i| i.bytes()).ok_or_else(missing)?;
        let (sound, from_ms) = audio::decode_range(&bytes, from, to, room.saturating_add(shared), &AtomicBool::new(false))?;
        *room -= sound.frames.len().saturating_sub(shared).min(*room);
        Ok((Arc::new(sound), from_ms))
    };
    for (track, from, to) in heard {
        let source = track.source.as_str();
        let Some(i) = joined.iter().position(|(s, f, t)| *s == source && *f <= from && to <= *t) else { continue };
        let (_, part_from, part_to) = joined[i];
        let whole = tried[i].get_or_insert_with(|| {
            let voiced = decode(&mut room, source, part_from, part_to, 0)?;
            pieces.push((source, part_from, part_to, voiced));
            Ok(())
        });
        if let Err(why) = whole
            && *why != DecodeError::TooBig
        {
            warnings.push(format!("the audio track {} is not in the video: {why}", track.name));
            continue;
        }
        // The track's part, piece by piece: from what is decoded already, and what isn't, decoded
        // now; none of it kept when a piece doesn't fit.
        let (kept, left) = (pieces.len(), room);
        let mut segments = Vec::new();
        let mut at = from;
        let mut failed = None;
        while at < to {
            let held = pieces.iter().filter(|(s, f, t, _)| *s == source && *f <= at && at < *t).max_by_key(|(.., t, _)| *t);
            if let Some((_, _, t, voiced)) = held {
                let end = (*t).min(to);
                segments.push((at, end, voiced.clone()));
                at = end;
                continue;
            }
            let end = pieces.iter().filter(|(s, f, ..)| *s == source && at < *f).map(|(_, f, ..)| *f).fold(to, u32::min);
            // A piece holds the frame at its end ms too: one ending at `at`, or starting at `end`,
            // already holds this gap's first or last frame.
            let next_to = |ms: u32, of: fn(&(&str, u32, u32, Voiced)) -> u32| pieces.iter().any(|p| p.0 == source && of(p) == ms);
            let shared = usize::from(next_to(at, |p| p.2)) + usize::from(next_to(end, |p| p.1));
            match decode(&mut room, source, at, end, shared) {
                Ok(voiced) => pieces.push((source, at, end, voiced)),
                Err(why) => {
                    failed = Some(why);
                    break;
                }
            }
        }
        if let Some(why) = failed {
            pieces.truncate(kept);
            room = left;
            warnings.push(format!("the audio track {} is not in the video: {why}", track.name));
            continue;
        }
        for (a, b, (sound, from_ms)) in segments {
            let part = motion::AudioTrack { start_ms: track.start_ms + (a - track.trim_in_ms), trim_in_ms: a, trim_out_ms: b, ..track.clone() };
            voices.push(Voice { track: part, sound, from_ms });
        }
    }
    if voices.is_empty() {
        return Ok((None, warnings));
    }
    let sound =
        Soundtrack::encode(&voices, duration_ms, codec).map_err(|e| EngineError::Other(format!("the timeline's sound can't be encoded: {e}")))?;
    Ok((Some(sound), warnings))
}

/// The frames of a video export: `ids` through the page's timeline, one per frame of its rate,
/// all over one area.
pub struct Frames<'a> {
    doc: &'a Document,
    page: NodeId,
    ids: &'a [NodeId],
    setting: ExportSetting,
    area: Rect,
    scale: f64,
    pub timeline: TimelineSettings,
    /// How many, and their size in pixels.
    pub count: u32,
    pub width: u32,
    pub height: u32,
}

impl<'a> Frames<'a> {
    /// `ids` (on `page`: its top-level layers, or one layer) drawn with `setting` at `scale`, else
    /// at the setting's size of the area all frames cover; refused with the reason when nothing
    /// they show is animated or past the budgets.
    pub fn new(doc: &'a Document, page: NodeId, ids: &'a [NodeId], setting: ExportSetting, scale: Option<f64>) -> Result<Self> {
        if let Some(scale) = scale
            && !(scale.is_finite() && scale > 0.0 && scale <= ExportSize::MAX_SCALE)
        {
            return Err(bad(CMD, format!("`scale` must be above 0 and at most {}", ExportSize::MAX_SCALE)));
        }
        // What they show moves with them, and with the frames and groups they sit in.
        let shown: HashSet<NodeId> = ids.iter().flat_map(|i| doc.subtree(*i).into_iter().chain(doc.ancestors(*i))).collect();
        if !motion::animated_nodes(doc, page).iter().any(|i| shown.contains(i)) {
            let what = match ids {
                [n] if doc.node(page).is_some_and(|pg| pg.children != [*n]) => format!("layer {} has no animation", n.0),
                _ => "nothing on this page has an animation".to_string(),
            };
            return Err(bad(CMD, format!("{what}: add keyframes or an animation clip on the timeline first")));
        }
        let timeline = doc.timelines.get(&page).copied().unwrap_or_default();
        let count = timeline.frame_count();
        if count > MAX_FRAMES {
            return Err(bad(
                CMD,
                format!(
                    "the timeline is {count} frames ({} ms at {} fps); a video can have up to {MAX_FRAMES}: shorten it or lower its frame rate",
                    timeline.duration_ms, timeline.fps
                ),
            ));
        }
        let mut frames = Frames { doc, page, ids, setting, area: Rect::ZERO, scale: 1.0, timeline, count, width: 0, height: 0 };
        // The area grows frame by frame; at a scale given, past a budget it is refused there, before
        // the frames left.
        let mut area: Option<Rect> = None;
        for i in 0..count {
            if let Some(a) = export_area(&frames.at(i), ids, &frames.setting) {
                let grown = area.map_or(a, |b| b.union(a));
                if let Some(scale) = scale {
                    fits(grown, scale, count)?;
                }
                area = Some(grown);
            }
        }
        frames.area = area.ok_or_else(|| EngineError::Disabled(CMD.into(), "nothing to export".into()))?;
        // A size ("2x", "512w") applies to the whole video's area, as it does to one image's.
        frames.scale = scale.unwrap_or_else(|| frames.setting.size.scale_for(frames.area.width(), frames.area.height()));
        (frames.width, frames.height) = fits(frames.area, frames.scale, count)?;
        Ok(frames)
    }

    /// The page as the timeline has it at frame `i`.
    fn at(&self, i: u32) -> Document {
        motion::evaluate_measured(self.doc, self.page, f64::from(self.timeline.frame_time_ms(i)), &LaidOutText)
    }

    /// Frame `i`, drawn as a raster export draws it, as straight sRGB RGBA.
    pub fn render(&self, i: u32) -> Result<Vec<u8>> {
        let frame = self.at(i);
        let drawn = drawn_layers(&frame, self.ids, &self.setting);
        // As in a raster export: layers on their own still read the page beneath them for a background blur.
        let backdrop = if self.setting.contents_only { backdrop_layers(&frame, self.ids) } else { Vec::new() };
        let mut pix = figcraft_render::render_area_over(&frame, &drawn, &backdrop, self.area, self.scale)
            .ok_or_else(|| EngineError::Other(format!("frame {i} failed to render")))?;
        figcraft_render::to_srgb(&mut pix, frame.color_profile);
        Ok(figcraft_render::to_rgba8(&pix))
    }
}

/// `area`'s pixel size at `scale`, when a side and all `frames` of it are within the budgets.
fn fits(area: Rect, scale: f64, frames: u32) -> Result<(u32, u32)> {
    let (w, h) = figcraft_render::area_pixels(area, scale);
    if w > f64::from(MAX_SIDE) || h > f64::from(MAX_SIDE) {
        return Err(bad(CMD, format!("the video would be {w} × {h} pixels; it can be up to {MAX_SIDE} a side: use a smaller scale")));
    }
    let (w, h) = (w as u32, h as u32);
    // Counted as encoded: an odd side is coded one pixel larger.
    let coded = |side: u32| u64::from(side.next_multiple_of(2));
    if u64::from(frames) * coded(w) * coded(h) > MAX_PIXELS {
        return Err(bad(
            CMD,
            format!(
                "{frames} frames of {w} × {h} pixels is more than a video export renders ({MAX_PIXELS} pixels in all): use a smaller scale or a shorter timeline"
            ),
        ));
    }
    Ok((w, h))
}

#[cfg(test)]
mod tests {
    use super::{CodecId, soundtrack};
    use crate::Session;
    use base64::Engine as _;
    use serde_json::json;

    /// Two tracks whose whole files don't fit the budget together both play when the parts the
    /// video hears do: only those are kept.
    #[test]
    fn trimmed_tracks_of_long_files_fit_the_budget_by_what_they_play() {
        let mut s = Session::new();
        // Two different 2 s files at 8000 frames a second: 32000 frames together.
        for ms in [2000, 2001] {
            let wav = base64::engine::general_purpose::STANDARD.encode(figcraft_format::audio::test_wav(ms, 8000));
            let id = s.execute("motion.audio", &json!({"data": wav})).expect("add")["id"].clone();
            s.execute("motion.audioUpdate", &json!({"id": id, "start": 0, "trimIn": 1000, "trimOut": 1200})).expect("trim");
        }
        let page = s.ds().expect("doc").page;
        let doc = s.doc().expect("doc");
        let (sound, warnings) = soundtrack(doc, page, 500, CodecId::Opus, 20_000).expect("a soundtrack");
        assert!(sound.is_some() && warnings.is_empty(), "both tracks play: {warnings:?}");
        // A budget below the two parts leaves one out, named.
        let (_, warnings) = soundtrack(doc, page, 500, CodecId::Opus, 2_000).expect("a soundtrack");
        assert_eq!(warnings.len(), 1, "{warnings:?}");
    }

    /// Two tracks playing the same part of the same file share one decoding: both are heard, at
    /// their own places, within a budget that holds that part once.
    #[test]
    fn tracks_playing_the_same_part_of_a_file_share_its_samples() {
        // A second of silence, then a second of tone.
        let wav = base64::engine::general_purpose::STANDARD.encode(figcraft_format::audio::test_wav_after(1000, 1000, 8000));
        // The same 150 ms of the file (1201 frames: the budget holds it once, not twice) from two
        // places on a 500 ms timeline. From 400 ms the end of the timeline cuts the part to 100
        // ms, inside the other's; that track comes first the second time.
        for (starts, quiet) in [([0, 300], (190, 270)), ([400, 0], (190, 370))] {
            let mut s = Session::new();
            for start in starts {
                let id = s.execute("motion.audio", &json!({"data": wav})).expect("add")["id"].clone();
                s.execute("motion.audioUpdate", &json!({"id": id, "start": start, "trimIn": 1000, "trimOut": 1150})).expect("trim");
            }
            let page = s.ds().expect("doc").page;
            let (sound, warnings) = soundtrack(s.doc().expect("doc"), page, 500, CodecId::Opus, 2_000).expect("a soundtrack");
            assert!(warnings.is_empty(), "{starts:?}: both tracks play: {warnings:?}");
            // Heard through a WebM of one white frame.
            let mut webm = figcraft_format::video::WebmWriter::with_sound(2, 2, 2, sound).expect("a writer");
            webm.push(&[255; 16]).expect("a frame");
            let bytes = webm.finish().expect("a file");
            let heard = figcraft_format::audio::decode(&bytes, usize::MAX, &std::sync::atomic::AtomicBool::new(false)).expect("its sound");
            let loudest = |from: u32, to: u32| {
                let at = |ms: u32| (ms * heard.rate / 1000) as usize;
                heard.frames[at(from)..at(to)].iter().fold(0.0f32, |m, [l, r]| m.max(l.abs()).max(r.abs()))
            };
            let at = |start: u32| loudest(start + 20, start + 90);
            let (first, second, between) = (at(starts[0]), at(starts[1]), loudest(quiet.0, quiet.1));
            assert!(first > 0.2 && second > 0.2, "{starts:?}: both tracks are heard: {first} {second}");
            assert!(between < first / 10.0, "{starts:?}: quiet between them: {between}");
        }
    }

    /// Overlapping parts of one file that don't fit the budget together: the track that fits alone
    /// still plays, and only the other is left out.
    #[test]
    fn a_track_that_fits_alone_plays_when_the_joined_part_does_not() {
        let wav = base64::engine::general_purpose::STANDARD.encode(figcraft_format::audio::test_wav_after(1000, 1000, 8000));
        let mut s = Session::new();
        // 150 ms each (1201 frames), overlapping by 50 ms: 2001 frames joined, past the budget.
        for (name, start, trim_in) in [("First", 0, 1000), ("Second", 300, 1100)] {
            let id = s.execute("motion.audio", &json!({"data": wav, "name": name})).expect("add")["id"].clone();
            s.execute("motion.audioUpdate", &json!({"id": id, "start": start, "trimIn": trim_in, "trimOut": trim_in + 150})).expect("trim");
        }
        let page = s.ds().expect("doc").page;
        let (sound, warnings) = soundtrack(s.doc().expect("doc"), page, 500, CodecId::Opus, 1_500).expect("a soundtrack");
        assert!(warnings.len() == 1 && warnings[0].contains("Second") && !warnings[0].contains("First"), "{warnings:?}");
        let mut webm = figcraft_format::video::WebmWriter::with_sound(2, 2, 2, sound).expect("a writer");
        webm.push(&[255; 16]).expect("a frame");
        let heard = figcraft_format::audio::decode(&webm.finish().expect("a file"), usize::MAX, &std::sync::atomic::AtomicBool::new(false))
            .expect("its sound");
        let loudest = |from: u32, to: u32| {
            let at = |ms: u32| (ms * heard.rate / 1000) as usize;
            heard.frames[at(from)..at(to)].iter().fold(0.0f32, |m, [l, r]| m.max(l.abs()).max(r.abs()))
        };
        let (first, second) = (loudest(20, 90), loudest(320, 390));
        assert!(first > 0.2, "the track that fits is heard: {first}");
        assert!(second < first / 10.0, "the one left out is not: {second}");
    }

    /// A track whose part overlaps an earlier one's is charged only for the samples the earlier
    /// one doesn't hold: three chained parts of one file past the budget keep the two that fit.
    #[test]
    fn overlapping_tracks_are_charged_only_for_what_they_add() {
        let wav = base64::engine::general_purpose::STANDARD.encode(figcraft_format::audio::test_wav_after(1000, 1000, 8000));
        let mut s = Session::new();
        // 1201, then 800 more, then 1200 more frames: 3201 joined. The first two hold 2001 frames
        // together, the whole budget; the second track's part would charge 1201 on its own, and
        // its tail 801 if the frame at 1150 ms, which the first's part holds, were counted twice.
        for (name, start, trim_in, trim_out) in [("First", 0, 1000, 1150), ("Second", 250, 1100, 1250), ("Third", 500, 1200, 1400)] {
            let id = s.execute("motion.audio", &json!({"data": wav, "name": name})).expect("add")["id"].clone();
            s.execute("motion.audioUpdate", &json!({"id": id, "start": start, "trimIn": trim_in, "trimOut": trim_out})).expect("trim");
        }
        let page = s.ds().expect("doc").page;
        let (sound, warnings) = soundtrack(s.doc().expect("doc"), page, 800, CodecId::Opus, 2_001).expect("a soundtrack");
        assert!(warnings.len() == 1 && warnings[0].contains("Third"), "{warnings:?}");
        let mut webm = figcraft_format::video::WebmWriter::with_sound(2, 2, 2, sound).expect("a writer");
        webm.push(&[255; 16]).expect("a frame");
        let heard = figcraft_format::audio::decode(&webm.finish().expect("a file"), usize::MAX, &std::sync::atomic::AtomicBool::new(false))
            .expect("its sound");
        let loudest = |from: u32, to: u32| {
            let at = |ms: u32| (ms * heard.rate / 1000) as usize;
            heard.frames[at(from)..at(to)].iter().fold(0.0f32, |m, [l, r]| m.max(l.abs()).max(r.abs()))
        };
        // The second track plays from the first's samples for 50 ms, then from its own.
        let (first, shared, own, third) = (loudest(20, 130), loudest(260, 295), loudest(310, 390), loudest(520, 680));
        assert!(first > 0.2, "the first track is heard: {first}");
        assert!(shared > 0.2 && own > 0.2, "both halves of the second track are heard: {shared} {own}");
        assert!(third < first / 10.0, "the one left out is not: {third}");
    }
}
