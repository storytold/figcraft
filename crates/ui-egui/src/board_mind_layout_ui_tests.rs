//! The bar over a selected mind map node ends in its map's layout menu (#2642): it reads the sides
//! the map grows on, and a choice turns the whole map.

use figcraft_engine::board::{MindSides, mind_sides};
use serde_json::json;

use crate::board_ui_tests::{board, click, mind_map, select};
use crate::live_tests::{flat, has_text, text_center};

#[test]
fn a_selected_mind_map_node_has_a_layout_menu_that_turns_its_map() {
    let mut u = board();
    let (root, [first, ..], _) = mind_map(&mut u);
    select(&mut u, &[first]);
    let sides = |u: &crate::layers_drag_tests::Ui| mind_sides(u.app.session.doc().unwrap(), root);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "Right"), "the menu reads Right");
    click(&mut u, text_center(&shapes, "Right"));
    let shapes = flat(&u.frame_output(vec![]).shapes);
    for name in ["✓ Right", "    Left", "    Both sides"] {
        assert!(has_text(&shapes, name), "{name:?} in the menu");
    }
    click(&mut u, text_center(&shapes, "    Both sides"));
    assert_eq!(sides(&u), Some(MindSides::Both));
    u.frame(vec![]);
    assert!(has_text(&flat(&u.frame_output(vec![]).shapes), "Both sides"), "the menu reads Both sides");
    u.app.run("edit.undo", json!({}));
    assert_eq!(sides(&u), Some(MindSides::Right));
}
