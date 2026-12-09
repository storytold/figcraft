//! Slivers: a closed curve that runs out and back along (almost) the same edge encloses nothing,
//! and the sweep must not hand it back as a contour, or it shows as a stray line (#1572).

use figcraft_doc::BoolOp;
use figcraft_geom::Rect;
use figcraft_geom::kurbo::{BezPath, PathEl, Shape};

use crate::{boolean, faces, simplify, union_faces};

/// A 600-unit square, and a sliver inside it: the out-and-back curve pair a merge left in a file
/// of the report, whose two control points differ by about a millionth.
fn square_and_sliver() -> (BezPath, BezPath) {
    let square = Rect::new(300.0, 200.0, 900.0, 800.0).to_path(0.1);
    let (a, b) = ((433.7981048786529, 327.3483349433983), (457.2662033758396, 349.41095783843036));
    let mut sliver = BezPath::new();
    sliver.move_to(a);
    sliver.curve_to((a.0 + 0.83263477167975, a.1 + 13.29176819892541), (b.0 - 11.636912420175463, b.1), b);
    sliver.curve_to((b.0 - 11.636910728325802, b.1 - 2.2981862457527313e-06), (a.0 + 0.8326374180782068, a.1 + 13.291766457535232), a);
    sliver.close_path();
    (square, sliver)
}

fn contours(p: &BezPath) -> usize {
    p.elements().iter().filter(|e| matches!(e, PathEl::MoveTo(_))).count()
}

#[test]
fn a_sliver_leaves_no_contour() {
    let (square, sliver) = square_and_sliver();
    let mut both = square.clone();
    both.extend(sliver.elements().iter().copied());
    // Outline stroke and the shape builder's merges simplify; booleans and faces sweep the same way.
    assert_eq!(contours(&simplify(&both).unwrap()), 1, "simplify");
    assert_eq!(contours(&boolean(&[square.clone(), sliver.clone()], BoolOp::Exclude).unwrap()), 1, "exclude");
    let f = faces(&[(both.clone(), true)]).unwrap();
    assert!(f.iter().all(|x| contours(&x.path) == 1), "faces");
    let merged = union_faces(f.iter().map(|x| &x.path)).unwrap();
    assert_eq!(contours(&merged), 1, "merge");
    // Nothing that encloses anything is lost.
    assert!((merged.area().abs() - square.area().abs()).abs() < 1e-3);
}

#[test]
fn a_thin_but_real_shape_stays() {
    // A tenth of a unit wide: thin, still drawn.
    let hairline = Rect::new(0.0, 0.0, 500.0, 0.1).to_path(0.1);
    assert_eq!(contours(&simplify(&hairline).unwrap()), 1);
}
