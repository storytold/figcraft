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
    setup_with((0..3).map(|i| json!({"data": png(), "name": format!("p{i}.png")})).collect())
}

/// [`setup`] with `files` waiting.
fn setup_with(files: Vec<Value>) -> (Ui, NodeId) {
    let mut u = Ui::new(Session::new());
    let c = u.app.to_page(u.app.canvas.rect.center());
    let rect = u.app.run("shape.rectangle", json!({"x": c.x - 50.0, "y": c.y - 50.0, "width": 100, "height": 100})).unwrap();
    crate::place_queue::start(&mut u.app, files);
    u.frame(vec![]);
    (u, NodeId(rect["id"].as_u64().unwrap()))
}

/// Three files waiting, the first of them no image at all.
fn setup_with_a_broken_first() -> Ui {
    let broken = json!({"data": base64::engine::general_purpose::STANDARD.encode(b"not an image"), "name": "broken.png"});
    setup_with(vec![broken, json!({"data": png(), "name": "a.png"}), json!({"data": png(), "name": "b.png"})]).0
}

/// The bounds of the layer placed last.
fn last_placed(u: &Ui) -> figcraft_geom::Rect {
    let ds = u.app.session.ds().unwrap();
    let placed = *ds.doc.node(ds.page).unwrap().children.last().unwrap();
    ds.doc.world_bounds(placed).unwrap()
}

/// Hover over `p` until the next image's thumbnail (made on a thread) has read its proportions.
fn wait_for_thumbnail(u: &mut Ui, p: Pos2) {
    for _ in 0..500 {
        u.frame(vec![Event::PointerMoved(p)]);
        if crate::place_queue::next_aspect(&u.app).is_some() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the thumbnail was never made");
}

/// Drag from `from` to `to` and let go there.
fn drag(u: &mut Ui, from: Pos2, to: Pos2) {
    u.drag_to(from, to);
    u.button(to, false);
    u.frame(vec![]);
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

#[test]
fn an_image_that_cannot_be_placed_stays_next_in_the_queue() {
    let mut u = setup_with_a_broken_first();
    let before = layers(&u);
    let p = spot(&u, 0);
    click(&mut u, p);
    assert_eq!(layers(&u), before, "nothing was placed");
    assert_eq!(crate::place_queue::waiting(&u.app), 3, "the queue keeps all three");
}

#[test]
fn place_all_with_an_image_that_cannot_be_placed_keeps_the_queue() {
    let mut u = setup_with_a_broken_first();
    let before = layers(&u);
    crate::place_queue::place_all(&mut u.app);
    u.frame(vec![]);
    assert_eq!(layers(&u), before, "nothing was placed");
    assert_eq!(crate::place_queue::waiting(&u.app), 3, "the queue keeps all three");
}

/// Place all with a good image before one that can't be read places neither: the document, the
/// selection and the queue stay as they were.
#[test]
fn place_all_with_a_broken_image_after_a_good_one_changes_nothing() {
    let broken = json!({"data": base64::engine::general_purpose::STANDARD.encode(b"not an image"), "name": "broken.png"});
    let (mut u, rect) = setup_with(vec![json!({"data": png(), "name": "a.png"}), broken]);
    u.app.run("select.set", json!({"ids": [rect]})).unwrap();
    let before = (layers(&u), u.app.session.ds().unwrap().selection.clone());
    crate::place_queue::place_all(&mut u.app);
    u.frame(vec![]);
    assert_eq!((layers(&u), u.app.session.ds().unwrap().selection.clone()), before, "nothing was placed or selected");
    assert_eq!(crate::place_queue::waiting(&u.app), 2, "the queue keeps both");
}

/// A drag made at once, before the thumbnail has read the image's proportions, still places it
/// at them: as tall as a drag mostly down, and twice as wide.
#[test]
fn a_drag_before_the_thumbnail_is_ready_keeps_the_proportions() {
    let (mut u, _) = setup();
    let zoom = u.app.session.ds().unwrap().view.zoom as f32;
    let from = u.app.canvas.rect.left_top() + vec2(60.0, 80.0);
    let to = from + vec2(10.0, 200.0);
    let _held = crate::place_queue::hold_thumbnail(&mut u.app);
    u.drag_to(from, to);
    assert_eq!(crate::place_queue::next_aspect(&u.app), None, "the proportions are still unread");
    u.button(to, false);
    u.frame(vec![]);
    let b = last_placed(&u);
    assert!((b.height() as f32 - 200.0 / zoom).abs() < 1.0, "as tall as the drag: {b:?}");
    assert!(b.width() > b.height() * 1.9, "at its proportions: {b:?}");
}

/// A drag mostly down places the image as tall as the drag, at its proportions, in the box its
/// preview showed; one up and to the left places it with its far corner at the press.
#[test]
fn a_drag_in_any_direction_places_the_image_in_the_box_it_previewed() {
    let (mut u, _) = setup();
    let zoom = u.app.session.ds().unwrap().view.zoom as f32;
    let from = u.app.canvas.rect.left_top() + vec2(60.0, 80.0);
    wait_for_thumbnail(&mut u, from);
    let to = from + vec2(10.0, 200.0);
    let shown = crate::place_queue::drag_box(from, to, crate::place_queue::next_aspect(&u.app));
    drag(&mut u, from, to);
    let b = last_placed(&u);
    assert!((b.height() as f32 - 200.0 / zoom).abs() < 1.0, "as tall as the drag: {b:?}");
    assert!((b.width() as f32 - shown.width() / zoom).abs() < 1.0 && b.width() > b.height() * 1.9, "at its proportions: {b:?}");
    let press = spot(&u, 2) + vec2(300.0, 0.0);
    wait_for_thumbnail(&mut u, press);
    drag(&mut u, press, press - vec2(150.0, 20.0));
    let b = last_placed(&u);
    let corner = u.app.to_page(press);
    assert!((b.x1 - corner.x).abs() < 1.0 && (b.y1 - corner.y).abs() < 1.0, "its far corner at the press: {b:?} {corner:?}");
    assert!((b.width() as f32 - 150.0 / zoom).abs() < 1.0, "as wide as the drag: {b:?}");
}

#[test]
fn a_click_on_a_boolean_shape_fills_it() {
    let (mut u, _) = setup();
    let c = u.app.to_page(u.app.canvas.rect.center());
    let (x, y) = (c.x - 300.0, c.y);
    let id = |v: Value| NodeId(v["id"].as_u64().unwrap());
    let a = id(u.app.run("shape.rectangle", json!({"x": x - 50.0, "y": y - 50.0, "width": 80, "height": 80})).unwrap());
    let b = id(u.app.run("shape.rectangle", json!({"x": x - 20.0, "y": y - 20.0, "width": 80, "height": 80})).unwrap());
    let union = id(u.app.run("bool.union", json!({"ids": [a, b]})).unwrap());
    u.frame(vec![]);
    let p = u.app.to_screen(x, y);
    click(&mut u, p);
    let fill = u.app.session.doc().unwrap().node(union).unwrap().fills.last().map(|f| f.kind.clone());
    assert!(matches!(fill, Some(PaintKind::Image(_))), "the boolean takes the image");
}

/// A platform image decoder as the browser's: it draws a `width` × `height` picture at the size
/// [`crate::place_queue::thumbnail_size`] gives, `turned` a quarter when it applies an orientation.
struct Decoder {
    image: [u32; 2],
    turned: bool,
}

impl crate::Services for Decoder {
    fn picture_thumbnail(&mut self, _bytes: Vec<u8>, side: u32) -> Option<crate::ThumbnailFuture> {
        let [w, h] = self.image.map(f64::from);
        let [w, h] = crate::place_queue::thumbnail_size(if self.turned { h } else { w }, if self.turned { w } else { h }, side).map(|s| s as usize);
        Some(Box::pin(std::future::ready(Some(([w, h], vec![200; w * h * 4])))))
    }
}

/// Large pictures (well over the pixels decoded in a browser frame), wide and tall, take the
/// thumbnail the platform's decoder draws; one it draws turned is made as without it, at the
/// image's own proportions.
#[test]
fn the_platforms_decoder_makes_a_large_images_thumbnail() {
    for (image, turned) in [([3000, 1000], false), ([1179, 2556], false), ([3000, 1000], true)] {
        let big = image::RgbaImage::from_pixel(image[0], image[1], image::Rgba([10, 120, 200, 255]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        big.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let big = base64::engine::general_purpose::STANDARD.encode(bytes.into_inner());
        let (mut u, _) = setup_with(vec![json!({"data": big, "name": "big.png"}), json!({"data": png(), "name": "p.png"})]);
        u.app.services = Box::new(Decoder { image, turned });
        let p = spot(&u, 0);
        wait_for_thumbnail(&mut u, p);
        let mut size = None;
        for _ in 0..500 {
            u.frame(vec![Event::PointerMoved(p)]);
            size = crate::place_queue::thumbnail_picture_size(&u.app);
            if size.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let [w, h] = size.unwrap_or_else(|| panic!("{image:?}: no thumbnail"));
        assert_eq!(w > h, image[0] > image[1], "{image:?}: the thumbnail has the image's proportions, {w}×{h}");
        if !turned {
            let side = (64.0 * u.ctx.pixels_per_point()).ceil() as u32;
            let drawn = crate::place_queue::thumbnail_size(f64::from(image[0]), f64::from(image[1]), side).map(|s| s as usize);
            assert_eq!([w, h], drawn, "{image:?}: the decoder's picture is the one shown");
        }
    }
}

/// What a platform decoder draws at any thumbnail size is taken for an image of any shape, and
/// only when it isn't turned.
#[test]
fn a_decoders_thumbnail_is_taken_at_every_size_it_rounds_to() {
    for image in [[1179, 2556], [2556, 1179], [12000, 1000], [1000, 12000], [3000, 1000], [1, 5000], [5000, 3]] {
        for side in [32, 64, 96, 128, 200] {
            let size = |[w, h]: [u32; 2]| crate::place_queue::thumbnail_size(f64::from(w), f64::from(h), side).map(|s| s as usize);
            let drawn = size(image);
            let rgba = vec![0; drawn[0] * drawn[1] * 4];
            assert!(crate::place_queue::decoded(drawn, &rgba, image).is_some(), "{image:?} at {side}: {drawn:?}");
            let turned = size([image[1], image[0]]);
            if turned != drawn {
                let rgba = vec![0; turned[0] * turned[1] * 4];
                assert!(crate::place_queue::decoded(turned, &rgba, image).is_none(), "{image:?} at {side} turned: {turned:?}");
            }
        }
    }
}

/// A JPEG handed to another decoder loses the EXIF orientation FigCraft doesn't apply, and only it.
#[test]
fn a_jpeg_for_another_decoder_keeps_its_stored_orientation() {
    let image = image::RgbImage::from_pixel(40, 20, image::Rgb([200, 40, 40]));
    let mut jpeg = std::io::Cursor::new(Vec::new());
    image.write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
    let jpeg = jpeg.into_inner();
    // APP1 "Exif": a little-endian TIFF header and one IFD entry, Orientation (0x0112) = 6.
    let mut exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0".to_vec();
    exif.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0]);
    let len = u16::try_from(exif.len() + 2).unwrap().to_be_bytes();
    let turned = [&jpeg[..2], &[0xFF, 0xE1, len[0], len[1]], &exif[..], &jpeg[2..]].concat();
    assert_eq!(figcraft_render::images::dimensions(&turned), Some((20, 40)), "a decoder that applies it turns the photo");
    let stored = crate::place_queue::as_stored(&turned);
    assert_eq!(stored, jpeg, "only the EXIF segment goes");
    assert_eq!(crate::place_queue::as_stored(b"\x89PNG not a jpeg"), b"\x89PNG not a jpeg");
}

/// The browser hands over the files' contents.
struct BrowserPicks(Vec<Result<(String, Vec<u8>), String>>);

impl crate::Services for BrowserPicks {
    fn pick_open_contents_many(&mut self, _title: &str, _exts: &[&str]) -> Option<crate::ManyContentsFuture> {
        Some(Box::pin(std::future::ready(Some(self.0.clone()))))
    }
}

/// Picking several images in the browser starts the queue with those it could read, and says why
/// the others weren't.
#[test]
fn several_images_picked_in_the_browser_wait_in_the_queue() {
    let bytes = base64::engine::general_purpose::STANDARD.decode(png()).unwrap();
    let mut picks: Vec<_> = (0..3).map(|i| Ok((format!("p{i}.png"), bytes.clone()))).collect();
    picks.push(Err("Couldn't read big.png.".to_string()));
    let mut app = crate::FigApp::new(Session::new(), Box::new(BrowserPicks(picks)));
    app.import_dialog(true);
    app.poll_dialog(&egui::Context::default());
    assert_eq!(crate::place_queue::waiting(&app), 3);
    assert_eq!(app.ui.last_error.as_deref(), Some("Couldn't read big.png."));
}

/// A PDF of blank pages `w` × `h` points each, as bytes.
pub(crate) fn pdf(pages: &[(u32, u32)]) -> Vec<u8> {
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", i + 3)).collect();
    let mut objects = vec!["<</Type/Catalog/Pages 2 0 R>>".to_string(), format!("<</Type/Pages/Kids[{}]/Count {}>>", kids.join(" "), pages.len())];
    objects.extend(pages.iter().map(|(w, h)| format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {w} {h}]>>")));
    let mut out = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.push_str(&format!("{} 0 obj\n{o}\nendobj\n", i + 1));
    }
    let xref = out.len();
    out.push_str(&format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1));
    for o in offsets {
        out.push_str(&format!("{o:010} 00000 n \n"));
    }
    out.push_str(&format!("trailer\n<</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1));
    out.into_bytes()
}

/// On a board: a PDF of two 120 × 80 pages, then a picture, waiting; and a rectangle in the middle.
fn setup_with_a_pdf() -> (Ui, NodeId) {
    let mut u = Ui::new(Session::new());
    u.app.run("file.newBoard", json!({})).unwrap();
    let c = u.app.to_page(u.app.canvas.rect.center());
    let rect = u.app.run("shape.rectangle", json!({"x": c.x - 50.0, "y": c.y - 50.0, "width": 100, "height": 100})).unwrap();
    let deck = base64::engine::general_purpose::STANDARD.encode(pdf(&[(120, 80), (120, 80)]));
    crate::place_queue::start(&mut u.app, vec![json!({"data": deck, "name": "deck.pdf"}), json!({"data": png(), "name": "p.png"})]);
    u.frame(vec![]);
    (u, NodeId(rect["id"].as_u64().unwrap()))
}

#[test]
fn a_queued_pdf_clicked_on_a_shape_places_its_pages_there_and_fills_nothing() {
    let (mut u, rect) = setup_with_a_pdf();
    let before = layers(&u);
    let middle = u.app.canvas.rect.center();
    click(&mut u, middle);
    assert_eq!(layers(&u), before + 2, "a layer per page");
    let images = u.app.session.doc().unwrap().node(rect).unwrap().fills.iter().filter(|f| matches!(f.kind, PaintKind::Image(_))).count();
    assert_eq!(images, 0, "the shape isn't filled");
    let at = u.app.to_page(middle);
    let ds = u.app.session.ds().unwrap();
    let first = ds.doc.node(ds.page).unwrap().children[before];
    let b = ds.doc.world_bounds(first).unwrap();
    assert!((b.x0 - at.x).abs() < 1.0 && (b.y0 - at.y).abs() < 1.0, "the row starts where it was clicked: {b:?} {at:?}");
    assert_eq!(crate::place_queue::waiting(&u.app), 1, "the picture is next");
}

#[test]
fn a_queued_pdf_dragged_places_its_pages_at_their_size_from_the_drag_start() {
    let (mut u, _) = setup_with_a_pdf();
    let (from, to) = (spot(&u, 0), spot(&u, 0) + vec2(300.0, 40.0));
    drag(&mut u, from, to);
    let b = last_placed(&u);
    assert!((b.width() - 120.0).abs() < 0.5 && (b.height() - 80.0).abs() < 0.5, "not sized by the drag: {b:?}");
    let at = u.app.to_page(from);
    assert!((b.y0 - at.y).abs() < 1.0 && b.x0 > at.x, "the second page, right of the first from the drag start: {b:?}");
    assert_eq!(crate::place_queue::waiting(&u.app), 1);
}
