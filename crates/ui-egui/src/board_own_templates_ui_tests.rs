//! Your own board templates in the UI: the templates picker saves the selection under a name typed
//! in a dialog (asking before replacing one), lists your templates in their own group, places one
//! with a click and deletes one with its Delete button.

use egui::{Event, Key, Modifiers};
use serde_json::json;

use crate::board_picker_tests::{board, click, templates_button};
use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, has_text, text_center};

fn key(u: &mut Ui, key: Key) {
    u.frame(vec![Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
    u.frame(vec![]);
}

/// Open the picker and click the text `label` in it.
fn pick(u: &mut Ui, label: &str) {
    click(u, templates_button(u));
    let shapes = flat(&u.frame_output(vec![]).shapes);
    click(u, text_center(&shapes, label));
}

/// Save the selection from the picker under `name`.
fn save(u: &mut Ui, name: &str) {
    pick(u, "Save selection as template…");
    assert!(u.app.ui.menu_input.is_some(), "the picker asks for a name");
    u.frame(vec![]);
    u.frame(vec![]);
    u.frame(vec![Event::Text(name.into())]);
    key(u, Key::Enter);
}

#[test]
fn the_picker_saves_lists_places_and_deletes_your_templates() {
    let mut u = board();
    let a = u.app.session.execute("board.sticky", &json!({"x": 0, "y": 0, "text": "One"})).unwrap()["id"].clone();
    let b = u.app.session.execute("board.sticky", &json!({"x": 400, "y": 0, "text": "Two"})).unwrap()["id"].clone();
    u.app.session.execute("board.connector", &json!({"from": a, "to": b})).unwrap();
    u.app.session.execute("select.all", &json!({})).unwrap();
    u.frame(vec![]);

    save(&mut u, "Standup");
    assert_eq!(figcraft_engine::board_own_templates::names(&u.app.session).collect::<Vec<_>>(), ["Standup"]);
    assert!(u.app.ui.menu_input.is_none(), "saved, the dialog closes");

    // The same name asks before replacing it.
    save(&mut u, "Standup");
    assert!(u.app.ui.menu_input.is_some(), "it asks first");
    let shapes = flat(&u.frame_output(vec![]).shapes);
    click(&mut u, text_center(&shapes, "Replace"));
    assert_eq!(u.app.session.prefs.board_templates.len(), 1, "replaced, not added");

    // Listed in its own group; a click places it.
    let card = open_at_first_own_card(&mut u);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "Your templates") && has_text(&shapes, "Standup"));
    let before = u.app.session.doc().unwrap().nodes().count();
    click(&mut u, card + egui::vec2(40.0, 40.0));
    assert!(u.app.session.doc().unwrap().nodes().count() > before, "placed");
    assert_eq!(u.app.ui.tool_flyout, None, "a pick closes the picker");

    // Its Delete button, in its picture's top-right corner, removes it.
    let card = open_at_first_own_card(&mut u);
    click(&mut u, card + egui::vec2(118.0, 18.0));
    assert!(figcraft_engine::board_own_templates::names(&u.app.session).next().is_none(), "deleted");
}

#[test]
fn a_name_another_window_saved_since_asks_before_replacing_it() {
    let mut u = board();
    u.app.session.execute("board.sticky", &json!({"x": 0, "y": 0, "text": "One"})).unwrap();
    u.app.session.execute("select.all", &json!({})).unwrap();
    // The kept list holds "Standup", saved by another window after this one read its templates.
    let other = json!({"name": "Standup", "layers": []});
    let kept = std::sync::Arc::new(std::sync::Mutex::new(vec![other.clone()]));
    let store = kept.clone();
    u.app.session.template_store =
        Some(std::sync::Arc::new(move |change: &mut dyn FnMut(Vec<serde_json::Value>) -> figcraft_engine::Result<Vec<serde_json::Value>>| {
            let mut list = store.lock().unwrap();
            *list = change(list.clone())?;
            Ok(list.clone())
        }));
    u.frame(vec![]);

    save(&mut u, "Standup");
    assert_eq!(*kept.lock().unwrap(), [other], "not saved over without asking");
    assert!(u.app.ui.menu_input.is_some(), "it asks first");
    let shapes = flat(&u.frame_output(vec![]).shapes);
    click(&mut u, text_center(&shapes, "Replace"));
    assert!(u.app.ui.menu_input.is_none(), "saved, the dialog closes");
    let list = kept.lock().unwrap();
    assert!(list.len() == 1 && list[0]["layers"].as_array().is_some_and(|l| !l.is_empty()), "replaced, not added");
}

#[test]
fn a_template_that_cant_be_read_is_listed_and_deleted_from_the_picker() {
    let mut u = board();
    u.app.session.prefs.board_templates = vec![json!("not a template")];
    let card = open_at_first_own_card(&mut u);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    assert!(has_text(&shapes, "Your templates") && has_text(&shapes, "#1"), "listed under the id it is deleted by");
    let before = u.app.session.doc().unwrap().nodes().count();
    click(&mut u, card + egui::vec2(40.0, 40.0));
    assert_eq!(u.app.session.doc().unwrap().nodes().count(), before, "nothing to place");
    assert!(u.app.ui.tool_flyout.is_some(), "the picker stays open");
    click(&mut u, card + egui::vec2(118.0, 18.0));
    assert!(u.app.session.prefs.board_templates.is_empty(), "deleted");
}

/// Open the picker; the top-left of the first of your cards, under the built-in ones' two rows
/// and the group's title.
fn open_at_first_own_card(u: &mut Ui) -> egui::Pos2 {
    let at = templates_button(u);
    click(u, at);
    let r = u.ctx.memory(|m| m.area_rect(egui::Id::unique("board_templates_area"))).expect("the picker is open");
    r.min + egui::vec2(10.0, 10.0 + 26.0 + 2.0 * (104.0 + 8.0) + 26.0)
}

#[test]
fn the_actions_palette_offers_save_as_template() {
    let rows = crate::menus::command_sections("save as template");
    assert!(rows.iter().flat_map(|(_, r)| r).any(|r| r.key == "command:board.saveTemplate"), "the palette offers it");
    let mut u = board();
    crate::menus::invoke(&mut u.app, "board.saveTemplate");
    assert!(matches!(u.app.ui.menu_input, Some(crate::dialogs::MenuInput::SaveTemplate { .. })), "it asks for the name");
}

#[test]
fn the_save_button_reads_against_the_picker_in_the_light_theme() {
    let mut u = board();
    u.app.session.prefs.theme = "light".into();
    u.app.session.execute("board.sticky", &json!({"x": 0, "y": 0, "text": "One"})).unwrap();
    u.app.session.execute("select.all", &json!({})).unwrap();
    let at = templates_button(&u);
    click(&mut u, at);
    let t = crate::theme::Tokens::get(&u.ctx);
    assert_eq!(t.text, crate::theme::Tokens::light().text, "the light theme");
    let label = "Save selection as template…";
    let colour = flat(&u.frame_output(vec![]).shapes)
        .iter()
        .find_map(|s| match s {
            egui::Shape::Text(text) if text.galley.text() == label => text.galley.job.sections.first().map(|s| s.format.color),
            _ => None,
        })
        .expect("the Save button's label");
    assert_eq!(colour, t.menu_text, "the picker's own text colour, never the panels' (as dark as the picker in the light theme)");
}

#[test]
fn many_templates_stay_on_screen_and_scroll_to_the_last() {
    let mut u = board();
    u.app.session.execute("board.sticky", &json!({"x": 0, "y": 0, "text": "One"})).unwrap();
    u.app.session.execute("select.all", &json!({})).unwrap();
    for i in 0..15 {
        u.app.session.execute("board.saveTemplate", &json!({"name": format!("T{i}")})).unwrap();
    }
    let at = templates_button(&u);
    click(&mut u, at);
    let area = u.ctx.memory(|m| m.area_rect(egui::Id::unique("board_templates_area"))).expect("the picker is open");
    assert!(area.min.y >= u.app.canvas.rect.min.y, "the picker fits above the toolbar: {area:?}");
    // Scrolled to its end, the last template is inside the picker and a click places it.
    let wheel = Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        source: egui::MouseWheelSource::Unknown,
        delta: egui::vec2(0.0, -5000.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
    };
    u.frame(vec![Event::PointerMoved(area.center()), wheel]);
    for _ in 0..30 {
        u.frame(vec![]);
    }
    let last = text_center(&flat(&u.frame_output(vec![]).shapes), "T14");
    assert!(area.contains(last), "{last:?} in {area:?}");
    let before = u.app.session.doc().unwrap().nodes().count();
    click(&mut u, last);
    assert!(u.app.session.doc().unwrap().nodes().count() > before, "placed");
}
