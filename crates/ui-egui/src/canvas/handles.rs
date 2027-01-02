//! On-canvas editing handles that sit above the pointer tools: gradient handles (while a
//! gradient fill is open in the colour picker), image crop handles (while a Crop-mode image
//! fill is open), progressive blur handles (while a progressive blur's settings are open) and
//! auto layout padding/gap handles (item gaps, wrapped row gaps, grid column
//! and row gaps, with the grid's tracks outlined).

use egui::{Align2, Color32, CornerRadius, Id, Pos2, Rect, Shape, Stroke, StrokeKind, pos2, vec2};
use figcraft_color::{ImagePaint, ImageScaleMode, Paint, PaintKind};
use figcraft_doc::{Blur, ContentAlign, Document, Effect, LayoutMode, NodeId};
use figcraft_geom::Point;
use serde_json::json;

use crate::colorpicker::PickerTarget;
use crate::theme::semibold;
use crate::{FigApp, RightTab};

pub(crate) const PINK: Color32 = Color32::from_rgb(0xF2, 0x48, 0x8C);

/// The outline of a progressive blur's filled end: heavier than its hollow start's.
const BLUR_END_EDGE: f32 = 2.5;

pub(crate) fn pink_label(painter: &egui::Painter, label: String, center: Pos2) {
    let galley = painter.layout_no_wrap(label, semibold(10.0), Color32::WHITE);
    let rect = Rect::from_center_size(center, galley.size() + vec2(8.0, 4.0));
    painter.rect_filled(rect, CornerRadius::same(3), PINK);
    painter.galley(rect.min + vec2(4.0, 2.0), galley, Color32::WHITE);
}

#[derive(Clone, Debug)]
enum Drag {
    /// Gradient handle 0 = from, 1 = to, 2 = width; 3 + i = stop `i` (slides along the line).
    Gradient { id: NodeId, fills: bool, index: usize, which: usize },
    /// Padding side 0 top, 1 right, 2 bottom, 3 left.
    Padding { id: NodeId, side: usize, start: Pos2, value: f64 },
    /// A gap band: `key` is the prop it edits (`gap` or `crossGap`), `vertical` the drag axis.
    Gap { id: NodeId, start: Pos2, value: f64, vertical: bool, key: &'static str },
    /// Progressive blur of effect `index`: 0 = start point, 1 = end point.
    Blur { id: NodeId, index: usize, which: usize },
    /// Image crop: corner 0..4 (tl, tr, br, bl) scales about the opposite corner, 4 moves.
    Crop { id: NodeId, fills: bool, index: usize, which: usize, start: (f64, f64), rect: (f64, f64, f64, f64) },
}

/// The Crop-mode image being edited: (node, fills, index, paint, image rect in the unit box).
pub(crate) type UnitRect = (f64, f64, f64, f64);

/// The paint list a picker paint at an index belongs to on layer `n`, as the Fill section and the
/// colour picker list it: the selected regions' own fills while regions of it are selected in
/// vector edit mode (#1875); else, for fills, a text's characters' shared fills (`character_fills`:
/// the layer's own when the characters have none, #1856), or the layer's strokes. None when those
/// regions' or characters' fills differ. Writes go through `fill.set`, which edits the selected
/// regions or moves the characters' list to the layer first, so the handles read and write the
/// same paint.
fn edited_list(app: &FigApp, n: &figcraft_doc::Node, fills: bool) -> Option<Vec<Paint>> {
    if fills && let Some(regions) = figcraft_engine::vectoredit::selected_region_fills(&app.session, n.id) {
        return regions;
    }
    if fills { figcraft_engine::cmd::lists::character_fills(n) } else { Some(n.strokes.clone()) }
}

/// The layer, whether the paint is a fill, its index, the image paint and its upright crop.
type CropTarget = (NodeId, bool, usize, ImagePaint, UnitRect);

/// The paint open in the colour picker, else the image fill in crop mode (while its layer is the
/// selection).
fn crop_target(app: &FigApp, doc: &Document) -> Option<CropTarget> {
    let (id, fills, index) = match (&app.ui.picker, app.ui.crop) {
        (Some(PickerTarget::Paint { fills, index, ids }), _) => match ids.as_slice() {
            [id] => (*id, *fills, *index),
            _ => return None,
        },
        (None, Some((id, index))) if app.session.selection() == [id] => (id, true, index),
        _ => return None,
    };
    let n = doc.node(id)?;
    let list = edited_list(app, n, fills)?;
    let PaintKind::Image(img) = &list.get(index)?.kind else { return None };
    if img.scale_mode != ImageScaleMode::Crop {
        return None;
    }
    let data = doc.images.get(&img.image)?;
    let crop = img.effective_crop(f64::from(data.width), f64::from(data.height), n.width, n.height);
    // The handles edit an upright crop only; `image.crop` refuses a turned or mirrored one.
    if !ImagePaint::is_upright(crop) {
        return None;
    }
    Some((id, fills, index, img.clone(), ImagePaint::crop_rect(crop)))
}

/// The corners of a crop, clockwise from the top left as the handles are numbered.
fn rect_corners((x0, y0, x1, y1): UnitRect) -> [(f64, f64); 4] {
    [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
}

/// The [`crop_target`] in the document as edited, which the handles act on.
fn live_crop_target(app: &FigApp) -> Option<CropTarget> {
    crop_target(app, app.session.doc().ok()?)
}

/// The [`crop_target`] as displayed, which a drag's edits can be ahead of, and the document it is
/// in: the document as edited when the one displayed doesn't crop the image yet.
fn shown_crop_target(app: &FigApp) -> Option<(&Document, CropTarget)> {
    [super::handle_doc(app), app.session.doc().ok()].into_iter().flatten().find_map(|doc| Some((doc, crop_target(app, doc)?)))
}

/// Crop mode's image (none outside it): its layer, the image's rectangle in the layer's unit box,
/// and the screen box around the layer and the image, which crop mode's bar keeps clear of.
pub(crate) fn crop_mode_image(app: &FigApp) -> Option<(NodeId, UnitRect, Rect)> {
    if app.ui.crop.is_none() || app.ui.picker.is_some() {
        return None;
    }
    let (id, _, _, _, r) = live_crop_target(app)?;
    let (doc, (_, _, _, _, shown)) = shown_crop_target(app)?;
    let corners = [crop_corners(app, doc, id, shown)?, crop_corners(app, doc, id, (0.0, 0.0, 1.0, 1.0))?];
    Some((id, r, Rect::from_points(corners.as_flattened())))
}

fn crop_corners(app: &FigApp, doc: &Document, id: NodeId, r: (f64, f64, f64, f64)) -> Option<[Pos2; 4]> {
    Some([
        unit_on_screen(app, doc, id, (r.0, r.1))?,
        unit_on_screen(app, doc, id, (r.2, r.1))?,
        unit_on_screen(app, doc, id, (r.2, r.3))?,
        unit_on_screen(app, doc, id, (r.0, r.3))?,
    ])
}

/// How opaque the image shows outside the layer in crop mode (premultiplied white tint).
const GHOST_ALPHA: u8 = 115;
/// The longest side of the crop overlay's texture: the dimmed part needs no more.
const GHOST_MAX_SIDE: usize = 2048;

/// The image paint's texture for the crop overlay and the image's own size: uploaded once (from
/// the renderer's decoded copy, at most [`GHOST_MAX_SIDE`] a side) and kept while the same image,
/// adjustments and colour profile are cropped.
fn ghost_texture(ctx: &egui::Context, doc: &figcraft_doc::Document, img: &ImagePaint) -> Option<(egui::TextureId, f64, f64)> {
    type Entry = std::sync::Arc<(String, figcraft_color::ImageFilters, figcraft_color::ColorProfile, egui::TextureHandle, f64, f64)>;
    let (hash, filters) = doc.rendered_image(img);
    let id = Id::unique("figcraft_crop_ghost");
    if let Some(e) = ctx.data(|d| d.get_temp::<Entry>(id))
        && e.0 == hash
        && e.1 == *filters
        && e.2 == doc.color_profile
    {
        return Some((e.3.id(), e.4, e.5));
    }
    let pm = figcraft_render::images::get(hash, doc.images.get(hash), filters, doc.color_profile)?;
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let step = w.max(h).div_ceil(GHOST_MAX_SIDE).max(1);
    let (tw, th) = (w.div_ceil(step), h.div_ceil(step));
    let data = pm.data();
    let mut px = Vec::with_capacity(tw * th * 4);
    for y in (0..h).step_by(step) {
        for x in (0..w).step_by(step) {
            let i = (y * w + x) * 4;
            px.extend_from_slice(data.get(i..i + 4)?);
        }
    }
    let tex = ctx.load_texture("crop-ghost", egui::ColorImage::from_rgba_premultiplied([tw, th], &px), egui::TextureOptions::LINEAR);
    let tid = tex.id();
    let e: Entry = std::sync::Arc::new((hash.to_owned(), *filters, doc.color_profile, tex, w as f64, h as f64));
    ctx.data_mut(|d| d.insert_temp(id, e));
    Some((tid, w as f64, h as f64))
}

/// The image outside the layer's box, dimmed, so cropping shows what it cuts away. `r` is the
/// image's rectangle in the layer's unit box: the bands of it outside 0..1 are drawn.
fn crop_ghost(app: &FigApp, painter: &egui::Painter, doc: &Document, id: NodeId, img: &ImagePaint, r: UnitRect) {
    // Only an axis-aligned crop has a rectangle in the unit box (as the crop handles assume).
    if img.crop.is_some_and(|m| m[1] != 0.0 || m[2] != 0.0) {
        return;
    }
    let Some(n) = doc.node(id) else { return };
    let Some((tex, iw, ih)) = ghost_texture(painter.ctx(), doc, img) else { return };
    let (w, h) = (n.width.max(1e-9), n.height.max(1e-9));
    // Unit box → image pixels → texture coordinates.
    let t = figcraft_render::paint::image_transform(img, iw, ih, w, h);
    let to_image = figcraft_geom::Affine::new([t.sx, t.ky, t.kx, t.sy, t.tx, t.ty].map(f64::from)).inverse();
    if !to_image.as_coeffs().iter().all(|c| c.is_finite()) {
        return;
    }
    let uv = |u: f64, v: f64| {
        let p = to_image * Point::new(u * w, v * h);
        pos2((p.x / iw) as f32, (p.y / ih) as f32)
    };
    let (x0, y0, x1, y1) = (r.0.min(r.2), r.1.min(r.3), r.0.max(r.2), r.1.max(r.3));
    let (cy0, cy1) = (y0.max(0.0), y1.min(1.0));
    let bands = [(x0, y0, x1, y1.min(0.0)), (x0, y0.max(1.0), x1, y1), (x0, cy0, x1.min(0.0), cy1), (x0.max(1.0), cy0, x1, cy1)];
    let tint = Color32::from_white_alpha(GHOST_ALPHA);
    let mut mesh = egui::Mesh::with_texture(tex);
    for (bx0, by0, bx1, by1) in bands.into_iter().filter(|b| b.2 - b.0 > 1e-9 && b.3 - b.1 > 1e-9) {
        let base = mesh.vertices.len() as u32;
        for (u, v) in [(bx0, by0), (bx1, by0), (bx1, by1), (bx0, by1)] {
            let Some(pos) = unit_on_screen(app, doc, id, (u, v)) else { return };
            mesh.vertices.push(egui::epaint::Vertex { pos, uv: uv(u, v), color: tint });
        }
        mesh.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    if !mesh.indices.is_empty() {
        painter.add(Shape::mesh(mesh));
    }
}

/// Crop mode's marks on the layer's box, heavier than the selection's square handles (hidden in
/// crop mode): L-shaped brackets at the corners and short bars across the middle of each edge,
/// in the selection colour.
fn crop_marks(app: &FigApp, painter: &egui::Painter, doc: &Document, id: NodeId) {
    let Some(b) = crop_corners(app, doc, id, (0.0, 0.0, 1.0, 1.0)) else { return };
    const WIDTH: f32 = 5.0;
    let (halo, mark) = (Stroke::new(WIDTH + 2.0, Color32::from_black_alpha(50)), Stroke::new(WIDTH, crate::theme::canvas_accent(painter.ctx())));
    let draw = |pts: Vec<Pos2>| {
        painter.add(Shape::line(pts.clone(), halo));
        painter.add(Shape::line(pts, mark));
    };
    for i in 0..4 {
        let (Some(p), Some(prev), Some(next)) = (b.get(i), b.get((i + 3) % 4), b.get((i + 1) % 4)) else { continue };
        let (to_prev, to_next) = ((*prev - *p).normalized(), (*next - *p).normalized());
        // Inside the box, flush with its edges: along one edge is inward from the other.
        let at = *p + (to_prev + to_next) * (WIDTH / 2.0);
        let leg = |dir: egui::Vec2, len: f32| at + dir * 22.0_f32.min(len / 3.0);
        draw(vec![leg(to_prev, (*prev - *p).length()), at, leg(to_next, (*next - *p).length())]);
        let len = (*next - *p).length();
        let mid = *p + (*next - *p) * 0.5 + to_prev * (WIDTH / 2.0);
        let half = to_next * 12.0_f32.min(len / 6.0);
        draw(vec![mid - half, mid + half]);
    }
}

/// Whether screen point `pos` is on a resize handle (a corner or an edge) of the selection's box.
fn on_resize_handle(app: &FigApp, pos: Pos2) -> bool {
    let Ok(ds) = app.session.ds() else { return false };
    // Where they show, as the tool that gets the press takes them.
    let Some(doc) = super::handle_doc(app) else { return false };
    let handle = figcraft_engine::tools::handle_at(doc, &ds.selection, app.to_page(pos), ds.view.zoom);
    matches!(handle, Some(figcraft_engine::tools::Handle::Corner(_) | figcraft_engine::tools::Handle::Edge(_)))
}

/// Stable egui id for handle dragging.
fn drag_id() -> Id {
    Id::unique("figcraft_handle_drag")
}

/// Whether a gradient handle or stop on the canvas is being dragged, the press that starts it
/// included: those are the open colour picker's own controls, so the picker stays through the drag
/// instead of taking the press for one outside it (#1852).
pub fn gradient_dragging(ctx: &egui::Context) -> bool {
    matches!(ctx.data(|d| d.get_temp::<Drag>(drag_id())), Some(Drag::Gradient { .. }))
}

/// Whether the open image fill's crop (its handles, or a drag on the image) is being dragged, the
/// press that starts it included: the open colour picker holds that paint in Crop mode, so the
/// press is its own control, not one outside it that would close it and commit the drag (#2307).
/// So is a press on the layer's own resize handles, which crop it as they do in crop mode (#3347).
pub fn crop_dragging(app: &FigApp, ctx: &egui::Context) -> bool {
    matches!(ctx.data(|d| d.get_temp::<Drag>(drag_id())), Some(Drag::Crop { .. }))
        || (app.canvas.crop_resize && ctx.input(|i| i.pointer.primary_down()))
}

/// Whether a padding, gap or image crop handle is being dragged.
pub(super) fn layout_or_crop_dragging(ctx: &egui::Context) -> bool {
    matches!(ctx.data(|d| d.get_temp::<Drag>(drag_id())), Some(Drag::Padding { .. } | Drag::Gap { .. } | Drag::Crop { .. }))
}

/// Whether the canvas shows the crop handles of the Crop image paint open in the colour picker,
/// outside crop mode (Crop chosen in the picker, or a double-click on an image layer): Enter
/// finishes that crop as it does crop mode, closing the picker (#3347).
pub fn picker_cropping(app: &FigApp) -> bool {
    app.ui.picker.is_some() && app.ui.crop.is_none() && live_crop_target(app).is_some()
}

/// Whether the document has a gesture open: a handle drag edits only inside its own.
fn gesture_open(app: &FigApp) -> bool {
    app.session.ds().is_ok_and(|d| d.interaction.is_some())
}

/// A handle drag whose button went up wherever the pointer was (off the canvas, over a panel, the
/// colour picker or a ruler, outside the window) ends as a release on the handle would: the edit
/// commits now, instead of waiting, uncommitted, to move the handle to wherever the pointer next
/// presses. So does one whose gesture Escape or Undo closed under the held button: it stops there
/// rather than editing on with no gesture open, an undo step a frame. True when a drag ended.
pub fn end_released_drag(app: &mut FigApp, ctx: &egui::Context) -> bool {
    // A press on the layer's resize handles under the crop handles is over once its button is up
    // and the tool had its release, wherever it went up.
    if !ctx.input(|i| i.pointer.primary_down()) && !app.canvas.dragging {
        app.canvas.crop_resize = false;
    }
    let stashed = ctx.data(|d| d.get_temp::<Drag>(drag_id())).is_some();
    if !stashed || (ctx.input(|i| i.pointer.primary_down()) && gesture_open(app)) {
        return false;
    }
    let _ = app.session.commit_interaction();
    ctx.data_mut(|d| d.remove::<Drag>(drag_id()));
    true
}

/// The gradient being edited (single node, picker open on a gradient paint).
fn gradient_target(app: &FigApp) -> Option<(NodeId, bool, usize, figcraft_color::Gradient)> {
    let Some(PickerTarget::Paint { fills, index, ids }) = &app.ui.picker else { return None };
    let id = *ids.first()?;
    if ids.len() != 1 {
        return None;
    }
    let n = app.session.doc().ok()?.node(id)?;
    let list = edited_list(app, n, *fills)?;
    match &list.get(*index)?.kind {
        PaintKind::Gradient(g) => Some((id, *fills, *index, g.clone())),
        _ => None,
    }
}

/// The progressive blur being edited: a single selected layer's first visible progressive blur
/// whose settings are open in the Design panel (layer index, effect).
fn blur_target(app: &FigApp, ctx: &egui::Context) -> Option<(NodeId, usize, Effect)> {
    if app.ui.right_tab != RightTab::Design {
        return None;
    }
    let sel = app.session.selection();
    let [id] = sel.as_slice() else { return None };
    let n = app.session.doc().ok()?.node(*id)?;
    let (i, e) =
        n.effects.iter().enumerate().find(|(i, e)| e.visible && e.blur().is_some_and(Blur::is_progressive) && crate::right::effect_open(ctx, *i))?;
    Some((*id, i, e.clone()))
}

/// A progressive blur's start and end points on screen.
fn blur_points(app: &FigApp, id: NodeId, e: &Effect) -> Option<[Pos2; 2]> {
    let b = e.blur()?.sanitized();
    Some([unit_to_screen(app, id, b.start)?, unit_to_screen(app, id, b.end)?])
}

/// Where `p` projects onto segment a→b: (t in 0..1, distance in points).
fn line_param(a: Pos2, b: Pos2, p: Pos2) -> Option<(f64, f32)> {
    let ab = b - a;
    let len2 = ab.length_sq();
    if len2 < 1e-6 {
        return None;
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    Some((f64::from(t), (a + ab * t - p).length()))
}

fn set_gradient(app: &mut FigApp, id: NodeId, fills: bool, index: usize, g: figcraft_color::Gradient) {
    let Some(n) = app.session.doc().ok().and_then(|d| d.node(id)).cloned() else { return };
    let Some(list) = edited_list(app, &n, fills) else { return };
    let Some(mut paint) = list.get(index).cloned() else { return };
    paint.kind = PaintKind::Gradient(g);
    let cmd = if fills { "fill.set" } else { "stroke.set" };
    let _ = app.session.execute(cmd, &json!({"ids": [id], "index": index, "paint": paint}));
}

/// Delete/Backspace while a gradient is open: remove its selected stop (two always stay).
pub fn remove_selected_stop(app: &mut FigApp, ctx: &egui::Context) -> bool {
    let Some((id, fills, index, mut g)) = gradient_target(app) else { return false };
    let sel: usize = ctx.data(|d| d.get_temp(crate::colorpicker::stop_id())).unwrap_or(0);
    if g.stops.len() <= 2 || sel >= g.stops.len() {
        return g.stops.len() <= 2;
    }
    g.stops.remove(sel);
    ctx.data_mut(|d| d.insert_temp(crate::colorpicker::stop_id(), sel.saturating_sub(1)));
    let _ = app.session.begin_interaction("Remove gradient stop");
    set_gradient(app, id, fills, index, g);
    let _ = app.session.commit_interaction();
    true
}

fn unit_to_screen(app: &FigApp, id: NodeId, u: (f64, f64)) -> Option<Pos2> {
    unit_on_screen(app, app.session.doc().ok()?, id, u)
}

/// [`unit_to_screen`] with the layer as it is in `doc`.
fn unit_on_screen(app: &FigApp, doc: &Document, id: NodeId, u: (f64, f64)) -> Option<Pos2> {
    let n = doc.node(id)?;
    let side = figcraft_render::paint::paint_side;
    let p = doc.world_transform(id) * Point::new(u.0 * side(n.width), u.1 * side(n.height));
    Some(app.to_screen(p.x, p.y))
}

fn screen_to_unit(app: &FigApp, id: NodeId, s: Pos2) -> Option<(f64, f64)> {
    unit_from_screen(app, app.session.doc().ok()?, id, s)
}

/// [`screen_to_unit`] with the layer as it is in `doc`.
fn unit_from_screen(app: &FigApp, doc: &Document, id: NodeId, s: Pos2) -> Option<(f64, f64)> {
    let n = doc.node(id)?;
    let p = app.to_page(s);
    let l = doc.world_transform(id).inverse() * p;
    let side = figcraft_render::paint::paint_side;
    Some((l.x / side(n.width), l.y / side(n.height)))
}

/// A gap band between auto layout items (screen space): the prop it edits, its value and the
/// drag axis.
#[derive(Clone, Copy)]
struct GapZone {
    rect: Rect,
    key: &'static str,
    value: f64,
    vertical: bool,
    /// The items beside it, of a grid's tracks their numbers: which gap this is, whatever others the
    /// layout has.
    between: (GapSide, GapSide),
}

#[derive(Clone, Copy, PartialEq)]
enum GapSide {
    Item(NodeId),
    Track(usize),
}

/// Auto layout zones of a single selected AL frame, in screen space.
struct Zones {
    id: NodeId,
    /// The frame's own box.
    frame: Rect,
    /// Padding bands: (side, rect, value).
    bands: Vec<(usize, Rect, f64)>,
    /// Every gap, those too narrow to show included.
    gaps: Vec<GapZone>,
    /// Grid frames: the track boundaries to outline (screen-space segments).
    tracks: Vec<[Pos2; 2]>,
}

/// Below this many screen pixels on its shorter side, a frame shows no padding or gap handles:
/// they would cover the layer, and its own resize handles take the room.
const HANDLES_HIDE_BELOW: f32 = 24.0;
/// From this many screen pixels on its shorter side, a frame's padding grips are full size; below
/// it they shrink with the frame on screen, down to half size.
const HANDLES_FULL_FROM: f32 = 48.0;

/// The size of the padding grips (1 = full) for a frame whose box is `frame` on screen, or None
/// where the frame is too small on screen to show padding and gap handles. The frame's size on
/// screen follows the zoom: zooming out shrinks the grips, then hides them.
fn handle_scale(frame: Rect) -> Option<f32> {
    grip_scale(frame.width().min(frame.height()))
}

/// The size of a spacing grip (1 = full) beside layers `extent` screen pixels across, or None
/// where that is too small to show one: full size from [`HANDLES_FULL_FROM`], down to half size,
/// hidden below [`HANDLES_HIDE_BELOW`]. Shared by the auto layout padding grips and the smart
/// selection's spacing handles.
pub(crate) fn grip_scale(extent: f32) -> Option<f32> {
    (extent >= HANDLES_HIDE_BELOW).then(|| (extent / HANDLES_FULL_FROM).clamp(0.5, 1.0))
}

/// The selected auto layout frame's zones as displayed and the size of its grips, when it shows them.
fn shown_zones(app: &FigApp) -> Option<(Zones, f32)> {
    let mut z = zones_in(app, super::handle_doc(app)?)?;
    z.gaps.retain(|g| g.rect.width() > 0.5 && g.rect.height() > 0.5);
    let scale = handle_scale(z.frame)?;
    Some((z, scale))
}

/// Screen-space grip targets at grip size `scale`. Opposite grips stay at least 20 pixels (at full
/// size) apart, moving outward from their midpoint only when needed: small frames must not merge
/// them into one indistinguishable target. Bands keep their actual padding geometry.
fn padding_handles(bands: &[(usize, Rect, f64)], scale: f32) -> Vec<(usize, Rect, f64)> {
    let apart = 20.0 * scale;
    bands
        .iter()
        .map(|&(side, band, value)| {
            let mut center = band.center();
            if let Some((_, opposite, _)) = bands.iter().find(|(s, _, _)| *s == (side + 2) % 4) {
                let (axis, other) = if side.is_multiple_of(2) { (&mut center.y, opposite.center().y) } else { (&mut center.x, opposite.center().x) };
                if (*axis - other).abs() < apart {
                    *axis = (*axis + other) / 2.0 + if matches!(side, 0 | 3) { -apart / 2.0 } else { apart / 2.0 };
                }
            }
            let size = if side.is_multiple_of(2) { vec2(20.0, 12.0) } else { vec2(12.0, 20.0) };
            (side, Rect::from_center_size(center, size * scale), value)
        })
        .collect()
}

/// The painted grip inside a padding handle's target.
fn padding_grip(side: usize, handle: Rect, scale: f32) -> Rect {
    let size = if side.is_multiple_of(2) { vec2(16.0, 4.0) } else { vec2(4.0, 16.0) };
    Rect::from_center_size(handle.center(), size * scale)
}

/// Resolve overlapping targets by distance to the visible grip, shared by hover and press.
/// Iteration order alone can let an earlier target steal clicks on a later grip's painted bar.
fn padding_at(handles: &[(usize, Rect, f64)], pos: Pos2) -> Option<(usize, Rect, f64)> {
    handles
        .iter()
        .filter(|(_, rect, _)| rect.contains(pos))
        .min_by(|(_, a, _), (_, b, _)| a.center().distance_sq(pos).total_cmp(&b.center().distance_sq(pos)))
        .copied()
}

/// Alt links opposing sides, Alt+Shift all four; Shift alone snaps instead (see `dragged_value`).
/// Painting and editing share this rule so the highlighted sides are exactly those that change.
fn padding_affects(side: usize, candidate: usize, modifiers: egui::Modifiers) -> bool {
    candidate == side || (modifiers.alt && (modifiers.shift || candidate == (side + 2) % 4))
}

/// A dragged padding or gap value: whole pixels, or multiples of the big nudge when `snap`.
fn dragged_value(app: &FigApp, value: f64, delta: f64, snap: bool) -> f64 {
    let step = if snap { app.session.prefs.nudge_big } else { 1.0 };
    (((value + delta) / step).round() * step).max(0.0)
}

/// What a drag of the gap `shown` goes on from: its value as edited in `live`. Where items wrapped
/// anew since, its two may no longer be side by side: then the frame's set gap, or, when that is
/// auto, the distance shown, as no gap now there is this one.
fn edited_gap(app: &FigApp, live: &Zones, shown: &GapZone) -> f64 {
    if let Some(now) = live.gaps.iter().find(|g| g.key == shown.key && g.between == shown.between) {
        return now.value;
    }
    let layout = app.session.doc().ok().and_then(|doc| doc.node(live.id)).and_then(|n| n.layout.as_ref());
    match layout {
        Some(l) if shown.key == "crossGap" && l.content_align != ContentAlign::SpaceBetween => l.cross_gap,
        Some(l) if shown.key == "gap" && !l.main_align.is_auto_gap() => l.gap,
        _ => shown.value,
    }
}

fn zones_in(app: &FigApp, doc: &Document) -> Option<Zones> {
    let ds = app.session.ds().ok()?;
    if ds.selection.len() != 1 || ds.text_edit.is_some() || ds.vector_edit.is_some() {
        return None;
    }
    let id = *ds.selection.first()?;
    let n = doc.node(id)?;
    let al = n.layout.as_ref()?;
    // Only for unrotated frames (axis-aligned bands).
    let w = doc.world_transform(id);
    if figcraft_geom::rotation_degrees(w).abs() > 0.01 {
        return None;
    }
    let to = |x: f64, y: f64| {
        let p = w * Point::new(x, y);
        app.to_screen(p.x, p.y)
    };
    let band = |x0: f64, y0: f64, x1: f64, y1: f64| Rect::from_two_pos(to(x0, y0), to(x1, y1));
    let [pt, pr, pb, pl] = al.padding.map(|v| if v.is_finite() { v.max(0.0) } else { 0.0 });
    let (it, ir, ib, il) = figcraft_layout::insets(n, al);
    let (fw, fh) = (n.width, n.height);
    // Padding starts at the inside edge of an included stroke, as the layout's content does.
    // The bands exclude the stroke itself so their labels and drags still edit only padding.
    let (left, top, right, bottom) = (il - pl, it - pt, fw - ir + pr, fh - ib + pb);
    let bands = vec![
        (0, band(left, top, right, top + pt.max(4.0)), pt),
        (1, band(right - pr.max(4.0), top, right, bottom), pr),
        (2, band(left, bottom - pb.max(4.0), right, bottom), pb),
        (3, band(left, top, left + pl.max(4.0), bottom), pl),
    ];
    // An auto gap shows (and is dragged from) the distance the layout gives it; the drag makes it a
    // fixed gap again, as typing one does.
    let (auto_main, auto_cross) =
        (al.main_align.is_auto_gap() && al.mode != LayoutMode::Grid, al.wrap && al.content_align == ContentAlign::SpaceBetween);
    let main = |rect: Rect, vertical: bool, dist: f64, between: (GapSide, GapSide)| {
        let value = if auto_main { dist } else { al.gap };
        GapZone { rect, key: "gap", value, vertical, between }
    };
    let cross = |rect: Rect, vertical: bool, dist: f64, between: (GapSide, GapSide)| {
        let value = if auto_cross { dist } else { al.cross_gap };
        GapZone { rect, key: "crossGap", value, vertical, between }
    };
    let mut gaps = Vec::new();
    let mut tracks = Vec::new();
    if let Some(g) = figcraft_layout::grid_geometry(doc, id) {
        // Grid: bands between columns (column gap) and between rows (row gap), and the tracks.
        let (top, bottom) = (g.rows.first().map(|r| r.0).unwrap_or(it), g.rows.last().map(|r| r.1).unwrap_or(fh - ib));
        let (left, right) = (g.columns.first().map(|c| c.0).unwrap_or(il), g.columns.last().map(|c| c.1).unwrap_or(fw - ir));
        let tracks_beside = |i: usize| (GapSide::Track(i), GapSide::Track(i + 1));
        for (i, pair) in g.columns.windows(2).enumerate() {
            if let [a, b] = pair {
                gaps.push(main(band(a.1, top, b.0, bottom), false, al.gap, tracks_beside(i)));
            }
        }
        for (i, pair) in g.rows.windows(2).enumerate() {
            if let [a, b] = pair {
                gaps.push(cross(band(left, a.1, right, b.0), true, al.cross_gap, tracks_beside(i)));
            }
        }
        for c in &g.columns {
            tracks.push([to(c.0, top), to(c.0, bottom)]);
            tracks.push([to(c.1, top), to(c.1, bottom)]);
        }
        for r in &g.rows {
            tracks.push([to(left, r.0), to(right, r.0)]);
            tracks.push([to(left, r.1), to(right, r.1)]);
        }
    } else {
        // Worked out along x: a vertical flow is a horizontal one turned on its side (`flip`
        // swaps the axes, `fband` swaps them back).
        let vertical = al.mode == LayoutMode::Vertical;
        let flip = |r: figcraft_geom::Rect| if vertical { figcraft_geom::Rect::new(r.y0, r.x0, r.y1, r.x1) } else { r };
        let fband = |x0: f64, y0: f64, x1: f64, y1: f64| if vertical { band(y0, x0, y1, x1) } else { band(x0, y0, x1, y1) };
        // Main-axis length and padding, cross-axis length and padding.
        let (mw, mp0, mp1, cw, cp0, cp1) = if vertical { (fh, it, ib, fw, il, ir) } else { (fw, il, ir, fh, it, ib) };
        let boxes: Vec<(NodeId, figcraft_geom::Rect)> = figcraft_layout::flow_children(doc, id)
            .into_iter()
            .filter_map(|c| doc.node(c))
            .map(|c| (c.id, flip(figcraft_geom::transform_rect_bbox(c.transform, c.local_rect()))))
            .collect();
        // Lines: a wrapped item starts before the end of the previous one.
        let mut lines: Vec<Vec<(NodeId, figcraft_geom::Rect)>> = Vec::new();
        for b in boxes {
            match lines.last_mut() {
                Some(line) if !al.wrap || line.last().is_some_and(|a| b.1.x0 >= a.1.x1 - 1e-6) => line.push(b),
                _ => lines.push(vec![b]),
            }
        }
        let span = |line: &[(NodeId, figcraft_geom::Rect)]| {
            line.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(a, b), (_, r)| (a.min(r.y0), b.max(r.y1)))
        };
        for line in &lines {
            let (y0, y1) = if al.wrap { span(line) } else { (cp0, cw - cp1) };
            for pair in line.windows(2) {
                if let [(before, ra), (after, rb)] = pair {
                    let between = (GapSide::Item(*before), GapSide::Item(*after));
                    gaps.push(main(fband(ra.x1, y0, rb.x0, y1), vertical, rb.x0 - ra.x1, between));
                }
            }
        }
        for pair in lines.windows(2) {
            if let [a, b] = pair
                && let (Some((before, _)), Some((after, _))) = (a.last(), b.first())
            {
                let between = (GapSide::Item(*before), GapSide::Item(*after));
                gaps.push(cross(fband(mp0, span(a).1, mw - mp1, span(b).0), !vertical, span(b).0 - span(a).1, between));
            }
        }
    }
    Some(Zones { id, frame: band(0.0, 0.0, fw, fh), bands, gaps, tracks })
}

/// The gradient's line, stops and end handles on the canvas.
fn draw_gradient(app: &FigApp, painter: &egui::Painter, id: NodeId, g: &figcraft_color::Gradient) {
    let (Some(a), Some(b), Some(c)) = (unit_to_screen(app, id, g.from), unit_to_screen(app, id, g.to), unit_to_screen(app, id, g.width)) else {
        return;
    };
    painter.line_segment([a, b], Stroke::new(2.0, Color32::WHITE));
    painter.line_segment([a, b], Stroke::new(1.0, Color32::from_black_alpha(120)));
    if g.kind != figcraft_color::GradientKind::Linear {
        painter.add(Shape::dashed_line(&[a, c], Stroke::new(1.0, Color32::WHITE), 4.0, 3.0));
    }
    let selected: usize = painter.ctx().data(|d| d.get_temp(crate::colorpicker::stop_id())).unwrap_or(0);
    for (i, s) in g.stops.iter().enumerate() {
        let p = a + (b - a) * s.position;
        let r = Rect::from_center_size(p, vec2(12.0, 12.0));
        painter.rect_filled(r, CornerRadius::same(2), crate::theme::doc_c32(painter.ctx(), s.color.with_alpha(1.0)));
        painter.rect_stroke(r, CornerRadius::same(2), Stroke::new(2.0, Color32::WHITE), StrokeKind::Outside);
        if i == selected {
            painter.rect_stroke(
                r.expand(2.0),
                CornerRadius::same(3),
                Stroke::new(1.5, crate::theme::canvas_accent(painter.ctx())),
                StrokeKind::Outside,
            );
        }
    }
    for (i, p) in [a, b, c].iter().enumerate() {
        if i == 2 && g.kind == figcraft_color::GradientKind::Linear {
            continue;
        }
        painter.circle_filled(*p, 5.0, Color32::WHITE);
        painter.circle_stroke(*p, 5.0, Stroke::new(1.5, crate::theme::canvas_accent(painter.ctx())));
    }
}

/// The image's crop outline and corner handles, its dimmed outside and, in crop mode, the marks.
fn draw_crop(app: &FigApp, painter: &egui::Painter, doc: &Document, id: NodeId, img: &ImagePaint, r: UnitRect) {
    let Some(c) = crop_corners(app, doc, id, r) else { return };
    crop_ghost(app, painter, doc, id, img, r);
    let outline = vec![c[0], c[1], c[2], c[3], c[0]];
    painter.add(Shape::line(outline.clone(), Stroke::new(2.0, Color32::WHITE)));
    painter.add(Shape::line(outline, Stroke::new(1.0, crate::theme::canvas_accent(painter.ctx()))));
    for p in c {
        let hr = Rect::from_center_size(p, vec2(8.0, 8.0));
        painter.rect_filled(hr, CornerRadius::ZERO, Color32::WHITE);
        painter.rect_stroke(hr, CornerRadius::ZERO, Stroke::new(1.0, crate::theme::canvas_accent(painter.ctx())), StrokeKind::Inside);
    }
    if app.ui.crop.is_some() {
        crop_marks(app, painter, doc, id);
    }
}

/// Draw the handles.
pub fn draw(app: &mut FigApp, painter: &egui::Painter) {
    // Crop mode ends when a colour picker opens, when its layer leaves the selection or its fill
    // is no longer a Crop image (an undo), or when the layer's points are being edited.
    let editing_points = app.session.ds().is_ok_and(|d| d.vector_edit.is_some());
    if app.ui.crop.is_some() && (app.ui.picker.is_some() || live_crop_target(app).is_none() || editing_points) {
        app.ui.crop = None;
    }
    let app = &*app;
    if let Some((id, _, _, g)) = gradient_target(app) {
        draw_gradient(app, painter, id, &g);
        return;
    }
    if let Some((id, _, e)) = blur_target(app, painter.ctx()) {
        let Some([a, b]) = blur_points(app, id, &e) else { return };
        painter.line_segment([a, b], Stroke::new(2.0, Color32::WHITE));
        painter.line_segment([a, b], Stroke::new(1.0, Color32::from_black_alpha(120)));
        // The start is hollow (least blur), the end filled (most blur by default).
        painter.circle_filled(a, 5.0, Color32::WHITE);
        painter.circle_stroke(a, 5.0, Stroke::new(1.5, crate::theme::canvas_accent(painter.ctx())));
        // Filled apart from the hollow start's white, whatever the accent, and with a heavier
        // edge, so the two ends differ by more than colour (a near-white accent fills it close
        // to white).
        painter.circle_filled(b, 5.0, crate::theme::selected_point(crate::theme::canvas_accent(painter.ctx())));
        painter.circle_stroke(b, 5.0, Stroke::new(BLUR_END_EDGE, Color32::WHITE));
        return;
    }
    // A drag's edits can be ahead of the pixels: draw the crop, the padding and the gaps as in the
    // image on screen, as the selection's box is.
    if let Some((doc, (id, _, _, img, r))) = shown_crop_target(app) {
        draw_crop(app, painter, doc, id, &img, r);
        return;
    }
    let (hover, modifiers) = painter.ctx().input(|i| (i.pointer.hover_pos(), i.modifiers));
    let tool_move = app.session.tool.tool == figcraft_engine::ToolId::Move && !app.session.tool.busy();
    let dragging: Option<Drag> = painter.ctx().data(|d| d.get_temp(drag_id()));
    if !tool_move && dragging.is_none() {
        return;
    }
    let Some((z, scale)) = shown_zones(app) else { return };
    let tokens = crate::theme::Tokens::get(painter.ctx());
    let handles = padding_handles(&z.bands, scale);
    let active_side = match &dragging {
        Some(Drag::Padding { side, .. }) => Some(*side),
        _ => hover.and_then(|pos| padding_at(&handles, pos).map(|(side, _, _)| side)),
    };
    for seg in &z.tracks {
        painter.add(Shape::dashed_line(seg, Stroke::new(1.0, PINK.gamma_multiply(0.6)), 3.0, 3.0));
    }
    for ((side, r, v), (_, handle, _)) in z.bands.iter().zip(&handles) {
        let linked = active_side.is_some_and(|active| padding_affects(active, *side, modifiers));
        let hot = hover.is_some_and(|h| r.contains(h)) || linked;
        if hot {
            painter.rect_filled(*r, CornerRadius::ZERO, PINK.gamma_multiply(0.25));
            let offset = if side.is_multiple_of(2) { vec2(28.0, 0.0) } else { vec2(0.0, -20.0) };
            pink_label(painter, crate::canvas::fmt(*v), handle.center() + offset);
        }
        let grip = padding_grip(*side, *handle, scale);
        painter.rect_filled(grip, CornerRadius::same(2), if linked { tokens.padding_grip } else { tokens.padding_grip.gamma_multiply(0.6) });
        painter.rect_stroke(
            grip,
            CornerRadius::same(2),
            Stroke::new(if linked { 1.5 } else { 1.0 }, tokens.padding_grip_border),
            StrokeKind::Outside,
        );
    }
    let drag_key = match &dragging {
        Some(Drag::Gap { key, .. }) => Some(*key),
        _ => None,
    };
    for g in &z.gaps {
        let r = g.rect;
        let hot = hover.is_some_and(|h| r.contains(h)) || drag_key == Some(g.key);
        if hot {
            painter.rect_filled(r, CornerRadius::ZERO, PINK.gamma_multiply(0.3));
            let c = r.center();
            painter.line_segment([pos2(c.x - 3.0, c.y), pos2(c.x + 3.0, c.y)], Stroke::new(1.0, PINK));
            pink_label(painter, crate::canvas::fmt(g.value), c);
        }
    }
    let _ = Align2::CENTER_CENTER;
}

/// A handle may own only the cursor while ordinary canvas hover and secondary clicks continue.
pub enum Input {
    Ignored,
    Hover(egui::CursorIcon),
    Captured,
}

/// Whether a padding, gap or crop handle is only held where it was pressed, having edited nothing:
/// a press is no edit, though applying it would fix an auto gap or round a value. A modifier held
/// does edit there: Shift snaps the value, Alt takes other sides to it.
fn unmoved(app: &FigApp, ctx: &egui::Context, drag: &Drag, pos: Pos2, modifiers: egui::Modifiers) -> bool {
    matches!(drag, Drag::Padding { .. } | Drag::Gap { .. } | Drag::Crop { .. })
        && modifiers.is_none()
        && ctx.input(|i| i.pointer.press_origin()) == Some(pos)
        && app.session.ds().is_ok_and(|ds| ds.interaction.as_ref().is_some_and(|i| std::sync::Arc::ptr_eq(&i.doc, &ds.doc)))
}

/// Consume active handle gestures, but report padding hover separately from captured input.
pub fn input(app: &mut FigApp, ctx: &egui::Context, pos: Pos2) -> Input {
    let (pressed, down, released, modifiers) = ctx.input(|i| {
        (
            i.pointer.button_pressed(egui::PointerButton::Primary),
            i.pointer.primary_down(),
            i.pointer.button_released(egui::PointerButton::Primary),
            i.modifiers,
        )
    });
    let dragging: Option<Drag> = ctx.data(|d| d.get_temp(drag_id()));
    if let Some(drag) = dragging {
        // Escape or Undo closed the gesture under the held button: the drag is over.
        if !gesture_open(app) {
            ctx.data_mut(|d| d.remove::<Drag>(drag_id()));
            return Input::Captured;
        }
        if down {
            if !unmoved(app, ctx, &drag, pos, modifiers) {
                apply(app, &drag, pos, modifiers);
            }
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        }
        if released || !down {
            let _ = app.session.commit_interaction();
            ctx.data_mut(|d| d.remove::<Drag>(drag_id()));
        }
        return Input::Captured;
    }
    // Hover cursors / press to start.
    if let Some((id, fills, index, g)) = gradient_target(app) {
        let pts = [unit_to_screen(app, id, g.from), unit_to_screen(app, id, g.to), unit_to_screen(app, id, g.width)];
        for (which, p) in pts.iter().enumerate() {
            if which == 2 && g.kind == figcraft_color::GradientKind::Linear {
                continue;
            }
            if let Some(p) = p
                && (*p - pos).length() <= 8.0
            {
                ctx.set_cursor_icon(egui::CursorIcon::Grab);
                if pressed {
                    crate::colorpicker::flush_pending_stop_edits(app, ctx);
                    let _ = app.session.begin_interaction("Edit gradient");
                    ctx.data_mut(|d| d.insert_temp(drag_id(), Drag::Gradient { id, fills, index, which }));
                }
                return Input::Captured;
            }
        }
        // Stops: select and slide them; a click elsewhere on the line adds one there.
        let (Some(a), Some(b)) = (pts[0], pts[1]) else { return Input::Ignored };
        let stop_hit = g.stops.iter().position(|st| (a + (b - a) * st.position - pos).length() <= 8.0);
        let t = line_param(a, b, pos);
        let on_line = t.is_some_and(|(_, d)| d <= 5.0);
        if stop_hit.is_none() && !on_line {
            return Input::Ignored;
        }
        ctx.set_cursor_icon(if stop_hit.is_some() { egui::CursorIcon::Grab } else { egui::CursorIcon::Copy });
        if pressed {
            crate::colorpicker::flush_pending_stop_edits(app, ctx);
            let stop = match stop_hit {
                Some(i) => {
                    let _ = app.session.begin_interaction("Edit gradient");
                    i
                }
                None => {
                    let pos01 = t.map(|(t, _)| t).unwrap_or(0.5) as f32;
                    let mut g2 = gradient_target(app).map_or_else(|| g.clone(), |(_, _, _, fresh)| fresh);
                    let new_idx = g2.stops.len();
                    g2.stops.push(figcraft_color::ColorStop { position: pos01, color: g2.sample(pos01) });
                    let _ = app.session.begin_interaction("Add gradient stop");
                    set_gradient(app, id, fills, index, g2);
                    new_idx
                }
            };
            ctx.data_mut(|d| d.insert_temp(crate::colorpicker::stop_id(), stop));
            ctx.data_mut(|d| d.insert_temp(drag_id(), Drag::Gradient { id, fills, index, which: 3 + stop }));
        }
        return Input::Captured;
    }
    if let Some((id, index, e)) = blur_target(app, ctx) {
        let hit = blur_points(app, id, &e).and_then(|pts| pts.iter().position(|p| (*p - pos).length() <= 8.0));
        if let Some(which) = hit {
            ctx.set_cursor_icon(egui::CursorIcon::Grab);
            if pressed {
                let _ = app.session.begin_interaction("Edit progressive blur");
                ctx.data_mut(|d| d.insert_temp(drag_id(), Drag::Blur { id, index, which }));
            }
            return Input::Captured;
        }
    }
    if let Some((id, fills, index, _, rect)) = live_crop_target(app) {
        // The layer's own resize handles go to the tool, which crops the layer with them (Cmd/Ctrl,
        // see `pointer_event`); a press on them doesn't close the colour picker that shows the crop.
        // Only a layer's fills crop so; a stroke's image only shows its handles.
        if on_resize_handle(app, pos) {
            if pressed && fills {
                app.canvas.crop_resize = true;
            }
            return Input::Ignored;
        }
        // The handles are pressed where they show; the drag goes on from the crop as edited.
        let Some((doc, (_, _, _, _, shown))) = shown_crop_target(app) else { return Input::Ignored };
        let Some(c) = crop_corners(app, doc, id, shown) else { return Input::Ignored };
        let corner = c.iter().position(|p| (*p - pos).length() <= 8.0);
        let inside = unit_from_screen(app, doc, id, pos).is_some_and(|(x, y)| {
            (shown.0.min(shown.2)..=shown.0.max(shown.2)).contains(&x) && (shown.1.min(shown.3)..=shown.1.max(shown.3)).contains(&y)
        });
        // The drag is measured in the layer as edited, which it edits.
        let start = screen_to_unit(app, id, pos).unwrap_or((0.0, 0.0));
        let which = match corner {
            Some(i) => i,
            None if inside => 4,
            None => {
                // A click outside the image ends crop mode and goes on to the tools.
                if pressed {
                    app.ui.crop = None;
                }
                return Input::Ignored;
            }
        };
        ctx.set_cursor_icon(if which == 4 {
            egui::CursorIcon::Move
        } else if which % 2 == 0 {
            egui::CursorIcon::ResizeNwSe
        } else {
            egui::CursorIcon::ResizeNeSw
        });
        if pressed {
            // The handles stay on the picture shown, whichever edit is ahead of it.
            if super::displayed_handle_doc(app).is_some()
                && let Ok(ds) = app.session.ds()
            {
                app.canvas.pending_handle_drag = std::sync::Arc::downgrade(&ds.doc);
            }
            let _ = app.session.begin_interaction("Crop image");
            ctx.data_mut(|d| d.insert_temp(drag_id(), Drag::Crop { id, fills, index, which, start, rect }));
        }
        return Input::Captured;
    }
    if app.session.tool.tool != figcraft_engine::ToolId::Move || app.session.tool.busy() {
        return Input::Ignored;
    }
    let Some((Zones { id, bands, gaps, .. }, scale)) = shown_zones(app) else { return Input::Ignored };
    // The handles are pressed where they show; the drag goes on from the values as edited.
    let Some(live) = app.session.doc().ok().and_then(|doc| zones_in(app, doc)) else { return Input::Ignored };
    if let Some((side, _, value)) = padding_at(&padding_handles(&bands, scale), pos) {
        let value = live.bands.iter().find(|b| b.0 == side).map_or(value, |b| b.2);
        let cursor = if side.is_multiple_of(2) { egui::CursorIcon::ResizeVertical } else { egui::CursorIcon::ResizeHorizontal };
        ctx.set_cursor_icon(cursor);
        if pressed {
            let _ = app.session.begin_interaction("Padding");
            ctx.data_mut(|d| d.insert_temp(drag_id(), Drag::Padding { id, side, start: pos, value }));
            return Input::Captured;
        }
        return Input::Hover(cursor);
    }
    for g in gaps {
        if g.rect.contains(pos) {
            let value = edited_gap(app, &live, &g);
            ctx.set_cursor_icon(if g.vertical { egui::CursorIcon::ResizeVertical } else { egui::CursorIcon::ResizeHorizontal });
            if pressed {
                let _ = app.session.begin_interaction("Gap");
                ctx.data_mut(|d| d.insert_temp(drag_id(), Drag::Gap { id, start: pos, value, vertical: g.vertical, key: g.key }));
                return Input::Captured;
            }
            return Input::Ignored;
        }
    }
    Input::Ignored
}

fn apply(app: &mut FigApp, drag: &Drag, pos: Pos2, modifiers: egui::Modifiers) {
    let zoom = app.session.ds().map(|d| d.view.zoom).unwrap_or(1.0).max(1e-6);
    match drag {
        Drag::Gradient { id, fills, index, which } => {
            let Some(u) = screen_to_unit(app, *id, pos) else { return };
            let Some(n) = app.session.doc().ok().and_then(|d| d.node(*id)).cloned() else { return };
            let Some(list) = edited_list(app, &n, *fills) else { return };
            let Some(mut paint) = list.get(*index).cloned() else { return };
            if let PaintKind::Gradient(g) = &mut paint.kind {
                match which {
                    0 => g.from = u,
                    1 => g.to = u,
                    2 => g.width = u,
                    stop => {
                        let (Some(a), Some(b)) = (unit_to_screen(app, *id, g.from), unit_to_screen(app, *id, g.to)) else { return };
                        if let (Some((t, _)), Some(st)) = (line_param(a, b, pos), g.stops.get_mut(stop - 3)) {
                            st.position = t as f32;
                        }
                    }
                }
                // An end of a linear gradient moved: its bands stay square to it.
                if *which < 2 && g.kind == figcraft_color::GradientKind::Linear {
                    g.square_linear_width(n.width, n.height);
                }
            }
            let cmd = if *fills { "fill.set" } else { "stroke.set" };
            let _ = app.session.execute(cmd, &json!({"ids": [id], "index": index, "paint": paint}));
            let _: Option<Paint> = None;
        }
        Drag::Blur { id, index, which } => {
            let Some(u) = screen_to_unit(app, *id, pos) else { return };
            let Some(mut e) = app.session.doc().ok().and_then(|d| d.node(*id)).and_then(|n| n.effects.get(*index)).cloned() else { return };
            if let Some(b) = e.blur_mut() {
                if *which == 0 {
                    b.start = u;
                } else {
                    b.end = u;
                }
            }
            let _ = app.session.execute("effect.set", &json!({"ids": [id], "index": index, "effect": e}));
        }
        Drag::Padding { id, side, start, value } => {
            let d = f64::from(match side {
                0 => pos.y - start.y,
                1 => start.x - pos.x,
                2 => start.y - pos.y,
                _ => pos.x - start.x,
            }) / zoom;
            let v = dragged_value(app, *value, d, modifiers.shift && !modifiers.alt);
            let props: serde_json::Map<String, serde_json::Value> = ["paddingTop", "paddingRight", "paddingBottom", "paddingLeft"]
                .iter()
                .enumerate()
                .filter(|(candidate, _)| padding_affects(*side, *candidate, modifiers))
                .map(|(_, key)| ((*key).to_owned(), json!(v)))
                .collect();
            let _ = app.session.execute("node.set", &json!({"ids": [id], "props": props}));
        }
        Drag::Crop { id, fills, index, which, start, rect } => {
            let Some(u) = screen_to_unit(app, *id, pos) else { return };
            let (x0, y0, x1, y1) = *rect;
            let r = if *which == 4 {
                let (dx, dy) = (u.0 - start.0, u.1 - start.1);
                (x0 + dx, y0 + dy, x1 + dx, y1 + dy)
            } else {
                // Scale about the opposite corner, keeping the image's aspect ratio with Shift.
                let corners = rect_corners(*rect);
                let (ax, ay) = corners.get((*which + 2) % 4).copied().unwrap_or((x0, y0));
                let (cx, cy) = corners.get(*which).copied().unwrap_or((x1, y1));
                let (ow, oh) = (cx - ax, cy - ay);
                // The corner goes as far as the pointer does, from wherever on it the press was.
                let (mut nw, mut nh) = (u.0 + cx - start.0 - ax, u.1 + cy - start.1 - ay);
                if modifiers.shift {
                    // Node aspect matters: the unit box is not square in pixels.
                    let Some(n) = app.session.doc().ok().and_then(|d| d.node(*id)).cloned() else { return };
                    let k = ((nw * n.width).abs() / (ow * n.width).abs().max(1e-9)).max((nh * n.height).abs() / (oh * n.height).abs().max(1e-9));
                    nw = ow * k;
                    nh = oh * k;
                }
                if nw.abs() < 1e-3 || nh.abs() < 1e-3 || nw.signum() != ow.signum() || nh.signum() != oh.signum() {
                    return;
                }
                (ax.min(ax + nw), ay.min(ay + nh), ax.max(ax + nw), ay.max(ay + nh))
            };
            let Some(n) = app.session.doc().ok().and_then(|d| d.node(*id)).cloned() else { return };
            let Some(list) = edited_list(app, &n, *fills) else { return };
            let Some(mut paint) = list.get(*index).cloned() else { return };
            if let PaintKind::Image(img) = &mut paint.kind {
                img.crop = Some(ImagePaint::crop_from_rect(r.0, r.1, r.2, r.3));
            }
            let cmd = if *fills { "fill.set" } else { "stroke.set" };
            let _ = app.session.execute(cmd, &json!({"ids": [id], "index": index, "paint": paint}));
        }
        Drag::Gap { id, start, value, vertical, key } => {
            let d = f64::from(if *vertical { pos.y - start.y } else { pos.x - start.x }) / zoom;
            let v = dragged_value(app, *value, d, modifiers.shift);
            // Dragging an auto gap fixes it at what the drag makes of the distance it had.
            let mut props = json!({ *key: v });
            match (*key, app.session.doc().ok().and_then(|d| d.node(*id)).and_then(|n| n.layout.as_ref())) {
                ("crossGap", Some(l)) if l.content_align == ContentAlign::SpaceBetween => props["contentAlign"] = json!("auto"),
                ("gap", Some(l)) if l.main_align.is_auto_gap() && l.mode != LayoutMode::Grid => props["mainAlign"] = json!("min"),
                _ => {}
            }
            let _ = app.session.execute("node.set", &json!({"ids": [id], "props": props}));
        }
    }
}

#[cfg(test)]
mod character_fill_tests;
#[cfg(test)]
mod padding_tests;
#[cfg(test)]
mod region_tests;
#[cfg(test)]
mod straight_line_tests;
