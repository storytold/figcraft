//! "Add auto layout" infers the flow from how the layers are arranged, not from which side of
//! the selection is longer (#2780).

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use figcraft_doc::{LayoutMode, NodeId, NodeKind};

fn id(v: &Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

fn rect(s: &mut Session, parent: Option<NodeId>, x: f64, y: f64, w: f64, h: f64) -> NodeId {
    let mut p = json!({"x": x, "y": y, "width": w, "height": h});
    if let (Some(parent), Some(o)) = (parent, p.as_object_mut()) {
        o.insert("parent".into(), json!(parent));
    }
    id(&s.execute("shape.rectangle", &p).unwrap())
}

fn add_layout(s: &mut Session, ids: &[NodeId]) -> NodeId {
    let r = s.execute("layout.add", &json!({"ids": ids})).unwrap();
    id_of(&r["ids"][0]).unwrap()
}

/// Top and bottom edges on the canvas, in the frame's child order.
fn stacked(s: &Session, frame: NodeId) -> Vec<(f64, f64)> {
    let doc = s.doc().unwrap();
    doc.node(frame)
        .unwrap()
        .children
        .iter()
        .map(|c| {
            let y = doc.world_transform(*c).as_coeffs()[5];
            (y, y + doc.node(*c).unwrap().height)
        })
        .collect()
}

#[test]
fn a_column_of_wide_blocks_stacks_vertically_with_its_spacing() {
    // Wider than tall overall, but each block sits under the previous one.
    let mut s = Session::new();
    let ids: Vec<NodeId> = [0.0, 80.0, 160.0].iter().map(|y| rect(&mut s, None, 0.0, *y, 300.0, 40.0)).collect();
    let f = add_layout(&mut s, &ids);
    let n = s.doc().unwrap().node(f).unwrap();
    let l = n.layout.clone().unwrap();
    assert_eq!((l.mode, l.gap, l.padding), (LayoutMode::Vertical, 40.0, [0.0; 4]));
    assert_eq!(n.children, ids);
    assert_eq!((n.width, n.height), (300.0, 200.0));
}

/// The arrangement attached to #2780: three 239 x 86 blocks stepping right as they go down.
const STAGGERED: [(f64, f64); 3] = [(0.0, 0.0), (97.0, 125.0), (196.0, 297.0)];

fn assert_stacked(s: &Session, f: NodeId, ids: &[NodeId]) {
    let n = s.doc().unwrap().node(f).unwrap();
    let l = n.layout.clone().unwrap();
    assert_eq!((l.mode, l.padding), (LayoutMode::Vertical, [0.0; 4]));
    assert_eq!(n.children, ids);
    // Lined up, the blocks leave no space beside them, and each sits below the one before.
    assert_eq!(n.width, 239.0);
    let edges = stacked(s, f);
    assert!(edges.windows(2).all(|p| p[1].0 > p[0].1), "{edges:?}");
    // The gap lies between the closest and the widest spacing the blocks had.
    assert!(l.gap > 39.0 && l.gap < 86.0, "{}", l.gap);
}

#[test]
fn a_staggered_column_in_a_frame_stacks_vertically_and_is_as_wide_as_one_block() {
    let mut s = Session::new();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 435, "height": 383})).unwrap());
    let ids: Vec<NodeId> = STAGGERED.iter().map(|(x, y)| rect(&mut s, Some(f), *x, *y, 239.0, 86.0)).collect();
    add_layout(&mut s, &[f]);
    assert_stacked(&s, f, &ids);
}

#[test]
fn a_staggered_column_wrapped_stacks_vertically_and_is_as_wide_as_one_block() {
    let mut s = Session::new();
    let ids: Vec<NodeId> = STAGGERED.iter().map(|(x, y)| rect(&mut s, None, *x, *y, 239.0, 86.0)).collect();
    let f = add_layout(&mut s, &ids);
    assert_stacked(&s, f, &ids);
}

#[test]
fn a_row_of_tall_blocks_flows_horizontally() {
    // Taller than wide overall, but the blocks sit side by side.
    let mut s = Session::new();
    let ids: Vec<NodeId> = [0.0, 60.0, 120.0].iter().map(|x| rect(&mut s, None, *x, 0.0, 40.0, 200.0)).collect();
    let f = add_layout(&mut s, &ids);
    let l = s.doc().unwrap().node(f).unwrap().layout.clone().unwrap();
    assert_eq!((l.mode, l.gap), (LayoutMode::Horizontal, 20.0));
}

#[test]
fn siblings_selected_in_two_frames_each_get_their_own_layout_in_their_own_direction() {
    let mut s = Session::new();
    let screen = |s: &mut Session, x: f64| id(&s.execute("frame.create", &json!({"x": x, "y": 0, "width": 400, "height": 400})).unwrap());
    let (a, b) = (screen(&mut s, 0.0), screen(&mut s, 600.0));
    // Positions inside each screen.
    let row = vec![rect(&mut s, Some(a), 20.0, 20.0, 60.0, 40.0), rect(&mut s, Some(a), 100.0, 20.0, 60.0, 40.0)];
    let column = vec![rect(&mut s, Some(b), 20.0, 20.0, 60.0, 40.0), rect(&mut s, Some(b), 20.0, 80.0, 60.0, 40.0)];
    let before = s.doc().unwrap().clone();
    let all: Vec<NodeId> = row.iter().chain(&column).copied().collect();
    let r = s.execute("layout.add", &json!({"ids": all})).unwrap();
    let made: Vec<NodeId> = r["ids"].as_array().unwrap().iter().filter_map(id_of).collect();
    assert_eq!(made.len(), 2, "one layout frame per screen");

    let check = |doc: &figcraft_doc::Document| {
        for (screen, pair, mode) in [(a, &row, LayoutMode::Horizontal), (b, &column, LayoutMode::Vertical)] {
            let f = *made.iter().find(|f| doc.node(**f).unwrap().parent == Some(screen)).expect("a layout frame in each screen");
            let n = doc.node(f).unwrap();
            assert_eq!(n.children, *pair);
            assert_eq!(n.layout.as_ref().unwrap().mode, mode);
            let (inner, outer) = (doc.world_bounds(f).unwrap(), doc.world_bounds(screen).unwrap());
            assert_eq!(inner.union(outer), outer, "the layout frame stays inside its screen");
        }
    };
    check(s.doc().unwrap());
    let bytes = figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
    check(&figcraft_format::load_bytes(&bytes).unwrap().0);

    s.execute("edit.undo", &json!({})).unwrap();
    let doc = s.doc().unwrap();
    for screen in [a, b] {
        assert_eq!(doc.node(screen).unwrap().children, before.node(screen).unwrap().children);
    }
    assert!(made.iter().all(|f| doc.node(*f).is_none()), "one undo takes both layout frames away");
}

#[test]
fn layers_selected_in_many_frames_keep_their_stacking_and_get_distinct_frame_names() {
    let mut s = Session::new();
    let mut pairs = Vec::new();
    for k in 0..4 {
        let screen = id(&s.execute("frame.create", &json!({"x": k as f64 * 500.0, "y": 0, "width": 400, "height": 400})).unwrap());
        pairs.push((screen, vec![rect(&mut s, Some(screen), 20.0, 20.0, 60.0, 40.0), rect(&mut s, Some(screen), 100.0, 20.0, 60.0, 40.0)]));
    }
    // Selected top layer first: each frame still stacks the pair as its screen did.
    let all: Vec<NodeId> = pairs.iter().flat_map(|(_, pair)| pair.iter().rev()).copied().collect();
    let r = s.execute("layout.add", &json!({"ids": all})).unwrap();
    let made: Vec<NodeId> = r["ids"].as_array().unwrap().iter().filter_map(id_of).collect();
    let doc = s.doc().unwrap();
    let mut names: Vec<&str> = doc.nodes().filter(|n| matches!(n.kind, NodeKind::Frame)).map(|n| n.name.as_str()).collect();
    for (screen, pair) in &pairs {
        let f = *made.iter().find(|f| doc.node(**f).unwrap().parent == Some(*screen)).expect("a layout frame in each screen");
        assert_eq!(doc.node(f).unwrap().children, *pair);
    }
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count, "every frame has a name of its own: {names:?}");
}

#[test]
fn the_layers_order_in_the_tree_does_not_change_the_direction() {
    // Two layers share a top edge and two share a left edge: sorting by one edge alone left the
    // result to the order the layers were made in.
    let boxes = [(0.0, 0.0), (200.0, 0.0), (200.0, 40.0)];
    let mode = |order: [usize; 3]| {
        let mut s = Session::new();
        let ids: Vec<NodeId> = order.iter().filter_map(|i| boxes.get(*i)).map(|(x, y)| rect(&mut s, None, *x, *y, 50.0, 20.0)).collect();
        let f = add_layout(&mut s, &ids);
        s.doc().unwrap().node(f).unwrap().layout.clone().unwrap().mode
    };
    assert_eq!(mode([0, 1, 2]), mode([1, 0, 2]));
    assert_eq!(mode([0, 1, 2]), mode([0, 2, 1]));
}
