//! Sticky stacks: stickies dropped on one another stack up, the stack moves as one and counts its
//! stickies, fans out or piles up, spreads into a grid, and all of it undoes, saves and syncs.

use figcraft_doc::{BoardItem, NodeId, NodeKind, StackLayout};
use figcraft_geom::Rect;
use serde_json::json;

use crate::Session;
use crate::board::{STACK_MAX, stack_of, stack_stickies};
use crate::board_tests::{board, id, node};
use crate::collab_live_tests::Room;
use crate::tools::{PointerEvent, PointerKind};

fn sticky(s: &mut Session, x: f64, y: f64) -> NodeId {
    id(&s.execute("board.sticky", &json!({"x": x, "y": y, "text": "note"})).unwrap(), "id")
}

fn bx(s: &Session, id: NodeId) -> Rect {
    s.doc().unwrap().world_bounds(id).unwrap()
}

/// Move `n` so its middle lands on `onto`'s.
fn drop_on(s: &mut Session, n: NodeId, onto: NodeId) {
    let d = bx(s, onto).center() - bx(s, n).center();
    s.execute("transform.move", &json!({"ids": [n], "dx": d.x, "dy": d.y})).unwrap();
}

fn stacks(s: &Session) -> Vec<NodeId> {
    s.doc().unwrap().nodes().filter(|n| matches!(n.board, Some(BoardItem::Stack { .. }))).map(|n| n.id).collect()
}

/// What stack `k`'s badge says.
fn count_shown(s: &Session, k: NodeId) -> String {
    let doc = s.doc().unwrap();
    let count = |c: &NodeId| doc.node(*c).unwrap().board == Some(BoardItem::StackCount);
    let badge = node(s, k).children.into_iter().find(count).expect("a badge");
    assert_eq!(node(s, k).children.last(), Some(&badge), "the badge is on top");
    let kids = node(s, badge).children;
    assert_eq!(kids.len(), 1, "the badge holds only its number");
    let text = kids.into_iter().find(count).expect("its number");
    match &node(s, text).kind {
        NodeKind::Text(td) => td.characters.clone(),
        other => panic!("not text: {other:?}"),
    }
}

fn overlap(a: Rect, b: Rect) -> bool {
    a.intersect(b).area() > 0.0
}

fn second_pass_is_a_no_op(s: &Session) {
    let doc = s.doc().unwrap();
    let mut again = doc.clone();
    again.mark_dirty(doc.ids().collect::<Vec<_>>());
    crate::normalize(&mut again, doc);
    assert!(again == *doc, "a second pass changes nothing");
}

#[test]
fn a_sticky_dropped_on_another_stacks_them_in_one_undo_step() {
    let mut s = board();
    let (a, b, c) = (sticky(&mut s, 0.0, 0.0), sticky(&mut s, 600.0, 0.0), sticky(&mut s, 1200.0, 0.0));
    let depth = s.undo_depth().0;
    drop_on(&mut s, b, a);
    let k = stack_of(s.doc().unwrap(), a).expect("a stack");
    assert_eq!(stack_stickies(s.doc().unwrap(), k), [a, b], "the dropped one on top");
    assert_eq!(count_shown(&s, k), "2");
    let (ra, rb) = (bx(&s, a), bx(&s, b));
    assert!(rb.x0 > ra.x0 && rb.y0 > ra.y0 && overlap(ra, rb), "piled a little below and right: {ra:?} {rb:?}");
    assert_eq!(s.undo_depth().0, depth + 1, "one undo step");
    second_pass_is_a_no_op(&s);

    // A sticky dropped on the stack joins it.
    drop_on(&mut s, c, k);
    assert_eq!(stack_stickies(s.doc().unwrap(), k), [a, b, c]);
    assert_eq!(count_shown(&s, k), "3");

    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(stack_stickies(s.doc().unwrap(), k), [a, b]);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(stacks(&s).is_empty() && stack_of(s.doc().unwrap(), a).is_none() && stack_of(s.doc().unwrap(), b).is_none(), "undone");
    assert!(!overlap(bx(&s, a), bx(&s, b)), "b back where it was");
    s.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(stack_of(s.doc().unwrap(), b), stack_of(s.doc().unwrap(), a));
    assert!(stack_of(s.doc().unwrap(), a).is_some());
}

#[test]
fn a_sticky_moved_near_another_without_its_middle_on_it_stays_loose() {
    let mut s = board();
    let (a, b) = (sticky(&mut s, 0.0, 0.0), sticky(&mut s, 600.0, 0.0));
    s.execute("transform.move", &json!({"ids": [b], "dx": -450, "dy": 0})).unwrap();
    assert!(overlap(bx(&s, a), bx(&s, b)) && stacks(&s).is_empty());
    // Two moved together don't stack on each other.
    s.execute("transform.move", &json!({"ids": [a, b], "dx": 0, "dy": 500})).unwrap();
    assert!(stacks(&s).is_empty());
}

#[test]
fn a_stack_moves_as_one_and_is_picked_whole() {
    let mut s = board();
    let out = (0..3).map(|i| sticky(&mut s, f64::from(i) * 400.0, 0.0)).collect::<Vec<_>>();
    let k = id(&s.execute("board.stack", &json!({"ids": out})).unwrap(), "id");
    assert_eq!(s.selection(), [k]);
    let was: Vec<Rect> = out.iter().map(|i| bx(&s, *i)).collect();
    s.execute("transform.move", &json!({"ids": [k], "dx": 250, "dy": -80})).unwrap();
    for (i, w) in out.iter().zip(&was) {
        let now = bx(&s, *i);
        assert!((now.x0 - w.x0 - 250.0).abs() < 1e-6 && (now.y0 - w.y0 + 80.0).abs() < 1e-6, "every sticky follows");
    }
    assert_eq!(stack_stickies(s.doc().unwrap(), k), out);
    // A click on the top sticky picks the stack.
    let page = s.page().unwrap();
    let hit = s.doc().unwrap().hit_test(page, bx(&s, out[2]).center(), 0.5, None);
    let picked = hit.map(|h| figcraft_doc::geometry::select_target(s.doc().unwrap(), h, &[], false));
    assert_eq!(picked, Some(k));
    second_pass_is_a_no_op(&s);
}

#[test]
fn a_stack_fans_out_into_a_row_and_piles_up_again() {
    let mut s = board();
    let ids = (0..3).map(|i| sticky(&mut s, 0.0, f64::from(i) * 400.0)).collect::<Vec<_>>();
    let k = id(&s.execute("board.stack", &json!({"ids": ids})).unwrap(), "id");
    let piled: Vec<Rect> = ids.iter().map(|i| bx(&s, *i)).collect();
    let out = s.execute("board.stackLayout", &json!({"id": k, "layout": "fan"})).unwrap();
    assert_eq!((out["layout"].as_str(), out["count"].as_u64()), (Some("fan"), Some(3)));
    assert_eq!(node(&s, k).board, Some(BoardItem::Stack { layout: StackLayout::Fan }));
    let fanned: Vec<Rect> = ids.iter().map(|i| bx(&s, *i)).collect();
    assert!(fanned.windows(2).all(|w| w[1].x0 > w[0].x1 && !overlap(w[0], w[1])), "side by side, left to right: {fanned:?}");
    assert!(fanned.iter().all(|r| bx(&s, k).union(*r) == bx(&s, k)), "the stack holds them all");
    assert_eq!(fanned[0].origin(), piled[0].origin(), "the bottom one stays put");
    assert_eq!(count_shown(&s, k), "3");
    second_pass_is_a_no_op(&s);
    // Moving a fanned stack keeps it fanned; a sticky in it stands for its stack.
    s.execute("transform.move", &json!({"ids": [k], "dx": 10, "dy": 10})).unwrap();
    s.execute("board.stackLayout", &json!({"id": ids[1], "layout": "pile"})).unwrap();
    let again: Vec<Rect> = ids.iter().map(|i| bx(&s, *i)).collect();
    assert!(again.windows(2).all(|w| overlap(w[0], w[1])), "piled again");
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(ids.iter().map(|i| bx(&s, *i)).collect::<Vec<_>>(), piled, "undone");
    assert!(s.execute("board.stackLayout", &json!({"id": k, "layout": "spiral"})).is_err());
}

#[test]
fn a_stack_spreads_into_a_grid_of_loose_stickies() {
    let mut s = board();
    let ids = (0..5).map(|i| sticky(&mut s, f64::from(i) * 300.0, 0.0)).collect::<Vec<_>>();
    let k = id(&s.execute("board.stack", &json!({"ids": ids})).unwrap(), "id");
    let corner = bx(&s, k).origin();
    let depth = s.undo_depth().0;
    let out = s.execute("board.spreadStack", &json!({})).unwrap();
    assert_eq!(s.undo_depth().0, depth + 1, "one undo step");
    assert!(stacks(&s).is_empty() && !s.doc().unwrap().contains(k), "the stack goes");
    assert_eq!(s.selection(), ids, "its stickies are selected");
    let boxes: Vec<Rect> = ids.iter().map(|i| bx(&s, *i)).collect();
    for (i, a) in boxes.iter().enumerate() {
        assert!(stack_of(s.doc().unwrap(), ids[i]).is_none());
        assert!(boxes.iter().skip(i + 1).all(|b| !overlap(*a, *b)), "none on another");
    }
    assert_eq!(boxes[0].origin(), corner, "from the stack's top-left");
    let cols = out["columns"].as_u64().unwrap() as usize;
    assert!(cols > 1 && cols < ids.len(), "a grid, not a row");
    assert!(boxes[cols].y0 > boxes[0].y1 && (boxes[cols].x0 - boxes[0].x0).abs() < 1e-6, "the next row under the first");
    second_pass_is_a_no_op(&s);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(stack_stickies(s.doc().unwrap(), k), ids, "undone");
    // A row when asked.
    s.execute("board.spreadStack", &json!({"id": k, "columns": 5})).unwrap();
    let ys: Vec<f64> = ids.iter().map(|i| bx(&s, *i).y0).collect();
    assert!(ys.iter().all(|y| (*y - ys[0]).abs() < 1e-6));
}

#[test]
fn a_sticky_dragged_off_its_stack_leaves_it_and_a_stack_of_one_goes() {
    let mut s = board();
    let ids = (0..3).map(|i| sticky(&mut s, f64::from(i) * 400.0, 0.0)).collect::<Vec<_>>();
    let k = id(&s.execute("board.stack", &json!({"ids": ids})).unwrap(), "id");
    // A small nudge on the stack snaps back.
    let was = bx(&s, ids[2]);
    s.execute("transform.move", &json!({"ids": [ids[2]], "dx": 5, "dy": 5})).unwrap();
    assert_eq!((bx(&s, ids[2]), stack_of(s.doc().unwrap(), ids[2])), (was, Some(k)));
    s.execute("transform.move", &json!({"ids": [ids[2]], "dx": 900, "dy": 0})).unwrap();
    assert_eq!(stack_of(s.doc().unwrap(), ids[2]), None, "pulled off");
    assert!(bx(&s, ids[2]).x0 > was.x0 + 800.0, "where it was let go");
    assert_eq!(count_shown(&s, k), "2");
    // Deleting one of the last two leaves a loose sticky.
    s.execute("edit.delete", &json!({"ids": [ids[1]]})).unwrap();
    assert!(stacks(&s).is_empty() && stack_of(s.doc().unwrap(), ids[0]).is_none());
    assert!(s.doc().unwrap().contains(ids[0]));
    second_pass_is_a_no_op(&s);
}

#[test]
fn board_stack_takes_stickies_and_stacks_and_refuses_the_rest() {
    let mut s = board();
    let ids = (0..4).map(|i| sticky(&mut s, f64::from(i) * 400.0, 0.0)).collect::<Vec<_>>();
    let k1 = id(&s.execute("board.stack", &json!({"ids": [ids[0], ids[1]]})).unwrap(), "id");
    let k2 = id(&s.execute("board.stack", &json!({"ids": [ids[2], ids[3]]})).unwrap(), "id");
    // A stack named first takes the others in.
    let out = s.execute("board.stack", &json!({"ids": [k1, k2]})).unwrap();
    assert_eq!(id(&out, "id"), k1);
    assert_eq!(stack_stickies(s.doc().unwrap(), k1), ids);
    assert!(!s.doc().unwrap().contains(k2), "an emptied stack goes");
    assert_eq!(count_shown(&s, k1), "4");

    let lone = sticky(&mut s, 0.0, 900.0);
    let shape = id(&s.execute("board.shape", &json!({"x": 400, "y": 900})).unwrap(), "id");
    assert!(s.execute("board.stack", &json!({"ids": [lone]})).is_err(), "one sticky");
    assert!(s.execute("board.stack", &json!({"ids": [lone, shape]})).is_err(), "a shape");
    assert!(s.execute("board.spreadStack", &json!({"id": lone})).is_err(), "not in a stack");
    assert!(s.execute("board.spreadStack", &json!({"id": k1, "columns": 0})).is_err());
    let mut d = Session::new();
    d.execute("file.new", &json!({})).unwrap();
    assert!(d.execute("board.stack", &json!({})).is_err());
}

#[test]
fn a_stack_saves_and_syncs() {
    let mut s = board();
    let ids = (0..2).map(|i| sticky(&mut s, f64::from(i) * 400.0, 0.0)).collect::<Vec<_>>();
    let k = id(&s.execute("board.stack", &json!({"ids": ids})).unwrap(), "id");
    s.execute("board.stackLayout", &json!({"layout": "fan"})).unwrap();
    let (back, _) = figcraft_format::from_json(&figcraft_format::to_json(s.doc().unwrap()).unwrap().to_string()).unwrap();
    assert_eq!(back.node(k).unwrap().board, Some(BoardItem::Stack { layout: StackLayout::Fan }));
    assert_eq!(stack_stickies(&back, k), ids);

    let mut room = Room::new(s.doc().unwrap().clone(), 2, 11);
    let c = id(&room.s(1).execute("board.sticky", &json!({"x": 900, "y": 600})).unwrap(), "id");
    room.settle();
    let d = room.s(1).doc().unwrap().world_bounds(k).unwrap().center() - room.s(1).doc().unwrap().world_bounds(c).unwrap().center();
    room.s(1).execute("transform.move", &json!({"ids": [c], "dx": d.x, "dy": d.y})).unwrap();
    room.s(0).execute("board.stackLayout", &json!({"id": k, "layout": "pile"})).unwrap();
    room.settle();
    room.check();
    let doc = room.server.document();
    assert_eq!(stack_stickies(doc, k), [ids[0], ids[1], c], "the peer's drop reached everyone");
    assert_eq!(doc.node(k).unwrap().board, Some(BoardItem::Stack { layout: StackLayout::Pile }));
}

/// A drag with the Move tool from `from` to `to` on the page.
fn drag(s: &mut Session, from: (f64, f64), to: (f64, f64)) {
    let at = |kind, (x, y): (f64, f64)| PointerEvent::at(kind, x, y, 1.0);
    s.pointer(&at(PointerKind::Down, from)).unwrap();
    s.pointer(&at(PointerKind::Move, ((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0))).unwrap();
    s.pointer(&at(PointerKind::Move, to)).unwrap();
    s.pointer(&at(PointerKind::Up, to)).unwrap();
}

#[test]
fn a_sticky_dragged_onto_another_stacks_them_and_the_stack_is_selected() {
    let mut s = board();
    let (a, b, c) = (sticky(&mut s, 0.0, 0.0), sticky(&mut s, 600.0, 0.0), sticky(&mut s, 1200.0, 0.0));
    s.execute("select.none", &json!({})).unwrap();
    let depth = s.undo_depth().0;
    // Pressed below b's note, on its own fill, and let go with its middle on a.
    drag(&mut s, (700.0, 150.0), (100.0, 150.0));
    let k = stack_of(s.doc().unwrap(), a).expect("let go on a, they stack");
    assert_eq!(stack_stickies(s.doc().unwrap(), k), [a, b]);
    assert_eq!(s.selection(), [k], "the stack is selected");
    assert_eq!(count_shown(&s, k), "2");
    assert_eq!(s.undo_depth().0, depth + 1, "one undo step");
    second_pass_is_a_no_op(&s);

    // Another one dragged onto the stack joins it.
    drag(&mut s, (1300.0, 150.0), (100.0, 150.0));
    assert_eq!(stack_stickies(s.doc().unwrap(), k), [a, b, c]);
    assert_eq!((s.selection(), count_shown(&s, k)), (vec![k], "3".to_string()));

    // The stack is dragged as one, and keeps its stickies.
    let was: Vec<Rect> = [a, b, c].iter().map(|i| bx(&s, *i)).collect();
    let top = bx(&s, c);
    drag(&mut s, (top.center().x, top.y1 - 30.0), (top.center().x + 400.0, top.y1 + 270.0));
    assert_eq!(stack_stickies(s.doc().unwrap(), k), [a, b, c], "still one stack");
    for (i, w) in [a, b, c].iter().zip(&was) {
        let now = bx(&s, *i);
        assert!((now.x0 - w.x0 - 400.0).abs() < 1e-6 && (now.y0 - w.y0 - 300.0).abs() < 1e-6, "every sticky follows");
    }

    // Undo takes the steps back one by one.
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(stack_stickies(s.doc().unwrap(), k), [a, b, c]);
    assert_eq!([a, b, c].iter().map(|i| bx(&s, *i)).collect::<Vec<_>>(), was);
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(stack_stickies(s.doc().unwrap(), k), [a, b]);
    assert_eq!(stack_of(s.doc().unwrap(), c), None);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(stacks(&s).is_empty() && !overlap(bx(&s, a), bx(&s, b)), "back as they were");
}

#[test]
fn a_sticky_dragged_off_its_stack_lands_where_it_is_let_go() {
    let mut s = board();
    let ids = (0..3).map(|i| sticky(&mut s, f64::from(i) * 400.0, 0.0)).collect::<Vec<_>>();
    let k = id(&s.execute("board.stack", &json!({"ids": ids})).unwrap(), "id");
    // With a sticky of the stack selected, a press on it drags it, not its stack.
    s.execute("select.set", &json!({"ids": [ids[2]]})).unwrap();
    let top = bx(&s, ids[2]);
    drag(&mut s, (top.center().x, top.y1 - 30.0), (top.center().x + 900.0, top.y1 - 30.0));
    assert_eq!(s.selection(), [ids[2]], "the sticky stays selected");
    assert_eq!(stack_of(s.doc().unwrap(), ids[2]), None, "off the stack");
    assert!(bx(&s, ids[2]).x0 > top.x0 + 800.0, "where it was let go");
    assert_eq!(stack_stickies(s.doc().unwrap(), k), [ids[0], ids[1]]);
}

#[test]
fn stickies_in_hidden_or_locked_containers_do_not_stack() {
    for props in [json!({"visible": false}), json!({"locked": true})] {
        let mut s = board();
        let fr = id(&s.execute("node.create", &json!({"type": "frame", "x": 0, "y": 0, "width": 600, "height": 600})).unwrap(), "id");
        let inner = id(&s.execute("board.sticky", &json!({"x": 100, "y": 100, "parent": fr})).unwrap(), "id");
        let loose = sticky(&mut s, 1200.0, 0.0);
        s.execute("node.set", &json!({"ids": [fr], "props": props})).unwrap();
        drop_on(&mut s, loose, inner);
        assert!(stacks(&s).is_empty(), "{props}: no stack");
        assert_eq!(node(&s, inner).parent, Some(fr), "{props}: the frame keeps its sticky");
    }
}

#[test]
fn board_stack_counts_the_whole_stack_its_first_sticky_is_in() {
    let mut s = board();
    let ids = (0..=STACK_MAX).map(|i| sticky(&mut s, (i % 40) as f64 * 220.0, (i / 40) as f64 * 220.0)).collect::<Vec<_>>();
    let k = id(&s.execute("board.stack", &json!({"ids": ids[..STACK_MAX - 1]})).unwrap(), "id");
    // A sticky of the stack named first brings the whole stack: one more fits, two don't.
    let e = s.execute("board.stack", &json!({"ids": [ids[0], ids[STACK_MAX - 1], ids[STACK_MAX]]})).unwrap_err();
    assert!(e.to_string().contains("at most"), "{e}");
    assert_eq!(stack_stickies(s.doc().unwrap(), k).len(), STACK_MAX - 1, "unchanged");
    let out = s.execute("board.stack", &json!({"ids": [ids[0], ids[STACK_MAX - 1]]})).unwrap();
    assert_eq!(out["count"].as_u64(), Some(STACK_MAX as u64));
}

/// A rectangle put straight into `parent` (a stack or its badge), as a peer's edit or an old file
/// could leave it (no command, so no normalize pass has seen it yet).
fn stray_in(s: &mut Session, parent: NodeId) -> NodeId {
    let doc = s.doc_mut().unwrap();
    let r = doc.create(parent, NodeKind::Rectangle, "Stray", 20.0, 30.0, 10.0, 10.0).unwrap();
    doc.take_dirty();
    r
}

#[test]
fn a_stack_holds_only_stickies_and_never_takes_other_layers_with_it() {
    let mut s = board();
    let ids = (0..3).map(|i| sticky(&mut s, f64::from(i) * 400.0, 0.0)).collect::<Vec<_>>();
    let k = id(&s.execute("board.stack", &json!({"ids": ids})).unwrap(), "id");
    let page = s.page().unwrap();

    // Moved into a stack by command, a layer goes back out, where it was on the page.
    let r = id(&s.execute("node.create", &json!({"type": "rectangle", "x": 40, "y": 40, "width": 10, "height": 10})).unwrap(), "id");
    let was = bx(&s, r);
    s.execute("node.reparent", &json!({"ids": [r], "parent": k})).unwrap();
    assert_eq!((node(&s, r).parent, bx(&s, r)), (Some(page), was), "out of the stack, in place");
    assert_eq!(stack_stickies(s.doc().unwrap(), k), ids);
    second_pass_is_a_no_op(&s);

    // A stack dissolving down to one sticky keeps a layer found inside it.
    let stray = stray_in(&mut s, k);
    let at = bx(&s, stray);
    s.execute("edit.delete", &json!({"ids": [ids[1], ids[2]]})).unwrap();
    assert!(stacks(&s).is_empty(), "the stack goes");
    assert_eq!((node(&s, stray).parent, bx(&s, stray)), (Some(page), at), "the layer stays, in place");

    // So does a stack spread into a grid, and its layer isn't counted as a sticky.
    s.execute("edit.undo", &json!({})).unwrap();
    let stray = stray_in(&mut s, k);
    let out = s.execute("board.spreadStack", &json!({"id": k})).unwrap();
    assert!(!s.doc().unwrap().contains(k));
    assert_eq!(out["ids"].as_array().unwrap().len(), 3);
    assert_eq!(node(&s, stray).parent, Some(page), "the layer stays");
}

#[test]
fn a_stacks_badge_holds_only_its_count() {
    let mut s = board();
    let ids = (0..3).map(|i| sticky(&mut s, f64::from(i) * 400.0, 0.0)).collect::<Vec<_>>();
    let k = id(&s.execute("board.stack", &json!({"ids": ids})).unwrap(), "id");
    let page = s.page().unwrap();
    let badge = *node(&s, k).children.last().unwrap();

    // Moved into the badge by command, even under its number, a layer goes back out, in place.
    let r = id(&s.execute("node.create", &json!({"type": "rectangle", "x": 40, "y": 40, "width": 10, "height": 10})).unwrap(), "id");
    let was = bx(&s, r);
    s.execute("node.reparent", &json!({"ids": [r], "parent": badge, "index": 0})).unwrap();
    assert_eq!((node(&s, r).parent, bx(&s, r)), (Some(page), was), "out of the badge, in place");
    assert_eq!(count_shown(&s, k), "3", "the badge still counts");
    second_pass_is_a_no_op(&s);

    // A layer found in the badge stays when the stack dissolves.
    let stray = stray_in(&mut s, badge);
    let at = bx(&s, stray);
    s.execute("edit.delete", &json!({"ids": [ids[1], ids[2]]})).unwrap();
    assert!(stacks(&s).is_empty(), "the stack goes");
    assert_eq!((node(&s, stray).parent, bx(&s, stray)), (Some(page), at), "the layer stays, in place");

    // And when it is spread.
    s.execute("edit.undo", &json!({})).unwrap();
    let stray = stray_in(&mut s, badge);
    s.execute("board.spreadStack", &json!({"id": k})).unwrap();
    assert!(!s.doc().unwrap().contains(k));
    assert_eq!(node(&s, stray).parent, Some(page), "the layer stays");
}

fn characters(s: &Session, t: NodeId) -> String {
    match &node(s, t).kind {
        NodeKind::Text(td) => td.characters.clone(),
        other => panic!("not text: {other:?}"),
    }
}

/// A text saying `text` put straight under `badge`'s number, as a peer's edit could leave it.
fn text_in(s: &mut Session, badge: NodeId, text: &str) -> NodeId {
    let doc = s.doc_mut().unwrap();
    // A fixed size, so its box is all its own (an auto-width text would be sized to its words).
    let td = figcraft_doc::TextData { characters: text.into(), auto_resize: figcraft_doc::TextAutoResize::None, ..figcraft_doc::TextData::default() };
    let t = doc.create(badge, NodeKind::Text(td.into()), "Count", 2.0, 3.0, 40.0, 14.0).unwrap();
    doc.reorder(t, 0).unwrap();
    doc.take_dirty();
    t
}

#[test]
fn a_text_put_in_a_badge_keeps_its_words_and_place() {
    let mut s = board();
    let ids = (0..3).map(|i| sticky(&mut s, f64::from(i) * 400.0, 0.0)).collect::<Vec<_>>();
    let k = id(&s.execute("board.stack", &json!({"ids": ids})).unwrap(), "id");
    let page = s.page().unwrap();
    let badge = *node(&s, k).children.last().unwrap();

    // Moved under the badge's number by command, a text goes back out as it was.
    let t = id(&s.execute("node.create", &json!({"type": "text", "text": "Keep me", "x": 40, "y": 600})).unwrap(), "id");
    let was = bx(&s, t);
    s.execute("node.reparent", &json!({"ids": [t], "parent": badge, "index": 0})).unwrap();
    assert_eq!((node(&s, t).parent, bx(&s, t), characters(&s, t)), (Some(page), was, "Keep me".to_string()));
    assert_eq!(count_shown(&s, k), "3", "the badge keeps its own number");
    second_pass_is_a_no_op(&s);

    // Found in the badge, it keeps its words and place as the stack dissolves.
    let found = text_in(&mut s, badge, "Mine");
    let at = bx(&s, found);
    s.execute("edit.delete", &json!({"ids": [ids[1], ids[2]]})).unwrap();
    assert!(stacks(&s).is_empty(), "the stack goes");
    assert_eq!((node(&s, found).parent, bx(&s, found), characters(&s, found)), (Some(page), at, "Mine".to_string()));

    // And as it is spread.
    s.execute("edit.undo", &json!({})).unwrap();
    let found = text_in(&mut s, badge, "Also mine");
    let at = bx(&s, found);
    s.execute("board.spreadStack", &json!({"id": k})).unwrap();
    assert!(!s.doc().unwrap().contains(k));
    assert_eq!((node(&s, found).parent, bx(&s, found), characters(&s, found)), (Some(page), at, "Also mine".to_string()));
}

#[test]
fn only_a_drop_stacks_not_a_rotation_or_an_alignment() {
    let mut s = board();
    let (a, b) = (sticky(&mut s, 0.0, 0.0), sticky(&mut s, 120.0, 0.0));
    // Turned half way round a point between them, b's middle lands on a.
    s.execute("transform.rotate", &json!({"ids": [b], "degrees": 180, "cx": 160, "cy": 100})).unwrap();
    assert!(bx(&s, a).contains(bx(&s, b).center()), "b's middle is on a");
    assert!(stacks(&s).is_empty(), "a rotation stacks nothing");
    // Aligned, c's middle lands on a too.
    let c = sticky(&mut s, 150.0, 30.0);
    s.execute("align.left", &json!({"ids": [a, c]})).unwrap();
    assert!(bx(&s, a).contains(bx(&s, c).center()), "c's middle is on a");
    assert!(stacks(&s).is_empty(), "an alignment stacks nothing");
}

#[test]
fn an_arrow_reorders_overlapping_stickies_in_an_auto_layout_flow_without_stacking() {
    let mut s = board();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 600, "height": 300})).unwrap(), "id");
    s.execute("node.set", &json!({"id": f, "props": {"layout": "horizontal", "padding": 0, "gap": -150}})).unwrap();
    let (a, b) = (sticky_in(&mut s, f), sticky_in(&mut s, f));
    assert!(bx(&s, b).contains(bx(&s, a).center()), "the flow overlaps them");
    s.execute("transform.nudge", &json!({"ids": [a], "dx": 1, "dy": 0})).unwrap();
    assert_eq!(node(&s, f).children, [b, a], "a steps past b");
    assert!(stacks(&s).is_empty(), "a reorder stacks nothing");
}

#[test]
fn nudging_a_loose_sticky_with_one_in_a_flow_keeps_both_where_they_are() {
    let mut s = board();
    let f = id(&s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 600, "height": 300})).unwrap(), "id");
    s.execute("node.set", &json!({"id": f, "props": {"layout": "horizontal", "padding": 0}})).unwrap();
    let b = sticky_in(&mut s, f);
    let a = sticky(&mut s, 40.0, 40.0);
    let a_parent = node(&s, a).parent;
    assert_ne!(a_parent, Some(f), "a is loose");
    assert!(bx(&s, b).contains(bx(&s, a).center()), "a's middle is on b");
    // Both selected: a moves freely, b steps in its flow; neither is the other's drop target.
    s.execute("transform.nudge", &json!({"ids": [a, b], "dx": 1, "dy": 0})).unwrap();
    assert_eq!((node(&s, a).parent, node(&s, b).parent), (a_parent, Some(f)), "the hierarchy is kept");
    assert!(stacks(&s).is_empty(), "nothing stacks");
}

fn sticky_in(s: &mut Session, parent: NodeId) -> NodeId {
    id(&s.execute("board.sticky", &json!({"x": 0, "y": 0, "parent": parent})).unwrap(), "id")
}

#[test]
fn a_move_by_nothing_stacks_nothing() {
    let mut s = board();
    let (a, b) = (sticky(&mut s, 0.0, 0.0), sticky(&mut s, 40.0, 40.0));
    assert!(bx(&s, a).contains(bx(&s, b).center()), "b's middle is on a");
    s.execute("transform.move", &json!({"ids": [b], "dx": 0, "dy": 0})).unwrap();
    assert!(stacks(&s).is_empty(), "nothing moved, so nothing dropped");
}

#[test]
fn a_sticky_moved_with_a_frame_does_not_stack_onto_one_inside_it() {
    let mut s = board();
    let fr = id(&s.execute("node.create", &json!({"type": "frame", "x": 0, "y": 0, "width": 600, "height": 600})).unwrap(), "id");
    let inner = id(&s.execute("board.sticky", &json!({"x": 100, "y": 100, "parent": fr})).unwrap(), "id");
    let loose = sticky(&mut s, 1200.0, 0.0);
    // The frame alone goes under the loose sticky: a frame drops nothing.
    let d = bx(&s, loose).center() - bx(&s, inner).center();
    s.execute("transform.move", &json!({"ids": [fr], "dx": d.x, "dy": d.y})).unwrap();
    assert!(bx(&s, inner).contains(bx(&s, loose).center()), "loose's middle is on inner");
    let parents = |s: &Session| (node(s, loose).parent, node(s, inner).parent);
    let before = parents(&s);
    s.execute("transform.move", &json!({"ids": [fr, loose], "dx": 30, "dy": 10})).unwrap();
    assert_eq!(parents(&s), before, "moved together, neither takes the other");
    assert!(stacks(&s).is_empty());
}

#[test]
fn a_drop_lands_on_the_sticky_on_top() {
    let mut s = board();
    let (a, b) = (sticky(&mut s, 0.0, 0.0), sticky(&mut s, 60.0, 60.0));
    // `a` is older, then brought in front of `b`.
    s.execute("arrange.front", &json!({"ids": [a]})).unwrap();
    let c = sticky(&mut s, 1200.0, 0.0);
    let spot = bx(&s, a).intersect(bx(&s, b)).center();
    let d = spot - bx(&s, c).center();
    s.execute("transform.move", &json!({"ids": [c], "dx": d.x, "dy": d.y})).unwrap();
    let k = stack_of(s.doc().unwrap(), c).expect("c stacked");
    assert_eq!(stack_of(s.doc().unwrap(), a), Some(k), "c joins the sticky in front");
    assert_eq!(stack_of(s.doc().unwrap(), b), None, "not the one behind it");
}

#[test]
fn a_sticky_an_arrow_stacks_selects_its_stack_and_the_next_arrow_moves_it() {
    let mut s = board();
    let (a, b) = (sticky(&mut s, 0.0, 0.0), sticky(&mut s, 1200.0, 0.0));
    // b's middle just right of a: one step left puts it on a.
    let (ra, rb) = (bx(&s, a), bx(&s, b));
    s.execute("transform.move", &json!({"ids": [b], "dx": ra.x1 + 0.5 - rb.center().x, "dy": ra.center().y - rb.center().y})).unwrap();
    assert!(stacks(&s).is_empty(), "not yet on a");
    s.execute("select.set", &json!({"ids": [b]})).unwrap();
    s.execute("transform.nudge", &json!({"dx": -1, "dy": 0})).unwrap();
    let k = stack_of(s.doc().unwrap(), b).expect("b stacked");
    assert_eq!(s.selection(), [k], "the stack is selected");
    let was = bx(&s, k);
    s.execute("transform.nudge", &json!({"dx": 0, "dy": 1})).unwrap();
    assert!(bx(&s, k).y0 > was.y0, "the stack moved");
    assert_eq!(stack_stickies(s.doc().unwrap(), k).len(), 2, "whole");
}

#[test]
fn a_deleted_count_comes_back() {
    let mut s = board();
    let ids = (0..3).map(|i| sticky(&mut s, f64::from(i) * 400.0, 0.0)).collect::<Vec<_>>();
    let k = id(&s.execute("board.stack", &json!({"ids": ids})).unwrap(), "id");
    let badge = *node(&s, k).children.last().unwrap();
    let number = node(&s, badge).children[0];
    s.execute("edit.delete", &json!({"ids": [number]})).unwrap();
    assert_eq!(count_shown(&s, k), "3", "the badge counts again");
    second_pass_is_a_no_op(&s);
}

#[test]
fn moving_a_stack_leaves_its_stickies_and_badge_untouched() {
    let mut s = board();
    let ids = (0..3).map(|i| sticky(&mut s, f64::from(i) * 400.0, 0.0)).collect::<Vec<_>>();
    let k = id(&s.execute("board.stack", &json!({"ids": ids})).unwrap(), "id");
    let before = s.doc().unwrap().clone();
    s.execute("transform.move", &json!({"ids": [k], "dx": 50, "dy": 20})).unwrap();
    let doc = s.doc().unwrap();
    let inside: Vec<NodeId> = doc.subtree(k).into_iter().filter(|i| *i != k).collect();
    for i in inside {
        assert!(std::sync::Arc::ptr_eq(before.node_arc(i).unwrap(), doc.node_arc(i).unwrap()), "{i:?} was written to");
    }
}
