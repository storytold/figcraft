use super::{
    Color32, FRAC_PI_2, FRAC_PI_4, ICON_STROKE, Icon, Mesh, PI, Painter, Pos2, Rect, Shape, Stroke, TAU, Vec2, arc_pts, capsule, pos2, triangulate,
    vec2,
};

// Dimensions below are in grid units except for the shared toolbar weight, in points.
const EDGE: f32 = 0.65;

struct P<'a> {
    painter: &'a Painter,
    o: Pos2,
    s: f32,
    /// One physical pixel, in points.
    px: f32,
    stroke: Stroke,
    color: Color32,
}

impl P<'_> {
    fn raw(&self, x: f32, y: f32) -> Pos2 {
        pos2(self.o.x + x * self.s, self.o.y + y * self.s)
    }

    /// Bring hairlines slightly closer to a pixel centre. The correction goes to zero
    /// on a pixel boundary (preserving symmetry) and disappears by two physical pixels.
    fn hint(&self, coord: f32) -> f32 {
        let d = (coord / self.px).rem_euclid(1.0) - 0.5;
        let strength = (2.0 - self.stroke.width / self.px).clamp(0.0, 1.0);
        coord - self.px * strength * d * (1.0 - 4.0 * d * d)
    }

    fn sp(&self, x: f32, y: f32) -> Pos2 {
        let q = self.raw(x, y);
        pos2(self.hint(q.x), self.hint(q.y))
    }

    /// Keep the ruled marks of Frame and Text pixel-aligned at control sizes.
    /// Once the stroke spans three pixels, its rounded ends are visible too.
    fn rule(&self, x0: f32, y0: f32, x1: f32, y1: f32) {
        if self.stroke.width > 2.5 * self.px {
            self.line(x0, y0, x1, y1);
        } else {
            self.painter.line_segment([self.raw(x0, y0), self.raw(x1, y1)], self.stroke);
        }
    }

    /// A single capsule keeps the end caps and body in one antialiased contour.
    fn line(&self, x0: f32, y0: f32, x1: f32, y1: f32) {
        let (mut a, mut b) = (self.raw(x0, y0), self.raw(x1, y1));
        if y0 == y1 {
            a.y = self.hint(a.y);
            b.y = a.y;
        } else if x0 == x1 {
            a.x = self.hint(a.x);
            b.x = a.x;
        }
        let r = 0.5 * self.stroke.width;
        if a == b {
            self.painter.circle_filled(a, r, self.color);
            return;
        }
        let pts = capsule((a.x, a.y), (b.x, b.y), r).into_iter().map(|(x, y)| pos2(x, y)).collect();
        self.painter.add(Shape::convex_polygon(pts, self.color, Stroke::NONE));
    }

    /// Round the bends of an open or closed polyline. Ends of an open path stay put.
    /// For very short edges adjacent corners may meet at the midpoint.
    fn bent_points(&self, pts: &[(f32, f32)], closed: bool, trim: f32) -> Vec<Pos2> {
        let n = pts.len();
        let mut path = Vec::with_capacity(n * 5);
        for (i, &(x, y)) in pts.iter().enumerate() {
            let incoming = pts[(i + n - 1) % n];
            let outgoing = pts[(i + 1) % n];
            let first = !closed && i == 0;
            let last = !closed && i + 1 == n;
            let mut q = self.raw(x, y);
            if (!first && x == incoming.0) || (!last && x == outgoing.0) {
                q.x = self.hint(q.x);
            }
            if (!first && y == incoming.1) || (!last && y == outgoing.1) {
                q.y = self.hint(q.y);
            }
            if first || last || trim <= 0.0 {
                path.push(q);
                continue;
            }
            let toward = |(u, v): (f32, f32)| {
                let edge = vec2(u - x, v - y);
                edge * (trim / edge.length()).min(0.5) * self.s
            };
            let (a, b) = (toward(incoming), toward(outgoing));
            for step in 0..=4 {
                let t = step as f32 * 0.25;
                path.push(q + a * (1.0 - t).powi(2) + b * t.powi(2));
            }
        }
        path
    }

    fn bends(&self, pts: &[(f32, f32)], closed: bool, trim: f32) {
        self.stroke_pts(self.bent_points(pts, closed, trim), closed);
    }

    /// The active pointer is a mesh in the toolbar. Tessellate its rounded outline
    /// with the same physical-pixel feathering as the rest of the set.
    fn pointer(&self, vertices: &[(f32, f32)], trim: f32) {
        let points = self.bent_points(vertices, true, trim);
        let mut path = egui::epaint::tessellator::Path::default();
        path.add_line_loop(&points);
        let mut mesh = Mesh::default();
        path.stroke_closed(self.px, &self.stroke.into(), &mut mesh);
        self.painter.add(Shape::mesh(mesh));
    }

    fn poly(&self, pts: &[(f32, f32)], closed: bool) {
        self.bends(pts, closed, EDGE);
    }

    fn rounded(&self, vertices: &[(f32, f32)], trim: f32) {
        self.bends(vertices, true, trim);
    }

    /// Literal points for sampled curves, capsules and deliberately sharp outlines.
    fn path(&self, pts: &[(f32, f32)], closed: bool) {
        self.stroke_pts(pts.iter().map(|&(x, y)| self.raw(x, y)).collect(), closed);
    }

    /// Arc samples can coincide at the seam. Remove them before deriving normals.
    fn clean(&self, v: &mut Vec<Pos2>, closed: bool) {
        let epsilon = 0.001 * self.px;
        v.dedup_by(|a, b| a.distance(*b) < epsilon);
        if closed && v.len() > 2 && v[0].distance(v[v.len() - 1]) < epsilon {
            v.pop();
        }
    }

    fn stroke_pts(&self, mut v: Vec<Pos2>, closed: bool) {
        self.clean(&mut v, closed);
        if v.len() < 2 {
            return;
        }
        if closed {
            self.painter.add(Shape::closed_line(v, self.stroke));
        } else {
            self.rounded_stroke(&v);
        }
    }

    /// Sweep one strip from cap to cap at every scale and opacity. At the
    /// one-pixel minimum the two fringes meet on the centreline.
    fn rounded_stroke(&self, points: &[Pos2]) {
        let inner = (self.stroke.width - self.px) * 0.5;
        let outer = inner + self.px;
        let steps = (outer / self.px).ceil().clamp(4.0, 24.0) as usize;
        let sections = points.len() + 2 * steps;
        let mut mesh = Mesh::default();
        mesh.reserve_vertices(4 * sections);
        mesh.reserve_triangles(6 * (sections - 1));
        let mut section = |p: Pos2, forward: Vec2, side: Vec2| {
            let start = mesh.vertices.len() as u32;
            let (left, right) = (forward + side, forward - side);
            mesh.colored_vertex(p + left * outer, Color32::TRANSPARENT);
            mesh.colored_vertex(p + left * inner, self.color);
            mesh.colored_vertex(p + right * inner, self.color);
            mesh.colored_vertex(p + right * outer, Color32::TRANSPARENT);
            if start > 0 {
                for i in start..start + 3 {
                    mesh.add_triangle(i - 4, i - 3, i);
                    mesh.add_triangle(i, i - 3, i + 1);
                }
            }
        };

        // Each cap fans out from its tip to the full width of the line.
        let mut direction = (points[1] - points[0]).normalized();
        let angle = |i: usize| (FRAC_PI_2 * i as f32 / steps as f32).sin_cos();
        for i in 0..=steps {
            let (s, c) = angle(i);
            section(points[0], -direction * c, direction.rot90() * s);
        }
        for joint in points.windows(3) {
            let next = (joint[2] - joint[1]).normalized();
            let normal = (direction + next).rot90() * 0.5;
            section(joint[1], Vec2::ZERO, normal / normal.length_sq().max(0.5));
            direction = next;
        }
        for i in 0..=steps {
            let (s, c) = angle(i);
            section(points[points.len() - 1], direction * s, direction.rot90() * c);
        }
        self.painter.add(Shape::mesh(mesh));
    }

    /// A filled polygon, convex or not. Give concave silhouettes the same one-pixel
    /// antialias fringe as a convex fill without adding a separate stroke.
    fn fill(&self, pts: &[(f32, f32)]) {
        let mut v: Vec<Pos2> = pts.iter().map(|&(x, y)| self.raw(x, y)).collect();
        self.clean(&mut v, true);
        let n = v.len();
        if n < 3 {
            return;
        }
        let turn = |i: usize| {
            let (a, b, c) = (v[i], v[(i + 1) % n], v[(i + 2) % n]);
            (b - a).x * (c - b).y - (b - a).y * (c - b).x
        };
        if (0..n).all(|i| turn(i) >= 0.0) || (0..n).all(|i| turn(i) <= 0.0) {
            self.painter.add(Shape::convex_polygon(v, self.color, Stroke::NONE));
            return;
        }
        let indices = triangulate(&v);
        if indices.is_empty() {
            self.painter.add(Shape::closed_line(v, Stroke::new(self.px, self.color)));
            return;
        }
        let winding = (0..n).map(|i| (v[(i + 1) % n] - v[0]).rot90().dot(v[i] - v[0])).sum::<f32>().signum();
        let mut mesh = Mesh::default();
        for (i, &q) in v.iter().enumerate() {
            let a = (q - v[(i + n - 1) % n]).normalized();
            let b = (v[(i + 1) % n] - q).normalized();
            let normal = (a + b).rot90() * 0.5;
            let offset = normal * (winding * 0.5 * self.px / normal.length_sq().max(0.25));
            mesh.colored_vertex(q - offset, self.color);
            mesh.colored_vertex(q + offset, Color32::TRANSPARENT);
            let (u, w) = (2 * i as u32, 2 * ((i + 1) % n) as u32);
            mesh.add_triangle(u, w, u + 1);
            mesh.add_triangle(u + 1, w, w + 1);
        }
        mesh.indices.extend(indices.into_iter().map(|i| 2 * i));
        self.painter.add(Shape::mesh(mesh));
    }
    /// A polygon filled in the icon colour at reduced alpha, so the strokes over it stay readable.
    fn fill_soft(&self, pts: &[(f32, f32)]) {
        let soft = P { painter: self.painter, o: self.o, s: self.s, px: self.px, stroke: self.stroke, color: self.color.gamma_multiply(0.4) };
        soft.fill(pts);
    }
    /// Triangles `tris` over `verts` (x, y, alpha): the colour fades between the vertices.
    fn shade(&self, verts: &[(f32, f32, f32)], tris: &[u32]) {
        let mut mesh = Mesh::default();
        for &(x, y, a) in verts {
            mesh.colored_vertex(self.raw(x, y), self.color.gamma_multiply(a));
        }
        mesh.indices = tris.to_vec();
        self.painter.add(Shape::mesh(mesh));
    }
    /// A disc of radius `r` at the centre, as a fan from the top, clockwise: each slice's rim
    /// alphas from `rim` and its centre's from `centre`, both of how far round it is (0..1).
    fn shade_fan(&self, r: f32, centre: impl Fn(f32) -> f32, rim: impl Fn(f32) -> f32) {
        const SLICES: u32 = 32;
        let at = |t: f32| {
            let a = -FRAC_PI_2 + t * TAU;
            (8.0 + r * a.cos(), 8.0 + r * a.sin())
        };
        let mut verts = Vec::new();
        for i in 0..SLICES {
            let (t0, t1) = (i as f32 / SLICES as f32, (i + 1) as f32 / SLICES as f32);
            let ((x0, y0), (x1, y1)) = (at(t0), at(t1));
            verts.extend([(8.0, 8.0, centre((t0 + t1) / 2.0)), (x0, y0, rim(t0)), (x1, y1, rim(t1))]);
        }
        let tris: Vec<u32> = (0..SLICES * 3).collect();
        self.shade(&verts, &tris);
    }
    /// Keep corner radii fractional through tessellation, including sub-unit radii.
    fn box_path(&self, a: Pos2, b: Pos2, r: f32) -> Vec<Pos2> {
        let rect = egui::epaint::RoundedRect::new(Rect::from_min_max(a, b), r * self.s);
        let mut pts = Vec::new();
        egui::epaint::tessellator::path::rounded_rectangle(&mut pts, rect);
        pts
    }

    fn rect(&self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) {
        let pts = self.box_path(self.sp(x0, y0), self.sp(x1, y1), if r == 0.0 { EDGE } else { r });
        self.stroke_pts(pts, true);
    }

    fn fill_rect(&self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32) {
        let pts = self.box_path(self.raw(x0, y0), self.raw(x1, y1), if r == 0.0 { EDGE } else { r });
        self.painter.add(Shape::convex_polygon(pts, self.color, Stroke::NONE));
    }

    fn circle(&self, x: f32, y: f32, r: f32) {
        // epaint strokes circles outside their radius. Keep the centreline aligned with arcs.
        let inner = (r * self.s - self.stroke.width * 0.5).max(0.1 * self.px);
        self.painter.circle_stroke(self.raw(x, y), inner, self.stroke);
    }

    fn dot(&self, x: f32, y: f32, r: f32) {
        self.painter.circle_filled(self.raw(x, y), r * self.s, self.color);
    }
    fn arc(&self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32) {
        self.path(&arc_pts(cx, cy, r, a0, a1).collect::<Vec<_>>(), false);
    }
    /// An open arrowhead at `tip` pointing along angle `dir`, arms `len` long.
    fn head(&self, tip: (f32, f32), dir: f32, len: f32) {
        let arm = |a: f32| (tip.0 + len * a.cos(), tip.1 + len * a.sin());
        self.poly(&[arm(dir + PI - FRAC_PI_4), tip, arm(dir + PI + FRAC_PI_4)], false);
    }
    /// An arc with an arrowhead at its end, pointing the way it runs.
    fn arc_arrow(&self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32) {
        self.arc(cx, cy, r, a0, a1);
        let tip = (cx + r * a1.cos(), cy + r * a1.sin());
        let dir = a1 + if a1 > a0 { FRAC_PI_2 } else { -FRAC_PI_2 };
        self.head(tip, dir, 2.6);
    }
    /// A rounded corner mark: an L at (`x`, `y`) opening towards (`dx`, `dy`), `len` long.
    fn corner(&self, x: f32, y: f32, dx: f32, dy: f32, len: f32, r: f32) {
        let a0 = 0.0f32.atan2(-dx);
        let mut a1 = (-dy).atan2(0.0);
        if a1 - a0 > PI {
            a1 -= TAU;
        } else if a0 - a1 > PI {
            a1 += TAU;
        }
        let mut c = vec![(x, y + len * dy)];
        c.extend(arc_pts(x + r * dx, y + r * dy, r, a0, a1));
        c.push((x + len * dx, y));
        self.path(&c, false);
    }
    /// Each corner is a continuous L, leaving the same gap between the dashes
    /// on all four sides after the two round caps are accounted for.
    fn dashed_box(&self, x0: f32, y0: f32, x1: f32, y1: f32, n: usize) {
        if n < 2 {
            self.rect(x0, y0, x1, y1, EDGE);
            return;
        }
        let (dx, dy) = ((x1 - x0) / (2 * n - 2) as f32, (y1 - y0) / (2 * n - 2) as f32);
        for (x, sx) in [(x0, 1.0), (x1, -1.0)] {
            for (y, sy) in [(y0, 1.0), (y1, -1.0)] {
                self.poly(&[(x + sx * dx * 0.5, y), (x, y), (x, y + sy * dy * 0.5)], false);
            }
        }
        for i in 1..n - 1 {
            let (a, b) = (2.0 * i as f32 - 0.5, 2.0 * i as f32 + 0.5);
            for y in [y0, y1] {
                self.line(x0 + a * dx, y, x0 + b * dx, y);
            }
            for x in [x0, x1] {
                self.line(x, y0 + a * dy, x, y0 + b * dy);
            }
        }
    }
}

/// Paint `icon` centred in `rect` (a 16-unit glyph scaled to fit) in `color`.
pub fn paint(painter: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let ppp = painter.ctx().pixels_per_point();
    let px = 1.0 / ppp;
    let size = rect.width().min(rect.height());
    if size <= 0.0 {
        return;
    }
    let mut s = size / 16.0;
    let mut o = rect.center() - Vec2::splat(8.0 * s);
    if icon == Icon::Logo {
        // The app mark retains its original grid fit and its own heavier stroke.
        let k = size * ppp / 16.0;
        s = if k >= 1.0 { (k * 4.0).floor() * 0.25 } else { k } * px;
        o = rect.center() - Vec2::splat(8.0 * s);
        o = pos2((o.x * ppp).round() * px, (o.y * ppp).round() * px);
    }
    // Keep carets, tools and mode icons on one logical weight at any display
    // density. Taper below that band and scale smoothly in larger previews.
    let w = ICON_STROKE - (14.0 - size).max(0.0) / 16.0 + (size - 20.0).max(0.0) * ICON_STROKE / 16.0;
    let p = P { painter, o, s, px, stroke: Stroke::new(w.max(px), color), color };
    draw(&p, icon);
}

/// An open hand: four fingers (the middle one tallest), then the palm and the thumb.
fn hand(p: &P) {
    // One shared line between fingertips, with room for four separate fingers.
    for (x, y) in [(5.35, 4.1), (7.55, 2.8), (9.75, 3.55), (11.95, 4.9)] {
        p.arc(x, y, 1.1, PI, TAU);
    }
    for (x, y) in [(6.45, 2.8), (8.65, 2.8), (10.85, 3.55)] {
        p.path(&[(x, y), (x, 7.15)], false);
    }
    let mut rim = vec![(13.05, 4.9)];
    rim.extend(arc_pts(9.35, 10.25, 3.7, 0.0, FRAC_PI_2));
    // A short common tangent between the lower palm and the thumb.
    rim.extend(arc_pts(7.7, 9.25, 4.7, FRAC_PI_2, 2.544));
    rim.extend(arc_pts(2.85, 8.45, 1.14, 2.544, TAU - 0.7));
    rim.extend(arc_pts(4.05, 7.795, 0.2, PI - 0.7, 0.0));
    rim.push((4.25, 4.1));
    p.path(&rim, false);
}

/// A tapered handle meeting a tuft of bristles, for the Draw mode only.
fn brush(p: &P) {
    let mut handle = vec![(5.5, 8.0)];
    handle.extend(arc_pts(12.5, 3.5, 1.25, -3.0 * FRAC_PI_4, FRAC_PI_4));
    handle.push((8.0, 10.5));
    p.path(&handle, false);
    let mut tip: Vec<_> = arc_pts(5.5, 10.5, 2.5, -FRAC_PI_2, FRAC_PI_2).collect();
    tip.extend([(2.0, 13.0), (2.65, 12.0), (3.0, 10.5)]);
    tip.extend(arc_pts(5.5, 10.5, 2.5, PI, 3.0 * FRAC_PI_2).skip(1));
    p.path(&tip, false);
}

/// A curve with a smooth point and its handle line.
fn bend(p: &P) {
    let pts: Vec<(f32, f32)> = (0..=16)
        .map(|i| {
            let t = i as f32 / 16.0;
            let u = 1.0 - t;
            (u * u * 2.5 + 2.0 * u * t * 8.0 + t * t * 13.5, u * u * 13.5 + 2.0 * u * t * 1.5 + t * t * 13.5)
        })
        .collect();
    p.path(&pts, false);
    p.line(3.0, 7.5, 13.0, 7.5);
    p.dot(3.0, 7.5, 1.3);
    p.dot(13.0, 7.5, 1.3);
    p.fill_rect(7.0, 6.0, 9.0, 9.0, 0.0);
}

/// A five-pointed star, filled.
fn star(p: &P) {
    let pts: Vec<(f32, f32)> = (0..10)
        .map(|i| {
            let a = -FRAC_PI_2 + PI * i as f32 / 5.0;
            let r = if i % 2 == 0 { 6.0 } else { 2.7 };
            (8.0 + r * a.cos(), 8.6 + r * a.sin())
        })
        .collect();
    p.path(&pts, true);
}

/// The two eyelids follow the same circular arcs in both states. Leave air next
/// to the slash so it doesn't fuse with the eyelids at layer-row sizes.
fn visibility(p: &P, visible: bool) {
    let (r, lift) = (6.9_f32, 2.85_f32);
    let side = (lift / r).acos();
    let top = |a, b| arc_pts(8.0, 8.0 + lift, r, a - FRAC_PI_2, b - FRAC_PI_2);
    let bottom = |a, b| arc_pts(8.0, 8.0 - lift, r, FRAC_PI_2 + a, FRAC_PI_2 + b);
    if visible {
        let mut rim: Vec<_> = top(-side, side).chain(bottom(-side, side).skip(1)).collect();
        rim.pop();
        p.path(&rim, true);
        p.circle(8.0, 8.0, 1.9);
    } else {
        let left: Vec<_> = top(-0.78, -side).chain(bottom(side, -0.18).skip(1)).collect();
        let right: Vec<_> = left.iter().map(|&(x, y)| (16.0 - x, 16.0 - y)).collect();
        p.path(&left, false);
        p.path(&right, false);
        p.line(2.5, 2.5, 13.5, 13.5);
    }
}

/// Keep the same weight and spacing whichever direction the two bars align in.
fn alignment(p: &P, icon: Icon) {
    use Icon::*;
    let vertical = matches!(icon, AlignTop | AlignVCenter | AlignBottom);
    let far = matches!(icon, AlignRight | AlignBottom);
    let middle = matches!(icon, AlignHCenter | AlignVCenter);
    let at = |x, y| {
        let x = if far { 16.0 - x } else { x };
        if vertical { (y, x) } else { (x, y) }
    };
    let rail = if middle { 8.0 } else { 2.5 };
    let (a, b) = (at(rail, 2.0), at(rail, 14.0));
    p.line(a.0, a.1, b.0, b.1);
    // The thin rule is the reference. Solid bars represent the selected objects.
    for (y, length) in [(5.5, 6.95), (10.5, 3.65)] {
        let length = if middle { length + 1.45 } else { length };
        let start = if middle { 8.0 - length * 0.5 } else { 5.85 };
        p.fill(&capsule(at(start, y), at(start + length, y), 1.15));
    }
}

/// One frame and a detached bar inside each side that the field controls.
fn padding(p: &P, icon: Icon) {
    use Icon::*;
    p.rect(2.25, 2.25, 13.75, 13.75, 2.0);
    if matches!(icon, PaddingH | PaddingLeft) {
        p.fill_rect(4.25, 4.9, 6.35, 11.1, 0.95);
    }
    if matches!(icon, PaddingH | PaddingRight) {
        p.fill_rect(9.65, 4.9, 11.75, 11.1, 0.95);
    }
    if matches!(icon, PaddingV | PaddingTop) {
        p.fill_rect(4.9, 4.25, 11.1, 6.35, 0.95);
    }
    if matches!(icon, PaddingV | PaddingBottom) {
        p.fill_rect(4.9, 9.65, 11.1, 11.75, 0.95);
    }
}

/// Each half-link is open towards the centre, with room for the join.
fn chain_link(p: &P, linked: bool) {
    let mut arm = vec![(4.95, 7.3)];
    arm.extend(arc_pts(4.85, 11.15, 2.65, -3.0 * FRAC_PI_4, FRAC_PI_4 - TAU));
    arm.push((8.7, 11.05));
    let other: Vec<_> = arm.iter().map(|&(x, y)| (16.0 - x, 16.0 - y)).collect();
    p.path(&arm, false);
    p.path(&other, false);
    if linked {
        p.line(5.3, 10.7, 10.7, 5.3);
    } else {
        p.line(1.95, 5.2, 3.75, 5.2);
        p.line(5.2, 1.95, 5.2, 3.75);
        p.line(12.25, 10.8, 14.05, 10.8);
        p.line(10.8, 12.25, 10.8, 14.05);
    }
}

/// A speaker with two sound waves, or a quiet cross.
fn speaker(p: &P, on: bool) {
    p.rounded(&[(1.85, 5.85), (4.4, 5.85), (8.15, 2.7), (8.15, 13.3), (4.4, 10.15), (1.85, 10.15)], 0.85);
    if on {
        for r in [3.15, 5.95] {
            p.arc(8.0, 8.0, r, -0.75, 0.75);
        }
    } else {
        p.line(10.85, 6.4, 14.05, 9.6);
        p.line(14.05, 6.4, 10.85, 9.6);
    }
}

fn corner_marks(p: &P, low: f32, high: f32, length: f32, radius: f32) {
    for (x, dx) in [(low, 1.0), (high, -1.0)] {
        for (y, dy) in [(low, 1.0), (high, -1.0)] {
            p.corner(x, y, dx, dy, length, radius);
        }
    }
}

fn four_tiles(p: &P, positions: [f32; 2], size: f32, radius: f32) {
    for x in positions {
        for y in positions {
            p.rect(x, y, x + size, y + size, radius);
        }
    }
}

fn padlock(p: &P, locked: bool) {
    let cx = if locked { 8.0 } else { 6.85 };
    p.rect(cx - 4.65, 7.0, cx + 4.65, 13.85, 1.9);
    p.line(cx, 9.7, cx, 11.15);
    let x = if locked { cx } else { cx + 4.5 };
    let mut shackle = vec![(x - 2.6, 7.0)];
    shackle.extend(arc_pts(x, 4.75, 2.6, PI, TAU));
    shackle.push((x + 2.6, if locked { 7.0 } else { 5.3 }));
    p.path(&shackle, false);
}

fn component(p: &P, set: bool) {
    let (d, r) = if set { (4.0, 2.4) } else { (3.95, 2.45) };
    for (x, y) in [(8.0, 8.0 - d), (8.0 + d, 8.0), (8.0, 8.0 + d), (8.0 - d, 8.0)] {
        let tile = [(x, y - r), (x + r, y), (x, y + r), (x - r, y)];
        if set {
            p.rounded(&tile, 0.68);
        } else {
            p.fill(&tile);
        }
    }
}

fn boolean_operation(p: &P, icon: Icon) {
    // Reserve a full four units for the intersection so even a small
    // operation menu can show the difference between the shaded regions.
    let (a, b, c, d) = (2.35, 6.0, 10.0, 13.65);
    if icon == Icon::Union {
        let rim = [(a, a), (c, a), (c, b), (d, b), (d, d), (b, d), (b, c), (a, c)];
        p.fill_soft(&rim);
        p.rounded(&rim, 1.0);
    } else {
        if matches!(icon, Icon::Subtract | Icon::Exclude) {
            p.fill_soft(&[(a, a), (c, a), (c, b), (b, b), (b, c), (a, c)]);
        }
        if icon == Icon::Exclude {
            p.fill_soft(&[(d, b), (d, d), (b, d), (b, c), (c, c), (c, b)]);
        }
        if icon == Icon::Intersect {
            p.fill_soft(&[(b, b), (c, b), (c, c), (b, c)]);
        }
        p.rect(a, a, c, c, 1.1);
        p.rect(b, b, d, d, 1.1);
    }
}

fn flip(p: &P, horizontal: bool) {
    // Reflect a single solid wedge. Its acute end has a smaller radius
    // than the foot, keeping the slope legible even at 12 pixels.
    let at = |x, y| if horizontal { (x, y) } else { (y, x) };
    let mut wedge: Vec<_> = arc_pts(5.3, 3.85, 0.48, PI + 0.39, TAU).collect();
    wedge.extend(arc_pts(5.06, 11.9, 0.72, 0.0, FRAC_PI_2));
    wedge.extend(arc_pts(2.1, 11.9, 0.62, FRAC_PI_2, PI + 0.39));
    for side in [-1.0, 1.0] {
        let face: Vec<_> = wedge.iter().map(|&(x, y)| at(8.0 + side * (x - 8.0), y)).collect();
        p.fill(&face);
    }
    for y in [1.95, 6.9, 11.85] {
        let (a, b) = (at(8.0, y), at(8.0, y + 2.2));
        p.line(a.0, a.1, b.0, b.1);
    }
}

fn text_alignment(p: &P, icon: Icon) {
    for (y, inset) in [(3.2, 0.0), (6.4, 3.5), (9.6, 0.0), (12.8, 4.7)] {
        let inset = if icon == Icon::TextAlignJustify { 0.0 } else { inset };
        let shift = match icon {
            Icon::TextAlignRight => inset,
            Icon::TextAlignCenter => inset * 0.5,
            _ => 0.0,
        };
        p.line(2.45 + shift, y, 13.55 - inset + shift, y);
    }
}

fn vertical_text_alignment(p: &P, top: bool) {
    let at = |y| if top { y } else { 16.0 - y };
    p.line(2.5, at(2.45), 13.5, at(2.45));
    p.path(&[(8.0, at(5.55)), (8.0, at(13.45))], false);
    p.head((8.0, at(5.55)), if top { -FRAC_PI_2 } else { FRAC_PI_2 }, 3.9);
}

fn history_arrow(p: &P, undo: bool) {
    let at = |x| if undo { x } else { 16.0 - x };
    let mut turn = vec![(at(2.3), 5.55)];
    turn.extend(arc_pts(10.15, 9.05, 3.5, -FRAC_PI_2, FRAC_PI_2).map(|(x, y)| (at(x), y)));
    turn.push((at(5.35), 12.55));
    p.path(&turn, false);
    p.head((at(2.3), 5.55), if undo { PI } else { 0.0 }, 4.35);
}

fn sharing_status(p: &P, icon: Icon) {
    p.dot(8.0, 8.0, 1.4);
    if icon == Icon::LivePrivate {
        p.circle(8.0, 8.0, 5.35);
    } else {
        let muted = icon == Icon::LiveDisconnected;
        for r in [3.65, 6.35] {
            let start = if muted { -FRAC_PI_4 + 2.0 / r } else { -FRAC_PI_4 };
            p.arc(8.0, 8.0, r, start, FRAC_PI_4);
            p.arc(8.0, 8.0, r, PI + start, PI + FRAC_PI_4);
        }
        if muted {
            p.line(2.8, 13.2, 13.2, 2.8);
        }
    }
}

fn shape_builder(p: &P, merge: bool) {
    let (d, r) = (2.15_f32, 4.1_f32);
    let a = (d / r).acos();
    if merge {
        let lens: Vec<_> = arc_pts(8.0 - d, 8.0, r, -a, a).chain(arc_pts(8.0 + d, 8.0, r, PI - a, PI + a).skip(1)).collect();
        p.fill_soft(&lens);
    } else {
        p.line(6.6, 9.4, 9.4, 6.6);
    }
    p.circle(8.0 - d, 8.0, r);
    p.circle(8.0 + d, 8.0, r);
}

fn pop_window(p: &P, outward: bool) {
    let mut pane = vec![(6.5, 2.5)];
    pane.extend(arc_pts(4.25, 4.25, 1.75, -FRAC_PI_2, -PI));
    pane.extend(arc_pts(4.25, 11.75, 1.75, PI, FRAC_PI_2));
    pane.extend(arc_pts(11.75, 11.75, 1.75, FRAC_PI_2, 0.0));
    pane.push((13.5, 9.5));
    p.path(&pane, false);
    p.line(7.1, 8.9, 13.65, 2.35);
    if outward {
        p.poly(&[(9.45, 2.35), (13.65, 2.35), (13.65, 6.55)], false);
    } else {
        p.poly(&[(7.1, 4.7), (7.1, 8.9), (11.3, 8.9)], false);
    }
}

fn mind_map(p: &P) {
    p.rect(1.85, 5.85, 6.15, 10.15, 1.2);
    for d in [-1.0, 1.0] {
        let mut branch: Vec<_> = (0..=12)
            .map(|i| {
                let t = i as f32 / 12.0;
                (6.15 + 4.6 * t, 8.0 + d * 4.05 * t * t * (3.0 - 2.0 * t))
            })
            .collect();
        branch.push((14.15, 8.0 + d * 4.05));
        p.path(&branch, false);
    }
}

fn filled_star(p: &P) {
    let pts: Vec<(f32, f32)> = (0..10)
        .map(|i| {
            let a = -FRAC_PI_2 + PI * i as f32 / 5.0;
            let r = if i % 2 == 0 { 6.5 } else { 2.9 };
            (8.0 + r * a.cos(), 8.6 + r * a.sin())
        })
        .collect();
    p.fill(&pts);
}

fn table_row(p: &P, add: bool) {
    p.rect(2.15, 2.45, 13.85, 7.35, 1.3);
    p.line(8.0, 2.45, 8.0, 7.35);
    p.line(5.65, 11.85, 10.35, 11.85);
    if add {
        p.line(8.0, 9.5, 8.0, 14.2);
    }
}

fn table_column(p: &P, add: bool) {
    p.rect(2.45, 2.15, 7.35, 13.85, 1.3);
    p.line(2.45, 8.0, 7.35, 8.0);
    p.line(9.5, 8.0, 14.2, 8.0);
    if add {
        p.line(11.85, 5.65, 11.85, 10.35);
    }
}

fn connector(p: &P, straight: bool) {
    p.rect(1.95, 1.95, 6.35, 6.35, 1.25);
    p.rect(9.65, 9.65, 14.05, 14.05, 1.25);
    if straight {
        p.corner(11.85, 4.15, -1.0, 1.0, 5.5, 1.5);
    } else {
        p.arc(6.35, 9.65, 5.5, -FRAC_PI_2, 0.0);
    }
}

// Draw the three bullets together so the list glyph stays distinct from a selection badge.
fn list_view(p: &P) {
    let mut bullets = Mesh::default();
    let mut path = egui::epaint::tessellator::Path::default();
    for y in [3.8, 8.0, 12.2] {
        path.clear();
        path.add_circle(p.raw(3.0, y), 1.05 * p.s);
        path.fill(p.px, p.color, &mut bullets);
        p.line(6.35, y, 13.8, y);
    }
    p.painter.add(Shape::mesh(bullets));
}

/// Draw `icon` on the 16-unit grid through `p`, which maps grid units to the target box.
fn draw(p: &P, icon: Icon) {
    use Icon::*;
    match icon {
        Agent => {
            // The sides open sooner so the stroke does not pool at the four tips.
            let angle = 2.0f32.atan2(8.0);
            let radius = 8.0f32.hypot(2.0) - 0.2;
            let mut spark = Vec::new();
            for i in 0..4 {
                let (s, c) = (i as f32 * FRAC_PI_2).sin_cos();
                let tip = arc_pts(0.0, -6.0, 0.2, PI + angle, TAU - angle);
                let side = arc_pts(8.0, -8.0, radius, PI - angle, FRAC_PI_2 + angle);
                spark.extend(tip.skip(1).chain(side.skip(1)).map(|(x, y)| (8.0 + x * c - y * s, 8.0 + x * s + y * c)));
            }
            p.path(&spark, true);
        }
        IconLibrary => {
            // A stack of icon tiles with a heart on the front one.
            let mut back = vec![(4.75, 1.8)];
            back.extend(arc_pts(12.4, 3.6, 1.8, -FRAC_PI_2, 0.0));
            back.push((14.2, 11.25));
            p.path(&back, false);
            p.rect(1.8, 4.6, 11.4, 14.2, 1.85);
            let mut heart = vec![(6.6, 11.95)];
            heart.extend(arc_pts(5.4, 8.55, 1.48, 3.0 * FRAC_PI_4, TAU - 0.625));
            heart.extend(arc_pts(7.8, 8.55, 1.48, PI + 0.625, TAU + FRAC_PI_4).skip(1));
            p.fill(&heart);
        }
        Design => {
            // The pointer interrupts the lower edge of a graduated ruler.
            let mut ruler = vec![(5.0, 9.25)];
            ruler.extend(arc_pts(3.15, 7.9, 1.35, FRAC_PI_2, PI));
            ruler.extend(arc_pts(3.15, 3.85, 1.35, PI, 3.0 * FRAC_PI_2));
            ruler.extend(arc_pts(12.85, 3.85, 1.35, -FRAC_PI_2, 0.0));
            ruler.push((14.2, 7.05));
            p.path(&ruler, false);
            for (x, end) in [(4.95, 4.8), (8.0, 4.1), (11.05, 4.8)] {
                p.line(x, 2.5, x, end);
            }
            p.rounded(&[(6.6, 6.85), (14.55, 9.9), (10.95, 11.0), (9.75, 14.55)], 0.85);
        }
        Draw => brush(p),
        Move => p.pointer(&[(1.9, 1.9), (14.6, 6.9), (8.65, 8.65), (6.9, 14.6)], 1.55),
        SelectColor => {
            corner_marks(p, 2.5, 13.5, 3.0, 1.05);
            p.circle(8.0, 8.0, 2.45);
        }
        Scale => {
            p.rect(2.5, 7.0, 9.0, 13.5, 1.1);
            p.line(5.75, 10.25, 13.5, 2.5);
            p.poly(&[(9.0, 2.5), (13.5, 2.5), (13.5, 7.0)], false);
        }
        FitContents => {
            corner_marks(p, 2.5, 13.5, 3.0, 1.05);
            p.rect(5.5, 5.5, 10.5, 10.5, 0.95);
        }
        Hand => hand(p),
        Frame => {
            // Inset the four rules so they balance the nearby outlines (#737).
            for v in [5.5, 10.5] {
                p.rule(v, 3.0, v, 13.0);
                p.rule(3.0, v, 13.0, v);
            }
        }
        Section | Section2 => {
            // The tab and body share the bottom edge of the tab.
            p.path(
                &[
                    (9.333333, 4.666667),
                    (12.4, 4.666667),
                    (12.772176, 4.716676),
                    (13.106607, 4.857808),
                    (13.38995, 5.076718),
                    (13.608859, 5.360061),
                    (13.749991, 5.694492),
                    (13.8, 6.066667),
                    (13.8, 12.35),
                    (13.749991, 12.722176),
                    (13.608859, 13.056607),
                    (13.389949, 13.33995),
                    (13.106606, 13.558859),
                    (12.772175, 13.699991),
                    (12.4, 13.75),
                    (3.6, 13.75),
                    (3.227824, 13.699991),
                    (2.893393, 13.558859),
                    (2.61005, 13.339949),
                    (2.391141, 13.056606),
                    (2.250009, 12.722175),
                    (2.2, 12.35),
                    (2.2, 3.2),
                    (2.235719, 2.934159),
                    (2.336527, 2.695279),
                    (2.49289, 2.49289),
                    (2.695278, 2.336526),
                    (2.934158, 2.235719),
                    (3.2, 2.2),
                    (8.333333, 2.2),
                    (8.599174, 2.235719),
                    (8.838055, 2.336527),
                    (9.040443, 2.49289),
                    (9.196807, 2.695278),
                    (9.297615, 2.934158),
                    (9.333333, 3.2),
                ],
                true,
            );
            p.path(&[(2.2, 4.666667), (10.333333, 4.666667)], false);
        }
        Slice => {
            // Measure along the spine and across the heel, in the knife's own axes.
            let at = |(u, v): (f32, f32)| {
                let d = std::f32::consts::FRAC_1_SQRT_2;
                (8.5 + (u + v) * d, 7.0 + (v - u) * d)
            };
            p.path(&[at((-7.9, 0.0)), at((0.0, 0.0)), at((0.0, 4.9))], true);
            // Align with the outer edge even as the stroke weight changes. The
            // rounded end meets a shallow quadratic along the underside.
            let top = -0.5 * p.stroke.width / p.s;
            let mut handle = vec![at((-0.18, top))];
            let r = 1.55;
            let angle = FRAC_PI_2 - 0.4;
            handle.extend(arc_pts(4.5, top + r, r, -FRAC_PI_2, angle).map(at));
            let x = 4.5 + r * angle.cos();
            let y = top + r * (1.0 + angle.sin());
            let control = y + (x - 2.6) * angle.cos() / angle.sin();
            for i in 1..=8 {
                let t = i as f32 / 8.0;
                let s = 1.0 - t;
                handle.push(at((x * s * s + 5.2 * s * t - 0.18 * t * t, y * s * s + 2.0 * control * s * t + 2.62 * t * t)));
            }
            p.fill(&handle);
        }
        Bend => {
            bend(p);
        }
        PaintBucket => {
            p.rounded(&[(2.0, 8.6), (7.2, 3.4), (12.4, 8.6), (7.2, 13.8)], 1.1);
            p.fill(&[(2.4, 8.6), (12.0, 8.6), (7.2, 13.35)]);
            p.line(5.3, 1.5, 9.0, 5.2);
            let mut drop = vec![(13.15, 10.25)];
            drop.extend(arc_pts(13.15, 12.55, 1.3, -0.6, PI + 0.6));
            p.fill(&drop);
        }
        Lasso => {
            // Leave room for the tie between the two ends of the loop.
            let looped: Vec<_> = arc_pts(8.0, 6.25, 5.85, 2.39, TAU + 1.87).map(|(x, y)| (x, 6.25 + (y - 6.25) * 0.69)).collect();
            p.path(&looped, false);
            p.circle(4.95, 9.7, 1.45);
            let mut tail: Vec<_> = arc_pts(7.7, 11.15, 2.75, PI, FRAC_PI_2).collect();
            tail.push((8.65, 13.9));
            p.path(&tail, false);
        }
        Cut => {
            p.circle(4.45, 11.55, 2.1);
            p.circle(11.55, 11.55, 2.1);
            p.line(5.7, 9.9, 11.55, 2.25);
            p.line(10.3, 9.9, 4.45, 2.25);
        }
        Crop => {
            // Two right angles overlapping into a frame, each running past the other's corner.
            p.poly(&[(4.5, 1.5), (4.5, 11.5), (14.5, 11.5)], false);
            p.poly(&[(1.5, 4.5), (11.5, 4.5), (11.5, 14.5)], false);
        }
        Rectangle => p.rect(2.5, 2.5, 13.5, 13.5, 1.5),
        Line => p.line(2.5, 13.5, 13.5, 2.5),
        Arrow => {
            p.line(2.5, 13.5, 13.5, 2.5);
            p.poly(&[(7.5, 2.5), (13.5, 2.5), (13.5, 8.5)], false);
        }
        Ellipse => p.circle(8.0, 8.0, 5.8),
        Polygon => p.rounded(&[(8.0, 1.95), (14.35, 13.0), (1.65, 13.0)], 1.05),
        Star => star(p),
        Image => {
            p.rect(2.0, 3.0, 14.0, 13.0, 1.55);
            p.poly(&[(2.2, 11.4), (6.0, 7.6), (9.0, 10.6), (10.6, 9.0), (13.75, 12.15)], false);
            p.dot(10.6, 6.1, 1.05);
        }
        Video => {
            p.rect(2.0, 3.0, 14.0, 13.0, 1.55);
            p.fill(&[(6.6, 5.45), (10.85, 8.0), (6.6, 10.55)]);
        }
        Pen => {
            // The nib's shoulders extend under the solid grip at both ends.
            let (s, c) = 0.62f32.sin_cos();
            let at = |(x, y): (f32, f32)| (8.0 + x * c - y * s, 8.0 - x * s - y * c);
            let mut edge = vec![(2.55, -4.2)];
            edge.extend(arc_pts(2.04, 0.81, 1.65, -0.3, 0.57));
            edge.extend(arc_pts(0.0, 6.16, 0.48, 0.57, FRAC_PI_2));
            let other = edge.iter().rev().skip(1).map(|&(x, y)| (-x, y));
            let nib: Vec<_> = edge.iter().copied().chain(other).map(at).collect();
            p.path(&nib, false);
            p.path(&[at((0.0, 6.6)), at((0.0, 0.95))], false);
            let (x, y) = at((0.0, 0.95));
            p.dot(x, y, 1.12);
            p.fill(&capsule(at((-3.05, -4.38)), at((3.05, -4.38)), 0.96));
        }
        Pencil => {
            p.rounded(&[(2.15, 13.85), (3.0, 10.15), (10.85, 2.3), (13.7, 5.15), (5.85, 13.0)], 0.75);
            p.line(8.95, 4.2, 11.8, 7.05);
        }
        Text => {
            // Coincident ends keep both rounded shoulders flush with the crossbar.
            let (left, right, top) = (3.25, 12.75, 3.5);
            p.rule(left, top, right, top);
            p.rule(8.0, top, 8.0, 13.0);
            for x in [left, right] {
                p.rule(x, top, x, 6.0);
            }
        }
        TextOnPath => {
            p.line(4.25, 2.75, 11.75, 2.75);
            p.line(8.0, 2.75, 8.0, 8.25);
            p.arc(8.0, 19.0, 8.25, -3.0 * FRAC_PI_4, -FRAC_PI_4);
        }
        Comment => {
            // Keep the circular balloon and ease the turn at the cursor tip.
            let mut rim: Vec<_> = arc_pts(8.25, 7.5, 5.5, 2.74, TAU + 1.97).collect();
            rim.extend(arc_pts(3.35, 12.5, 0.68, 1.23, 3.46));
            p.path(&rim, true);
        }
        Actions => p.rounded(&[(9.8, 1.45), (2.65, 9.15), (7.15, 9.15), (6.2, 14.55), (13.35, 6.85), (8.85, 6.85)], 1.0),
        Chevron => {
            // Fit both caps and their fringe in the six-point span of a 12 pt
            // Assets disclosure. Grow smoothly to the full toolbar mark at 14 pt.
            let cap = (p.stroke.width + p.px) * 0.5 / p.s;
            let inset = egui::remap_clamp(p.s * 16.0, 12.0..=14.0, cap.min(2.0)..=0.0);
            let top = 6.15 + 0.5 * inset;
            p.poly(&[(4.0 + inset, top), (8.0, 10.15 - 0.5 * inset), (12.0 - inset, top)], false);
        }
        ChevronUp => p.poly(&[(4.0, 9.85), (8.0, 5.85), (12.0, 9.85)], false),
        ChevronRight => p.poly(&[(6.15, 4.0), (10.15, 8.0), (6.15, 12.0)], false),
        ChevronLeft => p.poly(&[(9.85, 4.0), (5.85, 8.0), (9.85, 12.0)], false),
        Plus | Minus => {
            p.line(2.9, 8.0, 13.1, 8.0);
            if icon == Plus {
                p.line(8.0, 2.9, 8.0, 13.1);
            }
        }
        Eye | EyeOff => visibility(p, icon == Eye),
        Lock | Unlock => padlock(p, icon == Lock),
        Component | ComponentSet => component(p, icon == ComponentSet),
        Instance => p.rounded(&[(8.0, 1.6), (14.4, 8.0), (8.0, 14.4), (1.6, 8.0)], 1.4),
        Group => p.dashed_box(2.5, 2.5, 13.5, 13.5, 3),
        Vector => {
            // A pair of square nodes joined by a continuous S curve.
            let mut curve: Vec<_> = arc_pts(3.2, 8.0, 4.8, FRAC_PI_2, 0.0).collect();
            curve.extend(arc_pts(12.8, 8.0, 4.8, PI, 3.0 * FRAC_PI_2).skip(1));
            p.path(&curve, false);
            p.fill_rect(1.6, 11.2, 4.8, 14.4, 0.8);
            p.fill_rect(11.2, 1.6, 14.4, 4.8, 0.8);
        }
        Boolean | Union | Subtract | Intersect | Exclude => boolean_operation(p, icon),
        Page => {
            let mut page = vec![(8.75, 2.15), (12.75, 6.15)];
            page.extend(arc_pts(11.15, 12.25, 1.6, 0.0, FRAC_PI_2));
            page.extend(arc_pts(4.85, 12.25, 1.6, FRAC_PI_2, PI));
            page.extend(arc_pts(4.85, 3.75, 1.6, PI, 3.0 * FRAC_PI_2));
            p.path(&page, true);
            let mut fold = vec![(8.75, 2.15)];
            fold.extend(arc_pts(9.8, 5.1, 1.05, PI, FRAC_PI_2));
            fold.push((12.75, 6.15));
            p.path(&fold, false);
        }
        Check => p.poly(&[(2.8, 8.25), (6.35, 11.8), (13.35, 4.55)], false),
        Close => {
            p.line(3.75, 3.75, 12.25, 12.25);
            p.line(12.25, 3.75, 3.75, 12.25);
        }
        WinMinimize => p.line(3.4, 8.0, 12.6, 8.0),
        WinMaximize => p.rect(3.4, 3.4, 12.6, 12.6, 1.35),
        WinRestore => {
            p.rect(2.9, 5.7, 10.3, 13.1, 1.25);
            let mut back = vec![(5.7, 2.9)];
            back.extend(arc_pts(11.85, 4.15, 1.25, -FRAC_PI_2, 0.0));
            back.push((13.1, 10.3));
            p.path(&back, false);
        }
        Search => {
            p.circle(6.95, 6.95, 4.85);
            p.line(10.38, 10.38, 13.85, 13.85);
        }
        Grid => {
            p.rect(2.5, 2.5, 13.5, 13.5, 1.8);
            for t in [6.15, 9.85] {
                p.line(t, 2.5, t, 13.5);
                p.line(2.5, t, 13.5, t);
            }
        }
        LayoutGrid => four_tiles(p, [2.25, 9.35], 4.4, 1.25),
        AlignLeft | AlignHCenter | AlignRight | AlignTop | AlignVCenter | AlignBottom => alignment(p, icon),
        DistributeH | Gap => {
            for x in [2.5, 13.5] {
                p.line(x, 2.35, x, 13.65);
            }
            p.fill_rect(6.45, 4.05, 9.55, 11.95, 1.05);
        }
        DistributeV => {
            for y in [2.5, 13.5] {
                p.line(2.35, y, 13.65, y);
            }
            p.fill_rect(4.05, 6.45, 11.95, 9.55, 1.05);
        }
        Rotate => {
            // The arrowhead joins the loop on the upper left.
            p.path(
                &[
                    (8.99469, 2.738987),
                    (9.441254, 2.812241),
                    (9.873643, 2.920898),
                    (10.290431, 3.063322),
                    (10.690189, 3.237873),
                    (11.071491, 3.442915),
                    (11.432907, 3.67681),
                    (11.773012, 3.93792),
                    (12.090377, 4.224609),
                    (12.383575, 4.535237),
                    (12.651177, 4.868169),
                    (12.891758, 5.221766),
                    (13.103888, 5.59439),
                    (13.286141, 5.984405),
                    (13.437089, 6.390172),
                    (13.555304, 6.810053),
                    (13.639358, 7.242413),
                    (13.687825, 7.685612),
                    (13.699277, 8.138013),
                    (13.672912, 8.589793),
                    (13.609867, 9.031157),
                    (13.511622, 9.460517),
                    (13.379655, 9.876283),
                    (13.215445, 10.276865),
                    (13.020472, 10.660673),
                    (12.796215, 11.026118),
                    (12.544152, 11.371609),
                    (12.265763, 11.695558),
                    (11.962526, 11.996374),
                    (11.635922, 12.272467),
                    (11.287428, 12.522248),
                    (10.918524, 12.744127),
                    (10.530688, 12.936514),
                    (10.125401, 13.09782),
                    (9.704141, 13.226454),
                    (9.268386, 13.320827),
                    (8.819617, 13.37935),
                    (8.400999, 13.399848),
                    (7.98666, 13.387888),
                    (7.578146, 13.344364),
                    (7.177007, 13.270169),
                    (6.784789, 13.166195),
                    (6.403042, 13.033336),
                    (6.033312, 12.872485),
                    (5.677148, 12.684534),
                    (5.336098, 12.470377),
                    (5.01171, 12.230908),
                    (4.705531, 11.967018),
                    (4.41911, 11.679601),
                    (4.153994, 11.36955),
                    (3.911732, 11.037758),
                    (3.693871, 10.685118),
                    (3.50196, 10.312523),
                    (3.339656, 9.926144),
                    (3.209318, 9.532681),
                    (3.110634, 9.133897),
                    (3.043294, 8.731553),
                    (3.006987, 8.32741),
                    (3.001403, 7.923231),
                    (3.026231, 7.520777),
                    (3.081161, 7.121809),
                    (3.165882, 6.728089),
                    (3.280083, 6.341379),
                    (3.423454, 5.963441),
                    (3.595683, 5.596035),
                    (3.796461, 5.240925),
                    (4.025477, 4.89987),
                    (4.28242, 4.574634),
                    (4.56698, 4.266977),
                    (5.55, 3.28),
                ],
                false,
            );
            p.path(
                &[
                    (6.195294, 6.0),
                    (6.195294, 2.849521),
                    (6.141235, 2.695714),
                    (6.061232, 2.578415),
                    (5.955285, 2.497623),
                    (5.823392, 2.453339),
                    (5.665552, 2.445561),
                    (5.481764, 2.47429),
                    (2.333333, 3.28),
                ],
                false,
            );
        }
        Rotate90 => {
            // Tilted rounded square beneath an arching clockwise orbit arrow.
            let (s, c) = (-20.0_f32).to_radians().sin_cos();
            let at = |x: f32, y: f32| (6.5 + x * c - y * s, 10.0 + x * s + y * c);
            p.rounded(&[at(-3.25, -3.25), at(3.25, -3.25), at(3.25, 3.25), at(-3.25, 3.25)], 1.25);
            let (p0, p1, p2, p3) = ((4.5_f32, 3.5_f32), (7.5, 1.8), (11.8, 2.8), (13.25, 6.75));
            let orbit: Vec<_> = (0..=16)
                .map(|i| {
                    let t = i as f32 / 16.0;
                    let u = 1.0 - t;
                    let (u2, t2) = (u * u, t * t);
                    (
                        u2 * u * p0.0 + 3.0 * u2 * t * p1.0 + 3.0 * u * t2 * p2.0 + t2 * t * p3.0,
                        u2 * u * p0.1 + 3.0 * u2 * t * p1.1 + 3.0 * u * t2 * p2.1 + t2 * t * p3.1,
                    )
                })
                .collect();
            p.path(&orbit, false);
            p.poly(&[(11.0, 6.0), (13.3, 7.25), (14.3, 4.8)], false);
        }
        Reset => p.arc_arrow(8.0, 8.25, 4.95, -PI * 0.51, -PI * 2.23),
        FlipH | FlipV => flip(p, icon == FlipH),
        CornerRadius => {
            p.corner(2.7, 2.7, 1.0, 1.0, 10.6, 6.8);
            p.dot(9.5, 9.5, 1.15);
        }
        CornerTopLeft => p.corner(3.0, 3.0, 1.0, 1.0, 10.0, 4.8),
        CornerSmoothing => {
            let pts: Vec<_> = (0..=20)
                .map(|i| {
                    let a = i as f32 * FRAC_PI_2 / 20.0;
                    (13.0 - 10.0 * a.cos().max(0.0).sqrt(), 13.0 - 10.0 * a.sin().max(0.0).sqrt())
                })
                .collect();
            p.path(&pts, false);
            p.dot(3.0, 13.0, 1.35);
            p.dot(13.0, 3.0, 1.35);
        }
        CornerTopRight => p.corner(13.0, 3.0, -1.0, 1.0, 10.0, 4.8),
        CornerBottomRight => p.corner(13.0, 13.0, -1.0, -1.0, 10.0, 4.8),
        CornerBottomLeft => p.corner(3.0, 13.0, 1.0, -1.0, 10.0, 4.8),
        Angle => {
            p.poly(&[(13.9, 12.6), (2.1, 12.6), (10.45, 3.3)], false);
            p.arc(2.1, 12.6, 6.65, -0.84, 0.0);
        }
        IndependentCorners => corner_marks(p, 2.4, 13.6, 3.65, 2.75),
        IndependentPadding => {
            p.rect(2.25, 2.25, 13.75, 13.75, 2.0);
            for (a, b) in [(2.25, 5.15), (10.85, 13.75)] {
                p.fill_rect(a, 7.05, b, 8.95, 0.9);
                p.fill_rect(7.05, a, 8.95, b, 0.9);
            }
        }
        LinkOn | Link | LinkOff => chain_link(p, icon != LinkOff),
        LayoutH => {
            for x in [2.25, 9.35] {
                p.rect(x, 3.0, x + 4.4, 13.0, 1.25);
            }
        }
        LayoutV => {
            for y in [2.25, 9.35] {
                p.rect(3.0, y, 13.0, y + 4.4, 1.25);
            }
        }
        LayoutWrap => {
            p.line(2.35, 4.0, 13.65, 4.0);
            p.line(2.35, 8.0, 6.1, 8.0);
            let mut turn: Vec<_> = arc_pts(11.3, 10.0, 2.0, -FRAC_PI_2, FRAC_PI_2).collect();
            turn.push((6.4, 12.0));
            p.path(&turn, false);
            p.head((6.4, 12.0), PI, 2.65);
        }
        AutoLayout => {
            p.rect(2.25, 2.25, 13.75, 13.75, 2.0);
            p.fill_rect(4.9, 4.8, 7.1, 11.2, 1.0);
            p.fill_rect(8.9, 6.4, 11.1, 11.2, 1.0);
        }
        ClipContent => {
            p.rect(4.85, 4.85, 13.85, 13.85, 1.55);
            p.corner(2.0, 2.0, 1.0, 1.0, 7.9, 1.55);
        }
        Effects => {
            // A cast shadow and its source.
            p.rect(2.25, 2.25, 10.55, 10.55, 2.35);
            let mut shadow = vec![(6.2, 13.65)];
            shadow.extend(arc_pts(10.4, 10.4, 3.25, FRAC_PI_2, 0.0));
            shadow.push((13.65, 6.2));
            p.path(&shadow, false);
        }
        Sun => {
            p.circle(8.0, 8.0, 2.8);
            for i in 0..8 {
                let a = i as f32 * FRAC_PI_4;
                let at = |r: f32| (8.0 + r * a.cos(), 8.0 + r * a.sin());
                p.path(&[at(5.1), at(6.45)], false);
            }
        }
        Styles => {
            for (x, y) in [(4.85, 4.85), (11.15, 4.85), (4.85, 11.15), (11.15, 11.15)] {
                p.dot(x, y, 1.95);
            }
        }
        Menu => {
            for y in [4.1, 8.0, 11.9] {
                p.line(2.4, y, 13.6, y);
            }
        }
        Play => {
            let mut play: Vec<_> = arc_pts(5.15, 3.85, 1.1, PI, 5.0 * PI / 3.0).collect();
            play.extend(arc_pts(12.35, 8.0, 1.1, -PI / 3.0, PI / 3.0));
            play.extend(arc_pts(5.15, 12.15, 1.1, PI / 3.0, PI));
            p.fill(&play);
        }
        Home => {
            p.rounded(&[(8.0, 2.05), (13.2, 6.35), (13.2, 13.6), (9.8, 13.6), (9.8, 9.15), (6.2, 9.15), (6.2, 13.6), (2.8, 13.6), (2.8, 6.35)], 0.95);
        }
        Bell => {
            let mut rim: Vec<_> = arc_pts(8.0, 6.5, 4.0, PI, TAU).collect();
            rim.extend([(12.0, 8.0), (12.2, 9.0), (13.25, 10.55)]);
            rim.extend(arc_pts(12.75, 10.9, 0.6, -0.6, FRAC_PI_2).skip(1));
            rim.extend(arc_pts(3.25, 10.9, 0.6, FRAC_PI_2, PI + 0.6));
            rim.extend([(3.8, 9.0), (4.0, 8.0)]);
            p.path(&rim, true);
            p.arc(8.0, 12.25, 1.95, 0.92, PI - 0.92);
        }
        Panels => {
            p.rect(1.95, 2.95, 14.05, 13.05, 1.75);
            p.line(5.85, 2.95, 5.85, 13.05);
        }
        Help => {
            p.circle(8.0, 8.0, 6.0);
            let mut hook: Vec<_> = arc_pts(8.0, 6.35, 1.95, PI + 0.25, TAU + 0.85).collect();
            hook.extend([(8.25, 8.6), (8.0, 8.95), (8.0, 9.35)]);
            p.path(&hook, false);
            p.dot(8.0, 11.65, 0.8);
        }
        Dots => {
            for x in [3.3, 8.0, 12.7] {
                p.dot(x, 8.0, 1.15);
            }
        }
        Mask => {
            p.circle(8.0, 8.0, 5.6);
            p.fill(&arc_pts(8.0, 8.0, 5.6, FRAC_PI_2, 3.0 * FRAC_PI_2).collect::<Vec<_>>());
        }
        Opacity => {
            let mut drop = vec![(7.6, 2.3), (8.0, 2.05), (8.4, 2.3), (11.85, 6.7)];
            drop.extend(arc_pts(8.0, 9.35, 4.6, -0.5, PI + 0.5));
            drop.push((4.15, 6.7));
            p.path(&drop, true);
            p.fill(&arc_pts(8.0, 9.35, 4.6, 0.0, PI).collect::<Vec<_>>());
        }
        TextAlignLeft | TextAlignCenter | TextAlignRight | TextAlignJustify => text_alignment(p, icon),
        TextTop | TextBottom => vertical_text_alignment(p, icon == TextTop),
        TextMiddle => {
            p.line(2.5, 8.0, 13.5, 8.0);
            p.path(&[(8.0, 1.7), (8.0, 5.35)], false);
            p.head((8.0, 5.35), FRAC_PI_2, 2.8);
            p.path(&[(8.0, 14.3), (8.0, 10.65)], false);
            p.head((8.0, 10.65), -FRAC_PI_2, 2.8);
        }
        Eyedropper => {
            // A squeeze bulb above the collar, hollow glass below. The drop is
            // separate from the nozzle so it reads differently from a pen tip.
            p.fill(&capsule((9.95, 5.1), (11.55, 3.5), 2.05));
            p.line(6.25, 3.3, 11.75, 8.8);
            p.poly(&[(7.9, 4.95), (3.4, 9.45), (3.15, 11.1), (3.95, 11.9), (5.6, 11.65), (10.1, 7.15)], false);
            p.dot(2.15, 13.8, 1.05);
        }
        Code => {
            p.poly(&[(4.85, 4.8), (1.65, 8.0), (4.85, 11.2)], false);
            p.poly(&[(11.15, 4.8), (14.35, 8.0), (11.15, 11.2)], false);
            p.line(9.3, 2.65, 6.7, 13.35);
        }
        Assets => {
            // Two columns on the same centres. The sharp shapes overshoot the round ones.
            p.rounded(&[(4.5, 1.55), (7.45, 4.5), (4.5, 7.45), (1.55, 4.5)], 0.62);
            p.circle(11.5, 4.5, 2.45);
            p.rounded(&[(2.15, 9.15), (6.85, 9.15), (6.85, 13.85), (2.15, 13.85)], 1.1);
            p.rounded(&[(11.5, 8.6), (14.4, 13.85), (8.6, 13.85)], 0.72);
        }
        Library => {
            // Two leaves with a single shared spine.
            for side in [-1.0, 1.0] {
                let leaf = [(0.0, 4.25), (1.3, 3.55), (2.5, 3.25), (6.15, 3.25), (6.15, 12.0), (2.5, 12.0), (1.3, 12.3), (0.0, 13.0)];
                p.poly(&leaf.map(|(x, y)| (8.0 + x * side, y)), false);
            }
            p.line(8.0, 4.25, 8.0, 13.0);
        }
        Layers => {
            p.rounded(&[(8.0, 2.0), (14.4, 5.1), (8.0, 8.2), (1.6, 5.1)], 0.85);
            for y in [7.95, 10.8] {
                p.poly(&[(2.0, y), (8.0, y + 2.95), (14.0, y)], false);
            }
        }
        Blend => {
            p.circle(5.9, 9.3, 4.0);
            p.circle(10.1, 6.7, 4.0);
        }
        Contrast => {
            p.circle(8.0, 8.0, 5.75);
            p.line(4.0, 12.0, 12.0, 4.0);
            p.line(6.2, 13.4, 13.4, 6.2);
            p.line(9.3, 13.3, 13.3, 9.3);
        }
        Export => {
            p.path(&[(8.0, 9.85), (8.0, 2.0)], false);
            p.head((8.0, 2.0), -FRAC_PI_2, 4.0);
            let mut tray = vec![(2.5, 8.5)];
            tray.extend(arc_pts(4.5, 11.55, 2.0, PI, FRAC_PI_2));
            tray.extend(arc_pts(11.5, 11.55, 2.0, FRAC_PI_2, 0.0));
            tray.push((13.5, 8.5));
            p.path(&tray, false);
        }
        StrokeIcon => p.rect(3.0, 3.0, 13.0, 13.0, 2.7),
        Fill => p.fill_rect(3.0, 3.0, 13.0, 13.0, 2.7),
        GradientLinear => {
            p.rect(2.6, 2.6, 13.4, 13.4, 2.3);
            p.shade(&[(4.15, 4.15, 1.0), (11.85, 4.15, 0.0), (11.85, 11.85, 0.0), (4.15, 11.85, 1.0)], &[0, 1, 2, 0, 2, 3]);
        }
        GradientRadial => {
            p.rect(2.6, 2.6, 13.4, 13.4, 2.3);
            p.shade_fan(4.6, |_| 1.0, |_| 0.0);
        }
        GradientAngular => {
            p.rect(2.6, 2.6, 13.4, 13.4, 2.3);
            p.shade_fan(3.95, |t| 1.0 - t, |t| 1.0 - t);
        }
        GradientDiamond => {
            p.rect(2.6, 2.6, 13.4, 13.4, 2.3);
            let v = [(8.0, 8.0, 1.0), (8.0, 3.4, 0.0), (12.6, 8.0, 0.0), (8.0, 12.6, 0.0), (3.4, 8.0, 0.0)];
            p.shade(&v, &[0, 1, 2, 0, 2, 3, 0, 3, 4, 0, 4, 1]);
        }
        Moon => {
            // A crescent: the outer rim, then the shadowing circle's edge back. Both arcs stop short
            // of where the circles meet, so each tip is two blunt joins (a single cusp join folds).
            let mut m: Vec<(f32, f32)> = arc_pts(8.0, 8.0, 5.5, 0.166 + 0.12, TAU - 1.737 - 0.12).collect();
            m.extend(arc_pts(11.0, 5.0, 4.6, -2.586 - 0.18, 1.016 - TAU + 0.18));
            p.path(&m, true);
        }
        Undo | Redo => history_arrow(p, icon == Undo),
        Hug => {
            p.line(1.8, 8.0, 5.8, 8.0);
            p.head((5.8, 8.0), 0.0, 3.3);
            p.line(14.2, 8.0, 10.2, 8.0);
            p.head((10.2, 8.0), PI, 3.3);
            p.line(8.0, 3.3, 8.0, 12.7);
        }
        FillContainer => {
            p.line(2.0, 8.0, 14.0, 8.0);
            p.head((2.0, 8.0), PI, 4.1);
            p.head((14.0, 8.0), 0.0, 4.1);
        }
        Fixed => {
            p.line(2.65, 3.7, 2.65, 12.3);
            p.line(13.35, 3.7, 13.35, 12.3);
            p.line(2.65, 8.0, 13.35, 8.0);
        }
        PaddingH | PaddingV | PaddingTop | PaddingRight | PaddingBottom | PaddingLeft => padding(p, icon),
        Online => {
            p.circle(8.0, 8.0, 5.9);
            p.line(2.1, 8.0, 13.9, 8.0);
            let meridian: Vec<_> = arc_pts(8.0, 8.0, 5.9, 0.0, TAU).map(|(x, y)| (8.0 + (x - 8.0) * 0.425, y)).collect();
            p.path(&meridian, true);
        }
        LiveShared | LiveDisconnected | LivePrivate => sharing_status(p, icon),
        Clock => {
            p.circle(8.0, 8.0, 5.85);
            p.poly(&[(8.0, 4.5), (8.0, 8.0), (10.55, 9.65)], false);
        }
        ShapeBuilder | ShapeBuilderRemove => shape_builder(p, icon == ShapeBuilder),
        Eraser => {
            p.rounded(&[(1.85, 9.45), (9.1, 2.2), (14.15, 7.25), (7.95, 13.45), (5.85, 13.45)], 1.0);
            p.line(5.15, 6.15, 10.2, 11.2);
            p.line(6.4, 13.45, 14.0, 13.45);
        }
        VariableWidth => {
            // Taper the stroke through the middle of the two width handles.
            let edge = |i, side: f32| {
                let t = i as f32 / 16.0;
                (1.65 + 12.7 * t, 8.0 + side * 2.15 * (t * PI).sin())
            };
            let lens: Vec<_> = (0..=16).map(|i| edge(i, -1.0)).chain((1..16).rev().map(|i| edge(i, 1.0))).collect();
            p.fill(&lens);
            p.line(8.0, 2.75, 8.0, 13.25);
            p.dot(8.0, 2.75, 1.25);
            p.dot(8.0, 13.25, 1.25);
        }
        Variable => {
            p.rounded(&[(8.0, 1.8), (13.35, 4.9), (13.35, 11.1), (8.0, 14.2), (2.65, 11.1), (2.65, 4.9)], 1.35);
            p.dot(8.0, 8.0, 1.6);
        }
        Detach => {
            p.poly(&[(3.45, 9.85), (1.6, 8.0), (8.0, 1.6), (9.85, 3.45)], false);
            p.poly(&[(12.55, 6.15), (14.4, 8.0), (8.0, 14.4), (6.15, 12.55)], false);
            p.line(2.5, 13.5, 13.5, 2.5);
        }
        Swap => {
            p.line(2.45, 5.0, 13.55, 5.0);
            p.head((13.55, 5.0), 0.0, 3.6);
            p.line(13.55, 11.0, 2.45, 11.0);
            p.head((2.45, 11.0), PI, 3.6);
        }
        Prototype => {
            p.dot(3.35, 11.65, 1.8);
            let mut link = vec![(3.35, 11.65)];
            link.extend(arc_pts(5.35, 9.5, 2.15, FRAC_PI_2, 0.0));
            link.extend(arc_pts(9.65, 7.25, 2.15, PI, 3.0 * FRAC_PI_2));
            link.push((13.75, 5.1));
            p.path(&link, false);
            p.head((13.75, 5.1), 0.0, 4.0);
        }
        Preview => {
            p.rect(2.0, 2.5, 14.0, 13.5, 1.55);
            p.line(2.0, 5.5, 14.0, 5.5);
            p.fill(&[(6.85, 7.3), (10.55, 9.5), (6.85, 11.7)]);
        }
        AbsolutePosition => {
            p.rect(2.25, 2.25, 13.75, 13.75, 2.0);
            p.fill_rect(6.45, 5.45, 10.55, 9.55, 0.85);
            p.line(8.5, 2.25, 8.5, 5.45);
            p.line(10.55, 7.5, 13.75, 7.5);
        }
        Slot => {
            p.dashed_box(2.5, 2.5, 13.5, 13.5, 3);
            p.line(8.0, 5.65, 8.0, 10.35);
            p.line(5.65, 8.0, 10.35, 8.0);
        }
        Adjust => {
            for (x, y) in [(10.45, 4.65), (5.55, 11.35)] {
                p.circle(x, y, 2.05);
                p.path(&[(2.0, y), (x - 2.05, y)], false);
                p.path(&[(x + 2.05, y), (14.0, y)], false);
            }
        }
        ViewList => list_view(p),
        Reaction => {
            p.circle(8.0, 8.0, 6.0);
            p.dot(5.85, 6.55, 0.85);
            p.dot(10.15, 6.55, 0.85);
            p.arc(8.0, 8.4, 2.85, 0.52, PI - 0.52);
        }
        DragHandle => {
            for y in [4.0, 8.0, 12.0] {
                p.dot(6.0, y, 1.1);
                p.dot(10.0, y, 1.1);
            }
        }
        ViewGrid => four_tiles(p, [2.4, 9.3], 4.3, 1.0),
        ArcStart => {
            p.circle(8.0, 8.0, 5.55);
            p.line(8.0, 8.0, 11.92, 4.08);
            p.dot(11.92, 4.08, 1.5);
        }
        ArcSweep => {
            // The opening faces right in the inspector.
            let mut wedge = vec![(8.0, 8.0)];
            wedge.extend(arc_pts(8.0, 8.0, 5.55, FRAC_PI_4, 7.0 * FRAC_PI_4));
            p.path(&wedge, true);
        }
        ArcRatio => {
            p.circle(8.0, 8.0, 5.55);
            p.circle(8.0, 8.0, 2.35);
        }
        GamutWarning => {
            p.rounded(&[(8.0, 1.45), (14.6, 13.55), (1.4, 13.55)], 1.65);
            p.line(8.0, 5.85, 8.0, 8.55);
            p.dot(8.0, 10.95, 0.8);
        }
        PenNib => {
            // The nib's shoulders extend under the solid grip at both ends.
            let (s, c) = 0.62f32.sin_cos();
            let at = |(x, y): (f32, f32)| (8.0 + x * c - y * s, 8.0 + x * s + y * c);
            let mut edge = vec![(2.55, -4.2)];
            edge.extend(arc_pts(2.04, 0.81, 1.65, -0.3, 0.57));
            edge.extend(arc_pts(0.0, 6.16, 0.48, 0.57, FRAC_PI_2));
            let other = edge.iter().rev().skip(1).map(|&(x, y)| (-x, y));
            let nib: Vec<_> = edge.iter().copied().chain(other).map(at).collect();
            p.path(&nib, false);
            p.path(&[at((0.0, 6.6)), at((0.0, 0.95))], false);
            let (x, y) = at((0.0, 0.95));
            p.dot(x, y, 1.12);
            p.fill(&capsule(at((-3.05, -4.38)), at((3.05, -4.38)), 0.96));
        }
        Board => {
            // Fold one corner into the note, keeping the inside of the fold clear.
            let mut note = vec![(13.75, 9.5), (9.5, 13.75)];
            note.extend(arc_pts(4.0, 12.0, 1.75, FRAC_PI_2, PI));
            note.extend(arc_pts(4.0, 4.0, 1.75, PI, 3.0 * FRAC_PI_2));
            note.extend(arc_pts(12.0, 4.0, 1.75, -FRAC_PI_2, 0.0));
            p.path(&note, true);
            p.corner(9.5, 9.5, 1.0, 1.0, 4.25, 1.3);
            p.line(5.2, 5.45, 10.75, 5.45);
            p.line(5.2, 8.25, 7.1, 8.25);
        }
        Templates => {
            p.rect(1.95, 2.85, 14.05, 13.15, 1.8);
            p.fill_rect(4.15, 5.1, 7.75, 8.7, 0.85);
            p.line(10.0, 6.15, 11.6, 6.15);
            p.line(10.0, 9.85, 11.6, 9.85);
        }
        Table => {
            p.rect(1.95, 2.85, 14.05, 13.15, 1.8);
            p.line(1.95, 6.55, 14.05, 6.55);
            p.line(6.6, 6.55, 6.6, 13.15);
        }
        AddRow | RemoveRow => table_row(p, icon == AddRow),
        AddColumn | RemoveColumn => table_column(p, icon == AddColumn),
        Marker => {
            // A wide pen with a rear seam and a blunt, slanted felt tip.
            p.rounded(&[(1.9, 12.15), (3.45, 8.25), (10.1, 1.6), (14.4, 5.9), (7.75, 12.55), (3.85, 14.1)], 0.95);
            p.line(8.1, 3.6, 12.4, 7.9);
            p.fill(&[(1.9, 12.15), (2.8, 9.85), (6.15, 13.2), (3.85, 14.1)]);
        }
        Highlighter => {
            // The broad cut face sits parallel to its underline.
            p.rounded(&[(2.0, 11.35), (3.55, 7.5), (9.6, 1.45), (14.35, 6.2), (9.2, 11.35)], 1.0);
            p.fill(&[(2.0, 11.35), (3.55, 7.5), (7.4, 11.35)]);
            p.line(1.95, 14.1, 14.05, 14.1);
        }
        Connector | CurvedConnector => connector(p, icon == Connector),
        Shapes => {
            p.rect(1.9, 5.75, 10.25, 14.1, 1.65);
            p.circle(10.25, 5.75, 3.85);
        }
        Tape => {
            p.rounded(&[(1.45, 10.5), (10.45, 1.5), (11.4, 4.4), (13.35, 3.55), (14.55, 5.5), (5.55, 14.5), (4.6, 11.6), (2.65, 12.45)], 0.57);
            p.line(5.4, 6.55, 9.45, 10.6);
        }
        Stamp => {
            p.circle(8.0, 8.0, 5.9);
            p.poly(&[(5.15, 8.15), (7.15, 10.15), (10.95, 6.1)], false);
        }
        MindMap => mind_map(p),
        Timer => {
            // The stem meets the dial under the button.
            p.path(
                &[
                    (13.2, 9.1),
                    (13.180914, 9.548677),
                    (13.124694, 9.986756),
                    (13.032902, 10.412675),
                    (12.907098, 10.824875),
                    (12.748844, 11.221793),
                    (12.559699, 11.601869),
                    (12.341225, 11.963543),
                    (12.094983, 12.305252),
                    (11.822534, 12.625436),
                    (11.525437, 12.922535),
                    (11.205255, 13.194986),
                    (10.863547, 13.44123),
                    (10.501876, 13.659706),
                    (10.1218, 13.848851),
                    (9.724882, 14.007106),
                    (9.312683, 14.132909),
                    (8.886762, 14.2247),
                    (8.448681, 14.280917),
                    (8.0, 14.3),
                    (7.551319, 14.280909),
                    (7.113238, 14.224687),
                    (6.687317, 14.132893),
                    (6.275118, 14.007089),
                    (5.8782, 13.848834),
                    (5.498124, 13.659691),
                    (5.136453, 13.441219),
                    (4.794745, 13.194979),
                    (4.474563, 12.922532),
                    (4.177466, 12.625439),
                    (3.905017, 12.305259),
                    (3.658775, 11.963554),
                    (3.440301, 11.601884),
                    (3.251156, 11.22181),
                    (3.092902, 10.824892),
                    (2.967098, 10.412692),
                    (2.875306, 9.986769),
                    (2.819086, 9.548685),
                    (2.8, 9.1),
                    (2.819087, 8.651315),
                    (2.875307, 8.213231),
                    (2.9671, 7.787308),
                    (3.092904, 7.375108),
                    (3.251158, 6.97819),
                    (3.440302, 6.598116),
                    (3.658776, 6.236446),
                    (3.905017, 5.894741),
                    (4.177467, 5.574561),
                    (4.474562, 5.277468),
                    (4.794744, 5.005021),
                    (5.136451, 4.758781),
                    (5.498123, 4.540309),
                    (5.878198, 4.351166),
                    (6.275116, 4.192911),
                    (6.687316, 4.067107),
                    (7.113237, 3.975313),
                    (7.551319, 3.919091),
                    (8.0, 3.9),
                    (8.448681, 3.919083),
                    (8.886763, 3.9753),
                    (9.312684, 4.067091),
                    (9.724884, 4.192894),
                    (10.121802, 4.351149),
                    (10.501877, 4.540294),
                    (10.863549, 4.75877),
                    (11.205256, 5.005014),
                    (11.525438, 5.277465),
                    (11.822533, 5.574564),
                    (12.094983, 5.894748),
                    (12.341224, 6.236457),
                    (12.559698, 6.598131),
                    (12.748842, 6.978207),
                    (12.907096, 7.375125),
                    (13.0329, 7.787325),
                    (13.124693, 8.213244),
                    (13.180913, 8.651323),
                ],
                true,
            );
            p.line(6.25, 1.75, 9.75, 1.75);
            p.line(10.333333, 7.0, 8.0, 8.766667);
            p.line(7.994976, 1.986994, 8.0, 3.9);
        }
        Pause => {
            for x in [5.4, 10.6] {
                p.fill(&capsule((x, 3.95), (x, 12.05), 1.15));
            }
        }
        Sound | SoundOff => speaker(p, icon == Sound),
        Vote => {
            p.rect(2.25, 9.35, 13.75, 13.8, 1.45);
            p.poly(&[(4.15, 9.35), (4.15, 2.1), (11.85, 2.1), (11.85, 9.35)], false);
            p.poly(&[(6.2, 5.8), (7.5, 7.1), (9.85, 4.75)], false);
        }
        PopOut | PopIn => pop_window(p, icon == PopOut),
        Folder => {
            p.rounded(&[(1.85, 3.15), (6.0, 3.15), (7.8, 4.95), (14.15, 4.95), (14.15, 12.85), (1.85, 12.85)], 1.3);
        }
        FolderPlus => {
            p.rounded(&[(1.85, 3.15), (6.0, 3.15), (7.8, 4.95), (14.15, 4.95), (14.15, 12.85), (1.85, 12.85)], 1.3);
            p.line(8.0, 7.0, 8.0, 10.8);
            p.line(6.1, 8.9, 9.9, 8.9);
        }
        StarFilled => filled_star(p),
        Measure => {
            for x in [1.95, 14.05] {
                p.line(x, 3.65, x, 12.35);
            }
            p.line(3.95, 8.0, 12.05, 8.0);
            p.head((3.95, 8.0), PI, 2.75);
            p.head((12.05, 8.0), 0.0, 2.75);
        }
        Annotate => {
            p.rect(5.15, 2.15, 13.85, 10.35, 1.85);
            p.line(7.7, 5.05, 11.3, 5.05);
            p.line(7.7, 7.55, 9.6, 7.55);
            p.line(5.65, 9.85, 2.95, 12.55);
            p.dot(2.95, 12.55, 1.45);
        }
        Branch => {
            p.circle(4.45, 3.95, 1.9);
            p.circle(4.45, 12.05, 1.9);
            p.circle(11.55, 4.95, 1.9);
            p.line(4.45, 5.85, 4.45, 10.15);
            let mut fork: Vec<_> = arc_pts(8.25, 6.85, 3.3, 0.0, FRAC_PI_2).collect();
            fork.push((4.45, 10.15));
            p.path(&fork, false);
        }
        Logo => {
            // FigCraft's own mark: the curled tail of the chameleon on the app icon. One bold
            // stroke: a shaft along the bottom, then three half turns, each tighter than the last.
            let mut tail = vec![(13.75, 13.0)];
            tail.extend(arc_pts(7.25, 8.0, 5.0, FRAC_PI_2, 3.0 * FRAC_PI_2));
            tail.extend(arc_pts(7.25, 6.5, 3.5, 3.0 * FRAC_PI_2, 5.0 * FRAC_PI_2));
            tail.extend(arc_pts(7.25, 8.25, 1.75, FRAC_PI_2, 3.0 * FRAC_PI_2));
            let v: Vec<Pos2> = tail.iter().map(|&(x, y)| p.raw(x, y)).collect();
            p.painter.add(Shape::line(v, Stroke::new(1.7 * p.s, p.color)));
            p.dot(13.75, 13.0, 0.85);
            p.dot(7.25, 6.5, 0.85);
        }
    }
}

/// SVG path data outlines on a `size`-unit box, painted into `rect`: each part filled, or
/// stroked `width` box units wide. Board shapes and stamp marks are drawn this way in the UI from
/// the same outlines the canvas has.
pub fn paint_outlines(painter: &Painter, rect: Rect, size: f64, parts: &[(&figcraft_geom::BezPath, bool)], color: Color32, width: f32) {
    let s = rect.width().min(rect.height()) / size as f32;
    let px = 1.0 / painter.ctx().pixels_per_point();
    let o = rect.center() - Vec2::splat(size as f32 * s / 2.0);
    let p = P { painter, o, s, px, stroke: Stroke::new((width * s).max(px), color), color };
    for (path, filled) in parts {
        let mut sub: Vec<(f32, f32)> = Vec::new();
        let flush = |sub: &mut Vec<(f32, f32)>, closed: bool| {
            if sub.len() >= 2 {
                if *filled { p.outline_fill(sub) } else { p.outline_path(sub, closed) }
            }
            sub.clear();
        };
        let mut closed = false;
        figcraft_geom::kurbo::flatten(path.iter(), 0.25, |el| match el {
            figcraft_geom::kurbo::PathEl::MoveTo(q) => {
                flush(&mut sub, closed);
                closed = false;
                sub.push((q.x as f32, q.y as f32));
            }
            figcraft_geom::kurbo::PathEl::LineTo(q) => sub.push((q.x as f32, q.y as f32)),
            figcraft_geom::kurbo::PathEl::ClosePath => closed = true,
            _ => {}
        });
        flush(&mut sub, closed);
    }
}

// Document shape and stamp paths retain their original rendering independently of Icon.
impl P<'_> {
    fn outline_path(&self, pts: &[(f32, f32)], closed: bool) {
        let v: Vec<Pos2> = pts.iter().map(|&(x, y)| self.raw(x, y)).collect();
        self.outline_stroke_pts(v, closed);
    }
    fn outline_stroke_pts(&self, v: Vec<Pos2>, closed: bool) {
        if closed {
            self.painter.add(Shape::closed_line(v, self.stroke));
        } else {
            self.painter.add(Shape::line(v, self.stroke));
        }
    }
    /// A filled polygon, convex or not.
    fn outline_fill(&self, pts: &[(f32, f32)]) {
        let v: Vec<Pos2> = pts.iter().map(|&(x, y)| self.raw(x, y)).collect();
        let n = v.len();
        let turn = |i: usize| {
            let (a, b, c) = (v[i], v[(i + 1) % n], v[(i + 2) % n]);
            (b - a).x * (c - b).y - (b - a).y * (c - b).x
        };
        let convex = n >= 3 && ((0..n).all(|i| turn(i) >= 0.0) || (0..n).all(|i| turn(i) <= 0.0));
        if convex {
            self.painter.add(Shape::convex_polygon(v, self.color, Stroke::NONE));
            return;
        }
        let indices = triangulate(&v);
        if !indices.is_empty() {
            let mut mesh = Mesh::default();
            for p in &v {
                mesh.colored_vertex(*p, self.color);
            }
            mesh.indices = indices;
            self.painter.add(Shape::mesh(mesh));
        }
        // A hairline around the mesh gives it the same soft edge as the convex fills.
        self.painter.add(Shape::closed_line(v, Stroke::new(self.px, self.color)));
    }
}

// The cap should extend as far along a stroke as the edge extends across it,
// including at fractional display scales.
#[test]
fn open_stroke_ends_follow_the_stroke_radius() {
    let ctx = egui::Context::default();
    let color = Color32::WHITE;
    for width in [1.0, 1.25, 1.49, 1.5, 1.51, 2.0, 2.5] {
        let mut out = ctx.run_ui(Default::default(), |ui| {
            let p = P { painter: ui.painter(), o: Pos2::ZERO, s: 1.0, px: 1.0, stroke: Stroke::new(width, color), color };
            p.path(&[(4.0, 8.0), (12.0, 8.0)], false);
        });
        out.textures_delta.clear();
        let mut bounds = Rect::NOTHING;
        for primitive in ctx.tessellate(out.shapes, 1.0) {
            if let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive {
                bounds = bounds.union(mesh.calc_bounds());
            }
        }
        let radius = bounds.height() * 0.5;
        for extent in [4.0 - bounds.left(), bounds.right() - 12.0] {
            assert!((extent - radius).abs() < 0.001, "width {width}, end {extent}, radius {radius}");
        }
    }
}

// Sample the body and fringe at both ends, away from triangle edges.
// The last step of a fade should change only the tint.
#[test]
fn fading_arc_ends_receive_one_layer_of_ink() {
    let ctx = egui::Context::default();
    ctx.tessellation_options_mut(|opts| opts.prerasterized_discs = false);
    for scale in [1.0, 1.2, 1.5, 2.0] {
        ctx.set_pixels_per_point(scale);
        let coverage = |alpha| {
            let color = Color32::from_white_alpha(alpha);
            let mut out = ctx.run_ui(Default::default(), |ui| {
                let p = P { painter: ui.painter(), o: Pos2::ZERO, s: 1.0, px: 1.0 / scale, stroke: Stroke::new(ICON_STROKE, color), color };
                p.arc(8.0, 8.0, 5.0, 0.0, FRAC_PI_2);
            });
            out.textures_delta.clear();
            let primitives = ctx.tessellate(out.shapes, scale);
            [pos2(12.97, 8.3), pos2(8.3, 12.97), pos2(13.03, 7.4), pos2(7.4, 13.03)].map(|sample| {
                let mut ink = None;
                for primitive in &primitives {
                    let egui::epaint::Primitive::Mesh(mesh) = &primitive.primitive else { continue };
                    for triangle in mesh.triangles() {
                        let [a, b, c] = triangle.map(|i| mesh.vertices[i as usize]);
                        let side = |u: Pos2, v: Pos2| (v - u).rot90().dot(sample - u);
                        let (x, y, z) = (side(b.pos, c.pos), side(c.pos, a.pos), side(a.pos, b.pos));
                        if x * y > 0.0 && x * z > 0.0 {
                            assert!(ink.is_none(), "overlapping layers at {sample:?}, alpha {alpha}");
                            let sum = x * a.color.a() as f32 + y * b.color.a() as f32 + z * c.color.a() as f32;
                            ink = Some(sum / (x + y + z) / alpha as f32);
                        }
                    }
                }
                ink.expect("arc should cover the sample")
            })
        };
        let opaque = coverage(255);
        for alpha in [128, 254] {
            for (faded, full) in coverage(alpha).into_iter().zip(opaque) {
                assert!((faded - full).abs() < 0.001, "cap coverage changed at {scale}×, alpha {alpha}");
            }
        }
    }
}
