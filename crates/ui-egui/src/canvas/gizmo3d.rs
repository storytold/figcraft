//! The 3D transform effect's on-canvas gizmo: a sphere at the effect's origin with a ring around
//! each rotation axis. The X ring stands as a vertical ellipse, the Y ring lies as a horizontal
//! ellipse and the Z ring is the sphere's circle; together they read as a sphere with its axes.
//!
//! The gizmo shows while exactly one visible layer with a visible 3D transform effect is selected
//! and the selection's own chrome shows: not in Dev Mode, while text or vector points are being
//! edited, while a measurement is shown, while the selection is hidden, or during a selection
//! drag (the drag's own preview covers it).
//!
//! Dragging a ring turns the layer about that ring's axis by the angle swept around the sphere's
//! centre: the X ring turns Rotation X, the Y ring Rotation Y and the Z ring Rotation Z. The press
//! begins one interaction and the release commits it, so a whole drag is one undo step.

use egui::{Pos2, Shape, Stroke};
use figcraft_doc::{Document, EffectKind, Node, NodeId};
use figcraft_engine::tools::ToolId;
use figcraft_geom::Point;
use serde_json::json;

use super::handles::PINK;
use crate::FigApp;
use crate::theme::Tokens;

/// The sphere's radius as a share of the layer's shorter side.
const RADIUS: f64 = 0.25;
/// The sphere's radius never draws under this many screen points.
const RADIUS_MIN_PX: f64 = 12.0;
/// The gizmo's stroke width, in screen points.
const WIDTH: f32 = 1.5;
/// Points around each ring: smooth at the sizes the gizmo draws.
const RING_POINTS: usize = 96;
/// How near a ring, in screen points, a press grabs it.
const HIT_PX: f32 = 6.0;
/// The sphere's fill, as a share of [`Tokens::component`]'s alpha.
const SPHERE_FILL: f32 = 0.1;
/// An edge-on ring's minor radius as a share of the sphere's radius: how far the X and Y rings are
/// turned towards the viewer, so both read as ellipses rather than lines or circles.
const TILT: f32 = 0.4;

/// A ring of the gizmo, and so the rotation a drag of it changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Axis {
    /// The vertical ellipse: a drag turns Rotation X.
    X,
    /// The horizontal ellipse: a drag turns Rotation Y.
    Y,
    /// The circle: a drag turns Rotation Z.
    Z,
}

impl Axis {
    /// The rings in [`Geometry::rings`] order.
    const ALL: [Axis; 3] = [Axis::X, Axis::Y, Axis::Z];
}

/// A gizmo drag: the ring under the press and the pointer position it was last applied from.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Drag {
    pub axis: Axis,
    pub last: Pos2,
}

/// The gizmo's screen geometry: drawing and hit testing both read it, so they cannot disagree
/// about where the sphere and the rings are.
pub(crate) struct Geometry {
    /// The effect's origin on screen: the sphere's centre and every ring's centre.
    pub centre: Pos2,
    /// The sphere's radius on screen.
    pub radius: f32,
    /// The X, Y and Z rings' screen points; each closes back to its first point.
    pub rings: [Vec<Pos2>; 3],
}

impl Geometry {
    /// The ring nearest to `at` within `threshold` screen points. Ties go to the earlier ring.
    fn hit(&self, at: Pos2, threshold: f32) -> Option<Axis> {
        Axis::ALL
            .into_iter()
            .zip(&self.rings)
            .map(|(axis, ring)| (axis, distance_to_polyline(ring, at)))
            .filter(|(_, distance)| *distance <= threshold)
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(axis, _)| axis)
    }
}

/// The shortest distance from `at` to the closed polyline through `points`.
fn distance_to_polyline(points: &[Pos2], at: Pos2) -> f32 {
    points.iter().zip(points.iter().cycle().skip(1)).map(|(a, b)| distance_to_segment(*a, *b, at)).fold(f32::INFINITY, f32::min)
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
/// the sign every ring adds, taking the short way round. 0 when either point is on `centre`.
fn swept_degrees(centre: Pos2, from: Pos2, to: Pos2) -> f64 {
    let (a, b) = (from - centre, to - centre);
    if a.length_sq() < 1.0 || b.length_sq() < 1.0 {
        return 0.0;
    }
    let turn = f64::from(b.angle() - a.angle());
    let turn = (turn + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
    turn.to_degrees()
}

/// The sphere's radius on screen: a quarter of the layer's shorter side as the canvas shows it, so
/// it follows a scaled or rotated 2D layer, never under [`RADIUS_MIN_PX`]. The layer's 3D tilt does
/// not shrink it, so the rings stay a usable control.
fn sphere_radius(app: &FigApp, doc: &Document, n: &Node) -> f32 {
    let world = doc.world_transform(n.id);
    let screen = |p: Point| {
        let q = world * p;
        app.to_screen(q.x, q.y)
    };
    let anchor = screen(Point::ZERO);
    let width = (screen(Point::new(n.width.max(0.0), 0.0)) - anchor).length();
    let height = (screen(Point::new(0.0, n.height.max(0.0))) - anchor).length();
    (RADIUS * f64::from(width.min(height))).max(RADIUS_MIN_PX) as f32
}

/// The gizmo's screen geometry for layer `id`: the sphere on the effect's origin and its three
/// rings. None when the layer is hidden or has no visible 3D transform effect. The origin goes
/// through the layer's projected transform and [`FigApp::to_screen`], so a tilted layer's sphere
/// sits where its pivot does.
pub(crate) fn projected(app: &FigApp, doc: &Document, id: NodeId) -> Option<Geometry> {
    let n = doc.node(id).filter(|n| n.visible)?;
    let effect = n.transform_3d()?;
    let (w, h) = (n.width.max(0.0), n.height.max(0.0));
    // The effect's origin in the layer's local box, sanitised as the projection sanitises it.
    let pct = |v: f64| if v.is_finite() { v.clamp(0.0, 100.0) } else { 50.0 };
    let origin = Point::new(w * pct(effect.origin[0]) / 100.0, h * pct(effect.origin[1]) / 100.0);
    let q = doc.world_render_transform(id) * origin;
    let centre = app.to_screen(q.x, q.y);
    let radius = sphere_radius(app, doc, n);
    let ring = |rx: f32, ry: f32| {
        (0..RING_POINTS)
            .map(|i| {
                let angle = std::f32::consts::TAU * i as f32 / RING_POINTS as f32;
                Pos2::new(centre.x + rx * angle.cos(), centre.y + ry * angle.sin())
            })
            .collect()
    };
    Some(Geometry { centre, radius, rings: [ring(radius * TILT, radius), ring(radius, radius * TILT), ring(radius, radius)] })
}

/// The gizmo's shapes for layer `id`: the sphere's fill and border, then the X, Y and Z rings.
/// Empty when the layer is hidden or has no visible 3D transform effect.
pub(crate) fn gizmo_shapes(app: &FigApp, doc: &Document, id: NodeId) -> Vec<Shape> {
    let tokens = app.ui_context.as_ref().map_or_else(Tokens::light, Tokens::get);
    shapes(app, doc, id, &tokens)
}

/// [`gizmo_shapes`] with the colours the canvas draws with now.
fn shapes(app: &FigApp, doc: &Document, id: NodeId, tokens: &Tokens) -> Vec<Shape> {
    let Some(g) = projected(app, doc, id) else { return Vec::new() };
    let [x, y, z] = g.rings;
    vec![
        Shape::circle_filled(g.centre, g.radius, tokens.component.gamma_multiply(SPHERE_FILL)),
        Shape::circle_stroke(g.centre, g.radius, Stroke::new(WIDTH, tokens.border)),
        Shape::closed_line(x, Stroke::new(WIDTH, PINK)),
        Shape::closed_line(y, Stroke::new(WIDTH, tokens.success)),
        Shape::closed_line(z, Stroke::new(WIDTH, tokens.component)),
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

/// A press on one of the rings begins a drag. `hover` is the pointer's current screen position;
/// the press's own position comes from the press event, so a frame that carries the press, its
/// movement and the release still turns the layer by the whole movement. `over_canvas` says
/// whether the canvas has the press. True when the gizmo took it, so the canvas must not also
/// start a selection drag.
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

/// The ring under screen point `at`, when the gizmo shows for the one selected layer.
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

/// Turn the one selected layer's own 3D effect about `drag.axis` by the angle swept since
/// `drag.last` around the sphere's centre.
fn apply(app: &mut FigApp, drag: Drag, at: Pos2) {
    let Ok(ds) = app.session.ds() else { return };
    let [id] = ds.selection.as_slice() else { return };
    let id = *id;
    let Some(n) = ds.doc.node(id) else { return };
    let Some(i) = transform_index(n) else { return };
    let Some(mut effect) = n.effects.get(i).cloned() else { return };
    let Some(geometry) = projected(app, &ds.doc, id) else { return };
    let turn = swept_degrees(geometry.centre, drag.last, at);
    let EffectKind::Transform3D(t) = &mut effect.kind else { return };
    match drag.axis {
        Axis::X => t.rotation[0] += turn,
        Axis::Y => t.rotation[1] += turn,
        Axis::Z => t.rotation[2] += turn,
    }
    if let Err(e) = app.session.execute("effect.set", &json!({"ids": [id], "index": i, "effect": effect})) {
        app.failed("effect.set", &e);
    }
}
