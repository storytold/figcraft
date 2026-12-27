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
}

/// Missing corners where a run continues in a different paint. The layer owns
/// the join when one edge inherits its paint. Otherwise use the narrower pen,
/// breaking ties by colour so reordering segments cannot change a corner.
fn join_groups(net: &VectorNetwork, props: &StrokeProps, groups: &mut [Group], v: usize, ends: [(usize, usize); 2]) {
    let [(s1, g1), (s2, g2)] = ends;
    if g1 == g2 {
        return;
    }
    let (Some(a), Some(b), Some(vertex)) = (groups.get(g1), groups.get(g2), net.vertices.get(v)) else { return };
    let width = a.width.min(b.width);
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

/// Stroke areas grouped by the edge settings they use. `original` is the network with
/// rounded corners already drawn in, so splitting it here cannot change a corner.
pub fn segment_outlines(original: &VectorNetwork, props: &StrokeProps, layer_painted: bool) -> Vec<(Option<SegmentStroke>, BezPath)> {
    let aligned = !original.regions.is_empty() && props.align != StrokeAlign::Center;
    let uses = aligned.then(|| original.loop_uses());
    let dashed = if props.dashes.is_empty() {
        None
    } else {
        crate::stroke_dashes(&original.stroke_path(), props).and_then(|pattern| crate::points::dashed_edges(original, props, &pattern))
    };
    let net = dashed.as_ref().map_or(original, |(net, _)| net);
    let mut groups = Vec::<Group>::new();
    let mut indices = HashMap::new();
    let mut vertices = HashMap::new();
    let mut degrees = vec![0usize; net.vertices.len()];
    for s in &net.segments {
        for v in [s.a, s.b] {
            if let Some(d) = degrees.get_mut(v) {
                *d += 1;
            }
        }
    }
    let mut previous = vec![None; net.vertices.len()];
    for (i, s) in net.segments.iter().enumerate() {
        // Only a boundary has an inside and an outside. A line through the fill
        // or an edge shared between two regions stays centred.
        let source = dashed.as_ref().and_then(|(_, origins)| origins.get(i)).copied().unwrap_or(i);
        let boundary = uses.as_ref().and_then(|u| u.get(source)).is_some_and(|count| count % 2 == 1);
        let style = s.stroke.unwrap_or_default();
        let ink = style.color.map(|c| [c.r, c.g, c.b, c.a].map(f32::to_bits));
        let key = (ink, style.weight.map(f64::to_bits), boundary);
        let index = *indices.entry(key).or_insert_with(|| {
            let w = style.weight.unwrap_or(props.weight);
            let visible = style.color.map_or(layer_painted, |c| c.a > 0.0);
            let width = if visible && w.is_finite() && w > 0.0 { (if boundary { 2.0 * w } else { w }).min(crate::MAX_STROKE_WIDTH) } else { 0.0 };
            groups.push(Group { stroke: s.stroke, boundary, width, part: VectorNetwork::default(), turns: BezPath::new() });
            groups.len() - 1
        });
        for v in [s.a, s.b] {
            if degrees.get(v) == Some(&2)
                && let Some(end) = previous.get_mut(v)
                && let Some(other) = end.replace((i, index))
            {
                join_groups(net, props, &mut groups, v, [other, (i, index)]);
            }
        }
        let Some(Group { part, .. }) = groups.get_mut(index) else { continue };
        // Copy only points used by the group, once per group. Do not copy the whole
        // network for every colour in the file.
        let mut point = |v: usize| {
            let mut vertex = *net.vertices.get(v)?;
            Some(*vertices.entry((index, v)).or_insert_with(|| {
                vertex.radius = 0.0;
                // A colour change is not the end of the line. In particular it must
                // not acquire the layer's arrowhead.
                if degrees.get(v).copied().unwrap_or(0) > 1 {
                    vertex.cap = Some(StrokeCap::None);
                }
                part.vertices.push(vertex);
                part.vertices.len() - 1
            }))
        };
        if let (Some(a), Some(b)) = (point(s.a), point(s.b)) {
            part.segments.push(Segment { a, b, stroke: None, ..*s });
        }
    }
    let fill = aligned.then(|| original.fill_path());
    let even_odd = original.regions.iter().any(|r| r.winding == WindingRule::EvenOdd);
    let mut pen = props.clone();
    pen.align = StrokeAlign::Center;
    // The full line has already been dashed (or exceeded the dash budget).
    // A group must never start a fresh dash pattern at a colour change.
    if !props.dashes.is_empty() {
        [pen.cap_start, pen.cap_end] = props.band_caps();
        pen.dashes.clear();
    }
    groups
        .into_iter()
        .filter(|g| g.width > 0.0)
        .map(|Group { stroke, boundary, width, part, turns }| {
            pen.weight = width;
            let mut area = crate::stroke_outline_of(&part.stroke_path(), &pen, false, Some(&part));
            area.extend(turns.elements().iter().copied());
            if boundary && let Some(fill) = &fill {
                let op = if props.align == StrokeAlign::Inside { linesweeper::BinaryOp::Intersection } else { linesweeper::BinaryOp::Difference };
                area = crate::clip(area, fill, even_odd, op);
            }
            (stroke, area)
        })
        .collect()
}
