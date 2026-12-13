//! The Measurement tool (toolbar and Actions; no key): a press on a layer starts at its nearest side; releasing over
//! another layer keeps a measurement from that side to the other layer's nearest parallel side,
//! releasing over empty canvas measures to the same side's match on the layer around it, and a
//! click (no drag) measures the side's own length. Each is a `devMode.addMeasurement`, so it is
//! saved, synced and undoable like one placed from the Inspect tab; the UI then selects it.

use figcraft_doc::{Measurement, Side};
use serde_json::json;

use super::{Cursor, Gesture, NodeId, Point, PointerEvent, PointerKind, Rect, Result, Session, within_slop};
use crate::dev_measurements::{lines, lines_up, parallel};
use crate::snap::Guide;

/// The side of box `b` nearest `p` (among those parallel to `like`, when given).
pub(crate) fn nearest_side(b: Rect, p: Point, like: Option<Side>) -> Side {
    let sides =
        [(Side::Left, (p.x - b.x0).abs()), (Side::Right, (p.x - b.x1).abs()), (Side::Top, (p.y - b.y0).abs()), (Side::Bottom, (p.y - b.y1).abs())];
    sides.into_iter().filter(|(s, _)| like.is_none_or(|l| parallel(*s, l))).min_by(|a, b| a.1.total_cmp(&b.1)).map_or(Side::Top, |(s, _)| s)
}

/// The line along side `side` of box `b` (no label: the side being measured from).
fn side_guide(b: Rect, side: Side) -> Guide {
    let (p, q) = match side {
        Side::Left => (Point::new(b.x0, b.y0), Point::new(b.x0, b.y1)),
        Side::Right => (Point::new(b.x1, b.y0), Point::new(b.x1, b.y1)),
        Side::Bottom => (Point::new(b.x0, b.y1), Point::new(b.x1, b.y1)),
        Side::Top | Side::Auto => (Point::new(b.x0, b.y0), Point::new(b.x1, b.y0)),
    };
    Guide::new(p, q)
}

impl Session {
    /// The layer under the Measurement tool (never the page) and its bounds.
    fn measure_hit(&self, ev: &PointerEvent) -> Option<(NodeId, Rect)> {
        let ds = self.ds().ok()?;
        let doc = &ds.doc;
        let id = self.hit_pick(doc, ds.page, ev.p(), ev.tol() * 2.0, ev.cmd).filter(|i| doc.node(*i).is_some_and(|n| !n.is_page()))?;
        Some((id, doc.world_bounds(id)?))
    }

    /// What a release at `ev` keeps, for a measurement started at side `side` of `from` (`None`:
    /// nothing to measure to).
    fn measure_target(&self, ev: &PointerEvent, from: NodeId, side: Side, start: Point) -> Option<Measurement> {
        if within_slop(ev, start) {
            return Some(Measurement { side: Some(side), ..Default::default() });
        }
        let doc = &self.ds().ok()?.doc;
        let (to, b) = match self.measure_hit(ev).filter(|(id, _)| *id != from) {
            Some(hit) => hit,
            // Over empty canvas, or the layer itself: to the layer around it.
            None => {
                let parent = doc.node(from)?.parent.filter(|p| doc.node(*p).is_some_and(|n| !n.is_page()))?;
                (parent, doc.world_bounds(parent)?)
            }
        };
        Some(Measurement { to: Some(to), side: Some(side), to_side: Some(nearest_side(b, ev.p(), Some(side))), ..Default::default() })
    }

    /// End a Measurement tool gesture under way, keeping nothing (another document or page came
    /// to the front).
    pub(crate) fn end_measure_gesture(&mut self) {
        if matches!(self.tool.gesture, Gesture::Measure { .. }) {
            self.tool.gesture = Gesture::None;
            self.tool.overlay.guides.clear();
            self.tool.overlay.measure_box = None;
        }
    }

    /// The Measurement tool's pointer: hover shows the side a press would start at, a drag shows
    /// the measurement a release would keep, and the release keeps it.
    pub(crate) fn measure_pointer(&mut self, ev: &PointerEvent) -> Result<()> {
        self.tool.overlay.cursor = Cursor::Crosshair;
        // A measurement started in another document or on another page (switched to since) is
        // over: its layer is not this one's, even with the same id.
        // (A switch by a command ends it at once: [`Self::end_measure_gesture`].)
        if let Gesture::Measure { doc, page, .. } = self.tool.gesture
            && self.ds().is_ok_and(|d| d.uid != doc || d.page != page)
        {
            self.end_measure_gesture();
            if matches!(ev.kind, PointerKind::Up | PointerKind::DoubleClick) {
                return Ok(());
            }
        }
        match ev.kind {
            PointerKind::Hover | PointerKind::Move => {
                let (mut guides, mut outline) = (Vec::new(), None);
                if let Gesture::Measure { from, side, start, .. } = self.tool.gesture {
                    if let Some(m) = self.measure_target(ev, from, side, start) {
                        let doc = &self.ds()?.doc;
                        guides = lines(doc, from, &m);
                        outline = m.to.and_then(|t| doc.world_bounds(t));
                    }
                } else if let Some((_, b)) = self.measure_hit(ev) {
                    guides.push(side_guide(b, nearest_side(b, ev.p(), None)));
                    outline = Some(b);
                }
                self.tool.overlay.guides = guides;
                self.tool.overlay.measure_box = outline.map(|b| [b.x0, b.y0, b.x1, b.y1]);
            }
            PointerKind::Down => {
                if let Some((from, b)) = self.measure_hit(ev) {
                    let (doc, page) = self.ds().map(|d| (d.uid, d.page))?;
                    self.tool.gesture = Gesture::Measure { from, side: nearest_side(b, ev.p(), None), start: ev.p(), doc, page };
                }
            }
            PointerKind::Up | PointerKind::DoubleClick => {
                let Gesture::Measure { from, side, start, .. } = std::mem::take(&mut self.tool.gesture) else { return Ok(()) };
                self.tool.overlay.guides.clear();
                self.tool.overlay.measure_box = None;
                // Sides that line up have no distance to keep.
                let doc = &self.ds()?.doc;
                if let Some(m) = self.measure_target(ev, from, side, start).filter(|m| !lines_up(doc, from, m)) {
                    let p = json!({"from": from, "side": m.side, "to": m.to, "toSide": m.to_side});
                    let r = self.execute("devMode.addMeasurement", &p)?;
                    self.request_ui("measurement.select", json!({"from": r["from"], "index": r["index"]}));
                }
            }
        }
        Ok(())
    }
}
