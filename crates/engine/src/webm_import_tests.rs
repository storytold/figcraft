//! WebM videos go into a design as MP4 ones do: Place image, a drop on the canvas, Import and the
//! fill picker all bring them in through `file.import` as a layer filled with the video, its file
//! kept as it came, its video AV1, VP9 or VP8. A WebM whose video can't be decoded (damaged or
//! cut short) is refused, saying why.

use base64::Engine as _;
use figcraft_color::{ImageFilters, PaintKind};
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[test]
fn an_av1_webm_placed_fills_a_layer_of_its_size_with_its_first_frame() {
    let bytes = figcraft_format::video::test_webm(&[30, 220, 120]).unwrap();
    let mut s = Session::new();
    ex(&mut s, "file.new", json!({}));
    let id = id_of(&ex(&mut s, "file.import", json!({"data": b64(&bytes), "name": "clip.webm", "x": 0, "y": 0}))["id"]).unwrap();
    let doc = s.doc().unwrap();
    let node = doc.node(id).unwrap();
    assert_eq!((node.name.as_str(), node.width, node.height), ("clip", 32.0, 32.0));
    let PaintKind::Image(image) = &node.fills[0].kind else { panic!("an image fill") };
    let data = doc.images.get(&image.image);
    assert_eq!(data.and_then(|d| d.bytes()).as_deref().map(Vec::as_slice), Some(bytes.as_slice()), "the file is the fill's source");
    assert!(figcraft_render::images::is_video(&image.image, data));
    let still = figcraft_render::images::get(&image.image, data, &ImageFilters::default(), doc.color_profile).expect("its first frame");
    assert!(still.pixel(16, 16).unwrap().red() < 60, "the first, dark frame shows");
}

#[test]
fn a_vp9_webm_placed_fills_a_layer_with_its_first_frame_and_takes_playback_options() {
    let bytes = figcraft_format::video::test_vp9_webm(&[30, 220, 120]).unwrap();
    let mut s = Session::new();
    ex(&mut s, "file.new", json!({}));
    let id = id_of(&ex(&mut s, "file.import", json!({"data": b64(&bytes), "name": "clip.webm", "x": 0, "y": 0}))["id"]).unwrap();
    let doc = s.doc().unwrap();
    let node = doc.node(id).unwrap();
    assert_eq!((node.name.as_str(), node.width, node.height), ("clip", 32.0, 32.0));
    let PaintKind::Image(image) = &node.fills[0].kind else { panic!("an image fill") };
    let data = doc.images.get(&image.image);
    assert_eq!(data.and_then(|d| d.bytes()).as_deref().map(Vec::as_slice), Some(bytes.as_slice()), "the file is the fill's source");
    assert!(figcraft_render::images::is_video(&image.image, data));
    let still = figcraft_render::images::get(&image.image, data, &ImageFilters::default(), doc.color_profile).expect("its first frame");
    assert!(still.pixel(16, 16).unwrap().red() < 60, "the first, dark frame shows");
    // Autoplay, Loop and Mute are the fill's, whatever its codec: on, looping and muted until set.
    let first = ex(&mut s, "proto.videoPlayback", json!({"id": id}));
    assert_eq!((first["autoplay"].clone(), first["loop"].clone(), first["mute"].clone()), (json!(true), json!(true), json!(true)));
    let set = ex(&mut s, "proto.videoPlayback", json!({"id": id, "autoplay": false, "loop": false, "mute": false}));
    assert_eq!((set["autoplay"].clone(), set["loop"].clone(), set["mute"].clone()), (json!(false), json!(false), json!(false)));
    let doc = s.doc().unwrap();
    let PaintKind::Image(image) = &doc.node(id).unwrap().fills[0].kind else { panic!("an image fill") };
    assert!(!image.video.autoplay && !image.video.looping && !image.video.muted, "the fill keeps them: {:?}", image.video);
    // The presenter's player plays the fill's own file through its frames and back to the start.
    let bytes = doc.images.get(&image.image).and_then(|d| d.bytes()).unwrap();
    let clip = figcraft_format::video::Clip::open(std::sync::Arc::new(bytes.to_vec())).expect("the fill plays");
    let mut player = figcraft_format::video::Player::new(clip).unwrap();
    let mut grey = |t: f64| player.frame_at(t).map(|f| f.rgba[0]).expect("a frame");
    let (start, second, again) = (grey(0.0), grey(0.15), grey(0.31));
    assert!(start < 80 && second > 150, "its frames play in order: {start} {second}");
    assert!(again.abs_diff(start) <= 3, "past its end it starts again: {again} {start}");
}

#[test]
fn a_vp8_webm_placed_fills_a_layer_with_its_first_frame_and_plays_with_the_fills_options() {
    let bytes = figcraft_format::video::test_vp8_webm(&[30, 220, 120]).unwrap();
    let mut s = Session::new();
    ex(&mut s, "file.new", json!({}));
    let id = id_of(&ex(&mut s, "file.import", json!({"data": b64(&bytes), "name": "clip.webm", "x": 0, "y": 0}))["id"]).unwrap();
    let doc = s.doc().unwrap();
    let node = doc.node(id).unwrap();
    assert_eq!((node.name.as_str(), node.width, node.height), ("clip", 32.0, 32.0));
    let PaintKind::Image(image) = &node.fills[0].kind else { panic!("an image fill") };
    let data = doc.images.get(&image.image);
    assert_eq!(data.and_then(|d| d.bytes()).as_deref().map(Vec::as_slice), Some(bytes.as_slice()), "the file is the fill's source");
    assert!(figcraft_render::images::is_video(&image.image, data));
    let still = figcraft_render::images::get(&image.image, data, &ImageFilters::default(), doc.color_profile).expect("its first frame");
    assert!(still.pixel(16, 16).unwrap().red() < 60, "the first, dark frame shows");
    let set = ex(&mut s, "proto.videoPlayback", json!({"id": id, "autoplay": false, "loop": false, "mute": false}));
    assert_eq!((set["autoplay"].clone(), set["loop"].clone(), set["mute"].clone()), (json!(false), json!(false), json!(false)));
    // The presenter's player plays the fill's own file through its frames and back to the start.
    let doc = s.doc().unwrap();
    let PaintKind::Image(image) = &doc.node(id).unwrap().fills[0].kind else { panic!("an image fill") };
    assert!(!image.video.autoplay && !image.video.looping && !image.video.muted, "the fill keeps them: {:?}", image.video);
    let bytes = doc.images.get(&image.image).and_then(|d| d.bytes()).unwrap();
    let clip = figcraft_format::video::Clip::open(std::sync::Arc::new(bytes.to_vec())).expect("the fill plays");
    let mut player = figcraft_format::video::Player::new(clip).unwrap();
    let mut grey = |t: f64| player.frame_at(t).map(|f| f.rgba[0]).expect("a frame");
    let (start, second, again) = (grey(0.0), grey(0.15), grey(0.31));
    assert!(start < 80 && second > 150, "its frames play in order: {start} {second}");
    assert!(again.abs_diff(start) <= 3, "past its end it starts again: {again} {start}");
}

#[test]
fn a_junk_or_cut_short_webm_is_refused_with_the_reason() {
    let junk_vp8 = figcraft_format::video::test_mkv("V_VP8", Vec::new(), (32, 32), [(vec![0; 16], true)]).unwrap();
    let junk_vp9 = figcraft_format::video::test_mkv("V_VP9", Vec::new(), (32, 32), [(vec![0x82, 0x49, 0x83, 0x42, 0], true)]).unwrap();
    let mut cut = figcraft_format::video::test_vp8_webm(&[30, 220]).unwrap();
    cut.truncate(cut.len() - 20);
    let mut s = Session::new();
    ex(&mut s, "file.new", json!({}));
    for bytes in [junk_vp8, junk_vp9, cut] {
        let err = s.execute("file.import", &json!({"data": b64(&bytes), "name": "clip.webm"})).unwrap_err().to_string();
        assert!(err.contains("WebM"), "{err}");
    }
    assert!(s.doc().unwrap().images.is_empty());
}
