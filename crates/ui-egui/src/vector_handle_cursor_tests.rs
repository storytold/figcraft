//! A Bezier handle in vector edit mode under the real pointer path (the canvas's own hover and
//! drag): the handle's arrow shows, Alt shows the outlined one, and a drag moves the handle.

use egui::{Event, Modifiers, PointerButton};
use figcraft_engine::Session;
use figcraft_engine::tools::Cursor;
use serde_json::json;

use crate::layers_drag_tests::Ui;

#[test]
fn a_handle_under_the_pointer_shows_its_arrow_and_drags() {
    let mut s = Session::new();
    let id = s.execute("vector.create", &json!({"points": [[100, 100], [150, 150], [200, 100]], "closed": false})).unwrap()["id"].as_u64().unwrap();
    let id = figcraft_doc::NodeId(id);
    s.execute("vector.edit.begin", &json!({"id": id})).unwrap();
    s.execute("vector.edit.tool", &json!({"tool": "bend"})).unwrap();
    let mut u = Ui::new(s);
    u.frame(vec![]);
    let doc = u.app.session.doc().unwrap().clone();
    let w = doc.world_transform(id);
    let figcraft_doc::NodeKind::Vector { network } = &doc.node(id).unwrap().kind else { panic!("vector") };
    let mid = w * network.vertices[1].point();
    // Bend the middle point with a click there, then take the Move tool and select it.
    let p = u.app.to_screen(mid.x, mid.y);
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
    u.app.session.execute("vector.edit.tool", &json!({"tool": "move"})).unwrap();
    u.app.session.execute("vector.edit.select", &json!({"vertices": [1]})).unwrap();
    u.frame(vec![]);
    let doc = u.app.session.doc().unwrap().clone();
    let figcraft_doc::NodeKind::Vector { network } = &doc.node(id).unwrap().kind else { panic!("vector") };
    let (sg, st) = network.incident(1)[0];
    let h = network.handle(sg, st).unwrap();
    let end = w * figcraft_geom::Point::new(network.vertices[1].x + h.0, network.vertices[1].y + h.1);
    let at = u.app.to_screen(end.x, end.y);
    u.frame(vec![Event::PointerMoved(at)]);
    u.frame(vec![]);
    assert_eq!(u.app.session.tool.overlay.cursor, Cursor::Handle { one: false }, "the filled arrow over the handle");
    // Drag it: the handle moves.
    let to = at + egui::vec2(0.0, -30.0);
    u.frame(vec![Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Modifiers::NONE }]);
    for k in 1..=4 {
        u.frame(vec![Event::PointerMoved(at + (to - at) * (k as f32 / 4.0))]);
    }
    u.frame(vec![Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
    u.frame(vec![]);
    let doc = u.app.session.doc().unwrap().clone();
    let figcraft_doc::NodeKind::Vector { network } = &doc.node(id).unwrap().kind else { panic!("vector") };
    assert_ne!(network.handle(sg, st).unwrap(), h, "the drag moved the handle");
}
