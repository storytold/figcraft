//! Split vector: a vector of separate pieces becomes a layer per piece that draws the same, in one
//! undo step; a vector of one piece and other layers are refused.

use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_engine::{EngineError, Session};
use figcraft_render::{Options, View, render_view};
use serde_json::{Value, json};

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap()
}

fn id(v: &Value) -> NodeId {
    NodeId(v.as_u64().unwrap())
}

fn rectangle(s: &mut Session, x: f64) -> NodeId {
    id(&run(
        s,
        "shape.rectangle",
        json!({"x": x, "y": 40, "width": 40, "height": 60, "props": {"fill": "#FF0000", "stroke": "#0000FF", "strokeWeight": 4}}),
    )["id"])
}

fn pixels(doc: &Document) -> Vec<u8> {
    render_view(doc, doc.first_page().unwrap(), &View { origin: (0.0, 0.0), scale: 1.0, width: 220, height: 160 }, &Options::default())
        .unwrap()
        .data()
        .to_vec()
}

/// Two rectangles flattened into one vector of two pieces, turned so the pieces' boxes aren't
/// lined up with the page.
fn two_piece_vector(s: &mut Session) -> NodeId {
    let (a, b) = (rectangle(s, 30.0), rectangle(s, 130.0));
    let v = id(&run(s, "vector.flatten", json!({"ids": [a, b]}))["id"]);
    run(s, "node.set", json!({"ids": [v], "props": {"rotation": 20}}));
    v
}

#[test]
fn split_draws_the_same_with_a_layer_per_piece_in_one_undo_step() {
    let mut s = Session::new();
    let v = two_piece_vector(&mut s);
    let before = s.doc().unwrap().clone();
    let original = before.node(v).unwrap().clone();
    let depth = s.undo_depth();

    let out = run(&mut s, "vector.split", json!({"ids": [v]}));
    let ids: Vec<NodeId> = out["ids"].as_array().unwrap().iter().map(id).collect();
    assert_eq!(ids.len(), 2);
    assert_eq!(s.selection(), ids);
    let doc = s.doc().unwrap();
    assert!(doc.node(v).is_none(), "the original is replaced");
    for piece in &ids {
        let n = doc.node(*piece).unwrap();
        assert!(matches!(n.kind, NodeKind::Vector { .. }));
        assert_eq!(n.parent, original.parent);
        assert!(n.width < original.width, "each piece's box fits its own part");
        assert_eq!((&n.fills, &n.strokes, &n.name), (&original.fills, &original.strokes, &original.name));
    }
    // Rendering is compared loosely: the pieces' edges may land a hair apart in anti-aliasing.
    let (after, expected) = (pixels(doc), pixels(&before));
    let changed = after.iter().zip(&expected).filter(|(a, b)| a.abs_diff(**b) > 8).count();
    assert!(changed * 1000 < expected.len(), "the pieces draw as the vector did ({changed} channels changed)");

    assert_eq!(s.undo_depth(), (depth.0 + 1, 0));
    run(&mut s, "edit.undo", json!({}));
    let doc = s.doc().unwrap();
    assert!(doc.node(v).is_some() && ids.iter().all(|i| doc.node(*i).is_none()));
}

#[test]
fn nothing_to_split_is_refused_and_changes_nothing() {
    let mut s = Session::new();
    let rect = rectangle(&mut s, 30.0);
    let other = rectangle(&mut s, 130.0);
    let single = id(&run(&mut s, "vector.flatten", json!({"ids": [other]}))["id"]);
    let depth = s.undo_depth();
    for ids in [vec![rect], vec![single], vec![rect, single]] {
        let err = s.execute("vector.split", &json!({"ids": ids})).unwrap_err();
        assert!(matches!(err, EngineError::Disabled(..)), "{err}");
    }
    assert!(s.execute("vector.split", &json!({"ids": []})).is_err(), "an empty selection is refused");
    assert_eq!(s.undo_depth(), depth);
    assert!(s.doc().unwrap().node(rect).is_some() && s.doc().unwrap().node(single).is_some());
}
