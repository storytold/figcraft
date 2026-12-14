//! Folding a mind map's branches (`board.mindMapFold`): a folded node hides its branches and
//! everything under them, the map lays itself out without them, and unfolding brings them back;
//! one undo step, saved with the board and synced in live sessions.

use figcraft_doc::{BoardItem, NodeId};
use figcraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;
use crate::board::{mind_fold, mind_folded_nodes, mind_outline};
use crate::board_mindmap_tests::{bx, map};
use crate::board_tests::{board, id, node};
use crate::collab_live_tests::Room;

/// A map with three children `a`, `b`, `c` of the first node, and three children of `b` (the
/// first of which has one of its own): `(root, [a, b, c], b's children, the grandchild)`.
fn deep_map(s: &mut Session) -> (NodeId, [NodeId; 3], Vec<NodeId>, NodeId) {
    let (root, kids, _) = map(s);
    let add = |s: &mut Session, to: NodeId| id(&s.execute("board.mindMapAdd", &json!({"id": to, "text": "x"})).unwrap(), "id");
    let under: Vec<NodeId> = (0..3).map(|_| add(s, kids[1])).collect();
    let deep = add(s, under[0]);
    (root, kids, under, deep)
}

fn fold(s: &mut Session, n: NodeId, folded: bool) -> Value {
    s.execute("board.mindMapFold", &json!({"id": n, "folded": folded})).unwrap()
}

fn visible(s: &Session, n: NodeId) -> bool {
    node(s, n).visible
}

fn folded(s: &Session, n: NodeId) -> bool {
    matches!(node(s, n).board, Some(BoardItem::MindNode { folded: true, .. }))
}

/// The branch arriving at `n`.
fn branch_to(s: &Session, n: NodeId) -> NodeId {
    s.doc().unwrap().nodes().find(|l| matches!(&l.board, Some(BoardItem::Connector(c)) if c.branch && c.to.node() == Some(n))).map(|l| l.id).unwrap()
}

fn places(s: &Session, ids: &[NodeId]) -> Vec<Rect> {
    ids.iter().map(|i| bx(s, *i)).collect()
}

#[test]
fn folding_hides_whats_under_a_node_and_the_map_closes_up() {
    let mut s = board();
    let (root, [a, b, c], under, deep) = deep_map(&mut s);
    let open = places(&s, &[root, a, b, c]);
    let gap = |s: &Session| bx(s, c).y0 - bx(s, a).y1;
    let spread = gap(&s);
    let out = fold(&mut s, b, true);
    assert_eq!((out["folded"].as_bool(), out["count"].as_u64()), (Some(true), Some(4)), "{out}");
    assert!(folded(&s, b));
    for n in under.iter().copied().chain([deep]) {
        assert!(!visible(&s, n), "node {n:?} hidden");
        assert!(!visible(&s, branch_to(&s, n)), "its branch hidden");
    }
    assert!([root, a, b, c].iter().all(|n| visible(&s, *n)), "the rest stays");
    assert!(visible(&s, branch_to(&s, b)), "the folded node's own branch stays");
    // Laid out without them: the first node's children stand as close as three nodes alone do.
    let mut plain = board();
    let (_, [pa, _, pc], _) = map(&mut plain);
    assert!((gap(&s) - (bx(&plain, pc).y0 - bx(&plain, pa).y1)).abs() < 1e-6, "{} closed up to {}", spread, gap(&s));
    assert!(gap(&s) < spread);
    assert_eq!(mind_fold(s.doc().unwrap(), b).map(|f| (f.folded, f.count, f.side)), Some((true, 4, "right")));
    assert_eq!(mind_folded_nodes(s.doc().unwrap(), s.page().unwrap()), vec![b]);
    // Unfolded, all of it comes back where it was.
    let out = fold(&mut s, b, false);
    assert_eq!(out["folded"].as_bool(), Some(false));
    assert!(under.iter().chain([&deep]).all(|n| visible(&s, *n) && visible(&s, branch_to(&s, *n))));
    assert_eq!(places(&s, &[root, a, b, c]), open);
    assert!(mind_folded_nodes(s.doc().unwrap(), s.page().unwrap()).is_empty());
}

#[test]
fn with_no_folded_flag_it_toggles_and_a_fold_inside_a_fold_stays() {
    let mut s = board();
    let (_, [_, b, _], under, deep) = deep_map(&mut s);
    // The node under `b` with a child of its own folds first, then `b`.
    s.execute("board.mindMapFold", &json!({"id": under[0]})).unwrap();
    assert!(folded(&s, under[0]) && !visible(&s, deep));
    s.execute("board.mindMapFold", &json!({"id": b})).unwrap();
    assert!(under.iter().all(|n| !visible(&s, *n)));
    s.execute("board.mindMapFold", &json!({"id": b})).unwrap();
    assert!(!folded(&s, b) && under.iter().all(|n| visible(&s, *n)), "b's children show again");
    assert!(folded(&s, under[0]) && !visible(&s, deep), "the one folded inside stays folded");
}

#[test]
fn folding_is_one_undo_step_and_saved_with_the_board() {
    let mut s = board();
    let (_, [a, b, c], under, _) = deep_map(&mut s);
    let open = places(&s, &[a, b, c]);
    fold(&mut s, b, true);
    let shut = places(&s, &[a, b, c]);
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(!folded(&s, b) && under.iter().all(|n| visible(&s, *n)));
    assert_eq!(places(&s, &[a, b, c]), open);
    s.execute("edit.redo", &json!({})).unwrap();
    assert!(folded(&s, b) && under.iter().all(|n| !visible(&s, *n)));
    assert_eq!(places(&s, &[a, b, c]), shut);
    // Saved and read back: still folded, still hidden.
    let text = figcraft_format::to_json(s.doc().unwrap()).unwrap().to_string();
    let (back, _) = figcraft_format::from_json(&text).unwrap();
    assert!(matches!(back.node(b).unwrap().board, Some(BoardItem::MindNode { folded: true, .. })));
    assert!(under.iter().all(|n| !back.node(*n).unwrap().visible));
    // An unfolded node writes nothing more than before.
    fold(&mut s, b, false);
    let text = figcraft_format::to_json(s.doc().unwrap()).unwrap().to_string();
    assert!(!text.contains("\"folded\""));
}

#[test]
fn the_outline_still_lists_folded_nodes_and_moves_them() {
    let mut s = board();
    let (root, [_, b, _], under, deep) = deep_map(&mut s);
    let before: Vec<NodeId> = mind_outline(s.doc().unwrap(), root).iter().map(|r| r.id).collect();
    fold(&mut s, b, true);
    let rows: Vec<NodeId> = mind_outline(s.doc().unwrap(), root).iter().map(|r| r.id).collect();
    assert_eq!(rows, before, "every node is still a row");
    assert!(rows.contains(&deep));
    // A hidden node reordered among hidden siblings stays hidden and keeps its new place.
    s.execute("board.mindMapMove", &json!({"id": under[2], "parent": b, "index": 0})).unwrap();
    assert!(folded(&s, b) && !visible(&s, under[2]));
    fold(&mut s, b, false);
    let first = under.iter().copied().min_by(|x, y| bx(&s, *x).y0.total_cmp(&bx(&s, *y).y0));
    assert_eq!(first, Some(under[2]), "first among them once shown");
}

#[test]
fn adding_or_moving_a_node_under_a_folded_node_opens_it() {
    let mut s = board();
    let (_, [a, b, c], under, _) = deep_map(&mut s);
    fold(&mut s, b, true);
    let new = id(&s.execute("board.mindMapAdd", &json!({"id": b})).unwrap(), "id");
    assert!(!folded(&s, b) && visible(&s, new) && under.iter().all(|n| visible(&s, *n)));
    fold(&mut s, b, true);
    s.execute("board.mindMapMove", &json!({"id": c, "parent": b})).unwrap();
    assert!(!folded(&s, b) && visible(&s, c), "moved there in sight");
    // A node selected inside what folds away: the selection moves to the folded node.
    s.set_selection(vec![under[1]]);
    fold(&mut s, b, true);
    assert_eq!(s.selection(), vec![b]);
    let _ = a;
}

/// A fold hides its branches' labels: a label selected, or typed in, as it folds away gives the
/// selection to the folded node and the typing ends.
#[test]
fn folding_away_a_branch_label_moves_its_selection_and_ends_its_typing() {
    let mut s = board();
    let (_, [_, b, _], under, _) = deep_map(&mut s);
    let label = id(&s.execute("board.label", &json!({"id": branch_to(&s, under[1]), "text": "why"})).unwrap(), "label");
    s.set_selection(vec![label]);
    fold(&mut s, b, true);
    assert!(!visible(&s, label), "the label hides with its branch");
    assert_eq!(s.selection(), vec![b]);
    fold(&mut s, b, false);
    assert!(visible(&s, label));
    let text = crate::board::text_of(s.doc().unwrap(), label).unwrap();
    s.execute("text.edit.begin", &json!({"id": text})).unwrap();
    assert!(s.ds().unwrap().text_edit.is_some());
    fold(&mut s, b, true);
    assert!(s.ds().unwrap().text_edit.is_none(), "the typing ends");
    assert_eq!(s.selection(), vec![b]);
}

#[test]
fn folding_refuses_a_node_with_nothing_under_it_and_bad_params() {
    let mut s = board();
    let (root, [a, ..], _) = map(&mut s);
    assert!(s.execute("board.mindMapFold", &json!({"id": a})).is_err(), "nothing to fold");
    assert!(s.execute("board.mindMapFold", &json!({"id": root, "folded": "yes"})).is_err());
    let sticky = id(&s.execute("board.sticky", &json!({"x": 900, "y": 0})).unwrap(), "id");
    assert!(s.execute("board.mindMapFold", &json!({"id": sticky})).is_err());
    // A malformed id is an error, not the selection.
    s.set_selection(vec![root]);
    assert!(s.execute("board.mindMapFold", &json!({"id": "root"})).is_err());
    assert!(!folded(&s, root) && visible(&s, a));
    assert!(mind_fold(s.doc().unwrap(), a).is_none() && mind_fold(s.doc().unwrap(), sticky).is_none());
    // The first node folds its whole map.
    s.set_selection(vec![root]);
    let out = s.execute("board.mindMapFold", &json!({})).unwrap();
    assert_eq!(out["count"].as_u64(), Some(3));
    assert!(!visible(&s, a));
    let mut d = Session::new();
    d.execute("file.new", &json!({})).unwrap();
    assert!(matches!(d.execute("board.mindMapFold", &json!({"id": root})), Err(crate::EngineError::Disabled(..))));
}

#[test]
fn a_fold_in_a_live_session_reaches_everyone() {
    let mut s = board();
    let (_, [_, b, _], under, _) = deep_map(&mut s);
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 13);
    fold(room.s(0), b, true);
    room.settle();
    room.check();
    let doc = room.server.document();
    assert!(matches!(doc.node(b).unwrap().board, Some(BoardItem::MindNode { folded: true, .. })));
    assert!(under.iter().all(|n| !doc.node(*n).unwrap().visible));
}

#[test]
fn a_duplicated_folded_map_unfolds_its_copy_as_the_original_does() {
    let mut s = board();
    let (_, [_, b, _], under, _) = deep_map(&mut s);
    show(&mut s, under[1], false);
    fold(&mut s, b, true);
    let before: std::collections::BTreeSet<NodeId> = s.doc().unwrap().ids().collect();
    // The whole map selected, as a drag around it does, and duplicated: each layer copied apart.
    let page = s.page().unwrap();
    let all: Vec<NodeId> = s.doc().unwrap().get(page).unwrap().children.clone();
    s.set_selection(all);
    s.execute("edit.duplicate", &json!({})).unwrap();
    let new: Vec<NodeId> = s.doc().unwrap().ids().filter(|i| !before.contains(i)).collect();
    let copy = new.iter().copied().find(|n| folded(&s, *n)).expect("the folded node is copied folded");
    let kept = match &node(&s, copy).board {
        Some(BoardItem::MindNode { kept_hidden, .. }) => kept_hidden.clone(),
        _ => Default::default(),
    };
    assert_eq!(kept.len(), 1, "the record names one layer: {kept:?}");
    let hand = kept.into_iter().next().unwrap();
    assert!(new.contains(&hand), "the copy of the one hidden by hand, not the original");
    fold(&mut s, copy, false);
    assert!(!visible(&s, hand), "the copy hidden by hand stays hidden");
    let nodes = |s: &Session| new.iter().copied().filter(|n| matches!(node(s, *n).board, Some(BoardItem::MindNode { .. }))).collect::<Vec<_>>();
    let hidden: Vec<NodeId> = nodes(&s).into_iter().filter(|n| !visible(&s, *n)).collect();
    assert_eq!(hidden, vec![hand], "the rest of the copied map shows");
}

#[test]
fn a_folded_away_topic_copied_on_its_own_shows() {
    let mut s = board();
    let (_, [_, b, _], under, _) = deep_map(&mut s);
    show(&mut s, under[1], false);
    fold(&mut s, b, true);
    let new_since = |s: &Session, before: &std::collections::BTreeSet<NodeId>| -> Vec<NodeId> {
        s.doc().unwrap().ids().filter(|i| !before.contains(i) && matches!(node(s, *i).board, Some(BoardItem::MindNode { .. }))).collect()
    };
    // Picked in the outline and duplicated: the copy stands apart from the fold, in sight.
    let before: std::collections::BTreeSet<NodeId> = s.doc().unwrap().ids().collect();
    s.set_selection(vec![under[2]]);
    s.execute("edit.duplicate", &json!({})).unwrap();
    let copies = new_since(&s, &before);
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert!(visible(&s, copies[0]), "the copy shows");
    assert!(!visible(&s, under[2]), "the original stays folded away");
    // One hidden by hand is copied hidden.
    let before: std::collections::BTreeSet<NodeId> = s.doc().unwrap().ids().collect();
    s.set_selection(vec![under[1]]);
    s.execute("edit.duplicate", &json!({})).unwrap();
    assert!(new_since(&s, &before).iter().all(|c| !visible(&s, *c)), "hidden by hand stays hidden");
    // Copied and pasted: the same.
    let before: std::collections::BTreeSet<NodeId> = s.doc().unwrap().ids().collect();
    s.set_selection(vec![under[2]]);
    s.execute("edit.copy", &json!({})).unwrap();
    s.execute("edit.paste", &json!({})).unwrap();
    let pasted = new_since(&s, &before);
    assert!(!pasted.is_empty() && pasted.iter().all(|c| visible(&s, *c)), "pasted copy shows");
    // Unfolded, the originals come back as they were.
    fold(&mut s, b, false);
    assert!(visible(&s, under[0]) && visible(&s, under[2]) && !visible(&s, under[1]));
}

#[test]
fn settling_an_edit_elsewhere_leaves_folded_maps_untouched() {
    let mut s = board();
    let (_, [_, b, _], under, _) = deep_map(&mut s);
    show(&mut s, under[1], false);
    fold(&mut s, b, true);
    let sticky = id(&s.execute("board.sticky", &json!({"x": 2000, "y": 2000})).unwrap(), "id");
    let mut doc = s.doc().unwrap().clone();
    let before = doc.clone();
    doc.take_dirty();
    crate::board::settle_mind_maps(&mut doc, &before, &[sticky].into());
    let mind: Vec<NodeId> = doc
        .dirty()
        .iter()
        .copied()
        .filter(|n| matches!(doc.node(*n).and_then(|n| n.board.as_ref()), Some(BoardItem::MindNode { .. }) | Some(BoardItem::Connector(_))))
        .collect();
    assert!(mind.is_empty(), "nothing in the map is written: {mind:?}");
}

#[test]
fn folding_lets_go_of_a_branch_it_hides() {
    let mut s = board();
    let (_, [_, b, _], under, _) = deep_map(&mut s);
    let line = branch_to(&s, under[0]);
    s.set_selection(vec![line]);
    fold(&mut s, b, true);
    assert_eq!(s.selection(), vec![b], "the selection moves to the folded node");
}

fn show(s: &mut Session, n: NodeId, visible: bool) {
    s.execute("object.toggleVisible", &json!({"ids": [n], "visible": visible})).unwrap();
}

#[test]
fn a_layer_hidden_by_hand_stays_hidden_when_the_fold_opens() {
    let mut s = board();
    let (_, [_, b, _], under, deep) = deep_map(&mut s);
    show(&mut s, under[1], false);
    fold(&mut s, b, true);
    assert!(under.iter().all(|n| !visible(&s, *n)));
    // Saved and read back, the fold still knows which one was hidden by hand.
    let text = figcraft_format::to_json(s.doc().unwrap()).unwrap().to_string();
    let (back, _) = figcraft_format::from_json(&text).unwrap();
    assert!(matches!(&back.node(b).unwrap().board, Some(BoardItem::MindNode { kept_hidden, .. }) if kept_hidden.contains(&under[1])));
    fold(&mut s, b, false);
    assert!(!visible(&s, under[1]), "hidden by hand before the fold: still hidden");
    assert!(visible(&s, under[0]) && visible(&s, under[2]) && visible(&s, deep), "the rest shows");
    assert!(matches!(&node(&s, b).board, Some(BoardItem::MindNode { kept_hidden, .. }) if kept_hidden.is_empty()), "nothing left recorded");
    // Inside a fold within a fold, the record follows the fold that still hides it.
    show(&mut s, deep, false);
    fold(&mut s, under[0], true);
    fold(&mut s, b, true);
    fold(&mut s, under[0], false);
    assert!(!visible(&s, deep), "b still folds it away");
    fold(&mut s, b, false);
    assert!(!visible(&s, deep), "and it was hidden by hand");
    assert!(visible(&s, under[0]) && visible(&s, under[2]));
}

#[test]
fn showing_a_folded_away_layer_waits_for_the_fold_to_open() {
    let mut s = board();
    let (_, [_, b, _], under, _) = deep_map(&mut s);
    show(&mut s, under[1], false);
    fold(&mut s, b, true);
    // Shown by hand while folded: the fold still hides it, so the map matches its count.
    show(&mut s, under[1], true);
    assert!(!visible(&s, under[1]) && folded(&s, b));
    assert!(under.iter().all(|n| !visible(&s, *n)));
    fold(&mut s, b, false);
    assert!(visible(&s, under[1]), "shown once the fold opens, as asked");
}

#[test]
fn hiding_a_folded_away_layer_keeps_it_hidden_when_the_fold_opens() {
    let mut s = board();
    let (_, [_, b, _], under, _) = deep_map(&mut s);
    fold(&mut s, b, true);
    // Hidden while the fold already hides it, by Show/Hide and by its property.
    show(&mut s, under[1], false);
    s.execute("node.set", &json!({"ids": [under[2]], "props": {"visible": false}})).unwrap();
    assert!(under.iter().all(|n| !visible(&s, *n)) && folded(&s, b));
    fold(&mut s, b, false);
    assert!(!visible(&s, under[1]) && !visible(&s, under[2]), "hidden as asked");
    assert!(visible(&s, under[0]), "the other one shows");
    // Hidden, then shown again, while folded: it shows when the fold opens.
    fold(&mut s, b, true);
    show(&mut s, under[0], false);
    show(&mut s, under[0], true);
    assert!(!visible(&s, under[0]));
    fold(&mut s, b, false);
    assert!(visible(&s, under[0]));
    // Undo takes the wish back with the step that made it.
    fold(&mut s, b, true);
    show(&mut s, under[0], false);
    s.execute("edit.undo", &json!({})).unwrap();
    fold(&mut s, b, false);
    assert!(visible(&s, under[0]));
}

#[test]
fn deleting_a_folded_node_keeps_what_was_hidden_by_hand_hidden() {
    let mut s = board();
    let (_, [_, b, _], under, deep) = deep_map(&mut s);
    show(&mut s, under[1], false);
    fold(&mut s, b, true);
    show(&mut s, deep, false);
    s.execute("edit.delete", &json!({"ids": [b]})).unwrap();
    assert!(!visible(&s, under[1]) && !visible(&s, deep), "hidden by hand, before or during the fold");
    assert!(visible(&s, under[0]) && visible(&s, under[2]), "the others float free in sight");
}

#[test]
fn a_duplicated_page_unfolds_its_copy_as_the_original_does() {
    let mut s = board();
    let (_, [_, b, _], under, _) = deep_map(&mut s);
    show(&mut s, under[1], false);
    fold(&mut s, b, true);
    let page = id(&s.execute("page.duplicate", &json!({})).unwrap(), "id");
    let doc = s.doc().unwrap();
    let on_copy = |doc: &figcraft_doc::Document| -> Vec<NodeId> { doc.nodes().filter(|n| doc.page_of(n.id) == Some(page)).map(|n| n.id).collect() };
    let copy = on_copy(doc).into_iter().find(|n| folded(&s, *n)).expect("the folded node is copied folded");
    let kids = |s: &Session| -> Vec<NodeId> {
        let doc = s.doc().unwrap();
        let mut v: Vec<NodeId> = doc
            .nodes()
            .filter_map(|l| match &l.board {
                Some(BoardItem::Connector(c)) if c.branch && c.from.node() == Some(copy) => c.to.node(),
                _ => None,
            })
            .collect();
        v.sort_by(|x, y| bx(s, *x).y0.total_cmp(&bx(s, *y).y0));
        v
    };
    assert_eq!(kids(&s).len(), 3);
    assert!(kids(&s).iter().all(|k| !visible(&s, *k)), "folded away in the copy too");
    fold(&mut s, copy, false);
    let shown: Vec<bool> = kids(&s).iter().map(|k| visible(&s, *k)).collect();
    assert_eq!(shown.iter().filter(|v| !**v).count(), 1, "only the copy of the one hidden by hand stays hidden: {shown:?}");
    let lines_shown = s.doc().unwrap().nodes().filter(|l| on_copy(s.doc().unwrap()).contains(&l.id)).all(|l| match &l.board {
        Some(BoardItem::Connector(c)) if c.branch => l.visible,
        _ => true,
    });
    assert!(lines_shown, "every branch of the copy shows");
    // The original is unchanged and unfolds the same way.
    fold(&mut s, b, false);
    assert!(!visible(&s, under[1]) && visible(&s, under[0]) && visible(&s, under[2]));
}

#[test]
fn deleting_the_last_branch_of_a_folded_map_shows_what_it_hid() {
    let mut s = board();
    let (root, [a, b, c], lines) = map(&mut s);
    s.execute("edit.delete", &json!({"ids": [b, c]})).unwrap();
    fold(&mut s, root, true);
    assert!(!visible(&s, a));
    s.execute("edit.delete", &json!({"ids": [lines[0]]})).unwrap();
    assert!(visible(&s, a), "the child left without its branch shows");
    assert!(!folded(&s, root), "a folded node with nothing under it opens");
    s.execute("edit.undo", &json!({})).unwrap();
    assert!(folded(&s, root) && !visible(&s, a), "one undo folds it again");
}
