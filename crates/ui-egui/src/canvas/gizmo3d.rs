//! The 3D transform effect's on-canvas gizmo: a ring at the effect's origin and a horizontal and
//! a vertical axis through it, projected through the layer's 3D transform like the layer itself.
//!
//! The gizmo shows while exactly one visible layer with a visible 3D transform effect is selected
//! and the selection's own chrome shows: not in Dev Mode, while text or vector points are being
//! edited, while a measurement is shown, while the selection is hidden, or during a selection
//! drag (the drag's own preview covers it).

use egui::{Shape, Stroke};
use figcraft_doc::{Document, NodeId};
use figcraft_geom::Point;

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

/// The gizmo's shapes for layer `id`: the ring, then the horizontal and vertical axes. Empty when
/// the layer is hidden or has no visible 3D transform effect. Screen points go through the
/// layer's projected transform and [`FigApp::to_screen`], so a tilted or rotated layer's gizmo
/// follows the same projection as its fill.
pub(crate) fn gizmo_shapes(app: &FigApp, doc: &Document, id: NodeId) -> Vec<Shape> {
    let tokens = app.ui_context.as_ref().map_or_else(Tokens::light, Tokens::get);
    shapes(app, doc, id, &tokens)
}

/// [`gizmo_shapes`] with the colours the canvas draws with now.
fn shapes(app: &FigApp, doc: &Document, id: NodeId, tokens: &Tokens) -> Vec<Shape> {
    let Some(n) = doc.node(id).filter(|n| n.visible) else { return Vec::new() };
    let Some(effect) = n.transform_3d() else { return Vec::new() };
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
    let mut ring = Vec::with_capacity(RING_POINTS);
    for i in 0..RING_POINTS {
        let angle = std::f64::consts::TAU * i as f64 / RING_POINTS as f64;
        ring.push(to_screen(Point::new(origin.x + radius * angle.cos(), origin.y + radius * angle.sin())));
    }
    let len = AXIS * short;
    let horizontal = [to_screen(Point::new(origin.x - len, origin.y)), to_screen(Point::new(origin.x + len, origin.y))];
    let vertical = [to_screen(Point::new(origin.x, origin.y - len)), to_screen(Point::new(origin.x, origin.y + len))];
    vec![
        Shape::closed_line(ring, Stroke::new(WIDTH, tokens.component)),
        Shape::line_segment(horizontal, Stroke::new(WIDTH, tokens.success)),
        Shape::line_segment(vertical, Stroke::new(WIDTH, PINK)),
    ]
}

/// Whether the selection's chrome shows right now (the gizmo appears only with it).
fn chrome_shown(app: &FigApp, ctx: &egui::Context) -> bool {
    if app.session.tool.dev_mode {
        return false;
    }
    let Ok(ds) = app.session.ds() else { return false };
    ds.selection.len() == 1
        && ds.text_edit.is_none()
        && ds.vector_edit.is_none()
        && ds.interaction.is_none()
        && app.session.tool.overlay.measure_box.is_none()
        && !app.hides_selection(ctx)
}

/// Draw the gizmo of the one selected layer, when it has a 3D transform effect and the
/// selection's chrome shows.
pub(crate) fn draw(app: &FigApp, painter: &egui::Painter) {
    if !chrome_shown(app, painter.ctx()) {
        return;
    }
    let Ok(ds) = app.session.ds() else { return };
    let [id] = ds.selection.as_slice() else { return };
    let id = *id;
    let doc = ds.doc.clone();
    painter.extend(gizmo_shapes(app, &doc, id));
}
