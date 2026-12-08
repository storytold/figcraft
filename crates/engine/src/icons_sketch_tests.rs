//! Matching a drawing with icon shapes, without any icon library: icons here are masks of ink.

use serde_json::json;

use super::{MAX_POINTS, Shape, SketchError, mask_shape, rank, sketch_shape};
use crate::{EngineError, Session};

/// A `size` × `size` mask inked where `inside(x, y)` holds (cell centres in 0..1).
fn mask(size: usize, inside: impl Fn(f64, f64) -> bool) -> Shape {
    let ink: Vec<bool> = (0..size * size).map(|i| inside(((i % size) as f64 + 0.5) / size as f64, ((i / size) as f64 + 0.5) / size as f64)).collect();
    mask_shape(size, size, &ink).unwrap()
}

fn filled_square() -> Shape {
    mask(64, |x, y| (0.2..0.8).contains(&x) && (0.2..0.8).contains(&y))
}

fn filled_disc() -> Shape {
    mask(64, |x, y| (x - 0.5).hypot(y - 0.5) < 0.35)
}

fn bar() -> Shape {
    mask(64, |x, y| (0.1..0.9).contains(&x) && (0.45..0.55).contains(&y))
}

/// A square outline drawn as one closed stroke.
fn square_stroke(x: f64, y: f64, side: f64) -> Vec<(f64, f64)> {
    vec![(x, y), (x + side, y), (x + side, y + side), (x, y + side), (x, y)]
}

/// A circle drawn as one stroke of `n` points.
fn circle_stroke(cx: f64, cy: f64, r: f64, n: usize) -> Vec<(f64, f64)> {
    (0..=n).map(|k| k as f64 / n as f64 * std::f64::consts::TAU).map(|a| (cx + r * a.cos(), cy + r * a.sin())).collect()
}

#[test]
fn where_and_how_big_a_sketch_is_drawn_doesnt_change_its_shape() {
    let small = sketch_shape(&[square_stroke(0.0, 0.0, 10.0)]).unwrap();
    let big = sketch_shape(&[square_stroke(-400.0, 250.0, 900.0)]).unwrap();
    let circle = sketch_shape(&[circle_stroke(0.0, 0.0, 10.0, 64)]).unwrap();
    assert!(small.distance(&big) < small.distance(&circle) / 4.0, "{} vs {}", small.distance(&big), small.distance(&circle));
    assert!(small.similarity(&big) > small.similarity(&circle));
}

/// Coordinates at the ends of what a number can hold, huge or tiny, keep their shape: nothing
/// overflows on the way to the grid.
#[test]
fn extreme_coordinates_keep_their_shape() {
    let square = sketch_shape(&[square_stroke(0.0, 0.0, 10.0)]).unwrap();
    let circle = sketch_shape(&[circle_stroke(0.0, 0.0, 10.0, 64)]).unwrap();
    let m = f64::MAX;
    let corners = |lo: f64, hi: f64| vec![(lo, lo), (hi, lo), (hi, hi), (lo, hi), (lo, lo)];
    for (what, strokes) in [
        ("the widest box", vec![corners(-m, m)]),
        ("far from the origin", vec![corners(m * 0.5, m)]),
        ("a tiny box", vec![corners(0.0, 1e-300)]),
        ("a box of subnormals", vec![corners(0.0, 1e-310)]),
    ] {
        let shape = sketch_shape(&strokes).unwrap();
        let d = shape.distance(&square);
        assert!(d.is_finite() && d < shape.distance(&circle), "{what}: {d} vs {}", shape.distance(&circle));
        assert!(shape.ink_cells() > square.ink_cells() / 2, "{what}: the outline is drawn, not one cell");
    }
}

#[test]
fn a_drawing_finds_the_icon_of_its_shape_first_even_a_filled_one() {
    let icons = vec![("bar".to_string(), bar()), ("circle".to_string(), filled_disc()), ("square".to_string(), filled_square())];
    let square = sketch_shape(&[square_stroke(5.0, 5.0, 40.0)]).unwrap();
    let ranked = rank(&square, &icons, "");
    assert_eq!(ranked.first().map(|r| r.0), Some("square"), "{ranked:?}");
    assert!(ranked.windows(2).all(|w| w[0].1 >= w[1].1), "most alike first: {ranked:?}");

    let circle = sketch_shape(&[circle_stroke(100.0, 100.0, 30.0, 48)]).unwrap();
    assert_eq!(rank(&circle, &icons, "").first().map(|r| r.0), Some("circle"));

    let line = sketch_shape(&[vec![(0.0, 0.0), (80.0, 1.0)]]).unwrap();
    assert_eq!(rank(&line, &icons, "").first().map(|r| r.0), Some("bar"));
}

#[test]
fn a_name_query_narrows_the_ranked_icons() {
    let icons = vec![("circle".to_string(), filled_disc()), ("square".to_string(), filled_square())];
    let square = sketch_shape(&[square_stroke(0.0, 0.0, 1.0)]).unwrap();
    let ranked = rank(&square, &icons, "circ");
    assert_eq!(ranked.iter().map(|r| r.0).collect::<Vec<_>>(), ["circle"]);
    assert!(rank(&square, &icons, "nothing").is_empty());
}

#[test]
fn a_sketch_with_strokes_of_one_point_still_has_a_shape() {
    let dots = sketch_shape(&[vec![(0.0, 0.0)], vec![(10.0, 10.0)]]).unwrap();
    assert_eq!(dots.ink_cells(), 2);
}

#[test]
fn an_empty_or_unusable_sketch_is_refused_not_matched() {
    assert_eq!(sketch_shape(&[]).err(), Some(SketchError::Empty));
    assert_eq!(sketch_shape(&[vec![], vec![]]).err(), Some(SketchError::Empty));
    assert_eq!(sketch_shape(&[vec![(3.0, 3.0), (3.0, 3.0)]]).err(), Some(SketchError::Dot), "a single dot has no shape");
    assert!(sketch_shape(&[vec![(0.0, 0.0), (f64::NAN, 1.0)]]).is_err());
    assert!(sketch_shape(&[vec![(0.0, 0.0), (f64::INFINITY, 1.0)]]).is_err());
    assert!(sketch_shape(&[(0..=MAX_POINTS).map(|i| (i as f64, 0.0)).collect()]).is_err());
    assert!(mask_shape(4, 4, &[false; 16]).is_none(), "no ink, no shape");
    assert!(mask_shape(4, 4, &[true; 3]).is_none(), "a mask of the wrong size");
}

#[test]
fn the_command_refuses_malformed_strokes() {
    let mut s = Session::new();
    for bad in [
        json!({}),
        json!({"strokes": "square"}),
        json!({"strokes": []}),
        json!({"strokes": [[]]}),
        json!({"strokes": [[[1, 2, 3]]]}),
        json!({"strokes": [[{"x": 1}]]}),
        json!({"strokes": [["a", "b"]]}),
        json!({"strokes": [[[1, 1], [1, 1]]]}),
        json!({"strokes": [[[0, 0], [1, 1]]], "library": "nope"}),
        json!({"strokes": [[[0, 0], [1, 1]]], "library": "bootstrap", "variant": "duotone"}),
    ] {
        assert!(matches!(s.execute("icons.sketch", &bad), Err(EngineError::BadParams { .. })), "{bad}");
    }
    let many: Vec<[f64; 2]> = (0..=MAX_POINTS).map(|i| [i as f64, 0.0]).collect();
    assert!(matches!(s.execute("icons.sketch", &json!({"strokes": [many]})), Err(EngineError::BadParams { .. })));
}
