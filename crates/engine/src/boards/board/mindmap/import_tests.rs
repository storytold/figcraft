//! #2226: a mind map read from a whiteboard file comes in with its nodes in order but not laid out,
//! sized before their text was measured and its branches drawn straight; once opened it is laid out
//! and its branches routed as one made here, and takes new nodes.

use figcraft_doc::{BoardItem, Document, NodeId, NodeKind};
use figcraft_geom::{Affine, Rect};
use serde_json::json;

use crate::board_tests::{board, id};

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
