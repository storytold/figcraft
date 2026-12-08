//! A video fill's play, scrub and time controls in the fill picker: they move the video shown on
//! the canvas and leave the document alone.

use std::sync::Arc;

use base64::Engine as _;
use egui::accesskit::Node;
use egui::{Pos2, Rect, pos2};
use figcraft_color::PaintKind;
use figcraft_doc::{Document, NodeId};
use figcraft_engine::Session;
use serde_json::json;

use super::canvas_doc;
use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, has_text};
use crate::widgets::colorpicker::{PickerTarget, window_id};

/// A rectangle filled with a 3-second video that gets brighter frame by frame, selected, with
/// its fill's picker open.
fn video_layer() -> (Ui, NodeId) {
    let lumas: Vec<u8> = (0..30).map(|i| 16 + i * 7).collect();
    let clip = figcraft_format::video::test_clip(&lumas).unwrap();
    let mut s = Session::new();
    let r = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 64, "height": 64})).unwrap();
    let id = crate::present_tests::id(&r);
    let data = base64::engine::general_purpose::STANDARD.encode(clip);
    s.execute("image.place", &json!({"data": data, "target": id, "mode": "fill"})).unwrap();
    s.execute("select.set", &json!({"ids": [id]})).unwrap();
    let mut u = Ui::new(s);
    let index = u.app.session.doc().unwrap().node(id).unwrap().fills.len() - 1;
    u.app.ui.picker = Some(PickerTarget::Paint { fills: true, index, ids: vec![id] });
    for _ in 0..4 {
        u.frame(vec![]);
    }
    (u, id)
}

fn nodes(u: &mut Ui) -> Vec<Node> {
    u.ctx.enable_accesskit();
    u.frame(vec![]);
    u.frame_output(vec![]).platform_output.accesskit_update.expect("an AccessKit update").nodes.into_iter().map(|(_, n)| n).collect()
}

/// The control named `name` inside the picker.
fn control(u: &mut Ui, name: &str) -> Option<Rect> {
    let picker = u.ctx.memory(|m| m.area_rect(window_id()))?;
    nodes(u).iter().filter(|n| n.label() == Some(name)).find_map(|n| {
        let b = n.bounds()?;
        let r = Rect::from_min_max(pos2(b.x0 as f32, b.y0 as f32), pos2(b.x1 as f32, b.y1 as f32));
        picker.contains(r.center()).then_some(r)
    })
}

fn click(u: &mut Ui, at: Pos2) {
    u.button(at, true);
    u.button(at, false);
    u.frame(vec![]);
}

/// Wait `secs` on the UI clock, then draw a frame.
fn wait(u: &mut Ui, secs: f64) {
    let now = u.app.clock.now();
    u.advance_clock(now + secs);
    u.frame(vec![]);
}

fn shows(u: &mut Ui, text: &str) -> bool {
    has_text(&flat(&u.frame_output(vec![]).shapes), text)
}

/// What the canvas draws for the document, and the seconds the video fill is held at there.
fn on_canvas(u: &Ui, id: NodeId) -> (Arc<Document>, f64) {
    let base = u.app.session.ds().unwrap().doc.clone();
    let doc = canvas_doc(&u.app, &base).unwrap_or(base);
    let at = doc.node(id).unwrap().fills.iter().find_map(|p| match &p.kind {
        PaintKind::Image(img) => Some(img.video.playhead.map_or(0.0, |h| h.offset)),
        _ => None,
    });
    (doc.clone(), at.unwrap())
}

/// The mean brightness of layer `id` as `doc` draws it.
fn brightness(doc: &Document, id: NodeId) -> f64 {
    let pix = figcraft_render::render_node_at(doc, id, 1.0, 0.0).unwrap();
    let px = pix.data();
    px.chunks(4).map(|c| f64::from(c[1])).sum::<f64>() / (px.len() / 4) as f64
}

#[test]
fn play_and_pause_preview_the_video_on_the_canvas_without_editing_the_document() {
    let (mut u, id) = video_layer();
    let before = u.app.session.ds().unwrap().doc.clone();
    assert!(shows(&mut u, "0:00 / 0:03"), "the time and the length");
    let (_, at) = on_canvas(&u, id);
    assert!(at == 0.0, "the first frame until it plays");

    let play = control(&mut u, "Play").expect("a play button");
    click(&mut u, play.center());
    wait(&mut u, 1.5);
    assert!(shows(&mut u, "0:01 / 0:03"), "the time runs");
    let (playing, at) = on_canvas(&u, id);
    assert!(at > 1.0 && at < 2.0, "the canvas shows the frame playing: {at}");
    assert!(brightness(&playing, id) > brightness(&before, id) + 10.0, "a later, brighter frame is drawn");
    assert!(Arc::ptr_eq(&u.app.session.ds().unwrap().doc, &before), "the document is untouched");
    let pause = control(&mut u, "Pause").expect("a pause button while it plays");
    click(&mut u, pause.center());
    let (_, held) = on_canvas(&u, id);
    wait(&mut u, 1.0);
    let (_, still) = on_canvas(&u, id);
    assert!(held == still, "paused, it holds its frame");
    assert!(control(&mut u, "Play").is_some());

    // Closed, the picker leaves the canvas with the document as it is.
    u.app.ui.picker = None;
    u.frame(vec![]);
    assert!(canvas_doc(&u.app, &before).is_none());
}

#[test]
fn the_scrubber_moves_the_frame_shown_and_keeps_it_paused() {
    let (mut u, id) = video_layer();
    let bar = control(&mut u, "Video position").expect("a scrubber");
    let from = pos2(bar.min.x + 2.0, bar.center().y);
    let to = pos2(bar.min.x + bar.width() * 0.8, bar.center().y);
    u.drag_to(from, to);
    u.button(to, false);
    u.frame(vec![]);
    let (_, at) = on_canvas(&u, id);
    assert!(at > 1.5, "dragged most of the way along: {at}");
    assert!(shows(&mut u, "0:02 / 0:03"));
    wait(&mut u, 1.0);
    assert!(on_canvas(&u, id).1 == at, "scrubbing doesn't start it playing");
    assert!(control(&mut u, "Play").is_some());
}

#[test]
fn a_still_image_has_no_video_controls() {
    let mut s = Session::new();
    let r = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 64, "height": 64})).unwrap();
    let id = crate::present_tests::id(&r);
    let image = image::RgbaImage::from_pixel(8, 4, image::Rgba([200, 0, 0, 255]));
    let mut png = std::io::Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(png.into_inner());
    s.execute("image.place", &json!({"data": data, "target": id})).unwrap();
    s.execute("select.set", &json!({"ids": [id]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.picker = Some(PickerTarget::Paint { fills: true, index: 1, ids: vec![id] });
    u.frame(vec![]);
    assert!(shows(&mut u, "Upload from computer"), "the image's picker is open");
    assert!(control(&mut u, "Video position").is_none());
}
