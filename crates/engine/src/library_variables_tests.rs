//! Library variables: publishing collections (hidden variables, versions), binding, aliasing and
//! explicit modes from a library, read-only copies, updates, components that bind variables, and
//! files that bring copies along.

use figcraft_doc::*;
use serde_json::{Value, json};

use crate::Session;
use crate::library::*;
use crate::params::id_of;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    match s.execute(cmd, &p) {
        Ok(v) => v,
        Err(e) => panic!("{cmd} {p}: {e}"),
    }
}

fn idv(v: &Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

fn fill(s: &Session, id: NodeId) -> String {
    s.doc().unwrap().node(id).unwrap().fills.first().and_then(|p| p.solid_color()).map(|c| c.to_hex()).unwrap_or_default()
}

fn healthy(s: &Session) {
    let doc = s.doc().unwrap();
    assert!(doc.validate().is_empty(), "{:?}", doc.validate());
}

/// A scratch directory for one test.
fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("figcraft-libvars-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn path_str(p: &std::path::Path) -> String {
    p.to_string_lossy().into_owned()
}

/// A library file's variables: "Theme" (Light/Dark) with `primary` (blue/white), `radius` (4),
/// `accent` aliasing `base` (hidden from publishing), and a private "_Scratch" collection.
fn theme(s: &mut Session) {
    ex(s, "variable.createCollection", json!({"name": "Theme", "modes": ["Light", "Dark"]}));
    ex(s, "variable.create", json!({"collection": "Theme", "name": "primary", "type": "color", "values": {"Light": "#0000ff", "Dark": "#ffffff"}}));
    ex(s, "variable.create", json!({"collection": "Theme", "name": "radius", "type": "number", "value": 4}));
    ex(s, "variable.create", json!({"collection": "Theme", "name": "base", "type": "color", "value": "#00ff00"}));
    ex(s, "variable.update", json!({"variable": "base", "hiddenFromPublishing": true}));
    ex(s, "variable.create", json!({"collection": "Theme", "name": "accent", "type": "color", "value": "#000000"}));
    ex(s, "variable.set", json!({"variable": "accent", "value": {"alias": "base"}}));
    ex(s, "variable.createCollection", json!({"name": "_Scratch"}));
    ex(s, "variable.create", json!({"collection": "_Scratch", "name": "tmp", "type": "number", "value": 1}));
}

/// Publish the active document and save it to `path`; returns the library id.
fn publish_to(s: &mut Session, path: &str) -> String {
    let r = ex(s, "library.publish", json!({}));
    ex(s, "file.saveAs", json!({"path": path}));
    r["id"].as_str().unwrap().to_string()
}

fn republish(lib: &mut Session) {
    ex(lib, "library.publish", json!({}));
    ex(lib, "file.save", json!({}));
}

/// The local copy of library variable `name`.
fn copy_of(s: &Session, name: &str) -> Variable {
    let doc = s.doc().unwrap();
    doc.variables.variables.iter().find(|v| v.name == name && is_remote_variable(doc, &v.id)).cloned().unwrap()
}

#[test]
fn publishing_collections_hides_and_versions_variables() {
    let mut s = Session::new();
    theme(&mut s);
    let r = ex(&mut s, "library.publish", json!({}));
    assert_eq!((r["collections"].as_u64(), r["variables"].as_u64()), (Some(1), Some(3)), "{r}");
    let lib = s.doc().unwrap().published.clone().unwrap();
    let m = &lib.manifest;
    let var = |name: &str| m.variables.iter().find(|v| v.name == name).cloned();
    assert!(m.collections.iter().all(|c| c.name != "_Scratch"), "names starting with _ stay private");
    assert!(var("primary").is_some_and(|v| v.published && v.version == 1 && v.kind == "color"));
    // A variable hidden from publishing stays out of the offer, but comes along for the alias.
    assert!(var("base").is_some_and(|v| !v.published));
    assert!(var("tmp").is_none());
    assert_eq!(lib.doc.variables.variables.len(), 4);
    // Saved and read back, the manifest and snapshot are the same.
    let bytes = figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
    let read = figcraft_format::read_library(std::io::Cursor::new(&bytes)).unwrap().unwrap();
    assert_eq!(read.manifest, *m);
    assert_eq!(read.doc.variables, lib.doc.variables);

    // Nothing changed: refused. A change bumps only the variable it touches.
    assert!(s.execute("library.publish", &json!({})).unwrap_err().to_string().contains("no changes"));
    ex(&mut s, "variable.set", json!({"variable": "radius", "value": 8}));
    assert_eq!(ex(&mut s, "library.publish", json!({}))["version"], 2);
    let m = s.doc().unwrap().published.clone().unwrap().manifest.clone();
    let version = |name: &str| m.variables.iter().find(|v| v.name == name).map(|v| v.version);
    assert_eq!((version("radius"), version("primary")), (Some(2), Some(1)));
    assert_eq!(m.collections.first().map(|c| c.version), Some(1), "the collection itself didn't change");
    // A new mode changes the collection.
    ex(&mut s, "variable.addMode", json!({"collection": "Theme", "name": "Dim"}));
    ex(&mut s, "library.publish", json!({}));
    let m = s.doc().unwrap().published.clone().unwrap().manifest.clone();
    assert_eq!(m.collections.first().map(|c| c.version), Some(3));
    // Hiding a published variable is a change; collections can be included and excluded by name.
    ex(&mut s, "variable.update", json!({"variable": "radius", "hiddenFromPublishing": true}));
    let r = ex(&mut s, "library.publish", json!({}));
    assert_eq!(r["variables"], 2);
    let r = ex(&mut s, "library.publish", json!({"include": ["_Scratch"], "exclude": ["Theme"]}));
    assert_eq!((r["collections"].as_u64(), r["variables"].as_u64()), (Some(1), Some(1)));
    ex(&mut s, "library.publish", json!({"include": ["Theme", "_Scratch"]}));
    let r = ex(&mut s, "library.publish", json!({"exclude": ["_Scratch"]}));
    assert_eq!(r["collections"], 1, "the default follows the last publish");
    let list = ex(&mut s, "library.list", json!({"assets": true}));
    assert_eq!(list["publishable"]["collections"].as_array().map(Vec::len), Some(2), "{list}");
    // Variables alone can be published; nothing at all can't.
    let mut empty = Session::new();
    assert!(empty.execute("library.publish", &json!({})).is_err());
}

/// `bind_alias_mode_read_only_and_updates`: every edit of a copy's variable or collection is refused.
fn assert_copies_read_only(s: &mut Session, local: &str) {
    let coll = copy_of(s, "primary").collection;
    for (cmd, p) in [
        ("variable.set", json!({"variable": local, "value": "#ff0000"})),
        ("variable.update", json!({"variable": local, "name": "mine"})),
        ("variable.delete", json!({"variable": local})),
        ("variable.duplicate", json!({"variable": local})),
        ("variable.create", json!({"collection": coll, "name": "extra", "type": "number", "value": 1})),
        ("variable.addMode", json!({"collection": coll, "name": "Mine"})),
        ("variable.renameMode", json!({"collection": coll, "mode": "Dark", "name": "Night"})),
        ("variable.renameCollection", json!({"collection": coll, "name": "Mine"})),
        ("variable.deleteCollection", json!({"collection": coll})),
    ] {
        let e = s.execute(cmd, &p).unwrap_err();
        assert!(e.to_string().contains("can't be edited"), "{cmd}: {e}");
    }
}

/// `bind_alias_mode_read_only_and_updates`: saved and reopened, the file renders without the library.
fn reopened_without_library(s: &mut Session, d: &std::path::Path, lib_path: &str, lid: &str, outer: NodeId) {
    // Saved and reopened, the copies, records and bindings stay; the file renders without the library.
    let user_path = path_str(&d.join("app.figcraft"));
    ex(s, "file.saveAs", json!({"path": user_path}));
    std::fs::remove_file(lib_path).unwrap();
    let mut t = Session::empty();
    ex(&mut t, "file.open", json!({"path": user_path}));
    assert_eq!(t.doc().unwrap().libraries, s.doc().unwrap().libraries);
    assert_eq!(fill(&t, outer), "FF0000");
    assert!(t.execute("library.bindVariable", &json!({"library": lid, "variable": "primary", "field": "fill", "ids": [outer]})).is_err());
}

/// `bind_alias_mode_read_only_and_updates`: the library changes its variables; the copies, bindings and alias follow.
fn library_update_follows(s: &mut Session, lib: &mut Session, local: &str, [inner, outer]: [NodeId; 2]) {
    let modes = Default::default();
    // The library changes its variables and publishes again.
    ex(lib, "variable.set", json!({"variable": "primary", "mode": "Light", "value": "#ff0000"}));
    ex(lib, "variable.set", json!({"variable": "primary", "mode": "Dark", "value": "#222222"}));
    ex(lib, "variable.set", json!({"variable": "base", "value": "#00ffff"}));
    ex(lib, "variable.renameMode", json!({"collection": "Theme", "mode": "Dark", "name": "Night"}));
    republish(lib);
    let u = ex(s, "library.updates", json!({}));
    assert_eq!(u["count"], 3, "primary, base and the collection: {u}");
    assert_eq!(u["libraries"][0]["variables"].as_array().map(Vec::len), Some(2));
    let r = ex(s, "library.acceptUpdates", json!({}));
    assert_eq!((r["variables"].as_u64(), r["collections"].as_u64()), (Some(2), Some(1)), "{r}");
    // Same copies (same ids), new values: the bound layers and the alias follow.
    assert_eq!(copy_of(s, "primary").id, local);
    assert_eq!((fill(s, inner), fill(s, outer)), ("222222".into(), "FF0000".into()));
    assert!(
        matches!(s.doc().unwrap().variables.resolve(&s.doc().unwrap().variables.get("brand").unwrap().id, &modes), Some(VariableValue::Color(c)) if c.to_hex() == "00FFFF")
    );
    assert_eq!(s.doc().unwrap().variables.collections[0].modes[1].name, "Night");
    assert_eq!(ex(s, "library.updates", json!({}))["count"], 0);
    // Undo takes the update back.
    ex(s, "edit.undo", json!({}));
    assert_eq!(fill(s, outer), "0000FF");
    ex(s, "edit.redo", json!({}));
    healthy(s);
}

#[test]
fn sorting_collections_leaves_library_copies_in_place() {
    let d = dir("sortcolls");
    let lib_path = path_str(&d.join("theme.figcraft"));
    let mut lib = Session::new();
    theme(&mut lib);
    let lid = publish_to(&mut lib, &lib_path);

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": lib_path}));
    ex(&mut s, "variable.createCollection", json!({"name": "b"}));
    let rect = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 20, "height": 20})));
    ex(&mut s, "library.bindVariable", json!({"library": lid, "variable": "primary", "field": "fill", "ids": [rect]}));
    ex(&mut s, "variable.createCollection", json!({"name": "a"}));
    let names = |s: &Session| s.doc().unwrap().variables.collections.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
    let copy_at = names(&s).iter().position(|n| n == "Theme").unwrap();
    ex(&mut s, "variable.sortCollections", json!({}));
    let after = names(&s);
    assert_eq!(after.iter().position(|n| n == "Theme"), Some(copy_at), "the library copy keeps its place: {after:?}");
    let own: Vec<_> = local_collections(s.doc().unwrap()).map(|c| c.name.clone()).collect();
    assert_eq!(own, ["a", "b"]);
    healthy(&s);
}

#[test]
fn a_library_copy_is_not_moved_among_the_files_collections() {
    let d = dir("movecolls");
    let lib_path = path_str(&d.join("theme.figcraft"));
    let mut lib = Session::new();
    theme(&mut lib);
    let lid = publish_to(&mut lib, &lib_path);

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": lib_path}));
    ex(&mut s, "variable.createCollection", json!({"name": "a"}));
    let rect = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 20, "height": 20})));
    ex(&mut s, "library.bindVariable", json!({"library": lid, "variable": "primary", "field": "fill", "ids": [rect]}));
    ex(&mut s, "variable.createCollection", json!({"name": "b"}));
    assert!(s.execute("variable.moveCollection", &json!({"collection": "Theme", "before": "a"})).is_err());
    assert!(s.execute("variable.moveCollection", &json!({"collection": "b", "before": "Theme"})).is_err());
    let names = |s: &Session| s.doc().unwrap().variables.collections.iter().map(|c| c.name.clone()).collect::<Vec<_>>();
    let copy_at = names(&s).iter().position(|n| n == "Theme");
    ex(&mut s, "variable.moveCollection", json!({"collection": "b", "before": "a"}));
    let own: Vec<_> = local_collections(s.doc().unwrap()).map(|c| c.name.clone()).collect();
    assert_eq!(own, ["b", "a"]);
    assert_eq!(names(&s).iter().position(|n| n == "Theme"), copy_at, "the copy keeps its place: {:?}", names(&s));
    healthy(&s);
}

#[test]
fn bind_alias_mode_read_only_and_updates() {
    let d = dir("flow");
    let lib_path = path_str(&d.join("theme.figcraft"));
    let mut lib = Session::new();
    theme(&mut lib);
    let lid = publish_to(&mut lib, &lib_path);

    let mut s = Session::new();
    let added = ex(&mut s, "library.add", json!({"path": lib_path}));
    assert_eq!(added["variables"].as_array().map(Vec::len), Some(3), "{added}");
    assert_eq!(added["collections"][0]["modes"].as_array().map(Vec::len), Some(2));
    let frame = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 200})));
    let inner = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": frame})));
    let outer = idv(&ex(&mut s, "shape.rectangle", json!({"x": 300, "y": 0, "width": 20, "height": 20})));

    // Binding copies the variable in (linked, read-only) and the layers take its value.
    let r = ex(&mut s, "library.bindVariable", json!({"library": lid, "variable": "primary", "field": "fill", "ids": [inner, outer]}));
    let local = r["variable"].as_str().unwrap().to_string();
    assert_eq!((fill(&s, inner), fill(&s, outer)), ("0000FF".into(), "0000FF".into()));
    ex(&mut s, "library.bindVariable", json!({"library": lid, "variable": "radius", "field": "cornerRadius", "ids": [outer]}));
    // Undo and redo (as commands, like the menus) take a copy back and bring it again.
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc().unwrap().variables.variables.len(), 1);
    ex(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc().unwrap().variables.variables.len(), 2);
    {
        let doc = s.doc().unwrap();
        assert!(is_remote_variable(doc, &local));
        assert_eq!(doc.variables.collections.len(), 1, "one copy of the collection for both");
        assert!(local_collections(doc).next().is_none(), "library copies aren't local collections");
        assert!(publishable(doc).collections.is_empty());
    }
    // Binding again reuses the copy; hidden or unknown variables can't be bound.
    ex(&mut s, "library.bindVariable", json!({"library": lid, "variable": "primary", "field": "fill", "ids": [outer]}));
    assert_eq!(s.doc().unwrap().variables.variables.len(), 2);
    for v in ["base", "tmp", "nope"] {
        assert!(s.execute("library.bindVariable", &json!({"library": lid, "variable": v, "field": "fill", "ids": [outer]})).is_err(), "{v}");
    }

    // Explicit mode: the frame shows the library collection's Dark mode.
    let r = ex(&mut s, "library.setVariableMode", json!({"library": lid, "collection": "Theme", "mode": "Dark", "ids": [frame]}));
    assert_eq!(r["collection"].as_str(), Some(s.doc().unwrap().variables.collections[0].id.as_str()));
    assert_eq!((fill(&s, inner), fill(&s, outer)), ("FFFFFF".into(), "0000FF".into()));
    assert!(s.execute("library.setVariableMode", &json!({"library": lid, "collection": "Theme", "mode": "Nope"})).is_err());
    assert!(s.execute("library.setVariableMode", &json!({"library": lid, "collection": "_Scratch", "mode": "Mode 1"})).is_err());

    // A local variable aliases a library one (copied in with the hidden variable it aliases).
    ex(&mut s, "variable.createCollection", json!({"name": "App"}));
    ex(&mut s, "variable.create", json!({"collection": "App", "name": "brand", "type": "color", "value": "#123456"}));
    ex(&mut s, "variable.create", json!({"collection": "App", "name": "gap", "type": "number", "value": 2}));
    ex(&mut s, "library.aliasVariable", json!({"library": lid, "alias": "accent", "variable": "brand"}));
    let modes = Default::default();
    assert!(
        matches!(s.doc().unwrap().variables.resolve(&s.doc().unwrap().variables.get("brand").unwrap().id, &modes), Some(VariableValue::Color(c)) if c.to_hex() == "00FF00")
    );
    assert!(s.execute("library.aliasVariable", &json!({"library": lid, "alias": "primary", "variable": "gap"})).is_err(), "types differ");
    assert!(s.execute("library.aliasVariable", &json!({"library": lid, "alias": "primary", "variable": local})).is_err(), "copies are read-only");

    // The copies are read-only.
    assert_copies_read_only(&mut s, &local);
    // Local edits still work.
    ex(&mut s, "variable.set", json!({"variable": "gap", "value": 3}));
    healthy(&s);

    library_update_follows(&mut s, &mut lib, &local, [inner, outer]);

    reopened_without_library(&mut s, &d, &lib_path, &lid, outer);

    // Removing the library keeps the copies in use and drops the rest.
    ex(&mut s, "variable.bind", json!({"ids": [outer], "field": "cornerRadius", "variable": null}));
    ex(&mut s, "library.remove", json!({"id": lid}));
    let doc = s.doc().unwrap();
    let names: Vec<&str> = doc.variables.variables.iter().filter(|v| is_remote_variable(doc, &v.id)).map(|v| v.name.as_str()).collect();
    assert_eq!(names.len(), 3, "primary (bound), accent and base (aliased): {names:?}");
    assert!(!names.contains(&"radius"));
    assert_eq!(doc.libraries.collections.len(), 1);
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

/// A library's colour calculations come in reading this file's copies of their operands (the
/// library's ids mean nothing here), keep following the library's updates, and keep the copies they
/// read when the library is removed.
#[test]
fn library_colour_calculations_read_the_copies() {
    let d = dir("calc");
    let lib_path = path_str(&d.join("theme.figcraft"));
    let mut lib = Session::new();
    theme(&mut lib);
    ex(
        &mut lib,
        "variable.create",
        json!({"collection": "Theme", "name": "hover", "type": "color", "value": {"alpha": {"variable": "base", "opacity": 0.5}}}),
    );
    let tint = json!({"mix": {"from": {"variable": "primary"}, "to": {"literal": "#ffffff"}, "t": 0.5}});
    ex(&mut lib, "variable.create", json!({"collection": "Theme", "name": "tint", "type": "color", "value": tint}));
    let lid = publish_to(&mut lib, &lib_path);
    let lib_ids: Vec<String> = lib.doc().unwrap().variables.variables.iter().map(|v| v.id.clone()).collect();

    let mut s = Session::new();
    // Local variables first, so the copies get ids the library's don't share.
    ex(&mut s, "variable.createCollection", json!({"name": "App"}));
    for name in ["one", "two", "three", "four", "five", "six", "seven"] {
        ex(&mut s, "variable.create", json!({"collection": "App", "name": name, "type": "number", "value": 1}));
    }
    ex(&mut s, "library.add", json!({"path": lib_path}));
    let a = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})));
    let b = idv(&ex(&mut s, "shape.rectangle", json!({"x": 20, "y": 0, "width": 10, "height": 10})));
    ex(&mut s, "library.bindVariable", json!({"library": lid, "variable": "hover", "field": "fill", "ids": [a]}));
    ex(&mut s, "library.bindVariable", json!({"library": lid, "variable": "tint", "field": "fill", "ids": [b]}));
    let shown = |s: &Session, id: NodeId| Some(crate::paint_tests::fill(s, id).to_css_hex());
    assert_eq!((shown(&s, a), shown(&s, b)), (Some("#00FF0080".into()), Some("#8080FF".into())));
    let (base, primary) = (copy_of(&s, "base").id, copy_of(&s, "primary").id);
    assert!(!lib_ids.contains(&base) && !lib_ids.contains(&primary), "copies have ids of their own");
    let reads = |name: &str| copy_of(&s, name).values.values().flat_map(|v| v.references().into_iter().cloned()).collect::<Vec<_>>();
    assert_eq!(reads("hover"), [base.clone(), base]);
    assert_eq!(reads("tint"), [primary.clone(), primary.clone()]);

    ex(&mut lib, "variable.set", json!({"variable": "base", "value": "#ff0000"}));
    ex(&mut lib, "variable.set", json!({"variable": "primary", "mode": "Light", "value": "#000000"}));
    republish(&mut lib);
    ex(&mut s, "library.acceptUpdates", json!({}));
    assert_eq!((shown(&s, a), shown(&s, b)), (Some("#FF000080".into()), Some("#808080".into())));

    // A local calculation is the only reader of `primary` once the layers let go of the library.
    ex(
        &mut s,
        "variable.create",
        json!({"collection": "App", "name": "wash", "type": "color", "value": {"mix": {"from": {"variable": primary}, "to": {"literal": "#ffffff"}, "t": 0.5}}}),
    );
    ex(&mut s, "variable.bind", json!({"ids": [a, b], "field": "fill", "variable": null}));
    ex(&mut s, "library.remove", json!({"id": lid}));
    let doc = s.doc().unwrap();
    assert!(doc.variables.get_by_id(&primary).is_some(), "the copy a local calculation reads stays");
    let wash = doc.variables.get("wash").unwrap();
    let Some(VariableValue::Color(c)) = doc.variables.resolve(&wash.id, &Default::default()) else { panic!("wash resolves to a colour") };
    assert_eq!(c.to_rgba8(), [128, 128, 128, 255]);
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn library_components_keep_their_variable_bindings() {
    let d = dir("components");
    let lib_path = path_str(&d.join("kit.figcraft"));
    let mut lib = Session::new();
    theme(&mut lib);
    let f = idv(&ex(&mut lib, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 40, "name": "Chip"})));
    ex(&mut lib, "variable.bind", json!({"ids": [f], "field": "fill", "variable": "primary"}));
    ex(&mut lib, "variable.bind", json!({"ids": [f], "field": "cornerRadius", "variable": "tmp"}));
    ex(&mut lib, "variable.setMode", json!({"ids": [f], "collection": "Theme", "mode": "Dark"}));
    let chip = idv(&ex(&mut lib, "component.create", json!({"ids": [f]})));
    let lid = publish_to(&mut lib, &lib_path);
    // The private collection's variable comes along (not offered) for the component.
    let m = lib.doc().unwrap().published.clone().unwrap().manifest.clone();
    assert!(m.variables.iter().any(|v| v.name == "tmp" && !v.published));

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": lib_path}));
    let inst = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Chip", "x": 0, "y": 0})));
    assert_eq!(fill(&s, inst), "FFFFFF", "the component's own mode comes along");
    {
        let doc = s.doc().unwrap();
        let node = doc.node(inst).unwrap();
        let bound = node.bound.get("fill").unwrap();
        assert!(is_remote_variable(doc, bound), "bound to the copy, not to a variable of the file");
        assert!(node.var_modes.keys().all(|c| is_remote_collection(doc, c)));
        assert_eq!(doc.libraries.variables.len(), 2);
    }
    // A value of a mode the component doesn't show: only the variable changes.
    ex(&mut lib, "variable.set", json!({"variable": "primary", "mode": "Light", "value": "#444444"}));
    republish(&mut lib);
    let version = |lib: &Session| lib.doc().unwrap().published.as_ref().and_then(|p| p.manifest.component(chip)).map(|a| a.version);
    assert_eq!(version(&lib), Some(1), "the component didn't change");
    assert_eq!(ex(&mut s, "library.updates", json!({}))["count"], 1);
    ex(&mut s, "library.acceptUpdates", json!({}));
    assert_eq!(fill(&s, inst), "FFFFFF");
    let light = copy_of(&s, "primary").values.values().next().cloned();
    assert!(matches!(light, Some(VariableValue::Color(c)) if c.to_hex() == "444444"));
    // The value it shows: the component (its resolved fill) and the variable update, the instance follows.
    ex(&mut lib, "variable.set", json!({"variable": "primary", "mode": "Dark", "value": "#333333"}));
    republish(&mut lib);
    assert_eq!(version(&lib), Some(3));
    assert_eq!(ex(&mut s, "library.updates", json!({}))["count"], 2);
    ex(&mut s, "library.acceptUpdates", json!({}));
    assert_eq!(fill(&s, inst), "333333");
    healthy(&s);

    // Another file importing these pages brings the copies and their records along.
    let user_path = path_str(&d.join("user.figcraft"));
    ex(&mut s, "file.saveAs", json!({"path": user_path}));
    let mut t = Session::new();
    ex(&mut t, "file.import", json!({"path": user_path}));
    let doc = t.doc().unwrap();
    assert_eq!(doc.libraries.variables.len(), 2);
    assert_eq!(doc.libraries.collections.len(), 2);
    assert!(local_collections(doc).next().is_none());
    healthy(&t);
    let _ = std::fs::remove_dir_all(&d);
}

/// A library update rewrites the store copies under the same local ids: layers that remain keep
/// the tokens they already had locally (a plugin holding (id, guid) keeps seeing the same layer,
/// updated), a layer added in the library mints a fresh local token, and a deleted layer's token
/// is not resurrected on any layer.
#[test]
fn library_updates_keep_store_layer_tokens() {
    let d = dir("guids");
    let lib_path = path_str(&d.join("kit.figcraft"));
    let mut lib = Session::new();
    theme(&mut lib);
    let f = idv(&ex(&mut lib, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 40, "name": "Chip"})));
    let body = idv(&ex(&mut lib, "node.create", json!({"type": "rectangle", "parent": f, "name": "Body", "width": 50, "height": 20})));
    let dot = idv(&ex(&mut lib, "node.create", json!({"type": "rectangle", "parent": f, "name": "Dot", "x": 60, "width": 10, "height": 10})));
    ex(&mut lib, "variable.bind", json!({"ids": [body], "field": "fill", "variable": "primary"}));
    ex(&mut lib, "variable.setMode", json!({"ids": [f], "collection": "Theme", "mode": "Dark"}));
    let chip = idv(&ex(&mut lib, "component.create", json!({"ids": [f]})));
    let lid = publish_to(&mut lib, &lib_path);

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": lib_path}));
    let inst = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Chip", "x": 0, "y": 0})));
    // (local id → guid) for a subtree, the store copy's and the instance's alike.
    let tokens_of = |s: &Session, root: NodeId| {
        let doc = s.doc().unwrap();
        doc.subtree(root).into_iter().map(|id| (id, doc.node(id).unwrap().guid)).collect::<std::collections::BTreeMap<_, _>>()
    };
    let store_root = |s: &Session| s.doc().unwrap().libraries.components.iter().find(|r| r.key == chip).unwrap().root;
    let before = tokens_of(&s, store_root(&s));
    let inst_before = tokens_of(&s, inst);
    let dot_local = before.keys().find(|id| s.doc().unwrap().node(**id).unwrap().name == "Dot").copied().unwrap();
    let dot_guid = before[&dot_local];
    assert!(before.values().all(|g| !g.is_zero()), "store layers carry tokens: {before:?}");

    // The library changes: Body renamed, Dot deleted, a layer added to the main.
    ex(&mut lib, "node.set", json!({"ids": [body], "props": {"name": "Body v2"}}));
    ex(&mut lib, "edit.delete", json!({"ids": [dot]}));
    idv(&ex(&mut lib, "node.create", json!({"type": "rectangle", "parent": chip, "name": "Added", "x": 80, "width": 10, "height": 10})));
    republish(&mut lib);
    ex(&mut s, "library.acceptUpdates", json!({}));

    let after = tokens_of(&s, store_root(&s));
    // Surviving store layers: same local ids, same tokens as before the refresh.
    for (id, g) in &before {
        if *id == dot_local {
            continue;
        }
        assert_eq!(after.get(id), Some(g), "store layer {id} keeps its token across the refresh");
    }
    assert!(!after.contains_key(&dot_local), "the deleted layer's local id is gone");
    assert!(!after.values().any(|g| *g == dot_guid), "the deleted layer's token does not resurrect");
    // The added layer is here with a fresh token of its own: nonzero, and none of the old ones.
    let added_local = after.keys().find(|id| s.doc().unwrap().node(**id).unwrap().name == "Added").copied().unwrap();
    let added_guid = after[&added_local];
    assert!(!added_guid.is_zero() && !before.values().any(|g| *g == added_guid), "the new layer minted locally: {added_guid:?}");
    // The instance's surviving layers keep their tokens too (sync pinning, unchanged).
    let inst_after = tokens_of(&s, inst);
    for (id, g) in &inst_before {
        if let Some(now) = inst_after.get(id) {
            assert_eq!(now, g, "instance layer {id} keeps its token");
        }
    }
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

/// Generation matters, per layer: when the upstream layer is recreated (its token changes) the
/// refresh does not pin the old local token — the local layer (same reused id) starts a new one —
/// while layers whose upstream generation held keep theirs.
#[test]
fn library_update_renews_token_when_upstream_generation_changes() {
    let d = dir("guidgen");
    let lib_path = path_str(&d.join("kit.figcraft"));
    let mut lib = Session::new();
    theme(&mut lib);
    let f = idv(&ex(&mut lib, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 40, "name": "Chip"})));
    let body = idv(&ex(&mut lib, "node.create", json!({"type": "rectangle", "parent": f, "name": "Body", "width": 50, "height": 20})));
    ex(&mut lib, "variable.bind", json!({"ids": [body], "field": "fill", "variable": "primary"}));
    ex(&mut lib, "variable.setMode", json!({"ids": [f], "collection": "Theme", "mode": "Dark"}));
    let chip = idv(&ex(&mut lib, "component.create", json!({"ids": [f]})));
    let lid = publish_to(&mut lib, &lib_path);

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": lib_path}));
    idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Chip", "x": 0, "y": 0})));
    let local_layers = |s: &Session| {
        let doc = s.doc().unwrap();
        let root = doc.libraries.components.iter().find(|r| r.key == chip).unwrap().root;
        doc.subtree(root).into_iter().map(|id| (doc.node(id).unwrap().name.clone(), id, doc.node(id).unwrap().guid)).collect::<Vec<_>>()
    };
    let before = local_layers(&s);
    let body_before = before.iter().find(|(n, _, _)| n == "Body").unwrap();
    let chip_before = before.iter().find(|(n, _, _)| n == "Chip").unwrap();

    // Upstream: Body is recreated (new token for the same library id, set directly) with the
    // design otherwise untouched; the Chip frame itself is untouched. The token change alone
    // must count as a new asset version (an update is offered) even though nothing drawn moved.
    lib.doc_mut().unwrap().node_mut(body).unwrap().guid = NodeGuid::fresh();
    republish(&mut lib);
    assert_eq!(ex(&mut s, "library.updates", json!({}))["count"], 1, "generation change alone is an update");
    ex(&mut s, "library.acceptUpdates", json!({}));

    let after = local_layers(&s);
    let body_after = after.iter().find(|(n, _, _)| n == "Body").expect("layer placed");
    assert_eq!(body_after.1, body_before.1, "the local id is reused…");
    assert_ne!(body_after.2, body_before.2, "…but the upstream generation changed, so the token renews");
    assert!(!body_after.2.is_zero());
    let chip_after = after.iter().find(|(n, _, _)| n == "Chip").unwrap();
    assert_eq!(chip_after.2, chip_before.2, "an untouched upstream layer keeps its generation (and token)");
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

/// The colour of the first paint of region 0 of vector `id`, as hex.
fn region_fill(s: &Session, id: NodeId) -> String {
    match &s.doc().unwrap().node(id).unwrap().kind {
        NodeKind::Vector { network } => network.regions[0].fills.as_ref().and_then(|f| f.first()).and_then(|p| p.solid_color()).map(|c| c.to_hex()),
        k => panic!("{k:?}"),
    }
    .unwrap_or_default()
}

#[test]
fn library_components_keep_a_variable_only_a_vector_region_binds() {
    let d = dir("region-binding");
    let lib_path = path_str(&d.join("kit.figcraft"));
    let mut lib = Session::new();
    theme(&mut lib);
    let v = idv(&ex(&mut lib, "vector.create", json!({"points": [[0, 0], [40, 0], [40, 40]], "closed": true, "name": "Mark"})));
    let primary = lib.doc().unwrap().variables.get("primary").unwrap().id.clone();
    if let NodeKind::Vector { network } = &mut lib.doc_mut().unwrap().get_mut(v).unwrap().kind {
        let region = &mut network.regions[0];
        region.fills = Some(vec![figcraft_color::Paint::solid(figcraft_color::Color::BLACK)]);
        region.bound.insert("fills/0/color".into(), primary);
    }
    let f = idv(&ex(&mut lib, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 40, "name": "Badge"})));
    ex(&mut lib, "node.reparent", json!({"ids": [v], "parent": f}));
    ex(&mut lib, "component.create", json!({"ids": [f]}));
    assert_eq!(region_fill(&lib, v), "0000FF");
    let lid = publish_to(&mut lib, &lib_path);
    let m = lib.doc().unwrap().published.clone().unwrap().manifest.clone();
    assert!(m.variables.iter().any(|x| x.name == "primary"), "the region's variable is published with the component");

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": lib_path}));
    let inst = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Badge", "x": 0, "y": 0})));
    let mark = s.doc().unwrap().node(inst).unwrap().children[0];
    {
        let doc = s.doc().unwrap();
        let NodeKind::Vector { network } = &doc.node(mark).unwrap().kind else { panic!() };
        let var = network.regions[0].bound.get("fills/0/color").expect("the region stays bound");
        assert!(is_remote_variable(doc, var), "bound to the library copy");
    }
    assert_eq!(region_fill(&s, mark), "0000FF");
    // The library's new value reaches the region.
    ex(&mut lib, "variable.set", json!({"variable": "primary", "mode": "Light", "value": "#444444"}));
    republish(&mut lib);
    ex(&mut s, "library.acceptUpdates", json!({}));
    assert_eq!(region_fill(&s, mark), "444444");
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_file_bringing_older_copies_of_the_same_library_variables_shares_them() {
    let d = dir("older-copies");
    let lib_path = path_str(&d.join("kit.figcraft"));
    let mut lib = Session::new();
    theme(&mut lib);
    let lid = publish_to(&mut lib, &lib_path);
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": lib_path}));
    let r = idv(&ex(&mut s, "shape.rectangle", json!({"width": 10, "height": 10, "name": "Swatch"})));
    ex(&mut s, "library.bindVariable", json!({"library": lid, "variable": "primary", "field": "fill", "ids": [r]}));
    let old_path = path_str(&d.join("old.figcraft"));
    ex(&mut s, "file.saveAs", json!({"path": old_path}));
    // The copies take an update; the saved file keeps the older ones under the same ids.
    ex(&mut lib, "variable.set", json!({"variable": "primary", "mode": "Light", "value": "#444444"}));
    republish(&mut lib);
    ex(&mut s, "library.acceptUpdates", json!({}));
    let before = s.doc().unwrap().clone();
    ex(&mut s, "file.import", json!({"path": old_path}));
    let doc = s.doc().unwrap();
    assert_eq!((&doc.variables, &doc.libraries.variables), (&before.variables, &before.libraries.variables), "shared by id, as before");
    let swatches: Vec<&Node> = doc.nodes().filter(|n| n.name == "Swatch").collect();
    assert_eq!(swatches.len(), 2);
    assert!(swatches.iter().all(|n| n.bound.get("fill") == Some(&copy_of(&s, "primary").id)));
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn library_variable_commands_fail_cleanly() {
    let mut s = Session::new();
    for cmd in ["library.importVariable", "library.bindVariable", "library.aliasVariable", "library.setVariableMode"] {
        for p in [json!({}), json!({"library": 1}), json!({"library": "x", "variable": [], "alias": null, "collection": {}, "mode": 3})] {
            assert!(s.execute(cmd, &p).is_err(), "{cmd} {p}");
        }
    }
    assert!(s.doc().unwrap().libraries.is_empty());
}

#[test]
fn library_style_bindings_ignore_unrelated_local_variables() {
    let d = dir("style-bound");
    let path = path_str(&d.join("lib.figcraft"));
    let mut lib = Session::new();
    ex(&mut lib, "variable.createCollection", json!({"name": "Tokens"}));
    let var = ex(&mut lib, "variable.create", json!({"collection": "Tokens", "name": "Brand", "type": "color", "value": "#0000ff"}))["id"].clone();
    let style = ex(&mut lib, "style.create", json!({"type": "paint", "name": "Brand", "value": "#0000ff"}))["id"].clone();
    ex(&mut lib, "style.bind", json!({"style": style, "field": "fill", "variable": var}));
    let lid = publish_to(&mut lib, &path);

    let mut s = Session::new();
    ex(&mut s, "variable.createCollection", json!({"name": "Local"}));
    let local = ex(&mut s, "variable.create", json!({"collection": "Local", "name": "Unrelated", "type": "color", "value": "#ff0000"}))["id"].clone();
    assert_eq!(local, var, "the ids must collide for this test");
    let r = idv(&ex(&mut s, "shape.rectangle", json!({"width": 40, "height": 40})));
    ex(&mut s, "library.add", json!({"path": path}));
    ex(&mut s, "library.applyStyle", json!({"library": lid, "style": "Brand", "id": r}));
    assert_eq!(fill(&s, r), "0000FF");
    healthy(&s);

    // An updated style follows the library's variable, not the local one.
    ex(&mut lib, "variable.set", json!({"variable": "Brand", "value": "#00ffff"}));
    republish(&mut lib);
    ex(&mut s, "library.acceptUpdates", json!({}));
    assert_eq!(fill(&s, r), "00FFFF");
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_style_binds_a_library_variable_through_a_copy() {
    let d = dir("style-bind-lib");
    let path = path_str(&d.join("theme.figcraft"));
    let mut lib = Session::new();
    theme(&mut lib);
    let lid = publish_to(&mut lib, &path);

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let frame = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100})));
    let r = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": frame})));
    ex(&mut s, "style.create", json!({"type": "paint", "name": "Brand", "value": "#123456"}));
    ex(&mut s, "style.apply", json!({"style": "Brand", "ids": [r]}));
    // Unknown, hidden or mistyped variables, or a missing library, change nothing.
    for p in [
        json!({"style": "Brand", "field": "fill", "library": lid, "variable": "base"}),
        json!({"style": "Brand", "field": "fill", "library": lid, "variable": "nope"}),
        json!({"style": "Brand", "field": "fill", "library": lid, "variable": "radius"}),
        json!({"style": "Brand", "field": "fill", "library": "nope", "variable": "primary"}),
        json!({"style": "Brand", "field": "fill", "library": lid}),
    ] {
        assert!(s.execute("style.bind", &p).is_err(), "{p}");
        assert!(s.doc().unwrap().variables.variables.is_empty(), "{p}: nothing copied in");
    }
    ex(&mut s, "style.bind", json!({"style": "Brand", "field": "fill", "library": lid, "variable": "primary"}));
    let local = copy_of(&s, "primary").id;
    assert_eq!(s.doc().unwrap().style("Brand").unwrap().bound.get(&crate::style_vars::canonical("fill")), Some(&local));
    assert_eq!(fill(&s, r), "0000FF");
    ex(&mut s, "library.setVariableMode", json!({"library": lid, "collection": "Theme", "mode": "Dark", "ids": [frame]}));
    assert_eq!(fill(&s, r), "FFFFFF", "the layer resolves the style in its mode");
    // Binding again reuses the copy.
    ex(&mut s, "style.bind", json!({"style": "Brand", "field": "fill", "library": lid, "variable": "primary"}));
    assert_eq!(s.doc().unwrap().variables.variables.len(), 1);
    healthy(&s);

    // The library's update reaches the style's layers; the copy is kept while the style binds it.
    ex(&mut lib, "variable.set", json!({"variable": "primary", "mode": "Dark", "value": "#222222"}));
    republish(&mut lib);
    ex(&mut s, "library.acceptUpdates", json!({}));
    assert_eq!(copy_of(&s, "primary").id, local);
    assert_eq!(s.doc().unwrap().style("Brand").unwrap().bound.get(&crate::style_vars::canonical("fill")), Some(&local));
    assert_eq!(fill(&s, r), "222222");
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

/// A library "Modal" holding a Button instance whose icon copy is on mode Dark: (the Button main,
/// the icon copy in Modal).
fn nested_mode_kit(lib: &mut Session) -> (NodeId, NodeId) {
    theme(lib);
    let f = idv(&ex(lib, "frame.create", json!({"x": 0, "y": 0, "width": 20, "height": 20, "name": "Icon"})));
    ex(lib, "variable.bind", json!({"ids": [f], "field": "fill", "variable": "primary"}));
    let icon = idv(&ex(lib, "component.create", json!({"ids": [f]})));
    let b = idv(&ex(lib, "frame.create", json!({"x": 100, "y": 0, "width": 60, "height": 40, "name": "Button"})));
    ex(lib, "instance.create", json!({"component": icon, "x": 10, "y": 10, "parent": b}));
    let button = idv(&ex(lib, "component.create", json!({"ids": [b]})));
    let m = idv(&ex(lib, "frame.create", json!({"x": 300, "y": 0, "width": 200, "height": 100, "name": "Modal"})));
    let close = idv(&ex(lib, "instance.create", json!({"component": button, "x": 10, "y": 10, "parent": m})));
    let nested = lib.doc().unwrap().node(close).unwrap().children[0];
    ex(lib, "variable.setMode", json!({"ids": [nested], "collection": "Theme", "mode": "Dark"}));
    ex(lib, "component.create", json!({"ids": [m]}));
    (button, nested)
}

/// The icon inside the Button inside library Modal instance `inst`.
fn modal_icon(s: &Session, inst: NodeId) -> NodeId {
    let doc = s.doc().unwrap();
    doc.node(doc.node(inst).unwrap().children[0]).unwrap().children[0]
}

#[test]
fn modes_set_inside_nested_instances_come_along() {
    let d = dir("nested-modes");
    let lib_path = path_str(&d.join("kit.figcraft"));
    let mut lib = Session::new();
    let (button, _) = nested_mode_kit(&mut lib);
    let lid = publish_to(&mut lib, &lib_path);

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": lib_path}));
    let inst = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Modal", "x": 0, "y": 0})));
    let copy = |s: &Session| modal_icon(s, inst);
    assert_eq!(fill(&s, copy(&s)), "FFFFFF", "the Dark mode set on the nested icon comes along");
    // An update that rebuilds the Button copies keeps it too.
    ex(&mut lib, "node.set", json!({"ids": [button], "layout": "horizontal"}));
    republish(&mut lib);
    ex(&mut s, "library.acceptUpdates", json!({}));
    assert_eq!(fill(&s, copy(&s)), "FFFFFF");
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_library_published_before_modes_were_overrides_keeps_the_modes_set_inside_nested_instances() {
    let d = dir("nested-modes-old");
    let lib_path = path_str(&d.join("kit.figcraft"));
    let mut lib = Session::new();
    let (_, nested) = nested_mode_kit(&mut lib);
    // Published before `modes` was an override group: the copy has its mode but no marker.
    lib.doc_mut().unwrap().node_mut(nested).unwrap().overrides.remove("modes");
    let lid = publish_to(&mut lib, &lib_path);

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": lib_path}));
    let inst = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Modal", "x": 0, "y": 0})));
    assert_eq!(fill(&s, modal_icon(&s, inst)), "FFFFFF", "the Dark mode comes along");
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn stored_variable_ids_keep_library_alias_dependencies() {
    let mut s = Session::new();
    for name in ["Shadow", "Base", "Theme"] {
        ex(&mut s, "variable.createCollection", json!({"name": name}));
    }
    let shadow = ex(&mut s, "variable.create", json!({"collection": "Shadow", "name": "shadow", "type": "color", "value": "#FF0000"}));
    let surface = ex(&mut s, "variable.create", json!({"collection": "Base", "name": "surface", "type": "color", "value": "#0D99FF"}));
    let alias = ex(&mut s, "variable.create", json!({"collection": "Theme", "name": "alias", "type": "color", "value": {"alias": surface["id"]}}));
    let f = idv(&ex(&mut s, "frame.create", json!({"name": "Chip", "x": 0, "y": 0, "width": 100, "height": 40})));
    ex(&mut s, "variable.bind", json!({"ids": [f], "field": "fill", "variable": alias["id"]}));
    let chip = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    ex(&mut s, "variable.update", json!({"variable": shadow["id"], "name": surface["id"]}));
    let doc = s.doc().unwrap();
    let selection = Selection { components: vec![chip], ..Default::default() };
    let lib = publish(doc, None, &selection, None, 0).unwrap();
    let target = surface["id"].as_str().unwrap();
    assert!(lib.doc.variables.get_by_id(target).is_some());
    assert!(lib.doc.variables.get_by_id(shadow["id"].as_str().unwrap()).is_none());
    assert!(lib.doc.variables.collections.iter().any(|c| c.name == "Base"));

    // Import from a snapshot that retains both the dependency and its namesake.
    let lib = publish(doc, None, &publishable(doc), None, 1).unwrap();
    let mut dest = Document::new("consumer");
    let key = alias["id"].as_str().unwrap().to_string();
    let map = import_variables(&mut dest, &lib, &std::collections::BTreeSet::from([key.clone()]), &Default::default(), false);
    assert!(map.variables.contains_key(target));
    let copy = dest.variables.get_by_id(&map.variables[&key]).unwrap();
    assert!(!copy.values.is_empty());
    assert!(copy.values.values().all(|v| *v == VariableValue::Alias(map.variables[target].clone())));
    assert!(dest.variables.collections.iter().any(|c| c.name == "Base"));
}

/// A library with collection `coll` (Main/Alt), a colour variable `var` and a paint style `var`
/// bound to it, published to `path`; returns (the library session, its id).
fn styled_library(path: &str, coll: &str, var: &str, main: &str, alt: &str) -> (Session, String) {
    let mut lib = Session::new();
    ex(&mut lib, "variable.createCollection", json!({"name": coll, "modes": ["Main", "Alt"]}));
    let v = ex(&mut lib, "variable.create", json!({"collection": coll, "name": var, "type": "color", "values": {"Main": main, "Alt": alt}}))["id"]
        .clone();
    let style = ex(&mut lib, "style.create", json!({"type": "paint", "name": var, "value": main}))["id"].clone();
    ex(&mut lib, "style.bind", json!({"style": style, "field": "fill", "variable": v}));
    let lid = publish_to(&mut lib, path);
    (lib, lid)
}

#[test]
fn accepting_updates_keeps_variables_only_library_styles_use() {
    let d = dir("accept-style-vars");
    let (pa, pb) = (path_str(&d.join("a.figcraft")), path_str(&d.join("b.figcraft")));
    let (mut a, la) = styled_library(&pa, "TokensA", "accent", "#1565c0", "#2e7d32");
    let (_b, lb) = styled_library(&pb, "TokensB", "primary", "#7b1fa2", "#00838f");

    let mut s = Session::new();
    let frame = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 200})));
    let ra = idv(&ex(&mut s, "shape.rectangle", json!({"x": 10, "y": 10, "width": 20, "height": 20, "parent": frame})));
    let rb = idv(&ex(&mut s, "shape.rectangle", json!({"x": 50, "y": 10, "width": 20, "height": 20, "parent": frame})));
    ex(&mut s, "library.add", json!({"path": pa}));
    ex(&mut s, "library.add", json!({"path": pb}));
    ex(&mut s, "library.applyStyle", json!({"library": la, "style": "accent", "id": ra}));
    ex(&mut s, "library.applyStyle", json!({"library": lb, "style": "primary", "id": rb}));
    ex(&mut s, "library.setVariableMode", json!({"library": la, "collection": "TokensA", "mode": "Alt", "ids": [frame]}));
    ex(&mut s, "library.setVariableMode", json!({"library": lb, "collection": "TokensB", "mode": "Alt", "ids": [frame]}));
    assert_eq!(fill(&s, ra), "2E7D32");
    assert_eq!(fill(&s, rb), "00838F");
    healthy(&s);

    ex(&mut a, "variable.set", json!({"variable": "accent", "mode": "Alt", "value": "#ef6c00"}));
    republish(&mut a);
    let r = ex(&mut s, "library.acceptUpdates", json!({}));
    assert_eq!(r["variables"], 1, "{r}");

    let doc = s.doc().unwrap();
    for name in ["accent", "primary"] {
        let v = doc.variables.variables.iter().find(|v| v.name == name && is_remote_variable(doc, &v.id));
        assert!(v.is_some(), "library variable copy `{name}` was deleted");
        let id = &v.unwrap().id;
        assert!(doc.libraries.variables.iter().any(|r| &r.local == id), "record of `{name}` was deleted");
    }
    assert_eq!(fill(&s, ra), "EF6C00");
    assert_eq!(fill(&s, rb), "00838F");
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn refreshing_a_linked_component_keeps_retired_modes_cleared() {
    let d = dir("retired-component");
    let theme_path = path_str(&d.join("theme.figcraft"));
    let kit_path = path_str(&d.join("kit.figcraft"));
    let mut tokens = Session::new();
    theme(&mut tokens);
    ex(&mut tokens, "variable.addMode", json!({"collection": "Theme", "name": "Brand"}));
    ex(&mut tokens, "variable.set", json!({"variable": "primary", "mode": "Brand", "value": "#ff00ff"}));
    let theme_id = publish_to(&mut tokens, &theme_path);

    let mut kit = Session::new();
    ex(&mut kit, "library.add", json!({"path": theme_path}));
    let chip = idv(&ex(&mut kit, "frame.create", json!({"name": "Chip", "x": 0, "y": 0, "width": 40, "height": 20})));
    ex(&mut kit, "library.bindVariable", json!({"library": theme_id, "variable": "primary", "field": "fill", "ids": [chip]}));
    ex(&mut kit, "library.setVariableMode", json!({"library": theme_id, "collection": "Theme", "mode": "Brand", "ids": [chip]}));
    let main = idv(&ex(&mut kit, "component.create", json!({"ids": [chip]})));
    let kit_id = publish_to(&mut kit, &kit_path);

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": theme_path}));
    ex(&mut s, "library.add", json!({"path": kit_path}));
    let outer = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100})));
    ex(&mut s, "library.setVariableMode", json!({"library": theme_id, "collection": "Theme", "mode": "Dark", "ids": [outer]}));
    let inst = idv(&ex(&mut s, "library.place", json!({"library": kit_id, "component": "Chip", "x": 0, "y": 0})));
    ex(&mut s, "node.reparent", json!({"ids": [inst], "parent": outer}));
    assert_eq!(fill(&s, inst), "FF00FF");

    ex(&mut tokens, "variable.removeMode", json!({"collection": "Theme", "mode": "Brand"}));
    republish(&mut tokens);
    ex(&mut kit, "node.set", json!({"ids": [main], "props": {"name": "Chip v2"}}));
    republish(&mut kit);
    let updated = ex(&mut s, "library.acceptUpdates", json!({}));
    assert_eq!(updated["collections"], 1);
    assert_eq!(updated["components"], 1);
    assert_eq!(fill(&s, inst), "FFFFFF");

    let path = path_str(&d.join("app.figcraft"));
    ex(&mut s, "file.saveAs", json!({"path": path}));
    let mut reopened = Session::empty();
    ex(&mut reopened, "file.open", json!({"path": path}));
    assert_eq!(fill(&reopened, inst), "FFFFFF", "the instance inherits Dark after reopening");
    let _ = std::fs::remove_dir_all(&d);
}

/// A mode the library drops: layers set to it (on the copy or an extension of it) inherit the mode
/// around them again, other layers keep theirs, and undo brings the mode and the setting back.
#[test]
fn accepting_a_dropped_mode_clears_the_layers_set_to_it() {
    let d = dir("retired");
    let lib_path = path_str(&d.join("theme.figcraft"));
    let mut lib = Session::new();
    theme(&mut lib);
    ex(&mut lib, "variable.addMode", json!({"collection": "Theme", "name": "Brand"}));
    ex(&mut lib, "variable.set", json!({"variable": "primary", "mode": "Brand", "value": "#ff00ff"}));
    let lid = publish_to(&mut lib, &lib_path);

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": lib_path}));
    let outer = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 200})));
    let branded = idv(&ex(&mut s, "frame.create", json!({"x": 10, "y": 10, "width": 100, "height": 100, "parent": outer})));
    let dark = idv(&ex(&mut s, "frame.create", json!({"x": 300, "y": 0, "width": 100, "height": 100})));
    let extended = idv(&ex(&mut s, "frame.create", json!({"x": 500, "y": 0, "width": 100, "height": 100})));
    let rect = idv(&ex(&mut s, "shape.rectangle", json!({"x": 20, "y": 20, "width": 20, "height": 20, "parent": branded})));
    ex(&mut s, "library.bindVariable", json!({"library": lid, "variable": "primary", "field": "fill", "ids": [rect]}));
    ex(&mut s, "library.setVariableMode", json!({"library": lid, "collection": "Theme", "mode": "Dark", "ids": [outer, dark]}));
    ex(&mut s, "library.setVariableMode", json!({"library": lid, "collection": "Theme", "mode": "Brand", "ids": [branded]}));
    let coll = copy_of(&s, "primary").collection;
    let ext = ex(&mut s, "library.extendCollection", json!({"library": lid, "collection": "Theme"}))["id"].as_str().unwrap().to_string();
    ex(&mut s, "variable.setMode", json!({"ids": [extended], "collection": ext, "mode": "Brand"}));
    let mode = |s: &Session, id: NodeId, c: &str| s.doc().unwrap().node(id).unwrap().var_modes.get(c).cloned();
    let brand = mode(&s, branded, &coll);
    assert!(brand.is_some() && mode(&s, extended, &ext) == brand);
    assert_eq!(fill(&s, rect), "FF00FF");

    ex(&mut lib, "variable.removeMode", json!({"collection": "Theme", "mode": "Brand"}));
    republish(&mut lib);
    ex(&mut s, "library.acceptUpdates", json!({}));
    assert_eq!(mode(&s, branded, &coll), None, "the dropped mode is cleared");
    assert_eq!(mode(&s, extended, &ext), None, "the extension dropped it too");
    assert_eq!(fill(&s, rect), "FFFFFF", "the frame inherits Dark from around it");
    assert!(mode(&s, dark, &coll).is_some() && mode(&s, dark, &coll) == mode(&s, outer, &coll), "a mode still published stays");
    healthy(&s);

    // Saved and reopened, the frame still inherits.
    let path = path_str(&d.join("app.figcraft"));
    ex(&mut s, "file.saveAs", json!({"path": path}));
    let mut t = Session::empty();
    ex(&mut t, "file.open", json!({"path": path}));
    assert_eq!(mode(&t, branded, &coll), None);
    assert_eq!(fill(&t, rect), "FFFFFF");

    // Undo brings the mode, its value and the settings back together.
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(mode(&s, branded, &coll), brand);
    assert_eq!(mode(&s, extended, &ext), brand);
    assert_eq!(fill(&s, rect), "FF00FF");
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}
