//! Where a connector runs between its ends: straight, in right angles or along one curve. Pure
//! geometry, shared by the engine (board connectors that follow their layers) and the importers
//! (connectors saved without their path).

use figcraft_geom::{MAX_COORD, Point, Rect, Vec2};

use crate::{ConnectorPath, Routing, Side};

/// One end of a route: a free point, or an object's box and the side the route leaves it by
/// ([`Side::Auto`]: the side facing the other end).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RouteEnd {
    Point(Point),
    Box(Rect, Side),
    /// A point on the object in the box, placed by hand, with the side the route leaves by.
    On(Rect, Side, Point),
}

impl RouteEnd {
    fn centre(self) -> Point {
        match self {
            RouteEnd::Point(p) | RouteEnd::On(_, _, p) => p,
            RouteEnd::Box(b, _) => b.center(),
        }
    }
}

/// How far an elbow connector going around the objects it joins keeps from them.
const ROOM: f64 = 24.0;

/// How far outside the border a connector attached to a side starts and ends (#1916): the stroke's
/// round cap never lies on the fill, and elbows leaving one side share their first run along the
/// side's normal (curves leave tangent to it), as FigJam's connectors do.
pub const END_GAP: f64 = 4.0;

/// The points a connector runs through from `from` to `to`: from [`END_GAP`] outside the middle of
/// the side of each box facing the other end (or the side it names), straight, in right angles, or
/// (curved) its two ends with the curve's two control points between them. `None` when a point isn't
/// finite.
pub fn route_points(from: RouteEnd, to: RouteEnd, routing: Routing) -> Option<Vec<Point>> {
    let (p0, s0) = attach(from, to.centre());
    let (p1, s1) = attach(to, from.centre());
    let boxes: Vec<Rect> = [from, to].into_iter().filter_map(|e| if let RouteEnd::Box(b, _) = e { Some(b) } else { None }).collect();
    let pts = match routing {
        Routing::Straight => tidy(vec![p0, p1]),
        Routing::Elbow => elbow(p0, s0, p1, s1, &boxes),
        Routing::Curved => curve(p0, s0, p1, s1),
    };
    pts.iter().all(|p| p.x.is_finite() && p.y.is_finite()).then_some(pts)
}

/// [`route_points`] for a connector whose `path` may have been reshaped by hand (a path that isn't
/// for its `routing` is ignored).
pub fn route_along(from: RouteEnd, to: RouteEnd, routing: Routing, path: Option<&ConnectorPath>) -> Option<Vec<Point>> {
    if let (Routing::Straight, Some(ConnectorPath::Bends { at })) = (routing, path) {
        return through_bends(from, to, at);
    }
    let (p0, s0) = attach(from, to.centre());
    let (p1, s1) = attach(to, from.centre());
    let pts = match (routing, path) {
        (Routing::Elbow, Some(ConnectorPath::Runs { across, at })) => along_runs(p0, p1, *across, at),
        (Routing::Curved, Some(ConnectorPath::Bow { x, y })) => {
            // Both control points moved by d move the curve's middle by 3/4 of d.
            let d = Vec2::new(*x, *y) * (4.0 / 3.0);
            let pull = |(i, p): (usize, Point)| if i == 1 || i == 2 { p + d } else { p };
            curve(p0, s0, p1, s1).into_iter().enumerate().map(pull).collect()
        }
        _ => return route_points(from, to, routing),
    };
    pts.iter().all(|p| p.x.is_finite() && p.y.is_finite()).then_some(pts)
}

/// A straight line from `from` to `to` through its own bends `at` (see [`ConnectorPath::Bends`]):
/// an end attached by its side takes the side facing the bend next to it, whichever side it names
/// (one placed on its layer by hand stays where it was placed).
fn through_bends(from: RouteEnd, to: RouteEnd, at: &[[f64; 2]]) -> Option<Vec<Point>> {
    let mid = bends_origin(from, to);
    let bends: Vec<Point> = at.iter().map(|&[x, y]| Point::new(mid.x + x, mid.y + y)).collect();
    let (Some(&first), Some(&last)) = (bends.first(), bends.last()) else { return route_points(from, to, Routing::Straight) };
    let facing = |e: RouteEnd| if let RouteEnd::Box(b, _) = e { RouteEnd::Box(b, Side::Auto) } else { e };
    let (from, to) = (facing(from), facing(to));
    let pts: Vec<Point> = std::iter::once(attach(from, first).0).chain(bends).chain(std::iter::once(attach(to, last).0)).collect();
    pts.iter().all(|p| p.x.is_finite() && p.y.is_finite()).then_some(pts)
}

/// Where a straight line's bends are measured from: the middle of its ends' centres, which no bend
/// moves (the sides the ends leave by follow the bends).
fn bends_origin(from: RouteEnd, to: RouteEnd) -> Point {
    from.centre().midpoint(to.centre())
}

/// [`route_along`] keeping out of `obstacles` too, the boxes of other objects on the page (#1707):
/// an elbow whose route would run through one goes around the ones near it instead, on lines
/// [`ROOM`] clear of them, by the cheapest way (length and turns). An object an end sits on or in
/// is left out, a path reshaped by hand is kept, and when there is no way around, the route is
/// as it would be without them.
pub fn route_around(from: RouteEnd, to: RouteEnd, routing: Routing, path: Option<&ConnectorPath>, obstacles: &[Rect]) -> Option<Vec<Point>> {
    let pts = route_along(from, to, routing, path)?;
    if routing != Routing::Elbow || matches!(path, Some(ConnectorPath::Runs { .. })) || obstacles.is_empty() {
        return Some(pts);
    }
    let ((p0, s0), (p1, s1)) = (attach(from, to.centre()), attach(to, from.centre()));
    let ends: Vec<Rect> = [from, to].into_iter().filter_map(|e| if let RouteEnd::Box(b, _) = e { Some(b) } else { None }).collect();
    let out = |p: Point, s: Option<Side>| p + s.map_or(Vec2::ZERO, |s| s.normal() * ROOM);
    let held = [p0, p1, out(p0, s0), out(p1, s1)];
    let others: Vec<Rect> = obstacles.iter().copied().filter(|r| !held.iter().any(|p| inside(*r, *p))).collect();
    if !crosses(&pts, &others) {
        return Some(pts);
    }
    let area = ends.iter().fold(Rect::from_points(p0, p1), |a, e| a.union(*e));
    let mut boxes = near(area, &others);
    boxes.extend(ends);
    let way = detour(p0, s0, p1, s1, &boxes).filter(|w| w.iter().all(|p| p.x.is_finite() && p.y.is_finite()));
    Some(way.unwrap_or(pts))
}

/// Whether `p` lies inside `r` (not on its edge).
fn inside(r: Rect, p: Point) -> bool {
    p.x > r.x0 && p.x < r.x1 && p.y > r.y0 && p.y < r.y1
}

/// The sides a connector's ends leave by, as routed now (`None`: a free end).
pub fn attached_sides(from: RouteEnd, to: RouteEnd) -> (Option<Side>, Option<Side>) {
    (attach(from, to.centre()).1, attach(to, from.centre()).1)
}

/// Where a connector's ends attach, as routed now: the points [`ConnectorPath::Runs`] is measured
/// from the middle of.
pub fn attach_points(from: RouteEnd, to: RouteEnd) -> (Point, Point) {
    (attach(from, to.centre()).0, attach(to, from.centre()).0)
}

/// The route's path handles: one for each run of an elbow and one for a curve, with the portion
/// of the path each moves and where it sits. A straight line has one in the middle of each run
/// (even portions: dragged, it adds a bend there) and one on each of its bends (odd portions,
/// `2k + 1` for bend `k`), in order along the line.
pub fn path_handles(pts: &[Point], routing: Routing) -> Vec<(usize, Point)> {
    match routing {
        Routing::Straight => pts
            .windows(2)
            .enumerate()
            .flat_map(|(k, w)| (k > 0).then(|| (2 * k - 1, w[0])).into_iter().chain([(2 * k, w[0].midpoint(w[1]))]))
            .collect(),
        Routing::Curved => curve_middle(pts).map(|m| (0, m)).into_iter().collect(),
        Routing::Elbow => pts.windows(2).enumerate().map(|(i, w)| (i, w[0].midpoint(w[1]))).collect(),
    }
}

/// The path after dragging `portion`'s handle to `p`: an elbow's run moves there, and a first or
/// last run stays on its end through an extra run; a curve's middle moves there; a straight line
/// gains a bend there or moves one (see [`path_handles`]). `None` for a portion it doesn't have,
/// or a path of too many runs.
pub fn reshaped(from: RouteEnd, to: RouteEnd, routing: Routing, path: Option<&ConnectorPath>, portion: usize, p: Point) -> Option<ConnectorPath> {
    match routing {
        Routing::Straight => bent(from, to, path, portion, p),
        Routing::Curved => {
            let m = curve_middle(&route_points(from, to, routing)?)?;
            Some(ConnectorPath::Bow { x: p.x - m.x, y: p.y - m.y })
        }
        Routing::Elbow => reshaped_runs(&route_along(from, to, routing, path)?, portion, p),
    }
}

/// A straight line's bends after dragging `portion`'s handle to `p`: an even portion (the middle of
/// run `portion / 2`) adds a bend there, an odd one moves bend `portion / 2` there. Bends a line
/// was given in another style are replaced. `None` for a bend or run it doesn't have, a point off
/// the canvas ([`MAX_COORD`]), or a line that would take more than [`MAX_RUNS`] runs.
fn bent(from: RouteEnd, to: RouteEnd, path: Option<&ConnectorPath>, portion: usize, p: Point) -> Option<ConnectorPath> {
    if !(p.x.abs() <= MAX_COORD && p.y.abs() <= MAX_COORD) {
        return None;
    }
    let mid = bends_origin(from, to);
    let q = [p.x - mid.x, p.y - mid.y];
    let mut at = match path {
        Some(ConnectorPath::Bends { at }) => at.clone(),
        _ => Vec::new(),
    };
    let k = portion / 2;
    if portion % 2 == 1 {
        *at.get_mut(k)? = q;
    } else if k <= at.len() && at.len() + 2 <= MAX_RUNS {
        at.insert(k, q);
    } else {
        return None;
    }
    Some(ConnectorPath::Bends { at })
}

/// A path shaped by hand, carried over to line style `routing` (#2642): the point its bend runs
/// through (a curve's middle, or halfway along an elbow or a straight line's bends) stays on the
/// new route. A straight line keeps the path unused, so the bend comes back with a style that
/// bends. `None` when the bend
/// can't be carried over (an end isn't finite, or an elbow would take too many runs).
pub fn restyled(from: RouteEnd, to: RouteEnd, path: &ConnectorPath, routing: Routing) -> Option<ConnectorPath> {
    let shaped_in = path.routing();
    if routing == shaped_in || routing == Routing::Straight {
        return Some(path.clone());
    }
    let pts = route_along(from, to, shaped_in, Some(path))?;
    let bend = if shaped_in == Routing::Curved { curve_middle(&pts)? } else { halfway(&pts)? };
    if routing == Routing::Curved {
        return reshaped(from, to, routing, None, 0, bend);
    }
    // The unbent elbow with one run moved through the bend, or two (one across and one up or down
    // reach any point): the one nearest it, then the fewest runs, then the fewest moves.
    let route = |p: Option<&ConnectorPath>| route_along(from, to, routing, p);
    let moves = |p: Option<&ConnectorPath>| -> Vec<ConnectorPath> {
        let runs = route(p).map_or(0, |r| r.len().saturating_sub(1));
        (0..runs).filter_map(|i| reshaped(from, to, routing, p, i, bend)).collect()
    };
    let once = moves(None);
    let twice: Vec<ConnectorPath> = once.iter().flat_map(|p| moves(Some(p))).collect();
    // Within half a unit is through it: rounding doesn't buy a path more runs.
    let miss = |p: &ConnectorPath| route(Some(p)).map_or(f64::INFINITY, |r| distance_to(&r, bend)).max(0.5);
    let size = |p: &ConnectorPath| if let ConnectorPath::Runs { at, .. } = p { at.len() } else { 0 };
    once.into_iter().chain(twice).map(|p| (miss(&p), size(&p), p)).min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1))).map(|(.., p)| p)
}

/// The point halfway along the line through `pts`.
fn halfway(pts: &[Point]) -> Option<Point> {
    let mut left = pts.windows(2).map(|w| (w[1] - w[0]).hypot()).sum::<f64>() / 2.0;
    for w in pts.windows(2) {
        let len = (w[1] - w[0]).hypot();
        if len >= left && len > 0.0 {
            return Some(w[0].lerp(w[1], left / len));
        }
        left -= len;
    }
    pts.first().copied()
}

/// How far `p` is from the line through `pts`.
fn distance_to(pts: &[Point], p: Point) -> f64 {
    pts.windows(2)
        .map(|w| {
            let d = w[1] - w[0];
            let t = ((p - w[0]).dot(d) / d.hypot2().max(1e-12)).clamp(0.0, 1.0);
            (p - w[0].lerp(w[1], t)).hypot()
        })
        .fold(f64::INFINITY, f64::min)
}

/// A path of more runs than this can't be made by hand: [`reshaped`] refuses another, and an
/// importer leaves a saved one to the router.
pub const MAX_RUNS: usize = 64;

/// The runs of the right-angled route `pts` with run `portion` moved to `p`.
fn reshaped_runs(pts: &[Point], portion: usize, p: Point) -> Option<ConnectorPath> {
    let last = pts.len().checked_sub(2)?;
    let (first, end) = (*pts.first()?, *pts.last()?);
    if portion > last || last + 3 > MAX_RUNS {
        return None;
    }
    let mid = first.midpoint(end);
    let across = |i: usize| pts[i].y == pts[i + 1].y;
    // Run i's place (where it lies), and a point's place along it, from the middle of the ends.
    let lies = |i: usize, q: Point| if across(i) { q.y - mid.y } else { q.x - mid.x };
    let along = |i: usize, q: Point| if across(i) { q.x - mid.x } else { q.y - mid.y };
    // The stretch of run i kept on its end `q`, towards the run's other end `to`.
    let stub = |i: usize, q: Point, to: Point| {
        let d = to - q;
        along(i, q + d * (ROOM.min(d.hypot() / 2.0) / d.hypot().max(1e-9)))
    };
    let mut at: Vec<f64> = (1..last).map(|i| lies(i, pts[i])).collect();
    let moved = lies(portion, p);
    if last == 0 {
        at = vec![stub(0, first, end), moved, stub(0, end, first)];
    } else if portion == 0 {
        at.splice(0..0, [stub(0, first, pts[1]), moved]);
    } else if portion == last {
        at.extend([moved, stub(last, end, pts[last])]);
    } else {
        *at.get_mut(portion - 1)? = moved;
    }
    Some(ConnectorPath::Runs { across: across(0), at })
}

/// The right-angled route from `p0` to `p1` through runs at the places `at` (see
/// [`ConnectorPath::Runs`]).
fn along_runs(p0: Point, p1: Point, across: bool, at: &[f64]) -> Vec<Point> {
    let mid = p0.midpoint(p1);
    let (mut out, mut cur, mut sideways) = (vec![p0], p0, across);
    for v in at {
        cur = if sideways { Point::new(mid.x + v, cur.y) } else { Point::new(cur.x, mid.y + v) };
        out.push(cur);
        sideways = !sideways;
    }
    out.push(if sideways { Point::new(p1.x, cur.y) } else { Point::new(cur.x, p1.y) });
    out.push(p1);
    tidy(out)
}

/// The middle of the curve whose ends and control points are `pts`.
fn curve_middle(pts: &[Point]) -> Option<Point> {
    let [a, b, c, d] = pts else { return None };
    Some(((a.to_vec2() + (b.to_vec2() + c.to_vec2()) * 3.0 + d.to_vec2()) / 8.0).to_point())
}

/// `pts` without repeats or turns that don't turn (three in a line across or down).
fn tidy(pts: Vec<Point>) -> Vec<Point> {
    let mut out: Vec<Point> = Vec::with_capacity(pts.len());
    for p in pts {
        if out.last() == Some(&p) {
            continue;
        }
        if let [.., a, b] = out.as_slice()
            && ((a.x == b.x && b.x == p.x) || (a.y == b.y && b.y == p.y))
        {
            out.pop();
        }
        out.push(p);
    }
    out
}

/// Where end `e` attaches (its point, or the middle of its box's side facing `other`) and that
/// side (`None`: a free point).
fn attach(e: RouteEnd, other: Point) -> (Point, Option<Side>) {
    match e {
        RouteEnd::Point(p) => (p, None),
        RouteEnd::Box(b, side) => {
            let side = named_or_facing(b, side, other);
            (side.point(b) + side.normal() * END_GAP, Some(side))
        }
        // Placed by hand: the point is the user's, gap or not.
        RouteEnd::On(b, side, p) => (p, Some(named_or_facing(b, side, other))),
    }
}

/// `side`, or for [`Side::Auto`] the side of `b` facing `other`.
fn named_or_facing(b: Rect, side: Side, other: Point) -> Side {
    if side != Side::Auto {
        return side;
    }
    let d = other - b.center();
    // Compare against the box's proportions: a wide box takes the sides more.
    if d.x.abs() * b.height().max(1e-9) >= d.y.abs() * b.width().max(1e-9) {
        if d.x >= 0.0 { Side::Right } else { Side::Left }
    } else if d.y >= 0.0 {
        Side::Bottom
    } else {
        Side::Top
    }
}

/// A curve from `p0` to `p1` leaving and arriving along the sides' normals (a free end pulls no
/// way): the ends and the two control points between them.
fn curve(p0: Point, s0: Option<Side>, p1: Point, s1: Option<Side>) -> Vec<Point> {
    let reach = (p1 - p0).hypot() / 2.0;
    let pull = |p: Point, s: Option<Side>| p + s.map_or(Vec2::ZERO, |s| s.normal() * reach);
    vec![p0, pull(p0, s0), pull(p1, s1), p1]
}

/// A right-angled route from `p0` to `p1`, leaving and arriving along the sides' normals (`s`; a
/// free end follows the other): the short way when it keeps out of the attached objects' `boxes`,
/// else the cheapest of a few ways around them (by length, and turns).
fn elbow(p0: Point, s0: Option<Side>, p1: Point, s1: Option<Side>, boxes: &[Rect]) -> Vec<Point> {
    let direct = tidy(short_elbow(p0, s0.map(Side::horizontal), p1, s1.map(Side::horizontal)));
    let Some(all) = boxes.iter().copied().reduce(|a, b| a.union(b)) else { return direct };
    if !crosses(&direct, boxes) {
        return direct;
    }
    // Out of each end by ROOM, then across on one of a few lines: halfway, or clear of the objects.
    let out = |p: Point, s: Option<Side>| p + s.map_or(Vec2::ZERO, |s| s.normal() * ROOM);
    let (a, b) = (out(p0, s0), out(p1, s1));
    let mut ways = vec![vec![p0, a, Point::new(b.x, a.y), b, p1], vec![p0, a, Point::new(a.x, b.y), b, p1]];
    for x in [(a.x + b.x) / 2.0, all.x0 - ROOM, all.x1 + ROOM] {
        ways.push(vec![p0, a, Point::new(x, a.y), Point::new(x, b.y), b, p1]);
    }
    for y in [(a.y + b.y) / 2.0, all.y0 - ROOM, all.y1 + ROOM] {
        ways.push(vec![p0, a, Point::new(a.x, y), Point::new(b.x, y), b, p1]);
    }
    let cost = |r: &Vec<Point>| r.windows(2).map(|s| (s[1] - s[0]).hypot()).sum::<f64>() + ROOM * r.len() as f64;
    ways.into_iter().map(tidy).filter(|r| !crosses(r, boxes)).min_by(|x, y| cost(x).total_cmp(&cost(y))).unwrap_or(direct)
}

/// Whether the right-angled route `pts` runs through the inside of any of `boxes` (along an edge,
/// or out of one, is outside).
fn crosses(pts: &[Point], boxes: &[Rect]) -> bool {
    const EDGE: f64 = 0.5;
    pts.windows(2).any(|s| {
        let (a, b) = (s[0], s[1]);
        boxes.iter().any(|r| a.x.min(b.x) < r.x1 - EDGE && a.x.max(b.x) > r.x0 + EDGE && a.y.min(b.y) < r.y1 - EDGE && a.y.max(b.y) > r.y0 + EDGE)
    })
}

/// The short right-angled route from `p0` to `p1` (`h`: the side faces sideways; a free end
/// follows the other): halfway across between two sides facing the same way, one turn otherwise.
fn short_elbow(p0: Point, h0: Option<bool>, p1: Point, h1: Option<bool>) -> Vec<Point> {
    let h0 = h0.or(h1).unwrap_or((p1.x - p0.x).abs() >= (p1.y - p0.y).abs());
    let h1 = h1.unwrap_or(h0);
    match (h0, h1) {
        (true, true) => {
            let mx = (p0.x + p1.x) / 2.0;
            vec![p0, Point::new(mx, p0.y), Point::new(mx, p1.y), p1]
        }
        (false, false) => {
            let my = (p0.y + p1.y) / 2.0;
            vec![p0, Point::new(p0.x, my), Point::new(p1.x, my), p1]
        }
        (true, false) => vec![p0, Point::new(p1.x, p0.y), p1],
        (false, true) => vec![p0, Point::new(p0.x, p1.y), p1],
    }
}

/// A turn costs as much as this much more length: a way around takes few turns.
const TURN: f64 = 2.0 * ROOM;

/// At most this many objects in the way are gone around: past that, the rest are left out.
const MAX_IN_WAY: usize = 32;

/// The objects of `obstacles` near a route between the boxes `area` spans: those within reach of
/// it, and of those, so the way round them meets none left out (up to [`MAX_IN_WAY`]).
fn near(mut area: Rect, obstacles: &[Rect]) -> Vec<Rect> {
    let mut taken = vec![false; obstacles.len()];
    let mut count = 0;
    loop {
        let reach = area.inflate(2.0 * ROOM, 2.0 * ROOM);
        let before = count;
        for (i, r) in obstacles.iter().enumerate() {
            if !taken[i] && count < MAX_IN_WAY && r.overlaps(reach) {
                taken[i] = true;
                count += 1;
                area = area.union(*r);
            }
        }
        if count == before {
            break;
        }
    }
    obstacles.iter().zip(taken).filter_map(|(r, t)| t.then_some(*r)).collect()
}

/// A step on the grid: right, left, down, up.
const STEPS: [(isize, isize); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

/// The step leaving by `s` (outwards along its normal).
fn step_out(s: Side) -> usize {
    match s {
        Side::Left => 1,
        Side::Bottom => 2,
        Side::Top => 3,
        _ => 0,
    }
}

/// The lines a way around `boxes` runs on: through `a` and `b`, halfway between them, and
/// [`ROOM`] clear of each box's sides; sorted, without repeats.
fn lines(a: f64, b: f64, sides: impl Iterator<Item = (f64, f64)>) -> Vec<f64> {
    let mut v = vec![a, b, (a + b) / 2.0];
    for (lo, hi) in sides {
        v.extend([lo - ROOM, hi + ROOM]);
    }
    v.retain(|x| x.is_finite());
    v.sort_by(f64::total_cmp);
    v.dedup_by(|x, y| (*x - *y).abs() < 1e-6);
    v
}

/// The cheapest right-angled way from `p0` to `p1` (leaving and arriving along the sides' normals
/// `s0`, `s1`) that keeps out of every box of `boxes`, on lines [`ROOM`] clear of their sides: by
/// length and turns, never turning back. `None` when there is none.
fn detour(p0: Point, s0: Option<Side>, p1: Point, s1: Option<Side>, boxes: &[Rect]) -> Option<Vec<Point>> {
    let out = |p: Point, s: Option<Side>| p + s.map_or(Vec2::ZERO, |s| s.normal() * ROOM);
    let (a, b) = (out(p0, s0), out(p1, s1));
    let xs = lines(a.x, b.x, boxes.iter().map(|r| (r.x0, r.x1)));
    let ys = lines(a.y, b.y, boxes.iter().map(|r| (r.y0, r.y1)));
    let at = |v: &[f64], x: f64| v.iter().position(|y| (x - y).abs() < 1e-6);
    let (start, goal) = ((at(&xs, a.x)?, at(&ys, a.y)?), (at(&xs, b.x)?, at(&ys, b.y)?));
    let (nx, ny) = (xs.len(), ys.len());
    let point = |(i, j): (usize, usize)| Point::new(xs[i], ys[j]);
    // State: a grid point and the step that reached it.
    let index = |(i, j): (usize, usize), d: usize| (j * nx + i) * 4 + d;
    let mut cost = vec![f64::INFINITY; nx * ny * 4];
    let mut from = vec![usize::MAX; nx * ny * 4];
    let mut heap = std::collections::BinaryHeap::new();
    let first: Vec<usize> = s0.map_or_else(|| (0..4).collect(), |s| vec![step_out(s)]);
    for d in first {
        cost[index(start, d)] = 0.0;
        heap.push(Visit(0.0, index(start, d)));
    }
    // Arriving at the goal: along the last side's normal inwards (a turn otherwise; never outwards).
    let last_in = s1.map(|s| step_out(s) ^ 1);
    let mut best: Option<(f64, usize)> = None;
    while let Some(Visit(c, k)) = heap.pop() {
        if c > cost[k] || best.is_some_and(|(b, _)| c >= b) {
            continue;
        }
        let (cell, d) = (k / 4, k % 4);
        let here = (cell % nx, cell / nx);
        if here == goal {
            let end = match last_in {
                Some(l) if d == (l ^ 1) => continue,
                Some(l) if d != l => c + TURN,
                _ => c,
            };
            if best.is_none_or(|(b, _)| end < b) {
                best = Some((end, k));
            }
            continue;
        }
        for (nd, (dx, dy)) in STEPS.iter().enumerate() {
            if nd == (d ^ 1) {
                continue;
            }
            let (Some(i), Some(j)) = (here.0.checked_add_signed(*dx), here.1.checked_add_signed(*dy)) else { continue };
            if i >= nx || j >= ny || crosses(&[point(here), point((i, j))], boxes) {
                continue;
            }
            let nc = c + (point((i, j)) - point(here)).hypot() + if nd == d { 0.0 } else { TURN };
            let nk = index((i, j), nd);
            if nc < cost[nk] {
                cost[nk] = nc;
                from[nk] = k;
                heap.push(Visit(nc, nk));
            }
        }
    }
    let (_, mut k) = best?;
    let mut way = vec![p1];
    loop {
        way.push(point(((k / 4) % nx, (k / 4) / nx)));
        if from[k] == usize::MAX {
            break;
        }
        k = from[k];
    }
    way.push(p0);
    way.reverse();
    Some(tidy(way))
}

/// A state waiting in [`detour`]'s queue: the cheapest first.
struct Visit(f64, usize);

impl PartialEq for Visit {
    fn eq(&self, o: &Self) -> bool {
        self.0.total_cmp(&o.0).is_eq()
    }
}
impl Eq for Visit {}
impl PartialOrd for Visit {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Visit {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        o.0.total_cmp(&self.0)
    }
}
