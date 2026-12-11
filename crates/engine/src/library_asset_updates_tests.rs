//! Library updates accepted one asset at a time: `library.acceptUpdates {assets}` pulls in only the
//! assets named, the rest stay offered, and `library.updates {page}` lists only what the current
//! page uses.

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use figcraft_doc::NodeId;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    match s.execute(cmd, &p) {
        Ok(v) => v,
        Err(e) => panic!("{cmd} {p}: {e}"),
    }
}

fn fill(s: &Session, id: NodeId) -> String {
    s.doc().unwrap().node(id).unwrap().fills.first().and_then(|p| p.solid_color()).map(|c| c.to_hex()).unwrap_or_default()
}

/// The names of the components `library.updates` offers.
fn offered(s: &mut Session, p: Value) -> Vec<String> {
    let u = ex(s, "library.updates", p);
    u["libraries"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|l| l["components"].as_array().cloned().unwrap_or_default())
        .map(|c| c["name"].as_str().unwrap_or_default().to_string())
        .collect()
}

/// The asset id `library.updates` gives component `name`.
fn asset(s: &mut Session, name: &str) -> Value {
    let u = ex(s, "library.updates", json!({}));
    let rows = u["libraries"][0]["components"].as_array().cloned().unwrap_or_default();
    rows.into_iter().find(|c| c["name"] == name).map(|c| c["id"].clone()).unwrap()
}

#[test]
fn accepting_one_updated_component_leaves_the_other_offered() {
    let d = std::env::temp_dir().join(format!("figcraft-asset-updates-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let path = d.join("kit.figcraft").to_string_lossy().into_owned();
    // A library with two components, Chip and Tag, both red.
    let mut lib = Session::new();
    let mut mains = Vec::new();
    for (k, name) in ["Chip", "Tag"].into_iter().enumerate() {
        let f = id_of(&ex(&mut lib, "frame.create", json!({"x": k * 100, "y": 0, "width": 40, "height": 20, "name": name}))["id"]).unwrap();
        ex(&mut lib, "node.set", json!({"id": f, "props": {"fill": "#ff0000"}}));
        mains.push(id_of(&ex(&mut lib, "component.create", json!({"ids": [f]}))["id"]).unwrap());
    }
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    // A file using Chip on its first page and Tag on a second.
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let chip = id_of(&ex(&mut s, "library.place", json!({"library": lid, "component": "Chip", "x": 0, "y": 0}))["id"]).unwrap();
    ex(&mut s, "page.add", json!({"name": "Tags"}));
    let tag = id_of(&ex(&mut s, "library.place", json!({"library": lid, "component": "Tag", "x": 0, "y": 0}))["id"]).unwrap();
    // Both turn green in a new version.
    for m in &mains {
        ex(&mut lib, "node.set", json!({"id": m, "props": {"fill": "#00ff00"}}));
    }
    ex(&mut lib, "library.publish", json!({}));
    ex(&mut lib, "file.save", json!({}));

    let mut both = offered(&mut s, json!({}));
    both.sort();
    assert_eq!(both, ["Chip", "Tag"]);
    assert_eq!(offered(&mut s, json!({"page": true})), ["Tag"], "the page with the Tag uses only the Tag");
    let u = ex(&mut s, "library.updates", json!({}));
    let row = &u["libraries"][0]["components"][0];
    assert!(row["newVersion"].as_u64() > row["version"].as_u64(), "each row has its version here and the library's: {row}");

    // Something nothing offers is refused, and changes nothing.
    assert!(s.execute("library.acceptUpdates", &json!({"assets": ["no-such-asset"]})).is_err());
    assert_eq!(offered(&mut s, json!({})).len(), 2);

    let tag_asset = asset(&mut s, "Tag");
    let r = ex(&mut s, "library.acceptUpdates", json!({"assets": [tag_asset]}));
    assert_eq!(r["components"], 1);
    assert_eq!(fill(&s, tag), "00FF00", "the accepted component's instances update");
    assert_eq!(fill(&s, chip), "FF0000", "the other's don't");
    assert_eq!(offered(&mut s, json!({})), ["Chip"], "the other stays offered");
    let seen = |s: &Session| s.doc().unwrap().libraries.link(&lid).map(|l| l.version);
    assert_eq!(seen(&s), Some(1), "the library's new version isn't taken while some of it is pending");

    // Undo puts the Tag back on offer; the Chip by its id as a string works the same.
    s.undo().unwrap();
    assert_eq!(fill(&s, tag), "FF0000");
    assert_eq!(offered(&mut s, json!({})).len(), 2);
    let chip_asset = asset(&mut s, "Chip").as_u64().unwrap().to_string();
    ex(&mut s, "library.acceptUpdates", json!({"assets": chip_asset}));
    assert_eq!((fill(&s, chip), fill(&s, tag)), ("00FF00".to_string(), "FF0000".to_string()));
    let tag_asset = asset(&mut s, "Tag");
    ex(&mut s, "library.acceptUpdates", json!({"ids": [lid], "assets": [tag_asset]}));
    assert!(offered(&mut s, json!({})).is_empty());
    assert_eq!(seen(&s), Some(2), "nothing pending: the version is taken");
    let _ = std::fs::remove_dir_all(&d);
}

/// A scratch directory for one test.
fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("figcraft-asset-updates-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn path_in(d: &std::path::Path, file: &str) -> String {
    d.join(file).to_string_lossy().into_owned()
}

fn idv(v: &Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

/// The `kind` rows (components, styles, collections, variables) `library.updates` lists, every
/// library's.
fn rows(s: &mut Session, p: Value, kind: &str) -> Vec<Value> {
    let u = ex(s, "library.updates", p);
    u["libraries"].as_array().into_iter().flatten().flat_map(|l| l[kind].as_array().cloned().unwrap_or_default()).collect()
}

fn republish(lib: &mut Session) {
    ex(lib, "library.publish", json!({}));
    ex(lib, "file.save", json!({}));
}

fn healthy(s: &Session) {
    let doc = s.doc().unwrap();
    assert!(doc.validate().is_empty(), "{:?}", doc.validate());
    assert!(crate::components::mirror_issues(doc).is_empty(), "{:?}", crate::components::mirror_issues(doc));
}

/// A Card holding a Button instance, both changed: accepting the Card alone leaves the Button's
/// copy, and so its own instances, at its version, still offered.
#[test]
fn accepting_a_component_leaves_the_updated_component_it_holds_alone() {
    let d = dir("nested");
    let path = path_in(&d, "kit.figcraft");
    let mut lib = Session::new();
    let b = idv(&ex(&mut lib, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 20, "name": "Button"})));
    ex(&mut lib, "node.set", json!({"id": b, "props": {"fill": "#ff0000"}}));
    let button = idv(&ex(&mut lib, "component.create", json!({"ids": [b]})));
    let c = idv(&ex(&mut lib, "frame.create", json!({"x": 0, "y": 100, "width": 100, "height": 60, "name": "Card"})));
    ex(&mut lib, "instance.create", json!({"component": button, "x": 10, "y": 10, "parent": c}));
    let card = idv(&ex(&mut lib, "component.create", json!({"ids": [c]})));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let card_inst = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Card", "x": 0, "y": 0})));
    let button_inst = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Button", "x": 300, "y": 0})));
    // The Button turns green and gains a layer; the Card turns blue.
    ex(&mut lib, "node.set", json!({"id": button, "props": {"fill": "#00ff00"}}));
    ex(&mut lib, "shape.rectangle", json!({"x": 2, "y": 2, "width": 8, "height": 8, "parent": button}));
    ex(&mut lib, "node.set", json!({"id": card, "props": {"fill": "#0000ff"}}));
    republish(&mut lib);
    assert_eq!(rows(&mut s, json!({}), "components").len(), 2);
    let layers = |s: &Session, id: NodeId| s.doc().unwrap().node(id).unwrap().children.len();

    let card_asset = rows(&mut s, json!({}), "components").into_iter().find(|r| r["name"] == "Card").unwrap()["asset"].clone();
    let r = ex(&mut s, "library.acceptUpdates", json!({"assets": [card_asset]}));
    assert_eq!(r["components"], 1);
    assert_eq!(fill(&s, card_inst), "0000FF", "the Card is updated");
    assert_eq!(fill(&s, button_inst), "FF0000", "the Button it holds isn't");
    let nested = s.doc().unwrap().node(card_inst).unwrap().children[0];
    assert_eq!(fill(&s, nested), "FF0000", "nor is the Button inside the Card");
    assert_eq!(layers(&s, nested), layers(&s, button_inst), "the Button inside the Card has the layers of this file's Button");
    let left: Vec<Value> = rows(&mut s, json!({}), "components").into_iter().map(|r| r["name"].clone()).collect();
    assert_eq!(left, [json!("Button")], "the Button stays offered");
    healthy(&s);
    // Accepting it then updates both places.
    let button_asset = rows(&mut s, json!({}), "components")[0]["asset"].clone();
    ex(&mut s, "library.acceptUpdates", json!({"assets": [button_asset]}));
    assert_eq!((fill(&s, button_inst), fill(&s, nested)), ("00FF00".to_string(), "00FF00".to_string()));
    assert!(layers(&s, nested) > 0 && layers(&s, nested) == layers(&s, button_inst), "both gain the new layer");
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

/// A Card's new version no longer holds the Button its copy brought along, and the Button changed
/// too: accepting the Card drops the Button's copy, its pending update with it, so the library's
/// new version is taken.
#[test]
fn an_update_pruned_by_an_accept_leaves_nothing_pending() {
    let d = dir("pruned");
    let path = path_in(&d, "kit.figcraft");
    let mut lib = Session::new();
    let b = idv(&ex(&mut lib, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 20, "name": "Button"})));
    ex(&mut lib, "node.set", json!({"id": b, "props": {"fill": "#ff0000"}}));
    let button = idv(&ex(&mut lib, "component.create", json!({"ids": [b]})));
    let c = idv(&ex(&mut lib, "frame.create", json!({"x": 0, "y": 100, "width": 100, "height": 60, "name": "Card"})));
    let held = idv(&ex(&mut lib, "instance.create", json!({"component": button, "x": 10, "y": 10, "parent": c})));
    ex(&mut lib, "component.create", json!({"ids": [c]}));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    ex(&mut s, "library.place", json!({"library": lid, "component": "Card", "x": 0, "y": 0}));
    ex(&mut lib, "edit.delete", json!({"ids": [held]}));
    ex(&mut lib, "node.set", json!({"id": button, "props": {"fill": "#00ff00"}}));
    republish(&mut lib);
    assert_eq!(rows(&mut s, json!({}), "components").len(), 2);

    let card = rows(&mut s, json!({}), "components").into_iter().find(|r| r["name"] == "Card").unwrap()["asset"].clone();
    ex(&mut s, "library.acceptUpdates", json!({"assets": [card]}));
    assert_eq!(ex(&mut s, "library.updates", json!({}))["count"], 0, "the Button's copy went with its last use");
    assert_eq!(s.doc().unwrap().libraries.link(&lid).map(|l| l.version), Some(2));
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

/// Two libraries whose files gave a variable the same id each add one to a collection this file
/// extends: each is accepted by its own asset id.
#[test]
fn new_variables_of_two_libraries_with_alike_ids_are_accepted_apart() {
    let d = dir("alike");
    let mut libs = Vec::new();
    let mut s = Session::new();
    for name in ["core", "brand"] {
        let path = path_in(&d, &format!("{name}.figcraft"));
        let mut lib = Session::new();
        ex(&mut lib, "variable.createCollection", json!({"name": "Theme", "modes": ["Light", "Dark"]}));
        ex(&mut lib, "variable.create", json!({"collection": "Theme", "name": "size", "type": "number", "value": 1}));
        let lid = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
        ex(&mut lib, "file.saveAs", json!({"path": path}));
        ex(&mut s, "library.add", json!({"path": path}));
        ex(&mut s, "library.extendCollection", json!({"library": lid, "collection": "Theme", "name": name}));
        libs.push((lib, lid));
    }
    for (lib, _) in &mut libs {
        ex(lib, "variable.create", json!({"collection": "Theme", "name": "gap", "type": "number", "value": 8}));
        republish(lib);
    }
    let new = rows(&mut s, json!({}), "variables");
    assert_eq!(new.len(), 2, "{new:?}");
    assert_eq!(new[0]["key"], new[1]["key"], "the libraries' own ids are alike");
    assert_ne!(new[0]["asset"], new[1]["asset"], "their asset ids aren't");

    let r = ex(&mut s, "library.acceptUpdates", json!({"assets": [new[0]["asset"]]}));
    assert_eq!(r["variables"], 1);
    let left = rows(&mut s, json!({}), "variables");
    assert_eq!(left.len(), 1);
    assert_eq!(left[0]["asset"], new[1]["asset"], "the other library's stays offered");
    let _ = std::fs::remove_dir_all(&d);
}

/// A library collection this file extends gains two variables, one an alias of the other: the
/// alias lists the variable it reads as required, and is accepted only together with it.
#[test]
fn a_new_alias_is_accepted_only_with_the_new_variable_it_reads() {
    let d = dir("new-alias");
    let path = path_in(&d, "kit.figcraft");
    let mut lib = Session::new();
    ex(&mut lib, "variable.createCollection", json!({"name": "Theme"}));
    ex(&mut lib, "variable.create", json!({"collection": "Theme", "name": "size", "type": "number", "value": 1}));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    ex(&mut s, "library.extendCollection", json!({"library": lid, "collection": "Theme", "name": "Mine"}));
    ex(&mut lib, "variable.create", json!({"collection": "Theme", "name": "gap", "type": "number", "value": 8}));
    ex(&mut lib, "variable.create", json!({"collection": "Theme", "name": "pad", "type": "number", "value": 0}));
    ex(&mut lib, "variable.set", json!({"variable": "pad", "value": {"alias": "gap"}}));
    republish(&mut lib);
    let new = rows(&mut s, json!({}), "variables");
    assert_eq!(new.len(), 2, "{new:?}");
    let row = |name: &str| new.iter().find(|r| r["name"] == name).unwrap().clone();
    let (pad, gap) = (row("pad"), row("gap"));
    assert_eq!(pad["requires"], json!([gap["asset"]]), "the alias names what comes in with it");
    assert_eq!(gap["requires"], json!([]));

    assert!(s.execute("library.acceptUpdates", &json!({"assets": [pad["asset"]]})).is_err(), "not without what it reads");
    assert_eq!(rows(&mut s, json!({}), "variables").len(), 2, "nothing was accepted");
    let r = ex(&mut s, "library.acceptUpdates", json!({"assets": [pad["asset"], gap["asset"]]}));
    assert_eq!(r["variables"], 2, "{r}");
    assert!(rows(&mut s, json!({}), "variables").is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

/// The publisher deletes the mode a layer is set to and changes a value: accepting the collection
/// alone takes the mode away (the layer goes back to the default) and leaves the value offered.
#[test]
fn accepting_a_collection_that_lost_a_mode_takes_layers_off_it() {
    let d = dir("lost-mode");
    let path = path_in(&d, "kit.figcraft");
    let mut lib = Session::new();
    ex(&mut lib, "variable.createCollection", json!({"name": "Theme", "modes": ["Light", "Dark"]}));
    ex(&mut lib, "variable.create", json!({"collection": "Theme", "name": "bg", "type": "color", "value": "#ffffff"}));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let frame = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 40})));
    ex(&mut s, "library.bindVariable", json!({"library": lid, "variable": "bg", "field": "fill", "ids": [frame]}));
    ex(&mut s, "library.setVariableMode", json!({"library": lid, "collection": "Theme", "mode": "Dark", "ids": [frame]}));
    ex(&mut lib, "variable.removeMode", json!({"collection": "Theme", "mode": "Dark"}));
    ex(&mut lib, "variable.set", json!({"variable": "bg", "value": "#00ff00"}));
    republish(&mut lib);
    let coll = rows(&mut s, json!({}), "collections");
    assert_eq!(coll.len(), 1, "{coll:?}");
    assert_eq!(rows(&mut s, json!({}), "variables").len(), 1);

    ex(&mut s, "library.acceptUpdates", json!({"assets": [coll[0]["asset"]]}));
    let doc = s.doc().unwrap();
    assert!(doc.node(frame).unwrap().var_modes.is_empty(), "the layer is off the deleted mode");
    let bg = doc.variables.variables.iter().find(|v| v.name == "bg").unwrap();
    let modes = &doc.variables.collection_by_id(&bg.collection).unwrap().modes;
    assert!(bg.values.keys().all(|m| modes.iter().any(|x| x.id == *m)), "no value is left for a mode the collection lacks");
    assert_eq!(fill(&s, frame), "FFFFFF", "the value keeps its version");
    assert_eq!(rows(&mut s, json!({}), "variables").len(), 1, "and stays offered");
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

/// An existing variable that now aliases a new one, and a component that now binds a new one:
/// each names the new variable it brings, and is accepted only together with it.
#[test]
fn existing_assets_that_bring_new_variables_are_accepted_only_with_them() {
    let d = dir("brings");
    let path = path_in(&d, "kit.figcraft");
    let mut lib = Session::new();
    ex(&mut lib, "variable.createCollection", json!({"name": "Theme"}));
    ex(&mut lib, "variable.create", json!({"collection": "Theme", "name": "accent", "type": "color", "value": "#ff0000"}));
    let b = idv(&ex(&mut lib, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 20, "name": "Button"})));
    let button = idv(&ex(&mut lib, "component.create", json!({"ids": [b]})));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    ex(&mut s, "library.extendCollection", json!({"library": lid, "collection": "Theme", "name": "Mine"}));
    let r = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 100, "width": 40, "height": 40})));
    ex(&mut s, "library.bindVariable", json!({"library": lid, "variable": "accent", "field": "fill", "ids": [r]}));
    ex(&mut s, "library.place", json!({"library": lid, "component": "Button", "x": 0, "y": 0}));
    ex(&mut lib, "variable.create", json!({"collection": "Theme", "name": "brand", "type": "color", "value": "#00ff00"}));
    ex(&mut lib, "variable.create", json!({"collection": "Theme", "name": "tint", "type": "color", "value": "#0000ff"}));
    ex(&mut lib, "variable.set", json!({"variable": "accent", "value": {"alias": "brand"}}));
    ex(&mut lib, "variable.bind", json!({"ids": [button], "field": "fill", "variable": "tint"}));
    republish(&mut lib);
    let vars = rows(&mut s, json!({}), "variables");
    let asset = |name: &str| vars.iter().find(|r| r["name"] == name).unwrap()["asset"].clone();
    let (accent, brand, tint) = (asset("accent"), asset("brand"), asset("tint"));
    let accent_row = vars.iter().find(|r| r["name"] == "accent").unwrap();
    assert_eq!(accent_row["requires"], json!([brand]), "the alias's new target");
    let comp = rows(&mut s, json!({}), "components").remove(0);
    assert_eq!(comp["requires"], json!([tint]), "the variable the component now binds");

    for (alone, with) in [(&accent, &brand), (&comp["asset"], &tint)] {
        let before = rows(&mut s, json!({}), "variables").len();
        assert!(s.execute("library.acceptUpdates", &json!({"assets": [alone]})).is_err(), "{alone} not without {with}");
        assert_eq!(rows(&mut s, json!({}), "variables").len(), before, "nothing was accepted");
        ex(&mut s, "library.acceptUpdates", json!({"assets": [alone, with]}));
    }
    assert_eq!(ex(&mut s, "library.updates", json!({}))["count"], 0);
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

/// A component of library B now binds a variable just published in library A, whose collection
/// this file extends ([`tint_across_libraries`]): the component names A's new variable, and is
/// accepted only with it.
#[test]
fn a_component_bringing_another_librarys_new_variable_is_accepted_only_with_it() {
    let d = dir("two-libraries");
    let (_, mut s, ..) = tint_across_libraries(&d);
    let tint = rows(&mut s, json!({}), "variables").into_iter().find(|r| r["name"] == "tint").unwrap()["asset"].clone();
    let comp = rows(&mut s, json!({}), "components").remove(0);
    assert_eq!(comp["requires"], json!([tint]), "the component names the other library's new variable");

    assert!(s.execute("library.acceptUpdates", &json!({"assets": [comp["asset"]]})).is_err(), "not without it");
    assert_eq!(rows(&mut s, json!({}), "variables").len(), 1, "nothing was accepted");
    ex(&mut s, "library.acceptUpdates", json!({"assets": [comp["asset"], tint]}));
    assert_eq!(ex(&mut s, "library.updates", json!({}))["count"], 0);
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

/// Library A (tokens, `path_a`) whose Theme this file extends, and library B whose Button binds A's
/// `base`, placed here; A then gains `tint` and B's Button binds it. Returns (A, the file, A's id,
/// A's file as it was before `tint`).
fn tint_across_libraries(d: &std::path::Path) -> (Session, Session, String, Vec<u8>) {
    let (path_a, path_b) = (path_in(d, "tokens.figcraft"), path_in(d, "kit.figcraft"));
    let mut a = Session::new();
    ex(&mut a, "variable.createCollection", json!({"name": "Theme"}));
    ex(&mut a, "variable.create", json!({"collection": "Theme", "name": "base", "type": "color", "value": "#ff0000"}));
    let la = ex(&mut a, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut a, "file.saveAs", json!({"path": path_a}));
    let mut b = Session::new();
    ex(&mut b, "library.add", json!({"path": path_a}));
    let f = idv(&ex(&mut b, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 20, "name": "Button"})));
    ex(&mut b, "library.bindVariable", json!({"library": la, "variable": "base", "field": "fill", "ids": [f]}));
    let button = idv(&ex(&mut b, "component.create", json!({"ids": [f]})));
    let lb = ex(&mut b, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut b, "file.saveAs", json!({"path": path_b}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path_a}));
    ex(&mut s, "library.add", json!({"path": path_b}));
    ex(&mut s, "library.extendCollection", json!({"library": la, "collection": "Theme", "name": "Mine"}));
    ex(&mut s, "library.place", json!({"library": lb, "component": "Button", "x": 0, "y": 0}));
    let older = std::fs::read(&path_a).unwrap();
    ex(&mut a, "variable.create", json!({"collection": "Theme", "name": "tint", "type": "color", "value": "#0000ff"}));
    republish(&mut a);
    ex(&mut b, "library.bindVariable", json!({"library": la, "variable": "tint", "field": "fill", "ids": [button]}));
    republish(&mut b);
    (a, s, la, older)
}

/// A then makes `tint` an alias of a variable newer still, published after B's Button: the Button
/// names both, as accepting it brings both in, and is accepted with them.
#[test]
fn a_component_names_every_new_variable_it_brings_through_another_library() {
    let d = dir("transitive");
    let (mut a, mut s, ..) = tint_across_libraries(&d);
    ex(&mut a, "variable.create", json!({"collection": "Theme", "name": "deep", "type": "color", "value": "#000080"}));
    ex(&mut a, "variable.set", json!({"variable": "tint", "value": {"alias": "deep"}}));
    republish(&mut a);
    let vars = rows(&mut s, json!({}), "variables");
    let asset = |name: &str| vars.iter().find(|r| r["name"] == name).unwrap()["asset"].clone();
    let (tint, deep) = (asset("tint"), asset("deep"));
    let comp = rows(&mut s, json!({}), "components").remove(0);
    let mut needs = comp["requires"].as_array().cloned().unwrap_or_default();
    needs.sort_by_key(|v| v.to_string());
    let mut both = vec![tint.clone(), deep.clone()];
    both.sort_by_key(|v| v.to_string());
    assert_eq!(needs, both, "what the other library's new variable reads comes in too");

    assert!(s.execute("library.acceptUpdates", &json!({"assets": [comp["asset"], tint]})).is_err(), "not without the variable it reads");
    assert_eq!(rows(&mut s, json!({}), "variables").len(), 2, "nothing was accepted");
    ex(&mut s, "library.acceptUpdates", json!({"assets": [comp["asset"], tint, deep]}));
    assert_eq!(ex(&mut s, "library.updates", json!({}))["count"], 0);
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

/// What this file reads of A doesn't offer the `tint` B's Button now binds (A's file can't be read,
/// or it is a copy from before `tint`): the Button would bring it into the collection this file
/// extends unoffered, so accepting the Button is refused and changes nothing.
#[test]
fn a_component_bringing_a_variable_its_library_does_not_offer_is_refused() {
    for stale in [false, true] {
        let d = dir(if stale { "stale" } else { "unreadable" });
        let (_, mut s, la, older) = tint_across_libraries(&d);
        let path_a = path_in(&d, "tokens.figcraft");
        if stale {
            std::fs::write(&path_a, older).unwrap();
        } else {
            std::fs::remove_file(&path_a).unwrap();
            let u = ex(&mut s, "library.updates", json!({}));
            assert!(u["errors"].as_array().is_some_and(|e| !e.is_empty()), "A can't be read: {u}");
        }
        assert!(rows(&mut s, json!({}), "variables").is_empty(), "A offers no new variable");
        let comp = rows(&mut s, json!({}), "components").remove(0);
        assert_eq!(comp["unchecked"], json!(la), "{comp}");

        let before = s.doc().unwrap().variables.variables.len();
        let err = s.execute("library.acceptUpdates", &json!({"assets": [comp["asset"]]})).unwrap_err().to_string();
        assert!(err.contains(&la), "{err}");
        assert_eq!(s.doc().unwrap().variables.variables.len(), before, "nothing came in");
        assert_eq!(rows(&mut s, json!({}), "components").len(), 1, "the Button stays offered");
        let _ = std::fs::remove_dir_all(&d);
    }
}

/// The publisher replaces a collection's only mode with another one: accepting the collection
/// alone leaves the kept variable its value (in the new mode), still offered.
#[test]
fn accepting_a_collection_whose_only_mode_was_replaced_keeps_the_values() {
    let d = dir("replaced-mode");
    let path = path_in(&d, "kit.figcraft");
    let mut lib = Session::new();
    ex(&mut lib, "variable.createCollection", json!({"name": "Theme", "modes": ["Light"]}));
    ex(&mut lib, "variable.create", json!({"collection": "Theme", "name": "bg", "type": "color", "value": "#ffffff"}));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let frame = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 40})));
    ex(&mut s, "library.bindVariable", json!({"library": lid, "variable": "bg", "field": "fill", "ids": [frame]}));
    ex(&mut lib, "variable.addMode", json!({"collection": "Theme", "name": "Brand"}));
    ex(&mut lib, "variable.removeMode", json!({"collection": "Theme", "mode": "Light"}));
    ex(&mut lib, "variable.set", json!({"variable": "bg", "value": "#00ff00"}));
    republish(&mut lib);
    let coll = rows(&mut s, json!({}), "collections");
    assert_eq!(coll.len(), 1, "{coll:?}");

    ex(&mut s, "library.acceptUpdates", json!({"assets": [coll[0]["asset"]]}));
    let doc = s.doc().unwrap();
    let bg = doc.variables.variables.iter().find(|v| v.name == "bg").unwrap();
    let modes = &doc.variables.collection_by_id(&bg.collection).unwrap().modes;
    assert!(!bg.values.is_empty() && bg.values.keys().all(|m| modes.iter().any(|x| x.id == *m)), "a value in a mode the collection has");
    assert_eq!(fill(&s, frame), "FFFFFF", "the value it had, not the library's new one");
    assert_eq!(rows(&mut s, json!({}), "variables").len(), 1, "which stays offered");
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

/// A Card holds two Buttons: one at the Button's size with no size of its own, one the publisher
/// resized to 80. A new version widens the Button's main to 80 too: accepting the Card alone keeps
/// the first at this file's Button size and the second at the size the publisher gave it.
#[test]
fn a_held_instance_takes_the_kept_mains_size_and_keeps_its_own() {
    let d = dir("held-size");
    let path = path_in(&d, "kit.figcraft");
    let mut lib = Session::new();
    let b = idv(&ex(&mut lib, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 20, "name": "Button"})));
    let button = idv(&ex(&mut lib, "component.create", json!({"ids": [b]})));
    let c = idv(&ex(&mut lib, "frame.create", json!({"x": 0, "y": 100, "width": 200, "height": 60, "name": "Card"})));
    let plain = idv(&ex(&mut lib, "instance.create", json!({"component": button, "x": 10, "y": 10, "parent": c})));
    let wide = idv(&ex(&mut lib, "instance.create", json!({"component": button, "x": 10, "y": 35, "parent": c})));
    ex(&mut lib, "node.set", json!({"id": wide, "props": {"width": 80}}));
    let card = idv(&ex(&mut lib, "component.create", json!({"ids": [c]})));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let card_inst = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Card", "x": 0, "y": 0})));
    ex(&mut lib, "node.set", json!({"id": button, "props": {"width": 80}}));
    ex(&mut lib, "node.set", json!({"id": card, "props": {"fill": "#0000ff"}}));
    // The first only follows its main: published without a size of its own.
    lib.doc_mut().unwrap().node_mut(plain).unwrap().overrides.remove("size");
    assert!(lib.doc().unwrap().node(wide).unwrap().overrides.contains("size"));
    republish(&mut lib);
    let width = |s: &Session, id: NodeId| s.doc().unwrap().node(id).unwrap().width;
    let held = |s: &Session| s.doc().unwrap().node(card_inst).unwrap().children.clone();

    let card_asset = rows(&mut s, json!({}), "components").into_iter().find(|r| r["name"] == "Card").unwrap()["asset"].clone();
    ex(&mut s, "library.acceptUpdates", json!({"assets": [card_asset]}));
    let h = held(&s);
    assert_eq!((width(&s, h[0]), width(&s, h[1])), (40.0, 80.0), "this file's Button size, and the one the publisher set");
    healthy(&s);
    let button_asset = rows(&mut s, json!({}), "components")[0]["asset"].clone();
    ex(&mut s, "library.acceptUpdates", json!({"assets": [button_asset]}));
    let h = held(&s);
    assert_eq!((width(&s, h[0]), width(&s, h[1])), (80.0, 80.0), "the Button's new size follows; the set one stays");
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

/// A prototype action on the page sets a library variable: it counts as used on the page.
#[test]
fn a_variable_a_prototype_action_sets_is_on_the_page() {
    let d = dir("action");
    let path = path_in(&d, "kit.figcraft");
    let mut lib = Session::new();
    ex(&mut lib, "variable.createCollection", json!({"name": "Theme"}));
    ex(&mut lib, "variable.create", json!({"collection": "Theme", "name": "count", "type": "number", "value": 1}));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let copy = ex(&mut s, "library.importVariable", json!({"library": lid, "variable": "count"}))["variable"].clone();
    let btn = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 40})));
    ex(&mut s, "proto.interaction.add", json!({"id": btn, "action": {"type": "setVariable", "variable": copy, "value": 2}}));
    ex(&mut lib, "variable.set", json!({"variable": "count", "value": 5}));
    republish(&mut lib);
    assert_eq!(rows(&mut s, json!({"page": true}), "variables").len(), 1);
    ex(&mut s, "page.add", json!({"name": "Empty"}));
    assert!(rows(&mut s, json!({"page": true}), "variables").is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

/// A component and the paint style it links both change: accepting the component alone keeps the
/// style's version, so its layers keep the style's look and link, and the style stays offered
/// until it is accepted too.
#[test]
fn accepting_a_component_keeps_the_older_style_it_links() {
    let d = dir("kept-style");
    let path = path_in(&d, "kit.figcraft");
    let mut lib = Session::new();
    ex(&mut lib, "style.create", json!({"type": "paint", "name": "Brand", "value": [{"type": "solid", "color": "#ff0000"}]}));
    let f = idv(&ex(&mut lib, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 20, "name": "Button"})));
    ex(&mut lib, "style.apply", json!({"ids": [f], "style": "Brand"}));
    let button = idv(&ex(&mut lib, "component.create", json!({"ids": [f]})));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let placed = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Button", "x": 0, "y": 0})));
    ex(&mut lib, "style.update", json!({"style": "Brand", "value": [{"type": "solid", "color": "#00ff00"}]}));
    ex(&mut lib, "node.set", json!({"id": button, "props": {"opacity": 0.5}}));
    republish(&mut lib);
    let (comp, style) = (rows(&mut s, json!({}), "components"), rows(&mut s, json!({}), "styles"));
    assert_eq!((comp.len(), style.len()), (1, 1), "{comp:?} {style:?}");

    ex(&mut s, "library.acceptUpdates", json!({"assets": [comp[0]["asset"]]}));
    assert!(s.doc().unwrap().node(placed).unwrap().opacity < 1.0, "the component's change came in");
    assert_eq!(fill(&s, placed), "FF0000", "the style's older look stays");
    let linked = |s: &Session| s.doc().unwrap().node(placed).unwrap().styles.fill.clone();
    assert!(linked(&s).is_some(), "and its link");
    assert_eq!(rows(&mut s, json!({}), "styles").len(), 1, "the style stays offered");

    ex(&mut s, "library.acceptUpdates", json!({"assets": [style[0]["asset"]]}));
    assert_eq!(fill(&s, placed), "00FF00", "the style's update reaches the layer");
    assert!(linked(&s).is_some());
    assert_eq!(ex(&mut s, "library.updates", json!({}))["count"], 0);
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

/// A paint style binds a variable whose Dark value changes, and a component in Dark mode uses the
/// style: accepting the component alone keeps the variable's older value and the style's link,
/// and accepting the variable then reaches the component.
#[test]
fn accepting_a_component_keeps_its_style_link_in_a_mode_whose_value_is_kept() {
    let d = dir("kept-mode-style");
    let path = path_in(&d, "kit.figcraft");
    let mut lib = Session::new();
    ex(&mut lib, "variable.createCollection", json!({"name": "Theme", "modes": ["Light", "Dark"]}));
    ex(&mut lib, "variable.create", json!({"collection": "Theme", "name": "bg", "type": "color", "values": {"Light": "#ffffff", "Dark": "#000000"}}));
    ex(&mut lib, "style.create", json!({"type": "paint", "name": "Brand", "value": [{"type": "solid", "color": "#ffffff"}]}));
    ex(&mut lib, "style.bind", json!({"style": "Brand", "field": "fill", "variable": "bg"}));
    let f = idv(&ex(&mut lib, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 20, "name": "Button"})));
    ex(&mut lib, "variable.setMode", json!({"ids": [f], "collection": "Theme", "mode": "Dark"}));
    ex(&mut lib, "style.apply", json!({"ids": [f], "style": "Brand"}));
    let button = idv(&ex(&mut lib, "component.create", json!({"ids": [f]})));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let placed = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Button", "x": 0, "y": 0})));
    assert_eq!(fill(&s, placed), "000000");
    ex(&mut lib, "variable.set", json!({"variable": "bg", "mode": "Dark", "value": "#333333"}));
    ex(&mut lib, "node.set", json!({"id": button, "props": {"opacity": 0.5}}));
    republish(&mut lib);
    let (comp, vars) = (rows(&mut s, json!({}), "components"), rows(&mut s, json!({}), "variables"));
    assert_eq!((comp.len(), vars.len()), (1, 1), "{comp:?} {vars:?}");

    ex(&mut s, "library.acceptUpdates", json!({"assets": [comp[0]["asset"]]}));
    let linked = |s: &Session| s.doc().unwrap().node(placed).unwrap().styles.fill.clone();
    assert_eq!(fill(&s, placed), "000000", "the variable's older Dark value stays");
    assert!(linked(&s).is_some(), "and the style's link");
    ex(&mut s, "library.acceptUpdates", json!({"assets": [vars[0]["asset"]]}));
    assert_eq!(fill(&s, placed), "333333", "the variable's update reaches the component");
    assert!(linked(&s).is_some());
    assert_eq!(ex(&mut s, "library.updates", json!({}))["count"], 0);
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

/// A text style kept at its older size: the accepted component's text takes it, and a text layer
/// elsewhere whose size is its own change on top of the style keeps that size.
#[test]
fn accepting_a_component_leaves_other_layers_text_changes_alone() {
    let d = dir("kept-text-style");
    let path = path_in(&d, "kit.figcraft");
    let mut lib = Session::new();
    let f = idv(&ex(&mut lib, "frame.create", json!({"x": 0, "y": 0, "width": 80, "height": 40, "name": "Button"})));
    let t = idv(&ex(&mut lib, "text.create", json!({"text": "Go", "x": 0, "y": 0, "parent": f})));
    ex(&mut lib, "node.set", json!({"id": t, "props": {"fontSize": 14}}));
    ex(&mut lib, "style.create", json!({"type": "text", "name": "Body", "from": t}));
    ex(&mut lib, "style.apply", json!({"ids": [t], "style": "Body"}));
    let button = idv(&ex(&mut lib, "component.create", json!({"ids": [f]})));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let placed = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Button", "x": 0, "y": 0})));
    let mine = idv(&ex(&mut s, "text.create", json!({"text": "Mine", "x": 0, "y": 100})));
    ex(&mut s, "select.set", json!({"ids": [mine]}));
    ex(&mut s, "library.applyStyle", json!({"library": lid, "style": "Body"}));
    ex(&mut s, "node.set", json!({"id": mine, "props": {"fontSize": 20}}));
    // The library's Body grows to 20, and the Button changes too.
    let big = idv(&ex(&mut lib, "text.create", json!({"text": "Big", "x": 0, "y": 100})));
    ex(&mut lib, "node.set", json!({"id": big, "props": {"fontSize": 20}}));
    ex(&mut lib, "style.update", json!({"style": "Body", "from": big}));
    ex(&mut lib, "node.set", json!({"id": button, "props": {"opacity": 0.5}}));
    republish(&mut lib);
    let comp = rows(&mut s, json!({}), "components");
    assert_eq!((comp.len(), rows(&mut s, json!({}), "styles").len()), (1, 1));

    ex(&mut s, "library.acceptUpdates", json!({"assets": [comp[0]["asset"]]}));
    let doc = s.doc().unwrap();
    let text = |id: NodeId| doc.node(id).and_then(|n| n.kind.text()).map(|t| (t.style.font_size, t.style.style_id.is_some()));
    let go = doc.subtree(placed).into_iter().find_map(text);
    assert_eq!(go, Some((14.0, true)), "the component's text keeps the style's older size and its link");
    assert_eq!(text(mine), Some((20.0, true)), "a size changed on top of the style stays");
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

/// A text style changes only its paragraph spacing: accepting the component first keeps the older
/// spacing and the link, and accepting the style then brings the new spacing to its text.
#[test]
fn accepting_a_component_keeps_a_text_styles_older_paragraph_settings() {
    let d = dir("kept-paragraph");
    let path = path_in(&d, "kit.figcraft");
    let mut lib = Session::new();
    let f = idv(&ex(&mut lib, "frame.create", json!({"x": 0, "y": 0, "width": 80, "height": 40, "name": "Button"})));
    let t = idv(&ex(&mut lib, "text.create", json!({"text": "Go", "x": 0, "y": 0, "parent": f})));
    ex(&mut lib, "node.set", json!({"id": t, "props": {"paragraphSpacing": 8}}));
    ex(&mut lib, "style.create", json!({"type": "text", "name": "Body", "from": t}));
    ex(&mut lib, "style.apply", json!({"ids": [t], "style": "Body"}));
    let button = idv(&ex(&mut lib, "component.create", json!({"ids": [f]})));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let placed = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Button", "x": 0, "y": 0})));
    // Only Body's paragraph spacing changes, and the Button changes too.
    let wide = idv(&ex(&mut lib, "text.create", json!({"text": "Wide", "x": 0, "y": 100})));
    ex(&mut lib, "node.set", json!({"id": wide, "props": {"paragraphSpacing": 16}}));
    ex(&mut lib, "style.update", json!({"style": "Body", "from": wide}));
    ex(&mut lib, "node.set", json!({"id": button, "props": {"opacity": 0.5}}));
    republish(&mut lib);
    let (comp, style) = (rows(&mut s, json!({}), "components"), rows(&mut s, json!({}), "styles"));
    assert_eq!((comp.len(), style.len()), (1, 1), "{comp:?} {style:?}");
    let text = |s: &Session| {
        let doc = s.doc().unwrap();
        doc.subtree(placed).into_iter().find_map(|i| doc.node(i)?.kind.text().map(|t| (t.paragraph_spacing, t.style.style_id.is_some())))
    };
    assert_eq!(text(&s), Some((8.0, true)));

    ex(&mut s, "library.acceptUpdates", json!({"assets": [comp[0]["asset"]]}));
    assert!(s.doc().unwrap().node(placed).unwrap().opacity < 1.0, "the component's change came in");
    assert_eq!(text(&s), Some((8.0, true)), "the style's older spacing stays, and its link");
    assert_eq!(rows(&mut s, json!({}), "styles").len(), 1, "the style stays offered");
    ex(&mut s, "library.acceptUpdates", json!({"assets": [style[0]["asset"]]}));
    assert_eq!(text(&s), Some((16.0, true)), "the style's update reaches the text");
    assert_eq!(ex(&mut s, "library.updates", json!({}))["count"], 0);
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

/// The page uses a library variable through a style's binding and another through an alias: both
/// count as used on the page.
#[test]
fn assets_a_page_uses_through_styles_and_aliases_are_on_the_page() {
    let d = dir("indirect");
    let path = path_in(&d, "kit.figcraft");
    let mut lib = Session::new();
    ex(&mut lib, "variable.createCollection", json!({"name": "Theme"}));
    ex(&mut lib, "variable.create", json!({"collection": "Theme", "name": "base", "type": "color", "value": "#ff0000"}));
    ex(&mut lib, "variable.create", json!({"collection": "Theme", "name": "deep", "type": "color", "value": "#ff0000"}));
    ex(&mut lib, "variable.create", json!({"collection": "Theme", "name": "accent", "type": "color", "value": "#000000"}));
    ex(&mut lib, "variable.set", json!({"variable": "accent", "value": {"alias": "deep"}}));
    ex(&mut lib, "style.create", json!({"type": "paint", "name": "Brand", "value": [{"type": "solid", "color": "#ff0000"}]}));
    ex(&mut lib, "style.bind", json!({"style": "Brand", "field": "fill", "variable": "base"}));
    let lid = ex(&mut lib, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    let a = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 40, "height": 40})));
    ex(&mut s, "select.set", json!({"ids": [a]}));
    ex(&mut s, "library.applyStyle", json!({"library": lid, "style": "Brand"}));
    let b = idv(&ex(&mut s, "shape.rectangle", json!({"x": 100, "y": 0, "width": 40, "height": 40})));
    ex(&mut s, "library.bindVariable", json!({"library": lid, "variable": "accent", "field": "fill", "ids": [b]}));
    // Only what is read underneath changes.
    ex(&mut lib, "variable.set", json!({"variable": "base", "value": "#00ff00"}));
    ex(&mut lib, "variable.set", json!({"variable": "deep", "value": "#00ff00"}));
    republish(&mut lib);
    let mut all: Vec<Value> = rows(&mut s, json!({}), "variables").into_iter().map(|r| r["name"].clone()).collect();
    all.sort_by_key(|v| v.to_string());
    assert_eq!(all, [json!("base"), json!("deep")]);
    let on_page = rows(&mut s, json!({"page": true}), "variables");
    assert_eq!(on_page.len(), 2, "both reach the page: {on_page:?}");
    // On another page, neither does.
    ex(&mut s, "page.add", json!({"name": "Empty"}));
    assert!(rows(&mut s, json!({"page": true}), "variables").is_empty());
    let _ = std::fs::remove_dir_all(&d);
}
