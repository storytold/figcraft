//! `motion.export {format: "mp4" | "webm"}`: a page's Motion timeline as video, H.264 in an MP4 or
//! VP9 in a WebM. Each frame is the timeline evaluated at that frame's time and drawn as a PNG
//! export of the same layers would draw it, over one area that holds every frame, so moving layers
//! stay in the picture. [`Frames`] is that step, shared by both formats. The page's audio tracks
//! are mixed as the preview plays them and carried as AAC in an MP4, Opus in a WebM.

use super::LaidOutText;
use super::smil::{export_setting, exported};
use crate::cmd::file::{backdrop_layers, drawn_layers, export_area, quality_param};
use crate::params::{boolean, num, opt_id, string};
use crate::{EngineError, Result, Session, bad};
use figcraft_doc::anim::motion::{self, TimelineSettings};
use figcraft_doc::{Document, ExportSetting, ExportSize, NodeId};
use figcraft_format::audio::Voice;
use figcraft_format::video::{CodecId, DEFAULT_QUALITY, MAX_SIDE, Mp4Encoder, Soundtrack, WebmWriter};
use figcraft_geom::{Affine, Rect};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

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
    /// 1 to 100: a lower one compresses more.
    quality: u8,
    setting: ExportSetting,
    scale: Option<f64>,
    fps: Option<u32>,
    /// `nodeBox`: the layer whose box as designed every frame shows, instead of the area they all cover.
    fixed: Option<NodeId>,
    path: Option<PathBuf>,
}

impl Job {
    /// Refuses what [`Session::execute`] would before running the command.
    pub fn prepare(s: &Session, p: &Value) -> Result<Job> {
        crate::cmd::refuse_unknown_params(CMD, p)?;
        crate::board::refuse_on_board(s, CMD)?;
        let (page, ids) = exported(s, p)?;
        let webm = string(p, "format").is_some_and(|f| f.trim().eq_ignore_ascii_case("webm"));
        let quality = quality_param(CMD, p)?.unwrap_or(DEFAULT_QUALITY);
        // Both read file.export's PNG options (`contentsOnly`, `includeBoundingBox`); in a WebM, as
        // there, `size` (parsed into them) wins over `scale`.
        let setting = export_setting(p, "png")?;
        let sized = webm && p.get("size").is_some_and(|v| !v.is_null());
        let scale = (!sized).then(|| num(p, "scale").unwrap_or(1.0));
        let fps = super::export_fps(CMD, p, TimelineSettings::MAX_FPS)?;
        let doc = Arc::clone(&s.ds()?.doc);
        // A layer named itself, not a page standing for its layers.
        let fixed = match (boolean(p, "nodeBox").unwrap_or(false), opt_id(CMD, p, "node")?) {
            (false, _) => None,
            (true, Some(n)) if doc.node(n).is_some_and(|n| !n.is_page()) => Some(n),
            (true, _) => return Err(bad(CMD, "`nodeBox` needs a `node` that is a layer, not a page")),
        };
        Ok(Job { doc, page, ids, webm, quality, setting, scale, fps, fixed, path: string(p, "path").map(PathBuf::from) })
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
        // A scale always, but in a WebM given a `size`.
        let frames = Frames::new(doc, page, ids, self.setting, self.scale, self.fps, self.fixed)?;
        let v = if self.webm { webm(frames, self.quality, progress)? } else { mp4(frames, self.quality, progress)? };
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

/// `frames` (see [`Frames::new`]) as an H.264 MP4 with the page's sound as AAC. `progress` hears
/// (frames drawn, frames in all) after each frame.
pub fn mp4(frames: Frames, quality: u8, progress: &dyn Fn(u32, u32)) -> Result<Video> {
    let (doc, page) = (frames.doc, frames.page);
    let timeline = frames.timeline;
    let (sound, warnings) = soundtrack(doc, page, timeline.duration_ms, CodecId::Aac)?;
    let mut video = Mp4Encoder::with_sound(frames.width, frames.height, timeline.fps, sound, quality).map_err(EngineError::Other)?;
    for i in 0..frames.count {
        video.push(&frames.render(i)?).map_err(EngineError::Other)?;
        progress(i + 1, frames.count);
    }
    let (width, height) = video.size();
    let bytes = video.finish(u64::from(timeline.duration_ms)).map_err(EngineError::Other)?;
    Ok(Video { bytes, frames: frames.count, fps: timeline.fps, duration_ms: timeline.duration_ms, width, height, warnings })
}

/// `frames` (see [`Frames::new`]) as a VP9 WebM with the page's sound as Opus. `progress` hears
/// (frames drawn, frames in all) after each frame.
pub fn webm(frames: Frames, quality: u8, progress: &dyn Fn(u32, u32)) -> Result<Video> {
    let (doc, page) = (frames.doc, frames.page);
    let timeline = frames.timeline;
    let (sound, warnings) = soundtrack(doc, page, timeline.duration_ms, CodecId::Opus)?;
    let encode_err = |e: String| EngineError::Other(format!("WebM export failed: {e}"));
    // The last frame ends with the timeline, sound or not: at a rate it isn't whole frames at, cut short.
    let mut out = WebmWriter::for_timeline(frames.width, frames.height, timeline.fps, sound, Some(u64::from(timeline.duration_ms)), quality)
        .map_err(encode_err)?;
    for i in 0..frames.count {
        out.push(&frames.render(i)?).map_err(encode_err)?;
        progress(i + 1, frames.count);
    }
    // The size encoded: an odd side is a pixel larger than the render.
    let (width, height) = out.size();
    let bytes = out.finish().map_err(encode_err)?;
    Ok(Video { bytes, frames: frames.count, fps: timeline.fps, duration_ms: timeline.duration_ms, width, height, warnings })
}

/// The sound of `page`'s audio tracks over the first `duration_ms` of its timeline, encoded as
/// `codec`: `None` when no track plays in that time. Each track's file is decoded as the timeline
/// reaches it, so only the samples around where the tracks play are held, however long or many
/// they are. A track whose file is missing or can't be read is left out, one that stops early or
/// plays only past its file's end is kept, and each is named in the warnings.
fn soundtrack(doc: &Document, page: NodeId, duration_ms: u32, codec: CodecId) -> Result<(Option<Soundtrack>, Vec<String>)> {
    let tracks = doc.node(page).map(motion::audio_of).unwrap_or_default();
    let mut warnings = Vec::new();
    // Each track heard in the video (a track that starts at or after the end of the timeline
    // isn't), with its file.
    let voices: Vec<Voice> = tracks
        .iter()
        .filter(|t| t.start_ms < duration_ms)
        .filter_map(|track| match doc.images.get(&track.source).and_then(|i| i.bytes()) {
            Some(bytes) => Some(Voice { track: track.clone(), bytes }),
            None => {
                warnings.push(format!("the audio track {} is not in the video: the sound file is missing from this document", track.name));
                None
            }
        })
        .collect();
    if voices.is_empty() {
        return Ok((None, warnings));
    }
    let (sound, lost) =
        Soundtrack::encode(&voices, duration_ms, codec).map_err(|e| EngineError::Other(format!("the timeline's sound can't be encoded: {e}")))?;
    warnings.extend(lost.into_iter().filter_map(|(i, why)| voices.get(i).map(|v| format!("the audio track {} {why}", v.track.name))));
    Ok((sound, warnings))
}

/// The frames of a video export: `ids` through the page's timeline, one per frame of the video's
/// rate, all over one area.
pub struct Frames<'a> {
    doc: &'a Document,
    page: NodeId,
    ids: &'a [NodeId],
    setting: ExportSetting,
    area: Rect,
    scale: f64,
    /// With a fixed layer, what takes the page into its design space.
    design: Option<Affine>,
    /// The page's timeline at the video's rate: its own, or the one the export chose.
    pub timeline: TimelineSettings,
    /// How many, and their size in pixels.
    pub count: u32,
    pub width: u32,
    pub height: u32,
}

impl<'a> Frames<'a> {
    /// `ids` (on `page`: its top-level layers, or one layer) drawn with `setting` at `scale`, else
    /// at the setting's size of the area all frames cover, `fps` frames a second (else the
    /// timeline's rate). With a `fixed` layer, the area is that layer's own box as designed, its
    /// width and height upright whatever its rotation: every frame is drawn in that layer's design
    /// space, so the timeline still moves, turns and scales it there, and what leaves the box is
    /// cut off. Refused with the reason when nothing they show is animated or past the budgets.
    pub fn new(
        doc: &'a Document,
        page: NodeId,
        ids: &'a [NodeId],
        setting: ExportSetting,
        scale: Option<f64>,
        fps: Option<u32>,
        fixed: Option<NodeId>,
    ) -> Result<Self> {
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
        let mut timeline = doc.timelines.get(&page).copied().unwrap_or_default();
        // A rate chosen for the video samples the same timeline more or less often; the document keeps its own.
        timeline.fps = fps.unwrap_or(timeline.fps);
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
        let mut frames = Frames { doc, page, ids, setting, area: Rect::ZERO, scale: 1.0, design: None, timeline, count, width: 0, height: 0 };
        // A fixed layer's box as designed, in its own space, before the timeline changes it.
        let mut area = None;
        if let Some(n) = fixed {
            let world = doc.world_transform(n);
            let node = doc.node(n).filter(|_| world.determinant().abs() > 1e-12);
            let node = node.ok_or_else(|| bad(CMD, format!("layer {} has no box to export", n.0)))?;
            (area, frames.design) = (Some(node.local_rect()), Some(world.inverse()));
        }
        // Otherwise the area grows frame by frame; at a scale given, past a budget it is refused
        // there, before the frames left.
        let measured = if fixed.is_some() { 0 } else { count };
        for i in 0..measured {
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

    /// The page as the timeline has it at frame `i`; with a fixed layer, in that layer's design space.
    fn at(&self, i: u32) -> Document {
        let mut frame = motion::evaluate_measured(self.doc, self.page, f64::from(self.timeline.frame_time_ms(i)), &LaidOutText);
        if let Some(design) = self.design {
            // The page's top-level layers sit in page space: moving them all moves everything.
            for id in frame.node(self.page).map(|p| p.children.clone()).unwrap_or_default() {
                if let Some(n) = frame.node_mut(id) {
                    n.transform = design * n.transform;
                }
            }
        }
        frame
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
    use super::{CodecId, DEFAULT_QUALITY, soundtrack};
    use crate::Session;
    use base64::Engine as _;
    use serde_json::json;

    /// Two tracks playing the same part of the same file are both heard, each at its own place,
    /// whichever comes first.
    #[test]
    fn tracks_playing_the_same_part_of_a_file_are_each_heard_at_their_place() {
        // A second of silence, then a second of tone.
        let wav = base64::engine::general_purpose::STANDARD.encode(figcraft_format::audio::test_wav_after(1000, 1000, 8000));
        // The same 150 ms of the file from two places on a 500 ms timeline. From 400 ms the end of the timeline cuts the part to 100
        // ms, inside the other's; that track comes first the second time.
        for (starts, quiet) in [([0, 300], (190, 270)), ([400, 0], (190, 370))] {
            let mut s = Session::new();
            for start in starts {
                let id = s.execute("motion.audio", &json!({"data": wav})).expect("add")["id"].clone();
                s.execute("motion.audioUpdate", &json!({"id": id, "start": start, "trimIn": 1000, "trimOut": 1150})).expect("trim");
            }
            let page = s.ds().expect("doc").page;
            let (sound, warnings) = soundtrack(s.doc().expect("doc"), page, 500, CodecId::Opus).expect("a soundtrack");
            assert!(warnings.is_empty(), "{starts:?}: both tracks play: {warnings:?}");
            // Heard through a WebM of one white frame.
            let mut webm = figcraft_format::video::WebmWriter::with_sound(2, 2, 2, sound, DEFAULT_QUALITY).expect("a writer");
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

    /// Chained overlapping parts of one file, each played by its own track, are all heard: each
    /// track's file is decoded as it plays, so none is left out for the sound the others hold.
    #[test]
    fn overlapping_parts_of_one_file_are_all_heard() {
        let wav = base64::engine::general_purpose::STANDARD.encode(figcraft_format::audio::test_wav_after(1000, 1000, 8000));
        let mut s = Session::new();
        for (name, start, trim_in, trim_out) in [("First", 0, 1000, 1150), ("Second", 250, 1100, 1250), ("Third", 500, 1200, 1400)] {
            let id = s.execute("motion.audio", &json!({"data": wav, "name": name})).expect("add")["id"].clone();
            s.execute("motion.audioUpdate", &json!({"id": id, "start": start, "trimIn": trim_in, "trimOut": trim_out})).expect("trim");
        }
        let page = s.ds().expect("doc").page;
        let (sound, warnings) = soundtrack(s.doc().expect("doc"), page, 800, CodecId::Opus).expect("a soundtrack");
        assert!(warnings.is_empty(), "{warnings:?}");
        let mut webm = figcraft_format::video::WebmWriter::with_sound(2, 2, 2, sound, DEFAULT_QUALITY).expect("a writer");
        webm.push(&[255; 16]).expect("a frame");
        let heard = figcraft_format::audio::decode(&webm.finish().expect("a file"), usize::MAX, &std::sync::atomic::AtomicBool::new(false))
            .expect("its sound");
        let loudest = |from: u32, to: u32| {
            let at = |ms: u32| (ms * heard.rate / 1000) as usize;
            heard.frames[at(from)..at(to)].iter().fold(0.0f32, |m, [l, r]| m.max(l.abs()).max(r.abs()))
        };
        let (first, second, third, after) = (loudest(20, 130), loudest(270, 380), loudest(520, 680), loudest(720, 790));
        assert!(first > 0.2 && second > 0.2 && third > 0.2, "every track is heard: {first} {second} {third}");
        assert!(after < first / 10.0, "quiet after the last: {after}");
    }
}
