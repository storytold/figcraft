//! `motion.export {format: "mp4"}`: a page's Motion timeline as H.264 video. Each frame is the
//! timeline evaluated at that frame's time and drawn as a PNG export of the same layers would draw
//! it, over one area that holds every frame, so moving layers stay in the picture.

use super::LaidOutText;
use super::smil::exported;
use crate::params::{num, string};
use crate::{EngineError, Result, Session, bad};
use figcraft_doc::anim::motion;
use figcraft_doc::{Document, ExportSetting, ExportSize, NodeId};
use figcraft_format::video::{MAX_SIDE, Mp4Encoder};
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
        let mut r = json!({"format": "mp4", "frames": v.frames, "fps": v.fps, "duration": v.duration_ms, "width": v.width, "height": v.height});
        match self.path {
            Some(path) => {
                crate::file_access::write(&path, &v.bytes)?;
                r["path"] = json!(path);
                r["bytes"] = json!(v.bytes.len());
            }
            None => {
                use base64::Engine as _;
                r["data"] = json!(base64::engine::general_purpose::STANDARD.encode(&v.bytes));
            }
        }
        Ok(r)
    }

    /// Whether a command call is `motion.export` with `format: "mp4"`.
    pub fn is_call(cmd: &str, p: &Value) -> bool {
        cmd == CMD && string(p, "format").is_some_and(|f| f.trim().eq_ignore_ascii_case("mp4"))
    }
}

/// `ids` (on `page`: its top-level layers, or one layer) as an MP4 of the page's timeline at
/// `scale`; refused with the reason when nothing they show is animated or past the budgets.
/// `progress` hears (frames drawn, frames in all) after each frame.
pub fn mp4(doc: &Document, page: NodeId, ids: &[NodeId], scale: f64, progress: &dyn Fn(u32, u32)) -> Result<Video> {
    if !(scale.is_finite() && scale > 0.0 && scale <= ExportSize::MAX_SCALE) {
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
    let frames = timeline.frame_count();
    if frames > MAX_FRAMES {
        return Err(bad(
            CMD,
            format!(
                "the timeline is {frames} frames ({} ms at {} fps); a video can have up to {MAX_FRAMES}: shorten it or lower its frame rate",
                timeline.duration_ms, timeline.fps
            ),
        ));
    }
    let at = |i: u32| motion::evaluate_measured(doc, page, f64::from(timeline.frame_time_ms(i)), &LaidOutText);
    let setting = ExportSetting::default();
    // The area grows frame by frame; past a budget it is refused there, before the frames left.
    let mut area: Option<Rect> = None;
    for i in 0..frames {
        if let Some(a) = super::super::file::export_area(&at(i), ids, &setting) {
            let grown = area.map_or(a, |b| b.union(a));
            fits(grown, scale, frames)?;
            area = Some(grown);
        }
    }
    let area = area.ok_or_else(|| EngineError::Disabled(CMD.into(), "nothing to export".into()))?;
    let (w, h) = fits(area, scale, frames)?;
    let mut video = Mp4Encoder::new(w, h, timeline.fps).map_err(EngineError::Other)?;
    for i in 0..frames {
        video.push(&frame(&at(i), ids, area, scale)?).map_err(EngineError::Other)?;
        progress(i + 1, frames);
    }
    let (width, height) = video.size();
    let bytes = video.finish(u64::from(timeline.duration_ms)).map_err(EngineError::Other)?;
    Ok(Video { bytes, frames, fps: timeline.fps, duration_ms: timeline.duration_ms, width, height })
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

/// `ids` drawn over `area` in `doc` (one frame of the timeline) as straight sRGB RGBA.
fn frame(doc: &Document, ids: &[NodeId], area: Rect, scale: f64) -> Result<Vec<u8>> {
    let setting = ExportSetting::default();
    let drawn = super::super::file::drawn_layers(doc, ids, &setting);
    let page = super::super::file::backdrop_layers(doc, ids);
    let mut pix = figcraft_render::render_area_over(doc, &drawn, &page, area, scale).ok_or_else(|| EngineError::Other("render failed".into()))?;
    figcraft_render::to_srgb(&mut pix, doc.color_profile);
    Ok(figcraft_render::to_rgba8(&pix))
}
