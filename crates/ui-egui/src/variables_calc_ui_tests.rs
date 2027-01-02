//! Editing colour calculations in the Local variables window: a colour cell's calculation button
//! makes one, a calculation's cell opens its editor, and the editor switches between Alpha and
//! Mix, picks what they read (a variable, or a colour for a mix) and sets opacity or amount, each
//! change one undo step through `variable.set`. A loop is refused with the engine's message.

use egui::accesskit::{Node, Role, Toggled};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, pos2};
use figcraft_color::Color;
use figcraft_doc::{ColorOperand, VariableValue};
use figcraft_engine::Session;
use serde_json::json;

use crate::layers_drag_tests::Ui;
use crate::live_tests::{flat, text_center};

/// The window open on collection Theme of colours ink (blue), paper (white) and accent (red).
fn window() -> Ui {
    let mut s = Session::new();
    s.execute("variable.createCollection", &json!({"name": "Theme"})).unwrap();
    for (n, c) in [("ink", "#0000FF"), ("paper", "#FFFFFF"), ("accent", "#FF0000")] {
        s.execute("variable.create", &json!({"collection": "Theme", "name": n, "type": "color", "value": c})).unwrap();
    }
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.app.ui.variables = Some(Default::default());
    for _ in 0..10 {
        u.frame(vec![]);
    }
    u
}

fn id_of(u: &Ui, name: &str) -> String {
    u.app.session.doc().unwrap().variables.get(name).unwrap().id.clone()
}

/// `name`'s value in the collection's only mode.
fn value(u: &Ui, name: &str) -> VariableValue {
    let doc = u.app.session.doc().unwrap();
    doc.variables.get(name).unwrap().values.values().next().unwrap().clone()
}

/// The colour `name` shows.
fn shows(u: &Ui, name: &str) -> Color {
    let doc = u.app.session.doc().unwrap();
    match doc.variables.resolve(&doc.variables.get(name).unwrap().id, &Default::default()) {
        Some(VariableValue::Color(c)) => c,
        other => panic!("{name} shows {other:?}"),
    }
}

/// The middle of each AccessKit node passing `keep`, top to bottom.
fn nodes(u: &mut Ui, keep: impl Fn(&Node) -> bool) -> Vec<Pos2> {
    u.frame(vec![]);
    let out = u.frame_output(vec![]);
    let tree = out.platform_output.accesskit_update.expect("an AccessKit update").nodes;
    let mut at: Vec<Pos2> = tree
        .iter()
        .map(|(_, n)| n)
        .filter(|n| keep(n))
        .filter_map(|n| n.bounds())
        .map(|b| pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32))
        .collect();
    at.sort_by(|a, b| a.y.total_cmp(&b.y));
    at
}

fn node(u: &mut Ui, what: &str, keep: impl Fn(&Node) -> bool) -> Pos2 {
    *nodes(u, keep).first().unwrap_or_else(|| panic!("no {what}"))
}

fn click(u: &mut Ui, p: Pos2) {
    u.frame(vec![Event::PointerMoved(p)]);
    for pressed in [true, false] {
        u.frame(vec![Event::PointerButton { pos: p, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }]);
    }
    for _ in 0..3 {
        u.frame(vec![]);
    }
}

fn press(u: &mut Ui, key: Key) {
    for pressed in [true, false] {
        u.frame(vec![Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Modifiers::NONE }]);
    }
}

/// Open the dropdown showing `shown` (the topmost of several) and pick `item` in its menu.
fn pick(u: &mut Ui, shown: &str, item: &str) {
    let p = node(u, &format!("dropdown showing {shown}"), |n| n.role() == Role::ComboBox && n.value() == Some(shown));
    click(u, p);
    let p = node(u, &format!("menu item {item}"), |n| n.role() == Role::MenuItem && n.label() == Some(item));
    click(u, p);
}

/// Type `text` into the percentage field named `name` and press Enter.
fn type_percent(u: &mut Ui, name: &str, text: &str) {
    let p = percent_field(u, name);
    click(u, p);
    u.frame(vec![Event::Text(text.into())]);
    press(u, Key::Enter);
    u.frame(vec![]);
}

/// The middle of the editor's percentage field named `name`: the one nearest its Mix choice (the
/// Design panel has an Opacity too).
fn percent_field(u: &mut Ui, name: &str) -> Pos2 {
    let mix = node(u, "the Mix choice", |n| n.label() == Some("Mix") && n.role() == Role::Button);
    let fields = nodes(u, |n| n.label() == Some(name) && n.role() != Role::Button);
    *fields.iter().min_by(|a, b| a.distance(mix).total_cmp(&b.distance(mix))).unwrap_or_else(|| panic!("no {name} field"))
}

fn undo(u: &mut Ui) {
    u.app.session.execute("edit.undo", &json!({})).unwrap();
    for _ in 0..3 {
        u.frame(vec![]);
    }
}

fn editing(u: &Ui) -> bool {
    u.app.ui.variables.as_ref().unwrap().calc.is_some()
}

/// Hover accent's value cell and click its calculation button.
fn create_calculation(u: &mut Ui) {
    let shapes = flat(&u.frame_output(vec![]).shapes);
    let hex = text_center(&shapes, "FF0000");
    u.frame(vec![Event::PointerMoved(hex)]);
    // Every colour cell has one (for the keyboard): accent's is the one on its row.
    let buttons = nodes(u, |n| n.label() == Some("Create calculation"));
    let p = *buttons.iter().min_by(|a, b| (a.y - hex.y).abs().total_cmp(&(b.y - hex.y).abs())).expect("a Create calculation button");
    click(u, p);
}

fn close(a: Color, b: Color) -> bool {
    [(a.r, b.r), (a.g, b.g), (a.b, b.b), (a.a, b.a)].iter().all(|(x, y)| (x - y).abs() < 1e-3)
}

#[test]
fn a_mix_is_created_and_edited_from_the_panel() {
    let mut u = window();
    let red = shows(&u, "accent");
    create_calculation(&mut u);
    // A mix of the colour with itself: the same colour, ready to edit.
    let VariableValue::ColorMix { from: ColorOperand::Literal { .. }, to: ColorOperand::Literal { .. }, .. } = value(&u, "accent") else {
        panic!("a mix of two colours, got {:?}", value(&u, "accent"))
    };
    assert!(close(shows(&u, "accent"), red));
    assert!(editing(&u), "the editor opened");

    // From reads ink; the amount is typed as a percentage.
    pick(&mut u, "Colour", "ink");
    let ink = id_of(&u, "ink");
    let VariableValue::ColorMix { from: ColorOperand::Variable { variable }, t, .. } = value(&u, "accent") else { panic!("still a mix") };
    assert_eq!(variable, ink);
    assert_eq!(t, 0.5);
    type_percent(&mut u, "Amount", "25");
    let VariableValue::ColorMix { t, .. } = value(&u, "accent") else { panic!("still a mix") };
    assert!((t - 0.25).abs() < 1e-6, "{t}");
    // Three quarters ink, a quarter red: the swatch follows.
    assert!(close(shows(&u, "accent"), Color::new(0.25, 0.0, 0.75, 1.0)), "{:?}", shows(&u, "accent"));

    // To's colour is typed as hex.
    let p = node(&mut u, "the To colour", |n| n.role() == Role::TextInput && n.value() == Some("FF0000"));
    click(&mut u, p);
    u.frame(vec![Event::Text("00FF00".into())]);
    press(&mut u, Key::Enter);
    u.frame(vec![]);
    assert!(close(shows(&u, "accent"), Color::new(0.0, 0.25, 0.75, 1.0)), "{:?}", shows(&u, "accent"));

    // Each change was one undo step: back to red mixed with ink, then to the first mix.
    undo(&mut u);
    assert!(close(shows(&u, "accent"), Color::new(0.25, 0.0, 0.75, 1.0)));
    undo(&mut u);
    undo(&mut u);
    assert!(close(shows(&u, "accent"), red));
    assert!(matches!(value(&u, "accent"), VariableValue::ColorMix { .. }));
    // Undoing the creation leaves the colour, and the editor closes.
    undo(&mut u);
    assert_eq!(value(&u, "accent"), VariableValue::Color(red));
    assert!(!editing(&u));
}

#[test]
fn an_alpha_is_chosen_and_edited_from_the_panel() {
    let mut u = window();
    create_calculation(&mut u);
    pick(&mut u, "Colour", "ink");
    // Alpha keeps the variable the mix read, at 50%.
    let p = node(&mut u, "the Alpha choice", |n| n.label() == Some("Alpha") && n.toggled() == Some(Toggled::False));
    click(&mut u, p);
    let (ink, paper) = (id_of(&u, "ink"), id_of(&u, "paper"));
    assert_eq!(value(&u, "accent"), VariableValue::ColorAlpha { variable: ink, opacity: 0.5 });

    pick(&mut u, "ink", "paper");
    assert_eq!(value(&u, "accent"), VariableValue::ColorAlpha { variable: paper.clone(), opacity: 0.5 });
    type_percent(&mut u, "Opacity", "30");
    let VariableValue::ColorAlpha { variable, opacity } = value(&u, "accent") else { panic!("still an alpha") };
    assert_eq!(variable, paper);
    assert!((opacity - 0.3).abs() < 1e-6, "{opacity}");
    assert!(close(shows(&u, "accent"), Color::new(1.0, 1.0, 1.0, 0.3)), "{:?}", shows(&u, "accent"));
    undo(&mut u);
    assert_eq!(value(&u, "accent"), VariableValue::ColorAlpha { variable: paper, opacity: 0.5 });
}

#[test]
fn a_calculation_that_would_loop_is_refused_with_the_engines_message() {
    let mut u = window();
    let (ink, paper) = (id_of(&u, "ink"), id_of(&u, "paper"));
    let mode = u.app.session.doc().unwrap().variables.get("ink").unwrap().values.keys().next().unwrap().clone();
    // ink reads paper, which reads accent: accent can't read ink.
    for (v, src) in [(&paper, "accent"), (&ink, "paper")] {
        u.app.session.execute("variable.set", &json!({"variable": v, "mode": mode, "value": {"alpha": {"variable": src, "opacity": 0.5}}})).unwrap();
    }
    create_calculation(&mut u);
    let before = value(&u, "accent");
    pick(&mut u, "Colour", "ink");
    assert_eq!(value(&u, "accent"), before, "the loop was refused");
    let error = u.app.ui.last_error.clone().unwrap_or_default();
    assert!(error.contains("the colour calculation would refer back to itself"), "{error}");
}

#[test]
fn a_calculations_cell_opens_its_editor() {
    let mut u = window();
    let mode = u.app.session.doc().unwrap().variables.get("ink").unwrap().values.keys().next().unwrap().clone();
    let accent = id_of(&u, "accent");
    u.app
        .session
        .execute("variable.set", &json!({"variable": accent, "mode": mode, "value": {"alpha": {"variable": "paper", "opacity": 0.5}}}))
        .unwrap();
    let shapes = flat(&u.frame_output(vec![]).shapes);
    let p = text_center(&shapes, "α 50% · paper");
    click(&mut u, p);
    assert!(editing(&u));
    let shown = nodes(&mut u, |n| n.role() == Role::ComboBox && n.value() == Some("paper"));
    assert_eq!(shown.len(), 1, "the editor shows the variable it reads");
}

#[test]
fn variables_of_the_same_name_are_told_apart_by_their_collection() {
    let mut u = window();
    u.app.session.execute("variable.createCollection", &json!({"name": "Brand"})).unwrap();
    let made = u.app.session.execute("variable.create", &json!({"collection": "Brand", "name": "ink", "type": "color", "value": "#00FF00"})).unwrap();
    let brand_ink = made["id"].as_str().unwrap().to_string();
    create_calculation(&mut u);
    // Both inks are listed, each with its collection, and the one picked is the one read.
    let p = node(&mut u, "dropdown showing Colour", |n| n.role() == Role::ComboBox && n.value() == Some("Colour"));
    click(&mut u, p);
    for item in ["ink (Theme)", "ink (Brand)"] {
        assert!(!nodes(&mut u, |n| n.role() == Role::MenuItem && n.label() == Some(item)).is_empty(), "no menu item {item}");
    }
    let p = node(&mut u, "menu item ink (Brand)", |n| n.role() == Role::MenuItem && n.label() == Some("ink (Brand)"));
    click(&mut u, p);
    let VariableValue::ColorMix { from: ColorOperand::Variable { variable }, .. } = value(&u, "accent") else { panic!("a mix reading a variable") };
    assert_eq!(variable, brand_ink);
    // The editor shows which ink it reads, and so does the table's formula.
    assert_eq!(nodes(&mut u, |n| n.role() == Role::ComboBox && n.value() == Some("ink (Brand)")).len(), 1);
    let shapes = flat(&u.frame_output(vec![]).shapes);
    let named = shapes.iter().any(|s| matches!(s, egui::Shape::Text(t) if t.galley.text().contains("ink (Brand)") && t.galley.text().contains('@')));
    assert!(named, "the formula names the collection");
}

#[test]
fn entering_and_leaving_a_colour_field_keeps_the_exact_colour() {
    let mut u = window();
    let accent = id_of(&u, "accent");
    let mode = u.app.session.doc().unwrap().variables.get("accent").unwrap().values.keys().next().unwrap().clone();
    // Components between 8-bit steps: the hex the field shows rounds them.
    let exact = json!({"literal": {"r": 0.1234, "g": 0.5, "b": 0.3, "a": 1.0}});
    let mix = json!({"mix": {"from": exact, "to": {"literal": "#FFFFFF"}, "t": 0.5}});
    u.app.session.execute("variable.set", &json!({"variable": accent, "mode": mode, "value": mix})).unwrap();
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let before = value(&u, "accent");
    let formula = before.display_with(&|id: &str| u.app.session.doc().unwrap().variables.get_by_id(id).unwrap().name.clone());
    let shapes = flat(&u.frame_output(vec![]).shapes);
    let p = text_center(&shapes, &formula);
    click(&mut u, p);
    assert!(editing(&u));
    let VariableValue::ColorMix { from: ColorOperand::Literal { literal }, .. } = &before else { panic!("a colour operand") };
    let hex = literal.to_hex();
    let p = node(&mut u, "the From colour", |n| n.role() == Role::TextInput && n.value() == Some(hex.as_str()));
    click(&mut u, p);
    press(&mut u, Key::Enter);
    u.frame(vec![]);
    assert_eq!(value(&u, "accent"), before, "nothing typed, nothing changed");
    // Nor was an undo step added: one undo takes the mix away.
    undo(&mut u);
    assert!(matches!(value(&u, "accent"), VariableValue::Color(_)), "{:?}", value(&u, "accent"));
}

#[test]
fn the_editor_closes_when_another_document_takes_the_window() {
    let mut u = window();
    create_calculation(&mut u);
    assert!(editing(&u));
    // A second document with the very same ids: the editor must not edit it.
    let copy = u.app.session.doc().unwrap().clone();
    u.app.session.execute("file.new", &json!({"name": "Other"})).unwrap();
    u.app.session.ds_mut().unwrap().doc = copy.into();
    let before = value(&u, "accent");
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert!(!editing(&u), "the editor closed");
    assert!(nodes(&mut u, |n| n.role() == Role::ComboBox && n.value() == Some("Colour")).is_empty(), "no operand dropdowns left");
    assert_eq!(value(&u, "accent"), before);
}

#[test]
fn alpha_from_a_mix_of_colours_reads_a_variable_that_does_not_loop() {
    let mut u = window();
    let (ink, paper) = (id_of(&u, "ink"), id_of(&u, "paper"));
    let mode = u.app.session.doc().unwrap().variables.get("ink").unwrap().values.keys().next().unwrap().clone();
    // ink, the first colour listed, reads accent: accent can't read it.
    u.app
        .session
        .execute("variable.set", &json!({"variable": ink, "mode": mode, "value": {"alpha": {"variable": "accent", "opacity": 0.5}}}))
        .unwrap();
    create_calculation(&mut u);
    let p = node(&mut u, "the Alpha choice", |n| n.label() == Some("Alpha") && n.toggled() == Some(Toggled::False));
    click(&mut u, p);
    assert_eq!(value(&u, "accent"), VariableValue::ColorAlpha { variable: paper, opacity: 0.5 });
    assert!(nodes(&mut u, |n| n.role() == Role::ComboBox && n.value() == Some("paper")).len() == 1, "the Alpha operand shows");
}

/// Open the editor on accent as an alpha of paper at 50% and Alt-drag its Opacity field, the
/// pointer still down: where the drag began, the opacity it scrubbed to and the mode.
fn start_scrub(u: &mut Ui) -> (Pos2, f32, String) {
    let mode = u.app.session.doc().unwrap().variables.get("ink").unwrap().values.keys().next().unwrap().clone();
    let accent = id_of(u, "accent");
    u.app
        .session
        .execute("variable.set", &json!({"variable": accent, "mode": mode, "value": {"alpha": {"variable": "paper", "opacity": 0.5}}}))
        .unwrap();
    let shapes = flat(&u.frame_output(vec![]).shapes);
    let p = text_center(&shapes, "α 50% · paper");
    click(u, p);
    assert!(editing(u));
    let alt = Modifiers::ALT;
    let from = percent_field(u, "Opacity");
    u.frame_with(vec![Event::PointerMoved(from)], alt);
    u.frame_with(vec![Event::PointerButton { pos: from, button: PointerButton::Primary, pressed: true, modifiers: alt }], alt);
    for k in 1..=10 {
        u.frame_with(vec![Event::PointerMoved(from + egui::vec2(k as f32 * 4.0, 0.0))], alt);
    }
    let VariableValue::ColorAlpha { opacity: scrubbed, .. } = value(u, "accent") else { panic!("still an alpha") };
    assert!(scrubbed != 0.5, "the scrub changed the opacity");
    (from, scrubbed, mode)
}

/// Let the pointer go after the drag [`start_scrub`] began at `from`.
fn release(u: &mut Ui, from: Pos2) {
    let alt = Modifiers::ALT;
    for _ in 0..3 {
        u.frame_with(vec![], alt);
    }
    let to = from + egui::vec2(40.0, 0.0);
    u.frame_with(vec![Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: alt }], alt);
    u.frame(vec![]);
}

/// In the active document: no interaction left open, an edit after the scrub is its own undo
/// step, and the whole scrub (to `scrubbed`) is one.
fn scrub_was_one_step(u: &mut Ui, mode: &str, scrubbed: f32) {
    assert!(u.app.session.ds().unwrap().interaction.is_none(), "the scrub was finished");
    let paper = id_of(u, "paper");
    u.app.session.execute("variable.set", &json!({"variable": paper, "mode": mode, "value": "#00FF00"})).unwrap();
    undo(u);
    assert_eq!(value(u, "paper"), VariableValue::Color(Color::new(1.0, 1.0, 1.0, 1.0)));
    let VariableValue::ColorAlpha { opacity, .. } = value(u, "accent") else { panic!("still an alpha") };
    assert_eq!(opacity, scrubbed);
    undo(u);
    let VariableValue::ColorAlpha { opacity, .. } = value(u, "accent") else { panic!("still an alpha") };
    assert_eq!(opacity, 0.5);
}

#[test]
fn a_scrub_cut_short_by_another_document_is_one_undo_step_in_its_own() {
    let mut u = window();
    let (from, scrubbed, mode) = start_scrub(&mut u);
    // Another document takes the window mid-gesture, then the pointer is let go.
    u.app.session.execute("file.new", &json!({"name": "Other"})).unwrap();
    release(&mut u, from);
    assert!(!editing(&u));
    u.app.session.execute("doc.switch", &json!({"index": 0})).unwrap();
    scrub_was_one_step(&mut u, &mode, scrubbed);
}

#[test]
fn a_scrub_cut_short_by_closing_the_variables_window_is_one_undo_step() {
    let mut u = window();
    let (from, scrubbed, mode) = start_scrub(&mut u);
    // The window is closed from outside mid-gesture (as the control channel's `ui.set` does).
    let ctx = u.ctx.clone();
    crate::control::handle(&mut u.app, &ctx, "ui.set", &json!({"variables": false})).unwrap();
    assert!(u.app.ui.variables.is_none());
    release(&mut u, from);
    scrub_was_one_step(&mut u, &mode, scrubbed);
}

#[test]
fn each_operand_is_named_by_its_row() {
    let mut u = window();
    create_calculation(&mut u);
    // A mix of two colours: both dropdowns show Colour, and each is named by its row.
    for row in ["From", "To"] {
        let combos = nodes(&mut u, |n| n.role() == Role::ComboBox && n.label() == Some(row) && n.value() == Some("Colour"));
        assert_eq!(combos.len(), 1, "one {row} dropdown");
    }
    for name in ["From colour", "To colour"] {
        let fields = nodes(&mut u, |n| n.role() == Role::TextInput && n.label() == Some(name) && n.value() == Some("FF0000"));
        assert_eq!(fields.len(), 1, "one {name} field");
    }
    let p = node(&mut u, "the Alpha choice", |n| n.label() == Some("Alpha") && n.toggled() == Some(Toggled::False));
    click(&mut u, p);
    let combos = nodes(&mut u, |n| n.role() == Role::ComboBox && n.label() == Some("Variable") && n.value() == Some("ink"));
    assert_eq!(combos.len(), 1, "the Alpha source is named Variable");
}

#[test]
fn the_calculation_button_works_from_the_keyboard() {
    let mut u = window();
    // Without the pointer over the cell the button is still there for the keyboard to reach.
    assert!(!nodes(&mut u, |n| n.label() == Some("Create calculation")).is_empty(), "the button is in the tab order");
    let accent = id_of(&u, "accent");
    let mode = u.app.session.doc().unwrap().variables.get("accent").unwrap().values.keys().next().unwrap().clone();
    let button = egui::Id::unique(("var_cell", &accent, &mode)).with("mkcalc");
    u.ctx.memory_mut(|m| m.request_focus(button));
    u.frame(vec![]);
    press(&mut u, Key::Enter);
    u.frame(vec![]);
    assert!(matches!(value(&u, "accent"), VariableValue::ColorMix { .. }), "{:?}", value(&u, "accent"));
    assert!(editing(&u), "the editor opened");
}

/// The Local variables window open on a Radius collection with `radius/control` = 8,
/// `radius/focus` = 12, and `space/pad` = 2.
fn number_window() -> Ui {
    let mut s = Session::new();
    s.execute("variable.createCollection", &json!({"name": "Radius"})).unwrap();
    for (n, v) in [("radius/control", 8.0), ("radius/focus", 12.0), ("space/pad", 2.0)] {
        s.execute("variable.create", &json!({"collection": "Radius", "name": n, "type": "number", "value": v})).unwrap();
    }
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.app.ui.variables = Some(Default::default());
    for _ in 0..10 {
        u.frame(vec![]);
    }
    u
}

fn shows_number(u: &Ui, name: &str) -> f64 {
    let doc = u.app.session.doc().unwrap();
    match doc.variables.resolve(&doc.variables.get(name).unwrap().id, &Default::default()) {
        Some(VariableValue::Number(x)) => x,
        other => panic!("{name} shows {other:?}"),
    }
}

#[test]
fn typing_a_number_formula_in_value_field_creates_edits_and_detaches_calculation() {
    use figcraft_doc::{NumberCalcOp, NumberOperand};

    let mut u = number_window();
    // Click `radius/focus`'s value cell ("12") and type `{radius/control} + 4`.
    let shapes = flat(&u.frame_output(vec![]).shapes);
    let cell = text_center(&shapes, "12");
    click(&mut u, cell);
    u.frame(vec![Event::Text("{radius/control} + 4".into())]);
    press(&mut u, Key::Enter);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let ctrl_id = id_of(&u, "radius/control");
    assert_eq!(
        value(&u, "radius/focus"),
        VariableValue::NumberCalc {
            op: NumberCalcOp::Add,
            left: NumberOperand::Variable { variable: ctrl_id.clone() },
            right: NumberOperand::Literal { literal: 4.0 },
        }
    );
    assert_eq!(shows_number(&u, "radius/focus"), 12.0);

    // Changing `radius/control` updates the resolved readout shown in the cell.
    u.app.session.execute("variable.set", &json!({"variable": "radius/control", "value": 12})).unwrap();
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(shows_number(&u, "radius/focus"), 16.0);

    // AccessKit exposes the formula field as TextInput named with variable + mode and showing the
    // formula and resolved value.
    let field = node(&mut u, "radius/focus formula field", |n| {
        n.role() == Role::TextInput
            && n.label().is_some_and(|l| l.starts_with("radius/focus"))
            && n.value().is_some_and(|v| v.contains("{radius/control} + 4") && v.contains("= 16"))
    });

    // Pressing Enter without edits changes nothing and adds no undo step.
    click(&mut u, field);
    press(&mut u, Key::Enter);
    u.frame(vec![]);
    // Edit the formula to `{radius/control} * 2`.
    click(&mut u, field);
    u.frame(vec![Event::Text("{radius/control} * 2".into())]);
    press(&mut u, Key::Enter);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(
        value(&u, "radius/focus"),
        VariableValue::NumberCalc {
            op: NumberCalcOp::Mul,
            left: NumberOperand::Variable { variable: ctrl_id },
            right: NumberOperand::Literal { literal: 2.0 },
        }
    );
    assert_eq!(shows_number(&u, "radius/focus"), 24.0);

    // Undo restores the previous `+ 4` calculation in one step.
    undo(&mut u);
    assert_eq!(shows_number(&u, "radius/focus"), 16.0);

    // Hovering and clicking Detach calculation turns it back into the resolved plain number.
    u.frame(vec![Event::PointerMoved(field)]);
    let detach = node(&mut u, "Detach calculation button", |n| n.label() == Some("Detach calculation"));
    click(&mut u, detach);
    assert_eq!(value(&u, "radius/focus"), VariableValue::Number(16.0));
}

#[test]
fn invalid_number_formula_in_value_field_reports_error_and_leaves_value_intact() {
    let mut u = number_window();
    let before = value(&u, "radius/focus");
    let shapes = flat(&u.frame_output(vec![]).shapes);
    let cell = text_center(&shapes, "12");

    // Self-referential loop is refused by the engine and surfaced in `last_error`.
    click(&mut u, cell);
    u.frame(vec![Event::Text("{radius/focus} + 4".into())]);
    press(&mut u, Key::Enter);
    u.frame(vec![]);
    assert_eq!(value(&u, "radius/focus"), before);
    let error = u.app.ui.last_error.clone().unwrap_or_default();
    assert!(error.contains("the number calculation would refer back to itself"), "{error}");

    // Division by zero is refused cleanly.
    u.app.ui.last_error = None;
    click(&mut u, cell);
    u.frame(vec![Event::Text("{radius/control} / 0".into())]);
    press(&mut u, Key::Enter);
    u.frame(vec![]);
    assert_eq!(value(&u, "radius/focus"), before);
    let error = u.app.ui.last_error.clone().unwrap_or_default();
    assert!(error.contains("divides by zero"), "{error}");
}

#[test]
fn number_formula_cell_works_from_keyboard_and_converts_back_to_plain_number() {
    let mut u = number_window();
    let focus_id = id_of(&u, "radius/focus");
    let mode = u.app.session.doc().unwrap().variables.get("radius/focus").unwrap().values.keys().next().unwrap().clone();
    u.app
        .session
        .execute(
            "variable.set",
            &json!({"variable": focus_id, "mode": mode, "value": {"calc": {"op": "add", "args": [{"variable": "radius/control"}, {"literal": 4}]}}}),
        )
        .unwrap();
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let cell_id = egui::Id::unique(("var_cell", &focus_id, &mode)).with("numcalc").with("click");
    u.ctx.memory_mut(|m| m.request_focus(cell_id));
    u.frame(vec![]);
    // Escape during editing cancels and returns focus to the cell without changing the value.
    press(&mut u, Key::Enter);
    u.frame(vec![Event::Text("99".into())]);
    press(&mut u, Key::Escape);
    u.frame(vec![]);
    assert!(matches!(value(&u, "radius/focus"), VariableValue::NumberCalc { .. }));
    assert!(u.ctx.memory(|m| m.has_focus(cell_id)), "Escape returns focus to the cell");

    // Typing a plain number replaces the calculation with a plain number.
    u.frame(vec![Event::Text("20".into())]);
    press(&mut u, Key::Enter);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(value(&u, "radius/focus"), VariableValue::Number(20.0));
}

#[test]
fn editing_a_number_formula_keeps_literal_precision_and_scientific_notation() {
    use figcraft_doc::{NumberCalcOp, NumberOperand};

    let mut u = number_window();
    let ctrl_id = id_of(&u, "radius/control");
    let focus_id = id_of(&u, "radius/focus");
    let mode = u.app.session.doc().unwrap().variables.get("radius/focus").unwrap().values.keys().next().unwrap().clone();
    // 0.125 displays rounded to 0.13 in the cell, but editing must seed lossless 0.125.
    u.app
        .session
        .execute(
            "variable.set",
            &json!({"variable": focus_id, "mode": mode, "value": {"calc": {"op": "add", "args": [{"variable": ctrl_id}, {"literal": 0.125}]}}}),
        )
        .unwrap();
    for _ in 0..3 {
        u.frame(vec![]);
    }
    let field =
        node(&mut u, "radius/focus formula field", |n| n.role() == Role::TextInput && n.label().is_some_and(|l| l.starts_with("radius/focus")));
    // Opening the editor seeds the lossless literal; pressing Enter unchanged adds no undo step.
    click(&mut u, field);
    let active = nodes(&mut u, |n| {
        n.role() == Role::TextInput && n.label().is_some_and(|l| l.starts_with("radius/focus")) && n.value() == Some("{radius/control} + 0.125")
    });
    assert_eq!(active.len(), 1, "editor seeded lossless 0.125");
    press(&mut u, Key::Enter);
    u.frame(vec![]);
    assert_eq!(
        value(&u, "radius/focus"),
        VariableValue::NumberCalc {
            op: NumberCalcOp::Add,
            left: NumberOperand::Variable { variable: ctrl_id.clone() },
            right: NumberOperand::Literal { literal: 0.125 },
        }
    );
    // Confirm pressing Enter unchanged pushed no undo step: one undo reverts straight to plain 12.
    undo(&mut u);
    assert_eq!(value(&u, "radius/focus"), VariableValue::Number(12.0), "unchanged Enter added no undo step");
    u.app.session.execute("edit.redo", &json!({})).unwrap();
    for _ in 0..3 {
        u.frame(vec![]);
    }

    // Editing only the operator (`+` -> `-`) keeps the exact 0.125 literal intact.
    click(&mut u, field);
    press(&mut u, Key::Home);
    // "{radius/control} +" is 18 characters; move past `+`, backspace it, type `-`.
    for _ in 0..18 {
        press(&mut u, Key::ArrowRight);
    }
    press(&mut u, Key::Backspace);
    u.frame(vec![Event::Text("-".into())]);
    press(&mut u, Key::Enter);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(
        value(&u, "radius/focus"),
        VariableValue::NumberCalc {
            op: NumberCalcOp::Sub,
            left: NumberOperand::Variable { variable: ctrl_id.clone() },
            right: NumberOperand::Literal { literal: 0.125 },
        }
    );

    // Small literals (0.001, which rounds to "0" in 2-decimal display) and scientific notation
    // (1e-4) also round-trip losslessly.
    click(&mut u, field);
    u.frame(vec![Event::Text("{radius/control} + 1e-4".into())]);
    press(&mut u, Key::Enter);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(
        value(&u, "radius/focus"),
        VariableValue::NumberCalc {
            op: NumberCalcOp::Add,
            left: NumberOperand::Variable { variable: ctrl_id.clone() },
            right: NumberOperand::Literal { literal: 1e-4 },
        }
    );
    click(&mut u, field);
    let active_small = nodes(&mut u, |n| {
        n.role() == Role::TextInput && n.label().is_some_and(|l| l.starts_with("radius/focus")) && n.value() == Some("{radius/control} + 0.0001")
    });
    assert_eq!(active_small.len(), 1, "editor seeded lossless 0.0001 instead of rounded 0");
    press(&mut u, Key::Escape);
    u.frame(vec![]);
}

#[test]
fn editing_a_number_formula_keeps_exact_operand_identity_with_colliding_and_escaped_names() {
    use figcraft_doc::{NumberCalcOp, NumberOperand};

    let mut s = Session::new();
    s.execute("variable.createCollection", &json!({"name": "A"})).unwrap();
    s.execute("variable.createCollection", &json!({"name": "B"})).unwrap();
    let a_x = s.execute("variable.create", &json!({"collection": "A", "name": "x", "type": "number", "value": 10})).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let a_xb = s.execute("variable.create", &json!({"collection": "A", "name": "x (B)", "type": "number", "value": 20})).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let a_weird = s.execute("variable.create", &json!({"collection": "A", "name": "weird}a\\b", "type": "number", "value": 30})).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let b_x = s.execute("variable.create", &json!({"collection": "B", "name": "x", "type": "number", "value": 40})).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let target = s.execute("variable.create", &json!({"collection": "A", "name": "target", "type": "number", "value": 0})).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let mode = s.doc().unwrap().variables.get_by_id(&target).unwrap().values.keys().next().unwrap().clone();
    // Also add "B/x" in A so plain "x", "x (B)", and "B/x" all resolve to variables in A,
    // forcing B's "x" to round-trip through the explicit `\id:<id>` token.
    let a_slash = s.execute("variable.create", &json!({"collection": "A", "name": "B/x", "type": "number", "value": 50})).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    u.app.ui.variables = Some(Default::default());
    for _ in 0..10 {
        u.frame(vec![]);
    }

    // For each tricky operand, set `target = {operand} + 1`, edit only the trailing `1` -> `2` in
    // the UI formula editor, and confirm the operand id did not drift and resolves to base + 2.
    for (label, operand_id, want_sum) in [
        ("literal x (B) in A", &a_xb, 22.0),
        ("literal B/x in A", &a_slash, 52.0),
        ("x in B forced to \\id:<id>", &b_x, 42.0),
        ("x in A", &a_x, 12.0),
        ("name with brace and backslash", &a_weird, 32.0),
    ] {
        u.app
            .session
            .execute(
                "variable.set",
                &json!({"variable": target, "mode": mode, "value": {"calc": {"op": "add", "args": [{"variable": operand_id}, {"literal": 1}]}}}),
            )
            .unwrap();
        for _ in 0..3 {
            u.frame(vec![]);
        }
        let field = node(&mut u, "target formula field", |n| n.role() == Role::TextInput && n.label().is_some_and(|l| l.starts_with("target")));
        click(&mut u, field);
        press(&mut u, Key::End);
        press(&mut u, Key::Backspace);
        u.frame(vec![Event::Text("2".into())]);
        press(&mut u, Key::Enter);
        for _ in 0..3 {
            u.frame(vec![]);
        }
        assert_eq!(
            value(&u, "target"),
            VariableValue::NumberCalc {
                op: NumberCalcOp::Add,
                left: NumberOperand::Variable { variable: operand_id.clone() },
                right: NumberOperand::Literal { literal: 2.0 },
            },
            "{label}: operand identity drifted"
        );
        assert_eq!(shows_number(&u, "target"), want_sum, "{label}");
    }
}

#[test]
fn detach_calculation_is_reachable_and_activatable_by_keyboard_without_hover() {
    let mut u = number_window();
    let focus_id = id_of(&u, "radius/focus");
    let mode = u.app.session.doc().unwrap().variables.get("radius/focus").unwrap().values.keys().next().unwrap().clone();
    u.app
        .session
        .execute(
            "variable.set",
            &json!({"variable": focus_id, "mode": mode, "value": {"calc": {"op": "add", "args": [{"variable": "radius/control"}, {"literal": 4}]}}}),
        )
        .unwrap();
    // Move pointer away from the window so nothing is hovered.
    u.frame(vec![Event::PointerMoved(pos2(0.0, 0.0))]);
    for _ in 0..3 {
        u.frame(vec![]);
    }

    // Even with zero pointer hover, Detach calculation is exposed in AccessKit as a Button.
    let detach_nodes = nodes(&mut u, |n| n.role() == Role::Button && n.label() == Some("Detach calculation"));
    assert_eq!(detach_nodes.len(), 1, "Detach calculation button is in AccessKit without hover");

    // Tabbing from the formula cell reaches the Detach calculation button, and Enter detaches it.
    let cell_id = egui::Id::unique(("var_cell", &focus_id, &mode)).with("numcalc").with("click");
    let detach_id = egui::Id::unique(("var_cell", &focus_id, &mode)).with("detach");
    u.ctx.memory_mut(|m| m.request_focus(cell_id));
    u.frame(vec![]);
    press(&mut u, Key::Tab);
    u.frame(vec![]);
    assert!(u.ctx.memory(|m| m.has_focus(detach_id)), "Tab moved focus from formula field to Detach calculation");
    press(&mut u, Key::Enter);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(value(&u, "radius/focus"), VariableValue::Number(12.0), "Enter detached calculation to plain number");

    // Undo and verify Space also activates the focused Detach calculation button.
    undo(&mut u);
    assert!(matches!(value(&u, "radius/focus"), VariableValue::NumberCalc { .. }));
    u.ctx.memory_mut(|m| m.request_focus(cell_id));
    u.frame(vec![]);
    press(&mut u, Key::Tab);
    u.frame(vec![]);
    assert!(u.ctx.memory(|m| m.has_focus(detach_id)));
    press(&mut u, Key::Space);
    for _ in 0..3 {
        u.frame(vec![]);
    }
    assert_eq!(value(&u, "radius/focus"), VariableValue::Number(12.0), "Space detached calculation to plain number");
}
