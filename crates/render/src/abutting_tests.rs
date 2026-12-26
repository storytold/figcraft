//! Rectangles that touch draw as one solid area at any zoom: no lighter hairline where their
//! shared edge falls inside a device pixel (#544). Edges, and parts of edges, that touch nothing
//! keep their exact coverage.

use figcraft_color::{Color, Paint, PaintKind};
use figcraft_doc::{Document, NodeKind};

use super::*;

/// Rectangles `(x, y, w, h)` filled with `fill` on a white page, drawn at `scale` from `origin`
/// into a square `size` pixels wide (`lod`: as the zoomed-out canvas preview does).
fn render_with(fill: &Paint, rects: &[(f64, f64, f64, f64)], origin: (f64, f64), scale: f64, size: u32, lod: bool) -> Pixmap {
    let mut d = Document::new("abutting");
    let page = d.first_page().unwrap();
    for &(x, y, w, h) in rects {
        let n = d.create(page, NodeKind::Rectangle, "Box", x, y, w, h).unwrap();
        d.get_mut(n).unwrap().fills = vec![fill.clone()];
    }
    let view = View { origin, scale, width: size, height: size };
    let opts = Options { background: Some(Color::WHITE), lod, ..Default::default() };
    render_view_single(&d, page, &view, &opts).unwrap()
}

/// [`render_with`] black.
fn render(rects: &[(f64, f64, f64, f64)], origin: (f64, f64), scale: f64, size: u32, lod: bool) -> Pixmap {
    render_with(&Paint::solid(Color::BLACK), rects, origin, scale, size, lod)
}

/// The red values along row `y` (in units) of `pix` drawn at `scale`.
fn row(pix: &Pixmap, y: f64, scale: f64) -> Vec<u8> {
    let y = (y * scale) as u32;
    (0..pix.width()).map(|x| pix.pixel(x, y).unwrap().red()).collect()
}

#[test]
fn touching_squares_leave_no_gap_where_they_meet() {
    // A 2×2 block of 20-unit squares at (10, 10); the scales put the shared edges (30 units in)
    // and the outer ones (10 and 50 units in) inside device pixels.
    let block = [(10.0, 10.0, 20.0, 20.0), (30.0, 10.0, 20.0, 20.0), (10.0, 30.0, 20.0, 20.0), (30.0, 30.0, 20.0, 20.0)];
    // The last two draw each square under two pixels wide, through the tiny-layer splat.
    let cases = [(1.35, false), (0.75, false), (2.25, false), (0.45, true), (0.35, true), (0.075, true), (0.09, true)];
    for (scale, lod) in cases {
        let pix = render(&block, (0.0, 0.0), scale, (60.0 * scale).ceil() as u32, lod);
        // Through the squares' shared horizontal edge too.
        let row = row(&pix, 30.0, scale);
        let (left, right) = (10.0 * scale, 50.0 * scale);
        let inside = &row[left.ceil() as usize..right.floor() as usize];
        assert!(inside.iter().all(|&r| r == 0), "scale {scale}, preview {lod}: inside the block {inside:?}");
        // The block's outer edges, cutting pixels, still cover them in part.
        for edge in [left.floor() as usize, right.floor() as usize] {
            assert!(row[edge] > 0 && row[edge] < 255, "scale {scale}, preview {lod}: outer edge pixel {edge} holds {}", row[edge]);
        }
    }
}

/// The system fills each box where it lies: two halves of a pixel, one over the other, leave a
/// quarter of what is under them. The canvas still closes the gap.
#[test]
fn an_export_of_a_page_drawn_as_the_system_draws_keeps_touching_boxes_where_they_lie() {
    let mut d = Document::new("abutting");
    let page = d.first_page().unwrap();
    if let NodeKind::Page { system_drawing, .. } = &mut d.get_mut(page).unwrap().kind {
        *system_drawing = true;
    }
    for x in [2.0, 6.5] {
        let n = d.create(page, NodeKind::Rectangle, "Box", x, 2.0, 4.5, 8.0).unwrap();
        d.get_mut(n).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    }
    let view = View { origin: (0.0, 0.0), scale: 1.0, width: 12, height: 12 };
    let seam = |lod| {
        let opts = Options { background: Some(Color::WHITE), lod, ..Default::default() };
        render_view_single(&d, page, &view, &opts).unwrap().pixel(6, 6).unwrap().red()
    };
    assert!((60..=68).contains(&seam(false)), "{}", seam(false));
    assert_eq!(seam(true), 0);

    // In a pattern of the two as well, and each layer as its own page is drawn.
    let source = d.create(page, NodeKind::Frame, "Tile", 100.0, 0.0, 12.0, 12.0).unwrap();
    d.get_mut(source).unwrap().fills = vec![Paint::solid(Color::WHITE)];
    for x in [2.0, 6.5] {
        let n = d.create(source, NodeKind::Rectangle, "Box", x, 2.0, 4.5, 8.0).unwrap();
        d.get_mut(n).unwrap().fills = vec![Paint::solid(Color::BLACK)];
    }
    let other = d.add_page("Other");
    let copy = d.duplicate_all_into(&[source], other).unwrap()[0];
    d.get_mut(copy).unwrap().transform = figcraft_geom::Affine::translate((112.0, 0.0));
    let mut pix = new_pixmap(24, 12).unwrap();
    render_nodes_into(&d, &[source, copy], &View { origin: (100.0, 0.0), scale: 1.0, width: 24, height: 12 }, &mut pix);
    assert_eq!([6, 18].map(|x| (60..=68).contains(&pix.pixel(x, 6).unwrap().red())), [true, false], "each page's layer in one export");
    let filled = d.create(other, NodeKind::Rectangle, "Filled", 0.0, 0.0, 12.0, 12.0).unwrap();
    let pattern = figcraft_color::PatternPaint {
        source: source.0,
        tile: figcraft_color::PatternTile::Grid,
        scale: 1.0,
        spacing: (0.0, 0.0),
        align: figcraft_color::PatternAlign::default(),
    };
    d.get_mut(filled).unwrap().fills = vec![Paint { kind: PaintKind::Pattern(pattern), ..Paint::solid(Color::BLACK) }];
    let tile = |lod| {
        let opts = Options { background: Some(Color::WHITE), lod, ..Default::default() };
        render_view_single(&d, other, &view, &opts).unwrap().pixel(6, 6).unwrap().red()
    };
    assert!((60..=68).contains(&tile(false)), "a pattern: {}", tile(false));
    assert_eq!(tile(true), 0, "a pattern in a preview");
    // A pattern of a layer filled with that pattern.
    let outer = d.create(page, NodeKind::Rectangle, "Outer", 200.0, 0.0, 12.0, 12.0).unwrap();
    d.get_mut(outer).unwrap().fills = d.node(filled).unwrap().fills.clone();
    let PaintKind::Pattern(pattern) = &mut d.get_mut(filled).unwrap().fills[0].kind else { panic!("not a pattern") };
    pattern.source = outer.0;
    let tile = |lod| {
        let opts = Options { background: Some(Color::WHITE), lod, ..Default::default() };
        render_view_single(&d, other, &view, &opts).unwrap().pixel(6, 6).unwrap().red()
    };
    assert!((60..=68).contains(&tile(false)), "a pattern in a pattern: {}", tile(false));
    assert_eq!(tile(true), 0, "a pattern in a pattern in a preview");
}

#[test]
fn a_short_box_against_a_long_one_moves_only_where_they_touch() {
    // A tall box and, against the middle of its right side (30 units in), a short one.
    let boxes = [(10.0, 10.0, 20.0, 40.0), (30.0, 25.0, 20.0, 10.0)];
    for scale in [1.35, 0.75, 2.25] {
        let pix = render(&boxes, (0.0, 0.0), scale, (60.0 * scale).ceil() as u32, false);
        let seam = (30.0 * scale).floor() as usize;
        let touching = row(&pix, 30.0, scale);
        assert_eq!(touching[seam], 0, "scale {scale}: where they touch");
        // Above the short box the tall one's side still cuts its pixel.
        let alone = row(&pix, 15.0, scale);
        assert!(alone[seam] > 0 && alone[seam] < 255, "scale {scale}: the side alone holds {}", alone[seam]);
    }
}

#[test]
fn translucent_boxes_touching_in_part_draw_no_darker_strip() {
    let mut fill = Paint::solid(Color::BLACK);
    fill.opacity = 0.5;
    let boxes = [(10.0, 10.0, 20.0, 40.0), (30.0, 25.0, 20.0, 10.0)];
    for scale in [1.35, 0.75, 2.25] {
        let pix = render_with(&fill, &boxes, (0.0, 0.0), scale, (60.0 * scale).ceil() as u32, false);
        let row = row(&pix, 30.0, scale);
        let inside = row[(20.0 * scale) as usize];
        let seam = (30.0 * scale).floor() as usize;
        assert!(row[seam] >= inside, "scale {scale}: the seam holds {}, inside {inside}", row[seam]);
    }
}

#[test]
fn boxes_a_hair_apart_keep_the_gap_between_them() {
    // 1/10000 of a unit apart, at a zoom that makes that 0.4 of a pixel, inside pixel 5.
    let (gap, scale) = (1e-4, 4000.0);
    let pix = render(&[(10.0, 10.0, 20.0, 20.0), (30.0 + gap, 10.0, 20.0, 20.0)], (30.0 - 5.3 / scale, 20.0), scale, 12, false);
    let row: Vec<u8> = (0..pix.width()).map(|x| pix.pixel(x, 0).unwrap().red()).collect();
    assert_eq!((row[0], row[11]), (0, 0), "the boxes: {row:?}");
    assert!(row[5] > 0 && row[5] < 255, "the gap shows in part: {row:?}");
}

#[test]
fn boxes_a_hair_apart_across_a_half_pixel_still_meet() {
    // 1/50 of a pixel apart, the left box's side just before the middle of pixel 5 and the right
    // one's just after it: each rounded on its own, they would leave pixel 5 empty.
    let scale = 1000.0;
    let gap = 0.02 / scale;
    let pix = render(&[(10.0, 10.0, 20.0, 20.0), (30.0 + gap, 10.0, 20.0, 20.0)], (30.0 - 5.49 / scale, 20.0), scale, 12, false);
    let row: Vec<u8> = (0..pix.width()).map(|x| pix.pixel(x, 0).unwrap().red()).collect();
    assert!(row.iter().all(|&r| r == 0), "{row:?}");
}
