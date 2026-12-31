//! Islands (`vector_islands.rs`): connected networks stay whole, disconnected pieces split with
//! their regions, holes stay with the shape around them, and empty or damaged networks don't crash.

use figcraft_color::Paint;
use figcraft_geom::{Affine, BezPath, Point};

use crate::vector::{Region, Segment, VectorNetwork, Vertex, WindingRule};

/// The fills of a layer that paints its regions.
fn painted() -> Vec<Paint> {
    vec![Paint::solid(figcraft_color::Color::DEFAULT_SHAPE)]
}

/// A closed square at (`x0`, `y0`) appended to `n`; its segment indexes in ring order.
fn square(n: &mut VectorNetwork, x0: f64, y0: f64, size: f64) -> Vec<usize> {
    let v0 = n.vertices.len();
    for (x, y) in [(x0, y0), (x0 + size, y0), (x0 + size, y0 + size), (x0, y0 + size)] {
        n.vertices.push(Vertex::new(x, y));
    }
    let s0 = n.segments.len();
    for k in 0..4 {
        n.segments.push(Segment::line(v0 + k, v0 + (k + 1) % 4));
    }
    (s0..s0 + 4).collect()
}

#[test]
fn a_connected_network_is_one_piece_and_an_empty_one_none() {
    let mut n = VectorNetwork::default();
    let lp = square(&mut n, 0.0, 0.0, 100.0);
    n.regions.push(Region { loops: vec![lp], ..Default::default() });
    let pieces = n.islands(&painted());
    assert_eq!(pieces.len(), 1);
    assert_eq!(pieces.first(), Some(&n));
    assert!(VectorNetwork::default().islands(&painted()).is_empty());
}

#[test]
fn disconnected_squares_split_with_their_own_loops_and_fills() {
    let mut n = VectorNetwork::default();
    let a = square(&mut n, 0.0, 0.0, 50.0);
    let b = square(&mut n, 200.0, 0.0, 50.0);
    // An open stroke of its own, apart from both.
    n.vertices.push(Vertex::new(0.0, 300.0));
    n.vertices.push(Vertex::new(80.0, 300.0));
    n.segments.push(Segment::line(8, 9));
    let fills = Some(vec![Paint::solid(figcraft_color::Color::DEFAULT_SHAPE)]);
    n.regions.push(Region { loops: vec![a, b], winding: WindingRule::EvenOdd, fills: fills.clone(), ..Default::default() });

    let pieces = n.islands(&painted());
    assert_eq!(pieces.len(), 3);
    let (vertices, segments): (usize, usize) = pieces.iter().fold((0, 0), |(v, s), p| (v + p.vertices.len(), s + p.segments.len()));
    assert_eq!((vertices, segments), (n.vertices.len(), n.segments.len()), "nothing lost or doubled");
    for (piece, x) in pieces.iter().take(2).zip([25.0, 225.0]) {
        let [region] = piece.regions.as_slice() else { panic!("one region per filled piece: {piece:?}") };
        assert_eq!(region.loops.len(), 1);
        assert_eq!((region.winding, &region.fills), (WindingRule::EvenOdd, &fills), "the region keeps how it fills");
        assert!(piece.fill_contains(Point::new(x, 25.0)), "the piece still fills its own square");
        assert!(piece.segments.iter().all(|s| s.a < piece.vertices.len() && s.b < piece.vertices.len()));
    }
    let line = pieces.get(2).expect("the open stroke");
    assert!(line.regions.is_empty());
    assert_eq!(line.segments.len(), 1);
}

#[test]
fn a_hole_stays_with_the_shape_around_it() {
    let mut n = VectorNetwork::default();
    let outer = square(&mut n, 0.0, 0.0, 200.0);
    let hole = square(&mut n, 60.0, 60.0, 80.0);
    let apart = square(&mut n, 400.0, 0.0, 50.0);
    n.regions.push(Region { loops: vec![outer, hole, apart], winding: WindingRule::EvenOdd, ..Default::default() });

    let pieces = n.islands(&painted());
    assert_eq!(pieces.len(), 2);
    let ring = pieces.first().expect("the ring");
    assert_eq!(ring.regions.first().map(|r| r.loops.len()), Some(2));
    assert!(ring.fill_contains(Point::new(20.0, 20.0)));
    assert!(!ring.fill_contains(Point::new(100.0, 100.0)), "the hole is still a hole");
}

/// `square` wound the other way round.
fn square_reversed(n: &mut VectorNetwork, x0: f64, y0: f64, size: f64) -> Vec<usize> {
    let v0 = n.vertices.len();
    for (x, y) in [(x0, y0), (x0, y0 + size), (x0 + size, y0 + size), (x0 + size, y0)] {
        n.vertices.push(Vertex::new(x, y));
    }
    let s0 = n.segments.len();
    for k in 0..4 {
        n.segments.push(Segment::line(v0 + k, v0 + (k + 1) % 4));
    }
    (s0..s0 + 4).collect()
}

#[test]
fn a_shape_inside_a_hole_is_a_piece_of_its_own() {
    // Either rule, and the dot drawn first or last: the order of the loops changes nothing.
    for (winding, dot_first) in
        [(WindingRule::EvenOdd, false), (WindingRule::NonZero, false), (WindingRule::EvenOdd, true), (WindingRule::NonZero, true)]
    {
        let mut n = VectorNetwork::default();
        let early_dot = dot_first.then(|| square(&mut n, 120.0, 120.0, 60.0));
        let outer = square(&mut n, 0.0, 0.0, 300.0);
        // A non-zero hole runs the other way round.
        let hole = if winding == WindingRule::EvenOdd { square(&mut n, 50.0, 50.0, 200.0) } else { square_reversed(&mut n, 50.0, 50.0, 200.0) };
        let dot = early_dot.unwrap_or_else(|| square(&mut n, 120.0, 120.0, 60.0));
        let loops = if dot_first { vec![dot, outer, hole] } else { vec![outer, hole, dot] };
        n.regions.push(Region { loops, winding, ..Default::default() });
        assert!(n.fill_contains(Point::new(150.0, 150.0)) && !n.fill_contains(Point::new(80.0, 80.0)), "{winding:?}: a dot in a ring");

        let mut pieces = n.islands(&painted());
        assert_eq!(pieces.len(), 2, "{winding:?}, dot first {dot_first}: the ring and the dot: {pieces:?}");
        // Pieces come in the order of their first point.
        if dot_first {
            pieces.reverse();
        }
        let [ring, dot] = pieces.as_slice() else { panic!("{winding:?}: the ring and the dot: {pieces:?}") };
        assert!(ring.fill_contains(Point::new(20.0, 20.0)), "{winding:?}");
        assert!(!ring.fill_contains(Point::new(80.0, 80.0)) && !ring.fill_contains(Point::new(150.0, 150.0)), "{winding:?}: the ring keeps its hole");
        assert!(dot.fill_contains(Point::new(150.0, 150.0)) && !dot.fill_contains(Point::new(80.0, 80.0)), "{winding:?}");
    }
}

#[test]
fn a_tiny_hole_in_a_huge_shape_stays_a_hole() {
    for winding in [WindingRule::EvenOdd, WindingRule::NonZero] {
        let mut n = VectorNetwork::default();
        let outer = square(&mut n, 0.0, 0.0, 10_000.0);
        let hole = if winding == WindingRule::EvenOdd { square(&mut n, 5000.0, 5000.0, 0.5) } else { square_reversed(&mut n, 5000.0, 5000.0, 0.5) };
        n.regions.push(Region { loops: vec![hole, outer], winding, ..Default::default() });
        let pieces = n.islands(&painted());
        let [piece] = pieces.as_slice() else { panic!("{winding:?}: the hole stays with its shape: {pieces:?}") };
        assert!(!piece.fill_contains(Point::new(5000.25, 5000.25)) && piece.fill_contains(Point::new(4999.0, 4999.0)), "{winding:?}");
    }
}

#[test]
fn a_hole_with_a_tail_out_across_its_shape_stays_a_hole() {
    for winding in [WindingRule::EvenOdd, WindingRule::NonZero] {
        let mut n = VectorNetwork::default();
        // The tail's far end comes first, so it is the first point of the hole's piece, and it lies
        // outside the shape around the hole.
        n.vertices.push(Vertex::new(300.0, 100.0));
        let hole = if winding == WindingRule::EvenOdd { square(&mut n, 50.0, 50.0, 100.0) } else { square_reversed(&mut n, 50.0, 50.0, 100.0) };
        n.segments.push(Segment::line(0, 1));
        let outer = square(&mut n, 0.0, 0.0, 200.0);
        n.regions.push(Region { loops: vec![hole, outer], winding, ..Default::default() });
        assert!(!n.fill_contains(Point::new(100.0, 100.0)) && n.fill_contains(Point::new(20.0, 20.0)), "{winding:?}");

        let pieces = n.islands(&painted());
        let [piece] = pieces.as_slice() else { panic!("{winding:?}: the hole stays with its shape: {pieces:?}") };
        assert!(!piece.fill_contains(Point::new(100.0, 100.0)) && piece.fill_contains(Point::new(20.0, 20.0)), "{winding:?}");
    }
}

#[test]
fn open_paths_crossing_each_other_split() {
    let mut n = VectorNetwork::default();
    n.vertices.extend([Vertex::new(0.0, 0.0), Vertex::new(100.0, 100.0), Vertex::new(0.0, 100.0), Vertex::new(100.0, 0.0)]);
    n.segments.extend([Segment::line(0, 1), Segment::line(2, 3)]);
    let filled = square(&mut n, 300.0, 0.0, 50.0);
    n.regions.push(Region { loops: vec![filled], ..Default::default() });
    assert_eq!(n.islands(&painted()).len(), 3, "open paths fill nothing, so their crossing keeps nothing together");
}

#[test]
fn an_open_path_across_a_filled_shape_splits_from_it() {
    // With a second square or without, the line crossing the first one is a piece of its own.
    for squares in [1, 2] {
        let mut n = VectorNetwork::default();
        n.vertices.extend([Vertex::new(-20.0, 25.0), Vertex::new(70.0, 25.0)]);
        n.segments.push(Segment::line(0, 1));
        let mut loops = vec![square(&mut n, 0.0, 0.0, 50.0)];
        if squares == 2 {
            loops.push(square(&mut n, 200.0, 0.0, 50.0));
        }
        n.regions.push(Region { loops, ..Default::default() });
        assert_eq!(n.islands(&painted()).len(), squares + 1, "{squares} square(s) and a line");
    }
}

#[test]
fn shapes_whose_fills_interact_stay_together() {
    // Overlapping even-odd squares leave their overlap empty; apart, each would fill it.
    let mut n = VectorNetwork::default();
    let a = square(&mut n, 0.0, 0.0, 100.0);
    let b = square(&mut n, 50.0, 50.0, 100.0);
    n.regions.push(Region { loops: vec![a, b], winding: WindingRule::EvenOdd, ..Default::default() });
    assert_eq!(n.islands(&painted()).len(), 1, "crossing outlines");

    // A non-zero square inside another wound the same way: apart, the inner one would fill its
    // spot a second time.
    let mut n = VectorNetwork::default();
    let a = square(&mut n, 0.0, 0.0, 100.0);
    let b = square(&mut n, 30.0, 30.0, 40.0);
    n.regions.push(Region { loops: vec![a, b], ..Default::default() });
    assert_eq!(n.islands(&painted()).len(), 1, "nested, same direction");

    // The same squares in two regions of their own still overlap.
    let mut n = VectorNetwork::default();
    let a = square(&mut n, 0.0, 0.0, 100.0);
    let b = square(&mut n, 30.0, 30.0, 40.0);
    n.regions.push(Region { loops: vec![a], ..Default::default() });
    n.regions.push(Region { loops: vec![b], ..Default::default() });
    assert_eq!(n.islands(&painted()).len(), 1, "overlapping regions");
}

#[test]
fn damaged_networks_split_without_crashing() {
    let mut n = VectorNetwork::default();
    let a = square(&mut n, 0.0, 0.0, 50.0);
    square(&mut n, 100.0, 0.0, 50.0);
    n.segments.push(Segment::line(3, 99));
    n.regions.push(Region { loops: vec![a, vec![42], vec![]], ..Default::default() });
    let pieces = n.islands(&painted());
    assert_eq!(pieces.len(), 2);
    assert_eq!(pieces.iter().map(|p| p.segments.len()).sum::<usize>(), 8, "the broken segment is dropped");
    assert_eq!(pieces.iter().flat_map(|p| &p.regions).map(|r| r.loops.len()).sum::<usize>(), 1, "broken loops are dropped");
}

/// Whatever the order of the loops, a hole comes apart as a filled shape, after the shape around it.
#[test]
fn a_hole_comes_apart_filled_and_after_its_shape() {
    // (left and top edge, size) of squares around one another: a shape, its hole, a dot in the hole.
    let nested = [(0.0, 300.0), (50.0, 200.0), (120.0, 60.0)];
    for winding in [WindingRule::EvenOdd, WindingRule::NonZero] {
        for order in [vec![0, 1], vec![1, 0], vec![0, 1, 2], vec![2, 1, 0], vec![1, 2, 0]] {
            let mut n = VectorNetwork::default();
            let loops = order
                .iter()
                .map(|i| {
                    let (at, size) = nested[*i];
                    if *i == 1 { square_reversed(&mut n, at, at, size) } else { square(&mut n, at, at, size) }
                })
                .collect();
            n.regions.push(Region { loops, winding, ..Default::default() });
            let pieces = n.without_holes(&painted());
            assert_eq!(pieces.len(), order.len(), "{winding:?}, {order:?}");
            for (piece, (at, size)) in pieces.iter().zip(nested) {
                assert_eq!(piece.bounds().map(|b| (b.x0, b.width())), Some((at, size)), "{winding:?}, {order:?}");
                assert!(piece.fill_contains(Point::new(150.0, 150.0)), "{winding:?}, {order:?}: filled all through");
            }
        }
    }
}

/// The hole of a letter in a TrueType font is made of quadratic curves.
#[test]
fn a_hole_of_quadratic_curves_comes_apart() {
    let zero = "M0 0V80H60V0Z M15 10Q20 10 20 32Q20 54 15 54Q10 54 10 32Q10 10 15 10Z";
    let pieces = VectorNetwork::from_path(&BezPath::from_svg(zero).unwrap()).without_holes(&painted());
    assert_eq!(pieces.iter().filter_map(|p| p.bounds()).map(|b| b.width().round()).collect::<Vec<_>>(), [60.0, 10.0]);
}

/// A notch whose tip is level with the spot looked at doesn't hide that the hole is empty.
#[test]
fn a_notched_hole_comes_apart() {
    let notched = "M0 0H100V150H0Z M10 58.71V110H50V10H40V70H30Z";
    let pieces = VectorNetwork::from_path(&BezPath::from_svg(notched).unwrap()).without_holes(&painted());
    assert_eq!(pieces.iter().filter_map(|p| p.bounds()).map(|b| b.width().round()).collect::<Vec<_>>(), [100.0, 40.0]);
}

/// A loop of two segments leaves a hole when it is drawn as one: drawn region by region it winds as it is stored, in the
/// path of the whole layer the other way round.
#[test]
fn a_hole_of_two_segments_comes_apart() {
    let inside = Point::new(40.0, 50.0);
    for (inner, winds_back) in [("M30 20V80Q100 50 30 20Z", true), ("M30 20Q100 50 30 80Z", false)] {
        let path = BezPath::from_svg(&format!("M0 0H100V100H0Z {inner}")).unwrap();
        // From either of its points, and with either way of storing its segments.
        for (own_fills, turn, swapped) in [false, true].into_iter().flat_map(|own| (0..2).flat_map(move |turn| (0..3).map(move |k| (own, turn, k)))) {
            let mut n = VectorNetwork::from_path(&path);
            n.regions[0].fills = own_fills.then(painted);
            n.regions[0].loops[1].rotate_left(turn);
            for i in n.regions[0].loops[1].clone().into_iter().take(swapped) {
                let s = &mut n.segments[i];
                (s.a, s.b, s.ta, s.tb) = (s.b, s.a, s.tb, s.ta);
            }
            let is_filled = if own_fills { n.region_contains(0, inside) } else { n.fill_contains(inside) };
            let case = format!("{inner}, fills of its own {own_fills}, from point {turn}, {swapped} swapped");
            assert_eq!(n.without_holes(&painted()).len(), if is_filled { 1 } else { 2 }, "{case}");
            if own_fills && (turn, swapped) == (0, 0) {
                assert_eq!(is_filled, !winds_back, "{case}");
            }
        }
    }
}

/// A curved hole that touches the edge around it stays, wherever on the curve that is.
#[test]
fn a_curved_hole_comes_apart_only_when_it_is_clear_of_the_edge() {
    let touches = "M0 0H100V100H0Z M90 20Q120 50 60 80Z";
    let clear = "M0 0H100V100H0Z M89.95 20Q119.95 50 59.95 80Z";
    for (path, expected) in [(touches, 1), (clear, 2)] {
        for (angle, scale) in [(0.0, 1.0), (0.4, 1.0), (1.9, 1e-3), (2.5, 1e4)] {
            let turned = Affine::rotate(angle).then_scale(scale) * BezPath::from_svg(path).unwrap();
            let pieces = VectorNetwork::from_path(&turned).without_holes(&painted());
            assert_eq!(pieces.len(), expected, "{path}, turned by {angle}, scaled by {scale}");
        }
    }
}

/// How near counts as touching goes by the shapes themselves, not by a big one far away.
#[test]
fn a_large_shape_elsewhere_does_not_join_two_small_ones() {
    let mut n = VectorNetwork::default();
    let loops = [(0.0, 0.0, 10.0), (10.005, 0.0, 10.0), (20_000.0, 20_000.0, 10_000.0)].map(|(x, y, side)| square(&mut n, x, y, side));
    n.regions = loops.map(|l| Region { loops: vec![l], ..Default::default() }).to_vec();
    assert_eq!(n.islands(&painted()).len(), 3);
}

/// Only a hole comes apart: a shape drawn on another, a filled hole and a notch in the edge stay.
#[test]
fn shapes_on_a_filled_spot_stay_together_without_holes() {
    let even_odd = |loops| Region { loops, winding: WindingRule::EvenOdd, ..Default::default() };
    let mut on_top = VectorNetwork::default();
    let (small, big) = (square(&mut on_top, 20.0, 20.0, 40.0), square(&mut on_top, 0.0, 0.0, 100.0));
    on_top.regions = vec![even_odd(vec![small]), even_odd(vec![big])];
    let mut filled_hole = VectorNetwork::default();
    let (outer, hole) = (square(&mut filled_hole, 0.0, 0.0, 100.0), square(&mut filled_hole, 20.0, 20.0, 40.0));
    filled_hole.regions = vec![even_odd(vec![outer, hole.clone(), hole])];
    let mut notch = VectorNetwork::default();
    let loops = vec![square(&mut notch, 0.0, 0.0, 100.0), square(&mut notch, 0.0, 20.0, 40.0)];
    notch.regions = vec![even_odd(loops)];
    for (case, n) in [("a shape on another", &on_top), ("a filled hole", &filled_hole), ("a notch", &notch)] {
        assert_eq!(n.without_holes(&painted()), std::slice::from_ref(n), "{case}");
    }

    // With a hole beside it, the shape drawn first still lies under the big one.
    let hole = square(&mut on_top, 70.0, 70.0, 20.0);
    on_top.regions[1].loops.push(hole);
    let pieces = on_top.without_holes(&painted());
    let [both, hole] = pieces.as_slice() else { panic!("the two shapes, and the hole: {pieces:?}") };
    assert_eq!(both.regions.len(), 2);
    assert!(both.fill_contains(Point::new(80.0, 80.0)) && hole.fill_contains(Point::new(80.0, 80.0)));
}

/// A hole filled by a region of its own comes apart once that region draws nothing, with its own
/// fills or the layer's, and a dot in it is then a piece like any other.
#[test]
fn a_hole_whose_own_region_draws_nothing_comes_apart() {
    let shown = painted();
    let hidden = vec![Paint { visible: false, ..shown[0].clone() }];
    let clear = vec![Paint { opacity: 0.0, ..shown[0].clone() }];
    let one_shown = vec![hidden[0].clone(), shown[0].clone()];
    // (the layer's fills, those of the hole's region, whether the hole is filled)
    let cases = [
        (&shown, None, true),
        (&one_shown, None, true),
        (&hidden, None, false),
        (&clear, None, false),
        (&vec![], None, false),
        (&hidden, Some(&shown), true),
        (&hidden, Some(&one_shown), true),
        (&shown, Some(&hidden), false),
        (&shown, Some(&clear), false),
        (&shown, Some(&vec![]), false),
    ];
    for (layer, own, filled) in cases {
        let case = format!("the layer's fills {layer:?}, the hole's {own:?}");
        let mut n = VectorNetwork::default();
        let (outer, hole) = (square(&mut n, 0.0, 0.0, 100.0), square(&mut n, 20.0, 20.0, 60.0));
        n.regions.push(Region { loops: vec![outer, hole.clone()], winding: WindingRule::EvenOdd, fills: Some(shown.clone()), ..Default::default() });
        n.regions.push(Region { loops: vec![hole], fills: own.cloned(), ..Default::default() });
        assert_eq!(n.islands(layer).len(), 1, "{case}: a hole stays with its shape");
        let widths = |pieces: Vec<VectorNetwork>| pieces.iter().filter_map(|p| p.bounds()).map(|b| b.width()).collect::<Vec<_>>();
        assert_eq!(widths(n.without_holes(layer)), if filled { vec![100.0] } else { vec![100.0, 60.0] }, "{case}");

        let dot = square(&mut n, 40.0, 40.0, 20.0);
        n.regions.push(Region { loops: vec![dot], fills: Some(shown.clone()), ..Default::default() });
        assert_eq!(widths(n.islands(layer)), if filled { vec![100.0] } else { vec![100.0, 20.0] }, "{case}, with a dot");
    }
}

/// With every fill of the layer hidden, a ring still splits into its shape and its centre.
#[test]
fn a_ring_without_a_shown_fill_splits() {
    let mut n = VectorNetwork::default();
    let (outer, hole) = (square(&mut n, 0.0, 0.0, 100.0), square(&mut n, 20.0, 20.0, 60.0));
    n.regions.push(Region { loops: vec![outer, hole], winding: WindingRule::EvenOdd, ..Default::default() });
    assert_eq!((n.islands(&[]).len(), n.without_holes(&[]).len()), (1, 2));
}

/// `n` with an outline of its own for each region, as shapes flattened together have: every other one runs the other way
/// and has a point halfway along each side.
fn with_outlines_apart(n: &VectorNetwork) -> VectorNetwork {
    let mut apart = VectorNetwork::default();
    for (i, region) in n.regions.iter().enumerate() {
        let mut copied = |lp: &Vec<usize>| {
            let sides: Vec<_> = n.loop_path(lp).segments().map(|side| side.to_cubic()).collect();
            let points: Vec<Point> = match i % 2 {
                0 => sides.iter().map(|side| side.p0).collect(),
                _ => sides.iter().rev().flat_map(|side| [side.p3, side.p0.midpoint(side.p3)]).collect(),
            };
            let (v0, s0, count) = (apart.vertices.len(), apart.segments.len(), points.len());
            apart.vertices.extend(points.iter().map(|p| Vertex::new(p.x, p.y)));
            apart.segments.extend((0..count).map(|k| Segment::line(v0 + k, v0 + (k + 1) % count)));
            (s0..s0 + count).collect::<Vec<_>>()
        };
        let loops = region.loops.iter().map(&mut copied).collect();
        apart.regions.push(Region { loops, ..region.clone() });
    }
    apart
}

/// Three shapes one inside the other, a region per area: with the middle one emptied the inner one is a
/// piece of its own, never left under the hole. (The fills of the outer, middle and inner areas.)
#[test]
fn a_dot_in_an_emptied_hole_is_a_piece_of_its_own() {
    let hidden = || vec![Paint { visible: false, ..painted()[0].clone() }];
    type Fills = Option<Vec<Paint>>;
    let cases: [([Fills; 3], &[Paint], &[f64]); 7] = [
        ([Some(painted()), Some(vec![]), Some(painted())], &[], &[100.0, 20.0]),
        ([Some(painted()), Some(hidden()), Some(painted())], &[], &[100.0, 20.0]),
        ([Some(painted()), None, Some(painted())], &hidden(), &[100.0, 20.0]),
        ([Some(hidden()), Some(vec![]), Some(painted())], &[], &[100.0, 20.0]),
        ([Some(hidden()), Some(hidden()), Some(painted())], &[], &[100.0]),
        ([Some(painted()), Some(painted()), Some(painted())], &[], &[100.0]),
        ([None, None, None], &hidden(), &[100.0]),
    ];
    let sizes = [1.0, 1000.0].into_iter().flat_map(|size| [(size, false), (size, true)]);
    for (fills, layer, expected) in cases {
        for (size, reversed) in sizes.clone() {
            let mut n = VectorNetwork::default();
            let (outer, hole, dot) = (square(&mut n, 0.0, 0.0, 100.0), square(&mut n, 20.0, 20.0, 60.0), square(&mut n, 40.0, 40.0, 20.0));
            let areas = [vec![outer, hole.clone()], vec![hole, dot.clone()], vec![dot]];
            for (loops, fills) in areas.into_iter().zip(fills.clone()) {
                n.regions.push(Region { loops, winding: WindingRule::EvenOdd, fills, ..Default::default() });
            }
            if reversed {
                n.regions.reverse();
            }
            n.scale(size, size);
            for (n, outlines) in [(with_outlines_apart(&n), "apart"), (n, "shared")] {
                let mut widths: Vec<_> = n.islands(layer).iter().filter_map(|p| p.bounds()).map(|b| b.width() / size).collect();
                widths.sort_by(|p, q| q.total_cmp(p));
                assert_eq!(widths, expected, "{fills:?}, the layer's {layer:?}, reversed {reversed}, {size} times, outlines {outlines}");
            }
        }
    }
}

/// A ring with a dot in its centre, which another region fills: with that one hidden the three areas are pieces of their
/// own, wherever the dot lies and whoever draws it.
#[test]
fn a_target_with_an_emptied_centre_splits_into_its_areas() {
    let hidden = vec![Paint { visible: false, ..painted()[0].clone() }];
    for dot_at in [32.0, 45.0, 58.0] {
        for (centre, expected) in [(painted(), 1), (hidden.clone(), 3), (vec![], 3)] {
            let mut n = VectorNetwork::default();
            let (outer, hole, dot) = (square(&mut n, 0.0, 0.0, 100.0), square(&mut n, 30.0, 30.0, 40.0), square(&mut n, dot_at, dot_at, 10.0));
            for (loops, fills) in [(vec![outer, hole.clone(), dot], painted()), (vec![hole], centre.clone())] {
                n.regions.push(Region { loops, winding: WindingRule::EvenOdd, fills: Some(fills), ..Default::default() });
            }
            for n in [with_outlines_apart(&n), n] {
                assert_eq!(n.without_holes(&[]).len(), expected, "the dot at {dot_at}, the centre {centre:?}");
            }
        }
    }
}

/// Outlines the fill rule fills on both sides stay together whether the fill shows or not, and a hole comes apart.
#[test]
fn hiding_the_fill_does_not_make_a_hole_of_a_nested_outline() {
    let hidden = vec![Paint { visible: false, ..painted()[0].clone() }];
    let around = "M0 0H100V100H0Z";
    // (the outlines inside it, the fill rule, how many pieces they and it are)
    let cases = [
        ("M30 30H70V70H30Z", WindingRule::NonZero, 1),
        ("M30 30V70H70V30Z", WindingRule::NonZero, 2),
        ("M30 30H70V70H30Z", WindingRule::EvenOdd, 2),
        ("M10 10H40V40H10Z M60 60V90H90V60Z", WindingRule::NonZero, 2),
        ("M20 20H80V80H20Z M30 30H70V70H30Z", WindingRule::NonZero, 1),
        ("M20 20H80V80H20Z M30 30V70H70V30Z", WindingRule::NonZero, 1),
        ("M20 20V80H80V20Z M30 30H70V70H30Z", WindingRule::NonZero, 3),
    ];
    for (inside, winding, expected) in cases {
        for path in [format!("{around} {inside}"), format!("{inside} {around}")] {
            let mut n = VectorNetwork::from_path(&BezPath::from_svg(&path).unwrap());
            n.regions.iter_mut().for_each(|r| r.winding = winding);
            for own_fills in [false, true] {
                let counts = [painted(), hidden.clone(), vec![]].map(|fills| {
                    n.regions.iter_mut().for_each(|r| r.fills = own_fills.then(|| fills.clone()));
                    (n.islands(&fills).len(), n.without_holes(&fills).len())
                });
                let case = format!("{path}, {winding:?}, own fills {own_fills}");
                assert_eq!(counts, [counts[0]; 3], "{case}: shown, hidden, none");
                assert_eq!(counts[0].1, expected, "{case}");
            }
        }
    }
}

/// Every way to nest three outlines over those of another region. Hiding the fill the two share changes nothing, and
/// a region that draws less than the other has no part in how that one splits.
#[test]
fn hiding_a_fill_splits_no_shapes_with_outlines_of_their_own() {
    let square = |inset: i32, turned: bool| {
        let (a, b) = (inset, 200 - inset);
        if turned { format!("M{a} {a}V{b}H{b}V{a}Z ") } else { format!("M{a} {a}H{b}V{b}H{a}Z ") }
    };
    let nested = |turns: u32, insets: [i32; 3]| (0..3).map(|i| square(insets[i], turns & (1 << i) != 0)).collect::<String>();
    let regions: Vec<_> = [WindingRule::NonZero, WindingRule::EvenOdd].into_iter().flat_map(|w| (0..8).map(move |turns| (w, turns))).collect();
    let pieces = |n: &VectorNetwork, fills: &[Paint]| (n.islands(fills).len(), n.without_holes(fills).len());
    let hidden = vec![Paint { visible: false, ..painted()[0].clone() }];
    let own = [None, Some(painted()), Some(hidden.clone()), Some(vec![])];
    for &(winding, turns) in &regions {
        for &(other_winding, other_turns) in &regions {
            let mut both = VectorNetwork::from_path(&BezPath::from_svg(&(nested(other_turns, [0, 20, 40]) + &nested(turns, [10, 30, 50]))).unwrap());
            let mut region = both.regions.pop().unwrap();
            let own_loops = region.loops.split_off(3);
            both.regions = vec![Region { winding: other_winding, ..region.clone() }, Region { loops: own_loops, winding, ..region }];
            let shown = pieces(&both, &painted());
            for layer in [painted(), hidden.clone(), vec![]] {
                for (fills, other_fills) in own.iter().flat_map(|fills| own.iter().map(move |other| (fills, other))) {
                    (both.regions[0].fills, both.regions[1].fills) = (other_fills.clone(), fills.clone());
                    let case = format!("{winding:?}, turns {turns:03b}, {fills:?} over {other_winding:?}, turns {other_turns:03b}, {other_fills:?}");
                    assert_eq!(pieces(&both, &layer), shown, "{case}, the layer's {layer:?}");
                }
            }
        }
    }
}

/// Of two areas side by side, hiding the fill of one makes no hole of it. They are one when a ring lies around them.
#[test]
fn an_area_beside_one_that_draws_is_no_hole() {
    let hidden = vec![Paint { visible: false, ..painted()[0].clone() }];
    for in_a_ring in [false, true] {
        let mut n = VectorNetwork::default();
        let left = square(&mut n, 0.0, 0.0, 100.0);
        n.vertices.extend([Vertex::new(200.0, 0.0), Vertex::new(200.0, 100.0)]);
        n.segments.extend([Segment::line(1, 4), Segment::line(4, 5), Segment::line(5, 2)]);
        let (right, both) = (vec![4, 5, 6, 1], vec![0, 4, 5, 6, 2, 3]);
        let on_the_left = square(&mut n, 30.0, 30.0, 30.0);
        let right_fills = (!in_a_ring).then(painted);
        n.regions = [(left, None), (right, right_fills), (on_the_left, None)]
            .map(|(outline, fills)| Region { loops: vec![outline], fills, ..Default::default() })
            .into();
        if in_a_ring {
            let around = square(&mut n, -50.0, -50.0, 300.0);
            n.regions.push(Region { loops: vec![around, both], winding: WindingRule::EvenOdd, fills: Some(painted()), ..Default::default() });
        }
        let counts = [painted(), hidden.clone()].map(|fills| n.without_holes(&fills).len());
        assert_eq!(counts, if in_a_ring { [1, 3] } else { [1, 1] }, "in a ring {in_a_ring}");
    }
}

#[test]
fn an_unpainted_shape_does_not_join_the_rings_around_it() {
    for turns in 0..8 {
        let mut n = VectorNetwork::default();
        let mut at =
            |x: f64, turned: bool| if turned { square_reversed(&mut n, x, x, 180.0 - 2.0 * x) } else { square(&mut n, x, x, 180.0 - 2.0 * x) };
        let rings: Vec<_> = [(0.0, turns & 1 != 0), (20.0, false), (40.0, false), (60.0, turns & 2 != 0)].map(|(x, turned)| at(x, turned)).into();
        let dot = at(80.0, turns & 4 != 0);
        let emptied = vec![rings[0].clone(), rings[3].clone(), dot];
        n.regions = vec![
            Region { loops: rings, winding: WindingRule::EvenOdd, ..Default::default() },
            Region { loops: emptied, fills: Some(vec![]), ..Default::default() },
        ];
        let rings = n.islands(&painted()).iter().filter(|p| p.regions.iter().any(|r| r.fills.is_none())).count();
        assert_eq!(rings, 2, "turns {turns:03b}");
    }
}

/// Two shapes flattened into one vector, a region each on the layer's fill, never come apart; the
/// emptied centre of a ring does. Hiding the layer's fill changes neither.
#[test]
fn hiding_a_shared_fill_keeps_flattened_shapes_together_and_a_hole_apart() {
    let hidden = |p: &Paint| Paint { visible: false, ..p.clone() };
    let clear = |p: &Paint| Paint { opacity: 0.0, ..p.clone() };
    let shared = [painted(), painted().iter().map(hidden).collect(), painted().iter().map(clear).collect(), vec![]];
    let emptied = [vec![], painted().iter().map(hidden).collect(), painted().iter().map(clear).collect()];
    for layer in &shared {
        for turned in [false, true] {
            for inner_first in [false, true] {
                let mut flattened = VectorNetwork::default();
                let outer = square(&mut flattened, 0.0, 0.0, 100.0);
                let inner = if turned { square_reversed(&mut flattened, 20.0, 20.0, 60.0) } else { square(&mut flattened, 20.0, 20.0, 60.0) };
                let mut ring = flattened.clone();
                flattened.regions =
                    vec![Region { loops: vec![outer.clone()], ..Default::default() }, Region { loops: vec![inner.clone()], ..Default::default() }];
                let case = format!("the layer's fills {layer:?}, turned {turned}, the inner first {inner_first}");
                if inner_first {
                    flattened.regions.reverse();
                }
                assert_eq!((flattened.islands(layer).len(), flattened.without_holes(layer).len()), (1, 1), "{case}");
                for centre in &emptied {
                    let around = Region { loops: vec![outer.clone(), inner.clone()], winding: WindingRule::EvenOdd, ..Default::default() };
                    ring.regions = vec![around, Region { loops: vec![inner.clone()], fills: Some(centre.clone()), ..Default::default() }];
                    if inner_first {
                        ring.regions.reverse();
                    }
                    assert_eq!((ring.islands(layer).len(), ring.without_holes(layer).len()), (1, 2), "{case}, the centre's fills {centre:?}");
                }
            }
        }
    }
}
