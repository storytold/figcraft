//! Where a mind map node moved on the canvas lands (#2226): on the node its middle is on, as that
//! node's child, or among the children whose column (an org chart's: row) its middle is in, as
//! their sibling, which is also how it goes to the other side of a first node (one with no children
//! there yet too).

use figcraft_doc::{BoardItem, Document, MIND_GAP_X, MIND_GAP_Y, NodeId};
use figcraft_geom::{Point, Rect};

use super::{Branch, Grow, arriving, child_side, children_of, hangs_under};

pub(super) fn is_node(doc: &Document, id: NodeId) -> bool {
    doc.node(id).is_some_and(|n| n.board == Some(BoardItem::MindNode))
}

/// The parent and the way node `a.child`, on branch `a` and with its middle at `mid`, hangs from
/// once let go there. `None`: on its own parent (it stays, taking its place among its siblings by
/// its middle), on a node under it, or away from every column.
pub(super) fn landing(doc: &Document, bs: &[Branch], a: Branch, mid: Point) -> Option<(NodeId, Grow)> {
    let id = a.child;
    let page = doc.page_of(id);
    // Not the node itself, nor anything under it.
    let free = |t: NodeId| t != id && is_node(doc, t) && doc.page_of(t) == page && !hangs_under(bs, t, id);
    if let Some(onto) = doc.nodes().map(|n| n.id).find(|t| free(*t) && doc.world_bounds(*t).is_some_and(|r| r.contains(mid))) {
        return (onto != a.parent).then(|| (onto, child_side(bs, onto)));
    }
    // Each parent's children growing one way, but the moved node: the box they fill, reaching half
    // a column's room to either side and a sibling's gap past the first and the last.
    let (_, kids) = children_of(bs);
    let width = doc.world_bounds(id).map_or(0.0, |r| r.width());
    let mut best: Option<(f64, NodeId, Grow)> = None;
    for (parent, list) in kids.iter().filter(|(p, _)| free(**p)) {
        let span =
            |grow: Grow| list.iter().filter(|b| b.grow == grow && b.child != id).filter_map(|b| doc.world_bounds(b.child)).reduce(|u, r| u.union(r));
        // A first node growing sideways can take children on a side it has none on yet (an org
        // chart, the moved node counted, keeps its rows).
        let sideways = arriving(bs, *parent).is_none() && list.iter().all(|b| b.grow != Grow::Down);
        let sideways_root = sideways.then(|| doc.world_bounds(*parent)).flatten();
        for grow in [Grow::Right, Grow::Left, Grow::Down] {
            let span = match (span(grow), sideways_root) {
                (Some(span), _) => span,
                // That side's empty column: where the node would stand there, as tall as the other side's.
                (None, Some(root)) if grow != Grow::Down => {
                    let other = span(if grow == Grow::Left { Grow::Right } else { Grow::Left }).map_or(root, |s| s.union(root));
                    let x0 = if grow == Grow::Left { root.x0 - MIND_GAP_X - width } else { root.x1 + MIND_GAP_X };
                    Rect::new(x0, other.y0, x0 + width, other.y1)
                }
                _ => continue,
            };
            let band: Rect = if grow == Grow::Down { span.inflate(MIND_GAP_Y, MIND_GAP_X / 2.0) } else { span.inflate(MIND_GAP_X / 2.0, MIND_GAP_Y) };
            if !band.contains(mid) {
                continue;
            }
            let d = (band.center() - mid).hypot();
            if best.is_none_or(|(e, ..)| d < e) {
                best = Some((d, *parent, grow));
            }
        }
    }
    best.map(|(_, parent, grow)| (parent, grow))
}
