//! Vectorize (`image.vectorize`): a layer's image fills traced into filled vector layers, one per
//! colour, grouped in the layer's place ([`figcraft_pathops::trace`]).

use figcraft_color::{Color, Paint, PaintKind};
use figcraft_doc::{Document, Node, NodeId, NodeKind, VectorNetwork};
use figcraft_geom::{Affine, BezPath, Rect, Shape};
use figcraft_pathops::trace::{TraceOptions, trace};
use serde_json::{Value, json};

use crate::params::{boolean, get, num, req_targets};
use crate::{EngineError, Result, Session, bad};

const CMD: &str = "image.vectorize";
/// The most colours a trace takes.
const MAX_COLORS: u64 = 32;

/// The trace's settings in `p`: how many colours, and how fine (0..1).
fn options(p: &Value) -> Result<(usize, f64)> {
    let colors = match get(p, "colors") {
        None | Some(Value::Null) => 8,
        Some(v) => {
            v.as_u64().filter(|n| (1..=MAX_COLORS).contains(n)).ok_or_else(|| bad(CMD, format!("colors: a whole number from 1 to {MAX_COLORS}")))?
        }
    };
    let detail = match get(p, "detail") {
        None | Some(Value::Null) => 0.5,
        Some(_) => num(p, "detail").filter(|d| (0.0..=1.0).contains(d)).ok_or_else(|| bad(CMD, "detail: a number from 0 to 1"))?,
    };
    Ok((colors as usize, detail))
}

pub fn vectorize(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = req_targets(CMD, s, p)?;
    let (colors, detail) = options(p)?;
    let keep = boolean(p, "keepOriginal").unwrap_or(false);
    let doc = s.doc()?;
    if let Some(n) = ids.iter().filter_map(|i| doc.node(*i)).find(|n| super::top_image_fill(n).is_none()) {
        return Err(EngineError::Disabled(CMD.into(), format!("“{}” has no image fill to vectorize", n.name)));
    }
    let mut groups = Vec::new();
    for id in ids {
        let shapes = traced(s.doc()?, id, colors, detail)?;
        let doc = s.doc_mut()?;
        let original = doc.get(id)?.clone();
        let parent = original.parent.ok_or_else(|| bad(CMD, "can't vectorize a page"))?;
        let index = doc.index_in_parent(id).map(|i| i + 1);
        let mut layers = Vec::new();
        for (path, paint) in shapes {
            let bb = path.bounding_box();
            let mut net = VectorNetwork::from_path(&path);
            net.translate(-bb.x0, -bb.y0);
            let vid = doc.alloc_id();
            let mut v = Node::new(vid, NodeKind::Vector { network: net.into() }, doc.next_name("Vector"), bb.width(), bb.height());
            v.transform = original.transform * Affine::translate((bb.x0, bb.y0));
            v.fills = vec![paint];
            doc.insert(v, parent, index.map(|i| i + layers.len()))?;
            layers.push(vid);
        }
        if layers.is_empty() {
            return Err(EngineError::Disabled(CMD.into(), format!("“{}” has nothing opaque to trace", original.name)));
        }
        let group = crate::cmd::structure::group(s, &layers, &original.name)?;
        let doc = s.doc_mut()?;
        if keep {
            doc.get_mut(id)?.visible = false;
        } else {
            doc.remove(id)?;
        }
        groups.push(group);
    }
    s.set_selection(groups.clone());
    Ok(json!({"ids": groups}))
}

/// What a layer's fills draw in: its own shape, or its box for frames and the like.
fn shape_kind(k: &NodeKind) -> NodeKind {
    match k {
        NodeKind::Ellipse { .. } | NodeKind::Polygon { .. } | NodeKind::Star { .. } | NodeKind::Vector { .. } | NodeKind::Text(_) => k.clone(),
        _ => NodeKind::Rectangle,
    }
}

/// The shapes `id`'s image fills trace into, in its own coordinates, bottom first, with their fills.
fn traced(doc: &Document, id: NodeId, colors: usize, detail: f64) -> Result<Vec<(BezPath, Paint)>> {
    let n = doc.get(id)?;
    // The layer alone in its own box, as its image fills draw it: no strokes, effects or opacity.
    let mut scratch = Document::new("");
    scratch.color_profile = doc.color_profile;
    let page = scratch.first_page().ok_or_else(|| bad(CMD, "no page to trace on"))?;
    let mut copy = Node::new(scratch.alloc_id(), shape_kind(&n.kind), "", n.width, n.height);
    copy.corners = n.corners;
    copy.fills = n.fills.iter().filter(|f| f.visible && matches!(f.kind, PaintKind::Image(_))).cloned().collect();
    for f in &copy.fills {
        if let PaintKind::Image(img) = &f.kind {
            for hash in img.assets() {
                if let Some(data) = doc.images.get(hash) {
                    scratch.images.insert(hash.to_owned(), data.clone());
                }
            }
        }
    }
    // The image's own pixels, at most: past them the trace would follow each enlarged pixel's steps.
    let native = copy
        .fills
        .iter()
        .filter_map(|f| {
            let PaintKind::Image(img) = &f.kind else { return None };
            let data = doc.images.get(doc.rendered_image(img).0)?;
            Some(data.width.max(data.height))
        })
        .max()
        .unwrap_or(0);
    let cid = scratch.insert(copy, page, None)?;
    // Finer detail: more pixels, smaller specks kept, outlines held closer to the pixels.
    let side = (256.0 + 768.0 * detail).min(f64::from(native.max(64)));
    let scale = side / n.width.max(n.height).max(1e-9);
    let pix = figcraft_render::render_area(&scratch, &[cid], Rect::new(0.0, 0.0, n.width, n.height), scale)
        .ok_or_else(|| bad(CMD, "the layer is too large or too small to trace"))?;
    let opts = TraceOptions { colors, speckle: (24.0 - 22.0 * detail).round() as usize, tolerance: 2.0 - detail };
    let back = Affine::scale(1.0 / scale);
    Ok(trace(pix.data(), pix.width() as usize, pix.height() as usize, &opts)
        .into_iter()
        .map(|t| {
            let [r, g, b] = t.rgb;
            (back * t.path, Paint::solid(Color::from_rgba8(r, g, b, (t.opacity * 255.0).round() as u8)))
        })
        .collect())
}
