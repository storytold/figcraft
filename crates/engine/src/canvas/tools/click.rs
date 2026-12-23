use super::handles::{
    PATH_REACH_PX, colours_along, fills_show_on, label_at, locked_in, path_candidates, readable_text_fills, readable_text_fills_over,
};
use super::{
    Affine, Document, Gesture, Node, NodeId, NodeKind, Point, PointerEvent, Rect, Result, Session, Sizing, TextAutoResize, TextData, TextPath,
    ToolId, frame_at, json, select_target, textedit, within_slop,
};

impl Session {
    /// Handle a double-click gesture: finish a pen path, rename or click labels/widgets,
    /// cancel an in-progress move/resize/draw/marquee, handle board double-clicks, enter text
    /// editing (select-all on entry, word-select inside the running edit), enter vector editing
    /// for selected shapes, and step groups/frames one level deeper.
    /// A double-click on `leaf` that a board object or a widget's editable field takes (typing into
    /// a sticky or a shape on a board; editing the field like any text, its plugin told when editing
    /// ends). Whether it was taken.
    fn object_double_click(&mut self, doc: &Document, leaf: NodeId, sel: &[NodeId], p: Point, edits: bool) -> Result<bool> {
        // A document is edited in its source: the Design panel's field takes the keys.
        if edits
            && matches!(self.tool.tool, ToolId::Move | ToolId::Scale)
            && let Some(d) = crate::markdown_doc::document_of(doc, leaf)
        {
            self.set_selection(vec![d]);
            self.request_ui("document.editSource", serde_json::json!({"id": d}));
            return Ok(true);
        }
        if matches!(self.tool.tool, ToolId::Move | ToolId::Scale) && self.board_double_click(doc, leaf, sel)? {
            return Ok(true);
        }
        match crate::widgets::field_at(doc, leaf, p).filter(|_| edits) {
            Some(field) => textedit::begin(self, field, None, false).map(|()| true),
            None => Ok(false),
        }
    }

    /// A double-click on an edge handle of the one selected layer auto layout sizes: Hug contents
    /// on that axis for an auto layout frame, Fill container with Alt for a child of one (a
    /// vertical edge sizes the width, a horizontal one the height), and Auto width for a text layer
    /// without it on its left or right edge. Whether it applied: on any other layer, or off the
    /// edges, the double-click goes on as before.
    fn edge_double_click(&mut self, doc: &Document, sel: &[NodeId], ev: &PointerEvent) -> Result<bool> {
        let [id] = sel[..] else { return Ok(false) };
        let Some(super::Handle::Edge(edge)) = super::handles::handle_at(doc, sel, ev.p(), ev.zoom) else { return Ok(false) };
        let Some(n) = doc.node(id) else { return Ok(false) };
        // Edges run top, right, bottom, left: the odd ones are vertical and size the width. While
        // the text is being edited, a double-click selects a word instead. A text that fills its
        // auto layout parent's width hugs its text too, or the parent would keep stretching it.
        let fills = n.child_layout.sizing_h == Sizing::Fill;
        if !ev.alt
            && edge % 2 == 1
            && n.kind.text().is_some_and(|t| t.auto_resize != TextAutoResize::WidthAndHeight || fills)
            && self.ds()?.text_edit.is_none()
        {
            let mut props = serde_json::Map::new();
            if fills {
                props.insert("sizingH".to_string(), json!("hug"));
            }
            props.insert("textAutoResize".to_string(), json!("widthAndHeight"));
            self.execute("node.set", &json!({"id": id, "props": props}))?;
            return Ok(true);
        }
        let applies = if ev.alt {
            !n.child_layout.absolute && n.parent.and_then(|p| doc.node(p)).is_some_and(|p| p.layout.is_some())
        } else {
            n.layout.is_some()
        };
        if !applies {
            return Ok(false);
        }
        let mut props = serde_json::Map::new();
        props.insert(if edge % 2 == 1 { "sizingH" } else { "sizingV" }.to_string(), json!(if ev.alt { "fill" } else { "hug" }));
        self.execute("node.set", &json!({"id": id, "props": props}))?;
        Ok(true)
    }

    pub(super) fn double_click(&mut self, ev: &PointerEvent) -> Result<()> {
        let ds = self.ds()?;
        let (doc, sel, page) = (ds.doc.clone(), ds.selection.clone(), ds.page);
        if self.tool.tool == ToolId::Pen {
            return self.pen_double_click(ev);
        }
        // A quick Shift or Cmd/Ctrl click on a cell of the selected table still picks cells: it is a
        // press (sent here when it came along with the double-click) and a release, as its press
        // was a plain one.
        if self.table_press_missed(ev) {
            self.pointer(&PointerEvent { kind: super::PointerKind::Down, ..ev.clone() })?;
            // The press began something else (a border's resize): its release ends it.
            if !self.table_picks_on_release(ev) {
                return self.up(ev);
            }
        }
        if self.table_picks_on_release(ev) {
            return self.up(&PointerEvent { shift: false, cmd: false, ctrl: false, ..ev.clone() });
        }
        let edits = !self.tool.dev_mode;
        // A frame's or section's name label: rename it there (the canvas puts a field over it).
        // Labels come before widgets, as on a press; the second press began a move: undo it.
        if edits
            && matches!(self.tool.tool, ToolId::Move | ToolId::Scale)
            && !(ev.shift || ev.cmd || ev.alt)
            && let Some(id) = label_at(&doc, page, &self.tool.labels, ev.p())
        {
            self.tool.gesture = Gesture::None;
            self.cancel_interaction()?;
            if sel != [id] {
                self.set_selection(vec![id]);
            }
            self.request_ui("canvas.renameLabel", serde_json::json!({"id": id}));
            return Ok(());
        }
        // A selected straight connector's bend goes, and the line runs straight there again; the
        // second press began dragging it: undo that.
        if edits
            && matches!(self.tool.tool, ToolId::Move | ToolId::Scale)
            && !(ev.shift || ev.cmd || ev.alt)
            && crate::board::end_handle_at(&doc, &sel, ev.p(), ev.zoom).is_none()
            && let Some((id, portion)) = crate::board::path_handle_at(&doc, &sel, ev.p(), ev.zoom)
            && let Some(bend) = crate::board::bend_of(&doc, id, portion)
        {
            self.tool.gesture = Gesture::None;
            self.cancel_interaction()?;
            self.execute("board.removeBend", &serde_json::json!({"id": id, "bend": bend}))?;
            return Ok(());
        }
        // Quick clicks on a widget's clickable part are clicks, one by one.
        if edits
            && matches!(self.tool.tool, ToolId::Move | ToolId::Scale)
            && !(ev.shift || ev.cmd || ev.alt)
            && self.hit(&doc, page, ev.p(), ev.tol() * 2.0).and_then(|hit| crate::widgets::target_at(&doc, hit, ev.p())).is_some()
        {
            self.tool.gesture = Gesture::None;
            self.cancel_interaction()?;
            self.widget_click(ev.p(), ev.tol() * 2.0)?;
            return Ok(());
        }
        // The second press began a move, a resize, a shape, a marquee or a connector's reshape: a
        // double-click isn't one.
        if matches!(
            self.tool.gesture,
            Gesture::Move { .. } | Gesture::Resize { .. } | Gesture::Draw { .. } | Gesture::Marquee { .. } | Gesture::Reshape { .. }
        ) {
            self.tool.gesture = Gesture::None;
            self.tool.overlay.marquee = None;
            self.cancel_interaction()?;
        }
        // A fixed-width text layer's side edge: Auto width. An edge of an auto layout object's
        // bounding box: Hug contents on that axis, with Alt Fill container ("Tip: Double-click the
        // vertical or horizontal edge of an auto layout object's bounding box to set it to Hug
        // contents." and "Hold ⌥ Option or Alt and double-click the vertical or horizontal edge of
        // an auto layout object's bounding box to set it to Fill container.", Guide to auto layout).
        if edits && matches!(self.tool.tool, ToolId::Move | ToolId::Scale) && !(ev.shift || ev.cmd) && self.edge_double_click(&doc, &sel, ev)? {
            return Ok(());
        }
        // With Cmd/Ctrl, the pick reaches through an unfilled overlay as a Cmd/Ctrl-click does, so
        // the layer under it is edited at once.
        let hit_here = self.hit_pick(&doc, page, ev.p(), ev.tol() * 2.0, ev.cmd);
        // A double-click on the one selected shape with an image fill crops the image, as Crop
        // image does, and opens the image fill in the colour picker beside it.
        if edits
            && matches!(self.tool.tool, ToolId::Move | ToolId::Scale)
            && !(ev.shift || ev.cmd || ev.alt)
            && let [id] = sel[..]
            && doc.node(id).is_some_and(|n| n.kind.is_shape() && crate::cmd::image::top_image_fill(n).is_some())
            && doc.world_bounds(id).is_some_and(|b| b.contains(ev.p()))
            && hit_here.is_none_or(|h| h == id || doc.is_ancestor(id, h))
        {
            self.execute("image.crop", &serde_json::json!({"ids": [id], "picker": true}))?;
            return Ok(());
        }
        // A double-click anywhere on the one selected shape edits its points, like Enter: also
        // inside a hollow (unfilled) closed shape, where the hit test finds nothing under the
        // pointer (an open path or a line has no inside: only its stroke counts).
        if edits
            && let [id] = sel[..]
            && doc.node(id).is_some_and(|n| n.kind.is_shape() && figcraft_doc::geometry::is_closed(n))
            && doc.world_bounds(id).is_some_and(|b| b.contains(ev.p()))
            && hit_here.is_none_or(|h| h == id || doc.is_ancestor(id, h))
        {
            return crate::vectoredit::begin_many(self, &[id]);
        }
        let Some(leaf) = hit_here else { return Ok(()) };
        if self.object_double_click(&doc, leaf, &sel, ev.p(), edits)? {
            return Ok(());
        }
        let target = select_target(&doc, leaf, &sel, true);
        // Text: edit at the click.
        if edits
            && doc.node(target).is_some_and(|n| matches!(n.kind, NodeKind::Text(_)))
            && (sel.contains(&target) || select_target(&doc, leaf, &sel, false) == target)
        {
            // Entering a text selects all of it; in the text being edited, the word. A
            // double-click inside the running edit is an ordinary edit: starting a new session
            // here would replace the IME owner's epoch and drop a composition on a plain gesture.
            let editing = self.ds()?.text_edit.as_ref().is_some_and(|te| te.id == target);
            let idx = self.text_index_at(target, ev.p())?;
            if editing {
                textedit::select_word(self, idx)?;
            } else {
                textedit::begin(self, target, Some(idx), false)?;
                textedit::key(self, "SelectAll", false, false, false)?;
            }
            return Ok(());
        }
        // Shapes and vectors: enter vector edit mode (every selected shape, the clicked one active).
        // A shape clicked on its own edits even when the click that selects it and the double-click
        // arrived in one frame (a press and a release the canvas took together), so no selection was
        // made yet; another layer's shapes are reached one level at a time, as below.
        if edits && doc.node(target).is_some_and(|n| n.kind.is_shape()) && (sel.contains(&target) || select_target(&doc, leaf, &sel, false) == target)
        {
            let mut ids = if sel.contains(&target) { crate::vectoredit::enter_targets(&doc, &sel).unwrap_or_default() } else { vec![target] };
            ids.retain(|i| *i != target);
            ids.insert(0, target);
            return crate::vectoredit::begin_many(self, &ids);
        }
        // Groups, frames and boolean groups: select one level deeper (the layer under the pointer).
        if ev.shift && !ev.cmd {
            // Both presses recorded here are this double-click's; without them (the presses came in
            // one frame with the double-click, or with another tool) the current selection stands in.
            let before_the_clicks = match std::mem::take(&mut self.tool.selections_before_last_two_presses) {
                [Some((first, before)), Some((second, _))] if within_slop(ev, first) && within_slop(ev, second) => before,
                _ => sel.clone(),
            };
            let entered_here = before_the_clicks.iter().any(|s| *s == leaf || doc.is_ancestor(*s, leaf));
            let deeper = if entered_here {
                figcraft_doc::geometry::enter_target(&doc, leaf, &before_the_clicks)
            } else {
                let mut branch = doc.ancestors(leaf);
                branch.reverse();
                branch.push(leaf);
                let clicked = select_target(&doc, leaf, &before_the_clicks, false);
                let beside_the_selection = before_the_clicks
                    .iter()
                    .filter_map(|s| branch.iter().rposition(|b| doc.is_ancestor(*b, *s)))
                    .max()
                    .and_then(|shared| branch.get(shared + 1))
                    .copied();
                let start = beside_the_selection.filter(|b| doc.is_ancestor(clicked, *b)).unwrap_or(clicked);
                figcraft_doc::geometry::enter_target(&doc, leaf, &[start])
            };
            let mut alongside: Vec<NodeId> = before_the_clicks
                .into_iter()
                .filter(|s| doc.contains(*s) && *s != deeper && !doc.is_ancestor(*s, deeper) && !doc.is_ancestor(deeper, *s))
                .collect();
            alongside.push(deeper);
            self.set_selection(alongside);
            return Ok(());
        }
        let deeper = figcraft_doc::geometry::enter_target(&doc, leaf, &sel);
        if deeper != target || !sel.contains(&deeper) {
            self.set_selection(vec![deeper]);
        }
        Ok(())
    }

    /// A plain click at `p` on a clickable part of a widget calls its plugin back (a failure is
    /// shown as a message).
    pub(super) fn widget_click(&mut self, p: Point, tol: f64) -> Result<()> {
        let (doc, page) = (self.doc()?.clone(), self.page()?);
        let Some((id, target)) = self.hit(&doc, page, p, tol).and_then(|hit| crate::widgets::target_at(&doc, hit, p)) else { return Ok(()) };
        if let Err(e) = self.execute("widget.click", &serde_json::json!({"id": id, "target": target})) {
            self.message = Some(e.to_string());
        }
        Ok(())
    }

    /// The char index in text node `id` at page point `p`.
    pub fn text_index_at(&self, id: NodeId, p: Point) -> Result<usize> {
        let doc = self.doc()?;
        let n = doc.get(id)?;
        let local = doc.world_transform(id).inverse() * p;
        let Some((layout, dy)) = figcraft_text::layout_node(n) else { return Ok(0) };
        Ok(layout.hit(local.x, local.y - dy))
    }

    pub(super) fn text_click(&mut self, id: NodeId, ev: &PointerEvent, extend: bool) -> Result<()> {
        let idx = self.text_index_at(id, ev.p())?;
        textedit::set_caret(self, idx, extend)?;
        self.tool.gesture = Gesture::TextSelect { id };
        Ok(())
    }

    pub(super) fn text_down(&mut self, ev: &PointerEvent) -> Result<()> {
        let ds = self.ds()?;
        if let Some(te) = ds.text_edit.clone() {
            if ds.doc.world_bounds(te.id).is_some_and(|b| b.contains(ev.p())) {
                return self.text_click(te.id, ev, ev.shift);
            }
            textedit::end(self)?;
        }
        // Read after the edit before ended: it may have taken an empty text box away.
        let ds = self.ds()?;
        let (doc, page) = (ds.doc.clone(), ds.page);
        // Clicking existing text edits it.
        if let Some(leaf) = self.hit(&doc, page, ev.p(), ev.tol() * 2.0)
            && doc.node(leaf).is_some_and(|n| matches!(n.kind, NodeKind::Text(_)))
        {
            let idx = self.text_index_at(leaf, ev.p())?;
            textedit::begin(self, leaf, Some(idx), false)?;
            self.tool.gesture = Gesture::TextSelect { id: leaf };
            return Ok(());
        }
        // New text at the click (Figma puts the baseline-ish top-left there).
        let parent = frame_at(&doc, page, ev.p(), &[]).unwrap_or(page);
        let defaults = self.default_props.text.clone();
        // Text put into an instance's slot is part of the step, as the slot takes it as its own
        // content: an empty one left behind then puts the slot back as it was.
        let in_slot = crate::components::slot_scope(&doc, parent).is_some_and(|s| crate::components::owning_instance(&doc, s).is_some());
        if in_slot {
            self.begin_interaction(ToolId::Text.label())?;
        }
        let ds = self.ds_mut()?;
        let d = ds.doc_mut();
        let id = d.alloc_id();
        let mut n = Node::new(id, NodeKind::Text(TextData::default().into()), "Text", 1.0, 14.0);
        let pw = d.world_transform(parent);
        let at = Point::new(ev.x.round(), (ev.y - 7.0).round());
        n.transform = pw.inverse() * Affine::translate(at.to_vec2());
        n.name = String::new();
        if let Some(fills) = readable_text_fills(d, parent) {
            n.fills = fills;
        }
        d.insert(n, parent, None)?;
        if in_slot {
            // Goes in like a drop: the slot adopts it (filling with it, when set to), or its
            // settings refuse it.
            crate::normalize(d, &doc);
            if let Some(why) = crate::components::slot_refusal(&doc, d, parent) {
                self.cancel_interaction()?;
                return Err(crate::EngineError::Disabled(ToolId::Text.label().into(), why));
            }
        }
        let ds = self.ds_mut()?;
        let d = ds.doc_mut();
        // Edit ▸ Set default properties from a text layer: its fills and font (best effort).
        if let Some(defaults) = &defaults
            && let Err(e) = crate::cmd::edit::apply_copied_props("edit.setDefaultProperties", d, id, defaults)
        {
            log::warn!("default properties not applied to a new text layer: {e}");
        }
        let line = d.node_mut(id).map_or(14.0, |n| {
            if let Some((w, h)) = figcraft_text::auto_size(n) {
                n.width = w.max(1.0);
                n.height = h;
            }
            n.height
        });
        ds.selection = vec![id];
        textedit::begin(self, id, Some(0), true)?;
        self.tool.gesture = Gesture::TextBox { id, start: ev.p(), line };
        if !self.prefs.keep_tool {
            self.tool.tool = ToolId::Move;
        }
        Ok(())
    }

    /// The layer whose path is under `ev` for the Text on a path tool and where along it the press
    /// is (0..1 by length): the front-most shape or vector layer within a few screen pixels of its
    /// first subpath (the one text follows), not locked and not inside an instance. Layers in front
    /// whose path is further away don't hide it.
    pub(crate) fn path_at(&self, doc: &Document, page: NodeId, ev: &PointerEvent) -> Option<(NodeId, f64)> {
        let reach = ev.tol() * PATH_REACH_PX;
        let near = |id: NodeId| -> Option<(NodeId, f64)> {
            let n = doc.node(id)?;
            let shape = matches!(
                n.kind,
                NodeKind::Rectangle
                    | NodeKind::Ellipse { .. }
                    | NodeKind::Polygon { .. }
                    | NodeKind::Star { .. }
                    | NodeKind::Line
                    | NodeKind::Vector { .. }
            );
            if !shape || locked_in(doc, id) || crate::components::inside_instance(doc, id) {
                return None;
            }
            let geom = figcraft_doc::geometry::stroke_geometry(n)?;
            let line = figcraft_geom::measure::polylines(&geom)?.into_iter().next()?;
            // Measured on the page (a layer scaled more one way than the other is still reached
            // where it shows), the start by length along the layer's own path.
            let world = doc.world_transform(id);
            let p = ev.p();
            let mut best: Option<(f64, f64)> = None;
            for (i, w) in line.points.windows(2).enumerate() {
                let (a, b) = (world * w[0], world * w[1]);
                let d = b - a;
                let l2 = d.hypot2();
                let u = if l2 > 1e-18 { ((p - a).dot(d) / l2).clamp(0.0, 1.0) } else { 0.0 };
                let dist = (a.lerp(b, u) - p).hypot();
                if best.is_none_or(|(_, bd)| dist < bd) {
                    let (la, lb) = (*line.lengths.get(i)?, *line.lengths.get(i + 1)?);
                    best = Some((la + u * (lb - la), dist));
                }
            }
            let (along, dist) = best?;
            let len = line.length();
            (len > 1e-9 && dist <= reach).then_some((id, along / len))
        };
        let mut candidates = Vec::new();
        path_candidates(doc, page, ev.p(), reach, 0, &mut candidates);
        candidates.into_iter().find_map(near)
    }

    /// A press with the Text on a path tool: on a path, a new empty text layer goes onto it,
    /// starting where it was pressed, and typing starts. The text takes the path layer's place,
    /// geometry, transform, constraints and effects, and its fills when text in them shows where
    /// it goes ([`fills_show_on`]); the path layer is removed. Ending the edit with nothing typed
    /// puts the path back without an undo step ([`textedit::end`]). Elsewhere a press does nothing.
    pub(super) fn text_on_path_down(&mut self, ev: &PointerEvent) -> Result<()> {
        if let Some(te) = self.ds()?.text_edit.clone() {
            if self.ds()?.doc.world_bounds(te.id).is_some_and(|b| b.contains(ev.p())) {
                return self.text_click(te.id, ev, ev.shift);
            }
            textedit::end(self)?;
        }
        let ds = self.ds()?;
        let (doc, page) = (ds.doc.clone(), ds.page);
        let Some((path, start)) = self.path_at(&doc, page, ev) else { return Ok(()) };
        let Some(pn) = doc.node(path) else { return Ok(()) };
        let (Some(parent), Some(geom)) = (pn.parent, figcraft_doc::geometry::stroke_geometry(pn)) else { return Ok(()) };
        let index = doc.index_in_parent(path);
        self.begin_interaction("Text on a path")?;
        let ds = self.ds_mut()?;
        let d = ds.doc_mut();
        let id = d.alloc_id();
        let mut n = Node::new(id, NodeKind::Text(TextData::default().into()), "Text", pn.width, pn.height);
        n.name = String::new();
        n.transform = pn.transform;
        n.constraints = pn.constraints;
        n.child_layout = pn.child_layout.clone();
        let effects = !pn.effects.is_empty();
        if effects {
            n.effects = pn.effects.clone();
            n.styles.effect = pn.styles.effect.clone();
        }
        // A path drawn with a stroke only has no fill to give, and text in a fill about the colour
        // of what is behind it can't be seen (a new shape's grey on a light page): the text gets
        // the usual one, readable on what is behind the path.
        let behind = colours_along(&doc, pn, start, false, TextData::default().style.font_size, 0.0, 0.0);
        let filled = fills_show_on(pn, &behind);
        if filled {
            n.fills = pn.fills.clone();
            n.styles.fill = pn.styles.fill.clone();
        } else if let Some(fills) = readable_text_fills_over(&doc, &behind, parent) {
            n.fills = fills;
        }
        // As `text.onPath`: a binding goes with the list it binds into (`fill`, `fills`, `fills/N/…`).
        let carried = |k: &str| match crate::cmd::lists::list_binding(k) {
            Some((crate::cmd::lists::BoundList::Fills, ..)) => filled,
            Some((crate::cmd::lists::BoundList::Effects, ..)) => effects,
            _ => false,
        };
        n.bound = pn.bound.iter().filter(|(k, _)| carried(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
        if let NodeKind::Text(t) = &mut n.kind {
            let mut tp = TextPath::new(&geom);
            tp.start = start;
            t.path = Some(Box::new(tp));
        }
        d.insert(n, parent, index)?;
        d.remove(path)?;
        ds.selection = vec![id];
        textedit::begin(self, id, Some(0), true)?;
        if !self.prefs.keep_tool {
            self.tool.tool = ToolId::Move;
        }
        Ok(())
    }

    /// Drag out a new text box: past the drag slop it has the drag's size (at least one line
    /// tall) and its top-left, and that size is fixed.
    pub(super) fn text_box_drag(&mut self, ev: &PointerEvent, id: NodeId, start: Point, line: f64) -> Result<()> {
        if within_slop(ev, start) {
            return Ok(());
        }
        let r = Rect::from_points(start, ev.p());
        let d = self.ds_mut()?.doc_mut();
        let pw = d.node(id).and_then(|n| n.parent).map(|p| d.world_transform(p)).unwrap_or_default();
        let n = d.get_mut(id)?;
        n.transform = pw.inverse() * Affine::translate((r.x0.round(), r.y0.round()));
        n.width = r.width().round().max(1.0);
        n.height = r.height().round().max(line);
        // A side a slot set to fill (when it took the new layer) keeps filling it.
        let l = &mut n.child_layout;
        for s in [&mut l.sizing_h, &mut l.sizing_v] {
            if *s != Sizing::Fill {
                *s = Sizing::Fixed;
            }
        }
        if let NodeKind::Text(t) = &mut n.kind {
            t.auto_resize = TextAutoResize::None;
        }
        self.ds_mut()?.revision += 1;
        Ok(())
    }

    pub(super) fn eyedrop(&mut self, ev: &PointerEvent) -> Result<()> {
        let ds = self.ds()?;
        let doc = ds.doc.clone();
        // One screen pixel centred on the pointer (its top left half a pixel up and to the left).
        let scale = ev.zoom.max(0.01);
        let view = figcraft_render::View { origin: (ev.x - 0.5 / scale, ev.y - 0.5 / scale), scale, width: 1, height: 1 };
        // As the canvas draws it: an image magnified past 2x shows its pixels, so the colour picked
        // is the pixel under the pointer, not a blend with its neighbours (#2189).
        let opts = figcraft_render::Options { magnified_image_pixels: true, ..Default::default() };
        let Some(pix) = figcraft_render::render_view(&doc, ds.page, &view, &opts) else { return Ok(()) };
        let rgba = figcraft_render::to_rgba8(&pix);
        let c = figcraft_color::Color::from_rgba8(
            rgba.first().copied().unwrap_or(0),
            rgba.get(1).copied().unwrap_or(0),
            rgba.get(2).copied().unwrap_or(0),
            255,
        );
        let sel = ds.selection.clone();
        if self.tool.pick_only {
            self.tool.picked = Some(c);
        } else if ev.cmd && ev.shift {
            // Cmd/Ctrl+Shift: make a colour style or variable of it instead (the UI asks which
            // and what to call it; nothing is applied).
            self.request_ui("dialog.createFromColor", json!({"color": c.to_css_hex()}));
        } else if !sel.is_empty() {
            let (stroked, filled): (Vec<NodeId>, Vec<NodeId>) = sel.iter().partition(|id| doc.node(**id).is_some_and(takes_pick_on_stroke));
            self.grouped("Pick color", |s| {
                for (ids, key) in [(filled, "fill"), (stroked, "stroke")] {
                    if !ids.is_empty() {
                        s.execute("node.set", &json!({"ids": ids, "props": {key: c.to_css_hex()}}))?;
                    }
                }
                Ok(())
            })?;
        }
        self.recent_colors.retain(|x| *x != c);
        self.recent_colors.insert(0, c);
        self.recent_colors.truncate(16);
        self.message = Some(format!("Picked #{}", c.to_hex()));
        self.set_tool(ToolId::Move);
        Ok(())
    }
}

fn takes_pick_on_stroke(n: &Node) -> bool {
    !n.fills.iter().any(|p| p.visible) && n.strokes.iter().any(|p| p.visible)
}
