//! #1808: a labelled connector on a whiteboard comes in as a board connector with a board label.
//! All document content is synthetic.

use super::connector_label_tests::{set_connector_field, set_override_field, synthetic_connector};
use super::kiwi::Kv;
use super::map;
use figcraft_doc::geom::Point;
use figcraft_doc::{BoardItem, Document, Node, NodeKind};

/// The synthetic labelled connector with a shown label, running between two free points: a
/// straight one keeps its saved snapshot, a curved one is routed afresh with a stand-in pill.
fn labelled(line_style: &'static str) -> Kv<'static> {
    let mut message = synthetic_connector(1.0, true, 8.5);
    set_override_field(&mut message, "nodeGenerationData", 1, "visible", Kv::Bool(true));
    set_connector_field(&mut message, "connectorLineStyle", Kv::Enum(line_style));
    // A routed (curved) connector has no saved snapshot: its label comes from its own text.
    set_connector_field(&mut message, "textData", Kv::Object(vec![("characters", Kv::Str("synthetic label".into()))]));
    let point = |x: f32, y: f32| Kv::Object(vec![("x", Kv::Float(x)), ("y", Kv::Float(y))]);
    set_connector_field(&mut message, "connectorStart", Kv::Object(vec![("position", point(10.0, 10.0))]));
    set_connector_field(&mut message, "connectorEnd", Kv::Object(vec![("position", point(130.0, 40.0))]));
    message
}

fn imported(message: &Kv, board: bool) -> (Document, Vec<String>) {
    let (rest, warnings, _) = map::to_rest_for(message, "synthetic", crate::rest::MAX_NODES, board);
    let (doc, more) = crate::rest::import_fig(&rest, &|_| None).unwrap();
    (doc, warnings.into_iter().chain(more).collect())
}

fn named<'a>(doc: &'a Document, name: &str) -> &'a Node {
    doc.nodes().find(|n| n.name == name).unwrap_or_else(|| panic!("no {name}"))
}

/// Where layer `n`'s box centre is on the page.
fn centre(doc: &Document, n: &Node) -> Point {
    doc.world_transform(n.id) * Point::new(n.width / 2.0, n.height / 2.0)
}

#[test]
fn a_labelled_connector_becomes_a_board_connector_with_its_label() {
    for line_style in ["STRAIGHT", "CURVED"] {
        let (design, _) = imported(&labelled(line_style), false);
        let (doc, warnings) = imported(&labelled(line_style), true);

        let line = named(&doc, "synthetic connector");
        assert!(matches!(line.kind, NodeKind::Vector { .. }), "{line_style}: the line takes the connector's place");
        assert!(matches!(line.board, Some(BoardItem::Connector(_))), "{line_style}: {:?}", line.board);
        assert_eq!(line.opacity, named(&design, "synthetic connector").opacity, "{line_style}: it keeps the connector's opacity");
        let drawn = design.node(named(&design, "synthetic connector").children[0]).unwrap();
        let (was, now) = (centre(&design, drawn), centre(&doc, line));
        assert!((was - now).hypot() < 1e-6, "{line_style}: the line stays where it was drawn ({was:?} -> {now:?})");

        let label = doc.nodes().find(|n| n.board == Some(BoardItem::Label { connector: line.id })).expect("a board label");
        assert_eq!(label.parent, line.parent, "{line_style}: the label sits beside its connector");
        let text = doc.node(label.children[0]).unwrap();
        assert_eq!(text.kind.text().map(|t| t.characters.as_str()), Some("synthetic label"));
        let (was, now) = (centre(&design, named(&design, "synthetic label")), centre(&doc, label));
        assert!((was - now).hypot() < 1.0, "{line_style}: the label stays where its text was ({was:?} -> {now:?})");
        assert!(label.width > text.width && label.height > text.height, "{line_style}: the label pads its text");

        assert!(!warnings.iter().any(|w| w.starts_with("connector layers import as vectors") || w.contains("unknown board item")), "{warnings:?}");
    }
}

/// A hidden label leaves the connector as the frame it was drawn as.
#[test]
fn a_hidden_label_keeps_the_connector_a_frame() {
    let mut message = labelled("STRAIGHT");
    set_override_field(&mut message, "nodeGenerationData", 1, "visible", Kv::Bool(false));
    let (doc, _) = imported(&message, true);
    assert!(matches!(named(&doc, "synthetic connector").kind, NodeKind::Frame));
    assert!(doc.nodes().all(|n| n.board.is_none()));
}

/// A board of two layers and four connectors (an elbow, a curve and a straight line, each reshaped
/// by hand, and a plain straight one), all drawn in one colour, weight, dash and caps; the elbow
/// labelled in that colour.
fn connector_board() -> Document {
    use figcraft_doc::color::{Color, Paint};
    use figcraft_doc::{Connector, ConnectorPath, End, FileKind, Routing, Side, StrokeCap, TextData, VectorNetwork};
    let mut doc = Document::new("Synthetic board");
    doc.kind = FileKind::Board;
    let page = doc.first_page().unwrap();
    let a = doc.create(page, NodeKind::Rectangle, "A", 0.0, 0.0, 100.0, 100.0).unwrap();
    let b = doc.create(page, NodeKind::Rectangle, "B", 400.0, 300.0, 100.0, 100.0).unwrap();
    let joined = |node, side| End::Node { node, side, at: None };
    let placed = End::Node { node: a, side: Side::Auto, at: Some([0.25, 0.0]) };
    let connectors = [
        (
            "Elbow",
            joined(a, Side::Bottom),
            joined(b, Side::Left),
            Routing::Elbow,
            Some(ConnectorPath::Runs { across: false, at: vec![-52.0, 149.0] }),
        ),
        ("Curve", joined(a, Side::Right), joined(b, Side::Auto), Routing::Curved, Some(ConnectorPath::Bow { x: 150.0, y: -225.0 })),
        ("Bent", End::Point { x: -100.0, y: -100.0 }, placed, Routing::Straight, Some(ConnectorPath::Bends { at: vec![[-62.5, 100.0]] })),
        ("Plain", joined(b, Side::Auto), End::Point { x: 900.0, y: 50.0 }, Routing::Straight, None),
    ];
    for (name, from, to, routing, path) in connectors {
        let line = NodeKind::Vector { network: VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(10.0, 10.0)], false).into() };
        let id = doc.create(page, line, name, 0.0, 0.0, 10.0, 10.0).unwrap();
        let n = doc.node_mut(id).unwrap();
        n.strokes = vec![Paint::solid(INK)];
        n.stroke.weight = 3.0;
        n.stroke.dashes = vec![8.0, 4.0];
        n.stroke.cap_start = StrokeCap::CircleFilled;
        n.stroke.cap_end = StrokeCap::LineArrow;
        n.board = Some(BoardItem::Connector(Connector { from, to, routing, path, branch: false }));
    }
    let elbow = named(&doc, "Elbow").id;
    let label = doc.create(page, NodeKind::Frame, "Label", 200.0, 180.0, 40.0, 24.0).unwrap();
    let l = doc.node_mut(label).unwrap();
    l.board = Some(BoardItem::Label { connector: elbow });
    l.fills = vec![Paint::solid(Color::WHITE)];
    let text = doc.create(label, NodeKind::Text(TextData::new("yes").into()), "yes", 6.0, 3.0, 28.0, 18.0).unwrap();
    doc.node_mut(text).unwrap().fills = vec![Paint::solid(INK)];
    doc
}

/// The colour of [`connector_board`]'s lines and label.
const INK: figcraft_doc::color::Color = figcraft_doc::color::Color { r: 0.8, g: 0.2, b: 0.1, a: 1.0 };

/// #147: a board's connectors written to a `.jam` come back as the same board connectors, joining
/// the same layers by the same sides (or at the same points), with the path each was reshaped
/// into, their caps, weight, dashes and colour, and the label with its colour; each line is drawn
/// along its path.
#[test]
fn connectors_round_trip_through_a_jam() {
    use figcraft_doc::color::Paint;
    use figcraft_doc::{End, Routing, StrokeCap};
    let doc = connector_board();
    let (bytes, warnings) = super::export_jam(&doc, None).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let (back, warnings) = super::import(&bytes, "Synthetic board").unwrap();
    assert!(!warnings.iter().any(|w| w.contains("routed afresh") || w.contains("source link")), "{warnings:?}");
    let ink = Some(INK.to_rgba8());
    for name in ["Elbow", "Curve", "Bent", "Plain"] {
        let (was, now) = (named(&doc, name), named(&back, name));
        let (Some(BoardItem::Connector(was_c)), Some(BoardItem::Connector(now_c))) = (&was.board, &now.board) else {
            panic!("{name}: {:?}", now.board)
        };
        let end = |d: &Document, e: &End| match e {
            End::Node { node, side, at } => format!("{} {side:?} {at:?}", d.node(*node).unwrap().name),
            End::Point { x, y } => format!("{x} {y}"),
        };
        assert_eq!((end(&back, &now_c.from), end(&back, &now_c.to)), (end(&doc, &was_c.from), end(&doc, &was_c.to)), "{name}");
        assert_eq!((now_c.routing, &now_c.path), (was_c.routing, &was_c.path), "{name}");
        let style = (now.stroke.cap_start, now.stroke.cap_end, now.stroke.weight, now.stroke.dashes.as_slice());
        assert_eq!(style, (StrokeCap::CircleFilled, StrokeCap::LineArrow, 3.0, [8.0, 4.0].as_slice()), "{name}");
        assert_eq!(now.strokes.iter().find_map(Paint::solid_color).map(|c| c.to_rgba8()), ink, "{name}");
        assert!(now.fills.is_empty(), "{name}: a line has no fill");
        // The line is drawn along the path kept.
        let route_end = |e| crate::rest::connector_path::route_end(&back, e).unwrap();
        let route = figcraft_doc::route_along(route_end(&now_c.from), route_end(&now_c.to), now_c.routing, now_c.path.as_ref()).unwrap();
        let NodeKind::Vector { network } = &now.kind else { panic!("{name}") };
        let w = back.world_transform(now.id);
        let drawn: Vec<Point> = network.vertices.iter().map(|v| w * v.point()).collect();
        let near = |p: &Point, q: &Point| (*p - *q).hypot() < 0.01;
        if now_c.routing == Routing::Curved {
            assert!(near(&drawn[0], &route[0]) && near(&drawn[drawn.len() - 1], &route[3]), "{name}: {drawn:?} {route:?}");
        } else {
            assert!(drawn.len() == route.len() && drawn.iter().zip(&route).all(|(p, q)| near(p, q)), "{name}: {drawn:?} {route:?}");
        }
    }
    let elbow = named(&back, "Elbow").id;
    let label = back.nodes().find(|n| n.board == Some(BoardItem::Label { connector: elbow })).expect("the elbow's label");
    let text = back.node(label.children[0]).unwrap();
    assert_eq!(text.kind.text().map(|t| t.characters.as_str()), Some("yes"));
    assert_eq!(text.fills.iter().find_map(Paint::solid_color).map(|c| c.to_rgba8()), ink, "the label keeps its colour");
}

/// Every cap a board connector takes comes back at each end, the reversed triangle included
/// (the format has none: FigCraft keeps it), and gives no warning.
#[test]
fn every_connector_cap_round_trips_through_a_jam() {
    use figcraft_doc::StrokeCap as Cap;
    let caps = [Cap::None, Cap::Round, Cap::Square, Cap::LineArrow, Cap::TriangleArrow, Cap::ReversedTriangle, Cap::CircleFilled, Cap::DiamondFilled];
    let mut doc = connector_board();
    let page = doc.first_page().unwrap();
    let a = named(&doc, "A").id;
    for (i, cap) in caps.iter().enumerate() {
        let line =
            NodeKind::Vector { network: figcraft_doc::VectorNetwork::from_points(&[Point::new(0.0, 0.0), Point::new(10.0, 0.0)], false).into() };
        let id = doc.create(page, line, &format!("Cap {i}"), 0.0, 0.0, 10.0, 0.0).unwrap();
        let n = doc.node_mut(id).unwrap();
        n.stroke.cap_start = *cap;
        n.stroke.cap_end = caps[(i + 3) % caps.len()];
        let to = figcraft_doc::End::Point { x: 600.0, y: 100.0 * i as f64 };
        let from = figcraft_doc::End::Node { node: a, side: figcraft_doc::Side::Auto, at: None };
        n.board =
            Some(BoardItem::Connector(figcraft_doc::Connector { from, to, routing: figcraft_doc::Routing::Straight, path: None, branch: false }));
    }
    let (bytes, warnings) = super::export_jam(&doc, None).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let (back, _) = super::import(&bytes, "Synthetic board").unwrap();
    for (i, cap) in caps.iter().enumerate() {
        let n = named(&back, &format!("Cap {i}"));
        assert!(matches!(n.board, Some(BoardItem::Connector(_))), "{i}: {:?}", n.board);
        assert_eq!((n.stroke.cap_start, n.stroke.cap_end), (*cap, caps[(i + 3) % caps.len()]), "{i}");
    }
}

/// An end placed on its layer by hand keeps the side it leaves by as well as its place, so a curve
/// or an elbow leaving a placed end runs the same way after the file is opened again.
#[test]
fn a_placed_end_keeps_the_side_it_leaves_by() {
    use figcraft_doc::{Connector, End, Routing, Side};
    let mut doc = connector_board();
    let (a, b) = (named(&doc, "A").id, named(&doc, "B").id);
    for (name, routing) in [("Curve", Routing::Curved), ("Elbow", Routing::Elbow)] {
        let id = named(&doc, name).id;
        let from = End::Node { node: a, side: Side::Bottom, at: Some([0.75, 1.0]) };
        let to = End::Node { node: b, side: Side::Top, at: Some([0.25, 0.0]) };
        doc.node_mut(id).unwrap().board = Some(BoardItem::Connector(Connector { from, to, routing, path: None, branch: false }));
    }
    let (bytes, warnings) = super::export_jam(&doc, None).unwrap();
    assert!(warnings.is_empty(), "{warnings:?}");
    let (back, _) = super::import(&bytes, "Synthetic board").unwrap();
    for name in ["Curve", "Elbow"] {
        let (Some(BoardItem::Connector(was)), Some(BoardItem::Connector(now))) = (&named(&doc, name).board, &named(&back, name).board) else {
            panic!("{name}")
        };
        let ends = |d: &Document, c: &Connector| {
            [&c.from, &c.to].map(|e| match e {
                End::Node { node, side, at } => (d.node(*node).unwrap().name.clone(), *side, *at),
                End::Point { .. } => panic!("{name}: a free end"),
            })
        };
        assert_eq!(ends(&back, now), ends(&doc, was), "{name}");
        // Routed from those ends, it runs as it did: down out of A, into B from above.
        let route = |d: &Document, c: &Connector| {
            let end = |e| crate::rest::connector_path::route_end(d, e).unwrap();
            figcraft_doc::route_along(end(&c.from), end(&c.to), c.routing, c.path.as_ref()).unwrap()
        };
        assert_eq!(route(&back, now), route(&doc, was), "{name}");
    }
}

/// A curve's or a straight line's label goes to the middle of the line drawn along its kept path.
#[test]
fn a_label_sits_on_the_reshaped_line() {
    let mut doc = connector_board();
    let curve = named(&doc, "Curve").id;
    let label = doc.nodes().find(|n| matches!(n.board, Some(BoardItem::Label { .. }))).unwrap().id;
    doc.node_mut(label).unwrap().board = Some(BoardItem::Label { connector: curve });
    let (bytes, _) = super::export_jam(&doc, None).unwrap();
    let (back, _) = super::import(&bytes, "Synthetic board").unwrap();
    let curve = named(&back, "Curve");
    let label = back.nodes().find(|n| n.board == Some(BoardItem::Label { connector: curve.id })).expect("the curve's label");
    // Halfway along the bowed curve, as the editor places a label.
    use figcraft_doc::geom::kurbo::{CubicBez, ParamCurve, ParamCurveArclen};
    let Some(BoardItem::Connector(c)) = &curve.board else { panic!() };
    let route_end = |e| crate::rest::connector_path::route_end(&back, e).unwrap();
    let route = figcraft_doc::route_along(route_end(&c.from), route_end(&c.to), c.routing, c.path.as_ref()).unwrap();
    let bow = CubicBez::new(route[0], route[1], route[2], route[3]);
    let middle = bow.eval(bow.inv_arclen(bow.arclen(1e-6) / 2.0, 1e-6));
    let now = centre(&back, label);
    assert!((now - middle).hypot() < 1.0, "{now:?} vs {middle:?}");
}
