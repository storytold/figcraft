//! `vector.edit.position`: with several points, a number sets every selected point's own
//! coordinate, and `{add}`, `{mul}`, `{div}` apply to each point's own.

use serde_json::json;

use super::tests::{ex, net, rect};
use super::*;
use crate::Session;

/// Every point in the parent's coordinates (the layer re-fits its box after an edit, so its own
/// coordinates shift).
fn xs(s: &Session, id: NodeId) -> Vec<(f64, f64)> {
    let t = s.doc().unwrap().node(id).unwrap().transform;
    net(s, id).vertices.iter().map(|v| t * v.point()).map(|p| (p.x, p.y)).collect()
}

fn parent_xy(s: &Session) -> Vec<(f64, f64)> {
    let ve = s.ds().unwrap().vector_edit.clone().unwrap();
    selected_parent_points(s.doc().unwrap(), &ve).iter().map(|p| (p.x, p.y)).collect()
}

fn undo_steps(s: &Session) -> usize {
    s.ds().unwrap().history.undo.len()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[test]
fn a_number_sets_every_selected_points_own_coordinate() {
    let mut s = Session::new();
    let id = rect(&mut s);
    let before = xs(&s, id);
    ex(&mut s, "vector.edit.select", json!({"vertices": [0, 1]}));
    // The rectangle's points 0 and 1 differ in x; both end at -200 and keep their y.
    assert!(!near(before[0].0, before[1].0));
    ex(&mut s, "vector.edit.position", json!({"x": -200}));
    let after = xs(&s, id);
    assert!(near(after[0].0, -200.0) && near(after[1].0, -200.0), "{after:?}");
    assert!(near(after[0].1, before[0].1) && near(after[1].1, before[1].1));
    assert_eq!(after[2], before[2]);
    // One undo step restores.
    assert!(s.undo().unwrap());
    assert_eq!(xs(&s, id), before);
}

#[test]
fn one_point_sets_its_own_coordinates() {
    let mut s = Session::new();
    let id = rect(&mut s);
    let before = xs(&s, id);
    ex(&mut s, "vector.edit.select", json!({"vertices": [2]}));
    ex(&mut s, "vector.edit.position", json!({"x": 7, "y": 9}));
    let after = xs(&s, id);
    assert!(near(after[2].0, 7.0) && near(after[2].1, 9.0));
    assert_eq!(after[0], before[0]);
}

#[test]
fn relative_edits_apply_to_each_points_own_value() {
    let mut s = Session::new();
    let id = rect(&mut s);
    let before = xs(&s, id);
    ex(&mut s, "vector.edit.select", json!({"vertices": [0, 1]}));
    ex(&mut s, "vector.edit.position", json!({"x": {"add": 10}}));
    let a = xs(&s, id);
    assert!(near(a[0].0, before[0].0 + 10.0) && near(a[1].0, before[1].0 + 10.0), "{a:?}");
    ex(&mut s, "vector.edit.position", json!({"y": {"mul": 2}}));
    let b = xs(&s, id);
    assert!(near(b[0].1, a[0].1 * 2.0) && near(b[1].1, a[1].1 * 2.0), "{b:?}");
    ex(&mut s, "vector.edit.position", json!({"x": {"div": 2}}));
    let c = xs(&s, id);
    assert!(near(c[0].0, a[0].0 / 2.0) && near(c[1].0, a[1].0 / 2.0), "{c:?}");
}

#[test]
fn a_point_keeps_its_handles_relative_to_it() {
    let mut s = Session::new();
    let id = rect(&mut s);
    ex(&mut s, "vector.edit.select", json!({"vertices": [1]}));
    ex(&mut s, "vector.edit.smooth", json!({}));
    let before = net(&s, id);
    assert!(before.segments.iter().any(|g| g.ta != (0.0, 0.0) || g.tb != (0.0, 0.0)));
    ex(&mut s, "vector.edit.select", json!({"vertices": [0, 1]}));
    ex(&mut s, "vector.edit.position", json!({"x": {"add": 25}}));
    let after = net(&s, id);
    let tangents = |n: &VectorNetwork| n.segments.iter().map(|g| (g.ta, g.tb)).collect::<Vec<_>>();
    assert_eq!(tangents(&before), tangents(&after));
}

#[test]
fn the_values_are_in_the_parents_coordinates() {
    let mut s = Session::new();
    let r = ex(&mut s, "shape.rectangle", json!({"x": 40, "y": 30, "width": 100, "height": 100}));
    let id = crate::params::id_of(&r["id"]).unwrap();
    ex(&mut s, "vector.edit.begin", json!({"id": id}));
    ex(&mut s, "vector.edit.select", json!({"vertices": [0, 1]}));
    let before = parent_xy(&s);
    assert!(near(before[0].0, 40.0), "{before:?}");
    ex(&mut s, "vector.edit.position", json!({"x": 10}));
    let after = parent_xy(&s);
    assert!(near(after[0].0, 10.0) && near(after[1].0, 10.0), "{after:?}");
    assert!(near(after[0].1, before[0].1));
}

#[test]
fn moving_every_point_by_one_offset_carries_the_regions_paint_frame() {
    // `{add}` on every point is a plain translation: the region's paint frame goes with the
    // points, as when they are dragged together.
    let mut s = Session::new();
    let id = rect(&mut s);
    {
        let node = s.doc_mut().unwrap().get_mut(id).unwrap();
        let NodeKind::Vector { network } = &mut node.kind else { panic!("expected a vector") };
        assert!(!network.regions.is_empty(), "the rectangle has a region");
        for region in &mut network.regions {
            region.paint_space = Some(figcraft_doc::RegionPaintSpace { width: 100.0, height: 100.0, transform: Affine::IDENTITY });
        }
    }
    let frame = |s: &Session| {
        let world = s.doc().unwrap().world_transform(id);
        world * net(s, id).regions[0].paint_space.as_ref().unwrap().transform
    };
    let before = frame(&s);
    let all: Vec<usize> = (0..net(&s, id).vertices.len()).collect();
    ex(&mut s, "vector.edit.select", json!({"vertices": all}));
    ex(&mut s, "vector.edit.position", json!({"x": {"add": 10}}));
    let (want, got) = ((Affine::translate((10.0, 0.0)) * before).as_coeffs(), frame(&s).as_coeffs());
    assert!(want.iter().zip(got).all(|(a, b)| near(*a, b)), "{got:?} vs {want:?}");
}

#[test]
fn junk_is_refused_and_changes_nothing() {
    let mut s = Session::new();
    let id = rect(&mut s);
    let before = xs(&s, id);
    ex(&mut s, "vector.edit.select", json!({"vertices": [0, 1]}));
    let steps = undo_steps(&s);
    for junk in [
        json!({"x": {"div": 0}}),
        json!({"x": {"pow": 2}}),
        json!({"x": "a"}),
        json!({"x": {"add": 1, "mul": 2}}),
        json!({"y": {"add": "x"}}),
        json!({"x": {}}),
        json!({"x": [1]}),
        json!({"x": true}),
        json!({"x": {"add": true}}),
        // A valid x with a refused y changes neither.
        json!({"x": 5, "y": {"div": 0}}),
        // Point 1's x of 100 overflows; point 0's 0 alone would not.
        json!({"x": {"mul": 1e308}}),
    ] {
        assert!(s.execute("vector.edit.position", &junk).is_err(), "{junk}");
    }
    assert_eq!(xs(&s, id), before);
    assert_eq!(undo_steps(&s), steps, "a refused edit leaves no undo step");
}

#[test]
fn nothing_selected_is_refused() {
    let mut s = Session::new();
    let id = rect(&mut s);
    ex(&mut s, "vector.edit.select", json!({"vertices": []}));
    let (before, steps) = (xs(&s, id), undo_steps(&s));
    assert!(parent_xy(&s).is_empty());
    let err = s.execute("vector.edit.position", &json!({"x": 5})).unwrap_err();
    assert!(err.to_string().contains("select points"), "{err}");
    assert_eq!((xs(&s, id), undo_steps(&s)), (before, steps));
}

/// Two open paths edited at once, point 0 of each selected (x 0 and 300, y 50 both).
fn two_layers(s: &mut Session) -> (NodeId, NodeId) {
    let mut line = |p: serde_json::Value| crate::params::id_of(&ex(s, "vector.create", json!({"points": p, "closed": false}))["id"]).unwrap();
    let (a, b) = (line(json!([[0, 50], [100, 80]])), line(json!([[300, 50], [400, 90]])));
    ex(s, "vector.edit.begin", json!({"ids": [a, b]}));
    ex(s, "vector.edit.select", json!({"id": a, "vertices": [0]}));
    ex(s, "vector.edit.select", json!({"id": b, "vertices": [0], "add": true}));
    (a, b)
}

#[test]
fn the_points_of_every_edited_layer_are_read_and_set_in_one_step() {
    let mut s = Session::new();
    let (a, b) = two_layers(&mut s);
    // The active layer's points come first; selecting in b made b the active one.
    let mut read = parent_xy(&s);
    read.sort_by(|p, q| p.0.total_cmp(&q.0));
    assert_eq!(read.len(), 2, "{read:?}");
    assert!(near(read[0].0, 0.0) && near(read[1].0, 300.0) && near(read[0].1, 50.0) && near(read[1].1, 50.0), "{read:?}");
    let (ba, bb, steps) = (xs(&s, a), xs(&s, b), undo_steps(&s));
    ex(&mut s, "vector.edit.position", json!({"x": 20}));
    let (na, nb) = (xs(&s, a), xs(&s, b));
    assert!(near(na[0].0, 20.0) && near(nb[0].0, 20.0), "{na:?} {nb:?}");
    assert!(near(na[0].1, 50.0) && near(nb[0].1, 50.0));
    assert!(near(na[1].0, 100.0) && near(nb[1].0, 400.0), "unselected points stay");
    assert_eq!(undo_steps(&s), steps + 1);
    assert!(s.undo().unwrap());
    assert_eq!((xs(&s, a), xs(&s, b)), (ba, bb), "one undo restores both layers");
}

#[test]
fn relative_edits_apply_to_each_point_in_every_layer() {
    let mut s = Session::new();
    let (a, b) = two_layers(&mut s);
    ex(&mut s, "vector.edit.position", json!({"x": {"add": 10}}));
    assert!(near(xs(&s, a)[0].0, 10.0) && near(xs(&s, b)[0].0, 310.0));
    ex(&mut s, "vector.edit.position", json!({"x": {"mul": 2}}));
    assert!(near(xs(&s, a)[0].0, 20.0) && near(xs(&s, b)[0].0, 620.0));
}

#[test]
fn only_another_layers_points_are_still_set() {
    let mut s = Session::new();
    let (a, b) = two_layers(&mut s);
    ex(&mut s, "vector.edit.select", json!({"id": a, "vertices": []}));
    ex(&mut s, "vector.edit.select", json!({"id": b, "vertices": [1], "add": true}));
    // Make a active again, keeping b's selection: only the layer that isn't active has points.
    ex(&mut s, "vector.edit.select", json!({"id": a, "add": true}));
    let ve = s.ds().unwrap().vector_edit.clone().unwrap();
    assert!(ve.id == a && ve.vertices.is_empty() && ve.segments.is_empty(), "a is active with nothing selected");
    assert_eq!(parent_xy(&s), vec![(400.0, 90.0)], "b's point is read");
    ex(&mut s, "vector.edit.position", json!({"y": 70}));
    assert!(near(xs(&s, b)[1].1, 70.0));
    assert_eq!(xs(&s, a), vec![(0.0, 50.0), (100.0, 80.0)]);
}

#[test]
fn a_value_refused_in_one_layer_changes_no_layer() {
    let mut s = Session::new();
    let (a, b) = two_layers(&mut s);
    // Make a active (keeping both selections) so its valid point is worked out before b's.
    ex(&mut s, "vector.edit.select", json!({"id": a, "add": true}));
    assert_eq!(s.ds().unwrap().vector_edit.as_ref().unwrap().id, a);
    let (ba, bb, steps) = (xs(&s, a), xs(&s, b), undo_steps(&s));
    // Layer b's x of 300 overflows; layer a's 0 alone would not.
    assert!(s.execute("vector.edit.position", &json!({"x": {"mul": 1e308}})).is_err());
    assert_eq!((xs(&s, a), xs(&s, b), undo_steps(&s)), (ba, bb, steps));
}
