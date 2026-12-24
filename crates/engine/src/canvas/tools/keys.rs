use super::{Document, Gesture, NodeId, Overlay, Point, PointerEvent, PointerKind, Result, Session, ShapeHandle, ToolId, json, textedit};

impl Session {
    /// Keys the current mode handles before menu shortcuts (vector edit mode's tools and point
    /// keys, Enter to finish the shape builder). Returns whether the key was used.
    pub fn tool_key(&mut self, name: &str, shift: bool, alt: bool, cmd: bool) -> Result<bool> {
        // A waiting click's point (vector edit mode) is kept before a key acts on it.
        self.settle_click()?;
        // Dev Mode edits nothing: keys go to the commands (which it refuses in the app).
        if self.tool.dev_mode {
            return Ok(false);
        }
        // Enter while the pen draws ends the path and edits it with the Move tool (#1430).
        if name == "Enter" && !alt && !cmd && self.tool.pen.is_some() {
            self.pen_enter()?;
            return Ok(true);
        }
        if self.ds().is_ok_and(|d| d.vector_edit.is_some()) {
            return crate::vectoredit::key(self, name, shift, alt, cmd);
        }
        if !alt && !cmd && self.guide_key(name, shift)? {
            return Ok(true);
        }
        crate::shapebuilder::key(self, name)
    }

    /// Keys for a selected ruler guide: Delete removes it, arrows across it nudge it (Shift: the big
    /// nudge), Escape deselects it.
    fn guide_key(&mut self, name: &str, shift: bool) -> Result<bool> {
        let Some((owner, index)) = self.ds()?.selected_guide() else { return Ok(false) };
        // Backspace is Delete, `Left` is `ArrowLeft`, and so on.
        let name = crate::keymap::normalize(name).map_or(name, |(k, _)| k);
        let page = self.page()?;
        let at = |mut p: serde_json::Value| {
            if owner != page {
                p["frame"] = json!(owner);
            }
            p
        };
        let Some(g) = self.doc()?.node(owner).and_then(|n| n.guides().get(index).cloned()) else { return Ok(false) };
        let step = if shift { self.prefs.nudge_big } else { self.prefs.nudge_small };
        let d = match (name, g.vertical) {
            ("Delete", _) => {
                self.execute("guide.remove", &at(json!({"index": index})))?;
                return Ok(true);
            }
            ("Escape", _) => {
                self.execute("guide.select", &json!({}))?;
                return Ok(true);
            }
            ("ArrowLeft", true) | ("ArrowUp", false) => -step,
            ("ArrowRight", true) | ("ArrowDown", false) => step,
            _ => return Ok(false),
        };
        self.execute("guide.move", &at(json!({"index": index, "offset": g.offset + d})))?;
        Ok(true)
    }

    /// The layer under `p` for a click: the topmost on `page`, or in the focus view the focused
    /// frame's. Boolean groups are hit by their results ([`crate::booleans::result_outline`]); in
    /// outline mode shapes only on their outlines.
    pub fn hit(&self, doc: &Document, page: NodeId, p: Point, tol: f64) -> Option<NodeId> {
        self.hit_pick(doc, page, p, tol, false)
    }

    /// [`Session::hit`] for a pick (a press, a hover, a right-click) with Cmd/Ctrl held when
    /// `deep`: it reaches through a nested frame, component or instance where that has no
    /// visible fill (see [`figcraft_doc::geometry::HitOpts::deep`]).
    pub fn hit_pick(&self, doc: &Document, page: NodeId, p: Point, tol: f64, deep: bool) -> Option<NodeId> {
        self.hit_pick_opts(doc, page, p, tol, figcraft_doc::geometry::HitOpts { deep, ..Default::default() })
    }

    /// [`Session::hit_pick`] with `opts`: a right-click reaches locked layers too, so its menu can
    /// unlock the one under the pointer.
    pub fn hit_pick_opts(&self, doc: &Document, page: NodeId, p: Point, tol: f64, opts: figcraft_doc::geometry::HitOpts) -> Option<NodeId> {
        let sel = self.selection();
        let result = crate::booleans::result_outline(doc, &sel);
        let image = |paint: &figcraft_color::ImagePaint, n: &figcraft_doc::Node, lp: Point| crate::canvas::image_hit::coverage(doc, paint, n, lp);
        let focus = self.ds().ok().and_then(crate::DocState::focused);
        // Outline mode draws no fills: shapes are clicked on their outlines, reaching what's behind.
        if let Some(v) = self.ds().ok().map(|d| &d.view).filter(|v| v.outlines) {
            // What it draws besides the shapes can be clicked too.
            let also = figcraft_doc::geometry::OutlineHits { hidden: v.outline_hidden, bounds: v.outline_bounds };
            return figcraft_doc::geometry::hit_outlines(doc, focus.unwrap_or(page), p, tol, Some(&result), also);
        }
        match focus {
            Some(f) => figcraft_doc::geometry::hit_in_opts(doc, f, p, tol, Some(&result), opts, Some(&image)),
            None => figcraft_doc::geometry::hit_leaf_opts(doc, page, p, tol, Some(&result), opts, Some(&image)),
        }
    }

    /// Enter with a shape or frame tool (`tool.place`): what a click with it makes, centred on `at`
    /// (default the middle of the view) and selected.
    pub fn place(&mut self, at: Option<Point>) -> Result<()> {
        let tool = self.tool.tool;
        let refuse = |why: &str| Err(crate::EngineError::Disabled("tool.place".into(), why.into()));
        if !tool.draws_shape() {
            return refuse("choose a shape or frame tool first");
        }
        if self.tool.busy() {
            return refuse("finish the drag first");
        }
        // The crosshair the arrows moved goes with the placement, which lands on it when no point
        // is given.
        let crosshair = self.crosshair();
        self.tool.place_at = None;
        let v = &self.ds()?.view;
        let (c, zoom) = (at.or(crosshair).unwrap_or(Point::new(v.cx, v.cy)), v.zoom);
        // The board Shapes tool centres its own shape on the press; the others get half a click's size.
        let (w, h) = if matches!(tool, ToolId::BoardShape) { (0.0, 0.0) } else { tool.click_size() };
        let ev = |kind| PointerEvent::at(kind, c.x - w / 2.0, c.y - h / 2.0, zoom);
        let r = self.pointer(&ev(PointerKind::Down)).and_then(|()| self.pointer(&ev(PointerKind::Up)));
        if r.is_err() {
            self.tool.gesture = Gesture::None;
            if let Err(e) = self.cancel_interaction() {
                log::warn!("cancelling the failed key interaction: {e}");
            }
        }
        r
    }

    /// Keyboard Escape: cancel gestures, finish pens, leave text editing, then deselect (in the
    /// focus view, once the focused frame or nothing is selected, it ends the focus view).
    pub fn escape(&mut self) -> Result<()> {
        self.settle_click()?;
        // Following someone in a live session, or an AI agent: Escape stops that (both) first.
        let (person, agent) = (self.live_unfollow(), self.agent_unfollow());
        if person || agent {
            return Ok(());
        }
        if self.tool.pen.is_some() {
            return self.pen_end();
        }
        if self.tool.busy() {
            if matches!(self.tool.gesture, Gesture::Tape { .. }) {
                // Only the strip shown goes: an edit made during the drag stays.
                self.tool.overlay = Overlay::default();
                return self.tape_abandon();
            }
            self.tool.gesture = Gesture::None;
            // The release that follows picks no table cell either.
            self.tool.table_press = None;
            self.tool.highlighter_preview = None;
            self.tool.ink_hold = Default::default();
            self.tool.overlay = Overlay::default();
            return self.cancel_interaction();
        }
        // The placement crosshair goes first; the tool stays. One left on another page or
        // document goes quietly.
        let shown = self.crosshair().is_some();
        self.tool.place_at = None;
        if shown {
            if let Ok(ds) = self.ds_mut() {
                ds.revision += 1;
            }
            return Ok(());
        }
        if self.end_origin_edit() {
            return Ok(());
        }
        if self.ds()?.text_edit.is_some() {
            return textedit::end(self);
        }
        if self.ds()?.vector_edit.is_some() {
            return crate::vectoredit::escape(self);
        }
        if self.tool.tool != ToolId::Move {
            self.set_tool(ToolId::Move);
            return Ok(());
        }
        // Cells picked in the selected table are let go before the table is deselected.
        if self.table_escape() {
            return Ok(());
        }
        let sel = self.selection();
        if let Some(f) = self.ds()?.focused()
            && (sel.is_empty() || sel == [f])
        {
            return crate::cmd::section::unfocus(self);
        }
        // Escape clears the selection whatever its nesting (measured in Figma: it never selects the
        // parent).
        self.set_selection(vec![]);
        Ok(())
    }

    /// Whether the Move tool shows arc and shape handles now (not while another gesture runs, nor
    /// in vector or text edit mode).
    pub(super) fn arc_handles_shown(&self) -> bool {
        let arc_drag = matches!(self.tool.gesture, Gesture::Arc { .. } | Gesture::Shape { .. });
        self.tool.tool == ToolId::Move
            && !self.tool.dev_mode
            && (arc_drag || !self.tool.busy())
            && self.ds().is_ok_and(|ds| ds.vector_edit.is_none() && ds.text_edit.is_none())
    }

    /// The selected ellipse's arc handles as the canvas shows them at the current zoom.
    pub fn arc_handles(&self) -> Option<crate::arc_handles::ArcHandles> {
        let ds = self.ds().ok()?;
        self.arc_handles_shown().then(|| crate::arc_handles::handles(&ds.doc, &ds.selection, ds.view.zoom)).flatten()
    }

    /// The selected shape's corner radius and star ratio handles as the canvas shows them now.
    pub fn shape_handles(&self) -> Vec<(ShapeHandle, [f64; 2])> {
        let Ok(ds) = self.ds() else { return vec![] };
        if self.arc_handles_shown() { crate::shape_handles::handles(&ds.doc, &ds.selection, ds.view.zoom) } else { vec![] }
    }

    /// Snapshot of tool state for the UI / inspect.
    pub fn tool_info(&self) -> serde_json::Value {
        let shapes: Vec<serde_json::Value> = self.shape_handles().into_iter().map(|(h, at)| json!({"handle": h, "at": at})).collect();
        let crosshair = self.crosshair().map(|p| [p.x, p.y]);
        json!({"tool": self.tool.tool.id(), "busy": self.tool.busy(), "overlay": self.tool.overlay, "arcHandles": self.arc_handles(), "shapeHandles": shapes, "crosshair": crosshair})
    }

    /// The placement crosshair, while the document and page it was shown on are the ones in
    /// front (`ToolState::place_at`).
    pub fn crosshair(&self) -> Option<Point> {
        let here = self.ds().ok().map(|d| (d.uid, d.page));
        self.tool.place_at.filter(|_| here.is_some() && here == self.tool.place_on)
    }
}
