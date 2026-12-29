//! Elbow connectors going around the objects in their way (#1707), on a board: as they are made,
//! when an object is moved into or out of their way, and when one is deleted.

use figcraft_doc::NodeId;
use figcraft_geom::{Point, Rect};
use serde_json::json;

use crate::Session;
use crate::board_tests::{board, drawn, id};

/// Whether the right-angled route `pts` runs through the inside of `r`.
fn through(pts: &[Point], r: Rect) -> bool {
    pts.windows(2).any(|s| {
        let (a, b) = (s[0], s[1]);
        a.x.min(b.x) < r.x1 - 0.5 && a.x.max(b.x) > r.x0 + 0.5 && a.y.min(b.y) < r.y1 - 0.5 && a.y.max(b.y) > r.y0 + 0.5
    })
}

fn bounds(s: &Session, n: NodeId) -> Rect {
    s.doc().unwrap().world_bounds(n).unwrap()
}

fn shape(s: &mut Session, text: &str, x: f64, y: f64, w: f64, h: f64) -> NodeId {
    id(&s.execute("board.shape", &json!({"shape": "rectangle", "text": text, "x": x, "y": y, "width": w, "height": h})).unwrap(), "id")
}

fn elbow(s: &mut Session, from: NodeId, to: NodeId) -> NodeId {
    id(&s.execute("board.connector", &json!({"from": from, "to": to, "style": "elbow"})).unwrap(), "id")
}

/// The issue's board: one shape on the left joined to three stacked on the right; no connector
/// runs through a shape it doesn't join.
#[test]
fn elbows_go_around_the_shapes_between_their_ends() {
    let mut s = board();
    let left = shape(&mut s, "Sign up", 0.0, 0.0, 320.0, 120.0);
    let right = [180.0, 420.0, 660.0].map(|y| shape(&mut s, "Role", 520.0, y, 280.0, 120.0));
    let lines = right.map(|r| elbow(&mut s, left, r));
    for (i, line) in lines.iter().enumerate() {
        let pts = drawn(&s, *line);
        for (j, other) in right.iter().enumerate() {
            assert!(i == j || !through(&pts, bounds(&s, *other)), "connector {i} runs through shape {j}: {pts:?}");
        }
    }
}

/// A shape moved into an elbow's way sends it around; moved away, or deleted, the elbow takes the
/// short way again.
#[test]
fn an_elbow_follows_the_shapes_moved_into_and_out_of_its_way() {
    let mut s = board();
    let a = shape(&mut s, "A", 0.0, 0.0, 100.0, 60.0);
    let b = shape(&mut s, "B", 600.0, 0.0, 100.0, 60.0);
    let line = elbow(&mut s, a, b);
    let short = drawn(&s, line);
    let block = shape(&mut s, "In the way", 300.0, 2000.0, 80.0, 200.0);
    assert_eq!(drawn(&s, line), short, "far away, nothing changes");
    s.execute("node.set", &json!({"id": block, "props": {"y": -70}})).unwrap();
    let around = drawn(&s, line);
    assert!(!through(&around, bounds(&s, block)), "around it: {around:?}");
    assert_eq!((around.first(), around.last()), (short.first(), short.last()), "the same ends");
    s.execute("node.set", &json!({"id": block, "props": {"y": 2000}})).unwrap();
    assert_eq!(drawn(&s, line), short, "moved away: the short way");
    s.execute("node.set", &json!({"id": block, "props": {"y": -70}})).unwrap();
    s.execute("edit.delete", &json!({"ids": [block]})).unwrap();
    assert_eq!(drawn(&s, line), short, "deleted: the short way");
}
