//! `motion.export {format: "webm"}`: a page's Motion timeline as a video.
//!
//! Every frame, at the timeline's frame rate, is the page as the timeline has it at that time
//! ([`motion::evaluate_measured`]), drawn by the renderer the way a raster export draws it. All
//! frames show one area: the union of what the exported layers cover over the whole timeline, so a
//! layer that moves stays in the picture. [`Frames`] is the rendering step any video format shares.

use super::LaidOutText;
use crate::cmd::file::{backdrop_layers, drawn_layers, export_area};
use crate::params::{num_or, string};
use crate::{EngineError, Result, Session, bad};
use figcraft_doc::anim::motion::{self, TimelineSettings};
use figcraft_doc::{Document, ExportSetting, ExportSize, NodeId};
use figcraft_geom::Rect;
use figcraft_render::Pixmap;
use serde_json::{Value, json};

const CMD: &str = "motion.export";
/// The most frames one video renders: a minute at 60 frames a second.
pub const MAX_FRAMES: usize = 3600;
/// The most pixels one video renders, over all its frames: about 17 seconds of 1080p at 60 frames
/// a second.
pub const MAX_PIXELS: u64 = 2_000_000_000;

/// The frames of a page's timeline, rendered one at a time.
pub struct Frames<'a> {
    doc: &'a Document,
    page: NodeId,
    ids: &'a [NodeId],
    setting: &'a ExportSetting,
    area: Rect,
    scale: f64,
    fps: u32,
    pub count: usize,
    pub width: u32,
    pub height: u32,
}

impl<'a> Frames<'a> {
    /// The timeline of `page` showing `ids` (exported with `setting`, at `scale`, else at the
    /// setting's size of the area the frames cover), when it fits the budget: at most
    /// [`MAX_FRAMES`] frames of [`figcraft_format::video::MAX_SIDE`] pixels a side, and
    /// [`MAX_PIXELS`] in all.
    pub fn new(
        doc: &'a Document,
        page: NodeId,
        ids: &'a [NodeId],
        setting: &'a ExportSetting,
        scale: Option<f64>,
        timeline: TimelineSettings,
    ) -> Result<Self> {
        let fps = timeline.fps.max(1);
        let count = (u64::from(timeline.duration_ms) * u64::from(fps)).div_ceil(1000).max(1) as usize;
        if count > MAX_FRAMES {
            return Err(bad(
                CMD,
                format!("the timeline is {count} frames long; a video holds at most {MAX_FRAMES}: lower its frame rate or shorten it"),
            ));
        }
        let mut frames = Frames { doc, page, ids, setting, area: Rect::ZERO, scale: 1.0, fps, count, width: 0, height: 0 };
        let area = (0..count).filter_map(|i| export_area(&frames.at(i), ids, setting)).reduce(|a, b| a.union(b));
        frames.area = area.ok_or_else(|| EngineError::Disabled(CMD.into(), "nothing to export".into()))?;
        // A size ("2x", "512w") applies to the whole video's area, as it does to one image's.
        let scale = scale.unwrap_or_else(|| setting.size.scale_for(frames.area.width(), frames.area.height()));
        frames.scale = scale;
        let (w, h) = figcraft_render::area_pixels(frames.area, scale);
        let max = f64::from(figcraft_format::video::MAX_SIDE);
        if w > max || h > max {
            return Err(bad(CMD, format!("a video is limited to {max} px per side; this one is {w} x {h} px. Use a smaller scale")));
        }
        if w * h * count as f64 > MAX_PIXELS as f64 {
            return Err(bad(
                CMD,
                format!(
                    "{count} frames of {w} x {h} px are more than a video renders ({MAX_PIXELS} pixels in all): use a smaller scale, a lower frame rate or a shorter timeline"
                ),
            ));
        }
        (frames.width, frames.height) = (w as u32, h as u32);
        Ok(frames)
    }

    /// The page as the timeline has it at frame `i`.
    fn at(&self, i: usize) -> Document {
        motion::evaluate_measured(self.doc, self.page, i as f64 * 1000.0 / f64::from(self.fps), &LaidOutText)
    }

    /// Frame `i`, drawn as a raster export draws it, in sRGB.
    pub fn render(&self, i: usize) -> Result<Pixmap> {
        let frame = self.at(i);
        let drawn = drawn_layers(&frame, self.ids, self.setting);
        // As in a raster export: layers on their own still read the page beneath them for a background blur.
        let backdrop = if self.setting.contents_only { backdrop_layers(&frame, self.ids) } else { Vec::new() };
        let mut pix = figcraft_render::render_area_over(&frame, &drawn, &backdrop, self.area, self.scale)
            .ok_or_else(|| EngineError::Other(format!("frame {i} failed to render")))?;
        frame.color_profile.conversion_to(figcraft_color::ColorProfile::Srgb).apply_pixels(pix.data_mut());
        Ok(pix)
    }
}

pub(super) fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let (bytes, mut r) = webm(s, p)?;
    match string(p, "path") {
        Some(path) => {
            crate::file_access::write(&path, &bytes)?;
            r["path"] = json!(path);
            r["bytes"] = json!(bytes.len());
        }
        None => {
            use base64::Engine as _;
            r["data"] = json!(base64::engine::general_purpose::STANDARD.encode(&bytes));
        }
    }
    Ok(r)
}

/// `motion.export {format: "webm"}`'s file, without writing it (`path` is not read), and what the
/// command answers about it: `{format, frames, fps, width, height, warnings}` (`warnings`: what the
/// video leaves out, the page's audio tracks).
pub fn webm(s: &Session, p: &Value) -> Result<(Vec<u8>, Value)> {
    // A build without the encoder (the browser's) refuses before anything renders.
    if let Some(why) = figcraft_format::video::no_encoder() {
        return Err(EngineError::Disabled(CMD.into(), why.into()));
    }
    let (page, ids) = super::smil::targets(s, p)?;
    let doc = s.doc()?;
    let setting = super::smil::export_setting(p, "png")?;
    // As file.export: `size` (parsed into the setting) wins over `scale`.
    let sized = p.get("size").is_some_and(|v| !v.is_null());
    let scale = (!sized).then(|| num_or(p, "scale", 1.0).clamp(0.01, ExportSize::MAX_SCALE));
    let timeline = doc.timelines.get(&page).copied().unwrap_or_default();
    let frames = Frames::new(doc, page, &ids, &setting, scale, timeline)?;
    let encode_err = |e: String| EngineError::Other(format!("WebM export failed: {e}"));
    let mut out = figcraft_format::video::WebmWriter::new(frames.width, frames.height, timeline.fps.max(1)).map_err(encode_err)?;
    for i in 0..frames.count {
        out.push(frames.render(i)?.data()).map_err(encode_err)?;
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
    let r = json!({"format": "webm", "frames": frames.count, "fps": timeline.fps.max(1), "width": width, "height": height, "warnings": warnings});
    Ok((bytes, r))
}
