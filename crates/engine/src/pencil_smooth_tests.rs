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
    let mut s = if tool == "pencil" { Session::new() } else { crate::board_tests::board() };
    s.execute("tool.set", &json!({"tool": tool})).unwrap();
    let before: Vec<_> = s.doc().unwrap().nodes().map(|n| n.id).collect();
    let ev = |kind, p: Point| PointerEvent::at(kind, p.x, p.y, zoom);
    s.pointer(&ev(PointerKind::Down, samples[0])).unwrap();
    for p in samples.iter().skip(1) {
        s.pointer(&ev(PointerKind::Move, *p)).unwrap();
    }
    s.pointer(&ev(PointerKind::Up, samples[samples.len() - 1])).unwrap();
    let doc = s.doc().unwrap();
    let n = doc.nodes().find(|n| !before.contains(&n.id) && matches!(n.kind, NodeKind::Vector { .. })).expect("a stroke");
    let NodeKind::Vector { network } = &n.kind else { panic!("not a vector") };
    doc.world_transform(n.id) * network.stroke_path()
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
