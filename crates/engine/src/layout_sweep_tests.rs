//! The auto layout tidy sweep: `layout.fixSweep` and `layout.detachAbsolutes` (#2325).

use crate::{Session, params};
use figcraft_doc::{Node, NodeId};
use serde_json::{Value, json};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn node(s: &Session, id: NodeId) -> Node {
    s.doc().unwrap().node(id).unwrap().clone()
}

fn rect(s: &mut Session, parent: NodeId) -> NodeId {
    params::id_of(&ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 40, "height": 20, "parent": parent}))["id"]).unwrap()
}

fn ids(v: &Value) -> Vec<NodeId> {
    v.as_array().unwrap().iter().filter_map(params::id_of).collect()
}

fn steps(s: &Session) -> usize {
    s.ds().unwrap().history.undo.len()
}

/// A row with off-pixel spacing: two layers in the flow, one absolute layer left where the flow
/// put it (`stray`) and one absolute layer pinned to the top right corner (`badge`).
fn fixture(s: &mut Session) -> (NodeId, NodeId, NodeId) {
    let f =
        params::id_of(&ex(s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 100, "props": {"layout": "horizontal"}}))["id"]).unwrap();
    ex(s, "node.set", json!({"id": f, "props": {"gap": 9.6, "padding": 10.4}}));
    rect(s, f);
    rect(s, f);
    let stray = rect(s, f);
    let badge = rect(s, f);
    ex(s, "node.set", json!({"ids": [stray, badge], "props": {"absolute": true}}));
    ex(s, "node.set", json!({"id": badge, "props": {"x": 260, "y": 0}}));
    (f, stray, badge)
}

#[test]
fn fix_sweep_rounds_spacing_and_reflows_the_stray_layer_once() {
    let mut s = Session::new();
    let (f, stray, badge) = fixture(&mut s);
    let badge_at = node(&s, badge).transform;
    let before = steps(&s);
    let r = ex(&mut s, "layout.fixSweep", json!({"ids": [f]}));
    assert_eq!((ids(&r["rounded"]), ids(&r["detached"])), (vec![f], vec![stray]));
    let l = node(&s, f).layout.clone().unwrap();
    assert!([l.gap, l.cross_gap].iter().chain(&l.padding).all(|v| v.fract() == 0.0), "spacing is whole: {l:?}");
    assert!(!node(&s, stray).child_layout.absolute);
    let c = node(&s, stray).transform.as_coeffs();
    assert!(c[4].fract() == 0.0 && c[5].fract() == 0.0, "the stray layer sits on the rounded flow");
    assert!(node(&s, badge).child_layout.absolute, "a layer pinned away from the flow stays pinned");
    assert_eq!(node(&s, badge).transform, badge_at);
    assert_eq!(steps(&s), before + 1, "one undo step");
    // A second run is a no-op: nothing reported, no step recorded.
    let again = ex(&mut s, "layout.fixSweep", json!({"ids": [f]}));
    assert!(ids(&again["rounded"]).is_empty() && ids(&again["detached"]).is_empty());
    assert_eq!(steps(&s), before + 1);
    // One undo brings back the whole sweep.
    s.undo().unwrap();
    assert!(node(&s, stray).child_layout.absolute);
    assert_eq!(node(&s, f).layout.clone().unwrap().gap, 9.6);
}

#[test]
fn detach_absolutes_leaves_spacing_alone() {
    let mut s = Session::new();
    let (f, stray, badge) = fixture(&mut s);
    ex(&mut s, "node.set", json!({"id": f, "props": {"padding": 10}}));
    let r = ex(&mut s, "layout.detachAbsolutes", json!({"ids": [f]}));
    assert_eq!((ids(&r["rounded"]), ids(&r["detached"])), (vec![], vec![stray]));
    assert_eq!(node(&s, f).layout.clone().unwrap().gap, 9.6);
    assert!(node(&s, badge).child_layout.absolute);
}

#[test]
fn sweep_skips_instance_contents_and_needs_targets() {
    let mut s = Session::new();
    let (f, _, _) = fixture(&mut s);
    let comp = params::id_of(&ex(&mut s, "component.create", json!({"ids": [f]}))["id"]).unwrap();
    let inst = params::id_of(&ex(&mut s, "instance.create", json!({"component": comp, "x": 400, "y": 0}))["id"]).unwrap();
    let r = ex(&mut s, "layout.fixSweep", json!({"ids": [inst]}));
    assert!(ids(&r["rounded"]).is_empty() && ids(&r["detached"]).is_empty(), "an instance follows its main: {r}");
    s.execute("select.none", &json!({})).unwrap();
    assert!(s.execute("layout.detachAbsolutes", &json!({})).is_err(), "nothing selected");
}
