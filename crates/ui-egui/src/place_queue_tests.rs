//! Several images picked with Place image wait in the placement queue: each click places the next
//! one, a click on a shape fills it, a drag sizes it, Escape drops the rest and Place all places
//! the rest in one step.

use base64::Engine as _;
use egui::{Event, Key, Modifiers, Pos2, vec2};
use figcraft_color::PaintKind;
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::layers_drag_tests::Ui;

/// A 200×100 PNG as base64.
fn png() -> String {
    let image = image::RgbaImage::from_fn(200, 100, |x, y| image::Rgba([x as u8, y as u8, 120, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    base64::engine::general_purpose::STANDARD.encode(bytes.into_inner())
}

/// Three images waiting, and a 100×100 rectangle in the middle of the view.
fn setup() -> (Ui, NodeId) {
    let mut u = Ui::new(Session::new());
    let c = u.app.to_page(u.app.canvas.rect.center());
    let rect = u.app.run("shape.rectangle", json!({"x": c.x - 50.0, "y": c.y - 50.0, "width": 100, "height": 100})).unwrap();
    let files: Vec<Value> = (0..3).map(|i| json!({"data": png(), "name": format!("p{i}.png")})).collect();
    crate::place_queue::start(&mut u.app, files);
    u.frame(vec![]);
    (u, NodeId(rect["id"].as_u64().unwrap()))
}

fn layers(u: &Ui) -> usize {
    let ds = u.app.session.ds().unwrap();
    ds.doc.node(ds.page).unwrap().children.len()
}

fn click(u: &mut Ui, p: Pos2) {
    u.button(p, true);
    u.button(p, false);
    u.frame(vec![]);
}

/// Spots in the canvas's lower left, apart from the rectangle and from each other's images.
fn spot(u: &Ui, i: usize) -> Pos2 {
    u.app.canvas.rect.left_bottom() + vec2(40.0 + 250.0 * i as f32, -160.0)
}

#[test]
fn three_clicks_place_three_images() {
    let (mut u, _) = setup();
    let before = layers(&u);
    for i in 0..3 {
        let p = spot(&u, i);
        click(&mut u, p);
    }
    assert_eq!(layers(&u), before + 3);
    assert!(u.app.canvas.placing.is_none(), "the queue is done");
    let ds = u.app.session.ds().unwrap();
    let placed = *ds.doc.node(ds.page).unwrap().children.last().unwrap();
    let b = ds.doc.world_bounds(placed).unwrap();
    let at = u.app.to_page(spot(&u, 2));
    assert!((b.x0 - at.x).abs() < 1.0 && (b.y0 - at.y).abs() < 1.0, "the last one is where it was clicked: {b:?} {at:?}");
}

#[test]
fn a_click_on_a_rectangle_fills_it_with_the_next_image() {
    let (mut u, rect) = setup();
    let before = layers(&u);
    let middle = u.app.canvas.rect.center();
    click(&mut u, middle);
    assert_eq!(layers(&u), before, "no layer of its own");
    let fill = u.app.session.doc().unwrap().node(rect).unwrap().fills.last().map(|f| f.kind.clone());
    assert!(matches!(fill, Some(PaintKind::Image(_))));
    assert_eq!(crate::place_queue::waiting(&u.app), 2);
}

#[test]
fn a_drag_places_the_next_image_as_wide_as_the_drag() {
    let (mut u, _) = setup();
    let (from, to) = (spot(&u, 0), spot(&u, 0) + vec2(300.0, 40.0));
    u.drag_to(from, to);
    u.button(to, false);
    u.frame(vec![]);
    let ds = u.app.session.ds().unwrap();
    let placed = *ds.doc.node(ds.page).unwrap().children.last().unwrap();
    let b = ds.doc.world_bounds(placed).unwrap();
    let dragged = f64::from(to.x - from.x) / ds.view.zoom;
    assert!((b.width() - dragged).abs() < 1.0, "{} wide for a {dragged} drag", b.width());
    assert!(b.width() > b.height() * 1.9, "it keeps the image's proportions");
}

#[test]
fn escape_drops_the_images_still_waiting() {
    let (mut u, _) = setup();
    let before = layers(&u);
    let p = spot(&u, 0);
    click(&mut u, p);
    let esc = |pressed| Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE };
    u.frame(vec![esc(true), esc(false)]);
    assert!(u.app.canvas.placing.is_none());
    let p = spot(&u, 1);
    click(&mut u, p);
    assert_eq!(layers(&u), before + 1, "only the one placed before Escape");
}

#[test]
fn place_all_places_the_rest_in_one_undo_step() {
    let (mut u, _) = setup();
    let before = layers(&u);
    crate::place_queue::place_all(&mut u.app);
    u.frame(vec![]);
    assert_eq!(layers(&u), before + 3);
    assert!(u.app.canvas.placing.is_none());
    u.app.run("edit.undo", json!({}));
    assert_eq!(layers(&u), before);
}
