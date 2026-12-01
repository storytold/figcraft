//! Vectorize in the right-click menu: offered when every selected layer has an image fill (Crop
//! image only for one), and choosing it replaces the image layer with its traced group.

use egui::Pos2;
use figcraft_doc::{NodeId, NodeKind};
use figcraft_engine::params::id_of;
use serde_json::json;

use crate::crop_image_tests::setup;
use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, has_text, text_center};

/// The labels the right-click menu on `ids` shows, of `labels`.
fn menu_shows(u: &mut Ui, ids: Vec<NodeId>, labels: &[&str]) -> Vec<bool> {
    u.app.run("select.set", json!({"ids": ids}));
    u.app.ui.context_menu = Some((Pos2::new(700.0, 300.0), ids));
    u.frame(vec![]);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    u.app.ui.context_menu = None;
    labels.iter().map(|l| has_text(&shapes, l)).collect()
}

#[test]
fn the_context_menu_offers_vectorize_for_image_layers_and_runs_it() {
    let (mut u, layer, rect) = setup();
    let labels = ["Vectorize", "Crop image"];
    assert_eq!(menu_shows(&mut u, vec![rect], &labels), [false, false], "no image fill");
    assert_eq!(menu_shows(&mut u, vec![layer, rect], &labels), [false, false], "not every layer has one");
    let copy = id_of(&u.app.session.execute("edit.duplicate", &json!({"ids": [layer]})).unwrap()["ids"][0]).unwrap();
    assert_eq!(menu_shows(&mut u, vec![layer, copy], &labels), [true, false], "two images: vectorize, not crop");
    assert_eq!(menu_shows(&mut u, vec![layer], &labels), [true, true]);

    u.app.ui.context_menu = Some((Pos2::new(700.0, 300.0), vec![layer]));
    u.frame(vec![]);
    let at = text_center(&flat(&u.frame_output(vec![]).shapes), "Vectorize");
    u.button(at, true);
    u.button(at, false);
    let doc = u.app.session.doc().unwrap();
    assert!(!doc.contains(layer), "the image layer is replaced");
    let sel = u.app.session.selection();
    assert!(matches!(sel.as_slice(), [g] if matches!(doc.node(*g).unwrap().kind, NodeKind::Group)), "its group is selected");
}
