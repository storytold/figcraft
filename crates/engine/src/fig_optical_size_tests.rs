//! A variable font's optical size follows the text size in Figma, also for a named style (the
//! glyph advances `.fig` files save show it: SF Pro Regular at 17 px is the 17 cut, at 20 px the
//! 20 cut). A `.fig` import carries the size as the text's `opsz` value, so FigCraft draws the
//! same cut instead of the named instance's.

use serde_json::json;

use crate::Session;
use figcraft_doc::NodeKind;

/// The `opsz` value of the text layer called `name`.
fn opsz(doc: &figcraft_doc::Document, name: &str) -> Option<f64> {
    let NodeKind::Text(td) = &doc.nodes().find(|n| n.name == name)?.kind else { return None };
    td.style.variations.get("opsz").copied()
}

/// macOS only: needs the system's variable SF font (an optical size axis and named instances).
#[test]
fn a_fig_import_sets_the_optical_size_to_the_text_size() {
    if !std::path::Path::new("/System/Library/Fonts/SFNS.ttf").exists() {
        return;
    }
    figcraft_text::fontdb::scan_system_fonts();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    for (name, size, y) in [("Body", 17.0, 0.0), ("Title", 34.0, 40.0)] {
        let props = json!({"fontFamily": "SF Pro", "fontStyle": "Regular", "fontSize": size});
        s.execute("text.create", &json!({"text": "Handgloves", "x": 0, "y": y, "name": name, "props": props})).unwrap();
    }
    assert_eq!(opsz(s.doc().unwrap(), "Body"), None, "FigCraft's own text keeps the named instance's");
    let (bytes, _) = figcraft_format::fig::export(s.doc().unwrap(), None).unwrap();
    let back = crate::cmd::file::load_fig(&bytes, "x").unwrap().unwrap().doc;
    let f = figcraft_text::fontdb::find_face("SF Pro", "Regular").unwrap();
    if f.axis("opsz").is_none() || f.instance("Regular").is_none() {
        return;
    }
    assert_eq!(opsz(&back, "Body"), Some(17.0));
    assert_eq!(opsz(&back, "Title"), Some(34.0));
}

/// macOS only, as above: in an instance on another variable mode, the optical size is that of the
/// text size of this mode.
#[test]
fn a_fig_import_sets_the_optical_size_to_the_text_size_of_the_mode() {
    if !std::path::Path::new("/System/Library/Fonts/SFNS.ttf").exists() {
        return;
    }
    figcraft_text::fontdb::scan_system_fonts();
    let mut s = Session::new();
    s.execute("file.new", &json!({})).unwrap();
    let id = |r: serde_json::Value| r["id"].as_u64().unwrap();
    let card = id(s.execute("frame.create", &json!({"x": 0, "y": 0, "width": 300, "height": 80, "name": "Card"})).unwrap());
    let props = json!({"fontFamily": "SF Pro", "fontStyle": "Regular", "fontSize": 34});
    let text = id(s.execute("text.create", &json!({"text": "Handgloves", "x": 0, "y": 0, "parent": card, "name": "Title", "props": props})).unwrap());
    let card = id(s.execute("component.create", &json!({"ids": [card]})).unwrap());
    s.execute("variable.createCollection", &json!({"name": "Screen", "modes": ["Desktop", "Mobile"]})).unwrap();
    let values = json!({"Desktop": 34, "Mobile": 17});
    s.execute("variable.create", &json!({"collection": "Screen", "name": "title", "type": "number", "values": values})).unwrap();
    s.execute("variable.bind", &json!({"ids": [text], "field": "fontSize", "variable": "title"})).unwrap();
    let phone = id(s.execute("frame.create", &json!({"x": 0, "y": 200, "width": 300, "height": 200, "name": "Phone"})).unwrap());
    s.execute("instance.create", &json!({"component": card, "x": 0, "y": 0, "parent": phone})).unwrap();
    let mut doc = s.doc().unwrap().clone();
    let screen = doc.variables.collection("Screen").unwrap();
    let (screen, mobile) = (screen.id.clone(), screen.modes[1].id.clone());
    doc.node_mut(figcraft_doc::NodeId(phone)).unwrap().var_modes.insert(screen, mobile);

    let (bytes, _) = figcraft_format::fig::export(&doc, None).unwrap();
    let back = crate::cmd::file::load_fig(&bytes, "x").unwrap().unwrap().doc;
    let f = figcraft_text::fontdb::find_face("SF Pro", "Regular").unwrap();
    if f.axis("opsz").is_none() || f.instance("Regular").is_none() {
        return;
    }
    let phone = back.nodes().find(|n| n.name == "Phone").unwrap().id;
    let title = back.subtree(phone).into_iter().filter_map(|i| back.node(i)).find(|n| n.name == "Title").unwrap();
    let NodeKind::Text(td) = &title.kind else { panic!("{:?}", title.kind) };
    assert_eq!(td.style.font_size, 17.0);
    assert_eq!(td.style.variations.get("opsz"), Some(&17.0));
}
