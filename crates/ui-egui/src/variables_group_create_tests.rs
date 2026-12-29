//! Variables made and named with a group shown in the Local variables window: Create variable
//! and Duplicate put the variable in that group, and renaming it in its row edits the part shown.
use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, has_text, text_center, texts};

fn window_with_groups() -> Ui {
    let mut s = Session::new();
    s.execute("variable.createCollection", &json!({"name": "Theme"})).unwrap();
    for n in ["space/sm", "color/brand"] {
        s.execute("variable.create", &json!({"collection": "Theme", "name": n, "type": "number", "value": 1})).unwrap();
    }
    let mut u = Ui::new(s);
    u.app.ui.variables = Some(Default::default());
    settle(&mut u);
    u
}

fn settle(u: &mut Ui) {
    for _ in 0..8 {
        u.frame(vec![]);
    }
}

fn click(u: &mut Ui, p: Pos2, button: PointerButton) {
    for pressed in [true, false] {
        u.frame(vec![Event::PointerMoved(p), Event::PointerButton { pos: p, button, pressed, modifiers: Modifiers::NONE }]);
    }
    settle(u);
}

fn leftmost(u: &mut Ui, s: &str) -> Pos2 {
    let shapes = flat(&u.frame_output(vec![]).shapes);
    let (_, at, size) =
        texts(&shapes).into_iter().filter(|(t, ..)| t == s).min_by(|a, b| a.1.x.total_cmp(&b.1.x)).unwrap_or_else(|| panic!("{s} drawn"));
    at + size / 2.0
}

fn names(u: &Ui) -> Vec<String> {
    let mut v: Vec<String> = u.app.session.doc().unwrap().variables.variables.iter().map(|v| v.name.clone()).collect();
    v.sort();
    v
}

fn shown(u: &mut Ui, s: &str) -> bool {
    has_text(&flat(&u.frame_output(vec![]).shapes), s)
}

#[test]
fn a_variable_created_with_a_group_shown_goes_into_that_group_and_keeps_it_when_named() {
    let mut u = window_with_groups();
    let group = leftmost(&mut u, "space");
    click(&mut u, group, PointerButton::Primary);
    assert!(!shown(&mut u, "brand"), "only the space group is shown");

    let create = text_center(&flat(&u.frame_output(vec![]).shapes), "+ Create variable");
    click(&mut u, create, PointerButton::Primary);
    let number = text_center(&flat(&u.frame_output(vec![]).shapes), "Number");
    click(&mut u, number, PointerButton::Primary);
    assert_eq!(names(&u), ["color/brand", "space/Number", "space/sm"]);

    u.frame(vec![Event::Text("lg".into())]);
    for pressed in [true, false] {
        u.frame(vec![Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]);
    }
    settle(&mut u);
    assert_eq!(names(&u), ["color/brand", "space/lg", "space/sm"], "naming it in its row keeps the group");
    assert!(shown(&mut u, "lg"), "and it is in the table shown");
    assert!(u.app.ui.last_error.is_none(), "{:?}", u.app.ui.last_error);
}

#[test]
fn a_variable_duplicated_in_a_group_stays_in_it_and_in_view() {
    let mut u = window_with_groups();
    let group = leftmost(&mut u, "space");
    click(&mut u, group, PointerButton::Primary);
    let row = leftmost(&mut u, "sm");
    click(&mut u, row, PointerButton::Secondary);
    let duplicate = text_center(&flat(&u.frame_output(vec![]).shapes), "Duplicate");
    click(&mut u, duplicate, PointerButton::Primary);
    assert_eq!(names(&u), ["color/brand", "space/sm", "space/sm copy"]);
    assert!(shown(&mut u, "sm copy"));
}

fn create_number(u: &mut Ui) {
    let create = text_center(&flat(&u.frame_output(vec![]).shapes), "+ Create variable");
    click(u, create, PointerButton::Primary);
    let number = text_center(&flat(&u.frame_output(vec![]).shapes), "Number");
    click(u, number, PointerButton::Primary);
}

fn type_and_enter(u: &mut Ui, typed: &str) {
    u.frame(vec![Event::Text(typed.into())]);
    for pressed in [true, false] {
        u.frame(vec![Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]);
    }
    settle(u);
}

#[test]
fn a_name_of_slashes_alone_leaves_the_variable_in_its_group() {
    for typed in ["/", " / / "] {
        let mut u = window_with_groups();
        let group = leftmost(&mut u, "space");
        click(&mut u, group, PointerButton::Primary);
        create_number(&mut u);
        type_and_enter(&mut u, typed);
        assert_eq!(names(&u), ["color/brand", "space/Number", "space/sm"], "{typed:?}");
    }
}

#[test]
fn a_new_collection_takes_its_first_variable_outside_the_group_shown_before() {
    let mut u = window_with_groups();
    let group = leftmost(&mut u, "space");
    click(&mut u, group, PointerButton::Primary);
    let heading = leftmost(&mut u, "Collections");
    let (_, at, _) = texts(&flat(&u.frame_output(vec![]).shapes)).into_iter().find(|(t, ..)| t == "Collections").unwrap();
    click(&mut u, Pos2::new(at.x - 16.0 + 200.0 - 20.0, heading.y), PointerButton::Primary);
    assert_eq!(u.app.session.doc().unwrap().variables.collections.len(), 2, "the + by Collections made one");
    type_and_enter(&mut u, "Sizes");
    create_number(&mut u);
    assert_eq!(names(&u), ["Number", "color/brand", "space/sm"]);
}

/// A long table: the button above it makes a variable without scrolling, and one made from the
/// button below the rows scrolls back to the new row (ungrouped rows sort first).
#[test]
fn a_long_table_creates_from_its_top_and_shows_the_new_row() {
    let mut s = Session::new();
    s.execute("variable.createCollection", &json!({"name": "Theme"})).unwrap();
    for i in 0..80 {
        s.execute("variable.create", &json!({"collection": "Theme", "name": format!("space/v{i}"), "type": "number", "value": 1})).unwrap();
    }
    let mut u = Ui::new(s);
    u.app.ui.variables = Some(Default::default());
    settle(&mut u);
    let on_screen = |p: Pos2| (0.0..900.0).contains(&p.y);

    let buttons = |u: &mut Ui| {
        let mut ys: Vec<Pos2> = texts(&flat(&u.frame_output(vec![]).shapes))
            .into_iter()
            .filter(|(t, ..)| t == "+ Create variable")
            .map(|(_, at, size)| at + size / 2.0)
            .collect();
        ys.sort_by(|a, b| a.y.total_cmp(&b.y));
        ys
    };
    let top = buttons(&mut u)[0];
    assert!(on_screen(top), "a create button shows above the long table at {top:?}");
    click(&mut u, top, PointerButton::Primary);
    let number = text_center(&flat(&u.frame_output(vec![]).shapes), "Number");
    click(&mut u, number, PointerButton::Primary);
    type_and_enter(&mut u, "first");
    assert!(names(&u).contains(&"first".to_string()), "{:?}", names(&u));

    // Scroll to the end, where the button below the rows is.
    let table = Pos2::new(top.x, top.y + 200.0);
    let wheel = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Unknown,
        delta: egui::vec2(0.0, -20_000.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    };
    u.frame(vec![Event::PointerMoved(table), wheel]);
    settle(&mut u);
    let bottom = *buttons(&mut u).last().unwrap();
    assert!(on_screen(bottom) && bottom.y > top.y + 100.0, "scrolled to the button below the rows at {bottom:?}");
    click(&mut u, bottom, PointerButton::Primary);
    let number = text_center(&flat(&u.frame_output(vec![]).shapes), "Number");
    click(&mut u, number, PointerButton::Primary);
    // The scroll is animated.
    for _ in 0..4 {
        settle(&mut u);
    }
    let field = text_center(&flat(&u.frame_output(vec![]).shapes), "Number");
    assert!(on_screen(field), "the new row being named is scrolled into view at {field:?}");
}

/// A collection of many modes, its table scrolled sideways to the last mode: a variable made from
/// the button above the table scrolls back to its name field, which is narrower than the row.
#[test]
fn a_new_variable_in_a_table_scrolled_sideways_shows_its_name_field() {
    let mut s = Session::new();
    s.execute("variable.createCollection", &json!({"name": "Theme"})).unwrap();
    for i in 0..20 {
        s.execute("variable.addMode", &json!({"collection": "Theme", "name": format!("m{i}")})).unwrap();
    }
    for i in 0..5 {
        s.execute("variable.create", &json!({"collection": "Theme", "name": format!("space/v{i}"), "type": "number", "value": 1})).unwrap();
    }
    let mut u = Ui::new(s);
    u.app.ui.variables = Some(Default::default());
    settle(&mut u);
    let w = u.ctx.memory(|m| m.area_rect(egui::Id::unique("variables_window"))).expect("the variables window is open");
    let x_of = |u: &mut Ui, s: &str| {
        texts(&flat(&u.frame_output(vec![]).shapes)).into_iter().find(|(t, ..)| t == s).map(|(_, at, size)| (at + size / 2.0).x)
    };
    let at = leftmost(&mut u, "v0");
    let top = texts(&flat(&u.frame_output(vec![]).shapes))
        .into_iter()
        .filter(|(t, ..)| t == "+ Create variable")
        .map(|(_, at, size)| at + size / 2.0)
        .min_by(|a, b| a.y.total_cmp(&b.y))
        .expect("a create button above the table");

    // Scroll the table to its right end.
    let wheel = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Unknown,
        delta: egui::vec2(-20_000.0, 0.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    };
    u.frame(vec![Event::PointerMoved(Pos2::new(at.x + 300.0, at.y)), wheel]);
    // The wheel scrolls smoothly, over many frames: let it come to rest.
    let mut last = None;
    for _ in 0..400 {
        settle(&mut u);
        let now = x_of(&mut u, "Name");
        if now == last {
            break;
        }
        last = now;
    }
    let scrolled = x_of(&mut u, "v0");
    assert!(scrolled.is_none_or(|x| x < w.min.x), "the names are scrolled out of view: v0 at {scrolled:?}, window {w:?}");

    click(&mut u, top, PointerButton::Primary);
    let number = text_center(&flat(&u.frame_output(vec![]).shapes), "Number");
    click(&mut u, number, PointerButton::Primary);
    // The scroll is animated.
    for _ in 0..4 {
        settle(&mut u);
    }
    let field = x_of(&mut u, "Number");
    assert!(field.is_some_and(|x| w.x_range().contains(x)), "the name field at {field:?} is in the window {w:?}");
    type_and_enter(&mut u, "first");
    assert!(names(&u).contains(&"first".to_string()), "{:?}", names(&u));
}

/// At the window's narrowest, the search field gives way: + Create variable above the table sits
/// whole beside the sort dropdown, inside the window.
#[test]
fn the_top_create_button_fits_a_narrow_window() {
    let mut u = window_with_groups();
    let ctx = u.ctx.clone();
    ctx.enable_accesskit();
    let window = |u: &Ui| u.ctx.memory(|m| m.area_rect(egui::Id::unique("variables_window"))).expect("the variables window is open");
    let corner = window(&u).right_bottom();
    u.drag_to(corner, corner - egui::vec2(2000.0, 0.0));
    let to = corner - egui::vec2(2000.0, 0.0);
    u.frame(vec![Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Modifiers::NONE }]);
    settle(&mut u);
    let w = window(&u);
    assert!(w.width() < 700.0, "the window shrank to its narrowest: {w:?}");
    let nodes = crate::component_swap_default_tests::tree(&mut u);
    // Only the table's controls: the app behind the window has dropdowns of its own.
    let in_table = |b: &egui::accesskit::Rect| (f64::from(w.min.x) + 200.0..f64::from(w.max.x)).contains(&b.x0) && b.y0 >= f64::from(w.min.y);
    let bounds = |role, label: Option<&str>| {
        nodes
            .iter()
            .filter(|n| n.role() == role && label.is_none_or(|l| n.label() == Some(l)))
            .filter_map(|n| n.bounds())
            .filter(in_table)
            .min_by(|a, b| a.y0.total_cmp(&b.y0))
            .unwrap_or_else(|| panic!("{role:?} {label:?} in the tree"))
    };
    let sort = bounds(egui::accesskit::Role::ComboBox, None);
    let create = bounds(egui::accesskit::Role::Button, Some("+ Create variable"));
    assert!(create.x0 >= sort.x1, "the button {create:?} clears the sort dropdown {sort:?}");
    assert!(create.x1 <= f64::from(w.max.x), "the button {create:?} is inside the window {w:?}");
}
