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
//! regions have paints or a paint frame of their own, whether its paints show or not. Only a region that
//! shares an outline with one around it that draws more leaves its spot empty: the emptied centre of a ring.
//! Once pieces with crossing loops are joined, the rest nest: each lies wholly inside or outside every loop of the others. They are placed
//! outermost first, each read at one of its own points, so neither the order of the loops nor the
//! size of the shapes changes the result. The reading is exact for loops that don't cross
//! themselves; crossings are found on the curves halved into almost straight pieces.
//!
//! [`VectorNetwork::without_holes`] is the exception that changes what is drawn: it takes a hole
//! apart from the shape around it too.

use figcraft_color::Paint;
use figcraft_geom::kurbo::{self, CubicBez, Line, ParamCurve, ParamCurveNearest, PathSeg};
use figcraft_geom::{BezPath, Point, Rect, Shape, Vec2};

use crate::vector::{Region, Segment, VectorNetwork, WindingRule};

/// Union-find over the network's points; a set's root is its first point.
#[derive(Clone)]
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
    /// a missing segment are dropped. `layer_fills` paint the regions without fills of their own.
    /// A connected network gives one piece; an empty one none.
    pub fn islands(&self, layer_fills: &[Paint]) -> Vec<VectorNetwork> {
        let mut sets = self.joined_points();
        let loops = self.join_crossing_fills(&mut sets, layer_fills);
        self.join_nested_fills(&mut sets, &loops);
        self.apart(sets)
    }

    /// As [`Self::islands`], but each hole comes apart from the shape around it too, as a filled
    /// shape of its own. The pieces come outermost first: in that order a hole lies on its shape.
    pub fn without_holes(&self, layer_fills: &[Paint]) -> Vec<VectorNetwork> {
        let mut sets = self.joined_points();
        let loops = self.join_crossing_fills(&mut sets, layer_fills);
        let places = self.join_nested_fills(&mut sets.clone(), &loops);
        let mut placed = vec![false; self.vertices.len()];
        for p in &places {
            if let Some(done) = placed.get_mut(p.piece) {
                *done = true;
            }
            if p.onto != p.piece && !self.is_hole(p.piece, &loops, &placed) {
                sets.join(p.piece, p.onto);
            }
        }
        let mut rank_of_root = vec![usize::MAX; self.vertices.len()];
        for (rank, p) in places.iter().enumerate().rev() {
            if let Some(r) = rank_of_root.get_mut(sets.find(p.piece)) {
                *r = rank;
            }
        }
        // `apart` numbers the pieces by their first point, which is their root.
        let ranks = rank_of_root.into_iter().enumerate().filter(|(v, _)| sets.find(*v) == *v).map(|(_, rank)| rank).collect::<Vec<_>>();
        let mut pieces: Vec<(usize, VectorNetwork)> = ranks.into_iter().zip(self.apart(sets)).collect();
        pieces.sort_by_key(|(rank, _)| *rank);
        pieces.into_iter().map(|(_, piece)| piece).collect()
    }

    /// The network's points, those joined by segments in one set.
    fn joined_points(&self) -> Islands {
        let nv = self.vertices.len();
        let mut sets = Islands::new(nv);
        for s in self.segments.iter().filter(|s| s.a < nv && s.b < nv) {
            sets.join(s.a, s.b);
        }
        sets
    }

    /// The pieces `sets` names, each as a network of its own ([`Self::islands`]).
    fn apart(&self, mut sets: Islands) -> Vec<VectorNetwork> {
        let nv = self.vertices.len();
        let ns = self.segments.len();
        let valid = |s: &Segment| s.a < nv && s.b < nv;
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

    /// Join the pieces with crossing or touching loops (see the module notes), and return the loops
    /// with the piece each is then in.
    fn join_crossing_fills(&self, sets: &mut Islands, layer_fills: &[Paint]) -> Vec<FillLoop> {
        let nv = self.vertices.len();
        let valid = |i: &usize| self.segments.get(*i).is_some_and(|s| s.a < nv && s.b < nv);
        // As the renderer does: one by one when a region has fills or a paint space of its own, else all in one path. A
        // loop of two segments winds one way in the first and the other way in the second.
        let apart = self.regions.iter().any(|r| r.fills.is_some() || r.paint_space.is_some());
        let mut loops = Vec::new();
        let mut loop_segments = Vec::new();
        for (region, r) in self.regions.iter().enumerate() {
            let drawn = drawn(r, layer_fills);
            for lp in &r.loops {
                let Some(point) = lp.first().and_then(|i| self.segments.get(*i)).map(|s| s.a) else { continue };
                if !lp.iter().all(valid) {
                    continue;
                }
                let path = if apart { self.region_loop_path(lp) } else { self.loop_path(lp) };
                let bbox = path.bounding_box();
                loops.push(FillLoop { bbox, path, region, drawn, emptied: false, point, piece: point });
                loop_segments.extend(lp.iter().copied());
            }
        }
        if loops.len() < 2 {
            return loops;
        }
        let emptied = self.emptied(&loops);
        for (l, emptied) in loops.iter_mut().zip(emptied) {
            l.emptied = emptied;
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
        for l in &mut loops {
            l.piece = sets.find(l.point);
        }
        loops
    }

    /// Join, outermost first, each piece and the group that fills the spot it lies in, and return
    /// where each was placed. A piece in an empty spot stands alone: drawn apart, every group fills
    /// there as before.
    fn join_nested_fills(&self, sets: &mut Islands, loops: &[FillLoop]) -> Vec<Placed> {
        let nv = self.vertices.len();
        // No piece crosses a loop of another any more, so each lies wholly inside or outside every
        // loop of the others, and the pieces nest. A point on one of its loops tells where.
        let mut reps: Vec<(usize, Point)> = Vec::new();
        let mut seen = vec![false; nv];
        for l in loops {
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
        let mut places: Vec<Placed> = Vec::new();
        for (_, piece, q) in order {
            // The groups placed so far that fill the spot where this piece lies, in any region: one
            // pass over the loops, adding up the winding of each region's groups around the spot.
            let mut around: std::collections::BTreeMap<(usize, usize), Winding> = std::collections::BTreeMap::new();
            for l in loops.iter().filter(|l| placed.get(l.piece).copied().unwrap_or(false) && l.bbox.contains(q)) {
                around.entry((l.region, sets.find(l.piece))).or_default().add(l, q);
            }
            if let Some(p) = placed.get_mut(piece) {
                *p = true;
            }
            // The group that fills the spot, if any: the piece is a hole in its fill or lies on it, and only
            // together do they draw the same. Of two that fill it, the piece goes with the one that draws the
            // most, and never joins the two.
            let filling = around.into_iter().filter(|((r, _), winding)| self.region_fills(*r, winding));
            let around = filling.max_by_key(|(_, winding)| winding.drawn).map(|((_, g), _)| g);
            let onto = around.and_then(|g| places.iter().find(|p| sets.find(p.piece) == g)).map_or(piece, |p| p.piece);
            sets.join(piece, onto);
            places.push(Placed { piece, onto });
        }
        places
    }

    /// Whether region `r` fills a spot its loops wind around so.
    fn region_fills(&self, r: usize, winding: &Winding) -> bool {
        let even_odd = self.regions.get(r).is_some_and(|r| r.winding == WindingRule::EvenOdd);
        !winding.emptied && if even_odd { winding.turns % 2 != 0 } else { winding.turns != 0 }
    }

    /// Which of the `loops` outline the emptied centre of a region that draws more: that one lies around it, has some of the
    /// same outline and leaves the inside empty.
    fn emptied(&self, loops: &[FillLoop]) -> Vec<bool> {
        let most = loops.iter().map(|l| l.drawn).max().unwrap_or_default();
        if loops.iter().all(|l| l.drawn == most) {
            return vec![false; loops.len()];
        }
        let sides: Vec<Vec<(Rect, PathSeg)>> = loops.iter().map(|l| l.path.segments().map(|side| (side.bounding_box(), side)).collect()).collect();
        let outlines: Vec<(&FillLoop, &[(Rect, PathSeg)])> = loops.iter().zip(sides.iter().map(Vec::as_slice)).collect();
        outlines.iter().map(|own| own.0.drawn < most && self.is_emptied(*own, &outlines)).collect()
    }

    /// [`Self::emptied`] for the loop `own` with its sides.
    fn is_emptied(&self, (own, sides): (&FillLoop, &[(Rect, PathSeg)]), outlines: &[(&FillLoop, &[(Rect, PathSeg)])]) -> bool {
        let gap = contact_gap(&own.bbox);
        let draw_more = outlines.iter().filter(|(l, _)| l.drawn > own.drawn && l.bbox.inflate(gap, gap).overlaps(own.bbox));
        let mut middle = None;
        draw_more.into_iter().any(|(l, sides_beside)| {
            shared_stretches(sides, sides_beside).any(|stretch| {
                let middle = *middle.get_or_insert_with(|| point_inside(&own.path, own.bbox));
                let beside = stretch.beside(10.0 * gap).into_iter().find(|p| own.path.winding(*p) != 0);
                middle.into_iter().chain(beside).any(|spot| self.leaves_empty(l.region, spot, outlines))
            })
        })
    }

    /// Whether `region` lies around `spot` but doesn't fill it.
    fn leaves_empty(&self, region: usize, spot: Point, outlines: &[(&FillLoop, &[(Rect, PathSeg)])]) -> bool {
        let mut winding = Winding::default();
        let mut is_around = false;
        for (l, _) in outlines.iter().filter(|(l, _)| l.region == region && l.bbox.contains(spot)) {
            is_around |= l.path.winding(spot) != 0;
            winding.add(l, spot);
        }
        is_around && !self.region_fills(region, &winding)
    }

    /// Whether `piece`, which lies on a filled spot, leaves the inside of each of its loops empty. Only the
    /// `placed` pieces count: one deeper in the hole doesn't fill it.
    fn is_hole(&self, piece: usize, loops: &[FillLoop], placed: &[bool]) -> bool {
        let own = loops.iter().filter(|l| l.piece == piece);
        own.map(|own| windings_inside(own, loops, placed)).all(|w| w.is_some_and(|w| !w.iter().any(|(r, winding)| self.region_fills(*r, winding))))
    }
}

/// How often each region's `placed` loops wind around the inside of the loop `own`.
fn windings_inside(own: &FillLoop, loops: &[FillLoop], placed: &[bool]) -> Option<std::collections::BTreeMap<usize, Winding>> {
    let spot = point_inside(&own.path, own.bbox)?;
    let mut windings: std::collections::BTreeMap<usize, Winding> = std::collections::BTreeMap::new();
    let counted = |l: &&FillLoop| placed.get(l.piece).copied().unwrap_or(false) && l.bbox.contains(spot);
    for l in loops.iter().filter(counted) {
        windings.entry(l.region).or_default().add(l, spot);
    }
    Some(windings)
}

/// How the loops of a region lie around a spot.
#[derive(Default)]
struct Winding {
    turns: i32,
    /// Whether one of them is the outline of an emptied spot.
    emptied: bool,
    drawn: Drawn,
}

impl Winding {
    fn add(&mut self, l: &FillLoop, spot: Point) {
        let turns = l.path.winding(spot);
        self.turns += turns;
        self.emptied |= turns != 0 && l.emptied;
        self.drawn = l.drawn;
    }
}

/// How much a region draws, the least first.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Drawn {
    /// Its own fills were removed.
    #[default]
    Emptied,
    /// Its own fills are hidden or transparent.
    Hidden,
    /// It takes the layer's fills, which don't show.
    WithTheLayer,
    Shown,
}

/// How much `region` draws, with its own fills or the layer's.
fn drawn(region: &Region, layer_fills: &[Paint]) -> Drawn {
    let own_fills = region.fills.as_deref();
    if own_fills.unwrap_or(layer_fills).iter().any(|paint| paint.visible && paint.opacity > 0.0) {
        return Drawn::Shown;
    }
    match own_fills {
        None => Drawn::WithTheLayer,
        Some([]) => Drawn::Emptied,
        Some(_) => Drawn::Hidden,
    }
}

/// A loop the fill check reads: its outline and box, its region and how much that draws, a point of its
/// piece, and its piece once crossing pieces are joined.
struct FillLoop {
    path: BezPath,
    bbox: Rect,
    region: usize,
    drawn: Drawn,
    /// Whether a region around it that draws more shares this outline, which leaves the inside empty.
    emptied: bool,
    point: usize,
    piece: usize,
}

/// Where a piece was placed: on its own (`onto` is itself), or on the first piece of the group that
/// fills the spot it lies in. Pieces are named by their first point.
struct Placed {
    piece: usize,
    onto: usize,
}

/// A point inside a closed outline: the middle of the widest stretch of a level line inside it.
fn point_inside(path: &BezPath, bbox: Rect) -> Option<Point> {
    // Off the middle, where a corner is less likely to lie.
    let y = bbox.y0 + bbox.height() * 0.4871;
    let mut lines = BezPath::new();
    kurbo::flatten(path, (1e-3 * bbox.width().min(bbox.height())).max(1e-9), |el| lines.push(el));
    let mut met: Vec<f64> = lines.segments().filter_map(|seg| crossing_x(seg, y)).collect();
    met.sort_by(f64::total_cmp);
    let stretches = met.iter().zip(met.iter().skip(1)).map(|(left, right)| (right - left, Point::new((left + right) / 2.0, y)));
    let inside = stretches.filter(|(width, middle)| *width > 1e-9 * bbox.width() && lines.winding(*middle) != 0);
    inside.max_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, middle)| middle)
}

/// Where a straight line crosses the height `y`, if it does.
fn crossing_x(seg: PathSeg, y: f64) -> Option<f64> {
    let (a, b) = (seg.start(), seg.end());
    ((a.y <= y) != (b.y <= y)).then_some(a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y))
}

/// Join the pieces of curves that cross or touch where at least one of the two is part of a loop
/// (`curves`: a point of each curve's piece, the curve, and whether it is in a loop), sweeping their
/// boxes left to right. Two open curves crossing fill nothing, so they leave the pieces apart.
fn join_crossings(sets: &mut Islands, curves: &[(usize, CubicBez, bool)]) {
    // How near two curves may come goes by the larger of the two, not by a shape elsewhere.
    let mut order: Vec<(Rect, f64, &(usize, CubicBez, bool))> = curves
        .iter()
        .map(|curve| {
            let bounds = Shape::bounding_box(&curve.1);
            let gap = contact_gap(&bounds);
            (bounds.inflate(gap, gap), gap, curve)
        })
        .collect();
    order.sort_by(|a, b| a.0.x0.total_cmp(&b.0.x0));
    for (k, (bi, gi, (vi, ci, li))) in order.iter().enumerate() {
        for (bj, gj, (vj, cj, lj)) in order.iter().skip(k + 1).take_while(|(bj, ..)| bj.x0 <= bi.x1) {
            let boxes_meet = bj.y0 <= bi.y1 && bi.y0 <= bj.y1;
            if (*li || *lj) && boxes_meet && sets.find(*vi) != sets.find(*vj) && curves_touch(ci, cj, gi.max(*gj), 0) {
                sets.join(*vi, *vj);
            }
        }
    }
}

/// Halvings after which two curves that still can't be told apart count as touching.
const MAX_HALVINGS: usize = 64;

/// Whether two curves cross, or come within `gap` of each other. Each is compared as the straight
/// line between its ends, and halved while it bends too much for that to tell.
fn curves_touch(a: &CubicBez, b: &CubicBez, gap: f64, halvings: usize) -> bool {
    let (bend_a, bend_b) = (bend(a), bend(b));
    let apart = lines_distance(Line::new(a.p0, a.p3), Line::new(b.p0, b.p3));
    // Written so that a coordinate that isn't a number touches nothing.
    let near = apart <= bend_a + bend_b + gap;
    if !near || bend_a + bend_b <= gap || halvings >= MAX_HALVINGS {
        return near;
    }
    let (bent, other) = if bend_a >= bend_b { (a, b) } else { (b, a) };
    let (first, second) = bent.subdivide();
    curves_touch(&first, other, gap, halvings + 1) || curves_touch(&second, other, gap, halvings + 1)
}

/// Where a side of an outline runs along one of another: the middle of that stretch.
struct Stretch {
    middle: Point,
    /// The way the side runs there.
    along: Vec2,
}

impl Stretch {
    /// The points at `distance` on both sides of the middle.
    fn beside(&self, distance: f64) -> [Point; 2] {
        let off = Vec2::new(-self.along.y, self.along.x) * (distance / self.along.hypot().max(f64::MIN_POSITIVE));
        [self.middle + off, self.middle - off]
    }
}

/// The stretches where two outlines run along each other, not only cross or touch.
fn shared_stretches<'a>(a: &'a [(Rect, PathSeg)], b: &'a [(Rect, PathSeg)]) -> impl Iterator<Item = Stretch> + 'a {
    a.iter().flat_map(move |(box_a, p)| {
        b.iter().filter_map(move |(box_b, q)| {
            let gap = contact_gap(box_a).max(contact_gap(box_b));
            box_a.inflate(gap, gap).overlaps(*box_b).then(|| shared_stretch(p, q, gap)).flatten()
        })
    })
}

/// How near a curve with this box has to come to another one to touch it.
fn contact_gap(bounds: &Rect) -> f64 {
    1e-6 * bounds.width().max(bounds.height())
}

/// The stretch of `a` that lies within `gap` of `b`, if there is one. It ends where one of the two does.
fn shared_stretch(a: &PathSeg, b: &PathSeg, gap: f64) -> Option<Stretch> {
    let place_on = |c: &PathSeg, p: Point| Some(c.nearest(p, 1e-12)).filter(|near| near.distance_sq <= gap * gap).map(|near| near.t);
    let ends_of_a = [0.0, 1.0].into_iter().filter(|t| place_on(b, a.eval(*t)).is_some());
    let ends = ends_of_a.chain([b.start(), b.end()].into_iter().filter_map(|p| place_on(a, p)));
    let (from, to) = ends.fold((1.0, 0.0), |(from, to), t| (f64::min(from, t), f64::max(to, t)));
    let at = |part: f64| from + (to - from) * part;
    let runs_along = to - from > 1e-6 && [0.25, 0.5, 0.75].iter().all(|part| place_on(b, a.eval(at(*part))).is_some());
    runs_along.then(|| Stretch { middle: a.eval(at(0.5)), along: a.eval(at(0.75)) - a.eval(at(0.25)) })
}

/// How far a curve can be from the straight line between its ends.
fn bend(c: &CubicBez) -> f64 {
    let ends = Line::new(c.p0, c.p3);
    ends.nearest(c.p1, 0.0).distance_sq.max(ends.nearest(c.p2, 0.0).distance_sq).sqrt()
}

/// The shortest distance between two straight lines, 0 when they cross.
fn lines_distance(a: Line, b: Line) -> f64 {
    if lines_touch(a.p0, a.p1, b.p0, b.p1) {
        return 0.0;
    }
    let ends = [(a, b.p0), (a, b.p1), (b, a.p0), (b, a.p1)];
    ends.iter().map(|(line, end)| line.nearest(*end, 0.0).distance_sq).fold(f64::INFINITY, f64::min).sqrt()
}

/// Whether straight lines `p1`–`p2` and `q1`–`q2` cross or touch.
fn lines_touch(p1: Point, p2: Point, q1: Point, q2: Point) -> bool {
    let boxes =
        p1.x.min(p2.x) <= q1.x.max(q2.x) && q1.x.min(q2.x) <= p1.x.max(p2.x) && p1.y.min(p2.y) <= q1.y.max(q2.y) && q1.y.min(q2.y) <= p1.y.max(p2.y);
    let side = |a: Point, b: Point, c: Point| (b - a).cross(c - a);
    boxes && side(p1, p2, q1) * side(p1, p2, q2) <= 0.0 && side(q1, q2, p1) * side(q1, q2, p2) <= 0.0
}
