//! Inside and outside strokes of a vector network that has more segments than its filled
//! outline: a line drawn across the fill, an edge two regions share, a tail that leaves the
//! shape. Only the outline has an inside and an outside. Its stroke is aligned as asked for; the
//! other segments are stroked on their centre at the same weight, so every line of the network
//! reads equally thick.

pub(crate) use figcraft_doc::FillRows as Rows;
use figcraft_doc::{StrokeAlign, StrokeProps, VectorNetwork, WindingRule};
use figcraft_geom::kurbo::{BezPath, Circle, ParamCurve as _, Point, Rect, Shape as _};

/// Where a segment lies relative to the network's fill.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// On the fill's outline: filled on one side.
    Edge,
    /// In the fill: filled on both sides (shared by regions, a line across one, a loop the fill
    /// rule doesn't cut out).
    Within,
    /// Outside the fill: filled on neither side.
    Beyond,
    /// On its own region's outline, but under another region's fill: shapes laid over one another
    /// (a flattened selection) are one shape, outlined where the fill ends (#2982).
    Covered,
}

/// The stroke of `net` aligned `align` (Inside or Outside) at `props`' weight, or `None` when every
/// segment is on the fill's outline (the plain clip does it).
pub(crate) fn outline(net: &VectorNetwork, props: &StrokeProps, align: StrokeAlign) -> Option<BezPath> {
    let even_odd = net.regions.iter().any(|r| r.winding == WindingRule::EvenOdd);
    // Every segment in the loops once: the outline, when the loops say what is filled (one loop,
    // or the even-odd rule). Under the non-zero rule a loop inside another may bound nothing.
    let by_loops = even_odd || net.regions.iter().map(|r| r.loops.len()).sum::<usize>() <= 1;
    if by_loops && net.loop_uses().iter().all(|u| u % 2 == 1) {
        return None;
    }
    // Rounded points are drawn in on the whole network: a part of it would round other points.
    let rounded = net.rounded();
    let net = rounded.as_ref().unwrap_or(net);
    let fill = net.fill_path();
    // A segment is placed by what is filled beside its middle, a little way off to either side:
    // the loops alone don't say (a loop inside another of the same direction bounds nothing).
    let uses = net.loop_uses();
    // Each region's own outline and fill rule, by the segments in it, when there are several.
    let regions: Vec<Option<(BezPath, bool)>> = if net.regions.len() > 1 {
        (0..net.regions.len()).map(|r| net.region_path(r).map(|p| (p, net.regions[r].winding == WindingRule::EvenOdd))).collect()
    } else {
        Vec::new()
    };
    let mut owner = vec![None; net.segments.len()];
    for (r, i) in net.regions.iter().enumerate().flat_map(|(r, region)| region.loops.iter().flatten().map(move |i| (r, *i))) {
        if let Some(o @ None) = owner.get_mut(i) {
            *o = Some(r);
        }
    }
    // Whether segment `i`'s region alone is filled on one side of it only (`a`, `b`).
    let own_edge = |i: usize, a: Point, b: Point| {
        let Some(Some((path, eo))) = owner.get(i).copied().flatten().and_then(|r| regions.get(r)) else { return false };
        let filled = |p: Point| if *eo { path.winding(p) % 2 != 0 } else { path.winding(p) != 0 };
        filled(a) != filled(b)
    };
    let beside = |rows: &Rows| -> Vec<Place> {
        let filled = |w: i32| if even_odd { w % 2 != 0 } else { w != 0 };
        (0..net.segments.len())
            .map(|i| {
                let Some(c) = net.cubic(i) else { return Place::Beyond };
                let used = uses.get(i).copied().unwrap_or(0);
                if let Some([(a, one), (b, other)]) = rows.probe(c, used) {
                    return match (filled(one), filled(other)) {
                        (true, true) if used % 2 == 1 && own_edge(i, a, b) => Place::Covered,
                        (true, true) => Place::Within,
                        (false, false) => Place::Beyond,
                        _ => Place::Edge,
                    };
                }
                // No step tells: by the loops, as below.
                match used {
                    0 if filled(rows.winding(c.eval(0.5))) => Place::Within,
                    0 => Place::Beyond,
                    u if u % 2 == 1 => Place::Edge,
                    _ => Place::Within,
                }
            })
            .collect()
    };
    // Where asking the fill that often would cost too much (thousands of shapes level with one
    // another), the loops place the segments: once in them the outline, more often a line
    // shared by regions, in none a line that is stroked on its centre and never cut.
    let rows = Rows::new(&fill, net.segments.len() * 2);
    let places: Vec<Place> = match &rows {
        Some(rows) => beside(rows),
        None => uses
            .iter()
            .map(|u| match u {
                0 => Place::Beyond,
                u if u % 2 == 1 => Place::Edge,
                _ => Place::Within,
            })
            .collect(),
    };
    // Regions over one another (#2982): their outlines run through the fill where they overlap,
    // wholly or in part, so the fill's own outline is the one aligned. Only regions whose boxes
    // meet can overlap, and not past the rows' budget: the union sweeps the whole fill.
    let merged = if rows.is_some() && boxes_meet(&regions) { merged_outline(net, &places, &fill, even_odd) } else { None };
    if merged.is_none() && places.iter().all(|p| *p == Place::Edge) {
        return None;
    }
    let part = |keep: &dyn Fn(Place) -> bool| -> VectorNetwork {
        let mut vertices = net.vertices.clone();
        for v in &mut vertices {
            v.radius = 0.0;
        }
        let segments = net.segments.iter().zip(&places).filter(|(_, p)| keep(**p)).map(|(s, _)| *s).collect();
        VectorNetwork { vertices, segments, regions: Vec::new() }
    };
    let w = props.weight;
    let centred = |net: &VectorNetwork, width: f64| {
        if net.segments.is_empty() {
            return BezPath::new();
        }
        let path = net.stroke_path();
        // A dynamic stroke wobbles each part as it is, without the points' own styles.
        if let Some(wobbled) = crate::dynamic::wobble(&path, props) {
            return crate::centred(&wobbled, None, None, width, props);
        }
        let styled = crate::points::Styled::new(net, props);
        let marks = props.brush.as_ref().and_then(|_| crate::brush::Marks::new(net));
        crate::centred(&path, styled.as_ref(), marks.as_ref(), width, props)
    };
    let op = if align == StrokeAlign::Inside { linesweeper::BinaryOp::Intersection } else { linesweeper::BinaryOp::Difference };
    let aligned = match &merged {
        Some(o) => centred(o, w * 2.0),
        None => centred(&part(&|p| matches!(p, Place::Edge | Place::Covered)), w * 2.0),
    };
    let edge = crate::clip(aligned, &fill, even_odd, op);
    // The other segments are stroked together, so a join between two of them stays a join.
    let others = centred(&part(&|p| matches!(p, Place::Within | Place::Beyond)), w);
    let lines = if align == StrokeAlign::Inside { trimmed(net, &places, &others, &fill, even_odd, &centred, props) } else { others };
    // One area without overlaps, as the even-odd rule the aligned strokes are filled by needs.
    let joined =
        crate::simplify(&lines).and_then(|lines| crate::binary_by(&edge, &lines, linesweeper::FillRule::EvenOdd, linesweeper::BinaryOp::Union));
    Some(joined.unwrap_or_else(|_| {
        let mut all = edge;
        all.extend(lines.elements().iter().copied());
        all
    }))
}

/// Whether two of `regions`' bounding boxes meet (touching counts), swept left to right.
pub(crate) fn boxes_meet(regions: &[Option<(BezPath, bool)>]) -> bool {
    use std::cmp::Reverse;
    // A number as an integer in the order `total_cmp` gives (-0 as 0).
    let ord = |v: f64| {
        let b = (v + 0.0).to_bits() as i64;
        b ^ (((b >> 63) as u64) >> 1) as i64
    };
    let mut boxes: Vec<Rect> = regions.iter().flatten().map(|(p, _)| p.bounding_box()).collect();
    boxes.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    // The boxes the sweep is in, bottom by top. None of them meet yet, so they are apart up and
    // down too: only the one with the last top above a new box's bottom can reach it.
    let mut open = std::collections::BTreeMap::new();
    let mut ends = std::collections::BinaryHeap::new();
    for b in boxes {
        while let Some(&Reverse((x1, y0))) = ends.peek() {
            if x1 >= ord(b.x0) {
                break;
            }
            ends.pop();
            open.remove(&y0);
        }
        if open.range(..=ord(b.y1)).next_back().is_some_and(|(_, y1)| *y1 >= b.y0) {
            return true;
        }
        open.insert(ord(b.y0), b.y1);
        ends.push(Reverse((ord(b.x1), ord(b.y0))));
    }
    false
}

/// The outline of `fill` as a network, when the network's regions overlap: a segment lies under
/// another region's fill, or the outline has a point that is none of the network's (where two
/// regions' edges cross: the outline keeps the others as they are). Its points take the joins of
/// the network's points they are, so a corner that stays on the outline keeps its own join.
fn merged_outline(net: &VectorNetwork, places: &[Place], fill: &BezPath, even_odd: bool) -> Option<VectorNetwork> {
    let mut merged = VectorNetwork::from_path(&crate::simplify_with_rule(fill, even_odd).ok()?);
    let key = |p: Point| ((p.x + 0.0).to_bits(), (p.y + 0.0).to_bits());
    // Points of several regions at one place: the one with a join of its own gives it.
    let mut joins = std::collections::HashMap::new();
    for v in &net.vertices {
        let join = joins.entry(key(v.point())).or_insert(None);
        if v.join.is_some() {
            *join = v.join;
        }
    }
    let mut crossed = places.contains(&Place::Covered);
    for v in &mut merged.vertices {
        match joins.get(&key(v.point())) {
            Some(join) => v.join = *join,
            None => crossed = true,
        }
    }
    crossed.then_some(merged)
}

/// `others` (the stroke of the segments that are not the outline) for an inside stroke: without
/// what shows past the outline where a line in the fill ends on it. Only that: a line may leave
/// the fill further on or run close to its edge, and another line's stroke there stays whole.
fn trimmed(
    net: &VectorNetwork,
    places: &[Place],
    others: &BezPath,
    fill: &BezPath,
    even_odd: bool,
    centred: &dyn Fn(&VectorNetwork, f64) -> BezPath,
    props: &StrokeProps,
) -> BezPath {
    let w = props.weight;
    let mut on_edge = vec![false; net.vertices.len()];
    for (s, _) in net.segments.iter().zip(places).filter(|(_, p)| **p == Place::Edge) {
        for v in [s.a, s.b] {
            if let Some(e) = on_edge.get_mut(v) {
                *e = true;
            }
        }
    }
    // The lines in the fill that end on the outline, and the points where they do.
    let ends_on = |s: &figcraft_doc::Segment| [s.a, s.b].into_iter().filter(|v| on_edge.get(*v) == Some(&true));
    let touches: Vec<bool> = net.segments.iter().zip(places).map(|(s, p)| *p == Place::Within && ends_on(s).next().is_some()).collect();
    if !touches.contains(&true) {
        return others.clone();
    }
    // As far as a cap or a mitre reaches from the point, at the widest the stroke gets (a width
    // profile or a brush makes it wider than its weight).
    let reach = props.max_weight().max(w) * props.miter_limit.clamp(2.0, 16.0) / 2.0;
    let mut around = BezPath::new();
    let mut seen = vec![false; net.vertices.len()];
    for (s, _) in net.segments.iter().zip(&touches).filter(|(_, t)| **t) {
        for v in ends_on(s) {
            if let (Some(p), Some(seen)) = (net.vertices.get(v), seen.get_mut(v))
                && !std::mem::replace(seen, true)
            {
                around.extend(Circle::new((p.x, p.y), reach).to_path(0.01));
            }
        }
    }
    let part = |keep: &dyn Fn(usize) -> bool| -> VectorNetwork {
        let mut vertices = net.vertices.clone();
        for v in &mut vertices {
            v.radius = 0.0;
        }
        let segments = net.segments.iter().enumerate().filter(|(i, _)| keep(*i)).map(|(_, s)| *s).collect();
        VectorNetwork { vertices, segments, regions: Vec::new() }
    };
    let touching = centred(&part(&|i| touches.get(i) == Some(&true)), w);
    let rest = centred(&part(&|i| touches.get(i) == Some(&false) && matches!(places.get(i), Some(Place::Within | Place::Beyond))), w);
    use linesweeper::BinaryOp::{Difference, Intersection};
    let past = if even_odd {
        crate::simplify(&touching).and_then(|s| crate::binary_by(&s, fill, linesweeper::FillRule::EvenOdd, Difference))
    } else {
        crate::binary(&touching, fill, Difference)
    };
    past.and_then(|past| crate::binary(&past, &around, Intersection))
        .and_then(|past| crate::binary(&past, &rest, Difference))
        .and_then(|past| crate::binary(others, &past, Difference))
        // Should that fail: the lines in the fill cut by it as the outline's stroke is, the others whole.
        .unwrap_or_else(|_| {
            let within = centred(&part(&|i| places.get(i) == Some(&Place::Within)), w);
            let mut lines = crate::clip(within, fill, even_odd, Intersection);
            lines.extend(centred(&part(&|i| places.get(i) == Some(&Place::Beyond)), w).elements().iter().copied());
            lines
        })
}
