//! Vector edit mode: editing a vector network's points, segments and bezier handles on the canvas,
//! with its own tools (move, pen, bend, paint bucket, lasso, cut).
//!
//! Entering edit mode on a non-vector shape converts it to a vector first (like the incumbent).
//! Vertex coordinates are node-local; after each edit the node is re-fitted so its box wraps the
//! network again. The network edits themselves live in [`ops`]; pointer gestures in `pointer.rs`,
//! the transform box around several points (in one layer or several) in [`transform`], point snapping in `point_snap.rs` and
//! hovering, hatching and selecting filled regions in [`regions`].

#[cfg(test)]
mod align_tests;
#[cfg(test)]
mod alt_tests;
#[cfg(test)]
mod island_tests;
pub mod ops;
#[cfg(test)]
mod pen_wobble_tests;
pub(crate) mod point_snap;
mod pointer;
#[cfg(test)]
mod position_tests;
#[cfg(test)]
mod region_links_tests;
pub mod regions;
#[cfg(test)]
mod regions_multi_tests;
#[cfg(test)]
mod regions_tests;
#[cfg(test)]
mod tests;
pub mod transform;
#[cfg(test)]
mod transform_tests;
mod width;
#[cfg(test)]
mod width_sides_tests;
#[cfg(test)]
mod width_tests;

use figcraft_doc::{Corners, Document, HandleMirroring, NodeId, NodeKind, StrokeAlign, StrokeCap, StrokeJoin, VectorNetwork, Vertex, WindingRule};
use figcraft_geom::{Affine, Point, Rect, Vec2};
use serde::Serialize;
use serde_json::{Value, json};

use crate::cmd::CommandSpec;
use crate::cmd::props::enum_of;
use crate::params::{boolean, f64_of, get, id, num, num_or, req_num, string, targets};
use crate::{EngineError, Result, Session, bad, spec};

pub(crate) use pointer::{SplitClick, VGesture};
pub use width::{WHit, WidthHandle, width_handles, width_hit, width_preview};

/// The edit-mode tools (the toolbar shown while editing a vector).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Default)]
pub enum VTool {
    #[default]
    Move,
    Pen,
    Bend,
    Paint,
    Lasso,
    Cut,
    Eraser,
    /// Variable width: width points along the stroke.
    Width,
}

impl VTool {
    pub const ALL: [VTool; 8] = [VTool::Move, VTool::Pen, VTool::Bend, VTool::Paint, VTool::Lasso, VTool::Cut, VTool::Eraser, VTool::Width];
    pub fn id(self) -> &'static str {
        match self {
            VTool::Move => "move",
            VTool::Pen => "pen",
            VTool::Bend => "bend",
            VTool::Paint => "paint",
            VTool::Lasso => "lasso",
            VTool::Cut => "cut",
            VTool::Eraser => "eraser",
            VTool::Width => "width",
        }
    }
    pub fn from_id(s: &str) -> Option<VTool> {
        VTool::ALL.into_iter().find(|t| t.id().eq_ignore_ascii_case(s))
    }
    pub fn label(self) -> &'static str {
        match self {
            VTool::Move => "Move",
            VTool::Pen => "Pen",
            VTool::Bend => "Bend",
            VTool::Paint => "Paint bucket",
            VTool::Lasso => "Lasso",
            VTool::Cut => "Cut",
            VTool::Eraser => "Eraser",
            VTool::Width => "Variable width",
        }
    }
    /// Keymap-style shortcut ("Shift+E"); the Bend tool is held with Cmd (Ctrl elsewhere).
    pub fn shortcut(self) -> &'static str {
        match self {
            VTool::Move => "V",
            VTool::Pen => "P",
            VTool::Bend => "Cmd",
            VTool::Paint => "Shift+B",
            VTool::Lasso => "Q",
            VTool::Cut => "X",
            VTool::Eraser => "Shift+E",
            VTool::Width => "Shift+W",
        }
    }
}

/// Vector edit mode state: the vector being edited (the active layer), its selected points,
/// segments and Bezier handles, the active edit tool, the pen's open end, and the other layers
/// edited alongside it.
#[derive(Clone, Debug, PartialEq)]
pub struct VectorEdit {
    pub id: NodeId,
    pub vertices: Vec<usize>,
    pub segments: Vec<usize>,
    /// Selected Bezier handles of the active layer: (segment, the handle at its `a` end).
    pub handles: Vec<(usize, bool)>,
    /// The other layers in edit mode (several vectors edited at once), each with its own points.
    pub others: Vec<EditPart>,
    pub tool: VTool,
    /// Stroke cap at new ends left by the eraser during this edit. None inherits the layer's.
    pub eraser_cap: Option<StrokeCap>,
    /// Rotation of the selection's canvas box in page space, in counter-clockwise degrees.
    pub(crate) box_angle: f64,
    /// Pen: the point the next click continues from.
    pub anchor: Option<usize>,
    /// Pen: the outgoing handle dragged out of `anchor`, used by the next segment.
    pub pen_out: Option<(f64, f64)>,
    /// Variable width tool: the selected width point (an index into the stroke's profile).
    pub width_point: Option<usize>,
    /// Regions of the active layer selected by pressing inside them (drawn hatched; their points
    /// are selected with them).
    pub regions: Vec<usize>,
    /// The points in `vertices` selected only through `regions`: they move with the selection but
    /// are drawn unselected (without their handles).
    pub region_vertices: Vec<usize>,
    /// The region of the active layer under the pointer (drawn hatched).
    pub region_hover: Option<usize>,
    /// The active layer's [`VectorNetwork::topology_key`] when `regions` and `region_hover` were
    /// set: region indexes only hold while it stays the same.
    pub region_topo: u64,
}

/// A layer in edit mode with its selected points and segments, and its selected and hovered
/// regions (as [`VectorEdit`] keeps them for the active layer).
#[derive(Clone, Debug, PartialEq)]
pub struct EditPart {
    pub id: NodeId,
    pub vertices: Vec<usize>,
    pub segments: Vec<usize>,
    /// Selected regions (their points are in `vertices`).
    pub regions: Vec<usize>,
    /// The points in `vertices` selected only through `regions`.
    pub region_vertices: Vec<usize>,
    /// The region under the pointer (drawn hatched).
    pub region_hover: Option<usize>,
    /// The layer's [`VectorNetwork::topology_key`] the region indexes refer to.
    pub region_topo: u64,
}

impl EditPart {
    /// Layer `id` with points `vertices` and segments `segments` selected, no regions.
    pub fn new(id: NodeId, vertices: Vec<usize>, segments: Vec<usize>) -> Self {
        Self { id, vertices, segments, regions: vec![], region_vertices: vec![], region_hover: None, region_topo: 0 }
    }

    fn clamp(&mut self, net: &VectorNetwork) {
        let (nv, ns) = (net.vertices.len(), net.segments.len());
        self.vertices.retain(|v| *v < nv);
        self.segments.retain(|s| *s < ns);
        // Region indexes don't survive a change of topology (moving points keeps them).
        if (!self.regions.is_empty() || self.region_hover.is_some()) && net.topology_key() != self.region_topo {
            self.clear_regions();
        }
        let vertices = &self.vertices;
        self.region_vertices.retain(|v| vertices.contains(v));
        if self.regions.is_empty() {
            self.region_vertices.clear();
        }
    }

    fn clear_regions(&mut self) {
        self.regions.clear();
        self.region_vertices.clear();
        self.region_hover = None;
    }

    /// Deselect the selected regions and the points selected only through them.
    fn drop_regions(&mut self) {
        let gone = std::mem::take(&mut self.region_vertices);
        self.vertices.retain(|v| !gone.contains(v));
        self.regions.clear();
    }

    fn is_empty(&self) -> bool {
        self.vertices.is_empty() && self.segments.is_empty()
    }
}

impl VectorEdit {
    pub fn new(id: NodeId) -> Self {
        Self {
            id,
            vertices: vec![],
            segments: vec![],
            handles: vec![],
            others: vec![],
            tool: VTool::Move,
            eraser_cap: None,
            box_angle: 0.0,
            anchor: None,
            pen_out: None,
            width_point: None,
            regions: vec![],
            region_vertices: vec![],
            region_hover: None,
            region_topo: 0,
        }
    }

    /// Clear the selected and hovered regions of every edited layer (points selected through them
    /// stay selected).
    pub fn clear_regions(&mut self) {
        self.regions.clear();
        self.region_vertices.clear();
        self.region_hover = None;
        for o in &mut self.others {
            o.clear_regions();
        }
    }

    /// Deselect the selected regions of every edited layer and the points selected only through
    /// them.
    pub fn drop_regions(&mut self) {
        let gone = std::mem::take(&mut self.region_vertices);
        self.vertices.retain(|v| !gone.contains(v));
        self.regions.clear();
        for o in &mut self.others {
            o.drop_regions();
        }
    }

    /// Whether a region of any edited layer is selected.
    pub fn any_regions(&self) -> bool {
        !self.regions.is_empty() || self.others.iter().any(|o| !o.regions.is_empty())
    }

    /// The selected regions of edited layer `id` (empty for a layer not edited).
    pub fn regions_of(&self, id: NodeId) -> &[usize] {
        if id == self.id { &self.regions } else { self.others.iter().find(|o| o.id == id).map_or(&[], |o| &o.regions) }
    }

    /// Hover region `hover` (a layer and one of its regions, whose topology is `topo`), or none:
    /// no other layer's region stays hovered. Whether anything changed.
    pub fn set_region_hover(&mut self, hover: Option<(NodeId, usize)>, topo: u64) -> bool {
        let before = (self.region_hover, self.others.iter().map(|o| o.region_hover).collect::<Vec<_>>());
        let own = |id: NodeId| hover.filter(|(on, _)| *on == id).map(|(_, r)| r);
        self.region_hover = own(self.id);
        if self.region_hover.is_some() {
            self.region_topo = topo;
        }
        for o in &mut self.others {
            o.region_hover = own(o.id);
            if o.region_hover.is_some() {
                o.region_topo = topo;
            }
        }
        before != (self.region_hover, self.others.iter().map(|o| o.region_hover).collect::<Vec<_>>())
    }

    /// The selected points drawn as selected (and showing their handles): not those selected only
    /// through a region.
    pub fn shown_vertices(&self) -> Vec<usize> {
        self.vertices.iter().copied().filter(|v| !self.region_vertices.contains(v)).collect()
    }

    /// Note the active layer's topology (`net`) the region indexes refer to.
    pub fn track_regions(&mut self, net: &VectorNetwork) {
        self.region_topo = net.topology_key();
    }

    /// Drop indices that no longer exist in the active layer's network (after undo or an edit).
    pub fn clamp(&mut self, net: &VectorNetwork) {
        let (nv, ns) = (net.vertices.len(), net.segments.len());
        self.vertices.retain(|v| *v < nv);
        self.segments.retain(|s| *s < ns);
        self.handles.retain(|(s, _)| *s < ns);
        if self.anchor.is_some_and(|a| a >= nv) {
            self.anchor = None;
            self.pen_out = None;
        }
        // Region indexes don't survive a change of topology (moving points keeps them). Only this
        // layer's: the other edited layers' regions are checked against their own networks.
        if (!self.regions.is_empty() || self.region_hover.is_some()) && net.topology_key() != self.region_topo {
            self.regions.clear();
            self.region_vertices.clear();
            self.region_hover = None;
        }
        let vertices = &self.vertices;
        self.region_vertices.retain(|v| vertices.contains(v));
        if self.regions.is_empty() {
            self.region_vertices.clear();
        }
    }

    /// [`Self::clamp`] every edited layer against `doc`, dropping other layers that are gone or no
    /// longer vectors. False when the active layer is.
    pub fn clamp_doc(&mut self, doc: &Document) -> bool {
        let Some(net) = network(doc, self.id) else { return false };
        let parts = (self.box_angle != 0.0).then(|| self.box_selection());
        self.clamp(net);
        self.others.retain_mut(|o| network(doc, o.id).map(|n| o.clamp(n)).is_some());
        if parts.is_some_and(|parts| parts != self.box_selection()) {
            self.box_angle = 0.0;
        }
        true
    }

    /// Every edited layer with its selection, the active one first.
    pub fn parts(&self) -> Vec<EditPart> {
        let active = EditPart {
            regions: self.regions.clone(),
            region_vertices: self.region_vertices.clone(),
            region_hover: self.region_hover,
            region_topo: self.region_topo,
            ..EditPart::new(self.id, self.vertices.clone(), self.segments.clone())
        };
        std::iter::once(active).chain(self.others.clone()).collect()
    }

    /// The same point selection can have a different active layer.
    fn box_selection(&self) -> Vec<EditPart> {
        let mut parts = self.parts();
        parts.retain(|part| !part.is_empty());
        parts.sort_unstable_by_key(|part| part.id);
        parts
    }

    /// Whether `id` is one of the edited layers.
    pub fn edits(&self, id: NodeId) -> bool {
        self.id == id || self.others.iter().any(|o| o.id == id)
    }

    /// Whether another layer than the active one has points or segments selected.
    pub fn others_selected(&self) -> bool {
        self.others.iter().any(|o| !o.is_empty())
    }

    /// Make edited layer `id` the active one, keeping every layer's selection, its regions
    /// included (the pen's open end and the handle selection belong to the layer left). False when
    /// `id` isn't edited.
    pub fn activate(&mut self, id: NodeId) -> bool {
        if id == self.id {
            return true;
        }
        let Some(o) = self.others.iter_mut().find(|o| o.id == id) else { return false };
        std::mem::swap(&mut o.id, &mut self.id);
        std::mem::swap(&mut o.vertices, &mut self.vertices);
        std::mem::swap(&mut o.segments, &mut self.segments);
        std::mem::swap(&mut o.regions, &mut self.regions);
        std::mem::swap(&mut o.region_vertices, &mut self.region_vertices);
        std::mem::swap(&mut o.region_hover, &mut self.region_hover);
        std::mem::swap(&mut o.region_topo, &mut self.region_topo);
        self.handles.clear();
        self.anchor = None;
        self.pen_out = None;
        self.width_point = None;
        true
    }

    /// Clear the points, segments, handles and regions selected in every layer.
    pub fn clear_selection(&mut self) {
        self.box_angle = 0.0;
        self.vertices.clear();
        self.segments.clear();
        self.handles.clear();
        self.regions.clear();
        self.region_vertices.clear();
        for o in &mut self.others {
            o.vertices.clear();
            o.segments.clear();
            o.regions.clear();
            o.region_vertices.clear();
        }
    }

    /// The edit state of another edited layer, for drawing its overlay.
    pub fn view(&self, part: &EditPart) -> VectorEdit {
        VectorEdit {
            vertices: part.vertices.clone(),
            segments: part.segments.clone(),
            tool: self.tool,
            eraser_cap: self.eraser_cap,
            regions: part.regions.clone(),
            region_vertices: part.region_vertices.clone(),
            region_hover: part.region_hover,
            region_topo: part.region_topo,
            ..VectorEdit::new(part.id)
        }
    }
}

/// What a pointer is over in edit mode.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum VHit {
    Vertex {
        index: usize,
    },
    /// Handle of segment `seg`; `start` = the handle at the segment's `a` end.
    Handle {
        seg: usize,
        start: bool,
    },
    Segment {
        seg: usize,
        t: f64,
    },
}

/// A visible handle in page coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct HandleLine {
    pub seg: usize,
    pub start: bool,
    pub vertex: [f64; 2],
    pub handle: [f64; 2],
}

/// Page-space geometry for drawing the edit overlay.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EditOverlay {
    /// Cubic control points per segment.
    pub segments: Vec<[[f64; 2]; 4]>,
    /// The straight edge across each open fill loop's gap, from its end to its start: the fill
    /// closes the loop there (a cut leaves its pieces filled), so the outline is drawn closed (#3104).
    pub fill_edges: Vec<[[f64; 2]; 2]>,
    pub vertices: Vec<[f64; 2]>,
    pub handles: Vec<HandleLine>,
    pub selected_vertices: Vec<usize>,
    pub selected_segments: Vec<usize>,
    pub selected_handles: Vec<(usize, bool)>,
    pub anchor: Option<usize>,
}

/// Convert a shape to an editable vector (keeps paints, transform and look).
pub fn ensure_vector(doc: &mut Document, id: NodeId) -> Result<()> {
    let n = doc.get(id)?.clone();
    if matches!(n.kind, NodeKind::Vector { .. }) {
        return Ok(());
    }
    if !n.kind.is_shape() && !matches!(n.kind, NodeKind::BooleanOp { .. }) {
        return Err(EngineError::Other(format!("{} layers can't be edited as vectors", n.kind.label())));
    }
    let (path, rule) = figcraft_render::node_outline(doc, &n).ok_or_else(|| EngineError::Other("no outline".into()))?;
    let mut net = VectorNetwork::from_path(&path);
    if matches!(n.kind, NodeKind::Line) {
        net.regions.clear();
    }
    if rule == figcraft_render::FillRule::EvenOdd {
        for r in &mut net.regions {
            r.winding = WindingRule::EvenOdd;
        }
    }
    let node = doc.get_mut(id)?;
    node.kind = NodeKind::Vector { network: net.into() };
    node.children.clear();
    if matches!(n.kind, NodeKind::Line) {
        node.stroke.align = StrokeAlign::Center;
    }
    node.corners = Corners::default();
    // A vector draws one weight all round (#3086); a side's binding would set them again.
    node.stroke.sides = None;
    node.bound.retain(|k, _| !crate::cmd::props::STROKE_SIDES.contains(&k.as_str()));
    refit(doc, id)?;
    Ok(())
}

/// Make the node's box wrap its network again (moving the node so nothing shifts on screen).
pub fn refit(doc: &mut Document, id: NodeId) -> Result<()> {
    let n = doc.get_mut(id)?;
    let NodeKind::Vector { network } = &mut n.kind else { return Ok(()) };
    let Some(b) = network.bounds() else { return Ok(()) };
    if !(b.x0.is_finite() && b.y0.is_finite() && b.width().is_finite() && b.height().is_finite()) {
        return Ok(());
    }
    if b.x0.abs() > 1e-9 || b.y0.abs() > 1e-9 {
        network.translate(-b.x0, -b.y0);
        n.transform *= Affine::translate((b.x0, b.y0));
    }
    n.width = b.width();
    n.height = b.height();
    Ok(())
}

/// The network of vector `id`.
pub fn network(doc: &Document, id: NodeId) -> Option<&VectorNetwork> {
    match &doc.node(id)?.kind {
        NodeKind::Vector { network } => Some(network),
        _ => None,
    }
}

fn network_mut(doc: &mut Document, id: NodeId) -> Result<&mut VectorNetwork> {
    match doc.node_mut(id).map(|n| &mut n.kind) {
        Some(NodeKind::Vector { network }) => Ok(network),
        _ => Err(EngineError::Other("not a vector".into())),
    }
}

/// Edit the network of `id`, then re-fit the node.
pub fn edit<T>(doc: &mut Document, id: NodeId, f: impl FnOnce(&mut VectorNetwork) -> T) -> Result<T> {
    let out = f(network_mut(doc, id)?);
    refit(doc, id)?;
    Ok(out)
}

/// Handles drawn and hit-tested: at selected points (not those selected only through a region),
/// and at both ends of selected segments.
fn visible_handles(net: &VectorNetwork, ve: &VectorEdit) -> Vec<(usize, bool)> {
    let mut out = Vec::new();
    let shown = ve.shown_vertices();
    for (si, s) in net.segments.iter().enumerate() {
        let seg_on = ve.segments.contains(&si);
        for (start, vi, t) in [(true, s.a, s.ta), (false, s.b, s.tb)] {
            if t != (0.0, 0.0) && (seg_on || shown.contains(&vi)) {
                out.push((si, start));
            }
        }
    }
    out
}

/// Hit test in page coordinates with a tolerance in page units. Visible handles win, then
/// vertices, then segments; between a handle and a point both within reach, the nearer one on
/// the page, the handle on a tie (the handles of a short segment end a few pixels from their
/// point, and a click on the point is on the point, #1875).
pub fn hit(doc: &Document, ve: &VectorEdit, p: Point, tol: f64) -> Option<VHit> {
    let net = network(doc, ve.id)?;
    let w = doc.world_transform(ve.id);
    let lp = w.inverse() * p;
    // Tolerance in local units (approximate for non-uniform scale).
    let s = (w.determinant().abs()).sqrt().max(1e-9);
    let tl = tol / s;
    if !(lp.x.is_finite() && lp.y.is_finite()) {
        return None;
    }
    // Candidates are within the tolerance as before; the nearest is judged on the page, where a
    // non-uniform scale doesn't distort it.
    let on_page = |q: Point| (w * q - p).hypot();
    let nearest_handle = visible_handles(net, ve)
        .into_iter()
        .filter_map(|(si, start)| {
            let (seg, t) = (net.segments.get(si)?, net.handle(si, start)?);
            let v = net.vertices.get(if start { seg.a } else { seg.b })?;
            let end = Point::new(v.x + t.0, v.y + t.1);
            ((end - lp).hypot() <= tl).then(|| ((si, start), on_page(end)))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    let nearest_vertex = net
        .vertices
        .iter()
        .enumerate()
        .filter(|(_, v)| (v.point() - lp).hypot() <= tl)
        .map(|(i, v)| (i, on_page(v.point())))
        .min_by(|a, b| a.1.total_cmp(&b.1));
    match (nearest_handle, nearest_vertex) {
        // A tie (a handle's end on another point) goes to the handle, as handles always won before.
        (Some(((seg, start), dh)), Some((_, dv))) if dh <= dv => return Some(VHit::Handle { seg, start }),
        (Some(((seg, start), _)), None) => return Some(VHit::Handle { seg, start }),
        (_, Some((index, _))) => return Some(VHit::Vertex { index }),
        (None, None) => {}
    }
    use figcraft_geom::kurbo::ParamCurveNearest;
    let nearest_seg = (0..net.segments.len())
        .filter_map(|si| {
            let near = net.cubic(si)?.nearest(lp, 0.01);
            Some((si, near.t, near.distance_sq.sqrt()))
        })
        .filter(|(_, _, d)| *d <= tl)
        .min_by(|a, b| a.2.total_cmp(&b.2));
    nearest_seg.map(|(seg, t, _)| VHit::Segment { seg, t })
}

/// [`hit`] on every edited layer: the active one first, then the others (front to back as listed).
pub fn hit_any(doc: &Document, ve: &VectorEdit, p: Point, tol: f64) -> Option<(NodeId, VHit)> {
    if let Some(h) = hit(doc, ve, p, tol) {
        return Some((ve.id, h));
    }
    ve.others.iter().find_map(|o| hit(doc, &ve.view(o), p, tol).map(|h| (o.id, h)))
}

/// Vertices inside a page-space rectangle.
pub fn vertices_in(doc: &Document, id: NodeId, r: Rect) -> Vec<usize> {
    let Some(net) = network(doc, id) else { return vec![] };
    let w = doc.world_transform(id);
    net.vertices.iter().enumerate().filter(|(_, v)| r.contains(w * v.point())).map(|(i, _)| i).collect()
}

/// Vertices inside a page-space lasso polygon.
pub fn vertices_in_polygon(doc: &Document, id: NodeId, poly: &[Point]) -> Vec<usize> {
    let Some(net) = network(doc, id) else { return vec![] };
    let w = doc.world_transform(id);
    let pts: Vec<Point> = net.vertices.iter().map(|v| w * v.point()).collect();
    ops::in_polygon(&pts, poly)
}

/// Page-space geometry of the network for drawing the edit overlay.
pub fn overlay(doc: &Document, ve: &VectorEdit) -> Option<EditOverlay> {
    let net = network(doc, ve.id)?;
    let w = doc.world_transform(ve.id);
    let p = |q: Point| {
        let q = w * q;
        [q.x, q.y]
    };
    let segments = (0..net.segments.len()).filter_map(|i| net.cubic(i)).map(|c| [p(c.p0), p(c.p1), p(c.p2), p(c.p3)]).collect();
    // The loops as the fill draws them: rounded with the layer's smoothing, an open loop follows a
    // segment joining its ends.
    let smoothing = doc.node(ve.id).map_or(0.0, |n| n.corners.smoothing);
    let drawn = figcraft_doc::geometry::drawn_network(net, smoothing);
    let filled = drawn.as_ref();
    let fill_edges = filled
        .regions
        .iter()
        .flat_map(|r| &r.loops)
        .filter_map(|lp| {
            let walk = filled.loop_walk(lp);
            let (&(first, first_back), &(last, last_back)) = (walk.first()?, walk.last()?);
            let start = filled.segments.get(first).map(|s| if first_back { s.b } else { s.a })?;
            let end = filled.segments.get(last).map(|s| if last_back { s.a } else { s.b })?;
            let (a, b) = (filled.vertices.get(end)?.point(), filled.vertices.get(start)?.point());
            (a != b).then(|| [p(a), p(b)])
        })
        .collect();
    let vertices = net.vertices.iter().map(|v| p(v.point())).collect();
    let handles = visible_handles(net, ve)
        .into_iter()
        .filter_map(|(si, start)| {
            let s = net.segments.get(si)?;
            let v = net.vertices.get(if start { s.a } else { s.b })?;
            let t = net.handle(si, start)?;
            Some(HandleLine { seg: si, start, vertex: p(v.point()), handle: p(Point::new(v.x + t.0, v.y + t.1)) })
        })
        .collect();
    Some(EditOverlay {
        segments,
        fill_edges,
        vertices,
        handles,
        selected_vertices: ve.shown_vertices(),
        selected_segments: ve.segments.clone(),
        selected_handles: ve.handles.clone(),
        anchor: ve.anchor,
    })
}

/// Start editing `id` as a vector.
pub fn begin(s: &mut Session, id: NodeId) -> Result<()> {
    begin_many(s, &[id])
}

/// The selected layers Enter or a double-click edits as vectors: every one of them, when each
/// can be edited as a vector (`None` otherwise, or for an empty selection).
pub fn enter_targets(doc: &Document, sel: &[NodeId]) -> Option<Vec<NodeId>> {
    let editable = |id: &NodeId| doc.node(*id).is_some_and(|n| n.kind.is_shape() || matches!(n.kind, NodeKind::BooleanOp { .. }));
    (!sel.is_empty() && sel.iter().all(editable)).then(|| sel.to_vec())
}

/// Start editing `ids` as vectors at once (shapes are converted, in one undo step); the first is
/// the active layer. Layers that can't be edited as vectors are left out (an error when none can).
pub fn begin_many(s: &mut Session, ids: &[NodeId]) -> Result<()> {
    let before = s.ds()?.doc.clone();
    let mut edited = Vec::new();
    let mut first_err = None;
    for id in ids.iter().take(MAX_EDITED) {
        if edited.contains(id) {
            continue;
        }
        // Vectors are left untouched, so editing only them records no undo step.
        let is_vector = before.node(*id).is_some_and(|n| matches!(n.kind, NodeKind::Vector { .. }));
        match if is_vector { Ok(()) } else { ensure_vector(s.doc_mut()?, *id) } {
            Ok(()) => edited.push(*id),
            Err(e) => first_err = first_err.or(Some(e)),
        }
    }
    let Some((&id, rest)) = edited.split_first() else {
        return Err(first_err.unwrap_or_else(|| bad("vector.edit.begin", "select a shape")));
    };
    let ds = s.ds_mut()?;
    let converted = (!std::sync::Arc::ptr_eq(&before, &ds.doc)).then(|| (ds.uid, ds.selection.clone(), ds.page));
    let mut ve = VectorEdit::new(id);
    ve.others = rest.iter().map(|o| EditPart::new(*o, vec![], vec![])).collect();
    ds.vector_edit = Some(ve);
    ds.selection = edited.clone();
    ds.text_edit = None;
    ds.revision += 1;
    if let Some((uid, selection, page)) = converted {
        s.record(uid, Some("Edit vector"), before, selection, page);
    }
    Ok(())
}

/// At most this many layers are edited at once.
const MAX_EDITED: usize = 500;

/// The edited layers left without a single segment: they draw nothing (isolated points included),
/// so their layer would only leave an empty box behind.
fn empty_layers(doc: &Document, ids: &[NodeId]) -> Vec<NodeId> {
    ids.iter().copied().filter(|id| network(doc, *id).is_some_and(|n| n.segments.is_empty())).collect()
}

/// Leave edit mode. Layers whose every point was deleted go with it (the undo step that deleted
/// the last points brings them back).
pub fn end(s: &mut Session) -> Result<()> {
    let empty = {
        let ds = s.ds()?;
        ds.vector_edit.as_ref().map(|ve| empty_layers(&ds.doc, &ve.parts().iter().map(|p| p.id).collect::<Vec<_>>())).unwrap_or_default()
    };
    if !empty.is_empty() {
        let doc = s.doc_mut()?;
        for id in &empty {
            let _ = doc.remove(*id);
        }
    }
    let ds = s.ds_mut()?;
    ds.vector_edit = None;
    ds.selection.retain(|id| !empty.contains(id));
    ds.revision += 1;
    s.tool.overlay = Default::default();
    Ok(())
}

pub fn editing(s: &Session) -> Result<VectorEdit> {
    s.ds()?.vector_edit.clone().ok_or_else(|| EngineError::Disabled("vector".into(), "not in vector edit mode".into()))
}

/// Replace the edit state (selection, tool, pen end) and repaint.
pub(crate) fn set_state(s: &mut Session, f: impl FnOnce(&mut VectorEdit)) -> Result<()> {
    let ds = s.ds_mut()?;
    if let Some(ve) = ds.vector_edit.as_mut() {
        let parts = (ve.box_angle != 0.0).then(|| ve.box_selection());
        f(ve);
        if parts.is_some_and(|parts| parts != ve.box_selection()) {
            ve.box_angle = 0.0;
        }
    }
    ds.revision += 1;
    Ok(())
}

pub fn set_tool(s: &mut Session, tool: VTool) -> Result<()> {
    s.tool.overlay = Default::default();
    set_state(s, |ve| {
        ve.tool = tool;
        // Hovering areas belongs to the Move tool: no layer's hover hatch stays.
        ve.set_region_hover(None, 0);
        if tool != VTool::Pen {
            ve.anchor = None;
            ve.pen_out = None;
        }
    })
}

/// Escape: end the pen's path first, then leave edit mode.
pub fn escape(s: &mut Session) -> Result<()> {
    let ve = editing(s)?;
    if ve.anchor.is_some() {
        s.tool.overlay.rubber = None;
        return set_state(s, |ve| {
            ve.anchor = None;
            ve.pen_out = None;
        });
    }
    end(s)
}

/// Parse `[i, ...]` from params.
fn indices(p: &Value, key: &str) -> Option<Vec<usize>> {
    match get(p, key) {
        Some(Value::Array(a)) => Some(a.iter().filter_map(f64_of).filter(|x| *x >= 0.0 && *x < 1e9).map(|x| x as usize).collect()),
        _ => None,
    }
}

fn index(cmd: &str, p: &Value, key: &str) -> Result<usize> {
    let v = req_num(cmd, p, key)?;
    if !(0.0..1e9).contains(&v) {
        return Err(bad(cmd, format!("`{key}` out of range")));
    }
    Ok(v as usize)
}

/// Delete the points and segments of `parts` (`heal` keeps paths through deleted points closed).
pub(crate) fn delete_selection(s: &mut Session, parts: Vec<EditPart>, heal: bool, then_select_next: bool) -> Result<()> {
    let doc = s.doc_mut()?;
    let mut next = Vec::new();
    for EditPart { id, vertices: verts, segments: segs, .. } in parts {
        let following = edit(doc, id, |net| {
            let following = if then_select_next { points_following(net, &verts) } else { Vec::new() };
            // Segments first (their indices refer to the network before points go).
            let segs: Vec<usize> =
                segs.into_iter().filter(|si| net.segments.get(*si).is_some_and(|x| !verts.contains(&x.a) && !verts.contains(&x.b))).collect();
            let pts: Vec<Point> = verts.iter().filter_map(|v| net.vertices.get(*v)).map(|v| v.point()).collect();
            ops::remove_segments(net, &segs);
            // Point indices may have shifted: find them again by position.
            let now: Vec<usize> = pts.iter().filter_map(|p| net.vertices.iter().position(|v| v.point() == *p)).collect();
            ops::delete_vertices(net, &now, heal);
            following.iter().filter_map(|p| net.vertices.iter().position(|v| v.point() == *p)).collect::<Vec<usize>>()
        })?;
        next.push((id, following));
    }
    set_state(s, |ve| {
        ve.clear_selection();
        ve.anchor = None;
        ve.pen_out = None;
        for (id, following) in next {
            if id == ve.id {
                ve.vertices = following;
            } else if let Some(o) = ve.others.iter_mut().find(|o| o.id == id) {
                o.vertices = following;
            }
        }
    })
}

fn points_following(net: &VectorNetwork, deleted: &[usize]) -> Vec<Point> {
    let step = |from: usize, forward: bool| {
        net.segments.iter().find_map(|sg| match forward {
            true => (sg.a == from).then_some(sg.b),
            false => (sg.b == from).then_some(sg.a),
        })
    };
    let mut out: Vec<Point> = Vec::new();
    for &v in deleted {
        let found = [true, false].into_iter().find_map(|forward| {
            let mut at = v;
            for _ in 0..net.vertices.len() {
                at = step(at, forward)?;
                if !deleted.contains(&at) {
                    return Some(at);
                }
            }
            None
        });
        if let Some(p) = found.and_then(|i| net.vertices.get(i)).map(|x| x.point())
            && !out.contains(&p)
        {
            out.push(p);
        }
    }
    out
}

/// The points a command acts on, per layer: `vertices` names points of the active layer; without
/// it, every edited layer's selected points (with `ends`, the ends of selected segments too).
fn point_sets(s: &Session, p: &Value, ends: bool) -> Result<Vec<(NodeId, Vec<usize>)>> {
    let ve = editing(s)?;
    if let Some(v) = indices(p, "vertices") {
        return Ok(vec![(ve.id, v)]);
    }
    let doc = s.doc()?;
    Ok(ve
        .parts()
        .into_iter()
        .filter_map(|part| {
            let pts = if ends { points_of(network(doc, part.id)?, &part.vertices, &part.segments) } else { part.vertices };
            (!pts.is_empty()).then_some((part.id, pts))
        })
        .collect())
}

/// Edit each layer's network with its points (`f` gets the layer's world transform too).
fn edit_sets(s: &mut Session, sets: Vec<(NodeId, Vec<usize>)>, f: impl Fn(&mut VectorNetwork, &[usize], Affine)) -> Result<()> {
    let doc = s.doc_mut()?;
    for (id, pts) in sets {
        let w = doc.world_transform(id);
        edit(doc, id, |net| f(net, &pts, w))?;
    }
    Ok(())
}

/// A page offset in the local units of a layer with world transform `w`.
pub(crate) fn local_offset(w: Affine, d: Vec2) -> Vec2 {
    let inv = w.inverse();
    inv * (Point::ZERO + d) - inv * Point::ZERO
}

/// `[[segment, start], ...]` from params.
fn handle_list(p: &Value, key: &str) -> Option<Vec<(usize, bool)>> {
    match get(p, key) {
        Some(Value::Array(a)) => Some(
            a.iter()
                .filter_map(|h| Some((h.get(0).and_then(f64_of).filter(|x| (0.0..1e9).contains(x))? as usize, h.get(1)?.as_bool()?)))
                .take(100_000)
                .collect(),
        ),
        _ => None,
    }
}

/// One axis of `vector.edit.position`: left alone, set, or relative to each point's own value.
#[derive(Clone, Copy)]
enum AxisEdit {
    Keep,
    Set(f64),
    Add(f64),
    Mul(f64),
    Div(f64),
}

impl AxisEdit {
    fn apply(self, cur: f64) -> Result<f64> {
        let v = match self {
            AxisEdit::Keep => cur,
            AxisEdit::Set(v) => v,
            AxisEdit::Add(n) => cur + n,
            AxisEdit::Mul(n) => cur * n,
            AxisEdit::Div(n) if n != 0.0 => cur / n,
            AxisEdit::Div(_) => return Err(bad("vector.edit.position", "cannot divide by zero")),
        };
        if v.is_finite() { Ok(v) } else { Err(bad("vector.edit.position", "the result is not a number")) }
    }
}

/// Parse `p[key]`: absent is `Keep`, a number is `Set`, `{add|mul|div: n}` is relative; anything else is refused.
fn axis_edit(p: &Value, key: &str) -> Result<AxisEdit> {
    let junk = || bad("vector.edit.position", format!("`{key}` must be a number or {{add|mul|div: number}}"));
    match get(p, key) {
        None => Ok(AxisEdit::Keep),
        Some(Value::Object(o)) => {
            let (Some((k, v)), 1) = (o.iter().next(), o.len()) else { return Err(junk()) };
            let n = match v {
                Value::Number(n) => n.as_f64().filter(|n| n.is_finite()),
                _ => None,
            }
            .ok_or_else(junk)?;
            match k.as_str() {
                "add" => Ok(AxisEdit::Add(n)),
                "mul" => Ok(AxisEdit::Mul(n)),
                "div" if n != 0.0 => Ok(AxisEdit::Div(n)),
                _ => Err(junk()),
            }
        }
        Some(v) => f64_of(v).filter(|_| !v.is_boolean()).map(AxisEdit::Set).ok_or_else(junk),
    }
}

/// The selected points (and selected segments' ends) of every edited layer, each in its own
/// layer's parent's coordinates (what the X/Y fields show), the active layer's first.
pub fn selected_parent_points(doc: &Document, ve: &VectorEdit) -> Vec<Point> {
    ve.parts()
        .into_iter()
        .flat_map(|part| {
            let Some(net) = network(doc, part.id) else { return Vec::new() };
            let t = doc.node(part.id).map(|n| n.transform).unwrap_or_default();
            points_of(net, &part.vertices, &part.segments).into_iter().filter_map(|v| net.vertices.get(v)).map(|v| t * v.point()).collect()
        })
        .collect()
}

/// Selection bounds' top-left in the parent's coordinates (the `x` and `y` of `vector.edit.bounds`).
pub fn selection_position(doc: &Document, ve: &VectorEdit) -> Option<Point> {
    let net = network(doc, ve.id)?;
    let t = doc.node(ve.id)?.transform;
    let pts: Vec<Point> = selected_points(net, ve).into_iter().filter_map(|v| net.vertices.get(v)).map(|v| t * v.point()).collect();
    let x = pts.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
    let y = pts.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
    (x.is_finite() && y.is_finite()).then(|| Point::new(x, y))
}

fn default_points(s: &Session, ve: &VectorEdit) -> Vec<usize> {
    s.doc().ok().and_then(|d| network(d, ve.id)).map(|n| selected_points(n, ve)).unwrap_or_default()
}

/// Selected points plus the ends of selected segments.
pub fn selected_points(net: &VectorNetwork, ve: &VectorEdit) -> Vec<usize> {
    points_of(net, &ve.vertices, &ve.segments)
}

/// Points `vertices` plus the ends of `segments`, sorted.
pub(crate) fn points_of(net: &VectorNetwork, vertices: &[usize], segments: &[usize]) -> Vec<usize> {
    let mut v = vertices.to_vec();
    for s in segments.iter().filter_map(|i| net.segments.get(*i)) {
        v.extend([s.a, s.b]);
    }
    v.sort_unstable();
    v.dedup();
    v
}

/// Keyboard in edit mode. Returns whether the key was used (others fall through to shortcuts).
pub fn key(s: &mut Session, name: &str, shift: bool, alt: bool, cmd: bool) -> Result<bool> {
    let Ok(ve) = editing(s) else { return Ok(false) };
    let nudge = |big: bool, s: &Session| if big { s.prefs.nudge_big } else { s.prefs.nudge_small };
    let arrow = match name {
        "Left" | "ArrowLeft" => Some((-1.0, 0.0)),
        "Right" | "ArrowRight" => Some((1.0, 0.0)),
        "Up" | "ArrowUp" => Some((0.0, -1.0)),
        "Down" | "ArrowDown" => Some((0.0, 1.0)),
        _ => None,
    };
    if let Some((dx, dy)) = arrow {
        if cmd || alt {
            return Ok(false);
        }
        let n = nudge(shift, s);
        s.execute("vector.edit.nudge", &json!({"dx": dx * n, "dy": dy * n}))?;
        return Ok(true);
    }
    match (name, shift, alt, cmd) {
        ("Escape", ..) => escape(s)?,
        // With the pen, Enter ends its path and goes on editing with the Move tool (#1430); the next
        // Enter leaves edit mode.
        ("Enter", ..) if ve.tool == VTool::Pen => set_tool(s, VTool::Move)?,
        ("Enter", ..) => end(s)?,
        ("Backspace" | "Delete", false, false, false) if ve.tool == VTool::Width => {
            // The selected width point (nothing else is selected with the Variable width tool).
            if let Some(i) = ve.width_point {
                s.execute("vector.edit.widthPoint", &json!({"action": "remove", "index": i}))?;
            }
        }
        ("Backspace" | "Delete", heal, false, false) => {
            s.execute(if heal { "vector.deleteHeal" } else { "vector.edit.delete" }, &json!({}))?;
        }
        ("A", false, false, true) => {
            s.execute("vector.edit.selectAll", &json!({}))?;
        }
        ("J", smooth, false, true) => {
            s.execute(if smooth { "vector.smoothJoin" } else { "vector.join" }, &json!({}))?;
        }
        ("V", false, false, false) => set_tool(s, VTool::Move)?,
        ("P", false, false, false) => set_tool(s, VTool::Pen)?,
        // B (Shift+B still works, as it did before).
        ("B", _, false, false) => set_tool(s, VTool::Paint)?,
        ("Q", false, false, false) => set_tool(s, VTool::Lasso)?,
        ("X", false, false, false) => set_tool(s, VTool::Cut)?,
        ("E", true, false, false) => set_tool(s, VTool::Eraser)?,
        ("W", true, false, false) => set_tool(s, VTool::Width)?,
        _ => return Ok(false),
    }
    Ok(true)
}

fn join_cmd(s: &mut Session, smooth: bool) -> Result<Value> {
    let ve = editing(s)?;
    let doc = s.doc()?;
    let net = network(doc, ve.id).ok_or_else(|| bad("vector.join", "not a vector"))?;
    let verts = selected_points(net, &ve);
    let joins = edit(s.doc_mut()?, ve.id, |net| ops::join(net, &verts, smooth))?;
    set_state(s, |ve| ve.segments.clear())?;
    Ok(json!({"joins": joins}))
}

/// `vector.join` / `vector.smoothJoin` while editing: join the selected points.
pub fn join_in_edit_mode(s: &mut Session, smooth: bool) -> Option<Result<Value>> {
    editing(s).ok()?;
    Some(join_cmd(s, smooth))
}

/// Page point → the edited node's local coordinates.
fn local(s: &Session, id: NodeId, p: &Value, cmd: &str) -> Result<Point> {
    let pt = Point::new(req_num(cmd, p, "x")?, req_num(cmd, p, "y")?);
    Ok(s.doc()?.world_transform(id).inverse() * pt)
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "vector.edit.begin",
            "Edit vector",
            "{id? | ids?} (default the selection; several layers are edited at once, the first active; converts shapes to vectors)",
            false,
            |s, p| {
                let ids = targets(s, p);
                begin_many(s, &ids)?;
                let ve = editing(s)?;
                Ok(json!({"id": ve.id, "layers": ve.parts().iter().map(|p| p.id).collect::<Vec<_>>()}))
            }
        ),
        spec!("vector.edit.end", "Done editing", "{}", false, |s, _| {
            end(s)?;
            Ok(json!({"ok": true}))
        }),
        spec!("vector.edit.state", "Vector edit state", "{} → page-space overlay plus the local network", false, |s, _| {
            let ve = editing(s)?;
            let doc = s.doc()?;
            let o = overlay(doc, &ve).map(|o| serde_json::to_value(o).unwrap_or(Value::Null)).unwrap_or(Value::Null);
            let net = network(doc, ve.id).map(|n| serde_json::to_value(n).unwrap_or(Value::Null)).unwrap_or(Value::Null);
            let mirroring: Vec<&str> = network(doc, ve.id).map(|n| (0..n.vertices.len()).map(|v| n.mirroring(v).id()).collect()).unwrap_or_default();
            let layers: Vec<NodeId> = ve.parts().iter().map(|p| p.id).collect();
            let others: Vec<Value> = ve
                .others
                .iter()
                .map(|o| {
                    json!({"id": o.id, "vertices": o.vertices, "segments": o.segments, "regions": o.regions,
                        "regionVertices": o.region_vertices, "regionHover": o.region_hover})
                })
                .collect();
            Ok(json!({"id": ve.id, "tool": ve.tool.id(), "overlay": o, "network": net, "mirroring": mirroring,
                "widthPoints": width_handles(doc, &ve, 1.0), "widthPoint": ve.width_point, "layers": layers, "others": others,
                "eraserCap": ve.eraser_cap, "handles": ve.handles, "regions": ve.regions, "regionVertices": ve.region_vertices, "regionHover": ve.region_hover}))
        }),
        spec!("vector.edit.tool", "Vector edit tool", "{tool: move|pen|bend|paint|lasso|cut|eraser|width}", false, |s, p| {
            editing(s)?;
            let t = string(p, "tool").and_then(|t| VTool::from_id(&t)).ok_or_else(|| bad("vector.edit.tool", "unknown tool"))?;
            set_tool(s, t)?;
            Ok(json!({"tool": t.id()}))
        }),
        spec!(
            "vector.edit.select",
            "Select points",
            "{vertices?: [i, ...], segments?: [i, ...], handles?: [[segment, start], ...], regions?: [i, ...] (filled regions, with their points), id? (an edited layer, made active), add? (keeps the selection, other edited layers' regions included)}",
            false,
            |s, p| {
            let ve = editing(s)?;
            let layer = id(p, "id").unwrap_or(ve.id);
            if !ve.edits(layer) {
                return Err(bad("vector.edit.select", "that layer isn't being edited"));
            }
            let (v, sg, add) =
                (indices(p, "vertices").unwrap_or_default(), indices(p, "segments").unwrap_or_default(), boolean(p, "add").unwrap_or(false));
            let handles = handle_list(p, "handles").unwrap_or_default();
            let regions = indices(p, "regions").unwrap_or_default();
            let net = network(s.doc()?, layer).cloned().unwrap_or_default();
            set_state(s, |ve| {
                if !add {
                    ve.clear_selection();
                }
                ve.activate(layer);
                // Points named here are selected in their own right.
                ve.region_vertices.retain(|x| !v.contains(x));
                ve.vertices.extend(v);
                ve.segments.extend(sg);
                for h in handles {
                    if !ve.handles.contains(&h) {
                        ve.handles.push(h);
                    }
                }
                for r in regions.into_iter().filter(|r| *r < net.regions.len()).take(100_000) {
                    if !ve.regions.contains(&r) {
                        ve.regions.push(r);
                        for v in net.region_points(r) {
                            if !ve.vertices.contains(&v) {
                                ve.vertices.push(v);
                                ve.region_vertices.push(v);
                            }
                        }
                    }
                }
                ve.track_regions(&net);
            })?;
            let doc = s.doc()?.clone();
            let ds = s.ds_mut()?;
            if let Some(ve) = ds.vector_edit.as_mut()
                && let Some(net) = network(&doc, ve.id)
            {
                ve.vertices.sort_unstable();
                ve.vertices.dedup();
                ve.segments.sort_unstable();
                ve.segments.dedup();
                ve.clamp(net);
            }
            Ok(json!({"ok": true}))
        }
        ),
        spec!("vector.edit.selectIsland", "Select Island", "{} (connected points of the selected points or segments)", false, |s, _| {
            let sets = point_sets(s, &json!({}), true)?;
            if sets.is_empty() {
                return Err(bad("vector.edit.selectIsland", "select a point or segment first"));
            }
            let doc = s.doc()?;
            let mut islands = std::collections::HashMap::new();
            for (id, points) in sets {
                if let Some(net) = network(doc, id) {
                    let vertices = ops::parts(net)
                        .into_iter()
                        .filter(|part| part.iter().any(|v| points.binary_search(v).is_ok()))
                        .flatten()
                        .collect();
                    islands.insert(id, vertices);
                }
            }
            set_state(s, |ve| {
                ve.clear_selection();
                ve.vertices = islands.remove(&ve.id).unwrap_or_default();
                for part in &mut ve.others {
                    part.vertices = islands.remove(&part.id).unwrap_or_default();
                }
            })?;
            Ok(json!({"ok": true}))
        }),
        spec!("vector.edit.selectAll", "Select all points", "{} (in every edited layer)", false, |s, _| {
            let ve = editing(s)?;
            let doc = s.doc()?;
            let counts: Vec<usize> = ve.parts().iter().map(|p| network(doc, p.id).map_or(0, |n| n.vertices.len())).collect();
            set_state(s, |ve| {
                ve.clear_selection();
                ve.vertices = (0..counts.first().copied().unwrap_or(0)).collect();
                for (o, n) in ve.others.iter_mut().zip(counts.iter().skip(1)) {
                    o.vertices = (0..*n).collect();
                }
            })?;
            Ok(json!({"count": counts.iter().sum::<usize>()}))
        }),
        spec!(
            "vector.edit.moveVertices",
            "Move points",
            "{vertices?, dx, dy} (local units; default the selected points of every edited layer)",
            true,
            |s, p| {
                let sets = point_sets(s, p, true)?;
                let d = Vec2::new(num_or(p, "dx", 0.0), num_or(p, "dy", 0.0));
                edit_sets(s, sets, |net, v, _| ops::move_vertices(net, v, d))?;
                Ok(json!({"ok": true}))
            }
        ),
        spec!("vector.edit.nudge", "Nudge points", "{dx, dy} (page units; the selected points of every edited layer)", true, |s, p| {
            let sets = point_sets(s, &json!({}), true)?;
            let d = Vec2::new(num_or(p, "dx", 0.0), num_or(p, "dy", 0.0));
            edit_sets(s, sets, |net, v, w| ops::move_vertices(net, v, local_offset(w, d)))?;
            Ok(json!({"ok": true}))
        }),
        spec!(
            "vector.edit.position",
            "Point position",
            "{x?, y?}: each a number (every selected point's own coordinate becomes it) or {add: n}, {mul: n} or {div: n} (applied to each selected point's own coordinate); in the parent's coordinates; the selected points of every edited layer",
            true,
            |s, p| {
                let (ax, ay) = (axis_edit(p, "x")?, axis_edit(p, "y")?);
                let doc = s.doc()?;
                // Work out every layer's moves before changing any, so a refused value changes nothing.
                let mut layers: Vec<(NodeId, Vec<(usize, Vec2)>)> = Vec::new();
                for (id, pts) in point_sets(s, &json!({}), true)? {
                    let Some(net) = network(doc, id) else { continue };
                    let t = doc.node(id).map(|n| n.transform).unwrap_or_default();
                    let inv = t.inverse();
                    let mut moves: Vec<(usize, Vec2)> = Vec::new();
                    for i in pts {
                        let Some(v) = net.vertices.get(i) else { continue };
                        let cur = t * v.point();
                        let target = Point::new(ax.apply(cur.x)?, ay.apply(cur.y)?);
                        let d = inv * target - v.point();
                        if !(d.x.is_finite() && d.y.is_finite()) {
                            return Err(bad("vector.edit.position", "the result is not a number"));
                        }
                        moves.push((i, d));
                    }
                    if !moves.is_empty() {
                        layers.push((id, moves));
                    }
                }
                if layers.is_empty() {
                    return Err(bad("vector.edit.position", "select points"));
                }
                let doc = s.doc_mut()?;
                for (id, moves) in layers {
                    // Points of a layer that all share one offset move as one, so moving every
                    // point of a layer by one offset still carries the regions' paint frames, as a
                    // drag of all of them does. Otherwise no one move covers every point, so each
                    // point moves alone.
                    let d0 = moves[0].1;
                    let uniform = moves.iter().all(|(_, d)| (*d - d0).hypot() < 1e-9);
                    edit(doc, id, |net| {
                        if uniform {
                            let all: Vec<usize> = moves.iter().map(|(i, _)| *i).collect();
                            ops::move_vertices(net, &all, d0);
                        } else {
                            for (i, d) in &moves {
                                ops::move_vertices(net, &[*i], *d);
                            }
                        }
                    })?;
                }
                Ok(json!({"ok": true}))
            }
        ),
        spec!("vector.edit.setHandle", "Set handle", "{segment, start (bool), x, y (local), independent?}", true, |s, p| {
            let ve = editing(s)?;
            let seg = index("vector.edit.setHandle", p, "segment")?;
            let start = boolean(p, "start").unwrap_or(true);
            let pt = Point::new(req_num("vector.edit.setHandle", p, "x")?, req_num("vector.edit.setHandle", p, "y")?);
            let independent = boolean(p, "independent").unwrap_or(false);
            edit(s.doc_mut()?, ve.id, |net| {
                let Some(sg) = net.segments.get(seg).copied() else { return };
                let Some(v) = net.vertices.get(if start { sg.a } else { sg.b }).copied() else { return };
                ops::set_handle(net, seg, start, (pt.x - v.x, pt.y - v.y), independent);
            })?;
            Ok(json!({"ok": true}))
        }),
        spec!(
            "vector.edit.moveHandles",
            "Move handles",
            "{dx, dy (page units), handles?: [[segment, start], ...] (default the selected handles), independent?}",
            true,
            |s, p| {
                let ve = editing(s)?;
                let handles = handle_list(p, "handles").unwrap_or_else(|| ve.handles.clone());
                if handles.is_empty() {
                    return Err(bad("vector.edit.moveHandles", "select handles"));
                }
                let doc = s.doc_mut()?;
                let d = local_offset(doc.world_transform(ve.id), Vec2::new(num_or(p, "dx", 0.0), num_or(p, "dy", 0.0)));
                let independent = boolean(p, "independent").unwrap_or(false);
                edit(doc, ve.id, |net| ops::move_handles(net, &handles, d, independent))?;
                Ok(json!({"ok": true}))
            }
        ),
        spec!("vector.edit.mirroring", "Handle mirroring", "{mode: none|angle|angleAndLength, vertices?}", true, |s, p| {
            let mode = string(p, "mode")
                .and_then(|m| HandleMirroring::from_id(&m))
                .ok_or_else(|| bad("vector.edit.mirroring", "mode: none, angle or angleAndLength"))?;
            let sets = point_sets(s, p, true)?;
            edit_sets(s, sets, |net, v, _| ops::set_mirroring(net, v, mode))?;
            Ok(json!({"ok": true}))
        }),
        spec!("vector.edit.smooth", "Smooth or sharpen points", "{vertices?, smooth? (default true)}", true, |s, p| {
            let smooth = boolean(p, "smooth").unwrap_or(true);
            let sets = point_sets(s, p, false)?;
            edit_sets(s, sets, |net, v, _| {
                for vi in v {
                    if smooth {
                        ops::auto_smooth(net, *vi);
                    } else {
                        ops::make_sharp(net, *vi);
                    }
                }
            })?;
            Ok(json!({"ok": true}))
        }),
        spec!("vector.edit.bend", "Bend segment", "{segment, t (0..1), x, y (page point the curve passes through)}", true, |s, p| {
            let ve = editing(s)?;
            let seg = index("vector.edit.bend", p, "segment")?;
            let t = num_or(p, "t", 0.5);
            let lp = local(s, ve.id, p, "vector.edit.bend")?;
            edit(s.doc_mut()?, ve.id, |net| ops::bend(net, seg, t, lp))?;
            Ok(json!({"ok": true}))
        }),
        spec!("vector.edit.addVertex", "Add point", "{segment, t (0..1)}", true, |s, p| {
            let ve = editing(s)?;
            let seg = index("vector.edit.addVertex", p, "segment")?;
            let t = num_or(p, "t", 0.5);
            let v =
                edit(s.doc_mut()?, ve.id, |net| ops::split_segment(net, seg, t))?.ok_or_else(|| bad("vector.edit.addVertex", "no such segment"))?;
            set_state(s, |ve| {
                ve.vertices = vec![v];
                ve.segments.clear();
            })?;
            Ok(json!({"vertex": v}))
        }),
        spec!("vector.deleteHeal", "Delete and heal selection", "{vertices?} (default the selected points of every edited layer)", true, |s, p| {
            let parts = point_sets(s, p, false)?.into_iter().map(|(id, vertices)| EditPart::new(id, vertices, vec![])).collect();
            delete_selection(s, parts, true, true)?;
            Ok(json!({"ok": true}))
        }),
        spec!("vector.edit.delete", "Delete points", "{vertices?, segments?} (default the selection in every edited layer)", true, |s, p| {
            let ve = editing(s)?;
            let parts = match (indices(p, "vertices"), indices(p, "segments")) {
                (None, None) => ve.parts(),
                (v, sg) => vec![EditPart::new(ve.id, v.unwrap_or_default(), sg.unwrap_or_default())],
            };
            delete_selection(s, parts, false, true)?;
            Ok(json!({"ok": true}))
        }),
        spec!("vector.edit.cornerRadius", "Point corner radius", "{radius, vertices?}", true, |s, p| {
            let r = req_num("vector.edit.cornerRadius", p, "radius")?.clamp(0.0, 1e6);
            let sets = point_sets(s, p, true)?;
            edit_sets(s, sets, |net, v, _| set_points(net, v, |x| x.radius = r))?;
            Ok(json!({"ok": true}))
        }),
        spec!(
            "vector.edit.strokeCap",
            "Point stroke cap",
            "{cap: none|round|square|lineArrow|triangleArrow|reversedTriangle|circleFilled|diamondFilled|null (the layer's), vertices?} — where the stroke ends at these points",
            true,
            |s, p| {
                let cap = point_style::<StrokeCap>("vector.edit.strokeCap", p, "cap")?;
                let sets = point_sets(s, p, true)?;
                edit_sets(s, sets, |net, v, _| set_points(net, v, |x| x.cap = cap))?;
                Ok(json!({"ok": true}))
            }
        ),
        spec!(
            "vector.edit.strokeJoin",
            "Point stroke join",
            "{join: miter|bevel|round|null (the layer's), vertices?} — how the stroke turns at these points",
            true,
            |s, p| {
                let join = point_style::<StrokeJoin>("vector.edit.strokeJoin", p, "join")?;
                let sets = point_sets(s, p, true)?;
                edit_sets(s, sets, |net, v, _| set_points(net, v, |x| x.join = join))?;
                Ok(json!({"ok": true}))
            }
        ),
        spec!(
            "vector.edit.paint",
            "Paint bucket",
            "{x, y} | {points: [[x, y], ...]} (page points: fills or unfills the closed area under the first, and does the same to the areas under the rest, like a drag)",
            true,
            |s, p| {
                let ve = editing(s)?;
                let pts = match get(p, "points") {
                    Some(Value::Array(a)) => a.iter().filter_map(|q| Some(Point::new(q.get(0).and_then(f64_of)?, q.get(1).and_then(f64_of)?))).take(10_000).collect(),
                    _ => vec![Point::new(req_num("vector.edit.paint", p, "x")?, req_num("vector.edit.paint", p, "y")?)],
                };
                let inv = s.doc()?.world_transform(ve.id).inverse();
                let local: Vec<Point> = pts.iter().map(|q| inv * *q).collect();
                let filled = paint_all(s.doc_mut()?, ve.id, &local)?;
                Ok(json!({"filled": filled}))
            }
        ),
        spec!(
            "vector.edit.cut",
            "Cut path",
            "{segment, t?} | {vertex} | {from: [x, y], to: [x, y]} (page: cuts every path the line crosses; parts that come apart move to layers of their own)",
            true,
            |s, p| {
            let ve = editing(s)?;
            let pair = |k: &str| get(p, k).and_then(|q| Some(Point::new(q.get(0).and_then(f64_of)?, q.get(1).and_then(f64_of)?)));
            if let (Some(a), Some(b)) = (pair("from"), pair("to")) {
                let layers = cut_across(s, a, b)?;
                return Ok(json!({"layers": layers}));
            }
            let ends = if let Some(v) = num(p, "vertex") {
                let v = if v >= 0.0 { v as usize } else { usize::MAX };
                edit(s.doc_mut()?, ve.id, |net| ops::cut_vertex(net, v))?
            } else {
                let seg = index("vector.edit.cut", p, "segment")?;
                let t = num_or(p, "t", 0.5);
                edit(s.doc_mut()?, ve.id, |net| ops::cut_segment(net, seg, t))?.map(|(a, b)| vec![a, b]).unwrap_or_default()
            };
            if ends.is_empty() {
                return Err(bad("vector.edit.cut", "nothing to cut there"));
            }
            set_state(s, |ve| {
                ve.vertices = ends.clone();
                ve.segments.clear();
            })?;
            Ok(json!({"vertices": ends}))
        }
        ),
        spec!("vector.edit.eraserCap", "Eraser end caps", "{cap: round|square|null (inherit the layer's)}", false, |s, p| {
            editing(s)?;
            let cap = point_style::<StrokeCap>("vector.edit.eraserCap", p, "cap")?;
            if !matches!(cap, None | Some(StrokeCap::Round | StrokeCap::Square)) {
                return Err(bad("vector.edit.eraserCap", "expected round, square or null"));
            }
            set_state(s, |ve| ve.eraser_cap = cap)?;
            Ok(json!({"cap": cap}))
        }),
        spec!(
            "vector.edit.erase",
            "Erase",
            "{points: [[x, y], ...] (page), radius? (page units, default 8)} — removes the parts of paths the brush passes over",
            true,
            |s, p| {
                let ve = editing(s)?;
                let w = s.doc()?.world_transform(ve.id);
                let inv = w.inverse();
                let scale = w.determinant().abs().sqrt().max(1e-9);
                let r = num_or(p, "radius", 8.0).clamp(0.01, 1e5) / scale;
                let pts: Vec<Point> = match get(p, "points") {
                    Some(Value::Array(a)) => {
                        a.iter().filter_map(|q| Some(inv * Point::new(q.get(0).and_then(f64_of)?, q.get(1).and_then(f64_of)?))).take(10_000).collect()
                    }
                    _ => vec![],
                };
                let changed = edit(s.doc_mut()?, ve.id, |net| pts.iter().fold(false, |acc, c| ops::erase_with_cap(net, *c, r, ve.eraser_cap) | acc))?;
                set_state(s, |ve| {
                    ve.vertices.clear();
                    ve.segments.clear();
                })?;
                Ok(json!({"changed": changed}))
            }
        ),
        spec!("vector.edit.connect", "Connect points", "{a, b} (adds a straight segment)", true, |s, p| {
            let ve = editing(s)?;
            let (a, b) = (index("vector.edit.connect", p, "a")?, index("vector.edit.connect", p, "b")?);
            let seg = edit(s.doc_mut()?, ve.id, |net| ops::connect(net, a, b, (0.0, 0.0), (0.0, 0.0)))?
                .ok_or_else(|| bad("vector.edit.connect", "can't connect those points"))?;
            Ok(json!({"segment": seg}))
        }),
        spec!("vector.edit.lasso", "Lasso select", "{points: [[x, y], ...] (page), add?}", false, |s, p| {
            let ve = editing(s)?;
            let poly: Vec<Point> = match get(p, "points") {
                Some(Value::Array(a)) => {
                    a.iter().filter_map(|q| Some(Point::new(q.get(0).and_then(f64_of)?, q.get(1).and_then(f64_of)?))).take(100_000).collect()
                }
                _ => vec![],
            };
            let doc = s.doc()?;
            let found: Vec<(NodeId, Vec<usize>)> = ve.parts().iter().map(|part| (part.id, vertices_in_polygon(doc, part.id, &poly))).collect();
            let add = boolean(p, "add").unwrap_or(false);
            set_state(s, |ve| {
                if !add {
                    ve.clear_selection();
                }
                for (id, vs) in &found {
                    add_points(ve, *id, vs);
                }
            })?;
            Ok(json!({"vertices": found.first().map(|f| f.1.clone()).unwrap_or_default(),
                "layers": found.iter().map(|(id, v)| json!({"id": id, "vertices": v})).collect::<Vec<_>>()}))
        }),
        spec!(
            "vector.edit.pen",
            "Pen point",
            "{x, y (page), dx?, dy? (handle drag)} — continues from the pen's open end; clicking a point connects to it",
            true,
            |s, p| {
                let ve = editing(s)?;
                let pt = Point::new(req_num("vector.edit.pen", p, "x")?, req_num("vector.edit.pen", p, "y")?);
                let drag = Vec2::new(num_or(p, "dx", 0.0), num_or(p, "dy", 0.0));
                let v = s.pen_click(&ve, pt, drag, 1.0)?;
                Ok(json!({"vertex": v}))
            }
        ),
        spec!("vector.edit.penEnd", "End pen path", "{}", false, |s, _| {
            editing(s)?;
            set_state(s, |ve| {
                ve.anchor = None;
                ve.pen_out = None;
            })?;
            Ok(json!({"ok": true}))
        }),
    ]
    .into_iter()
    .chain(transform::specs())
    .chain(width::specs())
    .collect()
}

/// The Cut tool dragged across the edited vector from page point `a` to `b`: the paths the line
/// crosses are cut there, and every part that comes apart moves to a layer of its own above it
/// (the part holding the first point stays). Returns the layers, the edited one first.
pub(crate) fn cut_across(s: &mut Session, a: Point, b: Point) -> Result<Vec<NodeId>> {
    let id = editing(s)?.id;
    let doc = s.doc_mut()?;
    let inv = doc.world_transform(id).inverse();
    let ends = edit(doc, id, |net| ops::cut_across(net, inv * a, inv * b))?;
    if ends.is_empty() {
        return Err(bad("vector.edit.cut", "drag across a path to cut it"));
    }
    let net = network(doc, id).cloned().unwrap_or_default();
    let parts = ops::parts(&net);
    let mut layers = vec![id];
    if let [first, rest @ ..] = parts.as_slice()
        && !rest.is_empty()
    {
        let parent = doc.get(id)?.parent.ok_or_else(|| bad("vector.edit.cut", "no parent"))?;
        let at = doc.index_in_parent(id).map(|i| i + 1);
        for part in rest.iter().rev() {
            let copy = doc.duplicate_into(id, parent, at)?;
            *network_mut(doc, copy)? = ops::part(&net, part);
            refit(doc, copy)?;
            layers.insert(1, copy);
        }
        *network_mut(doc, id)? = ops::part(&net, first);
        refit(doc, id)?;
    }
    set_state(s, |ve| {
        ve.vertices.clear();
        ve.segments.clear();
    })?;
    Ok(layers)
}

/// The paint bucket on node `id` at local points `pts`: the first fills or unfills the closed area
/// under it, the others get the same (points outside closed areas are skipped). A vector without
/// fills gets the default fill so the painted area shows.
pub fn paint_all(doc: &mut Document, id: NodeId, pts: &[Point]) -> Result<bool> {
    let inherited = doc.get(id)?.fills.clone();
    let filled = edit(doc, id, |net| {
        let mut want = None;
        for p in pts {
            want = net.paint_to_with(*p, want, Some(&inherited)).or(want);
        }
        want
    })?
    .ok_or_else(|| bad("vector.edit.paint", "click inside a closed area"))?;
    let n = doc.get_mut(id)?;
    if filled && n.fills.iter().all(|f| !f.visible) {
        let default = figcraft_color::Paint::solid(figcraft_color::Color::DEFAULT_SHAPE);
        let targets: std::collections::BTreeSet<usize> = match &n.kind {
            NodeKind::Vector { network } => pts.iter().filter_map(|point| network.region_at(*point)).collect(),
            _ => std::collections::BTreeSet::new(),
        };
        if let NodeKind::Vector { network } = &mut n.kind {
            for (index, region) in network.regions.iter_mut().enumerate() {
                if region.fills.is_none() && !targets.contains(&index) {
                    // Freeze an untouched inherited region before adding a node-wide default.
                    region.fills = Some(Vec::new());
                }
            }
        }
        n.fills = vec![default];
    }
    Ok(filled)
}

/// The fills the Fill section shows for layer `id` while regions of it are selected in edit
/// mode: see [`selected_regions_fills`].
pub fn selected_region_fills(s: &Session, id: NodeId) -> Option<Option<Vec<figcraft_color::Paint>>> {
    selected_regions_fills(s, &[id])
}

/// The fills the Fill section shows for layers `ids` while regions of them are selected in edit
/// mode (in one edited layer or several): the stack those regions share (their own, else their
/// layer's), `Some(None)` when they differ (mixed), `None` when none of them is selected (the
/// layers' fills show). The fill commands edit the same regions then (#1875).
pub fn selected_regions_fills(s: &Session, ids: &[NodeId]) -> Option<Option<Vec<figcraft_color::Paint>>> {
    selected_regions_fills_in(s, s.doc().ok()?, ids)
}

/// Like [`selected_regions_fills`], reading the fills from `doc` (e.g. the saved document while a
/// hover preview is active).
pub fn selected_regions_fills_in(s: &Session, doc: &Document, ids: &[NodeId]) -> Option<Option<Vec<figcraft_color::Paint>>> {
    let mut stacks = selected_regions(s, ids)?.into_iter().flat_map(|(id, regions)| {
        let (node, net) = (doc.node(id), network(doc, id));
        regions
            .into_iter()
            .filter_map(move |r| Some(net?.regions.get(r)?.fills.clone().unwrap_or_else(|| node.map(|n| n.fills.clone()).unwrap_or_default())))
    });
    let first = stacks.next()?;
    Some(stacks.all(|st| st == first).then_some(first))
}

/// Regions of several vectors: each layer with the indexes of its regions.
pub type RegionSets = Vec<(NodeId, Vec<usize>)>;

/// The regions selected in vector edit mode in each of layers `ids` that has some (sorted, each
/// once, in the order of `ids`), when every one of `ids` is being edited and a region of one of
/// them is selected; `None` otherwise (the layers' own fills are edited then).
pub fn selected_regions(s: &Session, ids: &[NodeId]) -> Option<RegionSets> {
    let ds = s.ds().ok()?;
    let ve = ds.vector_edit.as_ref().filter(|ve| ve.any_regions())?;
    if ids.is_empty() || !ids.iter().all(|id| ve.edits(*id)) {
        return None;
    }
    let mut out: Vec<(NodeId, Vec<usize>)> = Vec::new();
    for &id in ids {
        let count = network(&ds.doc, id).map_or(0, |n| n.regions.len());
        let mut regions: Vec<usize> = ve.regions_of(id).iter().copied().filter(|r| *r < count).collect();
        regions.sort_unstable();
        regions.dedup();
        if !regions.is_empty() && !out.iter().any(|(o, _)| *o == id) {
            out.push((id, regions));
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Add points `vs` of edited layer `id` to its selection.
pub(crate) fn add_points(ve: &mut VectorEdit, id: NodeId, vs: &[usize]) {
    let list = if id == ve.id { Some(&mut ve.vertices) } else { ve.others.iter_mut().find(|o| o.id == id).map(|o| &mut o.vertices) };
    if let Some(list) = list {
        for v in vs {
            if !list.contains(v) {
                list.push(*v);
            }
        }
    }
}

/// Set something on points `v` of a network.
fn set_points(net: &mut VectorNetwork, v: &[usize], f: impl Fn(&mut Vertex)) {
    for i in v {
        if let Some(x) = net.vertices.get_mut(*i) {
            f(x);
        }
    }
}

/// A point's own cap or join from `key`: a name, or `null` for the layer's.
fn point_style<T: serde::de::DeserializeOwned>(cmd: &str, p: &Value, key: &str) -> Result<Option<T>> {
    match p.get(key) {
        None => Err(bad(cmd, format!("`{key}` required (null for the layer's)"))),
        Some(Value::Null) => Ok(None),
        Some(v) => enum_of(v).map(Some).ok_or_else(|| bad(cmd, format!("unknown {key}"))),
    }
}
