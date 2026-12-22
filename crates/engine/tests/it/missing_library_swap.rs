//! Instances whose library was removed (their copies kept) reconnect to another library's
//! components of the same names; what it has no match for stays as it looked, in one undo step.

use figcraft_doc::{NodeId, NodeKind};
use figcraft_engine::Session;
use figcraft_engine::library::library_of;
use serde_json::{Value, json};

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|e| panic!("{command} {params}: {e}"))
}

fn id(v: &Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

struct Fixture(std::path::PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A library file at `path` with a component filled `color` for each of `names`; its id.
fn library(path: &str, title: &str, color: &str, names: &[&str]) -> String {
    let mut s = Session::new();
    run(&mut s, "file.rename", json!({"name": title}));
    run(&mut s, "variable.createCollection", json!({"name": "Palette"}));
    run(&mut s, "variable.create", json!({"collection": "Palette", "name": "Accent", "type": "color", "value": color}));
    run(&mut s, "style.create", json!({"type": "paint", "name": "Brand", "value": [{"type": "solid", "color": color}]}));
    for (i, name) in names.iter().enumerate() {
        let f = id(&run(&mut s, "frame.create", json!({"x": 100 * i, "y": 0, "width": 40, "height": 40, "name": name})));
        run(&mut s, "style.apply", json!({"ids": [f], "style": "Brand"}));
        run(&mut s, "component.create", json!({"ids": [f]}));
    }
    let lib = run(&mut s, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    run(&mut s, "file.saveAs", json!({"path": path}));
    lib
}

fn library_of_instance(s: &Session, inst: NodeId) -> Option<String> {
    let doc = s.doc().unwrap();
    match doc.node(inst).unwrap().kind {
        NodeKind::Instance { component, .. } => library_of(doc, component).map(str::to_string),
        _ => panic!("not an instance"),
    }
}

fn fill(s: &Session, inst: NodeId) -> String {
    s.doc().unwrap().node(inst).unwrap().fills[0].solid_color().unwrap().to_hex()
}

#[test]
fn unmatched_instance_keeps_its_local_alias_chain() {
    let dir = Fixture(std::env::temp_dir().join(format!("figcraft-recovery-alias-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let path = |name: &str| dir.0.join(name).to_string_lossy().into_owned();
    let a = library(&path("a.figcraft"), "A", "#0000ff", &["Button", "Card"]);
    let b = library(&path("b.figcraft"), "B", "#00ff00", &["Button"]);
    let mut s = Session::new();
    run(&mut s, "library.add", json!({"path": path("a.figcraft")}));
    let button = id(&run(&mut s, "library.place", json!({"library": a, "component": "Button"})));
    let card = id(&run(&mut s, "library.place", json!({"library": a, "component": "Card"})));
    run(&mut s, "variable.createCollection", json!({"name": "Local"}));
    for name in ["Brand", "Card fill", "Swatch fill"] {
        run(&mut s, "variable.create", json!({"collection": "Local", "name": name, "type": "color", "value": "#ffffff"}));
    }
    for name in ["Brand", "Swatch fill"] {
        run(&mut s, "library.aliasVariable", json!({"library": a, "variable": name, "alias": "Accent"}));
    }
    run(&mut s, "variable.set", json!({"variable": "Card fill", "value": {"alias": "Brand"}}));
    run(&mut s, "variable.bind", json!({"id": card, "field": "fill", "variable": "Card fill"}));
    let swatch = id(&run(&mut s, "shape.rectangle", json!({"x": 200, "y": 0, "width": 10, "height": 10})));
    run(&mut s, "variable.bind", json!({"id": swatch, "field": "fill", "variable": "Swatch fill"}));
    run(&mut s, "library.remove", json!({"id": a}));
    run(&mut s, "file.saveAs", json!({"path": path("design.figcraft")}));

    let mut s = Session::empty();
    run(&mut s, "file.open", json!({"path": path("design.figcraft")}));
    run(&mut s, "library.add", json!({"path": path("b.figcraft")}));
    let variables = s.doc().unwrap().variables.clone();
    let r = run(&mut s, "library.swap", json!({"from": a, "to": b}));
    assert_eq!(r["unmatched"], json!(["component Card"]));
    assert_eq!(library_of_instance(&s, button).as_deref(), Some(b.as_str()));
    assert_eq!(library_of_instance(&s, card).as_deref(), Some(a.as_str()));
    assert_eq!(s.doc().unwrap().variables.get("Brand"), variables.get("Brand"), "the local alias still reads A's accent");
    assert_eq!(fill(&s, card), "0000FF");
    assert_eq!(fill(&s, swatch), "00FF00");
    s.undo().unwrap();
    assert_eq!(library_of_instance(&s, button).as_deref(), Some(a.as_str()));
    assert_eq!(s.doc().unwrap().variables, variables);
    assert_eq!(fill(&s, swatch), "0000FF");
}

#[test]
fn removed_library_instances_reconnect_to_a_matching_library() {
    let dir = Fixture(std::env::temp_dir().join(format!("figcraft-missing-library-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    std::fs::create_dir(&dir.0).unwrap();
    let path = |name: &str| dir.0.join(name).to_string_lossy().into_owned();
    let a = library(&path("a.figcraft"), "Source", "#0000ff", &["Button", "Card"]);
    let b = library(&path("b.figcraft"), &a, "#00ff00", &["Button"]);

    let mut s = Session::new();
    run(&mut s, "library.add", json!({"path": path("a.figcraft")}));
    let button = id(&run(&mut s, "library.place", json!({"library": a, "component": "Button", "x": 0, "y": 0})));
    let card = id(&run(&mut s, "library.place", json!({"library": a, "component": "Card", "x": 100, "y": 0})));
    let swatch = id(&run(&mut s, "shape.rectangle", json!({"x": 200, "y": 0, "width": 10, "height": 10})));
    run(&mut s, "library.applyStyle", json!({"library": a, "style": "Brand", "ids": [swatch]}));
    run(&mut s, "library.remove", json!({"id": a}));
    run(&mut s, "file.saveAs", json!({"path": path("design.figcraft")}));

    let mut s = Session::empty();
    run(&mut s, "file.open", json!({"path": path("design.figcraft")}));
    // The removed library is listed by id with the copies the reopened file keeps.
    let listed = run(&mut s, "library.list", json!({}));
    assert_eq!(listed["missing"], json!([{"id": a, "assets": ["component Button", "component Card", "style Brand"]}]), "{listed}");
    run(&mut s, "library.add", json!({"path": path("b.figcraft")}));
    assert_eq!(s.doc().unwrap().libraries.enabled[0].name, a, "the destination name collides with the missing ID");
    let before = s.doc().unwrap().libraries.clone();

    let r = run(&mut s, "library.swap", json!({"from": a, "to": b}));
    assert_eq!(r["components"], 1, "{r}");
    assert_eq!(r["unmatched"], json!(["component Card"]), "the unmatched instance is named");
    assert_eq!(library_of_instance(&s, button).as_deref(), Some(b.as_str()), "reconnected to B");
    assert_eq!(fill(&s, button), "00FF00", "shows B's Button");
    assert_eq!(fill(&s, swatch), "00FF00", "the independently applied style moves");
    let NodeKind::Instance { component: card_main, .. } = s.doc().unwrap().node(card).unwrap().kind else { panic!("expected an instance") };
    for id in [card, card_main] {
        let doc = s.doc().unwrap();
        let style = doc.node(id).unwrap().styles.fill.as_ref().unwrap();
        assert_eq!(doc.libraries.style_import(style).unwrap().library, a);
    }
    assert_eq!(library_of_instance(&s, card).as_deref(), Some(a.as_str()), "no match: still the removed library's copy");
    assert_eq!(fill(&s, card), "0000FF", "keeps its appearance");
    assert!(s.doc().unwrap().validate().is_empty());
    let listed = run(&mut s, "library.list", json!({}));
    assert_eq!(listed["missing"], json!([{"id": a, "assets": ["component Card", "style Brand"]}]), "{listed}");

    run(&mut s, "edit.delete", json!({"ids": [card]}));
    assert_eq!(run(&mut s, "library.list", json!({}))["missing"], listed["missing"], "unused copies remain listed until cleanup");
    s.undo().unwrap();

    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().libraries, before, "one undo restores the prior links");
    assert_eq!(library_of_instance(&s, button).as_deref(), Some(a.as_str()));

    assert_eq!(fill(&s, swatch), "0000FF");

    // An id the file keeps nothing of is no library to swap from.
    assert!(s.execute("library.swap", &json!({"from": "no-such-library", "to": b})).is_err());
}
