//! The 3D transform effect's on-canvas gizmo: a ring at the effect's origin and a horizontal and
//! a vertical axis through it, projected through the layer's 3D transform like the layer itself.
//!
//! The gizmo shows while exactly one visible layer with a visible 3D transform effect is selected
//! and the selection's own chrome shows: not in Dev Mode, while text or vector points are being
//! edited, while a measurement is shown, while the selection is hidden, or during a selection
//! drag (the drag's own preview covers it).
//!
//! Dragging the horizontal axis turns Rotation Y by the drag's horizontal movement, the vertical
//! axis turns Rotation X by its vertical movement, and dragging the ring turns Rotation Z by the
//! angle swept around the projected origin. The press begins one interaction and the first
//! release commits it, so a whole drag is one undo step.

use egui::{Pos2, Shape, Stroke};
use figcraft_doc::{Document, EffectKind, Node, NodeId};
use figcraft_engine::tools::ToolId;
use figcraft_geom::Point;
use serde_json::json;

use super::handles::PINK;
use crate::FigApp;
use crate::theme::Tokens;

/// The ring's local radius as a share of the layer's shorter side.
const RING: f64 = 0.25;
/// Each axis's local length either way, as a share of the layer's shorter side.
const AXIS: f64 = 0.35;
/// The ring's local radius never draws under this many screen points at the current zoom.
const RING_MIN_PX: f64 = 12.0;
/// The gizmo's stroke width, in screen points.
const WIDTH: f32 = 1.5;
/// Points around the ring: smooth at the sizes the gizmo draws.
const RING_POINTS: usize = 96;
/// How near a part of the gizmo, in screen points, a press grabs it.
const HIT_PX: f32 = 6.0;
/// Degrees of rotation per screen point of an axis drag.
const DEGREES_PER_POINT: f64 = 0.5;

/// Which part of the gizmo a drag turns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Axis {
    /// The horizontal axis: it drags along X and turns Rotation Y.
    X,
    /// The vertical axis: it drags along Y and turns Rotation X.
    Y,
    /// The ring: a drag round the origin turns Rotation Z.
    Ring,
}

/// A gizmo drag: the part under the press and the pointer position it was last applied from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Drag {
    pub axis: Axis,
    pub last: Pos2,
}

/// The gizmo's projected screen geometry: drawing and hit testing both read it, so they cannot
/// disagree about where the ring and the axes are.
pub(crate) struct Geometry {
    /// The effect's origin on screen: the ring's centre and where both axes cross.
    pub centre: Pos2,
    /// The projected ring; the last point joins the first.
    pub ring: Vec<Pos2>,
    /// The horizontal and vertical axis segments.
    pub axes: [[Pos2; 2]; 2],
}

impl Geometry {
    /// The part of the gizmo within `threshold` screen points of `at`: the ring first (where the
    /// axes cross it, its band is still the Z control), then the horizontal and vertical axes.
    fn hit(&self, at: Pos2, threshold: f32) -> Option<Axis> {
        let ring = self.ring.len();
        let near_ring = (0..ring).any(|i| distance_to_segment(self.ring[i], self.ring[(i + 1) % ring], at) <= threshold);
        if near_ring {
            return Some(Axis::Ring);
        }
        let [horizontal, vertical] = self.axes;
        if distance_to_segment(horizontal[0], horizontal[1], at) <= threshold {
            return Some(Axis::X);
        }
        if distance_to_segment(vertical[0], vertical[1], at) <= threshold {
            return Some(Axis::Y);
        }
        None
    }
}

/// The shortest distance from `at` to the segment a→b.
fn distance_to_segment(a: Pos2, b: Pos2, at: Pos2) -> f32 {
    let ab = b - a;
    let length2 = ab.length_sq();
    if length2 <= f32::EPSILON {
        return (at - a).length();
    }
    let t = ((at - a).dot(ab) / length2).clamp(0.0, 1.0);
    (at - (a + ab * t)).length()
}

/// The angle swept from `from` to `to` around `centre`, in degrees: positive clockwise on screen,
/// the direction Rotation Z turns, taking the short way round. 0 when either point is on `centre`.
fn swept_degrees(centre: Pos2, from: Pos2, to: Pos2) -> f64 {
    let (a, b) = (from - centre, to - centre);
    if a.length_sq() < 1.0 || b.length_sq() < 1.0 {
        return 0.0;
    }
    let turn = f64::from(b.angle() - a.angle());
    let turn = (turn + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    turn.to_degrees()
}

/// The gizmo's projected geometry for layer `id`: its origin, ring and axes on screen. None when
/// the layer is hidden or has no visible 3D transform effect. Screen points go through the
/// layer's projected transform and [`FigApp::to_screen`], so a tilted or rotated layer's gizmo
/// follows the same projection as its fill.
pub(crate) fn projected(app: &FigApp, doc: &Document, id: NodeId) -> Option<Geometry> {
    let n = doc.node(id).filter(|n| n.visible)?;
    let effect = n.transform_3d()?;
    let (w, h) = (n.width.max(0.0), n.height.max(0.0));
    let short = w.min(h);
    let zoom = app.session.ds().map_or(1.0, |d| d.view.zoom).max(1e-6);
    let radius = (RING * short).max(RING_MIN_PX / zoom);
    // The effect's origin in the layer's local box, sanitised as the projection sanitises it.
    let pct = |v: f64| if v.is_finite() { v.clamp(0.0, 100.0) } else { 50.0 };
    let origin = Point::new(w * pct(effect.origin[0]) / 100.0, h * pct(effect.origin[1]) / 100.0);
    let world = doc.world_render_transform(id);
    let to_screen = |p: Point| {
        let q = world * p;
        app.to_screen(q.x, q.y)
    };
    let centre = to_screen(origin);
    let ring = (0..RING_POINTS)
        .map(|i| {
            let angle = std::f64::consts::TAU * i as f64 / RING_POINTS as f64;
            to_screen(Point::new(origin.x + radius * angle.cos(), origin.y + radius * angle.sin()))
        })
        .collect();
    let len = AXIS * short;
    let horizontal = [to_screen(Point::new(origin.x - len, origin.y)), to_screen(Point::new(origin.x + len, origin.y))];
    let vertical = [to_screen(Point::new(origin.x, origin.y - len)), to_screen(Point::new(origin.x, origin.y + len))];
    Some(Geometry { centre, ring, axes: [horizontal, vertical] })
}

/// The gizmo's shapes for layer `id`: the ring, then the horizontal and vertical axes. Empty when
/// the layer is hidden or has no visible 3D transform effect.
pub(crate) fn gizmo_shapes(app: &FigApp, doc: &Document, id: NodeId) -> Vec<Shape> {
    let tokens = app.ui_context.as_ref().map_or_else(Tokens::light, Tokens::get);
    shapes(app, doc, id, &tokens)
}

/// [`gizmo_shapes`] with the colours the canvas draws with now.
fn shapes(app: &FigApp, doc: &Document, id: NodeId, tokens: &Tokens) -> Vec<Shape> {
    let Some(g) = projected(app, doc, id) else { return Vec::new() };
    vec![
        Shape::closed_line(g.ring, Stroke::new(WIDTH, tokens.component)),
        Shape::line_segment(g.axes[0], Stroke::new(WIDTH, tokens.success)),
        Shape::line_segment(g.axes[1], Stroke::new(WIDTH, PINK)),
    ]
}

/// Whether the selection's chrome shows right now (the gizmo appears only with it). A gizmo drag
/// keeps its own interaction open, which is not the selection drag this hides for.
fn chrome_shown(app: &FigApp, ctx: &egui::Context) -> bool {
    if app.session.tool.dev_mode {
        return false;
    }
    let Ok(ds) = app.session.ds() else { return false };
    ds.selection.len() == 1
        && ds.text_edit.is_none()
        && ds.vector_edit.is_none()
        && (ds.interaction.is_none() || app.canvas.gizmo3d.is_some())
        && app.session.tool.overlay.measure_box.is_none()
        && !app.hides_selection(ctx)
}

/// The one selected layer whose gizmo shows right now, if any.
fn shown_layer(app: &FigApp, ctx: &egui::Context) -> Option<NodeId> {
    if !chrome_shown(app, ctx) {
        return None;
    }
    let ds = app.session.ds().ok()?;
    let [id] = ds.selection.as_slice() else { return None };
    projected(app, &ds.doc, *id)?;
    Some(*id)
}

/// Draw the gizmo of the one selected layer, when it has a 3D transform effect and the
/// selection's chrome shows.
pub(crate) fn draw(app: &FigApp, painter: &egui::Painter) {
    let Some(id) = shown_layer(app, painter.ctx()) else { return };
    let Ok(ds) = app.session.ds() else { return };
    painter.extend(gizmo_shapes(app, &ds.doc, id));
}

/// A gizmo drag under way: follows the pointer (even over other canvas controls, or off the
/// canvas), and commits on the release. True while the gizmo owns the pointer.
pub(crate) fn dragging(app: &mut FigApp, ctx: &egui::Context, hover: Option<Pos2>) -> bool {
    let Some(drag) = app.canvas.gizmo3d else { return false };
    // Escape or Undo closed the gesture under the held button: the drag is over, and must not
    // start editing with no interaction to make one undo step of it.
    if app.session.ds().is_ok_and(|d| d.interaction.is_none()) {
        let _ = app.session.commit_interaction();
        app.canvas.gizmo3d = None;
        return true;
    }
    if let Some(at) = hover
        && at != drag.last
    {
        apply(app, drag, at);
        app.canvas.gizmo3d = Some(Drag { last: at, ..drag });
    }
    if !ctx.input(|i| i.pointer.primary_down()) {
        let _ = app.session.commit_interaction();
        app.canvas.gizmo3d = None;
    }
    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    true
}

/// A press on the gizmo's ring or an axis begins a drag. `hover` is the pointer's current screen
/// position; the press's own position comes from the press event, so a frame that carries the
/// press, its movement and the release still turns the layer by the whole movement. `over_canvas`
/// says whether the canvas has the press. True when the gizmo took it, so the canvas must not
/// also start a selection drag.
pub(crate) fn press(app: &mut FigApp, ctx: &egui::Context, hover: Option<Pos2>, over_canvas: bool) -> bool {
    if !over_canvas || !ctx.input(|i| i.pointer.primary_pressed()) {
        return false;
    }
    // The press carries its own position: a slow frame can carry its movement and release too.
    let pressed_at = ctx.input(|i| {
        i.events.iter().find_map(|e| match e {
            egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. } => Some(*pos),
            _ => None,
        })
    });
    let Some(pressed_at) = pressed_at.or(hover) else { return false };
    if app.session.tool.tool != ToolId::Move
        || app.session.tool.busy()
        || app.canvas.zoom_tool.is_some()
        || app.canvas.space_pan
        || app.canvas.middle_pan.is_some()
    {
        return false;
    }
    let Some(axis) = hit(app, ctx, pressed_at) else { return false };
    if app.session.begin_interaction("3D transform").is_err() {
        return false;
    }
    let drag = Drag { axis, last: pressed_at };
    if let Some(at) = hover.filter(|at| *at != pressed_at) {
        apply(app, drag, at);
        app.canvas.gizmo3d = Some(Drag { last: at, ..drag });
    } else {
        app.canvas.gizmo3d = Some(drag);
    }
    // The release can arrive in the same frame: commit at once rather than leaving the drag to
    // the next frame's release check.
    if !ctx.input(|i| i.pointer.primary_down()) {
        let _ = app.session.commit_interaction();
        app.canvas.gizmo3d = None;
    }
    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
    true
}

/// The gizmo part under screen point `at`, when the gizmo shows for the one selected layer.
fn hit(app: &FigApp, ctx: &egui::Context, at: Pos2) -> Option<Axis> {
    let id = shown_layer(app, ctx)?;
    let ds = app.session.ds().ok()?;
    projected(app, &ds.doc, id)?.hit(at, HIT_PX)
}

/// The index of the effect the layer's 3D transform comes from: the first visible one, as
/// [`Node::transform_3d`] picks it. The whole effect goes back through `effect.set`.
fn transform_index(n: &Node) -> Option<usize> {
    n.effects.iter().position(|e| e.visible && matches!(e.kind, EffectKind::Transform3D(_)))
}

/// Turn the one selected layer's own 3D effect by the pointer's movement since `drag.last`.
fn apply(app: &mut FigApp, drag: Drag, at: Pos2) {
    let Ok(ds) = app.session.ds() else { return };
    let [id] = ds.selection.as_slice() else { return };
    let id = *id;
    let Some(n) = ds.doc.node(id) else { return };
    let Some(i) = transform_index(n) else { return };
    let Some(mut effect) = n.effects.get(i).cloned() else { return };
    let moved = at - drag.last;
    let EffectKind::Transform3D(t) = &mut effect.kind else { return };
    match drag.axis {
        Axis::X => t.rotation[1] += f64::from(moved.x) * DEGREES_PER_POINT,
        Axis::Y => t.rotation[0] += f64::from(moved.y) * DEGREES_PER_POINT,
        Axis::Ring => {
            let Some(geometry) = projected(app, &ds.doc, id) else { return };
            t.rotation[2] += swept_degrees(geometry.centre, drag.last, at);
        }
    }
    if let Err(e) = app.session.execute("effect.set", &json!({"ids": [id], "index": i, "effect": effect})) {
        app.failed("effect.set", &e);
    }
}
