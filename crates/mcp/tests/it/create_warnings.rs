use crate::common::Client;
use serde_json::json;

#[test]
fn create_node_reports_a_font_style_drawn_in_another_face() {
    let mut c = Client::new();
    // The headless server indexes system fonts lazily; make sure that walk has happened.
    let _ = c.run("text.rescanFonts", json!({}));
    // Any installed family with a regular and a bold face and nothing heavier (CI machines differ).
    let names = c.run("text.fonts", json!({}));
    let pick = names.as_array().cloned().unwrap_or_default().into_iter().filter_map(|v| v.as_str().map(str::to_string)).find_map(|f| {
        let styles: Vec<String> = c
            .run("text.fonts", json!({"family": f}))
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        let has = |w: u16| styles.iter().any(|x| figcraft_doc::style_weight(x) == w && !x.to_lowercase().contains("italic"));
        (has(400) && has(700) && !styles.iter().any(|x| figcraft_doc::style_weight(x) > 700)).then_some(f)
    });
    let Some(family) = pick else { return };
    let out = c.ok("create_node", json!({"type": "text", "text": "Hi", "props": {"fontFamily": family, "fontStyle": "Black"}}));
    let w = out["warnings"][0].as_str().unwrap();
    assert!(w.contains(&family) && w.contains("`Black`") && w.contains("nearest"), "{w}");
    // `set_properties` still says so too.
    let out = c.ok("set_properties", json!({"ids": [out["id"].clone()], "props": {"fontStyle": "Black"}}));
    let w = out["warnings"][0].as_str().unwrap();
    assert!(w.contains(&family) && w.contains("`Black`") && w.contains("nearest"), "{w}");
}

#[test]
fn create_node_and_set_properties_report_a_font_family_that_isnt_installed() {
    let mut c = Client::new();
    // Until the installed fonts are indexed no family counts as missing (the CLI indexes them on demand).
    let _ = c.run("text.rescanFonts", json!({}));
    let out = c.ok("create_node", json!({"type": "text", "text": "Hi", "props": {"fontFamily": "Robotoo 7f3a"}}));
    let w = out["warnings"][0].as_str().unwrap();
    assert!(w.contains("Robotoo 7f3a") && w.contains("isn't installed"), "{w}");
    let out = c.ok("set_properties", json!({"ids": [out["id"].clone()], "props": {"fontFamily": "Robotoo 7f3b"}}));
    let w = out["warnings"][0].as_str().unwrap();
    assert!(w.contains("Robotoo 7f3b") && w.contains("isn't installed"), "{w}");
}

#[test]
fn create_node_makes_a_tree_with_an_svg_and_an_instance_and_names_its_layers() {
    let mut c = Client::new();
    let main = c.ok("create_node", json!({"type": "component", "children": [{"type": "text", "name": "Label", "text": "Button"}]}));
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="10" height="10"/></svg>"##;
    let out = c.ok(
        "create_node",
        json!({"type": "frame", "children": [
            {"type": "svg", "as": "logo", "data": svg, "color": "#ff0000"},
            {"type": "instance", "as": "go", "component": main["id"], "overrides": {"Label": {"text": "Go", "fills": ["#00ff00"]}}}
        ]}),
    );
    assert_eq!(out["named"]["go"], out["children"][1]["id"]);
    let label = c.ok("get_node", json!({"id": out["named"]["go"]}))["children"][0].clone();
    assert_eq!(label["characters"], "Go", "{label}");
}
