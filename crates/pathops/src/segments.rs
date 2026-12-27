//! Stroke adjacent edges of the same style together. Cutting the layer's stroke into
//! colours after drawing it would still show the layer through a transparent edge.

use std::collections::HashMap;

use figcraft_doc::{Segment, SegmentStroke, StrokeAlign, StrokeCap, StrokeProps, VectorNetwork, WindingRule};
use figcraft_geom::BezPath;

/// Stroke areas grouped by the edge settings they use. `net` is the network with
/// rounded corners already drawn in, so splitting it here cannot change a corner.
pub fn segment_outlines(net: &VectorNetwork, props: &StrokeProps) -> Vec<(Option<SegmentStroke>, BezPath)> {
    let aligned = !net.regions.is_empty() && props.align != StrokeAlign::Center;
    let uses = aligned.then(|| crate::loose::loop_uses(net));
    let mut groups = Vec::<(Option<SegmentStroke>, bool, VectorNetwork)>::new();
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
    for (i, s) in net.segments.iter().enumerate() {
        // Only a boundary has an inside and an outside. A line through the fill
        // or an edge shared between two regions stays centred.
        let boundary = uses.as_ref().and_then(|u| u.get(i)).is_some_and(|count| count % 2 == 1);
        let style = s.stroke.unwrap_or_default();
        let ink = style.color.map(|c| [c.r, c.g, c.b, c.a].map(f32::to_bits));
        let key = (ink, style.weight.map(f64::to_bits), boundary);
        let index = *indices.entry(key).or_insert_with(|| {
            groups.push((s.stroke, boundary, VectorNetwork::default()));
            groups.len() - 1
        });
        let Some((_, _, part)) = groups.get_mut(index) else { continue };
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
    let fill = aligned.then(|| net.fill_path());
    let even_odd = net.regions.iter().any(|r| r.winding == WindingRule::EvenOdd);
    let mut pen = props.clone();
    pen.align = StrokeAlign::Center;
    groups
        .into_iter()
        .map(|(style, boundary, part)| {
            let w = style.and_then(|s| s.weight).unwrap_or(props.weight);
            pen.weight = if boundary { w * 2.0 } else { w };
            let mut area = crate::stroke_outline_of(&part.stroke_path(), &pen, false, Some(&part));
            if boundary && let Some(fill) = &fill {
                let op = if props.align == StrokeAlign::Inside { linesweeper::BinaryOp::Intersection } else { linesweeper::BinaryOp::Difference };
                area = crate::clip(area, fill, even_odd, op);
            }
            (style, area)
        })
        .collect()
}
