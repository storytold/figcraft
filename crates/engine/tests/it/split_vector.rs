//! Split vector: a vector of separate pieces becomes a layer per piece that draws the same, in one
//! undo step; a vector of one piece and other layers are refused.

use figcraft_doc::{Document, NodeId, NodeKind};
use figcraft_engine::{EngineError, Session};
use figcraft_render::{Options, View, render_view};
use serde_json::{Value, json};

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap()
}

fn id(v: &Value) -> NodeId {
    NodeId(v.as_u64().unwrap())
}

fn rectangle(s: &mut Session, x: f64) -> NodeId {
    id(&run(
        s,
        "shape.rectangle",
        json!({"x": x, "y": 40, "width": 40, "height": 60, "props": {"fill": "#FF0000", "stroke": "#0000FF", "strokeWeight": 4}}),
    )["id"])
}

fn pixels(doc: &Document) -> Vec<u8> {
    render_view(doc, doc.first_page().unwrap(), &View { origin: (0.0, 0.0), scale: 1.0, width: 220, height: 160 }, &Options::default())
        .unwrap()
        .data()
        .to_vec()
}

/// Two rectangles flattened into one vector of two pieces, turned so the pieces' boxes aren't
/// lined up with the page.
fn two_piece_vector(s: &mut Session) -> NodeId {
    let (a, b) = (rectangle(s, 30.0), rectangle(s, 130.0));
    let v = id(&run(s, "vector.flatten", json!({"ids": [a, b]}))["id"]);
    run(s, "node.set", json!({"ids": [v], "props": {"rotation": 20}}));
    v
}

#[test]
fn split_draws_the_same_with_a_layer_per_piece_in_one_undo_step() {
    let mut s = Session::new();
    let v = two_piece_vector(&mut s);
    let before = s.doc().unwrap().clone();
    let original = before.node(v).unwrap().clone();
    let depth = s.undo_depth();

    let out = run(&mut s, "vector.split", json!({"ids": [v]}));
    let ids: Vec<NodeId> = out["ids"].as_array().unwrap().iter().map(id).collect();
    assert_eq!(ids.len(), 2);
    assert_eq!(s.selection(), ids);
    let doc = s.doc().unwrap();
    assert!(doc.node(v).is_none(), "the original is replaced");
    for piece in &ids {
        let n = doc.node(*piece).unwrap();
        assert!(matches!(n.kind, NodeKind::Vector { .. }));
        assert_eq!(n.parent, original.parent);
        assert!(n.width < original.width, "each piece's box fits its own part");
        assert_eq!((&n.fills, &n.strokes, &n.name), (&original.fills, &original.strokes, &original.name));
    }
    // Rendering is compared loosely: the pieces' edges may land a hair apart in anti-aliasing.
    let (after, expected) = (pixels(doc), pixels(&before));
    let changed = after.iter().zip(&expected).filter(|(a, b)| a.abs_diff(**b) > 8).count();
    assert!(changed * 1000 < expected.len(), "the pieces draw as the vector did ({changed} channels changed)");

    assert_eq!(s.undo_depth(), (depth.0 + 1, 0));
    run(&mut s, "edit.undo", json!({}));
    let doc = s.doc().unwrap();
    assert!(doc.node(v).is_some() && ids.iter().all(|i| doc.node(*i).is_none()));
}

/// A PNG that changes colour across its width and height, base64 for `image.place`.
fn varied_png() -> String {
    use base64::Engine as _;
    let img = image::RgbImage::from_fn(32, 16, |x, y| image::Rgb([x as u8 * 8, y as u8 * 16, 90]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    base64::engine::general_purpose::STANDARD.encode(out)
}

#[test]
fn gradient_and_image_fills_stay_where_they_were() {
    let mut failures = Vec::new();
    for fill in ["gradient", "image"] {
        let mut s = Session::new();
        // Path data gives one region and no paint frame: the fill spans the whole layer's box.
        let props = if fill == "gradient" {
            // Corner to corner, so a gradient started over on each piece shows across and down.
            json!({"fills": [{"type": "linearGradient", "stops": ["#FF0000", "#0000FF"], "from": [0, 0], "to": [1, 1]}]})
        } else {
            json!({"fill": "#FFFFFF"})
        };
        let v = id(&run(&mut s, "vector.create", json!({"path": "M0 0H60V80H0Z M100 0H160V80H100Z", "x": 30, "y": 40, "props": props}))["id"]);
        if fill == "image" {
            run(&mut s, "image.place", json!({"data": varied_png(), "target": v, "mode": "fill"}));
        }
        let expected = pixels(s.doc().unwrap());
        let out = run(&mut s, "vector.split", json!({"ids": [v]}));
        assert_eq!(out["ids"].as_array().unwrap().len(), 2, "{fill}");
        let after = pixels(s.doc().unwrap());
        let changed = after.iter().zip(&expected).filter(|(a, b)| a.abs_diff(**b) > 8).count();
        if changed * 1000 >= expected.len() {
            failures.push(format!("{fill}: {changed} channels changed"));
        }
    }
    assert!(failures.is_empty(), "the fill moved when the pieces' boxes were fitted: {failures:?}");
}

#[test]
fn pieces_in_an_auto_layout_frame_keep_their_places() {
    const SIDE_BY_SIDE: &str = "M0 0H30V40H0Z M60 0H90V40H60Z";
    // Turned, pieces on a diagonal have a smaller box together than the vector had.
    const DIAGONAL: &str = "M0 0H30V30H0Z M60 60H90V90H60Z";
    // (case, path, layout direction, the vector's props once in the frame)
    let cases = [
        ("fixed", SIDE_BY_SIDE, "horizontal", json!({})),
        ("rotated", SIDE_BY_SIDE, "horizontal", json!({"rotation": 20})),
        ("rotated diagonal", DIAGONAL, "horizontal", json!({"rotation": 45})),
        ("fill", SIDE_BY_SIDE, "horizontal", json!({"layoutSizingHorizontal": "FILL"})),
        // Locked proportions make a filling layer's height follow its width.
        ("locked fill", SIDE_BY_SIDE, "horizontal", json!({"layoutSizingHorizontal": "FILL", "constrainProportions": true})),
        // A hidden layer takes no room, so its neighbours sit where it would be.
        ("hidden", SIDE_BY_SIDE, "horizontal", json!({"visible": false})),
        ("grid cell", SIDE_BY_SIDE, "grid", json!({"gridColumn": 2, "gridRow": 1, "gridAlignH": "max"})),
    ];
    let mut failures = Vec::new();
    for (case, path, direction, props) in cases {
        let fill = case.ends_with("fill");
        let mut s = Session::new();
        let v = id(&run(&mut s, "vector.create", json!({"path": path, "x": 20, "y": 20, "props": {"fill": "#FF0000"}}))["id"]);
        let (a, b) = (rectangle(&mut s, 150.0), rectangle(&mut s, 200.0));
        run(&mut s, "layout.add", json!({"ids": [v, a, b], "direction": direction}));
        let frame = s.doc().unwrap().node(v).unwrap().parent.unwrap();
        if fill {
            // Room to fill: the frame wider than its layers.
            run(&mut s, "node.set", json!({"ids": [frame], "props": {"layoutSizingHorizontal": "FIXED", "width": 360}}));
        }
        if props.as_object().is_some_and(|p| !p.is_empty()) {
            run(&mut s, "node.set", json!({"ids": [v], "props": props}));
        }
        if fill {
            assert!(s.doc().unwrap().node(v).unwrap().width > 100.0, "the vector fills the frame's spare room");
        }
        // A filling layer shows its sizing when the frame changes size: the frame is narrowed both
        // before the split (then undone) and after it.
        let narrow = |s: &mut Session| {
            if fill {
                run(s, "node.set", json!({"ids": [frame], "props": {"width": 300}}));
            }
        };
        narrow(&mut s);
        let expected = pixels(s.doc().unwrap());
        if fill {
            run(&mut s, "edit.undo", json!({}));
        }
        let out = run(&mut s, "vector.split", json!({"ids": [v]}));
        assert_eq!(out["ids"].as_array().unwrap().len(), 2, "{case}");
        narrow(&mut s);
        let after = pixels(s.doc().unwrap());
        let changed = after.iter().zip(&expected).filter(|(a, b)| a.abs_diff(**b) > 8).count();
        if changed * 1000 >= expected.len() {
            failures.push(format!("{case}: {changed} channels changed"));
        }
    }
    assert!(failures.is_empty(), "the frame moved the pieces or its other layers: {failures:?}");
}

#[test]
fn nothing_to_split_is_refused_and_changes_nothing() {
    let mut s = Session::new();
    let rect = rectangle(&mut s, 30.0);
    let other = rectangle(&mut s, 130.0);
    let single = id(&run(&mut s, "vector.flatten", json!({"ids": [other]}))["id"]);
    let depth = s.undo_depth();
    for ids in [vec![rect], vec![single], vec![rect, single]] {
        let err = s.execute("vector.split", &json!({"ids": ids})).unwrap_err();
        assert!(matches!(err, EngineError::Disabled(..)), "{err}");
    }
    assert!(s.execute("vector.split", &json!({"ids": []})).is_err(), "an empty selection is refused");
    assert_eq!(s.undo_depth(), depth);
    assert!(s.doc().unwrap().node(rect).is_some() && s.doc().unwrap().node(single).is_some());
}

/// #4289: a shape with holes becomes the solid shape with each hole as a shape on top, for every
/// selected vector and in an auto layout frame too, in one undo step.
#[test]
fn a_shape_with_holes_splits_into_the_solid_shape_and_its_holes() {
    const RING: &str = "M0 0H60V60H0Z M20 20V40H40V20Z";
    const TWO_HOLES_FIRST: &str = "M10 10V20H20V10Z M30 30V50H50V30Z M0 0H60V60H0Z";
    // (paths of the selected vectors, in a flow, the boxes of each vector's pieces from the bottom up)
    let ring = vec![(0.0, 60.0), (20.0, 20.0)];
    let two_holes = vec![(0.0, 60.0), (10.0, 10.0), (30.0, 20.0)];
    let cases = [
        (vec![RING], false, vec![ring.clone()]),
        (vec![TWO_HOLES_FIRST], false, vec![two_holes.clone()]),
        (vec![RING, TWO_HOLES_FIRST], false, vec![ring.clone(), two_holes.clone()]),
        (vec![RING, TWO_HOLES_FIRST], true, vec![ring, two_holes]),
    ];
    for (paths, in_flow, expected) in cases {
        let mut s = Session::new();
        let vectors: Vec<NodeId> = (0u32..)
            .zip(&paths)
            .map(|(i, path)| id(&run(&mut s, "vector.create", json!({"path": path, "x": 80 * i, "y": 40, "props": {"fill": "#FF0000"}}))["id"]))
            .collect();
        if in_flow {
            run(&mut s, "layout.add", json!({"ids": vectors, "direction": "horizontal"}));
        }
        let case = format!("{paths:?}, in a flow {in_flow}");
        let places: Vec<_> = vectors.iter().map(|v| s.doc().unwrap().world_transform(*v).translation()).collect();
        let depth = s.undo_depth();
        let out = run(&mut s, "vector.split", json!({"ids": vectors}));
        let doc = s.doc().unwrap();
        let mut pieces = out["ids"].as_array().unwrap().iter().map(id);
        for (place, boxes) in places.iter().zip(&expected) {
            let made: Vec<NodeId> = pieces.by_ref().take(boxes.len()).collect();
            assert_eq!(made.len(), boxes.len(), "{case}");
            for (piece, (at, size)) in made.iter().zip(boxes) {
                let n = doc.node(*piece).unwrap();
                let from_shape = doc.world_transform(*piece).translation() - *place;
                assert_eq!((from_shape.x, from_shape.y, n.width, n.height), (*at, *at, *size, *size), "{case}");
                let NodeKind::Vector { network } = &n.kind else { panic!("{case}: {:?}", n.kind) };
                assert!(network.fill_contains(figcraft_geom::Point::new(size / 2.0, size / 2.0)), "{case}: a hole is a filled shape now");
            }
            let order: Vec<_> = made.iter().map(|p| doc.index_in_parent(*p)).collect();
            assert!(order.is_sorted(), "{case}: the holes lie on top, {order:?}");
        }
        assert!(pieces.next().is_none(), "{case}");
        assert_eq!(s.undo_depth(), (depth.0 + 1, 0), "{case}");
    }
}

/// A ring whose centre was filled and then emptied, or painted by the layer's hidden fill, splits into
/// the solid shape and a filled centre; a centre that still shows a paint stays joined.
#[test]
fn a_ring_with_an_emptied_centre_splits() {
    let green = figcraft_color::Paint::solid(figcraft_color::Color::new(0.0, 1.0, 0.0, 1.0));
    let red = figcraft_color::Paint::solid(figcraft_color::Color::new(1.0, 0.0, 0.0, 1.0));
    // (the centre's own fills, whether the layer's fill shows, whether the ring splits)
    let cases = [(Some(vec![]), true, true), (Some(vec![red]), true, false), (None, false, true), (None, true, false)];
    for (centre, layer_shows, splits) in cases {
        let case = format!("centre {centre:?}, layer's fill shown: {layer_shows}");
        let mut s = Session::new();
        let v = id(
            &run(&mut s, "vector.create", json!({"path": "M0 0H60V60H0Z M20 20V40H40V20Z", "x": 20, "y": 20, "props": {"fill": "#0000FF"}}))["id"]
        );
        let n = s.doc_mut().unwrap().node_mut(v).unwrap();
        n.fills[0].visible = layer_shows;
        let NodeKind::Vector { network } = &mut n.kind else { panic!("a vector") };
        network.regions[0].fills = Some(vec![green.clone()]);
        let hole = network.regions[0].loops[1].clone();
        network.regions.push(figcraft_doc::vector::Region { loops: vec![hole], fills: centre, ..Default::default() });
        let done = s.execute("vector.split", &json!({"ids": [v]}));
        if !splits {
            assert!(matches!(done, Err(EngineError::Disabled(..))), "{case}: {done:?}");
            continue;
        }
        let pieces: Vec<NodeId> = done.unwrap()["ids"].as_array().unwrap().iter().map(id).collect();
        assert_eq!(pieces.iter().map(|p| s.doc().unwrap().node(*p).unwrap().width).collect::<Vec<_>>(), [60.0, 20.0], "{case}");
        // Each layer alone fills the middle.
        for (shown, hidden) in [(pieces[0], pieces[1]), (pieces[1], pieces[0])] {
            let mut doc = s.doc().unwrap().clone();
            doc.node_mut(hidden).unwrap().visible = false;
            let middle = (50 * 220 + 50) * 4;
            assert_eq!(pixels(&doc)[middle..middle + 3], [0, 255, 0], "{case}: {shown:?} fills the middle");
        }
    }
}

/// A rectangle on another, flattened with it, stays one shape when the layer's fill is hidden, whether they share it
/// or not; a ring whose centre is emptied still comes apart then.
#[test]
fn hiding_the_layers_fill_splits_nothing_else() {
    for (layer_shows, on_top) in [(true, "#FF0000"), (false, "#FF0000"), (true, "#0000FF"), (false, "#0000FF")] {
        let mut s = Session::new();
        let mut square = |at: i32, size: i32, fill: &str| {
            id(&run(&mut s, "shape.rectangle", json!({"x": at, "y": at, "width": size, "height": size, "props": {"fill": fill}}))["id"])
        };
        let ids = [square(0, 100, "#FF0000"), square(5, 90, on_top)];
        let v = id(&run(&mut s, "vector.flatten", json!({"ids": ids}))["id"]);
        let n = s.doc_mut().unwrap().node_mut(v).unwrap();
        n.fills[0].visible = layer_shows;
        let NodeKind::Vector { network } = &mut n.kind else { panic!("a vector") };
        assert_eq!(network.regions.len(), 2, "a region each");
        assert_eq!(network.regions.iter().map(|r| r.fills.is_some()).collect::<Vec<_>>(), [false, on_top != "#FF0000"]);
        let done = s.execute("vector.split", &json!({"ids": [v]}));
        assert!(matches!(done, Err(EngineError::Disabled(..))), "shown {layer_shows}, {on_top}: {done:?}");

        let n = s.doc_mut().unwrap().node_mut(v).unwrap();
        let NodeKind::Vector { network } = &mut n.kind else { panic!("a vector") };
        let centre = network.regions[1].loops[0].clone();
        network.regions[0].loops.push(centre);
        network.regions[0].winding = figcraft_doc::vector::WindingRule::EvenOdd;
        network.regions[1].fills = Some(vec![]);
        let made = run(&mut s, "vector.split", json!({"ids": [v]}));
        assert_eq!(made["ids"].as_array().unwrap().len(), 2, "shown {layer_shows}, {on_top}: the emptied centre");
    }
}

/// A ring flattened with a shape that exactly fills it, each with an outline of its own: hiding that shape's fill
/// empties the centre, which then comes apart, filled as the ring is.
#[test]
fn a_ring_splits_once_the_shape_that_fills_it_is_hidden() {
    for shape in ["shape.rectangle", "shape.ellipse"] {
        for shows in [true, false] {
            let mut s = Session::new();
            let mut made = |at: i32, size: i32, fill: &str| {
                id(&run(&mut s, shape, json!({"x": at, "y": at, "width": size, "height": size, "props": {"fill": fill}}))["id"])
            };
            let (around, hole, centre) = (made(0, 100, "#FF0000"), made(30, 40, "#FF0000"), made(30, 40, "#0000FF"));
            let ring = id(&run(&mut s, "bool.subtract", json!({"ids": [around, hole]}))["id"]);
            let ring = id(&run(&mut s, "vector.flatten", json!({"ids": [ring]}))["id"]);
            let v = id(&run(&mut s, "vector.flatten", json!({"ids": [ring, centre]}))["id"]);
            let NodeKind::Vector { network } = &mut s.doc_mut().unwrap().node_mut(v).unwrap().kind else { panic!("a vector") };
            network.regions.last_mut().unwrap().fills.as_mut().unwrap()[0].visible = shows;
            let split = s.execute("vector.split", &json!({"ids": [v]}));
            if shows {
                assert!(matches!(split, Err(EngineError::Disabled(..))), "{shape}: {split:?}");
                continue;
            }
            let doc = s.doc().unwrap();
            let pieces: Vec<_> = split.unwrap()["ids"].as_array().unwrap().iter().map(|i| doc.node(id(i)).unwrap()).collect();
            let sizes: Vec<_> = pieces.iter().map(|n| n.width.round()).collect();
            assert_eq!(sizes, [100.0, 40.0], "{shape}");
            let shown = pixels(doc);
            assert!(shown.chunks(4).any(|px| px[0] > 200 && px[2] < 100), "{shape}: red");
            for n in pieces {
                let NodeKind::Vector { network } = &n.kind else { panic!("a vector") };
                assert!(
                    network.regions.iter().any(|r| r.fills.as_ref().unwrap_or(&n.fills).iter().any(|p| p.visible)),
                    "{shape}: a piece without fill"
                );
            }
        }
    }
}

#[test]
fn split_preserves_strokes_when_reversing_a_two_segment_loop() {
    use figcraft_doc::SegmentStroke;

    let mut s = Session::new();
    // The line and the curve share both endpoints. Splitting off the square turns both edges round.
    let path = "M30 20V80Q100 50 30 20Z M110 0H130V20H110Z";
    let v = id(&run(&mut s, "vector.create", json!({"path": path}))["id"]);
    let NodeKind::Vector { network } = &mut s.doc_mut().unwrap().node_mut(v).unwrap().kind else { panic!("a vector") };
    network.segments[0].stroke = Some(SegmentStroke { color: Some(figcraft_color::Color::new(0.8, 0.1, 0.4, 0.5)), weight: None });
    network.segments[1].stroke = Some(SegmentStroke { color: None, weight: Some(5.0) });
    let original = [network.segments[0], network.segments[1]];

    let split = run(&mut s, "vector.split", json!({"ids": [v]}));
    let piece = s.doc().unwrap().node(id(&split["ids"][0])).unwrap();
    let NodeKind::Vector { network } = &piece.kind else { panic!("a vector") };
    assert_eq!(network.segments.len(), original.len());
    for (before, after) in original.iter().zip(&network.segments) {
        assert_eq!((after.a, after.b, after.ta, after.tb), (before.b, before.a, before.tb, before.ta));
        assert_eq!(after.stroke, before.stroke);
    }
}

/// A shape with a hole of two segments splits, and one whose inner outline is filled stays whole: as it is drawn, flattened
/// or not, with sharp or rounded corners. A piece of its own beside it leaves the hole in its shape.
#[test]
fn a_hole_of_two_segments_splits_as_it_is_drawn() {
    let ways = ["M30 20V80Q100 50 30 20Z", "M30 20Q100 50 30 80Z"].into_iter().flat_map(|inner| [0, 5].map(|radius| (inner, radius)));
    let red = |s: &Session| pixels(s.doc().unwrap()).chunks(4).filter(|px| px[0] > 200 && px[2] < 100).count();
    let mut holes = Vec::new();
    for ((inner, radius), is_flattened) in ways.flat_map(|way| [(way, false), (way, true)]) {
        let case = format!("{inner}, rounded by {radius}, flattened {is_flattened}");
        let shape = |s: &mut Session, beside: &str| {
            let props = json!({"fill": "#FF0000", "cornerRadius": radius});
            let path = format!("M0 0H100V100H0Z {inner} {beside}");
            let v = id(&run(s, "vector.create", json!({"path": path, "x": 0, "y": 0, "props": props}))["id"]);
            if is_flattened { id(&run(s, "vector.flatten", json!({"ids": [v]}))["id"]) } else { v }
        };
        let mut s = Session::new();
        let v = shape(&mut s, "");
        let drawn = red(&s);
        // The shape alone is 10,000 pixels, and the hole about 2,000.
        let is_hole = drawn < 9_000;
        holes.push(is_hole);
        let split = s.execute("vector.split", &json!({"ids": [v]}));
        if is_hole {
            let ids = split.unwrap()["ids"].as_array().unwrap().iter().map(id).collect::<Vec<_>>();
            assert_eq!(ids.len(), 2, "{case}");
            assert!(red(&s) > drawn, "{case}: the hole is filled now");
        } else {
            assert!(matches!(split, Err(EngineError::Disabled(..))), "{case}: {split:?}");
        }
        let mut s = Session::new();
        let v = shape(&mut s, "M110 0H130V20H110Z");
        let drawn = red(&s);
        assert_eq!(run(&mut s, "vector.split", json!({"ids": [v]}))["ids"].as_array().unwrap().len(), 2, "{case}");
        assert_eq!(red(&s), drawn, "{case}: splitting off the square keeps the picture");
    }
    assert!(holes.contains(&true) && holes.contains(&false), "{holes:?}");
}
