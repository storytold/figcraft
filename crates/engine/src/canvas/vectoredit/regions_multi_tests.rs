//! Regions of several vectors edited at once: hovering, selecting (Shift across layers),
//! dragging them together and editing their own fills in one undo step.

use figcraft_doc::{NodeId, Region, Segment, VectorNetwork, Vertex, WindingRule};
use figcraft_geom::{Affine, Point, Vec2};
use serde_json::json;

use super::tests::{ex, net, ve};
use super::{selected_regions_fills, set_state};
use crate::Session;
use crate::tools::{PointerEvent, PointerKind};

/// A 200 square (region 0) with an 80 square inside it (region 1), both filled, the inner one on top.
fn squares() -> VectorNetwork {
    let mut n = VectorNetwork::default();
    for (x0, size) in [(0.0, 200.0), (60.0, 80.0)] {
        let v0 = n.vertices.len();
        for (x, y) in [(x0, x0), (x0 + size, x0), (x0 + size, x0 + size), (x0, x0 + size)] {
            n.vertices.push(Vertex::new(x, y));
        }
        for k in 0..4 {
            n.segments.push(Segment::line(v0 + k, v0 + (k + 1) % 4));
        }
    }
    let region = |l: Vec<usize>| Region { loops: vec![l], winding: WindingRule::NonZero, fills: None, ..Default::default() };
    n.regions = vec![region(vec![0, 1, 2, 3]), region(vec![4, 5, 6, 7])];
    n
}

/// Two filled vectors with [`squares`], one at the page origin and one 300 to its right, both in
/// edit mode (the first active).
fn two_edited(s: &mut Session) -> (NodeId, NodeId) {
    let ids: Vec<NodeId> = [0.0, 300.0]
        .into_iter()
        .map(|x| {
            let r = ex(s, "vector.create", json!({"points": [[0, 0], [10, 0], [10, 10]], "closed": true}));
            let id = crate::params::id_of(&r["id"]).unwrap();
            let doc = s.doc_mut().unwrap();
            let node = doc.get_mut(id).unwrap();
            node.kind = figcraft_doc::NodeKind::Vector { network: squares().into() };
            node.transform = Affine::translate((x, 0.0));
            node.fills = vec![figcraft_color::Paint::solid(figcraft_color::Color::DEFAULT_SHAPE)];
            super::refit(doc, id).unwrap();
            id
        })
        .collect();
    ex(s, "vector.edit.begin", json!({"ids": ids}));
    (ids[0], ids[1])
}

fn ev(kind: PointerKind, x: f64, y: f64, shift: bool) -> PointerEvent {
    PointerEvent { shift, ..PointerEvent::at(kind, x, y, 1.0) }
}

fn click(s: &mut Session, x: f64, y: f64, shift: bool) {
    s.pointer(&ev(PointerKind::Down, x, y, shift)).unwrap();
    s.pointer(&ev(PointerKind::Up, x, y, shift)).unwrap();
}

fn page_points(s: &Session, id: NodeId) -> Vec<Point> {
    let w = s.doc().unwrap().world_transform(id);
    net(s, id).vertices.iter().map(|v| w * v.point()).collect()
}

/// The selected regions of edited layer `id`, sorted.
fn regions(s: &Session, id: NodeId) -> Vec<usize> {
    let mut r = ve(s).regions_of(id).to_vec();
    r.sort_unstable();
    r
}

#[test]
fn another_edited_layers_region_is_hovered_and_hatched() {
    let mut s = Session::new();
    let (a, b) = two_edited(&mut s);
    s.pointer(&ev(PointerKind::Hover, 400.0, 100.0, false)).unwrap();
    let e = ve(&s);
    assert_eq!(e.id, a, "hovering keeps the active layer");
    assert_eq!(e.region_hover, None);
    assert_eq!(e.others[0].region_hover, Some(1), "the other layer's inner square is hovered");
    let hatch = s.vector_region_hatch(Affine::IDENTITY, None);
    assert!(!hatch.is_empty() && hatch.iter().flatten().all(|p| p.x >= 360.0 - 1e-6 && p.x <= 440.0 + 1e-6), "only that square is hatched");
    // Moving onto the first layer's area moves the hover there; leaving the canvas drops it.
    s.pointer(&ev(PointerKind::Hover, 20.0, 100.0, false)).unwrap();
    let e = ve(&s);
    assert_eq!((e.region_hover, e.others[0].region_hover), (Some(0), None));
    s.vector_pointer_left();
    assert_eq!(ve(&s).region_hover, None);
    let _ = b;
}

#[test]
fn clicks_select_a_region_in_each_layer_and_drag_them_together_in_one_undo_step() {
    let mut s = Session::new();
    let (a, b) = two_edited(&mut s);
    // A click in the second layer's area selects it there, making that layer active.
    click(&mut s, 320.0, 100.0, false);
    assert_eq!(ve(&s).id, b);
    assert_eq!((regions(&s, a), regions(&s, b)), (vec![], vec![0]));
    // Shift adds the first layer's area, keeping the second's.
    click(&mut s, 20.0, 100.0, true);
    assert_eq!(ve(&s).id, a);
    assert_eq!((regions(&s, a), regions(&s, b)), (vec![0], vec![0]));
    // Both are hatched.
    let hatch = s.vector_region_hatch(Affine::IDENTITY, None);
    assert!(hatch.iter().flatten().any(|p| p.x < 200.0) && hatch.iter().flatten().any(|p| p.x > 300.0));
    // A press on either selected area drags both.
    let (before_a, before_b) = (page_points(&s, a), page_points(&s, b));
    s.pointer(&ev(PointerKind::Down, 320.0, 100.0, false)).unwrap();
    assert_eq!(ve(&s).id, b);
    s.pointer(&ev(PointerKind::Move, 330.0, 110.0, false)).unwrap();
    s.pointer(&ev(PointerKind::Move, 345.0, 130.0, false)).unwrap();
    s.pointer(&ev(PointerKind::Up, 345.0, 130.0, false)).unwrap();
    let d = Vec2::new(25.0, 30.0);
    for (before, id) in [(&before_a, a), (&before_b, b)] {
        let after = page_points(&s, id);
        for v in 0..4 {
            assert_eq!(after[v] - before[v], d, "layer {id:?} point {v}");
        }
        for v in 4..8 {
            assert_eq!(after[v], before[v], "layer {id:?} point {v} isn't selected");
        }
    }
    assert_eq!((regions(&s, a), regions(&s, b)), (vec![0], vec![0]), "the drag keeps both regions");
    s.undo().unwrap();
    assert_eq!((page_points(&s, a), page_points(&s, b)), (before_a, before_b), "one undo step");
    // Shift on a selected area takes it out, the other layer's stays.
    click(&mut s, 320.0, 100.0, true);
    assert_eq!((regions(&s, a), regions(&s, b)), (vec![0], vec![]));
    assert!(ve(&s).vertices.is_empty(), "its points go with it");
    // A plain click in one layer's area drops the other layer's, points included.
    click(&mut s, 320.0, 100.0, true);
    click(&mut s, 100.0, 100.0, false);
    assert_eq!((regions(&s, a), regions(&s, b)), (vec![1], vec![]));
    assert!(ve(&s).others.iter().all(|o| o.vertices.is_empty() && o.region_vertices.is_empty()));
}

#[test]
fn the_fill_commands_edit_the_regions_selected_in_every_layer_in_one_undo_step() {
    let mut s = Session::new();
    let (a, b) = two_edited(&mut s);
    let fills_of = |s: &Session, id: NodeId, r: usize| net(s, id).regions[r].fills.clone();
    let layer = |s: &Session, id: NodeId| s.doc().unwrap().node(id).unwrap().fills.clone();
    let (layer_a, layer_b) = (layer(&s, a), layer(&s, b));
    ex(&mut s, "vector.edit.select", json!({"id": a, "regions": [1]}));
    ex(&mut s, "vector.edit.select", json!({"id": b, "regions": [0], "add": true}));
    assert_eq!((regions(&s, a), regions(&s, b)), (vec![1], vec![0]), "`add` keeps the other layer's regions");
    let ids = s.selection();
    assert_eq!(selected_regions_fills(&s, &ids), Some(Some(layer_a.clone())), "both inherit the same fill");
    ex(&mut s, "fill.set", json!({"ids": ids, "color": "#FF0000"}));
    let red =
        |s: &Session, id: NodeId, r: usize| fills_of(s, id, r).and_then(|f| f.first()?.solid_color()).map(|c| c.to_css_hex().to_ascii_uppercase());
    assert_eq!((red(&s, a, 1), red(&s, b, 0)), (Some("#FF0000".into()), Some("#FF0000".into())));
    assert_eq!((fills_of(&s, a, 0), fills_of(&s, b, 1)), (None, None), "the unselected regions still inherit");
    assert_eq!((layer(&s, a), layer(&s, b)), (layer_a.clone(), layer_b.clone()), "the layers' fills are untouched");
    ex(&mut s, "fill.add", json!({"ids": ids, "color": "#00FF00"}));
    assert_eq!(fills_of(&s, a, 1).map(|f| f.len()), Some(2));
    assert_eq!(fills_of(&s, b, 0).map(|f| f.len()), Some(2));
    s.undo().unwrap();
    s.undo().unwrap();
    assert_eq!((fills_of(&s, a, 1), fills_of(&s, b, 0)), (None, None), "each command is one undo step over both layers");
    // Different fills across the layers show as mixed.
    ex(&mut s, "fill.set", json!({"ids": [b], "regions": [0], "color": "#0000FF"}));
    assert_eq!(selected_regions_fills(&s, &ids), Some(None));
    // No region selected anywhere: the layers' own fills again.
    set_state(&mut s, |e| e.drop_regions()).unwrap();
    assert_eq!(selected_regions_fills(&s, &ids), None);
}

/// Near another layer's outline, hover and press judge its area alike: the press makes that layer
/// active and takes the area outside the region clearances, so the hover hatches it there too.
#[test]
fn near_another_layers_outline_hover_and_press_agree() {
    let mut s = Session::new();
    let (a, b) = two_edited(&mut s);
    // 1 px from the second layer's left edge: its segment, no area.
    s.pointer(&ev(PointerKind::Hover, 301.0, 100.0, false)).unwrap();
    assert_eq!(ve(&s).others[0].region_hover, None);
    assert_eq!(s.tool.overlay.vector_hover_on, Some(b), "the segment lights up");
    // 4 px in: inside the hit radius but clear of the segment's region clearance, the area.
    s.pointer(&ev(PointerKind::Hover, 304.0, 100.0, false)).unwrap();
    assert_eq!(ve(&s).id, a, "hovering keeps the active layer");
    assert_eq!(ve(&s).others[0].region_hover, Some(0), "hatched as a press would take it");
    assert_eq!(s.tool.overlay.vector_hover, None);
    click(&mut s, 304.0, 100.0, false);
    assert_eq!(ve(&s).id, b);
    assert_eq!(regions(&s, b), vec![0], "the press takes the area the hover showed");
    // And 1 px in, the press takes no area, as the hover showed none.
    click(&mut s, 301.0, 100.0, false);
    assert!(regions(&s, b).is_empty() && regions(&s, a).is_empty());
}

/// A change of topology in one edited layer drops only that layer's regions.
#[test]
fn a_topology_change_in_one_layer_keeps_the_other_layers_regions() {
    let mut s = Session::new();
    let (a, b) = two_edited(&mut s);
    ex(&mut s, "vector.edit.select", json!({"id": a, "regions": [1]}));
    ex(&mut s, "vector.edit.select", json!({"id": b, "regions": [0], "add": true}));
    assert_eq!(ve(&s).id, b);
    ex(&mut s, "vector.edit.connect", json!({"a": 0, "b": 4}));
    assert!(regions(&s, b).is_empty(), "the changed layer's region indexes no longer hold");
    assert_eq!(regions(&s, a), vec![1], "the other layer's still do");
    let ids = s.selection();
    ex(&mut s, "fill.set", json!({"ids": ids, "color": "#FF0000"}));
    assert!(net(&s, a).regions[1].fills.is_some(), "the fill still reaches the other layer's area");
    assert!(net(&s, a).regions[0].fills.is_none());
    assert!(s.doc().unwrap().node(a).unwrap().fills.iter().all(|f| f.solid_color().is_some_and(|c| !c.to_css_hex().eq_ignore_ascii_case("#FF0000"))));
}

/// Switching away from the Move tool drops the hover hatch in every layer.
#[test]
fn switching_tools_drops_another_layers_hover_hatch() {
    let mut s = Session::new();
    two_edited(&mut s);
    s.pointer(&ev(PointerKind::Hover, 400.0, 100.0, false)).unwrap();
    assert_eq!(ve(&s).others[0].region_hover, Some(1));
    ex(&mut s, "vector.edit.tool", json!({"tool": "pen"}));
    assert_eq!(ve(&s).others[0].region_hover, None);
    assert!(s.vector_region_hatch(Affine::IDENTITY, None).is_empty());
}
