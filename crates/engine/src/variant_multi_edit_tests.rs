//! Editing matching layers in all variants together (`component.multiEditVariants`).

use serde_json::json;

use crate::Session;
use crate::components::tests::{ex, fill, healthy, idv, kids, node};
use figcraft_doc::NodeId;

/// A set of three variants: "Size=S" and "Size=L" each with a "Bg" rectangle and a "Label" text
/// (placed differently), "Size=XL" with a "Bg" only. Returns the variants.
fn set(s: &mut Session) -> [NodeId; 3] {
    let mut variants = Vec::new();
    for (k, size) in ["S", "L", "XL"].into_iter().enumerate() {
        let f = idv(&ex(s, "frame.create", json!({"x": k as f64 * 200.0, "y": 0, "width": 120, "height": 40, "name": format!("Size={size}")})));
        ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 120, "height": 40, "parent": f, "props": {"name": "Bg", "fill": "#eeeeee"}}));
        if size != "XL" {
            let props = json!({"name": "Label", "fill": "#222222"});
            ex(s, "text.create", json!({"text": size, "x": 10 + 20 * k, "y": 10, "parent": f, "props": props}));
        }
        variants.push(idv(&ex(s, "component.create", json!({"ids": [f]}))));
    }
    ex(s, "component.combineVariants", json!({"ids": variants.clone()}));
    [variants[0], variants[1], variants[2]]
}

fn layer(s: &Session, variant: NodeId, name: &str) -> NodeId {
    kids(s, variant).into_iter().find(|c| node(s, *c).name == name).unwrap()
}

fn x(s: &Session, id: NodeId) -> f64 {
    node(s, id).transform.translation().x
}

#[test]
fn an_edit_reaches_the_matching_layer_in_every_variant_in_one_step() {
    let mut s = Session::new();
    let [small, large, xl] = set(&mut s);
    let i = idv(&ex(&mut s, "instance.create", json!({"component": large, "x": 0, "y": 200})));
    assert_eq!(ex(&mut s, "component.multiEditVariants", json!({}))["on"], true);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    let bg_l = layer(&s, large, "Bg");
    let xl_before = s.doc().unwrap().subtree(xl).into_iter().map(|id| node(&s, id)).collect::<Vec<_>>();
    let (chars_l, x_l) = (node(&s, label_l).kind.text().unwrap().characters.clone(), x(&s, label_l));
    let steps = s.ds().unwrap().history.undo.len();

    ex(&mut s, "node.set", json!({"id": label_s, "props": {"fill": "#ff0000"}}));
    assert_eq!(fill(&s, label_l), fill(&s, label_s), "the other variant's Label took the fill");
    assert_eq!(node(&s, label_l).kind.text().unwrap().characters, chars_l, "only the edited field went over");
    assert_eq!(x(&s, label_l), x_l, "its place stays its own");
    assert_eq!(fill(&s, bg_l), "EEEEEE", "other layers are left alone");
    let xl_after = s.doc().unwrap().subtree(xl).into_iter().map(|id| node(&s, id)).collect::<Vec<_>>();
    assert_eq!(xl_after, xl_before, "a variant without a Label is left alone");
    let copy = kids(&s, i).into_iter().find(|c| node(&s, *c).name == "Label").unwrap();
    assert_eq!(fill(&s, copy), fill(&s, label_s), "instances of the other variant follow");
    healthy(&s);
    assert_eq!(s.ds().unwrap().history.undo.len(), steps + 1, "one undo step");

    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(fill(&s, label_l), "222222", "undo takes back every variant's edit");
    assert_eq!(fill(&s, label_s), "222222");
}

#[test]
fn a_move_goes_to_each_matching_layer_from_where_it_is() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    let (xs, xl) = (x(&s, label_s), x(&s, label_l));
    ex(&mut s, "node.set", json!({"id": label_s, "props": {"x": xs + 5.0}}));
    assert!((x(&s, label_l) - (xl + 5.0)).abs() < 1e-9, "moved by the same amount, not to the same place");
}

#[test]
fn a_drag_on_the_canvas_reaches_the_other_variants_once_per_gesture() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    let xl = x(&s, label_l);
    let steps = s.ds().unwrap().history.undo.len();
    s.begin_interaction("Move").unwrap();
    // Each frame of a drag starts again from where the gesture began.
    for dx in [3.0, 10.0] {
        s.preview(|d, _| {
            let n = d.node_mut(label_s).unwrap();
            n.transform = figcraft_geom::Affine::translate((dx, 0.0)) * n.transform;
            Ok(())
        })
        .unwrap();
    }
    s.commit_interaction().unwrap();
    assert!((x(&s, label_l) - (xl + 10.0)).abs() < 1e-9, "the other Label moved with the last frame, not with every frame");
    assert_eq!(s.ds().unwrap().history.undo.len(), steps + 1);
}

#[test]
fn with_the_mode_off_edits_stay_in_their_variant() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    assert_eq!(ex(&mut s, "component.multiEditVariants", json!({}))["on"], false);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    ex(&mut s, "node.set", json!({"id": label_s, "props": {"fill": "#ff0000"}}));
    assert_ne!(fill(&s, label_l), fill(&s, label_s));
}
