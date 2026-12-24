//! The Outline section of a board's side panel (#2642): the selected mind map as an indented list
//! whose rows select, rename, add, indent, outdent and reorder its nodes, drawn headless.

use egui::{Event, Key, Modifiers, Pos2, vec2};
use figcraft_doc::{BoardItem, NodeId};
use figcraft_engine::board::{mind_outline, text_of};
use serde_json::json;

use crate::board_ui_tests::{board, click, mind_map, select};
use crate::layers_drag_tests::Ui;
use crate::list_drag::grip_id;
use crate::live_tests::{flat, has_text, text_center};
use crate::mind_outline::field_id;
use crate::shortcuts_tests::press;

/// A board with a mind map, its first child selected and the side panel open.
fn open() -> (Ui, NodeId, [NodeId; 3]) {
    let mut u = board();
    let (root, kids, _) = mind_map(&mut u);
    u.app.ui.board_panel = true;
    select(&mut u, &[kids[0]]);
    (u, root, kids)
}

/// The middle of `node`'s row field, as laid out last frame.
fn field(u: &Ui, node: NodeId) -> Pos2 {
    u.ctx.read_response(field_id(node).with("click")).unwrap_or_else(|| panic!("no row for {node:?}")).rect.center()
}

fn editing(u: &Ui, node: NodeId) -> bool {
    u.ctx.memory(|m| m.has_focus(field_id(node).with("te")))
}

/// The outline's ids, top to bottom, with their depths.
fn order(u: &Ui, node: NodeId) -> Vec<(NodeId, usize)> {
    mind_outline(u.app.session.doc().unwrap(), node).into_iter().map(|r| (r.id, r.depth)).collect()
}

fn text(u: &Ui, n: NodeId) -> String {
    let doc = u.app.session.doc().unwrap();
    doc.node(text_of(doc, n).unwrap()).unwrap().kind.text().unwrap().characters.clone()
}

#[test]
fn the_outline_lists_the_map_and_a_row_selects_its_node() {
    let (mut u, root, kids) = open();
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "Outline"));
    let rows = [root, kids[0], kids[1], kids[2]].map(|n| field(&u, n));
    assert!(rows.windows(2).all(|w| w[0].y < w[1].y), "top to bottom in the map's order");
    assert!(rows[1].x > rows[0].x, "children are indented under the first node");
    // A click on a row's grip selects its node on the canvas.
    let grip = u.ctx.read_response(grip_id("mind_outline", 3)).unwrap().rect.center();
    click(&mut u, grip);
    assert_eq!(u.app.session.selection(), [kids[2]]);
    // Nothing in a mind map selected: no outline.
    let other = u.app.run("board.sticky", json!({"x": 900, "y": 900})).unwrap();
    select(&mut u, &[NodeId(other["id"].as_u64().unwrap())]);
    assert!(u.ctx.read_response(field_id(root).with("click")).is_none());
}

#[test]
fn a_row_renames_its_node_and_enter_adds_the_next_topic_to_type_in() {
    let (mut u, root, kids) = open();
    let at = field(&u, kids[1]);
    click(&mut u, at);
    assert!(editing(&u, kids[1]));
    assert_eq!(u.app.session.selection(), [kids[1]], "editing a row selects its node");
    u.frame(vec![Event::Text("Plan".into())]);
    press(&mut u, Key::Enter, Modifiers::NONE);
    u.frame(vec![]);
    u.frame(vec![]);
    assert_eq!(text(&u, kids[1]), "Plan");
    let rows = order(&u, root);
    assert_eq!(rows.len(), 5);
    let (new, depth) = rows[3];
    assert_eq!((rows[2].0, depth), (kids[1], 1), "a sibling right after it");
    assert!(u.app.session.doc().unwrap().node(new).is_some_and(|n| matches!(n.board, Some(BoardItem::MindNode { .. }))));
    assert!(editing(&u, new), "the new topic's row takes the keyboard");
}

#[test]
fn a_list_pasted_in_a_row_adds_the_next_topics_and_one_line_pastes_into_it() {
    let (mut u, root, kids) = open();
    let at = field(&u, kids[1]);
    click(&mut u, at);
    assert!(editing(&u, kids[1]));
    u.frame(vec![Event::Paste("- One\n\t- One a\n- Two".into())]);
    u.frame(vec![]);
    let rows = order(&u, root);
    let texts: Vec<(String, usize)> = rows.iter().map(|(n, d)| (text(&u, *n), *d)).collect();
    let want = [("Topic", 0), ("Idea 1", 1), ("Idea 2", 1), ("One", 1), ("One a", 2), ("Two", 1), ("Idea 3", 1)];
    assert_eq!(texts, want.map(|(t, d)| (t.to_string(), d)), "siblings right after the row, in order");
    assert_eq!(text(&u, kids[1]), "Idea 2", "the row's own text is untouched");
    assert_eq!(u.app.session.selection().len(), 3, "the new topics are selected");
    assert!(!editing(&u, kids[1]));
    // One line pastes into the row being edited, as before.
    select(&mut u, &[kids[2]]);
    let at = field(&u, kids[2]);
    click(&mut u, at);
    assert!(editing(&u, kids[2]));
    let before = order(&u, root).len();
    u.frame(vec![Event::Paste("Renamed".into())]);
    press(&mut u, Key::Enter, Modifiers::NONE);
    u.frame(vec![]);
    u.frame(vec![]);
    assert_eq!(text(&u, kids[2]), "Renamed");
    assert_eq!(order(&u, root).len(), before + 1, "only Enter's new topic");
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
}

#[test]
fn tab_indents_shift_tab_outdents_and_alt_arrows_reorder() {
    let (mut u, root, kids) = open();
    let at = field(&u, kids[1]);
    click(&mut u, at);
    press(&mut u, Key::Tab, Modifiers::NONE);
    u.frame(vec![]);
    assert_eq!(order(&u, root), [(root, 0), (kids[0], 1), (kids[1], 2), (kids[2], 1)]);
    assert!(editing(&u, kids[1]), "the row keeps the keyboard");
    press(&mut u, Key::Tab, Modifiers::SHIFT);
    u.frame(vec![]);
    assert_eq!(order(&u, root), [(root, 0), (kids[0], 1), (kids[1], 1), (kids[2], 1)]);
    press(&mut u, Key::ArrowUp, Modifiers::ALT);
    u.frame(vec![]);
    assert_eq!(order(&u, root), [(root, 0), (kids[1], 1), (kids[0], 1), (kids[2], 1)]);
    press(&mut u, Key::ArrowDown, Modifiers::ALT);
    u.frame(vec![]);
    assert_eq!(order(&u, root), [(root, 0), (kids[0], 1), (kids[1], 1), (kids[2], 1)]);
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
}

#[test]
fn a_row_dragged_by_its_grip_lands_beside_the_row_it_is_let_go_above() {
    let (mut u, root, kids) = open();
    let grip = |u: &Ui, i: usize| u.ctx.read_response(grip_id("mind_outline", i)).unwrap().rect.center();
    let (from, to) = (grip(&u, 3), grip(&u, 1) - vec2(0.0, 10.0));
    u.drag_to(from, to);
    u.button(to, false);
    u.frame(vec![]);
    assert_eq!(order(&u, root), [(root, 0), (kids[2], 1), (kids[0], 1), (kids[1], 1)]);
    let undo = u.app.session.ds().unwrap().history.undo.len();
    u.app.run("edit.undo", json!({}));
    assert_eq!(u.app.session.ds().unwrap().history.undo.len(), undo - 1, "one undo step");
    assert_eq!(order(&u, root), [(root, 0), (kids[0], 1), (kids[1], 1), (kids[2], 1)]);
}

#[test]
fn the_layout_menu_opens_the_outline_beside_the_canvas() {
    let mut u = board();
    let (_, kids, _) = mind_map(&mut u);
    select(&mut u, &[kids[0]]);
    assert!(!u.app.ui.board_panel);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    click(&mut u, text_center(&shapes, "Right"));
    let shapes = flat(&u.frame_output(vec![]).shapes);
    click(&mut u, text_center(&shapes, "    Outline"));
    assert!(u.app.ui.board_panel);
    u.frame(vec![]);
    assert!(u.ctx.read_response(field_id(kids[0]).with("click")).is_some(), "the outline shows");
}
