use super::handles::selected_end_at;
use super::{
    Affine, Document, Gesture, Guide, Node, NodeId, NodeKind, PEN_STEP, PenPath, Point, PointerEvent, Result, Session, StrokeAlign, ToolId, Vec2,
    VectorNetwork, at_angle_step, frame_at, json, pen_handles,
};
use crate::vectoredit::VTool;

/// Pen pressure along drawn samples as width profile points `[t, scale]`: `t` by length, at most
/// 32 points, medium pressure (0.5) at the stroke weight, from a tenth to twice it. `None` when no
/// sample has pressure.
pub(crate) fn pressure_profile(points: &[Point], pressure: &[Option<f32>]) -> Option<Vec<[f64; 2]>> {
    if pressure.iter().all(Option::is_none) {
        return None;
    }
    let mut lengths = vec![0.0];
    for w in points.windows(2) {
        let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
        lengths.push(lengths.last().copied().unwrap_or(0.0) + (*b - *a).hypot());
    }
    let total = lengths.last().copied().unwrap_or(0.0);
    if !(total.is_finite() && total > 0.0) {
        return None;
    }
    let at = |i: usize| f64::from(pressure.get(i).copied().flatten().filter(|p| p.is_finite()).unwrap_or(0.5).clamp(0.0, 1.0));
    let n = points.len().clamp(2, 32);
    let profile = (0..n).map(|k| {
        let t = k as f64 / (n - 1) as f64;
        let s = t * total;
        let i = lengths.partition_point(|l| *l < s).min(lengths.len().saturating_sub(1));
        let p = match (i.checked_sub(1).and_then(|j| lengths.get(j)), lengths.get(i)) {
            (Some(a), Some(b)) if b > a => at(i - 1) + (at(i) - at(i - 1)) * ((s - a) / (b - a)),
            _ => at(i),
        };
        [t, (p / 0.5).clamp(0.1, 2.0)]
    });
    Some(profile.collect())
}

/// A frame or section drawn around layers takes those of its siblings that lie fully inside it
/// (visible and unlocked ones, in their order; a frame never takes a section). Not in auto layout,
/// where the new frame is one more item of the flow.
pub(super) fn take_enclosed(doc: &mut Document, drawn: NodeId) -> Result<()> {
    let Some(n) = doc.node(drawn) else { return Ok(()) };
    let section = matches!(n.kind, NodeKind::Section { .. });
    let (Some(parent), Some(area)) = (n.parent.and_then(|p| doc.node(p)), doc.world_bounds(drawn)) else { return Ok(()) };
    if parent.layout.is_some() {
        return Ok(());
    }
    let inside: Vec<NodeId> = parent
        .children
        .iter()
        .copied()
        .filter(|c| *c != drawn && doc.node(*c).is_some_and(|k| k.visible && !k.locked && (section || !matches!(k.kind, NodeKind::Section { .. }))))
        .filter(|c| doc.world_bounds(*c).is_some_and(|b| area.contains(b.origin()) && area.contains(Point::new(b.x1, b.y1))))
        .collect();
    for c in inside {
        doc.reparent(c, drawn, None)?;
    }
    Ok(())
}

impl Session {
    /// The pen tool's snapped position for `ev`: its path's vector (or, before it has one, its first
    /// point) counts among the targets.
    pub(super) fn snap_pen_tool(&mut self, ev: &PointerEvent) -> Result<(Point, Vec<Guide>)> {
        let (id, extra) = match &self.tool.pen {
            Some(pen) if pen.id.is_some() => (pen.id, Vec::new()),
            Some(pen) => (None, pen.points.iter().map(|(p, _, _)| *p).collect()),
            None => (None, Vec::new()),
        };
        self.snap_pen(ev, id, &extra)
    }

    pub(super) fn pen_down(&mut self, ev: &PointerEvent) -> Result<()> {
        self.tool.overlay.guides.clear();
        // The segment being placed shows as itself while the press lasts.
        self.tool.overlay.rubber = None;
        self.tool.overlay.rubber_handle = None;
        let p = if ev.shift { ev.p() } else { self.snap_pen_tool(ev)?.0 };
        let (doc, page) = {
            let ds = self.ds()?;
            (ds.doc.clone(), ds.page)
        };
        // With an open path selected, a click on one of its end points continues it in edit mode.
        if self.tool.pen.is_none()
            && let Some((id, v)) = selected_end_at(&doc, &self.selection(), ev.p(), 8.0 / ev.zoom.max(1e-6))
        {
            return self.edit_vector_with(id, VTool::Pen, Some(v));
        }
        let pen = self.tool.pen.get_or_insert_with(PenPath::default);
        // Clicking the first anchor closes the path.
        if pen.points.len() > 2
            && let Some((first, _, _)) = pen.points.first()
            && (*first - p).hypot() * ev.zoom < 8.0
        {
            pen.closed = true;
            self.pen_update()?;
            return self.pen_finish();
        }
        // Clicking another of its own anchors (not the last) connects there and ends the path.
        let near = |q: &Point| (*q - p).hypot() * ev.zoom < 8.0;
        if let Some(k) = (1..pen.points.len().saturating_sub(1)).find(|k| pen.points.get(*k).is_some_and(|(q, _, _)| near(q))) {
            pen.join = Some(k);
            self.pen_update()?;
            return self.pen_finish();
        }
        // A press on the last anchor (a double-click's second press) adds no point on top of it.
        if pen.points.last().is_some_and(|(q, _, _)| near(q)) {
            return Ok(());
        }
        if pen.parent.is_none() {
            pen.parent = Some(frame_at(&doc, page, p, &[]).unwrap_or(page));
        }
        let mut p = p;
        if ev.shift
            && let Some((last, _, _)) = pen.points.last()
        {
            p = at_angle_step(*last, p, PEN_STEP);
        }
        pen.points.push((p, Vec2::ZERO, Vec2::ZERO));
        pen.undone.clear();
        self.tool.gesture = Gesture::PenDrag { anchor: p, press: ev.p() };
        self.pen_update()
    }

    /// Undo while the pen draws (#1745): its last anchor goes (before two anchors, with the layer
    /// they made; with the only one, the whole path). Returns whether there was a path.
    pub(crate) fn pen_undo(&mut self) -> Result<bool> {
        let Some(pen) = self.tool.pen.as_mut() else { return Ok(false) };
        let Some(last) = pen.points.pop() else {
            self.tool.pen = None;
            return Ok(false);
        };
        pen.undone.push(last);
        let drop_layer = pen.points.len() < 2 && pen.id.take().is_some();
        let empty = pen.points.is_empty();
        self.tool.gesture = Gesture::None;
        self.tool.overlay.rubber = None;
        self.tool.overlay.rubber_handle = None;
        if drop_layer {
            self.cancel_interaction()?;
        }
        if empty {
            self.pen_finish()?;
            return Ok(true);
        }
        self.pen_update()?;
        Ok(true)
    }

    /// Redo while the pen draws: the last anchor undo took back returns. Returns whether there was
    /// one.
    pub(crate) fn pen_redo(&mut self) -> Result<bool> {
        let Some(pen) = self.tool.pen.as_mut() else { return Ok(false) };
        let Some(point) = pen.undone.pop() else { return Ok(false) };
        pen.points.push(point);
        self.tool.gesture = Gesture::None;
        self.pen_update()?;
        Ok(true)
    }

    /// Rebuild the pen's vector node from its anchors.
    pub(super) fn pen_update(&mut self) -> Result<()> {
        let Some(pen) = self.tool.pen.clone() else { return Ok(()) };
        self.tool.overlay.pen = pen.points.iter().map(|(p, _, _)| [p.x, p.y]).collect();
        self.tool.overlay.pen_handles = pen_handles(&pen.points);
        if pen.points.len() < 2 {
            if let Ok(ds) = self.ds_mut() {
                ds.revision += 1;
            }
            return Ok(());
        }
        let page = self.page()?;
        let parent = pen.parent.unwrap_or(page);
        if pen.id.is_none() {
            self.begin_interaction("Pen")?;
        }
        let ds = self.ds_mut()?;
        let doc = ds.doc_mut();
        let pw = doc.world_transform(parent);
        let inv = pw.inverse();
        // Anchors and handles into the parent's space.
        let pts: Vec<(Point, Point, Point)> = pen.points.iter().map(|(p, i, o)| (inv * *p, inv * (*p + *i), inv * (*p + *o))).collect();
        let mut path = figcraft_geom::BezPath::new();
        for (k, (p, _, _)) in pts.iter().enumerate() {
            if k == 0 {
                path.move_to(*p);
            } else if let (Some(prev), Some(cur)) = (pts.get(k - 1), pts.get(k)) {
                path.curve_to(prev.2, cur.1, *p);
            }
        }
        if pen.closed
            && let (Some(last), Some(first)) = (pts.last(), pts.first())
        {
            path.curve_to(last.2, first.1, first.0);
            path.close_path();
        }
        use figcraft_geom::Shape;
        let bb = path.bounding_box();
        path.apply_affine(Affine::translate((-bb.x0, -bb.y0)));
        let mut net = VectorNetwork::from_path(&path);
        // Straight segments stay straight.
        for s in &mut net.segments {
            if (s.ta.0.abs() + s.ta.1.abs()) < 1e-9 && (s.tb.0.abs() + s.tb.1.abs()) < 1e-9 {
                s.ta = (0.0, 0.0);
                s.tb = (0.0, 0.0);
            }
        }
        if !pen.closed {
            net.regions.clear();
        }
        // Anchor k is vertex k of the open path.
        if let (Some(k), Some((last, _, out))) = (pen.join, pts.last()) {
            let from = pts.len() - 1;
            crate::vectoredit::ops::connect(&mut net, from, k, (out.x - last.x, out.y - last.y), (0.0, 0.0));
        }
        let id = match pen.id {
            Some(id) if doc.contains(id) => id,
            _ => {
                let id = doc.alloc_id();
                let mut n = Node::new(id, NodeKind::Vector { network: VectorNetwork::default().into() }, "Vector", 0.0, 0.0);
                n.fills.clear();
                n.strokes = vec![figcraft_color::Paint::solid(figcraft_color::Color::BLACK)];
                n.stroke.align = StrokeAlign::Center;
                doc.insert(n, parent, None)?;
                id
            }
        };
        let n = doc.get_mut(id)?;
        n.kind = NodeKind::Vector { network: net.into() };
        n.width = bb.width();
        n.height = bb.height();
        n.transform = Affine::translate((bb.x0, bb.y0));
        if pen.closed && n.fills.is_empty() {
            n.fills = vec![figcraft_color::Paint::solid(figcraft_color::Color::DEFAULT_SHAPE)];
        }
        ds.selection = vec![id];
        ds.revision += 1;
        if let Some(p) = self.tool.pen.as_mut() {
            p.id = Some(id);
        }
        Ok(())
    }

    /// Edit `id` as a vector with `tool` (the pen going on from point `anchor`, or, without one,
    /// starting a new path in the same layer at the next click).
    fn edit_vector_with(&mut self, id: NodeId, tool: VTool, anchor: Option<usize>) -> Result<()> {
        self.set_tool(ToolId::Move);
        crate::vectoredit::begin(self, id)?;
        crate::vectoredit::set_tool(self, tool)?;
        crate::vectoredit::set_state(self, |e| {
            e.anchor = anchor;
            e.vertices = anchor.into_iter().collect();
        })
    }

    /// Escape while the pen draws: the path ends but its layer stays in edit mode with the pen, so
    /// the next path joins the same vector (another Escape leaves edit mode).
    pub fn pen_end(&mut self) -> Result<()> {
        self.end_pen_path(VTool::Pen)
    }

    /// Enter (or a double-click) while the pen draws: the path ends and its layer is edited with
    /// the Move tool, its points and handles selectable.
    pub fn pen_enter(&mut self) -> Result<()> {
        self.end_pen_path(VTool::Move)
    }

    /// End the pen's path and edit its layer with `tool` (nothing to edit before a segment).
    fn end_pen_path(&mut self, tool: VTool) -> Result<()> {
        let id = self.tool.pen.as_ref().and_then(|p| p.id);
        self.pen_finish()?;
        match id {
            Some(id) if self.doc()?.contains(id) => self.edit_vector_with(id, tool, None),
            _ => Ok(()),
        }
    }

    /// A double-click with the pen (#1430). While a path is drawn it ends there, as Enter does.
    /// Otherwise the double-click only started a path (its second press adds nothing): that is
    /// dropped, and the layer under the pointer is edited with the Move tool, as a double-click on
    /// it with the Move tool would.
    pub(super) fn pen_double_click(&mut self, ev: &PointerEvent) -> Result<()> {
        if self.tool.pen.as_ref().is_some_and(|p| p.id.is_some()) {
            return self.pen_enter();
        }
        self.pen_finish()?;
        let (doc, page) = {
            let ds = self.ds()?;
            (ds.doc.clone(), ds.page)
        };
        match self.hit(&doc, page, ev.p(), ev.tol() * 2.0).filter(|id| crate::vectoredit::enter_targets(&doc, &[*id]).is_some()) {
            Some(id) => self.edit_vector_with(id, VTool::Move, None),
            None => Ok(()),
        }
    }

    /// Finish the pen path (and keep the pen tool: double-click, Delete, a tool switch).
    pub fn pen_finish(&mut self) -> Result<()> {
        let pen = self.tool.pen.take();
        self.tool.overlay.pen.clear();
        self.tool.overlay.pen_handles.clear();
        self.tool.overlay.rubber = None;
        self.tool.overlay.rubber_handle = None;
        self.tool.gesture = Gesture::None;
        if let Some(id) = pen.as_ref().and_then(|p| p.id) {
            // Settled against the document before the path, so an instance's slot it went into
            // takes it as its own content (and fills with it, when set to).
            let ds = self.ds_mut()?;
            if let Some(base) = ds.interaction.as_ref().map(|it| it.doc.clone()) {
                crate::normalize(ds.doc_mut(), &base);
            }
            // A path drawn into an instance's slot is put in like a drop: its settings may refuse it.
            if let Some(why) = self.slot_refused(&[id]) {
                self.cancel_interaction()?;
                return Err(crate::EngineError::Disabled(ToolId::Pen.label().into(), why));
            }
            self.commit_interaction()?;
        }
        Ok(())
    }

    pub(super) fn pencil_finish(&mut self, points: &[Point], pressure: &[Option<f32>], zoom: f64) -> Result<()> {
        if points.len() < 2 {
            return Ok(());
        }
        let fitted = fitted_ink_path(points, zoom);
        // Samples all on one point make no stroke.
        if fitted.segments().next().is_none() {
            return Ok(());
        }
        let d = fitted.to_svg();
        if matches!(self.tool.tool, ToolId::Marker | ToolId::Highlighter) {
            return self.ink_finish(&d);
        }
        let page = self.page()?;
        let parent = frame_at(self.doc()?, page, points.first().copied().unwrap_or_default(), &[]).unwrap_or(page);
        let pw = self.doc()?.world_transform(parent);
        let mut local = fitted.clone();
        local.apply_affine(pw.inverse());
        let _ = d;
        // The ink chosen for the Pencil; by default black, or white on a dark page or frame (#1741).
        let ink = self.tool.pencil_ink;
        let (color, weight) = (ink.color.unwrap_or(super::handles::pencil_color(self.doc()?, parent)), ink.weight);
        let mut props = json!({"fills": [], "strokes": [color.to_css_hex()], "strokeWeight": weight, "strokeCap": "round", "strokeJoin": "round", "strokeAlign": "center"});
        // Pen pressure becomes the stroke's width profile (brushes follow it too).
        if let Some(points) = pressure_profile(points, pressure) {
            props["widthProfile"] = json!(points);
        }
        if let Some(b) = &self.tool.pencil_brush {
            props["brush"] = serde_json::to_value(b).unwrap_or_default();
        }
        self.execute(
            "node.create",
            &json!({"type": "vector", "path": local.to_svg(), "closed": false, "parent": parent, "name": "Vector", "props": props}),
        )?;
        Ok(())
    }

    /// The tip the ink cursor (`Cursor::Ink`) shows at page point `p` at `zoom` (screen pixels per page
    /// unit): the colour a stroke started there takes and its width on screen, or for the Eraser no
    /// colour and the width it reaches. `None` for the other tools.
    pub fn ink_tip(&self, p: figcraft_geom::Point, zoom: f64) -> Option<(Option<figcraft_color::Color>, f64)> {
        let tool = self.tool.tool;
        if tool == ToolId::Eraser {
            return Some((None, 2.0 * self.tool.board.eraser_reach()));
        }
        let ink = self.tool.ink(tool)?;
        let color = if tool == ToolId::Pencil { self.pencil_color_at(p).ok() } else { ink.color };
        Some((color, ink.weight * zoom))
    }

    /// The colour a Pencil stroke starting at `p` will have: the one chosen for it, else (it goes
    /// into the frame under `p`, else the page) white when that is dark (`pencil_color`).
    pub(super) fn pencil_color_at(&self, p: figcraft_geom::Point) -> Result<figcraft_color::Color> {
        if let Some(c) = self.tool.pencil_ink.color {
            return Ok(c);
        }
        let page = self.page()?;
        let doc = self.doc()?;
        let parent = frame_at(doc, page, p, &[]).unwrap_or(page);
        Ok(super::handles::pencil_color(doc, parent))
    }

    /// Cmd/Ctrl-click with the Pencil: the stroke the canvas shows under the pointer gives the
    /// Pencil its weight (kept to the ink range, 0.1 to 100), brush (none for a plain stroke) and
    /// the colour of its top visible solid paint (a stroke painted only with gradients or images
    /// leaves the colour as it is). False when no stroke shows there.
    pub(super) fn pencil_pick_up(&mut self, ev: &PointerEvent) -> Result<bool> {
        let page = self.page()?;
        let focused = self.ds().ok().and_then(crate::DocState::focused);
        let doc = self.doc()?;
        let (p, tol) = (ev.p(), ev.tol() * 2.0);
        let mut near = Vec::new();
        strokes_near(doc, focused.unwrap_or(page), p, tol, 0, &mut near);
        let Some(n) = shown_stroke(doc, page, focused, &near, p, tol, ev.zoom).and_then(|id| doc.node(id)) else { return Ok(false) };
        let weight = n.stroke.weight.clamp(*crate::board::INK_WEIGHTS.start(), *crate::board::INK_WEIGHTS.end());
        let solid = n.strokes.iter().rev().filter(|p| p.visible).find_map(|p| p.solid_color().filter(|c| c.a > 0.0));
        let (color, brush) = (solid.or(self.tool.pencil_ink.color), n.stroke.brush.clone());
        self.tool.pencil_ink = super::Ink { color, weight };
        self.tool.pencil_brush = brush;
        Ok(true)
    }
}

/// The visible layers in `id` (it included) whose stroke is within `tol` of page point `p`, added
/// to `out` topmost first in the order the renderer paints them: a layer's stroke over its
/// children, or under them where the layer puts it there. A mask that isn't shown, and what it
/// holds, only masks: none of its strokes is drawn.
fn strokes_near(doc: &Document, id: NodeId, p: Point, tol: f64, depth: usize, out: &mut Vec<NodeId>) {
    let Some(n) = doc.node(id).filter(|n| n.visible && (!n.is_mask || n.show_mask) && depth < 512) else { return };
    let near = stroke_covers(doc, n, doc.world_transform(id).inverse() * p, tol);
    let under = n.strokes_under_children();
    if near && !under {
        out.push(id);
    }
    if !matches!(n.kind, NodeKind::BooleanOp { .. }) && !n.hides_contents() {
        for c in n.paint_order().rev() {
            strokes_near(doc, c, p, tol, depth + 1, out);
        }
    }
    if near && under {
        out.push(id);
    }
}

/// Whether `n`'s stroke area, as the renderer paints it (alignment, individual sides, dashes,
/// width profile, brush, a boolean's result), is within `tol` of local point `lp`.
fn stroke_covers(doc: &Document, n: &Node, lp: Point, tol: f64) -> bool {
    use figcraft_geom::kurbo::{ParamCurveNearest, Shape as _};
    let Some((area, rule)) = figcraft_render::stroke_fill(doc, n) else { return false };
    area.bounding_box().inflate(tol, tol).contains(lp)
        && (covers(area.winding(lp), rule) || area.segments().any(|s| s.nearest(lp, 0.01).distance_sq <= tol * tol))
}

/// The first of `near` (topmost first) whose stroke shows on the canvas within `tol` of page point
/// `p` at `zoom` (only `solo` drawn, as in the focus view): the page rendered there changes when
/// that stroke's colours change (alpha kept, so a stroke over one of its own colour still counts)
/// or, for paints with no colour to change (images, patterns), when it is taken away. The renderer
/// decides, so whatever hides a stroke on the canvas (an opaque fill, gradient or image over it, a
/// mask of any type, a clip, no opacity, a group composited before its opacity) hides it here too.
fn shown_stroke(doc: &Document, page: NodeId, solo: Option<NodeId>, near: &[NodeId], p: Point, tol: f64, zoom: f64) -> Option<NodeId> {
    if near.is_empty() {
        return None;
    }
    let scale = if zoom.is_finite() && zoom > 1e-6 { zoom } else { 1.0 };
    // At most 64 pixels a side: the pickup only asks whether the stroke shows around the pointer.
    let side = (2.0 * tol * scale).ceil().clamp(1.0, 64.0);
    let half = side / scale / 2.0;
    let view = figcraft_render::View { origin: (p.x - half, p.y - half), scale, width: side as u32, height: side as u32 };
    let opts = figcraft_render::Options { magnified_image_pixels: true, solo, ..Default::default() };
    let shown = figcraft_render::render_view(doc, page, &view, &opts)?;
    // One copy, each candidate's paints changed for its renders and put back after.
    let mut probe = doc.clone();
    let mut changes = |id: NodeId, strokes: Vec<figcraft_color::Paint>| {
        let Ok(n) = probe.get_mut(id) else { return false };
        let before = std::mem::replace(&mut n.strokes, strokes);
        let changed = figcraft_render::render_view(&probe, page, &view, &opts).is_some_and(|pix| pix.data() != shown.data());
        if let Ok(n) = probe.get_mut(id) {
            n.strokes = before;
        }
        changed
    };
    near.iter().copied().find(|&id| {
        let strokes = doc.node(id).map(|n| n.strokes.clone()).unwrap_or_default();
        changes(id, strokes.iter().map(shifted).collect()) || changes(id, Vec::new())
    })
}

/// `p` with every colour it paints moved half way round each channel (never onto itself), its
/// alpha kept; images and patterns as they are.
fn shifted(p: &figcraft_color::Paint) -> figcraft_color::Paint {
    use figcraft_color::PaintKind;
    let shift = |c: &mut figcraft_color::Color| {
        for v in [&mut c.r, &mut c.g, &mut c.b] {
            *v = (*v + 0.5) % 1.0;
        }
    };
    let mut p = p.clone();
    match &mut p.kind {
        PaintKind::Solid { color } => shift(color),
        PaintKind::Gradient(g) => g.stops.iter_mut().for_each(|s| shift(&mut s.color)),
        PaintKind::Image(_) | PaintKind::Pattern(_) => {}
    }
    p
}

/// Whether a point with `winding` is inside a path filled by `rule`.
fn covers(winding: i32, rule: figcraft_render::FillRule) -> bool {
    if rule == figcraft_render::FillRule::EvenOdd { winding % 2 != 0 } else { winding != 0 }
}

/// How far apart, in screen pixels, the samples of an ink stroke are kept before it is smoothed.
const INK_SPACING_PX: f64 = 2.0;
/// How far along an ink stroke, in screen pixels, its smoothing reaches (the Gaussian's sigma).
const INK_SMOOTHING_PX: f64 = 1.5;

/// How closely, in screen pixels, the points an ink stroke keeps follow its smoothed samples.
const INK_ACCURACY_PX: f64 = 0.75;

/// A smooth curve through the samples of an ink stroke drawn at `zoom` (screen pixels per page
/// unit), the hand's tremor and the pixel grid taken out so they leave no kinks (#3224), its sharp
/// turns kept and nothing shooting off where the stroke turns back or runs nearly straight (#1741).
pub(super) fn fitted_ink_path(points: &[Point], zoom: f64) -> figcraft_geom::BezPath {
    let px = 1.0 / if zoom.is_finite() && zoom > 1e-6 { zoom } else { 1.0 };
    figcraft_geom::smooth_stroke(points, INK_SPACING_PX * px, INK_SMOOTHING_PX * px, INK_ACCURACY_PX * px)
}
