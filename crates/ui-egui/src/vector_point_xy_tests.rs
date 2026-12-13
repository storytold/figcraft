//! The vector edit panel's Point section: X and Y show the value the selected points share, or
//! "Mixed", and a typed value sets every selected point's own coordinate.

use egui::{Key, Modifiers};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::field_tests::{field, scrub, type_into, undo_steps};
use crate::layers_drag_tests::Ui;

/// A 100 × 60 rectangle at the origin, selected and in vector edit mode (points clockwise from
/// the top left), and its id.
pub(crate) fn setup() -> (Ui, NodeId) {
    let mut s = Session::new();
    let r = s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 100, "height": 60})).unwrap();
    let id = NodeId(r["id"].as_u64().unwrap());
    s.execute("select.set", &json!({"ids": [id]})).unwrap();
    s.execute("vector.edit.begin", &json!({"id": id})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    (u, id)
}

fn xs(u: &Ui, id: NodeId) -> Vec<(f64, f64)> {
    let doc = u.app.session.doc().unwrap();
    // In the parent's coordinates: the layer re-fits its box after an edit.
    let t = doc.node(id).unwrap().transform;
    figcraft_engine::vectoredit::network(doc, id).unwrap().vertices.iter().map(|v| t * v.point()).map(|p| (p.x, p.y)).collect()
}

#[test]
fn x_reads_mixed_for_points_that_differ_and_typing_sets_every_point() {
    let (mut u, id) = setup();
    u.app.session.execute("vector.edit.select", &json!({"vertices": [0, 1]})).unwrap();
    let before = xs(&u, id);
    // Points 0 and 1 share their y but not their x.
    assert_eq!(field(&mut u, "X").1, "Mixed");
    assert_eq!(field(&mut u, "Y").1, "0");
    type_into(&mut u, "X", "-200", Key::Enter);
    let after = xs(&u, id);
    assert_eq!((after[0].0, after[1].0), (-200.0, -200.0));
    assert_eq!((after[0].1, after[1].1), (before[0].1, before[1].1));
    assert_eq!(field(&mut u, "X").1, "-200", "the points share an x now");
    // A relative edit of a Mixed field goes to each point from its own value.
    u.app.session.execute("vector.edit.select", &json!({"vertices": [1, 2]})).unwrap();
    assert_eq!(field(&mut u, "X").1, "Mixed");
    let b = xs(&u, id);
    type_into(&mut u, "X", "+10", Key::Enter);
    let a = xs(&u, id);
    assert_eq!((a[1].0, a[2].0), (b[1].0 + 10.0, b[2].0 + 10.0));
}

#[test]
fn one_point_shows_its_own_value() {
    let (mut u, id) = setup();
    u.app.session.execute("vector.edit.select", &json!({"vertices": [2]})).unwrap();
    let p = xs(&u, id)[2];
    assert_eq!(field(&mut u, "X").1, format!("{}", p.0));
    assert_eq!(field(&mut u, "Y").1, format!("{}", p.1));
}

#[test]
fn a_shared_value_scrubs_every_point_in_one_step_and_mixed_does_not_scrub() {
    let (mut u, id) = setup();
    // Points 0 and 1 share their y: a scrub moves both to the same new y, as one undo step.
    u.app.session.execute("vector.edit.select", &json!({"vertices": [0, 1]})).unwrap();
    let (before, steps) = (xs(&u, id), undo_steps(&u));
    scrub(&mut u, "Y", 20.0, Modifiers::NONE);
    let after = xs(&u, id);
    assert!(after[0].1 > before[0].1, "the scrub moved y: {before:?} -> {after:?}");
    assert_eq!(after[0].1, after[1].1, "both points take the scrubbed value");
    assert_eq!((after[0].0, after[1].0), (before[0].0, before[1].0), "x is untouched");
    assert_eq!(undo_steps(&u), steps + 1, "one undo step for the whole scrub");
    // Their x differs (Mixed): there is no value to scrub from, so nothing moves.
    assert_eq!(field(&mut u, "X").1, "Mixed");
    let (before, steps) = (xs(&u, id), undo_steps(&u));
    scrub(&mut u, "X", 20.0, Modifiers::NONE);
    assert_eq!((xs(&u, id), undo_steps(&u)), (before, steps));
}

/// Two open paths edited at once: a at x 0 and 100, b at x 300 and 400.
fn two_layers() -> (Ui, NodeId, NodeId) {
    let mut s = Session::new();
    let mut make =
        |pts: serde_json::Value| NodeId(s.execute("vector.create", &json!({"points": pts, "closed": false})).unwrap()["id"].as_u64().unwrap());
    let a = make(json!([[0, 50], [100, 80]]));
    let b = make(json!([[300, 50], [400, 90]]));
    s.execute("vector.edit.begin", &json!({"ids": [a, b]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    (u, a, b)
}

#[test]
fn x_and_y_cover_the_points_of_every_edited_layer() {
    let (mut u, a, b) = two_layers();
    u.app.session.execute("vector.edit.select", &json!({"id": a, "vertices": [0]})).unwrap();
    u.app.session.execute("vector.edit.select", &json!({"id": b, "vertices": [0], "add": true})).unwrap();
    // The two points share y 50 but not x.
    assert_eq!(field(&mut u, "X").1, "Mixed");
    assert_eq!(field(&mut u, "Y").1, "50");
    let steps = undo_steps(&u);
    type_into(&mut u, "X", "20", Key::Enter);
    assert_eq!((xs(&u, a)[0].0, xs(&u, b)[0].0), (20.0, 20.0), "each point in its own layer");
    assert_eq!((xs(&u, a)[1].0, xs(&u, b)[1].0), (100.0, 400.0), "unselected points stay");
    assert_eq!(undo_steps(&u), steps + 1, "one undo step for both layers");
    assert_eq!(field(&mut u, "X").1, "20");
    u.app.session.undo().unwrap();
    assert_eq!((xs(&u, a)[0].0, xs(&u, b)[0].0), (0.0, 300.0), "one undo restores both");
    // A relative edit goes to each point from its own value.
    type_into(&mut u, "X", "+10", Key::Enter);
    assert_eq!((xs(&u, a)[0].0, xs(&u, b)[0].0), (10.0, 310.0));
}

#[test]
fn the_fields_show_when_only_another_edited_layer_has_points_selected() {
    let (mut u, a, b) = two_layers();
    u.app.session.execute("vector.edit.select", &json!({"id": a, "vertices": []})).unwrap();
    u.app.session.execute("vector.edit.select", &json!({"id": b, "vertices": [1], "add": true})).unwrap();
    // Make a active again, keeping b's selection: only the layer that isn't active has points.
    u.app.session.execute("vector.edit.select", &json!({"id": a, "add": true})).unwrap();
    let ve = u.app.session.ds().unwrap().vector_edit.clone().unwrap();
    assert!(ve.id == a && ve.vertices.is_empty() && ve.segments.is_empty(), "a is active with nothing selected");
    assert_eq!(field(&mut u, "X").1, "400");
    assert_eq!(field(&mut u, "Y").1, "90");
    type_into(&mut u, "Y", "70", Key::Enter);
    assert_eq!(xs(&u, b)[1].1, 70.0);
    assert_eq!(xs(&u, a), vec![(0.0, 50.0), (100.0, 80.0)]);
}
