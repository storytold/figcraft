//! The More shapes sets: `board.shapes` lists and searches them, and every kind it lists is a
//! shape with text `board.shape` places, that a connector attaches to, that saves, syncs in a live
//! session and draws its own outline.

use figcraft_doc::{BoardItem, BoardShape, NodeId};
use serde_json::{Value, json};

use crate::Session;
use crate::board_tests::{board, connector, id, node};
use crate::collab_live_tests::Room;

/// The kinds `board.shapes` lists for `query`.
fn listed(s: &mut Session, query: Value) -> Vec<String> {
    let sets = s.execute("board.shapes", &json!({"query": query})).unwrap();
    sets.as_array().unwrap().iter().flat_map(|set| set["shapes"].as_array().unwrap().iter().map(|b| b["id"].as_str().unwrap().to_string())).collect()
}

fn outline(s: &Session, id: NodeId) -> Option<BoardShape> {
    match node(s, id).board {
        Some(BoardItem::Shape { shape, .. }) => Some(shape),
        _ => None,
    }
}

#[test]
fn searching_lists_the_database_in_its_sets_and_leaves_out_the_rest() {
    let mut s = board();
    let sets = s.execute("board.shapes", &json!({"query": "data"})).unwrap();
    let names: Vec<&str> = sets.as_array().unwrap().iter().map(|k| k["set"].as_str().unwrap()).collect();
    assert!(names.contains(&"architecture") && names.contains(&"flowchart"), "{sets}");
    assert!(listed(&mut s, json!("data")).iter().all(|b| b == "database"), "only what the search finds");
    let all = listed(&mut s, Value::Null);
    assert!(all.len() > listed(&mut s, json!("cloud")).len() && all.contains(&"server".to_string()));
    assert!(listed(&mut s, json!("nothing like it")).is_empty());
    assert!(s.execute("board.shapes", &json!({"query": 5})).is_err());
}

#[test]
fn every_listed_kind_places_a_shape_with_text() {
    let mut s = board();
    for kind in listed(&mut s, Value::Null) {
        let r = s.execute("board.shape", &json!({"shape": kind, "x": 0, "y": 0, "text": "Step"})).unwrap();
        let sh = id(&r, "id");
        assert_eq!(outline(&s, sh).map(BoardShape::id), Some(kind.as_str()));
        assert_eq!(node(&s, id(&r, "text")).kind.text().map(|t| t.characters.as_str()), Some("Step"), "{kind}");
    }
}

/// A server joined to a cloud: the connector attaches to both, follows a move, and everything
/// comes back the same from a saved file.
#[test]
fn a_more_shape_takes_connectors_and_saves() {
    let mut s = board();
    let server = id(&s.execute("board.shape", &json!({"shape": "server", "x": 0, "y": 0, "text": "API"})).unwrap(), "id");
    let cloud = id(&s.execute("board.shape", &json!({"shape": "cloud", "x": 400, "y": 0})).unwrap(), "id");
    let c = id(&s.execute("board.connector", &json!({"from": server, "to": cloud})).unwrap(), "id");
    let k = connector(&s, c);
    assert_eq!((k.from.node(), k.to.node()), (Some(server), Some(cloud)));
    let before = s.doc().unwrap().world_bounds(c).unwrap();
    s.execute("transform.move", &json!({"ids": [cloud], "dx": 0, "dy": 300})).unwrap();
    assert!(s.doc().unwrap().world_bounds(c).unwrap().height() > before.height(), "the connector follows the cloud");

    let bytes = figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
    let (back, _) = figcraft_format::load_bytes(&bytes).unwrap();
    for sh in [server, cloud] {
        assert_eq!(back.node(sh).unwrap().board, node(&s, sh).board);
    }
    assert_eq!(back.node(c).unwrap().board, node(&s, c).board);
}

/// A connector attached to any side of a further shape ends just outside its drawn outline, not
/// in empty space beside it.
#[test]
fn connectors_end_at_the_drawn_outline_of_every_side() {
    use figcraft_geom::Point;
    use figcraft_geom::kurbo::ParamCurveNearest;
    let mut s = board();
    for (i, b) in BoardShape::MORE.into_iter().enumerate() {
        let (x, y) = (i as f64 * 1000.0, 0.0);
        let sh = id(&s.execute("board.shape", &json!({"shape": b.id(), "x": x, "y": y})).unwrap(), "id");
        let n = node(&s, sh);
        let outline = figcraft_geom::Affine::translate((x, y)) * b.path(n.width, n.height);
        let centre = Point::new(x + n.width / 2.0, y + n.height / 2.0);
        for (side, far) in [("top", (0.0, -600.0)), ("right", (600.0, 0.0)), ("bottom", (0.0, 600.0)), ("left", (-600.0, 0.0))] {
            let to = json!({"x": centre.x + far.0, "y": centre.y + far.1});
            let c = id(&s.execute("board.connector", &json!({"from": sh, "fromSide": side, "to": to})).unwrap(), "id");
            assert_eq!(connector(&s, c).from.node(), Some(sh));
            let end = crate::board_tests::drawn(&s, c)[0];
            let d = outline.segments().map(|seg| seg.nearest(end, 1e-9).distance_sq).fold(f64::INFINITY, f64::min).sqrt();
            assert!(d <= figcraft_doc::END_GAP + 5.0, "{} {side}: the line ends {d:.1} from the outline", b.id());
        }
    }
}

#[test]
fn more_shapes_sync_in_live_sessions() {
    let s = board();
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 5);
    let user = id(&room.s(1).execute("board.shape", &json!({"shape": "user", "x": 0, "y": 0, "text": "Customer"})).unwrap(), "id");
    room.settle();
    room.check();
    room.s(0).execute("board.setStyle", &json!({"ids": [user], "shape": "mobileDevice"})).unwrap();
    room.settle();
    room.check();
    assert!(matches!(room.server.document().node(user).unwrap().board, Some(BoardItem::Shape { shape: BoardShape::MobileDevice, .. })));
}

/// The outline draws as its own: the lines inside a server show where a plain rectangle's fill is
/// even.
#[test]
fn a_more_shape_draws_its_inside_lines() {
    let mut s = board();
    let at = |kind: &str, s: &mut Session| id(&s.execute("board.shape", &json!({"shape": kind, "x": 0, "y": 0})).unwrap(), "id");
    let (server, plain) = (at("server", &mut s), at("rectangle", &mut s));
    let doc = s.doc().unwrap();
    let px = |n| figcraft_render::render_node(doc, n, 1.0).unwrap().data().to_vec();
    let (a, b) = (px(server), px(plain));
    assert_eq!(a.len(), b.len());
    assert!(a.chunks(4).any(|p| p[3] == 255), "it draws");
    assert_ne!(a, b, "its slots and light show");
}
