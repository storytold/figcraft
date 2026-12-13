//! "Add auto layout" on layers lined up in rows and columns gives them a grid (#2781).

use serde_json::json;

use crate::Session;
use crate::params::id_of;
use figcraft_doc::{LayoutMode, NodeId};

fn rect(s: &mut Session, x: f64, y: f64) -> NodeId {
    id_of(&s.execute("shape.rectangle", &json!({"x": x, "y": y, "width": 40, "height": 40})).unwrap()["id"]).unwrap()
}

fn add_layout(s: &mut Session, ids: &[NodeId]) -> NodeId {
    let r = s.execute("layout.add", &json!({"ids": ids})).unwrap();
    id_of(&r["ids"][0]).unwrap()
}

fn canvas(s: &Session, node: NodeId) -> (f64, f64) {
    let c = s.doc().unwrap().world_transform(node).as_coeffs();
    (c[4], c[5])
}

#[test]
fn blocks_in_two_rows_of_three_become_a_grid_that_keeps_them_in_place() {
    let mut s = Session::new();
    // Columns 20 apart, rows 30 apart, made out of reading order, one a pixel off its row.
    let at = [(60.0, 71.0), (0.0, 0.0), (120.0, 70.0), (60.0, 0.0), (0.0, 70.0), (120.0, 0.0)];
    let ids: Vec<NodeId> = at.iter().map(|(x, y)| rect(&mut s, *x, *y)).collect();
    let f = add_layout(&mut s, &ids);
    let n = s.doc().unwrap().node(f).unwrap();
    let l = n.layout.clone().unwrap();
    assert_eq!((l.mode, l.grid_rows, l.grid_columns), (LayoutMode::Grid, 2, 3));
    assert_eq!((l.gap, l.cross_gap, l.padding), (20.0, 30.0, [0.0; 4]));
    // Row by row, left to right.
    let by_index = |i: usize| ids.get(i).copied().unwrap();
    assert_eq!(n.children, [1, 3, 5, 4, 0, 2].map(by_index));
    // Each block stays within a pixel of where it was.
    for (id, (x, y)) in ids.iter().zip(at) {
        let (cx, cy) = canvas(&s, *id);
        assert!((cx - x).abs() <= 1.0 && (cy - y).abs() <= 1.0, "{id:?} moved from {x},{y} to {cx},{cy}");
    }
}

#[test]
fn a_row_with_some_jitter_stays_a_horizontal_list() {
    let mut s = Session::new();
    let ids: Vec<NodeId> = [(0.0, 0.0), (60.0, 6.0), (120.0, -4.0), (180.0, 3.0)].iter().map(|(x, y)| rect(&mut s, *x, *y)).collect();
    let f = add_layout(&mut s, &ids);
    let l = s.doc().unwrap().node(f).unwrap().layout.clone().unwrap();
    assert_eq!((l.mode, l.gap), (LayoutMode::Horizontal, 20.0));
}
