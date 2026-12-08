//! A vector network's islands: the pieces that share no point, for splitting one vector layer into
//! a layer per piece.
//!
//! Points joined by a segment belong to the same piece. A filled area keeps its holes: a loop that
//! lies inside another loop of the same region (the counter of an "O", the inside of a ring) stays
//! with the loop around it even though no segment joins them, so splitting never turns a hole into
//! a filled shape of its own.

use figcraft_geom::Shape;

use crate::vector::{Region, Segment, VectorNetwork};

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
    /// keeping its fill rule, fills and paint frame. A loop inside another loop of the same region
    /// stays with it (see the module notes). Segments that name a missing point and loops that name
    /// a missing segment are dropped. A connected network gives one piece; an empty one none.
    pub fn islands(&self) -> Vec<VectorNetwork> {
        let nv = self.vertices.len();
        let ns = self.segments.len();
        let mut sets = Islands::new(nv);
        let valid = |s: &Segment| s.a < nv && s.b < nv;
        for s in self.segments.iter().filter(|s| valid(s)) {
            sets.join(s.a, s.b);
        }
        // Holes: within a region, a loop whose first point is inside another loop (and whose box is
        // inside that loop's box) belongs to the piece of that loop.
        for region in &self.regions {
            let loops: Vec<_> = region
                .loops
                .iter()
                .filter(|lp| !lp.is_empty() && lp.iter().all(|i| self.segments.get(*i).is_some_and(valid)))
                .filter_map(|lp| {
                    let path = self.loop_path(lp);
                    let first = self.segments.get(*lp.first()?)?.a;
                    Some((path.bounding_box(), path, first))
                })
                .collect();
            for (i, (inner_box, _, inner_first)) in loops.iter().enumerate() {
                let Some(point) = self.vertices.get(*inner_first).map(|v| v.point()) else { continue };
                for (j, (outer_box, outer, outer_first)) in loops.iter().enumerate() {
                    if i != j && outer_box.union(*inner_box) == *outer_box && outer.winding(point) != 0 {
                        sets.join(*inner_first, *outer_first);
                    }
                }
            }
        }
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
}
