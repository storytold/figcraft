//! The More shapes panel on a board: its search narrows the tiles, a click on a tile places the
//! shape in the middle of the view and a drag places it where it is let go on the board.

use egui::{Event, Pos2};
use figcraft_doc::{BoardItem, BoardShape, NodeId};
use serde_json::json;

use crate::LeftTab;
use crate::board_ui_tests::{board, click};
use crate::layers_drag_tests::Ui;

/// The board with the panel open, AccessKit on.
fn panel() -> Ui {
    let mut u = board();
    u.ctx.enable_accesskit();
    u.app.run("board.moreShapes", json!({}));
    u.frame(vec![]);
    u.frame(vec![]);
    assert_eq!(u.app.ui.left_tab, LeftTab::Shapes);
    u
}

/// The centre of the drawn control named `label`, if any.
fn find(u: &mut Ui, label: &str) -> Option<Pos2> {
    let tree = u.frame_output(vec![]).platform_output.accesskit_update.unwrap().nodes;
    let b = tree.into_iter().map(|(_, n)| n).find(|n| n.label() == Some(label))?.bounds()?;
    Some(Pos2::new(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
}

/// The shapes with text on the board and their outlines.
fn shapes(u: &Ui) -> Vec<(NodeId, BoardShape)> {
    let doc = u.app.session.doc().unwrap();
    doc.nodes()
        .filter_map(|n| match n.board {
            Some(BoardItem::Shape { shape, .. }) => Some((n.id, shape)),
            _ => None,
        })
        .collect()
}

#[test]
fn searching_data_shows_the_database_and_hides_the_rest() {
    let mut u = panel();
    assert!(find(&mut u, "Server").is_some() && find(&mut u, "Star").is_some(), "every set shows before a search");
    let field = find(&mut u, "Search shapes").expect("the search field");
    click(&mut u, field);
    u.frame(vec![Event::Text("data".into())]);
    u.frame(vec![]);
    assert!(find(&mut u, "Database").is_some(), "the database symbol shows");
    assert!(find(&mut u, "Star").is_none() && find(&mut u, "Server").is_none(), "what doesn't match is hidden");
}

#[test]
fn a_click_on_a_tile_places_the_shape_in_the_middle_of_the_view() {
    let mut u = panel();
    let tile = find(&mut u, "Cloud").expect("the cloud tile");
    click(&mut u, tile);
    let placed = shapes(&u);
    assert_eq!(placed.iter().map(|(_, b)| *b).collect::<Vec<_>>(), vec![BoardShape::Cloud]);
    let middle = u.app.to_page(u.app.canvas.rect.center());
    let at = u.app.session.doc().unwrap().world_bounds(placed[0].0).unwrap().center();
    assert!((at.x - middle.x).abs() < 1.0 && (at.y - middle.y).abs() < 1.0, "{at:?} in the middle of the view {middle:?}");
    assert_eq!(u.app.session.selection(), vec![placed[0].0]);
}

#[test]
fn a_tile_dragged_onto_the_board_places_the_shape_where_it_is_let_go() {
    let mut u = panel();
    let tile = find(&mut u, "Server").expect("the server tile");
    let drop = u.app.canvas.rect.center() + egui::vec2(120.0, 80.0);
    u.drag_to(tile, drop);
    assert!(shapes(&u).is_empty(), "nothing is placed while it is dragged");
    u.button(drop, false);
    u.frame(vec![]);
    let placed = shapes(&u);
    assert_eq!(placed.iter().map(|(_, b)| *b).collect::<Vec<_>>(), vec![BoardShape::Server]);
    let want = u.app.to_page(drop);
    let at = u.app.session.doc().unwrap().world_bounds(placed[0].0).unwrap().center();
    assert!((at.x - want.x).abs() < 1.0 && (at.y - want.y).abs() < 1.0, "{at:?} at the drop point {want:?}");

    // Let go back over the panel, it places nothing.
    let tile = find(&mut u, "Server").expect("the server tile");
    u.drag_to(tile, tile + egui::vec2(0.0, 60.0));
    u.button(tile + egui::vec2(0.0, 60.0), false);
    u.frame(vec![]);
    assert_eq!(shapes(&u).len(), 1);
}
