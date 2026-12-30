//! Smart-selection fields and handles. Geometry and document edits belong to the engine.
use std::sync::Arc;

use egui::{CursorIcon, Id, Pos2, Rect, Stroke, Ui, vec2};
use figcraft_doc::{Document, NodeId};
use figcraft_engine::selection_reorder::ReorderLayout;
use figcraft_engine::selection_spacing::{Gap, SelectionSpacing, gaps, selection_spacing};
use serde_json::json;

use crate::FigApp;
use crate::handles::{PINK, pink_label};
use crate::i18n::tr;
use crate::icons::Icon;
use crate::widgets::{self, Lead};

#[derive(Clone)]
struct LayoutCache {
    document: u64,
    page: NodeId,
    doc: Arc<Document>,
    ids: Vec<NodeId>,
    frame: u64,
    layout: Arc<SelectionSpacing>,
    reorder: Option<Arc<ReorderLayout>>,
}

/// Return one cached spacing/reorder calculation per document, page, selection and frame,
/// refreshing next frame after an edit and reusing an unchanged document snapshot.
fn layout(app: &FigApp, ctx: &egui::Context, ids: &[NodeId]) -> Arc<SelectionSpacing> {
    let Ok(ds) = app.session.ds() else { return Arc::new(SelectionSpacing::default()) };
    // The gaps between layers moved together stay as they were: while a gesture only moves the
    // selection, they come from where it started.
    let doc = crate::selection_cache::moved(ds).filter(|_| ds.selection == ids).map_or_else(|| ds.doc.clone(), |(b, _)| b);
    let key = Id::unique("selection_spacing_layout");
    let frame = ctx.cumulative_frame_nr();
    if let Some(mut cache) = ctx.data(|d| d.get_temp::<LayoutCache>(key))
        && cache.document == ds.uid
        && cache.page == ds.page
        && cache.ids == ids
        && (cache.frame == frame || Arc::ptr_eq(&cache.doc, &doc))
    {
        if cache.frame != frame {
            cache.frame = frame;
            ctx.data_mut(|d| d.insert_temp(key, cache.clone()));
        }
        return cache.layout;
    }
    // Panel, input and drawing share one calculation per frame. If a command changes the
    // document during this frame, refresh next frame; unchanged snapshots also reuse it then.
    let layout = Arc::new(selection_spacing(&doc, ids));
    let reorder = ReorderLayout::new(&doc, ids).map(Arc::new);
    ctx.data_mut(|d| {
        d.insert_temp(key, LayoutCache { document: ds.uid, page: ds.page, doc, ids: ids.to_vec(), frame, layout: layout.clone(), reorder });
    });
    layout
}
/// Return the cached reorder layout, first ensuring the shared layout cache is populated.
fn reorder_layout(app: &FigApp, ctx: &egui::Context, ids: &[NodeId]) -> Option<Arc<ReorderLayout>> {
    layout(app, ctx, ids);
    ctx.data(|d| d.get_temp::<LayoutCache>(Id::unique("selection_spacing_layout"))).and_then(|c| c.reorder)
}

/// Stable egui id for spacing/reorder drag state.
fn drag_id() -> Id {
    Id::unique("selection_spacing_drag")
}

/// The reorder ring of a layer with world bounds `b`: its centre on screen and hit radius. The
/// radius is 8 px, at most a quarter of the layer's smaller side on screen, so most of a small
/// layer still drags the selection; a layer under 16 px on screen has no ring.
fn ring(app: &FigApp, b: figcraft_geom::Rect) -> Option<(Pos2, f32)> {
    let zoom = app.session.ds().map_or(1.0, |d| d.view.zoom);
    let side = ((b.x1 - b.x0).min(b.y1 - b.y0) * zoom) as f32;
    (side >= 16.0).then(|| (app.to_screen((b.x0 + b.x1) * 0.5, (b.y0 + b.y1) * 0.5), (side / 4.0).min(8.0)))
}

/// Layers of the smart selection marked with Shift-click on their rings, to be dragged together.
/// The marks belong to one document, page and selection, and lapse when any of them changes.
#[derive(Clone)]
struct Marks {
    uid: u64,
    page: NodeId,
    ids: Vec<NodeId>,
    marked: Vec<NodeId>,
}

fn marks_id() -> Id {
    Id::unique("selection_reorder_marks")
}

/// The layers marked in the current selection, in no particular order; empty when none are.
/// Marks of another document, page or selection are dropped here, so coming back to the same
/// selection later does not bring them back.
fn marked(app: &FigApp, ctx: &egui::Context) -> Vec<NodeId> {
    let Some(marks) = ctx.data(|d| d.get_temp::<Marks>(marks_id())) else { return vec![] };
    let current = app.session.ds().is_ok_and(|ds| marks.uid == ds.uid && marks.page == ds.page && marks.ids == ds.selection);
    if current {
        marks.marked
    } else {
        ctx.data_mut(|d| d.remove::<Marks>(marks_id()));
        vec![]
    }
}

/// Mark `id`, or unmark it when it is marked already.
fn toggle_mark(app: &FigApp, ctx: &egui::Context, id: NodeId) {
    let Ok(ds) = app.session.ds() else { return };
    let mut marked = marked(app, ctx);
    if let Some(i) = marked.iter().position(|m| *m == id) {
        marked.remove(i);
    } else {
        marked.push(id);
    }
    let marks = Marks { uid: ds.uid, page: ds.page, ids: ds.selection.clone(), marked };
    ctx.data_mut(|d| d.insert_temp(marks_id(), marks));
}

/// Delete with layers of the smart selection marked removes only those, and the rest close the
/// gaps; `false` when no ring is marked (or shown), so Delete goes on as usual. During a spacing
/// or reorder drag Delete does nothing: the gesture's rollback would bring the layers back.
pub fn delete_marked(app: &mut FigApp, ctx: &egui::Context) -> bool {
    if ctx.data(|d| d.get_temp::<Drag>(drag_id())).is_some() {
        return true;
    }
    let marked = marked(app, ctx);
    let ids = app.session.selection();
    if marked.is_empty() || !available(app) || reorder_layout(app, ctx, &ids).is_none() {
        return false;
    }
    app.run("edit.delete", json!({"ids": marked, "closeGaps": ids}));
    true
}

/// Duplicate with layers marked: their copies go right after them in the row (or column), the
/// layers after them moved along to keep the gap. `false` with none marked, or where the marks
/// have no place in line (a grid, or gaps made uneven since), for a plain Duplicate.
pub fn duplicate_marked(app: &mut FigApp, ctx: &egui::Context) -> bool {
    let marked = marked(app, ctx);
    if marked.is_empty() {
        return false;
    }
    let ids = app.session.selection();
    if !app.session.doc().is_ok_and(|d| ReorderLayout::new(d, &ids).is_some_and(|l| l.fits_in_line(d, &marked))) {
        return false;
    }
    app.run("edit.duplicate", json!({"ids": ids, "marked": marked}));
    true
}

#[derive(Clone)]
enum Action {
    /// `value` is the spacing at the press. When every visible gap along the axis is the same, a
    /// drag sets them all; otherwise it sets only the gap `between` the two layers beside the
    /// handle, moving the rest of their row (or column). `gap` is the pressed handle's gap at the
    /// press: its two layers keep the handle and its label while the gesture moves them.
    Spacing { vertical: bool, value: f64, last_value: Option<f64>, between: Option<(NodeId, NodeId)>, gap: Gap },
    /// `marked` are the layers that move with `source` as one block (empty for one layer). `shown`
    /// is the layout as displayed at the press, which an earlier reorder's pixels can be behind, and
    /// `place` the number of its slot the drag is on, which is outlined.
    Reorder {
        layout: Arc<ReorderLayout>,
        source: NodeId,
        marked: Vec<NodeId>,
        target: NodeId,
        swap: bool,
        shown: Arc<ReorderLayout>,
        place: Option<usize>,
    },
}

#[derive(Clone)]
struct Drag {
    ids: Vec<NodeId>,
    action: Action,
    start: Pos2,
    uid: u64,
    page: NodeId,
    moved: bool,
    /// The modifiers at the press: a release is a click only if it was a plain press, however the
    /// modifiers stand when the button comes up.
    plain: bool,
    /// Shift alone was held at the press: a release that is no drag marks or unmarks the ring.
    mark: bool,
    /// A step of the gesture was refused and the person was told; the preview stays at the last
    /// step that worked, and later refusals in the same gesture don't repeat it.
    told: bool,
}

fn start_drag(app: &mut FigApp, ctx: &egui::Context, ids: Vec<NodeId>, p: Pos2, action: Action) {
    let label = match action {
        Action::Spacing { .. } => tr("Spacing"),
        Action::Reorder { .. } => tr("Reorder selection"),
    };
    let (plain, mark) = ctx.input(|i| {
        let m = i.modifiers;
        let other = m.alt || m.command || m.ctrl;
        (!(m.shift || other), m.shift && !other)
    });
    if app.session.begin_interaction(label).is_ok()
        && let Ok(ds) = app.session.ds()
    {
        let drag = Drag { ids, action, start: p, uid: ds.uid, page: ds.page, moved: false, plain, mark, told: false };
        app.ui.layers_focus = false;
        app.ui.pages_focus = None;
        app.ui.key_box = None;
        ctx.data_mut(|d| d.insert_temp(drag_id(), drag));
    }
}

/// Draw horizontal and vertical spacing fields, running `arrange.spacing` with
/// `fromGesture`.
pub fn panel(app: &mut FigApp, ui: &mut Ui, ids: &[NodeId]) {
    let layout = layout(app, ui.ctx(), ids);
    if layout.horizontal.is_none() && layout.vertical.is_none() {
        return;
    }
    widgets::sublabels(ui, tr("Spacing"), None);
    let col = widgets::col_width(ui.available_width());
    crate::right::row(ui, 32.0, |ui| {
        for (axis, key, icon, tip) in [
            (&layout.horizontal, "horizontal", Icon::DistributeH, tr("Horizontal spacing")),
            (&layout.vertical, "vertical", Icon::DistributeV, tr("Vertical spacing")),
        ] {
            let Some(axis) = axis else { continue };
            let edit = widgets::number_field(ui, Id::unique(("selection_spacing", key)), Lead::Icon(icon, tip), axis.value, "", col, 1.0);
            app.field_run(edit, "arrange.spacing", |v| json!({"ids":ids,key:v.clamp(-1e6,1e6),"fromGesture":true}));
        }
    });
}

#[derive(Clone)]
struct Handle {
    /// The two layers the handle sits between, and the gap between them its label shows.
    gap: Gap,
    center: Pos2,
    hit: Rect,
    /// The handle's size (1 = full), from how far the layers beside it reach along it on screen.
    scale: f32,
}

#[derive(Clone)]
struct GapCache {
    document: u64,
    page: NodeId,
    doc: Arc<Document>,
    ids: Vec<NodeId>,
    /// Horizontal, then vertical gaps, in page space.
    gaps: [Arc<Vec<Gap>>; 2],
}

/// The page-space gaps of the selection along one axis, worked out once per document snapshot and
/// selection and shared by hover and drawing; a drag's preview is a new snapshot, so they follow it.
fn gap_layout(app: &FigApp, ctx: &egui::Context, vertical: bool) -> Arc<Vec<Gap>> {
    let Ok(ds) = app.session.ds() else { return Arc::default() };
    let key = Id::unique("selection_spacing_gaps");
    let axis = usize::from(vertical);
    if let Some(cache) = ctx.data(|d| d.get_temp::<GapCache>(key))
        && cache.document == ds.uid
        && cache.page == ds.page
        && cache.ids == ds.selection
        && Arc::ptr_eq(&cache.doc, &ds.doc)
    {
        return cache.gaps.get(axis).cloned().unwrap_or_default();
    }
    let gaps = [false, true].map(|v| Arc::new(gaps(&ds.doc, &ds.selection, v)));
    let out = gaps.get(axis).cloned().unwrap_or_default();
    ctx.data_mut(|d| d.insert_temp(key, GapCache { document: ds.uid, page: ds.page, doc: ds.doc.clone(), ids: ds.selection.clone(), gaps }));
    out
}

fn bounds(doc: &Document, ids: &[NodeId]) -> Option<figcraft_geom::Rect> {
    ids.iter().filter_map(|id| doc.world_bounds(*id)).reduce(|a, b| a.union(b))
}

/// The spacing handles along one axis, in screen space: one in each gap between a layer and the
/// next in its row (or column), so a wide layer in another row never puts one over a layer. A
/// handle shrinks with the stretch the two layers share across it on screen, and is left out
/// where that stretch is too short (zoomed out, or small layers): it would cover them and take
/// presses meant for them. A gap that can't be dragged is left out too: one whose change would
/// also change a gap in another row (see [`Gap::alone`]), unless the layers are evenly spaced and
/// a drag keeps them so.
fn handles(app: &FigApp, ctx: &egui::Context, vertical: bool) -> Vec<Handle> {
    handles_of(app, ctx, vertical, &gap_layout(app, ctx, vertical))
}

/// The [`handles`] on the layers as displayed, which a drag's edits can be ahead of: those drawn,
/// and those a press takes.
fn shown_handles(app: &FigApp, ctx: &egui::Context, vertical: bool) -> Vec<Handle> {
    match (super::displayed_handle_doc(app), app.session.ds()) {
        (Some(doc), Ok(ds)) if !Arc::ptr_eq(doc, &ds.doc) => handles_of(app, ctx, vertical, &gaps(doc, &ds.selection, vertical)),
        _ => handles(app, ctx, vertical),
    }
}

/// The [`handles`] of `gaps`, which can be those of an earlier document still on screen.
fn handles_of(app: &FigApp, ctx: &egui::Context, vertical: bool, gaps: &[Gap]) -> Vec<Handle> {
    let even = even(app, ctx, vertical).is_some();
    gaps.iter().filter(|g| g.alone || even).filter_map(|g| handle(app, vertical, *g)).collect()
}

/// The handle of `gap` on screen, `None` where the stretch it spans across the axis is too short.
fn handle(app: &FigApp, vertical: bool, gap: Gap) -> Option<Handle> {
    let zoom = app.session.ds().map_or(1.0, |d| d.view.zoom);
    let (lo, hi) = gap.cross;
    let scale = crate::handles::grip_scale(((hi - lo) * zoom) as f32)?;
    let middle = (gap.end + gap.start) * 0.5;
    let c = (lo + hi) * 0.5;
    let center = if vertical { app.to_screen(c, middle) } else { app.to_screen(middle, c) };
    let size = if vertical { vec2(24.0, 10.0) } else { vec2(10.0, 24.0) };
    Some(Handle { gap, center, hit: Rect::from_center_size(center, size * scale), scale })
}

/// The spacing along one axis when the layers are evenly spaced: the tracks share one gap and every
/// visible gap between neighbours is that gap, from one track to the next, so a drag can keep them
/// all equal. A gap inside one track (two small layers beside a wide one aligned with both) or
/// across several is not one of the gaps a uniform drag sets.
fn even(app: &FigApp, ctx: &egui::Context, vertical: bool) -> Option<f64> {
    let ids = app.session.selection();
    let layout = layout(app, ctx, &ids);
    let axis = if vertical { layout.vertical.as_ref() } else { layout.horizontal.as_ref() }?;
    let value = axis.value?;
    let track: std::collections::HashMap<NodeId, usize> =
        axis.tracks.iter().enumerate().flat_map(|(i, t)| t.ids.iter().map(move |id| (*id, i))).collect();
    let adjacent = |g: &Gap| track.get(&g.before).zip(track.get(&g.after)).is_some_and(|(a, b)| *b == a + 1);
    gap_layout(app, ctx, vertical).iter().all(|g| adjacent(g) && (g.value() - value).abs() <= 0.01).then_some(value)
}

fn available(app: &FigApp) -> bool {
    app.ui.right_tab == crate::RightTab::Design
        && app.ui.picker.is_none()
        && app.session.tool.tool == figcraft_engine::ToolId::Move
        && !app.session.tool.busy()
        && app.session.ds().is_ok_and(|d| d.text_edit.is_none() && d.vector_edit.is_none())
}

/// Whether a spacing or reorder handle is being dragged.
pub(super) fn dragging(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<Drag>(drag_id())).is_some()
}

pub fn cancel(app: &mut FigApp, ctx: &egui::Context) -> bool {
    let drag = ctx.data(|d| d.get_temp::<Drag>(drag_id()));
    if let Some(drag) = &drag {
        figcraft_engine::selection_spacing::cancel_gesture(&mut app.session, drag.uid);
        ctx.data_mut(|d| d.remove::<Drag>(drag_id()));
    }
    drag.is_some()
}

/// Retire handles when another document, page, tool or editing context takes over.
pub fn sync(app: &mut FigApp, ctx: &egui::Context) {
    // Every frame: marks lapse as soon as their document, page or selection is left.
    marked(app, ctx);
    if let Some(drag) = ctx.data(|d| d.get_temp::<Drag>(drag_id())) {
        let same = app.session.ds().is_ok_and(|d| d.uid == drag.uid && d.page == drag.page && d.selection == drag.ids && d.interaction.is_some());
        if !same || !available(app) {
            cancel(app, ctx);
        }
    }
}

/// The box `b` of the page on screen.
fn on_screen(app: &FigApp, b: &figcraft_geom::Rect) -> Rect {
    Rect::from_two_pos(app.to_screen(b.x0, b.y0), app.to_screen(b.x1, b.y1))
}

/// The number of the slot under the pointer at `p`, else the one with the nearest centre, as cells of an irregular
/// grid can be far larger than their neighbours.
fn slot_at(app: &FigApp, layout: &ReorderLayout, p: Pos2) -> Option<usize> {
    let slots = || layout.slots.iter().map(|(_, b)| on_screen(app, b)).enumerate();
    let nearest = || slots().min_by(|(_, a), (_, b)| a.center().distance_sq(p).total_cmp(&b.center().distance_sq(p)));
    slots().find(|(_, b)| b.contains(p)).or_else(nearest).map(|(i, _)| i)
}

/// Called before canvas pointer dispatch, also when the pointer leaves the canvas/window.
pub fn input(app: &mut FigApp, ctx: &egui::Context, pos: Option<Pos2>, hovered: bool, space: bool) -> bool {
    let dragging = ctx.data(|d| d.get_temp::<Drag>(drag_id()));
    if let Some(mut drag) = dragging {
        let same = app.session.ds().is_ok_and(|d| d.uid == drag.uid && d.page == drag.page && d.selection == drag.ids && d.interaction.is_some());
        if !same {
            cancel(app, ctx);
            return true;
        }
        let down = ctx.input(|i| i.pointer.primary_down());
        if let Some(p) = pos {
            match &mut drag.action {
                Action::Spacing { vertical, value: original, last_value, between, .. } => {
                    let zoom = app.session.ds().map_or(1.0, |d| d.view.zoom).max(1e-6);
                    let distance = if *vertical { p.y - drag.start.y } else { p.x - drag.start.x };
                    drag.moved |= distance.abs() >= 3.0;
                    if drag.moved {
                        let value = ctx
                            .input(|i| {
                                let quantum = if i.modifiers.alt {
                                    0.1
                                } else if i.modifiers.shift {
                                    10.0
                                } else {
                                    1.0
                                };
                                ((*original + f64::from(distance) / zoom) / quantum).round() * quantum
                            })
                            .clamp(-1e6, 1e6);
                        let key = if *vertical { "vertical" } else { "horizontal" };
                        if *last_value != Some(value) {
                            let mut args = json!({"ids":drag.ids,key:value,"fromGesture":true});
                            if let Some((before, after)) = between {
                                args["between"] = json!([before, after]);
                            }
                            match app.session.execute("arrange.spacing", &args) {
                                Ok(_) => *last_value = Some(value),
                                Err(e) if !drag.told => {
                                    drag.told = true;
                                    app.toast_engine(&e);
                                }
                                Err(_) => {}
                            }
                        }
                    }
                }
                Action::Reorder { layout, source, marked, target, swap, shown, place } if app.canvas.rect.contains(p) => {
                    drag.moved |= p.distance(drag.start) >= 3.0;
                    // Hit original slots, never the moving preview: otherwise a stationary
                    // pointer could alternate between two permutations on successive frames.
                    // The pointer picks a place in the order it sees, which is the same place in the
                    // edited one; where the layer itself shows, it stays where it is.
                    let under = slot_at(app, shown, p);
                    let other = under.filter(|i| shown.slots.get(*i).is_some_and(|(id, _)| id != source));
                    let nearest = other.and_then(|i| layout.slots.get(i)).map_or(*source, |(id, _)| *id);
                    let swapping = ctx.input(|i| i.modifiers.command);
                    if drag.moved && (nearest != *target || swapping != *swap) {
                        // Swapping exchanges the dragged layer alone; insertion takes the block.
                        let with: &[NodeId] = if swapping { &[] } else { marked };
                        let args = json!({"ids":drag.ids,"source":source,"marked":with,"target":nearest,"swap":swapping,"fromGesture":true});
                        match app.session.execute("arrange.reorder", &args) {
                            Ok(_) => {
                                *target = nearest;
                                *swap = swapping;
                            }
                            Err(e) => app.toast_engine(&e),
                        }
                    }
                    // A step that was refused leaves the outline where it was.
                    if nearest == *target {
                        *place = under;
                    }
                }
                // A release over a panel or outside the window commits the last canvas
                // preview; the release's sentinel coordinates must not select a new slot.
                Action::Reorder { .. } => {}
            }
        }
        ctx.set_cursor_icon(match &drag.action {
            Action::Spacing { vertical: true, .. } => CursorIcon::ResizeVertical,
            Action::Spacing { .. } => CursorIcon::ResizeHorizontal,
            Action::Reorder { .. } => CursorIcon::Grabbing,
        });
        if !down {
            // A plain press on a reorder ring that didn't become a drag is a click on that layer:
            // the selection narrows to it, as a click on the canvas would. The press's modifiers
            // decide (letting Shift go before the release doesn't make it a plain click), and a
            // release away from where it pressed (outside the canvas, say) ends a drag, not a click.
            // A Shift-click marks or unmarks the layer instead, keeping the selection.
            let released = pos.is_some_and(|p| app.canvas.rect.contains(p) && p.distance(drag.start) < 3.0);
            let (clicked, toggled) = match &drag.action {
                Action::Reorder { source, .. } if !drag.moved && released => (drag.plain.then_some(*source), drag.mark.then_some(*source)),
                _ => (None, None),
            };
            let _ = app.session.commit_interaction();
            ctx.data_mut(|d| d.remove::<Drag>(drag_id()));
            if let Some(id) = clicked {
                app.session.set_selection(vec![id]);
            }
            if let Some(id) = toggled {
                toggle_mark(app, ctx, id);
            }
        } else {
            ctx.data_mut(|d| d.insert_temp(drag_id(), drag));
        }
        return true;
    }
    if !hovered || space || !available(app) {
        return false;
    }
    let Some(p) = pos else { return false };
    let ids = app.session.selection();
    if let Some(reorder) = reorder_layout(app, ctx, &ids) {
        for (id, _) in &reorder.slots {
            let shown = super::handle_doc(app).and_then(|doc| doc.world_bounds(*id));
            if shown.and_then(|b| ring(app, b)).is_some_and(|(center, r)| center.distance(p) <= r) {
                ctx.set_cursor_icon(CursorIcon::Grab);
                if ctx.input(|i| i.pointer.primary_pressed()) {
                    let source = *id;
                    // A marked ring drags every marked layer; an unmarked one drags its layer alone.
                    let marked = marked(app, ctx);
                    let marked = if marked.contains(&source) { marked } else { vec![] };
                    let shown = super::displayed_handle_doc(app)
                        .and_then(|doc| ReorderLayout::new(doc, &ids))
                        .filter(|shown| shown.slots.len() == reorder.slots.len())
                        .map_or_else(|| reorder.clone(), Arc::new);
                    start_drag(
                        app,
                        ctx,
                        ids,
                        p,
                        Action::Reorder { layout: reorder, source, marked, target: source, swap: false, shown, place: None },
                    );
                }
                return true;
            }
        }
    }
    if ctx.input(|i| i.modifiers.command) {
        return false;
    }
    spacing_hover(app, ctx, ids, p)
}

/// A spacing handle under the pointer at `p` sets the cursor, and a press on it starts a drag.
fn spacing_hover(app: &mut FigApp, ctx: &egui::Context, ids: Vec<NodeId>, p: Pos2) -> bool {
    for vertical in [false, true] {
        let Some(h) = shown_handles(app, ctx, vertical).into_iter().find(|h| h.hit.contains(p)) else { continue };
        ctx.set_cursor_icon(if vertical { CursorIcon::ResizeVertical } else { CursorIcon::ResizeHorizontal });
        if ctx.input(|i| i.pointer.primary_pressed()) {
            // Evenly spaced layers stay evenly spaced; otherwise (mixed gaps, or a cell narrower
            // than its column) only this gap changes.
            // Its value is the one as edited, where the pixels are behind.
            let between = |g: &&Gap| (g.before, g.after) == (h.gap.before, h.gap.after);
            let gap = gap_layout(app, ctx, vertical).iter().find(between).copied().unwrap_or(h.gap);
            let action = match even(app, ctx, vertical) {
                Some(even) => Action::Spacing { vertical, value: even, last_value: Some(even), between: None, gap },
                None => Action::Spacing { vertical, value: gap.value(), last_value: Some(gap.value()), between: Some((gap.before, gap.after)), gap },
            };
            start_drag(app, ctx, ids, p, action);
        }
        return true;
    }
    false
}

/// The pressed handle during a spacing drag, where its two layers are in `doc`: it stays with them and
/// shows their gap even when the gesture moves layers past one another.
fn active_handle(app: &FigApp, doc: &Document, vertical: bool, gap: Gap) -> Option<Handle> {
    let (a, b) = (doc.world_bounds(gap.before)?, doc.world_bounds(gap.after)?);
    // Across the axis too: an earlier drag can have taken the two to another row, ahead of the pixels.
    let ds = app.session.ds().ok()?;
    let shown = if std::ptr::eq(doc, &*ds.doc) { vec![] } else { gaps(doc, &ds.selection, vertical) };
    let cross = shown.iter().find(|g| (g.before, g.after) == (gap.before, gap.after)).map_or(gap.cross, |g| g.cross);
    let live = if vertical { Gap { end: a.y1, start: b.y0, cross, ..gap } } else { Gap { end: a.x1, start: b.x0, cross, ..gap } };
    // Shown even where it would be left out at rest: it is the one being dragged.
    handle(app, vertical, live).or_else(|| {
        let middle = (live.end + live.start) * 0.5;
        let c = (live.cross.0 + live.cross.1) * 0.5;
        let center = if vertical { app.to_screen(c, middle) } else { app.to_screen(middle, c) };
        Some(Handle { gap: live, center, hit: Rect::from_center_size(center, vec2(10.0, 10.0)), scale: 0.5 })
    })
}

pub fn draw(app: &FigApp, painter: &egui::Painter) {
    let ctx = painter.ctx();
    let drag = ctx.data(|d| d.get_temp::<Drag>(drag_id()));
    if !available(app) && drag.is_none() {
        return;
    }
    let Ok(ds) = app.session.ds() else { return };
    let hover = ctx.input(|i| i.pointer.hover_pos());
    // A drag's edits can be ahead of the pixels: draw the handles on the layers as shown.
    let doc = super::displayed_handle_doc(app).unwrap_or(&ds.doc);
    let Some(b) = bounds(doc, &ds.selection) else { return };
    let rect = Rect::from_two_pos(app.to_screen(b.x0, b.y0), app.to_screen(b.x1, b.y1)).expand(12.0);
    if drag.is_none() && !hover.is_some_and(|p| rect.contains(p)) {
        return;
    }
    let reorder = match drag.as_ref().map(|d| &d.action) {
        Some(Action::Reorder { layout, .. }) => Some(layout.clone()),
        Some(Action::Spacing { .. }) => None,
        None => reorder_layout(app, ctx, &ds.selection),
    };
    if let Some(layout) = reorder {
        let marked = marked(app, ctx);
        for (id, _) in &layout.slots {
            let Some((center, r)) = doc.world_bounds(*id).and_then(|b| ring(app, b)) else { continue };
            let hot = hover.is_some_and(|p| center.distance(p) <= r);
            let active = matches!(drag.as_ref().map(|d| &d.action), Some(Action::Reorder { source, .. }) if source == id);
            // Filled, not only coloured: a marked or dragged ring reads by its shape too.
            if active || marked.contains(id) {
                painter.circle_filled(center, 4.5, PINK);
            } else {
                painter.circle_stroke(center, 4.5, Stroke::new(if hot { 2.5 } else { 1.5 }, PINK));
            }
        }
    }
    if let Some(Drag { action: Action::Reorder { shown, place, .. }, moved: true, .. }) = &drag {
        if let Some((_, b)) = place.and_then(|i| shown.slots.get(i)) {
            let rect = on_screen(app, b).expand(3.0);
            painter.rect_stroke(
                rect,
                0,
                Stroke::new(2.0, crate::theme::accent_over(&crate::theme::Tokens::get(ctx), crate::theme::canvas_page(ctx))),
                egui::StrokeKind::Outside,
            );
        }
        return;
    }
    // While dragging, the pressed handle alone, with the layers it was pressed between.
    let shown: Vec<(bool, Handle)> = if let Some(Drag { action: Action::Spacing { vertical, gap, .. }, .. }) = &drag {
        active_handle(app, doc, *vertical, *gap).map(|h| (*vertical, h)).into_iter().collect()
    } else {
        [false, true].into_iter().flat_map(|v| shown_handles(app, ctx, v).into_iter().map(move |h| (v, h))).collect()
    };
    for (vertical, h) in shown {
        let hot = hover.is_some_and(|p| h.hit.contains(p)) || drag.is_some();
        let by = (if vertical { vec2(10.0, 0.0) } else { vec2(0.0, 10.0) }) * h.scale;
        painter.line_segment([h.center - by, h.center + by], Stroke::new(if hot { 3.0 } else { 2.0 }, PINK));
        if hot {
            let at = h.center + if vertical { vec2(18.0, 0.0) } else { vec2(0.0, -22.0) };
            pink_label(painter, widgets::fmt_num(h.gap.value()), at);
        }
    }
}

#[cfg(test)]
mod cache_tests {
    use super::*;
    use crate::NoServices;
    use figcraft_engine::Session;

    fn setup() -> (FigApp, egui::Context, Vec<NodeId>) {
        let mut session = Session::new();
        let mut ids = Vec::new();
        for x in [0, 80, 160] {
            ids.push(NodeId(session.execute("shape.rectangle", &json!({"x":x,"width":50,"height":50})).unwrap()["id"].as_u64().unwrap()));
        }
        session.execute("select.set", &json!({"ids":ids})).unwrap();
        (FigApp::new(session, Box::new(NoServices)), egui::Context::default(), ids)
    }

    #[test]
    fn layout_is_shared_within_a_frame_and_refreshed_after_a_document_edit() {
        let (mut app, ctx, ids) = setup();
        let mut cached = None;
        let mut output = ctx.run_ui(Default::default(), |_| {
            let first = layout(&app, &ctx, &ids);
            assert_eq!(first.horizontal.as_ref().unwrap().value, Some(30.0));
            assert!(Arc::ptr_eq(&first, &layout(&app, &ctx, &ids)));
            cached = Some(first);
        });
        output.textures_delta.clear();
        let mut output = ctx.run_ui(Default::default(), |_| {
            let first = layout(&app, &ctx, &ids);
            assert!(Arc::ptr_eq(cached.as_ref().unwrap(), &first), "unchanged frames reuse the calculation");
            app.set_props(&[ids[1]], json!({"x":90}));
            assert!(Arc::ptr_eq(&first, &layout(&app, &ctx, &ids)), "a mid-frame edit waits until the next frame");
        });
        output.textures_delta.clear();
        let mut output = ctx.run_ui(Default::default(), |_| {
            let next = layout(&app, &ctx, &ids);
            assert!(!Arc::ptr_eq(cached.as_ref().unwrap(), &next));
            assert_eq!(next.horizontal.as_ref().unwrap().value, None);
            assert!(Arc::ptr_eq(&next, &layout(&app, &ctx, &ids)));
        });
        output.textures_delta.clear();
    }

    #[test]
    fn duplicate_copies_the_marked_layer_in_line() {
        let (mut app, ctx, ids) = setup();
        let mut output = ctx.run_ui(Default::default(), |_| {
            assert!(!duplicate_marked(&mut app, &ctx), "nothing marked: a plain Duplicate");
            toggle_mark(&app, &ctx, ids[1]);
            assert!(duplicate_marked(&mut app, &ctx));
            let copy = app.session.selection()[0];
            let x = |id| app.session.doc().unwrap().world_bounds(id).unwrap().x0;
            assert_eq!([x(ids[1]), x(copy), x(ids[2])], [80.0, 160.0, 240.0]);
        });
        output.textures_delta.clear();
    }

    #[test]
    fn marks_without_a_place_in_line_leave_duplicate_as_it_was() {
        let (mut app, ctx, ids) = setup();
        let mut output = ctx.run_ui(Default::default(), |_| {
            toggle_mark(&app, &ctx, ids[1]);
            // The gaps are uneven now; the mark still stands with the same selection.
            app.set_props(&[ids[2]], json!({"x":200}));
            assert!(!duplicate_marked(&mut app, &ctx), "a plain Duplicate goes ahead");
            assert_eq!(app.session.selection(), ids);
        });
        output.textures_delta.clear();
    }

    #[test]
    fn a_selection_or_document_switch_invalidates_the_layout() {
        let (mut app, ctx, ids) = setup();
        let mut output = ctx.run_ui(Default::default(), |_| {
            let all = layout(&app, &ctx, &ids);
            let subset = layout(&app, &ctx, &ids[..2]);
            assert!(!Arc::ptr_eq(&all, &subset));
            assert_eq!(subset.horizontal.as_ref().unwrap().tracks.len(), 2);
            app.session.execute("file.new", &json!({})).unwrap();
            let other = layout(&app, &ctx, &ids[..2]);
            assert!(!Arc::ptr_eq(&subset, &other));
            assert!(other.horizontal.is_none() && other.vertical.is_none());
        });
        output.textures_delta.clear();
    }
}
