//! A whiteboard's connectors in a `.jam` (#147): one connector record each, as the `.jam` import
//! reads them ([`super::super::map`]): each end attached to the layer it joins (`endpointNodeID`,
//! by the side it leaves from as its `magnet`, or where it was put on the layer) or a free point in
//! the connector's parent's space; the line style; the start and end caps; the stroke's paints,
//! weight and dashes; a path reshaped by hand as `connectorControlPoints`; and its label as the
//! record's text, so the label's own layer isn't written. What the format has no word for (a
//! reversed triangle cap, the side an end placed by hand leaves by) is kept as plugin data that
//! FigCraft's import reads back.

use figcraft_doc::geom::{Affine, Point};
use figcraft_doc::{BoardItem, Connector, ConnectorPath, End, Node, NodeKind, RouteEnd, Routing, Side, StrokeCap};

use super::{Exporter, Fields, Kv, arr, cap_name, e, o, s, xy};
use crate::fig::map::CONNECTOR_STASH;
use crate::rest::connector_path::{Control, route_end};

/// The fields of a connector's own record a vector layer has but a connector doesn't (it has no
/// fill, and its outline is routed from its ends).
const NOT_ON_A_CONNECTOR: [&str; 8] = [
    "fillPaints",
    "cornerRadius",
    "cornerSmoothing",
    "rectangleCornerRadiiIndependent",
    "rectangleTopLeftCornerRadius",
    "rectangleTopRightCornerRadius",
    "rectangleBottomRightCornerRadius",
    "rectangleBottomLeftCornerRadius",
];

/// The fields of a label's text the connector's record carries: its characters and their style.
const LABEL_TEXT: [&str; 10] =
    ["textData", "fillPaints", "fontName", "fontSize", "lineHeight", "letterSpacing", "textCase", "textDecoration", "fontVariations", "fontVersion"];

/// The format's name of the side an end leaves by.
fn magnet(side: Side) -> &'static str {
    match side {
        Side::Auto => "AUTO",
        Side::Top => "TOP",
        Side::Right => "RIGHT",
        Side::Bottom => "BOTTOM",
        Side::Left => "LEFT",
    }
}

fn line_style(r: Routing) -> &'static str {
    match r {
        Routing::Straight => "STRAIGHT",
        Routing::Elbow => "ELBOWED",
        Routing::Curved => "CURVED",
    }
}

impl<'d> Exporter<'d> {
    /// The label of connector `c` its record carries as its text, and the label's text: the first
    /// label beside it, when it is a frame holding only a text (anything else in it would be lost,
    /// so that label is written as its plain layers).
    fn carried_label(&self, c: &Node) -> Option<(&'d Node, &'d Node)> {
        let doc = self.doc;
        if !matches!((&c.kind, &c.board), (NodeKind::Vector { .. }, Some(BoardItem::Connector(_)))) {
            return None;
        }
        let parent = doc.node(c.parent?)?;
        let label = parent.children.iter().filter_map(|k| doc.node(*k)).find(|k| k.board == Some(BoardItem::Label { connector: c.id }))?;
        let [text] = label.children.as_slice() else { return None };
        let text = doc.node(*text)?;
        (matches!(label.kind, NodeKind::Frame) && matches!(text.kind, NodeKind::Text(_))).then_some((label, text))
    }

    /// Whether layer `n` is a connector's label that its connector's record carries: it isn't
    /// written as a layer of its own.
    pub(super) fn is_carried_label(&self, n: &Node) -> bool {
        let Some(BoardItem::Label { connector }) = n.board else { return false };
        self.doc.node(connector).and_then(|c| self.carried_label(c)).is_some_and(|(l, _)| l.id == n.id)
    }

    /// Connector `n` (whose parent is `parent`) as the whiteboard's connector record, in `f`.
    /// `None` when it isn't a line (it is then written as its layer, with a warning).
    pub(super) fn connector_record(&mut self, n: &Node, parent: Option<&Node>, c: &Connector, f: &mut Fields) -> Option<bool> {
        if !matches!(n.kind, NodeKind::Vector { .. }) {
            return None;
        }
        let doc = self.doc;
        let to_parent = parent.map_or(Affine::IDENTITY, |p| doc.world_transform(p.id)).inverse();
        let ends = route_end(doc, &c.from).zip(route_end(doc, &c.to));
        f.extend([("type", e("CONNECTOR")), ("name", Kv::Str(n.name.clone()))]);
        let mut own = Fields::new();
        // A reversed triangle is written as the format's triangle and kept for FigCraft below, so
        // it isn't lost (and needs no warning).
        let reversed = [n.stroke.cap_start, n.stroke.cap_end].map(|cap| cap == StrokeCap::ReversedTriangle);
        if reversed.contains(&true) {
            let mut shown = n.clone();
            let st = &mut shown.stroke;
            for cap in [&mut st.cap_start, &mut st.cap_end] {
                if *cap == StrokeCap::ReversedTriangle {
                    *cap = StrokeCap::TriangleArrow;
                }
            }
            self.common(&shown, parent, &mut own);
        } else {
            self.common(n, parent, &mut own);
        }
        f.extend(own.into_iter().filter(|(k, _)| !NOT_ON_A_CONNECTOR.contains(k)));
        // A branch's label keeps its own visibility, as it is with its map unfolded: the record's is
        // the branch's, and a fold hides both.
        let label_shown = c.branch.then(|| self.carried_label(n).map(|(l, _)| l.visible || self.mind.fold_hidden.contains(&l.id))).flatten();
        if let Some(kept) = kept_for_figcraft(c, reversed, self.mind.branches.contains(&n.id), label_shown) {
            let entry = o(vec![("pluginID", s(CONNECTOR_STASH.0)), ("value", s(&kept)), ("key", s(CONNECTOR_STASH.1))]);
            match f.iter_mut().find(|(k, _)| *k == "pluginData") {
                Some((_, Kv::Array(list))) => list.push(entry),
                _ => f.push(("pluginData", arr(vec![entry]))),
            }
        }
        let attached = ends.map(|(a, b)| figcraft_doc::attach_points(a, b));
        for (key, end, i) in [("connectorStart", &c.from, 0), ("connectorEnd", &c.to, 1)] {
            let route = ends.map(|(a, b)| if i == 0 { a } else { b });
            let point = attached.map(|(a, b)| if i == 0 { a } else { b });
            if let Some(v) = self.endpoint(n, end, route, point, to_parent) {
                f.push((key, v));
            }
        }
        f.extend([
            ("connectorStartCap", e(cap_name(n.stroke.cap_start))),
            ("connectorEndCap", e(cap_name(n.stroke.cap_end))),
            ("connectorLineStyle", e(line_style(c.routing))),
        ]);
        if let Some(points) = ends.and_then(|(a, b)| control_points(a, b, c)).filter(|p| !p.is_empty()) {
            // In the parent's space, like the free ends: its axis turned with it.
            let point = |c: Control| {
                let p = to_parent * c.at;
                let mut v = vec![("position", xy(p.x, p.y))];
                v.extend(c.axis.map(|(x, y)| to_parent * Point::new(x, y) - to_parent * Point::ZERO).map(|a| ("axis", xy(a.x, a.y))));
                o(v)
            };
            f.push(("connectorControlPoints", arr(points.into_iter().map(point).collect())));
        }
        if let Some((_, text)) = self.carried_label(n) {
            let mut t = Fields::new();
            self.layer(text, Some(n), &mut t, true);
            f.extend(t.into_iter().filter(|(k, _)| LABEL_TEXT.contains(k)));
        }
        Some(false)
    }

    /// End `end` of connector `n` as a connector endpoint: the layer it joins with its magnet (the
    /// side it leaves by) and where on the layer it is (`relativePosition`, fractions of the
    /// layer's box), or a free point in the connector's parent's space. `route` and `point` are
    /// where it is and attaches now. A layer that isn't written leaves the end free where it is.
    fn endpoint(&mut self, n: &Node, end: &End, route: Option<RouteEnd>, point: Option<Point>, to_parent: Affine) -> Option<Kv<'static>> {
        let free = |p: Point| {
            let p = to_parent * p;
            o(vec![("position", xy(p.x, p.y))])
        };
        let End::Node { node, side, at } = end else {
            let End::Point { x, y } = end else { return None };
            return Some(free(Point::new(*x, *y)));
        };
        let joined = self.doc.node(*node).filter(|j| !self.is_carried_label(j)).and_then(|_| self.guid_of(*node));
        let Some(target) = joined else {
            self.warn(&format!(
                "{} joins a layer that wasn't written, so that end was written as a free point",
                super::board::named("board connector", n)
            ));
            return point.map(free);
        };
        let mut v = vec![("endpointNodeID", target)];
        match (at, route) {
            // Put on the layer by hand: where it is, without a magnet.
            (Some([x, y]), _) => v.extend([("magnet", e("NONE")), ("relativePosition", xy(*x, *y))]),
            (None, Some(RouteEnd::Box(b, _))) => {
                v.push(("magnet", e(magnet(*side))));
                // Where it attaches now, for readers that place an end by it.
                if let Some(p) = point.filter(|_| b.width() > 0.0 && b.height() > 0.0) {
                    v.push(("relativePosition", xy((p.x - b.x0) / b.width(), (p.y - b.y0) / b.height())));
                }
            }
            _ => v.push(("magnet", e(magnet(*side)))),
        }
        Some(o(v))
    }
}

/// What connector `c` has that the format can't say, as plugin data for FigCraft
/// ([`CONNECTOR_STASH`]): which caps (start, end) are reversed triangles (`reversed`), and the side
/// an end placed on its layer by hand leaves by (the format's magnet is the side's middle, so such
/// an end is written without one). The branch a mind map's tree takes for its node is marked
/// (`tree_branch`, `branch`); a mind map's branch keeps its label's own visibility (`labelVisible`,
/// from `label_shown`). `None` when there's nothing to keep.
fn kept_for_figcraft(c: &Connector, reversed: [bool; 2], tree_branch: bool, label_shown: Option<bool>) -> Option<String> {
    let mut kept = serde_json::Map::new();
    if reversed.contains(&true) {
        kept.insert("reversedCaps".into(), serde_json::json!(reversed));
    }
    // A tree's branch written as its connector (it carries a label): the reader takes it for the
    // branch of the map it joins. Another branch joining the same nodes stays a connector.
    if tree_branch {
        kept.insert("branch".into(), serde_json::json!(true));
    }
    if c.branch
        && let Some(shown) = label_shown
    {
        kept.insert("labelVisible".into(), serde_json::json!(shown));
    }
    for (key, end) in [("fromSide", &c.from), ("toSide", &c.to)] {
        if let End::Node { side, at: Some(_), .. } = end
            && *side != Side::Auto
        {
            kept.insert(key.into(), serde_json::to_value(side).ok()?);
        }
    }
    (!kept.is_empty()).then(|| serde_json::Value::Object(kept).to_string())
}

/// The control points of connector `c` reshaped by hand, on the page, between ends `from` and
/// `to`: an elbow's runs between its first and last, each at its middle with the run's axis; a
/// curve's middle; a straight line's bends. `None` (or empty) when it is routed by itself.
fn control_points(from: RouteEnd, to: RouteEnd, c: &Connector) -> Option<Vec<Control>> {
    let path = c.path.as_ref().filter(|p| p.routing() == c.routing)?;
    let pts = figcraft_doc::route_along(from, to, c.routing, Some(path))?;
    let free = |at: Point| Control { at, axis: None };
    Some(match path {
        ConnectorPath::Runs { .. } => {
            let inner = pts.get(1..pts.len().saturating_sub(1)).unwrap_or_default();
            inner
                .windows(2)
                .map(|w| {
                    let across = (w[1].y - w[0].y).abs() <= (w[1].x - w[0].x).abs();
                    Control { at: w[0].midpoint(w[1]), axis: Some(if across { (1.0, 0.0) } else { (0.0, 1.0) }) }
                })
                .collect()
        }
        ConnectorPath::Bow { .. } => figcraft_doc::path_handles(&pts, Routing::Curved).into_iter().map(|(_, p)| free(p)).collect(),
        ConnectorPath::Bends { .. } => pts.get(1..pts.len().saturating_sub(1)).unwrap_or_default().iter().copied().map(free).collect(),
    })
}
