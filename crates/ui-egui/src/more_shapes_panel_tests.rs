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
fn the_keyboard_can_place_a_named_diagram_box_from_search_results() {
    for (query, expected) in [("uml class", BoardShape::UmlClass), ("erd entity", BoardShape::ErdEntity)] {
        let mut u = panel();
        let field = find(&mut u, "Search shapes").unwrap();
        click(&mut u, field);
        u.frame(vec![Event::Text(query.into())]);
        u.frame(vec![]);
        assert!(find(&mut u, expected.label()).is_some());
        press(&mut u, Key::Tab, Modifiers::NONE);
        u.frame(vec![]);
        assert_eq!(crate::a11y::focused_name(&u.ctx), expected.label());
        press(&mut u, Key::Enter, Modifiers::NONE);
        u.frame(vec![]);
        let placed = shapes(&u);
        let [(id, shape)] = placed[..] else { panic!("expected a single {query} on the board") };
        assert_eq!(shape, expected);
        assert_eq!(u.app.session.selection(), [id]);
    }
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

/// One frame of a finger's touch at `p`, with the pointer events made for it (as the native shell
/// sends them: a lift's release carries the last point the finger moved to, `last`, and the
/// pointer then goes).
fn touch(u: &mut Ui, phase: egui::TouchPhase, p: Pos2, last: Pos2) {
    let (device_id, id) = (egui::TouchDeviceId(1), egui::TouchId(7));
    let finger = Event::Touch { device_id, id, phase, pos: p, force: None };
    let button = |pressed| Event::PointerButton { pos: last, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    u.frame(match phase {
        egui::TouchPhase::Start => vec![finger, Event::PointerMoved(p), button(true)],
        egui::TouchPhase::Move => vec![finger, Event::PointerMoved(p)],
        _ => vec![finger, button(false), Event::PointerGone],
    });
}

/// Finger `id`'s touch at `p` in the browser's order: the pointer events come first, every
/// finger's start presses and every lift releases at `pointer`, where the pointer is; a cancel
/// comes alone, leaving the button down.
fn web_events(id: u64, phase: egui::TouchPhase, p: Pos2, pointer: Pos2) -> Vec<Event> {
    let finger = Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(id), phase, pos: p, force: None };
    let button = |pressed| Event::PointerButton { pos: pointer, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
    match phase {
        egui::TouchPhase::Start => vec![Event::PointerMoved(pointer), button(true), finger],
        egui::TouchPhase::Move => vec![Event::PointerMoved(pointer), finger],
        egui::TouchPhase::End => vec![button(false), Event::PointerGone, finger],
        egui::TouchPhase::Cancel => vec![finger],
    }
}

/// One frame of [`web_events`].
fn web_touch(u: &mut Ui, id: u64, phase: egui::TouchPhase, p: Pos2, pointer: Pos2) {
    u.frame(web_events(id, phase, p, pointer));
}

/// Whether a shape is being dragged out of the panel.
fn dragging(u: &Ui) -> bool {
    u.ctx.data(|d| d.get_temp::<BoardShape>(crate::panels::shapes_panel::drag_id())).is_some()
}

/// A browser cancel ends a drag in the frame its move starts it, whether the press came in
/// that frame or an earlier one.
#[test]
fn a_browser_touch_cancelled_as_its_drag_begins_ends_it() {
    for press_in_same_frame in [false, true] {
        let mut u = panel();
        let tile = find(&mut u, "Server").expect("the server tile");
        let spot = u.app.canvas.rect.center();
        let mut events = web_events(7, egui::TouchPhase::Start, tile, tile);
        if !press_in_same_frame {
            u.frame(std::mem::take(&mut events));
            u.frame(vec![]);
        }
        events.extend(web_events(7, egui::TouchPhase::Move, spot, spot));
        events.extend(web_events(7, egui::TouchPhase::Cancel, spot, spot));
        u.frame(events);
        assert!(!dragging(&u), "the cancel ended the drag at once");
        u.frame(vec![]);
        u.frame(vec![]);
        assert!(!dragging(&u), "the cancelled drag stayed cleared");
        assert!(shapes(&u).is_empty(), "the cancelled drag placed nothing");
    }
}

/// In the browser's order, a second finger down before the drag goes and lifted first neither
/// ends the drag nor places the shape; the shape goes where the first finger lifts.
#[test]
fn a_browser_touch_drag_follows_the_finger_that_pressed() {
    let mut u = panel();
    let tile = find(&mut u, "Server").expect("the server tile");
    let (other, lift) = (u.app.canvas.rect.center(), u.app.canvas.rect.center() + egui::vec2(-120.0, 70.0));
    web_touch(&mut u, 7, egui::TouchPhase::Start, tile, tile);
    web_touch(&mut u, 8, egui::TouchPhase::Start, other, tile);
    for k in 1..=10 {
        let p = tile + (lift - tile) * (k as f32 / 10.0);
        web_touch(&mut u, 7, egui::TouchPhase::Move, p, p);
    }
    web_touch(&mut u, 8, egui::TouchPhase::End, other, lift);
    u.frame(vec![]);
    assert!(shapes(&u).is_empty(), "the second finger's lift placed nothing");
    web_touch(&mut u, 7, egui::TouchPhase::Move, lift, lift);
    web_touch(&mut u, 7, egui::TouchPhase::End, lift, lift);
    u.frame(vec![]);
    let placed = shapes(&u);
    assert_eq!(placed.len(), 1, "the first finger's lift placed the shape");
    let (want, at) = (u.app.to_page(lift), u.app.session.doc().unwrap().world_bounds(placed[0].0).unwrap().center());
    assert!((at.x - want.x).abs() < 1.0 && (at.y - want.y).abs() < 1.0, "{at:?} where the first finger lifted {want:?}");
}

/// The pressing finger's touch cancelled ends a browser touch drag: nothing is placed after it.
#[test]
fn a_cancelled_browser_touch_ends_the_drag() {
    let mut u = panel();
    let tile = find(&mut u, "Server").expect("the server tile");
    let spot = u.app.canvas.rect.center();
    web_touch(&mut u, 7, egui::TouchPhase::Start, tile, tile);
    for k in 1..=10 {
        let p = tile + (spot - tile) * (k as f32 / 10.0);
        web_touch(&mut u, 7, egui::TouchPhase::Move, p, p);
    }
    web_touch(&mut u, 7, egui::TouchPhase::Cancel, spot, spot);
    u.frame(vec![]);
    assert!(shapes(&u).is_empty(), "the cancel placed nothing");
    u.button(spot, true);
    u.button(spot, false);
    u.frame(vec![]);
    assert!(shapes(&u).is_empty(), "the cancelled drag placed nothing");
}

/// A finger dragging a tile from `from` that last moves to `last` and lifts at `lift`.
fn touch_drag(u: &mut Ui, from: Pos2, last: Pos2, lift: Pos2) {
    touch(u, egui::TouchPhase::Start, from, from);
    for k in 1..=10 {
        let p = from + (last - from) * (k as f32 / 10.0);
        touch(u, egui::TouchPhase::Move, p, p);
    }
    touch(u, egui::TouchPhase::End, lift, last);
    u.frame(vec![]);
}

/// A touch drop goes where the finger lifts, not where it last moved: lifted on the board just
/// past the panel's edge, the shape is placed there; lifted back over the panel, nothing is.
#[test]
fn a_touch_drop_places_the_shape_where_the_finger_lifts() {
    let mut u = panel();
    let tile = find(&mut u, "Server").expect("the server tile");
    let edge = u.app.canvas.rect.min.x;
    let (inside, outside) = (Pos2::new(edge - 10.0, tile.y), Pos2::new(edge + 60.0, u.app.canvas.rect.center().y));
    touch_drag(&mut u, tile, inside, outside);
    let placed = shapes(&u);
    assert_eq!(placed.len(), 1, "the touch drop placed the shape");
    let (want, at) = (u.app.to_page(outside), u.app.session.doc().unwrap().world_bounds(placed[0].0).unwrap().center());
    assert!((at.x - want.x).abs() < 1.0 && (at.y - want.y).abs() < 1.0, "{at:?} where the finger lifted {want:?}");

    let tile = find(&mut u, "Server").expect("the server tile");
    touch_drag(&mut u, tile, Pos2::new(edge + 60.0, tile.y), Pos2::new(edge - 10.0, tile.y));
    assert_eq!(shapes(&u).len(), 1, "lifted over the panel, nothing more is placed");
}

/// A second finger, down before the first has moved far enough to drag, doesn't take the drag
/// over: its lift places nothing, and the shape goes where the first finger lifts.
#[test]
fn a_second_finger_does_not_take_over_a_touch_drag() {
    let mut u = panel();
    let tile = find(&mut u, "Server").expect("the server tile");
    let (other, lift) = (u.app.canvas.rect.center(), u.app.canvas.rect.center() + egui::vec2(-120.0, 70.0));
    let second = |phase| Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(8), phase, pos: other, force: None };
    touch(&mut u, egui::TouchPhase::Start, tile, tile);
    // The second finger makes no pointer events: only the first drives the pointer.
    u.frame(vec![second(egui::TouchPhase::Start)]);
    // Both fingers move; the second's events come first in each frame.
    for k in 1..=10 {
        let p = tile + (lift - tile) * (k as f32 / 10.0);
        let first = Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(7), phase: egui::TouchPhase::Move, pos: p, force: None };
        u.frame(vec![second(egui::TouchPhase::Move), first, Event::PointerMoved(p)]);
    }
    u.frame(vec![second(egui::TouchPhase::End)]);
    u.frame(vec![]);
    assert!(shapes(&u).is_empty(), "the second finger's lift placed nothing");
    touch(&mut u, egui::TouchPhase::End, lift, lift);
    u.frame(vec![]);
    let placed = shapes(&u);
    assert_eq!(placed.len(), 1, "the first finger's lift placed the shape");
    let (want, at) = (u.app.to_page(lift), u.app.session.doc().unwrap().world_bounds(placed[0].0).unwrap().center());
    assert!((at.x - want.x).abs() < 1.0 && (at.y - want.y).abs() < 1.0, "{at:?} where the first finger lifted {want:?}");
}

/// The bar over a selected shape floats over the board: a shape let go on it isn't placed under it.
#[test]
fn a_drop_on_the_selection_bar_places_nothing() {
    let mut u = panel();
    let tile = find(&mut u, "Server").expect("the server tile");
    u.app.run("board.shape", json!({"x": 0, "y": 0, "shape": "rectangle", "text": "Hi"}));
    let placed = shapes(&u).len();
    u.frame(vec![]);
    u.frame(vec![]);
    let bar = crate::board_ui_tests::bar(&u).expect("the bar over the selection shows").center();
    assert!(u.app.canvas.rect.contains(bar), "the bar floats over the canvas");
    u.drag_to(tile, bar);
    u.button(bar, false);
    u.frame(vec![]);
    assert_eq!(shapes(&u).len(), placed, "nothing is placed under the bar");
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
