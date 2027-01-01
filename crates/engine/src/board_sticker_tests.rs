//! Stickers on boards: `board.sticker` and the Stamp tool with a sticker picked place one at the
//! point, larger than a stamp, stuck to the object there; it follows that object, is resized and
//! turned with its picture, saves, syncs in live sessions, is one undo step, and refuses bad input.

use figcraft_doc::{BoardItem, NodeId, STAMP_SIZE, Sticker};
use figcraft_geom::Point;
use serde_json::json;

use crate::Session;
use crate::board_tests::{board, id, node};
use crate::collab_live_tests::Room;
use crate::tools::{PointerEvent, PointerKind, ToolId};

/// What sticker `k` sits on.
fn on(s: &Session, k: NodeId) -> Option<NodeId> {
    match node(s, k).board.clone() {
        Some(BoardItem::Sticker { on, .. }) => on,
        other => panic!("not a sticker: {other:?}"),
    }
}

fn centre(s: &Session, k: NodeId) -> Point {
    s.doc().unwrap().world_bounds(k).unwrap().center()
}

fn stickers(s: &Session) -> Vec<NodeId> {
    s.doc().unwrap().nodes().filter(|n| matches!(n.board, Some(BoardItem::Sticker { .. }))).map(|n| n.id).collect()
}

#[test]
fn a_sticker_lands_at_the_point_larger_than_a_stamp_and_stuck_to_the_object_there() {
    let mut s = board();
    s.prefs.user_name = "Grace".into();
    let a = id(&s.execute("board.sticky", &json!({"x": 0, "y": 0})).unwrap(), "id");
    let steps = s.undo_depth().0;
    let r = s.execute("board.sticker", &json!({"name": "rocket", "x": 60, "y": 80})).unwrap();
    let k = id(&r, "id");
    assert_eq!(r["name"], "rocket");
    assert_eq!(s.undo_depth().0, steps + 1, "one undo step");
    assert_eq!(s.selection(), vec![k]);
    let n = node(&s, k);
    assert_eq!(n.board, Some(BoardItem::Sticker { sticker: Some(Sticker::Rocket), author: "Grace".into(), on: Some(a) }));
    assert_eq!(centre(&s, k), Point::new(60.0, 80.0));
    assert!(n.width > STAMP_SIZE && n.height > STAMP_SIZE, "larger than a stamp");
    assert!(n.children.len() > 1, "its picture's parts");
    let px = figcraft_render::render_node(s.doc().unwrap(), k, 1.0).unwrap();
    assert!(px.data().chunks(4).any(|p| p[3] == 255), "it draws");
    // On the empty board it sits on nothing; with no point it goes in the middle of the view.
    let free = id(&s.execute("board.sticker", &json!({"name": "Sun sticker", "x": 900, "y": 900})).unwrap(), "id");
    assert_eq!(on(&s, free), None);
    let view = Point::new(s.ds().unwrap().view.cx, s.ds().unwrap().view.cy);
    let middle = id(&s.execute("board.sticker", &json!({"name": "SMILE"})).unwrap(), "id");
    assert_eq!(centre(&s, middle), view);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(!stickers(&s).contains(&middle), "undo takes it away");
}

#[test]
fn every_listed_sticker_places() {
    let mut s = board();
    let list = s.execute("board.stickers", &json!({})).unwrap();
    let ids: Vec<&str> = list.as_array().unwrap().iter().map(|k| k["id"].as_str().unwrap()).collect();
    assert_eq!(ids.len(), Sticker::ALL.len());
    for (i, k) in ids.iter().enumerate() {
        let r = s.execute("board.sticker", &json!({"name": k, "x": i as f64 * 200.0, "y": 0})).unwrap();
        assert_eq!(r["name"], *k);
    }
    assert_eq!(stickers(&s).len(), ids.len());
}

#[test]
fn a_sticker_follows_its_object_and_sticks_to_what_it_is_dragged_onto() {
    let mut s = board();
    let a = id(&s.execute("board.sticky", &json!({"x": 0, "y": 0})).unwrap(), "id");
    let b = id(&s.execute("board.sticky", &json!({"x": 400, "y": 0})).unwrap(), "id");
    let k = id(&s.execute("board.sticker", &json!({"name": "sun", "x": 100, "y": 100})).unwrap(), "id");
    assert_eq!(on(&s, k), Some(a));
    s.execute("transform.move", &json!({"ids": [a], "dx": 30, "dy": 200})).unwrap();
    assert_eq!(centre(&s, k), Point::new(130.0, 300.0), "it moves with its sticky");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(centre(&s, k), Point::new(100.0, 100.0), "and back with it, in one step");
    // Dragged onto the other sticky it sticks to that one, and follows it alone.
    s.execute("transform.move", &json!({"ids": [k], "dx": 400, "dy": 0})).unwrap();
    assert_eq!(on(&s, k), Some(b));
    s.execute("transform.move", &json!({"ids": [a], "dx": 0, "dy": 500})).unwrap();
    s.execute("transform.move", &json!({"ids": [b], "dx": 0, "dy": 100})).unwrap();
    assert_eq!(centre(&s, k), Point::new(500.0, 200.0));
    // A stamp placed on the sticker sticks to the sticky under both, not to the sticker.
    let st = id(&s.execute("board.stamp", &json!({"x": 500, "y": 200, "stamp": "star"})).unwrap(), "id");
    assert!(matches!(node(&s, st).board, Some(BoardItem::Stamp { on: Some(o), .. }) if o == b));
    // Its sticky deleted, it stays where it is, on nothing.
    s.execute("edit.delete", &json!({"ids": [b]})).unwrap();
    assert_eq!((on(&s, k), centre(&s, k)), (None, Point::new(500.0, 200.0)));
}

#[test]
fn a_sticker_resizes_and_turns_with_its_picture_and_keeps_following() {
    let mut s = board();
    let a = id(&s.execute("board.sticky", &json!({"x": 0, "y": 0})).unwrap(), "id");
    let k = id(&s.execute("board.sticker", &json!({"name": "coffee", "x": 100, "y": 100})).unwrap(), "id");
    let picture = |s: &Session| {
        let doc = s.doc().unwrap();
        doc.node(k).unwrap().children.iter().map(|c| doc.world_bounds(*c).unwrap()).reduce(|x, y| x.union(y)).unwrap()
    };
    let small = picture(&s);
    s.execute("transform.resize", &json!({"ids": [k], "width": 220, "height": 220, "anchor": "c"})).unwrap();
    let big = picture(&s);
    assert!(big.width() > small.width() * 2.0 && big.height() > small.height() * 2.0, "the picture grows with it: {small:?} → {big:?}");
    s.execute("transform.rotate", &json!({"ids": [k], "degrees": 30})).unwrap();
    let turned = s.doc().unwrap().world_transform(k).as_coeffs();
    assert!(turned[1].abs() > 0.1, "turned");
    assert_eq!(on(&s, k), Some(a), "still on its sticky");
    let was = centre(&s, k);
    s.execute("transform.move", &json!({"ids": [a], "dx": 50, "dy": 0})).unwrap();
    let now = centre(&s, k);
    assert!((now.x - was.x - 50.0).abs() < 1e-6 && (now.y - was.y).abs() < 1e-6, "{was:?} → {now:?}");
}

#[test]
fn the_stamp_tool_places_the_sticker_picked_until_a_stamp_is_picked() {
    let mut s = board();
    s.execute("tool.stamp", &json!({"sticker": "rainbow"})).unwrap();
    assert_eq!((s.tool.tool, s.tool.board.sticker.clone()), (ToolId::Stamp, Some(Sticker::Rainbow.into())));
    let steps = s.undo_depth().0;
    for x in [100.0, 400.0] {
        s.pointer(&PointerEvent::at(PointerKind::Down, x, 100.0, 1.0)).unwrap();
        s.pointer(&PointerEvent::at(PointerKind::Up, x, 100.0, 1.0)).unwrap();
    }
    let placed = stickers(&s);
    assert_eq!(placed.len(), 2, "one per click, the tool staying");
    assert_eq!(centre(&s, placed[0]), Point::new(100.0, 100.0));
    assert_eq!(s.undo_depth().0, steps + 2, "one undo step each");
    assert_eq!(s.tool.tool, ToolId::Stamp);
    // Picking a stamp goes back to stamps.
    s.execute("tool.stamp", &json!({"stamp": "check"})).unwrap();
    assert_eq!(s.tool.board.sticker, None);
    s.pointer(&PointerEvent::at(PointerKind::Down, 700.0, 100.0, 1.0)).unwrap();
    s.pointer(&PointerEvent::at(PointerKind::Up, 700.0, 100.0, 1.0)).unwrap();
    assert_eq!(stickers(&s).len(), 2);
    assert!(s.doc().unwrap().nodes().any(|n| matches!(n.board, Some(BoardItem::Stamp { .. }))));
}

#[test]
fn a_sticker_survives_saving_and_reloading() {
    let mut s = board();
    let a = id(&s.execute("board.sticky", &json!({"x": 0, "y": 0})).unwrap(), "id");
    let k = id(&s.execute("board.sticker", &json!({"name": "idea", "x": 100, "y": 100})).unwrap(), "id");
    s.execute("transform.rotate", &json!({"ids": [k], "degrees": 15})).unwrap();
    let (doc, _) = figcraft_format::from_json(&figcraft_format::to_json(s.doc().unwrap()).unwrap().to_string()).unwrap();
    let (back, was) = (doc.node(k).unwrap(), node(&s, k));
    assert_eq!((&back.board, back.transform, back.children.len()), (&was.board, was.transform, was.children.len()));
    assert!(matches!(back.board, Some(BoardItem::Sticker { sticker: Some(Sticker::Idea), on: Some(o), .. }) if o == a));
}

#[test]
fn stickers_sync_in_live_sessions() {
    let mut s = board();
    let a = id(&s.execute("board.sticky", &json!({"x": 0, "y": 0})).unwrap(), "id");
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 11);
    let k = id(&room.s(1).execute("board.sticker", &json!({"name": "smile", "x": 50, "y": 50})).unwrap(), "id");
    room.settle();
    room.check();
    // The other person moves the sticky: everyone sees the sticker go with it.
    room.s(0).execute("transform.move", &json!({"ids": [a], "dx": 0, "dy": 300})).unwrap();
    room.settle();
    room.check();
    let doc = room.server.document();
    assert!(matches!(doc.node(k).unwrap().board, Some(BoardItem::Sticker { sticker: Some(Sticker::Smile), on: Some(o), .. }) if o == a));
    assert_eq!(doc.world_bounds(k).unwrap().center(), Point::new(50.0, 350.0));
}

#[test]
fn stickers_refuse_bad_input_and_design_files() {
    let mut s = board();
    for p in [
        json!({}),
        json!({"name": "skull"}),
        json!({"name": 7}),
        json!({"name": "sun", "x": "far"}),
        json!({"name": "sun", "x": 1e300, "y": 0}),
        json!({"name": "sun", "x": 0, "y": f64::MAX}),
    ] {
        assert!(s.execute("board.sticker", &p).is_err(), "{p}");
    }
    assert!(stickers(&s).is_empty());
    // A refused tool call keeps what was picked.
    s.execute("tool.stamp", &json!({"sticker": "sun"})).unwrap();
    for p in [
        json!({"sticker": "skull"}),
        json!({"sticker": {"name": "rocket"}}),
        json!({"sticker": ["rocket"]}),
        json!({"sticker": 3}),
        json!({"sticker": "sun", "stamp": "heart"}),
        json!({"stamp": "skull"}),
    ] {
        assert!(s.execute("tool.stamp", &p).is_err(), "{p}");
    }
    assert_eq!(s.tool.board.sticker, Some(Sticker::Sun.into()));
    let mut d = Session::new();
    d.execute("file.new", &json!({})).unwrap();
    assert!(d.execute("board.sticker", &json!({"name": "sun", "x": 0, "y": 0})).is_err());
}
