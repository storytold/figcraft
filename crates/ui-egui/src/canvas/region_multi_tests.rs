//! Filled areas of two vectors edited at once, driven through egui headless on the canvas: a click
//! selects an area in either layer, Shift adds one from the other, a drag moves both, and a fill
//! edit changes both areas' own fills in one undo step.

use egui::{Event, Modifiers, PointerButton, Pos2};
use figcraft_doc::{NodeId, NodeKind, Region, Segment, VectorNetwork, Vertex};
use figcraft_engine::Session;
use figcraft_geom::Point;
use serde_json::json;

use crate::layers_drag_tests::Ui;

/// A filled vector of a 200 square (region 0) with an 80 square inside it (region 1), at page `x`.
fn squares_at(s: &mut Session, x: f64) -> NodeId {
    let r = s.execute("vector.create", &json!({"points": [[0, 0], [10, 0], [10, 10]], "closed": true})).unwrap();
    let id = NodeId(r["id"].as_u64().unwrap());
    let doc = s.doc_mut().unwrap();
    let node = doc.get_mut(id).unwrap();
    let mut n = VectorNetwork::default();
    for (o, size) in [(0.0, 200.0), (60.0, 80.0)] {
        let v0 = n.vertices.len();
        for (px, py) in [(o, o), (o + size, o), (o + size, o + size), (o, o + size)] {
            n.vertices.push(Vertex::new(px, py));
        }
        for k in 0..4 {
            n.segments.push(Segment::line(v0 + k, v0 + (k + 1) % 4));
        }
    }
    n.regions = vec![Region { loops: vec![vec![0, 1, 2, 3]], ..Default::default() }, Region { loops: vec![vec![4, 5, 6, 7]], ..Default::default() }];
    node.kind = NodeKind::Vector { network: n.into() };
    node.transform = figcraft_geom::Affine::translate((x, 0.0));
    node.fills = vec![figcraft_color::Paint::solid(figcraft_color::Color::DEFAULT_SHAPE)];
    figcraft_engine::vectoredit::refit(doc, id).unwrap();
    id
}

fn press(u: &mut Ui, p: Pos2, pressed: bool, modifiers: Modifiers) {
    u.frame_with(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers }], modifiers);
}

fn click(u: &mut Ui, p: Pos2, modifiers: Modifiers) {
    u.frame_with(vec![Event::PointerMoved(p)], modifiers);
    press(u, p, true, modifiers);
    press(u, p, false, modifiers);
}

fn regions(u: &Ui, id: NodeId) -> Vec<usize> {
    u.app.session.ds().unwrap().vector_edit.as_ref().unwrap().regions_of(id).to_vec()
}

fn page_points(u: &Ui, id: NodeId) -> Vec<Point> {
    let doc = u.app.session.doc().unwrap();
    let w = doc.world_transform(id);
    figcraft_engine::vectoredit::network(doc, id).unwrap().vertices.iter().map(|v| w * v.point()).collect()
}

/// The middle of the Design panel's hex field showing `hex` (AccessKit must be on).
fn hex_field(u: &mut Ui, hex: &str) -> Pos2 {
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let nodes = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let n = nodes
        .iter()
        .map(|(_, n)| n)
        .find(|n| n.role() == egui::accesskit::Role::TextInput && n.value().is_some_and(|v| v.eq_ignore_ascii_case(hex.trim_start_matches('#'))))
        .unwrap_or_else(|| panic!("no hex field showing {hex}"));
    let b = n.bounds().expect("bounds");
    egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32)
}

fn region_fill(u: &Ui, id: NodeId, r: usize) -> Option<Vec<figcraft_color::Paint>> {
    figcraft_engine::vectoredit::network(u.app.session.doc().unwrap(), id).unwrap().regions[r].fills.clone()
}

#[test]
fn areas_of_two_edited_vectors_are_selected_dragged_and_filled_together() {
    let mut s = Session::new();
    let (a, b) = (squares_at(&mut s, 0.0), squares_at(&mut s, 300.0));
    s.execute("vector.edit.begin", &json!({"ids": [a.0, b.0]})).unwrap();
    let mut u = Ui::new(s);
    let (in_a, in_b) = (u.app.to_screen(20.0, 100.0), u.app.to_screen(320.0, 100.0));
    // A click in the second layer's area selects it there; Shift adds the first layer's.
    click(&mut u, in_b, Modifiers::NONE);
    assert_eq!((regions(&u, a), regions(&u, b)), (vec![], vec![0]));
    click(&mut u, in_a, Modifiers::SHIFT);
    assert_eq!((regions(&u, a), regions(&u, b)), (vec![0], vec![0]));
    // Both are hatched on the canvas.
    let hatch = u.app.session.vector_region_hatch(figcraft_geom::Affine::IDENTITY, None);
    assert!(hatch.iter().flatten().any(|p| p.x < 200.0) && hatch.iter().flatten().any(|p| p.x > 300.0));
    // A drag from one selected area moves both layers' areas by as much.
    let (before_a, before_b) = (page_points(&u, a), page_points(&u, b));
    let to = in_b + egui::vec2(40.0, 30.0);
    u.frame(vec![Event::PointerMoved(in_b)]);
    press(&mut u, in_b, true, Modifiers::NONE);
    for k in 1..=4 {
        u.frame(vec![Event::PointerMoved(in_b + egui::vec2(10.0, 7.5) * k as f32)]);
    }
    press(&mut u, to, false, Modifiers::NONE);
    let d = page_points(&u, b)[0] - before_b[0];
    assert!(d.x > 1.0 && d.y > 1.0, "the drag moved the areas right and down: {d:?}");
    for (before, id) in [(&before_a, a), (&before_b, b)] {
        let after = page_points(&u, id);
        for v in 0..4 {
            assert!(((after[v] - before[v]) - d).hypot() < 1e-6, "layer {id:?} point {v} moved as far: {:?}", after[v] - before[v]);
        }
        assert_eq!(after[4..], before[4..], "the inner squares stay");
    }
    u.app.session.undo().unwrap();
    assert_eq!((page_points(&u, a), page_points(&u, b)), (before_a, before_b), "the drag is one undo step");
    // The Fill section shows the two areas' shared fill; typing a colour into its row edits both
    // areas' own fills.
    let layer_fills = |u: &Ui, id: NodeId| u.app.session.doc().unwrap().node(id).unwrap().fills.clone();
    let (layer_a, layer_b) = (layer_fills(&u, a), layer_fills(&u, b));
    u.ctx.enable_accesskit();
    let field = hex_field(&mut u, &figcraft_color::Color::DEFAULT_SHAPE.to_hex());
    u.frame(vec![Event::PointerMoved(field)]);
    press(&mut u, field, true, Modifiers::NONE);
    press(&mut u, field, false, Modifiers::NONE);
    u.frame(vec![Event::Text("FF0000".into())]);
    u.frame(vec![Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    u.frame(vec![]);
    let red = figcraft_color::Color::from_hex("#FF0000").unwrap();
    for id in [a, b] {
        let own = region_fill(&u, id, 0).expect("the area has its own fill");
        assert_eq!(own[0].solid_color().map(|c| c.to_hex()), Some(red.to_hex()));
        assert_eq!(region_fill(&u, id, 1), None, "the inner area still inherits");
    }
    assert_eq!((layer_fills(&u, a), layer_fills(&u, b)), (layer_a, layer_b), "the layers' fills are untouched");
    u.app.session.undo().unwrap();
    assert_eq!((region_fill(&u, a, 0), region_fill(&u, b, 0)), (None, None), "one undo step takes both back");
}
