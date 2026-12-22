//! Images on mind map nodes: a node's frame holds a picture above its text. The frame's auto layout
//! stacks the two, so the node's box (and with it the map's layout) takes the picture's room.

use figcraft_color::{ImageScaleMode, Paint};
use figcraft_doc::{BoardItem, CrossAlign, Document, LayoutMode, Node, NodeId, NodeKind};
use serde_json::{Value, json};

use figcraft_geom::Point;

use super::{Grow, branches, child_side, map_root, shift, target};
use crate::EngineError;
use crate::boards::board::{Result, Session, bad, id, is_board, require, string, text_of};

/// The longest side of a node's picture; a smaller one keeps its own size.
pub const MIND_IMAGE_MAX: f64 = 240.0;
/// The room between a node's picture and its text.
const MIND_IMAGE_GAP: f64 = 8.0;
/// The rounding of a picture's corners.
const MIND_IMAGE_RADIUS: f64 = 8.0;

/// What marks the rectangle `board.mindMapImage` made as its node's picture (saved and synced with
/// the layer), so a layer someone put in the node's frame is never taken for it.
const MIND_IMAGE_KEY: &str = "figcraft.mindImage";

/// The picture on mind map node `node`: the marked rectangle in its frame.
pub fn mind_image_of(doc: &Document, node: NodeId) -> Option<NodeId> {
    let n = doc.node(node).filter(|n| matches!(n.board, Some(BoardItem::MindNode { .. })))?;
    n.children
        .iter()
        .copied()
        .find(|c| doc.node(*c).is_some_and(|k| matches!(k.kind, NodeKind::Rectangle) && k.plugin_data.contains_key(MIND_IMAGE_KEY)))
}

/// The mind map node a command works on: `id`, else the selected or edited one.
fn node_param(cmd: &str, s: &Session, p: &Value) -> Result<NodeId> {
    let node = id(p, "id").or_else(|| target(s)).ok_or_else(|| EngineError::Disabled(cmd.into(), "select a mind map node first".into()))?;
    if !matches!(s.doc()?.get(node)?.board, Some(BoardItem::MindNode { .. })) {
        return Err(bad(cmd, "that isn't a mind map node"));
    }
    Ok(node)
}

/// The picture's hash and pixel size: `image`, a picture the document already holds, or the
/// `data` or `path` of a file, which is checked to decode and added to the document.
fn picture(cmd: &str, doc: &mut Document, p: &Value) -> Result<(String, u32, u32, f64)> {
    if let Some(hash) = string(p, "image") {
        let data = doc.images.get(&hash).ok_or_else(|| bad(cmd, "`image` names no image of this file"))?;
        let density = data.bytes().map_or(1.0, |b| figcraft_format::pixel_density(&b));
        let (w, h) = (data.width, data.height);
        return Ok((hash, w, h, density));
    }
    let bytes = crate::cmd::create::image_bytes(cmd, p)?;
    let density = figcraft_format::pixel_density(&bytes);
    let (hash, w, h) = crate::cmd::create::add_readable_image(doc, bytes).map_err(EngineError::Other)?;
    Ok((hash, w, h, density))
}

/// `board.mindMapImage`: the node shows the picture above its text, in place of the one it had.
pub(in crate::boards::board) fn mind_map_image(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.mindMapImage";
    require(s, cmd)?;
    let node = node_param(cmd, s, p)?;
    // Typing ends first, as it does for a new topic: the text stays as typed.
    if s.ds()?.text_edit.is_some() {
        crate::textedit::end(s)?;
    }
    let doc = s.doc_mut()?;
    let (hash, iw, ih, density) = picture(cmd, doc, p)?;
    let (w, h) = figcraft_format::placed_size(iw, ih, density, MIND_IMAGE_MAX);
    let (w, h) = (w.max(1.0), h.max(1.0));
    keep_middle(doc, node, h + MIND_IMAGE_GAP);
    let image = match mind_image_of(doc, node) {
        Some(old) => {
            let n = doc.get_mut(old)?;
            n.fills = vec![Paint::image(hash.clone(), ImageScaleMode::Fill)];
            n.width = w;
            n.height = h;
            old
        }
        None => {
            let pic = doc.alloc_id();
            let mut n = Node::new(pic, NodeKind::Rectangle, "Image", w, h);
            n.fills = vec![Paint::image(hash.clone(), ImageScaleMode::Fill)];
            n.corners.radii = [MIND_IMAGE_RADIUS; 4];
            n.plugin_data.insert(MIND_IMAGE_KEY.into(), "1".into());
            doc.insert(n, node, Some(0))?;
            pic
        }
    };
    // The frame stacks the picture over the text, both centred on it.
    if let Some(layout) = doc.get_mut(node)?.layout.as_mut() {
        layout.mode = LayoutMode::Vertical;
        layout.gap = MIND_IMAGE_GAP;
        layout.cross_align = CrossAlign::Center;
    }
    Ok(json!({"id": node, "image": image, "hash": hash, "width": w, "height": h}))
}

/// `board.mindMapRemoveImage`: the node is its text alone again.
pub(in crate::boards::board) fn mind_map_remove_image(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.mindMapRemoveImage";
    require(s, cmd)?;
    let node = node_param(cmd, s, p)?;
    let doc = s.doc_mut()?;
    let image = mind_image_of(doc, node).ok_or_else(|| EngineError::Disabled(cmd.into(), "that node has no image".into()))?;
    keep_middle(doc, node, 0.0);
    doc.remove(image)?;
    if let Some(layout) = doc.get_mut(node)?.layout.as_mut() {
        layout.mode = LayoutMode::Horizontal;
        layout.gap = 0.0;
        layout.cross_align = CrossAlign::Min;
    }
    Ok(json!({"id": node, "removed": image}))
}

/// Before node `node`'s picture changes: the node moves so that its middle stays where it is once it
/// holds `room` above its text (a picture and its gap; 0 for none). Siblings on a side are ordered
/// by their middles and a frame grows from its top, so a node growing downward could pass the next
/// one. An org chart orders them by their left edges, which a picture doesn't move.
fn keep_middle(doc: &mut Document, node: NodeId, room: f64) {
    let bs = branches(doc);
    if child_side(&bs, map_root(&bs, node)) == Grow::Down {
        return;
    }
    let (Some(was), Some(text)) = (doc.world_bounds(node), text_of(doc, node).and_then(|t| doc.world_bounds(t))) else { return };
    let least = doc.node(node).and_then(|n| n.child_layout.min_h).unwrap_or(0.0);
    let d = (was.height() - (text.height() + room).max(least)) / 2.0;
    if d.is_finite() && d.abs() > 1e-9 {
        shift(doc, node, Point::new(0.0, d));
    }
}

/// Whether mind map node `node` on a board shows a picture (the UI offers to remove it).
pub fn mind_has_image(doc: &Document, node: NodeId) -> bool {
    is_board(doc) && mind_image_of(doc, node).is_some()
}
