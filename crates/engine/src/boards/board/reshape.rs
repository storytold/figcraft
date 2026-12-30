//! A connector's path reshaped by hand: a selected connector's path handles (one for each run of
//! an elbow, one for a curve, and on a straight line one for each bend and one in the middle of
//! each run to add a bend), dragged, and `board.reshape`, which a drag ends in; a straight line's
//! bends go again with `board.removeBend` (a double-click on one).

use figcraft_doc::{ConnectorPath, Routing, attached_sides, path_handles, reshaped};

use super::connectors::{END_HANDLE_PX, connector_of, selected_connector_ends};
use super::derived::{place_route, route, route_ends};
use super::{
    BoardItem, Connector, Document, End, Gesture, NodeId, Point, PointerEvent, Result, Session, Side, Value, bad, get, json, req_num, req_targets,
    require,
};

/// How long a run must be on screen (pixels) to show a handle: shorter, it would sit on what's
/// next to it.
const MIN_RUN_PX: f64 = 28.0;

/// `end` with the side it leaves by named: a reshaped path holds only as long as its ends do.
fn pinned(end: End, side: Option<Side>) -> End {
    match (end, side) {
        (End::Node { node, at, .. }, Some(side)) => End::Node { node, side, at },
        _ => end,
    }
}

/// Connector `c` with `portion` of its path moved to `p` (`None`: it has no such portion).
fn moved(doc: &Document, c: &Connector, portion: usize, p: Point) -> Option<Connector> {
    let (from, to) = route_ends(doc, c)?;
    let path = reshaped(from, to, c.routing, c.path.as_ref(), portion, p)?;
    // A straight line's ends turn to face its bends, so they stay free to.
    let (s0, s1) = if c.routing == Routing::Straight { (None, None) } else { attached_sides(from, to) };
    Some(Connector { from: pinned(c.from, s0), to: pinned(c.to, s1), routing: c.routing, path: Some(path), branch: c.branch })
}

/// Write `c` into connector `id` and run it along its new route.
fn place(doc: &mut Document, id: NodeId, c: Connector) -> Option<()> {
    let pts = route(doc, &c)?;
    let routing = c.routing;
    doc.node_mut(id)?.board = Some(BoardItem::Connector(c));
    place_route(doc, id, &pts, routing);
    Some(())
}

/// `board.reshape {id?, portion, x, y}`.
pub(super) fn reshape(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.reshape";
    require(s, cmd)?;
    let id = req_targets(cmd, s, p)?.first().copied().ok_or_else(|| bad(cmd, "select a connector"))?;
    let (id, c) = connector_of(cmd, s.doc()?, id)?;
    let portion = req_num(cmd, p, "portion")?;
    let (x, y) = (req_num(cmd, p, "x")?, req_num(cmd, p, "y")?);
    let refused = || bad(cmd, "that connector has no such portion to move there");
    if !(portion >= 0.0 && portion.fract() == 0.0 && portion < 1e6) {
        return Err(refused());
    }
    let doc = s.doc_mut()?;
    let c = moved(doc, &c, portion as usize, Point::new(x, y)).ok_or_else(refused)?;
    place(doc, id, c).ok_or_else(refused)?;
    Ok(json!({"id": id}))
}

/// `board.removeBend {id?, bend?}`.
pub(super) fn remove_bend(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.removeBend";
    require(s, cmd)?;
    let id = req_targets(cmd, s, p)?.first().copied().ok_or_else(|| bad(cmd, "select a connector"))?;
    let (id, mut c) = connector_of(cmd, s.doc()?, id)?;
    let straight = c.routing == Routing::Straight;
    let Some(ConnectorPath::Bends { at }) = c.path.as_mut().filter(|_| straight) else {
        return Err(bad(cmd, "that connector has no bends of its own: only a straight line has them"));
    };
    match get(p, "bend").filter(|v| !v.is_null()) {
        None => at.clear(),
        Some(_) => {
            let k = req_num(cmd, p, "bend")?;
            if !(k >= 0.0 && k.fract() == 0.0 && k < at.len() as f64) {
                return Err(bad(cmd, format!("that connector has no such bend (it has {})", at.len())));
            }
            at.remove(k as usize);
        }
    }
    let left = at.len();
    if left == 0 {
        c.path = None;
    }
    place(s.doc_mut()?, id, c).ok_or_else(|| bad(cmd, "the ends can't be placed"))?;
    Ok(json!({"id": id, "bends": left}))
}

/// The bend of straight connector `id` (or its label's) that path handle `portion` sits on, if it
/// is one (else it adds a bend, or reshapes another style).
pub fn bend_of(doc: &Document, id: NodeId, portion: usize) -> Option<usize> {
    let (_, c) = connector_of("", doc, id).ok()?;
    (c.routing == Routing::Straight && portion % 2 == 1).then_some(portion / 2)
}

/// The selected connector's path handles at `zoom`: the portion each moves and where it sits.
pub fn selected_connector_handles(doc: &Document, sel: &[NodeId], zoom: f64) -> Vec<(usize, Point)> {
    let handles = || {
        let (id, _) = selected_connector_ends(doc, sel)?;
        let (_, c) = connector_of("", doc, id).ok()?;
        let pts = route(doc, &c)?;
        let long = |i: usize| pts.windows(2).nth(i).is_some_and(|w| (w[1] - w[0]).hypot() * zoom >= MIN_RUN_PX);
        // A bend always shows; a handle to add one needs room on its run, as an elbow's run does.
        let shown = |i: usize| match c.routing {
            Routing::Curved => true,
            Routing::Straight => i % 2 == 1 || long(i / 2),
            Routing::Elbow => long(i),
        };
        Some(path_handles(&pts, c.routing).into_iter().filter(|(i, _)| shown(*i)).collect())
    };
    handles().unwrap_or_default()
}

/// The selected connector's path handle under `p` at `zoom`: the connector and the portion.
pub(crate) fn path_handle_at(doc: &Document, sel: &[NodeId], p: Point, zoom: f64) -> Option<(NodeId, usize)> {
    let [id] = sel else { return None };
    let dist = |h: &(usize, Point)| (h.1 - p).hypot();
    let near = |h: &(usize, Point)| dist(h) * zoom.max(1e-6) <= END_HANDLE_PX;
    let nearest = selected_connector_handles(doc, sel, zoom).into_iter().filter(near).min_by(|a, b| dist(a).total_cmp(&dist(b)));
    nearest.map(|(portion, _)| (*id, portion))
}

impl Session {
    /// A press on a selected connector's path handle.
    pub(crate) fn reshape_down(&mut self, id: NodeId, portion: usize, start: Point) -> Result<()> {
        // While it is dragged the connector shows as it will be (a preview).
        self.begin_interaction("Reshape connector")?;
        self.tool.gesture = Gesture::Reshape { id, portion, start };
        Ok(())
    }

    /// The handle dragged: the connector runs through the pointer, as it will once let go.
    pub(crate) fn reshape_drag(&mut self, ev: &PointerEvent, id: NodeId, portion: usize, start: Point) {
        self.tool.gesture = Gesture::Reshape { id, portion, start };
        // One that can't be reshaped there stays as it was.
        let _ = self.preview(|d, _| {
            let now = d.node(id).and_then(|n| if let Some(BoardItem::Connector(c)) = &n.board { moved(d, c, portion, ev.p()) } else { None });
            if let Some(c) = now {
                place(d, id, c);
            }
            Ok(())
        });
        if let Ok(ds) = self.ds_mut() {
            ds.revision += 1;
        }
    }

    /// The handle let go: `board.reshape`, one undo step. A click changes nothing.
    pub(crate) fn reshape_up(&mut self, ev: &PointerEvent, id: NodeId, portion: usize, start: Point) -> Result<()> {
        // The preview goes: the command reshapes the connector.
        self.cancel_interaction()?;
        if (ev.p() - start).hypot() * ev.zoom.max(1e-6) < 4.0 {
            return Ok(());
        }
        self.execute("board.reshape", &json!({"id": id, "portion": portion, "x": ev.x, "y": ev.y}))?;
        Ok(())
    }
}
