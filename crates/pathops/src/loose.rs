//! Inside and outside strokes of a vector network that has more segments than its filled
//! outline: a line drawn across the fill, an edge two regions share, a tail that leaves the
//! shape. Only the outline has an inside and an outside. Its stroke is aligned as asked for; the
//! other segments are stroked on their centre at the same weight, so every line of the network
//! reads equally thick.

use figcraft_doc::{Segment, StrokeAlign, StrokeProps, VectorNetwork, WindingRule};
use figcraft_geom::kurbo::{BezPath, ParamCurve as _, Point, Shape as _};

/// Where a segment lies relative to the network's fill.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// On the fill's outline: in the loops of the regions an odd number of times.
    Edge,
    /// Inside the fill: shared by regions, or a line across one.
    Within,
    /// Outside the fill.
    Beyond,
}

/// The stroke of `net` aligned `align` (Inside or Outside) at `props`' weight, or `None` when every
/// segment is on the fill's outline (the plain clip does it).
pub(crate) fn outline(net: &VectorNetwork, props: &StrokeProps, align: StrokeAlign) -> Option<BezPath> {
    if loop_uses(net).iter().all(|u| u % 2 == 1) {
        return None;
    }
    // Rounded points are drawn in on the whole network: a part of it would round other points.
    let rounded = net.rounded();
    let net = rounded.as_ref().unwrap_or(net);
    let uses = loop_uses(net);
    let fill = net.fill_path();
    let even_odd = net.regions.iter().any(|r| r.winding == WindingRule::EvenOdd);
    let filled = |p: Point| {
        let w = fill.winding(p);
        if even_odd { w % 2 != 0 } else { w != 0 }
    };
    let part = |keep: &dyn Fn(Place) -> bool| -> VectorNetwork {
        let mut vertices = net.vertices.clone();
        for v in &mut vertices {
            v.radius = 0.0;
        }
        let segments = net
            .segments
            .iter()
            .zip(&uses)
            .filter(|(s, u)| {
                let place = match **u {
                    0 if middle(net, s).is_some_and(&filled) => Place::Within,
                    0 => Place::Beyond,
                    u if u % 2 == 1 => Place::Edge,
                    _ => Place::Within,
                };
                keep(place)
            })
            .map(|(s, _)| *s)
            .collect();
        VectorNetwork { vertices, segments, regions: Vec::new() }
    };
    let w = props.weight;
    let centred = |net: &VectorNetwork, width: f64| {
        if net.segments.is_empty() {
            return BezPath::new();
        }
        let styled = crate::points::Styled::new(net, props);
        crate::centred(&net.stroke_path(), styled.as_ref(), width, props)
    };
    let op = if align == StrokeAlign::Inside { linesweeper::BinaryOp::Intersection } else { linesweeper::BinaryOp::Difference };
    let edge = crate::clip(centred(&part(&|p| p == Place::Edge), w * 2.0), &fill, even_odd, op);
    // The ends of a line across the fill meet the outline: an inside stroke must not show past it.
    let lines = if align == StrokeAlign::Inside {
        let mut lines = crate::clip(centred(&part(&|p| p == Place::Within), w), &fill, even_odd, linesweeper::BinaryOp::Intersection);
        lines.extend(centred(&part(&|p| p == Place::Beyond), w).elements().iter().copied());
        lines
    } else {
        centred(&part(&|p| p != Place::Edge), w)
    };
    // One area without overlaps, as the even-odd rule the aligned strokes are filled by needs.
    let joined =
        crate::simplify(&lines).and_then(|lines| crate::binary_by(&edge, &lines, linesweeper::FillRule::EvenOdd, linesweeper::BinaryOp::Union));
    Some(joined.unwrap_or_else(|_| {
        let mut all = edge;
        all.extend(lines.elements().iter().copied());
        all
    }))
}

/// How often each segment is in the loops of the regions.
fn loop_uses(net: &VectorNetwork) -> Vec<usize> {
    let mut uses = vec![0usize; net.segments.len()];
    for lp in net.regions.iter().flat_map(|r| &r.loops) {
        for i in lp {
            if let Some(u) = uses.get_mut(*i) {
                *u += 1;
            }
        }
    }
    uses
}

/// The middle of segment `s`.
fn middle(net: &VectorNetwork, s: &Segment) -> Option<Point> {
    let one = VectorNetwork { vertices: net.vertices.clone(), segments: vec![*s], regions: Vec::new() };
    one.stroke_path().segments().next().map(|seg| seg.eval(0.5))
}
