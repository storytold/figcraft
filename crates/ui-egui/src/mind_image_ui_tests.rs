//! Images on mind map nodes from the UI: an image pasted with a node selected goes above its text
//! (not in its fills, nor beside the map), and a picture let go on the selected node goes there.

use figcraft_doc::NodeId;
use figcraft_engine::Session;
use figcraft_engine::board::mind_image_of;
use serde_json::json;

use crate::{FigApp, Services};

/// A clipboard holding a PNG copied in another app.
struct Png(Vec<u8>);

impl Services for Png {
    fn clipboard_get_png(&mut self) -> Option<Vec<u8>> {
        Some(self.0.clone())
    }
}

fn png() -> Vec<u8> {
    let img = image::RgbaImage::from_pixel(30, 20, image::Rgba([200, 60, 40, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A board with a mind map, its first child selected: the app and that child.
fn app() -> (FigApp, NodeId) {
    let mut s = Session::new();
    s.execute("file.newBoard", &json!({})).unwrap();
    let out = s.execute("board.mindMap", &json!({"x": 0, "y": 0})).unwrap();
    let child = NodeId(out["children"][0]["id"].as_u64().unwrap());
    s.execute("select.set", &json!({"ids": [child]})).unwrap();
    (FigApp::new(s, Box::new(Png(png()))), child)
}

#[test]
fn an_image_pasted_on_a_selected_node_goes_above_its_text() {
    let (mut app, child) = app();
    let layers = app.session.doc().unwrap().ids().count();
    crate::menus::paste(&mut app, None, None);
    let doc = app.session.doc().unwrap();
    let pic = mind_image_of(doc, child).expect("the node shows the image");
    assert!(doc.node(child).unwrap().fills.is_empty(), "not a fill of the node");
    assert_eq!(doc.ids().count(), layers + 1, "nothing else was added");
    assert_eq!(doc.world_bounds(pic).unwrap().size().width, 30.0);
    // Nothing selected: the image lands on the board as before.
    app.session.execute("select.set", &json!({"ids": []})).unwrap();
    crate::menus::paste(&mut app, None, None);
    assert_eq!(app.session.doc().unwrap().ids().count(), layers + 2);
    assert_eq!(mind_image_of(app.session.doc().unwrap(), child), Some(pic));
}

#[test]
fn an_image_pasted_with_several_layers_selected_leaves_the_nodes_alone() {
    let (mut app, child) = app();
    // The map's first node: the outline's first row.
    let root = figcraft_engine::board::mind_outline(app.session.doc().unwrap(), child)[0].id;
    app.session.execute("select.set", &json!({"ids": [child, root]})).unwrap();
    crate::menus::paste(&mut app, None, None);
    let doc = app.session.doc().unwrap();
    assert_eq!((mind_image_of(doc, child), mind_image_of(doc, root)), (None, None), "no node took the image");
}

#[test]
fn an_image_pasted_while_typing_in_a_node_goes_above_its_text() {
    let (mut app, child) = app();
    figcraft_engine::board::edit_text(&mut app.session, child).unwrap();
    let mut u = crate::layers_drag_tests::Ui::new(app.session);
    u.app.services = Box::new(Png(png()));
    // The desktop shell's event for an image on the clipboard.
    u.frame(vec![egui::Event::PasteImage(Default::default())]);
    let doc = u.app.session.doc().unwrap();
    assert!(mind_image_of(doc, child).is_some(), "the node shows the image");
    assert_eq!(
        figcraft_engine::board::text_of(doc, child).and_then(|t| doc.node(t)).and_then(|t| t.kind.text()).map(|t| t.characters.as_str()),
        Some("Idea 1"),
        "its text is unchanged"
    );
    // Undo takes the picture back in one step.
    u.app.session.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(mind_image_of(u.app.session.doc().unwrap(), child), None);
}

#[test]
fn a_drop_on_the_selected_node_targets_it() {
    let (mut app, child) = app();
    // A window's view: no frame has run to size it.
    let view = &mut app.session.ds_mut().unwrap().view;
    (view.cx, view.cy, view.zoom, view.vw, view.vh) = (0.0, 0.0, 1.0, 1200.0, 800.0);
    app.canvas.rect = egui::Rect::from_min_size(egui::pos2(240.0, 40.0), egui::vec2(1200.0, 800.0));
    let r = app.session.doc().unwrap().world_bounds(child).unwrap();
    let on = app.to_screen(r.center().x, r.center().y);
    let off = app.to_screen(r.x1 + 500.0, r.y1 + 500.0);
    let target = crate::canvas::input::mind_drop_target;
    assert_eq!(target(&app, Some(on)), Some(child));
    assert_eq!(target(&app, Some(off)), None, "let go elsewhere");
    assert_eq!(target(&app, None), None, "no position");
    app.session.execute("select.set", &json!({"ids": []})).unwrap();
    assert_eq!(target(&app, Some(on)), None, "not selected");
}
