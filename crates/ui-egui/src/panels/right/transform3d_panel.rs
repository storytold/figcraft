//! The floating 3D transform panel: an interactive preview of the effect and its controls.
//!
//! The panel opens over the canvas while a 3D transform effect row's settings are open in the
//! Design panel. The preview is a small cube that follows the effect's rotation; drag it to turn
//! Rotation X and Y. It illustrates the effect, it is not a render of the selection.

use egui::accesskit::{Role, Toggled};
use egui::{Align, Align2, CornerRadius, Id, Layout, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use figcraft_doc::{Document, Effect, EffectKind, NodeId, Transform3D};
use figcraft_geom::rotation_matrix;
use serde_json::json;

use super::{FigApp, block, effect_open, row, set_effect_open};
use crate::a11y;
use crate::i18n::tr;
use crate::icons::Icon;
use crate::theme::{Tokens, regular, semibold};
use crate::widgets::{self, GUTTER, Lead, PAD};

/// The panel's width, and the gap it keeps from the Design panel.
const WIDTH: f32 = 272.0;
const GAP: f32 = 12.0;
/// The narrowest screen that still leaves room for a panel beside the Design panel, and the
/// shortest that still holds the panel above the window's bottom edge.
const MIN_ROOM: f32 = 8.0;
const MIN_HEIGHT: f32 = 548.0;
/// Degrees of rotation per point dragged in the preview.
const DRAG_DEG_PER_PT: f64 = 0.5;
/// The back face switch's track, knob and knob inset.
const SWITCH_W: f32 = 28.0;
const SWITCH_H: f32 = 16.0;
const SWITCH_KNOB: f32 = 6.0;
const SWITCH_GAP: f32 = 2.0;

/// Draw effect `i`'s floating panel when its row settings are open, anchored at its row when
/// `anchor` is given. Returns whether a panel drew; the caller may show the inline fields when it
/// did not (a window too narrow to float it over the canvas).
pub(super) fn show(app: &mut FigApp, ctx: &egui::Context, doc: &Document, sel: &[NodeId], i: usize, anchor: Option<Rect>) -> bool {
    if !effect_open(ctx, i) {
        return false;
    }
    let targets = targets(doc, sel, i);
    if targets.is_empty() {
        return false;
    }
    let screen = ctx.content_rect();
    let panel = app.ui.right_panel_rect.unwrap_or(screen);
    let x = crate::popover::beside_panel(panel.x_range(), WIDTH, GAP, app.ui.mirrored);
    if x < screen.min.x + MIN_ROOM || x + WIDTH > screen.max.x - MIN_ROOM || screen.height() < MIN_HEIGHT {
        return false;
    }
    let y = anchor.map_or(panel.min.y + 64.0, |r| r.min.y);
    // The panel is about 518 points tall: keep it above the window's bottom edge, not only inside
    // it (constraining a panel that does not fit would run it off the top).
    let y = y.min(screen.max.y - 518.0).max(screen.min.y + MIN_ROOM);

    let mut close = false;
    let mut reset = false;
    egui::Area::new(Id::unique(("transform3d_panel", i))).order(egui::Order::Foreground).constrain(true).fixed_pos(pos2(x, y)).show(ctx, |ui| {
        ui.set_width(WIDTH);
        a11y::container(ui, Role::Group, tr("3D transform"));
        let tokens = Tokens::get(ui.ctx());
        let frame = egui::Frame::new()
            .fill(tokens.panel)
            .stroke(Stroke::new(1.0, tokens.border))
            .corner_radius(CornerRadius::same(8))
            .shadow(egui::epaint::Shadow { offset: [0, 4], blur: 16, spread: 0, color: tokens.shadow })
            .show(ui, |ui| {
                ui.set_width(WIDTH);
                ui.spacing_mut().item_spacing = vec2(GUTTER, 0.0);
                header(ui, tokens, &mut close);
                widgets::separator(ui);
                preview(ui, app, &targets, i, tokens, &mut reset);
                controls(ui, app, &targets, i);
                ui.add_space(8.0);
            });
        // The group's bounds are the panel's, not the area's offer to it.
        a11y::container_bounds(ui, frame.response.rect);
    });
    if reset {
        set(app, &targets, i, &|t| *t = Transform3D::default(), None);
    }
    // Escape closes the panel; a menu or picker above it takes the key first.
    let escape = !egui::Popup::is_any_open(ctx) && ctx.input(|i| i.key_pressed(egui::Key::Escape));
    if close || escape {
        set_effect_open(ctx, i, false);
    }
    true
}

/// The first 3D effect index whose settings are open on any selected layer, even when the layers'
/// effect lists differ and the Effects section cannot draw a shared row.
pub(super) fn open_index(ctx: &egui::Context, doc: &Document, sel: &[NodeId]) -> Option<usize> {
    let max = sel.iter().filter_map(|id| doc.node(*id)).map(|n| n.effects.len()).max().unwrap_or(0);
    (0..max).find(|i| {
        effect_open(ctx, *i)
            && sel.iter().any(|id| doc.node(*id).and_then(|n| n.effects.get(*i)).is_some_and(|e| matches!(e.kind, EffectKind::Transform3D(_))))
    })
}

/// The selected layers that carry a 3D transform at index `i`, with their whole effect. Effects
/// are matched by position, like the effect rows' own index.
fn targets(doc: &Document, sel: &[NodeId], i: usize) -> Vec<(NodeId, Effect)> {
    crate::selection_cache::with_nodes(doc, sel, |it| {
        let mut out = Vec::new();
        for n in it.flatten() {
            if let Some(e) = n.effects.get(i)
                && matches!(e.kind, EffectKind::Transform3D(_))
            {
                out.push((n.id, e.clone()));
            }
        }
        out
    })
}

/// The 3D transform in `e`.
fn transform(e: &Effect) -> Option<&Transform3D> {
    match &e.kind {
        EffectKind::Transform3D(t) => Some(t),
        _ => None,
    }
}

/// A value shared by every target, or `None` when they differ (shown as "Mixed").
fn shared<T: PartialEq>(targets: &[(NodeId, Effect)], f: impl Fn(&Transform3D) -> T) -> Option<T> {
    let (_, first) = targets.first()?;
    let first = f(transform(first)?);
    targets.iter().all(|(_, e)| transform(e).is_some_and(|t| f(t) == first)).then_some(first)
}

/// A field edit applied to each target's own effect: one value sets them all, while every other
/// value each layer had stays as it was. `scrub` is `Some(done)` while a scrub is live.
fn apply(app: &mut FigApp, targets: &[(NodeId, Effect)], i: usize, edit: Option<widgets::FieldEdit>, f: &dyn Fn(&mut Transform3D, f64)) {
    match edit {
        Some(widgets::FieldEdit::Set(v)) => set(app, targets, i, &|t| f(t, v), None),
        Some(widgets::FieldEdit::Scrub(v, done)) => set(app, targets, i, &|t| f(t, v), Some(done)),
        None => {}
    }
}

/// Send each target's whole effect with `f` applied to its 3D transform through `effect.set`.
/// Typed edits on several layers are one undo step; a scrub is one until it ends.
fn set(app: &mut FigApp, targets: &[(NodeId, Effect)], i: usize, f: &dyn Fn(&mut Transform3D), scrub: Option<bool>) {
    let edits: Vec<(NodeId, Effect)> = targets
        .iter()
        .filter_map(|(id, e)| {
            let mut e = e.clone();
            match &mut e.kind {
                EffectKind::Transform3D(t) => f(t),
                _ => return None,
            }
            Some((*id, e))
        })
        .collect();
    if edits.is_empty() {
        return;
    }
    if edits.len() == 1 && scrub.is_none() {
        for (id, effect) in edits {
            app.run("effect.set", json!({"ids": [id], "index": i, "effect": effect}));
        }
        return;
    }
    let _ = app.session.begin_interaction("3D transform");
    for (id, effect) in edits {
        if let Err(e) = app.session.execute("effect.set", &json!({"ids": [id], "index": i, "effect": effect})) {
            app.failed("effect.set", &e);
        }
    }
    if scrub.is_none() || scrub == Some(true) {
        let _ = app.session.commit_interaction();
    }
}

/// The title, its Beta badge and close. Reset sits on the preview, as in the reference.
fn header(ui: &mut Ui, tokens: Tokens, close: &mut bool) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
    let title = tr("3D transform");
    let galley = ui.painter().layout_no_wrap(title.to_string(), semibold(11.0), tokens.text);
    let title_w = galley.size().x;
    ui.painter().galley(pos2(rect.min.x + PAD, rect.center().y - galley.size().y / 2.0), galley, tokens.text);
    // A small badge after the title, on the selected-row token so it reads in both themes.
    let badge_text = tr("Beta");
    let badge_w = ui.painter().layout_no_wrap(badge_text.to_string(), semibold(9.0), tokens.text_secondary).size().x + 10.0;
    let badge = Rect::from_min_size(pos2(rect.min.x + PAD + title_w + 8.0, rect.center().y - 8.0), vec2(badge_w, 16.0));
    ui.painter().rect_filled(badge, CornerRadius::same(4), tokens.selected_row);
    ui.painter().text(badge.center(), Align2::CENTER_CENTER, badge_text, semibold(9.0), tokens.text_secondary);
    let badge_resp = ui.interact(badge, ui.scope_id().with("fx3d_beta"), Sense::hover());
    a11y::status(&badge_resp, badge_text, "");
    let close_rect = Rect::from_center_size(pos2(rect.max.x - 20.0, rect.center().y), vec2(24.0, 24.0));
    if widgets::icon_button_at(ui, ui.scope_id().with("fx3d_close"), close_rect, Icon::Close, tr("Close")) {
        *close = true;
    }
}

/// The cube's fixed viewing angle: the effect's rotation is applied under it, so the box reads as
/// three-dimensional even when the effect is at rest instead of as a flat square.
const PREVIEW_VIEW: [f64; 3] = [-25.0, -30.0, 0.0];
/// Half the cube's edge, in points.
const CUBE_HALF: f32 = 34.0;
/// The viewer's distance from the cube in cube units; the slight perspective gives it depth.
const CUBE_CAMERA: f64 = 6.0;

/// The cube's corners around its centre, in a `±1` box.
const CUBE_CORNERS: [[f64; 3]; 8] = [
    [-1.0, -1.0, -1.0],
    [1.0, -1.0, -1.0],
    [1.0, 1.0, -1.0],
    [-1.0, 1.0, -1.0],
    [-1.0, -1.0, 1.0],
    [1.0, -1.0, 1.0],
    [1.0, 1.0, 1.0],
    [-1.0, 1.0, 1.0],
];

/// The four corners of the face that stands for the layer's plane, at `z = 1`.
const CUBE_PLANE: [usize; 4] = [4, 5, 6, 7];

/// The cube's twelve edges as corner pairs.
const CUBE_EDGES: [(usize, usize); 12] = [(4, 5), (5, 6), (6, 7), (7, 4), (0, 1), (1, 2), (2, 3), (3, 0), (0, 4), (1, 5), (2, 6), (3, 7)];

/// A cube whose front face is the layer's plane, with the fixed pivot dot at its centre.
///
/// Dragging in the preview adds `dx * 0.5` to Rotation Y and `dy * 0.5` to Rotation X on every
/// target; Z is left to the Rotation field and the canvas ring. One drag is one undo step.
fn preview(ui: &mut Ui, app: &mut FigApp, targets: &[(NodeId, Effect)], i: usize, tokens: Tokens, reset: &mut bool) {
    let current = targets.first().and_then(|(_, e)| transform(e));
    let rotation = current.map_or([0.0; 3], |t| t.rotation);
    block(ui, 176.0, 8.0, |ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 160.0), Sense::hover());
        let id = Id::unique(("fx3d_preview", i));
        let resp = ui.interact(rect, id, Sense::drag());
        a11y::image(&resp, tr("Preview"));
        a11y::describe(&resp, tr("Drag to rotate"));
        paint_cube(ui, rect, rotation, tokens);
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(if resp.dragged() { egui::CursorIcon::Grabbing } else { egui::CursorIcon::Grab });
        }
        // The pointer position of the last frame, so each frame adds only its own movement.
        let last = id.with("last");
        if resp.drag_started() {
            let from = ui.input(|inp| inp.pointer.press_origin()).or_else(|| resp.interact_pointer_pos());
            if let Some(from) = from {
                ui.data_mut(|d| d.insert_temp(last, from));
                let _ = app.session.begin_interaction("3D transform");
            }
        }
        if resp.dragged()
            && let Some(at) = resp.interact_pointer_pos()
        {
            let before = ui.data(|d| d.get_temp::<Pos2>(last)).unwrap_or(at);
            ui.data_mut(|d| d.insert_temp(last, at));
            let delta = at - before;
            if delta != egui::Vec2::ZERO {
                rotate(app, targets, i, f64::from(delta.x) * DRAG_DEG_PER_PT, f64::from(delta.y) * DRAG_DEG_PER_PT);
            }
        }
        if resp.drag_stopped() {
            ui.data_mut(|d| d.remove_temp::<Pos2>(last));
            let _ = app.session.commit_interaction();
        }
        // The reset sits at the preview's bottom-right corner, out of the cube's way.
        let reset_rect = Rect::from_center_size(pos2(rect.max.x - 20.0, rect.max.y - 20.0), vec2(24.0, 24.0));
        if widgets::icon_button_at(ui, ui.scope_id().with("fx3d_preview_reset"), reset_rect, Icon::Reset, tr("Reset")) {
            *reset = true;
        }
    });
}

/// Add `dx` degrees to Rotation Y and `dy` to Rotation X on each target's own effect. The caller
/// keeps the interaction open across the drag, so the whole drag is one undo step.
fn rotate(app: &mut FigApp, targets: &[(NodeId, Effect)], i: usize, dx: f64, dy: f64) {
    for (id, e) in targets {
        let mut e = e.clone();
        match &mut e.kind {
            EffectKind::Transform3D(t) => {
                t.rotation[0] += dy;
                t.rotation[1] += dx;
            }
            _ => continue,
        }
        if let Err(err) = app.session.execute("effect.set", &json!({"ids": [id], "index": i, "effect": e})) {
            app.failed("effect.set", &err);
        }
    }
}

/// Paint the cube in `rect` as the effect's rotation would turn it.
///
/// Only the layer's plane is filled and outlined; the other faces stay transparent, so their
/// edges read as a wireframe. Edges behind the plane are drawn first and hidden by its fill, and
/// the edges in front are drawn over it. The cube turns about the preview's centre and the pivot
/// dot stays there; the layer's own Origin X/Y only moves the real layer on the canvas.
fn paint_cube(ui: &Ui, rect: Rect, rotation: [f64; 3], tokens: Tokens) {
    ui.painter().rect_filled(rect, CornerRadius::same(6), tokens.field);
    ui.painter().rect_stroke(rect, CornerRadius::same(6), Stroke::new(1.0, tokens.border), StrokeKind::Inside);
    let painter = ui.painter().with_clip_rect(rect);
    let effect = rotation_matrix(rotation);
    let view = rotation_matrix(PREVIEW_VIEW);
    let project = |p: [f64; 3]| {
        let [x, y, z] = rotate_point(view, rotate_point(effect, p));
        // A slight perspective: nearer corners grow, farther ones shrink.
        let near = CUBE_CAMERA / (CUBE_CAMERA - z);
        (rect.center() + vec2((x * near) as f32 * CUBE_HALF, (y * near) as f32 * CUBE_HALF), z)
    };
    let mut points = [Pos2::ZERO; CUBE_CORNERS.len()];
    let mut depths = [0.0; CUBE_CORNERS.len()];
    for (i, corner) in CUBE_CORNERS.into_iter().enumerate() {
        (points[i], depths[i]) = project(corner);
    }
    let plane = CUBE_PLANE;
    let plane_depth = plane.iter().map(|i| depths[*i]).sum::<f64>() / plane.len() as f64;
    let on_plane = |a: usize, b: usize| plane.contains(&a) && plane.contains(&b);
    let edge = Stroke::new(1.0, tokens.border_strong);
    for &(a, b) in &CUBE_EDGES {
        if !on_plane(a, b) && (depths[a] + depths[b]) / 2.0 < plane_depth {
            painter.line_segment([points[a], points[b]], edge);
        }
    }
    let face: Vec<Pos2> = plane.iter().map(|i| points[*i]).collect();
    painter.add(egui::Shape::convex_polygon(face, tokens.selected_row, Stroke::new(1.5, tokens.accent)));
    for &(a, b) in &CUBE_EDGES {
        if !on_plane(a, b) && (depths[a] + depths[b]) / 2.0 >= plane_depth {
            painter.line_segment([points[a], points[b]], edge);
        }
    }
    // The pivot is the preview's fixed centre: the cube turns about it, and Origin X/Y does not
    // move it in this illustration.
    painter.circle_filled(rect.center(), 3.5, tokens.accent);
}

/// `m * v` for a row-major 3×3 matrix.
fn rotate_point(m: [[f64; 3]; 3], v: [f64; 3]) -> [f64; 3] {
    [
        m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
        m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
        m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
    ]
}

/// Rotation X/Y/Z, Depth, the origin picker and its X/Y percentages, and the Show back face switch.
fn controls(ui: &mut Ui, app: &mut FigApp, targets: &[(NodeId, Effect)], i: usize) {
    let rotation = [shared(targets, |t| t.rotation[0]), shared(targets, |t| t.rotation[1]), shared(targets, |t| t.rotation[2])];
    let depth = shared(targets, |t| t.depth);
    let origin = shared(targets, |t| t.origin);
    let backface = shared(targets, |t| t.backface);

    widgets::sublabels(ui, tr("Rotation"), None);
    row(ui, 32.0, |ui| {
        let third = ((ui.available_width() - 2.0 * GUTTER) / 3.0).max(40.0);
        let edit = widgets::number_field(ui, Id::unique(("fx", "rotationX", i)), Lead::Text("X"), rotation[0], "°", third, 1.0);
        apply(app, targets, i, edit, &|t, v| t.rotation[0] = v);
        let edit = widgets::number_field(ui, Id::unique(("fx", "rotationY", i)), Lead::Text("Y"), rotation[1], "°", third, 1.0);
        apply(app, targets, i, edit, &|t, v| t.rotation[1] = v);
        let edit = widgets::number_field(ui, Id::unique(("fx", "rotationZ", i)), Lead::Text("Z"), rotation[2], "°", third, 1.0);
        apply(app, targets, i, edit, &|t, v| t.rotation[2] = v);
    });
    row(ui, 32.0, |ui| {
        let edit = widgets::number_field(ui, Id::unique(("fx", "depth", i)), Lead::Text(tr("Depth")), depth, "", ui.available_width(), 1.0);
        apply(app, targets, i, edit, &|t, v| t.depth = v);
    });

    widgets::sublabels(ui, tr("Origin"), None);
    block(ui, 104.0, 4.0, |ui| {
        ui.with_layout(Layout::top_down(Align::Center), |ui| {
            let [x, y] = origin.unwrap_or([50.0, 50.0]);
            if let Some([x, y]) = widgets::origin_grid::origin_grid(ui, x, y) {
                set(app, targets, i, &|t| t.origin = [x.clamp(0.0, 100.0), y.clamp(0.0, 100.0)], None);
            }
        });
    });
    row(ui, 32.0, |ui| {
        let pair = ((ui.available_width() - GUTTER) / 2.0).max(40.0);
        let edit = widgets::number_field(ui, Id::unique(("fx", "originX", i)), Lead::Text(tr("Origin X")), origin.map(|o| o[0]), "%", pair, 1.0);
        apply(app, targets, i, edit, &|t, v| t.origin[0] = v.clamp(0.0, 100.0));
        let edit = widgets::number_field(ui, Id::unique(("fx", "originY", i)), Lead::Text(tr("Origin Y")), origin.map(|o| o[1]), "%", pair, 1.0);
        apply(app, targets, i, edit, &|t, v| t.origin[1] = v.clamp(0.0, 100.0));
    });
    row(ui, 32.0, |ui| {
        if backface_switch(ui, backface, tr("Show back face"), i) {
            let on = backface.is_none_or(|v| !v);
            set(app, targets, i, &|t| t.backface = on, None);
        }
    });
}

/// A small back face switch: a rounded track with a knob, on when the effect shows the back.
///
/// `state` is `None` when the selection's values differ: the knob sits in the middle and screen
/// readers announce a mixed switch. Clicking the track or label toggles it; Space and Enter do too
/// while it has the keyboard.
fn backface_switch(ui: &mut Ui, state: Option<bool>, label: &str, i: usize) -> bool {
    let t = Tokens::get(ui.ctx());
    let galley = ui.painter().layout_no_wrap(label.to_string(), regular(11.0), t.text);
    let width = (SWITCH_W + 8.0 + galley.size().x).min(ui.available_width());
    let (rect, _) = ui.allocate_exact_size(vec2(width, widgets::FIELD_H), Sense::hover());
    let resp = ui.interact(rect, Id::unique(("fx", "backface", i)), Sense::click());
    // The existing toggle helper sets the name and the on/off state; AccessKit has a Switch role
    // and its mixed state, so use those for this control.
    a11y::toggle(&resp, label, state == Some(true));
    resp.ctx.accesskit_node_builder(resp.id, |n| {
        n.set_role(Role::Switch);
        if state.is_none() {
            n.set_toggled(Toggled::Mixed);
        }
    });
    let rtl = widgets::rtl(ui);
    let track =
        Rect::from_min_size(pos2(if rtl { rect.max.x - SWITCH_W } else { rect.min.x }, rect.center().y - SWITCH_H / 2.0), vec2(SWITCH_W, SWITCH_H));
    let on = state == Some(true);
    let fill = match (on, state.is_none(), resp.hovered()) {
        (true, _, true) => t.accent_hover,
        (true, _, false) => t.accent,
        (false, true, _) => t.border,
        (false, false, true) => t.pressed,
        (false, false, false) => t.border_strong,
    };
    ui.painter().rect_filled(track, CornerRadius::same(8), fill);
    if resp.hovered() && !on {
        ui.painter().rect_stroke(track, CornerRadius::same(8), Stroke::new(1.0, t.text_tertiary), StrokeKind::Inside);
    }
    let knob_x = match state {
        Some(true) => track.max.x - SWITCH_KNOB - SWITCH_GAP,
        Some(false) => track.min.x + SWITCH_KNOB + SWITCH_GAP,
        None => track.center().x,
    };
    ui.painter().circle_filled(pos2(knob_x, track.center().y), SWITCH_KNOB, if on { t.accent_on } else { t.icon });
    let label_pos = if rtl {
        pos2(track.min.x - 8.0 - galley.size().x, rect.center().y - galley.size().y / 2.0)
    } else {
        pos2(track.max.x + 8.0, rect.center().y - galley.size().y / 2.0)
    };
    ui.painter().galley(label_pos, galley, t.text);
    resp.clicked()
}
