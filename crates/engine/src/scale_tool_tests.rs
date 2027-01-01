//! The Scale tool (K): on-canvas handles scale everything by one factor about the anchor point
//! (Alt: the centre), one undo step per drag, and `scale_node` scales every size-like property.

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use crate::tools::{Handle, PointerEvent, PointerKind, ToolId, anchor_name, anchor_of, scale_factor};
use figcraft_doc::{Effect, EffectKind, NodeId, NodeKind};
use figcraft_geom::{Point, Rect};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn rect(s: &mut Session, x: f64, y: f64, w: f64, h: f64) -> NodeId {
    id_of(&ex(s, "shape.rectangle", json!({"x": x, "y": y, "width": w, "height": h}))["id"]).unwrap()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn bounds(s: &Session, id: NodeId) -> Rect {
    s.doc().unwrap().world_bounds(id).unwrap()
}

fn assert_rect(r: Rect, want: [f64; 4]) {
    assert!(near(r.x0, want[0]) && near(r.y0, want[1]) && near(r.x1, want[2]) && near(r.y1, want[3]), "{r:?} != {want:?}");
}

/// Drag from `a` to `b` with the current tool (`alt` held throughout).
fn drag(s: &mut Session, a: (f64, f64), b: (f64, f64), alt: bool) {
    for (kind, (x, y)) in
        [(PointerKind::Down, a), (PointerKind::Move, ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)), (PointerKind::Move, b), (PointerKind::Up, b)]
    {
        let mut ev = PointerEvent::at(kind, x, y, 1.0);
        ev.alt = alt;
        s.pointer(&ev).unwrap();
    }
}

fn undo_len(s: &Session) -> usize {
    s.ds().unwrap().history.undo.len()
}

#[test]
fn anchors_round_trip() {
    for (i, name) in ["tl", "t", "tr", "l", "c", "r", "bl", "b", "br"].into_iter().enumerate() {
        let a = anchor_of(name).unwrap();
        assert_eq!(a, ((i % 3) as u8, (i / 3) as u8));
        assert_eq!(anchor_name(a), name);
    }
    assert_eq!(anchor_of(" BR "), Some((2, 2)));
    assert_eq!(anchor_of("middle"), None);
    assert_eq!(anchor_name((9, 9)), "br");
}

#[test]
fn the_pivot_is_the_opposite_handle_or_the_centre_with_alt() {
    let (w, h) = (100.0, 50.0);
    // Bottom-right corner: the top-left corner stays put, by the axis that moved the most.
    assert_eq!(scale_factor(Handle::Corner(2), Point::new(200.0, 60.0), w, h, false), Some((2.0, Point::new(0.0, 0.0))));
    // Top-right corner: the bottom-left corner stays put.
    assert_eq!(scale_factor(Handle::Corner(1), Point::new(150.0, -25.0), w, h, false), Some((1.5, Point::new(0.0, 50.0))));
    // Right edge: the left edge's middle; left edge: the right edge's middle.
    assert_eq!(scale_factor(Handle::Edge(1), Point::new(50.0, 999.0), w, h, false), Some((0.5, Point::new(0.0, 25.0))));
    assert_eq!(scale_factor(Handle::Edge(3), Point::new(-100.0, 0.0), w, h, false), Some((2.0, Point::new(100.0, 25.0))));
    // Alt scales about the centre.
    assert_eq!(scale_factor(Handle::Edge(2), Point::new(0.0, 75.0), w, h, true), Some((2.0, Point::new(50.0, 25.0))));
    // Past the pivot flips; it never collapses to nothing.
    assert_eq!(scale_factor(Handle::Corner(2), Point::new(-100.0, -50.0), w, h, false).map(|k| k.0), Some(-1.0));
    assert_eq!(scale_factor(Handle::Corner(2), Point::new(0.0, 0.0), w, h, false).map(|k| k.0), Some(0.01));
    // Lines (no height) scale along their length.
    assert_eq!(scale_factor(Handle::Corner(1), Point::new(300.0, 7.0), 100.0, 0.0, false).map(|k| k.0), Some(3.0));
    for bad in [f64::NAN, f64::INFINITY] {
        assert_eq!(scale_factor(Handle::Corner(2), Point::new(bad, 0.0), w, h, false), None);
    }
    assert_eq!(scale_factor(Handle::Rotate(0), Point::new(1.0, 1.0), w, h, false), None);
    assert_eq!(scale_factor(Handle::Corner(2), Point::new(5.0, 5.0), 0.0, 0.0, false), None);
}

/// Measured in Figma's web app, 2026-11-09: a drag ignores the origin grid and pivots on the
/// opposite handle (a 100 x 100 layer at 9000, 5000: the bottom-right corner keeps the top left;
/// the right edge keeps the left edge's middle and scales both ways).
#[test]
fn a_scale_handle_drag_pivots_on_the_opposite_handle_whatever_the_origin() {
    for origin in ["c", "tl"] {
        let mut s = Session::new();
        let r = rect(&mut s, 9000.0, 5000.0, 100.0, 100.0);
        ex(&mut s, "select.set", json!({"ids": [r]}));
        ex(&mut s, "tool.scale", json!({}));
        ex(&mut s, "tool.scaleAnchor", json!({"anchor": origin}));
        drag(&mut s, (9100.0, 5100.0), (9144.0, 5144.0), false);
        assert_rect(bounds(&s, r), [9000.0, 5000.0, 9144.0, 5144.0]);
        s.undo().unwrap();
        // The right edge's middle: the left edge's middle stays, the layer scales evenly.
        drag(&mut s, (9100.0, 5050.0), (9150.0, 5050.0), false);
        assert_rect(bounds(&s, r), [9000.0, 4975.0, 9150.0, 5125.0]);
    }
}

#[test]
fn the_scale_origin_starts_at_the_centre() {
    let mut s = Session::new();
    assert_eq!(ex(&mut s, "tool.scaleAnchor", json!({}))["anchor"], json!("c"));
    assert_eq!(s.tool.scale_anchor, (1, 1));
}

#[test]
fn dragging_a_handle_scales_strokes_effects_and_radii_in_one_undo_step() {
    let mut s = Session::new();
    let r = rect(&mut s, 0.0, 0.0, 100.0, 50.0);
    ex(&mut s, "node.set", json!({"id": r, "props": {"strokes": ["#000000"], "strokeWeight": 2, "cornerRadius": 8}}));
    s.doc_mut().unwrap().get_mut(r).unwrap().effects = vec![Effect::drop_shadow()];
    ex(&mut s, "select.set", json!({"ids": [r]}));
    ex(&mut s, "tool.scale", json!({}));
    let before = undo_len(&s);
    drag(&mut s, (100.0, 50.0), (200.0, 100.0), false);
    assert_rect(bounds(&s, r), [0.0, 0.0, 200.0, 100.0]);
    let n = s.doc().unwrap().node(r).unwrap().clone();
    assert!(near(n.stroke.weight, 4.0) && near(n.corners.radii[0], 16.0), "{:?} {:?}", n.stroke.weight, n.corners.radii);
    let EffectKind::DropShadow(sh) = &n.effects[0].kind else { panic!() };
    assert!(near(sh.radius, 8.0) && near(sh.offset.1, 8.0));
    assert_eq!(undo_len(&s), before + 1, "one step per drag");
    assert!(s.tool.overlay.scale.is_none(), "the readout goes with the drag");
    s.undo().unwrap();
    assert_rect(bounds(&s, r), [0.0, 0.0, 100.0, 50.0]);
    assert!(near(s.doc().unwrap().node(r).unwrap().stroke.weight, 2.0));
}

#[test]
fn the_live_readout_shows_the_factor_and_pivot() {
    let mut s = Session::new();
    let r = rect(&mut s, 10.0, 10.0, 100.0, 100.0);
    ex(&mut s, "select.set", json!({"ids": [r]}));
    ex(&mut s, "tool.set", json!({"tool": "scale"}));
    s.pointer(&PointerEvent::at(PointerKind::Down, 110.0, 110.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Move, 160.0, 160.0, 1.0)).unwrap();
    let hint = s.tool.overlay.scale.unwrap();
    assert!(near(hint.factor, 1.5) && near(hint.pivot[0], 10.0) && near(hint.pivot[1], 10.0), "{hint:?}");
    s.pointer(&PointerEvent::at(PointerKind::Up, 160.0, 160.0, 1.0)).unwrap();
}

#[test]
fn the_anchor_is_read_back_and_alt_scales_from_the_centre() {
    let mut s = Session::new();
    let r = rect(&mut s, 0.0, 0.0, 100.0, 50.0);
    ex(&mut s, "select.set", json!({"ids": [r]}));
    ex(&mut s, "tool.scale", json!({}));
    assert_eq!(ex(&mut s, "tool.scaleAnchor", json!({"anchor": "c"}))["anchor"], json!("c"));
    assert_eq!(ex(&mut s, "tool.scaleAnchor", json!({}))["anchor"], json!("c"), "reads it back");
    assert!(s.execute("tool.scaleAnchor", &json!({"anchor": "nowhere"})).is_err());
    // A drag pivots on the opposite corner whatever the anchor.
    drag(&mut s, (100.0, 50.0), (150.0, 75.0), false);
    assert_rect(bounds(&s, r), [0.0, 0.0, 150.0, 75.0]);
    // Alt scales from the centre whatever the anchor.
    ex(&mut s, "tool.scaleAnchor", json!({"anchor": "tl"}));
    drag(&mut s, (150.0, 75.0), (125.0, 62.5), true);
    assert_rect(bounds(&s, r), [25.0, 12.5, 125.0, 62.5]);
}

#[test]
fn frames_scale_their_children_whatever_their_constraints() {
    let mut s = Session::new();
    let f = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 100}))["id"]).unwrap();
    let c = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 150, "y": 60, "width": 40, "height": 30, "parent": f}))["id"]).unwrap();
    ex(&mut s, "node.set", json!({"id": c, "props": {"constraints": {"horizontal": "right", "vertical": "bottom"}}}));
    let t = id_of(&ex(&mut s, "text.create", json!({"text": "Hi", "x": 10, "y": 10, "parent": f}))["id"]).unwrap();
    ex(&mut s, "node.set", json!({"id": t, "props": {"paragraphIndent": 4}}));
    let size = |s: &Session| match &s.doc().unwrap().node(t).unwrap().kind {
        NodeKind::Text(td) => (td.style.font_size, td.paragraph_indent),
        _ => (0.0, 0.0),
    };
    let (fs, _) = size(&s);
    ex(&mut s, "select.set", json!({"ids": [f]}));
    ex(&mut s, "tool.scale", json!({}));
    drag(&mut s, (200.0, 100.0), (300.0, 150.0), false);
    assert_rect(bounds(&s, f), [0.0, 0.0, 300.0, 150.0]);
    assert_rect(bounds(&s, c), [225.0, 90.0, 285.0, 135.0]);
    let (fs2, indent) = size(&s);
    assert!(near(fs2, fs * 1.5) && near(indent, 6.0), "{fs2} {indent}");
}

#[test]
fn several_layers_scale_together_about_the_pivot() {
    let mut s = Session::new();
    let a = rect(&mut s, 0.0, 0.0, 50.0, 50.0);
    let b = rect(&mut s, 100.0, 50.0, 50.0, 50.0);
    ex(&mut s, "node.set", json!({"ids": [a, b], "props": {"strokes": ["#000000"], "strokeWeight": 1}}));
    ex(&mut s, "select.set", json!({"ids": [a, b]}));
    ex(&mut s, "tool.scale", json!({}));
    let before = undo_len(&s);
    drag(&mut s, (150.0, 100.0), (300.0, 200.0), false);
    assert_rect(bounds(&s, a), [0.0, 0.0, 100.0, 100.0]);
    assert_rect(bounds(&s, b), [200.0, 100.0, 300.0, 200.0]);
    assert!(near(s.doc().unwrap().node(b).unwrap().stroke.weight, 2.0));
    assert_eq!(undo_len(&s), before + 1);
}

#[test]
fn rotated_layers_and_lines_scale_along_their_own_axes() {
    let mut s = Session::new();
    let r = rect(&mut s, 0.0, 0.0, 100.0, 50.0);
    ex(&mut s, "node.set", json!({"id": r, "props": {"rotation": 30}}));
    ex(&mut s, "select.set", json!({"ids": [r]}));
    ex(&mut s, "tool.scale", json!({}));
    let w = s.doc().unwrap().world_transform(r);
    let (origin, from, to) = (w * Point::ZERO, w * Point::new(100.0, 50.0), w * Point::new(200.0, 100.0));
    drag(&mut s, (from.x, from.y), (to.x, to.y), false);
    let doc = s.doc().unwrap();
    let n = doc.node(r).unwrap();
    assert!(near(n.width, 200.0) && near(n.height, 100.0));
    let o = doc.world_transform(r) * Point::ZERO;
    assert!(near(o.x, origin.x) && near(o.y, origin.y), "the anchor corner stays: {o:?} {origin:?}");
    let c = doc.world_transform(r).as_coeffs();
    assert!(near(c[1].atan2(c[0]).to_degrees().abs(), 30.0), "{c:?}");
    // A line scales its length and stroke.
    let l = id_of(&ex(&mut s, "shape.line", json!({"x": 0, "y": 300, "width": 100}))["id"]).unwrap();
    let wt = s.doc().unwrap().node(l).unwrap().stroke.weight;
    ex(&mut s, "select.set", json!({"ids": [l]}));
    drag(&mut s, (100.0, 300.0), (200.0, 300.0), false);
    let n = s.doc().unwrap().node(l).unwrap();
    assert!(near(n.width, 200.0) && near(n.stroke.weight, wt * 2.0), "{} {}", n.width, n.stroke.weight);
}

/// A selected layer goes where the pivot puts it also when it is in a match that follows a selected layer in another match, in
/// whatever order the two were selected.
#[test]
fn a_selected_layer_in_a_match_is_placed_after_that_match() {
    for (order, by_dragging) in [[0, 1, 2], [2, 1, 0]].into_iter().flat_map(|order| [(order, false), (order, true)]) {
        let mut s = Session::new();
        let new = |s: &mut Session, cmd: &str, p: Value| id_of(&ex(s, cmd, p)["id"]).unwrap();
        let small = new(&mut s, "frame.create", json!({"x": 5000, "y": 0, "width": 0.1, "height": 0.1}));
        let small = new(&mut s, "component.create", json!({"ids": [small]}));
        let variants = [0, 1, 2].map(|i| {
            // Each frame is in the one before it, and holds the next.
            let frames = [(0, "Variant"), (10, "Outer"), (20, "Group"), (30, "Art")].map(|(inset, name)| {
                let frame = json!({"x": 1000 * i + inset, "y": inset, "width": 200 - 2 * inset, "height": 200 - 2 * inset});
                let frame = new(&mut s, "frame.create", frame);
                ex(&mut s, "node.set", json!({"id": frame, "props": {"name": name}}));
                frame
            });
            for pair in frames.windows(2) {
                ex(&mut s, "node.reparent", json!({"ids": [pair[1]], "parent": pair[0]}));
            }
            (frames, new(&mut s, "component.create", json!({"ids": [frames[0]]})))
        });
        // The last Outer holds an instance that can't grow with it, so that Outer is left out.
        let badge = new(&mut s, "instance.create", json!({"component": small, "x": 2020, "y": 20}));
        ex(&mut s, "transform.scale", json!({"ids": [badge], "factor": 600}));
        ex(&mut s, "node.reparent", json!({"ids": [badge], "parent": variants[2].0[1]}));
        ex(&mut s, "component.combineVariants", json!({"ids": variants.map(|(_, variant)| variant)}));
        ex(&mut s, "component.multiEditVariants", json!({}));
        let picked = [0, 1, 2].map(|i| variants[i].0[i + 1]);
        let before = picked.map(|id| bounds(&s, id));
        let outer = bounds(&s, variants[2].0[1]);
        let r = s.doc().unwrap().bounds_of(&picked).unwrap();
        let selected = order.map(|i| picked[i]);
        if by_dragging {
            ex(&mut s, "select.set", json!({"ids": selected}));
            ex(&mut s, "tool.scale", json!({}));
            drag(&mut s, (r.x1, r.y1), (r.x1 + r.width(), r.y1 + r.height()), false);
        } else {
            ex(&mut s, "transform.scale", json!({"ids": selected, "factor": 2}));
        }
        assert_eq!(bounds(&s, variants[2].0[1]), outer, "the Outer that can't follow");
        for (id, old) in picked.iter().zip(before) {
            let about_pivot = [(r.x0, old.x0), (r.y0, old.y0), (r.x0, old.x1), (r.y0, old.y1)].map(|(pivot, at)| pivot + 2.0 * (at - pivot));
            assert_rect(bounds(&s, *id), about_pivot);
        }
    }
}

#[test]
fn a_layer_given_twice_scales_once() {
    let mut s = Session::new();
    let r = rect(&mut s, 100.0, 0.0, 40.0, 40.0);
    ex(&mut s, "transform.scale", json!({"ids": [r, r], "factor": 2, "cx": 0, "cy": 0}));
    assert_rect(bounds(&s, r), [200.0, 0.0, 280.0, 80.0]);
}

#[test]
fn dragging_past_the_pivot_turns_the_layer_over() {
    let mut s = Session::new();
    let r = rect(&mut s, 0.0, 0.0, 100.0, 50.0);
    ex(&mut s, "select.set", json!({"ids": [r]}));
    ex(&mut s, "tool.scale", json!({}));
    drag(&mut s, (100.0, 50.0), (-100.0, -50.0), false);
    assert_rect(bounds(&s, r), [-100.0, -50.0, 0.0, 0.0]);
    let n = s.doc().unwrap().node(r).unwrap();
    assert!(near(n.width, 100.0) && near(n.height, 50.0));
}

#[test]
fn scale_node_scales_every_size_like_property() {
    let mut s = Session::new();
    let f = id_of(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 100}))["id"]).unwrap();
    ex(
        &mut s,
        "node.set",
        json!({"id": f, "props": {"minWidth": 50, "maxWidth": 400, "grids": [{"kind": "columns", "count": 4, "gutter": 20, "offset": 10, "size": 30, "align": "min"}]}}),
    );
    ex(&mut s, "guide.add", json!({"frame": f, "vertical": true, "offset": 40}));
    ex(&mut s, "transform.scale", json!({"ids": [f], "factor": 2}));
    let n = s.doc().unwrap().node(f).unwrap();
    assert_eq!((n.child_layout.min_w, n.child_layout.max_w), (Some(100.0), Some(800.0)));
    let g = &n.grids[0];
    assert_eq!((g.gutter, g.offset, g.size, g.count), (40.0, 20.0, 60.0, 4));
    assert_eq!(n.guides[0].offset, 80.0);
    assert_eq!(n.width, 400.0);
}

#[test]
fn the_scale_tool_only_acts_on_handles() {
    // Clicking a layer with K selects and moves it like the Move tool.
    let mut s = Session::new();
    let r = rect(&mut s, 0.0, 0.0, 100.0, 50.0);
    s.set_tool(ToolId::Scale);
    drag(&mut s, (50.0, 25.0), (60.0, 35.0), false);
    assert_eq!(s.selection(), vec![r]);
    assert_rect(bounds(&s, r), [10.0, 10.0, 110.0, 60.0]);
    assert!(near(s.doc().unwrap().node(r).unwrap().width, 100.0));
}

#[test]
fn scale_node_scales_vector_point_corner_radius() {
    let mut s = Session::new();
    let v = id_of(&ex(&mut s, "vector.create", json!({"points": [[0, 0], [100, 0], [100, 100], [0, 100]], "closed": true}))["id"]).unwrap();
    ex(&mut s, "node.set", json!({"id": v, "props": {"cornerRadius": 10}}));
    ex(&mut s, "transform.scale", json!({"ids": [v], "factor": 2}));
    let d = s.doc().unwrap();
    let NodeKind::Vector { network } = &d.node(v).unwrap().kind else { panic!("not a vector") };
    assert!(!network.vertices.is_empty());
    for vx in &network.vertices {
        assert_eq!(vx.radius, 20.0, "corner radius scaled with the layer");
    }
}

#[test]
fn scale_node_scales_explicit_segment_stroke_weights_and_preserves_inheritance() {
    let mut s = Session::new();
    let v = id_of(&ex(&mut s, "vector.create", json!({"points": [[0, 0], [100, 0], [100, 100]]}))["id"]).unwrap();
    let n = s.doc_mut().unwrap().get_mut(v).unwrap();
    n.stroke.weight = 2.0;
    let NodeKind::Vector { network } = &mut n.kind else { panic!("not a vector") };
    network.segments[0].stroke = Some(figcraft_doc::SegmentStroke { weight: Some(6.0), color: None });
    ex(&mut s, "transform.scale", json!({"ids": [v], "factor": 2}));
    let n = s.doc().unwrap().node(v).unwrap();
    let NodeKind::Vector { network } = &n.kind else { panic!("not a vector") };
    assert_eq!(n.stroke.weight, 4.0);
    assert_eq!(network.segments[0].stroke.unwrap().weight, Some(12.0));
    assert!(network.segments[1].stroke.is_none());
}

/// How the tiles of the last region's paints lie in a layer: (from tile to layer, the space between two there).
fn tiles_of(s: &Session, id: NodeId) -> Vec<f64> {
    use figcraft_color::PaintKind;
    use figcraft_geom::Affine;
    let doc = s.doc().unwrap();
    let n = doc.node(id).unwrap();
    let (space, paints) = match &n.kind {
        NodeKind::Vector { network } => {
            let region = network.regions.last().unwrap();
            (region.paint_frame(n.width, n.height).2, region.fills.as_ref().unwrap_or(&n.fills))
        }
        _ => (Affine::IDENTITY, &n.fills),
    };
    let lies = paints.iter().flat_map(|paint| {
        let (tile, spacing) = match &paint.kind {
            PaintKind::Image(img) => (Affine::new(img.tile_transform) * Affine::scale(img.scale), 0.0),
            PaintKind::Pattern(p) => {
                let source = doc.node(NodeId(p.source)).unwrap();
                (Affine::scale_non_uniform(p.scale * source.width, p.scale * source.height), p.spacing.0)
            }
            other => panic!("no tiles: {other:?}"),
        };
        (space * tile).as_coeffs().into_iter().chain([space.as_coeffs()[0] * spacing])
    });
    lies.collect()
}

/// #4286: a flattened shape's tiles grow with it exactly once: tiled images, and patterns whether their source grows too
/// or not, in fills of the region's own or the layer's.
#[test]
fn scaling_a_flattened_shape_scales_its_tiles_once() {
    use figcraft_color::{ImageScaleMode, Paint, PaintKind, PatternPaint};
    // Beside a solid, the regions keep fills of their own.
    let cases = [
        "image",
        "pattern",
        "image and pattern",
        "pattern grouped with its source",
        "image and pattern grouped with its source",
        "pattern selected with its source",
        "image and pattern selected with its source",
        "pattern selected with its source's main",
        "image and pattern selected with its source's main",
        "image and pattern selected with its resized source's main",
        "pattern selected with its limited source's main",
        "image and pattern selected with its limited source's main",
        "image and pattern selected with its half limited source's main",
        "image and pattern selected with its filling source's main",
        "image and pattern grouped with its limited source",
        "image and pattern a little, its text source not",
        "image and pattern a little, selected with its text source",
        "image and pattern a little, selected with its filling text source",
        "image and pattern selected with its bound source",
        "pattern selected with its source's variant",
        "image and pattern selected with its source's variant",
    ];
    let cases = cases.into_iter().flat_map(|tiles| [(tiles, true, false), (tiles, false, false), (tiles, true, true), (tiles, false, true)]);
    // A drag doesn't scale a layer of an instance.
    let cases = cases.filter(|(tiles, _, by_dragging)| !(*by_dragging && tiles.contains("bound")));
    for (tiles, beside_a_solid, by_dragging) in cases {
        let mut s = Session::new();
        let mut source = match tiles.contains("text") {
            true => id_of(&ex(&mut s, "text.create", json!({"text": "Hi", "x": 500, "y": 0}))["id"]).unwrap(),
            false => rect(&mut s, 500.0, 0.0, 8.0, 8.0),
        };
        let mut grown = source;
        if tiles.ends_with("variant") {
            // The layer of the same name in the other variant, which edits reach too.
            grown = rect(&mut s, 600.0, 0.0, 8.0, 8.0);
            let variants = [(source, 500), (grown, 600)].map(|(layer, x)| {
                let frame = id_of(&ex(&mut s, "frame.create", json!({"x": x, "y": 0, "width": 60, "height": 60}))["id"]).unwrap();
                ex(&mut s, "node.reparent", json!({"ids": [layer], "parent": frame}));
                ex(&mut s, "node.set", json!({"id": layer, "props": {"name": "Tile"}}));
                id_of(&ex(&mut s, "component.create", json!({"ids": [frame]}))["id"]).unwrap()
            });
            ex(&mut s, "component.combineVariants", json!({"ids": variants}));
            ex(&mut s, "component.multiEditVariants", json!({}));
        }
        if tiles.contains("bound") {
            // A layer of an instance, whose size a variable gives.
            let main = id_of(&ex(&mut s, "component.create", json!({"ids": [source]}))["id"]).unwrap();
            let frame = id_of(&ex(&mut s, "frame.create", json!({"x": 500, "y": 100, "width": 60, "height": 60}))["id"]).unwrap();
            ex(&mut s, "node.reparent", json!({"ids": [main], "parent": frame}));
            let outer = id_of(&ex(&mut s, "component.create", json!({"ids": [frame]}))["id"]).unwrap();
            let copy = id_of(&ex(&mut s, "instance.create", json!({"component": outer, "x": 500, "y": 200}))["id"]).unwrap();
            let doc = s.doc().unwrap();
            source = doc.subtree(copy).into_iter().find(|i| near(doc.node(*i).unwrap().width, 8.0)).unwrap();
            grown = source;
            ex(&mut s, "variable.createCollection", json!({"name": "Sizes"}));
            ex(&mut s, "variable.create", json!({"collection": "Sizes", "name": "eight", "type": "number", "value": 8}));
            for field in ["width", "height"] {
                ex(&mut s, "variable.bind", json!({"ids": [source], "field": field, "variable": "eight"}));
            }
        }
        if tiles.ends_with("main") {
            grown = id_of(&ex(&mut s, "component.create", json!({"ids": [source]}))["id"]).unwrap();
            source = id_of(&ex(&mut s, "instance.create", json!({"component": grown, "x": 500, "y": 100}))["id"]).unwrap();
            if tiles.contains("resized") {
                ex(&mut s, "node.set", json!({"id": source, "props": {"width": 12}}));
            }
        }
        // In an auto layout frame that keeps it from doubling.
        let limits = [("half limited", json!({"maxWidth": 12, "maxHeight": 12})), ("limited", json!({"maxWidth": 8, "maxHeight": 8}))];
        let fills = ("filling", json!({"sizingH": "fill", "sizingV": "fill"}));
        let mut in_layout = source;
        if let Some((_, props)) = limits.into_iter().chain([fills]).find(|(name, _)| tiles.contains(name)) {
            let (w, h) = if tiles.contains("text") { (20, 20) } else { (8, 8) };
            in_layout = id_of(&ex(&mut s, "frame.create", json!({"x": 700, "y": 100, "width": w, "height": h}))["id"]).unwrap();
            ex(&mut s, "node.reparent", json!({"ids": [source], "parent": in_layout}));
            ex(&mut s, "node.set", json!({"id": in_layout, "props": {"layout": "horizontal"}}));
            ex(&mut s, "node.set", json!({"id": source, "props": props}));
            assert!(near(s.doc().unwrap().node(source).unwrap().width, f64::from(w)));
        }
        let mut ids = if beside_a_solid { vec![rect(&mut s, 0.0, 0.0, 50.0, 50.0)] } else { vec![] };
        let tiled = rect(&mut s, 60.0, 10.0, 80.0, 40.0);
        let mut image = Paint::image("picture", ImageScaleMode::Tile);
        if let PaintKind::Image(img) = &mut image.kind {
            (img.scale, img.tile_transform[4]) = (0.5, 3.0);
        }
        let pattern = PaintKind::Pattern(PatternPaint { spacing: (3.0, 0.0), ..PatternPaint::new(source.0) });
        let pattern = Paint { kind: pattern, ..image.clone() };
        let paints = [("image", image), ("pattern", pattern)].into_iter().filter(|(name, _)| tiles.contains(name));
        let paints: Vec<Paint> = paints.map(|(_, paint)| paint).collect();
        let shown = paints.len();
        s.doc_mut().unwrap().get_mut(tiled).unwrap().fills = paints;
        ids.push(tiled);
        let flat = id_of(&ex(&mut s, "vector.flatten", json!({"ids": ids}))["id"]).unwrap();
        let mut scaled = vec![flat];
        if tiles.contains("selected with") {
            scaled.push(grown);
        } else if tiles.contains("grouped with") {
            scaled = vec![id_of(&ex(&mut s, "object.group", json!({"ids": [flat, in_layout]}))["id"]).unwrap()];
        }
        let before = (tiles_of(&s, flat), s.doc().unwrap().node(flat).unwrap().width);
        // Little enough for the box of a text to stay within a pixel of it.
        let factor = if tiles.contains("a little") { 1.04 } else { 2.0 };
        if by_dragging {
            let r = s.doc().unwrap().bounds_of(&scaled).unwrap();
            ex(&mut s, "select.set", json!({"ids": scaled}));
            ex(&mut s, "tool.scale", json!({}));
            drag(&mut s, (r.x1, r.y1), (r.x1 + r.width() * (factor - 1.0), r.y1 + r.height() * (factor - 1.0)), false);
        } else {
            // A layer of an instance can only grow in place, so about its own corner.
            let r = if tiles.contains("bound") { bounds(&s, source) } else { s.doc().unwrap().bounds_of(&scaled).unwrap() };
            ex(&mut s, "transform.scale", json!({"ids": scaled, "factor": factor, "cx": r.x0, "cy": r.y0}));
        }
        let (after, before, k) = (tiles_of(&s, flat), before.0, s.doc().unwrap().node(flat).unwrap().width / before.1);
        let case = format!("{tiles}, beside a solid {beside_a_solid}, by dragging {by_dragging}: {before:?} to {after:?}");
        assert_eq!((before.len(), after.len()), (7 * shown, 7 * shown), "{case}");
        // The box of a text that grows ends on a whole pixel, scaled with the pattern.
        let is_side = |i: usize| i / 7 == shown - 1 && [0, 3].contains(&(i % 7));
        let is_rounded = |i: usize, a: f64, b: f64| tiles.ends_with("with its text source") && is_side(i) && (a - b).abs() < k;
        assert!(after.iter().zip(&before).enumerate().all(|(i, (a, b))| near(*a, k * b) || is_rounded(i, *a, k * b)), "{case}");
        assert!(k > 1.0 && (k - factor).abs() < 0.03, "{case}: {k} times");
    }
}

/// #4286: a pattern of a group whose layers are all scaled grows with the group, which the layers' new places make
/// wider too; one on a plain shape follows its source, however little that grows.
#[test]
fn a_pattern_is_measured_by_how_its_source_really_grows() {
    use figcraft_color::{ImageScaleMode, Paint, PaintKind, PatternPaint};
    let pattern_of = |source: NodeId, spacing: f64| Paint {
        kind: PaintKind::Pattern(PatternPaint { spacing: (spacing, 0.0), ..PatternPaint::new(source.0) }),
        ..Paint::image("picture", ImageScaleMode::Tile)
    };
    // The width of the pattern's tile and the space beside it, in its paint space.
    let tile = |s: &Session, id: NodeId, source: NodeId| {
        let doc = s.doc().unwrap();
        let n = doc.node(id).unwrap();
        let of = |paints: &[Paint]| {
            paints.iter().find_map(|p| match &p.kind {
                PaintKind::Pattern(p) => Some((p.scale * doc.node(source).unwrap().width, p.spacing.0)),
                _ => None,
            })
        };
        of(&n.fills).unwrap()
    };
    let mut s = Session::new();
    let parts = [rect(&mut s, 500.0, 0.0, 10.0, 10.0), rect(&mut s, 520.0, 0.0, 10.0, 10.0)];
    let group = id_of(&ex(&mut s, "object.group", json!({"ids": parts}))["id"]).unwrap();
    let shape = rect(&mut s, 0.0, 0.0, 80.0, 40.0);
    s.doc_mut().unwrap().get_mut(shape).unwrap().fills = vec![Paint::image("picture", ImageScaleMode::Tile), pattern_of(group, 3.0)];
    let flat = id_of(&ex(&mut s, "vector.flatten", json!({"ids": [shape]}))["id"]).unwrap();
    ex(&mut s, "transform.scale", json!({"ids": [parts[0], parts[1], flat], "factor": 2}));
    let (width, spacing) = tile(&s, flat, group);
    assert!(near(width, 60.0) && near(spacing, 6.0), "the group's tile: {width} and {spacing}");

    for (limit, grows) in [(8.0, 1.0), (12.0, 1.5), (100.0, 2.0)] {
        let mut s = Session::new();
        let source = rect(&mut s, 700.0, 100.0, 8.0, 8.0);
        let row = id_of(&ex(&mut s, "frame.create", json!({"x": 700, "y": 100, "width": 8, "height": 8}))["id"]).unwrap();
        ex(&mut s, "node.reparent", json!({"ids": [source], "parent": row}));
        let main = id_of(&ex(&mut s, "component.create", json!({"ids": [source]}))["id"]).unwrap();
        let copy = id_of(&ex(&mut s, "instance.create", json!({"component": main, "x": 900, "y": 100}))["id"]).unwrap();
        ex(&mut s, "node.reparent", json!({"ids": [copy], "parent": row}));
        ex(&mut s, "node.set", json!({"id": row, "props": {"layout": "horizontal"}}));
        ex(&mut s, "node.set", json!({"id": copy, "props": {"maxWidth": limit, "maxHeight": limit}}));
        let shape = rect(&mut s, 0.0, 0.0, 80.0, 40.0);
        s.doc_mut().unwrap().get_mut(shape).unwrap().fills = vec![pattern_of(copy, 3.0)];
        ex(&mut s, "transform.scale", json!({"ids": [shape, main], "factor": 2}));
        let (width, spacing) = tile(&s, shape, copy);
        assert!(near(width, 8.0 * grows) && near(spacing, 3.0 * grows), "at most {limit}: {width} and {spacing}");
    }
}

/// #4286: a pattern has one scale, so when its source can grow along one side only, that side is the one that grows with a
/// flattened shape, and the other keeps to its limit as the source does.
#[test]
fn a_pattern_grows_along_the_side_its_source_can_grow() {
    use figcraft_color::{ImageScaleMode, Paint, PaintKind, PatternPaint};
    for (limit, sides) in [("maxWidth", (1.0, 2.0)), ("maxHeight", (2.0, 1.0))] {
        let mut s = Session::new();
        let main = rect(&mut s, 500.0, 0.0, 8.0, 8.0);
        let main = id_of(&ex(&mut s, "component.create", json!({"ids": [main]}))["id"]).unwrap();
        let copy = id_of(&ex(&mut s, "instance.create", json!({"component": main, "x": 500, "y": 100}))["id"]).unwrap();
        let row = id_of(&ex(&mut s, "frame.create", json!({"x": 700, "y": 100, "width": 8, "height": 8}))["id"]).unwrap();
        ex(&mut s, "node.reparent", json!({"ids": [copy], "parent": row}));
        ex(&mut s, "node.set", json!({"id": row, "props": {"layout": "horizontal"}}));
        ex(&mut s, "node.set", json!({"id": copy, "props": {limit: 8}}));
        let shape = rect(&mut s, 0.0, 0.0, 80.0, 40.0);
        let image = Paint::image("picture", ImageScaleMode::Tile);
        let pattern = Paint { kind: PaintKind::Pattern(PatternPaint::new(copy.0)), ..image.clone() };
        s.doc_mut().unwrap().get_mut(shape).unwrap().fills = vec![image, pattern];
        let flat = id_of(&ex(&mut s, "vector.flatten", json!({"ids": [shape]}))["id"]).unwrap();
        ex(&mut s, "transform.scale", json!({"ids": [flat, main], "factor": 2}));
        let doc = s.doc().unwrap();
        let PaintKind::Pattern(pattern) = &doc.node(flat).unwrap().fills[1].kind else { panic!("no pattern") };
        let source = doc.node(copy).unwrap();
        let tile = (pattern.scale * source.width / 8.0, pattern.scale * source.height / 8.0);
        assert!(near(tile.0, sides.0) && near(tile.1, sides.1), "{limit}: {tile:?}");
    }
}

/// #4286: a pattern that its source scales for keeps its value to the last digit, or it would let go of the paint style it
/// comes from; and a source in another variant is measured as the edit leaves it, also while a vector is being edited.
#[test]
fn a_pattern_scales_by_what_its_source_leaves() {
    use figcraft_color::{ImageScaleMode, Paint, PaintKind, PatternPaint};
    // A flattened shape with a pattern of `source`, and with a tiled image or not.
    let flattened = |s: &mut Session, source: NodeId, with_image: bool| {
        let shape = rect(s, 0.0, 0.0, 80.0, 40.0);
        let image = Paint::image("picture", ImageScaleMode::Tile);
        let pattern = Paint { kind: PaintKind::Pattern(PatternPaint::new(source.0)), ..image.clone() };
        s.doc_mut().unwrap().get_mut(shape).unwrap().fills = if with_image { vec![image, pattern] } else { vec![pattern] };
        id_of(&ex(s, "vector.flatten", json!({"ids": [shape]}))["id"]).unwrap()
    };
    let scale_of = |s: &Session, id: NodeId| match &s.doc().unwrap().node(id).unwrap().fills.last().unwrap().kind {
        PaintKind::Pattern(p) => p.scale,
        other => panic!("no pattern: {other:?}"),
    };
    for (size, factor) in [(13.0, 1.3), (3.0, 0.7), (48.0, 0.7)] {
        let mut s = Session::new();
        let source = rect(&mut s, 500.0, 0.0, size, size);
        let flat = flattened(&mut s, source, false);
        let before = scale_of(&s, flat);
        ex(&mut s, "transform.scale", json!({"ids": [flat, source], "factor": factor}));
        assert_eq!(scale_of(&s, flat).to_bits(), before.to_bits(), "{size} by {factor}");
    }
    for editing in [false, true] {
        let mut s = Session::new();
        let layers = [500, 600].map(|x| {
            let path = json!({"path": "M0 0H8V8H0Z", "x": x, "y": 0});
            let layer = id_of(&ex(&mut s, "vector.create", path)["id"]).unwrap();
            let frame = id_of(&ex(&mut s, "frame.create", json!({"x": x, "y": 0, "width": 60, "height": 60}))["id"]).unwrap();
            ex(&mut s, "node.reparent", json!({"ids": [layer], "parent": frame}));
            ex(&mut s, "node.set", json!({"id": layer, "props": {"name": "Tile"}}));
            (layer, id_of(&ex(&mut s, "component.create", json!({"ids": [frame]}))["id"]).unwrap())
        });
        ex(&mut s, "component.combineVariants", json!({"ids": layers.map(|(_, variant)| variant)}));
        ex(&mut s, "component.multiEditVariants", json!({}));
        let [source, other] = layers.map(|(layer, _)| layer);
        let flat = flattened(&mut s, source, true);
        if editing {
            ex(&mut s, "vector.edit.begin", json!({"id": flat}));
        }
        ex(&mut s, "transform.scale", json!({"ids": [flat, other], "factor": 2}));
        let tile = scale_of(&s, flat) * s.doc().unwrap().node(source).unwrap().width;
        assert!(near(tile, 16.0), "editing {editing}: {tile}");
    }
}

/// #4286: with the variants edited together, the matching flattened shape of another variant grows with the scaled one, and
/// the tiles it has itself once: whatever its size, from the same source or its own, which grows too or not.
#[test]
fn scaling_a_flattened_shape_scales_its_match_in_another_variant() {
    use figcraft_color::{ImageScaleMode, Paint, PaintKind, PatternPaint};
    let fills = ["image", "pattern", "image and pattern"].into_iter();
    // Beside a solid, the regions keep fills of their own.
    let kinds = fills.flat_map(|tiles| ["layer's", "region's", "only the match flattened"].map(|drawn| (tiles, drawn)));
    let sources = ["one", "one scaled", "two", "two, first scaled", "two, second scaled", "two, both scaled"];
    let kinds = kinds.flat_map(|kind| sources.map(|sources| (kind, sources)));
    // In a frame that is scaled, the match only gets its size once the frame's layout or constraints give it one.
    let in_frames = ["filling a frame", "filling nested frames", "in a hugging frame", "scale constraints", "stretch constraints"];
    let places = ["alone", "rounded", "in a group"].into_iter().chain(in_frames);
    let ways = places.flat_map(|place| [(2.0, false), (1.3, false), (2.0, true)].map(|way| (way, place)));
    let ways: Vec<_> = ways.flat_map(|way| [(way, 80), (way, 100)]).collect();
    let cases = kinds.flat_map(|kind| ways.iter().map(move |way| (kind, *way)));
    for (((tiles, drawn), sources), (((factor, by_dragging), place), match_width)) in cases {
        let case = format!("{tiles}, {drawn}, {sources}, {place}, by {factor}, dragged {by_dragging}, match {match_width} wide");
        let mut s = Session::new();
        let first = rect(&mut s, 500.0, 0.0, 8.0, 8.0);
        let second = if sources.starts_with("two") { rect(&mut s, 600.0, 0.0, 8.0, 8.0) } else { first };
        let layers = [(0, 80, first), (1000, match_width, second)].map(|(x, width, source)| {
            let image = Paint::image("picture", ImageScaleMode::Tile);
            let pattern = PaintKind::Pattern(PatternPaint { spacing: (3.0, 0.0), ..PatternPaint::new(source.0) });
            let pattern = Paint { kind: pattern, ..image.clone() };
            let paints = [("image", image), ("pattern", pattern)].into_iter().filter(|(name, _)| tiles.contains(name));
            let mut flattened = if drawn == "region's" { vec![rect(&mut s, f64::from(x), 50.0, 80.0, 30.0)] } else { vec![] };
            let shape = rect(&mut s, f64::from(x), 0.0, 80.0, 40.0);
            s.doc_mut().unwrap().get_mut(shape).unwrap().fills = paints.map(|(_, paint)| paint).collect();
            flattened.push(shape);
            let art = if x == 0 && drawn == "only the match flattened" {
                shape
            } else {
                id_of(&ex(&mut s, "vector.flatten", json!({"ids": flattened}))["id"]).unwrap()
            };
            ex(&mut s, "node.set", json!({"id": art, "props": {"name": "Art", "width": width}}));
            let frame = id_of(&ex(&mut s, "frame.create", json!({"x": x, "y": 0, "width": 200, "height": 200}))["id"]).unwrap();
            ex(&mut s, "node.reparent", json!({"ids": [art], "parent": frame}));
            let mut held = art;
            if place == "rounded" {
                ex(&mut s, "node.set", json!({"id": art, "props": {"cornerRadius": 5}}));
            } else if place == "in a group" {
                held = id_of(&ex(&mut s, "object.group", json!({"ids": [art]}))["id"]).unwrap();
                ex(&mut s, "node.set", json!({"id": held, "props": {"name": "Holder"}}));
            } else if in_frames.contains(&place) {
                let (layout, own) = match place {
                    "scale constraints" => (json!({"opacity": 1}), json!({"constraints": {"horizontal": "scale", "vertical": "scale"}})),
                    "stretch constraints" => (json!({"opacity": 1}), json!({"constraints": {"horizontal": "leftRight", "vertical": "topBottom"}})),
                    "in a hugging frame" => (json!({"layout": "horizontal", "sizingH": "hug", "sizingV": "hug"}), json!({"opacity": 1})),
                    _ => (json!({"layout": "horizontal"}), json!({"sizingH": "fill", "sizingV": "fill"})),
                };
                let height = s.doc().unwrap().node(art).unwrap().height;
                for name in ["Holder", "Outer holder"].into_iter().take(if place == "filling nested frames" { 2 } else { 1 }) {
                    let inside = held;
                    held = id_of(&ex(&mut s, "frame.create", json!({"x": x, "y": 0, "width": width, "height": height}))["id"]).unwrap();
                    ex(&mut s, "node.reparent", json!({"ids": [held], "parent": frame}));
                    ex(&mut s, "node.reparent", json!({"ids": [inside], "parent": held}));
                    ex(&mut s, "node.set", json!({"id": held, "props": {"name": name}}));
                    ex(&mut s, "node.set", json!({"id": held, "props": layout}));
                    ex(&mut s, "node.set", json!({"id": inside, "props": own}));
                }
            }
            (art, held, id_of(&ex(&mut s, "component.create", json!({"ids": [frame]}))["id"]).unwrap())
        });
        ex(&mut s, "component.combineVariants", json!({"ids": layers.map(|(.., variant)| variant)}));
        ex(&mut s, "component.multiEditVariants", json!({}));
        let scales_first = ["one scaled", "two, first scaled", "two, both scaled"].contains(&sources);
        let scales_second = ["one scaled", "two, second scaled", "two, both scaled"].contains(&sources);
        let mut scaled = vec![layers[0].1];
        scaled.extend(scales_first.then_some(first));
        scaled.extend((scales_second && second != first).then_some(second));
        let arts = layers.map(|(art, ..)| art);
        let is_vector = arts.map(|art| matches!(s.doc().unwrap().node(art).unwrap().kind, NodeKind::Vector { .. }));
        let before = [0, 1].map(|i| if is_vector[i] { tiles_of(&s, arts[i]) } else { Vec::new() });
        let size = |s: &Session, id: NodeId| s.doc().unwrap().node(id).map(|n| (n.width, n.height)).unwrap();
        let sizes = arts.map(|art| size(&s, art));
        if by_dragging {
            let r = s.doc().unwrap().bounds_of(&scaled).unwrap();
            ex(&mut s, "select.set", json!({"ids": scaled}));
            ex(&mut s, "tool.scale", json!({}));
            drag(&mut s, (r.x1, r.y1), (r.x1 + r.width() * (factor - 1.0), r.y1 + r.height() * (factor - 1.0)), false);
        } else {
            ex(&mut s, "transform.scale", json!({"ids": scaled, "factor": factor}));
        }
        let k = size(&s, arts[0]).0 / 80.0;
        assert!(k > 1.0 && (k - factor).abs() < 0.03, "{case}: {k} times");
        for (art, (width, height)) in arts.into_iter().zip(sizes) {
            let after = size(&s, art);
            assert!(near(after.0, k * width) && near(after.1, k * height), "{case}: {width} by {height} to {after:?}");
        }
        for i in [0, 1].into_iter().filter(|i| is_vector[*i]) {
            let after = tiles_of(&s, arts[i]);
            assert_eq!(after.len(), before[i].len(), "{case}");
            assert!(after.iter().zip(&before[i]).all(|(a, b)| near(*a, k * b)), "{case}, {i}: {:?} to {after:?}", before[i]);
        }
    }
}

/// #4286: with the variants edited together, the tiles of a match grow as much as it does: once when two scaled shapes have
/// the same match, and not when the match fills a frame that stays.
#[test]
fn the_tiles_of_a_match_grow_as_much_as_it_does() {
    use figcraft_color::{ImageScaleMode, Paint, PaintKind, PatternPaint};
    let grows = ["two selected", "a rounded point and a thick edge", "in a frame", "vector edited"].map(|case| (case, 2.0));
    let cases = grows.into_iter().chain([("filling a frame that stays", 1.0)]);
    for ((case, growth), beside_a_solid) in cases.flat_map(|case| [(case, false), (case, true)]) {
        let mut s = Session::new();
        let source = rect(&mut s, 0.0, 500.0, 8.0, 8.0);
        let layers = [0, 1000, 2000].map(|x| {
            // Beside a solid, the regions keep fills of their own.
            let mut shapes = if beside_a_solid { vec![rect(&mut s, f64::from(x), 50.0, 80.0, 30.0)] } else { vec![] };
            let shape = rect(&mut s, f64::from(x), 0.0, 80.0, 40.0);
            let image = Paint::image("picture", ImageScaleMode::Tile);
            let pattern = Paint { kind: PaintKind::Pattern(PatternPaint::new(source.0)), ..image.clone() };
            s.doc_mut().unwrap().get_mut(shape).unwrap().fills = vec![image, pattern];
            shapes.push(shape);
            let art = id_of(&ex(&mut s, "vector.flatten", json!({"ids": shapes}))["id"]).unwrap();
            if case == "a rounded point and a thick edge"
                && let NodeKind::Vector { network } = &mut s.doc_mut().unwrap().get_mut(art).unwrap().kind
            {
                network.vertices[0].radius = 4.0;
                network.segments[0].stroke = Some(figcraft_doc::SegmentStroke { weight: Some(6.0), color: None });
            }
            ex(&mut s, "node.set", json!({"id": art, "props": {"name": "Art"}}));
            let [inner, outer] =
                [100, 200].map(|size| id_of(&ex(&mut s, "frame.create", json!({"x": x, "y": 0, "width": size, "height": size}))["id"]).unwrap());
            ex(&mut s, "node.set", json!({"id": inner, "props": {"name": "Holder"}}));
            ex(&mut s, "node.reparent", json!({"ids": [art], "parent": inner}));
            ex(&mut s, "node.reparent", json!({"ids": [inner], "parent": outer}));
            if case == "filling a frame that stays" {
                ex(&mut s, "node.set", json!({"id": inner, "props": {"layout": "horizontal"}}));
                ex(&mut s, "node.set", json!({"id": art, "props": {"sizingH": "fill", "sizingV": "fill"}}));
            }
            (art, inner, id_of(&ex(&mut s, "component.create", json!({"ids": [outer]}))["id"]).unwrap())
        });
        ex(&mut s, "component.combineVariants", json!({"ids": layers.map(|(.., variant)| variant)}));
        ex(&mut s, "component.multiEditVariants", json!({}));
        let [first, second, matching] = layers.map(|(art, ..)| art);
        let look = |s: &Session| {
            let n = s.doc().unwrap().node(matching).unwrap();
            let NodeKind::Vector { network } = &n.kind else { panic!("not a vector") };
            let edge = network.segments[0].stroke.and_then(|stroke| stroke.weight).unwrap_or_default();
            [vec![n.width, n.height, network.vertices[0].radius, edge], tiles_of(s, matching)].concat()
        };
        let before = look(&s);
        let mut scaled = match case {
            "two selected" => vec![first, second],
            "in a frame" => vec![layers[0].1],
            _ => vec![first],
        };
        scaled.push(source);
        if case == "vector edited" {
            ex(&mut s, "vector.edit.begin", json!({"id": first}));
        }
        ex(&mut s, "transform.scale", json!({"ids": scaled, "factor": 2}));
        let after = look(&s);
        let grew = after.iter().zip(&before).all(|(a, b)| near(*a, growth * b));
        assert!(grew, "{case}, beside a solid {beside_a_solid}: {before:?} to {after:?}");
    }
}

/// #4286: beside a text, which ends on a whole pixel, a filling shape of a scaled frame doesn't grow by exactly the factor
/// along the row. Its tiles do, on both axes, and so do its match's.
#[test]
fn the_tiles_of_a_shape_beside_a_text_grow_evenly() {
    use figcraft_color::{ImageScaleMode, Paint, PaintKind, PatternPaint};
    let cases = ["i", "Tile", "A longer label"].into_iter().flat_map(|label| ["image and pattern", "pattern"].map(|tiles| (label, tiles)));
    let cases = cases.flat_map(|case| [(false, false), (true, false), (false, true), (true, true)].map(|way| (case, way)));
    let mut was_rounded = false;
    for ((label, tiles), (with_source, by_dragging)) in cases {
        let mut s = Session::new();
        let source = rect(&mut s, 0.0, 600.0, 8.0, 8.0);
        let layers = [(0, 301), (1000, 401)].map(|(x, width)| {
            let text = id_of(&ex(&mut s, "text.create", json!({"text": label, "x": x, "y": 0}))["id"]).unwrap();
            let shape = rect(&mut s, f64::from(x), 0.0, 80.0, 40.0);
            let image = Paint::image("picture", ImageScaleMode::Tile);
            let pattern = PaintKind::Pattern(PatternPaint { spacing: (3.0, 0.0), ..PatternPaint::new(source.0) });
            let pattern = Paint { kind: pattern, ..image.clone() };
            s.doc_mut().unwrap().get_mut(shape).unwrap().fills = if tiles == "pattern" { vec![pattern] } else { vec![image, pattern] };
            let art = id_of(&ex(&mut s, "vector.flatten", json!({"ids": [shape]}))["id"]).unwrap();
            let [row, frame] =
                [width, 500].map(|width| id_of(&ex(&mut s, "frame.create", json!({"x": x, "y": 0, "width": width, "height": 101}))["id"]).unwrap());
            for (layer, parent) in [(text, row), (art, row), (row, frame)] {
                ex(&mut s, "node.reparent", json!({"ids": [layer], "parent": parent}));
            }
            ex(&mut s, "node.set", json!({"id": row, "props": {"name": "Row", "layout": "horizontal"}}));
            ex(&mut s, "node.set", json!({"id": art, "props": {"name": "Art", "sizingH": "fill", "sizingV": "fill"}}));
            (art, row, id_of(&ex(&mut s, "component.create", json!({"ids": [frame]}))["id"]).unwrap())
        });
        ex(&mut s, "component.combineVariants", json!({"ids": layers.map(|(.., variant)| variant)}));
        ex(&mut s, "component.multiEditVariants", json!({}));
        let look = |s: &Session| layers.map(|(art, ..)| (s.doc().unwrap().node(art).unwrap().width, tiles_of(s, art)));
        let before = look(&s);
        let mut scaled = vec![layers[0].1];
        scaled.extend(with_source.then_some(source));
        if by_dragging {
            let r = s.doc().unwrap().bounds_of(&scaled).unwrap();
            ex(&mut s, "select.set", json!({"ids": scaled}));
            ex(&mut s, "tool.scale", json!({}));
            drag(&mut s, (r.x1, r.y1), (r.x1 + r.width() * 0.5, r.y1 + r.height() * 0.5), false);
        } else {
            ex(&mut s, "transform.scale", json!({"ids": scaled, "factor": 1.5}));
        }
        let k = s.doc().unwrap().node(layers[0].1).unwrap().width / 301.0;
        for (variant, (after, before)) in look(&s).into_iter().zip(before).enumerate() {
            was_rounded |= !near(after.0, k * before.0);
            // The grid's start moves with the side that the layout stretches.
            let is_start = |i: usize| [4, 5].contains(&(i % 7));
            let grew = after.1.iter().zip(&before.1).enumerate().all(|(i, (a, b))| is_start(i) || near(*a, k * b));
            let case = format!("{tiles} beside {label:?}, with its source {with_source}, dragged {by_dragging}, variant {variant}");
            assert!(grew, "{case}: {:?} to {:?} by {k}", before.1, after.1);
        }
    }
    assert!(was_rounded, "no text ended off the factor");
}

/// #4286: with the variants edited together, a match scales the radii, weights, shadows and spacing that it has itself, by the
/// same factor: a value it has for one corner, point, side or edge isn't lost to the scaled layer's.
#[test]
fn a_match_scales_the_lengths_it_has_itself() {
    use figcraft_doc::{EffectKind, SegmentStroke};
    let lengths = |s: &Session, id: NodeId| {
        let n = s.doc().unwrap().node(id).unwrap();
        let mut all = [&n.corners.radii[..], &n.stroke.dashes, &[n.stroke.weight]].concat();
        all.extend(n.stroke.sides.into_iter().flatten());
        all.extend(n.effects.iter().map(|effect| match &effect.kind {
            EffectKind::DropShadow(shadow) => shadow.radius,
            other => panic!("no shadow: {other:?}"),
        }));
        all.extend(n.layout.iter().flat_map(|layout| [&layout.padding[..], &[layout.gap]].concat()));
        all.extend(n.child_layout.max_w);
        if let NodeKind::Vector { network } = &n.kind {
            all.extend(network.vertices.iter().map(|v| v.radius));
            all.extend(network.segments.iter().filter_map(|edge| edge.stroke?.weight));
        }
        all
    };
    let kinds = ["rectangle", "vector", "frame"];
    let places = ["alone", "in a frame", "filling a frame", "itself filling a frame"];
    for (kind, place) in kinds.into_iter().flat_map(|kind| places.map(|place| (kind, place))) {
        let mut s = Session::new();
        // The match has other lengths, and no radius or weight in one place.
        let layers = [(0, 5.0, 5.0), (1000, 3.0, 0.0)].map(|(x, length, one)| {
            let frame_of =
                |s: &mut Session, w: i32, h: i32| id_of(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": w, "height": h}))["id"]).unwrap();
            let art = match kind {
                "frame" => frame_of(&mut s, 80, 40),
                _ => rect(&mut s, f64::from(x), 0.0, 80.0, 40.0),
            };
            let art = if kind == "vector" { id_of(&ex(&mut s, "vector.flatten", json!({"ids": [art]}))["id"]).unwrap() } else { art };
            ex(&mut s, "node.set", json!({"id": art, "props": {"name": "Art", "cornerRadius": length}}));
            ex(&mut s, "effect.add", json!({"ids": [art], "type": "dropShadow"}));
            if kind == "frame" {
                ex(&mut s, "node.set", json!({"id": art, "props": {"layout": "horizontal"}}));
            }
            let n = s.doc_mut().unwrap().get_mut(art).unwrap();
            (n.stroke.weight, n.stroke.dashes) = (length, vec![length, 2.0 * length]);
            n.child_layout.max_w = Some(100.0 + length);
            if let EffectKind::DropShadow(shadow) = &mut n.effects[0].kind {
                shadow.radius = length;
            }
            if let Some(layout) = &mut n.layout {
                (layout.padding, layout.gap) = ([one, length, length, length], length);
            }
            if let NodeKind::Vector { network } = &mut n.kind {
                network.vertices[0].radius = one;
                network.segments[0].stroke = Some(SegmentStroke { weight: Some(one + 1.0), color: None });
            } else {
                n.corners.radii[0] = one;
                n.stroke.sides = Some([one, length, length, length]);
            }
            let (holder, frame) = (frame_of(&mut s, 80, 40), frame_of(&mut s, 300, 300));
            ex(&mut s, "node.set", json!({"id": holder, "props": {"name": "Holder"}}));
            ex(&mut s, "node.reparent", json!({"ids": [art], "parent": holder}));
            ex(&mut s, "node.reparent", json!({"ids": [holder], "parent": frame}));
            if place.ends_with("filling a frame") {
                ex(&mut s, "node.set", json!({"id": holder, "props": {"layout": "horizontal"}}));
                ex(&mut s, "node.set", json!({"id": art, "props": {"sizingH": "fill", "sizingV": "fill"}}));
            }
            (art, holder, id_of(&ex(&mut s, "component.create", json!({"ids": [frame]}))["id"]).unwrap())
        });
        ex(&mut s, "component.combineVariants", json!({"ids": layers.map(|(.., variant)| variant)}));
        ex(&mut s, "component.multiEditVariants", json!({}));
        let before = layers.map(|(art, ..)| lengths(&s, art));
        let scaled = if ["alone", "itself filling a frame"].contains(&place) { layers[0].0 } else { layers[0].1 };
        ex(&mut s, "transform.scale", json!({"ids": [scaled], "factor": 2}));
        let after = layers.map(|(art, ..)| lengths(&s, art));
        for (variant, (after, before)) in after.iter().zip(&before).enumerate() {
            assert_eq!(after.len(), before.len(), "{kind}, {place}, variant {variant}");
            let grew = after.iter().zip(before).all(|(a, b)| near(*a, 2.0 * b));
            assert!(grew, "{kind}, {place}, variant {variant}: {before:?} to {after:?}");
        }
    }
}

/// #4286: with the variants edited together, a match ends up as if it had been scaled by itself: its sizes, what it draws and
/// lays out with, its variables (#2090: kept in an instance that scales) and the layers in it that match none.
#[test]
fn a_match_scales_as_it_would_by_itself() {
    let kinds = ["rectangle", "vector", "frame", "text"];
    let places = ["in a frame", "in an instance", "in a scaled instance", "in an instance in an instance", "in an instance, matching a frame"];
    let targets = ["the layer", "what holds it", "the variant's child"];
    for case in 0..kinds.len() * places.len() * targets.len() * 8 {
        let mut rest = case;
        let mut next = |of: usize| {
            let i = rest % of;
            rest /= of;
            i
        };
        let (kind, place, target) = (kinds[next(kinds.len())], places[next(places.len())], next(targets.len()));
        let (is_bound, is_scaled_layer_bound, by_dragging) = (next(2) == 1, next(2) == 1, next(2) == 1);
        // The match after scaling the other variant with both edited together, then after scaling the match alone.
        let [together, alone] = [true, false].map(|together| {
            let mut s = Session::new();
            ex(&mut s, "variable.createCollection", json!({"name": "Theme"}));
            for (name, value) in [("Round", 4), ("Zero", 0), ("Type", 10)] {
                ex(&mut s, "variable.create", json!({"collection": "Theme", "name": name, "type": "number", "value": value}));
            }
            let new = |s: &mut Session, cmd: &str, p: Value| id_of(&ex(s, cmd, p)["id"]).unwrap();
            let frame_of = |s: &mut Session, x: i32, w: i32| new(s, "frame.create", json!({"x": x, "y": 0, "width": w, "height": w}));
            let wrap = |s: &mut Session, layer: NodeId, x: i32, w: i32, name: &str| {
                let frame = frame_of(s, x, w);
                ex(s, "node.set", json!({"id": frame, "props": {"name": name}}));
                ex(s, "node.reparent", json!({"ids": [layer], "parent": frame}));
                frame
            };
            let art = match kind {
                "frame" => frame_of(&mut s, 5010, 40),
                "text" => new(&mut s, "text.create", json!({"text": "Hello", "x": 5010, "y": 0})),
                _ => rect(&mut s, 5010.0, 0.0, 40.0, 40.0),
            };
            let art = if kind == "vector" { new(&mut s, "vector.flatten", json!({"ids": [art]})) } else { art };
            ex(&mut s, "node.set", json!({"id": art, "props": {"name": "Art"}}));
            if kind == "frame" {
                ex(&mut s, "node.set", json!({"id": art, "props": {"layout": "horizontal"}}));
            }
            let icon = wrap(&mut s, art, 5000, 60, "Icon");
            let extra = rect(&mut s, 5000.0, 45.0, 10.0, 10.0);
            ex(&mut s, "node.set", json!({"id": extra, "props": {"name": "Extra", "cornerRadius": 3, "strokes": ["#000000"]}}));
            ex(&mut s, "node.reparent", json!({"ids": [extra], "parent": icon}));
            let mut held = new(&mut s, "component.create", json!({"ids": [icon]}));
            if place == "in an instance in an instance" {
                let inner = new(&mut s, "instance.create", json!({"component": held, "x": 6000, "y": 0}));
                let outer = wrap(&mut s, inner, 6000, 80, "Outer");
                held = new(&mut s, "component.create", json!({"ids": [outer]}));
            }
            let layers = [0, 1000].map(|x| {
                let held = new(&mut s, "instance.create", json!({"component": held, "x": x, "y": 0}));
                let named = |s: &Session, name: &str| {
                    let doc = s.doc().unwrap();
                    doc.subtree(held).into_iter().find(|i| doc.node(*i).unwrap().name == name).unwrap()
                };
                if place == "in a frame" || (place.ends_with("a frame") && x == 0) {
                    ex(&mut s, "component.detach", json!({"ids": [held]}));
                    let extra = named(&s, "Extra");
                    ex(&mut s, "edit.delete", json!({"ids": [extra]}));
                } else if place == "in a scaled instance" && x > 0 {
                    ex(&mut s, "transform.scale", json!({"ids": [held], "factor": 1.5}));
                }
                ex(&mut s, "node.set", json!({"id": held, "props": {"name": "Held"}}));
                let holder = wrap(&mut s, held, x, 100, "Holder");
                let variant = wrap(&mut s, holder, x, 500, "Variant");
                (named(&s, "Art"), held, holder, new(&mut s, "component.create", json!({"ids": [variant]})))
            });
            for (i, (art, ..)) in layers.iter().enumerate() {
                let props = json!({"strokes": ["#000000"], "strokeWeight": 1 + i, "minWidth": 2 + i, "cornerRadius": 5 * i});
                ex(&mut s, "node.set", json!({"id": art, "props": props}));
                if i > 0 {
                    ex(&mut s, "effect.add", json!({"ids": [art], "type": "dropShadow"}));
                    if kind == "text" {
                        ex(
                            &mut s,
                            "node.set",
                            json!({"id": art, "props": {"fontSize": 14, "letterSpacing": 3, "lineHeight": 30, "paragraphSpacing": 10}}),
                        );
                        ex(&mut s, "text.style", json!({"id": art, "start": 0, "end": 2, "fontSize": 30}));
                    } else {
                        ex(&mut s, "node.set", json!({"id": art, "props": {"width": 50}}));
                    }
                }
                if [is_scaled_layer_bound, is_bound][i] {
                    let fields: &[(&str, &str)] = match kind {
                        "text" => &[("strokeWeight", "Round"), ("fontSize", "Type"), ("paragraphSpacing", "Zero")],
                        "frame" => &[("cornerRadius", "Round"), ("gap", "Round"), ("paddingLeft", "Zero")],
                        _ => &[("cornerRadius", "Round"), ("minWidth", "Zero")],
                    };
                    for (field, variable) in fields {
                        ex(&mut s, "variable.bind", json!({"ids": [art], "field": field, "variable": variable}));
                    }
                }
            }
            ex(&mut s, "component.combineVariants", json!({"ids": layers.map(|(.., variant)| variant)}));
            if together {
                ex(&mut s, "component.multiEditVariants", json!({}));
            }
            let (art, held, holder, _) = layers[usize::from(!together)];
            let scaled = [art, held, holder][target];
            let r = bounds(&s, scaled);
            if by_dragging && !(kind == "text" && target == 0) {
                ex(&mut s, "select.set", json!({"ids": [scaled]}));
                ex(&mut s, "tool.scale", json!({}));
                drag(&mut s, (r.x1, r.y1), (r.x1 + r.width(), r.y1 + r.height()), false);
            } else {
                // Away from the pivot, which a layer in an instance can't.
                let away = if target == 0 && place != "in a frame" { 0.0 } else { 7.0 };
                ex(&mut s, "transform.scale", json!({"ids": [scaled], "factor": 2, "cx": r.x0 - away, "cy": r.y0}));
            }
            let look = |s: &Session| {
                let doc = s.doc().unwrap();
                let nodes = doc.subtree(layers[1].2).into_iter().map(|id| doc.node(id).unwrap().clone());
                // A document's own ids are random.
                nodes.map(|n| figcraft_doc::Node { guid: Default::default(), ..n }).collect::<Vec<_>>()
            };
            let scaled = look(&s);
            for (name, value) in [("Round", 6), ("Zero", 3), ("Type", 12)] {
                ex(&mut s, "variable.set", json!({"variable": name, "value": value}));
            }
            (scaled, look(&s))
        });
        let case = format!("{kind} {place}, {} scaled, bound {is_scaled_layer_bound}/{is_bound}, dragged {by_dragging}", targets[target]);
        assert_eq!(together.0, alone.0, "{case}");
        assert_eq!(together.1, alone.1, "{case}, once the variables have other values");
    }
}

/// #4286: with the variants edited together and any layers of them selected, the command and a drag do the same: each selected
/// layer and each match grows once, also one that holds a selected layer or is in one, a selected layer goes where the pivot
/// puts it, and the layers of an instance that scales keep their variables.
#[test]
fn layers_scaled_in_several_variants_and_their_matches_grow_once() {
    const ORDERS: [[usize; 3]; 6] = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
    let names = ["Outer", "Art", "Inner"];
    for case in 0..3 * 64 {
        // The variants whose Outer is an instance, and the layer picked in each variant, if one is.
        let has_instance = [[false; 3], [true; 3], [false, true, false]][case / 64];
        let picked = [case % 4, case / 4 % 4, case / 16 % 4].map(|name| (name < 3).then_some(name));
        let is_scaled = [0, 1, 2].map(|name| picked.contains(&Some(0)) || picked.contains(&Some(name)));
        let is_in_an_instance = |variant: usize| has_instance[variant] && picked[variant].is_some_and(|name| name > 0);
        let count = picked.iter().flatten().count();
        // A layer in an instance can't move there by itself.
        if count == 0 || (count > 1 && !is_scaled[0] && (0..3).any(is_in_an_instance)) {
            continue;
        }
        let scale_selected = |order: &[usize], by_dragging: bool| {
            let mut s = Session::new();
            ex(&mut s, "variable.createCollection", json!({"name": "Theme"}));
            ex(&mut s, "variable.create", json!({"collection": "Theme", "name": "Round", "type": "number", "value": 4}));
            let new = |s: &mut Session, cmd: &str, p: Value| id_of(&ex(s, cmd, p)["id"]).unwrap();
            let main = new(&mut s, "frame.create", json!({"x": 5000, "y": 0, "width": 100, "height": 100}));
            for (dx, name) in [(10, "Art"), (50, "Inner")] {
                let layer = rect(&mut s, f64::from(5000 + dx), 10.0, 20.0, 20.0);
                ex(&mut s, "node.reparent", json!({"ids": [layer], "parent": main}));
                ex(&mut s, "node.set", json!({"id": layer, "props": {"name": name}}));
            }
            let main = new(&mut s, "component.create", json!({"ids": [main]}));
            let variants = [0, 1, 2].map(|i| {
                let outer = new(&mut s, "instance.create", json!({"component": main, "x": 1000 * i, "y": 0}));
                ex(&mut s, "node.set", json!({"id": outer, "props": {"name": "Outer"}}));
                if !has_instance[i] {
                    ex(&mut s, "component.detach", json!({"ids": [outer]}));
                }
                let children = s.doc().unwrap().node(outer).unwrap().children.clone();
                let layers = [outer, children[0], children[1]];
                ex(&mut s, "variable.bind", json!({"ids": layers, "field": "cornerRadius", "variable": "Round"}));
                let variant = new(&mut s, "frame.create", json!({"x": 1000 * i, "y": 0, "width": 500, "height": 500}));
                ex(&mut s, "node.reparent", json!({"ids": [outer], "parent": variant}));
                (layers, new(&mut s, "component.create", json!({"ids": [variant]})))
            });
            let set = new(&mut s, "component.combineVariants", json!({"ids": variants.map(|(_, variant)| variant)}));
            // The first variant of the set isn't the one made first.
            s.doc_mut().unwrap().get_mut(set).unwrap().children.reverse();
            ex(&mut s, "component.multiEditVariants", json!({}));
            let layers = variants.map(|(layers, _)| layers);
            let look = |s: &Session| {
                let look = |id: NodeId| (bounds(s, id), s.doc().unwrap().node(id).unwrap().corners.radii[0]);
                layers.map(|layers| layers.map(look))
            };
            let before = look(&s);
            let scaled: Vec<NodeId> = order.iter().filter_map(|variant| Some(layers[*variant][picked[*variant]?])).collect();
            let r = s.doc().unwrap().bounds_of(&scaled).unwrap();
            if by_dragging {
                ex(&mut s, "select.set", json!({"ids": scaled}));
                ex(&mut s, "tool.scale", json!({}));
                drag(&mut s, (r.x1, r.y1), (r.x1 + r.width(), r.y1 + r.height()), false);
            } else {
                ex(&mut s, "transform.scale", json!({"ids": scaled, "factor": 2}));
            }
            let after = look(&s);
            ex(&mut s, "variable.set", json!({"variable": "Round", "value": 6}));
            let later = look(&s);
            for (variant, name) in (0..3).flat_map(|variant| (0..3).map(move |name| (variant, name))) {
                let label = format!(
                    "{} of variant {variant}, {picked:?} picked in the order {order:?}, instances {has_instance:?}, dragged {by_dragging}",
                    names[name]
                );
                let [(old, _), (new, radius), (_, later)] = [before, after, later].map(|look| look[variant][name]);
                let k = if is_scaled[name] { 2.0 } else { 1.0 };
                assert!(near(new.width(), k * old.width()) && near(radius, k * 4.0), "{label}: {old:?} to {new:?}, radius {radius}");
                let keeps_its_variable = !is_scaled[name] || (has_instance[variant] && is_scaled[0]);
                assert!(near(later, if keeps_its_variable { k * 6.0 } else { 8.0 }), "{label}: radius {later} once the variable is 6");
                if picked[variant] == Some(name) && !is_in_an_instance(variant) {
                    let about_pivot = [(r.x0, old.x0), (r.y0, old.y0), (r.x0, old.x1), (r.y0, old.y1)].map(|(pivot, at)| pivot + 2.0 * (at - pivot));
                    assert_rect(new, about_pivot);
                }
            }
            // An Outer that only matches moves as the picked one in the first variant.
            if let Some(first) = (0..3).rev().find(|variant| picked[*variant] == Some(0)) {
                let moved_by = |variant: usize| after[variant][0].0.x0 - before[variant][0].0.x0;
                assert!(
                    (0..3).filter(|v| picked[*v] != Some(0)).all(|v| near(moved_by(v), moved_by(first))),
                    "{picked:?} picked in the order {order:?}"
                );
            }
            after
        };
        let mut orders = ORDERS.map(|order| order.into_iter().filter(|variant| picked[*variant].is_some()).collect::<Vec<_>>());
        orders.sort();
        let results: Vec<_> =
            orders.chunk_by(Vec::eq).flat_map(|same| [false, true].map(|by_dragging| scale_selected(&same[0], by_dragging))).collect();
        for ((a, _), (b, _)) in results.iter().flat_map(|result| result.iter().flatten().zip(results[0].iter().flatten())) {
            assert_rect(*a, [b.x0, b.y0, b.x1, b.y1]);
        }
    }
}

/// #4286: the fixed tracks of a grid in an instance scale with the instance, also after its main changes. In an instance that
/// doesn't scale they stay, and don't keep the grid or the layer it matches from scaling.
#[test]
fn the_tracks_of_a_grid_in_an_instance_scale_with_the_instance() {
    let cases = ["frame", "instance", "grid"].map(|target| [(target, false), (target, true)]);
    for (target, by_dragging) in cases.concat() {
        let mut s = Session::new();
        let [art, outer] = [40, 90].map(|size| {
            let frame = json!({"x": 5000, "y": 0, "width": size, "height": size, "name": if size == 40 { "Art" } else { "Outer" }});
            id_of(&ex(&mut s, "frame.create", frame)["id"]).unwrap()
        });
        ex(&mut s, "node.set", json!({"id": art, "props": {"layout": "grid", "columnTracks": [10, 10], "gap": 4, "cornerRadius": 4}}));
        ex(&mut s, "node.reparent", json!({"ids": [art], "parent": outer}));
        let main = id_of(&ex(&mut s, "component.create", json!({"ids": [outer]}))["id"]).unwrap();
        let layers = [0, 1000].map(|x| {
            let outer = id_of(&ex(&mut s, "instance.create", json!({"component": main, "x": x, "y": 0}))["id"]).unwrap();
            if x == 0 {
                ex(&mut s, "component.detach", json!({"ids": [outer]}));
            }
            let variant = id_of(&ex(&mut s, "frame.create", json!({"x": x, "y": 0, "width": 500, "height": 500}))["id"]).unwrap();
            ex(&mut s, "node.reparent", json!({"ids": [outer], "parent": variant}));
            let art = s.doc().unwrap().node(outer).unwrap().children[0];
            ([outer, art], id_of(&ex(&mut s, "component.create", json!({"ids": [variant]}))["id"]).unwrap())
        });
        ex(&mut s, "component.combineVariants", json!({"ids": layers.map(|(_, variant)| variant)}));
        ex(&mut s, "component.multiEditVariants", json!({}));
        let look = |s: &Session, art: NodeId| {
            let n = s.doc().unwrap().node(art).unwrap();
            let layout = n.layout.as_ref().unwrap();
            ([n.width, n.corners.radii[0], layout.gap], layout.column_tracks[0].value)
        };
        let [[frame, grid], [instance, _]] = layers.map(|(ids, _)| ids);
        let scaled = match target {
            "frame" => frame,
            "instance" => instance,
            _ => grid,
        };
        let (r, before) = (bounds(&s, scaled), look(&s, layers[1].0[1]));
        if by_dragging {
            ex(&mut s, "select.set", json!({"ids": [scaled]}));
            ex(&mut s, "tool.scale", json!({}));
            drag(&mut s, (r.x1, r.y1), (r.x1 + r.width(), r.y1 + r.height()), false);
        } else {
            ex(&mut s, "transform.scale", json!({"ids": [scaled], "factor": 2}));
        }
        let lengths = before.0.map(|length| 2.0 * length);
        let track = if target == "grid" { before.1 } else { 2.0 * before.1 };
        let case = format!("{target}, dragged {by_dragging}");
        assert_eq!(look(&s, layers[0].0[1]), (lengths, 2.0 * before.1), "{case}: the frame's");
        assert_eq!(look(&s, layers[1].0[1]), (lengths, track), "{case}: the instance's");
        ex(&mut s, "component.multiEditVariants", json!({}));
        let added = rect(&mut s, 5050.0, 60.0, 5.0, 5.0);
        ex(&mut s, "node.reparent", json!({"ids": [added], "parent": main}));
        assert_eq!(s.doc().unwrap().node(instance).unwrap().children.len(), 2, "{case}: the main changed");
        assert_eq!(look(&s, layers[1].0[1]), (lengths, track), "{case}: after its main changed");
    }
}

/// #4286: a layer that fills its frame gets its size from that, scaled itself or with it, so its tiles only grow as much as
/// the frame lets it, evenly; its match in another variant the same.
#[test]
fn the_tiles_of_a_filling_shape_grow_as_much_as_it_does() {
    use figcraft_color::{ImageScaleMode, Paint};
    let fills = [("both sides", json!({"sizingH": "fill", "sizingV": "fill"})), ("one side", json!({"sizingH": "fill"}))];
    let shapes = ["plain", "flattened", "flattened beside a solid", "flattened beside a turned one"];
    let cases = fills.iter().flat_map(|fill| shapes.map(|shape| (fill, shape)));
    let cases = cases.flat_map(|(fill, shape)| [(fill, shape, "alone"), (fill, shape, "in a filling frame")]);
    let cases = cases.flat_map(|case| [(true, 2.0), (true, 0.5), (false, 2.0), (false, 0.5)].map(|way| (case, way)));
    for (((sides, sizing), drawn, place), (scales_itself, factor)) in cases {
        let mut s = Session::new();
        let layers = [(0, 200), (1000, 300)].map(|(x, width)| {
            let mut parts = if drawn.contains("beside") { vec![rect(&mut s, f64::from(x), 50.0, 80.0, 30.0)] } else { vec![] };
            let shape = rect(&mut s, f64::from(x), 0.0, 80.0, 40.0);
            s.doc_mut().unwrap().get_mut(shape).unwrap().fills = vec![Paint::image("picture", ImageScaleMode::Tile)];
            if drawn.ends_with("turned one") {
                ex(&mut s, "node.set", json!({"id": shape, "props": {"rotation": 30}}));
            }
            parts.push(shape);
            let art = if drawn == "plain" { shape } else { id_of(&ex(&mut s, "vector.flatten", json!({"ids": parts}))["id"]).unwrap() };
            ex(&mut s, "node.set", json!({"id": art, "props": {"name": "Art"}}));
            let [holder, frame] = [width, 500].map(|size| {
                let frame = json!({"x": x, "y": 0, "width": size, "height": size});
                id_of(&ex(&mut s, "frame.create", frame)["id"]).unwrap()
            });
            ex(&mut s, "node.set", json!({"id": holder, "props": {"name": "Holder"}}));
            let mut filling = art;
            if place == "in a filling frame" {
                let n = s.doc().unwrap().node(art).unwrap();
                let frame = json!({"x": x, "y": 0, "width": n.width, "height": n.height});
                filling = id_of(&ex(&mut s, "frame.create", frame)["id"]).unwrap();
                ex(&mut s, "node.reparent", json!({"ids": [art], "parent": filling}));
                ex(&mut s, "node.set", json!({"id": filling, "props": {"name": "Box", "layout": "horizontal"}}));
            }
            ex(&mut s, "node.reparent", json!({"ids": [filling], "parent": holder}));
            ex(&mut s, "node.reparent", json!({"ids": [holder], "parent": frame}));
            ex(&mut s, "node.set", json!({"id": holder, "props": {"layout": "horizontal"}}));
            for layer in [filling, art] {
                ex(&mut s, "node.set", json!({"id": layer, "props": sizing}));
            }
            (art, filling, holder, id_of(&ex(&mut s, "component.create", json!({"ids": [frame]}))["id"]).unwrap())
        });
        ex(&mut s, "component.combineVariants", json!({"ids": layers.map(|(.., variant)| variant)}));
        ex(&mut s, "component.multiEditVariants", json!({}));
        let look = |s: &Session| {
            layers.map(|(art, ..)| {
                let n = s.doc().unwrap().node(art).unwrap();
                ((n.width, n.height), tiles_of(s, art))
            })
        };
        let before = look(&s);
        let scaled = if scales_itself { layers[0].1 } else { layers[0].2 };
        ex(&mut s, "transform.scale", json!({"ids": [scaled], "factor": factor}));
        let after = look(&s);
        let stays = scales_itself && *sides == "both sides";
        assert_eq!(after[0].0 == before[0].0, stays, "{sides}, itself {scales_itself}");
        for (variant, (after, before)) in after.into_iter().zip(before).enumerate() {
            let sides_grew = [after.0.0 / before.0.0, after.0.1 / before.0.1];
            let growth = f64::clamp(factor, sides_grew[0].min(sides_grew[1]), sides_grew[0].max(sides_grew[1]));
            // The layout moves the grid's start with a side that it stretches.
            let axes = |tiles: &[f64]| tiles[..4].to_vec();
            let grew = axes(&after.1).iter().zip(axes(&before.1)).all(|(a, b)| near(*a, growth * b));
            let case = format!("{drawn} filling {sides}, {place}, by {factor}, itself {scales_itself}, variant {variant}");
            assert!(grew, "{case}: {sides_grew:?}, {:?} to {:?}", before.1, after.1);
        }
    }
}

/// #4286: a matching text's tiles, and those its characters have of their own, grow with its characters, whose box is only
/// laid out after the edit.
#[test]
fn the_tiles_of_a_matching_text_grow_with_it() {
    use figcraft_color::{ImageScaleMode, Paint, PaintKind};
    let tiled = |scale: f64| {
        let mut image = Paint::image("picture", ImageScaleMode::Tile);
        if let PaintKind::Image(img) = &mut image.kind {
            img.scale = scale;
        }
        vec![image]
    };
    // The width of a text, and of its styles the font size and the scale of the image.
    let look = |s: &Session, id: NodeId| {
        let n = s.doc().unwrap().node(id).unwrap();
        let text = n.kind.text().unwrap();
        let own = &text.runs[0].style;
        let styles = [(text.style.font_size, &n.fills), (own.font_size, own.fills.as_ref().unwrap())];
        let styles = styles.map(|(size, paints)| match &paints[0].kind {
            PaintKind::Image(img) => (size, img.scale),
            other => panic!("no image: {other:?}"),
        });
        (n.width, styles)
    };
    for own_size in [20, 40] {
        let mut s = Session::new();
        let layers = [(0, 0.5), (1000, 0.25)].map(|(x, own)| {
            let frame = id_of(&ex(&mut s, "frame.create", json!({"x": x, "y": 0, "width": 200, "height": 200}))["id"]).unwrap();
            let text = id_of(&ex(&mut s, "text.create", json!({"text": "Tiles", "x": x, "y": 0}))["id"]).unwrap();
            ex(&mut s, "node.set", json!({"id": text, "props": {"fontSize": 20}}));
            s.doc_mut().unwrap().get_mut(text).unwrap().fills = tiled(1.0);
            ex(&mut s, "text.style", json!({"id": text, "start": 0, "end": 3, "fontSize": own_size, "textFills": ["#0000FF"]}));
            if let NodeKind::Text(t) = &mut s.doc_mut().unwrap().get_mut(text).unwrap().kind {
                t.runs[0].style.fills = Some(tiled(own));
            }
            ex(&mut s, "node.reparent", json!({"ids": [text], "parent": frame}));
            (text, id_of(&ex(&mut s, "component.create", json!({"ids": [frame]}))["id"]).unwrap())
        });
        ex(&mut s, "component.combineVariants", json!({"ids": layers.map(|(_, variant)| variant)}));
        ex(&mut s, "component.multiEditVariants", json!({}));
        let texts = layers.map(|(text, _)| text);
        let before = texts.map(|text| look(&s, text));
        ex(&mut s, "transform.scale", json!({"ids": [texts[0]], "factor": 2}));
        let after = texts.map(|text| look(&s, text));
        assert!(near(after[0].1[1].1, 2.0 * before[0].1[1].1), "{own_size}: the scaled text's own tiles");
        assert!(near(after[1].1[0].1, 2.0 * before[1].1[0].1), "{own_size}: the match's tiles");
        for (after, before) in after.iter().zip(&before).flat_map(|(a, b)| a.1.iter().zip(&b.1)) {
            assert!(near(after.1 / before.1, after.0 / before.0), "characters of {own_size}: {before:?} to {after:?}");
        }
    }
}
