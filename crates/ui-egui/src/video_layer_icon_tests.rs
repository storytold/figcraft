//! Layers with a video fill show a video mark in the layers panel.

use figcraft_color::{ImageScaleMode, Paint};
use figcraft_doc::{Document, NodeKind};

use crate::icons::Icon;
use crate::layers::node_icon;

#[test]
fn a_shape_filled_with_a_video_shows_a_play_mark() {
    let mut d = Document::new("t");
    let page = d.add_page("Page 1");
    let bytes = figcraft_format::video::test_clip(&[30, 220]).unwrap();
    let (video, ..) = figcraft_format::add_image(&mut d, bytes).unwrap();
    let mut filled = |kind: NodeKind, hash: &str| {
        let id = d.create(page, kind, "Layer", 0.0, 0.0, 32.0, 32.0).unwrap();
        d.get_mut(id).unwrap().fills = vec![Paint::image(hash.to_string(), ImageScaleMode::Fill)];
        id
    };
    let rect = filled(NodeKind::Rectangle, &video);
    let ellipse = filled(NodeKind::Ellipse { start: 0.0, sweep: std::f64::consts::TAU, inner: 0.0 }, &video);
    let frame = filled(NodeKind::Frame, &video);
    let still = filled(NodeKind::Rectangle, "not-a-video");

    assert_eq!(node_icon(&d, rect), Icon::Video);
    assert_eq!(node_icon(&d, ellipse), Icon::Video, "any shape, not only rectangles");
    assert_eq!(node_icon(&d, frame), Icon::Frame, "a frame keeps its own mark");
    assert_eq!(node_icon(&d, still), Icon::Image, "an image that isn't a video keeps the image mark");
}
