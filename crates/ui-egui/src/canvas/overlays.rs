use std::sync::Arc;

use super::builder::{builder_overlay, hatched, region_hatch};
use super::grid_clip::{ClipArea, area, band_mesh};
use super::outline::{TextOnScreen, draw_outline, node_quad, outline_colour, outline_shapes, quad, slot_badges, stroke, swap_highlight};
use super::rulers::{boards, fmt, rulers};
use super::{
    Align2, COMPONENT, Color32, CornerRadius, Document, FigApp, NodeId, NodeKind, Point, Pos2, Rect, Shape, Stroke, StrokeKind, Tokens, ToolId,
    doc_c32, pos2, selection_box, selection_frame, semibold, tr, vec2,
};
use figcraft_doc::{HConstraint, Sizing, VConstraint};

/// Everything drawn over the rendered page; returns the frame labels drawn (frame, corners on the
/// page) for the engine to hit-test.
pub(super) fn overlays(app: &FigApp, painter: &egui::Painter, t: &Tokens) -> Vec<(NodeId, [Point; 4])> {
    let mut labels = Vec::new();
    let Ok(ds) = app.session.ds() else { return labels };
    let doc = app.canvas.simplify.as_ref().map_or_else(|| ds.doc.clone(), |preview| preview.shown.clone());
    let page = ds.page;
    let sel = ds.selection.clone();
    let zoom = ds.view.zoom;
    let view = ds.view.clone();
    // Pixel grid at high zoom.
    if view.pixel_grid_shown() {
        pixel_grid(app, painter);
    }
    // Frame labels for top-level frames (also those in sections), layout grids for them and the
    // frames nested inside; the focus view shows only its frame.
    let focus = ds.focused();
    let shown = boards(&doc, page).into_iter().filter(|c| focus.is_none_or(|f| f == *c)).collect::<Vec<_>>();
    if view.layout_grids {
        all_layout_grids(app, painter, &doc, &grid_layers(painter.ctx(), ds, &doc, &shown), zoom);
    }
    for c in &shown {
        let Some(n) = doc.node(*c) else { continue };
        let Some(b) = doc.world_bounds(*c) else { continue };
        // Off-screen frames draw no label (labels sit just outside the frame).
        let on_screen = Rect::from_two_pos(app.to_screen(b.x0, b.y0), app.to_screen(b.x1, b.y1)).expand(20.0);
        if !on_screen.intersects(app.canvas.rect) {
            continue;
        }
        // The focus view's bar names its frame.
        // Board objects (stickies, shapes with text, stamps) are frames without a name label.
        let labelled = focus.is_none() && (n.kind.is_frame_like() || matches!(n.kind, NodeKind::Section { .. })) && !n.is_board_atom();
        if labelled && let Some(q) = crate::frame_labels::draw(app, painter, t, &doc, *c, sel.contains(c), ds.hover == Some(*c)) {
            labels.push((*c, q.map(|p| app.to_page(p))));
        }
    }
    // Prototype connections.
    crate::proto_canvas::draw(app, painter);
    // Hover outline (measuring outlines the measured box in red instead).
    if let Some(h) = ds.hover
        && !sel.contains(&h)
        && matches!(app.session.tool.tool, ToolId::Move | ToolId::Scale)
        && app.session.prefs.highlight_on_hover
        && app.session.tool.overlay.measure_box.is_none()
    {
        draw_outline(app, painter, &doc, h, stroke(outline_colour(&doc, h, accent(painter)), 1.5));
    }
    pick_outline(app, painter, &doc);
    match_outlines(app, painter, &doc, page, &sel);
    // Inside a boolean group (an operand selected or in vector edit mode): every operand's outline,
    // so the shapes making the live result stay visible while one of them changes.
    let editing = ds.vector_edit.as_ref().map(|ve| ve.id);
    let unmoved = crate::selection_cache::unmoved(ds, &doc);
    let key: Vec<u64> = editing.map(|e| e.0).into_iter().collect();
    let operands = crate::selection_cache::cached(painter.ctx(), "operands", &unmoved, &sel, &key, || {
        figcraft_engine::booleans::outlined_operands(&unmoved, &sel, editing)
    });
    for id in operands.iter().filter(|o| !sel.contains(o)) {
        draw_outline(app, painter, &doc, *id, stroke(outline_colour(&doc, *id, accent(painter)).gamma_multiply(0.6), 1.0));
    }
    // Mask outlines (a mask doesn't draw itself), frame outlines and slices, as the View menu shows.
    if view.mask_outlines || view.frame_outlines || view.show_slices {
        view_outlines(app, painter, t, ds, &doc);
    }
    // Drop target / insertion indicator.
    let ov = &app.session.tool.overlay;
    if let Some(d) = ov.drop_target
        && let Some(q) = node_quad(app, &doc, d)
    {
        quad(painter, q, stroke(if figcraft_engine::components::is_slot(&doc, d) { COMPONENT } else { accent(painter) }, 1.0));
    }
    // Boards: the object a stamp would stick to, outlined as a hovered layer is.
    if let Some(s) = ov.stamp_target {
        draw_outline(app, painter, &doc, s, stroke(outline_colour(&doc, s, accent(painter)), 1.5));
    }
    slot_badges(app, painter, &doc, &sel, ov.drop_target);
    attach_points(app, painter, &ov.attach);
    if let Some(t) = ov.swap_target {
        swap_highlight(app, painter, &doc, t);
    }
    if let Some([x0, y0, x1, y1]) = ov.insert_line {
        painter.line_segment([app.to_screen(x0, y0), app.to_screen(x1, y1)], stroke(accent(painter), 2.0));
    }
    if let Some([x0, y0, x1, y1]) = ov.drop_cell {
        let r = Rect::from_two_pos(app.to_screen(x0, y0), app.to_screen(x1, y1));
        painter.rect_filled(r, CornerRadius::same(2), accent(painter).gamma_multiply(0.12));
        let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
        painter.add(Shape::dashed_line(&pts, stroke(accent(painter), 1.5), 4.0, 3.0));
    }
    // Vector edit mode, with the transform box around several selected points.
    // The selection's size label, which measurement labels keep clear of.
    let mut size_label = None;
    if let Some(ve) = ds.vector_edit.clone()
        && !app.simplify_freezes_points()
        && let Some(o) = figcraft_engine::vectoredit::overlay(&doc, &ve)
    {
        // The Variable width tool shows width points in place of the path's points.
        let width_tool = ve.tool == figcraft_engine::vectoredit::VTool::Width;
        // Other layers edited at once go under the active one; the hover shows on its own layer.
        let ov = &app.session.tool.overlay;
        let hover_on = |id| ov.vector_hover.filter(|_| ov.vector_hover_on.unwrap_or(ve.id) == id);
        for part in &ve.others {
            if let Some(po) = figcraft_engine::vectoredit::overlay(&doc, &ve.view(part)) {
                vector_overlay(app, painter, &po, !width_tool, hover_on(part.id), false, None);
            }
        }
        vector_overlay(app, painter, &o, !width_tool, hover_on(ve.id), true, ov.vector_add);
        if width_tool {
            width_overlay(app, painter, &doc, &ve, zoom);
        } else if let Some(c) = app.session.vector_edit_box() {
            // The box around several selected points draws no corner handles: they would read as
            // points. Its corners and edges still scale the points when dragged.
            let label = format!("{} × {}", fmt((c[1] - c[0]).hypot()), fmt((c[3] - c[0]).hypot()));
            size_label = transform_box(app, painter, c.map(|p| app.to_screen(p.x, p.y)), accent(painter), true, 0, Some(label));
        }
    }
    // Selection.
    let editing = ds.text_edit.clone();
    // While a field is scrubbed or the colour picker is used on the selection, hide its frame and
    // handles so the value being changed shows on the layer itself (a text's coloured selection
    // would hide it too).
    if !sel.is_empty() && editing.is_none() && ds.vector_edit.is_none() && !app.hides_selection(painter.ctx()) {
        size_label = selection_overlay(app, painter, ds, &doc, &sel, zoom);
    }
    if app.session.tool.tool == ToolId::ShapeBuilder
        && let Some(arr) = figcraft_engine::shapebuilder::current(&app.session)
    {
        builder_overlay(app, painter, t, &arr);
    }
    // Text editing: caret and selection, or the IME composition underlined at the caret.
    if let Some(te) = editing {
        text_edit_overlay(app, painter, t, &doc, &te, zoom);
    }
    // Smart guides and measurements (their labels kept clear of the size label).
    crate::measure_overlay::draw(app, painter, t, size_label);
    // Marquee.
    if let Some([x0, y0, x1, y1]) = ov.marquee.or(app.ui.key_box) {
        let r = Rect::from_two_pos(app.to_screen(x0, y0), app.to_screen(x1, y1));
        painter.rect_filled(r, CornerRadius::ZERO, accent(painter).gamma_multiply(0.1));
        painter.rect_stroke(r, CornerRadius::ZERO, stroke(accent(painter), 1.0), StrokeKind::Inside);
    }
    // Pen path.
    pen_overlay(app, painter, zoom);
    crosshair_overlay(app, painter);
    // Eraser brush (vector edit mode).
    if let Some([x, y, r]) = ov.brush {
        let c = app.to_screen(x, y);
        let rs = (r * app.session.ds().map(|d| d.view.zoom).unwrap_or(1.0)) as f32;
        painter.circle_stroke(c, rs, stroke(Color32::WHITE, 3.0));
        painter.circle_stroke(c, rs, stroke(accent(painter), 1.5));
    }
    // Lasso (vector edit mode).
    if ov.lasso.len() > 1 {
        let mut pts: Vec<Pos2> = ov.lasso.iter().map(|[x, y]| app.to_screen(*x, *y)).collect();
        if let Some(first) = pts.first().copied() {
            pts.push(first);
        }
        painter.add(Shape::dashed_line(&pts, stroke(accent(painter), 1.0), 4.0, 3.0));
    }
    // Guides (under the rulers).
    crate::guides::draw(app, painter);
    // Rulers.
    if view.rulers_shown() {
        rulers(app, painter, t, &doc, &sel);
    }
    labels
}

/// The pixel grid's lines: one screen pixel wide, a light grey at a fifth of its strength, so
/// they darken white and lighten a dark canvas or fill alike. Measured in Figma (2026-11-24):
/// 242 on white and 78 on a grey of 50, which this grey gives.
pub(crate) const PIXEL_GRID: Color32 = Color32::from_rgba_unmultiplied_const(190, 190, 190, 51);

/// Pixel grid at high zoom.
fn pixel_grid(app: &FigApp, painter: &egui::Painter) {
    let r = app.canvas.rect;
    let p0 = app.to_page(r.min);
    let p1 = app.to_page(r.max);
    let line = stroke(PIXEL_GRID, 1.0 / painter.pixels_per_point());
    let mut x = p0.x.floor();
    while x <= p1.x {
        let s = painter.round_to_pixel_center(app.to_screen(x, 0.0).x);
        painter.line_segment([pos2(s, r.min.y), pos2(s, r.max.y)], line);
        x += 1.0;
    }
    let mut y = p0.y.floor();
    while y <= p1.y {
        let s = painter.round_to_pixel_center(app.to_screen(0.0, y).y);
        painter.line_segment([pos2(r.min.x, s), pos2(r.max.x, s)], line);
        y += 1.0;
    }
}

/// The layers whose layout grids draw: those of `boards` with grids and every visible layer with
/// grids inside them, nested at any depth, parents before their children so a child's grid draws
/// over its parent's. A section's children are boards of their own, so a section isn't entered;
/// a hidden layer hides its whole branch.
pub(crate) fn grid_frames(doc: &Document, boards: &[NodeId]) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack: Vec<(NodeId, usize)> = boards.iter().rev().map(|b| (*b, 0)).collect();
    while let Some((id, depth)) = stack.pop() {
        let Some(n) = doc.node(id) else { continue };
        if !n.visible {
            continue;
        }
        if !n.grids.is_empty() {
            out.push(id);
        }
        if !matches!(n.kind, NodeKind::Section { .. }) && depth < 256 {
            stack.extend(n.children.iter().rev().map(|c| (*c, depth + 1)));
        }
    }
    out
}

/// [`grid_frames`], kept while the document shown and `boards` stay the same: finding them walks
/// every layer of the page, which a view that only moves or zooms must not do on each frame.
pub(super) fn grid_layers(ctx: &egui::Context, ds: &figcraft_engine::DocState, doc: &Arc<Document>, boards: &[NodeId]) -> Arc<[NodeId]> {
    let from = crate::selection_cache::same_layers(ds, doc, |a, b| a.grids.is_empty() == b.grids.is_empty());
    crate::selection_cache::cached(ctx, "layout grids", &from, boards, &[], || grid_frames(&from, boards).into())
}

/// The layout grids of the visible frames `frames` ([`grid_layers`]), nested ones too (#3259),
/// each cut to the outlines of the frames that clip it (rounded corners and all); off-screen
/// frames, frames turned off 0° and frames clipped away entirely draw none.
fn all_layout_grids(app: &FigApp, painter: &egui::Painter, doc: &Document, frames: &[NodeId], zoom: f64) {
    // Outlines are followed to within a quarter of a screen point.
    let tolerance = if zoom.is_finite() && zoom > 0.0 { (0.25 / zoom).max(1e-6) } else { 0.25 };
    for &c in frames {
        let Some(n) = doc.node(c) else { continue };
        let Some(b) = doc.world_bounds(c) else { continue };
        let on_screen = Rect::from_two_pos(app.to_screen(b.x0, b.y0), app.to_screen(b.x1, b.y1));
        if !on_screen.intersects(app.canvas.rect) || !figcraft_layout::grids_shown(doc, c) {
            continue;
        }
        if let Some(areas) = clip_areas(doc, c, tolerance) {
            layout_grids(app, painter, doc, c, n, &areas);
        }
    }
}

/// The outlines of the frames above layer `c` that clip its content and cut into what its grids
/// cover (one that holds it whole changes nothing and is left out); `None` when one leaves it
/// nothing. What the grids cover is the frame's box and every visible band, since fixed-size
/// columns and rows can reach past the frame.
fn clip_areas(doc: &Document, c: NodeId, tolerance: f64) -> Option<Vec<ClipArea>> {
    let n = doc.node(c)?;
    let w = doc.world_transform(c);
    let covered = n
        .grids
        .iter()
        .filter(|g| g.visible)
        .flat_map(|g| figcraft_layout::grid_lines(g, n.width, n.height))
        .fold(figcraft_geom::Rect::new(0.0, 0.0, n.width, n.height), |b, r| b.union(r.abs()));
    let quad: Vec<Point> = [(covered.x0, covered.y0), (covered.x1, covered.y0), (covered.x1, covered.y1), (covered.x0, covered.y1)]
        .iter()
        .map(|(x, y)| w * Point::new(*x, *y))
        .collect();
    let whole = area(&quad);
    let mut out = Vec::new();
    for a in doc.ancestors(c).into_iter().filter_map(|a| doc.node(a)).filter(|a| a.clip && a.kind.is_frame_like()) {
        let Some(mut p) = figcraft_doc::geometry::shape_path(a) else { continue };
        p.apply_affine(doc.world_transform(a.id));
        let outline = ClipArea::of(&p, tolerance);
        let kept: f64 = outline.polygon(&quad).iter().map(|q| area(q)).sum();
        if whole > 0.0 && kept <= 0.0 {
            return None;
        }
        if kept < whole * (1.0 - 1e-9) {
            out.push(outline);
        }
    }
    Some(out)
}

/// The layout grids of frame `c` (`n`), cut to every area in `clip`.
fn layout_grids(app: &FigApp, painter: &egui::Painter, doc: &Document, c: NodeId, n: &figcraft_doc::Node, clip: &[ClipArea]) {
    let w = doc.world_transform(c);
    let on_screen = |p: Point| app.to_screen(p.x, p.y);
    // A line in the frame's coordinates, cut to every clip area.
    let draw_line = |a: Point, b: Point, col: Color32| {
        let mut parts = vec![(w * a, w * b)];
        for area in clip {
            parts = parts.into_iter().flat_map(|(a, b)| area.segment(a, b)).collect();
        }
        for (a, b) in parts {
            painter.line_segment([on_screen(a), on_screen(b)], stroke(col, 1.0));
        }
    };
    let band_corners = |r: figcraft_geom::Rect| [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)].map(|(x, y)| Point::new(x, y));
    for g in n.grids.iter().filter(|g| g.visible) {
        let col = doc_c32(painter.ctx(), g.color);
        let outlined = figcraft_layout::grid_outlined(g);
        for r in figcraft_layout::grid_lines(g, n.width, n.height) {
            if g.kind == figcraft_doc::GridKind::Grid {
                draw_line(Point::new(r.x0, r.y0), Point::new(r.x1, r.y1), col);
            } else if clip.is_empty() {
                let band = Rect::from_two_pos(on_screen(w * Point::new(r.x0, r.y0)), on_screen(w * Point::new(r.x1, r.y1)));
                if outlined {
                    // Opaque columns and rows: their edges only, so the artwork stays visible.
                    painter.rect_stroke(band, CornerRadius::ZERO, stroke(col, 1.0), egui::StrokeKind::Inside);
                } else {
                    painter.rect_filled(band, CornerRadius::ZERO, col);
                }
            } else if outlined {
                let c = band_corners(r);
                for i in 0..4 {
                    draw_line(c[i], c[(i + 1) % 4], col);
                }
            } else {
                let mut parts = vec![band_corners(r).iter().map(|p| w * *p).collect::<Vec<_>>()];
                for area in clip {
                    parts = parts.iter().flat_map(|p| area.polygon(p)).collect();
                }
                // One mesh for the band, smoothed along its outside only (no seams between pieces).
                let pieces: Vec<Vec<Pos2>> = parts.into_iter().map(|p| p.into_iter().map(on_screen).collect()).collect();
                if !pieces.is_empty() {
                    painter.add(Shape::mesh(band_mesh(&pieces, col, 1.0 / painter.pixels_per_point())));
                }
            }
        }
    }
}

/// The solid colour of the fill the next typed character gets (the character before the caret,
/// the first one's at 0, the base style for an empty text): the style's own fills when it has
/// them, else the layer's. `None` when the topmost visible paint isn't a solid (gradient, image,
/// no visible fill), so the caller uses [`caret_fallback`]. Opaque on purpose: Figma's caret
/// is one colour, and the fill's and paint's opacity weren't measured, so it must stay visible.
fn caret_fill(n: &figcraft_doc::Node, caret: usize) -> Option<figcraft_color::Color> {
    let t = n.kind.text()?;
    let style = t.style_at(caret.saturating_sub(1));
    let paints = style.fills.as_ref().unwrap_or(&n.fills);
    paints.iter().rev().find(|p| p.visible).and_then(|p| match &p.kind {
        figcraft_color::PaintKind::Solid { color } => Some(color.with_alpha(1.0)),
        _ => None,
    })
}

/// [`caret_fill`] as a screen colour.
fn caret_color(ctx: &egui::Context, n: &figcraft_doc::Node, caret: usize) -> Option<Color32> {
    caret_fill(n, caret).map(|c| doc_c32(ctx, c))
}

/// The caret of a text without a solid fill (a gradient, an image, no visible fill): black on a
/// light surface, white on a dark one. The surface is the nearest layer around the text whose
/// topmost visible fill is a solid at least half opaque as drawn (its colour's alpha times its paint's
/// opacity times its own and its containers' layer opacity), else the page; a layer whose top fill is a gradient or an
/// image is passed over. Not the interface's text colour, which is white in the dark theme and
/// vanishes on the default light page (#2190).
fn caret_fallback(doc: &Document, id: NodeId) -> Color32 {
    let chain = doc.ancestors(id);
    // Each layer's opacity as drawn: its own times every container's above it.
    let drawn: Vec<f32> = {
        let mut acc = 1.0f32;
        let mut out: Vec<f32> = chain
            .iter()
            .rev()
            .map(|a| {
                acc *= doc.node(*a).map_or(1.0, |n| if n.opacity.is_finite() { n.opacity.clamp(0.0, 1.0) } else { 1.0 });
                acc
            })
            .collect();
        out.reverse();
        out
    };
    let under = chain.iter().zip(drawn).find_map(|(a, alpha)| {
        let n = doc.node(*a)?;
        match &n.kind {
            NodeKind::Page { background, .. } => Some(*background),
            _ => n.fills.iter().rev().find(|p| p.visible).and_then(|p| match &p.kind {
                figcraft_color::PaintKind::Solid { color } if color.a * p.opacity * alpha >= 0.5 => Some(*color),
                _ => None,
            }),
        }
    });
    if under.is_some_and(|c| c.is_dark()) { Color32::WHITE } else { Color32::BLACK }
}

fn text_edit_overlay(app: &FigApp, painter: &egui::Painter, t: &Tokens, doc: &Document, te: &figcraft_engine::TextEdit, zoom: f64) {
    let preedit = app.preedit_view();
    let edoc: &Document = preedit.map(|p| &*p.doc).unwrap_or(doc);
    let Some(text) = TextOnScreen::of(edoc, te.id) else { return };
    // While a field is scrubbed or the colour picker is used on this text, its frame and coloured
    // selection hide too: the selection colour tinted the very characters being changed. The caret
    // stays.
    let picking = app.hides_selection(painter.ctx());
    let layout = &text.layout;
    if !picking && let Some(q) = node_quad(app, edoc, te.id) {
        quad(painter, q, stroke(accent(painter), 1.0));
    }
    let (a, b) = (te.caret.min(te.anchor), te.caret.max(te.anchor));
    if a != b && preedit.is_none() && !picking {
        for q in text.selection(app, a, b) {
            painter.add(Shape::convex_polygon(q.to_vec(), accent(painter).gamma_multiply(0.3), Stroke::NONE));
        }
    }
    if let Some(p) = preedit {
        for r in layout.selection_rects(p.range.0, p.range.1) {
            // Underline just below the baseline, across the composed chars only.
            let Some(line) = layout.lines.iter().find(|l| (l.top - r.y0).abs() < 1e-6) else { continue };
            let x1 = layout
                .glyphs
                .get(line.glyph_start..line.glyph_end)
                .unwrap_or(&[])
                .iter()
                .filter(|g| g.char_end > g.char_start && g.char_start >= p.range.0 && g.char_end <= p.range.1)
                .map(|g| g.x + g.advance)
                .fold(r.x0, f64::max);
            let y = line.baseline + (line.top + line.height - line.baseline) * 0.35;
            painter.line_segment([text.at(app, r.x0, y), text.at(app, x1, y)], stroke(t.text, 1.0));
        }
    }
    let caret = preedit.map(|p| p.cursor).unwrap_or(te.caret);
    let blink = (painter.ctx().input(|i| i.time) * 2.0) as i64 % 2 == 0;
    if blink || a != b {
        let col = edoc.node(te.id).and_then(|n| caret_color(painter.ctx(), n, caret)).unwrap_or_else(|| caret_fallback(edoc, te.id));
        painter.line_segment(text.caret(app, caret, zoom), stroke(col, 1.0));
    }
    painter.ctx().request_repaint_after(std::time::Duration::from_millis(500));
}

/// What the selection's overlay draws that only the document, the selection, the view and the
/// overlay colour decide: kept for the frames that show the same ([`crate::selection_cache`]).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SelectionGeometry {
    /// The outline colour: the component colour when any selected layer is in one.
    pub(super) col: Color32,
    /// Every selected layer's outline on screen.
    pub(super) outlines: Arc<Vec<Shape>>,
    /// The transform box (page space) and its width and height.
    bbox: Option<[Point; 4]>,
    size: Option<(f64, f64)>,
    /// A selected layer is locked (no handles).
    locked: bool,
}

pub(super) fn selection_geometry(app: &FigApp, painter: &egui::Painter, doc: &Arc<Document>, sel: &[NodeId]) -> SelectionGeometry {
    let green = accent(painter);
    let mapping = [app.to_screen(0.0, 0.0), app.to_screen(1.0, 1.0)].map(crate::selection_cache::bits);
    let extra = [mapping[0][0], mapping[0][1], mapping[1][0], mapping[1][1], u64::from(u32::from_le_bytes(green.to_array()))];
    crate::selection_cache::cached(painter.ctx(), "selection overlay", doc, sel, &extra, || {
        let col = if sel.iter().any(|i| outline_colour(doc, *i, green) == COMPONENT) { COMPONENT } else { green };
        let outlines = sel.iter().flat_map(|id| outline_shapes(app, doc, *id, stroke(col, 1.0))).collect();
        SelectionGeometry {
            col,
            outlines: Arc::new(outlines),
            bbox: selection_box(doc, sel),
            size: selection_frame(doc, sel).map(|(_, w, h)| (w, h)),
            locked: sel.iter().any(|i| figcraft_engine::tools::locked_in(doc, *i)),
        }
    })
}

/// [`selection_geometry`] as the canvas shows it now, and how far to shift it (on screen, on the
/// page): while a gesture has only moved the selection, the geometry where it started (kept for
/// the whole gesture) shifted by the move ([`crate::selection_cache::moved`]).
fn shown_geometry(
    app: &FigApp,
    painter: &egui::Painter,
    ds: &figcraft_engine::DocState,
    doc: &Arc<Document>,
    sel: &[NodeId],
) -> (SelectionGeometry, egui::Vec2, figcraft_geom::Vec2) {
    match crate::selection_cache::moved(ds) {
        Some((base, (dx, dy))) => {
            let on_screen = app.to_screen(dx, dy) - app.to_screen(0.0, 0.0);
            (selection_geometry(app, painter, &base, sel), on_screen, figcraft_geom::Vec2::new(dx, dy))
        }
        None => (selection_geometry(app, painter, doc, sel), egui::Vec2::ZERO, figcraft_geom::Vec2::ZERO),
    }
}

/// "W × H" under the selection; one selected auto layout frame or child of one that hugs or fills
/// on an axis names that mode there instead of the number ("Fill × 48"). Text outside auto layout
/// keeps its numbers.
fn dimensions_label(doc: &Document, sel: &[NodeId], w: f64, h: f64) -> String {
    // A child in its parent's flow hugs or fills; an auto layout frame hugs its contents wherever it is. An absolute
    // child, or a layer moved out of the flow with its Fill kept, has no Fill there.
    let sizing = match sel {
        [id] => doc.node(*id).and_then(|n| {
            let in_flow = !n.child_layout.absolute && n.parent.and_then(|p| doc.node(p)).is_some_and(|p| p.layout.is_some());
            let shown = |s: Sizing| if s == Sizing::Fill && !in_flow { Sizing::Fixed } else { s };
            (in_flow || n.layout.is_some()).then(|| (shown(n.child_layout.sizing_h), shown(n.child_layout.sizing_v)))
        }),
        _ => None,
    };
    let axis = |v: f64, s: Option<Sizing>| match s {
        Some(s @ (Sizing::Hug | Sizing::Fill)) => crate::panels::layout_panel::sizing_name(s).to_owned(),
        _ => fmt(v),
    };
    format!("{} × {}", axis(w, sizing.map(|s| s.0)), axis(h, sizing.map(|s| s.1)))
}

/// The selection's outlines, transform box and handles; returns the size label's box.
fn selection_overlay(
    app: &FigApp,
    painter: &egui::Painter,
    ds: &figcraft_engine::DocState,
    doc: &Arc<Document>,
    sel: &[NodeId],
    zoom: f64,
) -> Option<Rect> {
    // A scale or rotation drag can advance several times before its pixels arrive. Draw the frame
    // and handles from the same snapshot as the fill.
    let active_scale = app.session.tool.overlay.scale;
    let doc = super::displayed_handle_doc(app).unwrap_or(doc);
    let mut size_label = None;
    let (geo, shift, page_shift) = shown_geometry(app, painter, ds, doc, sel);
    let col = geo.col;
    for cell in figcraft_engine::board_table::active_cells(&app.session) {
        draw_outline(app, painter, doc, cell, stroke(accent(painter), 2.0));
    }
    if shift == egui::Vec2::ZERO {
        painter.extend(geo.outlines.iter().cloned());
    } else {
        painter.extend(geo.outlines.iter().cloned().map(|mut s| {
            s.translate(shift);
            s
        }));
    }
    // Constraint guides belong to the normal selection overlay: not while the Shape Builder
    // reshapes by regions, nor while measuring to another layer (Alt), whose lines take over.
    if app.session.tool.tool != ToolId::ShapeBuilder && app.session.tool.overlay.measure_box.is_none() {
        constraint_lines(app, painter, ds, doc, sel);
    }
    // The shape builder reshapes by regions: no transform box.
    if app.session.tool.tool != ToolId::ShapeBuilder
        && let Some(b) = geo.bbox.map(|b| b.map(|p| p + page_shift))
        && let Some((w, h)) = geo.size
    {
        let is_line = sel.len() == 1 && matches!(sel.first().and_then(|i| doc.node(*i)).map(|n| &n.kind), Some(NodeKind::Line));
        // A selected connector's handles are its two ends (drag one onto another object).
        let connector = figcraft_engine::board::selected_connector_ends(doc, sel).map(|(_, ends)| ends);
        let mut label = if is_line { fmt(w) } else { dimensions_label(doc, sel, w, h) };
        let scale = if Arc::ptr_eq(doc, &ds.doc) {
            active_scale
        } else {
            app.canvas.tex_scale.filter(|hint| active_scale.is_some_and(|active| active.gesture == hint.gesture))
        };
        if let Some(hint) = scale {
            label = format!("{label} · {}x", fmt(hint.factor.abs()));
        }
        // A layer smaller than its handles on screen shows just its outline (they still answer
        // just outside it).
        let tiny = figcraft_engine::tools::box_sides_px(&b, zoom).1 < figcraft_engine::tools::SMALL_BOX_PX;
        // Measuring to another layer (Alt held) shows just the outlines: no handles or size.
        let measuring = app.session.tool.overlay.measure_box.is_some();
        // Locked layers (selected in the layers panel) can't be resized, nor anything in Dev
        // Mode: no handles either.
        // Crop mode draws its own marks on the box instead (`handles::crop_marks`).
        let cropping = app.ui.crop.is_some();
        // A code block keeps only its width, tape only its length: handles on its left and right
        // edges (a strip's ends) instead of corners.
        let width_only = figcraft_engine::board::width_only(doc, sel);
        let handles = if cropping || measuring || app.session.tool.dev_mode || connector.is_some() || geo.locked {
            0
        } else if is_line {
            2
        } else if tiny || width_only {
            0
        } else {
            4
        };
        let q = b.map(|p| app.to_screen(p.x, p.y));
        size_label = transform_box(app, painter, q, col, sel.len() > 1, handles, (!measuring && connector.is_none()).then_some(label));
        if width_only && !(cropping || measuring || app.session.tool.dev_mode || geo.locked) {
            // Edges run top, right, bottom, left from the corners tl, tr, br, bl.
            for (a, c) in [(q[1], q[2]), (q[3], q[0])] {
                edge_handle(painter, a, c, col);
            }
        }
        // Its path handles, one for each portion that can be dragged: a straight line's own bends
        // are rings, like its ends but smaller.
        let paths = if app.session.tool.dev_mode { Vec::new() } else { figcraft_engine::board::selected_connector_handles(doc, sel, zoom) };
        for (portion, at) in paths {
            let c = app.to_screen(at.x, at.y);
            if sel.first().and_then(|id| figcraft_engine::board::bend_of(doc, *id, portion)).is_some() {
                painter.circle_filled(c, 4.0, Color32::WHITE);
                painter.circle_stroke(c, 4.0, stroke(col, 1.5));
            } else {
                painter.circle_filled(c, 3.5, col);
                painter.circle_stroke(c, 3.5, stroke(Color32::WHITE, 1.0));
            }
        }
        for end in connector.into_iter().flatten().filter(|_| !app.session.tool.dev_mode) {
            let c = app.to_screen(end.x, end.y);
            painter.circle_filled(c, 5.0, Color32::WHITE);
            painter.circle_stroke(c, 5.0, stroke(col, 1.5));
        }
        // Arc and radius handles are computed from the live document. Wait for that frame too.
        if !measuring && !cropping && Arc::ptr_eq(doc, &ds.doc) {
            arc_overlay(app, painter, col);
            shape_overlay(app, painter, col);
        }
        if app.session.tool.tool == ToolId::Scale {
            // The point that stays put: the dragged pivot, else the anchor.
            let pivot = scale
                .or(active_scale)
                .map(|h| Point::new(h.pivot[0], h.pivot[1]))
                .or_else(|| figcraft_engine::tools::scale_anchor_point(doc, sel, app.session.tool.scale_anchor));
            if let Some(p) = pivot {
                let c = app.to_screen(p.x, p.y);
                painter.circle_filled(c, 4.0, Color32::WHITE);
                painter.circle_stroke(c, 4.0, stroke(col, 1.5));
                painter.circle_filled(c, 1.5, col);
            }
        }
        // The rotation origin while it shows (Alt+R): a ring with a cross through it.
        if let Some(o) = ds.origin_handle() {
            let c = app.to_screen(o.x, o.y);
            painter.circle_filled(c, 5.0, Color32::WHITE);
            painter.circle_stroke(c, 5.0, stroke(col, 1.5));
            for d in [vec2(1.0, 0.0), vec2(0.0, 1.0)] {
                painter.line_segment([c - d * 10.0, c - d * 5.0], stroke(col, 1.5));
                painter.line_segment([c + d * 5.0, c + d * 10.0], stroke(col, 1.5));
            }
            painter.circle_filled(c, 1.5, col);
        }
    }
    size_label
}

/// The connector tool's attach points on the object under the pointer; the one its end is at is a
/// larger see-through ring, so the end's cap shows inside it.
fn attach_points(app: &FigApp, painter: &egui::Painter, points: &[([f64; 2], bool)]) {
    let col = accent(painter);
    for ([x, y], on) in points {
        let c = app.to_screen(*x, *y);
        let (r, fill) = if *on { (7.0, col.gamma_multiply(0.25)) } else { (4.0, Color32::WHITE) };
        painter.circle_filled(c, r, fill);
        painter.circle_stroke(c, r, stroke(col, 1.5));
    }
}

/// The placement crosshair the arrows showed and moved: where Enter puts the next shape or frame.
fn crosshair_overlay(app: &FigApp, painter: &egui::Painter) {
    let Some(p) = app.session.crosshair().filter(|_| app.session.tool.tool.draws_shape()) else { return };
    let c = app.to_screen(p.x, p.y);
    let col = accent(painter);
    for d in [vec2(1.0, 0.0), vec2(0.0, 1.0)] {
        painter.line_segment([c - d * 12.0, c - d * 3.0], stroke(col, 1.5));
        painter.line_segment([c + d * 3.0, c + d * 12.0], stroke(col, 1.5));
    }
    painter.circle_stroke(c, 3.0, stroke(col, 1.5));
}

/// `pts` cut where each later piece starts (`breaks`, indices into it, ascending): a held marker
/// stroke turned arrow draws its head apart from its shaft (#2641).
fn pieces<'a>(pts: &'a [Pos2], breaks: &[usize]) -> impl Iterator<Item = &'a [Pos2]> {
    let mut cuts: Vec<usize> = breaks.iter().copied().filter(|b| *b > 0 && *b < pts.len()).collect();
    cuts.dedup();
    let starts = std::iter::once(0).chain(cuts.clone());
    let ends = cuts.into_iter().chain(std::iter::once(pts.len()));
    starts.zip(ends).filter(|(a, b)| a < b).map(move |(a, b)| &pts[a..b])
}

fn pen_overlay(app: &FigApp, painter: &egui::Painter, zoom: f64) {
    let ov = &app.session.tool.overlay;
    if !ov.pen.is_empty() {
        let pts: Vec<Pos2> = ov.pen.iter().map(|[x, y]| app.to_screen(*x, *y)).collect();
        let ink = match app.session.tool.tool {
            // The stroke it will make, in its colour and weight: white over a dark page or frame, as
            // the stroke will be (#1741), or the ink chosen (#2395).
            ToolId::Pencil => Some((ov.pen_color.unwrap_or(figcraft_engine::tools::PENCIL_STROKE.0), app.session.tool.pencil_ink.weight)),
            ToolId::Marker => {
                let (color, weight, opacity) = app.session.tool.board.ink_style(false);
                Some((color.with_alpha(color.a * opacity), weight))
            }
            _ => None,
        };
        if let Some((color, weight)) = ink {
            let width = (weight * zoom) as f32;
            // The pencil's line is at least a point when zoomed out.
            let width = if app.session.tool.tool == ToolId::Pencil { width.max(1.0) } else { width };
            let ink = stroke(doc_c32(painter.ctx(), color), width);
            for piece in pieces(&pts, &ov.pen_breaks) {
                painter.add(Shape::line(piece.to_vec(), ink));
            }
        } else {
            // The segments placed so far, as wide at any zoom: zoomed out, their stroke is too thin
            // to see (#4285).
            let placed = app.session.tool.pen.as_ref().map_or(&[][..], |pen| &pen.points);
            for ((a, _, out), (b, into, _)) in placed.iter().zip(placed.iter().skip(1)) {
                let points = [*a, *a + *out, *b + *into, *b].map(|p| app.to_screen(p.x, p.y));
                painter.add(egui::epaint::CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, stroke(accent(painter), 1.0)));
            }
            for [x0, y0, x1, y1] in &ov.pen_handles {
                bezier_handle(painter, app.to_screen(*x0, *y0), app.to_screen(*x1, *y1), 3.5, false);
            }
            for p in &pts {
                painter.circle_filled(*p, 3.5, Color32::WHITE);
                painter.circle_stroke(*p, 3.5, stroke(accent(painter), 1.0));
            }
            if let Some([x0, y0, x1, y1]) = ov.rubber {
                let (a, b) = (app.to_screen(x0, y0), app.to_screen(x1, y1));
                // The segment a click would make: along the last anchor's out handle, if it has one.
                match ov.rubber_handle {
                    Some([hx, hy]) => {
                        let h = app.to_screen(hx, hy);
                        painter.add(egui::epaint::CubicBezierShape::from_points_stroke(
                            [a, h, b, b],
                            false,
                            Color32::TRANSPARENT,
                            stroke(accent(painter), 1.0),
                        ));
                    }
                    None => {
                        painter.line_segment([a, b], stroke(accent(painter), 1.0));
                    }
                }
            }
        }
    } else if let Some([x0, y0, x1, y1]) = ov.rubber {
        // A selected connector's end being dragged: from its other end to the pointer (one being
        // drawn shows itself, previewed in the document).
        painter.line_segment([app.to_screen(x0, y0), app.to_screen(x1, y1)], stroke(accent(painter), 1.5));
    }
}

/// The layers of the page [`view_outlines`] may outline, bottom to top, kept while the document,
/// the page and what the View menu shows stay the same (finding them walks the whole page).
pub(super) fn outlined_layers(ctx: &egui::Context, ds: &figcraft_engine::DocState, doc: &Arc<Document>) -> Arc<[NodeId]> {
    let (view, page) = (&ds.view, ds.page);
    let from = crate::selection_cache::same_layers(ds, doc, |a, b| a.is_mask == b.is_mask);
    let shows = [view.mask_outlines, view.frame_outlines, view.show_slices].map(u64::from);
    crate::selection_cache::cached(ctx, "view outlines", &from, &[page], &shows, || {
        let outlined = |n: &figcraft_doc::Node| {
            (view.mask_outlines && n.is_mask)
                || (view.frame_outlines && n.kind.is_frame_like())
                || (view.show_slices && matches!(n.kind, NodeKind::Slice))
        };
        from.subtree(page).into_iter().filter(|id| from.node(*id).is_some_and(|n| n.visible && outlined(n))).collect()
    })
}

/// Mask outlines, frame outlines and slices, as the View menu shows.
fn view_outlines(app: &FigApp, painter: &egui::Painter, t: &Tokens, ds: &figcraft_engine::DocState, doc: &Arc<Document>) {
    let view = &ds.view;
    for &id in outlined_layers(painter.ctx(), ds, doc).iter() {
        let Some(n) = doc.node(id).filter(|n| n.visible) else { continue };
        if view.mask_outlines && n.is_mask {
            draw_outline(app, painter, doc, id, stroke(accent(painter), 1.0));
        } else if view.frame_outlines && n.kind.is_frame_like() {
            draw_outline(app, painter, doc, id, stroke(t.text_secondary, 1.0));
        } else if view.show_slices
            && matches!(n.kind, NodeKind::Slice)
            && let Some(q) = node_quad(app, doc, id)
        {
            painter.extend(Shape::dashed_line(&[q[0], q[1], q[2], q[3], q[0]], stroke(t.text_secondary, 1.0), 4.0, 3.0));
        }
    }
}

/// A transform box (screen corners tl, tr, br, bl): its outline when `outline`, the first `handles`
/// corner handles and, when dimensions are shown, the size `label` (if any) under it (its box returned).
fn transform_box(
    app: &FigApp,
    painter: &egui::Painter,
    q: [Pos2; 4],
    col: Color32,
    outline: bool,
    handles: usize,
    label: Option<String>,
) -> Option<Rect> {
    if outline {
        quad(painter, q, stroke(col, 1.0));
    }
    for c in q.iter().take(handles) {
        let r = Rect::from_center_size(*c, vec2(8.0, 8.0));
        painter.rect_filled(r, CornerRadius::same(1), Color32::WHITE);
        painter.rect_stroke(r, CornerRadius::same(1), stroke(col, 1.0), StrokeKind::Inside);
    }
    if let Some(label) = label.filter(|_| app.session.prefs.show_dimensions) {
        let bottom = q.iter().map(|p| p.y).fold(f32::MIN, f32::max);
        let cx = q.iter().map(|p| p.x).sum::<f32>() / 4.0;
        return Some(pill(painter, pos2(cx, bottom + 9.0), Align2::CENTER_TOP, label, col));
    }
    None
}

/// A handle on the middle of the box edge from `a` to `b` on screen: a white bar along it.
fn edge_handle(painter: &egui::Painter, a: Pos2, b: Pos2, col: Color32) {
    let along = (b - a).normalized();
    let (u, n) = (along * 9.0, along.rot90() * 3.0);
    let c = a + (b - a) / 2.0;
    painter.add(Shape::convex_polygon(vec![c - u - n, c + u - n, c + u + n, c - u + n], Color32::WHITE, stroke(col, 1.0)));
}

/// Blue dashed guides showing how a selected layer is pinned within its parent frame, and a short
/// solid mark at the layer's centre when it is centred on an axis. A left constraint draws a
/// horizontal line from the layer's left-edge midpoint to the frame's left edge; right, top and
/// bottom likewise (the line is perpendicular to the edge it leaves). A centre constraint draws a
/// short bar through the layer's middle — a horizontal one, a vertical one, or both (a cross when
/// the layer is centred on both axes). Auto-layout frames ignore constraints, so no guides are
/// drawn there, except for a layer that ignores the auto layout (absolute position).
fn constraint_lines(app: &FigApp, painter: &egui::Painter, ds: &figcraft_engine::DocState, doc: &Arc<Document>, sel: &[NodeId]) {
    // Constraints bind a layer only to a frame it sits inside: one without auto layout, or one
    // whose auto layout the layer ignores (absolute position). A move changes neither.
    let unmoved = crate::selection_cache::unmoved(ds, doc);
    let bound = crate::selection_cache::cached(painter.ctx(), "constrained", &unmoved, sel, &[], || -> Vec<NodeId> {
        let binds = |n: &figcraft_doc::Node, p: &figcraft_doc::Node| p.kind.is_frame_like() && (p.layout.is_none() || n.child_layout.absolute);
        sel.iter()
            .copied()
            .filter(|i| unmoved.node(*i).is_some_and(|n| n.parent.and_then(|p| unmoved.node(p)).is_some_and(|p| binds(n, p))))
            .collect()
    });
    let s = stroke(accent(painter), 1.0);
    let line = |a: Pos2, b: Pos2| {
        painter.add(Shape::dashed_line(&[a, b], s, 4.0, 3.0));
    };
    // A short solid bar at the layer's centre: horizontal, vertical, or both (a cross).
    let mark = |c: Pos2, half: f32, h: bool, v: bool| {
        if h {
            painter.line_segment([pos2(c.x - half, c.y), pos2(c.x + half, c.y)], s);
        }
        if v {
            painter.line_segment([pos2(c.x, c.y - half), pos2(c.x, c.y + half)], s);
        }
    };
    for &id in &bound {
        let Some(n) = doc.node(id) else { continue };
        let Some(parent_id) = n.parent else { continue };
        let Some(parent) = doc.node(parent_id) else { continue };
        let nw = doc.world_transform(id);
        let pw = doc.world_transform(parent_id);
        let (nw_w, nw_h) = (n.width, n.height);
        let (pw_w, pw_h) = (parent.width, parent.height);
        let sp = |p: Point| app.to_screen(p.x, p.y);
        // The layer's edge midpoints and centre in page space.
        let n_left = sp(nw * Point::new(0.0, nw_h / 2.0));
        let n_right = sp(nw * Point::new(nw_w, nw_h / 2.0));
        let n_top = sp(nw * Point::new(nw_w / 2.0, 0.0));
        let n_bottom = sp(nw * Point::new(nw_w / 2.0, nw_h));
        let n_c = sp(nw * Point::new(nw_w / 2.0, nw_h / 2.0));
        // The frame's edges and centre in page space (axis-aligned approximation).
        let p_left = sp(pw * Point::new(0.0, 0.0)).x;
        let p_right = sp(pw * Point::new(pw_w, 0.0)).x;
        let p_top = sp(pw * Point::new(0.0, 0.0)).y;
        let p_bottom = sp(pw * Point::new(0.0, pw_h)).y;
        match n.constraints.horizontal {
            HConstraint::Left => line(n_left, pos2(p_left, n_left.y)),
            HConstraint::Right => line(n_right, pos2(p_right, n_right.y)),
            HConstraint::LeftRight => {
                line(n_left, pos2(p_left, n_left.y));
                line(n_right, pos2(p_right, n_right.y));
            }
            HConstraint::Center | HConstraint::Scale => {}
        }
        match n.constraints.vertical {
            VConstraint::Top => line(n_top, pos2(n_top.x, p_top)),
            VConstraint::Bottom => line(n_bottom, pos2(n_bottom.x, p_bottom)),
            VConstraint::TopBottom => {
                line(n_top, pos2(n_top.x, p_top));
                line(n_bottom, pos2(n_bottom.x, p_bottom));
            }
            VConstraint::Center | VConstraint::Scale => {}
        }
        // A centred axis marks the layer itself with a short bar through its middle (a cross when
        // both axes are centred), rather than a guide reaching the frame's centre.
        let hc = matches!(n.constraints.horizontal, HConstraint::Center);
        let vc = matches!(n.constraints.vertical, VConstraint::Center);
        if hc || vc {
            mark(n_c, 8.0, hc, vc);
        }
    }
}

/// A canvas readout: white `text` on a `col` pill placed at `at` by `align` (its box returned).
fn pill(painter: &egui::Painter, at: Pos2, align: Align2, text: String, col: Color32) -> Rect {
    let galley = painter.layout_no_wrap(text, semibold(11.0), Color32::WHITE);
    let r = align.anchor_size(at, galley.size() + vec2(8.0, 4.0));
    painter.rect_filled(r, CornerRadius::same(3), crate::theme::under_white(&crate::theme::Tokens::get(painter.ctx()), col));
    painter.galley(r.min + vec2(4.0, 2.0), galley, Color32::WHITE);
    r
}

/// The selected ellipse's arc handles (the hovered or dragged one larger, Start with a dot inside)
/// and, while one is dragged, its readout beside it.
fn arc_overlay(app: &FigApp, painter: &egui::Painter, col: Color32) {
    use figcraft_engine::arc_handles::ArcHandle;
    let Some(hs) = app.session.arc_handles() else { return };
    let ov = &app.session.tool.overlay;
    for h in [ArcHandle::Ratio, ArcHandle::Start, ArcHandle::Sweep] {
        let Some([x, y]) = hs.at(h) else { continue };
        let c = app.to_screen(x, y);
        let r = if ov.arc_hover == Some(h) { 5.0 } else { 4.0 };
        painter.circle_filled(c, r, Color32::WHITE);
        painter.circle_stroke(c, r, stroke(col, 1.0));
        if h == ArcHandle::Start {
            painter.circle_filled(c, 1.5, col);
        }
    }
    if let Some(hint) = &ov.arc {
        let c = app.to_screen(hint.at[0], hint.at[1]);
        pill(painter, c + vec2(12.0, 12.0), Align2::LEFT_TOP, hint.label.clone(), col);
    }
}

/// The selected shape's corner radius handles, a star's ratio handle or a text's size handle (the
/// hovered or dragged one larger) and, while one is dragged, its value beside it.
fn shape_overlay(app: &FigApp, painter: &egui::Painter, col: Color32) {
    use figcraft_engine::shape_handles::ShapeHandle;
    let ov = &app.session.tool.overlay;
    for (h, [x, y]) in app.session.shape_handles() {
        let r = if ov.shape_hover == Some(h) { 4.5 } else { 3.5 };
        let c = app.to_screen(x, y);
        painter.circle_filled(c, r, Color32::WHITE);
        painter.circle_stroke(c, r, stroke(col, 1.0));
    }
    if let Some(hint) = &ov.shape {
        let c = app.to_screen(hint.at[0], hint.at[1]);
        let text = match hint.handle {
            ShapeHandle::Radius { .. } => format!("{} {}", tr("Radius"), hint.value),
            ShapeHandle::Ratio => format!("{} {}%", tr("Ratio"), hint.value),
            ShapeHandle::Count => format!("{} {}", tr("Count"), hint.value),
            ShapeHandle::FontSize => format!("{} {}", tr("Font size"), hint.value),
        };
        // The text size handle sits on the bottom edge, over the "W × H" label: read out below it.
        let (at, align) =
            if hint.handle == ShapeHandle::FontSize { (c + vec2(0.0, 30.0), Align2::CENTER_TOP) } else { (c + vec2(12.0, 12.0), Align2::LEFT_TOP) };
        pill(painter, at, align, text, col);
    }
}

/// Variable width tool: each width point on the path with a bar across the stroke to its two
/// width handles (the selected point filled), and a faint preview where a drag would add one.
fn width_overlay(app: &FigApp, painter: &egui::Painter, doc: &Document, ve: &figcraft_engine::vectoredit::VectorEdit, zoom: f64) {
    use figcraft_doc::WidthSide;
    use figcraft_engine::vectoredit::{WHit, width_handles, width_preview};
    let hover = app.session.tool.overlay.width_hover;
    let sp = |p: &[f64; 2]| app.to_screen(p[0], p[1]);
    let draw = |h: &figcraft_engine::vectoredit::WidthHandle, ghost: bool| {
        let (c, a, b) = (sp(&h.at), sp(&h.sides[0]), sp(&h.sides[1]));
        let col = if ghost { accent(painter).gamma_multiply(0.5) } else { accent(painter) };
        painter.line_segment([a, b], stroke(Color32::from_white_alpha(160), 3.0));
        painter.line_segment([a, b], stroke(col, 1.0));
        for (e, side) in [(a, WidthSide::Right), (b, WidthSide::Left)] {
            let grab = !ghost && hover == Some(WHit::Handle { index: h.index, side });
            let r = if grab { 4.5 } else { 3.5 };
            painter.circle_filled(e, r, Color32::WHITE);
            painter.circle_stroke(e, r, stroke(col, 1.0));
        }
        let hovered = !ghost && hover == Some(WHit::Point { index: h.index });
        let r = if hovered { 5.0 } else { 4.0 };
        let (fill, edge) = point_look(painter, !ghost && ve.width_point == Some(h.index));
        painter.circle_filled(c, r, fill);
        painter.circle_stroke(c, r, stroke(col, edge));
    };
    for h in width_handles(doc, ve, zoom) {
        draw(&h, false);
    }
    if let Some(WHit::Path { t, .. }) = hover {
        for h in width_preview(doc, ve, t, zoom) {
            draw(&h, true);
        }
    }
}

/// The fill and the outline's width of a vector point or handle, `on` when selected: a selected one
/// is filled ([`crate::theme::selected_point`]) and takes a heavier outline, so it shows apart from
/// the white ones by more than colour (a near-white accent fills it close to white).
fn point_look(painter: &egui::Painter, on: bool) -> (Color32, f32) {
    if on { (crate::theme::selected_point(accent(painter)), 2.0) } else { (Color32::WHITE, 1.0) }
}

/// A bezier handle from its anchor `v` to its end `e` (screen points): the line, and a dot of
/// radius `r`, `on` when selected (vector edit mode and the Pen draw them alike).
fn bezier_handle(painter: &egui::Painter, v: Pos2, e: Pos2, r: f32, on: bool) {
    let (fill, edge) = point_look(painter, on);
    painter.line_segment([v, e], stroke(accent(painter), 1.0));
    painter.circle_filled(e, r, fill);
    painter.circle_stroke(e, r, stroke(accent(painter), edge));
}

/// Vector edit mode: a layer's segments, handles and points (`points`) with its `hover`ed part, the
/// `add` point a press would put on the outline, and for the `active` layer the closed area under
/// the paint bucket and the pen's rubber band.
fn vector_overlay(
    app: &FigApp,
    painter: &egui::Painter,
    o: &figcraft_engine::vectoredit::EditOverlay,
    points: bool,
    hover: Option<figcraft_engine::vectoredit::VHit>,
    active: bool,
    add: Option<figcraft_engine::tools::VectorAdd>,
) {
    use figcraft_engine::vectoredit::VHit;
    let ov = &app.session.tool.overlay;
    let sp = |p: &[f64; 2]| app.to_screen(p[0], p[1]);
    // Paint bucket target: hatched like a fill to come.
    if active && !ov.face.is_empty() {
        let polys: Vec<Vec<Pos2>> = ov.face.iter().map(|poly| poly.iter().map(sp).collect()).collect();
        hatched(painter, &polys, accent(painter));
    }
    if active {
        region_hatch(app, painter);
    }
    let hover_seg = match hover {
        Some(VHit::Segment { seg, .. }) => Some(seg),
        _ => None,
    };
    // Where the fill closes an open loop: fainter than a segment, as there is none to pick there.
    for [a, b] in &o.fill_edges {
        painter.line_segment([sp(a), sp(b)], stroke(accent(painter).gamma_multiply(0.6), 1.0));
    }
    for (i, seg) in o.segments.iter().enumerate() {
        let [a, b, c, d] = [sp(&seg[0]), sp(&seg[1]), sp(&seg[2]), sp(&seg[3])];
        let w = if o.selected_segments.contains(&i) {
            3.0
        } else if hover_seg == Some(i) {
            2.5
        } else {
            1.5
        };
        painter.add(egui::epaint::CubicBezierShape::from_points_stroke([a, b, c, d], false, Color32::TRANSPARENT, stroke(accent(painter), w)));
    }
    if !points {
        return;
    }
    for h in &o.handles {
        let hovered = hover == Some(VHit::Handle { seg: h.seg, start: h.start });
        let on = o.selected_handles.contains(&(h.seg, h.start));
        bezier_handle(painter, sp(&h.vertex), sp(&h.handle), if hovered { 4.5 } else { 3.5 }, on);
    }
    for (i, v) in o.vertices.iter().enumerate() {
        let p = sp(v);
        let hovered = matches!(hover, Some(VHit::Vertex { index }) if index == i);
        let size = if hovered { 9.0 } else { 7.0 };
        let r = Rect::from_center_size(p, vec2(size, size));
        let (fill, edge) = point_look(painter, o.selected_vertices.contains(&i));
        painter.rect_filled(r, CornerRadius::same(5), fill);
        painter.rect_stroke(r, CornerRadius::same(5), stroke(accent(painter), edge), StrokeKind::Inside);
        if o.anchor == Some(i) {
            painter.circle_stroke(p, 7.5, stroke(accent(painter), 1.0));
        }
    }
    // The point a press would add to the outline: the pen's ghost anchor where it is over a
    // segment, or a segment's midpoint under the Move tool (which grows and fills once the pointer
    // is on it, when a press adds it).
    if let Some(a) = add {
        let p = app.to_screen(a.at[0], a.at[1]);
        let col = accent(painter);
        if a.midpoint {
            let (r, fill) = if a.on { (5.5, col) } else { (3.5, Color32::from_white_alpha(190)) };
            painter.circle_filled(p, r, fill);
            painter.circle_stroke(p, r, stroke(if a.on { Color32::WHITE } else { col.gamma_multiply(0.7) }, 1.2));
        } else {
            let r = Rect::from_center_size(p, vec2(7.0, 7.0));
            painter.rect_filled(r, CornerRadius::same(5), Color32::from_white_alpha(160));
            painter.rect_stroke(r, CornerRadius::same(5), stroke(col.gamma_multiply(0.8), 1.0), StrokeKind::Inside);
        }
    }
    if let Some([x0, y0, x1, y1]) = ov.rubber.filter(|_| active) {
        painter.add(Shape::dashed_line(&[app.to_screen(x0, y0), app.to_screen(x1, y1)], stroke(accent(painter), 1.0), 4.0, 3.0));
    }
}

/// The overlay green for the page this painter draws on ([`crate::theme::canvas_accent`]).
pub(super) fn accent(p: &egui::Painter) -> Color32 {
    crate::theme::canvas_accent(p.ctx())
}

/// Pick select: the pink outline on the layer the keys walked to (#1836).
fn pick_outline(app: &FigApp, painter: &egui::Painter, doc: &Document) {
    if let Some(p) = app.picked().filter(|p| doc.node(*p).is_some()) {
        draw_outline(app, painter, doc, p, stroke(crate::handles::PINK, 2.0));
    }
}

/// Shift held on Select matching: the layers it would select, outlined as a hovered layer is; so
/// are the variants with the property value hovered in the Design panel.
fn match_outlines(app: &FigApp, painter: &egui::Painter, doc: &Arc<Document>, page: NodeId, sel: &[NodeId]) {
    for id in &app.ui.variant_preview {
        draw_outline(app, painter, doc, *id, stroke(outline_colour(doc, *id, accent(painter)), 1.5));
    }
    if app.ui.match_preview {
        // Kept while the document, page and selection stay the same: the match walks the whole page.
        let ids = crate::selection_cache::cached(painter.ctx(), "matching", doc, sel, &[page.0], || {
            figcraft_engine::cmd::edit::matching_layers(doc, page, sel)
        });
        for id in ids {
            draw_outline(app, painter, doc, id, stroke(outline_colour(doc, id, accent(painter)), 1.5));
        }
    }
}

#[cfg(test)]
mod caret_tests {
    use super::*;
    use figcraft_color::{Color, Paint};
    use figcraft_doc::{Node, NodeId, NodeKind, StyleRun, TextData};

    fn text(chars: &str, fills: Vec<Paint>) -> Node {
        let mut n = Node::new(NodeId(1), NodeKind::Text(TextData { characters: chars.into(), ..TextData::default() }.into()), "Text", 100.0, 20.0);
        n.fills = fills;
        n
    }

    fn hex(s: &str) -> Color {
        Color::from_hex(s).unwrap()
    }

    #[test]
    fn red_text_has_a_red_caret() {
        let n = text("Caret", vec![Paint::solid(hex("#FF0000"))]);
        assert_eq!(caret_fill(&n, 2), Some(hex("#FF0000")));
        assert_eq!(caret_color(&egui::Context::default(), &n, 2), Some(Color32::from_rgb(255, 0, 0)));
    }

    #[test]
    fn light_grey_text_keeps_its_own_colour_whatever_is_behind_it() {
        // Inside a #222222 frame: the frame's fill plays no part.
        let n = text("Caret", vec![Paint::solid(hex("#DDDDDD"))]);
        assert_eq!(caret_fill(&n, 5), Some(hex("#DDDDDD")));
        assert_eq!(caret_color(&egui::Context::default(), &n, 0), Some(Color32::from_rgb(0xDD, 0xDD, 0xDD)));
    }

    #[test]
    fn the_caret_follows_the_run_of_the_character_before_it() {
        let mut n = text("ab cd", vec![Paint::solid(hex("#000000"))]);
        if let Some(t) = n.kind.text_mut() {
            let mut style = t.style.clone();
            style.fills = Some(vec![Paint::solid(hex("#FF0000"))]);
            t.runs.push(StyleRun { start: 3, end: 5, style });
        }
        assert_eq!(caret_fill(&n, 2), Some(hex("#000000")), "after a black character");
        assert_eq!(caret_fill(&n, 4), Some(hex("#FF0000")), "after a red character");
        assert_eq!(caret_fill(&n, 0), Some(hex("#000000")), "at the start: the first character's");
    }

    #[test]
    fn the_caret_is_opaque_whatever_the_fill_opacity() {
        let mut p = Paint::solid(hex("#336699"));
        p.opacity = 0.2;
        assert_eq!(caret_fill(&text("x", vec![p]), 1).map(|c| c.a), Some(1.0));
    }

    /// #2190: a caret without a solid fill reads on the page: black on the default light page,
    /// white on a dark one (the interface's text colour was white in the dark theme).
    #[test]
    fn without_a_solid_fill_the_caret_contrasts_with_the_page() {
        let mut s = figcraft_engine::Session::new();
        let r = s.execute("text.create", &serde_json::json!({"text": "Caret", "x": 0, "y": 0})).unwrap();
        let id = figcraft_engine::params::id_of(&r["id"]).unwrap();
        assert_eq!(caret_fallback(s.doc().unwrap(), id), Color32::BLACK, "the default light page");
        s.execute("page.setBackground", &serde_json::json!({"color": "#1E1E1E"})).unwrap();
        assert_eq!(caret_fallback(s.doc().unwrap(), id), Color32::WHITE, "a dark page");
    }

    /// CodeRabbit on #2163: a dark frame on a light page is the surface under its text.
    #[test]
    fn without_a_solid_fill_the_caret_contrasts_with_the_frame_around_it() {
        let mut s = figcraft_engine::Session::new();
        let ex = |s: &mut figcraft_engine::Session, c: &str, p: serde_json::Value| s.execute(c, &p).unwrap();
        let f = ex(&mut s, "frame.create", serde_json::json!({"x": 0, "y": 0, "width": 300, "height": 200}));
        let f = figcraft_engine::params::id_of(&f["id"]).unwrap();
        ex(&mut s, "node.set", serde_json::json!({"id": f, "props": {"fill": "#222222"}}));
        let r = ex(&mut s, "text.create", serde_json::json!({"text": "Caret", "x": 20, "y": 20, "parent": f}));
        let id = figcraft_engine::params::id_of(&r["id"]).unwrap();
        assert_eq!(caret_fallback(s.doc().unwrap(), id), Color32::WHITE, "inside a dark frame on the light page");
        ex(&mut s, "node.set", serde_json::json!({"id": f, "props": {"fill": "#F0F0F0"}}));
        assert_eq!(caret_fallback(s.doc().unwrap(), id), Color32::BLACK, "inside a light frame");
        // A dark frame drawn at 20% opacity shows the light page through it.
        ex(&mut s, "node.set", serde_json::json!({"id": f, "props": {"fill": "#222222", "opacity": 0.2}}));
        assert_eq!(caret_fallback(s.doc().unwrap(), id), Color32::BLACK, "a faint dark frame on the light page");
        // The same through the colour's own alpha.
        ex(&mut s, "node.set", serde_json::json!({"id": f, "props": {"fill": "#22222233", "opacity": 1.0}}));
        assert_eq!(caret_fallback(s.doc().unwrap(), id), Color32::BLACK, "a dark fill at 20% alpha");
    }

    #[test]
    fn gradient_or_missing_fills_have_no_fill_colour() {
        let mut g = Paint::solid(hex("#FF0000"));
        g.kind = figcraft_color::PaintKind::Gradient(figcraft_color::Gradient::default_for(figcraft_color::GradientKind::Linear, hex("#FF0000")));
        assert_eq!(caret_fill(&text("Caret", vec![g]), 2), None);
        assert_eq!(caret_fill(&text("Caret", vec![]), 2), None);
        let mut hidden = Paint::solid(hex("#FF0000"));
        hidden.visible = false;
        assert_eq!(caret_fill(&text("Caret", vec![hidden]), 2), None);
    }
}

#[cfg(test)]
mod dimensions_label_tests {
    use super::{NodeId, Sizing, dimensions_label, tr};
    use figcraft_engine::Session;
    use serde_json::json;

    fn id(v: serde_json::Value) -> NodeId {
        figcraft_engine::params::id_of(&v["id"]).unwrap()
    }

    /// #2784: a hugging auto layout frame and a child filling its width name those modes; a plain
    /// layer and a multi-selection keep their numbers.
    #[test]
    fn hug_and_fill_axes_name_their_mode() {
        let mut s = Session::new();
        let f = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 200, "height": 100})).unwrap());
        s.execute("node.set", &json!({"id": f, "props": {"layout": "horizontal", "sizingH": "hug", "sizingV": "hug"}})).unwrap();
        let a = id(s.execute("shape.rectangle", &json!({"parent": f, "x": 0, "y": 0, "width": 40, "height": 48})).unwrap());
        let plain = id(s.execute("shape.rectangle", &json!({"x": 400, "y": 0, "width": 40, "height": 48})).unwrap());
        let hug = tr("Hug");
        assert_eq!(dimensions_label(s.doc().unwrap(), &[f], 40.0, 48.0), format!("{hug} × {hug}"));
        s.execute("node.set", &json!({"id": a, "props": {"sizingH": "fill"}})).unwrap();
        let doc = s.doc().unwrap();
        assert_eq!(dimensions_label(doc, &[a], 40.0, 48.0), format!("{} × 48", tr("Fill|sizing")));
        assert_eq!(dimensions_label(doc, &[plain], 40.0, 48.0), "40 × 48");
        assert_eq!(dimensions_label(doc, &[a, plain], 40.0, 48.0), "40 × 48");
        // Taken out of the flow, the child keeps its numbers.
        s.execute("node.set", &json!({"id": a, "props": {"absolute": true}})).unwrap();
        assert_eq!(dimensions_label(s.doc().unwrap(), &[a], 40.0, 48.0), "40 × 48");
        // An auto layout frame on the page with a Fill kept from an earlier parent (commands refuse to set one there):
        // the Fill no longer applies.
        let mut stale = s.doc().unwrap().clone();
        stale.node_mut(f).unwrap().child_layout.sizing_h = Sizing::Fill;
        assert_eq!(dimensions_label(&stale, &[f], 40.0, 48.0), format!("40 × {hug}"));
    }
}
