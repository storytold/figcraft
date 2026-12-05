//! The 3D transform effect's on-canvas gizmo: three rings in the layer's own planes, turned by the
//! layer's 3D rotation and drawn through its 2D transform. The X ring lies in the YZ plane, the Y
//! ring in the XZ plane and the Z ring in the XY plane, so at rest the X and Y rings are seen edge
//! on as a vertical and a horizontal line through the origin, with the Z ring around them.
//!
//! The gizmo shows while exactly one visible layer with a visible 3D transform effect is selected
//! and the selection's own chrome shows: not in Dev Mode, while text or vector points are being
//! edited, while a measurement is shown, while the selection is hidden, or during a selection
//! drag (the drag's own preview covers it).
//!
//! Dragging a ring turns the layer about that ring's own local axis, so the ring stays where it is
//! while the other two turn. The angle is the pointer's sweep along the projected ring: a ring
//! with projected area follows its curve, while a ring seen nearly edge on follows the pointer's
//! movement along its line. The press begins one interaction and the release commits it, so a
//! whole drag is one undo step.
//!
//! At rest each ring's back half (the part behind the layer's plane) is dimmed, and a 3D-panel
//! edit keeps the gizmo on screen. While a ring is dragged it is drawn alone, with its glow, until
//! the release.

use egui::{Color32, Pos2, Shape, Stroke, Vec2};
use figcraft_doc::{Document, EffectKind, Node, NodeId, Transform3D};
use figcraft_engine::tools::ToolId;
use figcraft_geom::{Point, rotate_euler_local, rotation_matrix};
use serde_json::json;

use super::handles::PINK;
use crate::FigApp;
use crate::theme::Tokens;

/// The rings' local radius as a share of the layer's shorter side.
const RING: f64 = 0.25;
/// The rings' local radius never draws under this many screen points at the current zoom.
const RING_MIN_PX: f64 = 12.0;
/// The stroke width of a ring at rest, in screen points.
const WIDTH: f32 = 1.5;
/// The stroke width of the ring under the pointer or being dragged, over its glow.
const ACTIVE_WIDTH: f32 = 3.5;
/// The soft glow under the active ring: its width, and its share of the ring colour's alpha.
const GLOW_WIDTH: f32 = 7.5;
const GLOW_ALPHA: f32 = 0.3;
/// Points around each ring: smooth at the sizes the gizmo draws.
const RING_POINTS: usize = 96;
/// How near a ring, in screen points, a press grabs it.
const HIT_PX: f32 = 6.0;

/// A ring of the gizmo, and so the rotation a drag of it changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Axis {
    /// The ring in the YZ plane: a drag turns Rotation X.
    X,
    /// The ring in the XZ plane: a drag turns Rotation Y.
    Y,
    /// The ring in the XY plane: a drag turns Rotation Z.
    Z,
}

impl Axis {
    /// The rings in [`Geometry::rings`] order.
    const ALL: [Axis; 3] = [Axis::X, Axis::Y, Axis::Z];

    /// This ring's index in [`Geometry::rings`].
    fn index(self) -> usize {
        match self {
            Axis::X => 0,
            Axis::Y => 1,
            Axis::Z => 2,
        }
    }

    /// The ring's own axis in the layer's local frame: a drag turns the layer about it.
    fn local_axis(self) -> [f64; 3] {
        match self {
            Axis::X => [1.0, 0.0, 0.0],
            Axis::Y => [0.0, 1.0, 0.0],
            Axis::Z => [0.0, 0.0, 1.0],
        }
    }

    /// The sign from a step along the ring's parameter to a positive rotation about its local
    /// axis. The X and Z rings' parameters grow with positive X and Z; Y runs the other way
    /// because `Ry(angle)` sends parameter `θ` to `θ - angle`. Positive Z is clockwise on screen.
    fn parameter_sign(self) -> f64 {
        match self {
            Axis::X | Axis::Z => 1.0,
            Axis::Y => -1.0,
        }
    }
}

/// A gizmo drag: the ring under the press, the pointer position it was last applied from, and
/// where on a ring with projected area the pointer last mapped to. An edge-on ring drags by the
/// pointer movement along its line, so it leaves the parameter at `None`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Drag {
    pub axis: Axis,
    pub last: Pos2,
    pub last_parameter: Option<f64>,
}

/// A point on a ring's closed polyline nearest to a screen position.
#[derive(Clone, Copy, Debug)]
struct Nearest {
    /// The fractional point index around the ring, in `0..points.len()`.
    parameter: f64,
    /// Its distance from the screen position, in points.
    distance: f32,
}

/// The gizmo's screen geometry: drawing and hit testing both read it, so they cannot disagree
/// about where the rings are.
pub(crate) struct Geometry {
    /// The effect's origin on screen: every ring's centre.
    pub centre: Pos2,
    /// The X, Y and Z rings' screen points; each closes back to its first point.
    pub rings: [Vec<Pos2>; 3],
    /// Each point's height out of the layer's plane, in ring radii, positive toward the viewer at
    /// rest. The X and Y rings cross the plane, so their halves can be shaded; the Z ring lies in
    /// it and is always at zero.
    pub depths: [Vec<f64>; 3],
}

impl Geometry {
    /// Ring `axis`'s screen points.
    fn ring(&self, axis: Axis) -> &[Pos2] {
        &self.rings[axis.index()]
    }

    /// The ring nearest to `at` within `threshold` screen points. Ties go to the earlier ring.
    fn hit(&self, at: Pos2, threshold: f32) -> Option<Axis> {
        Axis::ALL
            .into_iter()
            .map(|axis| (axis, nearest_on_polyline(self.ring(axis), at).distance))
            .filter(|(_, distance)| *distance <= threshold)
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(axis, _)| axis)
    }

    /// Whether the ring projects wide enough to follow as a curve rather than as a line: its
    /// projected minor axis is at least two screen points and at least a fiftieth of the major.
    fn has_area(&self, axis: Axis) -> bool {
        let ring = self.ring(axis);
        let major = ring.iter().map(|p| f64::from((*p - self.centre).length())).fold(0.0, f64::max);
        if major <= f64::EPSILON {
            return false;
        }
        let minor = enclosed_area(ring) / (std::f64::consts::PI * major);
        minor > 2.0 && minor > 0.02 * major
    }

    /// The parameter of the ring point nearest to `at`.
    fn nearest(&self, axis: Axis, at: Pos2) -> Nearest {
        nearest_on_polyline(self.ring(axis), at)
    }

    /// The screen direction of a positive rotation for an edge-on ring, and the ring's radius in
    /// screen points. The longest step between neighbouring points is the tangent where the
    /// projection moves fastest, so its direction is the parameter's; the sign matches positive
    /// rotation about the ring's local axis.
    fn line(&self, axis: Axis) -> (Vec2, f32) {
        let ring = self.ring(axis);
        let n = ring.len();
        let mut direction = Vec2::X;
        let mut longest = 0.0;
        let mut radius: f32 = 0.0;
        for (i, point) in ring.iter().enumerate() {
            radius = radius.max((*point - self.centre).length());
            let step = ring[(i + 1) % n] - ring[(i + n - 1) % n];
            if step.length() > longest {
                longest = step.length();
                direction = step / longest;
            }
        }
        (direction * axis.parameter_sign() as f32, radius)
    }
}

/// The point on the closed polyline through `points` nearest to `at`, and its distance.
fn nearest_on_polyline(points: &[Pos2], at: Pos2) -> Nearest {
    let mut best = Nearest { parameter: 0.0, distance: f32::INFINITY };
    for (i, (a, b)) in points.iter().zip(points.iter().cycle().skip(1)).enumerate() {
        let ab = *b - *a;
        let length2 = ab.length_sq();
        let t = if length2 <= f32::EPSILON { 0.0 } else { ((at - *a).dot(ab) / length2).clamp(0.0, 1.0) };
        let distance = (at - (*a + ab * t)).length();
        if distance < best.distance {
            best = Nearest { parameter: i as f64 + f64::from(t), distance };
        }
    }
    best
}

/// The area a closed polyline encloses on screen, by the shoelace formula. Zero for a line.
fn enclosed_area(points: &[Pos2]) -> f64 {
    let twice: f64 =
        points.iter().zip(points.iter().cycle().skip(1)).map(|(a, b)| f64::from(a.x) * f64::from(b.y) - f64::from(b.x) * f64::from(a.y)).sum();
    twice.abs() / 2.0
}

/// The shortest step from parameter `from` to `to` around a ring of `n` points, in points.
fn wrapped_step(from: f64, to: f64, n: usize) -> f64 {
    if n == 0 {
        return 0.0;
    }
    let n = n as f64;
    let step = (to - from).rem_euclid(n);
    if step > n / 2.0 { step - n } else { step }
}

/// `m * p`, a row-major 3×3 matrix times a point.
fn rotated(m: &[[f64; 3]; 3], p: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * p[0] + m[0][1] * p[1] + m[0][2] * p[2],
        m[1][0] * p[0] + m[1][1] * p[1] + m[1][2] * p[2],
        m[2][0] * p[0] + m[2][1] * p[1] + m[2][2] * p[2],
    ]
}

/// The effect's origin in the layer's local box, sanitised as the projection sanitises it.
fn pivot(n: &Node, effect: &Transform3D) -> Point {
    let pct = |v: f64| if v.is_finite() { v.clamp(0.0, 100.0) } else { 50.0 };
    Point::new(n.width.max(0.0) * pct(effect.origin[0]) / 100.0, n.height.max(0.0) * pct(effect.origin[1]) / 100.0)
}

/// The gizmo's screen geometry for layer `id`: the effect's origin and the three rings in the
/// layer's planes, turned by its 3D rotation. None when the layer is hidden or has no visible 3D
/// transform effect.
///
/// The ring points are rotated in 3D by the layer's rotation, projected onto the layer's plane,
/// and mapped to the page by the layer's 2D transform (its parents' render transforms included).
/// The effect's own projection is left out on purpose: the rotation is already in the ring points,
/// so applying it twice would turn the rings by the square of the layer's rotation.
pub(crate) fn projected(app: &FigApp, doc: &Document, id: NodeId) -> Option<Geometry> {
    let n = doc.node(id).filter(|n| n.visible)?;
    let effect = n.transform_3d()?;
    let (w, h) = (n.width.max(0.0), n.height.max(0.0));
    let short = w.min(h);
    let zoom = app.session.ds().map_or(1.0, |d| d.view.zoom).max(1e-6);
    let radius = (RING * short).max(RING_MIN_PX / zoom);
    let origin = pivot(n, effect);
    let rotation = rotation_matrix(effect.rotation);
    let depth = if effect.depth.is_finite() { effect.depth } else { 0.0 };
    // The effect's depth translation in the layer's plane, as `transform_3d_affine` carries it.
    let depth_offset = (rotation[0][2] * depth, rotation[1][2] * depth);
    // The layer's 2D transform up to the page, without the effect's own 2×2 projection.
    let base = doc.parent_render_transform(id) * n.transform;
    let to_screen = |p: Point| {
        let q = base * p;
        app.to_screen(q.x, q.y)
    };
    let centre = to_screen(Point::new(origin.x + depth_offset.0, origin.y + depth_offset.1));
    let ring = |axis: Axis| {
        let mut points = Vec::with_capacity(RING_POINTS);
        let mut depths = Vec::with_capacity(RING_POINTS);
        for i in 0..RING_POINTS {
            let angle = std::f64::consts::TAU * i as f64 / RING_POINTS as f64;
            let (sin, cos) = angle.sin_cos();
            let p = match axis {
                Axis::X => [0.0, cos, sin],
                Axis::Y => [cos, 0.0, sin],
                Axis::Z => [cos, sin, 0.0],
            };
            let q = rotated(&rotation, p);
            points.push(to_screen(Point::new(origin.x + depth_offset.0 + q[0] * radius, origin.y + depth_offset.1 + q[1] * radius)));
            // The point's height out of the layer's plane: the X and Y rings cross it, the Z ring
            // lies in it.
            depths.push(p[2]);
        }
        (points, depths)
    };
    let (x, x_depth) = ring(Axis::X);
    let (y, y_depth) = ring(Axis::Y);
    let (z, z_depth) = ring(Axis::Z);
    Some(Geometry { centre, rings: [x, y, z], depths: [x_depth, y_depth, z_depth] })
}

/// The gizmo's shapes for layer `id`: the X, Y and Z rings, with `highlight` drawn as the active
/// ring. Empty when the layer is hidden or has no visible 3D transform effect.
pub(crate) fn gizmo_shapes(app: &FigApp, doc: &Document, id: NodeId, highlight: Option<Axis>) -> Vec<Shape> {
    let tokens = app.ui_context.as_ref().map_or_else(Tokens::light, Tokens::get);
    shapes(app, doc, id, &tokens, highlight)
}

/// [`gizmo_shapes`] with the colours the canvas draws with now. A resting ring's back half is
/// dimmed; the active ring goes last, with a wide translucent glow under a thicker stroke. While
/// a ring is dragged, only it and its glow show.
fn shapes(app: &FigApp, doc: &Document, id: NodeId, tokens: &Tokens, highlight: Option<Axis>) -> Vec<Shape> {
    let Some(g) = projected(app, doc, id) else { return Vec::new() };
    let drag = app.canvas.gizmo3d.map(|d| d.axis);
    let active = drag.or(highlight);
    let mut out = Vec::with_capacity(8);
    let mut lit = None;
    for axis in Axis::ALL {
        if active == Some(axis) {
            lit = Some(axis);
            continue;
        }
        // The other rings step aside while the pointer owns one.
        if drag.is_some() {
            continue;
        }
        let colour = ring_colour(axis, tokens);
        let (front, back) = ring_runs(g.ring(axis), &g.depths[axis.index()]);
        // The back half first, so the front half wins where the two overlap at rest.
        for run in back {
            out.push(Shape::line(run, Stroke::new(WIDTH, dim(colour, tokens))));
        }
        for run in front {
            out.push(Shape::line(run, Stroke::new(WIDTH, colour)));
        }
    }
    if let Some(axis) = lit {
        let colour = ring_colour(axis, tokens);
        let ring = g.ring(axis).to_vec();
        out.push(Shape::closed_line(ring.clone(), Stroke::new(GLOW_WIDTH, colour.gamma_multiply(GLOW_ALPHA))));
        out.push(Shape::closed_line(ring, Stroke::new(ACTIVE_WIDTH, colour)));
    }
    out
}

/// The segments of a closed ring on each side of the layer plane: the runs in front of it and the
/// runs behind it. A ring that never leaves the plane (the Z ring) comes back as one closed front
/// run. Segments join at their shared point, so the halves meet without a gap.
fn ring_runs(points: &[Pos2], depths: &[f64]) -> (Vec<Vec<Pos2>>, Vec<Vec<Pos2>>) {
    let n = points.len();
    if n < 2 || depths.len() != n {
        return (Vec::new(), Vec::new());
    }
    // A segment belongs to the side its midpoint is on. Depth zero counts as in front, so the Z
    // ring stays at full colour.
    let front = |i: usize| (depths[i] + depths[(i + 1) % n]) * 0.5 >= 0.0;
    let Some(start) = (0..n).find(|&i| front(i) != front((i + n - 1) % n)) else {
        let mut all = points.to_vec();
        all.push(points[0]);
        return if front(0) { (vec![all], Vec::new()) } else { (Vec::new(), vec![all]) };
    };
    let mut front_runs: Vec<Vec<Pos2>> = Vec::new();
    let mut back_runs: Vec<Vec<Pos2>> = Vec::new();
    let mut run = vec![points[start]];
    let mut side = front(start);
    for k in 0..n {
        let i = (start + k) % n;
        if front(i) != side {
            let done = std::mem::take(&mut run);
            if side {
                front_runs.push(done)
            } else {
                back_runs.push(done)
            };
            run.push(points[i]);
            side = front(i);
        }
        run.push(points[(i + 1) % n]);
    }
    let done = std::mem::take(&mut run);
    if side {
        front_runs.push(done)
    } else {
        back_runs.push(done)
    };
    (front_runs, back_runs)
}

/// A resting ring's back half: its colour blended toward the theme's neutral secondary text tone,
/// so it reads as less saturated rather than merely translucent.
fn dim(colour: Color32, tokens: &Tokens) -> Color32 {
    const DIM: f32 = 0.68;
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * DIM).round() as u8;
    Color32::from_rgb(
        mix(colour.r(), tokens.text_secondary.r()),
        mix(colour.g(), tokens.text_secondary.g()),
        mix(colour.b(), tokens.text_secondary.b()),
    )
}

/// The theme colour of ring `axis`.
fn ring_colour(axis: Axis, tokens: &Tokens) -> Color32 {
    match axis {
        Axis::X => PINK,
        Axis::Y => tokens.success,
        Axis::Z => tokens.component,
    }
}

/// Whether the selection's chrome shows right now (the gizmo appears only with it). A gizmo drag
/// and a 3D-panel edit keep their interaction open, which is not the selection drag this hides
/// for. A field scrub hides the rest of the selection chrome, but a 3D edit keeps the gizmo: it is
/// what shows the rotation being scrubbed.
fn chrome_shown(app: &FigApp, ctx: &egui::Context) -> bool {
    if app.session.tool.dev_mode {
        return false;
    }
    let Ok(ds) = app.session.ds() else { return false };
    let editing_3d = ds.interaction.as_ref().is_some_and(|it| matches!(it.label.as_str(), "3D transform" | "Effect"));
    ds.selection.len() == 1
        && ds.text_edit.is_none()
        && ds.vector_edit.is_none()
        && (ds.interaction.is_none() || editing_3d || app.canvas.gizmo3d.is_some())
        && app.session.tool.overlay.measure_box.is_none()
        && (!app.hides_selection(ctx) || editing_3d)
}

/// The one selected layer whose gizmo shows right now, if any.
pub(crate) fn shown_layer(app: &FigApp, ctx: &egui::Context) -> Option<NodeId> {
    if !chrome_shown(app, ctx) {
        return None;
    }
    let ds = app.session.ds().ok()?;
    let [id] = ds.selection.as_slice() else { return None };
    projected(app, &ds.doc, *id)?;
    Some(*id)
}

/// The ring to highlight: the one being dragged for the whole drag (even if the pointer leaves
/// it), else the one under the pointer, by the same 6-point hit test the press uses.
pub(crate) fn highlighted_ring(app: &FigApp, doc: &Document, id: NodeId, ctx: &egui::Context) -> Option<Axis> {
    if let Some(drag) = app.canvas.gizmo3d {
        return Some(drag.axis);
    }
    if !can_start(app) {
        return None;
    }
    let pos = ctx.input(|i| i.pointer.hover_pos())?;
    if !app.canvas.rect.contains(pos) {
        return None;
    }
    // The canvas itself must have the pointer: a panel or popover over it comes first.
    let canvas = crate::a11y::canvas_id(ctx).and_then(|id| ctx.read_response(id))?;
    if !canvas.hovered() {
        return None;
    }
    projected(app, doc, id)?.hit(pos, HIT_PX)
}

/// Whether the gizmo may take a press right now: the Move tool, no gesture of its own, and no pan
/// or zoom tool holding the pointer. The hover highlight follows the same conditions.
fn can_start(app: &FigApp) -> bool {
    app.session.tool.tool == ToolId::Move
        && !app.session.tool.busy()
        && app.canvas.zoom_tool.is_none()
        && !app.canvas.space_pan
        && app.canvas.middle_pan.is_none()
}

/// Draw the gizmo of the one selected layer, when it has a 3D transform effect and the
/// selection's chrome shows.
pub(crate) fn draw(app: &FigApp, painter: &egui::Painter) {
    let Some(id) = shown_layer(app, painter.ctx()) else { return };
    let Ok(ds) = app.session.ds() else { return };
    let highlight = highlighted_ring(app, &ds.doc, id, painter.ctx());
    painter.extend(gizmo_shapes(app, &ds.doc, id, highlight));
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
        let last_parameter = apply(app, drag, at);
        app.canvas.gizmo3d = Some(Drag { last: at, last_parameter, ..drag });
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
    if !can_start(app) {
        return false;
    }
    let Some((axis, last_parameter)) = grab(app, ctx, pressed_at) else { return false };
    if app.session.begin_interaction("3D transform").is_err() {
        return false;
    }
    let drag = Drag { axis, last: pressed_at, last_parameter };
    if let Some(at) = hover.filter(|at| *at != pressed_at) {
        let last_parameter = apply(app, drag, at);
        app.canvas.gizmo3d = Some(Drag { last: at, last_parameter, ..drag });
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

/// The ring under `at` and, for a ring with projected area, the parameter the pointer maps to.
/// An edge-on ring turns by pointer movement along its line, so it has no parameter to remember.
fn grab(app: &FigApp, ctx: &egui::Context, at: Pos2) -> Option<(Axis, Option<f64>)> {
    let id = shown_layer(app, ctx)?;
    let ds = app.session.ds().ok()?;
    let geometry = projected(app, &ds.doc, id)?;
    let axis = geometry.hit(at, HIT_PX)?;
    let parameter = geometry.has_area(axis).then(|| geometry.nearest(axis, at).parameter);
    Some((axis, parameter))
}

/// The index of the effect the layer's 3D transform comes from: the first visible one, as
/// [`Node::transform_3d`] picks it. The whole effect goes back through `effect.set`.
fn transform_index(n: &Node) -> Option<usize> {
    n.effects.iter().position(|e| e.visible && matches!(e.kind, EffectKind::Transform3D(_)))
}

/// Turn the one selected layer's own 3D effect about `drag.axis` by the pointer's move since the
/// drag's last state, and return the ring parameter to remember. A ring with projected area uses
/// the shortest step between the pointer's old and new parameters; an edge-on ring uses the
/// pointer movement along its line, divided by its radius.
fn apply(app: &mut FigApp, drag: Drag, at: Pos2) -> Option<f64> {
    let Ok(ds) = app.session.ds() else { return drag.last_parameter };
    let [id] = ds.selection.as_slice() else { return drag.last_parameter };
    let id = *id;
    let Some(n) = ds.doc.node(id) else { return drag.last_parameter };
    let Some(i) = transform_index(n) else { return drag.last_parameter };
    let Some(mut effect) = n.effects.get(i).cloned() else { return drag.last_parameter };
    let Some(geometry) = projected(app, &ds.doc, id) else { return drag.last_parameter };
    let (angle, parameter) = if geometry.has_area(drag.axis) {
        let points = geometry.ring(drag.axis).len();
        let to = geometry.nearest(drag.axis, at).parameter;
        let from = drag.last_parameter.unwrap_or_else(|| geometry.nearest(drag.axis, drag.last).parameter);
        let step = wrapped_step(from, to, points) / points as f64 * 360.0;
        (step * drag.axis.parameter_sign(), Some(to))
    } else {
        let (direction, radius) = geometry.line(drag.axis);
        let distance = (at - drag.last).dot(direction);
        let angle = if radius > 0.5 { f64::from(distance / radius).to_degrees() } else { 0.0 };
        (angle, None)
    };
    let EffectKind::Transform3D(t) = &mut effect.kind else { return parameter };
    t.rotation = rotate_euler_local(t.rotation, drag.axis.local_axis(), angle);
    if let Err(e) = app.session.execute("effect.set", &json!({"ids": [id], "index": i, "effect": effect})) {
        app.failed("effect.set", &e);
    }
    parameter
}
