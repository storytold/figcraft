//! #2226: a whiteboard's mind maps come in as native mind maps: nodes that hug their text and
//! branches from each parent to its children. Every record here is synthetic, written for these
//! tests.

use figcraft_doc::{BoardItem, Connector, End, Node, NodeId, Routing, Side};

use super::board::board_schema_of;
use super::*;

/// The test schema with what a mind map's nodes keep: their parent and place among its children.
fn mind_schema() -> Schema {
    let base = SCHEMA
        .replace("message Blob ", "message DiagramParentIndex GUID guid, string position\nmessage Blob ")
        .replace(", NodePhase phase\n", ", NodePhase phase, DiagramParentIndex diagramParentIndex\n");
    board_schema_of(&base)
}

/// Import `layers` (under page 1) as a whiteboard (`.jam`).
fn jam(layers: Vec<Kv<'static>>) -> (Document, Vec<String>) {
    let mut nodes = vec![node(0, None, "DOCUMENT", "Synthetic board", vec![]), node(1, Some((0, "!")), "CANVAS", "Page", vec![])];
    nodes.extend(layers);
    let msg = o(vec![("nodeChanges", arr(nodes)), ("blobs", arr(vec![]))]);
    let mut bytes = canvas(&mind_schema(), &msg);
    bytes.splice(..8, *b"fig-jam.");
    import(&bytes, "Synthetic board").unwrap()
}

/// A text node `id` of a map at `(x, y)` in layer `holder`, hanging from `parent` at `position`
/// (none: the first node), in colour `rgb`.
fn topic(id: u64, holder: u64, text: &str, (x, y): (f64, f64), parent: Option<(u64, &str)>, rgb: (f64, f64, f64)) -> Kv<'static> {
    let mut more = vec![
        ("size", xy(80.0, 24.0)),
        ("transform", at(x, y)),
        ("fillPaints", arr(vec![solid(rgb.0, rgb.1, rgb.2)])),
        ("textData", o(vec![("characters", s(text))])),
        ("fontSize", f(16.0)),
    ];
    if let Some((p, position)) = parent {
        more.push(("diagramParentIndex", o(vec![("guid", g(p)), ("position", s(position))])));
    }
    node(id, Some((holder, "!")), "TEXT", text, more)
}

const INK: (f64, f64, f64) = (0.1, 0.1, 0.1);

/// A three-level map growing right: Plan, then Build and Design (Build first by its place, though
/// drawn below), then Sketch and Review under Design and Code under Build; a connector joins Plan
/// and Design.
fn three_levels() -> Vec<Kv<'static>> {
    let on = |node| o(vec![("endpointNodeID", g(node)), ("magnet", e("RIGHT"))]);
    vec![
        topic(10, 1, "Plan", (100.0, 100.0), None, INK),
        topic(11, 1, "Design", (300.0, 40.0), Some((10, "\"")), (0.9, 0.1, 0.1)),
        topic(12, 1, "Build", (300.0, 200.0), Some((10, "!")), INK),
        topic(14, 1, "Sketch", (500.0, 20.0), Some((11, "!")), INK),
        topic(15, 1, "Review", (500.0, 60.0), Some((11, "\"")), INK),
        topic(16, 1, "Code", (500.0, 200.0), Some((12, "!")), INK),
        node(
            20,
            Some((1, "+")),
            "CONNECTOR",
            "Line",
            vec![
                ("strokePaints", arr(vec![solid(0.0, 0.0, 0.0)])),
                ("connectorStart", on(10)),
                ("connectorEnd", on(11)),
                ("connectorLineStyle", e("CURVED")),
            ],
        ),
    ]
}

/// The mind map node whose text is `text`.
fn topic_node<'d>(doc: &'d Document, text: &str) -> &'d Node {
    doc.nodes()
        .find(|n| {
            matches!(n.board, Some(BoardItem::MindNode { .. }))
                && n.children.first().and_then(|c| doc.node(*c)).and_then(|c| c.kind.text()).is_some_and(|t| t.characters == text)
        })
        .unwrap_or_else(|| panic!("no mind map node {text}"))
}

/// Every branch: (connector, parent, child).
fn branches(doc: &Document) -> Vec<(Connector, NodeId, NodeId)> {
    doc.nodes()
        .filter_map(|n| match &n.board {
            Some(BoardItem::Connector(c)) if c.branch => match (c.from, c.to) {
                (End::Node { node: a, .. }, End::Node { node: b, .. }) => Some((c.clone(), a, b)),
                _ => None,
            },
            _ => None,
        })
        .collect()
}

fn parent_of(doc: &Document, child: NodeId) -> Option<NodeId> {
    branches(doc).into_iter().find(|b| b.2 == child).map(|b| b.1)
}

fn middle_y(doc: &Document, id: NodeId) -> f64 {
    doc.world_bounds(id).unwrap().center().y
}

#[test]
fn a_three_level_map_is_one_native_mind_map() {
    let (doc, warnings) = jam(three_levels());
    let nodes: Vec<&Node> = doc.nodes().filter(|n| matches!(n.board, Some(BoardItem::MindNode { .. }))).collect();
    assert_eq!(nodes.len(), 6, "every topic is a mind map node");
    let id = |t| topic_node(&doc, t).id;
    let (plan, design, build) = (id("Plan"), id("Design"), id("Build"));
    assert_eq!(parent_of(&doc, plan), None, "the first node has no branch");
    for (child, parent) in [(design, plan), (build, plan), (id("Sketch"), design), (id("Review"), design), (id("Code"), build)] {
        assert_eq!(parent_of(&doc, child), Some(parent));
    }
    let all = branches(&doc);
    assert_eq!(all.len(), 5, "one branch per child");
    for (c, ..) in &all {
        assert_eq!(c.routing, Routing::Curved);
        assert!(matches!((c.from, c.to), (End::Node { side: Side::Right, .. }, End::Node { side: Side::Left, .. })), "growing right");
    }
    let others: Vec<&Node> = doc.nodes().filter(|n| matches!(&n.board, Some(BoardItem::Connector(c)) if !c.branch)).collect();
    assert_eq!(others.len(), 1, "the file's line between Plan and Design stays a connector of its own");
    assert_eq!(others[0].name, "Line");
    // Siblings in the file's order, not where they were drawn.
    assert!(middle_y(&doc, build) < middle_y(&doc, design));
    assert!(middle_y(&doc, id("Sketch")) < middle_y(&doc, id("Review")));
    // The text and its colour are kept, in FigCraft's node text.
    let text = |n: NodeId| doc.node(doc.node(n).unwrap().children[0]).unwrap();
    assert_eq!(text(design).fills[0].solid_color().map(|c| (c.r * 10.0).round()), Some(9.0));
    assert_eq!(text(plan).kind.text().unwrap().style.font_size, 24.0, "the first node is larger");
    assert_eq!(text(design).kind.text().unwrap().style.font_size, 16.0);
    assert_eq!(doc.world_bounds(plan).unwrap().origin(), figcraft_doc::geom::Point::new(100.0, 100.0), "the first node stays");
    assert!(warnings.iter().any(|w| w.starts_with("mind maps take FigCraft's")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w == "connectors between mind map nodes stay connectors of their own beside the branches"), "{warnings:?}");
    assert!(!warnings.iter().any(|w| w.contains("unknown board item")), "{warnings:?}");
}

/// The first node's children on both sides make a map on both sides, the nodes under each following
/// it; all below it make an org chart.
#[test]
fn a_map_grows_the_way_its_first_nodes_children_lie() {
    let (doc, _) = jam(vec![
        topic(10, 1, "Root", (500.0, 500.0), None, INK),
        topic(11, 1, "West", (300.0, 500.0), Some((10, "!")), INK),
        topic(12, 1, "East", (700.0, 500.0), Some((10, "\"")), INK),
        topic(13, 1, "Far west", (100.0, 500.0), Some((11, "!")), INK),
    ]);
    let side = |t| branches(&doc).into_iter().find(|b| b.2 == topic_node(&doc, t).id).map(|b| b.0.from);
    assert!(matches!(side("West"), Some(End::Node { side: Side::Left, .. })));
    assert!(matches!(side("Far west"), Some(End::Node { side: Side::Left, .. })), "it follows its parent's side");
    assert!(matches!(side("East"), Some(End::Node { side: Side::Right, .. })));
    assert!(doc.world_bounds(topic_node(&doc, "West").id).unwrap().x1 < 500.0, "laid out on its side");

    let (doc, _) = jam(vec![
        topic(10, 1, "Chief", (500.0, 100.0), None, INK),
        topic(11, 1, "One", (400.0, 300.0), Some((10, "!")), INK),
        topic(12, 1, "Two", (600.0, 300.0), Some((10, "\"")), INK),
        topic(13, 1, "Three", (400.0, 500.0), Some((11, "!")), INK),
    ]);
    for (c, ..) in branches(&doc) {
        assert_eq!(c.routing, Routing::Elbow, "an org chart's lines");
        assert!(matches!((c.from, c.to), (End::Node { side: Side::Bottom, .. }, End::Node { side: Side::Top, .. })));
    }
    let (one, two) = (topic_node(&doc, "One").id, topic_node(&doc, "Two").id);
    assert!(doc.world_bounds(one).unwrap().x0 < doc.world_bounds(two).unwrap().x0, "siblings in a row, in order");
}

/// A record the map can't be read from keeps today's layers, with a note, and nothing panics.
#[test]
fn damaged_maps_keep_their_layers_with_a_note() {
    let mind_nodes = |doc: &Document| doc.nodes().filter(|n| matches!(n.board, Some(BoardItem::MindNode { .. }))).count();
    let texts = |doc: &Document| doc.nodes().filter(|n| n.kind.text().is_some()).count();

    // A loop: no first node.
    let (doc, warnings) = jam(vec![topic(10, 1, "A", (0.0, 0.0), Some((11, "!")), INK), topic(11, 1, "B", (100.0, 0.0), Some((10, "!")), INK)]);
    assert_eq!((mind_nodes(&doc), texts(&doc)), (0, 2));
    assert!(warnings.iter().any(|w| w.starts_with("mind map nodes whose tree is broken")), "{warnings:?}");

    // A parent that isn't in the file.
    let (doc, warnings) = jam(vec![topic(10, 1, "Lost", (0.0, 0.0), Some((99, "!")), INK)]);
    assert_eq!((mind_nodes(&doc), texts(&doc)), (0, 1));
    assert!(warnings.iter().any(|w| w.starts_with("mind map nodes whose tree is broken")), "{warnings:?}");

    // A turned node.
    let mut turned = topic(11, 1, "Turned", (300.0, 0.0), Some((10, "!")), INK);
    if let Kv::Object(fields) = &mut turned {
        for (k, v) in fields.iter_mut() {
            if *k == "transform" {
                *v = o(vec![("m00", f(0.0)), ("m01", f(-1.0)), ("m02", f(300.0)), ("m10", f(1.0)), ("m11", f(0.0)), ("m12", f(0.0))]);
            }
        }
    }
    let (doc, warnings) = jam(vec![topic(10, 1, "Root", (0.0, 0.0), None, INK), turned]);
    assert_eq!((mind_nodes(&doc), texts(&doc)), (0, 2));
    assert!(warnings.iter().any(|w| w.starts_with("mind maps whose layers are damaged")), "{warnings:?}");

    // Nodes in different frames.
    let frame = node(30, Some((1, "#")), "FRAME", "Holder", vec![("size", xy(400.0, 400.0)), ("transform", at(600.0, 0.0))]);
    let (doc, warnings) = jam(vec![topic(10, 1, "Root", (0.0, 0.0), None, INK), frame, topic(11, 30, "Inside", (10.0, 10.0), Some((10, "!")), INK)]);
    assert_eq!((mind_nodes(&doc), texts(&doc)), (0, 2));
    assert!(warnings.iter().any(|w| w.starts_with("mind maps whose layers are damaged")), "{warnings:?}");
    assert!(branches(&doc).is_empty());
}

/// A node that names itself as its parent is a broken tree, alone or with nodes under it: they all
/// keep their layers, with a note.
#[test]
fn a_node_that_is_its_own_parent_keeps_its_layers() {
    let mind_nodes = |doc: &Document| doc.nodes().filter(|n| matches!(n.board, Some(BoardItem::MindNode { .. }))).count();
    let (doc, warnings) = jam(vec![topic(10, 1, "Alone", (0.0, 0.0), Some((10, "!")), INK)]);
    assert_eq!(mind_nodes(&doc), 0);
    assert!(warnings.iter().any(|w| w == "mind map nodes whose tree is broken import as frames with their text"), "{warnings:?}");

    let (doc, warnings) = jam(vec![
        topic(10, 1, "Self", (0.0, 0.0), Some((10, "!")), INK),
        topic(11, 1, "Child", (200.0, 0.0), Some((10, "!")), INK),
        topic(12, 1, "Grandchild", (400.0, 0.0), Some((11, "!")), INK),
    ]);
    assert_eq!(mind_nodes(&doc), 0, "not made the first node of a map");
    assert!(branches(&doc).is_empty());
    assert_eq!(doc.nodes().filter(|n| n.kind.text().is_some()).count(), 3);
    assert!(warnings.iter().any(|w| w == "mind map nodes whose tree is broken import as frames with their text (×3)"), "{warnings:?}");
}

/// A node holding more than its text (another layer beside it, or a box drawn around it) would lose
/// it as a mind map node: its map keeps its layers, with a note. A frame holding only the text is
/// a node.
#[test]
fn a_node_holding_more_than_its_text_keeps_its_map_as_it_was() {
    let mind_nodes = |doc: &Document| doc.nodes().filter(|n| matches!(n.board, Some(BoardItem::MindNode { .. }))).count();
    let holder = |fills: Vec<Kv<'static>>| {
        node(
            11,
            Some((1, "\"")),
            "FRAME",
            "Holder",
            vec![
                ("size", xy(120.0, 40.0)),
                ("transform", at(300.0, 100.0)),
                ("fillPaints", arr(fills)),
                ("diagramParentIndex", o(vec![("guid", g(10)), ("position", s("!"))])),
            ],
        )
    };
    let inner = || {
        let mut t = topic(12, 11, "Inner", (0.0, 0.0), None, INK);
        if let Kv::Object(fields) = &mut t {
            fields.retain(|(k, _)| *k != "diagramParentIndex");
        }
        t
    };
    let mark = node(13, Some((11, "\"")), "RECTANGLE", "Mark", vec![("size", xy(10.0, 10.0)), ("transform", at(100.0, 0.0))]);

    // Another layer beside the text.
    let (doc, warnings) = jam(vec![topic(10, 1, "Root", (0.0, 100.0), None, INK), holder(vec![]), inner(), mark]);
    assert_eq!(mind_nodes(&doc), 0);
    assert!(doc.nodes().any(|n| n.name == "Mark"), "nothing is lost");
    assert!(warnings.iter().any(|w| w.starts_with("mind maps whose nodes hold more than their text")), "{warnings:?}");

    // A box drawn around the text.
    let (doc, warnings) = jam(vec![topic(10, 1, "Root", (0.0, 100.0), None, INK), holder(vec![solid(1.0, 0.9, 0.2)]), inner()]);
    assert_eq!(mind_nodes(&doc), 0);
    assert!(doc.nodes().any(|n| n.name == "Holder" && !n.fills.is_empty()), "its box is kept");
    assert!(warnings.iter().any(|w| w.starts_with("mind maps whose nodes hold more than their text")), "{warnings:?}");

    // Only the text, drawing nothing itself: a node.
    let (doc, warnings) = jam(vec![topic(10, 1, "Root", (0.0, 100.0), None, INK), holder(vec![]), inner()]);
    assert_eq!(mind_nodes(&doc), 2, "{warnings:?}");
    assert_eq!(parent_of(&doc, topic_node(&doc, "Inner").id), Some(topic_node(&doc, "Root").id));
}

/// A connector `name` from `from` to `to`, at `position` among the page's layers, with `more`
/// fields.
fn line(id: u64, name: &str, position: &str, (from, to): (u64, u64), mut more: Vec<(&'static str, Kv<'static>)>) -> Kv<'static> {
    let on = |node| o(vec![("endpointNodeID", g(node)), ("magnet", e("AUTO"))]);
    more.extend([("connectorStart", on(from)), ("connectorEnd", on(to)), ("connectorLineStyle", e("CURVED"))]);
    node(id, Some((1, position)), "CONNECTOR", name, more)
}

/// Nothing in a connector's record says it is a map's branch: every connector between two nodes
/// stays as it is beside the branch, an unlabelled red dashed arrow drawn before a plain line from
/// the parent to the child included, with its ends, dashes and colour; a labelled one keeps its
/// label. One note counts them.
#[test]
fn connectors_between_nodes_stay_as_they_are_beside_the_branches() {
    let mut layers = three_levels();
    layers.extend([
        line(
            21,
            "Arrow",
            "*",
            (10, 12),
            vec![
                ("strokePaints", arr(vec![solid(1.0, 0.0, 0.0)])),
                ("strokeWeight", f(3.0)),
                ("connectorEndCap", e("ARROW_LINES")),
                ("dashPattern", arr(vec![f(6.0), f(4.0)])),
            ],
        ),
        line(22, "Plain", "+", (10, 12), vec![("strokePaints", arr(vec![solid(0.0, 0.0, 0.0)]))]),
        line(
            23,
            "Labelled",
            ",",
            (12, 16),
            vec![("strokePaints", arr(vec![solid(0.0, 0.0, 0.0)])), ("textData", o(vec![("characters", s("depends on"))]))],
        ),
    ]);
    let (doc, warnings) = jam(layers);
    assert_eq!(branches(&doc).len(), 5);
    let others: Vec<&Node> = doc.nodes().filter(|n| matches!(&n.board, Some(BoardItem::Connector(c)) if !c.branch)).collect();
    assert_eq!(
        others.len(),
        4,
        "the file's line, the arrow, the plain line and the labelled one all stay: {:?}",
        others.iter().map(|n| &n.name).collect::<Vec<_>>()
    );
    let arrow = others.iter().find(|n| n.name == "Arrow").expect("the arrow stays");
    let (build, plan) = (topic_node(&doc, "Build").id, topic_node(&doc, "Plan").id);
    assert!(
        matches!(&arrow.board, Some(BoardItem::Connector(c)) if c.from.node() == Some(plan) && c.to.node() == Some(build)),
        "still joining Plan and Build"
    );
    assert_eq!(arrow.strokes[0].solid_color().map(|c| (c.r, c.g)), Some((1.0, 0.0)), "its colour kept");
    assert_ne!(arrow.stroke.cap_end, figcraft_doc::StrokeCap::None, "its arrowhead kept");
    assert!(!arrow.stroke.dashes.is_empty(), "its dashes kept");
    assert!(others.iter().any(|n| n.name == "Plain"));
    let label = doc.nodes().any(|n| matches!(n.board, Some(BoardItem::Label { .. })) || n.kind.text().is_some_and(|t| t.characters == "depends on"));
    assert!(label, "the label is kept");
    assert!(warnings.iter().any(|w| w == "connectors between mind map nodes stay connectors of their own beside the branches (×4)"), "{warnings:?}");
}

/// A node whose parent index can't be read (no GUID) is no first node: it and the nodes under it
/// keep their layers with the broken-tree note, while a sound map beside them is still made.
#[test]
fn a_node_with_a_damaged_parent_index_keeps_its_branch_as_it_was() {
    let mut damaged = topic(11, 1, "Damaged", (0.0, 300.0), None, INK);
    if let Kv::Object(fields) = &mut damaged {
        fields.push(("diagramParentIndex", o(vec![("position", s("!"))])));
    }
    let (doc, warnings) = jam(vec![
        topic(10, 1, "Root", (0.0, 0.0), None, INK),
        topic(14, 1, "Sound", (200.0, 0.0), Some((10, "!")), INK),
        damaged,
        topic(12, 1, "Under", (200.0, 300.0), Some((11, "!")), INK),
        topic(13, 1, "Deeper", (400.0, 300.0), Some((12, "!")), INK),
    ]);
    let mind: Vec<String> = doc
        .nodes()
        .filter(|n| matches!(n.board, Some(BoardItem::MindNode { .. })))
        .filter_map(|n| doc.node(n.children[0])?.kind.text().map(|t| t.characters.clone()))
        .collect();
    assert_eq!(mind.len(), 2, "only the sound map: {mind:?}");
    assert!(mind.iter().all(|t| t == "Root" || t == "Sound"), "{mind:?}");
    assert_eq!(branches(&doc).len(), 1);
    assert_eq!(doc.nodes().filter(|n| n.kind.text().is_some()).count(), 5, "every text is kept");
    assert!(warnings.iter().any(|w| w == "mind map nodes whose tree is broken import as frames with their text (×3)"), "{warnings:?}");
}

/// A board with many small maps makes each of them a native map.
#[test]
fn many_independent_maps_each_become_native() {
    const MAPS: u64 = 300;
    let mut layers = Vec::new();
    for m in 0..MAPS {
        let (root, kid, y) = (100 + 2 * m, 101 + 2 * m, m as f64 * 100.0);
        layers.push(topic(root, 1, &format!("Root {m}"), (0.0, y), None, INK));
        layers.push(topic(kid, 1, &format!("Kid {m}"), (200.0, y), Some((root, "!")), INK));
    }
    let (doc, warnings) = jam(layers);
    assert_eq!(doc.nodes().filter(|n| matches!(n.board, Some(BoardItem::MindNode { .. }))).count(), 2 * MAPS as usize);
    assert_eq!(branches(&doc).len(), MAPS as usize);
    assert!(warnings.iter().any(|w| w == &format!("mind maps take FigCraft's node text sizes and branch lines (×{MAPS})")), "{warnings:?}");
}

/// A `.fig` design file with the same records is not a board: its texts stay texts.
#[test]
fn a_design_file_is_unchanged() {
    let mut nodes = vec![node(0, None, "DOCUMENT", "Synthetic", vec![]), node(1, Some((0, "!")), "CANVAS", "Page", vec![])];
    nodes.extend(three_levels());
    let msg = o(vec![("nodeChanges", arr(nodes)), ("blobs", arr(vec![]))]);
    let (doc, _) = import(&canvas(&mind_schema(), &msg), "Synthetic").unwrap();
    assert!(!doc.nodes().any(|n| matches!(n.board, Some(BoardItem::MindNode { .. }))));
}
