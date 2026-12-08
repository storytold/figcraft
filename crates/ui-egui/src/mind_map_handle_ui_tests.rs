//! The "+" handles beside a selected mind map node (#2226), drawn headless: on the side its
//! children grow on (both sides of a first node on both sides, below in an org chart), only for one
//! node with the Move tool; a click adds a child of that node there, selects it and types in it,
//! and one undo takes it away.

use egui::{LayerId, Order, Rect};
use figcraft_doc::{BoardItem, NodeId};
use figcraft_engine::tools::ToolId;
use serde_json::json;

use crate::board_ui_tests::{board, click, mind_map, select};
use crate::layers_drag_tests::Ui;
use crate::mind_handles::{SIBLING, fold_id, handle_id};

/// Where the "+" for a way shows, if it does.
fn handle(u: &Ui, side: &str) -> Option<Rect> {
    let layer = LayerId::new(Order::Middle, handle_id(side));
    u.ctx.memory(|m| m.areas().visible_last_frame(&layer)).then(|| u.ctx.memory(|m| m.area_rect(layer.id))).flatten()
}

fn screen_box(u: &Ui, n: NodeId) -> Rect {
    let b = u.app.session.doc().unwrap().world_bounds(n).unwrap();
    Rect::from_two_pos(u.app.to_screen(b.x0, b.y0), u.app.to_screen(b.x1, b.y1))
}

fn layout(u: &mut Ui, n: NodeId, layout: &str) {
    u.app.run("board.mindMapLayout", json!({"id": n, "layout": layout})).unwrap();
}

/// The mind map node a branch arrives at `n` from.
fn parent(u: &Ui, n: NodeId) -> Option<NodeId> {
    u.app.session.doc().unwrap().nodes().find_map(|l| match &l.board {
        Some(BoardItem::Connector(c)) if c.branch && c.to.node() == Some(n) => c.from.node(),
        _ => None,
    })
}

#[test]
fn handles_show_on_the_side_a_nodes_children_grow_on() {
    let mut u = board();
    let (root, kids, _) = mind_map(&mut u);
    select(&mut u, &[kids[0]]);
    let r = screen_box(&u, kids[0]);
    let h = handle(&u, "right").expect("a handle right of a node of a map growing right");
    assert!(h.min.x > r.max.x && (h.center().y - r.center().y).abs() < 1.0, "{h:?} beside {r:?}");
    assert!(handle(&u, "left").is_none() && handle(&u, "down").is_none(), "only on the growing side");
    // On both sides the first node has one each side.
    layout(&mut u, root, "both");
    select(&mut u, &[root]);
    let r = screen_box(&u, root);
    assert!(handle(&u, "right").is_some_and(|h| h.min.x > r.max.x), "right of the first node");
    assert!(handle(&u, "left").is_some_and(|h| h.max.x < r.min.x), "left of the first node");
    // A screen reader tells the two apart: each button's name says its side.
    u.ctx.enable_accesskit();
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    let named = |side: &str| nodes.iter().any(|(_, n)| n.label().is_some_and(|l| l.starts_with("Add a subtopic") && l.ends_with(side)));
    assert!(named("right") && named("left"), "one button named for each side");
    // An org chart's is below.
    layout(&mut u, root, "down");
    select(&mut u, &[root]);
    let r = screen_box(&u, root);
    assert!(handle(&u, "down").is_some_and(|h| h.min.y > r.max.y && (h.center().x - r.center().x).abs() < 1.0), "below the node");
    assert!(handle(&u, "right").is_none() && handle(&u, "left").is_none());
    // Two layers selected, or another tool: none.
    select(&mut u, &[root, kids[0]]);
    assert!(handle(&u, "down").is_none(), "two layers");
    select(&mut u, &[root]);
    u.app.session.set_tool(ToolId::Hand);
    u.frame(vec![]);
    u.frame(vec![]);
    assert!(handle(&u, "down").is_none(), "another tool");
}

#[test]
fn clicking_a_handle_adds_a_child_there_and_types_in_it() {
    let mut u = board();
    let (root, _, _) = mind_map(&mut u);
    layout(&mut u, root, "both");
    select(&mut u, &[root]);
    let count = u.app.session.doc().unwrap().ids().count();
    let r = screen_box(&u, root);
    // Two children on the right and one on the left: the right handle still adds on the right.
    let at = handle(&u, "right").expect("a handle on the right").center();
    click(&mut u, at);
    // While typing, the selection is the node's text.
    let sel = u.app.session.selection().first().copied().expect("the new node is selected");
    let new = figcraft_engine::board::owner_of_text(u.app.session.doc().unwrap(), sel).unwrap_or(sel);
    assert_eq!(parent(&u, new), Some(root), "a child of the node");
    assert!(screen_box(&u, new).min.x > r.max.x, "on the handle's side");
    let te = u.app.session.ds().unwrap().text_edit.clone().expect("typing");
    assert_eq!(figcraft_engine::board::owner_of_text(u.app.session.doc().unwrap(), te.id), Some(new), "typing in the new node");
    u.app.run("edit.undo", json!({})).unwrap();
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap().ids().count(), count, "one undo takes it away");
}

/// The node the selection is in (while typing, the selection is the node's text).
fn selected_node(u: &Ui) -> NodeId {
    let sel = u.app.session.selection().first().copied().expect("a selection");
    figcraft_engine::board::owner_of_text(u.app.session.doc().unwrap(), sel).unwrap_or(sel)
}

#[test]
fn a_child_node_also_shows_a_sibling_handle_where_its_next_sibling_goes() {
    let mut u = board();
    let (root, kids, _) = mind_map(&mut u);
    select(&mut u, &[root]);
    assert!(handle(&u, SIBLING).is_none(), "the first node has no siblings");
    // A child of a map growing right: a child handle on its right and a sibling handle below.
    select(&mut u, &[kids[0]]);
    let r = screen_box(&u, kids[0]);
    let child = handle(&u, "right").expect("the child handle");
    let sib = handle(&u, SIBLING).expect("the sibling handle");
    assert!(sib.min.y > r.max.y && (sib.center().x - r.center().x).abs() < 1.0, "{sib:?} under {r:?}");
    assert!(!sib.intersects(child), "two handles apart");
    u.ctx.enable_accesskit();
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    assert!(nodes.iter().any(|(_, n)| n.label().is_some_and(|l| l.starts_with("Add a sibling topic"))), "named for what it adds");
    // A click adds a sibling right after it, below it, and types in it; one undo takes it away.
    let count = u.app.session.doc().unwrap().ids().count();
    click(&mut u, sib.center());
    let new = selected_node(&u);
    assert_eq!(parent(&u, new), Some(root), "a sibling, not a child");
    let next = |u: &Ui, n| figcraft_engine::board::mind_sibling(u.app.session.doc().unwrap(), n, 1);
    assert_eq!(next(&u, kids[0]), Some(new), "right after the node");
    assert_eq!(next(&u, new), Some(kids[1]), "before the node's next sibling");
    assert!(screen_box(&u, new).min.y > screen_box(&u, kids[0]).max.y, "below the node");
    let te = u.app.session.ds().unwrap().text_edit.clone().expect("typing");
    assert_eq!(figcraft_engine::board::owner_of_text(u.app.session.doc().unwrap(), te.id), Some(new), "typing in the new node");
    u.app.run("edit.undo", json!({})).unwrap();
    u.frame(vec![]);
    assert_eq!(u.app.session.doc().unwrap().ids().count(), count, "one undo takes it away");
    // An org chart's: the child handle below, the sibling handle on its right adds one to its right.
    layout(&mut u, root, "down");
    select(&mut u, &[kids[0]]);
    let r = screen_box(&u, kids[0]);
    assert!(handle(&u, "down").is_some_and(|h| h.min.y > r.max.y), "the child handle below");
    let sib = handle(&u, SIBLING).expect("the sibling handle");
    assert!(sib.min.x > r.max.x && (sib.center().y - r.center().y).abs() < 1.0, "{sib:?} right of {r:?}");
    click(&mut u, sib.center());
    let new = selected_node(&u);
    assert_eq!(parent(&u, new), Some(root));
    assert!(screen_box(&u, new).min.x > screen_box(&u, kids[0]).max.x, "right of the node");
    assert!(screen_box(&u, new).max.x < screen_box(&u, kids[1]).min.x, "before its next sibling");
}

/// Where node `n`'s fold toggle shows, if it does.
fn fold_toggle(u: &Ui, n: NodeId) -> Option<Rect> {
    let layer = LayerId::new(Order::Middle, fold_id(n));
    u.ctx.memory(|m| m.areas().visible_last_frame(&layer)).then(|| u.ctx.memory(|m| m.area_rect(layer.id))).flatten()
}

#[test]
fn clicking_the_fold_toggle_folds_a_branch_and_its_count_unfolds_it() {
    let mut u = board();
    let (_, kids, _) = mind_map(&mut u);
    let under: Vec<NodeId> = (0..2).map(|_| NodeId(u.app.run("board.mindMapAdd", json!({"id": kids[1]})).unwrap()["id"].as_u64().unwrap())).collect();
    select(&mut u, &[kids[0]]);
    assert!(fold_toggle(&u, kids[0]).is_none(), "nothing under it, nothing to fold");
    select(&mut u, &[kids[1]]);
    let r = screen_box(&u, kids[1]);
    let toggle = fold_toggle(&u, kids[1]).expect("a toggle beside a node with children");
    assert!(toggle.min.x > r.max.x && (toggle.center().y - r.center().y).abs() < 1.0, "{toggle:?} at the right edge of {r:?}");
    assert!(!toggle.intersects(handle(&u, "right").unwrap()), "clear of the + handle");
    let visible = |u: &Ui, n: NodeId| u.app.session.doc().unwrap().node(n).unwrap().visible;
    click(&mut u, toggle.center());
    assert!(matches!(u.app.session.doc().unwrap().node(kids[1]).unwrap().board, Some(BoardItem::MindNode { folded: true, .. })));
    assert!(under.iter().all(|n| !visible(&u, *n)), "its children are hidden");
    // Its count shows with nothing selected, and says what it does.
    select(&mut u, &[]);
    let badge = fold_toggle(&u, kids[1]).expect("a folded node shows its count");
    u.ctx.enable_accesskit();
    let nodes = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    assert!(nodes.iter().any(|(_, n)| n.label().is_some_and(|l| l.starts_with("Unfold 2 topics"))), "named with its count");
    click(&mut u, badge.center());
    assert!(under.iter().all(|n| visible(&u, *n)), "unfolded");
    assert!(fold_toggle(&u, kids[1]).is_none(), "an open node's toggle shows only when it is selected");
    // One undo folds it again.
    u.app.run("edit.undo", json!({})).unwrap();
    u.frame(vec![]);
    assert!(under.iter().all(|n| !visible(&u, *n)));
}

#[test]
fn a_folded_away_node_selected_in_the_outline_shows_no_handles() {
    let mut u = board();
    let (_, kids, _) = mind_map(&mut u);
    let add = |u: &mut Ui, to: NodeId| NodeId(u.app.run("board.mindMapAdd", json!({"id": to})).unwrap()["id"].as_u64().unwrap());
    let under = add(&mut u, kids[1]);
    add(&mut u, under);
    u.app.run("board.mindMapFold", json!({"id": kids[1], "folded": true})).unwrap();
    // The outline selects a row's node, folded away or not.
    select(&mut u, &[under]);
    assert!(!u.app.session.doc().unwrap().node(under).unwrap().visible);
    assert!(fold_toggle(&u, under).is_none(), "no fold toggle where it was");
    for key in ["right", "left", "down", SIBLING] {
        assert!(handle(&u, key).is_none(), "no {key} handle where it was");
    }
    assert!(fold_toggle(&u, kids[1]).is_some(), "the folded node still shows its count");
}
