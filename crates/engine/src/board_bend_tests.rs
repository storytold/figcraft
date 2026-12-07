//! A straight board connector's own bend points: dragged out of the middle of a run, dragged
//! again, double-clicked away or removed by command; kept as either end moves, saved with the file.

use figcraft_doc::{ConnectorPath, MAX_RUNS, NodeId};
use figcraft_geom::Point;
use serde_json::{Value, json};

use crate::Session;
use crate::board::selected_connector_handles;
use crate::board_tests::{board, connector, drawn, id, near};
use crate::tools::{PointerEvent, PointerKind};

/// Shapes a (at the origin) and b (to its right), 100 × 100, joined by a straight line whose ends
/// take the sides facing where it goes.
fn joined() -> (Session, NodeId, NodeId, NodeId) {
    let mut s = board();
    let mut shape = |x: f64| id(&s.execute("board.shape", &json!({"x": x, "y": 0, "width": 100, "height": 100})).unwrap(), "id");
    let (a, b) = (shape(0.0), shape(300.0));
    let k = id(&s.execute("board.connector", &json!({"from": a, "to": b, "style": "straight"})).unwrap(), "id");
    (s, a, b, k)
}

fn reshape(s: &mut Session, k: NodeId, portion: f64, p: Point) -> crate::Result<Value> {
    s.execute("board.reshape", &json!({"id": k, "portion": portion, "x": p.x, "y": p.y}))
}

fn pt(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

fn nudge(s: &mut Session, id: NodeId, dx: f64, dy: f64) {
    s.execute("select.set", &json!({"ids": [id]})).unwrap();
    s.execute("transform.nudge", &json!({"dx": dx, "dy": dy})).unwrap();
}

fn press(s: &mut Session, kind: PointerKind, p: Point) {
    s.pointer(&PointerEvent::at(kind, p.x, p.y, 1.0)).unwrap();
}

fn double_click(s: &mut Session, p: Point) {
    for kind in [PointerKind::Down, PointerKind::Up, PointerKind::Down, PointerKind::DoubleClick, PointerKind::Up] {
        press(s, kind, p);
    }
}

#[test]
fn a_bend_stays_on_the_line_as_either_end_moves() {
    let (mut s, a, b, k) = joined();
    assert_eq!(drawn(&s, k).len(), 2);
    let undo = s.undo_depth().0;
    reshape(&mut s, k, 0.0, pt(200.0, -200.0)).unwrap();
    let line = drawn(&s, k);
    assert_eq!(line.len(), 3, "{line:?}");
    assert!(near(line[1], pt(200.0, -200.0)), "it runs through the bend: {line:?}");
    assert!(line[0].y < 0.0 && line[2].y < 0.0, "the ends leave by the sides facing the bend: {line:?}");
    assert_eq!(s.undo_depth().0, undo + 1, "one undo step");
    // Either end moving takes the bend along by half as much: it stays the line's.
    nudge(&mut s, b, 100.0, 0.0);
    let line = drawn(&s, k);
    assert_eq!(line.len(), 3, "{line:?}");
    assert!(near(line[1], pt(250.0, -200.0)), "{line:?}");
    assert!((400.0..=500.0).contains(&line[2].x), "the end stays on b: {line:?}");
    nudge(&mut s, a, 0.0, 40.0);
    let line = drawn(&s, k);
    assert!(line.len() == 3 && near(line[1], pt(250.0, -180.0)), "{line:?}");
    for _ in 0..3 {
        s.undo().unwrap();
    }
    assert_eq!((drawn(&s, k).len(), connector(&s, k).path), (2, None), "all undone");
}

#[test]
fn bends_are_added_in_order_moved_and_removed() {
    let (mut s, _, _, k) = joined();
    reshape(&mut s, k, 0.0, pt(200.0, -100.0)).unwrap();
    let handles = selected_connector_handles(s.doc().unwrap(), &[k], 1.0);
    assert_eq!(handles.iter().map(|h| h.0).collect::<Vec<_>>(), [0, 1, 2], "a run's middle, the bend, the next run's middle");
    assert!(near(handles[1].1, pt(200.0, -100.0)));
    // The second run's middle adds a bend after the first; the first bend moves on its own.
    reshape(&mut s, k, 2.0, pt(260.0, -60.0)).unwrap();
    reshape(&mut s, k, 1.0, pt(150.0, -120.0)).unwrap();
    let line = drawn(&s, k);
    assert!(line.len() == 4 && near(line[1], pt(150.0, -120.0)) && near(line[2], pt(260.0, -60.0)), "{line:?}");
    let left = s.execute("board.removeBend", &json!({"id": k, "bend": 0})).unwrap();
    assert_eq!(left["bends"], 1);
    let line = drawn(&s, k);
    assert!(line.len() == 3 && near(line[1], pt(260.0, -60.0)), "{line:?}");
    s.execute("board.removeBend", &json!({"id": k})).unwrap();
    assert_eq!((drawn(&s, k).len(), connector(&s, k).path), (2, None), "every bend gone: straight again");
}

#[test]
fn only_a_straight_lines_own_bends_are_removed_or_moved() {
    let (mut s, a, b, k) = joined();
    assert!(s.execute("board.removeBend", &json!({"id": k})).is_err(), "no bends yet");
    reshape(&mut s, k, 0.0, pt(200.0, -100.0)).unwrap();
    let before = connector(&s, k);
    for junk in
        [json!({"id": k, "bend": 1}), json!({"id": k, "bend": -1}), json!({"id": k, "bend": 0.5}), json!({"id": k, "bend": "one"}), json!({"id": a})]
    {
        assert!(s.execute("board.removeBend", &junk).is_err(), "{junk}");
    }
    for (portion, p) in [(3.0, pt(0.0, 0.0)), (5.0, pt(0.0, 0.0)), (0.0, pt(f64::MAX, 0.0)), (1.0, pt(f64::NAN, 0.0))] {
        assert!(reshape(&mut s, k, portion, p).is_err(), "{portion} {p:?}");
    }
    assert_eq!(connector(&s, k), before);
    let elbow = id(&s.execute("board.connector", &json!({"from": a, "to": b, "style": "elbow"})).unwrap(), "id");
    assert!(s.execute("board.removeBend", &json!({"id": elbow})).is_err(), "an elbow has runs, not bends");
}

/// A line takes as many bends as a path takes runs, and no more.
#[test]
fn a_line_has_a_limit_of_bends() {
    let (mut s, _, _, k) = joined();
    let added = (0..80).filter(|i| reshape(&mut s, k, 0.0, pt(110.0 + 2.0 * f64::from(*i), -50.0)).is_ok()).count();
    assert!(added < 80, "{added}");
    assert!(drawn(&s, k).len() <= MAX_RUNS + 1);
}

/// On the canvas: the line's middle dragged makes a bend (shown while dragged, one undo step), a
/// double-click on the bend takes it away, and a double-click on the middle still adds a label.
#[test]
fn a_bend_is_dragged_out_of_the_middle_and_double_clicked_away() {
    let (mut s, _, _, k) = joined();
    s.execute("select.set", &json!({"ids": [k]})).unwrap();
    let [(0, mid)] = selected_connector_handles(s.doc().unwrap(), &[k], 1.0)[..] else { panic!("one handle in the middle") };
    let undo = s.undo_depth().0;
    press(&mut s, PointerKind::Down, mid);
    press(&mut s, PointerKind::Move, pt(200.0, -150.0));
    assert_eq!(drawn(&s, k).len(), 3, "shown as it will be");
    press(&mut s, PointerKind::Up, pt(200.0, -150.0));
    assert_eq!((drawn(&s, k).len(), s.undo_depth().0), (3, undo + 1));
    let handles = selected_connector_handles(s.doc().unwrap(), &[k], 1.0);
    let bend = handles[1].1;
    assert_eq!(crate::board::bend_of(s.doc().unwrap(), k, handles[1].0), Some(0));
    double_click(&mut s, bend);
    assert_eq!((drawn(&s, k).len(), connector(&s, k).path), (2, None), "the bend went");
    assert_eq!(s.undo_depth().0, undo + 2, "in one more undo step");
    double_click(&mut s, mid);
    assert!(crate::board::label_of(s.doc().unwrap(), k).is_some(), "a label, as before");
    assert_eq!(connector(&s, k).path, None, "and no bend");
}

/// Bends are saved; moving an end to something else keeps them (they are the user's, not the
/// route's); another line style bends through the point halfway along them.
#[test]
fn bends_are_saved_and_kept_when_an_end_is_moved_elsewhere() {
    let (mut s, _, _, k) = joined();
    reshape(&mut s, k, 0.0, pt(200.0, -100.0)).unwrap();
    let c = connector(&s, k);
    assert!(matches!(&c.path, Some(ConnectorPath::Bends { at }) if at.len() == 1), "{c:?}");
    let saved = serde_json::to_value(&c).unwrap();
    assert_eq!(serde_json::from_value::<figcraft_doc::Connector>(saved).unwrap(), c);
    let other = id(&s.execute("board.shape", &json!({"x": 300, "y": -400, "width": 100, "height": 100})).unwrap(), "id");
    s.execute("board.reattach", &json!({"id": k, "end": "to", "target": other})).unwrap();
    assert_eq!(drawn(&s, k).len(), 3, "the bend stays");
    s.execute("board.setStyle", &json!({"ids": [k], "style": "elbow"})).unwrap();
    assert!(matches!(connector(&s, k).path, Some(ConnectorPath::Runs { .. })), "bent as an elbow");
}

/// An end that names its side (as the connector tool's do) still turns to face the bend next to
/// it, so a bend dragged behind a shape doesn't pull the line across it; the same after the end is
/// reattached by its side. An end placed on its layer by hand stays where it was placed.
#[test]
fn ends_that_name_a_side_turn_to_face_their_bends() {
    let mut s = board();
    let mut shape = |x: f64| id(&s.execute("board.shape", &json!({"x": x, "y": 0, "width": 100, "height": 100})).unwrap(), "id");
    let (a, b) = (shape(0.0), shape(300.0));
    let p = json!({"from": a, "fromSide": "right", "to": b, "toSide": "top", "style": "straight"});
    let k = id(&s.execute("board.connector", &p).unwrap(), "id");
    reshape(&mut s, k, 0.0, pt(50.0, 300.0)).unwrap();
    let line = drawn(&s, k);
    assert_eq!(line.len(), 3, "{line:?}");
    assert!(near(line[0], pt(50.0, 104.0)), "a leaves by its bottom, toward the bend: {line:?}");
    assert!(near(line[2], pt(296.0, 50.0)), "b is reached by its left, toward the bend: {line:?}");
    s.execute("board.reattach", &json!({"id": k, "end": "to", "target": b, "side": "top", "at": [0.5, 0.25]})).unwrap();
    assert!(near(drawn(&s, k)[2], pt(350.0, 25.0)), "placed by hand: {:?}", drawn(&s, k));
    s.execute("board.reattach", &json!({"id": k, "end": "to", "target": b, "side": "right"})).unwrap();
    let line = drawn(&s, k);
    assert!(line.len() == 3 && near(line[2], pt(296.0, 50.0)), "reattached by its side, it faces the bend: {line:?}");
}
