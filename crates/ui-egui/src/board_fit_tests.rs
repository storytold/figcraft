//! The button on the bottom edge of a selected board shape whose text is cut off: it fits the
//! shape to its text again (`board.fitShape`), and shows only while there is text cut off.

use egui::accesskit::Role;
use figcraft_doc::NodeId;
use serde_json::json;

use crate::board_ui_tests::{board, click};
use crate::layers_drag_tests::Ui;
use crate::variant_add_tests::find;

const NAME: &str = "Fit to text";

fn height(u: &Ui, id: NodeId) -> f64 {
    u.app.session.doc().unwrap().node(id).unwrap().height
}

#[test]
fn a_shape_shorter_than_its_text_has_a_button_that_fits_it_again() {
    let mut u = board();
    u.ctx.enable_accesskit();
    let r = u.app.session.execute("board.shape", &json!({"x": 0, "y": 0, "width": 160, "height": 80, "shape": "diamond"})).unwrap();
    let (sh, text) = (NodeId(r["id"].as_u64().unwrap()), r["text"].as_u64().unwrap());
    u.app.session.execute("node.set", &json!({"id": text, "props": {"characters": "One\ntwo\nthree\nfour\nfive", "fontSize": 96}})).unwrap();
    u.app.session.execute("node.set", &json!({"id": sh, "props": {"height": 40}})).unwrap();
    // A diamond grows both ways: with fonts at hand its top went far above the view. Back where
    // its button can be seen (a move keeps the height it was given and its text cut off).
    u.app.session.execute("node.set", &json!({"id": sh, "props": {"y": 0}})).unwrap();
    assert_eq!(height(&u, sh), 40.0);
    u.app.session.execute("select.set", &json!({"ids": [sh]})).unwrap();
    u.frame(vec![]);
    let found = find(&mut u, Role::Button, NAME);
    assert_eq!(found.len(), 1, "one named button");
    let b = u.app.session.doc().unwrap().world_bounds(sh).unwrap();
    let bottom = u.app.to_screen((b.x0 + b.x1) / 2.0, b.y1);
    assert!(found[0].distance(bottom) < 1.0, "centred on the bottom edge: {:?} {bottom:?}", found[0]);
    click(&mut u, found[0]);
    assert!(height(&u, sh) > 40.0, "fitted to its text");
    assert!(find(&mut u, Role::Button, NAME).is_empty(), "nothing is cut off any more");
}

#[test]
fn a_rotated_shapes_button_sits_on_its_own_bottom_edge() {
    let mut u = board();
    u.ctx.enable_accesskit();
    let r = u.app.session.execute("board.shape", &json!({"x": 0, "y": 0, "width": 160, "height": 80, "shape": "rectangle"})).unwrap();
    let (sh, text) = (NodeId(r["id"].as_u64().unwrap()), r["text"].as_u64().unwrap());
    u.app.session.execute("node.set", &json!({"id": text, "props": {"characters": "One\ntwo\nthree\nfour\nfive", "fontSize": 96}})).unwrap();
    u.app.session.execute("node.set", &json!({"id": sh, "props": {"height": 40, "rotation": 90}})).unwrap();
    u.app.session.execute("select.set", &json!({"ids": [sh]})).unwrap();
    u.frame(vec![]);
    let found = find(&mut u, Role::Button, NAME);
    assert_eq!(found.len(), 1, "one named button");
    // Turned a quarter: its bottom edge is now one of the upright sides of its bounds.
    let b = u.app.session.doc().unwrap().world_bounds(sh).unwrap();
    let (left, right) = (u.app.to_screen(b.x0, (b.y0 + b.y1) / 2.0), u.app.to_screen(b.x1, (b.y0 + b.y1) / 2.0));
    let on_side = found[0].distance(left).min(found[0].distance(right));
    assert!(on_side < 1.0, "on the middle of a side: {:?} {left:?} {right:?}", found[0]);
    assert!(found[0].distance(u.app.to_screen((b.x0 + b.x1) / 2.0, b.y1)) > 10.0, "not under the bounds");
}
