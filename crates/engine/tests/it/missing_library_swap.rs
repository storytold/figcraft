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
fn library(path: &str, color: &str, names: &[&str]) -> String {
    let mut s = Session::new();
    for (i, name) in names.iter().enumerate() {
        let f = id(&run(&mut s, "frame.create", json!({"x": 100 * i, "y": 0, "width": 40, "height": 40, "name": name})));
        run(&mut s, "node.set", json!({"id": f, "props": {"fill": color}}));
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
fn removed_library_instances_reconnect_to_a_matching_library() {
    let dir = Fixture(std::env::temp_dir().join(format!("figcraft-missing-library-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&dir.0);
    std::fs::create_dir(&dir.0).unwrap();
    let path = |name: &str| dir.0.join(name).to_string_lossy().into_owned();
    let a = library(&path("a.figcraft"), "#0000ff", &["Button", "Card"]);
    let b = library(&path("b.figcraft"), "#00ff00", &["Button"]);

    let mut s = Session::new();
    run(&mut s, "library.add", json!({"path": path("a.figcraft")}));
    let button = id(&run(&mut s, "library.place", json!({"library": a, "component": "Button", "x": 0, "y": 0})));
    let card = id(&run(&mut s, "library.place", json!({"library": a, "component": "Card", "x": 100, "y": 0})));
    run(&mut s, "library.remove", json!({"id": a}));
    run(&mut s, "file.saveAs", json!({"path": path("design.figcraft")}));

    let mut s = Session::empty();
    run(&mut s, "file.open", json!({"path": path("design.figcraft")}));
    // The removed library is listed by id with the copies the reopened file keeps.
    let listed = run(&mut s, "library.list", json!({}));
    assert_eq!(listed["missing"], json!([{"id": a, "assets": ["component Button", "component Card"]}]), "{listed}");
    run(&mut s, "library.add", json!({"path": path("b.figcraft")}));
    let before = s.doc().unwrap().libraries.clone();

    let r = run(&mut s, "library.swap", json!({"from": a, "to": b}));
    assert_eq!(r["components"], 1, "{r}");
    assert_eq!(r["unmatched"], json!(["component Card"]), "the unmatched instance is named");
    assert_eq!(library_of_instance(&s, button).as_deref(), Some(b.as_str()), "reconnected to B");
    assert_ne!(fill(&s, button), "0000FF", "shows B's Button");
    assert_eq!(library_of_instance(&s, card).as_deref(), Some(a.as_str()), "no match: still the removed library's copy");
    assert_eq!(fill(&s, card), "0000FF", "keeps its appearance");
    assert!(s.doc().unwrap().validate().is_empty());
    let listed = run(&mut s, "library.list", json!({}));
    assert_eq!(listed["missing"], json!([{"id": a, "assets": ["component Card"]}]), "{listed}");

    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().libraries, before, "one undo restores the prior links");
    assert_eq!(library_of_instance(&s, button).as_deref(), Some(a.as_str()));

    // An id the file keeps nothing of is no library to swap from.
    assert!(s.execute("library.swap", &json!({"from": "no-such-library", "to": b})).is_err());
}
