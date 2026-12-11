//! Dynamic strokes: the wobble strays from the path by up to its wiggle and no further, repeats
//! exactly, turns more often at a higher frequency, closes round closed paths, and keeps an inside
//! stroke inside its shape.

use figcraft_doc::{DynamicStroke, StrokeAlign, StrokeProps};
use figcraft_geom::kurbo::{BezPath, Circle, PathEl, Point, Rect, Shape};

use crate::stroke_outline;

/// `p` wobbled by `d` alone.
fn wobble(p: &BezPath, d: &DynamicStroke) -> Option<BezPath> {
    crate::dynamic::wobble(p, &StrokeProps { dynamic: Some(Box::new(*d)), ..Default::default() })
}

fn line(len: f64) -> BezPath {
    let mut p = BezPath::new();
    p.move_to((0.0, 0.0));
    p.line_to((len, 0.0));
    p
}

fn wobbly(frequency: f64, wiggle: f64, smoothing: f64) -> DynamicStroke {
    DynamicStroke { frequency, wiggle, smoothing }
}

fn points(p: &BezPath) -> Vec<Point> {
    p.elements().iter().filter_map(|e| if let PathEl::MoveTo(q) | PathEl::LineTo(q) = e { Some(*q) } else { None }).collect()
}

/// How many times a wobbled horizontal line turns back across (its y stops rising or falling).
fn turns(p: &BezPath) -> usize {
    let ys: Vec<f64> = points(p).iter().map(|q| q.y).collect();
    let slopes: Vec<f64> = ys.windows(2).map(|w| w[1] - w[0]).filter(|d| d.abs() > 1e-9).collect();
    slopes.windows(2).filter(|w| w[0].signum() != w[1].signum()).count()
}

#[test]
fn the_stroke_strays_within_its_reach_and_draws_the_same_every_time() {
    let props = StrokeProps { weight: 4.0, align: StrokeAlign::Center, dynamic: Some(Box::new(wobbly(10.0, 6.0, 0.5))), ..Default::default() };
    let plain = stroke_outline(&line(300.0), &StrokeProps { dynamic: None, ..props.clone() }, false).bounding_box();
    let out = stroke_outline(&line(300.0), &props, false);
    let bb = out.bounding_box();
    let reach = props.max_weight() / 2.0;
    assert!(bb.height() > plain.height() + 1.0, "it wobbles: {bb:?} against {plain:?}");
    assert!(bb.y0 >= -reach && bb.y1 <= reach, "{bb:?} within {reach}");
    assert_eq!(out, stroke_outline(&line(300.0), &props, false), "a redraw wobbles the same");
}

#[test]
fn no_wiggle_is_the_plain_stroke() {
    let plain = StrokeProps { weight: 4.0, align: StrokeAlign::Center, ..Default::default() };
    let still = StrokeProps { dynamic: Some(Box::new(wobbly(10.0, 0.0, 0.5))), ..plain.clone() };
    assert_eq!(stroke_outline(&line(100.0), &still, false), stroke_outline(&line(100.0), &plain, false));
}

#[test]
fn a_higher_frequency_turns_more_often() {
    for smoothing in [0.0, 1.0] {
        let slow = wobble(&line(400.0), &wobbly(2.0, 5.0, smoothing)).unwrap();
        let fast = wobble(&line(400.0), &wobbly(20.0, 5.0, smoothing)).unwrap();
        assert!(turns(&fast) > turns(&slow), "smoothing {smoothing}: {} against {}", turns(&fast), turns(&slow));
    }
}

#[test]
fn smoothing_rounds_the_turns() {
    // The sharpest bend between steps: zigzags bend hard at their knots, smoothed curves gently.
    let sharpest = |p: &BezPath| {
        let pts = points(p);
        pts.windows(3).map(|w| (w[1] - w[0]).normalize().dot((w[2] - w[1]).normalize())).fold(1.0, f64::min)
    };
    let sharp = wobble(&line(400.0), &wobbly(5.0, 8.0, 0.0)).unwrap();
    let round = wobble(&line(400.0), &wobbly(5.0, 8.0, 1.0)).unwrap();
    assert!(sharpest(&round) > sharpest(&sharp), "{} against {}", sharpest(&round), sharpest(&sharp));
}

#[test]
fn a_closed_path_stays_closed_and_meets_itself() {
    let circle = Circle::new((60.0, 40.0), 50.0).to_path(0.01);
    let out = wobble(&circle, &wobbly(10.0, 4.0, 0.5)).unwrap();
    assert!(matches!(out.elements().last(), Some(PathEl::ClosePath)));
    let pts = points(&out);
    let (first, last) = (pts[0], pts[pts.len() - 1]);
    // The offsets wrap round: the last step back to the start is as short as any other.
    let longest = pts.windows(2).map(|w| (w[1] - w[0]).hypot()).fold(0.0, f64::max);
    assert!((first - last).hypot() <= longest + 1e-9, "{first:?} {last:?} {longest}");
}

#[test]
fn an_inside_stroke_stays_inside_its_shape() {
    let rect = Rect::new(0.0, 0.0, 120.0, 80.0).to_path(0.1);
    let props = StrokeProps { weight: 4.0, align: StrokeAlign::Inside, dynamic: Some(Box::new(wobbly(10.0, 6.0, 0.5))), ..Default::default() };
    let bb = stroke_outline(&rect, &props, true).bounding_box();
    assert!(bb.x0 >= -1e-6 && bb.y0 >= -1e-6 && bb.x1 <= 120.0 + 1e-6 && bb.y1 <= 80.0 + 1e-6, "{bb:?}");
}

#[test]
fn a_path_wobbles_the_same_whole_or_in_parts() {
    // As text is stroked a style at a time: each subpath wobbles the same either way.
    let a = Circle::new((40.0, 40.0), 30.0).to_path(0.01);
    let b = Rect::new(100.0, 10.0, 180.0, 70.0).to_path(0.1);
    let mut both = a.clone();
    both.extend(b.elements().iter().copied());
    let d = wobbly(15.0, 3.0, 0.5);
    let mut parts = wobble(&a, &d).unwrap();
    parts.extend(wobble(&b, &d).unwrap().elements().iter().copied());
    assert_eq!(wobble(&both, &d).unwrap(), parts);
}

#[test]
fn brushes_and_width_profiles_still_draw_on_a_long_dense_wobble() {
    // The most knots a subpath takes, beside short subpaths that a width profile still samples
    // densely: the wobble must stay short enough for both passes to measure.
    let mut path = line(60_000.0);
    for i in 0..100 {
        let y = 20.0 * f64::from(i + 1);
        path.move_to((0.0, y));
        path.line_to((10.0, y));
    }
    let dynamic = Some(Box::new(wobbly(100.0, 2.0, 0.5)));
    let wobbled = StrokeProps { weight: 4.0, dynamic, ..Default::default() };
    // Each pass measures the wobble instead of falling back to a uniform stroke.
    let wedge = StrokeProps { width_profile: figcraft_doc::WidthPreset::Wedge.profile(), ..wobbled.clone() };
    let profile = wedge.profile().unwrap().clone();
    let line = crate::dynamic::wobble(&path, &wedge).unwrap();
    assert!(crate::width::variable_outline(&line, 4.0, &wedge, &profile).is_some(), "the width profile draws");
    for preset in ["ink", "dots"] {
        let brush = figcraft_doc::Brush::new(preset);
        let props = StrokeProps { brush: Some(brush.clone()), ..wobbled.clone() };
        let line = crate::dynamic::wobble(&path, &props).unwrap();
        assert!(crate::brush::outline(&line, 4.0, &props, &brush).is_some(), "the {preset} brush draws");
    }
}

#[test]
fn many_short_subpaths_with_a_width_profile_still_wobble() {
    // Hundreds of straight lines, each sampled again by the width profile: the wobble draws
    // coarser to fit instead of being dropped.
    let mut path = BezPath::new();
    for i in 0..303 {
        let y = 10.0 * f64::from(i);
        path.move_to((0.0, y));
        path.line_to((50.0, y));
    }
    let props = StrokeProps {
        weight: 2.0,
        width_profile: figcraft_doc::WidthPreset::Wedge.profile(),
        dynamic: Some(Box::new(wobbly(20.0, 2.0, 0.5))),
        ..Default::default()
    };
    let wobbled = crate::dynamic::wobble(&path, &props).expect("it wobbles");
    assert_ne!(wobbled, path);
    let profile = props.profile().unwrap().clone();
    assert!(crate::width::variable_outline(&wobbled, 2.0, &props, &profile).is_some(), "the width profile draws");
}

#[test]
fn hostile_settings_and_paths_draw_without_crashing() {
    for d in [wobbly(f64::NAN, f64::INFINITY, -1.0), wobbly(1e9, 1e9, 1e9), wobbly(-5.0, 3.0, 0.5)] {
        for p in [line(0.0), line(1e6), BezPath::new()] {
            let _ = wobble(&p, &d);
        }
    }
}
