//! A vector network's islands: the pieces that share no point, for splitting one vector layer into
//! a layer per piece.
//!
//! Points joined by a segment belong to the same piece. Pieces whose fills interact stay together,
//! so the layers a split makes draw what the one layer drew, without filling any spot twice:
//! - a loop that crosses or touches a loop of another piece (two overlapping even-odd shapes,
//!   whose overlap the shared rule leaves empty);
//! - a hole and the shape around it (the counter of an "O", the inside of a ring), while a shape
//!   drawn inside that hole is a piece of its own (a dot in a ring);
//! - pieces that fill the same spot, in one region or in two.
//!
//! Each region is taken as filled on its own by its own rule, as the renderer fills a vector whose
//! regions have paints or a paint frame of their own. The check samples the fill on both sides of
//! every loop segment, so it is exact for loops that don't cross themselves.

use figcraft_geom::kurbo::{CubicBez, ParamCurve, ParamCurveDeriv};
use figcraft_geom::{BezPath, Point, Rect, Shape};

use crate::vector::{Region, Segment, VectorNetwork, WindingRule};

/// Union-find over the network's points.
struct Islands {
    parent: Vec<usize>,
}

impl Islands {
    fn new(n: usize) -> Self {
        Self { parent: (0..n).collect() }
    }

    fn find(&mut self, mut x: usize) -> usize {
        while let Some(&p) = self.parent.get(x) {
            if p == x {
                break;
            }
            let up = self.parent.get(p).copied().unwrap_or(p);
            if let Some(slot) = self.parent.get_mut(x) {
                *slot = up;
            }
            x = p;
        }
        x
    }

    fn join(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if ra != rb
            && let Some(slot) = self.parent.get_mut(ra.max(rb))
        {
            *slot = ra.min(rb);
        }
    }
}

impl VectorNetwork {
    /// The network's pieces that share no point, each as a network of its own in the same
    /// coordinates, in the order their first point comes in this one. Every point, segment and
    /// loop goes to exactly one piece; a region becomes one region per piece holding its loops,
    /// keeping its fill rule, fills and paint frame. Pieces whose fills interact stay one piece
    /// (see the module notes). Segments that name a missing point and loops that name
    /// a missing segment are dropped. A connected network gives one piece; an empty one none.
    pub fn islands(&self) -> Vec<VectorNetwork> {
        let nv = self.vertices.len();
        let ns = self.segments.len();
        let mut sets = Islands::new(nv);
        let valid = |s: &Segment| s.a < nv && s.b < nv;
        for s in self.segments.iter().filter(|s| valid(s)) {
            sets.join(s.a, s.b);
        }
        self.join_fill_interactions(&mut sets);
        // Number the pieces by their first point.
        let mut piece_of_root = vec![usize::MAX; nv];
        let mut piece_of_vertex = vec![0; nv];
        let mut pieces: Vec<VectorNetwork> = Vec::new();
        let mut vertex_map = vec![0; nv];
        for (v, vertex) in self.vertices.iter().enumerate() {
            let root = sets.find(v);
            let Some(slot) = piece_of_root.get_mut(root) else { continue };
            if *slot == usize::MAX {
                *slot = pieces.len();
                pieces.push(VectorNetwork::default());
            }
            let piece = *slot;
            let Some(net) = pieces.get_mut(piece) else { continue };
            if let Some(m) = vertex_map.get_mut(v) {
                *m = net.vertices.len();
            }
            if let Some(p) = piece_of_vertex.get_mut(v) {
                *p = piece;
            }
            net.vertices.push(*vertex);
        }
        let mut segment_map = vec![(usize::MAX, 0); ns];
        for (i, s) in self.segments.iter().enumerate() {
            if !valid(s) {
                continue;
            }
            let (Some(&piece), Some(&a), Some(&b)) = (piece_of_vertex.get(s.a), vertex_map.get(s.a), vertex_map.get(s.b)) else { continue };
            let Some(net) = pieces.get_mut(piece) else { continue };
            if let Some(m) = segment_map.get_mut(i) {
                *m = (piece, net.segments.len());
            }
            net.segments.push(Segment { a, b, ..*s });
        }
        for region in &self.regions {
            let mut split: Vec<Option<Region>> = vec![None; pieces.len()];
            for lp in &region.loops {
                let mapped: Option<Vec<(usize, usize)>> =
                    lp.iter().map(|i| segment_map.get(*i).copied().filter(|(piece, _)| *piece != usize::MAX)).collect();
                let Some(mapped) = mapped else { continue };
                let Some(&(piece, _)) = mapped.first() else { continue };
                // Every segment of a loop is joined to the next, so they all share one piece.
                if mapped.iter().any(|(p, _)| *p != piece) {
                    continue;
                }
                let Some(slot) = split.get_mut(piece) else { continue };
                slot.get_or_insert_with(|| Region { loops: Vec::new(), ..region.clone() }).loops.push(mapped.into_iter().map(|(_, s)| s).collect());
            }
            for (piece, r) in split.into_iter().enumerate() {
                if let (Some(r), Some(net)) = (r, pieces.get_mut(piece)) {
                    net.regions.push(r);
                }
            }
        }
        pieces
    }

    /// Join the pieces whose fills interact (see the module notes): pieces with crossing or
    /// touching loops, then, until the fill agrees everywhere it is sampled, the pieces around a
    /// spot that drawn apart would fill it differently than together, or fill it twice.
    fn join_fill_interactions(&self, sets: &mut Islands) {
        let nv = self.vertices.len();
        let valid = |i: &usize| self.segments.get(*i).is_some_and(|s| s.a < nv && s.b < nv);
        let mut loops = Vec::new();
        let mut loop_segments = Vec::new();
        for (region, r) in self.regions.iter().enumerate() {
            for lp in &r.loops {
                let Some(point) = lp.first().and_then(|i| self.segments.get(*i)).map(|s| s.a) else { continue };
                if !lp.iter().all(valid) {
                    continue;
                }
                let path = self.loop_path(lp);
                loops.push(FillLoop { bbox: path.bounding_box(), path, even_odd: r.winding == WindingRule::EvenOdd, region, point });
                loop_segments.extend(lp.iter().copied());
            }
        }
        if loops.len() < 2 {
            return;
        }
        loop_segments.sort_unstable();
        loop_segments.dedup();
        let curves: Vec<(usize, CubicBez)> = loop_segments.iter().filter_map(|i| Some((self.segments.get(*i)?.a, self.cubic(*i)?))).collect();
        join_crossings(sets, &curves);
        let scale = loops.iter().map(|l| l.bbox).reduce(|a, b| a.union(b)).map_or(1.0, |b| b.width().max(b.height()).max(1.0));
        let samples = fill_samples(&curves, scale * 1e-4);
        loop {
            let mut joined = false;
            for x in &samples {
                let mut fillers: Vec<usize> = Vec::new();
                for region in 0..self.regions.len() {
                    let (mut total, mut even_odd) = (0, false);
                    let mut by_piece: Vec<(usize, i32)> = Vec::new();
                    for l in loops.iter().filter(|l| l.region == region && l.bbox.contains(*x)) {
                        even_odd = l.even_odd;
                        let w = l.path.winding(*x);
                        if w == 0 {
                            continue;
                        }
                        total += w;
                        let piece = sets.find(l.point);
                        match by_piece.iter_mut().find(|(p, _)| *p == piece) {
                            Some(entry) => entry.1 += w,
                            None => by_piece.push((piece, w)),
                        }
                    }
                    let fills = |w: i32| if even_odd { w % 2 != 0 } else { w != 0 };
                    let filling: Vec<usize> = by_piece.iter().filter(|(_, w)| fills(*w)).map(|(p, _)| *p).collect();
                    if filling.len() == usize::from(fills(total)) {
                        fillers.extend(filling);
                    } else {
                        // Only the pieces winding around the spot decide it: together they fill it
                        // as the whole network does.
                        joined |= join_all(sets, by_piece.iter().map(|(p, _)| *p));
                    }
                }
                fillers.sort_unstable();
                fillers.dedup();
                joined |= join_all(sets, fillers.into_iter());
            }
            if !joined {
                return;
            }
        }
    }
}

/// A loop the fill check reads: its outline and box, its region and that region's rule, and a
/// point of its piece.
struct FillLoop {
    path: BezPath,
    bbox: Rect,
    even_odd: bool,
    region: usize,
    point: usize,
}

/// Straight lines each segment is cut into for the crossing test.
const CROSS_STEPS: usize = 16;

/// Where along each loop segment the fill is sampled, on both sides.
const SAMPLE_AT: [f64; 4] = [0.125, 0.375, 0.625, 0.875];

/// Join every piece in `pieces` into one; whether that joined any two.
fn join_all(sets: &mut Islands, mut pieces: impl Iterator<Item = usize>) -> bool {
    let Some(first) = pieces.next() else { return false };
    let mut joined = false;
    for p in pieces {
        if sets.find(p) != sets.find(first) {
            sets.join(p, first);
            joined = true;
        }
    }
    joined
}

/// Points just off each curve, `eps` to either side, along it.
fn fill_samples(curves: &[(usize, CubicBez)], eps: f64) -> Vec<Point> {
    let mut out = Vec::new();
    for (_, c) in curves {
        for t in SAMPLE_AT {
            let d = c.deriv().eval(t).to_vec2();
            let len = d.hypot();
            if len > 1e-12 {
                let n = figcraft_geom::Vec2::new(-d.y, d.x) * (eps / len);
                let p = c.eval(t);
                out.extend([p + n, p - n]);
            }
        }
    }
    out
}

/// Join the pieces of curves that cross or touch (`curves`: a point of each curve's piece and the
/// curve), sweeping their boxes left to right.
fn join_crossings(sets: &mut Islands, curves: &[(usize, CubicBez)]) {
    let lines: Vec<(usize, Vec<Point>, Rect)> = curves
        .iter()
        .map(|(v, c)| {
            let points: Vec<Point> = (0..=CROSS_STEPS).map(|k| c.eval(k as f64 / CROSS_STEPS as f64)).collect();
            let bbox = points.iter().fold(Rect::from_points(c.p0, c.p0), |b, p| b.union_pt(*p));
            (*v, points, bbox)
        })
        .collect();
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by(|a, b| {
        let x = |i: &usize| lines.get(*i).map_or(0.0, |l| l.2.x0);
        x(a).total_cmp(&x(b))
    });
    for (k, i) in order.iter().enumerate() {
        let Some((vi, pi, bi)) = lines.get(*i) else { continue };
        for j in order.iter().skip(k + 1) {
            let Some((vj, pj, bj)) = lines.get(*j) else { continue };
            if bj.x0 > bi.x1 {
                break;
            }
            if bj.y0 <= bi.y1 && bi.y0 <= bj.y1 && sets.find(*vi) != sets.find(*vj) && polylines_touch(pi, pj) {
                sets.join(*vi, *vj);
            }
        }
    }
}

/// Whether two polylines cross or touch.
fn polylines_touch(a: &[Point], b: &[Point]) -> bool {
    a.windows(2).any(|p| b.windows(2).any(|q| matches!((p, q), ([p1, p2], [q1, q2]) if lines_touch(*p1, *p2, *q1, *q2))))
}

/// Whether straight lines `p1`–`p2` and `q1`–`q2` cross or touch.
fn lines_touch(p1: Point, p2: Point, q1: Point, q2: Point) -> bool {
    let boxes =
        p1.x.min(p2.x) <= q1.x.max(q2.x) && q1.x.min(q2.x) <= p1.x.max(p2.x) && p1.y.min(p2.y) <= q1.y.max(q2.y) && q1.y.min(q2.y) <= p1.y.max(p2.y);
    let side = |a: Point, b: Point, c: Point| (b - a).cross(c - a);
    boxes && side(p1, p2, q1) * side(p1, p2, q2) <= 0.0 && side(q1, q2, p1) * side(q1, q2, p2) <= 0.0
}
