//! `motion.export {format: "mp4"}`: a page's Motion timeline as H.264 video. Each frame is the
//! timeline evaluated at that frame's time and drawn as a PNG export of the same layers would draw
//! it, over one area that holds every frame, so moving layers stay in the picture.

use super::LaidOutText;
use super::smil::exported;
use crate::params::{num, opt_id, string};
use crate::{EngineError, Result, Session, bad};
use figcraft_doc::anim::motion;
use figcraft_doc::{Document, ExportSetting, ExportSize};
use figcraft_format::video::{MAX_SIDE, Mp4Encoder};
use serde_json::{Value, json};
use std::collections::HashSet;

const CMD: &str = "motion.export";
/// The most frames one video renders (a minute at 60 frames a second).
pub const MAX_FRAMES: u32 = 3600;
/// The most pixels one video renders over all its frames (about 16 seconds of 1080p at 60 frames
/// a second), so a long or huge export is refused up front instead of stalling.
pub const MAX_PIXELS: u64 = 2_000_000_000;

pub(super) fn export(s: &mut Session, p: &Value) -> Result<Value> {
    let (page, ids) = exported(s, p)?;
    let doc = s.doc()?;
    let scale = num(p, "scale").unwrap_or(1.0);
    if !(scale.is_finite() && scale > 0.0 && scale <= ExportSize::MAX_SCALE) {
        return Err(bad(CMD, format!("`scale` must be above 0 and at most {}", ExportSize::MAX_SCALE)));
    }
    let drawn: HashSet<_> = ids.iter().flat_map(|i| doc.subtree(*i)).collect();
    if !motion::animated_nodes(doc, page).iter().any(|i| drawn.contains(i)) {
        let what = match opt_id(CMD, p, "node")? {
            Some(n) if n != page => format!("layer {} has no animation", n.0),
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
    let area = (0..frames)
        .filter_map(|i| super::super::file::export_area(&at(i), &ids, &setting))
        .reduce(|a, b| a.union(b))
        .ok_or_else(|| EngineError::Disabled(CMD.into(), "nothing to export".into()))?;
    let (w, h) = figcraft_render::area_pixels(area, scale);
    if w > f64::from(MAX_SIDE) || h > f64::from(MAX_SIDE) {
        return Err(bad(CMD, format!("the video would be {w} × {h} pixels; it can be up to {MAX_SIDE} a side: use a smaller scale")));
    }
    let (w, h) = (w as u32, h as u32);
    let pixels = u64::from(frames) * u64::from(w) * u64::from(h);
    if pixels > MAX_PIXELS {
        return Err(bad(
            CMD,
            format!(
                "{frames} frames of {w} × {h} pixels is more than a video export renders ({MAX_PIXELS} pixels in all): use a smaller scale or a shorter timeline"
            ),
        ));
    }
    let mut video = Mp4Encoder::new(w, h, timeline.fps).map_err(EngineError::Other)?;
    for i in 0..frames {
        video.push(&frame(&at(i), &ids, area, scale)?).map_err(EngineError::Other)?;
    }
    let bytes = video.finish().map_err(EngineError::Other)?;
    let mut r = json!({
        "format": "mp4",
        "frames": frames,
        "fps": timeline.fps,
        "duration": f64::from(frames) * 1000.0 / f64::from(timeline.fps),
        "width": w,
        "height": h,
    });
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

/// `ids` drawn over `area` in `doc` (one frame of the timeline) as straight sRGB RGBA.
fn frame(doc: &Document, ids: &[figcraft_doc::NodeId], area: figcraft_geom::Rect, scale: f64) -> Result<Vec<u8>> {
    let setting = ExportSetting::default();
    let drawn = super::super::file::drawn_layers(doc, ids, &setting);
    let page = super::super::file::backdrop_layers(doc, ids);
    let mut pix = figcraft_render::render_area_over(doc, &drawn, &page, area, scale).ok_or_else(|| EngineError::Other("render failed".into()))?;
    figcraft_render::to_srgb(&mut pix, doc.color_profile);
    Ok(figcraft_render::to_rgba8(&pix))
}
