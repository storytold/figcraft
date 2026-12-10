//! `motion.export {format: "json"}`: a page's Motion timeline as versioned JSON for developers.
//!
//! The file is FigCraft's own format, documented in `docs/mcp.md` (Motion as JSON): the timeline
//! settings, then every animated layer by id and name with its keyframe tracks and clips as they
//! play (hidden tracks and clips are left out). Values and easings are written out explicitly
//! rather than through the document's serde, so the format only changes with its `version`.

use crate::{Result, bad};
use figcraft_doc::anim::motion::{self, AnimProperty, AnimValue, Clip, ClipKind, ClipRepeat, Ease, Track};
use figcraft_doc::{Document, NodeId};
use figcraft_geom::Vec2;
use serde_json::{Value, json};

const CMD: &str = "motion.export";
/// Identifies the file; `version` goes up when a reader would misread a newer file.
const FORMAT: &str = "figcraft.motion";
const VERSION: u32 = 1;

/// The JSON file of `ids` (layers of `page`), or why there is nothing to export.
pub(super) fn timeline(doc: &Document, page: NodeId, node: Option<NodeId>, ids: &[NodeId]) -> Result<Value> {
    let layers: Vec<Value> = ids.iter().filter_map(|&id| layer(doc, id)).collect();
    if layers.is_empty() {
        let why = node.map_or_else(|| "nothing on this page has an animation".to_string(), |n| format!("layer {} has no animation", n.0));
        return Err(bad(CMD, format!("{why} to export: add a keyframe or a clip, or show its hidden tracks")));
    }
    let t = doc.timelines.get(&page).copied().unwrap_or_default().sanitized();
    Ok(json!({
        "format": FORMAT,
        "version": VERSION,
        "page": {"id": page.0, "name": doc.node(page).map(|p| p.name.as_str())},
        "timeline": {"duration_ms": t.duration_ms, "fps": t.fps, "loop": t.looping},
        "layers": layers,
    }))
}

/// One layer's visible tracks and clips; `None` when nothing of it plays.
fn layer(doc: &Document, id: NodeId) -> Option<Value> {
    let n = doc.node(id)?;
    let tracks: Vec<Value> = n.motion.tracks.iter().filter(|t| t.visible && !t.is_empty()).map(track).collect();
    let clips: Vec<Value> = n.motion.clips.iter().filter(|c| c.visible).map(clip).collect();
    (!tracks.is_empty() || !clips.is_empty()).then(|| json!({"id": id.0, "name": n.name, "tracks": tracks, "clips": clips}))
}

fn track(t: &Track) -> Value {
    let last = t.keys.len().saturating_sub(1);
    let keys: Vec<Value> = t
        .keys
        .iter()
        .enumerate()
        .map(|(i, k)| {
            let mut v = json!({"time_ms": k.time_ms, "value": value(&k.value)});
            // A key's easing shapes the segment to the next key, so the last one has none.
            if i < last {
                v["easing"] = easing(&k.easing);
            }
            v
        })
        .collect();
    let mut v = json!({"property": t.property.name(), "keyframes": keys});
    if matches!(t.property, AnimProperty::LineHeight | AnimProperty::LetterSpacing) {
        v["unit"] = json!(t.unit.suffix());
    }
    v
}

fn clip(c: &Clip) -> Value {
    let (from, to) = c.endpoints();
    // Rotation and opacity clips hold one number, in `.x`.
    let end = |v: Vec2| if matches!(c.kind, ClipKind::Rotation | ClipKind::Opacity) { json!(v.x) } else { vec2(v) };
    let mode = match c.mode {
        motion::ClipMode::In => "in",
        motion::ClipMode::Out => "out",
        motion::ClipMode::Custom => "custom",
    };
    json!({
        "id": c.id,
        "kind": c.kind.name(),
        "mode": mode,
        "from": end(from),
        "to": end(to),
        "delay_ms": c.delay_ms,
        "duration_ms": c.duration_ms,
        "repeat": match c.repeat {
            ClipRepeat::Once => json!(1),
            ClipRepeat::Times(n) => json!(n.max(1)),
            ClipRepeat::Infinite => json!("infinite"),
        },
        "yoyo": c.yoyo,
        "easing": easing(&c.easing),
    })
}

fn value(v: &AnimValue) -> Value {
    match v {
        AnimValue::Scalar(x) => json!(x),
        AnimValue::Vec2(p) => vec2(*p),
        AnimValue::Color(c) => json!({"r": f(c.r), "g": f(c.g), "b": f(c.b), "a": f(c.a)}),
    }
}

fn vec2(v: Vec2) -> Value {
    json!({"x": v.x, "y": v.y})
}

fn easing(e: &Ease) -> Value {
    if let Some([x1, y1, x2, y2]) = e.control_points() {
        return json!({"type": "bezier", "name": e.name(), "points": [f(x1), f(y1), f(x2), f(y2)]});
    }
    match (e.elasticity(), e.mass()) {
        (Some(elasticity), Some(mass)) => {
            let (stiffness, damping) = motion::spring_stiffness_damping(elasticity, mass, e.spring_algorithm().unwrap_or_default());
            json!({"type": "spring", "name": e.name(), "mass": f(mass), "stiffness": f(stiffness), "damping": f(damping), "elasticity": f(elasticity)})
        }
        _ => json!({"type": "hold", "name": e.name()}),
    }
}

/// An `f32` as the shortest decimal that reads back as it, not its widened binary (0.42, not
/// 0.41999998688697815).
fn f(v: f32) -> f64 {
    v.to_string().parse().unwrap_or(0.0)
}
