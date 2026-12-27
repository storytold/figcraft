use super::handles::{handle_at, label_at, locked_in, on_corner_square, resize_cursor, selected_end_at};
use super::{
    Cursor, Document, Gesture, NodeId, NodeKind, Overlay, PEN_STEP, PenCursor, Point, PointerEvent, PointerKind, Rect, Result, Session, ToolId,
    at_angle_step, frame_at, json, select_target,
};

impl Session {
    /// The pointer left the canvas: what hovering there showed goes (the distances Alt or Dev Mode
    /// measured and the box measured to, a vector region's highlight), unless a gesture holds it.
    pub fn pointer_left(&mut self) {
        if !self.tool.busy() {
            self.tool.overlay.guides.clear();
            self.tool.overlay.measure_box = None;
            self.tool.overlay.stamp_target = None;
        }
        self.vector_pointer_left();
        self.follow_widget_hover(Vec::new());
    }

    /// Show the hover styles of the widget layers `ids` the pointer is over (none: end them), unless
    /// another live preview (a hovered font, say) is showing.
    fn follow_widget_hover(&mut self, ids: Vec<NodeId>) {
        let ours = !self.tool.widget_hover.is_empty() && crate::textpreview::active(self);
        if ids.is_empty() {
            if ours {
                crate::textpreview::end(self);
            }
            self.tool.widget_hover.clear();
            return;
        }
        if ours && self.tool.widget_hover == ids || !ours && crate::textpreview::active(self) {
            return;
        }
        self.tool.widget_hover = if self.widget_hover(&ids).unwrap_or(false) { ids } else { Vec::new() };
    }

    /// What a marquee starting at page point `p` selects inside: the top-level frame it starts in
    /// (its children), or the focus view's frame.
    pub(crate) fn marquee_within(&self, p: Point) -> Result<Option<NodeId>> {
        let (doc, page) = (self.doc()?, self.page()?);
        let deepest = frame_at(doc, page, p, &[]).filter(|f| doc.world_bounds(*f).is_some_and(|b| b.contains(p)));
        let mut chain = deepest.map(|f| doc.ancestors(f)).unwrap_or_default();
        chain.reverse();
        chain.extend(deepest);
        let mut within = None;
        for c in chain.into_iter().filter(|c| *c != page) {
            let Some(n) = doc.node(c) else { break };
            match &n.kind {
                NodeKind::Section { contents_hidden: false } => within = Some(c),
                k if k.is_frame_like() => {
                    within = Some(c);
                    break;
                }
                _ => break,
            }
        }
        Ok(self.ds()?.focused().or(within))
    }

    fn marquee_root(&self, within: Option<NodeId>) -> Result<(NodeId, Option<NodeId>)> {
        let (doc, page) = (self.doc()?, self.page()?);
        Ok(match within.and_then(|w| doc.node(w)) {
            Some(n) if matches!(n.kind, NodeKind::Section { .. }) => (n.id, None),
            Some(n) => (n.parent.unwrap_or(page), Some(n.id)),
            None => (page, None),
        })
    }

    /// The selection a marquee over page rect `r` makes from `base` (what was selected before):
    /// the layers it touches (`deep`: the layers wholly inside it, nested ones too); `additive`
    /// (Shift) toggles them.
    pub(crate) fn marquee_selection(&self, r: Rect, within: Option<NodeId>, deep: bool, base: &[NodeId], additive: bool) -> Result<Vec<NodeId>> {
        let (doc, page) = (self.doc()?, self.page()?);
        let focused = self.ds()?.focused();
        // A focused frame that is hidden or locked, or inside such a layer, offers nothing, as it
        // does to a plain marquee, which walks from the page.
        let open = |f: NodeId| std::iter::once(f).chain(doc.ancestors(f)).filter_map(|a| doc.node(a)).all(|n| n.visible && !n.locked);
        let mut hits = match (deep, focused) {
            (true, Some(f)) if !open(f) => Vec::new(),
            (true, _) => figcraft_doc::geometry::marquee_deep(doc, focused.unwrap_or(page), r),
            (false, Some(f)) => figcraft_doc::geometry::marquee(doc, page, r, Some(f)),
            (false, None) => {
                let (root, start_inside) = self.marquee_root(within)?;
                figcraft_doc::geometry::marquee_select(doc, root, r, start_inside)
            }
        };
        if let Some(f) = focused {
            hits.retain(|h| *h != f && doc.is_ancestor(f, *h));
        }
        // A widget's layers are part of the widget: a marquee from outside never opens one.
        if !deep {
            hits.retain(|h| {
                doc.node(*h)
                    .and_then(|n| n.parent)
                    .filter(|p| Some(*p) != within)
                    .and_then(|p| doc.node(p))
                    .is_none_or(|p| !crate::widgets::is_widget(p))
            });
        }
        // A marquee walks each layer once. With no prior selection the hits are already
        // the result, even for a drag across thousands of layers (#3768).
        if base.is_empty() {
            return Ok(hits);
        }
        // Keep the original selection order and append new hits in layer order. Use the
        // set only for membership, so a Shift drag does not scan both lists for every hit.
        let mut new_hits: std::collections::HashSet<NodeId> = hits.iter().copied().collect();
        let mut sel = Vec::with_capacity(base.len());
        for &id in base {
            let touched = new_hits.remove(&id);
            if !additive || !touched {
                sel.push(id);
            }
        }
        sel.extend(hits.into_iter().filter(|h| new_hits.contains(h)));
        Ok(sel)
    }

    pub fn set_tool(&mut self, t: ToolId) {
        // A held stroke's shape (#2641) goes with the stroke it belonged to.
        self.tool.ink_hold = Default::default();
        // A path refused where it was drawn (an instance's slot) says why.
        if self.tool.tool == ToolId::Pen
            && t != ToolId::Pen
            && let Err(e) = self.pen_finish()
        {
            self.message = Some(e.to_string());
        }
        if !matches!(t, ToolId::Move | ToolId::Scale | ToolId::Hand) && self.ds().is_ok_and(|d| d.vector_edit.is_some()) {
            let _ = crate::vectoredit::end(self);
        }
        // A strip of tape still being dragged out: the tape tool chosen again leaves the drag as it
        // is; another tool ends it, taking away only the strip shown, so its interaction doesn't
        // stay open with no gesture left to finish it and edits made meanwhile stay.
        if matches!(self.tool.gesture, Gesture::Tape { .. }) {
            if t == ToolId::Tape {
                return;
            }
            if let Err(e) = self.tape_abandon() {
                log::warn!("dropping the tape preview on tool switch: {e}");
            }
        }
        // The placement crosshair goes with a change of tool, not with the same tool chosen again.
        if self.tool.tool != t {
            self.tool.place_at = None;
        }
        self.tool.tool = t;
        self.tool.gesture = Gesture::None;
        self.tool.highlighter_preview = None;
        self.tool.pick_only = false;
        // The tool's cursor shows before the pointer moves.
        self.tool.overlay =
            Overlay { builder_remove: self.tool.builder_remove && t == ToolId::ShapeBuilder, cursor: t.cursor(), ..Overlay::default() };
        self.tool.shape_builder = None;
        if t == ToolId::ShapeBuilder {
            // Regions show straight away, before the pointer moves.
            let sel = self.selection();
            if let Err(e) = crate::shapebuilder::arrangement(self, &sel) {
                log::warn!("shape builder regions: {e}");
            }
        }
        if let Ok(ds) = self.ds_mut() {
            if !matches!(t, ToolId::Text | ToolId::TextOnPath | ToolId::Move) {
                ds.text_edit = None;
            }
            ds.revision += 1;
        }
    }

    /// The tool pointer events go to: in Dev Mode every tool but the hand and comments selects.
    fn acting_tool(&self) -> ToolId {
        match self.tool.tool {
            t if self.tool.dev_mode && !t.works_in_dev_mode() => ToolId::Move,
            t => t,
        }
    }

    /// Drop the gesture under way (a drag, a resize, a shape being drawn), restoring the document
    /// as Escape does; the UI calls it when Dev Mode starts, where nothing may move.
    pub fn drop_gesture(&mut self) -> Result<()> {
        if matches!(self.tool.gesture, Gesture::Tape { .. }) {
            // Only the strip shown goes: an edit made during the drag stays.
            return self.tape_abandon();
        }
        self.tool.gesture = Gesture::None;
        self.tool.highlighter_preview = None;
        self.tool.ink_hold = Default::default();
        self.tool.overlay.comment_area = None;
        self.cancel_interaction()
    }

    /// Feed one pointer event to the current tool.
    pub fn pointer(&mut self, ev: &PointerEvent) -> Result<()> {
        self.pointer_with_displayed_handles(ev, None)
    }

    /// Dispatch a canvas event with Scale handles hit-tested where the displayed image puts them.
    pub fn pointer_with_scale_handles(&mut self, ev: &PointerEvent, displayed: Option<&Document>) -> Result<()> {
        self.pointer_with_displayed_handles(ev, displayed.filter(|_| self.acting_tool() == ToolId::Scale))
    }

    /// Hit-test the displayed transform box while the latest scale or rotation is still rendering.
    pub fn pointer_with_displayed_handles(&mut self, ev: &PointerEvent, displayed: Option<&Document>) -> Result<()> {
        let displayed = displayed.filter(|snapshot| {
            matches!(self.acting_tool(), ToolId::Scale | ToolId::Move)
                && matches!(ev.kind, PointerKind::Hover | PointerKind::Down)
                && self.ds().is_ok_and(|ds| {
                    !std::ptr::eq(*snapshot, ds.doc.as_ref())
                        && ds.selection.iter().all(|id| snapshot.node(*id).is_some() && ds.doc.node(*id).is_some() && !locked_in(&ds.doc, *id))
                })
        });
        // A click that added a point at a midpoint is kept now, unless this goes on its
        // double-click.
        if !self.continues_click(ev) {
            self.settle_click()?;
        }
        // A held button sends the same move every frame: running the gesture again would only
        // rebuild the same preview (a new document, and a canvas render, every frame). The release
        // reads the last move to tell whether it lands elsewhere (`up`).
        if !matches!(ev.kind, PointerKind::Move | PointerKind::Up) {
            self.tool.last_move = None;
        } else if ev.kind == PointerKind::Move && self.tool.busy() {
            // A marker or highlighter stroke that rested long enough goes on: the rest makes a shape.
            if self.tool.last_move.as_ref() == Some(ev) && !self.ink_hold_due() {
                return Ok(());
            }
            self.tool.last_move = Some(ev.clone());
        }
        let tool = self.acting_tool();
        let edits = matches!(tool, ToolId::Move | ToolId::Scale) && !self.tool.dev_mode;
        // Presses with another tool don't record the selection: the ones from before them aren't
        // this double-click's.
        if ev.kind == PointerKind::Down && !matches!(tool, ToolId::Move | ToolId::Scale) {
            self.tool.selections_before_last_two_presses = Default::default();
        }
        if edits && self.origin_pointer(ev)? {
            return Ok(());
        }
        if edits && self.ds().is_ok_and(|d| d.vector_edit.is_some()) && self.vector_pointer(ev)? {
            return Ok(());
        }
        if tool == ToolId::ShapeBuilder {
            return self.shape_builder_pointer(ev);
        }
        match ev.kind {
            PointerKind::Hover => self.hover(ev, displayed),
            PointerKind::Down => match tool {
                ToolId::Move | ToolId::Scale => {
                    // While a board's vote runs, a click on an object votes.
                    if tool == ToolId::Move && !self.tool.dev_mode && self.vote_down(ev)? {
                        return Ok(());
                    }
                    // A click on the canvas deselects a ruler guide (the UI selects guides itself).
                    self.ds_mut()?.guide = None;
                    let now = self.ds()?.selection.clone();
                    let [_, last] = std::mem::take(&mut self.tool.selections_before_last_two_presses);
                    self.tool.selections_before_last_two_presses = [last, Some((ev.p(), now))];
                    self.move_down(ev, displayed)
                }
                ToolId::Hand => {
                    let v = &self.ds()?.view;
                    self.tool.gesture = Gesture::Pan { sx: ev.sx, sy: ev.sy, cx: v.cx, cy: v.cy };
                    self.tool.overlay.cursor = Cursor::Grabbing;
                    Ok(())
                }
                ToolId::Text => self.text_down(ev),
                ToolId::TextOnPath => self.text_on_path_down(ev),
                ToolId::Document => self.document_down(ev),
                ToolId::Pen => self.pen_down(ev),
                ToolId::Pencil => {
                    // Cmd/Ctrl-click on a stroke picks up its style instead of drawing.
                    if ev.cmd && self.pencil_pick_up(ev)? {
                        return Ok(());
                    }
                    // The preview draws in the colour the stroke will have (#1741).
                    self.tool.overlay.pen_color = self.pencil_color_at(ev.p()).ok();
                    self.tool.gesture = Gesture::Pencil { points: vec![ev.p()], pressure: vec![ev.pressure] };
                    self.tool.ink_hold = Default::default();
                    Ok(())
                }
                ToolId::Comment => {
                    // The release says whether it was a click (a point) or a drag (an area).
                    self.tool.gesture = Gesture::CommentArea { start: ev.p() };
                    self.tool.overlay.comment_area = None;
                    Ok(())
                }
                ToolId::Annotation => self.annotation_down(ev),
                ToolId::Eyedropper => self.eyedrop(ev),
                t if t.on_boards() => self.board_down(ev),
                t if t.draws_shape() => self.draw_down(ev),
                _ => Ok(()),
            },
            PointerKind::Move => self.drag(ev),
            PointerKind::Up => self.up(ev),
            PointerKind::DoubleClick => self.double_click(ev),
        }
    }

    /// The rotation origin handle while it shows: a press drags it, a double-click puts it back
    /// at the centre. True when the event was the handle's.
    fn origin_pointer(&mut self, ev: &PointerEvent) -> Result<bool> {
        let dragging = matches!(self.tool.gesture, Gesture::Origin);
        if !dragging && !self.ds()?.on_origin_handle(ev.p(), ev.zoom) {
            return Ok(false);
        }
        match ev.kind {
            PointerKind::Down if !dragging => self.tool.gesture = Gesture::Origin,
            PointerKind::Move if dragging => self.drag_origin_to(ev.p(), ev.zoom)?,
            PointerKind::Up if dragging => self.tool.gesture = Gesture::None,
            PointerKind::DoubleClick => self.set_rotation_origin(None)?,
            PointerKind::Hover => {}
            _ => return Ok(false),
        }
        self.tool.overlay.cursor = Cursor::Move;
        Ok(true)
    }

    /// The Comment tool's release: a click asks the UI for a comment on the point pressed, a drag
    /// for one on the region it marked out (from its top-left corner).
    pub(super) fn comment_area_up(&mut self, ev: &PointerEvent, start: figcraft_geom::Point) {
        self.tool.overlay.comment_area = None;
        match super::comment_area(ev, start) {
            Some([x0, y0, x1, y1]) => self.request_ui("comment.new", json!({"x": x0, "y": y0, "width": x1 - x0, "height": y1 - y0})),
            None => self.request_ui("comment.new", json!({"x": start.x, "y": start.y})),
        }
    }

    /// The Annotation tool's press: the layer under the pointer is selected and the UI is asked
    /// for its note (the engine writes nothing; the note is typed in the Inspect tab). A press on
    /// empty canvas does nothing.
    fn annotation_down(&mut self, ev: &PointerEvent) -> Result<()> {
        let ds = self.ds()?;
        let (doc, page) = (ds.doc.clone(), ds.page);
        // The same reach as the Move tool's pick (`ev.tol() * 2.0`); never the page itself.
        let Some(id) = self.hit(&doc, page, ev.p(), ev.tol() * 2.0).filter(|i| doc.node(*i).is_some_and(|n| !n.is_page())) else { return Ok(()) };
        self.set_selection(vec![id]);
        self.request_ui("annotation.new", json!({"id": id}));
        Ok(())
    }

    pub(super) fn hover(&mut self, ev: &PointerEvent, displayed: Option<&Document>) -> Result<()> {
        let tool = self.acting_tool();
        let ds = self.ds()?;
        let (doc, sel, page) = (ds.doc.clone(), ds.selection.clone(), ds.page);
        let mut cursor = tool.cursor();
        // The text being edited, and with the Text tool any text, takes the I-beam: a click there
        // puts the caret.
        let on_edited = ds
            .text_edit
            .as_ref()
            .is_some_and(|te| doc.world_bounds(te.id).is_some_and(|b| b.inflate(ev.tol() * 4.0, ev.tol() * 4.0).contains(ev.p())));
        let on_text =
            |s: &Self| s.hit(&doc, page, ev.p(), ev.tol() * 2.0).and_then(|l| doc.node(l)).is_some_and(|n| matches!(n.kind, NodeKind::Text(_)));
        if tool == ToolId::Text && (on_edited || on_text(self)) {
            cursor = Cursor::Text;
        }
        if tool == ToolId::TextOnPath && (on_edited || self.path_at(&doc, page, ev).is_some()) {
            cursor = Cursor::Text;
        }
        let mut hover = None;
        let mut widget_hover = Vec::new();
        let mut guides = Vec::new();
        let mut measure_box = None;
        let arc_hover =
            if displayed.is_none() && self.arc_handles_shown() { crate::arc_handles::hit(&doc, &sel, ev.p(), ev.zoom).map(|(_, h)| h) } else { None };
        self.tool.overlay.arc_hover = arc_hover;
        let shape_hover = if displayed.is_none() && self.arc_handles_shown() && !on_corner_square(&doc, &sel, ev.p(), ev.zoom) {
            crate::shape_handles::hit(&doc, &sel, ev.p(), ev.zoom).map(|(_, h)| h)
        } else {
            None
        };
        self.tool.overlay.shape_hover = shape_hover;
        if shape_hover == Some(crate::shape_handles::ShapeHandle::FontSize) {
            cursor = Cursor::Resize(90.0);
        }
        if matches!(tool, ToolId::Move | ToolId::Scale) && on_edited {
            cursor = Cursor::Text;
        } else if matches!(tool, ToolId::Move | ToolId::Scale) && arc_hover.is_none() && shape_hover.is_none() {
            if let Some(h) = handle_at(displayed.unwrap_or(&doc), &sel, ev.p(), ev.zoom).filter(|_| !self.tool.dev_mode) {
                cursor = resize_cursor(displayed.unwrap_or(&doc), &sel, h);
            } else {
                let leaf = self.hit_pick(&doc, page, ev.p(), ev.tol() * 2.0, ev.cmd);
                if leaf.and_then(|l| crate::widgets::target_at(&doc, l, ev.p())).is_some()
                    || leaf.and_then(|l| crate::markdown_doc::link_at(&doc, l, ev.p())).is_some()
                {
                    cursor = Cursor::Pointer;
                }
                widget_hover = leaf.map(|l| crate::widgets::hovered_at(&doc, l, ev.p())).unwrap_or_default();
                hover = label_at(&doc, page, &self.tool.labels, ev.p()).or_else(|| leaf.map(|leaf| select_target(&doc, leaf, &sel, ev.cmd)));
                // Alt over a selected layer: a drag from here duplicates it.
                if ev.alt && !self.tool.dev_mode && tool == ToolId::Move && hover.is_some_and(|h| sel.contains(&h) && !locked_in(&doc, h)) {
                    cursor = Cursor::Copy;
                }
                if ev.alt || self.tool.dev_mode {
                    use crate::distance::{Hover, guide_at, hover_lines, padding_frame, parent_of};
                    // Shift+Alt over an auto layout frame: its padding and gaps. Otherwise from the
                    // selection to a ruler guide, the hovered layer or (over empty canvas) the parent.
                    let around: Vec<NodeId> = sel.iter().copied().chain(hover).collect();
                    let what = hover.filter(|_| ev.alt && ev.shift).and_then(|t| padding_frame(&doc, t)).map(Hover::Padding).or_else(|| {
                        if sel.is_empty() {
                            return None;
                        }
                        let guide = guide_at(&doc, page, &around, ev.p(), ev.tol() * 4.0).map(|(vertical, at)| Hover::Guide { vertical, at });
                        guide.or_else(|| hover.or_else(|| parent_of(&doc, page, &sel)).map(Hover::Layer))
                    });
                    if let Some(what) = what {
                        let (g, b) = hover_lines(&doc, page, &sel, what);
                        guides = g;
                        measure_box = b.map(|b| [b.x0, b.y0, b.x1, b.y1]);
                    }
                }
            }
        }
        let on_handle =
            crate::board::end_handle_at(&doc, &sel, ev.p(), ev.zoom).is_some() || crate::board::path_handle_at(&doc, &sel, ev.p(), ev.zoom).is_some();
        if tool == ToolId::Move && !self.tool.dev_mode && on_handle {
            cursor = Cursor::Grab;
        }
        if let Some(b) = crate::board_table::border_at(&doc, &sel, ev.p(), ev.zoom).filter(|_| tool == ToolId::Move && !self.tool.dev_mode) {
            cursor = Cursor::Resize(if b.column { 0.0 } else { 90.0 });
        }
        self.tool.overlay.measure_box = measure_box;
        self.tool.overlay.cursor = cursor;
        if tool == ToolId::Pen {
            // Where a click would land (snapped), with its guides.
            let (to, g) = if ev.shift { (ev.p(), Vec::new()) } else { self.snap_pen_tool(ev)? };
            guides = g;
            self.tool.overlay.cursor = Cursor::Pen(self.pen_cursor(&doc, &sel, to, ev.zoom));
            if let Some((last, _, out)) = self.tool.pen.as_ref().and_then(|pen| pen.points.last()) {
                // With Shift the band ends where a click puts the point (#970).
                let to = if ev.shift { at_angle_step(*last, to, PEN_STEP) } else { to };
                self.tool.overlay.rubber = Some([last.x, last.y, to.x, to.y]);
                self.tool.overlay.rubber_handle = (out.hypot() > 0.0).then_some([last.x + out.x, last.y + out.y]);
            }
        }
        self.tool.overlay.guides = guides;
        if tool == ToolId::Connector {
            self.connector_hover(ev);
        }
        // The stamp tool: the object a click would stick the stamp to (as `board.stamp` finds it).
        self.tool.overlay.stamp_target =
            (tool == ToolId::Stamp && crate::board::is_board(&doc)).then(|| crate::board::stamp_target(&doc, page, ev.p(), None)).flatten();
        self.follow_widget_hover(widget_hover);
        let ds = self.ds_mut()?;
        if ds.hover != hover {
            ds.hover = hover;
            ds.revision += 1;
        }
        Ok(())
    }

    /// What a click with the Pen tool at `p` (where it snaps) would do: close the path on its first
    /// point, connect to another of its points, go on from a selected open path's end, or add a
    /// new point (the same tests as [`Self::pen_down`]).
    fn pen_cursor(&self, doc: &Document, sel: &[NodeId], p: Point, zoom: f64) -> PenCursor {
        let near = |q: &Point| (*q - p).hypot() * zoom < 8.0;
        let on_point = match &self.tool.pen {
            None => selected_end_at(doc, sel, p, 8.0 / zoom.max(1e-6)).is_some(),
            Some(pen) => {
                let n = pen.points.len();
                (n > 2 && pen.points.first().is_some_and(|(q, _, _)| near(q)))
                    || (1..n.saturating_sub(1)).any(|k| pen.points.get(k).is_some_and(|(q, _, _)| near(q)))
            }
        };
        if on_point { PenCursor::Close } else { PenCursor::New }
    }

    /// Whether what the gesture did to `ids` so far is an edit only a main component can make
    /// (`moved`: their place among the layers counts too): it is undone when the gesture ends.
    pub(super) fn refused(&self, ids: &[NodeId], moved: bool) -> bool {
        let Ok(ds) = self.ds() else { return false };
        ds.interaction.as_ref().is_some_and(|it| {
            ids.iter().any(|m| {
                (moved && !crate::components::move_allowed(&it.doc, &ds.doc, *m))
                    || crate::components::refused_override(&it.doc, &ds.doc, *m).is_some()
            })
        }) || (moved && self.slot_refused(ids).is_some())
    }

    /// Why moving layers `ids` so far puts into, or takes out of, an instance's slot what its
    /// settings don't allow ([`crate::components::slot_refusal`] of their new and old parents).
    pub(super) fn slot_refused(&self, ids: &[NodeId]) -> Option<String> {
        let ds = self.ds().ok()?;
        let it = ds.interaction.as_ref()?;
        let parent = |d: &Document, m: &NodeId| d.node(*m).and_then(|n| n.parent);
        ids.iter().flat_map(|m| [parent(&ds.doc, m), parent(&it.doc, m)]).flatten().find_map(|p| crate::components::slot_refusal(&it.doc, &ds.doc, p))
    }
}
