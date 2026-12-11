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

fn text(s: &Session, id: NodeId) -> figcraft_doc::TextData {
    node(s, id).kind.text().unwrap().clone()
}

#[test]
fn only_the_field_edited_goes_over_and_the_rest_stays_each_variants_own() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    ex(&mut s, "node.set", json!({"id": bg_l, "props": {"stroke": "#000000", "strokeWeight": 1, "strokeAlign": "outside", "dashes": [4, 2]}}));
    ex(&mut s, "node.set", json!({"id": label_l, "props": {"letterSpacing": 3}}));
    let (stroke_l, spacing_l) = (node(&s, bg_l).stroke, text(&s, label_l).style.letter_spacing);
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));

    ex(&mut s, "node.set", json!({"id": bg_s, "props": {"strokeWeight": 5}}));
    let stroke = node(&s, bg_l).stroke;
    assert_eq!(stroke.weight, node(&s, bg_s).stroke.weight, "the weight went over");
    assert_eq!((stroke.align, stroke.dashes), (stroke_l.align, stroke_l.dashes), "its alignment and dashes are its own");

    ex(&mut s, "node.set", json!({"id": label_s, "props": {"fontSize": 30}}));
    assert_eq!(text(&s, label_l).style.font_size, text(&s, label_s).style.font_size, "the size went over");
    assert_eq!(text(&s, label_l).style.letter_spacing, spacing_l, "its letter spacing is its own");
}

#[test]
fn a_fill_goes_over_a_bound_fill_and_the_characters_own_fills() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (bg_s, bg_l) = (layer(&s, small, "Bg"), layer(&s, large, "Bg"));
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "ink", "type": "color", "value": "#111111"}));
    ex(&mut s, "variable.bind", json!({"ids": [bg_l], "field": "fill", "variable": "ink"}));
    ex(&mut s, "text.style", json!({"id": label_l, "start": 0, "end": 1, "textFills": ["#00ff00"]}));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));

    ex(&mut s, "node.set", json!({"id": bg_s, "props": {"fill": "#ff0000"}}));
    assert_eq!(fill(&s, bg_l), "FF0000", "the variable no longer writes its colour back");
    assert!(node(&s, bg_l).bound.is_empty(), "the edit took the fill off the variable");

    ex(&mut s, "node.set", json!({"id": label_s, "props": {"fill": "#0000ff"}}));
    let t = text(&s, label_l);
    assert!(t.style.fills.is_none() && t.runs.iter().all(|r| r.style.fills.is_none()), "every character shows the layer's fill");
    assert_eq!(fill(&s, label_l), "0000FF");
}

#[test]
fn a_move_goes_along_the_parents_axes_whatever_the_counterparts_turn() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    ex(&mut s, "node.set", json!({"id": label_l, "props": {"rotation": 90}}));
    let at = node(&s, label_l).transform.translation();
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    let to = x(&s, label_s) + 5.0;
    ex(&mut s, "node.set", json!({"id": label_s, "props": {"x": to}}));
    let now = node(&s, label_l).transform.translation();
    assert!((now.x - at.x - 5.0).abs() < 1e-9 && (now.y - at.y).abs() < 1e-9, "moved 5 to the right, not down: {at:?} to {now:?}");
}

#[test]
fn a_layer_of_another_type_at_the_same_path_takes_what_it_has() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let label_l = layer(&s, large, "Label");
    // In "Size=S" the Label is a rectangle.
    let label_s = layer(&s, small, "Label");
    ex(&mut s, "edit.delete", json!({"ids": [label_s]}));
    let rect = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 10, "parent": small, "props": {"name": "Label"}})));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    ex(&mut s, "node.set", json!({"id": rect, "props": {"fill": "#ff00ff", "cornerRadius": 4}}));
    assert_eq!(fill(&s, label_l), "FF00FF");
    assert!(node(&s, label_l).kind.text().is_some(), "still a text");
    healthy(&s);
}

/// "Size=S" and "Size=L" each with an instance of an "Icon" component (a "Glyph" in it), and a
/// "Badge": a plain frame with a "Glyph" in S, an instance of Icon renamed Badge in L.
fn icon_set(s: &mut Session) -> [NodeId; 2] {
    let f = idv(&ex(s, "frame.create", json!({"x": 0, "y": 300, "width": 20, "height": 20, "name": "Icon"})));
    ex(s, "shape.rectangle", json!({"x": 2, "y": 2, "width": 16, "height": 16, "parent": f, "props": {"name": "Glyph", "fill": "#333333"}}));
    let icon = idv(&ex(s, "component.create", json!({"ids": [f]})));
    let mut variants = Vec::new();
    for (k, size) in ["S", "L"].into_iter().enumerate() {
        let v = idv(&ex(s, "frame.create", json!({"x": k as f64 * 200.0, "y": 0, "width": 120, "height": 40, "name": format!("Size={size}")})));
        ex(s, "instance.create", json!({"component": icon, "x": 0, "y": 0, "parent": v}));
        if k == 0 {
            let b = idv(&ex(s, "frame.create", json!({"x": 40, "y": 0, "width": 20, "height": 20, "parent": v, "name": "Badge"})));
            ex(s, "shape.rectangle", json!({"x": 2, "y": 2, "width": 16, "height": 16, "parent": b, "props": {"name": "Glyph"}}));
        } else {
            let b = idv(&ex(s, "instance.create", json!({"component": icon, "x": 40, "y": 0, "parent": v})));
            ex(s, "node.set", json!({"id": b, "props": {"name": "Badge"}}));
        }
        variants.push(idv(&ex(s, "component.create", json!({"ids": [v]}))));
    }
    ex(s, "component.combineVariants", json!({"ids": variants.clone()}));
    [variants[0], variants[1]]
}

#[test]
fn detaching_an_instance_stays_in_its_variant() {
    let mut s = Session::new();
    let [small, large] = icon_set(&mut s);
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    let icon_s = layer(&s, small, "Icon");
    ex(&mut s, "component.detach", json!({"ids": [icon_s]}));
    let other = node(&s, layer(&s, large, "Icon"));
    assert!(matches!(other.kind, figcraft_doc::NodeKind::Instance { .. }), "the other variant's Icon is still an instance");
    healthy(&s);
}

#[test]
fn a_counterpart_inside_an_instance_takes_the_fill_but_not_the_move() {
    let mut s = Session::new();
    let [small, large] = icon_set(&mut s);
    let glyph_s = layer(&s, layer(&s, small, "Badge"), "Glyph");
    let glyph_l = layer(&s, layer(&s, large, "Badge"), "Glyph");
    let at = node(&s, glyph_l).transform;
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    s.begin_interaction("Move").unwrap();
    s.preview(|d, _| {
        let n = d.node_mut(glyph_s).unwrap();
        n.transform = figcraft_geom::Affine::translate((3.0, 0.0)) * n.transform;
        n.fills = vec![figcraft_color::Paint::solid(figcraft_color::Color::from_hex("#ff0000").unwrap())];
        Ok(())
    })
    .unwrap();
    s.commit_interaction().unwrap();
    assert_eq!(node(&s, glyph_l).transform, at, "a layer in an instance takes its place from its main");
    assert_eq!(fill(&s, glyph_l), "FF0000", "its fill is an override it takes");
    healthy(&s);
}

#[test]
fn text_typed_on_the_canvas_reaches_the_other_variants_in_one_step() {
    let mut s = Session::new();
    let [small, large, _] = set(&mut s);
    let (label_s, label_l) = (layer(&s, small, "Label"), layer(&s, large, "Label"));
    ex(&mut s, "component.multiEditVariants", json!({"on": true}));
    let steps = s.ds().unwrap().history.undo.len();
    crate::canvas::textedit::begin(&mut s, label_s, None, false).unwrap();
    crate::canvas::textedit::insert(&mut s, "Buy").unwrap();
    assert_eq!(text(&s, label_l).characters, "L", "the other variant follows when the edit ends");
    crate::canvas::textedit::end(&mut s).unwrap();
    assert_eq!(text(&s, label_l).characters, "Buy");
    assert_eq!(s.ds().unwrap().history.undo.len(), steps + 1, "one undo step");
    s.undo().unwrap();
    assert_eq!((text(&s, label_s).characters, text(&s, label_l).characters), ("S".to_string(), "L".to_string()));
}
