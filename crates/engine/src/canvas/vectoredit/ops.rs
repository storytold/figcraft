//! Vector network edits in node-local coordinates: points, handles and mirroring, bending, adding,
//! deleting, cutting and joining. Pure functions on a [`VectorNetwork`]; the session wrappers in
//! `vectoredit.rs` re-fit the node afterwards.

use figcraft_doc::{HandleMirroring, Region, Segment, VectorNetwork, Vertex, WindingRule};
use figcraft_geom::kurbo::{CubicBez, ParamCurve, ParamCurveNearest};
use figcraft_geom::{Affine, Point, Rect, Vec2};

fn tvec(t: (f64, f64)) -> Vec2 {
    Vec2::new(t.0, t.1)
}

fn finite(v: Vec2) -> bool {
    v.x.is_finite() && v.y.is_finite()
}

/// Move vertices by `d`; their handles move with them.
pub fn move_vertices(net: &mut VectorNetwork, idx: &[usize], d: Vec2) {
    if !finite(d) {
        return;
    }
    let seen: std::collections::BTreeSet<usize> = idx.iter().copied().filter(|i| *i < net.vertices.len()).collect();
    for i in &seen {
        if let Some(v) = net.vertices.get_mut(*i) {
            v.x += d.x;
            v.y += d.y;
        }
    }
    if seen.len() == net.vertices.len() {
        let translate = Affine::translate(d);
        for region in &mut net.regions {
            if let Some(frame) = &mut region.paint_space {
                frame.transform = translate * frame.transform;
            }
        }
    }
}

/// Map vertices `idx` through `m` (scale, rotate, flip…); the handles at them follow its linear
/// part. Nothing changes when any result wouldn't be finite.
pub fn transform_vertices(net: &mut VectorNetwork, idx: &[usize], m: Affine) {
    let set: std::collections::BTreeSet<usize> = idx.iter().copied().filter(|i| *i < net.vertices.len()).collect();
    let [a, b, c, d, _, _] = m.as_coeffs();
    let map_t = |t: (f64, f64)| (a * t.0 + c * t.1, b * t.0 + d * t.1);
    let points: Vec<(usize, Point)> = set.iter().filter_map(|i| Some((*i, m * net.vertices.get(*i)?.point()))).collect();
    // (segment, at its start, the mapped handle).
    let handles: Vec<(usize, bool, (f64, f64))> = net
        .segments
        .iter()
        .enumerate()
        .flat_map(|(si, s)| [(si, true, s.a, s.ta), (si, false, s.b, s.tb)])
        .filter(|(_, _, v, _)| set.contains(v))
        .map(|(si, start, _, t)| (si, start, map_t(t)))
        .collect();
    let ok = |x: f64, y: f64| x.is_finite() && y.is_finite();
    if !points.iter().all(|(_, p)| ok(p.x, p.y)) || !handles.iter().all(|(_, _, t)| ok(t.0, t.1)) {
        return;
    }
    for (i, p) in points {
        if let Some(v) = net.vertices.get_mut(i) {
            v.x = p.x;
            v.y = p.y;
        }
    }
    for (si, start, t) in handles {
        if let Some(s) = net.segments.get_mut(si) {
            if start {
                s.ta = t;
            } else {
                s.tb = t;
            }
        }
    }
    if set.len() == net.vertices.len() {
        for region in &mut net.regions {
            if let Some(frame) = &mut region.paint_space {
                frame.transform = m * frame.transform;
            }
        }
    }
}

/// Set a handle to `rel` (relative to its vertex). The vertex's other handle follows its mirroring
/// (none, angle, or angle and length); `independent` (Alt-drag) breaks the mirroring.
pub fn set_handle(net: &mut VectorNetwork, seg: usize, start: bool, rel: (f64, f64), independent: bool) {
    if !(rel.0.is_finite() && rel.1.is_finite()) {
        return;
    }
    let Some(s) = net.segments.get(seg).copied() else { return };
    let vi = if start { s.a } else { s.b };
    let mode = if independent { HandleMirroring::None } else { net.mirroring(vi) };
    net.set_handle(seg, start, rel);
    if independent {
        if let Some(v) = net.vertices.get_mut(vi) {
            v.mirror = Some(HandleMirroring::None);
        }
        return;
    }
    let others: Vec<(usize, bool)> = net.incident(vi).into_iter().filter(|(i, st)| !(*i == seg && *st == start)).collect();
    let [(oi, ostart)] = others.as_slice() else { return };
    let r = tvec(rel);
    let mirrored = match mode {
        HandleMirroring::None => return,
        HandleMirroring::AngleAndLength => -r,
        HandleMirroring::Angle => {
            let len = net.handle(*oi, *ostart).map(|h| tvec(h).hypot()).unwrap_or(0.0);
            if r.hypot() < 1e-9 {
                return;
            }
            -r.normalize() * if len > 1e-9 { len } else { r.hypot() }
        }
    };
    net.set_handle(*oi, *ostart, (mirrored.x, mirrored.y));
}

/// Whether a drag of the handle at `seg`'s `a` end (`start`) or `b` end moves it alone, as
/// [`set_handle`] does when its point's mirroring is `None` or it has no handle across the point.
pub fn moves_alone(net: &VectorNetwork, seg: usize, start: bool) -> bool {
    let Some(s) = net.segments.get(seg) else { return true };
    let vi = if start { s.a } else { s.b };
    net.mirroring(vi) == HandleMirroring::None || net.incident(vi).len() != 2
}

/// Move handles `hs` (segment, the handle at its `a` end) by `d` from where they are now, each as
/// [`set_handle`] would.
pub fn move_handles(net: &mut VectorNetwork, hs: &[(usize, bool)], d: Vec2, independent: bool) {
    let from: Vec<Option<(f64, f64)>> = hs.iter().map(|(s, st)| net.handle(*s, *st)).collect();
    for (&(seg, start), h) in hs.iter().zip(from) {
        if let Some(h) = h {
            set_handle(net, seg, start, (h.0 + d.x, h.1 + d.y), independent);
        }
    }
}

/// Each handle of a sharp point turned smooth by a mirror mode is this fraction of the length of its
/// own segment. Measured in the incumbent (0.3905 and 0.390 at two angles): known to about 3 digits only.
const MIRROR_SMOOTH_FACTOR: f64 = 0.3905;

/// Give a sharp point (two segments, no handles) the handles a mirror mode makes in the incumbent.
/// Both lie on one line through the point, along `(B - A) / |BA|^2 + (C - B) / |BC|^2` (A, C: the far
/// ends of the two segments). "Angle": each is [`MIRROR_SMOOTH_FACTOR`] x its own segment.
/// "Angle and length": both are that factor x the shorter segment (medium confidence: the
/// measurement could not separate this from other rules). Open-path ends, points with a handle
/// already and coincident neighbours are left alone. Returns whether handles were made.
fn smooth_sharp_point(net: &mut VectorNetwork, vi: usize, mode: HandleMirroring) -> bool {
    if mode == HandleMirroring::None {
        return false;
    }
    let inc = net.incident(vi);
    let [(s1, a1), (s2, a2)] = inc.as_slice() else { return false };
    let (Some(h1), Some(h2)) = (net.handle(*s1, *a1), net.handle(*s2, *a2)) else { return false };
    if tvec(h1).hypot() > 1e-9 || tvec(h2).hypot() > 1e-9 {
        return false;
    }
    let far = |s: usize, st: bool| net.segments.get(s).and_then(|x| net.vertices.get(if st { x.b } else { x.a })).map(|v| v.point());
    let (Some(b), Some(a), Some(c)) = (net.vertices.get(vi).map(|v| v.point()), far(*s1, *a1), far(*s2, *a2)) else { return false };
    let (ab, bc) = (b - a, c - b);
    let (la, lc) = (ab.hypot(), bc.hypot());
    if !(la > 1e-9 && lc > 1e-9 && la.is_finite() && lc.is_finite()) {
        return false;
    }
    let d = ab / (la * la) + bc / (lc * lc);
    if !finite(d) || d.hypot() < 1e-12 {
        return false;
    }
    let d = d.normalize();
    let (l_in, l_out) = if mode == HandleMirroring::AngleAndLength {
        let l = MIRROR_SMOOTH_FACTOR * la.min(lc);
        (l, l)
    } else {
        (MIRROR_SMOOTH_FACTOR * la, MIRROR_SMOOTH_FACTOR * lc)
    };
    let (in_h, out_h) = (-d * l_in, d * l_out);
    if !(finite(in_h) && finite(out_h)) {
        return false;
    }
    net.set_handle(*s1, *a1, (in_h.x, in_h.y));
    net.set_handle(*s2, *a2, (out_h.x, out_h.y));
    true
}

/// Set the mirroring of vertices and make their handles agree with it.
pub fn set_mirroring(net: &mut VectorNetwork, verts: &[usize], mode: HandleMirroring) {
    for &vi in verts {
        if smooth_sharp_point(net, vi, mode) {
            if let Some(v) = net.vertices.get_mut(vi) {
                v.mirror = Some(mode);
            }
            continue;
        }
        let inc = net.incident(vi);
        if let [(s1, a1), (s2, a2)] = inc.as_slice()
            && let (Some(h1), Some(h2)) = (net.handle(*s1, *a1), net.handle(*s2, *a2))
        {
            let (h1, h2) = (tvec(h1), tvec(h2));
            match mode {
                HandleMirroring::None => {}
                HandleMirroring::Angle | HandleMirroring::AngleAndLength => {
                    // Keep the longer handle's direction; the other turns opposite.
                    let (lead, lead_is_first) = if h1.hypot() >= h2.hypot() { (h1, true) } else { (h2, false) };
                    if lead.hypot() > 1e-9 {
                        let other_len = if mode == HandleMirroring::AngleAndLength {
                            (h1.hypot() + h2.hypot()) / 2.0
                        } else if lead_is_first {
                            h2.hypot()
                        } else {
                            h1.hypot()
                        };
                        let dir = lead.normalize();
                        let lead_len = if mode == HandleMirroring::AngleAndLength { other_len } else { lead.hypot() };
                        let (a, b) = (dir * lead_len, -dir * if other_len > 1e-9 { other_len } else { lead_len });
                        let (n1, n2) = if lead_is_first { (a, b) } else { (b, a) };
                        net.set_handle(*s1, *a1, (n1.x, n1.y));
                        net.set_handle(*s2, *a2, (n2.x, n2.y));
                    }
                }
            }
        }
        if let Some(v) = net.vertices.get_mut(vi) {
            v.mirror = Some(mode);
        }
    }
}

/// Direction from vertex `vi` along segment `seg` (towards its other end).
fn away(net: &VectorNetwork, seg: usize, at_start: bool) -> Option<Vec2> {
    let c = net.cubic(seg)?;
    let d = if at_start { c.p3 - c.p0 } else { c.p0 - c.p3 };
    (d.hypot() > 1e-9).then(|| d.normalize())
}

/// Pull symmetric handles out of a point (the Bend tool dragged on a point): `d` is the handle on
/// the side the drag points towards; the opposite side gets `-d`. Mirroring becomes "angle".
pub fn make_smooth(net: &mut VectorNetwork, vi: usize, d: Vec2) {
    if !finite(d) || d.hypot() < 1e-9 {
        return;
    }
    let inc = net.incident(vi);
    let scored: Vec<(usize, bool, f64)> = inc.iter().map(|(s, st)| (*s, *st, away(net, *s, *st).map(|a| a.dot(d)).unwrap_or(0.0))).collect();
    match scored.as_slice() {
        [] => return,
        [(s, st, dot)] => {
            let h = if *dot >= 0.0 { d } else { -d };
            net.set_handle(*s, *st, (h.x, h.y));
        }
        _ => {
            let fwd = scored.iter().copied().max_by(|a, b| a.2.total_cmp(&b.2));
            let back = scored.iter().copied().filter(|x| Some(*x) != fwd).min_by(|a, b| a.2.total_cmp(&b.2));
            if let (Some((s1, a1, _)), Some((s2, a2, _))) = (fwd, back) {
                net.set_handle(s1, a1, (d.x, d.y));
                net.set_handle(s2, a2, (-d.x, -d.y));
            }
        }
    }
    if let Some(v) = net.vertices.get_mut(vi) {
        v.mirror = Some(HandleMirroring::Angle);
    }
}

/// Smooth points automatically: handles along the line between the neighbours, a third of the way
/// to each (endpoints stay as they are).
pub fn auto_smooth(net: &mut VectorNetwork, vi: usize) {
    let inc = net.incident(vi);
    let [(s1, a1), (s2, a2)] = inc.as_slice() else { return };
    let other = |s: usize, st: bool| net.segments.get(s).and_then(|x| net.vertices.get(if st { x.b } else { x.a })).map(|v| v.point());
    let (Some(v), Some(p1), Some(p2)) = (net.vertices.get(vi).map(|v| v.point()), other(*s1, *a1), other(*s2, *a2)) else { return };
    let dir = p1 - p2;
    if dir.hypot() < 1e-9 {
        return;
    }
    let dir = dir.normalize();
    let (l1, l2) = ((p1 - v).hypot() / 3.0, (p2 - v).hypot() / 3.0);
    let (h1, h2) = (dir * l1, -dir * l2);
    net.set_handle(*s1, *a1, (h1.x, h1.y));
    net.set_handle(*s2, *a2, (h2.x, h2.y));
    if let Some(x) = net.vertices.get_mut(vi) {
        x.mirror = Some(HandleMirroring::Angle);
    }
}

/// Remove a point's handles (a sharp corner).
pub fn make_sharp(net: &mut VectorNetwork, vi: usize) {
    for (s, st) in net.incident(vi) {
        net.set_handle(s, st, (0.0, 0.0));
    }
    if let Some(v) = net.vertices.get_mut(vi) {
        v.mirror = None;
    }
}

/// Bend a segment so its curve passes through `p` at parameter `t` (the Bend tool).
pub fn bend(net: &mut VectorNetwork, seg: usize, t: f64, p: Point) {
    let Some(s) = net.segments.get(seg).copied() else { return };
    let (Some(a), Some(b)) = (net.vertices.get(s.a).copied(), net.vertices.get(s.b).copied()) else { return };
    if !(t.is_finite() && p.x.is_finite() && p.y.is_finite()) {
        return;
    }
    let t = t.clamp(0.05, 0.95);
    // Controls at the chord's thirds plus a shared offset: B(t) = L(t) + 3t(1-t)·off.
    let (a, b) = (a.point(), b.point());
    let k = 3.0 * t * (1.0 - t);
    let off = (p - a.lerp(b, t)) / k;
    let c1 = a + (b - a) / 3.0 + off;
    let c2 = b + (a - b) / 3.0 + off;
    net.set_handle(seg, true, (c1.x - a.x, c1.y - a.y));
    net.set_handle(seg, false, (c2.x - b.x, c2.y - b.y));
}

/// Split segment `seg` at `t`, inserting a vertex; returns its index.
pub fn split_segment(net: &mut VectorNetwork, seg: usize, t: f64) -> Option<usize> {
    let s = net.segments.get(seg).copied()?;
    let c: CubicBez = net.cubic(seg)?;
    // Which way each region loop walks `seg`, read before the split changes its endpoints.
    let reversed: Vec<Vec<bool>> = net
        .regions
        .iter()
        .map(|reg| reg.loops.iter().map(|lp| net.loop_walk(lp).iter().find(|(i, _)| *i == seg).is_some_and(|(_, rev)| *rev)).collect())
        .collect();
    let t = if t.is_finite() { t.clamp(0.01, 0.99) } else { 0.5 };
    let l = c.subsegment(0.0..t);
    let r = c.subsegment(t..1.0);
    net.vertices.push(Vertex::new(l.p3.x, l.p3.y));
    let mid = net.vertices.len() - 1;
    let straight = s.is_straight();
    if let Some(sm) = net.segments.get_mut(seg) {
        sm.b = mid;
        if straight {
            sm.ta = (0.0, 0.0);
            sm.tb = (0.0, 0.0);
        } else {
            sm.ta = (l.p1.x - l.p0.x, l.p1.y - l.p0.y);
            sm.tb = (l.p2.x - l.p3.x, l.p2.y - l.p3.y);
        }
    }
    let new_seg = if straight {
        Segment { a: mid, ..s }
    } else {
        // A point added on a curve keeps it smooth.
        if let Some(v) = net.vertices.get_mut(mid) {
            v.mirror = Some(HandleMirroring::Angle);
        }
        Segment { a: mid, b: s.b, ta: (r.p1.x - r.p0.x, r.p1.y - r.p0.y), tb: (r.p2.x - r.p3.x, r.p2.y - r.p3.y), stroke: s.stroke }
    };
    net.segments.push(new_seg);
    let ni = net.segments.len() - 1;
    for (r, reg) in net.regions.iter_mut().enumerate() {
        for (l, lp) in reg.loops.iter_mut().enumerate() {
            if let Some(pos) = lp.iter().position(|x| *x == seg) {
                // Walked backwards, the new half (mid→b) comes before `seg` (a→mid).
                let rev = reversed.get(r).and_then(|v| v.get(l)).copied().unwrap_or(false);
                lp.insert(if rev { pos } else { pos + 1 }, ni);
            }
        }
    }
    Some(mid)
}

/// Remove vertex `vi` (no segment may use it) and shift higher indices down.
fn remove_vertex_index(net: &mut VectorNetwork, vi: usize) {
    if vi >= net.vertices.len() {
        return;
    }
    net.vertices.remove(vi);
    for s in &mut net.segments {
        if s.a > vi {
            s.a -= 1;
        }
        if s.b > vi {
            s.b -= 1;
        }
    }
}

/// Remove segments (fixing region loops); points left without any segment go too.
pub fn remove_segments(net: &mut VectorNetwork, segs: &[usize]) {
    let before = net.segments.len();
    let mut touched: Vec<usize> = segs.iter().filter_map(|s| net.segments.get(*s)).flat_map(|s| [s.a, s.b]).collect();
    remove_segments_only(net, segs);
    touched.sort_unstable();
    touched.dedup();
    for &vi in touched.iter().rev() {
        if net.incident(vi).is_empty() {
            remove_vertex_index(net, vi);
        }
    }
    reopen_loops(net);
    if net.segments.len() != before {
        close_bridged_loops(net);
        join_bridged_loops(net);
    }
}

fn remove_segments_only(net: &mut VectorNetwork, segs: &[usize]) {
    let mut segs: Vec<usize> = segs.iter().copied().filter(|s| *s < net.segments.len()).collect();
    segs.sort_unstable();
    segs.dedup();
    let mut map: Vec<Option<usize>> = (0..net.segments.len()).map(Some).collect();
    for &si in segs.iter().rev() {
        net.segments.remove(si);
        if let Some(m) = map.get_mut(si) {
            *m = None;
        }
    }
    for (k, m) in map.iter_mut().flatten().enumerate() {
        *m = k;
    }
    for r in &mut net.regions {
        for lp in &mut r.loops {
            *lp = lp.iter().filter_map(|i| map.get(*i).copied().flatten()).collect();
        }
        r.loops.retain(|l| l.len() >= 2);
    }
    net.regions.retain(|r| !r.loops.is_empty());
}

/// Delete vertices, joining their neighbours where a vertex had exactly two segments (`heal`).
pub fn delete_vertices(net: &mut VectorNetwork, idx: &[usize], heal: bool) {
    let before = net.vertices.len();
    let mut idx: Vec<usize> = idx.to_vec();
    idx.sort_unstable();
    idx.dedup();
    for &vi in idx.iter().rev() {
        if vi >= net.vertices.len() {
            continue;
        }
        let touching: Vec<usize> = net.incident(vi).into_iter().map(|(i, _)| i).collect();
        let mut healed = None;
        if heal && let [s1, s2] = touching.as_slice() {
            let (Some(x), Some(y)) = (net.segments.get(*s1).copied(), net.segments.get(*s2).copied()) else { continue };
            let o1 = if x.a == vi { (x.b, x.tb) } else { (x.a, x.ta) };
            let o2 = if y.a == vi { (y.b, y.tb) } else { (y.a, y.ta) };
            if o1.0 != o2.0 {
                let curved = !(x.is_straight() && y.is_straight());
                let (ta, tb) = if curved { heal_handles(net, vi, o1, o2).unwrap_or((o1.1, o2.1)) } else { (o1.1, o2.1) };
                let stroke = if x.stroke == y.stroke { x.stroke } else { None };
                healed = Some(Segment { a: o1.0, b: o2.0, ta, tb, stroke });
            }
        }
        // Remove touching segments (descending) and fix region loops (the healed segment takes
        // the removed ones' place).
        let mut map: Vec<Option<usize>> = (0..net.segments.len()).map(Some).collect();
        for &si in touching.iter().rev() {
            net.segments.remove(si);
            if let Some(m) = map.get_mut(si) {
                *m = None;
            }
        }
        for (k, m) in map.iter_mut().flatten().enumerate() {
            *m = k;
        }
        let healed_index = healed.map(|s| {
            net.segments.push(s);
            net.segments.len() - 1
        });
        for r in &mut net.regions {
            for lp in &mut r.loops {
                let mut out = Vec::new();
                let mut inserted = false;
                for si in lp.iter() {
                    match map.get(*si).copied().flatten() {
                        Some(n) => out.push(n),
                        None => {
                            if let (Some(h), false) = (healed_index, inserted) {
                                out.push(h);
                                inserted = true;
                            }
                        }
                    }
                }
                *lp = out;
            }
            r.loops.retain(|l| l.len() >= 2);
        }
        net.regions.retain(|r| !r.loops.is_empty());
        remove_vertex_index(net, vi);
    }
    net.sanitize();
    reopen_loops(net);
    if net.vertices.len() != before {
        close_bridged_loops(net);
        join_bridged_loops(net);
    }
}

/// Handles for the curve that heals over deleted point `vi` between `(vertex, handle)` ends `o1`
/// and `o2`: each end keeps its handle's direction (towards the deleted point when it had none),
/// and the lengths are chosen so the curve still passes through the deleted point.
fn heal_handles(net: &VectorNetwork, vi: usize, o1: (usize, (f64, f64)), o2: (usize, (f64, f64))) -> Option<((f64, f64), (f64, f64))> {
    let p = net.vertices.get(vi)?.point();
    let (a, b) = (net.vertices.get(o1.0)?.point(), net.vertices.get(o2.0)?.point());
    let dir = |h: (f64, f64), from: Point| {
        let h = tvec(h);
        let d = if h.hypot() > 1e-9 { h } else { p - from };
        (d.hypot() > 1e-9).then(|| d.normalize())
    };
    let (d1, d2) = (dir(o1.1, a)?, dir(o2.1, b)?);
    let (la, lb) = ((p - a).hypot(), (p - b).hypot());
    let t = la / (la + lb).max(1e-12);
    // B(t) with both handles zero, and how much each handle length moves it.
    let (u, k1, k2) = (1.0 - t, 3.0 * (1.0 - t).powi(2) * t, 3.0 * (1.0 - t) * t * t);
    let base = (a.to_vec2() * (u.powi(3) + 3.0 * u * u * t) + b.to_vec2() * (3.0 * u * t * t + t.powi(3))).to_point();
    let r = p - base;
    let (c1, c2) = (d1 * k1, d2 * k2);
    let det = c1.cross(c2);
    let (l1, l2) = if det.abs() > 1e-9 * c1.hypot() * c2.hypot() {
        (r.cross(c2) / det, c1.cross(r) / det)
    } else {
        // Parallel handles: one shared length, the best fit.
        let c = c1 + c2;
        let l = r.dot(c) / c.hypot2().max(1e-12);
        (l, l)
    };
    let ok = |l: f64| l.is_finite() && l > 0.0;
    (ok(l1) && ok(l2)).then_some(((d1.x * l1, d1.y * l1), (d2.x * l2, d2.y * l2)))
}

/// After a loop was broken open, start it where the break is so it's one continuous chain (the fill
/// then closes it with a straight line, like an open path's fill).
fn reopen_loops(net: &mut VectorNetwork) {
    let segs = net.segments.clone();
    let shares = |x: usize, y: usize| -> bool {
        match (segs.get(x), segs.get(y)) {
            (Some(a), Some(b)) => a.a == b.a || a.a == b.b || a.b == b.a || a.b == b.b,
            _ => false,
        }
    };
    for r in &mut net.regions {
        for lp in &mut r.loops {
            let n = lp.len();
            if n < 2 {
                continue;
            }
            let brk = (0..n).find(|k| {
                let prev = lp.get((k + n - 1) % n).copied().unwrap_or(0);
                let cur = lp.get(*k).copied().unwrap_or(0);
                !shares(prev, cur)
            });
            if let Some(k) = brk {
                lp.rotate_left(k);
            }
        }
    }
}

/// After points or segments were removed: an open loop whose two ends a segment in no loop already
/// joins (a bridge drawn between two points before what lay between them was deleted) closes
/// through that segment, at the loop's end so its winding is kept, as `connect` closes it (#1951).
/// Every loop takes what [`VectorNetwork::closing_segment`] gives it against one snapshot of the
/// network, which is what rounding walks: two fills that shared the removed border share the
/// bridge, as they shared the border. Only a removal can open a loop at two points a segment
/// already joins (a cut's ends are new points), so only `delete_vertices` and `remove_segments`
/// run this, and only when they removed something.
fn close_bridged_loops(net: &mut VectorNetwork) {
    let index = net.loop_index();
    let closings: Vec<Option<usize>> = net.regions.iter().flat_map(|r| r.loops.iter()).map(|lp| net.closing_segment(lp, &index)).collect();
    for (lp, closing) in net.regions.iter_mut().flat_map(|r| r.loops.iter_mut()).zip(closings) {
        if let Some(closing) = closing {
            lp.push(closing);
        }
    }
}

/// Loops of one region broken open, as cutting a section out of a ring leaves its outline and its
/// hole, that segments in no loop join end to end into one ring (the cut's edges, drawn with the
/// pen before or after) become one loop through those segments, so the fill follows the cut
/// instead of closing each part with a straight line across the gap (#3703). As
/// [`close_bridged_loops`] does for the two ends of one loop (#1951), only an unambiguous ring is
/// joined: at each end exactly one such segment leading to an end of another broken loop of the
/// region or, last, back to the start (segments in no loop that lead anywhere else don't count),
/// and no other broken loop ending there.
fn join_bridged_loops(net: &mut VectorNetwork) {
    // Which segments are in a loop of any region before anything is joined: regions that share the
    // ring's loops (a shared border) each join through the same cut edges, as they shared the border.
    let mut base = vec![false; net.segments.len()];
    for &x in net.regions.iter().flat_map(|r| r.loops.iter().flatten()) {
        if let Some(f) = base.get_mut(x) {
            *f = true;
        }
    }
    // Every segment in a loop: nothing can join them.
    if base.iter().all(|f| *f) {
        return;
    }
    for ri in 0..net.regions.len() {
        let mut in_loop = base.clone();
        while let Some(loops) = net.regions.get(ri).map(|r| r.loops.clone()) {
            // Each loop's chains: a loop broken at several places (a joined cut whose edges were
            // then deleted) is one chain per piece, and each piece can be joined again.
            let pieces: Vec<(usize, Vec<usize>)> =
                loops.iter().enumerate().flat_map(|(li, lp)| chains(net, lp).into_iter().map(move |c| (li, c))).collect();
            let runs: Vec<Vec<usize>> = pieces.iter().map(|(_, c)| c.clone()).collect();
            let ends: Vec<Option<(usize, usize)>> = runs.iter().map(|c| chain_ends(net, c)).collect();
            // No broken loop here: nothing to join.
            if ends.iter().all(Option::is_none) {
                break;
            }
            let ways = FreeWays::new(net, &in_loop, &ends);
            // A ring leaves and comes back to its first piece through segments in no loop.
            let bridged = |i: usize| ends.get(i).copied().flatten().is_some_and(|(a, b)| !ways.at(a).is_empty() && !ways.at(b).is_empty());
            // Pieces a walk went through without joining are on no ring that could join: a ring's
            // every end has the one way on, so a walk that reaches one of its pieces goes all the way
            // round. No walk starts from them again or goes on through them.
            let mut dead = vec![false; runs.len()];
            let mut found = None;
            for i in 0..runs.len() {
                if dead.get(i).copied().unwrap_or(true) || !bridged(i) {
                    continue;
                }
                match join_from(&runs, &ends, &ways, &dead, i) {
                    Walk::Joined(merged, used) => {
                        found = Some((merged, used));
                        break;
                    }
                    Walk::NotJoined(used) => {
                        for j in used {
                            if let Some(d) = dead.get_mut(j) {
                                *d = true;
                            }
                        }
                    }
                }
            }
            let Some((merged, used)) = found else { break };
            for &x in &merged {
                if let Some(f) = in_loop.get_mut(x) {
                    *f = true;
                }
            }
            // The joined loop takes the place of the first loop it takes a piece of; a loop with
            // pieces left keeps them, in its own order.
            let owners: Vec<usize> = used.iter().filter_map(|p| pieces.get(*p).map(|(li, _)| *li)).collect();
            let at = owners.iter().copied().min().unwrap_or(0);
            let mut out: Vec<Vec<usize>> = Vec::new();
            for (li, lp) in loops.iter().enumerate() {
                if li == at {
                    out.push(merged.clone());
                }
                if !owners.contains(&li) {
                    out.push(lp.clone());
                    continue;
                }
                let left: Vec<usize> = pieces
                    .iter()
                    .enumerate()
                    .filter(|(p, (owner, _))| *owner == li && !used.contains(p))
                    .flat_map(|(_, (_, c))| c.iter().copied())
                    .collect();
                if !left.is_empty() {
                    out.push(left);
                }
            }
            if let Some(r) = net.regions.get_mut(ri) {
                r.loops = out;
            }
        }
    }
}

/// The chains loop `lp` makes in its own order, split where a segment shares no point with the one
/// before (the last chain goes first when it runs on into the first): one for a loop that is whole
/// or broken once, one per piece for a loop broken in more places.
fn chains(net: &VectorNetwork, lp: &[usize]) -> Vec<Vec<usize>> {
    let shares =
        |x: usize, y: usize| net.segments.get(x).zip(net.segments.get(y)).is_some_and(|(p, q)| p.a == q.a || p.a == q.b || p.b == q.a || p.b == q.b);
    let mut out: Vec<Vec<usize>> = Vec::new();
    for &s in lp {
        match out.last_mut() {
            Some(c) if c.last().is_some_and(|&l| shares(l, s)) => c.push(s),
            _ => out.push(vec![s]),
        }
    }
    if out.len() > 1
        && let (Some(&first), Some(&last)) = (out.first().and_then(|c| c.first()), out.last().and_then(|c| c.last()))
        && shares(last, first)
        && let Some(mut tail) = out.pop()
        && let Some(head) = out.first_mut()
    {
        tail.append(head);
        *head = tail;
    }
    out
}

/// How a [`join_from`] walk ended.
enum Walk {
    /// A ring: its segments in walking order and the pieces it takes in.
    Joined(Vec<usize>, Vec<usize>),
    /// A dead end, more than one way on, a piece already found on no ring, or a ring whose ends
    /// aren't all unambiguous: nothing joins, and none of these pieces is on a ring that could.
    NotJoined(Vec<usize>),
}

/// For [`join_from`], worked out once per region so a walk doesn't scan the whole network at each
/// step: the segments in no loop at each point, and the broken loops that end at each point.
struct FreeWays {
    /// Per point: each segment in no loop there, with the point at its other end.
    free: std::collections::HashMap<usize, Vec<(usize, usize)>>,
    /// Per point: the broken loops with an end there.
    ends_at: std::collections::HashMap<usize, Vec<usize>>,
}

impl FreeWays {
    fn new(net: &VectorNetwork, in_loop: &[bool], ends: &[Option<(usize, usize)>]) -> Self {
        let mut free: std::collections::HashMap<usize, Vec<(usize, usize)>> = std::collections::HashMap::new();
        for (i, s) in net.segments.iter().enumerate() {
            if !in_loop.get(i).copied().unwrap_or(true) && s.a != s.b {
                free.entry(s.a).or_default().push((i, s.b));
                free.entry(s.b).or_default().push((i, s.a));
            }
        }
        let mut ends_at: std::collections::HashMap<usize, Vec<usize>> = std::collections::HashMap::new();
        for (j, e) in ends.iter().enumerate() {
            if let Some((a, b)) = *e {
                ends_at.entry(a).or_default().push(j);
                if b != a {
                    ends_at.entry(b).or_default().push(j);
                }
            }
        }
        Self { free, ends_at }
    }

    /// The segments in no loop at point `v`, each with the point at its other end.
    fn at(&self, v: usize) -> &[(usize, usize)] {
        self.free.get(&v).map_or(&[], Vec::as_slice)
    }

    /// The broken loops with an end at point `v`.
    fn loops_ending_at(&self, v: usize) -> &[usize] {
        self.ends_at.get(&v).map_or(&[], Vec::as_slice)
    }
}

/// The ring [`join_bridged_loops`] makes from broken piece `first` of `loops` (their `ends`), if
/// there is one and it is unambiguous: at each end it joins, one segment in no loop to an end of
/// another piece, and no other piece ending there.
fn join_from(loops: &[Vec<usize>], ends: &[Option<(usize, usize)>], ways: &FreeWays, dead: &[bool], first: usize) -> Walk {
    let (Some((start, mut cur)), Some(mut merged)) = (ends.get(first).copied().flatten(), loops.get(first).cloned()) else {
        return Walk::NotJoined(vec![first]);
    };
    let mut used = vec![first];
    let mut taken: std::collections::HashSet<usize> = std::collections::HashSet::from([first]);
    let mut bridges: std::collections::HashSet<usize> = std::collections::HashSet::new();
    loop {
        // The segments in no loop from `cur`: to an end of another broken piece, or back to the start.
        let mut on_ways = ways.at(cur).iter().filter(|(i, _)| !bridges.contains(i)).filter_map(|&(i, v)| {
            if v == start && used.len() > 1 {
                return Some((i, None));
            }
            let mut to = ways.loops_ending_at(v).iter().copied().filter(|j| !taken.contains(j));
            let j = to.next()?;
            to.next().is_none().then_some((i, Some((j, v))))
        });
        let Some((bridge, on)) = on_ways.next() else { return Walk::NotJoined(used) };
        if on_ways.next().is_some() {
            return Walk::NotJoined(used);
        }
        merged.push(bridge);
        bridges.insert(bridge);
        let Some((j, v)) = on else {
            // Every end it joins has that one way and no other piece ending there, the start
            // included: one that could go two ways leaves which ring the fill follows unclear.
            let ways_at = |v: usize| ways.at(v).iter().filter(|(_, w)| !ways.loops_ending_at(*w).is_empty()).count();
            let one = |v: usize| ways_at(v) == 1 && ways.loops_ending_at(v).len() == 1;
            let all_one = used.iter().filter_map(|j| *ends.get(*j)?).all(|(a, b)| one(a) && one(b));
            return if all_one { Walk::Joined(merged, used) } else { Walk::NotJoined(used) };
        };
        if dead.get(j).copied().unwrap_or(true) {
            return Walk::NotJoined(used);
        }
        let (Some((a, b)), Some(lp)) = (ends.get(j).copied().flatten(), loops.get(j)) else { return Walk::NotJoined(used) };
        if a == v {
            merged.extend(lp.iter().copied());
            cur = b;
        } else {
            merged.extend(lp.iter().rev().copied());
            cur = a;
        }
        used.push(j);
        taken.insert(j);
    }
}

/// The two end points of loop `lp` when it walks as one open chain (none when it's closed or
/// doesn't walk in order).
fn chain_ends(net: &VectorNetwork, lp: &[usize]) -> Option<(usize, usize)> {
    let first = net.segments.get(*lp.first()?)?;
    let start = match lp.get(1).and_then(|i| net.segments.get(*i)) {
        Some(second) if first.a == second.a || first.a == second.b => first.b,
        _ => first.a,
    };
    let mut cur = start;
    for i in lp {
        let s = net.segments.get(*i)?;
        cur = if s.a == cur {
            s.b
        } else if s.b == cur {
            s.a
        } else {
            return None;
        };
    }
    (cur != start).then_some((start, cur))
}

/// Cut a segment at `t` into two open ends at the same spot. Returns the two end vertices.
pub fn cut_segment(net: &mut VectorNetwork, seg: usize, t: f64) -> Option<(usize, usize)> {
    let mid = split_segment(net, seg, t)?;
    let ni = net.segments.len().checked_sub(1)?;
    let v = *net.vertices.get(mid)?;
    net.vertices.push(Vertex { mirror: None, ..v });
    let mid2 = net.vertices.len() - 1;
    if let Some(s) = net.segments.get_mut(ni) {
        s.a = mid2;
    }
    if let Some(x) = net.vertices.get_mut(mid) {
        x.mirror = None;
    }
    reopen_loops(net);
    Some((mid, mid2))
}

/// Cut the path at a point: every segment after the first gets its own copy of the point.
pub fn cut_vertex(net: &mut VectorNetwork, vi: usize) -> Vec<usize> {
    let inc = net.incident(vi);
    let Some(v) = net.vertices.get(vi).copied() else { return vec![] };
    let mut out = vec![vi];
    for (s, st) in inc.into_iter().skip(1) {
        net.vertices.push(Vertex { mirror: None, ..v });
        let nv = net.vertices.len() - 1;
        if let Some(seg) = net.segments.get_mut(s) {
            if st {
                seg.a = nv;
            } else {
                seg.b = nv;
            }
        }
        out.push(nv);
    }
    if let Some(x) = net.vertices.get_mut(vi) {
        x.mirror = None;
    }
    reopen_loops(net);
    out
}

/// The Cut tool dragged from `a` to `b`: every segment the line crosses is cut where it crosses.
/// Returns the new ends.
/// shortcut: crossings within 1% of a segment's ends are skipped; cut those at the point instead.
pub fn cut_across(net: &mut VectorNetwork, a: Point, b: Point) -> Vec<usize> {
    use figcraft_geom::kurbo::{Line, PathSeg};
    if !(a.x.is_finite() && a.y.is_finite() && b.x.is_finite() && b.y.is_finite()) || (b - a).hypot() < 1e-9 {
        return vec![];
    }
    let line = Line::new(a, b);
    let crossings: Vec<(usize, Vec<f64>)> = (0..net.segments.len())
        .filter_map(|si| {
            let mut ts: Vec<f64> = PathSeg::Cubic(net.cubic(si)?)
                .intersect_line(line)
                .iter()
                .filter(|h| (0.0..=1.0).contains(&h.line_t) && (0.01..=0.99).contains(&h.segment_t))
                .map(|h| h.segment_t)
                .collect();
            ts.sort_by(f64::total_cmp);
            ts.dedup_by(|x, y| (*x - *y).abs() < 1e-6);
            (!ts.is_empty()).then_some((si, ts))
        })
        .collect();
    let mut ends = Vec::new();
    for (si, ts) in crossings {
        // From the last crossing back: the segment keeps the part before each cut.
        let mut end = 1.0;
        for t in ts.into_iter().rev() {
            if let Some((x, y)) = cut_segment(net, si, t / end) {
                ends.extend([x, y]);
            }
            end = t;
        }
    }
    ends
}

/// The connected parts of the network: each part's points, the part holding point 0 first.
pub fn parts(net: &VectorNetwork) -> Vec<Vec<usize>> {
    let n = net.vertices.len();
    let mut root: Vec<usize> = (0..n).collect();
    fn find(root: &mut [usize], mut v: usize) -> usize {
        while let Some(&r) = root.get(v) {
            if r == v {
                break;
            }
            v = r;
        }
        v
    }
    for s in &net.segments {
        let (x, y) = (find(&mut root, s.a), find(&mut root, s.b));
        if let Some(r) = root.get_mut(x) {
            *r = y;
        }
    }
    let mut out: Vec<(usize, Vec<usize>)> = Vec::new();
    for v in 0..n {
        let r = find(&mut root, v);
        match out.iter_mut().find(|(k, _)| *k == r) {
            Some((_, part)) => part.push(v),
            None => out.push((r, vec![v])),
        }
    }
    out.into_iter().map(|(_, p)| p).collect()
}

/// The part of the network made of points `verts`: their segments, and the pieces of fill loops
/// running through them (a loop that was cut through stays filled on each side).
pub fn part(net: &VectorNetwork, verts: &[usize]) -> VectorNetwork {
    let mut vmap = vec![None; net.vertices.len()];
    let mut out = VectorNetwork::default();
    for &v in verts {
        if let (Some(x), Some(slot)) = (net.vertices.get(v), vmap.get_mut(v)) {
            *slot = Some(out.vertices.len());
            out.vertices.push(*x);
        }
    }
    let mut smap = vec![None; net.segments.len()];
    for (i, s) in net.segments.iter().enumerate() {
        if let (Some(Some(a)), Some(Some(b)), Some(slot)) = (vmap.get(s.a), vmap.get(s.b), smap.get_mut(i)) {
            *slot = Some(out.segments.len());
            out.segments.push(Segment { a: *a, b: *b, ..*s });
        }
    }
    for r in &net.regions {
        let loops: Vec<Vec<usize>> =
            r.loops.iter().map(|l| l.iter().filter_map(|i| smap.get(*i).copied().flatten()).collect::<Vec<_>>()).filter(|l| !l.is_empty()).collect();
        if !loops.is_empty() {
            out.regions.push(Region { loops, ..r.clone() });
        }
    }
    reopen_loops(&mut out);
    out
}

/// Shortest chain of segments from `from` to `to` (breadth first), skipping segment `skip`.
fn path_between(net: &VectorNetwork, from: usize, to: usize, skip: usize) -> Option<Vec<usize>> {
    let n = net.vertices.len();
    let mut prev: Vec<Option<(usize, usize)>> = vec![None; n];
    let mut seen = vec![false; n];
    let mut queue = std::collections::VecDeque::from([from]);
    if let Some(s) = seen.get_mut(from) {
        *s = true;
    }
    while let Some(v) = queue.pop_front() {
        if v == to {
            let mut segs = Vec::new();
            let mut cur = to;
            while cur != from {
                let (pv, ps) = prev.get(cur).copied().flatten()?;
                segs.push(ps);
                cur = pv;
            }
            segs.reverse();
            return Some(segs);
        }
        for (s, st) in net.incident(v) {
            if s == skip {
                continue;
            }
            let Some(seg) = net.segments.get(s) else { continue };
            let w = if st { seg.b } else { seg.a };
            if !seen.get(w).copied().unwrap_or(true) {
                if let Some(x) = seen.get_mut(w) {
                    *x = true;
                }
                if let Some(x) = prev.get_mut(w) {
                    *x = Some((v, s));
                }
                queue.push_back(w);
            }
        }
    }
    None
}

/// Connect two points with a new segment (handles relative to each end). Closing an open path
/// (both points were its ends) makes the loop a fill region. Returns the new segment.
pub fn connect(net: &mut VectorNetwork, a: usize, b: usize, ta: (f64, f64), tb: (f64, f64)) -> Option<usize> {
    if a == b || a >= net.vertices.len() || b >= net.vertices.len() {
        return None;
    }
    let ends = net.incident(a).len() == 1 && net.incident(b).len() == 1;
    let finite_t = |t: (f64, f64)| if t.0.is_finite() && t.1.is_finite() { t } else { (0.0, 0.0) };
    net.segments.push(Segment { a, b, ta: finite_t(ta), tb: finite_t(tb), stroke: None });
    let si = net.segments.len() - 1;
    if ends && let Some(mut lp) = path_between(net, b, a, si) {
        let filled = net.regions.iter().any(|r| r.loops.iter().flatten().any(|s| lp.contains(s)));
        if filled {
            // A loop broken open at these ends (a point of it deleted, say) closes through the new
            // segment, so the fill follows it instead of a straight line across the gap (#1951). The
            // segment goes in at the gap, in the loop's own order, so the loop keeps its direction: a
            // hole wound against its outline stays a hole whichever end was clicked first. Only a
            // loop the segment makes one continuous chain is closed; one listed out of walking order
            // is left as it was.
            let segs = &net.segments;
            let shares = |x: usize, y: usize| segs.get(x).zip(segs.get(y)).is_some_and(|(p, q)| p.a == q.a || p.a == q.b || p.b == q.a || p.b == q.b);
            for l in net.regions.iter_mut().flat_map(|r| r.loops.iter_mut()) {
                if l.len() == lp.len() && l.iter().all(|s| lp.contains(s)) {
                    let gap = (1..l.len()).find(|&k| l.get(k - 1).zip(l.get(k)).is_some_and(|(&x, &y)| !shares(x, y))).unwrap_or(l.len());
                    let mut closed = l.clone();
                    closed.insert(gap, si);
                    let n = closed.len();
                    if (0..n).all(|k| closed.get(k).zip(closed.get((k + 1) % n)).is_some_and(|(&x, &y)| shares(x, y))) {
                        *l = closed;
                    }
                }
            }
        } else {
            lp.insert(0, si);
            net.regions.push(Region { loops: vec![lp], winding: WindingRule::NonZero, fills: None, ..Default::default() });
        }
    }
    // A segment between two broken loops' ends can complete a ring, whatever else meets those
    // points (a dangling segment, say); any other segment can't, so a click of the pen elsewhere
    // doesn't look for one. Each end, in one pass over the loops: is it a broken loop's end (one
    // segment of that loop there)?
    let (mut end_a, mut end_b) = (false, false);
    for lp in net.regions.iter().flat_map(|r| r.loops.iter()) {
        let (mut at_a, mut at_b) = (0, 0);
        for g in lp.iter().filter_map(|&x| net.segments.get(x)) {
            at_a += usize::from(g.a == a || g.b == a);
            at_b += usize::from(g.a == b || g.b == b);
        }
        end_a |= at_a == 1;
        end_b |= at_b == 1;
        if end_a && end_b {
            break;
        }
    }
    if end_a && end_b {
        join_bridged_loops(net);
    }
    Some(si)
}

/// Merge vertex `drop` into `keep` (segments re-attach; ones that collapse go).
pub fn merge_vertices(net: &mut VectorNetwork, keep: usize, drop: usize) {
    if keep == drop || keep >= net.vertices.len() || drop >= net.vertices.len() {
        return;
    }
    for s in &mut net.segments {
        if s.a == drop {
            s.a = keep;
        }
        if s.b == drop {
            s.b = keep;
        }
    }
    let collapsed: Vec<usize> = net.segments.iter().enumerate().filter(|(_, s)| s.a == s.b && s.is_straight()).map(|(i, _)| i).collect();
    remove_segments_only(net, &collapsed);
    remove_vertex_index(net, drop);
    reopen_loops(net);
}

/// Join points (⌘J): two points that overlap merge; otherwise open ends are connected in pairs
/// (nearest first). `smooth` continues each end's curve. Returns the number of joins.
pub fn join(net: &mut VectorNetwork, verts: &[usize], smooth: bool) -> usize {
    let mut verts: Vec<usize> = verts.iter().copied().filter(|v| *v < net.vertices.len()).collect();
    verts.sort_unstable();
    verts.dedup();
    if let [a, b] = verts.as_slice() {
        let (pa, pb) = (net.vertices.get(*a).map(|v| v.point()), net.vertices.get(*b).map(|v| v.point()));
        if let (Some(pa), Some(pb)) = (pa, pb)
            && (pa - pb).hypot() < 0.5
        {
            merge_vertices(net, *a, *b);
            return 1;
        }
    }
    let mut ends: Vec<usize> = if verts.len() == 2 { verts.clone() } else { verts.iter().copied().filter(|v| net.incident(*v).len() <= 1).collect() };
    let mut joins = 0;
    while ends.len() >= 2 {
        let a = ends.remove(0);
        let Some(pa) = net.vertices.get(a).map(|v| v.point()) else { continue };
        let Some((k, _)) = ends
            .iter()
            .enumerate()
            .filter_map(|(k, b)| net.vertices.get(*b).map(|v| (k, (v.point() - pa).hypot())))
            .min_by(|x, y| x.1.total_cmp(&y.1))
        else {
            break;
        };
        let b = ends.remove(k);
        let Some(pb) = net.vertices.get(b).map(|v| v.point()) else { continue };
        let (ta, tb) = if smooth {
            let len = (pb - pa).hypot() / 3.0;
            let out = |v: usize, toward: Vec2| -> Vec2 {
                // Continue the existing curve out of the end; fall back to the chord.
                let inc = net.incident(v);
                let dir = match inc.as_slice() {
                    [(s, st)] => {
                        net.handle(*s, *st).map(tvec).filter(|h| h.hypot() > 1e-9).map(|h| -h.normalize()).or_else(|| away(net, *s, *st).map(|a| -a))
                    }
                    _ => None,
                };
                dir.unwrap_or(toward) * len
            };
            let chord = if (pb - pa).hypot() > 1e-9 { (pb - pa).normalize() } else { Vec2::ZERO };
            let (oa, ob) = (out(a, chord), out(b, -chord));
            ((oa.x, oa.y), (ob.x, ob.y))
        } else {
            ((0.0, 0.0), (0.0, 0.0))
        };
        if connect(net, a, b, ta, tb).is_some() {
            joins += 1;
        }
    }
    joins
}

/// Vertices inside a closed polygon (even-odd), all in the same coordinates.
pub fn in_polygon(points: &[Point], poly: &[Point]) -> Vec<usize> {
    if poly.len() < 3 {
        return vec![];
    }
    points
        .iter()
        .enumerate()
        .filter(|(_, p)| {
            let mut inside = false;
            let n = poly.len();
            for k in 0..n {
                let (Some(a), Some(b)) = (poly.get(k), poly.get((k + 1) % n)) else { continue };
                if (a.y > p.y) != (b.y > p.y) {
                    let x = a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y);
                    if p.x < x {
                        inside = !inside;
                    }
                }
            }
            inside
        })
        .map(|(i, _)| i)
        .collect()
}

#[cfg(test)]
thread_local! {
    /// The Eraser's work on this thread: segments checked against a brush, and those of them
    /// sampled (tests measure it instead of timing it).
    pub(super) static ERASE_WORK: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// The parameter ranges of segment `seg` inside a circle (sampled, edges refined).
fn inside_ranges(net: &VectorNetwork, seg: usize, c: Point, r: f64) -> Vec<(f64, f64)> {
    let Some(cb) = net.cubic(seg) else { return vec![] };
    #[cfg(test)]
    ERASE_WORK.with(|w| w.set((w.get().0 + 1, w.get().1)));
    // The curve stays within its control points' box: a box out of reach has nothing inside, and
    // skipping it before sampling keeps a long stroke over a large path from stalling (#3107).
    let bb = Rect::from_points(cb.p0, cb.p3).union_pt(cb.p1).union_pt(cb.p2);
    let gap = Vec2::new((bb.x0 - c.x).max(c.x - bb.x1).max(0.0), (bb.y0 - c.y).max(c.y - bb.y1).max(0.0));
    if gap.hypot() >= r {
        return vec![];
    }
    #[cfg(test)]
    ERASE_WORK.with(|w| w.set((w.get().0, w.get().1 + 1)));
    // Strictly inside, so points exactly on the circle (earlier cuts) count as outside.
    let inside = |t: f64| (cb.eval(t) - c).hypot() < r * (1.0 - 1e-9) - 1e-9;
    // Bisect the boundary between an inside and an outside parameter; return the outside end.
    let edge = |mut a: f64, mut b: f64| {
        let ia = inside(a);
        for _ in 0..30 {
            let m = (a + b) / 2.0;
            if inside(m) == ia {
                a = m;
            } else {
                b = m;
            }
        }
        if ia { b } else { a }
    };
    let n = 64;
    // Upper bound on the curve's speed: no point of a sample interval is farther than the whole
    // interval length from either end, so only intervals that come that close need a closer look.
    let speed = 3.0 * [(cb.p1 - cb.p0).hypot(), (cb.p2 - cb.p1).hypot(), (cb.p3 - cb.p2).hypot()].into_iter().fold(0.0, f64::max);
    let reach = speed / f64::from(n);
    // A crossing narrower than an interval whose ends are both outside: the closest point.
    let dip = |a: f64, b: f64| -> Option<f64> {
        if (cb.eval(a) - c).hypot().min((cb.eval(b) - c).hypot()) > r + reach {
            return None;
        }
        let near = cb.subsegment(a..b).nearest(c, 1e-12);
        let m = a + (b - a) * near.t;
        (m > a && m < b && inside(m)).then_some(m)
    };
    let mut out = Vec::new();
    let mut start: Option<f64> = if inside(0.0) { Some(0.0) } else { None };
    let mut prev = 0.0;
    for i in 1..=n {
        let t = f64::from(i) / f64::from(n);
        match (start, inside(t)) {
            (None, true) => start = Some(edge(prev, t)),
            (None, false) => {
                if let Some(m) = dip(prev, t) {
                    out.push((edge(prev, m), edge(m, t)));
                }
            }
            (Some(s0), false) => {
                out.push((s0, edge(prev, t)));
                start = None;
            }
            _ => {}
        }
        prev = t;
    }
    if let Some(s0) = start {
        out.push((s0, 1.0));
    }
    out
}

/// The Eraser: remove every part of the network inside the circle at `c` with radius `r`,
/// splitting segments where the circle crosses them. Returns whether anything changed.
pub fn erase(net: &mut VectorNetwork, c: Point, r: f64) -> bool {
    if !(c.x.is_finite() && c.y.is_finite() && r.is_finite() && r > 0.0) {
        return false;
    }
    let mut changed = false;
    // One cut at a time: indices shift as pieces are added and removed, so re-scan after each.
    // (`split_segment` clamps to 1%..99%, so ranges within 1% of an end count as reaching it.)
    const EPS: f64 = 0.01;
    for _ in 0..10_000 {
        let hit = (0..net.segments.len()).find_map(|si| inside_ranges(net, si, c, r).first().copied().map(|rg| (si, rg)));
        let Some((si, (t0, t1))) = hit else { break };
        changed = true;
        if t0 <= EPS && t1 >= 1.0 - EPS {
            remove_segments(net, &[si]);
        } else if t0 <= EPS {
            // The start is inside: cut where the circle ends and drop the first piece.
            if split_segment(net, si, t1).is_none() {
                break;
            }
            remove_segments(net, &[si]);
        } else if t1 >= 1.0 - EPS {
            // The end is inside: cut where the circle starts and drop the second piece.
            if split_segment(net, si, t0).is_none() {
                break;
            }
            let last = net.segments.len() - 1;
            remove_segments(net, &[last]);
        } else if split_segment(net, si, t0).is_none() {
            // The middle is inside: cut where it starts; the second piece then starts inside.
            break;
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square() -> VectorNetwork {
        VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(100.0, 100.0), Point::new(0.0, 100.0)], true)
    }

    fn open_line() -> VectorNetwork {
        VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(50.0, 0.0), Point::new(100.0, 0.0)], false)
    }

    #[test]
    fn split_part_keeps_region_paint_metadata() {
        let mut n = square();
        n.regions[0].fills = Some(vec![figcraft_color::Paint::solid(figcraft_color::Color::BLACK)]);
        let part = part(&n, &[0, 1, 2, 3]);
        assert_eq!(part.regions[0].fills, n.regions[0].fills);
    }

    #[test]
    fn handles_follow_mirroring() {
        let mut n = open_line();
        set_mirroring(&mut n, &[1], HandleMirroring::AngleAndLength);
        // Seg 0 ends at v1 (tb), seg 1 starts there (ta).
        set_handle(&mut n, 1, true, (20.0, 10.0), false);
        assert_eq!(n.segments[0].tb, (-20.0, -10.0));
        set_mirroring(&mut n, &[1], HandleMirroring::Angle);
        set_handle(&mut n, 1, true, (0.0, 30.0), false);
        let other = n.segments[0].tb;
        assert!(other.0.abs() < 1e-9 && (other.1 + 22.360679).abs() < 1e-4, "angle mirrors, length kept: {other:?}");
        assert_eq!(n.mirroring(1), HandleMirroring::Angle);
        set_handle(&mut n, 1, true, (10.0, 0.0), true);
        assert_eq!(n.mirroring(1), HandleMirroring::None);
        assert!(n.segments[0].tb.1 < -20.0, "independent drag leaves the other handle");
        set_mirroring(&mut n, &[1], HandleMirroring::AngleAndLength);
        let (a, b) = (tvec(n.segments[1].ta), tvec(n.segments[0].tb));
        assert!((a + b).hypot() < 1e-9, "made symmetric: {a:?} {b:?}");
    }

    /// An open path A, B, C (the measured triangle of #2110) with B sharp.
    fn triangle_path() -> VectorNetwork {
        VectorNetwork::from_points(&[Point::new(-250.0, -174.0), Point::new(117.0, -174.0), Point::new(-67.0, 194.0)], false)
    }

    fn handles_at_b(n: &VectorNetwork) -> (Vec2, Vec2) {
        (tvec(n.segments[0].tb), tvec(n.segments[1].ta))
    }

    #[test]
    fn mirror_modes_smooth_a_sharp_point_as_measured() {
        // Mirror angle and length: both handles 0.3905 x the shorter segment (367), opposite.
        let mut n = triangle_path();
        set_mirroring(&mut n, &[1], HandleMirroring::AngleAndLength);
        let (i, o) = handles_at_b(&n);
        assert!((o - Vec2::new(86.24, 114.47)).hypot() < 0.1, "{o:?}");
        assert!((i + o).hypot() < 1e-9, "{i:?} {o:?}");
        assert!((o.hypot() - 143.3).abs() < 0.1, "{}", o.hypot());
        // Mirror angle: each handle 0.3905 x its own segment; still collinear.
        let mut n = triangle_path();
        set_mirroring(&mut n, &[1], HandleMirroring::Angle);
        let (i, o) = handles_at_b(&n);
        assert!((i - Vec2::new(-86.24, -114.47)).hypot() < 0.1, "{i:?}");
        assert!((o - Vec2::new(96.69, 128.33)).hypot() < 0.1, "{o:?}");
        assert!((i.x * o.y - i.y * o.x).abs() < 1e-6, "collinear");
        assert!((i.hypot() - 143.3).abs() < 0.1 && (o.hypot() - 160.7).abs() < 0.1);
        assert_eq!(n.mirroring(1), HandleMirroring::Angle);
    }

    #[test]
    fn mirror_modes_smooth_other_angles_and_several_points() {
        // A right angle at B with legs 100 and 50: d = (1,0)/100 + (0,1)/50, so the line leans to +y.
        let mut n = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(100.0, 50.0)], false);
        set_mirroring(&mut n, &[1], HandleMirroring::Angle);
        let (i, o) = handles_at_b(&n);
        let want = Vec2::new(0.01, 0.02).normalize();
        assert!((o.normalize() - want).hypot() < 1e-9, "{o:?}");
        assert!((o.hypot() - 19.525).abs() < 1e-9 && (i.hypot() - 39.05).abs() < 1e-9, "{i:?} {o:?}");
        // Two sharp points of a closed square, both selected: both become smooth.
        let mut sq = square();
        set_mirroring(&mut sq, &[0, 2], HandleMirroring::AngleAndLength);
        for v in [0, 2] {
            assert!(sq.incident(v).iter().all(|(s, st)| sq.handle(*s, *st).is_some_and(|h| tvec(h).hypot() > 1.0)), "vertex {v}");
            assert_eq!(sq.mirroring(v), HandleMirroring::AngleAndLength);
        }
        assert!(sq.segments.iter().all(|s| tvec(s.ta).x.is_finite() && tvec(s.tb).y.is_finite()));
    }

    #[test]
    fn mirror_modes_leave_unmeasured_points_alone() {
        // Open-path ends have only one segment.
        let mut n = open_line();
        set_mirroring(&mut n, &[0, 2], HandleMirroring::Angle);
        assert!(n.segments.iter().all(|s| s.is_straight()));
        // A zero-length neighbour: stays sharp, finite.
        let mut z = VectorNetwork::from_points(&[Point::new(5.0, 5.0), Point::new(5.0, 5.0), Point::new(60.0, 0.0)], false);
        set_mirroring(&mut z, &[1], HandleMirroring::AngleAndLength);
        assert!(z.segments.iter().all(|s| s.is_straight()));
        // One handle already: the old behaviour (the lone handle stays, the other mirrors it).
        let mut h = open_line();
        h.segments[1].ta = (10.0, 5.0);
        set_mirroring(&mut h, &[1], HandleMirroring::Angle);
        assert_eq!(h.segments[1].ta, (10.0, 5.0));
        assert_eq!(h.segments[0].tb, (-10.0, -5.0));
    }

    fn loop_is_continuous(n: &VectorNetwork, lp: &[usize]) -> bool {
        let ends: Vec<(usize, usize)> = n
            .loop_walk(lp)
            .iter()
            .map(|&(i, rev)| {
                let s = n.segments[i];
                if rev { (s.b, s.a) } else { (s.a, s.b) }
            })
            .collect();
        (0..ends.len()).all(|k| ends[k].1 == ends[(k + 1) % ends.len()].0)
    }

    #[test]
    fn splitting_and_healing_keep_the_edge_stroke() {
        let stroke = Some(figcraft_doc::SegmentStroke { weight: Some(5.0), color: None });
        for handle in [(0.0, 0.0), (12.0, 9.0)] {
            let mut net = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(50.0, 0.0), Point::new(70.0, 0.0)], false);
            net.segments[0].stroke = stroke;
            net.segments[0].ta = handle;
            let mid = split_segment(&mut net, 0, 0.5).unwrap();
            assert_eq!(net.segments.iter().filter(|s| s.stroke == stroke).count(), 2);
            assert!(net.segments[1].stroke.is_none());
            delete_vertices(&mut net, &[mid], true);
            assert_eq!(net.segments.iter().filter(|s| s.stroke == stroke).count(), 1);
        }
    }

    #[test]
    fn split_keeps_region_loop_in_ring_order() {
        // Triangle closed 0→2: its loop [2, 1, 0] walks segment 1 backwards.
        let mut n = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(100.0, 100.0)], false);
        n.segments.push(Segment::line(0, 2));
        n.regions.push(Region { loops: vec![vec![2, 1, 0]], winding: WindingRule::NonZero, fills: None, ..Default::default() });
        let p = Point::new(25.0, 10.0);
        assert!(n.fill_contains(p));
        for (seg, lp) in [(1, vec![2, 1, 0]), (2, vec![2, 1, 0]), (1, vec![0, 1, 2])] {
            let mut m = n.clone();
            m.regions[0].loops = vec![lp];
            let mid = split_segment(&mut m, seg, 0.5).unwrap();
            assert!(loop_is_continuous(&m, &m.regions[0].loops[0]), "loop {:?}", m.regions[0].loops);
            assert!(m.fill_contains(p), "split of {seg} removed {p:?} from the fill");
            if seg == 1 {
                assert_eq!(m.vertices[mid].point(), Point::new(100.0, 50.0));
            }
        }
    }

    #[test]
    fn inferred_mirroring() {
        let mut n = open_line();
        assert_eq!(n.mirroring(1), HandleMirroring::None);
        n.segments[0].tb = (-10.0, 0.0);
        n.segments[1].ta = (10.0, 0.0);
        assert_eq!(n.mirroring(1), HandleMirroring::AngleAndLength);
        n.segments[1].ta = (20.0, 0.0);
        assert_eq!(n.mirroring(1), HandleMirroring::Angle);
        n.segments[1].ta = (20.0, 5.0);
        assert_eq!(n.mirroring(1), HandleMirroring::None);
    }

    #[test]
    fn smooth_and_sharp() {
        let mut n = square();
        make_smooth(&mut n, 0, Vec2::new(30.0, 0.0));
        // Seg 0 goes 0→1 (towards +x): gets +d; seg 3 (3→0) gets -d at its b end.
        assert_eq!(n.segments[0].ta, (30.0, 0.0));
        assert_eq!(n.segments[3].tb, (-30.0, 0.0));
        assert_eq!(n.mirroring(0), HandleMirroring::Angle);
        make_sharp(&mut n, 0);
        assert!(n.segments[0].is_straight() && n.segments[3].is_straight());
        auto_smooth(&mut n, 1);
        assert_eq!(n.mirroring(1), HandleMirroring::Angle);
        assert!(!n.segments[0].is_straight());
    }

    #[test]
    fn cut_opens_a_closed_shape_but_keeps_its_fill() {
        let mut n = square();
        let (a, b) = cut_segment(&mut n, 0, 0.5).unwrap();
        assert_ne!(a, b);
        assert_eq!(n.vertices[a].point(), n.vertices[b].point());
        assert_eq!(n.incident(a).len(), 1);
        assert_eq!(n.incident(b).len(), 1);
        assert!(n.fill_contains(Point::new(50.0, 50.0)), "fill kept");
        // Cutting at a corner detaches it.
        let mut m = square();
        let vs = cut_vertex(&mut m, 2);
        assert_eq!(vs.len(), 2);
        assert!(vs.iter().all(|v| m.incident(*v).len() == 1));
        assert!(m.fill_contains(Point::new(50.0, 50.0)));
    }

    #[test]
    fn connecting_ends_closes_and_fills() {
        let mut n = open_line();
        n.vertices[2].y = 100.0;
        assert!(n.regions.is_empty());
        let s = connect(&mut n, 2, 0, (0.0, 0.0), (0.0, 0.0)).unwrap();
        assert_eq!(n.regions.len(), 1);
        assert!(n.regions[0].loops[0].contains(&s));
        assert!(n.fill_contains(Point::new(50.0, 20.0)));
        // Branching from the middle point doesn't make a region.
        n.vertices.push(Vertex::new(50.0, -50.0));
        connect(&mut n, 1, 3, (0.0, 0.0), (0.0, 0.0)).unwrap();
        assert_eq!(n.regions.len(), 1);
        assert!(connect(&mut n, 1, 1, (0.0, 0.0), (0.0, 0.0)).is_none());
        assert!(connect(&mut n, 1, 99, (0.0, 0.0), (0.0, 0.0)).is_none());
    }

    #[test]
    fn connecting_the_ends_of_a_hole_keeps_its_winding() {
        // A ring: the hole's loop walks the other way round from the outline's, so the non-zero
        // rule leaves it empty.
        let mut n = square();
        for (x, y) in [(25.0, 25.0), (75.0, 25.0), (75.0, 75.0), (25.0, 75.0)] {
            n.vertices.push(Vertex::new(x, y));
        }
        for (a, b) in [(4, 5), (5, 6), (6, 7), (7, 4)] {
            n.segments.push(Segment::line(a, b));
        }
        n.regions[0].loops.push(vec![7, 6, 5, 4]);
        let (hole, ring, cut) = (Point::new(40.0, 60.0), Point::new(10.0, 50.0), Point::new(70.0, 30.0));
        assert!(!n.fill_contains(hole) && n.fill_contains(ring) && !n.fill_contains(cut), "a ring to start with");
        // Delete a corner of the hole (the path opens; its fill closes across the gap, so the cut-off
        // corner is filled), then connect the two open ends again, either end first: the hole is a
        // triangle, still empty.
        let at = |m: &VectorNetwork, (x, y): (f64, f64)| m.vertices.iter().position(|v| v.x == x && v.y == y).unwrap();
        for (first, second) in [((25.0, 25.0), (75.0, 75.0)), ((75.0, 75.0), (25.0, 25.0))] {
            let mut m = n.clone();
            delete_vertices(&mut m, &[5], false);
            assert!(!m.fill_contains(hole) && m.fill_contains(cut), "opened: {:?}", m.regions);
            let (a, b) = (at(&m, first), at(&m, second));
            connect(&mut m, a, b, (0.0, 0.0), (0.0, 0.0)).unwrap();
            let loops = &m.regions[0].loops;
            assert_eq!((m.regions.len(), loops.len(), loops[1].len()), (1, 2, 3), "{first:?} first: {:?}", m.regions);
            assert!(!m.fill_contains(hole), "{first:?} first: the hole is filled, {loops:?}");
            assert!(m.fill_contains(ring) && m.fill_contains(cut), "{first:?} first: the ring is filled");
        }
    }

    #[test]
    fn connecting_leaves_a_loop_out_of_walking_order_alone() {
        // The open chain A-B-C-D-E with its loop listed out of walking order: no place for the new
        // segment makes it one continuous chain, so the loop is left as it was, and no region is added.
        let pts = [Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(100.0, 100.0), Point::new(0.0, 100.0), Point::new(-50.0, 50.0)];
        let mut n = VectorNetwork::from_points(&pts, false);
        n.regions.push(Region { loops: vec![vec![0, 2, 1, 3]], winding: WindingRule::NonZero, fills: None, ..Default::default() });
        let s = connect(&mut n, 0, 4, (0.0, 0.0), (0.0, 0.0)).unwrap();
        assert_eq!(n.regions.len(), 1);
        assert_eq!(n.regions[0].loops, vec![vec![0, 2, 1, 3]], "left as it was, without segment {s}");
    }

    #[test]
    fn join_merges_overlapping_points_and_connects_ends() {
        let mut n = open_line();
        n.vertices.push(Vertex::new(100.2, 0.0));
        n.vertices.push(Vertex::new(150.0, 0.0));
        n.segments.push(Segment::line(3, 4));
        assert_eq!(join(&mut n, &[2, 3], false), 1);
        assert_eq!(n.vertices.len(), 4, "merged");
        assert_eq!(n.incident(2).len(), 2);
        // Two separate open ends far apart: connected (smoothly).
        let mut m = open_line();
        m.vertices.push(Vertex::new(200.0, 50.0));
        m.vertices.push(Vertex::new(300.0, 50.0));
        m.segments.push(Segment::line(3, 4));
        assert_eq!(join(&mut m, &[0, 2, 3, 4], true), 2);
        assert!(m.segments.iter().skip(3).any(|s| !s.is_straight()));
    }

    #[test]
    fn deleting_segments_and_points() {
        let mut n = square();
        remove_segments(&mut n, &[0]);
        assert_eq!(n.segments.len(), 3);
        assert_eq!(n.vertices.len(), 4, "points with other segments stay");
        let mut m = open_line();
        remove_segments(&mut m, &[1]);
        assert_eq!(m.vertices.len(), 2, "the orphaned end goes");
        let mut h = square();
        delete_vertices(&mut h, &[1], true);
        assert_eq!((h.vertices.len(), h.segments.len(), h.regions.len()), (3, 3, 1));
        let mut d = square();
        delete_vertices(&mut d, &[1], false);
        assert_eq!((d.vertices.len(), d.segments.len()), (3, 2));
        // Junk indices.
        remove_segments(&mut d, &[99]);
        delete_vertices(&mut d, &[99], true);
        assert!(split_segment(&mut d, 99, 0.5).is_none());
        assert!(cut_segment(&mut d, 99, f64::NAN).is_none());
        assert!(cut_vertex(&mut d, 99).is_empty());
        set_handle(&mut d, 99, true, (1.0, 1.0), false);
        set_handle(&mut d, 0, true, (f64::NAN, 1.0), false);
        make_smooth(&mut d, 99, Vec2::new(1.0, 1.0));
        bend(&mut d, 0, f64::NAN, Point::new(1.0, 1.0));
        move_vertices(&mut d, &[0], Vec2::new(f64::INFINITY, 0.0));
        assert!(d.vertices.iter().all(|v| v.x.is_finite() && v.y.is_finite()));
    }

    /// A curved bridge between two points of a ring, then the point between them deleted (Delete,
    /// no healing): the region's loop closes through the bridge, so the fill follows its curve and
    /// is as long as the stroke (#1951).
    #[test]
    fn deleting_a_point_behind_a_curved_bridge_keeps_the_bridge_in_the_loop() {
        use figcraft_geom::BezPath;
        use figcraft_geom::kurbo::ParamCurveArclen;
        let pts = [(0.0, 0.0), (50.0, 0.0), (100.0, 0.0), (100.0, 50.0), (100.0, 100.0), (0.0, 100.0)].map(|(x, y)| Point::new(x, y));
        let mut n = VectorNetwork::from_points(&pts, true);
        connect(&mut n, 1, 3, (25.0, 25.0), (-25.0, -25.0)).unwrap();
        assert_eq!((n.segments.len(), n.regions[0].loops[0].len()), (7, 6), "the ring kept");
        delete_vertices(&mut n, &[2], false);
        assert_eq!((n.segments.len(), n.regions[0].loops[0].len()), (5, 5), "the loop holds the bridge: {:?}", n.regions);
        let length = |p: &BezPath| p.segments().map(|s| s.arclen(1e-9)).sum::<f64>();
        let (fill, stroke) = (length(&n.fill_path()), length(&n.stroke_path()));
        assert!((fill - stroke).abs() < 1e-6, "fill {fill} and stroke {stroke} follow the same outline");
    }

    #[test]
    fn lasso_polygon() {
        let pts = [Point::new(5.0, 5.0), Point::new(50.0, 50.0), Point::new(15.0, 5.0)];
        let poly = [Point::new(0.0, 0.0), Point::new(20.0, 0.0), Point::new(20.0, 20.0), Point::new(0.0, 20.0)];
        assert_eq!(in_polygon(&pts, &poly), vec![0, 2]);
        assert!(in_polygon(&pts, &poly[..2]).is_empty());
    }

    #[test]
    fn eraser_cuts_through_and_removes() {
        // A straight line from 0 to 100: erasing around 50 leaves two pieces with a gap.
        let mut n = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(100.0, 0.0)], false);
        assert!(erase(&mut n, Point::new(50.0, 0.0), 10.0));
        assert_eq!(n.segments.len(), 2);
        let ends: Vec<f64> = n.vertices.iter().map(|v| v.x).collect();
        assert!(ends.iter().any(|x| (x - 40.0).abs() < 0.01) && ends.iter().any(|x| (x - 60.0).abs() < 0.01), "{ends:?}");
        // Erasing an end shortens it; erasing everything removes it all.
        assert!(erase(&mut n, Point::new(0.0, 0.0), 5.0));
        assert!(n.vertices.iter().all(|v| v.x >= 4.99), "start shortened");
        assert!(erase(&mut n, Point::new(50.0, 0.0), 200.0));
        assert!(n.segments.is_empty() && n.vertices.is_empty());
        // Missing everything changes nothing.
        let mut m = square();
        let before = m.clone();
        assert!(!erase(&mut m, Point::new(500.0, 500.0), 5.0));
        assert_eq!(m, before);
        // Through a closed square's corner: the loop opens, the fill stays implied.
        assert!(erase(&mut m, Point::new(100.0, 0.0), 10.0));
        assert!(m.segments.len() >= 4);
        assert!(m.fill_contains(Point::new(50.0, 50.0)));
        // Junk.
        assert!(!erase(&mut m, Point::new(f64::NAN, 0.0), 5.0));
        assert!(!erase(&mut m, Point::new(0.0, 0.0), -1.0));
    }

    #[test]
    fn eraser_catches_narrow_crossing_between_samples() {
        // A radius-1 brush on a long line: the crossing fits between the sampled parameters.
        let mut n = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(6400.0, 0.0)], false);
        assert!(erase(&mut n, Point::new(5050.0, 0.0), 1.0));
        assert_eq!(n.segments.len(), 2);
        let ends: Vec<f64> = n.vertices.iter().map(|v| v.x).collect();
        assert!(ends.iter().any(|x| (x - 5049.0).abs() < 0.01) && ends.iter().any(|x| (x - 5051.0).abs() < 0.01), "{ends:?}");
        assert!(ends.iter().any(|x| x.abs() < 1e-9) && ends.iter().any(|x| (x - 6400.0).abs() < 1e-9), "{ends:?}");
        // A curved segment that only grazes the brush between samples.
        let mut c = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(6400.0, 0.0)], false);
        c.segments[0].ta = (0.0, 3000.0);
        c.segments[0].tb = (0.0, 3000.0);
        let cb = c.cubic(0).unwrap();
        let t = 0.7039;
        let p = cb.eval(t);
        let d = figcraft_geom::kurbo::ParamCurveDeriv::deriv(&cb).eval(t).to_vec2().normalize();
        let normal = Vec2::new(-d.y, d.x);
        assert!(erase(&mut c, p + normal * 0.5, 1.0));
        assert_eq!(c.segments.len(), 2);
    }

    #[test]
    fn eraser_catches_crossing_at_full_speed_between_samples() {
        // The line moves fastest at t = 0.5; centre a tiny brush halfway between two samples there.
        let mut n = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(6400.0, 0.0)], false);
        let centre = n.cubic(0).unwrap().eval(32.5 / 64.0);
        assert!(erase(&mut n, centre, 0.5));
        assert_eq!(n.segments.len(), 2);
        let ends: Vec<f64> = n.vertices.iter().map(|v| v.x).collect();
        assert!(ends.iter().any(|x| (x - (centre.x - 0.5)).abs() < 0.01), "{ends:?}");
        assert!(ends.iter().any(|x| (x - (centre.x + 0.5)).abs() < 0.01), "{ends:?}");
    }

    /// An open chain of four segments over five points whose two ends a fifth segment (in no
    /// loop) joins, as a bridge drawn before the point between them was deleted.
    fn bridged_open_chain() -> VectorNetwork {
        let corners = [
            Point::new(0.0, 0.0),
            Point::new(525.0, 525.0),
            Point::new(0.0, 525.0),
            Point::new(333.0, 0.0),
            Point::new(525.0, 183.0),
            Point::new(900.0, 900.0),
        ];
        let mut n = VectorNetwork::from_points(&corners, false);
        n.segments = [(0, 3), (1, 2), (2, 0), (4, 1), (3, 4)].iter().map(|&(a, b)| Segment::line(a, b)).collect();
        n.regions.clear();
        for v in &mut n.vertices {
            v.radius = 125.0;
        }
        n
    }

    #[test]
    fn regions_over_one_open_chain_all_close_through_the_joining_segment() {
        use figcraft_geom::BezPath;
        use figcraft_geom::kurbo::ParamCurveArclen;
        let mut n = bridged_open_chain();
        for _ in 0..2 {
            n.regions.push(Region { loops: vec![vec![3, 1, 2, 0]], winding: WindingRule::NonZero, fills: None, ..Default::default() });
        }
        delete_vertices(&mut n, &[5], false);
        for (i, r) in n.regions.iter().enumerate() {
            assert_eq!(r.loops[0], vec![3, 1, 2, 0, 4], "region {i} closes through the segment: {:?}", n.regions);
        }
        let length = |path: &BezPath| path.segments().map(|s| s.arclen(1e-9)).sum::<f64>();
        let stroke = length(&n.stroke_path());
        let rounded = n.rounded().unwrap();
        for i in 0..2 {
            let fill = length(&rounded.region_path(i).unwrap());
            assert!((fill - stroke).abs() < 1e-6, "region {i}: fill {fill} and stroke {stroke} trace the same outline");
        }
    }

    /// Many independent open chains, each with its own closing segment, all close through it.
    #[test]
    fn many_open_chains_each_close_through_their_own_segment() {
        let one = bridged_open_chain();
        let (nv, ns) = (one.vertices.len(), one.segments.len());
        let mut n = VectorNetwork::default();
        for (i, dx) in (0..50usize).zip((0..50u32).map(|k| f64::from(k) * 1000.0)) {
            n.vertices.extend(one.vertices.iter().map(|v| Vertex { x: v.x + dx, ..*v }));
            n.segments.extend(one.segments.iter().map(|s| Segment { a: s.a + i * nv, b: s.b + i * nv, ..*s }));
            let base = i * ns;
            n.regions.push(Region {
                loops: vec![vec![base + 3, base + 1, base + 2, base]],
                winding: WindingRule::NonZero,
                fills: None,
                ..Default::default()
            });
        }
        close_bridged_loops(&mut n);
        for (i, r) in n.regions.iter().enumerate() {
            assert_eq!(r.loops[0].last(), Some(&(i * ns + 4)), "chain {i} closes through its own segment");
        }
    }

    #[test]
    fn a_segment_joining_two_different_chains_closes_both() {
        let mut n = bridged_open_chain();
        n.regions.push(Region { loops: vec![vec![3, 1, 2, 0]], winding: WindingRule::NonZero, fills: None, ..Default::default() });
        n.regions.push(Region { loops: vec![vec![0, 2, 1, 3]], winding: WindingRule::NonZero, fills: None, ..Default::default() });
        delete_vertices(&mut n, &[5], false);
        assert_eq!(n.regions[0].loops[0].len(), 5);
        assert_eq!(n.regions[1].loops[0].len(), 5, "the same segment set is the same chain");
        let mut m = bridged_open_chain();
        m.segments.push(Segment::line(1, 2));
        m.regions.push(Region { loops: vec![vec![3, 1, 2, 0]], winding: WindingRule::NonZero, fills: None, ..Default::default() });
        m.regions.push(Region { loops: vec![vec![3, 5, 2, 0]], winding: WindingRule::NonZero, fills: None, ..Default::default() });
        let drawn = m.rounded().unwrap();
        delete_vertices(&mut m, &[5], false);
        assert_eq!(m.regions[0].loops[0], vec![3, 1, 2, 0, 4], "{:?}", m.regions);
        assert_eq!(m.regions[1].loops[0], vec![3, 5, 2, 0, 4], "different chains share the segment too: {:?}", m.regions);
        let after = m.rounded().unwrap();
        for i in 0..2 {
            assert_eq!(after.region_path(i).unwrap(), drawn.region_path(i).unwrap(), "region {i} is stored as rounding drew it");
        }
    }

    /// Two fills that shared a border, a bridge drawn between the border's ends, then the border's
    /// middle point deleted: both fills close through the bridge (#1951).
    #[test]
    fn two_fills_that_shared_a_deleted_border_both_close_through_the_bridge() {
        use figcraft_geom::Shape;
        let pts = [(0.0, 0.0), (50.0, 0.0), (100.0, 0.0), (100.0, 100.0), (50.0, 100.0), (0.0, 100.0)].map(|(x, y)| Point::new(x, y));
        let mut n = VectorNetwork::from_points(&pts, true);
        n.vertices.push(Vertex::new(50.0, 50.0));
        n.segments.push(Segment::line(1, 6));
        n.segments.push(Segment::line(6, 4));
        n.regions.clear();
        for lp in [vec![0, 6, 7, 4, 5], vec![1, 2, 3, 7, 6]] {
            n.regions.push(Region { loops: vec![lp], winding: WindingRule::NonZero, fills: None, ..Default::default() });
        }
        connect(&mut n, 1, 4, (30.0, 30.0), (30.0, -30.0)).unwrap();
        delete_vertices(&mut n, &[6], false);
        assert_eq!(n.regions[0].loops[0], vec![4, 5, 0, 6]);
        assert_eq!(n.regions[1].loops[0], vec![1, 2, 3, 6], "the second fill closes through the bridge too");
        let area = |i: usize| n.region_path(i).unwrap().area().abs();
        assert!((area(0) + area(1) - 10_000.0).abs() < 1e-6, "the fills meet along the bridge");
    }

    #[test]
    fn removing_nothing_leaves_an_open_loop_alone() {
        let mut n = bridged_open_chain();
        n.regions.push(Region { loops: vec![vec![3, 1, 2, 0]], winding: WindingRule::NonZero, fills: None, ..Default::default() });
        let before = n.clone();
        remove_segments(&mut n, &[]);
        assert_eq!(n, before);
        remove_segments(&mut n, &[99]);
        assert_eq!(n, before);
        delete_vertices(&mut n, &[], false);
        assert_eq!(n, before);
        delete_vertices(&mut n, &[99], true);
        assert_eq!(n, before);
        delete_vertices(&mut n, &[5], false);
        assert_eq!(n.regions[0].loops[0], vec![3, 1, 2, 0, 4]);
    }

    /// The same bridge as the curved-bridge test, reached by removing segments.
    #[test]
    fn removing_segments_behind_a_curved_bridge_keeps_the_bridge_in_the_loop() {
        let pts = [(0.0, 0.0), (50.0, 0.0), (100.0, 0.0), (100.0, 50.0), (100.0, 100.0), (0.0, 100.0)].map(|(x, y)| Point::new(x, y));
        let mut n = VectorNetwork::from_points(&pts, true);
        connect(&mut n, 1, 3, (25.0, 25.0), (-25.0, -25.0)).unwrap();
        remove_segments(&mut n, &[1, 2]);
        assert_eq!((n.segments.len(), n.regions[0].loops[0].len()), (5, 5));
        assert_eq!(n.regions[0].loops[0], vec![1, 2, 3, 0, 4]);
    }

    #[test]
    fn many_open_loops_with_no_closing_segment_round_as_before() {
        let mut n = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0)], false);
        n.segments.clear();
        n.vertices.clear();
        for k in 0..40 {
            let x = f64::from(k) * 100.0;
            let base = n.vertices.len();
            for p in [(x, 0.0), (x + 50.0, 0.0), (x + 50.0, 50.0), (x, 50.0)] {
                n.vertices.push(Vertex { radius: 8.0, ..Vertex::new(p.0, p.1) });
            }
            let first = n.segments.len();
            // Three sides of a square, an open loop with nothing to close it.
            for (a, b) in [(0, 1), (1, 2), (2, 3)] {
                n.segments.push(Segment::line(base + a, base + b));
            }
            n.regions.push(Region {
                loops: vec![vec![first, first + 1, first + 2]],
                winding: WindingRule::NonZero,
                fills: None,
                ..Default::default()
            });
        }
        let r = n.rounded().unwrap();
        assert_eq!(r.regions.len(), 40);
        // Each loop gained only its two inner corners' arcs (two corners, one arc each).
        assert!(r.regions.iter().all(|reg| reg.loops[0].len() == 5), "{:?}", r.regions[0]);
    }
}
