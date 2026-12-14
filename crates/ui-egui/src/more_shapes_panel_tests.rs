//! The More shapes panel on a board: its search narrows the tiles, a click on a tile places the
//! shape in the middle of the view and a drag places it where it is let go on the board.

use egui::{Event, Key, Modifiers, Pos2};
use figcraft_doc::{BoardItem, BoardShape, NodeId};
use serde_json::json;

use crate::LeftTab;
use crate::board_ui_tests::{board, click};
use crate::layers_drag_tests::Ui;
use crate::shortcuts_tests::press;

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
pub(crate) fn find(u: &mut Ui, label: &str) -> Option<Pos2> {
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

/// Let go of a button other than the one dragging: the drag goes on, and the shape is placed only
/// where the dragging button is let go.
#[test]
fn another_buttons_release_does_not_end_the_drag() {
    let mut u = panel();
    let tile = find(&mut u, "Server").expect("the server tile");
    let (first, second) = (u.app.canvas.rect.center(), u.app.canvas.rect.center() + egui::vec2(-150.0, -60.0));
    u.drag_to(tile, first);
    let secondary = Event::PointerButton { pos: first, button: egui::PointerButton::Secondary, pressed: false, modifiers: Modifiers::NONE };
    u.frame(vec![Event::PointerButton { pos: first, button: egui::PointerButton::Secondary, pressed: true, modifiers: Modifiers::NONE }]);
    u.frame(vec![secondary]);
    assert!(shapes(&u).is_empty(), "nothing is placed on the other button's release");
    u.frame(vec![Event::PointerMoved(second)]);
    u.button(second, false);
    u.frame(vec![]);
    let placed = shapes(&u);
    assert_eq!(placed.len(), 1);
    let (want, at) = (u.app.to_page(second), u.app.session.doc().unwrap().world_bounds(placed[0].0).unwrap().center());
    assert!((at.x - want.x).abs() < 1.0 && (at.y - want.y).abs() < 1.0, "{at:?} where the drag ended {want:?}");
}

/// Escape during a drag cancels it: letting go afterwards places nothing.
#[test]
fn escape_cancels_a_drag() {
    let mut u = panel();
    let tile = find(&mut u, "Cloud").expect("the cloud tile");
    let drop = u.app.canvas.rect.center();
    u.drag_to(tile, drop);
    press(&mut u, Key::Escape, Modifiers::NONE);
    u.button(drop, false);
    u.frame(vec![]);
    assert!(shapes(&u).is_empty(), "the cancelled drag placed nothing");
}

/// A touch lifts with its release and then the pointer going in one frame: the shape is placed
/// where the finger lifted.
#[test]
fn a_touch_drop_places_the_shape_where_the_finger_lifts() {
    let mut u = panel();
    let tile = find(&mut u, "Server").expect("the server tile");
    let drop = u.app.canvas.rect.center() + egui::vec2(-90.0, 40.0);
    u.drag_to(tile, drop);
    u.frame(vec![
        Event::PointerMoved(drop),
        Event::PointerButton { pos: drop, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
        Event::PointerGone,
    ]);
    u.frame(vec![]);
    let placed = shapes(&u);
    assert_eq!(placed.len(), 1, "the touch drop placed the shape");
    let (want, at) = (u.app.to_page(drop), u.app.session.doc().unwrap().world_bounds(placed[0].0).unwrap().center());
    assert!((at.x - want.x).abs() < 1.0 && (at.y - want.y).abs() < 1.0, "{at:?} where the finger lifted {want:?}");
}

/// A drag whose release was lost outside the window, or that the window losing focus ended,
/// leaves nothing behind for a later click to place.
#[test]
fn a_lost_drag_places_nothing_on_a_later_click() {
    let ends: [Vec<Event>; 2] = [vec![Event::PointerGone], vec![Event::WindowFocused(false)]];
    for end in ends {
        let mut u = panel();
        let tile = find(&mut u, "Cloud").expect("the cloud tile");
        let spot = u.app.canvas.rect.center();
        u.drag_to(tile, spot);
        u.frame(end.clone());
        u.frame(vec![]);
        u.button(spot, true);
        u.button(spot, false);
        u.frame(vec![]);
        assert!(shapes(&u).is_empty(), "after {end:?}, the later click placed nothing");
    }
}

/// The floating toolbar over the board isn't a place to drop a shape.
#[test]
fn a_drop_on_the_toolbar_places_nothing() {
    let mut u = panel();
    let tile = find(&mut u, "Cloud").expect("the cloud tile");
    let bar = crate::toolbar::bar_rect(&u.app, &u.ctx).center();
    assert!(u.app.canvas.rect.contains(bar), "the toolbar floats over the canvas");
    u.drag_to(tile, bar);
    u.button(bar, false);
    u.frame(vec![]);
    assert!(shapes(&u).is_empty(), "nothing is placed under the toolbar");
}
