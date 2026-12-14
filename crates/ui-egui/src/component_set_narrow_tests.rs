//! A component set's Properties, driven through egui headless: at the narrowest right panel (240 px,
//! the default) each property is one row whose buttons stay inside the panel, and a variant
//! property's values are edited in its Edit property window beside the panel (#2345).

use egui::accesskit::{Node, Role};
use egui::{Event, Key};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::json;

use crate::component_swap_default_tests::{centre, click, tree};
use crate::layers_drag_tests::Ui;

fn id(v: serde_json::Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// The right edge of what a panel row may use: the window's, less the panel's right inset.
const RIGHT: f64 = 1440.0 - crate::widgets::PAD_RIGHT as f64;

fn label(n: &Node) -> String {
    n.label().or(n.value()).unwrap_or_default().to_string()
}

/// A Button set with Style (Primary, Tonal, Outline) and State (Default, Hover, Disabled), and a
/// boolean and a text property, selected.
fn button_set() -> (Ui, NodeId, Vec<NodeId>) {
    let mut s = Session::new();
    let mut variants = Vec::new();
    let names = ["Style=Primary, State=Default", "Style=Tonal, State=Hover", "Style=Outline, State=Disabled", "Style=Primary, State=Hover"];
    for (k, name) in names.iter().enumerate() {
        let f = id(s.execute("frame.create", &json!({"x": 0, "y": k * 60, "width": 80, "height": 40, "name": name})).unwrap());
        variants.push(id(s.execute("component.create", &json!({"ids": [f]})).unwrap()));
    }
    let set = id(s.execute("component.combineVariants", &json!({"ids": variants})).unwrap());
    s.execute("component.addProperty", &json!({"id": set, "name": "Show icon", "type": "boolean", "default": true})).unwrap();
    s.execute("component.addProperty", &json!({"id": set, "name": "Label", "type": "text", "default": "Continue"})).unwrap();
    s.execute("select.set", &json!({"ids": [set]})).unwrap();
    let u = Ui::new(s);
    u.ctx.enable_accesskit();
    (u, set, variants)
}

#[test]
fn a_component_sets_properties_fit_the_narrowest_panel() {
    let (mut u, ..) = button_set();
    assert_eq!(u.app.ui.right_width, crate::PANEL_DEFAULT);
    let nodes = tree(&mut u);
    let find = |text: &str| -> Vec<&Node> { nodes.iter().filter(|n| label(n) == text && n.bounds().is_some()).collect() };
    for text in ["Delete property", "Edit property"] {
        for n in find(text) {
            let b = n.bounds().unwrap_or_default();
            assert!(b.x1 <= RIGHT + 0.5, "{text} ends at {} past the panel's {RIGHT}", b.x1);
        }
    }
    assert_eq!(find("Delete property").len(), 4, "a − for each property");
    assert_eq!(find("Edit property").len(), 4, "an edit button for each property");
    // The values aren't fields in the panel any more: they are edited in the window.
    let fields: Vec<String> = nodes.iter().filter(|n| n.role() == Role::TextInput).filter_map(|n| n.value().map(str::to_string)).collect();
    assert!(!fields.iter().any(|v| v == "Tonal" || v == "Hover"), "no value fields in the panel: {fields:?}");
}

#[test]
fn the_create_property_menu_offers_boolean_first_and_leaves_the_component_on_its_own() {
    let mut s = Session::new();
    let frame = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 80, "height": 40, "name": "Button"})).unwrap());
    let main = id(s.execute("component.create", &json!({"ids": [frame]})).unwrap());
    s.execute("select.set", &json!({"ids": [main]})).unwrap();
    let mut u = Ui::new(s);
    u.ctx.enable_accesskit();
    let nodes = tree(&mut u);
    let create = nodes.iter().find(|n| n.label() == Some("Create component property") && n.bounds().is_some()).expect("the create button");
    click(&mut u, centre(create));
    let nodes = tree(&mut u);
    let item =
        |text| nodes.iter().find(|n| n.role() == Role::MenuItem && n.label() == Some(text) && n.bounds().is_some()).expect("the property menu item");
    let boolean = item("Boolean");
    let variant = item("Variant (creates a component set)");
    assert!(centre(boolean).y < centre(variant).y, "Boolean precedes Variant in the property menu");

    click(&mut u, centre(boolean));
    let doc = u.app.session.doc().unwrap();
    let node = doc.node(main).unwrap();
    assert_eq!(node.name, "Button", "the component keeps its name");
    assert!(figcraft_engine::components::variant_set(doc, main).is_none(), "the component is still on its own");
    assert!(figcraft_engine::components::prop_list(doc, main).iter().any(|(_, def)| matches!(def, figcraft_doc::PropDef::Boolean { .. })));
}

#[test]
fn the_edit_property_window_renames_a_value_and_adds_one() {
    let (mut u, set, variants) = button_set();
    let nodes = tree(&mut u);
    let edit = nodes
        .iter()
        .filter(|n| label(n) == "Edit property" && n.bounds().is_some())
        .min_by(|a, b| a.bounds().unwrap().y0.total_cmp(&b.bounds().unwrap().y0));
    click(&mut u, centre(edit.expect("Style's edit button")));
    // The window lays itself out on its first frame and shows on the next.
    u.frame(vec![]);
    let nodes = tree(&mut u);
    let tonal = nodes.iter().find(|n| n.role() == Role::TextInput && n.value() == Some("Tonal")).expect("Tonal's field in the window");
    let panel_left = 1440.0 - f64::from(u.app.ui.right_width);
    assert!(tonal.bounds().unwrap().x1 <= panel_left, "the window is beside the panel, not over it");

    // Rename Tonal to Soft: the variant that has it is renamed, the others stay.
    click(&mut u, centre(tonal));
    u.frame(vec![]);
    let all = |pressed| Event::Key { key: Key::A, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::COMMAND };
    u.frame(vec![all(true), all(false)]);
    u.frame(vec![Event::Text("Soft".into())]);
    let enter = |pressed| Event::Key { key: Key::Enter, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    u.frame(vec![enter(true), enter(false)]);
    u.frame(vec![]);
    let name = |u: &Ui, v: NodeId| u.app.session.doc().unwrap().node(v).unwrap().name.clone();
    assert_eq!(name(&u, variants[1]), "Style=Soft, State=Hover");
    assert_eq!(name(&u, variants[0]), "Style=Primary, State=Default");
    assert!(u.app.ui.prop_edit.is_some(), "the window stays open");

    // Add a value: a new variant joins the set.
    let count = |u: &Ui| u.app.session.doc().unwrap().node(set).unwrap().children.len();
    let before = count(&u);
    let nodes = tree(&mut u);
    let add = nodes.iter().find(|n| label(n) == "Add variant with a new value" && n.bounds().is_some()).expect("the window's add button");
    click(&mut u, centre(add));
    u.frame(vec![]);
    assert_eq!(count(&u), before + 1);
    assert!(u.app.ui.prop_edit.is_some(), "the set stays selected and the window open");

    // Escape closes it and keeps the set selected.
    let esc = |pressed| Event::Key { key: Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE };
    u.frame(vec![esc(true), esc(false)]);
    u.frame(vec![]);
    assert!(u.app.ui.prop_edit.is_none(), "Escape closes the window");
    assert_eq!(u.app.session.selection(), [set], "and leaves the selection alone");
    let edit = tree(&mut u).into_iter().find(|n| label(n) == "Edit property" && n.bounds().is_some()).expect("an edit button");
    click(&mut u, centre(&edit));
    u.frame(vec![]);
    assert!(u.app.ui.prop_edit.is_some());
    // Another tab in front closes it (the window also checks the document, not only the ids).
    u.app.run("file.new", json!({}));
    u.frame(vec![]);
    assert!(u.app.ui.prop_edit.is_none(), "another document closes the window");
    u.app.run("doc.switch", json!({"index": 0}));
    u.frame(vec![]);
    let edit = tree(&mut u).into_iter().find(|n| label(n) == "Edit property" && n.bounds().is_some()).expect("an edit button");
    click(&mut u, centre(&edit));
    u.frame(vec![]);
    assert!(u.app.ui.prop_edit.is_some());
    // Another selection closes it.
    u.app.run("select.set", json!({"ids": [variants[0]]}));
    u.frame(vec![]);
    assert!(u.app.ui.prop_edit.is_none());
}

/// Type `text` over field `at` and press Enter.
fn retype(u: &mut Ui, at: egui::Pos2, text: &str) {
    click(u, at);
    u.frame(vec![]);
    let key = |key, modifiers, pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
    u.frame(vec![key(Key::A, egui::Modifiers::COMMAND, true), key(Key::A, egui::Modifiers::COMMAND, false)]);
    u.frame(vec![Event::Text(text.into())]);
    u.frame(vec![key(Key::Enter, egui::Modifiers::NONE, true), key(Key::Enter, egui::Modifiers::NONE, false)]);
    u.frame(vec![]);
}

#[test]
fn the_edit_property_window_renames_the_property_and_sets_its_default() {
    let (mut u, set, variants) = button_set();
    let edit = tree(&mut u)
        .into_iter()
        .filter(|n| label(n) == "Edit property" && n.bounds().is_some())
        .min_by(|a, b| a.bounds().unwrap().y0.total_cmp(&b.bounds().unwrap().y0))
        .expect("Style's edit button");
    click(&mut u, centre(&edit));
    u.frame(vec![]);
    let panel_left = 1440.0 - f64::from(u.app.ui.right_width);
    let in_window = |n: &Node| n.bounds().is_some_and(|b| b.x1 <= panel_left);

    // The window's name field renames the property, and the window follows it.
    let nodes = tree(&mut u);
    let field = nodes.iter().find(|n| n.role() == Role::TextInput && n.value() == Some("Style") && in_window(n)).expect("the window's name");
    retype(&mut u, centre(field), "Look");
    let name = |u: &Ui, v: NodeId| u.app.session.doc().unwrap().node(v).unwrap().name.clone();
    assert_eq!(name(&u, variants[0]), "Look=Primary, State=Default");
    assert_eq!(u.app.ui.prop_edit.as_ref().map(|e| e.name.as_str()), Some("Look"), "the window shows the renamed property");

    // Its default dropdown makes Outline the top-left variant.
    let nodes = tree(&mut u);
    let combo = nodes.iter().find(|n| n.role() == Role::ComboBox && in_window(n)).expect("the default dropdown");
    assert_eq!(combo.value(), Some("Primary"));
    click(&mut u, centre(combo));
    let nodes = tree(&mut u);
    let outline = nodes
        .iter()
        .find(|n| n.label() == Some("Outline") && !matches!(n.role(), Role::ComboBox | Role::TextInput) && n.bounds().is_some())
        .expect("Outline in the menu");
    click(&mut u, centre(outline));
    u.frame(vec![]);
    let doc = u.app.session.doc().unwrap();
    assert_eq!(figcraft_engine::components::default_variant(doc, set), Some(variants[2]), "Outline's variant is the default");
}

/// Opens the Edit property window of the `k`th property row from the top.
fn open_window(u: &mut Ui, k: usize) {
    let mut edits: Vec<Node> = tree(u).into_iter().filter(|n| label(n) == "Edit property" && n.bounds().is_some()).collect();
    edits.sort_by(|a, b| a.bounds().unwrap().y0.total_cmp(&b.bounds().unwrap().y0));
    click(u, centre(&edits[k]));
    u.frame(vec![]);
}

#[test]
fn the_window_sets_the_default_of_a_text_boolean_or_instance_swap_property_and_its_preferred_components() {
    let (mut u, set, _) = button_set();
    let mut s = |c: &str, p: serde_json::Value| u.app.session.execute(c, &p).unwrap();
    let f = id(s("frame.create", json!({"x": 300, "y": 0, "width": 24, "height": 24, "name": "Heart"})));
    let heart = id(s("component.create", json!({"ids": [f]})));
    let f = id(s("frame.create", json!({"x": 340, "y": 0, "width": 24, "height": 24, "name": "Star"})));
    let star = id(s("component.create", json!({"ids": [f]})));
    s("component.addProperty", json!({"id": set, "name": "Icon", "type": "instanceSwap", "default": heart}));
    s("select.set", json!({"ids": [set]}));
    u.frame(vec![]);
    let panel_left = 1440.0 - f64::from(u.app.ui.right_width);
    let in_window = |n: &Node| n.bounds().is_some_and(|b| b.x1 <= panel_left);
    let def = |u: &mut Ui, name: &str| {
        let props = u.app.session.execute("component.properties", &json!({"id": set})).unwrap();
        props["properties"].as_array().unwrap().iter().find(|p| p["name"] == name).cloned().unwrap()
    };

    // Rows from the top: Style, State, then the shared ones in the order they were made.
    open_window(&mut u, 3);
    assert_eq!(u.app.ui.prop_edit.as_ref().map(|e| e.name.as_str()), Some("Label"));
    let nodes = tree(&mut u);
    let field = nodes.iter().find(|n| n.role() == Role::TextInput && n.value() == Some("Continue") && in_window(n)).expect("Label's default");
    retype(&mut u, centre(field), "Go");
    assert_eq!(def(&mut u, "Label")["default"], "Go");

    open_window(&mut u, 2);
    assert_eq!(u.app.ui.prop_edit.as_ref().map(|e| e.name.as_str()), Some("Show icon"));
    let nodes = tree(&mut u);
    let check = nodes.iter().find(|n| n.role() == Role::CheckBox && in_window(n)).expect("Show icon's default");
    click(&mut u, centre(check));
    u.frame(vec![]);
    assert_eq!(def(&mut u, "Show icon")["default"], false);

    open_window(&mut u, 4);
    assert_eq!(u.app.ui.prop_edit.as_ref().map(|e| e.name.as_str()), Some("Icon"));
    let nodes = tree(&mut u);
    let preferred = nodes.iter().find(|n| n.value() == Some("No preferred components") && in_window(n)).expect("the preferred menu");
    click(&mut u, centre(preferred));
    let nodes = tree(&mut u);
    // The menu's item, not the Layers panel's row of the same name.
    let item = nodes.iter().find(|n| n.label() == Some("Star") && n.role() == Role::MenuItem && n.bounds().is_some()).expect("Star in the menu");
    click(&mut u, centre(item));
    u.frame(vec![]);
    assert_eq!(def(&mut u, "Icon")["preferred"], json!([star.0]));
}

#[test]
fn a_selected_variant_lists_the_sets_boolean_and_text_properties() {
    // #3020: a boolean added to the set looked missing with one variant selected.
    let (mut u, set, variants) = button_set();
    let s = &mut u.app.session;
    let content = id(s.execute("frame.create", &json!({"parent": variants[1], "width": 20, "height": 20})).unwrap());
    s.execute("component.addProperty", &json!({"id": set, "name": "Content", "type": "slot", "layer": content})).unwrap();
    s.execute("select.set", &json!({"ids": [variants[1]]})).unwrap();
    u.frame(vec![]);
    let nodes = tree(&mut u);
    let shown: Vec<String> = nodes.iter().filter(|n| n.bounds().is_some()).map(label).collect();
    // Each default is read with its property's name.
    assert!(shown.iter().any(|l| l == "Show icon: True") && shown.iter().any(|l| l == "Label: Continue"), "the set's defaults: {shown:?}");
    // A slot has no default: no empty row for it.
    assert!(!shown.iter().any(|l| l.starts_with("Content")), "no slot row: {shown:?}");
    // Still edited on the set only (#2346).
    assert!(!shown.iter().any(|l| l == "Delete property" || l == "Edit property"), "no set editor: {shown:?}");
}
