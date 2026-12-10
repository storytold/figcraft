use super::handles::SNAP_PX;
use super::pen::take_enclosed;
use super::{
    Affine, Cursor, Gesture, Node, NodeId, NodeKind, Point, PointerEvent, Rect, Result, Session, StrokeCap, Targets, ToolId, Vec2, frame_at,
    pencil_add, textedit,
};

impl Session {
    pub(super) fn draw_down(&mut self, ev: &PointerEvent) -> Result<()> {
        let ds = self.ds()?;
        let doc = ds.doc.clone();
        let page = ds.page;
        if ds.text_edit.is_some() {
            textedit::end(self)?;
        }
        // Frames drawn inside frames nest; sections only at the top or in sections.
        let parent = match self.tool.tool {
            ToolId::Section => {
                frame_at(&doc, page, ev.p(), &[]).filter(|f| doc.node(*f).is_some_and(|n| matches!(n.kind, NodeKind::Section { .. }))).unwrap_or(page)
            }
            _ => frame_at(&doc, page, ev.p(), &[]).unwrap_or(page),
        };
        // What the new layer will sit among: its parent frame's edges, layout grids and layers.
        let targets = Targets::gather_inside(&doc, page, parent, &[]);
        self.begin_interaction(self.tool.tool.label())?;
        self.tool.gesture = Gesture::Draw { start: ev.p(), id: None, parent, targets };
        Ok(())
    }

    pub(super) fn draw_drag(&mut self, ev: &PointerEvent, start: Point, id: Option<NodeId>, parent: NodeId, targets: &Targets) -> Result<()> {
        self.draw_shape(ev, start, id, parent, targets, false)
    }

    /// [`Self::draw_drag`]; `click`: a click's shape of the tool's default size, whose origin alone
    /// goes on the pixel grid so a cell larger than it never shrinks it.
    fn draw_shape(&mut self, ev: &PointerEvent, start: Point, id: Option<NodeId>, parent: NodeId, targets: &Targets, click: bool) -> Result<()> {
        let tool = self.tool.tool;
        let raw = ev.p();
        let mut p = ev.p();
        // Frames and sections land on whole pixels whatever the setting, also where a layer they
        // snap to doesn't (see `snap::always_on_pixels`).
        let board = matches!(tool, ToolId::Frame | ToolId::Section);
        // The pixel grid's cell with Snap to pixel grid on (whole pixels for frames without it).
        let grid = self.ds().map(|d| d.view.snap_pixel.then(|| d.view.grid_step())).unwrap_or(Some(1.0)).or(board.then_some(1.0));
        let on_grid = |p: Point| grid.map_or(p, |step| Point::new(crate::view_state::round_to(p.x, step), crate::view_state::round_to(p.y, step)));
        // Snapping to layers is worked out at the pointer and wins on the axes it snaps; the pixel
        // grid takes the others.
        let objects = self.ds().map(|d| d.view.snap_objects).unwrap_or(true) && !ev.cmd && !ev.ctrl;
        let (dx, dy, guides) = targets.snap_point_on(p.x, p.y, objects.then(|| SNAP_PX / ev.zoom.max(1e-6)), grid);
        p.x += dx;
        p.y += dy;
        if board {
            p = Point::new(p.x.round(), p.y.round());
        }
        let mut created = id;
        let page = self.page()?;
        // Edit ▸ Set default properties: what new shapes take (not frames, sections, slices, lines
        // or arrows, which keep their own look).
        let defaults = if matches!(tool, ToolId::Rectangle | ToolId::Ellipse | ToolId::Polygon | ToolId::Star) {
            self.default_props.shape.clone()
        } else {
            None
        };
        self.preview(|doc, sel| {
            let a = on_grid(start);
            let b = if click { a + (raw - start) } else { keep_size(a, p, raw - start, grid, matches!(tool, ToolId::Line | ToolId::Arrow)) };
            let pw = doc.world_transform(parent);
            let (kind, base) = match tool {
                ToolId::Frame => (NodeKind::Frame, "Frame"),
                ToolId::Section => (NodeKind::Section { contents_hidden: false }, "Section"),
                ToolId::Slice => (NodeKind::Slice, "Slice"),
                ToolId::Rectangle => (NodeKind::Rectangle, "Rectangle"),
                ToolId::Ellipse => (NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 }, "Ellipse"),
                ToolId::Polygon => (NodeKind::Polygon { count: 3 }, "Polygon"),
                ToolId::Star => (NodeKind::Star { count: 5, inner_ratio: 0.38 }, "Star"),
                ToolId::Line => (NodeKind::Line, "Line"),
                ToolId::Arrow => (NodeKind::Line, "Arrow"),
                _ => return Ok(()),
            };
            let name = match tool {
                ToolId::Frame | ToolId::Section | ToolId::Slice => doc.next_name(base),
                _ => base.to_string(),
            };
            let nid = doc.alloc_id();
            let mut n = if tool == ToolId::Section { Node::new_section(nid, name, 0.0, 0.0) } else { Node::new(nid, kind, name, 0.0, 0.0) };
            if tool == ToolId::Arrow {
                n.stroke.cap_end = StrokeCap::LineArrow;
            }
            if matches!(tool, ToolId::Line | ToolId::Arrow) {
                let mut v = b - a;
                if ev.shift {
                    let ang = (v.atan2() / (std::f64::consts::PI / 4.0)).round() * std::f64::consts::PI / 4.0;
                    v = Vec2::from_angle(ang) * v.hypot();
                }
                // Alt draws from the centre, as for the other shapes.
                let (a, v) = if ev.alt { (a - v, v * 2.0) } else { (a, v) };
                n.width = v.hypot();
                n.transform = pw.inverse() * Affine::translate(a.to_vec2()) * Affine::rotate(v.atan2());
            } else {
                let mut d = b - a;
                if ev.shift {
                    let m = d.x.abs().max(d.y.abs());
                    d = Vec2::new(m * d.x.signum(), m * d.y.signum());
                }
                let (x0, y0, x1, y1) = if ev.alt { (a.x - d.x, a.y - d.y, a.x + d.x, a.y + d.y) } else { (a.x, a.y, a.x + d.x, a.y + d.y) };
                let r = Rect::new(x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1));
                n.width = r.width();
                n.height = r.height();
                n.transform = pw.inverse() * Affine::translate((r.x0, r.y0));
            }
            doc.insert(n, parent, None)?;
            if board {
                crate::snap::settle_on_pixels(doc, nid)?;
            }
            if let Some(d) = &defaults {
                // Best effort: a default the shape can't take leaves it as drawn.
                if let Err(e) = crate::cmd::edit::apply_copied_props("edit.setDefaultProperties", doc, nid, d) {
                    log::warn!("default properties not applied to a new shape: {e}");
                }
            }
            *sel = vec![nid];
            created = Some(nid);
            let _ = page;
            Ok(())
        })?;
        self.tool.overlay.guides = guides;
        self.tool.gesture = Gesture::Draw { start, id: created, parent, targets: targets.clone() };
        Ok(())
    }

    /// A mind map node's drag shows the node where it is let go, which may be past the last move:
    /// whether it leaves its map is read from there.
    fn mind_drag_to_release(&mut self, ev: &PointerEvent) -> Result<()> {
        if let Gesture::Move { ids, moved: true, duplicate: false, .. } = &self.tool.gesture
            && self.mind_dragged(ids).is_some()
        {
            self.drag(ev)?;
        }
        Ok(())
    }

    pub(super) fn up(&mut self, ev: &PointerEvent) -> Result<()> {
        // Alt or Space went down or up since the last move: the drop is a copy or a move, into the
        // frame under the pointer or not, as the release has it.
        if matches!(&self.tool.gesture, Gesture::Move { moved: true, duplicate, keep_parent, .. } if *duplicate != ev.alt || *keep_parent != ev.space)
        {
            self.drag(ev)?;
        } else {
            self.mind_drag_to_release(ev)?;
        }
        // A mind map node's drag lands on its own; nothing is left to release then.
        let g = std::mem::take(&mut self.tool.gesture);
        let g = self.mind_release(g, ev.p())?;
        self.table_release(ev);
        self.tool.overlay.marquee = None;
        self.tool.overlay.guides.clear();
        self.tool.overlay.scale = None;
        self.tool.overlay.arc = None;
        self.tool.overlay.shape = None;
        self.tool.overlay.measure_box = None;
        self.tool.overlay.insert_line = None;
        self.tool.overlay.drop_cell = None;
        self.tool.overlay.stamp_target = None;
        let drop_target = self.tool.overlay.drop_target.take();
        match g {
            Gesture::Move { ids, moved, duplicate, start, deselect, keep, keep_parent, .. } => {
                if moved {
                    // A free move lands in the frame under the pointer (or the page) where it was
                    // dropped; layers in an auto layout frame already sit in their slot. With Space
                    // held at the release, every layer keeps its parent.
                    let page = self.page()?;
                    let sel = self.selection();
                    let sources = if duplicate { ids.clone() } else { Vec::new() };
                    let moving = if duplicate { sel } else { ids };
                    let doc = self.doc()?.clone();
                    let in_al =
                        moving.iter().any(|m| doc.node(*m).and_then(|n| n.parent).and_then(|p| doc.node(p)).is_some_and(|p| p.layout.is_some()));
                    let target = drop_target.unwrap_or(page);
                    let current = moving.first().and_then(|m| doc.node(*m)).and_then(|n| n.parent);
                    if !in_al && !keep_parent && current != Some(target) {
                        let ds = self.ds_mut()?;
                        let before = ds.doc.clone();
                        let d = ds.doc_mut();
                        for m in &moving {
                            // Group, boolean group and instance layers stay put: they only move.
                            let from = d.node(*m).and_then(|n| n.parent);
                            if from.is_some_and(|f| crate::drop::keeps_layers(d, f)) || crate::components::structure_locked(d, target) {
                                continue;
                            }
                            // A layer can't go into itself; it stays where it is.
                            let _ = d.reparent(*m, target, None);
                            // Frames, sections and components land on whole pixels of the frame
                            // they are dropped into too.
                            if d.node(*m).is_some_and(crate::snap::always_on_pixels) {
                                crate::snap::settle_on_pixels(d, *m)?;
                            }
                        }
                        crate::normalize(ds.doc_mut(), &before);
                    }
                    // Reordering or dragging layers out of an instance (outside its slots), or
                    // moving layers inside one, are edits only its main can make: the gesture is
                    // undone.
                    if self.refused(&moving, true) {
                        self.cancel_interaction()?;
                    } else {
                        self.commit_interaction()?;
                        // Duplicate repeats a free Alt-drag's step (an auto layout places its own).
                        if duplicate && !in_al && moving.len() == sources.len() {
                            self.ds_mut()?.last_duplicate = Some(crate::cmd::edit::Duplicated { sources, copies: moving });
                        }
                    }
                } else {
                    self.cancel_interaction()?;
                    if let Some(d) = deselect {
                        let sel = self.selection().into_iter().filter(|x| *x != d).collect();
                        self.set_selection(sel);
                    } else if let Some(k) = keep {
                        // A click (not a drag) on one layer of a multi-selection, or on a layer
                        // inside a selected one, selects just it.
                        let doc = self.doc()?.clone();
                        let sel = self.selection();
                        if sel.as_slice() != [k] && (sel.contains(&k) || sel.iter().any(|s| doc.is_ancestor(*s, k))) {
                            self.set_selection(vec![k]);
                        }
                    }
                    if deselect.is_none() && !(ev.shift || ev.cmd || duplicate) {
                        self.widget_click(start, ev.tol() * 2.0)?;
                    }
                }
            }
            Gesture::Resize { .. } | Gesture::Rotate { .. } | Gesture::Arc { .. } | Gesture::Shape { .. } => {
                // Layers inside an instance keep their main's size and rotation.
                if self.refused(&self.selection(), false) {
                    self.cancel_interaction()?;
                } else {
                    self.commit_interaction()?;
                }
            }
            Gesture::Draw { start, id, parent, .. } => {
                let tiny = (ev.p() - start).hypot() * ev.zoom < 3.0;
                if tiny || id.is_none() {
                    // Click without drag: Figma makes a 100×100 shape (frames 100×100 too).
                    self.cancel_interaction()?;
                    self.begin_interaction(self.tool.tool.label())?;
                    let (w, h) = self.tool.tool.click_size();
                    let target = start + Vec2::new(w, h);
                    let mut fake = ev.clone();
                    fake.x = target.x;
                    fake.y = target.y;
                    fake.shift = false;
                    fake.alt = false;
                    self.tool.gesture = Gesture::None;
                    let targets = Targets::default();
                    self.draw_shape(&fake, start, None, parent, &targets, true)?;
                    self.tool.gesture = Gesture::None;
                }
                if matches!(self.tool.tool, ToolId::Frame | ToolId::Section)
                    && let Some(drawn) = self.selection().first().copied()
                {
                    let ds = self.ds_mut()?;
                    let before = ds.doc.clone();
                    take_enclosed(ds.doc_mut(), drawn)?;
                    crate::normalize(ds.doc_mut(), &before);
                }
                self.commit_interaction()?;
                // A placement by the pointer takes the placement crosshair with it, as Enter does.
                self.tool.place_at = None;
                if !self.prefs.keep_tool {
                    self.set_tool(ToolId::Move);
                }
            }
            Gesture::Pan { .. } => {
                self.tool.overlay.cursor = Cursor::Grab;
                if let Some(t) = self.tool.temp_from.take() {
                    self.tool.tool = t;
                }
            }
            Gesture::Pencil { points, pressure } => self.pencil_up(ev, points, pressure)?,
            Gesture::Connect { from, start } => self.connect_up(ev, from, start)?,
            Gesture::Tape { start, preview, doc } => self.tape_up(ev, start, preview, doc)?,
            Gesture::Erase { .. } => self.erase_up()?,
            Gesture::InkLasso { points } => self.ink_lasso_up(ev, points)?,
            Gesture::Reattach { id, from, start } => self.reattach_up(ev, id, from, start)?,
            Gesture::Reshape { id, portion, start } => self.reshape_up(ev, id, portion, start)?,
            Gesture::TableBorder(b, start) => self.table_border_up(ev, b, start)?,
            Gesture::TextSelect { .. } | Gesture::TextBox { .. } | Gesture::Marquee { .. } | Gesture::None => {}
            Gesture::PenDrag { .. } | Gesture::ShapeBuild { .. } | Gesture::Origin => {}
            Gesture::Vector(_) => self.commit_interaction()?,
            Gesture::CommentArea { start } => self.comment_area_up(ev, start),
        }
        if let Ok(ds) = self.ds_mut() {
            ds.revision += 1;
        }
        Ok(())
    }

    /// A Pencil, Marker or Highlighter stroke let go: made as drawn, or as the clean shape a
    /// marker or highlighter stroke held still became (#2641).
    fn pencil_up(&mut self, ev: &PointerEvent, mut points: Vec<Point>, mut pressure: Vec<Option<f32>>) -> Result<()> {
        self.tool.overlay.pen.clear();
        self.tool.overlay.pen_breaks.clear();
        self.tool.overlay.pen_color = None;
        self.tool.highlighter_preview = None;
        let held = std::mem::take(&mut self.tool.ink_hold).shape.filter(|_| matches!(self.tool.tool, ToolId::Marker | ToolId::Highlighter));
        if let Some(shape) = held {
            return self.ink_finish(&shape.to_svg());
        }
        // The stroke ends where the button came up, even without a move to get there.
        pencil_add(&mut points, &mut pressure, ev);
        self.pencil_finish(&points, &pressure, ev.zoom)
    }
}

/// The far corner of a shape drawn from `a` to `b` (both snapped), where the pointer moved by
/// `dragged` from where it was pressed. A pixel grid cell (`grid`) larger than a pixel can put both
/// corners on the same grid line: that side then takes one cell, in the direction dragged (right
/// or down when the pointer didn't move that way, as in a straight horizontal or vertical drag), so
/// the shape never ends up zero in width or height. A line (`line`) only needs a length, so it gets
/// a cell along the way it was dragged further only when both its ends meet after the pointer
/// moved.
pub(crate) fn keep_size(a: Point, b: Point, dragged: Vec2, grid: Option<f64>, line: bool) -> Point {
    let Some(k) = grid.filter(|k| k.is_finite() && *k > 1.0) else { return b };
    let cell = |v: f64| if v < 0.0 { -k } else { k };
    let met = |b: f64, a: f64| (b - a).abs() < 1e-9;
    if line {
        if (b - a).hypot() > 1e-9 || dragged.hypot() <= 1e-9 {
            return b;
        }
        return if dragged.x.abs() >= dragged.y.abs() { Point::new(a.x + cell(dragged.x), b.y) } else { Point::new(b.x, a.y + cell(dragged.y)) };
    }
    Point::new(if met(b.x, a.x) { a.x + cell(dragged.x) } else { b.x }, if met(b.y, a.y) { a.y + cell(dragged.y) } else { b.y })
}
