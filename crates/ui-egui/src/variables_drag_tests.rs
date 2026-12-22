//! Dragging variables in the Local variables window's table: a row dropped on the upper half of
//! another goes before it, on the lower half after it, in that row's group (taking a free name
//! there); several selected rows go together; one drop is one undo step, and Escape cancels.
//! In the sidebar, variables dropped on a group go into it, first, and a group dropped on another
//! nests in it (on All variables, at the top level), never in itself.

use egui::{Event, Key, Modifiers, Pos2, vec2};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, texts};

/// The window open on collection "Theme": `color/red`, `color/green`, `color/blue`,
/// `space/small`, `space/large` and the names in `more`.
fn window(more: &[&str]) -> Ui {
    window_on(vec2(1440.0, 900.0), more)
}

/// [`window`] on a screen of `size`.
fn window_on(size: egui::Vec2, more: &[&str]) -> Ui {
    let mut s = Session::new();
    s.execute("variable.createCollection", &json!({"name": "Theme"})).unwrap();
    for n in ["color/red", "color/green", "color/blue", "space/small", "space/large"].iter().chain(more) {
        s.execute("variable.create", &json!({"collection": "Theme", "name": n, "type": "number", "value": 1})).unwrap();
    }
    let mut u = Ui::new(s);
    u.screen = size;
    u.app.ui.variables = Some(Default::default());
    for _ in 0..10 {
        u.frame(vec![]);
    }
    u
}

/// The middle of the `nth` row (top to bottom) showing `name`.
fn nth_row(u: &mut Ui, name: &str, nth: usize) -> Pos2 {
    let shapes = flat(&u.frame_output(vec![]).shapes);
    let mut at: Vec<Pos2> = texts(&shapes).into_iter().filter(|(t, ..)| t == name).map(|(_, p, size)| p + size / 2.0).collect();
    at.sort_by(|a, b| a.y.total_cmp(&b.y));
    *at.get(nth).unwrap_or_else(|| panic!("no row {nth} named {name:?}"))
}

fn row(u: &mut Ui, name: &str) -> Pos2 {
    nth_row(u, name, 0)
}

/// A quarter of a row above or below a row's middle: its upper or lower half.
const UPPER: egui::Vec2 = vec2(0.0, -9.0);
const LOWER: egui::Vec2 = vec2(0.0, 9.0);

fn drop(u: &mut Ui, from: Pos2, to: Pos2) {
    u.drag_to(from, to);
    u.button(to, false);
    for _ in 0..3 {
        u.frame(vec![]);
    }
}

/// The collection's variables, in their stored order.
fn names(u: &Ui) -> Vec<String> {
    u.app.session.doc().unwrap().variables.variables.iter().map(|v| v.name.clone()).collect()
}

fn click(u: &mut Ui, p: Pos2, m: Modifiers) {
    u.frame_with(vec![Event::PointerMoved(p)], m);
    for pressed in [true, false] {
        u.frame_with(vec![Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: m }], m);
    }
    for _ in 0..5 {
        u.frame(vec![]);
    }
}

#[test]
fn a_variable_dropped_on_a_rows_lower_half_goes_after_it_in_one_undo_step() {
    let mut u = window(&[]);
    let before = names(&u);
    let (red, blue) = (row(&mut u, "red"), row(&mut u, "blue"));
    drop(&mut u, red, blue + LOWER);
    assert_eq!(names(&u), ["color/green", "color/blue", "color/red", "space/small", "space/large"]);

    let green = row(&mut u, "green");
    let red = row(&mut u, "red");
    drop(&mut u, red, green + UPPER);
    assert_eq!(names(&u)[..3], ["color/red", "color/green", "color/blue"], "the upper half drops before the row");

    u.app.run("edit.undo", json!({}));
    u.app.run("edit.undo", json!({}));
    assert_eq!(names(&u), before, "each drop is one undo step");
}

#[test]
fn a_variable_dropped_among_another_groups_rows_joins_that_group_under_a_free_name() {
    let mut u = window(&["space/blue"]);
    let (red, small) = (row(&mut u, "red"), row(&mut u, "small"));
    drop(&mut u, red, small + UPPER);
    let n = names(&u);
    assert!(n.contains(&"space/red".to_string()) && !n.contains(&"color/red".to_string()), "red moves into space: {n:?}");
    let at = |n: &[String], x: &str| n.iter().position(|v| v == x).unwrap();
    assert_eq!(at(&n, "space/red") + 1, at(&n, "space/small"), "just before the row it was dropped on: {n:?}");

    // `space/blue` is taken: the colour's blue takes the next free name there.
    let blue = nth_row(&mut u, "blue", 0);
    let large = row(&mut u, "large");
    drop(&mut u, blue, large + LOWER);
    let n = names(&u);
    assert!(n.contains(&"space/blue 2".to_string()) && n.contains(&"space/blue".to_string()), "{n:?}");
    assert!(!n.iter().any(|x| x == "color/blue"), "{n:?}");
}

#[test]
fn several_selected_variables_are_dragged_together_and_end_up_side_by_side() {
    let mut u = window(&[]);
    let red = row(&mut u, "red");
    click(&mut u, red, Modifiers::NONE);
    let blue = row(&mut u, "blue");
    click(&mut u, blue, Modifiers { command: true, ctrl: true, ..Modifiers::NONE });
    let (blue, small) = (row(&mut u, "blue"), row(&mut u, "small"));
    drop(&mut u, blue, small + LOWER);
    let n = names(&u);
    assert_eq!(n, ["color/green", "space/small", "space/red", "space/blue", "space/large"]);
}

#[test]
fn a_drag_ends_when_another_document_takes_the_window_even_for_a_moment() {
    let mut u = window(&[]);
    let before = names(&u);
    let (red, blue) = (row(&mut u, "red"), row(&mut u, "blue"));
    u.drag_to(red, blue + LOWER);
    // With the button still down: a file without collections, then back.
    u.app.run("file.new", json!({}));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    u.app.run("doc.nextTab", json!({}));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    u.button(blue + LOWER, false);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(names(&u), before);
}

#[test]
fn escape_cancels_a_variable_drag_even_with_another_dialog_open() {
    let mut u = window(&[]);
    // Preferences, under the window, closes on Escape too.
    let st = u.app.ui.variables.take();
    u.app.ui.preferences = true;
    for _ in 0..3 {
        u.frame(vec![]);
    }
    u.app.ui.variables = st;
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let before = names(&u);
    let (red, blue) = (row(&mut u, "red"), row(&mut u, "blue"));
    u.drag_to(red, blue + LOWER);
    u.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    u.button(blue + LOWER, false);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(names(&u), before);
    assert!(u.app.ui.preferences, "the drag takes the Escape");
}

#[test]
fn escape_cancels_a_variable_drag_even_with_a_comment_thread_open() {
    let mut u = window(&[]);
    // A comment thread open on the canvas closes on Escape too.
    let c = u.app.run("comment.add", json!({"x": 10, "y": 10, "text": "Check the spacing"})).and_then(|r| r["id"].as_u64());
    u.app.ui.comments.open = c;
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let before = names(&u);
    let (red, blue) = (row(&mut u, "red"), row(&mut u, "blue"));
    u.drag_to(red, blue + LOWER);
    u.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    u.button(blue + LOWER, false);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(names(&u), before);
    assert!(c.is_some() && u.app.ui.comments.open == c, "the drag takes the Escape");
}

#[test]
fn a_drop_on_a_row_a_window_opened_over_during_the_drag_does_nothing() {
    let mut u = window(&[]);
    let before = names(&u);
    let (red, blue) = (row(&mut u, "red"), row(&mut u, "blue"));
    let at = blue + LOWER;
    u.drag_to(red, at);
    let shown = u.ctx.layer_id_at(at);
    // With the button still down, Preferences opens (from its shortcut) over the rows.
    u.app.run("app.preferences", json!({}));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_ne!(u.ctx.layer_id_at(at), shown, "the row is under Preferences");
    u.button(at, false);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(names(&u), before);
}

#[test]
fn escape_cancels_a_variable_drag() {
    let mut u = window(&[]);
    let before = names(&u);
    let (red, blue) = (row(&mut u, "red"), row(&mut u, "blue"));
    u.drag_to(red, blue + LOWER);
    u.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    u.button(blue + LOWER, false);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(names(&u), before);
}

#[test]
fn escape_cancels_a_variable_drag_even_when_released_on_a_sidebar_group_at_once() {
    let mut u = window(&[]);
    let before = names(&u);
    let (small, color) = (row(&mut u, "small"), side(&mut u, "color"));
    u.drag_to(small, color);
    u.frame(vec![
        Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE },
        Event::PointerButton { pos: color, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE },
    ]);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(names(&u), before);
}

/// The middle of the sidebar's row `label` (the leftmost text by that name: the table's group
/// headings show some of the same names).
fn side(u: &mut Ui, label: &str) -> Pos2 {
    let shapes = flat(&u.frame_output(vec![]).shapes);
    texts(&shapes)
        .into_iter()
        .filter(|(t, ..)| t == label)
        .map(|(_, p, size)| p + size / 2.0)
        .min_by(|a, b| a.x.total_cmp(&b.x))
        .unwrap_or_else(|| panic!("no sidebar row {label:?}"))
}

#[test]
fn a_variable_dropped_on_a_sidebar_group_goes_into_it_first() {
    let mut u = window(&[]);
    let (small, color) = (row(&mut u, "small"), side(&mut u, "color"));
    drop(&mut u, small, color);
    assert_eq!(names(&u), ["color/small", "color/red", "color/green", "color/blue", "space/large"]);

    // All variables is the top level.
    let (large, all) = (row(&mut u, "large"), side(&mut u, "All variables"));
    drop(&mut u, large, all);
    assert!(names(&u).contains(&"large".to_string()), "{:?}", names(&u));

    u.app.run("edit.undo", json!({}));
    u.app.run("edit.undo", json!({}));
    assert_eq!(names(&u), ["color/red", "color/green", "color/blue", "space/small", "space/large"], "each drop is one undo step");
}

#[test]
fn a_group_dropped_on_another_nests_in_it_but_never_in_itself() {
    let mut u = window(&["color/brand/primary"]);
    let (space, color) = (side(&mut u, "space"), side(&mut u, "color"));
    drop(&mut u, space, color);
    let n = names(&u);
    assert!(n.contains(&"color/space/small".to_string()) && n.contains(&"color/space/large".to_string()), "{n:?}");

    // Into its own subgroup: nothing changes.
    let before = names(&u);
    let (color, brand) = (side(&mut u, "color"), side(&mut u, "brand"));
    drop(&mut u, color, brand);
    assert_eq!(names(&u), before);

    // On All variables: out to the top level.
    let (brand, all) = (side(&mut u, "brand"), side(&mut u, "All variables"));
    drop(&mut u, brand, all);
    assert!(names(&u).contains(&"brand/primary".to_string()), "{:?}", names(&u));
}

#[test]
fn a_group_drag_ends_when_another_document_takes_the_window_even_for_a_moment() {
    let mut u = window(&[]);
    let before = names(&u);
    let (space, color) = (side(&mut u, "space"), side(&mut u, "color"));
    u.drag_to(space, color);
    // With the button still down: a file without collections, then back.
    u.app.run("file.new", json!({}));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    u.app.run("doc.nextTab", json!({}));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    u.button(color, false);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(names(&u), before);
}

#[test]
fn a_group_drag_ends_when_its_collection_is_no_longer_shown() {
    let mut u = window(&[]);
    // Another collection, with a group of the same name.
    u.app.run("variable.createCollection", json!({"name": "Other"}));
    for n in ["space/tiny", "size/big"] {
        u.app.run("variable.create", json!({"collection": "Other", "name": n, "type": "number", "value": 1}));
    }
    let (space, color) = (side(&mut u, "space"), side(&mut u, "color"));
    u.drag_to(space, color);
    // With the button still down, Theme goes (by a shortcut, say), and the window shows Other.
    u.app.run("variable.deleteCollection", json!({"collection": "Theme"}));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let size = side(&mut u, "size");
    u.button(size, false);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(names(&u), ["space/tiny", "size/big"], "Other's group stays where it was");
}

#[test]
fn a_group_drag_ends_when_no_group_is_left() {
    let mut u = window(&[]);
    // Preferences, under the window, closes on Escape once no drag takes it.
    let st = u.app.ui.variables.take();
    u.app.ui.preferences = true;
    for _ in 0..3 {
        u.frame(vec![]);
    }
    u.app.ui.variables = st;
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let (space, color) = (side(&mut u, "space"), side(&mut u, "color"));
    u.drag_to(space, color);
    // With the button still down, every grouped variable goes (from the command line, say).
    let ids: Vec<String> = u.app.session.doc().unwrap().variables.variables.iter().map(|v| v.id.clone()).collect();
    for id in ids {
        u.app.run("variable.delete", json!({"variable": id}));
    }
    u.button(color, false);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    u.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert!(!u.app.ui.preferences, "Escape reaches Preferences: the drag is over");
}

#[test]
fn a_group_drag_ends_when_its_group_is_gone() {
    let mut u = window(&[]);
    let (space, color) = (side(&mut u, "space"), side(&mut u, "color"));
    u.drag_to(space, color);
    // With the button still down, `space` goes, and later a new variable is made under its name.
    let ids: Vec<String> =
        u.app.session.doc().unwrap().variables.variables.iter().filter(|v| v.name.starts_with("space/")).map(|v| v.id.clone()).collect();
    for id in ids {
        u.app.run("variable.delete", json!({"variable": id}));
    }
    for _ in 0..3 {
        u.frame(vec![]);
    }
    u.app.run("variable.create", json!({"collection": "Theme", "name": "space/new", "type": "number", "value": 1}));
    u.frame(vec![]);
    u.button(color, false);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert!(names(&u).iter().any(|n| n == "space/new"), "the new variable stays where it was made: {:?}", names(&u));
}

#[test]
fn escape_cancels_a_variable_drag_on_the_home_screen_too() {
    let mut u = window(&[]);
    // The window stays open over the Home screen, with Preferences under it.
    let st = u.app.ui.variables.take();
    u.app.ui.preferences = true;
    u.app.ui.home = true;
    for _ in 0..3 {
        u.frame(vec![]);
    }
    u.app.ui.variables = st;
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let before = names(&u);
    let (red, blue) = (row(&mut u, "red"), row(&mut u, "blue"));
    u.drag_to(red, blue + LOWER);
    u.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    u.button(blue + LOWER, false);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(names(&u), before);
    assert!(u.app.ui.preferences, "the drag takes the Escape");
}

#[test]
fn a_drop_on_a_sidebar_group_a_window_opened_over_during_the_drag_does_nothing() {
    // On a narrow screen, where Preferences reaches over the sidebar's right end.
    let mut u = window_on(vec2(800.0, 900.0), &[]);
    let before = names(&u);
    let small = row(&mut u, "small");
    let color = side(&mut u, "color") + vec2(140.0, 0.0);
    u.drag_to(small, color);
    let shown = u.ctx.layer_id_at(color);
    // With the button still down, Preferences opens (from its shortcut) over the sidebar.
    u.app.run("app.preferences", json!({}));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_ne!(u.ctx.layer_id_at(color), shown, "the group's row is under Preferences");
    u.button(color, false);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(names(&u), before);
}

/// The file's collections, in their stored order.
fn collections(u: &Ui) -> Vec<String> {
    u.app.session.doc().unwrap().variables.collections.iter().map(|c| c.name.clone()).collect()
}

#[test]
fn a_collection_dragged_in_the_list_goes_to_the_nearest_gap_in_one_undo_step() {
    // Theme is open, so its group rows show under it.
    let mut u = window(&[]);
    for c in ["Beta", "Gamma"] {
        u.app.run("variable.createCollection", json!({"name": c}));
    }
    u.app.ui.variables = Some(Default::default());
    for _ in 0..10 {
        u.frame(vec![]);
    }
    // Gamma onto Theme's upper half: first.
    let (gamma, theme) = (side(&mut u, "Gamma"), side(&mut u, "Theme"));
    drop(&mut u, gamma, theme + UPPER);
    assert_eq!(collections(&u), ["Gamma", "Theme", "Beta"]);
    // Gamma onto the last row's lower half: last.
    let (gamma, beta) = (side(&mut u, "Gamma"), side(&mut u, "Beta"));
    drop(&mut u, gamma, beta + LOWER);
    assert_eq!(collections(&u), ["Theme", "Beta", "Gamma"]);
    // Dropped where it is: nothing to undo.
    let beta = side(&mut u, "Beta");
    drop(&mut u, beta, beta + UPPER);
    u.app.run("edit.undo", json!({}));
    assert_eq!(collections(&u), ["Gamma", "Theme", "Beta"], "each drop is one undo step");
}

#[test]
fn a_collection_drag_ends_when_another_document_takes_the_window_even_for_a_moment() {
    let mut u = window(&[]);
    u.app.run("variable.createCollection", json!({"name": "Beta"}));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let before = collections(&u);
    let (beta, theme) = (side(&mut u, "Beta"), side(&mut u, "Theme"));
    u.drag_to(beta, theme + UPPER);
    // With the button still down: a file without collections, then back.
    u.app.run("file.new", json!({}));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    u.app.run("doc.nextTab", json!({}));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    u.button(theme + UPPER, false);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(collections(&u), before);
}

#[test]
fn escape_cancels_a_collection_drag_even_with_another_dialog_open() {
    let mut u = window(&[]);
    u.app.run("variable.createCollection", json!({"name": "Beta"}));
    // Preferences, under the window, closes on Escape too.
    let st = u.app.ui.variables.take();
    u.app.ui.preferences = true;
    for _ in 0..3 {
        u.frame(vec![]);
    }
    u.app.ui.variables = st;
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let (beta, theme) = (side(&mut u, "Beta"), side(&mut u, "Theme"));
    u.drag_to(beta, theme + UPPER);
    u.frame(vec![Event::Key { key: Key::Escape, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    u.button(theme + UPPER, false);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(collections(&u), ["Theme", "Beta"]);
    assert!(u.app.ui.preferences, "the drag takes the Escape");
}

#[test]
fn a_collection_dropped_under_a_window_opened_during_the_drag_stays() {
    // On a narrow screen, where Preferences reaches over the sidebar's right end.
    let mut u = window_on(vec2(800.0, 900.0), &[]);
    u.app.run("variable.createCollection", json!({"name": "Beta"}));
    let beta = side(&mut u, "Beta");
    let at = side(&mut u, "Theme") + UPPER + vec2(140.0, 0.0);
    u.drag_to(beta, at);
    let shown = u.ctx.layer_id_at(at);
    // With the button still down, Preferences opens (from its shortcut) over the sidebar.
    u.app.run("app.preferences", json!({}));
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_ne!(u.ctx.layer_id_at(at), shown, "the gap is under Preferences");
    u.button(at, false);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(collections(&u), ["Theme", "Beta"]);
}

#[test]
fn a_collection_dragged_to_the_lists_bottom_edge_scrolls_the_list() {
    let mut u = window(&[]);
    // More collections than the list shows.
    for k in 0..20 {
        u.app.run("variable.createCollection", json!({"name": format!("C{k:02}")}));
    }
    let top = side(&mut u, "Theme");
    let window = u.ctx.layer_id_at(top).and_then(|l| u.ctx.memory(|m| m.area_rect(l.id))).unwrap();
    let edge = Pos2::new(top.x, window.max.y - 8.0);
    let c00 = side(&mut u, "C00");
    u.drag_to(c00, edge);
    for _ in 0..20 {
        u.frame(vec![]);
    }
    assert!(side(&mut u, "Theme").y < top.y, "the list scrolled down");
}
