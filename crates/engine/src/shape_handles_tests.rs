//! On-canvas corner radius and star ratio handles (see `shape_handles.rs`).

use figcraft_doc::{NodeId, NodeKind};
use figcraft_geom::Point;
use serde_json::{Value, json};
use std::f64::consts::TAU;

use crate::Session;
use crate::params::id_of;
use crate::shape_handles::{ShapeHandle, handles, hit};
use crate::tools::{PointerEvent, PointerKind};

fn create(s: &mut Session, cmd: &str, p: Value) -> NodeId {
    let id = id_of(&s.execute(cmd, &p).unwrap()["id"]).unwrap();
    s.set_selection(vec![id]);
    id
}

fn drag(s: &mut Session, a: (f64, f64), b: (f64, f64), alt: bool) {
    for (kind, p) in [(PointerKind::Down, a), (PointerKind::Move, b), (PointerKind::Up, b)] {
        let mut e = PointerEvent::at(kind, p.0, p.1, 1.0);
        e.alt = alt;
        s.pointer(&e).unwrap();
    }
}

fn radii(s: &Session, id: NodeId) -> [f64; 4] {
    s.doc().unwrap().node(id).unwrap().corners.radii
}

#[test]
fn rectangle_corner_handles_round_the_corners() {
    let mut s = Session::new();
    let id = create(&mut s, "shape.rectangle", json!({"x": 100, "y": 100, "width": 200, "height": 120}));
    let doc = s.doc().unwrap().clone();
    let hs = handles(&doc, &[id], 1.0);
    assert_eq!(hs.len(), 4, "one handle inside each corner");
    let at = |h: [f64; 2]| Point::new(h[0], h[1]);
    assert_eq!(hs[0].0, ShapeHandle::Radius { corner: 0 });
    assert!(((at(hs[0].1) - Point::new(100.0, 100.0)).hypot() - 10.0).abs() < 1e-9, "at radius 0 a handle sits a little inside its corner");
    assert!(((at(hs[2].1) - Point::new(300.0, 220.0)).hypot() - 10.0).abs() < 1e-9, "the bottom right one too");
    // Dragging the top-left handle along the diagonal rounds every corner, in one undo step.
    drag(&mut s, (hs[0].1[0], hs[0].1[1]), (130.0, 128.0), false);
    let r = radii(&s, id);
    assert!(r.iter().all(|x| (x - 29.0).abs() < 1e-6), "the radius follows the drag along the corner's diagonal: {r:?}");
    assert_eq!(handles(s.doc().unwrap(), &[id], 1.0)[0].1, [129.0, 129.0], "the handle sits at the centre of the corner's arc");
    s.undo().unwrap();
    assert_eq!(radii(&s, id), [0.0; 4], "one undo step");
    // Past the middle it stops at half the short side.
    drag(&mut s, (hs[0].1[0], hs[0].1[1]), (400.0, 400.0), false);
    assert_eq!(radii(&s, id), [60.0; 4], "a radius stops at half the short side");
    // Alt rounds only the corner dragged.
    s.undo().unwrap();
    let br = handles(s.doc().unwrap(), &[id], 1.0)[2].1;
    drag(&mut s, (br[0], br[1]), (290.0, 210.0), true);
    let r = radii(&s, id);
    assert!(r.iter().zip([0.0, 0.0, 10.0, 0.0]).all(|(a, b)| (a - b).abs() < 1e-6), "silent: Alt changes one corner (pinned): {r:?}");
}

#[test]
fn a_corner_radius_handle_does_not_edit_within_click_slop() {
    for (zoom, movement) in [(1.0, 0.0), (2.0, 1.0)] {
        let mut s = Session::new();
        let id = create(&mut s, "shape.rectangle", json!({"x": 100, "y": 100, "width": 200, "height": 120}));
        let [x, y] = handles(s.doc().unwrap(), &[id], zoom)[0].1;
        let before = radii(&s, id);
        let history = s.undo_depth().0;
        for (kind, px) in [(PointerKind::Down, x), (PointerKind::Move, x + movement), (PointerKind::Up, x + movement)] {
            s.pointer(&PointerEvent::at(kind, px, y, zoom)).unwrap();
            assert_eq!(radii(&s, id), before, "a click must not round the corners even in the live preview");
        }
        assert_eq!(s.undo_depth().0, history, "a click is not an edit");
    }
}

#[test]
fn returning_a_corner_radius_handle_to_the_press_restores_the_starting_radius() {
    let mut s = Session::new();
    let id = create(&mut s, "shape.rectangle", json!({"x": 100, "y": 100, "width": 200, "height": 120}));
    let [x, y] = handles(s.doc().unwrap(), &[id], 1.0)[0].1;
    let before = radii(&s, id);
    let history = s.undo_depth().0;
    s.pointer(&PointerEvent::at(PointerKind::Down, x, y, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, x + 30.0, y + 30.0, 1.0)).unwrap();
    assert!(radii(&s, id).iter().all(|r| *r > before[0]), "a real drag still rounds the corners");
    s.pointer(&PointerEvent::at(PointerKind::Move, x, y, 1.0)).unwrap();
    assert_eq!(radii(&s, id), before, "returning to the press restores the original preview");
    s.pointer(&PointerEvent::at(PointerKind::Up, x, y, 1.0)).unwrap();
    assert_eq!(s.undo_depth().0, history, "returning to the start adds no undo step");

    // A release may return to the press without an intervening move at that point.
    s.pointer(&PointerEvent::at(PointerKind::Down, x, y, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, x + 30.0, y + 30.0, 1.0)).unwrap();
    assert!(radii(&s, id).iter().all(|r| *r > before[0]));
    s.pointer(&PointerEvent::at(PointerKind::Up, x, y, 1.0)).unwrap();
    assert_eq!(radii(&s, id), before, "a release at the press cancels the preview");
    assert_eq!(s.undo_depth().0, history);
}

#[test]
fn polygon_and_star_handles() {
    let mut s = Session::new();
    let star = create(&mut s, "shape.star", json!({"x": 0, "y": 0, "width": 200, "height": 200}));
    let doc = s.doc().unwrap().clone();
    let hs = handles(&doc, &[star], 1.0);
    let kinds: Vec<ShapeHandle> = hs.iter().map(|h| h.0).collect();
    assert_eq!(
        kinds,
        vec![ShapeHandle::Radius { corner: 0 }, ShapeHandle::Ratio, ShapeHandle::Count],
        "a star has a radius, a ratio and a count handle"
    );
    // The ratio handle sits on the first inner point; dragging it to the centre's side shrinks it.
    let ratio_at = hs[1].1;
    let inner = figcraft_geom::star_points(200.0, 200.0, 5, 0.38)[1];
    assert!((Point::new(ratio_at[0], ratio_at[1]) - inner).hypot() < 1e-6);
    let towards = Point::new(100.0, 100.0) + (inner - Point::new(100.0, 100.0)) * (0.5 / 0.38);
    drag(&mut s, (ratio_at[0], ratio_at[1]), (towards.x, towards.y), false);
    let NodeKind::Star { inner_ratio, .. } = s.doc().unwrap().node(star).unwrap().kind else { panic!("star") };
    assert!((inner_ratio - 0.5).abs() < 1e-6, "the ratio follows the drag: {inner_ratio}");
    // The radius handle rounds the points.
    let top = handles(s.doc().unwrap(), &[star], 1.0)[0].1;
    drag(&mut s, (top[0], top[1]), (top[0], top[1] + 30.0), false);
    assert!(radii(&s, star)[0] > 1.0, "the star's points round");
    let mut s = Session::new();
    let poly = create(&mut s, "shape.polygon", json!({"x": 0, "y": 0, "width": 200, "height": 200}));
    assert_eq!(handles(s.doc().unwrap(), &[poly], 1.0).len(), 2, "a polygon has a radius and a count handle");
}

#[test]
fn handles_show_only_where_they_can_be_used() {
    let mut s = Session::new();
    let small = create(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 40, "height": 40}));
    assert!(handles(s.doc().unwrap(), &[small], 1.0).is_empty(), "too small on screen");
    assert_eq!(handles(s.doc().unwrap(), &[small], 4.0).len(), 4, "zoomed in, they show");
    let big = create(&mut s, "shape.rectangle", json!({"x": 100, "y": 0, "width": 100, "height": 100}));
    assert!(handles(s.doc().unwrap(), &[small, big], 1.0).is_empty(), "only for a single selected layer");
    let e = create(&mut s, "shape.ellipse", json!({"x": 300, "y": 0, "width": 100, "height": 100}));
    assert!(handles(s.doc().unwrap(), &[e], 1.0).is_empty(), "ellipses have arc handles instead");
    s.execute("object.toggleLock", &json!({"ids": [big], "locked": true})).unwrap();
    assert!(handles(s.doc().unwrap(), &[big], 1.0).is_empty(), "locked layers have none");
    assert!(hit(s.doc().unwrap(), &[small], Point::new(f64::NAN, 0.0), 4.0).is_none());
    // In vector edit mode the Move tool shows none.
    let r = create(&mut s, "shape.rectangle", json!({"x": 0, "y": 200, "width": 100, "height": 100}));
    assert_eq!(s.shape_handles().len(), 4);
    s.execute("vector.edit.begin", &json!({"id": r})).unwrap();
    assert!(s.shape_handles().is_empty(), "none while editing points");
}

fn count_of(s: &Session, id: NodeId) -> u32 {
    match s.doc().unwrap().node(id).unwrap().kind {
        NodeKind::Polygon { count } | NodeKind::Star { count, .. } => count,
        _ => panic!("a polygon or star"),
    }
}

fn count_handle(s: &Session, id: NodeId) -> [f64; 2] {
    handles(s.doc().unwrap(), &[id], 1.0).into_iter().find(|h| h.0 == ShapeHandle::Count).expect("a count handle").1
}

/// The page point at `deg` degrees clockwise from the shape's own top, `r` from its centre (200 x 200 box).
fn at_angle(s: &Session, id: NodeId, deg: f64, r: f64) -> (f64, f64) {
    let a = deg.to_radians();
    let p = s.doc().unwrap().world_transform(id) * Point::new(100.0 + r * a.sin(), 100.0 - r * a.cos());
    (p.x, p.y)
}

fn count_drag(s: &mut Session, id: NodeId, deg: f64) {
    let h = count_handle(s, id);
    let to = at_angle(s, id, deg, 80.0);
    drag(s, (h[0], h[1]), to, false);
}

#[test]
fn a_polygon_has_a_count_handle_on_its_first_vertex_clockwise_from_the_top() {
    let mut s = Session::new();
    let poly = create(&mut s, "shape.polygon", json!({"x": 0, "y": 0, "width": 200, "height": 200}));
    s.execute("node.set", &json!({"ids": [poly], "props": {"pointCount": 5}})).unwrap();
    let h = count_handle(&s, poly);
    let v1 = figcraft_geom::polygon_points(200.0, 200.0, 5)[1];
    assert!((Point::new(h[0], h[1]) - v1).hypot() < 1e-6, "on vertex 1, not inset: {h:?} vs {v1:?}");
    assert!((h[0] - (100.0 + 100.0 * (TAU / 5.0).sin())).abs() < 1e-6, "72 degrees from the top");
    // Hovering it finds it, not the radius handle.
    assert_eq!(hit(s.doc().unwrap(), &[poly], Point::new(h[0], h[1]), 1.0).map(|x| x.1), Some(ShapeHandle::Count));
}

#[test]
fn dragging_the_count_handle_sets_the_count_by_the_angle_about_the_centre() {
    let mut s = Session::new();
    let poly = create(&mut s, "shape.polygon", json!({"x": 0, "y": 0, "width": 200, "height": 200}));
    s.execute("node.set", &json!({"ids": [poly], "props": {"pointCount": 5}})).unwrap();
    for (deg, want) in [(90.0, 4), (45.0, 8), (120.0, 3), (0.5, 60), (0.0, 60), (200.0, 3)] {
        count_drag(&mut s, poly, deg);
        assert_eq!(count_of(&s, poly), want, "{deg} degrees");
    }
    // The radius from the centre doesn't matter.
    let h = count_handle(&s, poly);
    let to = at_angle(&s, poly, 90.0, 30.0);
    drag(&mut s, (h[0], h[1]), to, false);
    assert_eq!(count_of(&s, poly), 4, "90 degrees near the centre");
    // The readout is the count.
    let doc = s.doc().unwrap();
    assert_eq!(crate::shape_handles::value(doc, poly, ShapeHandle::Count), Some(4.0));
    // A pointer on the centre has no direction: it gives the most points.
    let h = count_handle(&s, poly);
    drag(&mut s, (h[0], h[1]), (100.0, 100.0), false);
    assert_eq!(count_of(&s, poly), 60, "a pointer on the centre");
}

#[test]
fn dragging_a_stars_count_handle_sets_its_points() {
    let mut s = Session::new();
    let star = create(&mut s, "shape.star", json!({"x": 0, "y": 0, "width": 200, "height": 200}));
    let h = count_handle(&s, star);
    let outer = figcraft_geom::star_points(200.0, 200.0, 5, 0.38)[2];
    assert!((Point::new(h[0], h[1]) - outer).hypot() < 1e-6, "on its first outer point clockwise from the top");
    for (deg, want) in [(90.0, 4), (45.0, 8), (130.0, 3), (1.0, 60)] {
        count_drag(&mut s, star, deg);
        assert_eq!(count_of(&s, star), want, "{deg} degrees");
    }
    let NodeKind::Star { inner_ratio, .. } = s.doc().unwrap().node(star).unwrap().kind else { panic!("star") };
    assert!((inner_ratio - 0.38).abs() < 0.02, "the ratio stays through count drags: {inner_ratio}");
}

#[test]
fn a_count_drag_is_one_undo_step() {
    let mut s = Session::new();
    let poly = create(&mut s, "shape.polygon", json!({"x": 0, "y": 0, "width": 200, "height": 200}));
    s.execute("node.set", &json!({"ids": [poly], "props": {"pointCount": 5}})).unwrap();
    count_drag(&mut s, poly, 45.0);
    assert_eq!(count_of(&s, poly), 8);
    s.undo().unwrap();
    assert_eq!(count_of(&s, poly), 5, "one Ctrl+Z takes the drag back");
}

#[test]
fn a_rotated_polygons_count_angle_is_measured_in_its_own_frame() {
    let mut s = Session::new();
    let poly = create(&mut s, "shape.polygon", json!({"x": 0, "y": 0, "width": 200, "height": 200}));
    s.execute("node.set", &json!({"ids": [poly], "props": {"pointCount": 5, "rotation": 30}})).unwrap();
    for (deg, want) in [(90.0, 4), (45.0, 8)] {
        count_drag(&mut s, poly, deg);
        assert_eq!(count_of(&s, poly), want, "{deg} degrees in the shape's frame");
    }
}

fn text_style(s: &Session, id: NodeId) -> (f64, figcraft_doc::LineHeight, Point) {
    let n = s.doc().unwrap().node(id).unwrap();
    let NodeKind::Text(t) = &n.kind else { panic!("text") };
    (t.style.font_size, t.style.line_height, s.doc().unwrap().world_transform(id) * Point::ZERO)
}

fn size_handle(s: &Session, id: NodeId) -> [f64; 2] {
    let hs = handles(s.doc().unwrap(), &[id], 1.0);
    assert_eq!(hs.len(), 1, "a text has just its size handle: {hs:?}");
    assert_eq!(hs[0].0, ShapeHandle::FontSize);
    hs[0].1
}

#[test]
fn the_text_size_handle_scales_the_font_and_line_height_together() {
    let mut s = Session::new();
    let id = create(&mut s, "text.create", json!({"text": "Hello", "x": 100, "y": 100, "props": {"fontSize": 20, "lineHeight": 24}}));
    let (_, _, top_left) = text_style(&s, id);
    let h = size_handle(&s, id);
    let b = s.doc().unwrap().world_bounds(id).unwrap();
    assert!((h[0] - b.center().x).abs() < 1e-6 && (h[1] - b.y1).abs() < 1e-6, "on the middle of the bottom edge: {h:?} {b:?}");
    // Down: the bottom edge follows the pointer, twice as far from the top doubles everything.
    drag(&mut s, (h[0], h[1]), (h[0] + 30.0, 100.0 + (h[1] - 100.0) * 2.0), false);
    let (size, line, at) = text_style(&s, id);
    assert_eq!(size, 40.0);
    assert_eq!(line, figcraft_doc::LineHeight::Pixels(48.0), "the line height keeps its share of the size");
    assert!((at - top_left).hypot() < 1e-6, "the top-left corner stays");
    s.undo().unwrap();
    assert_eq!(text_style(&s, id).0, 20.0, "one undo step");
    // Up: smaller, on whole pixels, never under 1 px even past the top.
    drag(&mut s, (h[0], h[1]), (h[0], 100.0 + (h[1] - 100.0) * 0.52), false);
    assert_eq!(text_style(&s, id).0, 10.0);
    s.undo().unwrap();
    drag(&mut s, (h[0], h[1]), (h[0], 0.0), false);
    assert_eq!(text_style(&s, id).0, 1.0);
}

#[test]
fn a_press_on_the_text_size_handle_without_a_drag_changes_nothing() {
    let mut s = Session::new();
    let id = create(&mut s, "text.create", json!({"text": "Hello", "x": 0, "y": 0, "props": {"fontSize": 13.5, "lineHeight": 20}}));
    let h = size_handle(&s, id);
    drag(&mut s, (h[0], h[1]), (h[0] + 1.0, h[1] + 1.0), false);
    assert_eq!(text_style(&s, id).0, 13.5, "a wobble leaves an odd size alone");
    assert!(!s.undo_labels(10).iter().any(|l| l == "Font size"), "and records no step");
    drag(&mut s, (h[0], h[1]), (h[0] + 40.0, h[1]), false);
    assert_eq!(text_style(&s, id).0, 13.5, "a sideways drag leaves it alone too");
}

#[test]
fn the_text_size_handle_shows_only_for_one_text_big_enough_to_grab() {
    let mut s = Session::new();
    let a = create(&mut s, "text.create", json!({"text": "One", "x": 0, "y": 0, "props": {"fontSize": 20}}));
    let b = create(&mut s, "text.create", json!({"text": "Two", "x": 0, "y": 100, "props": {"fontSize": 20}}));
    assert!(handles(s.doc().unwrap(), &[a, b], 1.0).is_empty(), "not on a multi-selection");
    assert!(handles(s.doc().unwrap(), &[a], 0.1).is_empty(), "not on a text too small on screen to press without it");
    s.execute("node.set", &json!({"ids": [a], "props": {"locked": true}})).unwrap();
    assert!(handles(s.doc().unwrap(), &[a], 1.0).is_empty(), "not on a locked text");
}

#[test]
fn the_text_size_drag_counts_from_where_the_handle_was_pressed() {
    let mut s = Session::new();
    let id = create(&mut s, "text.create", json!({"text": "Hello", "x": 0, "y": 0, "props": {"fontSize": 13.5, "lineHeight": 20}}));
    // Wide enough that the box's corner squares are clear of the handle.
    s.execute("node.set", &json!({"ids": [id], "props": {"textAutoResize": "height", "width": 200}})).unwrap();
    let h = size_handle(&s, id);
    // Pressed a little off the handle, then barely moved: nothing jumps.
    drag(&mut s, (h[0], h[1] + 4.0), (h[0], h[1] + 4.1), false);
    assert_eq!(text_style(&s, id).0, 13.5);
    // The bottom edge moves by as much as the pointer, not to where the pointer is.
    drag(&mut s, (h[0], h[1] + 4.0), (h[0], h[1] + 24.0), false);
    assert!(text_style(&s, id).0 > 13.5 && (text_style(&s, id).0 - 27.0).abs() <= 0.5, "{}", text_style(&s, id).0);
}

#[test]
fn a_smaller_run_bounds_the_text_size_drag_on_a_whole_pixel() {
    let mut s = Session::new();
    let id = create(&mut s, "text.create", json!({"text": "Hello world", "x": 0, "y": 0, "props": {"fontSize": 12, "lineHeight": 20}}));
    s.execute("text.style", &json!({"id": id, "start": 6, "end": 11, "fontSize": 7})).unwrap();
    let h = size_handle(&s, id);
    drag(&mut s, (h[0], h[1]), (h[0], -1000.0), false);
    let n = s.doc().unwrap().node(id).unwrap();
    let NodeKind::Text(t) = &n.kind else { panic!("text") };
    assert!(t.style.font_size < 12.0 && t.style.font_size.fract() == 0.0, "the base size lands on a whole pixel: {}", t.style.font_size);
    assert!(t.runs.iter().all(|r| r.style.font_size >= 1.0), "and no run goes under 1 px");
}

#[test]
fn the_text_size_handle_lands_exactly_on_whole_pixels() {
    let mut s = Session::new();
    let id = create(&mut s, "text.create", json!({"text": "Hi", "x": 0, "y": 0, "props": {"fontSize": 49, "lineHeight": 60}}));
    let h = size_handle(&s, id);
    drag(&mut s, (h[0], h[1]), (h[0], -1000.0), false);
    assert_eq!(text_style(&s, id).0, 1.0, "49 down to exactly 1, not a rounding error below it");
}

#[test]
fn no_text_size_handle_inside_a_locked_frame() {
    let mut s = Session::new();
    let f = create(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 300, "height": 200}));
    let t = create(&mut s, "text.create", json!({"text": "Hi", "x": 10, "y": 10, "parent": f, "props": {"fontSize": 20}}));
    s.execute("node.set", &json!({"ids": [f], "props": {"locked": true}})).unwrap();
    assert!(handles(s.doc().unwrap(), &[t], 1.0).is_empty(), "the frame's lock covers the text in it");
}

/// Text imported at a high or low zoom can be under 1 or over 5000: its size handle still follows the pointer.
#[test]
fn the_text_size_handle_follows_the_pointer_at_any_size() {
    let mut s = Session::new();
    let id = create(&mut s, "text.create", json!({"text": "Hello", "x": 0, "y": 0, "props": {"fontSize": 12, "lineHeight": 16}}));
    s.execute("text.style", &json!({"id": id, "start": 0, "end": 2, "fontSize": 6})).unwrap();
    let sizes = |doc: &figcraft_doc::Document| {
        let NodeKind::Text(t) = &doc.node(id).unwrap().kind else { panic!("text") };
        std::iter::once(&t.style).chain(t.runs.iter().map(|r| &r.style)).map(|st| st.font_size).collect::<Vec<_>>()
    };
    for import_scale in [1.0 / 128.0, 1.0 / 8.0, 1.0, 50.0, 1000.0, 5000.0] {
        let mut start = s.doc().unwrap().clone();
        crate::cmd::arrange::scale_node(&mut start, id, import_scale).unwrap();
        let before = sizes(&start);
        let bottom = start.world_bounds(id).unwrap().y1;
        for drag in [0.5, 0.8, 1.5, 3.0] {
            let mut doc = start.clone();
            crate::shape_handles::scale_text(&mut doc, id, Point::new(0.0, bottom), Point::new(0.0, bottom * drag), 200.0 / bottom).unwrap();
            for (now, was) in sizes(&doc).into_iter().zip(&before) {
                let case = format!("{was} dragged to {drag} times");
                // The base size lands on a whole size from 1 on, at most half a size away.
                assert!((now / was - drag).abs() <= 0.5 / before[0].max(1.0) + 1e-9, "{case}: {now}");
                assert_eq!(now > *was, drag > 1.0, "{case}: {now}");
            }
        }
        // Past the top it stays a size.
        let mut doc = start.clone();
        crate::shape_handles::scale_text(&mut doc, id, Point::new(0.0, bottom), Point::new(0.0, -bottom), 200.0 / bottom).unwrap();
        assert!(sizes(&doc).iter().all(|size| *size > 0.0), "{before:?}: {:?}", sizes(&doc));
    }
}
