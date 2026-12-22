//! A section cut out of a filled ring (#3703): its outline and its hole are left as two broken
//! loops of one region, and when the cut's edges are drawn they become one loop through them, so
//! the fill follows the cut instead of closing each part with a straight line across the gap.

use figcraft_doc::{Region, Segment, VectorNetwork, Vertex, WindingRule};
use figcraft_geom::Point;
use figcraft_geom::kurbo::Shape as _;
use serde_json::json;

use super::ops;
use super::tests::{ex, net};
use crate::Session;

/// A 200 square ring around an 80 square hole, one region: the outline is points 0..3 and segments
/// 0..3 (segment 1 its right side), the hole points 4..7 and segments 4..7 (segment 5 its right side),
/// walked the other way round, as an outlined stroke's hole is, so the hole is empty by either rule.
fn ring(winding: WindingRule) -> VectorNetwork {
    let mut n = VectorNetwork::default();
    for (x0, size) in [(0.0, 200.0), (60.0, 80.0)] {
        let v0 = n.vertices.len();
        for (x, y) in [(x0, x0), (x0 + size, x0), (x0 + size, x0 + size), (x0, x0 + size)] {
            n.vertices.push(Vertex::new(x, y));
        }
        for k in 0..4 {
            n.segments.push(Segment::line(v0 + k, v0 + (k + 1) % 4));
        }
    }
    n.regions = vec![Region { loops: vec![vec![0, 1, 2, 3], vec![7, 6, 5, 4]], winding, fills: None, ..Default::default() }];
    n
}

/// Whether the fill covers page point `p`, by each region's own rule.
fn filled(n: &VectorNetwork, p: (f64, f64)) -> bool {
    n.regions.iter().enumerate().any(|(r, region)| {
        let w = n.region_path(r).map_or(0, |path| path.winding(Point::new(p.0, p.1)));
        match region.winding {
            WindingRule::EvenOdd => w % 2 != 0,
            WindingRule::NonZero => w != 0,
        }
    })
}

/// The cut-out section (right of the cut's edges), the ring left, and the hole.
const CUT_OUT: (f64, f64) = (185.0, 100.0);
const RING: [(f64, f64); 3] = [(30.0, 100.0), (100.0, 20.0), (100.0, 180.0)];
const HOLE: (f64, f64) = (100.0, 100.0);

fn assert_follows_the_cut(n: &VectorNetwork) {
    assert_eq!(n.regions.len(), 1, "one region: {:?}", n.regions);
    assert_eq!(n.regions[0].loops.len(), 1, "one loop through the cut's edges: {:?}", n.regions[0].loops);
    assert!(!filled(n, CUT_OUT), "the cut-out section is empty");
    assert!(RING.iter().all(|p| filled(n, *p)), "what is left of the ring is filled");
    assert!(!filled(n, HOLE), "the hole stays empty");
}

#[test]
fn the_cut_edges_drawn_before_the_section_is_deleted_take_the_fill() {
    for winding in [WindingRule::EvenOdd, WindingRule::NonZero] {
        let mut n = ring(winding);
        ops::connect(&mut n, 1, 5, (0.0, 0.0), (0.0, 0.0));
        ops::connect(&mut n, 2, 6, (0.0, 0.0), (0.0, 0.0));
        ops::remove_segments(&mut n, &[1, 5]);
        assert_follows_the_cut(&n);
    }
}

#[test]
fn the_cut_edges_drawn_after_the_section_is_deleted_take_the_fill() {
    for winding in [WindingRule::EvenOdd, WindingRule::NonZero] {
        let mut n = ring(winding);
        ops::remove_segments(&mut n, &[1, 5]);
        assert!(filled(&n, CUT_OUT), "before the edges are drawn, each part closes across the gap, as an open path fills");
        ops::connect(&mut n, 1, 5, (0.0, 0.0), (0.0, 0.0));
        assert!(filled(&n, CUT_OUT), "one edge: still two broken loops");
        ops::connect(&mut n, 6, 2, (0.0, 0.0), (0.0, 0.0));
        assert_follows_the_cut(&n);
    }
}

#[test]
fn deleting_points_of_the_section_also_joins_the_loops() {
    // The cut's edges a bit in from the corners, then a point in the middle of each side of the
    // section deleted (Delete, not heal), which takes the section's segments with it.
    let at = |n: &VectorNetwork, x: f64, y: f64| n.vertices.iter().position(|v| (v.x - x).abs() < 1e-6 && (v.y - y).abs() < 1e-6).unwrap();
    let seg = |n: &VectorNetwork, a: usize, b: usize| n.segments.iter().position(|g| (g.a == a && g.b == b) || (g.a == b && g.b == a)).unwrap();
    let mut n = ring(WindingRule::EvenOdd);
    // The outline's right side gets points at y 60, 100 and 140; the hole's right side at y 100.
    let top = ops::split_segment(&mut n, 1, 0.3).unwrap();
    let below = seg(&n, top, at(&n, 200.0, 200.0));
    let bottom = ops::split_segment(&mut n, below, 80.0 / 140.0).unwrap();
    let side = seg(&n, top, bottom);
    let mid = ops::split_segment(&mut n, side, 0.5).unwrap();
    let hole_mid = ops::split_segment(&mut n, 5, 0.5).unwrap();
    let (hole_top, hole_bottom) = (at(&n, 140.0, 60.0), at(&n, 140.0, 140.0));
    ops::connect(&mut n, top, hole_top, (0.0, 0.0), (0.0, 0.0));
    ops::connect(&mut n, bottom, hole_bottom, (0.0, 0.0), (0.0, 0.0));
    ops::delete_vertices(&mut n, &[mid, hole_mid], false);
    assert_follows_the_cut(&n);
}

#[test]
fn one_edge_drawn_or_a_way_with_two_choices_keeps_each_part_closing_on_itself() {
    // Only one of the cut's edges: no ring to join, so each part closes as an open path fills.
    let mut n = ring(WindingRule::EvenOdd);
    ops::connect(&mut n, 1, 5, (0.0, 0.0), (0.0, 0.0));
    ops::remove_segments(&mut n, &[1, 5]);
    assert_eq!(n.regions[0].loops.len(), 2, "still two loops");
    assert!(filled(&n, CUT_OUT));
    // Two segments from one end to the hole (here from the start the ring would be walked from):
    // which way the fill goes isn't clear, so neither.
    let mut n = ring(WindingRule::EvenOdd);
    ops::connect(&mut n, 1, 5, (0.0, 0.0), (0.0, 0.0));
    ops::connect(&mut n, 2, 6, (0.0, 0.0), (0.0, 0.0));
    ops::connect(&mut n, 2, 5, (0.0, 0.0), (0.0, 0.0));
    ops::remove_segments(&mut n, &[1, 5]);
    assert_eq!(n.regions[0].loops.len(), 2, "left as it was");
}

#[test]
fn the_cut_drawn_with_the_pen_in_edit_mode_takes_the_fill() {
    // The ring as a layer in vector edit mode; the cut's edges added with `vector.edit.connect`
    // (as the pen joins two points) and the section deleted with `vector.edit.delete`.
    let mut s = Session::new();
    let r = ex(&mut s, "vector.create", json!({"points": [[0, 0], [10, 0], [10, 10]], "closed": true}));
    let id = crate::params::id_of(&r["id"]).unwrap();
    {
        let doc = s.doc_mut().unwrap();
        let node = doc.get_mut(id).unwrap();
        node.kind = figcraft_doc::NodeKind::Vector { network: ring(WindingRule::EvenOdd).into() };
        node.transform = figcraft_geom::Affine::IDENTITY;
        super::refit(doc, id).unwrap();
    }
    ex(&mut s, "vector.edit.begin", json!({"id": id}));
    ex(&mut s, "vector.edit.connect", json!({"a": 1, "b": 5}));
    ex(&mut s, "vector.edit.connect", json!({"a": 2, "b": 6}));
    ex(&mut s, "vector.edit.select", json!({"segments": [1, 5]}));
    ex(&mut s, "vector.edit.delete", json!({}));
    let n = net(&s, id);
    assert_follows_the_cut(&n);
    // One undo step takes the deletion back, whole.
    s.undo().unwrap();
    assert!(filled(&net(&s, id), CUT_OUT) && net(&s, id).regions[0].loops.len() == 2);
}

/// A row of `n` 10 square rings, one region: square `k` is points 4k..4k+3 and segments 4k..4k+3
/// (segment 4k+1 its right side).
fn squares(n: usize) -> VectorNetwork {
    let mut n_ = VectorNetwork::default();
    let mut loops = Vec::new();
    for k in 0..n {
        let x0 = k as f64 * 20.0;
        let v0 = n_.vertices.len();
        for (x, y) in [(x0, 0.0), (x0 + 10.0, 0.0), (x0 + 10.0, 10.0), (x0, 10.0)] {
            n_.vertices.push(Vertex::new(x, y));
        }
        let s0 = n_.segments.len();
        for j in 0..4 {
            n_.segments.push(Segment::line(v0 + j, v0 + (j + 1) % 4));
        }
        loops.push((s0..s0 + 4).collect());
    }
    n_.regions = vec![Region { loops, winding: WindingRule::NonZero, ..Default::default() }];
    n_
}

#[test]
fn many_broken_loops_bridged_in_a_chain_are_looked_at_without_joining() {
    // A thousand loops broken in one deletion, each bridged to the next but none back to the
    // first: no ring, so nothing joins, and the deletion doesn't walk the chain from every loop
    // over the whole network (it once took minutes).
    let n = 1000;
    let mut net = squares(n);
    for k in 0..n - 1 {
        ops::connect(&mut net, 4 * k + 2, 4 * (k + 1) + 1, (0.0, 0.0), (0.0, 0.0));
    }
    let right: Vec<usize> = (0..n).map(|k| 4 * k + 1).collect();
    ops::remove_segments(&mut net, &right);
    assert_eq!(net.regions[0].loops.len(), n, "each broken loop stays its own");
}

/// The ring with its two right sides deleted and the cut's edges drawn, from the outline's top right
/// to the hole's (1 to 5) and bottom right to bottom right (2 to 6).
fn cut(winding: WindingRule) -> VectorNetwork {
    let mut n = ring(winding);
    ops::remove_segments(&mut n, &[1, 5]);
    ops::connect(&mut n, 1, 5, (0.0, 0.0), (0.0, 0.0));
    ops::connect(&mut n, 2, 6, (0.0, 0.0), (0.0, 0.0));
    n
}

fn seg_between(n: &VectorNetwork, a: usize, b: usize) -> usize {
    n.segments.iter().position(|s| (s.a == a && s.b == b) || (s.a == b && s.b == a)).unwrap()
}

#[test]
fn a_dangling_segment_at_a_cut_end_doesnt_stop_the_join() {
    for winding in [WindingRule::EvenOdd, WindingRule::NonZero] {
        let mut n = ring(winding);
        ops::remove_segments(&mut n, &[1, 5]);
        n.vertices.push(Vertex::new(260.0, 260.0));
        let tail = n.vertices.len() - 1;
        ops::connect(&mut n, 2, tail, (0.0, 0.0), (0.0, 0.0));
        ops::connect(&mut n, 1, 5, (0.0, 0.0), (0.0, 0.0));
        ops::connect(&mut n, 2, 6, (0.0, 0.0), (0.0, 0.0));
        assert_follows_the_cut(&n);
    }
}

#[test]
fn two_pieces_ending_at_the_same_points_leave_the_join_unclear() {
    // A broken loop (0 to 1 to 2) bridged at both ends to two points that two other pieces both
    // run between: which of them the fill follows is unclear, whatever order they are listed in.
    for order in [[0, 1, 2], [0, 2, 1], [1, 2, 0], [2, 1, 0], [1, 0, 2]] {
        let mut n = VectorNetwork::default();
        for (x, y) in [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 40.0), (40.0, 50.0), (0.0, 60.0), (-40.0, 50.0)] {
            n.vertices.push(Vertex::new(x, y));
        }
        for (a, b) in [(0, 1), (1, 2), (2, 0), (3, 4), (4, 5), (3, 6), (6, 5), (0, 3), (2, 5)] {
            n.segments.push(Segment::line(a, b));
        }
        let pieces = [vec![0, 1, 2], vec![3, 4], vec![5, 6]];
        n.regions = vec![Region { loops: order.iter().map(|&k| pieces[k].clone()).collect(), winding: WindingRule::EvenOdd, ..Default::default() }];
        ops::remove_segments(&mut n, &[2]);
        assert_eq!(n.regions[0].loops.len(), 3, "order {order:?}: nothing joined: {:?}", n.regions[0].loops);
    }
}

#[test]
fn cut_edges_deleted_and_drawn_again_take_the_fill() {
    for winding in [WindingRule::EvenOdd, WindingRule::NonZero] {
        let mut n = cut(winding);
        assert_follows_the_cut(&n);
        let edges = [seg_between(&n, 1, 5), seg_between(&n, 2, 6)];
        ops::remove_segments(&mut n, &edges);
        // Drawn again, one of them curved: the fill goes through both, not straight across.
        ops::connect(&mut n, 1, 5, (0.0, 0.0), (0.0, 0.0));
        ops::connect(&mut n, 2, 6, (-15.0, -5.0), (15.0, 5.0));
        let redrawn = [seg_between(&n, 1, 5), seg_between(&n, 2, 6)];
        assert!(redrawn.iter().all(|s| n.regions[0].loops[0].contains(s)), "the loop goes through the redrawn edges: {:?}", n.regions[0].loops);
        assert_follows_the_cut(&n);
    }
}

#[test]
fn regions_sharing_the_ring_each_follow_the_cut() {
    let mut n = ring(WindingRule::EvenOdd);
    let shared = n.regions[0].clone();
    n.regions.push(shared);
    ops::remove_segments(&mut n, &[1, 5]);
    ops::connect(&mut n, 1, 5, (0.0, 0.0), (0.0, 0.0));
    ops::connect(&mut n, 2, 6, (0.0, 0.0), (0.0, 0.0));
    for (r, region) in n.regions.iter().enumerate() {
        assert_eq!(region.loops.len(), 1, "region {r}: one loop through the cut's edges: {:?}", region.loops);
    }
    assert!(!filled(&n, CUT_OUT), "the cut-out section is empty");
}

#[test]
fn two_sections_cut_out_leave_two_bands_each_following_its_cuts() {
    // Both right and left sides cut out, each section's edges drawn: two loops (the top band and
    // the bottom band), both cut-outs and the hole empty.
    for winding in [WindingRule::EvenOdd, WindingRule::NonZero] {
        let mut n = ring(winding);
        ops::remove_segments(&mut n, &[1, 3, 5, 7]);
        for (a, b) in [(1, 5), (2, 6), (0, 4), (3, 7)] {
            ops::connect(&mut n, a, b, (0.0, 0.0), (0.0, 0.0));
        }
        assert_eq!(n.regions[0].loops.len(), 2, "{winding:?}: a top and a bottom band: {:?}", n.regions[0].loops);
        assert!(!filled(&n, CUT_OUT) && !filled(&n, (15.0, 100.0)), "{winding:?}: both cut-outs are empty");
        assert!(filled(&n, (100.0, 20.0)) && filled(&n, (100.0, 180.0)), "{winding:?}: both bands are filled");
        assert!(!filled(&n, HOLE), "{winding:?}: the hole stays empty");
    }
}
