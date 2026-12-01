//! Ink on a board (#2641): the point eraser, which cuts marker and highlighter strokes where it
//! goes instead of taking them whole, and the lasso, which picks the strokes inside a loop.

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

/// The marker and highlighter strokes on `page` mostly inside the loop `poly` (page points): more
/// than half of their points, so a loop drawn loosely round a stroke takes it and one that only
/// grazes a stroke doesn't.
pub(super) fn inside_loop(doc: &Document, page: NodeId, poly: &[Point]) -> Vec<NodeId> {
    if poly.len() < 3 {
        return Vec::new();
    }
    doc.nodes()
        .filter(|n| n.visible && n.board == Some(BoardItem::Ink) && doc.page_of(n.id) == Some(page))
        .filter(|n| {
            let total = vectoredit::network(doc, n.id).map_or(0, |net| net.vertices.len());
            total > 0 && 2 * vectoredit::vertices_in_polygon(doc, n.id, poly).len() > total
        })
        .map(|n| n.id)
        .collect()
}
