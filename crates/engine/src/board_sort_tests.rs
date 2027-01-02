use figcraft_doc::NodeKind;
use serde_json::json;

use crate::board_tests::{board, id, node};
use crate::collab_live_tests::Room;

#[test]
fn board_sort_groups_original_notes_and_stamps_and_undoes_once() {
    let mut s = board();
    let mut ids = Vec::new();
    for (i, (author, color)) in [("Ada", "blue"), ("Bea", "yellow"), ("Ada", "blue")].into_iter().enumerate() {
        let note = s.execute("board.sticky", &json!({"x": i * 400, "author": author, "color": color, "text": "Idea"})).unwrap();
        ids.push(id(&note, "id"));
    }
    let stamp = id(&s.execute("board.stamp", &json!({"x": 40, "y": 40})).unwrap(), "id");
    let before = s.doc().unwrap().clone();
    for (by, first, second) in [("color", "blue", "yellow"), ("author", "Ada", "Bea"), ("stamps", "1 stamp", "0 stamps")] {
        s.set_selection(ids.clone());
        let section = id(&s.execute("board.sort", &json!({"by": by})).unwrap(), "id");
        let doc = s.doc().unwrap();
        let n = doc.get(section).unwrap();
        assert!(matches!(n.kind, NodeKind::Section { .. }));
        assert_eq!(n.children.len(), 2);
        assert!(doc.world_bounds(section).unwrap().x0 > before.bounds_of(&ids).unwrap().x1);
        for (index, note) in ids.iter().enumerate() {
            let group = doc.get(doc.get(*note).unwrap().parent.unwrap()).unwrap();
            assert!(n.children.contains(&group.id));
            let expected = if index == 0 || (index == 2 && by != "stamps") { first } else { second };
            assert_eq!(group.name, expected);
            assert!(group.children.iter().any(|id| doc.get(*id).unwrap().kind.text().is_some_and(|t| t.characters == expected)));
            let text = crate::board::text_of(doc, *note).unwrap();
            assert_eq!(doc.get(text).unwrap().kind.text().unwrap().characters, "Idea");
        }
        assert_eq!(doc.get(stamp).unwrap().board, before.get(stamp).unwrap().board);
        let center = doc.world_bounds(stamp).unwrap().center();
        let bounds = doc.world_bounds(ids[0]).unwrap();
        assert!((center.x - bounds.x0 - 40.0).abs() < 0.01 && (center.y - bounds.y0 - 40.0).abs() < 0.01);
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(!s.doc().unwrap().contains(section));
        for id in ids.iter().chain([&stamp]) {
            assert_eq!(node(&s, *id), *before.get(*id).unwrap());
        }
    }
}

#[test]
fn board_sort_wraps_groups_in_rows_and_keeps_tall_notes_inside() {
    let mut s = board();
    let mut ids = Vec::new();
    for (i, author) in ["A", "A", "A", "B", "C"].into_iter().enumerate() {
        let text = if i == 0 { "tall note\n".repeat(20) } else { "note".into() };
        let params = json!({"x": i * 400, "author": author, "text": text});
        ids.push(id(&s.execute("board.sticky", &params).unwrap(), "id"));
    }
    let section = id(&s.execute("board.sort", &json!({"by":"author", "ids":ids})).unwrap(), "id");
    let doc = s.doc().unwrap();
    let bounds = |id| doc.world_bounds(id).unwrap();
    let groups = &doc.get(section).unwrap().children;
    assert_eq!(groups.len(), 3);
    assert!(bounds(groups[0]).x1 < bounds(groups[1]).x0);
    assert!(bounds(groups[0]).y1 < bounds(groups[2]).y0);
    assert!(bounds(ids[0]).y1 < bounds(ids[2]).y0);
    for note in ids {
        let group = bounds(doc.get(note).unwrap().parent.unwrap());
        assert_eq!(group.union(bounds(note)), group);
        assert_eq!(bounds(section).union(group), bounds(section));
    }
}

#[test]
fn board_sort_validates_targets_and_syncs_the_section() {
    let mut s = board();
    let a = id(&s.execute("board.sticky", &json!({"author": false})).unwrap(), "id");
    let b = id(&s.execute("board.sticky", &json!({"x": 400, "author": false})).unwrap(), "id");
    let stamp = id(&s.execute("board.stamp", &json!({"x": 36, "y": 50})).unwrap(), "id");
    let count = s.doc().unwrap().nodes().count();
    for params in [
        json!({"by": "author", "ids": [a, stamp]}),
        json!({"by": "author", "ids": [a, b, stamp]}),
        json!({"by": "color", "ids": [a,a]}),
        json!({"by":"size","ids":[a,b]}),
    ] {
        assert!(s.execute("board.sort", &params).is_err());
        assert_eq!(s.doc().unwrap().nodes().count(), count);
    }
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 11);
    let section = id(&room.s(0).execute("board.sort", &json!({"by": "author", "ids": [a,b]})).unwrap(), "id");
    room.settle();
    room.check();
    let doc = room.s(1).doc().unwrap();
    let groups = &doc.get(section).unwrap().children;
    assert_eq!(groups.len(), 1);
    assert_eq!(doc.get(groups[0]).unwrap().name, "No author");
    assert_eq!(doc.get(stamp).unwrap().parent, Some(groups[0]));
    assert_eq!(doc.get(stamp).unwrap().board, s.doc().unwrap().get(stamp).unwrap().board);
    for note in [a, b] {
        assert_eq!(doc.get(note).unwrap().parent, Some(groups[0]));
    }
    // Without ids, a selection taking a selected sticky's stamp (a marquee's) sorts the stickies.
    s.set_selection(vec![a, b, stamp]);
    let section = id(&s.execute("board.sort", &json!({"by": "stamps"})).unwrap(), "id");
    let doc = s.doc().unwrap();
    assert_eq!(doc.get(section).unwrap().children.len(), 2);
    assert_eq!(on(&s, stamp), Some(a));
}

#[test]
fn board_sort_by_color_takes_the_colour_a_sticky_shows() {
    let mut s = board();
    let a = id(&s.execute("board.sticky", &json!({"color": "yellow"})).unwrap(), "id");
    let b = id(&s.execute("board.sticky", &json!({"x": 400, "color": "blue"})).unwrap(), "id");
    let paint = |name| figcraft_color::Paint::solid(figcraft_doc::board_color(name).unwrap());
    let mut hidden = paint("yellow");
    hidden.visible = false;
    // Blue covering yellow on one, a hidden yellow over blue on the other: both show blue.
    s.doc_mut().unwrap().get_mut(a).unwrap().fills = vec![paint("yellow"), paint("blue")];
    s.doc_mut().unwrap().get_mut(b).unwrap().fills = vec![paint("blue"), hidden];
    let section = id(&s.execute("board.sort", &json!({"by": "color", "ids": [a, b]})).unwrap(), "id");
    let doc = s.doc().unwrap();
    let groups = &doc.get(section).unwrap().children;
    assert_eq!(groups.len(), 1);
    assert_eq!(doc.get(groups[0]).unwrap().name, "blue");
}

#[test]
fn board_sort_lets_a_stamp_dragged_into_another_group_stick_there() {
    let mut s = board();
    let a = id(&s.execute("board.sticky", &json!({})).unwrap(), "id");
    let b = id(&s.execute("board.sticky", &json!({"x": 400})).unwrap(), "id");
    let stamp = id(&s.execute("board.stamp", &json!({"x": 100, "y": 100})).unwrap(), "id");
    s.execute("board.sort", &json!({"by": "stamps", "ids": [a, b]})).unwrap();
    let doc = s.doc().unwrap();
    assert_ne!(doc.get(a).unwrap().parent, doc.get(b).unwrap().parent);
    // A drag keeps the stamp in its group: it lands on b, in the other group.
    let to = doc.world_bounds(b).unwrap().center();
    // x and y are in the section's space (a group has none of its own).
    let section = doc.get(doc.get(stamp).unwrap().parent.unwrap()).unwrap().parent.unwrap();
    let local = doc.world_transform(section).inverse() * to;
    s.execute("node.set", &json!({"id": stamp, "props": {"x": local.x - 20.0, "y": local.y - 20.0}})).unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.world_bounds(b).unwrap().contains(doc.world_bounds(stamp).unwrap().center()));
    assert_eq!(on(&s, stamp), Some(b));
    s.execute("board.sort", &json!({"by": "stamps", "ids": [a, b]})).unwrap();
    let doc = s.doc().unwrap();
    let group = |id| doc.get(doc.get(id).unwrap().parent.unwrap()).unwrap().name.clone();
    assert_eq!((group(a), group(b)), ("0 stamps".to_string(), "1 stamp".to_string()));
}

fn on(s: &crate::Session, stamp: figcraft_doc::NodeId) -> Option<figcraft_doc::NodeId> {
    node(s, stamp).board.clone().and_then(|b| b.stuck_on()).flatten()
}

#[test]
fn board_sort_keeps_stamp_targets_and_room_for_overhanging_badges() {
    let mut s = board();
    let a = id(&s.execute("board.sticky", &json!({})).unwrap(), "id");
    let b = id(&s.execute("board.sticky", &json!({"x": 400})).unwrap(), "id");
    let right = id(&s.execute("board.stamp", &json!({"x": 195, "y": 100})).unwrap(), "id");
    let left = id(&s.execute("board.stamp", &json!({"x": 405, "y": 100})).unwrap(), "id");
    // Shrunk after it was stamped: its badge's centre now lies off it.
    s.execute("node.set", &json!({"id": a, "props": {"width": 100, "height": 100}})).unwrap();
    assert_eq!(on(&s, right), Some(a));
    s.execute("board.sort", &json!({"by": "color", "ids": [a, b]})).unwrap();
    assert_eq!((on(&s, right), on(&s, left)), (Some(a), Some(b)));
    let doc = s.doc().unwrap();
    let (r, l) = (doc.world_bounds(right).unwrap(), doc.world_bounds(left).unwrap());
    assert!(r.x1 <= l.x0, "badges overlap: {r:?} {l:?}");
}

#[test]
fn board_sort_leaves_sorted_stickies_stampable() {
    let mut s = board();
    let a = id(&s.execute("board.sticky", &json!({})).unwrap(), "id");
    let b = id(&s.execute("board.sticky", &json!({"x": 400})).unwrap(), "id");
    s.execute("board.sort", &json!({"by": "stamps", "ids": [a, b]})).unwrap();
    let c = s.doc().unwrap().world_bounds(a).unwrap().center();
    let stamp = id(&s.execute("board.stamp", &json!({"x": c.x, "y": c.y})).unwrap(), "id");
    assert_eq!(on(&s, stamp), Some(a));
    s.execute("node.set", &json!({"id": a, "props": {"x": 900}})).unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.world_bounds(a).unwrap().contains(doc.world_bounds(stamp).unwrap().center()));
    s.execute("board.sort", &json!({"by": "stamps", "ids": [a, b]})).unwrap();
    let doc = s.doc().unwrap();
    let group = |id| doc.get(doc.get(id).unwrap().parent.unwrap()).unwrap().name.clone();
    assert_eq!((group(a), group(b)), ("1 stamp".to_string(), "0 stamps".to_string()));
}

#[test]
fn board_sort_keeps_a_stamp_on_its_note_moved_past_the_groups_edge() {
    let mut s = board();
    let a = id(&s.execute("board.sticky", &json!({})).unwrap(), "id");
    let b = id(&s.execute("board.sticky", &json!({"x": 400})).unwrap(), "id");
    let stamp = id(&s.execute("board.stamp", &json!({"x": 100, "y": 100})).unwrap(), "id");
    s.execute("board.sort", &json!({"by": "stamps", "ids": [a, b]})).unwrap();
    let group = s.doc().unwrap().get(a).unwrap().parent.unwrap();
    let origin = s.doc().unwrap().world_bounds(group).unwrap().origin();
    // Past the group's left edge: the group refits and its origin moves.
    s.execute("node.set", &json!({"id": a, "props": {"x": -600}})).unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.world_bounds(group).unwrap().x0 < origin.x);
    assert_eq!(on(&s, stamp), Some(a));
    assert!(doc.world_bounds(a).unwrap().contains(doc.world_bounds(stamp).unwrap().center()));
    s.execute("board.sort", &json!({"by": "stamps", "ids": [a, b]})).unwrap();
    let doc = s.doc().unwrap();
    assert_eq!(doc.get(doc.get(a).unwrap().parent.unwrap()).unwrap().name, "1 stamp");
}

/// Layers in paint order, bottom first.
fn paint_order(doc: &figcraft_doc::Document, id: figcraft_doc::NodeId, out: &mut Vec<figcraft_doc::NodeId>) {
    out.push(id);
    for c in &doc.get(id).unwrap().children {
        paint_order(doc, *c, out);
    }
}

#[test]
fn board_sort_shows_a_stamp_dragged_onto_a_sticky_painted_over_it() {
    use crate::tools::{PointerEvent, PointerKind};
    // By author, A's group paints below B's; by colour, both share one group, B's sticky over A's stamp.
    for (by, shared) in [("author", false), ("color", true)] {
        let mut s = board();
        let a = id(&s.execute("board.sticky", &json!({"author": "A"})).unwrap(), "id");
        let b = id(&s.execute("board.sticky", &json!({"x": 400, "author": "B"})).unwrap(), "id");
        let stamp = id(&s.execute("board.stamp", &json!({"x": 100, "y": 100})).unwrap(), "id");
        s.execute("board.sort", &json!({"by": by, "ids": [a, b]})).unwrap();
        let doc = s.doc().unwrap();
        assert_eq!(doc.get(stamp).unwrap().parent == doc.get(b).unwrap().parent, shared, "{by}");
        let (from, to) = (doc.world_bounds(stamp).unwrap().center(), doc.world_bounds(b).unwrap().center());
        s.set_selection(vec![stamp]);
        for (kind, p) in [(PointerKind::Down, from), (PointerKind::Move, from.lerp(to, 0.5)), (PointerKind::Move, to), (PointerKind::Up, to)] {
            s.pointer(&PointerEvent::at(kind, p.x, p.y, 1.0)).unwrap();
        }
        assert_eq!(on(&s, stamp), Some(b), "{by}");
        let doc = s.doc().unwrap();
        assert!(doc.world_bounds(b).unwrap().contains(doc.world_bounds(stamp).unwrap().center()), "{by}");
        let mut order = Vec::new();
        paint_order(doc, doc.page_of(b).unwrap(), &mut order);
        let at = |id| order.iter().position(|o| *o == id).unwrap();
        assert!(at(stamp) > at(b), "{by}: the badge paints over its new sticky");
        s.execute("board.sort", &json!({"by": "stamps", "ids": [a, b]})).unwrap();
        let doc = s.doc().unwrap();
        let group = |id| doc.get(doc.get(id).unwrap().parent.unwrap()).unwrap().name.clone();
        assert_eq!((group(a), group(b)), ("0 stamps".to_string(), "1 stamp".to_string()), "{by}");
    }
}
