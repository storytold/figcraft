//! Save as brush in the right-click menu: offered for one closed shape, stroked or not (a new star
//! has no stroke), and not for text; choosing it keeps the shape in the file as a brush.

use egui::Pos2;
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, has_text, text_center};
use crate::present_tests::id;

const LABELS: [&str; 2] = ["Save as stretch brush", "Save as scatter brush"];

/// Opens the right-click menu on `layer`, selected; what it draws.
fn open_menu(u: &mut Ui, layer: NodeId) -> Vec<egui::Shape> {
    u.app.run("select.set", json!({"ids": [layer]}));
    u.app.ui.context_menu = Some((Pos2::new(700.0, 300.0), vec![layer]));
    u.frame(vec![]);
    flat(&u.frame_output(vec![]).shapes)
}

#[test]
fn a_new_star_is_saved_as_a_brush_from_the_context_menu() {
    let mut s = Session::new();
    let star = id(&s.execute("node.create", &json!({"type": "star", "x": 100, "y": 100, "width": 80, "height": 80, "name": "Star"})).unwrap());
    let text = id(&s.execute("text.create", &json!({"x": 300, "y": 100, "text": "Label"})).unwrap());
    assert!(s.doc().unwrap().node(star).unwrap().strokes.is_empty(), "a new star has no stroke");
    let mut u = Ui::new(s);
    u.frame(vec![]);

    let shapes = open_menu(&mut u, text);
    assert_eq!(LABELS.map(|l| has_text(&shapes, l)), [false, false], "text makes no brush");
    u.app.ui.context_menu = None;

    // Developer Mode only inspects: neither row saves a brush.
    u.app.ui.right_tab = crate::RightTab::Inspect;
    for label in LABELS {
        let shapes = open_menu(&mut u, star);
        let at = text_center(&shapes, label);
        u.button(at, true);
        u.button(at, false);
        u.app.ui.context_menu = None;
        assert!(u.app.session.doc().unwrap().brushes.is_empty(), "{label} in Developer Mode");
    }
    u.app.ui.right_tab = crate::RightTab::Design;

    let shapes = open_menu(&mut u, star);
    assert_eq!(LABELS.map(|l| has_text(&shapes, l)), [true, true]);
    let at = text_center(&shapes, "Save as scatter brush");
    u.button(at, true);
    u.button(at, false);
    let doc = u.app.session.doc().unwrap();
    assert!(matches!(doc.brushes.as_slice(), [b] if b.name == "Star" && b.scatter), "{:?}", doc.brushes);
    assert!(doc.node(star).unwrap().strokes.is_empty(), "the star itself is left as it was");
}
