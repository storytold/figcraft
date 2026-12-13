//! Where a dashed stroke's pattern falls: a dash offset moves it along the path, and dashes centred
//! on corners put a dash on every corner with the dashes on each side spread evenly between them.

use figcraft_doc::{StrokeAlign, StrokeProps};
use figcraft_geom::Point;
use figcraft_geom::kurbo::{BezPath, PathEl, Rect, Shape};

use crate::stroke_center;
use crate::width::dash_layout;

fn dashed(dashes: &[f64], offset: f64, corners: bool) -> StrokeProps {
    StrokeProps { weight: 2.0, dashes: dashes.to_vec(), align: StrokeAlign::Center, dash_offset: offset, dash_corners: corners, ..Default::default() }
}

fn line(len: f64) -> BezPath {
    let mut p = BezPath::new();
    p.move_to((0.0, 0.0));
    p.line_to((len, 0.0));
    p
}

fn covers(p: &BezPath, x: f64, y: f64) -> bool {
    p.winding(Point::new(x, y)) != 0
}

/// A point on each side just before and just after every corner of a 113 × 67 rectangle (a size the
/// pattern doesn't divide, so a pattern run on from the start breaks unevenly at the corners).
const NEAR_CORNERS: [(f64, f64); 8] = [(112.0, 0.0), (113.0, 1.0), (113.0, 66.0), (112.0, 67.0), (1.0, 67.0), (0.0, 66.0), (0.0, 1.0), (1.0, 0.0)];

#[test]
fn every_corner_gets_a_dash() {
    let rect = Rect::new(0.0, 0.0, 113.0, 67.0).to_path(0.1);
    let plain = stroke_center(&rect, 2.0, &dashed(&[10.0, 10.0], 0.0, false));
    let centred = stroke_center(&rect, 2.0, &dashed(&[10.0, 10.0], 0.0, true));
    assert!(NEAR_CORNERS.iter().any(|(x, y)| !covers(&plain, *x, *y)), "the test needs a corner the plain pattern misses");
    for (x, y) in NEAR_CORNERS {
        assert!(covers(&centred, x, y), "({x}, {y}) is on the dash round its corner");
    }
}

#[test]
fn the_dashes_on_a_side_are_spread_evenly() {
    let rect = Rect::new(0.0, 0.0, 113.0, 67.0).to_path(0.1);
    let s = stroke_center(&rect, 2.0, &dashed(&[10.0, 10.0], 0.0, true));
    // Mirrored about the middle of the top and of the left side (sampled off the dash ends).
    for x in (3..56).map(|i| f64::from(i) + 0.4) {
        assert_eq!(covers(&s, x, 0.0), covers(&s, 113.0 - x, 0.0), "top at {x}");
    }
    for y in (3..33).map(|i| f64::from(i) + 0.4) {
        assert_eq!(covers(&s, 0.0, y), covers(&s, 0.0, 67.0 - y), "left at {y}");
    }
}

#[test]
fn an_open_path_centres_dashes_on_its_bends_and_keeps_half_dashes_at_its_ends() {
    let mut p = BezPath::new();
    p.move_to((0.0, 0.0));
    p.line_to((73.0, 0.0));
    p.line_to((73.0, 47.0));
    let s = stroke_center(&p, 2.0, &dashed(&[10.0, 10.0], 0.0, true));
    for (x, y) in [(72.0, 0.0), (73.0, 1.0), (1.0, 0.0), (73.0, 46.0)] {
        assert!(covers(&s, x, y), "({x}, {y}) is on a dash");
    }
}

#[test]
fn the_offset_moves_the_pattern_along_the_path() {
    let at = |offset: f64| -> Vec<bool> {
        let s = stroke_center(&line(100.0), 2.0, &dashed(&[10.0, 10.0], offset, false));
        [2.0, 7.0, 12.0, 17.0].iter().map(|x| covers(&s, *x, 0.0)).collect()
    };
    let none = at(0.0);
    assert_ne!(at(5.0), none, "half a pattern turns dashes into gaps");
    assert_eq!(at(20.0), none, "a whole pattern changes nothing");
    assert_eq!(at(-15.0), at(5.0), "a negative offset comes round the other way");
    assert_eq!(at(f64::NAN), none, "a bad offset is none");
    // With dashes on corners, too.
    let rect = Rect::new(0.0, 0.0, 113.0, 67.0).to_path(0.1);
    let moved = stroke_center(&rect, 2.0, &dashed(&[10.0, 10.0], 5.0, true));
    assert!(NEAR_CORNERS.iter().any(|(x, y)| !covers(&moved, *x, *y)), "the corner dashes moved off their corners");
}

#[test]
fn a_corner_layout_covers_the_line_exactly() {
    for (len, corners, closed) in [(100.0, vec![30.0, 64.0], false), (340.0, vec![0.0, 113.0, 180.0, 293.0], true)] {
        let (seq, start) = dash_layout(len, closed, Some(&corners), &[4.0, 2.0, 1.0, 2.0], 0.0);
        // An open line ends on a dash: the gap after it is only there for the pattern coming round.
        let drawn: f64 = if closed { seq.iter().sum() } else { seq[..seq.len() - 1].iter().sum() };
        assert!((drawn - len).abs() < 1e-6, "{len}: {drawn}");
        assert!((0.0..len).contains(&start), "{start}");
    }
    // A loop without corners comes round on a whole number of patterns.
    let (seq, _) = dash_layout(50.0, true, Some(&[]), &[4.0, 2.0, 1.0, 2.0], 0.0);
    let times = 50.0 / seq.iter().sum::<f64>();
    assert!((times - times.round()).abs() < 1e-6, "{times}");
    // Junk lengths and patterns fall back to the plain fit without panicking.
    for len in [0.0, -5.0, f64::NAN, f64::INFINITY] {
        let _ = dash_layout(len, true, Some(&[1.0, f64::NAN]), &[4.0, 2.0], f64::INFINITY);
    }
    let _ = dash_layout(10.0, false, Some(&[5.0]), &[0.0, 0.0], 3.0);
}

#[test]
fn many_tiny_sides_draw_solid_instead_of_too_many_dashes() {
    // 8000 unit squares: each side shorter than the pattern still takes a whole one.
    let mut p = BezPath::new();
    for i in 0..8000 {
        let (x, y) = (f64::from(i % 100) * 3.0, f64::from(i / 100) * 3.0);
        p.extend(Rect::new(x, y, x + 1.0, y + 1.0).path_elements(0.1));
    }
    let s = stroke_center(&p, 0.5, &dashed(&[10.0, 10.0], 0.0, true));
    let pieces = s.elements().iter().filter(|e| matches!(e, PathEl::MoveTo(_))).count();
    assert!(pieces < 20_000, "{pieces} pieces");
}

#[test]
fn many_segments_in_a_straight_line_still_draw_dashes() {
    // 10 000 collinear steps make no corners: the line takes its few dashes.
    let mut p = BezPath::new();
    p.move_to((0.0, 0.0));
    for i in 1..=10_000 {
        p.line_to((f64::from(i) * 0.01, 0.0));
    }
    let s = stroke_center(&p, 2.0, &dashed(&[10.0, 10.0], 0.0, true));
    assert!(covers(&s, 1.0, 0.0), "a dash at the start");
    assert!(!covers(&s, 10.0, 0.0), "a gap: the line is dashed, not solid");
}

/// A variable-width stroke round a rectangle joins the dash on the corner it starts and ends at,
/// as on the others: the outside of every corner is drawn.
#[test]
fn a_variable_width_loop_keeps_the_join_where_it_closes() {
    use crate::width::variable_outline;
    use figcraft_doc::WidthProfile;
    let rect = Rect::new(0.0, 0.0, 113.0, 67.0).to_path(0.1);
    let props = StrokeProps { weight: 4.0, ..dashed(&[10.0, 10.0], 0.0, true) };
    let s = variable_outline(&rect, 4.0, &props, &WidthProfile::new([(0.0, 1.0), (1.0, 1.0)])).unwrap();
    for (x, y) in [(-1.5, -1.5), (114.5, -1.5), (114.5, 68.5), (-1.5, 68.5)] {
        assert!(covers(&s, x, y), "the outside of the corner at ({x}, {y})");
    }
}

/// A dash that runs through the start of a closed loop keeps the width on each side of it: a
/// profile that ends narrow and starts wide there draws the start wide.
#[test]
fn a_dash_through_a_loops_start_keeps_both_widths() {
    use crate::width::variable_outline;
    use figcraft_doc::WidthProfile;
    let square = Rect::new(0.0, 0.0, 100.0, 100.0).to_path(0.1);
    // Half a dash in: a dash runs from 5 before the start to 5 after it.
    let props = StrokeProps { weight: 4.0, ..dashed(&[10.0, 10.0], 5.0, false) };
    let s = variable_outline(&square, 4.0, &props, &WidthProfile::new([(0.0, 1.0), (1.0, 0.0)])).unwrap();
    for (x, y) in [(1.0, 1.6), (1.0, -1.6)] {
        assert!(covers(&s, x, y), "({x}, {y}) is on the wide start of the dash");
    }
}

/// Where `(seq, start)` from [`dash_layout`] draws dashes along a line `len` long, as `(from, to)`.
fn dash_spans(seq: &[f64], start: f64, len: f64) -> Vec<(f64, f64)> {
    let mut out = Vec::new();
    let mut at = -start;
    'outer: loop {
        for (i, d) in seq.iter().enumerate() {
            if i % 2 == 0 {
                out.push((at, at + d));
            }
            at += d;
            if at > 2.0 * len || out.len() > 10_000 {
                break 'outer;
            }
        }
    }
    out
}

#[test]
fn corner_dashes_reach_as_far_either_side_of_their_corner() {
    // Sides of 10 and 39 (open), and a 10 × 39 loop: the sides fit the pattern at different scales.
    for (len, corners, closed) in [(49.0, vec![10.0], false), (98.0, vec![0.0, 10.0, 49.0, 59.0], true), (140.0, vec![7.0, 100.0], false)] {
        let (seq, start) = dash_layout(len, closed, Some(&corners), &[10.0, 10.0], 0.0);
        let spans = dash_spans(&seq, start, len);
        for c in corners.iter().copied().filter(|c| *c > 0.0) {
            let (a, b) = *spans.iter().find(|(a, b)| *a <= c && c <= *b).unwrap_or_else(|| panic!("{len}: a dash on {c}"));
            assert!(((c - a) - (b - c)).abs() < 1e-6, "{len}: the dash on {c} runs from {a} to {b}");
            assert!(b - a > 1e-6, "{len}: the dash on {c} has a length");
        }
    }
}

#[test]
fn a_variable_width_stroke_starts_where_its_offset_says() {
    use crate::width::variable_outline;
    use figcraft_doc::WidthProfile;
    // A uniform profile draws as the plain stroke does, for offsets that start in a dash, in a gap
    // and in a later pair of the pattern.
    let profile = WidthProfile::new([(0.0, 1.0), (1.0, 1.0)]);
    for offset in [0.0, 3.0, 10.0, 14.0, 21.0, 33.0, -7.0] {
        let props = dashed(&[6.0, 4.0, 2.0, 8.0], offset, false);
        let plain = stroke_center(&line(100.0), 2.0, &props);
        let varied = variable_outline(&line(100.0), 2.0, &props, &profile).unwrap();
        for x in (0..100).map(|i| f64::from(i) + 0.5) {
            assert_eq!(covers(&varied, x, 0.0), covers(&plain, x, 0.0), "offset {offset} at {x}");
        }
    }
}
