//! A board connector's path reshaped by hand, saved as control points (the board extension's
//! `controlPoints`, from a `.jam`'s `connectorControlPoints`): each `{x, y}` on the page, with the
//! `axis` `{x, y}` of the run it lies on for an elbow. An elbow's points are the middles of its runs
//! between the first and the last, a curve's one point its middle and a straight line's points its
//! bends, as the `.jam` export writes them. The connector keeps that path, and its line is drawn
//! along it.

use figcraft_doc::geom::{Affine, BezPath, Point};
use figcraft_doc::{ConnectorPath, Document, End, MAX_RUNS, NodeId, NodeKind, RouteEnd, Routing, VectorNetwork};
use serde_json::Value;

use super::props::{MAX_COORD, list, num};

/// How far (in page units) the line the file drew may be from an elbow's saved path for that path
/// to be the one it drew.
const SAME_LINE: f64 = 0.5;

/// One saved control point: where it is on the page, and its run's axis (an elbow's).
#[derive(Clone, Copy, Debug)]
pub(crate) struct Control {
    pub at: Point,
    pub axis: Option<(f64, f64)>,
}

/// Where connector end `e` is now: a free point, or the box (on the page) of the layer it joins
/// with its side, and the point on it when it was put there by hand.
pub(crate) fn route_end(doc: &Document, e: &End) -> Option<RouteEnd> {
    match e {
        End::Point { x, y } => Some(RouteEnd::Point(Point::new(*x, *y))),
        End::Node { node, side, at } => doc.world_bounds(*node).map(|b| match at {
            Some([x, y]) => RouteEnd::On(b, *side, Point::new(b.x0 + x * b.width(), b.y0 + y * b.height())),
            None => RouteEnd::Box(b, *side),
        }),
    }
}

/// The control points of board JSON `b`; `None` without any, or with one that isn't a finite
/// point on the canvas, or more than a path can have.
pub(crate) fn controls(b: &Value) -> Option<Vec<Control>> {
    let points = list(b, "controlPoints");
    if points.is_empty() || points.len() + 2 > MAX_RUNS {
        return None;
    }
    let on_canvas = |v: f64| v.is_finite() && v.abs() <= MAX_COORD;
    points
        .iter()
        .map(|p| {
            let at = Point::new(num(p, "x")?, num(p, "y")?);
            let axis = p.get("axis").and_then(|a| Some((num(a, "x")?, num(a, "y")?))).filter(|(x, y)| x.is_finite() && y.is_finite());
            (on_canvas(at.x) && on_canvas(at.y)).then_some(Control { at, axis })
        })
        .collect()
}

/// Whether axis `(x, y)` runs across (`Some(true)`), up or down (`Some(false)`), or neither.
fn across(axis: (f64, f64)) -> Option<bool> {
    let (x, y) = (axis.0.abs(), axis.1.abs());
    if x > 0.0 && y <= x * 1e-6 {
        Some(true)
    } else if y > 0.0 && x <= y * 1e-6 {
        Some(false)
    } else {
        None
    }
}

/// The path between ends `from` and `to` that `points` save for a connector of style `routing`;
/// `None` when they don't make one (an elbow's runs must alternate across and up or down).
pub(crate) fn saved_path(from: RouteEnd, to: RouteEnd, routing: Routing, points: &[Control]) -> Option<ConnectorPath> {
    match routing {
        Routing::Elbow => {
            let runs: Vec<bool> = points.iter().map(|c| across(c.axis?)).collect::<Option<_>>()?;
            if runs.windows(2).any(|w| w[0] == w[1]) {
                return None;
            }
            let (p0, p1) = figcraft_doc::attach_points(from, to);
            let mid = p0.midpoint(p1);
            let at = points.iter().zip(&runs).map(|(c, a)| if *a { c.at.y - mid.y } else { c.at.x - mid.x }).collect();
            Some(ConnectorPath::Runs { across: !runs[0], at })
        }
        Routing::Curved => match points {
            [c] => figcraft_doc::reshaped(from, to, routing, None, 0, c.at),
            _ => None,
        },
        // Each bend added after the ones before it.
        Routing::Straight => points
            .iter()
            .enumerate()
            .try_fold(None, |path, (k, c)| figcraft_doc::reshaped(from, to, routing, path.as_ref(), 2 * k, c.at).map(Some))?,
    }
}

/// The page points connector line `id` is drawn through (its network's vertices, in order).
fn drawn(doc: &Document, id: NodeId) -> Option<Vec<Point>> {
    let NodeKind::Vector { network } = &doc.node(id)?.kind else { return None };
    let w = doc.world_transform(id);
    Some(network.vertices.iter().map(|v| w * v.point()).collect())
}

/// Give connector `id` the path its control points save, and draw its line along it. An elbow's
/// path is kept only when it is the one the file's line was drawn along (a saved path that doesn't
/// fit the connector's sides was routed afresh instead), and its line stays as drawn. Returns
/// whether its line was drawn again (its label then goes to the new line's middle, [`centre_label`]).
pub(crate) fn apply(doc: &mut Document, id: NodeId, points: &[Control]) -> bool {
    let Some(figcraft_doc::BoardItem::Connector(c)) = doc.node(id).and_then(|n| n.board.clone()) else { return false };
    let Some((from, to)) = route_end(doc, &c.from).zip(route_end(doc, &c.to)) else { return false };
    let Some(path) = saved_path(from, to, c.routing, points) else { return false };
    let Some(pts) = figcraft_doc::route_along(from, to, c.routing, Some(&path)) else { return false };
    if c.routing == Routing::Elbow {
        let same = drawn(doc, id).is_some_and(|line| line.len() == pts.len() && line.iter().zip(&pts).all(|(a, b)| (*a - *b).hypot() <= SAME_LINE));
        if !same {
            return false;
        }
    } else if !place(doc, id, &pts, c.routing) {
        return false;
    }
    if let Some(figcraft_doc::BoardItem::Connector(c)) = doc.node_mut(id).and_then(|n| n.board.as_mut()) {
        c.path = Some(path);
    }
    c.routing != Routing::Elbow
}

/// Move label `label` (a layer beside connector `connector`) so its middle is on the middle of the
/// connector's line by length, as the editor places a label.
pub(crate) fn centre_label(doc: &mut Document, label: NodeId, connector: NodeId) {
    let Some(n) = doc.node(connector) else { return };
    let NodeKind::Vector { network } = &n.kind else { return };
    let mut pts: Vec<Point> = Vec::new();
    figcraft_doc::geom::kurbo::flatten(network.stroke_path().iter(), 0.25, |el| {
        if let figcraft_doc::geom::kurbo::PathEl::MoveTo(p) | figcraft_doc::geom::kurbo::PathEl::LineTo(p) = el {
            pts.push(n.transform * p);
        }
    });
    let mut left = pts.windows(2).map(|w| (w[1] - w[0]).hypot()).sum::<f64>() / 2.0;
    let mut mid = pts.first().copied();
    for w in pts.windows(2) {
        let len = (w[1] - w[0]).hypot();
        if len >= left && len > 0.0 {
            mid = Some(w[0].lerp(w[1], left / len));
            break;
        }
        left -= len;
    }
    let Some(mid) = mid.filter(|m| m.x.is_finite() && m.y.is_finite()) else { return };
    if let Some(l) = doc.node_mut(label) {
        let centre = l.transform * Point::new(l.width / 2.0, l.height / 2.0);
        l.transform = Affine::translate(mid - centre) * l.transform;
    }
}

/// Draw connector line `id` through page points `pts` (a curve's are its ends and its two control
/// points): its network, place and size in its parent's space, as the editor draws a route.
fn place(doc: &mut Document, id: NodeId, pts: &[Point], routing: Routing) -> bool {
    let Some(n) = doc.node(id) else { return false };
    let to_parent = n.parent.map_or(Affine::IDENTITY, |p| doc.world_transform(p)).inverse();
    let mut path = BezPath::new();
    match (routing, pts) {
        (Routing::Curved, [p0, c0, c1, p1]) => {
            path.move_to(*p0);
            path.curve_to(*c0, *c1, *p1);
        }
        _ => {
            for (i, p) in pts.iter().enumerate() {
                if i == 0 { path.move_to(*p) } else { path.line_to(*p) }
            }
        }
    }
    let local = to_parent * path;
    let b = figcraft_doc::geom::Shape::bounding_box(&local);
    if ![b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite()) {
        return false;
    }
    let rel = Affine::translate((-b.x0, -b.y0)) * local;
    let network = match routing {
        Routing::Curved => VectorNetwork::from_path(&rel),
        _ => VectorNetwork::from_points(&rel.elements().iter().filter_map(figcraft_doc::geom::kurbo::PathEl::end_point).collect::<Vec<_>>(), false),
    };
    let Some(n) = doc.node_mut(id) else { return false };
    n.kind = NodeKind::Vector { network: network.into() };
    n.transform = Affine::translate((b.x0, b.y0));
    (n.width, n.height) = (b.width(), b.height());
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::Side;
    use figcraft_doc::geom::Rect;
    use serde_json::json;

    fn ends() -> (RouteEnd, RouteEnd) {
        (RouteEnd::Box(Rect::new(0.0, 0.0, 100.0, 100.0), Side::Bottom), RouteEnd::Box(Rect::new(400.0, 300.0, 500.0, 400.0), Side::Left))
    }

    fn at(x: f64, y: f64, axis: Option<(f64, f64)>) -> Control {
        Control { at: Point::new(x, y), axis }
    }

    #[test]
    fn control_points_make_the_path_they_save() {
        let (from, to) = ends();
        // An elbow's runs between its first and last: across at y 200, then down at x 372, each
        // from the middle of the ends (223, 227).
        let runs = saved_path(from, to, Routing::Elbow, &[at(211.0, 200.0, Some((1.0, 0.0))), at(372.0, 300.0, Some((0.0, -1.0)))]);
        assert_eq!(runs, Some(ConnectorPath::Runs { across: false, at: vec![-27.0, 149.0] }));
        let pts = figcraft_doc::route_along(from, to, Routing::Elbow, runs.as_ref()).unwrap();
        assert_eq!(
            pts.iter().map(|p| (p.x, p.y)).collect::<Vec<_>>(),
            [(50.0, 104.0), (50.0, 200.0), (372.0, 200.0), (372.0, 350.0), (396.0, 350.0)]
        );
        // A curve's middle, and a straight line's bends, each where the line now runs.
        let Some(bow) = saved_path(from, to, Routing::Curved, &[at(400.0, 0.0, None)]) else { panic!() };
        let pts = figcraft_doc::route_along(from, to, Routing::Curved, Some(&bow)).unwrap();
        let (_, middle) = figcraft_doc::path_handles(&pts, Routing::Curved)[0];
        assert!((middle - Point::new(400.0, 0.0)).hypot() < 1e-6, "{middle:?}");
        let Some(bends) = saved_path(from, to, Routing::Straight, &[at(-50.0, 200.0, None), at(300.0, 500.0, None)]) else { panic!() };
        let pts = figcraft_doc::route_along(from, to, Routing::Straight, Some(&bends)).unwrap();
        assert_eq!(pts[1..3].iter().map(|p| (p.x, p.y)).collect::<Vec<_>>(), [(-50.0, 200.0), (300.0, 500.0)]);
    }

    #[test]
    fn control_points_that_dont_make_a_path_are_left_out() {
        let (from, to) = ends();
        let across = Some((1.0, 0.0));
        for (routing, points) in [
            // An elbow's runs that don't turn, one off both axes, or without one.
            (Routing::Elbow, vec![at(0.0, 200.0, across), at(0.0, 250.0, across)]),
            (Routing::Elbow, vec![at(0.0, 200.0, Some((1.0, 1.0)))]),
            (Routing::Elbow, vec![at(0.0, 200.0, None)]),
            // A curve has one middle.
            (Routing::Curved, vec![at(0.0, 0.0, None), at(1.0, 1.0, None)]),
        ] {
            assert_eq!(saved_path(from, to, routing, &points), None, "{routing:?} {points:?}");
        }
        // Points that aren't finite, off the canvas or too many, or none at all.
        for b in [
            json!({"controlPoints": [{"x": 1.0, "y": "no"}]}),
            json!({"controlPoints": [{"x": 1e300, "y": 0.0}]}),
            json!({"controlPoints": vec![json!({"x": 0.0, "y": 0.0}); MAX_RUNS]}),
            json!({"controlPoints": []}),
            json!({}),
        ] {
            assert!(controls(&b).is_none(), "{b}");
        }
        let kept = controls(&json!({"controlPoints": [{"x": 1.0, "y": 2.0, "axis": {"x": 0.0, "y": 1.0}}, {"x": 3.0, "y": 4.0}]})).unwrap();
        assert_eq!((kept[0].at, kept[0].axis, kept[1].axis), (Point::new(1.0, 2.0), Some((0.0, 1.0)), None));
    }
}
