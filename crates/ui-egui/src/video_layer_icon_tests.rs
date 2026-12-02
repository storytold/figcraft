//! Layers with a video fill show a video mark in the layers panel.

use figcraft_color::{ImageScaleMode, Paint};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use figcraft_doc::{Document, ImageData, ImageLoader, NodeId, NodeKind};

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

/// One rectangle filled with image `key` in a new document holding `data` under that key.
fn rect_with(key: &str, data: ImageData) -> (Document, NodeId) {
    let mut d = Document::new("t");
    let page = d.add_page("Page 1");
    d.images.insert(key.to_string(), data);
    let id = d.create(page, NodeKind::Rectangle, "Layer", 0.0, 0.0, 32.0, 32.0).unwrap();
    d.get_mut(id).unwrap().fills = vec![Paint::image(key.to_string(), ImageScaleMode::Fill)];
    (d, id)
}

#[test]
fn a_name_another_document_uses_for_a_picture_keeps_the_image_mark() {
    let clip = Arc::new(figcraft_format::video::test_clip(&[30, 220]).unwrap());
    let still = Arc::new(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec());
    let (video_doc, a) = rect_with("shared-name", ImageData::new(clip, 2, 2));
    let (still_doc, b) = rect_with("shared-name", ImageData::new(still, 1, 1));

    assert_eq!(node_icon(&video_doc, a), Icon::Video);
    assert_eq!(node_icon(&still_doc, b), Icon::Image, "the same key holds a picture here");
    assert_eq!(node_icon(&video_doc, a), Icon::Video);
}

/// A store holding one picture that counts how often it is loaded whole.
#[derive(Debug)]
struct Counting(AtomicUsize);

impl ImageLoader for Counting {
    fn store_id(&self) -> u64 {
        u64::MAX
    }

    fn load(&self, _: &str) -> Option<Arc<Vec<u8>>> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Some(Arc::new(vec![0x89; 1 << 20]))
    }

    fn stream_to(&self, _: &str, out: &mut dyn std::io::Write) -> std::io::Result<bool> {
        out.write_all(&[0x89; 1 << 20])?;
        Ok(true)
    }
}

#[test]
fn telling_a_lazy_picture_from_a_video_does_not_load_it() {
    let store = Arc::new(Counting(0.into()));
    let lazy = ImageData::lazy("lazy-picture".into(), 1 << 20, 1, 1, store.clone());
    let (d, id) = rect_with("lazy-picture", lazy);

    assert_eq!(node_icon(&d, id), Icon::Image);
    assert_eq!(store.0.load(Ordering::Relaxed), 0);
}
