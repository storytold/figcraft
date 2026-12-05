//! One layer cutting many (#3046): `bool.subtractEach` and `bool.intersectEach` give each layer
//! beneath the top one (each layer of a plain group) a boolean group of its own that keeps its
//! look and its place in the stack.

use serde_json::json;

use crate::Session;
use crate::booleans_tests::{area, ex};
use crate::params::id_of;
use figcraft_doc::{BoolOp, NodeId, NodeKind};

/// A red and a blue 100 × 100 square side by side under a green bar across their lower halves:
/// (red, blue, bar).
fn scene(s: &mut Session) -> (NodeId, NodeId, NodeId) {
    let mut rect = |x: f64, y: f64, w: f64, fill: &str| {
        id_of(&ex(s, "shape.rectangle", json!({"x": x, "y": y, "width": w, "height": 100, "props": {"fill": fill}}))["id"]).unwrap()
    };
    (rect(0.0, 0.0, 100.0, "#ff0000"), rect(200.0, 0.0, 100.0, "#0000ff"), rect(-50.0, 50.0, 400.0, "#00ff00"))
}

fn run_each(cmd: &str, op: BoolOp) {
    let mut s = Session::new();
    let (red, blue, bar) = scene(&mut s);
    let doc = s.doc().unwrap();
    let looks = [red, blue].map(|i| doc.node(i).unwrap().fills.clone());
    let bar_fills = doc.node(bar).unwrap().fills.clone();
    let page = doc.node(red).unwrap().parent.unwrap();
    let groups = ids(&ex(&mut s, cmd, json!({"ids": [bar, blue, red]})));
    assert_eq!(groups.len(), 2, "one group per layer beneath the bar");
    assert_eq!(s.selection(), groups, "the new groups are selected");
    let doc = s.doc().unwrap();
    assert_eq!(doc.node(page).unwrap().children, groups, "the bar is used up and the groups keep the squares' order");
    for (g, look) in groups.iter().zip(&looks) {
        let n = doc.node(*g).unwrap();
        assert!(matches!(n.kind, NodeKind::BooleanOp { op: o } if o == op));
        assert_eq!(&n.fills, look, "each group paints like the layer it cuts");
        assert_ne!(n.fills, bar_fills);
        assert_eq!(n.children.len(), 2);
        // Each square loses (or keeps only) the half the bar covers.
        assert!((area(&s, *g) - 5000.0).abs() < 1.0, "{cmd}: {}", area(&s, *g));
    }
    // One undo step brings back the three layers.
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().node(page).unwrap().children, vec![red, blue, bar]);
}

#[test]
fn the_top_layer_subtracts_from_each_layer_beneath() {
    run_each("bool.subtractEach", BoolOp::Subtract);
}

#[test]
fn the_top_layer_intersects_each_layer_beneath() {
    run_each("bool.intersectEach", BoolOp::Intersect);
}

fn ids(v: &serde_json::Value) -> Vec<NodeId> {
    v["ids"].as_array().unwrap().iter().filter_map(id_of).collect()
}

#[test]
fn each_group_is_as_see_through_as_its_layer() {
    let mut s = Session::new();
    let (red, blue, bar) = scene(&mut s);
    ex(&mut s, "node.set", json!({"id": red, "props": {"opacity": 0.5, "blendMode": "multiply"}}));
    let look = |s: &Session, i: NodeId| s.doc().map(|d| d.node(i).unwrap()).map(|n| (n.opacity, n.blend)).unwrap();
    let (red_look, blue_look) = (look(&s, red), look(&s, blue));
    assert_ne!(red_look, blue_look);
    let groups = ids(&ex(&mut s, "bool.subtractEach", json!({"ids": [red, blue, bar]})));
    assert_eq!((look(&s, groups[0]), look(&s, groups[1])), (red_look, blue_look), "each result takes its layer's opacity and blend");
}

#[test]
fn a_group_beneath_is_cut_layer_by_layer_and_keeps_its_colours() {
    let mut s = Session::new();
    let (red, blue, bar) = scene(&mut s);
    let looks = [red, blue].map(|i| s.doc().unwrap().node(i).unwrap().fills.clone());
    let group = id_of(&ex(&mut s, "object.group", json!({"ids": [red, blue]}))["id"]).unwrap();
    let groups = ids(&ex(&mut s, "bool.intersectEach", json!({"ids": [group, bar]})));
    let doc = s.doc().unwrap();
    assert_eq!(doc.node(group).unwrap().children, groups, "both results stay in the group, in order");
    for (g, look) in groups.iter().zip(&looks) {
        assert_eq!(&doc.node(*g).unwrap().fills, look);
        assert!((area(&s, *g) - 5000.0).abs() < 1.0, "{}", area(&s, *g));
    }
    assert_eq!(doc.node(bar).unwrap().parent, Some(groups[1]), "the bar itself cuts the top layer");
}

#[test]
fn cutting_each_needs_two_layers_and_survives_junk() {
    for cmd in ["bool.subtractEach", "bool.intersectEach"] {
        let mut s = Session::new();
        let (red, _, _) = scene(&mut s);
        let before = s.doc().unwrap().node(red).unwrap().parent.and_then(|p| s.doc().unwrap().node(p)).unwrap().children.clone();
        assert!(s.execute(cmd, &json!({"ids": [red]})).is_err(), "{cmd}: one layer has nothing to cut");
        for j in [json!({}), json!(null), json!({"ids": "x"}), json!({"ids": [999_999]}), json!({"ids": [1e300, -1]})] {
            if let Err(crate::EngineError::Internal { msg, .. }) = s.execute(cmd, &j) {
                panic!("{cmd} panicked on {j}: {msg}");
            }
        }
        let page = s.doc().unwrap().node(red).unwrap().parent.unwrap();
        assert_eq!(s.doc().unwrap().node(page).unwrap().children, before, "{cmd}: refused calls change nothing");
    }
}

#[test]
fn each_group_takes_its_layers_place_in_its_own_container() {
    for (cmd, op) in [("bool.subtractEach", BoolOp::Subtract), ("bool.intersectEach", BoolOp::Intersect)] {
        let mut s = Session::new();
        let make = |s: &mut Session, c: &str, p: serde_json::Value| id_of(&ex(s, c, p)["id"]).unwrap();
        let red = make(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 100, "height": 100}));
        // Unselected, between the red square and the bar, away from both.
        let between = make(&mut s, "shape.rectangle", json!({"x": 0, "y": 300, "width": 50, "height": 50}));
        let frame = make(&mut s, "frame.create", json!({"x": 200, "y": 0, "width": 100, "height": 100}));
        let blue = make(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 100, "height": 100, "parent": frame.0}));
        let bar = make(&mut s, "shape.rectangle", json!({"x": -50, "y": 50, "width": 400, "height": 100}));
        let page = s.doc().unwrap().node(red).unwrap().parent.unwrap();
        let r = ex(&mut s, cmd, json!({"ids": [bar, blue, red]}));
        let groups: Vec<NodeId> = r["ids"].as_array().unwrap().iter().filter_map(id_of).collect();
        let doc = s.doc().unwrap();
        assert_eq!(doc.node(page).unwrap().children, vec![groups[0], between, frame], "{cmd}: the red group stays under the layer in between");
        assert_eq!(doc.node(frame).unwrap().children, vec![groups[1]], "{cmd}: the blue group stays in its frame");
        for g in &groups {
            assert!(matches!(doc.node(*g).unwrap().kind, NodeKind::BooleanOp { op: o } if o == op));
            assert!((area(&s, *g) - 5000.0).abs() < 1.0, "{cmd}: {}", area(&s, *g));
        }
        s.undo().unwrap();
        let doc = s.doc().unwrap();
        assert_eq!(doc.node(page).unwrap().children, vec![red, between, frame, bar]);
        assert_eq!(doc.node(frame).unwrap().children, vec![blue]);
    }
}

#[test]
fn a_layer_cut_inside_a_boolean_group_keeps_how_it_combined_there() {
    let mut s = Session::new();
    let base = id_of(&ex(&mut s, "shape.rectangle", json!({"x": -100, "y": -100, "width": 500, "height": 300}))["id"]).unwrap();
    let (red, blue, bar) = scene(&mut s);
    let outer = id_of(&ex(&mut s, "bool.subtract", json!({"ids": [base, red, blue, bar]}))["id"]).unwrap();
    ex(&mut s, "bool.union", json!({"ids": [red]}));
    let combines = |s: &Session, i: NodeId| s.doc().unwrap().node(i).unwrap().bool_op;
    let (red_op, blue_op) = (combines(&s, red), combines(&s, blue));
    assert_ne!(red_op, blue_op, "the red square adds to the outer group while the blue one cuts it");
    let groups = ids(&ex(&mut s, "bool.subtractEach", json!({"ids": [bar, blue, red]})));
    assert_eq!(s.doc().unwrap().node(outer).unwrap().children[1..], groups[..], "both results stay in the outer group");
    assert_eq!((combines(&s, groups[0]), combines(&s, groups[1])), (red_op, blue_op), "each result combines the way its layer did");
}

#[test]
fn a_cut_mask_still_masks_and_a_cut_layer_keeps_its_place_in_the_layout() {
    let mut s = Session::new();
    let (red, blue, bar) = scene(&mut s);
    ex(&mut s, "node.set", json!({"id": red, "props": {"isMask": true}}));
    let groups = ids(&ex(&mut s, "bool.subtractEach", json!({"ids": [bar, blue, red]})));
    let doc = s.doc().unwrap();
    assert!(doc.node(groups[0]).unwrap().is_mask, "the group masks what the layer masked");
    assert!(!doc.node(red).unwrap().is_mask && !doc.node(groups[1]).unwrap().is_mask);

    let mut s = Session::new();
    let frame =
        id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 100, "props": {"layout": "horizontal"}}))["id"]).unwrap();
    let wide = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 40, "height": 100, "parent": frame.0}))["id"]).unwrap();
    ex(&mut s, "node.set", json!({"id": wide, "props": {"sizingH": "fill", "constraints": {"horizontal": "right"}}}));
    let cutter = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 50, "width": 400, "height": 100}))["id"]).unwrap();
    let before = s.doc().unwrap().node(wide).unwrap().clone();
    let g = ids(&ex(&mut s, "bool.subtractEach", json!({"ids": [cutter, wide]})))[0];
    let n = s.doc().unwrap().node(g).unwrap();
    assert_eq!((&n.child_layout, n.constraints), (&before.child_layout, before.constraints), "the group sizes and pins like its layer");
}

#[test]
fn a_hidden_layer_in_a_cut_group_stays_as_it_was() {
    let mut s = Session::new();
    let (red, blue, bar) = scene(&mut s);
    let group = id_of(&ex(&mut s, "object.group", json!({"ids": [red, blue]}))["id"]).unwrap();
    ex(&mut s, "node.set", json!({"id": red, "props": {"visible": false}}));
    let groups = ids(&ex(&mut s, "bool.subtractEach", json!({"ids": [group, bar]})));
    let doc = s.doc().unwrap();
    assert_eq!(groups.len(), 1, "only the visible layer is cut");
    assert_eq!(doc.node(group).unwrap().children, vec![red, groups[0]]);
    assert_eq!(doc.node(red).unwrap().parent, Some(group), "the hidden layer is left where it was");
}
