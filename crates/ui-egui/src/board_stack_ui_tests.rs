//! The bar over a selected sticky stack ends in its stack menu: it reads how the stack lies, fans
//! it out or piles it up, and spreads it into a grid of loose stickies.

use figcraft_doc::{BoardItem, NodeId, StackLayout};
use figcraft_engine::board::{stack_of, stack_stickies};
use serde_json::json;

use crate::board_ui_tests::{board, click, select};
use crate::live_tests::{flat, has_text, text_center};

fn layout(u: &crate::layers_drag_tests::Ui, k: NodeId) -> Option<StackLayout> {
    match u.app.session.doc().unwrap().node(k)?.board {
        Some(BoardItem::Stack { layout }) => Some(layout),
        _ => None,
    }
}

#[test]
fn a_selected_stack_has_a_menu_that_fans_piles_and_spreads_it() {
    let mut u = board();
    let ids: Vec<NodeId> =
        (0..3).map(|i| NodeId(u.app.session.execute("board.sticky", &json!({"x": i * 400, "y": 0})).unwrap()["id"].as_u64().unwrap())).collect();
    let k = NodeId(u.app.session.execute("board.stack", &json!({"ids": ids})).unwrap()["id"].as_u64().unwrap());
    select(&mut u, &[k]);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "Piled"), "the menu reads Piled");
    click(&mut u, text_center(&shapes, "Piled"));
    let shapes = flat(&u.frame_output(vec![]).shapes);
    for name in ["✓ Piled", "    Fan out", "    Spread into a grid"] {
        assert!(has_text(&shapes, name), "{name:?} in the menu");
    }
    click(&mut u, text_center(&shapes, "    Fan out"));
    assert_eq!(layout(&u, k), Some(StackLayout::Fan));
    u.frame(vec![]);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "Fan out"), "the menu reads Fan out");

    click(&mut u, text_center(&shapes, "Fan out"));
    let shapes = flat(&u.frame_output(vec![]).shapes);
    click(&mut u, text_center(&shapes, "    Spread into a grid"));
    let doc = u.app.session.doc().unwrap();
    assert!(!doc.contains(k) && ids.iter().all(|i| stack_of(doc, *i).is_none()), "spread out, the stack gone");
    assert_eq!(u.app.session.selection(), ids);

    u.app.run("edit.undo", json!({}));
    assert_eq!(stack_stickies(u.app.session.doc().unwrap(), k), ids);
    u.app.run("edit.undo", json!({}));
    assert_eq!(layout(&u, k), Some(StackLayout::Pile));
}
