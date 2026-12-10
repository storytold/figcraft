//! A vector network's islands: the pieces that share no point, for splitting one vector layer into
//! a layer per piece.
//!
//! Points joined by a segment belong to the same piece. Pieces whose fills interact stay together,
//! so the layers a split makes draw what the one layer drew, without filling any spot twice:
//! - a loop that crosses or touches a segment of another filled piece, an open one included (two
//!   overlapping even-odd shapes, whose overlap the shared rule leaves empty; a hole with a tail
//!   running out across the shape around it). A piece of open paths alone fills nothing and stays
//!   apart whatever it crosses;
//! - a hole and the shape around it (the counter of an "O", the inside of a ring), while a shape
//!   drawn inside that hole is a piece of its own (a dot in a ring);
//! - pieces that fill the same spot, in one region or in two.
//!
//! Each region is taken as filled on its own by its own rule, as the renderer fills a vector whose
//! regions have paints or a paint frame of their own. Once pieces with crossing loops are joined,
//! the rest nest: each lies wholly inside or outside every loop of the others. They are placed
//! outermost first, each read at one of its own points, so neither the order of the loops nor the
//! size of the shapes changes the result. The reading is exact for loops that don't cross
//! themselves; crossings are found on the curves cut into short straight lines.

use figcraft_geom::kurbo::{CubicBez, ParamCurve};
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
    /// touching loops, then, outermost first, each piece and the group that fills the spot it lies
    /// in. A piece in an empty spot stands alone: drawn apart, every group fills there as before.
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
                loops.push(FillLoop { bbox: path.bounding_box(), path, region, point, piece: point });
                loop_segments.extend(lp.iter().copied());
            }
        }
        if loops.len() < 2 {
            return;
        }
        loop_segments.sort_unstable();
        loop_segments.dedup();
        // Pieces with a filled loop. Only they can change what fills: a piece of open paths alone
        // stays apart whatever it crosses.
        let mut fills = vec![false; nv];
        for l in &loops {
            if let Some(f) = fills.get_mut(sets.find(l.point)) {
                *f = true;
            }
        }
        // Every segment of those pieces, open ones too: a hole whose open tail runs out across the
        // shape around it has points on both sides of that shape's outline.
        let curves: Vec<(usize, CubicBez, bool)> = (0..self.segments.len())
            .filter(valid)
            .filter_map(|i| {
                let a = self.segments.get(i)?.a;
                fills.get(sets.find(a)).copied().unwrap_or(false).then_some(())?;
                Some((a, self.cubic(i)?, loop_segments.binary_search(&i).is_ok()))
            })
            .collect();
        join_crossings(sets, &curves);
        // From here no piece crosses a loop of another, so each lies wholly inside or outside every
        // loop of the others, and the pieces nest. A point on one of its loops tells where.
        for l in &mut loops {
            l.piece = sets.find(l.point);
        }
        let mut reps: Vec<(usize, Point)> = Vec::new();
        let mut seen = vec![false; nv];
        for l in &loops {
            if let Some(s) = seen.get_mut(l.piece).filter(|s| !**s) {
                *s = true;
                reps.push((l.piece, self.vertices.get(l.point).map_or(Point::ZERO, |v| v.point())));
            }
        }
        // Outermost first: a piece is inside more loops of other pieces than any piece around it.
        let around = |piece: usize, q: Point, l: &FillLoop| l.piece != piece && l.bbox.contains(q) && l.path.winding(q) != 0;
        let mut order: Vec<(usize, usize, Point)> = reps.into_iter().map(|(p, q)| (loops.iter().filter(|l| around(p, q, l)).count(), p, q)).collect();
        order.sort_unstable_by_key(|(depth, p, _)| (*depth, *p));
        let mut placed = vec![false; nv];
        for (_, piece, q) in order {
            // The groups placed so far that fill the spot where this piece lies, in any region: one
            // pass over the loops, adding up the winding of each region's groups around the spot.
            let mut windings: Vec<(usize, usize, i32)> = Vec::new();
            for l in loops.iter().filter(|l| placed.get(l.piece).copied().unwrap_or(false) && l.bbox.contains(q)) {
                let w = l.path.winding(q);
                if w == 0 {
                    continue;
                }
                let group = sets.find(l.piece);
                match windings.iter_mut().find(|(r, g, _)| *r == l.region && *g == group) {
                    Some(entry) => entry.2 += w,
                    None => windings.push((l.region, group, w)),
                }
            }
            let filling: Vec<usize> = windings
                .into_iter()
                .filter(|(r, _, w)| {
                    let even_odd = self.regions.get(*r).is_some_and(|r| r.winding == WindingRule::EvenOdd);
                    if even_odd { w % 2 != 0 } else { *w != 0 }
                })
                .map(|(_, g, _)| g)
                .collect();
            // None: the piece is drawn in an empty spot and stands alone. One: it is a hole in that
            // group's fill or lies on it, and only together do they draw the same. (Placed groups
            // never fill a spot twice, so there is no more than one.)
            join_all(sets, std::iter::once(piece).chain(filling));
            if let Some(p) = placed.get_mut(piece) {
                *p = true;
            }
        }
    }
}

/// A loop the fill check reads: its outline and box, its region, a point of its piece, and its
/// piece once crossing pieces are joined.
struct FillLoop {
    path: BezPath,
    bbox: Rect,
    region: usize,
    point: usize,
    piece: usize,
}

/// Straight lines each segment is cut into for the crossing test.
const CROSS_STEPS: usize = 16;

/// Join every piece in `pieces` into one.
fn join_all(sets: &mut Islands, mut pieces: impl Iterator<Item = usize>) {
    let Some(first) = pieces.next() else { return };
    for p in pieces {
        sets.join(p, first);
    }
}

/// Join the pieces of curves that cross or touch where at least one of the two is part of a loop
/// (`curves`: a point of each curve's piece, the curve, and whether it is in a loop), sweeping their
/// boxes left to right. Two open curves crossing fill nothing, so they leave the pieces apart.
fn join_crossings(sets: &mut Islands, curves: &[(usize, CubicBez, bool)]) {
    let lines: Vec<(usize, Vec<Point>, Rect, bool)> = curves
        .iter()
        .map(|(v, c, in_loop)| {
            let points: Vec<Point> = (0..=CROSS_STEPS).map(|k| c.eval(k as f64 / CROSS_STEPS as f64)).collect();
            let bbox = points.iter().fold(Rect::from_points(c.p0, c.p0), |b, p| b.union_pt(*p));
            (*v, points, bbox, *in_loop)
        })
        .collect();
    let mut order: Vec<usize> = (0..lines.len()).collect();
    order.sort_by(|a, b| {
        let x = |i: &usize| lines.get(*i).map_or(0.0, |l| l.2.x0);
        x(a).total_cmp(&x(b))
    });
    for (k, i) in order.iter().enumerate() {
        let Some((vi, pi, bi, li)) = lines.get(*i) else { continue };
        for j in order.iter().skip(k + 1) {
            let Some((vj, pj, bj, lj)) = lines.get(*j) else { continue };
            if bj.x0 > bi.x1 {
                break;
            }
            if (*li || *lj) && bj.y0 <= bi.y1 && bi.y0 <= bj.y1 && sets.find(*vi) != sets.find(*vj) && polylines_touch(pi, pj) {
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
