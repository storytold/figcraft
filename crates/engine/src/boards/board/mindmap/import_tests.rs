//! #2226: a mind map read from a whiteboard file comes in with its nodes in order but not laid out,
//! sized before their text was measured and its branches drawn straight; once opened it is laid out
//! and its branches routed as one made here, and takes new nodes.

use figcraft_doc::{BoardItem, Document, NodeId, NodeKind};
use figcraft_geom::{Affine, Rect};
use serde_json::json;

use crate::board_tests::{board, id};

use figcraft_format::fig::kiwi::{Kv, Schema, encode};

/// The records a whiteboard file keeps for a mind map whose nodes are texts.
const SCHEMA: &str = "
enum NodeType NONE DOCUMENT CANVAS FRAME TEXT
enum PaintType SOLID
struct GUID uint sessionID, uint localID
struct Color float r, float g, float b, float a
struct Vector float x, float y
struct Matrix float m00, float m01, float m02, float m10, float m11, float m12
message Paint PaintType type, Color color, float opacity, bool visible
message ParentIndex GUID guid, string position
message TextData string characters
message DiagramParentIndex GUID guid, string position
message NodeChange GUID guid, ParentIndex parentIndex, NodeType type, string name, Vector size, Matrix transform, Paint[] fillPaints, float fontSize, TextData textData, DiagramParentIndex diagramParentIndex
message Blob byte[] bytes
message Message NodeChange[] nodeChanges, Blob[] blobs
";

fn guid(local: u64) -> Kv<'static> {
    Kv::Object(vec![("sessionID", Kv::Uint(u64::from(local != 0))), ("localID", Kv::Uint(local))])
}

fn xy(x: f64, y: f64) -> Kv<'static> {
    Kv::Object(vec![("x", Kv::Float(x as f32)), ("y", Kv::Float(y as f32))])
}

/// Record `id` of `ty` under `parent`, with `more` fields.
fn record(id: u64, parent: Option<u64>, ty: &'static str, name: &str, mut more: Vec<(&'static str, Kv<'static>)>) -> Kv<'static> {
    let mut fields = vec![("guid", guid(id))];
    if let Some(p) = parent {
        fields.push(("parentIndex", Kv::Object(vec![("guid", guid(p)), ("position", Kv::Str("!".into()))])));
    }
    fields.extend([("type", Kv::Enum(ty)), ("name", Kv::Str(name.into()))]);
    fields.append(&mut more);
    Kv::Object(fields)
}

/// A text node of the map at `(x, y)` hanging from `parent` at `position`.
fn topic(id: u64, text: &str, (x, y): (f64, f64), parent: Option<(u64, &str)>) -> Kv<'static> {
    let m = |v: f64| Kv::Float(v as f32);
    let mut more = vec![
        ("size", xy(80.0, 24.0)),
        ("transform", Kv::Object(vec![("m00", m(1.0)), ("m01", m(0.0)), ("m02", m(x)), ("m10", m(0.0)), ("m11", m(1.0)), ("m12", m(y))])),
        ("fontSize", m(16.0)),
        ("textData", Kv::Object(vec![("characters", Kv::Str(text.into()))])),
    ];
    if let Some((p, position)) = parent {
        more.push(("diagramParentIndex", Kv::Object(vec![("guid", guid(p)), ("position", Kv::Str(position.into()))])));
    }
    record(id, Some(1), "TEXT", text, more)
}

/// A synthetic `.jam` (the canvas alone, chunks raw-deflated) with a three-level map: Plan, then
/// Build and Design (Build first by its place, though drawn below), Sketch under Design.
fn three_level_jam() -> Vec<u8> {
    use std::io::Write;
    let schema = Schema::parse(SCHEMA).unwrap();
    let msg = Kv::Object(vec![
        (
            "nodeChanges",
            Kv::Array(vec![
                record(0, None, "DOCUMENT", "Synthetic board", vec![]),
                record(1, Some(0), "CANVAS", "Page", vec![]),
                topic(10, "Plan", (100.0, 100.0), None),
                topic(11, "Design", (300.0, 40.0), Some((10, "\""))),
                topic(12, "Build", (300.0, 200.0), Some((10, "!"))),
                topic(13, "Sketch", (500.0, 40.0), Some((11, "!"))),
            ]),
        ),
        ("blobs", Kv::Array(vec![])),
    ]);
    let deflate = |bytes: &[u8]| {
        let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(bytes).unwrap();
        z.finish().unwrap()
    };
    let chunks = [deflate(&encode::schema(&schema)), deflate(&encode::message(&schema, schema.find("Message").unwrap(), &msg).unwrap())];
    let mut out = b"fig-jam.".to_vec();
    out.extend_from_slice(&101u32.to_le_bytes());
    for c in chunks {
        out.extend_from_slice(&(c.len() as u32).to_le_bytes());
        out.extend_from_slice(&c);
    }
    out
}

/// The mind map node whose text is `text`.
fn topic_node(doc: &Document, text: &str) -> NodeId {
    doc.nodes()
        .find(|n| {
            matches!(n.board, Some(BoardItem::MindNode { .. }))
                && n.children.first().and_then(|c| doc.node(*c)).and_then(|c| c.kind.text()).is_some_and(|t| t.characters == text)
        })
        .map(|n| n.id)
        .unwrap_or_else(|| panic!("no mind map node {text}"))
}

/// The synthetic `.jam` opened through File ▸ Open is one laid-out mind map, and takes new nodes.
#[test]
fn an_opened_jam_mind_map_takes_new_nodes() {
    let path = std::env::temp_dir().join(format!("figcraft-mind-map-{}.jam", std::process::id()));
    std::fs::write(&path, three_level_jam()).unwrap();
    let mut s = crate::Session::new();
    let opened = s.execute("file.open", &json!({"path": path}));
    std::fs::remove_file(&path).unwrap();
    opened.unwrap();
    let doc = s.doc().unwrap();
    assert!(crate::board::is_board(doc));
    assert_eq!(doc.nodes().filter(|n| matches!(n.board, Some(BoardItem::MindNode { .. }))).count(), 4);
    let branches = doc.nodes().filter(|n| matches!(&n.board, Some(BoardItem::Connector(c)) if c.branch)).count();
    assert_eq!(branches, 3);
    let (plan, design, build) = (topic_node(doc, "Plan"), topic_node(doc, "Design"), topic_node(doc, "Build"));
    let (p, d, b) = (doc.world_bounds(plan).unwrap(), doc.world_bounds(design).unwrap(), doc.world_bounds(build).unwrap());
    assert!(b.center().y < d.center().y, "siblings in the file's order");
    assert!((d.x0 - p.x1 - figcraft_doc::MIND_GAP_X).abs() < 1e-6, "laid out as FigCraft lays out a map");

    let out = s.execute("board.mindMapAdd", &json!({"id": build, "text": "Code"})).unwrap();
    let code = id(&out, "id");
    let doc = s.doc().unwrap();
    let (b, c) = (doc.world_bounds(build).unwrap(), doc.world_bounds(code).unwrap());
    assert!(c.x0 > b.x1 && (c.center().y - b.center().y).abs() < 1e-6, "the new child is laid out right of its parent");
    assert_eq!(doc.nodes().filter(|n| matches!(&n.board, Some(BoardItem::Connector(c)) if c.branch)).count(), 4);
}

fn bounds(doc: &Document, ids: &[NodeId]) -> Vec<Rect> {
    ids.iter().map(|i| doc.world_bounds(*i).unwrap()).collect()
}

fn near(a: &[Rect], b: &[Rect]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| [a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1].iter().all(|d| d.abs() < 1e-6))
}

#[test]
fn an_imported_mind_map_is_laid_out_on_open_and_grows() {
    let mut s = board();
    let out = s.execute("board.mindMap", &json!({"x": 100, "y": 200, "text": "Plan", "children": ["Design", "Build"]})).unwrap();
    let root = id(&out, "id");
    let design = id(&out["children"][0], "id");
    let build = id(&out["children"][1], "id");
    let sketch = id(&s.execute("board.mindMapAdd", &json!({"id": design, "text": "Sketch"})).unwrap(), "id");
    let nodes = [root, design, build, sketch];
    let made = s.doc().unwrap().clone();
    let lines: Vec<NodeId> = made.nodes().filter(|n| matches!(&n.board, Some(BoardItem::Connector(c)) if c.branch)).map(|n| n.id).collect();
    assert_eq!(lines.len(), 3);

    // As the file importer leaves it: the first node in place, the others in order but elsewhere and
    // sized by an estimate, the branches drawn as a stand-in.
    let mut doc = made.clone();
    for (i, n) in nodes.iter().enumerate().skip(1) {
        let k = doc.node_mut(*n).unwrap();
        k.transform = Affine::translate((900.0, 100.0 * i as f64));
        (k.width, k.height) = (200.0, 50.0);
        let label = k.children[0];
        let t = doc.node_mut(label).unwrap();
        (t.width, t.height) = (200.0, 50.0);
    }
    for l in &lines {
        doc.node_mut(*l).unwrap().transform = Affine::translate((-500.0, -500.0));
    }
    crate::board::settle_imported(&mut doc);
    assert!(near(&bounds(&doc, &nodes), &bounds(&made, &nodes)), "laid out as one made here");
    for l in &lines {
        let (a, b) = (doc.node(*l).unwrap(), made.node(*l).unwrap());
        assert_eq!(a.transform, b.transform, "its branch routed again");
        assert!(matches!((&a.kind, &b.kind), (NodeKind::Vector { network: x }, NodeKind::Vector { network: y }) if x == y));
    }

    // Opened, it takes a new node, which joins the map.
    *s.doc_mut().unwrap() = doc;
    let code = id(&s.execute("board.mindMapAdd", &json!({"id": build, "text": "Code"})).unwrap(), "id");
    let doc = s.doc().unwrap();
    let b = doc.world_bounds(build).unwrap();
    let c = doc.world_bounds(code).unwrap();
    assert!(c.x0 > b.x1 && (c.center().y - b.center().y).abs() < 1e-6, "laid out right of its parent");
}
