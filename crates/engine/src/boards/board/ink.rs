//! Ink on a board: the point eraser (#2641), which cuts marker and highlighter strokes where it
//! goes instead of taking them whole.

use super::{BoardItem, Document, NodeId, Point, Rect};
use crate::vectoredit::{self, ops};

/// The point eraser keeps at most this many points of one drag (a stroke stops cutting past it).
pub(crate) const MAX_ERASE_POINTS: usize = 20_000;

/// Cut the marker and highlighter strokes on `page` wherever `path` (page points) passes within
/// `reach` of them (page units), the stroke's own width counted: what is left of a stroke stays
/// one layer, and a stroke with nothing left goes.
pub(super) fn cut_ink(doc: &mut Document, page: NodeId, path: &[Point], reach: f64) {
    let Some(area) = path.iter().map(|p| Rect::from_points(*p, *p)).reduce(|a, b| a.union(b)) else { return };
    let strokes: Vec<(NodeId, f64)> = doc
        .nodes()
        .filter(|n| n.visible && n.board == Some(BoardItem::Ink) && doc.page_of(n.id) == Some(page))
        .map(|n| (n.id, n.stroke.weight))
        .collect();
    for (id, weight) in strokes {
        let w = doc.world_transform(id);
        let scale = w.determinant().abs().sqrt().max(1e-9);
        let touch = reach + weight * scale / 2.0;
        if !doc.world_bounds(id).is_some_and(|b| b.inflate(touch, touch).overlaps(area)) {
            continue;
        }
        let inv = w.inverse();
        let local: Vec<Point> = path.iter().map(|p| inv * *p).collect();
        let r = touch / scale;
        let left = vectoredit::edit(doc, id, |net| {
            local.iter().fold(false, |cut, c| ops::erase(net, *c, r) | cut);
            !net.segments.is_empty()
        });
        if left.is_ok_and(|left| !left) {
            let _ = doc.remove(id);
        }
    }
}
