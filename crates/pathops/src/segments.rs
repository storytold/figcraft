//! Stroke adjacent edges of the same style together. Cutting the layer's stroke into
//! colours after drawing it would still show the layer through a transparent edge.

use std::collections::HashMap;

use figcraft_doc::{Segment, SegmentStroke, StrokeAlign, StrokeCap, StrokeProps, VectorNetwork, WindingRule};
use figcraft_geom::BezPath;

struct Group {
    stroke: Option<SegmentStroke>,
    boundary: bool,
    width: f64,
    part: VectorNetwork,
    turns: BezPath,
    spans: Vec<[f64; 2]>,
}

/// Missing corners where a run continues in a different paint. The layer owns
/// the join when one edge inherits its paint. Otherwise use the narrower pen,
/// breaking ties by colour so reordering segments cannot change a corner.
fn join_groups(net: &VectorNetwork, props: &StrokeProps, groups: &mut [Group], v: usize, ends: [(usize, usize); 2], scale: f64) {
    let [(s1, g1), (s2, g2)] = ends;
    if g1 == g2 {
        return;
    }
    let (Some(a), Some(b), Some(vertex)) = (groups.get(g1), groups.get(g2), net.vertices.get(v)) else { return };
    let width = (a.width.min(b.width) * scale).min(crate::MAX_STROKE_WIDTH);
    if width <= 0.0 {
        return;
    }
    let order = |group: &Group| {
        let color = group.stroke.and_then(|s| s.color).map(|c| [c.r, c.g, c.b, c.a].map(f32::to_bits));
        (color.is_some(), group.width.to_bits(), color)
    };
    let owner = if order(a) <= order(b) { g1 } else { g2 };
    let join = vertex.join.unwrap_or(props.join);
    let miter = props.miter_limit.clamp(1.0, 100.0);
    if let Some(turn) = crate::points::turn(net, v, [s1, s2], width, f64::INFINITY, join, miter)
        && let Some(group) = groups.get_mut(owner)
    {
        group.turns.extend(turn.elements().iter().copied());
    }
}

#[derive(Default)]
struct Junction {
    degree: usize,
    first: Option<(usize, usize)>,
    mixed: bool,
    layer_cap: Option<StrokeCap>,
}

/// A split run can be traversed backwards when its first stored segment
/// points towards the cut. Pin asymmetric caps to the original endpoints.
/// The layer's arrows belong only to the first start and the last end.
fn layer_caps(
    net: &VectorNetwork,
    props: &StrokeProps,
    mut ends: Option<&mut [Junction]>,
    mut pen_at: impl FnMut(usize) -> Option<(usize, f64)>,
) -> HashMap<usize, BezPath> {
    let mut arrows = HashMap::<usize, BezPath>::new();
    if props.cap_start == props.cap_end && !props.cap_start.is_arrow() {
        return arrows;
    }
    let mut runs = net.stroke_path_runs().into_iter().filter(|r| !r.closed).peekable();
    let mut first = true;
    while let Some(run) = runs.next() {
        for (v, cap, outer, at_end) in [(run.start, props.cap_start, first, false), (run.end, props.cap_end, runs.peek().is_none(), true)] {
            // Dash fragments already have explicit band caps. Their extra
            // endpoints must not change which run owns the layer's arrows.
            if let Some(ends) = ends.as_deref_mut() {
                let Some(end) = ends.get_mut(v).filter(|e| e.degree == 1) else { continue };
                end.layer_cap = Some(if cap.is_arrow() { StrokeCap::None } else { cap });
            }
            // Only a point-owned arrow follows the width profile. Draw
            // the layer arrow once with the endpoint's full pen width.
            if outer
                && cap.is_arrow()
                && net.vertices.get(v).is_some_and(|p| p.cap.is_none())
                && let Some(&edge) = (if at_end { run.segments.last() } else { run.segments.first() })
                && let Some((group, width)) = pen_at(edge)
                && width > 0.0
                && let Some(head) = crate::arrowhead(&run.path, cap, width, at_end)
            {
                arrows.entry(group).or_default().extend(head);
            }
        }
        first = false;
    }
    arrows
}

/// Keep only the vertices a paint uses. A colour boundary suppresses the
/// cap on either side, but the original ends keep their own caps.
fn split_parts(net: &VectorNetwork, assigned: &[usize], ends: &[Junction], groups: &mut [Group], span: &impl Fn(usize) -> Option<[f64; 2]>) {
    let mut vertices = HashMap::new();
    for (i, (s, &index)) in net.segments.iter().zip(assigned).enumerate() {
        let Some(Group { part, spans, .. }) = groups.get_mut(index) else { continue };
        // Copy only points used by the group, once per group. Do not copy the whole
        // network for every colour in the file.
        let mut point = |v: usize| {
            let mut vertex = *net.vertices.get(v)?;
            Some(*vertices.entry((index, v)).or_insert_with(|| {
                vertex.radius = 0.0;
                // Do not add a cap at a colour change. At a junction where all
                // arms share a paint, keep the same end caps as the unsplit stroke.
                if let Some(end) = ends.get(v) {
                    vertex.cap = if end.mixed { Some(StrokeCap::None) } else { vertex.cap.or(end.layer_cap) };
                }
                part.vertices.push(vertex);
                part.vertices.len() - 1
            }))
        };
        if let (Some(a), Some(b)) = (point(s.a), point(s.b)) {
            part.segments.push(Segment { a, b, stroke: None, ..*s });
            if let Some(range) = span(i) {
                spans.push(range);
            }
        }
    }
}

fn variable_parts(groups: &[Group], pen: &mut StrokeProps) -> Option<Vec<BezPath>> {
    let mut budget = crate::width::SampleBudget::default();
    groups
        .iter()
        .map(|g| {
            if g.width == 0.0 || g.part.segments.is_empty() {
                return Some(BezPath::new());
            }
            pen.weight = g.width;
            crate::points::profiled_edges(&g.part, pen, &g.spans, &mut budget)
        })
        .collect()
}

/// Stroke areas grouped by the edge settings they use. `original` is the network with
/// rounded corners already drawn in, so splitting it here cannot change a corner.
pub fn segment_outlines(original: &VectorNetwork, props: &StrokeProps, layer_painted: bool) -> Vec<(Option<SegmentStroke>, BezPath)> {
    outlines(original, props, layer_painted, VectorNetwork::MAX_STROKE_CLIP_ELEMENTS)
}

fn outlines(original: &VectorNetwork, props: &StrokeProps, layer_painted: bool, clip_budget: usize) -> Vec<(Option<SegmentStroke>, BezPath)> {
    let aligned = !original.regions.is_empty() && props.align != StrokeAlign::Center;
    let fill = aligned.then(|| original.fill_path());
    let boundaries = fill.as_ref().map(|p| original.stroke_boundaries(p, props, layer_painted, clip_budget));
    // As in stroke_outline_of, wobble the whole path, then fit dashes along it.
    // A brush ignores dashes. Colour changes don't restart the wobble or dash phase.
    let wobbled = crate::dynamic::wobble_edges(original, props);
    let path = wobbled.as_ref().map_or(original, |(net, _)| net);
    let dashed = if props.dashes.is_empty() || props.brush.is_some() {
        None
    } else {
        crate::stroke_dashes(&path.stroke_path(), props).and_then(|pattern| crate::points::dashed_edges(path, props, &pattern))
    };
    let net = dashed.as_ref().map_or(path, |(net, _)| net);
    let mut groups = Vec::<Group>::new();
    let mut indices = HashMap::new();
    let mut assigned = Vec::with_capacity(net.segments.len());
    let mut ends: Vec<Junction> = net.vertices.iter().map(|_| Junction::default()).collect();
    // A band and the arrow on its original end use the same paint and clipping.
    let mut group_for = |edge: usize, s: &Segment, groups: &mut Vec<Group>| {
        let source = wobbled.as_ref().and_then(|(_, sources)| sources.get(edge)).copied().unwrap_or(edge);
        let boundary = boundaries.as_ref().and_then(|u| u.get(source)).copied().unwrap_or(false);
        let style = s.stroke.unwrap_or_default();
        *indices.entry((style.to_bits(), boundary)).or_insert_with(|| {
            let w = style.weight.unwrap_or(props.weight);
            let visible = style.color.map_or(layer_painted, |c| c.a > 0.0);
            let width = if visible && w.is_finite() && w > 0.0 { (if boundary { 2.0 * w } else { w }).min(crate::MAX_STROKE_WIDTH) } else { 0.0 };
            groups.push(Group { stroke: s.stroke, boundary, width, part: VectorNetwork::default(), turns: BezPath::new(), spans: Vec::new() });
            groups.len() - 1
        })
    };
    for (i, s) in net.segments.iter().enumerate() {
        let edge = dashed.as_ref().and_then(|(_, origins)| origins.get(i)).map_or(i, |o| o.edge);
        let index = group_for(edge, s, &mut groups);
        assigned.push(index);
        for v in [s.a, s.b] {
            if let Some(end) = ends.get_mut(v) {
                end.degree += 1;
                end.mixed |= end.first.get_or_insert((i, index)).1 != index;
            }
        }
    }

    let mut pen = props.clone();
    pen.align = StrokeAlign::Center;
    pen.dynamic = None;
    if wobbled.is_some() {
        pen.join = figcraft_doc::StrokeJoin::Round;
    }
    if props.brush.is_none() {
        [pen.cap_start, pen.cap_end] = props.band_caps();
    }
    pen.dashes.clear();

    // Each brush sees the original runs. In particular a scatter brush spaces
    // all its copies before assigning them to the edge under each centre.
    let mut areas = props.brush.as_ref().and_then(|_| {
        let widths: Vec<_> = groups.iter().map(|g| g.width).collect();
        crate::brush::edge_outlines(net, &pen, &assigned, &widths)
    });
    let mut arrows = HashMap::new();
    if areas.is_none() {
        let profile = pen.profile().filter(|_| pen.brush.is_none()).map(|p| p.sanitized());
        let solid = profile.as_ref().filter(|_| dashed.is_none()).and_then(|_| crate::points::profile_spans(net));
        let span = |i: usize| {
            profile.as_ref()?;
            dashed.as_ref().and_then(|(_, origins)| origins.get(i)).map(|o| o.span).or_else(|| solid.as_ref()?.get(i).copied())
        };
        arrows = layer_caps(path, props, dashed.is_none().then_some(ends.as_mut_slice()), |edge| {
            let i = group_for(edge, path.segments.get(edge)?, &mut groups);
            Some((i, groups.get(i)?.width))
        });
        split_parts(net, &assigned, &ends, &mut groups, &span);
        if profile.is_some() {
            areas = variable_parts(&groups, &mut pen);
        }
        let active = profile.as_ref().filter(|_| areas.is_some());
        for (i, (s, &index)) in net.segments.iter().zip(&assigned).enumerate() {
            for v in [s.a, s.b] {
                if let Some(Junction { degree: 2, mixed: true, first: Some(other), .. }) = ends.get(v)
                    && other.0 != i
                {
                    let scale = active.zip(span(i)).map_or(1.0, |(p, t)| p.scale_at(if v == s.a { t[0] } else { t[1] }));
                    join_groups(net, &pen, &mut groups, v, [*other, (i, index)], scale);
                }
            }
        }
    }
    // A measurement or sampling refusal falls back to bands for every group.
    pen.brush = None;
    pen.width_profile = None;
    let mut areas = areas.unwrap_or_default();
    let even_odd = original.regions.iter().any(|r| r.winding == WindingRule::EvenOdd);
    groups
        .into_iter()
        .enumerate()
        .filter(|(_, g)| g.width > 0.0)
        .map(|(i, Group { stroke, boundary, width, part, turns, .. })| {
            pen.weight = width;
            let mut area =
                areas.get_mut(i).map(std::mem::take).unwrap_or_else(|| crate::stroke_outline_of(&part.stroke_path(), &pen, false, Some(&part)));
            area.extend(turns.elements().iter().copied());
            if let Some(heads) = arrows.remove(&i) {
                area = crate::with_heads(area, heads, false);
            }
            if boundary && let Some(fill) = &fill {
                let op = if props.align == StrokeAlign::Inside { linesweeper::BinaryOp::Intersection } else { linesweeper::BinaryOp::Difference };
                area = crate::clip(area, fill, even_odd, op);
            }
            (stroke, area)
        })
        .collect()
}

#[test]
fn segment_stroke_limits_repeated_clips_over_the_whole_network() {
    use figcraft_geom::{Point, Shape};
    let mut net = VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(100.0, 100.0), Point::new(0.0, 100.0)], true);
    net.segments[0].stroke = Some(SegmentStroke { color: None, weight: Some(8.0) });
    let props = StrokeProps { align: StrokeAlign::Inside, weight: 4.0, ..Default::default() };
    // Enough to clip one group, too little for the two together. Both colours
    // stay visible at their own centred weights, regardless of iteration order.
    let parts = outlines(&net, &props, true, net.fill_path().elements().len());
    let hit = |x, y| parts.iter().any(|(_, p)| p.winding(Point::new(x, y)) != 0);
    assert!(hit(50.0, -3.0) && hit(50.0, 3.0) && !hit(50.0, 5.0));
    assert!(hit(-1.0, 50.0) && hit(1.0, 50.0) && !hit(3.0, 50.0));
    let ordinary = segment_outlines(&net, &props, true);
    assert!(ordinary.iter().any(|(_, p)| p.winding(Point::new(50.0, 7.0)) != 0));
    assert!(ordinary.iter().all(|(_, p)| p.winding(Point::new(50.0, -1.0)) == 0));
}
