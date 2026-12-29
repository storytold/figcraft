//! A file picked in the fill picker for a vector region's own fill goes through the same image
//! registration as the image commands: a WebM with AV1 or VP8 video fills the region as a video, and one
//! whose video can't be decoded (damaged data) is refused with the decoder's reason in a toast.

use base64::Engine as _;
use figcraft_color::{Paint, PaintKind};
use figcraft_doc::{NodeId, NodeKind};
use figcraft_engine::Session;
use serde_json::json;

use crate::colorpicker::{PickerTarget, take_picked_file};
use crate::layers_drag_tests::Ui;

/// [`crate::region_fill_rows_tests::two_region_vector`] in edit mode with its inner region
/// selected, the picker open on that region's own fill.
fn region_picker() -> (Ui, NodeId, PickerTarget) {
    let mut s = Session::new();
    let id = crate::region_fill_rows_tests::two_region_vector(&mut s);
    s.execute("vector.edit.begin", &json!({"id": id.0})).unwrap();
    s.execute("vector.edit.select", &json!({"regions": [1]})).unwrap();
    s.execute("fill.set", &json!({"ids": [id.0], "paint": Paint::solid(figcraft_color::Color::BLACK)})).unwrap();
    let target = PickerTarget::Paint { fills: true, index: 0, ids: vec![id] };
    let mut u = Ui::new(s);
    u.app.ui.picker = Some(target.clone());
    (u, id, target)
}

/// The inner region's own paints.
fn region_fills(u: &Ui, id: NodeId) -> Vec<Paint> {
    let doc = u.app.session.doc().unwrap();
    let NodeKind::Vector { network } = &doc.node(id).unwrap().kind else { panic!("not a vector") };
    network.regions[1].fills.clone().unwrap_or_default()
}

fn picked(bytes: &[u8], name: &str) -> serde_json::Value {
    json!({"data": base64::engine::general_purpose::STANDARD.encode(bytes), "name": name})
}

#[test]
fn an_av1_webm_picked_for_a_regions_fill_fills_it_with_the_video() {
    picked_webm_fills_the_region(figcraft_format::video::test_webm(&[30, 220, 120]).unwrap());
}

#[test]
fn a_vp8_webm_picked_for_a_regions_fill_fills_it_with_the_video() {
    picked_webm_fills_the_region(figcraft_format::video::test_vp8_webm(&[30, 220, 120]).unwrap());
}

/// The WebM `bytes` picked for the region's fill: the region is filled with the video, its file kept.
fn picked_webm_fills_the_region(bytes: Vec<u8>) {
    let (mut u, id, target) = region_picker();
    take_picked_file(&mut u.app, &target, &picked(&bytes, "clip.webm"));
    let fills = region_fills(&u, id);
    let PaintKind::Image(image) = &fills[0].kind else { panic!("the region's fill is the video: {fills:?}") };
    let doc = u.app.session.doc().unwrap();
    let data = doc.images.get(&image.image);
    assert_eq!(data.and_then(|d| d.bytes()).as_deref().map(Vec::as_slice), Some(bytes.as_slice()), "the file is the fill's source");
    assert!(figcraft_render::images::is_video(&image.image, data));
    assert!(u.app.ui.toast.is_none(), "nothing to say: {:?}", u.app.ui.toast);
}

#[test]
fn a_damaged_webm_picked_for_a_regions_fill_is_refused_with_the_reason() {
    let (mut u, id, target) = region_picker();
    let before = region_fills(&u, id);
    let bytes = figcraft_format::video::test_mkv("V_VP8", Vec::new(), (32, 32), [(vec![0; 16], true)]).unwrap();
    take_picked_file(&mut u.app, &target, &picked(&bytes, "clip.webm"));
    let toast = u.app.ui.toast.as_ref().map(|t| t.0.clone()).unwrap_or_default();
    assert!(toast.contains("WebM") && toast.contains("can't be played"), "the toast says why: {toast:?}");
    assert_eq!(region_fills(&u, id), before, "the region keeps its paint");
    assert!(u.app.session.doc().unwrap().images.is_empty());
}
