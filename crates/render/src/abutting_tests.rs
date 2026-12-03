//! Rectangles that touch draw as one solid area at any zoom: no lighter hairline where their
//! shared edge falls inside a device pixel (#544). Edges that touch nothing keep their exact
//! coverage.

use figcraft_color::{Color, Paint};
use figcraft_doc::{Document, NodeKind};

use super::*;

/// A 2×2 block of 20-unit black squares at (10, 10) on a white page, drawn at `scale` (`lod`:
/// as the zoomed-out canvas preview does); the red values along the block's middle row. The
/// scales tested put the shared edges (30 units in) and the outer ones (10 and 50 units in)
/// inside device pixels.
fn middle_row(scale: f64, lod: bool) -> Vec<u8> {
    let mut d = Document::new("abutting");
    let page = d.first_page().unwrap();
    for (x, y) in [(10.0, 10.0), (30.0, 10.0), (10.0, 30.0), (30.0, 30.0)] {
        let n = d.create(page, NodeKind::Rectangle, "Square", x, y, 20.0, 20.0).unwrap();
        d.get_mut(n).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    }
    let size = (60.0 * scale).ceil() as u32;
    let view = View { origin: (0.0, 0.0), scale, width: size, height: size };
    let opts = Options { background: Some(Color::WHITE), lod, ..Default::default() };
    let pix = render_view_single(&d, page, &view, &opts).unwrap();
    // Through the squares' shared horizontal edge too.
    let y = (30.0 * scale) as u32;
    (0..size).map(|x| pix.pixel(x, y).unwrap().red()).collect()
}

#[test]
fn touching_squares_leave_no_gap_where_they_meet() {
    let cases = [(1.35, false), (0.75, false), (2.25, false), (0.45, true), (0.35, true)];
    for (scale, lod) in cases {
        let row = middle_row(scale, lod);
        let (left, right) = (10.0 * scale, 50.0 * scale);
        let inside = &row[left.ceil() as usize..right.floor() as usize];
        assert!(inside.iter().all(|&r| r == 0), "scale {scale}, preview {lod}: inside the block {inside:?}");
        // The block's outer edges, cutting pixels, still cover them in part.
        for edge in [left.floor() as usize, right.floor() as usize] {
            assert!(row[edge] > 0 && row[edge] < 255, "scale {scale}, preview {lod}: outer edge pixel {edge} holds {}", row[edge]);
        }
    }
}

/// Sides a hair apart on either side of the middle of a pixel meet on one pixel boundary, not
/// one each (a whole pixel apart).
#[test]
fn squares_a_hair_apart_across_the_middle_of_a_pixel_meet_on_one_boundary() {
    let mut d = Document::new("hair");
    let page = d.first_page().unwrap();
    for (x, w) in [(10.0, 20.4999), (30.5001, 20.0)] {
        let n = d.create(page, NodeKind::Rectangle, "Square", x, 10.0, w, 20.0).unwrap();
        d.get_mut(n).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    }
    let view = View { origin: (0.0, 0.0), scale: 1.0, width: 60, height: 40 };
    let opts = Options { background: Some(Color::WHITE), ..Default::default() };
    let pix = render_view_single(&d, page, &view, &opts).unwrap();
    let row: Vec<u8> = (11..50).map(|x| pix.pixel(x, 20).unwrap().red()).collect();
    assert!(row.iter().all(|&r| r == 0), "between the squares {row:?}");
}
