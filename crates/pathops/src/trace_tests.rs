//! Raster tracing (Vectorize): colours become stacked shapes that cover their pixels, holes stay
//! open, transparent pixels and specks get no shape.

use figcraft_geom::{Point, Shape};

use crate::trace::{TraceOptions, trace};

const RED: [u8; 4] = [220, 30, 30, 255];
const BLUE: [u8; 4] = [20, 40, 200, 255];
const CLEAR: [u8; 4] = [0, 0, 0, 0];

fn image(w: usize, h: usize, at: impl Fn(usize, usize) -> [u8; 4]) -> Vec<u8> {
    let at = &at;
    (0..h).flat_map(|y| (0..w).flat_map(move |x| at(x, y))).collect()
}

fn opts(colors: usize) -> TraceOptions {
    TraceOptions { colors, speckle: 4, tolerance: 1.0 }
}

fn inside(path: &figcraft_geom::BezPath, x: f64, y: f64) -> bool {
    path.winding(Point::new(x, y)) != 0
}

#[test]
fn two_colours_stack_largest_first_and_leave_the_transparent_margin_out() {
    // A 40 × 30 picture: a clear margin of 5, red on the left two thirds, blue on the right.
    let img = image(40, 30, |x, y| match (x, y) {
        (x, y) if !(5..35).contains(&x) || !(5..25).contains(&y) => CLEAR,
        (x, _) if x < 25 => RED,
        _ => BLUE,
    });
    let shapes = trace(&img, 40, 30, &opts(4));
    assert_eq!(shapes.len(), 2, "two colours, two shapes");
    let (bottom, top) = (&shapes[0], &shapes[1]);
    assert!(bottom.rgb[0] > bottom.rgb[2] && top.rgb[2] > top.rgb[0], "red (the larger) under blue: {:?} {:?}", bottom.rgb, top.rgb);
    // The bottom shape reaches under the top one, so the two never leave a gap between them.
    assert!(inside(&bottom.path, 10.5, 15.5) && inside(&bottom.path, 30.5, 15.5));
    assert!(inside(&top.path, 30.5, 15.5) && !inside(&top.path, 10.5, 15.5));
    for s in &shapes {
        let b = s.path.bounding_box();
        assert!(b.x0 >= 4.0 && b.y0 >= 4.0 && b.x1 <= 36.0 && b.y1 <= 26.0, "nothing in the clear margin: {b:?}");
        assert_eq!(s.opacity, 1.0);
    }
}

#[test]
fn a_ring_keeps_its_hole_and_specks_are_dropped() {
    // A square ring 4 px thick around a clear middle, and a lone pixel off to the side.
    let img = image(30, 30, |x, y| {
        let ring = (2..22).contains(&x) && (2..22).contains(&y) && !((6..18).contains(&x) && (6..18).contains(&y));
        if ring || (x, y) == (26, 26) { RED } else { CLEAR }
    });
    let shapes = trace(&img, 30, 30, &opts(2));
    assert_eq!(shapes.len(), 1);
    let ring = &shapes[0].path;
    assert!(inside(ring, 3.5, 12.0), "on the ring");
    assert!(!inside(ring, 12.0, 12.0), "the hole stays open");
    assert!(!inside(ring, 26.5, 26.5), "a one-pixel speck gets no shape");
}

#[test]
fn a_clear_or_empty_image_gives_nothing() {
    assert!(trace(&image(8, 8, |_, _| CLEAR), 8, 8, &opts(8)).is_empty());
    assert!(trace(&[], 0, 0, &opts(8)).is_empty());
    assert!(trace(&[255; 8], 4, 4, &opts(8)).is_empty(), "too few bytes for the size");
}

#[test]
fn the_blend_along_an_edge_between_two_colours_gets_no_layer_of_its_own() {
    // Red and blue halves with a one-pixel column of their blend between them.
    let img = image(400, 100, |x, _| match x {
        200 => [125, 35, 115, 255],
        x if x < 200 => RED,
        _ => BLUE,
    });
    let shapes = trace(&img, 400, 100, &opts(8));
    assert_eq!(shapes.len(), 2, "{:?}", shapes.iter().map(|s| s.rgb).collect::<Vec<_>>());
}
