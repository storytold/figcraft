//! A video fill's play, scrub and time controls in the fill picker: they move the video shown on
//! the canvas and leave the document alone.

use std::sync::Arc;

use base64::Engine as _;
use egui::accesskit::Node;
use egui::{Pos2, Rect, pos2};
use figcraft_color::PaintKind;
use figcraft_doc::anim::motion::{AnimProperty, AnimValue};
use figcraft_doc::{Document, NodeId};
use figcraft_engine::Session;
use figcraft_geom::Vec2;
use serde_json::json;

use super::{canvas_doc, clock_text};
use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, has_text, texts};
use crate::widgets::colorpicker::{PickerTarget, window_id};

/// A rectangle filled with a 3-second video that gets brighter frame by frame, selected, with
/// its fill's picker open.
fn video_layer() -> (Ui, NodeId) {
    let (s, id) = video_session();
    open_picker(Ui::new(s), id)
}

fn video_session() -> (Session, NodeId) {
    let lumas: Vec<u8> = (0..30).map(|i| 16 + i * 7).collect();
    let clip = figcraft_format::video::test_clip(&lumas).unwrap();
    let mut s = Session::new();
    let r = s.execute("shape.rectangle", &json!({"x": 100, "y": 100, "width": 64, "height": 64})).unwrap();
    let id = crate::present_tests::id(&r);
    let data = base64::engine::general_purpose::STANDARD.encode(clip);
    s.execute("image.place", &json!({"data": data, "target": id, "mode": "fill"})).unwrap();
    s.execute("select.set", &json!({"ids": [id]})).unwrap();
    (s, id)
}

fn open_picker(mut u: Ui, id: NodeId) -> (Ui, NodeId) {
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

/// The picker's time readout.
fn readout(u: &mut Ui) -> String {
    texts(&flat(&u.frame_output(vec![]).shapes)).into_iter().map(|(t, _, _)| t).find(|t| t.contains(" / ")).expect("a time readout")
}

/// What the canvas draws (Motion's preview when it has one, as the canvas picks it), and the
/// seconds the video fill is held at there.
fn on_canvas(u: &mut Ui, id: NodeId) -> (Arc<Document>, f64) {
    let doc = match u.app.render_preview() {
        Some(doc) => doc,
        None => u.app.canvas_document(u.app.session.ds().unwrap()).0,
    };
    let at = doc.node(id).unwrap().fills.iter().find_map(|p| match &p.kind {
        PaintKind::Image(img) => Some(img.video.playhead.map_or(0.0, |h| h.offset)),
        _ => None,
    });
    (doc.clone(), at.unwrap())
}

/// The mean brightness of layer `id` as `doc` draws it.
fn brightness(doc: &Document, id: NodeId) -> f64 {
    let pix = figcraft_render::render_node(doc, id, 1.0).unwrap();
    let px = pix.data();
    px.chunks(4).map(|c| f64::from(c[1])).sum::<f64>() / (px.len() / 4) as f64
}

#[test]
fn play_and_pause_preview_the_video_on_the_canvas_without_editing_the_document() {
    let (mut u, id) = video_layer();
    let before = u.app.session.ds().unwrap().doc.clone();
    assert!(shows(&mut u, "0:00.0 / 0:03.0"), "the time and the length, in tenths for a short clip");
    let (_, at) = on_canvas(&mut u, id);
    assert!(at == 0.0, "the first frame until it plays");

    let play = control(&mut u, "Play").expect("a play button");
    click(&mut u, play.center());
    wait(&mut u, 1.5);
    let time = readout(&mut u);
    assert!(time.ends_with(" / 0:03.0") && time != "0:00.0 / 0:03.0", "the time runs: {time}");
    let (playing, at) = on_canvas(&mut u, id);
    assert!(at > 1.0 && at < 2.0, "the canvas shows the frame playing: {at}");
    assert!(brightness(&playing, id) > brightness(&before, id) + 10.0, "a later, brighter frame is drawn");
    assert!(Arc::ptr_eq(&u.app.session.ds().unwrap().doc, &before), "the document is untouched");
    let pause = control(&mut u, "Pause").expect("a pause button while it plays");
    click(&mut u, pause.center());
    let (_, held) = on_canvas(&mut u, id);
    wait(&mut u, 1.0);
    let (_, still) = on_canvas(&mut u, id);
    assert!(held == still, "paused, it holds its frame");
    assert!(control(&mut u, "Play").is_some());

    // Closed, the picker leaves the canvas with the document as it is.
    u.app.ui.picker = None;
    u.frame(vec![]);
    assert!(canvas_doc(&u.app, &before).is_none());
}

#[test]
fn the_video_plays_and_scrubs_on_the_canvas_while_motion_previews_the_page() {
    let (mut s, id) = video_session();
    let r = s.execute("shape.rectangle", &json!({"x": 300, "y": 100, "width": 20, "height": 20})).unwrap();
    let moving = crate::present_tests::id(&r);
    {
        let ds = s.ds_mut().unwrap();
        let doc = Arc::make_mut(&mut ds.doc);
        let pos = doc.node_mut(moving).unwrap().motion.ensure_track(AnimProperty::Position);
        pos.set_key(0, AnimValue::Vec2(Vec2::new(300.0, 100.0)), None);
        pos.set_key(1000, AnimValue::Vec2(Vec2::new(400.0, 100.0)), None);
    }
    s.execute("select.set", &json!({"ids": [id]})).unwrap();
    let mut u = Ui::new(s);
    crate::motion::set_open(&mut u.app, true);
    u.app.ui.motion.playhead_ms = 500.0;
    let (mut u, id) = open_picker(u, id);
    let before = u.app.session.ds().unwrap().doc.clone();
    assert!(u.app.render_preview().is_some(), "Motion draws the page at its playhead");

    let play = control(&mut u, "Play").expect("a play button");
    click(&mut u, play.center());
    wait(&mut u, 1.5);
    let (playing, at) = on_canvas(&mut u, id);
    assert!(at > 1.0, "the canvas shows the frame playing: {at}");
    let x = playing.node(moving).unwrap().transform.as_coeffs()[4];
    assert!(x > 300.0, "with Motion's page under it: {x}");
    assert!(brightness(&playing, id) > brightness(&before, id) + 10.0, "a later, brighter frame is drawn");
    let pause = control(&mut u, "Pause").expect("a pause button while it plays");
    click(&mut u, pause.center());
    let (first, _) = on_canvas(&mut u, id);
    let (again, _) = on_canvas(&mut u, id);
    assert!(Arc::ptr_eq(&first, &again), "a held frame hands the renderer the same page");

    let bar = control(&mut u, "Video position").expect("a scrubber");
    let from = pos2(bar.min.x + 2.0, bar.center().y);
    let to = pos2(bar.max.x - 2.0, bar.center().y);
    u.drag_to(from, to);
    u.button(to, false);
    u.frame(vec![]);
    let (_, scrubbed) = on_canvas(&mut u, id);
    assert!(scrubbed > at + 0.5, "scrubbed along, Motion's page shows the new frame: {scrubbed} after {at}");
    assert!(Arc::ptr_eq(&u.app.session.ds().unwrap().doc, &before), "the document is untouched");
}

#[test]
fn short_clips_read_in_tenths_and_the_time_never_runs_ahead() {
    assert!(clock_text(0.46, true) != clock_text(0.0, true), "under a second the time still moves");
    assert!(clock_text(0.99, true) == clock_text(0.9, true), "rounded down, not up to the next tenth");
    assert!(clock_text(59.9, false) == clock_text(59.0, false), "whole seconds for longer clips");
    assert!(clock_text(f64::NAN, true) == clock_text(0.0, true), "nothing to read is the start");
    assert!(clock_text(3725.0, false).matches(':').count() == 2, "hours from an hour");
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
    let (_, at) = on_canvas(&mut u, id);
    assert!(at > 1.5, "dragged most of the way along: {at}");
    let time = readout(&mut u);
    assert!(time.ends_with(" / 0:03.0") && time != "0:00.0 / 0:03.0", "the time follows the scrubber: {time}");
    wait(&mut u, 1.0);
    assert!(on_canvas(&mut u, id).1 == at, "scrubbing doesn't start it playing");
    assert!(control(&mut u, "Play").is_some());
}

#[test]
fn scrubbing_a_playing_video_follows_the_pointer_and_resumes_on_release() {
    let (mut u, id) = video_layer();
    let play = control(&mut u, "Play").expect("a play button");
    click(&mut u, play.center());
    wait(&mut u, 0.3);

    let bar = control(&mut u, "Video position").expect("a scrubber");
    let point = |t: f32| pos2(bar.min.x + bar.width() * t, bar.center().y);
    let p0 = point(0.15);
    let p1 = point(0.4);
    let p2 = point(0.65);
    u.frame(vec![egui::Event::PointerMoved(p0)]);
    u.button(p0, true);
    let now = u.app.clock.now();
    u.advance_clock(now + 0.25);
    u.frame(vec![egui::Event::PointerMoved(p1)]);
    let (_, mid) = on_canvas(&mut u, id);
    let now = u.app.clock.now();
    u.advance_clock(now + 0.25);
    u.frame(vec![egui::Event::PointerMoved(p2)]);
    u.button(p2, false);
    u.frame(vec![]);
    let (_, landed) = on_canvas(&mut u, id);
    assert!(mid > 0.8 && mid < 1.6, "scrubber followed the mid-drag move while playing: {mid}");
    assert!(landed > mid + 0.4 && landed < 2.4, "scrubber kept following the pointer to the final position: {landed} after {mid}");
    assert!(control(&mut u, "Pause").is_some(), "releasing the scrubber keeps playing");
    wait(&mut u, 0.4);
    let (_, resumed) = on_canvas(&mut u, id);
    assert!(resumed > landed + 0.2, "playback resumed from the scrubbed position: {resumed} after {landed}");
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
