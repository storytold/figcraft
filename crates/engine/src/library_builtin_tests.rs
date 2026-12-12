//! The built-in UI kit ([`crate::library_builtin`]): listed in every file without enabling it,
//! placed from by command, read-only, and kept as a link (not a file path) when a file is saved.

use figcraft_doc::{NodeId, NodeKind};
use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;

const KIT: &str = "figcraft-ui-kit";

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

/// The kit's entry in `library.list {assets}`.
fn kit_entry(s: &mut Session) -> Value {
    let list = ex(s, "library.list", json!({"assets": true}));
    let kits: Vec<&Value> = list["libraries"].as_array().unwrap().iter().filter(|l| l["id"] == KIT).collect();
    assert_eq!(kits.len(), 1, "the kit is listed once: {list}");
    kits[0].clone()
}

#[test]
fn a_new_file_lists_the_kit_without_enabling_it() {
    let mut s = Session::new();
    let kit = kit_entry(&mut s);
    assert_eq!(kit["builtin"], true);
    assert!(kit.get("error").is_none(), "{kit}");
    let names: Vec<&str> = kit["components"].as_array().unwrap().iter().filter_map(|c| c["name"].as_str()).collect();
    for want in ["Button", "Input", "Checkbox", "Toggle", "Card", "Navigation bar"] {
        assert!(names.contains(&want), "{want} missing from {names:?}");
    }
    for kind in ["styles", "collections", "variables"] {
        assert!(!kit[kind].as_array().unwrap().is_empty(), "the kit publishes {kind}");
    }
    assert!(s.doc().unwrap().libraries.enabled.is_empty(), "listing enables nothing");
}

#[test]
fn placing_from_the_kit_enables_it_and_its_copies_stay_read_only() {
    let mut s = Session::new();
    let r = ex(&mut s, "library.place", json!({"library": KIT, "component": "Button", "x": 0, "y": 0}));
    let inst = id_of(&r["id"]).unwrap();
    let doc = s.doc().unwrap();
    assert_eq!(doc.libraries.enabled.iter().filter(|l| l.id == KIT).count(), 1, "the first use enables the kit");
    let Some(NodeKind::Instance { component, .. }) = doc.node(inst).map(|n| n.kind.clone()) else { panic!("not an instance") };
    assert!(doc.is_remote(component));
    // A second use reuses the link and the copy.
    let again = ex(&mut s, "library.place", json!({"library": KIT, "component": "Button", "x": 200, "y": 0}));
    assert_eq!(again["component"], r["component"]);
    assert_eq!(s.doc().unwrap().libraries.enabled.len(), 1);
    assert_eq!(kit_entry(&mut s)["builtin"], true, "still listed once, as built in");

    // Nothing edits the kit in place: not its copy here, nor its file.
    let e = s.execute("node.set", &json!({"id": component, "props": {"name": "Mine"}})).unwrap_err();
    assert!(e.to_string().contains("can't be edited"), "{e}");
    let e = s.execute("component.goToMain", &json!({"id": inst})).unwrap_err();
    assert!(e.to_string().contains("built-in library"), "{e}");
    // An instance of it is the user's to change.
    ex(&mut s, "component.detach", json!({"ids": [inst]}));
}

#[test]
fn styles_and_variables_come_from_the_kit_by_command() {
    let mut s = Session::new();
    let r = ex(&mut s, "node.create", json!({"type": "rectangle", "width": 10, "height": 10}));
    let rect: NodeId = id_of(&r["id"]).unwrap();
    ex(&mut s, "library.applyStyle", json!({"library": KIT, "style": "Primary", "ids": [rect]}));
    ex(&mut s, "library.bindVariable", json!({"library": KIT, "variable": "radius/md", "field": "cornerRadius", "ids": [rect]}));
    let n = s.doc().unwrap().node(rect).unwrap();
    assert!(crate::library::style_links(n).next().is_some() && n.bound_variables().next().is_some(), "{n:?}");
}

#[test]
fn a_saved_file_keeps_the_kit_as_a_built_in_link() {
    let dir = std::env::temp_dir().join(format!("figcraft-builtin-kit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("uses-kit.figcraft").to_string_lossy().into_owned();
    let mut s = Session::new();
    ex(&mut s, "library.place", json!({"library": KIT, "component": "Toggle"}));
    ex(&mut s, "file.saveAs", json!({"path": path}));
    let mut t = Session::empty();
    ex(&mut t, "file.open", json!({"path": path}));
    let link = t.doc().unwrap().libraries.link(KIT).cloned().expect("the kit stays enabled");
    assert!(crate::library_builtin::is_builtin_link(&link.path), "not made a file path: {}", link.path);
    assert_eq!(kit_entry(&mut t)["updates"], 0);
    ex(&mut t, "library.place", json!({"library": KIT, "component": "Card"}));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn naming_the_kit_without_copying_anything_leaves_the_file_alone() {
    let mut s = Session::new();
    // A frame waiting for a library component the kit doesn't have, so relink reads the kit.
    let frame = id_of(&ex(&mut s, "node.create", json!({"type": "frame", "width": 10, "height": 10}))["id"]).unwrap();
    s.doc_mut().unwrap().node_mut(frame).unwrap().plugin_data.insert(figcraft_doc::FIGMA_MAIN_KEY.into(), "not-in-the-kit".into());
    let before = s.doc().unwrap().clone();
    ex(&mut s, "library.acceptUpdates", json!({"ids": [KIT]}));
    let out = ex(&mut s, "library.relink", json!({"library": KIT}));
    assert_eq!((out["linked"].as_u64(), out["unlinked"].as_u64()), (Some(0), Some(1)), "{out}");
    assert_eq!(s.doc().unwrap(), &before, "the kit is enabled only when something of it is copied in");
}
