//! Code connect's raw language (#2424): a template language with no import line, such as Blade,
//! Django, ERB or Twig, gets its template back as written, values in place and unescaped.

use crate::Session;
use crate::code_connect_tests::{card, code};
use crate::components::tests::{ex, idv};
use serde_json::json;

#[test]
fn a_raw_template_comes_back_as_written_with_the_values_in_place() {
    let mut s = Session::new();
    let c = card(&mut s);
    let i = idv(&ex(&mut s, "instance.create", json!({"component": c, "x": 300, "y": 0})));
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Show dot": false, "Title": "Say \"hi\" & <b>bye</b>"}}));
    let template = "<livewire:card title=\"{Title}\" dot=\"{Show dot}\" :size=\"$size\">{Show dot ? \"•\" : \"\"}</livewire:card>";
    let v = ex(&mut s, "codeConnect.set", json!({"id": i, "language": "raw", "name": "card", "template": template}));
    let want = "<livewire:card title=\"Say \"hi\" & <b>bye</b>\" dot=\"false\" :size=\"$size\"></livewire:card>\n";
    assert_eq!(v["code"], want, "no import line, nothing escaped");
    assert_eq!(code(&mut s, i, "raw"), want);
    assert_eq!(ex(&mut s, "inspect.code", json!({"id": i, "language": "raw"}))["connected"], true);
    assert!(code(&mut s, i, "react").contains("function"), "the React code is still generated");
    // A raw template has no import line to take a path.
    assert!(s.execute("codeConnect.set", &json!({"id": c, "language": "raw", "importPath": "app/Livewire"})).is_err());
    // It has no component definition either.
    assert!(s.execute("inspect.componentCode", &json!({"id": i, "language": "raw"})).is_err());
    // Out to the connect file and into another design.
    let text = ex(&mut s, "codeConnect.export", json!({}))["text"].as_str().unwrap().to_string();
    let mut t = Session::new();
    let c2 = card(&mut t);
    assert_eq!(ex(&mut t, "codeConnect.import", json!({"json": text}))["linked"], 1);
    assert!(code(&mut t, c2, "raw").starts_with("<livewire:card title=\"Hello\""));
}

#[test]
fn a_new_raw_link_passes_every_property_as_an_attribute() {
    let mut s = Session::new();
    let c = card(&mut s);
    let v = ex(&mut s, "codeConnect.set", json!({"id": c, "language": "raw"}));
    let snippet = v["code"].as_str().unwrap();
    assert!(snippet.starts_with('<') && snippet.contains("=\"Hello\"") && snippet.contains("=\"true\""), "{snippet}");
}

#[test]
fn a_layer_not_connected_in_raw_is_html() {
    let mut s = Session::new();
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 50, "name": "Box"})));
    assert_eq!(code(&mut s, f, "raw"), code(&mut s, f, "html"));
    assert_eq!(ex(&mut s, "inspect.code", json!({"id": f, "language": "raw"}))["connected"], false);
}

#[test]
fn a_swapped_in_component_connected_in_raw_is_written_by_its_name() {
    let mut s = Session::new();
    let icon = |s: &mut Session, name: &str, x: i32| {
        let f = idv(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": 24, "height": 24, "name": name})));
        idv(&ex(s, "component.create", json!({"ids": [f]})))
    };
    let (heart, star) = (icon(&mut s, "Heart", 0), icon(&mut s, "Star", 40));
    ex(&mut s, "codeConnect.set", json!({"id": star, "language": "raw", "name": "star_icon", "template": "<x-star />"}));
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 100, "width": 120, "height": 40, "name": "Button"})));
    let nested = idv(&ex(&mut s, "instance.create", json!({"component": heart, "x": 8, "y": 108, "parent": f})));
    let button = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    ex(&mut s, "component.addProperty", json!({"id": button, "name": "Icon", "type": "instanceSwap", "default": heart, "layer": nested}));
    let i = idv(&ex(&mut s, "instance.create", json!({"component": button, "x": 0, "y": 300})));
    ex(&mut s, "instance.setProperties", json!({"ids": [i], "properties": {"Icon": star}}));
    ex(&mut s, "codeConnect.set", json!({"id": button, "language": "raw", "name": "button", "template": "<x-button icon=\"{Icon}\" />"}));
    assert_eq!(code(&mut s, i, "raw"), "<x-button icon=\"star_icon\" />\n");
}
