//! Vector regions whose fills follow a shared paint style or variables: style and variable edits
//! recolour them, a hand edit of their fills detaches them, and edits of the shape keep the link.

use figcraft_color::{Color, Paint, PaintKind};
use figcraft_doc::{NodeId, NodeKind, Region, Segment, VectorNetwork, Vertex, WindingRule};
use figcraft_geom::Affine;
use serde_json::json;

use super::tests::{ex, net};
use crate::Session;

/// Two 100 squares side by side, each a region with its own red fill.
fn two_squares() -> VectorNetwork {
    let mut n = VectorNetwork::default();
    for x0 in [0.0, 200.0] {
        let v0 = n.vertices.len();
        for (x, y) in [(x0, 0.0), (x0 + 100.0, 0.0), (x0 + 100.0, 100.0), (x0, 100.0)] {
            n.vertices.push(Vertex::new(x, y));
        }
        let s0 = n.segments.len();
        for k in 0..4 {
            n.segments.push(Segment::line(v0 + k, v0 + (k + 1) % 4));
        }
        n.regions.push(Region {
            loops: vec![(s0..s0 + 4).collect()],
            winding: WindingRule::NonZero,
            fills: Some(vec![Paint::solid(Color::from_rgb8_const(0xFF, 0, 0))]),
            ..Default::default()
        });
    }
    n
}

/// A vector of [`two_squares`] whose first region is linked to a new paint style `Brand` (red);
/// the style's id.
fn linked_vector(s: &mut Session) -> (NodeId, String) {
    let r = ex(s, "vector.create", json!({"points": [[0, 0], [10, 0], [10, 10]], "closed": true}));
    let id = crate::params::id_of(&r["id"]).unwrap();
    let st = ex(s, "style.create", json!({"type": "paint", "name": "Brand", "value": ["#FF0000"]}));
    let sid = st["id"].as_str().unwrap().to_string();
    let doc = s.doc_mut().unwrap();
    let node = doc.get_mut(id).unwrap();
    let mut network = two_squares();
    network.regions[0].fill_style = Some(sid.clone());
    node.kind = NodeKind::Vector { network: network.into() };
    node.transform = Affine::IDENTITY;
    super::refit(doc, id).unwrap();
    (id, sid)
}

fn color(s: &Session, id: NodeId, region: usize) -> Color {
    match &net(s, id).regions[region].fills.as_ref().unwrap()[0].kind {
        PaintKind::Solid { color } => *color,
        k => panic!("{k:?}"),
    }
}

const BLUE: Color = Color::from_rgb8_const(0, 0, 0xFF);
const RED: Color = Color::from_rgb8_const(0xFF, 0, 0);
const GREEN: Color = Color::from_rgb8_const(0, 0xFF, 0);

#[test]
fn editing_the_style_recolours_the_linked_region_only() {
    let mut s = Session::new();
    let (id, sid) = linked_vector(&mut s);
    ex(&mut s, "style.update", json!({"style": sid, "value": ["#0000FF"]}));
    assert_eq!(color(&s, id, 0), BLUE, "the linked region follows its style");
    assert_eq!(color(&s, id, 1), RED, "the other region keeps its own fill");
    assert_eq!(net(&s, id).regions[0].fill_style.as_deref(), Some(sid.as_str()));
    // Undo puts the style and the region back.
    s.undo().unwrap();
    assert_eq!(color(&s, id, 0), RED);
}

#[test]
fn a_hand_edit_of_the_region_fill_detaches_it() {
    let mut s = Session::new();
    let (id, sid) = linked_vector(&mut s);
    ex(&mut s, "fill.set", json!({"ids": [id], "regions": [0], "index": 0, "color": "#00FF00"}));
    assert_eq!(color(&s, id, 0), GREEN);
    assert_eq!(net(&s, id).regions[0].fill_style, None, "a fill edited by hand leaves its style");
    // The style no longer reaches it.
    ex(&mut s, "style.update", json!({"style": sid, "value": ["#0000FF"]}));
    assert_eq!(color(&s, id, 0), GREEN);
}

#[test]
fn deleting_the_style_keeps_the_region_paints() {
    let mut s = Session::new();
    let (id, sid) = linked_vector(&mut s);
    ex(&mut s, "style.update", json!({"style": sid, "value": ["#0000FF"]}));
    ex(&mut s, "style.delete", json!({"style": sid}));
    let region = &net(&s, id).regions[0];
    assert_eq!(region.fill_style, None);
    assert_eq!(color(&s, id, 0), BLUE);
}

#[test]
fn moving_points_and_flattening_keep_the_link() {
    let mut s = Session::new();
    let (id, sid) = linked_vector(&mut s);
    ex(&mut s, "node.set", json!({"ids": [id], "x": 40, "y": 30}));
    let out = ex(&mut s, "vector.flatten", json!({"ids": [id]}));
    let flat = crate::params::id_of(&out["id"]).unwrap();
    let linked: Vec<usize> = net(&s, flat).regions.iter().enumerate().filter(|(_, r)| r.fill_style.is_some()).map(|(i, _)| i).collect();
    assert_eq!(linked.len(), 1, "{:?}", net(&s, flat).regions);
    ex(&mut s, "style.update", json!({"style": sid, "value": ["#0000FF"]}));
    assert_eq!(color(&s, flat, linked[0]), BLUE, "the flattened region still follows the style");
}

#[test]
fn a_bound_region_paint_follows_its_variable_until_edited() {
    let mut s = Session::new();
    let (id, _) = linked_vector(&mut s);
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "accent", "type": "color", "value": "#FF0000"}));
    let var = s.doc().unwrap().variables.get("accent").unwrap().id.clone();
    if let NodeKind::Vector { network } = &mut s.doc_mut().unwrap().get_mut(id).unwrap().kind {
        network.regions[1].bound.insert("fills/0/color".into(), var);
    }
    ex(&mut s, "variable.set", json!({"variable": "accent", "value": "#00FF00"}));
    assert_eq!(color(&s, id, 1), GREEN, "the bound region paint takes the variable's value");
    // The vector is settled now: a variable edit alone reaches its region.
    ex(&mut s, "variable.set", json!({"variable": "accent", "value": "#0000FF"}));
    assert_eq!(color(&s, id, 1), BLUE, "a later variable edit recolours the region too");
    ex(&mut s, "fill.set", json!({"ids": [id], "regions": [1], "index": 0, "color": "#00FF00"}));
    assert!(net(&s, id).regions[1].bound.is_empty(), "a hand edit drops the binding");
    ex(&mut s, "variable.set", json!({"variable": "accent", "value": "#FF0000"}));
    assert_eq!(color(&s, id, 1), GREEN);
}

#[test]
fn an_imported_translucent_bound_region_paint_applies_its_alpha_once() {
    let mut s = Session::new();
    let (id, _) = linked_vector(&mut s);
    ex(&mut s, "variable.createCollection", json!({"name": "T"}));
    ex(&mut s, "variable.create", json!({"collection": "T", "name": "veil", "type": "color", "value": "#0000FF80"}));
    let var = s.doc().unwrap().variables.get("veil").unwrap().id.clone();
    let alpha = match s.doc().unwrap().variables.get("veil").unwrap().values.values().next() {
        Some(figcraft_doc::VariableValue::Color(c)) => c.a,
        v => panic!("{v:?}"),
    };
    // As a file brings it: the colour's alpha in the paint's opacity, on top of its own 0.8.
    let doc = s.doc_mut().unwrap();
    if let NodeKind::Vector { network } = &mut doc.get_mut(id).unwrap().kind {
        let region = &mut network.regions[1];
        let mut paint = Paint::solid(BLUE);
        paint.opacity = 0.8 * alpha;
        region.fills = Some(vec![paint]);
        region.bound.insert("fills/0/color".into(), var);
    }
    crate::cmd::styles::unfold_imported_bound_alpha(doc);
    crate::cmd::styles::apply_paint_bindings_on_load(doc);
    let paint = net(&s, id).regions[1].fills.as_ref().unwrap()[0].clone();
    assert!((paint.opacity - 0.8).abs() < 1e-4, "the paint keeps only its own opacity: {}", paint.opacity);
    assert!(matches!(paint.kind, PaintKind::Solid { color } if (color.a - alpha).abs() < 1e-4), "{paint:?}");
    // An opaque value replaces the alpha, the paint's opacity stays.
    ex(&mut s, "variable.set", json!({"variable": "veil", "value": "#00FF00"}));
    let paint = net(&s, id).regions[1].fills.as_ref().unwrap()[0].clone();
    assert!((paint.opacity - 0.8).abs() < 1e-4);
    assert_eq!(paint.kind, PaintKind::Solid { color: GREEN });
    // Deleting the variable keeps what the paint shows, the alpha back in the opacity.
    ex(&mut s, "variable.set", json!({"variable": "veil", "value": "#0000FF80"}));
    ex(&mut s, "variable.delete", json!({"variable": "veil"}));
    let region = &net(&s, id).regions[1];
    assert!(region.bound.is_empty());
    let paint = &region.fills.as_ref().unwrap()[0];
    assert!((paint.opacity - 0.8 * alpha).abs() < 1e-4, "{}", paint.opacity);
    assert!(matches!(paint.kind, PaintKind::Solid { color } if color.a == 1.0));
}
