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
