//! Rounded-rectangle polygon clipping for `egui::Mesh` and tiled fills.
//!
//! `egui::Painter::with_clip_rect` only supports axis-aligned rectangular clipping, so custom
//! meshes (SV square, hue/alpha sliders, gradient bars, textured image wells) and tiled
//! checkerboards need geometry clipped to the rounded-rect silhouette so sharp corners never
//! poke out behind rounded strokes.

use std::f32::consts::{FRAC_PI_2, PI};

use egui::epaint::Vertex;
use egui::{Color32, Mesh, Pos2, Rect, pos2};

/// Number of segments used per quarter-circle corner arc.
const CORNER_STEPS: usize = 8;

/// Clockwise convex polygon approximating the rounded rectangle `(rect, radius)` in screen
/// coordinates (`+x` right, `+y` down).
pub(crate) fn rounded_rect_points(rect: Rect, radius: f32) -> Vec<Pos2> {
    if !rect.is_positive() {
        return Vec::new();
    }
    let r = radius.clamp(0.0, rect.width().min(rect.height()) * 0.5);
    if r <= 1e-4 {
        return vec![rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()];
    }
    let corners = [
        (pos2(rect.max.x - r, rect.min.y + r), -FRAC_PI_2, 0.0),
        (pos2(rect.max.x - r, rect.max.y - r), 0.0, FRAC_PI_2),
        (pos2(rect.min.x + r, rect.max.y - r), FRAC_PI_2, PI),
        (pos2(rect.min.x + r, rect.min.y + r), PI, PI + FRAC_PI_2),
    ];
    let mut pts = Vec::with_capacity(4 * (CORNER_STEPS + 1));
    for (center, start, end) in corners {
        for i in 0..=CORNER_STEPS {
            let t = i as f32 / CORNER_STEPS as f32;
            let a = start + (end - start) * t;
            let p = pos2(center.x + r * a.cos(), center.y + r * a.sin());
            if pts.last().is_none_or(|prev: &Pos2| prev.distance_sq(p) > 1e-8) {
                pts.push(p);
            }
        }
    }
    if pts.len() > 1
        && let (Some(first), Some(last)) = (pts.first(), pts.last())
        && first.distance_sq(*last) <= 1e-8
    {
        pts.pop();
    }
    pts
}

/// Whether `p` lies inside (or on the boundary of) the rounded rectangle `(rect, radius)`.
pub(crate) fn point_in_rounded_rect(p: Pos2, rect: Rect, radius: f32) -> bool {
    const EPS: f32 = 1e-3;
    if !rect.expand(EPS).contains(p) {
        return false;
    }
    let r = radius.clamp(0.0, rect.width().min(rect.height()) * 0.5);
    if r <= 1e-4 {
        return true;
    }
    let dx = (rect.min.x + r - p.x).max(0.0).max(p.x - (rect.max.x - r));
    let dy = (rect.min.y + r - p.y).max(0.0).max(p.y - (rect.max.y - r));
    dx * dx + dy * dy <= (r + EPS) * (r + EPS)
}

/// Whether `sub` intersects any of the four `r × r` corner-arc regions of `bounds`.
pub(crate) fn touches_corner(sub: Rect, bounds: Rect, r: f32) -> bool {
    if r <= 1e-4 {
        return false;
    }
    let near_x = sub.min.x < bounds.min.x + r || sub.max.x > bounds.max.x - r;
    let near_y = sub.min.y < bounds.min.y + r || sub.max.y > bounds.max.y - r;
    near_x && near_y
}

/// Signed distance (unnormalized) of `p` inside the half-plane of clockwise edge `a -> b`.
#[inline]
fn signed_inside(a: Pos2, b: Pos2, p: Pos2) -> f32 {
    (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x)
}

/// Linearly interpolate two premultiplied RGBA colours.
#[inline]
fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let ch = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round().clamp(0.0, 255.0) as u8;
    Color32::from_rgba_premultiplied(ch(a.r(), b.r()), ch(a.g(), b.g()), ch(a.b(), b.b()), ch(a.a(), b.a()))
}

#[inline]
fn lerp_vertex(a: Vertex, b: Vertex, t: f32) -> Vertex {
    Vertex { pos: a.pos.lerp(b.pos, t), uv: a.uv.lerp(b.uv, t), color: lerp_color(a.color, b.color, t) }
}

/// Clip a polyline against the rounded rectangle `(rect, radius)` using Cyrus-Beck segment
/// clipping, returning contiguous runs that stay inside the rounded boundary.
#[cfg(test)]
pub(crate) fn clip_polyline_to_rounded_rect(points: &[Pos2], rect: Rect, radius: f32) -> Vec<Vec<Pos2>> {
    if points.len() < 2 || !rect.is_positive() {
        return Vec::new();
    }
    let clip = rounded_rect_points(rect, radius);
    if clip.len() < 3 {
        return Vec::new();
    }
    let mut runs: Vec<Vec<Pos2>> = Vec::new();
    for seg in points.windows(2) {
        let p0 = seg[0];
        let p1 = seg[1];
        let mut t0 = 0.0f32;
        let mut t1 = 1.0f32;
        let mut visible = true;
        for i in 0..clip.len() {
            let a = clip[i];
            let b = clip[(i + 1) % clip.len()];
            let d0 = signed_inside(a, b, p0);
            let d1 = signed_inside(a, b, p1);
            if d0 < 0.0 && d1 < 0.0 {
                visible = false;
                break;
            }
            if d0 < 0.0 || d1 < 0.0 {
                let denom = d0 - d1;
                if denom.abs() > 1e-12 {
                    let t = (d0 / denom).clamp(0.0, 1.0);
                    if d0 < 0.0 {
                        t0 = t0.max(t);
                    } else {
                        t1 = t1.min(t);
                    }
                    if t0 > t1 {
                        visible = false;
                        break;
                    }
                }
            }
        }
        if !visible {
            continue;
        }
        let q0 = p0.lerp(p1, t0);
        let q1 = p0.lerp(p1, t1);
        if q0.distance_sq(q1) <= 1e-8 {
            continue;
        }
        match runs.last_mut() {
            Some(run) if run.last().is_some_and(|prev| prev.distance_sq(q0) <= 1e-6) => {
                run.push(q1);
            }
            _ => runs.push(vec![q0, q1]),
        }
    }
    runs
}

/// Clip a convex polygon of positions against a clockwise convex clip polygon using
/// Sutherland-Hodgman clipping.
pub(crate) fn clip_rect_against_poly(cell: Rect, clip: &[Pos2]) -> Vec<Pos2> {
    if clip.len() < 3 || !cell.is_positive() {
        return Vec::new();
    }
    let mut poly = vec![cell.left_top(), cell.right_top(), cell.right_bottom(), cell.left_bottom()];
    let mut next = Vec::with_capacity(poly.len() + 4);
    for i in 0..clip.len() {
        let a = clip[i];
        let b = clip[(i + 1) % clip.len()];
        next.clear();
        let Some(&last) = poly.last() else {
            break;
        };
        let mut prev = last;
        let mut prev_d = signed_inside(a, b, prev);
        for &curr in &poly {
            let curr_d = signed_inside(a, b, curr);
            let prev_in = prev_d >= 0.0;
            let curr_in = curr_d >= 0.0;
            if prev_in != curr_in {
                let denom = prev_d - curr_d;
                let t = if denom.abs() > 1e-12 { (prev_d / denom).clamp(0.0, 1.0) } else { 0.0 };
                next.push(prev.lerp(curr, t));
            }
            if curr_in {
                next.push(curr);
            }
            prev = curr;
            prev_d = curr_d;
        }
        std::mem::swap(&mut poly, &mut next);
    }
    poly.dedup_by(|a, b| a.distance_sq(*b) <= 1e-8);
    if poly.len() > 1
        && let (Some(first), Some(last)) = (poly.first(), poly.last())
        && first.distance_sq(*last) <= 1e-8
    {
        poly.pop();
    }
    poly
}

/// Clip an `egui::Mesh` to the rounded rectangle `(rect, radius)`, preserving texture id, UVs,
/// and vertex colours across clipped edges.
pub(crate) fn clip_mesh_to_rounded_rect(mesh: &Mesh, rect: Rect, radius: f32) -> Mesh {
    let r = radius.clamp(0.0, rect.width().min(rect.height()) * 0.5);
    if r <= 1e-4 {
        return mesh.clone();
    }
    let clip = rounded_rect_points(rect, r);
    if clip.len() < 3 {
        return Mesh::with_texture(mesh.texture_id);
    }
    let mut out = Mesh::with_texture(mesh.texture_id);
    let mut poly: Vec<Vertex> = Vec::with_capacity(16);
    let mut next: Vec<Vertex> = Vec::with_capacity(16);

    for tri in mesh.indices.chunks_exact(3) {
        let v0 = mesh.vertices[tri[0] as usize];
        let v1 = mesh.vertices[tri[1] as usize];
        let v2 = mesh.vertices[tri[2] as usize];

        let tri_bounds = Rect::from_points(&[v0.pos, v1.pos, v2.pos]);
        if !tri_bounds.intersects(rect) {
            continue;
        }
        if rect.contains_rect(tri_bounds) && !touches_corner(tri_bounds, rect, r) {
            let base = out.vertices.len() as u32;
            out.vertices.extend_from_slice(&[v0, v1, v2]);
            out.indices.extend_from_slice(&[base, base + 1, base + 2]);
            continue;
        }

        poly.clear();
        poly.extend_from_slice(&[v0, v1, v2]);
        for i in 0..clip.len() {
            let a = clip[i];
            let b = clip[(i + 1) % clip.len()];
            next.clear();
            let Some(&last) = poly.last() else {
                break;
            };
            let mut prev = last;
            let mut prev_d = signed_inside(a, b, prev.pos);
            for &curr in &poly {
                let curr_d = signed_inside(a, b, curr.pos);
                let prev_in = prev_d >= 0.0;
                let curr_in = curr_d >= 0.0;
                if prev_in != curr_in {
                    let denom = prev_d - curr_d;
                    let t = if denom.abs() > 1e-12 { (prev_d / denom).clamp(0.0, 1.0) } else { 0.0 };
                    next.push(lerp_vertex(prev, curr, t));
                }
                if curr_in {
                    next.push(curr);
                }
                prev = curr;
                prev_d = curr_d;
            }
            std::mem::swap(&mut poly, &mut next);
        }

        if poly.len() >= 3 {
            let base = out.vertices.len() as u32;
            out.vertices.extend_from_slice(&poly);
            for i in 1..(poly.len() as u32 - 1) {
                out.indices.extend_from_slice(&[base, base + i, base + i + 1]);
            }
        }
    }
    out
}

/// Build a thick stroke mesh along `points` with `width` and `color`, clipped directly to the
/// rounded rectangle `(rect, radius)` so strokes close to the edge remain visible while zero
/// outer stroke geometry escapes the rounded corners.
pub(crate) fn clipped_polyline_stroke_mesh(points: &[Pos2], width: f32, color: Color32, rect: Rect, radius: f32) -> Mesh {
    if points.len() < 2 || width <= 0.0 || !rect.is_positive() {
        return Mesh::default();
    }
    let hw = width * 0.5;
    let mut m = Mesh::default();
    let mut prev_seg = false;
    for pair in points.windows(2) {
        let a = pair[0];
        let b = pair[1];
        let d = b - a;
        let len = d.length();
        if len <= 1e-5 {
            continue;
        }
        let n = egui::vec2(-d.y / len, d.x / len) * hw;
        if prev_seg {
            // Fill interior vertex joins with a small 6-gon of radius `hw` to avoid bend notches
            // without creating miter spikes.
            const JOIN_STEPS: usize = 6;
            let center = m.vertices.len() as u32;
            m.colored_vertex(a, color);
            for k in 0..JOIN_STEPS {
                let ang = (k as f32 / JOIN_STEPS as f32) * std::f32::consts::TAU;
                m.colored_vertex(pos2(a.x + hw * ang.cos(), a.y + hw * ang.sin()), color);
            }
            for k in 0..JOIN_STEPS as u32 {
                let next = (k + 1) % JOIN_STEPS as u32;
                m.add_triangle(center, center + 1 + k, center + 1 + next);
            }
        }
        let base = m.vertices.len() as u32;
        m.colored_vertex(a - n, color);
        m.colored_vertex(a + n, color);
        m.colored_vertex(b + n, color);
        m.colored_vertex(b - n, color);
        m.add_triangle(base, base + 1, base + 2);
        m.add_triangle(base, base + 2, base + 3);
        prev_seg = true;
    }
    if m.is_empty() {
        return m;
    }
    clip_mesh_to_rounded_rect(&m, rect, radius)
}

/// Build a horizontal multi-stop gradient mesh across `rect` from `n` segments sampled by `sample`,
/// clipped to the rounded rectangle `(rect, radius)`.
pub(crate) fn gradient_strip_mesh(rect: Rect, radius: f32, segments: usize, mut sample: impl FnMut(f32) -> Color32) -> Mesh {
    let n = segments.max(1);
    let mut m = Mesh::default();
    for i in 0..=n {
        let t = i as f32 / n as f32;
        let x = rect.min.x + t * rect.width();
        let c = sample(t);
        m.colored_vertex(pos2(x, rect.min.y), c);
        m.colored_vertex(pos2(x, rect.max.y), c);
        if i > 0 {
            let k = (i * 2) as u32;
            m.add_triangle(k - 2, k - 1, k);
            m.add_triangle(k - 1, k, k + 1);
        }
    }
    clip_mesh_to_rounded_rect(&m, rect, radius)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::vec2;

    #[test]
    fn clipped_quad_excludes_sharp_corners_and_stays_inside_rounded_rect() {
        let rect = Rect::from_min_size(pos2(10.0, 20.0), vec2(100.0, 100.0));
        let radius = 8.0;
        let mut m = Mesh::default();
        for (p, c) in [
            (rect.left_top(), Color32::WHITE),
            (rect.right_top(), Color32::RED),
            (rect.right_bottom(), Color32::BLACK),
            (rect.left_bottom(), Color32::BLACK),
        ] {
            m.colored_vertex(p, c);
        }
        m.add_triangle(0, 1, 2);
        m.add_triangle(0, 2, 3);

        let clipped = clip_mesh_to_rounded_rect(&m, rect, radius);
        assert!(clipped.vertices.len() > 4, "rounded corners add arc vertices");
        assert!(clipped.indices.len() >= 6);
        for v in &clipped.vertices {
            assert!(point_in_rounded_rect(v.pos, rect, radius), "vertex {:?} escaped rounded rect", v.pos);
            for corner in [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()] {
                assert!(v.pos.distance(corner) > 1.0, "sharp corner {corner:?} must be clipped away");
            }
        }
    }

    #[test]
    fn pill_mesh_has_no_sharp_corners_and_keeps_endpoints() {
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(176.0, 12.0));
        let r = rect.height() * 0.5;
        let clipped = gradient_strip_mesh(rect, r, 12, |t| if t < 0.5 { Color32::RED } else { Color32::BLUE });
        assert!(!clipped.vertices.is_empty());
        let min_x = clipped.vertices.iter().map(|v| v.pos.x).fold(f32::INFINITY, f32::min);
        let max_x = clipped.vertices.iter().map(|v| v.pos.x).fold(f32::NEG_INFINITY, f32::max);
        assert!((min_x - rect.min.x).abs() < 1e-3);
        assert!((max_x - rect.max.x).abs() < 1e-3);
        for v in &clipped.vertices {
            assert!(point_in_rounded_rect(v.pos, rect, r), "vertex {:?} escaped pill", v.pos);
        }
    }

    #[test]
    fn corner_checker_cell_is_clipped_inside_rounded_rect() {
        let bounds = Rect::from_min_size(pos2(0.0, 0.0), vec2(40.0, 40.0));
        let r = 4.0;
        let clip = rounded_rect_points(bounds, r);
        let corner_cell = Rect::from_min_size(pos2(0.0, 0.0), vec2(8.0, 8.0));
        let poly = clip_rect_against_poly(corner_cell, &clip);
        assert!(poly.len() > 4, "top-left corner cell should be beveled by arc");
        for p in &poly {
            assert!(point_in_rounded_rect(*p, bounds, r), "point {p:?} outside rounded bounds");
            assert!(p.distance(pos2(0.0, 0.0)) > 1.0, "sharp (0,0) corner removed");
        }
    }

    fn shapes_from(paint_fn: impl FnOnce(&egui::Painter)) -> Vec<egui::Shape> {
        let ctx = egui::Context::default();
        let mut paint_fn = Some(paint_fn);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                if let Some(f) = paint_fn.take() {
                    f(ui.painter());
                }
            });
        });
        out.textures_delta.clear();
        let mut flat = Vec::new();
        fn collect(shapes: &[egui::epaint::ClippedShape], out: &mut Vec<egui::Shape>) {
            for s in shapes {
                push_shape(&s.shape, out);
            }
        }
        fn push_shape(shape: &egui::Shape, out: &mut Vec<egui::Shape>) {
            if let egui::Shape::Vec(v) = shape {
                for child in v {
                    push_shape(child, out);
                }
            } else {
                out.push(shape.clone());
            }
        }
        collect(&out.shapes, &mut flat);
        flat
    }

    fn assert_shapes_within_rounded_rect(shapes: &[egui::Shape], bounds: Rect, radius: f32) {
        let corners = [bounds.left_top(), bounds.right_top(), bounds.right_bottom(), bounds.left_bottom()];
        for shape in shapes {
            match shape {
                egui::Shape::Rect(r) if r.fill != Color32::TRANSPARENT && bounds.contains_rect(r.rect) => {
                    // Any filled rect touching an outer corner must carry the matching corner radius.
                    let rect = r.rect;
                    if (rect.min.x - bounds.min.x).abs() < 0.5 && (rect.min.y - bounds.min.y).abs() < 0.5 {
                        assert!(f32::from(r.corner_radius.nw) >= radius - 0.5, "nw corner unrounded: {r:?}");
                    }
                    if (rect.max.x - bounds.max.x).abs() < 0.5 && (rect.min.y - bounds.min.y).abs() < 0.5 {
                        assert!(f32::from(r.corner_radius.ne) >= radius - 0.5, "ne corner unrounded: {r:?}");
                    }
                    if (rect.max.x - bounds.max.x).abs() < 0.5 && (rect.max.y - bounds.max.y).abs() < 0.5 {
                        assert!(f32::from(r.corner_radius.se) >= radius - 0.5, "se corner unrounded: {r:?}");
                    }
                    if (rect.min.x - bounds.min.x).abs() < 0.5 && (rect.max.y - bounds.max.y).abs() < 0.5 {
                        assert!(f32::from(r.corner_radius.sw) >= radius - 0.5, "sw corner unrounded: {r:?}");
                    }
                }
                egui::Shape::Path(p) => {
                    for pt in &p.points {
                        assert!(point_in_rounded_rect(*pt, bounds, radius), "path point {pt:?} escaped rounded rect");
                    }
                }
                egui::Shape::Mesh(m) => {
                    for v in &m.vertices {
                        assert!(point_in_rounded_rect(v.pos, bounds, radius), "mesh vertex {:?} escaped rounded rect", v.pos);
                        for c in corners {
                            assert!(v.pos.distance(c) > 0.5, "sharp corner {c:?} was not clipped from mesh");
                        }
                    }
                }
                _ => {}
            }
        }
    }

    #[test]
    fn checker_rounded_clips_all_corner_cells() {
        let bounds = Rect::from_min_size(pos2(20.0, 20.0), vec2(48.0, 32.0));
        let shapes = shapes_from(|p| crate::widgets::checker_rounded(p, bounds, 8.0, 4.0));
        assert_shapes_within_rounded_rect(&shapes, bounds, 4.0);
    }

    #[test]
    fn paint_swatch_clips_solid_translucent_and_gradient_corners() {
        use figcraft_color::{Color, Gradient, GradientKind, Paint};
        let bounds = Rect::from_min_size(pos2(20.0, 20.0), vec2(16.0, 16.0));
        let paints = [
            Paint::solid(Color::from_rgba8(0xB4, 0xF0, 0x56, 255)),
            Paint::solid(Color::new(0.2, 0.6, 0.9, 0.5)),
            Paint::gradient(Gradient::default_for(GradientKind::Linear, Color::from_rgba8(255, 0, 0, 255))),
        ];
        for paint in &paints {
            let shapes = shapes_from(|p| crate::widgets::paint_swatch(p, bounds, paint));
            assert_shapes_within_rounded_rect(&shapes, bounds, 2.0);
        }
    }

    #[test]
    fn polyline_across_rounded_corners_is_clipped_inside() {
        let bounds = Rect::from_min_size(pos2(10.0, 10.0), vec2(100.0, 100.0));
        let r = 12.0;
        let line = [pos2(0.0, 12.0), pos2(12.0, 12.0), pos2(12.0, 0.0), pos2(50.0, 50.0), pos2(108.0, 108.0)];
        let runs = clip_polyline_to_rounded_rect(&line, bounds, r);
        assert!(!runs.is_empty());
        for run in &runs {
            assert!(run.len() >= 2);
            for p in run {
                assert!(point_in_rounded_rect(*p, bounds, r), "polyline point {p:?} escaped rounded rect");
            }
        }
        // A line strictly across the clipped-off top-left corner yields nothing.
        let outside = [pos2(10.0, 11.0), pos2(11.0, 10.0)];
        assert!(clip_polyline_to_rounded_rect(&outside, bounds, r).is_empty());
    }

    #[test]
    fn clipped_polyline_stroke_mesh_keeps_near_edge_contour_inside_rounded_rect() {
        let rect = Rect::from_min_size(pos2(20.0, 20.0), vec2(208.0, 208.0));
        let radius = 6.0;
        // Normal AA light-colour contour over #757575 at hue 120° sits ~1.04–2.26pt from top/left.
        let pts = [pos2(rect.min.x, rect.min.y + 2.26), pos2(rect.min.x + 4.33, rect.min.y + 1.04)];
        for (width, color) in [(3.0, Color32::from_black_alpha(80)), (1.5, Color32::WHITE)] {
            let mesh = clipped_polyline_stroke_mesh(&pts, width, color, rect, radius);
            assert!(!mesh.is_empty(), "near-edge contour stroke width {width} must remain visible");
            for v in &mesh.vertices {
                assert!(point_in_rounded_rect(v.pos, rect, radius), "stroke vertex {:?} escaped rounded rect for width {width}", v.pos);
            }
        }
    }
}
