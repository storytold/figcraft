//! `motion.export {format: "mp4" | "webm"}`: a page's Motion timeline as video, H.264 in an MP4 or
//! VP9 in a WebM. Each frame is the timeline evaluated at that frame's time and drawn as a PNG
//! export of the same layers would draw it, over one area that holds every frame, so moving layers
//! stay in the picture. [`Frames`] is that step, shared by both formats.

use super::LaidOutText;
use super::smil::{export_setting, exported};
use crate::cmd::file::{backdrop_layers, drawn_layers, export_area};
use crate::params::{num, string};
use crate::{EngineError, Result, Session, bad};
use figcraft_doc::anim::motion::{self, TimelineSettings};
use figcraft_doc::{Document, ExportSetting, ExportSize, NodeId};
use figcraft_format::video::{MAX_SIDE, Mp4Encoder, WebmWriter};
use figcraft_geom::Rect;
use serde_json::{Value, json};
use std::collections::HashSet;
use std::sync::Arc;

const CMD: &str = "motion.export";
/// The most frames one video renders (a minute at 60 frames a second).
pub const MAX_FRAMES: u32 = 3600;
/// The most pixels one video renders over all its frames (about 16 seconds of 1080p at 60 frames
/// a second), so a long or huge export is refused up front instead of stalling.
pub const MAX_PIXELS: u64 = 2_000_000_000;

/// An MP4 of a page's timeline and what it holds.
pub struct Video {
    pub bytes: Vec<u8>,
    pub frames: u32,
    pub fps: u32,
    /// How long it plays: the timeline's duration.
    pub duration_ms: u32,
    /// The encoded picture's size.
    pub width: u32,
    pub height: u32,
}

pub(super) fn export(s: &mut Session, p: &Value) -> Result<Value> {
    Mp4Export::prepare(s, p)?.run()
}

/// A `motion.export {format: "mp4"}` call read on the session's thread, with a snapshot of its
/// document, so the slow part ([`Mp4Export::run`]) can run on another thread (the window's control
/// channel does) and answer what the command would have.
pub struct Mp4Export {
    doc: Arc<Document>,
    page: NodeId,
    ids: Vec<NodeId>,
    scale: f64,
    path: Option<String>,
}

impl Mp4Export {
    /// Refuses what [`Session::execute`] would before running the command.
    pub fn prepare(s: &Session, p: &Value) -> Result<Mp4Export> {
        crate::cmd::refuse_unknown_params(CMD, p)?;
        crate::board::refuse_on_board(s, CMD)?;
        let (page, ids) = exported(s, p)?;
        Ok(Mp4Export { doc: Arc::clone(&s.ds()?.doc), page, ids, scale: num(p, "scale").unwrap_or(1.0), path: string(p, "path") })
    }

    /// The video, written to `path` (under the file access roots of the thread it runs on) or
    /// returned as base64 `data`: the command's result.
    pub fn run(self) -> Result<Value> {
        let v = mp4(&self.doc, self.page, &self.ids, self.scale, &|_, _| {})?;
        let r = json!({"format": "mp4", "frames": v.frames, "fps": v.fps, "duration": v.duration_ms, "width": v.width, "height": v.height});
        deliver(self.path, &v.bytes, r)
    }

    /// Whether a command call is `motion.export` with `format: "mp4"`.
    pub fn is_call(cmd: &str, p: &Value) -> bool {
        cmd == CMD && string(p, "format").is_some_and(|f| f.trim().eq_ignore_ascii_case("mp4"))
    }
}

/// `r` with the video written to `path` (and its `path` and `bytes`), else with it as base64 `data`.
fn deliver(path: Option<String>, bytes: &[u8], mut r: Value) -> Result<Value> {
    match path {
        Some(path) => {
            crate::file_access::write(&path, bytes)?;
            r["path"] = json!(path);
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
    let mut video = Mp4Encoder::new(frames.width, frames.height, timeline.fps).map_err(EngineError::Other)?;
    for i in 0..frames.count {
        video.push(&frames.render(i)?).map_err(EngineError::Other)?;
        progress(i + 1, frames.count);
    }
    let (width, height) = video.size();
    let bytes = video.finish(u64::from(timeline.duration_ms)).map_err(EngineError::Other)?;
    Ok(Video { bytes, frames: frames.count, fps: timeline.fps, duration_ms: timeline.duration_ms, width, height })
}

pub(super) fn export_webm(s: &mut Session, p: &Value) -> Result<Value> {
    let (bytes, r) = webm(s, p)?;
    deliver(string(p, "path"), &bytes, r)
}

/// `motion.export {format: "webm"}`'s file, without writing it (`path` is not read), and what the
/// command answers about it: `{format, frames, fps, width, height, warnings}` (`warnings`: what the
/// video leaves out, the page's audio tracks).
pub fn webm(s: &Session, p: &Value) -> Result<(Vec<u8>, Value)> {
    let (page, ids) = exported(s, p)?;
    let doc = s.doc()?;
    let setting = export_setting(p, "png")?;
    // As file.export: `size` (parsed into the setting) wins over `scale`.
    let sized = p.get("size").is_some_and(|v| !v.is_null());
    let frames = Frames::new(doc, page, &ids, setting, (!sized).then(|| num(p, "scale").unwrap_or(1.0)))?;
    let fps = frames.timeline.fps;
    let encode_err = |e: String| EngineError::Other(format!("WebM export failed: {e}"));
    let mut out = WebmWriter::new(frames.width, frames.height, fps).map_err(encode_err)?;
    for i in 0..frames.count {
        out.push(&frames.render(i)?).map_err(encode_err)?;
    }
    // The size encoded: an odd side is a pixel larger than the render.
    let (width, height) = out.size();
    let bytes = out.finish().map_err(encode_err)?;
    // shortcut: the video carries pictures only; mux the page's audio tracks once craft-audio encodes Opus or Vorbis.
    let warnings: Vec<String> = match doc.node(page).map_or(0, |n| motion::audio_of(n).len()) {
        0 => Vec::new(),
        1 => vec!["the timeline's audio track is not in the video: the WebM export writes pictures only".into()],
        n => vec![format!("the timeline's {n} audio tracks are not in the video: the WebM export writes pictures only")],
    };
    let r = json!({"format": "webm", "frames": frames.count, "fps": fps, "width": width, "height": height, "warnings": warnings});
    Ok((bytes, r))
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
