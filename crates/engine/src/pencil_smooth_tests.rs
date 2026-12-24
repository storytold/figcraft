//! The Pencil draws smooth strokes by default (#3224): a stroke drawn by hand, its samples
//! rounded to whole screen pixels and shaken by the hand's tremor, becomes a few curves that turn
//! gently from one to the next, not a jagged run of short straight segments and kinks.

use serde_json::json;

use crate::Session;
use crate::tools::{PointerEvent, PointerKind};
use figcraft_doc::NodeKind;
use figcraft_geom::kurbo::{BezPath, ParamCurve as _, PathEl, PathSeg, Point, Vec2};

/// Draws `samples` (page points) with `tool` at `zoom` and returns the stroke's path in page
/// coordinates.
fn draw(tool: &str, samples: &[Point], zoom: f64) -> BezPath {
    draw_with_preview(tool, samples, zoom).0
}

/// As [`draw`], with the points the stroke's preview showed just before it was let go.
fn draw_with_preview(tool: &str, samples: &[Point], zoom: f64) -> (BezPath, Vec<[f64; 2]>) {
    let mut s = if tool == "pencil" { Session::new() } else { crate::board_tests::board() };
    s.execute("tool.set", &json!({"tool": tool})).unwrap();
    let before: Vec<_> = s.doc().unwrap().nodes().map(|n| n.id).collect();
    let ev = |kind, p: Point| PointerEvent::at(kind, p.x, p.y, zoom);
    s.pointer(&ev(PointerKind::Down, samples[0])).unwrap();
    for p in samples.iter().skip(1) {
        s.pointer(&ev(PointerKind::Move, *p)).unwrap();
    }
    let preview = s.tool.overlay.pen.clone();
    s.pointer(&ev(PointerKind::Up, samples[samples.len() - 1])).unwrap();
    let doc = s.doc().unwrap();
    let n = doc.nodes().find(|n| !before.contains(&n.id) && matches!(n.kind, NodeKind::Vector { .. })).expect("a stroke");
    let NodeKind::Vector { network } = &n.kind else { panic!("not a vector") };
    (doc.world_transform(n.id) * network.stroke_path(), preview)
}

/// Three quarters of a circle of radius `r` about (300, 300), drawn by hand at `zoom`: a sample
/// every screen pixel or two, the radius wobbling by a pixel either way, each sample rounded to
/// the screen's pixel grid.
fn hand_arc(r: f64, zoom: f64) -> Vec<Point> {
    let steps = (r * zoom * 3.0).round() as usize;
    (0..=steps)
        .map(|i| {
            let t = i as f64 / steps as f64 * 1.5 * std::f64::consts::PI;
            let wobble = (t * 23.0).sin() * 0.6 + (t * 61.0).sin() * 0.4;
            let rr = (r * zoom + wobble) / zoom;
            let (x, y) = (300.0 + rr * t.cos(), 300.0 + rr * t.sin());
            Point::new((x * zoom).round() / zoom, (y * zoom).round() / zoom)
        })
        .collect()
}

/// The direction `seg` leaves its start and reaches its end.
fn tangents(seg: PathSeg) -> (Vec2, Vec2) {
    let c = seg.to_cubic();
    let first = [c.p1, c.p2, c.p3].into_iter().map(|p| p - c.p0).find(|d| d.hypot() > 1e-9).unwrap_or_default();
    let last = [c.p2, c.p1, c.p0].into_iter().map(|p| c.p3 - p).find(|d| d.hypot() > 1e-9).unwrap_or_default();
    (first, last)
}

/// The sharpest turn, in degrees, from one segment of `path` to the next.
fn sharpest_turn(path: &BezPath) -> f64 {
    let segs: Vec<PathSeg> = path.segments().collect();
    segs.windows(2)
        .map(|w| {
            let ((_, a), (b, _)) = (tangents(w[0]), tangents(w[1]));
            a.cross(b).atan2(a.dot(b)).abs().to_degrees()
        })
        .fold(0.0, f64::max)
}

#[test]
fn a_hand_drawn_pencil_stroke_comes_out_smooth() {
    for tool in ["pencil", "marker", "highlighter"] {
        for zoom in [0.5, 1.0, 2.0, 4.0] {
            let what = format!("{tool} at {}%", zoom * 100.0);
            let samples = hand_arc(100.0, zoom);
            let path = draw(tool, &samples, zoom);
            let els = path.elements();
            assert!(!els.iter().any(|e| matches!(e, PathEl::LineTo(_))), "{what}: straight segments in {}", path.to_svg());
            let curves = els.iter().filter(|e| matches!(e, PathEl::CurveTo(..))).count();
            assert!(curves * 4 <= samples.len(), "{what}: {curves} curves for {} samples", samples.len());
            let turn = sharpest_turn(&path);
            assert!(turn < 15.0, "{what}: a kink of {turn:.1}° in {}", path.to_svg());
            // It keeps to the arc drawn, within the wobble and a pixel's rounding.
            let off = path
                .segments()
                .flat_map(|s| (0..=16).map(move |i| s.eval(f64::from(i) / 16.0)))
                .map(|p| ((p - Point::new(300.0, 300.0)).hypot() - 100.0).abs() * zoom)
                .fold(0.0, f64::max);
            assert!(off < 2.0, "{what}: {off:.2} px off the arc");
            // And starts and ends where it was drawn.
            let (start, end) = (path.segments().next().unwrap().start(), path.segments().last().unwrap().end());
            assert!(start == samples[0] && end == samples[samples.len() - 1], "{what}: from {start:?} to {end:?}");
        }
    }
}

/// A scribble that goes back and forth keeps its sharp turns: smoothing doesn't round a stroke
/// that turns back into a loop.
#[test]
fn a_pencil_scribble_keeps_its_turns() {
    let mut samples = Vec::new();
    for leg in 0..4 {
        for i in 0..=60 {
            let x = if leg % 2 == 0 { f64::from(i) } else { 60.0 - f64::from(i) };
            samples.push(Point::new(x, f64::from(leg) * 3.0 + f64::from(i) * 0.05));
        }
    }
    let path = draw("pencil", &samples, 1.0);
    for turn in [Point::new(60.0, 3.0), Point::new(0.0, 6.0), Point::new(60.0, 9.0)] {
        let near = path.segments().map(|s| (s.end() - turn).hypot()).fold(f64::INFINITY, f64::min);
        assert!(near < 1e-6, "no point at the turn {turn:?}: {}", path.to_svg());
    }
    let strays = crate::vector_behaviour_tests::strays(
        &path,
        &BezPath::from_vec(samples.iter().enumerate().map(|(k, p)| if k == 0 { PathEl::MoveTo(*p) } else { PathEl::LineTo(*p) }).collect()),
    );
    assert!(strays <= 1.5, "the scribble strays {strays} from where it was drawn");
}

/// While a Pencil or Marker stroke is drawn, its preview is already the smooth stroke that letting
/// go makes, not the jagged line through the samples: every preview point lies on the stroke made,
/// and the preview runs from its start to its end.
#[test]
fn the_pencil_previews_the_smooth_stroke_it_makes() {
    for tool in ["pencil", "marker"] {
        for zoom in [1.0, 4.0] {
            let what = format!("{tool} at {}%", zoom * 100.0);
            let samples = hand_arc(100.0, zoom);
            let (path, preview) = draw_with_preview(tool, &samples, zoom);
            assert!(preview.len() >= 2 && preview.len() < samples.len(), "{what}: {} preview points", preview.len());
            let made = BezPath::from_vec(
                preview
                    .iter()
                    .enumerate()
                    .map(|(k, [x, y])| {
                        let p = Point::new(*x, *y);
                        if k == 0 { PathEl::MoveTo(p) } else { PathEl::LineTo(p) }
                    })
                    .collect(),
            );
            let off = crate::vector_behaviour_tests::strays(&made, &path) * zoom;
            assert!(off <= 0.3, "{what}: the preview is {off:.2} px off the stroke made");
            let back = crate::vector_behaviour_tests::strays(&path, &made) * zoom;
            assert!(back <= 0.3, "{what}: the stroke made is {back:.2} px off the preview");
        }
    }
}

/// A short stroke out and back, a pixel each way, makes a stroke: thinning the samples to two
/// pixels apart left one point, and no layer was made of it.
#[test]
fn a_short_pencil_stroke_out_and_back_is_made() {
    let samples = [Point::new(10.0, 10.0), Point::new(11.0, 10.0), Point::new(10.0, 10.0)];
    let path = draw("pencil", &samples, 1.0);
    let far = path.segments().map(|s| (s.end() - samples[0]).hypot()).fold(0.0, f64::max);
    assert!((far - 1.0).abs() < 1e-9, "the stroke reaches {far} out: {}", path.to_svg());
    // Two pixels out, far enough to keep the turn, and back to a tenth of a pixel from the start:
    // the end took the turn's place, and the stroke was a 0.1 px line.
    let samples = [Point::new(10.0, 10.0), Point::new(12.0, 10.0), Point::new(10.1, 10.0)];
    let path = draw("pencil", &samples, 1.0);
    let far = path.segments().map(|s| (s.end() - samples[0]).hypot()).fold(0.0, f64::max);
    assert!((far - 2.0).abs() < 1e-9, "the stroke reaches {far} out: {}", path.to_svg());
    assert_eq!(path.segments().last().map(|s| s.end()), Some(samples[2]), "{}", path.to_svg());
}

/// A sharp bend drawn fast, three samples far apart, stays a bend: the stroke keeps within the
/// fit's accuracy of the two legs instead of bowing out of the corner.
#[test]
fn a_sparse_pencil_bend_keeps_to_its_legs() {
    let samples = [Point::new(0.0, 0.0), Point::new(100.0, 0.0), Point::new(100.0, 100.0)];
    let path = draw("pencil", &samples, 1.0);
    let legs = BezPath::from_vec(vec![PathEl::MoveTo(samples[0]), PathEl::LineTo(samples[1]), PathEl::LineTo(samples[2])]);
    let off = crate::vector_behaviour_tests::strays(&path, &legs);
    assert!(off <= 0.75 + 1e-6, "{off} off the legs: {}", path.to_svg());
}
