//! The Inspect tab's Connect to code section, driven headless: a raw template link has no import
//! line, so it shows no Import path field and its name takes the whole row (#2424).

use egui::accesskit::Node;
use figcraft_engine::Session;
use figcraft_engine::codegen::CodeLang;
use serde_json::json;

use crate::component_swap_default_tests::tree;
use crate::layers_drag_tests::Ui;

/// The Connect to code fields shown for a component connected in `lang`: (has an Import path
/// field, the Component name field's width).
fn fields(lang: CodeLang) -> (bool, f64) {
    let mut s = Session::new();
    let f = s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 120, "height": 40, "name": "Card"})).unwrap();
    let c = s.execute("component.create", &json!({"ids": [f["id"]]})).unwrap();
    s.execute("codeConnect.set", &json!({"id": c["id"], "language": lang.id(), "name": "Card", "template": "<Card />"})).unwrap();
    s.execute("select.set", &json!({"ids": [c["id"]]})).unwrap();
    let mut u = Ui::new(s);
    u.app.ui.right_tab = crate::RightTab::Inspect;
    let index = CodeLang::ALL.iter().position(|l| *l == lang).unwrap();
    u.ctx.data_mut(|d| d.insert_temp(egui::Id::unique("inspect_lang"), index));
    u.ctx.enable_accesskit();
    let nodes = tree(&mut u);
    let named = |name: &str| nodes.iter().find(|n: &&Node| n.label() == Some(name) && n.bounds().is_some()).cloned();
    let name = named("Component name").expect("the Component name field");
    let b = name.bounds().unwrap();
    (named("Import path").is_some(), b.x1 - b.x0)
}

#[test]
fn a_raw_link_has_no_import_path_and_a_wider_name() {
    let (react_import, react_name) = fields(CodeLang::React);
    let (raw_import, raw_name) = fields(CodeLang::Raw);
    assert!(react_import, "React has an import path");
    assert!(!raw_import, "a raw template has none");
    assert!(raw_name > react_name, "the name takes the row: {raw_name} > {react_name}");
}
