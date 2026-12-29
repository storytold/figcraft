//! What a file counts of a library's variable modes for the library's analytics: setting a mode
//! of a library collection on a layer inserts it, as do pasting and duplicating content that sets
//! it; the layers that set each mode are reported beside the variables, under a key no variable
//! has. An instance's own modes count as its own; the layers in it and local collections count
//! nothing.

use serde_json::{Value, json};

use crate::Session;
use crate::components::tests::{ex, idv};
use crate::library_server::{asset_usage, is_mode_key, mode_key};
use figcraft_doc::{AssetCount, NodeId, PublishedLibrary};

/// A file whose library publishes a Theme collection (modes Light and Dark) and a Card, and a
/// second file that uses it: the second session, the library's id and the keys of Light and Dark.
fn user() -> (Session, String, String, String) {
    let mut a = Session::new();
    let coll = ex(&mut a, "variable.createCollection", json!({"name": "Theme"}));
    ex(&mut a, "variable.renameMode", json!({"collection": coll["id"], "mode": "Mode 1", "name": "Light"}));
    ex(&mut a, "variable.addMode", json!({"collection": coll["id"], "name": "Dark"}));
    ex(&mut a, "variable.create", json!({"name": "Surface", "type": "color", "collection": coll["id"], "value": "#FFFFFF"}));
    let card = idv(&ex(&mut a, "frame.create", json!({"x": 0, "y": 100, "width": 100, "height": 40, "name": "Card"})));
    ex(&mut a, "component.create", json!({"ids": [card.0]}));
    ex(&mut a, "library.publish", json!({}));
    let lib: PublishedLibrary = a.doc().unwrap().published.as_deref().unwrap().clone();
    let c = lib.doc.variables.collections.iter().find(|c| c.name == "Theme").unwrap();
    let key = |name: &str| mode_key(&c.id, &c.find_mode(name).unwrap().id);
    let (light, dark) = (key("Light"), key("Dark"));
    let path = std::env::temp_dir().join(format!("figcraft-mode-counts-{}-{:?}.figcraft", std::process::id(), std::thread::current().id()));
    ex(&mut a, "file.save", json!({"path": path.to_string_lossy()}));
    let mut b = Session::new();
    let id = ex(&mut b, "library.add", json!({"path": path.to_string_lossy()}))["id"].as_str().unwrap().to_string();
    (b, id, light, dark)
}

fn frame(s: &mut Session, x: i32) -> NodeId {
    idv(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": 40, "height": 40})))
}

fn set(s: &mut Session, lib: &str, mode: &str, ids: &[NodeId]) -> Value {
    let ids: Vec<u64> = ids.iter().map(|i| i.0).collect();
    ex(s, "library.setVariableMode", json!({"library": lib, "collection": "Theme", "mode": mode, "ids": ids}))
}

/// The insertions `s` keeps for `key`.
fn inserted(s: &Session, key: &str) -> u32 {
    s.doc().unwrap().libraries.asset_counts.iter().find(|c: &&AssetCount| c.key == key).map_or(0, |c| c.inserted)
}

/// How many layers `s` reports setting `key`.
fn layers(s: &Session, lib: &str, key: &str) -> u32 {
    let usage = asset_usage(s.doc().unwrap(), lib).unwrap();
    usage.variables.iter().find(|v| v.0 == key).map_or(0, |v| v.1)
}

#[test]
fn setting_a_library_mode_counts_once_per_layer_that_takes_it() {
    let (mut s, lib, light, dark) = user();
    let (one, two) = (frame(&mut s, 0), frame(&mut s, 100));
    set(&mut s, &lib, "Dark", &[one, two]);
    assert_eq!((inserted(&s, &dark), inserted(&s, &light)), (2, 0));
    set(&mut s, &lib, "Dark", &[one]);
    assert_eq!(inserted(&s, &dark), 2, "a layer on it already adds nothing");
    let local = s.doc().unwrap().libraries.collections[0].local.clone();
    ex(&mut s, "variable.setMode", json!({"ids": [one.0], "collection": local, "mode": "Light"}));
    assert_eq!(inserted(&s, &light), 1, "variable.setMode on the library copy counts too");
    ex(&mut s, "variable.setMode", json!({"ids": [one.0], "collection": local, "mode": null}));
    assert_eq!((inserted(&s, &dark), inserted(&s, &light)), (2, 1), "Auto inserts nothing and detaches nothing");
    assert!(s.doc().unwrap().libraries.asset_counts.iter().all(|c| c.detached == 0));
    ex(&mut s, "edit.undo", json!({}));
    ex(&mut s, "edit.undo", json!({}));
    assert_eq!(inserted(&s, &light), 0, "an undo takes its count back");
}

#[test]
fn layers_setting_each_mode_are_reported_beside_the_variables() {
    let (mut s, lib, light, dark) = user();
    let (one, two, three) = (frame(&mut s, 0), frame(&mut s, 100), frame(&mut s, 200));
    set(&mut s, &lib, "Dark", &[one, two]);
    set(&mut s, &lib, "Light", &[three]);
    assert_eq!((layers(&s, &lib, &dark), layers(&s, &lib, &light)), (2, 1));
    let usage = asset_usage(s.doc().unwrap(), &lib).unwrap();
    assert!(usage.variables.iter().all(|(k, _)| is_mode_key(k)), "no variable is bound, only modes set: {usage:?}");
    assert!(usage.variables.iter().all(|(k, _)| k.len() <= 64), "keys fit a server's limit");
    // The page's own mode is a layer's too; a local collection's mode isn't the library's.
    set(&mut s, &lib, "Dark", &[]);
    assert_eq!(layers(&s, &lib, &dark), 3);
    let mine = ex(&mut s, "variable.createCollection", json!({"name": "Mine"}));
    ex(&mut s, "variable.addMode", json!({"collection": mine["id"], "name": "Other"}));
    let before = s.doc().unwrap().libraries.asset_counts.clone();
    ex(&mut s, "variable.setMode", json!({"ids": [one.0], "collection": mine["id"], "mode": "Other"}));
    assert_eq!(s.doc().unwrap().libraries.asset_counts, before);
    assert_eq!(asset_usage(s.doc().unwrap(), &lib).unwrap().variables.len(), 2);
}

#[test]
fn duplicating_counts_the_modes_content_sets_and_an_instance_counts_its_own() {
    let (mut s, lib, _, dark) = user();
    let one = frame(&mut s, 0);
    set(&mut s, &lib, "Dark", &[one]);
    ex(&mut s, "select.set", json!({"ids": [one.0]}));
    ex(&mut s, "edit.duplicate", json!({}));
    assert_eq!((inserted(&s, &dark), layers(&s, &lib, &dark)), (2, 2), "the copy sets it too");
    // A mode set on an instance is its own; the layers in it aren't counted.
    let card = idv(&ex(&mut s, "library.place", json!({"library": lib, "component": "Card", "x": 0, "y": 300})));
    set(&mut s, &lib, "Dark", &[card]);
    assert_eq!((inserted(&s, &dark), layers(&s, &lib, &dark)), (3, 3));
    ex(&mut s, "select.set", json!({"ids": [card.0]}));
    ex(&mut s, "edit.duplicate", json!({}));
    assert_eq!((inserted(&s, &dark), layers(&s, &lib, &dark)), (4, 4));
}

/// A local Panel whose Content frame is a slot, and an instance of it: the instance and its copy
/// of the slot.
fn panel(s: &mut Session) -> (NodeId, NodeId) {
    let f = idv(&ex(s, "frame.create", json!({"x": 0, "y": 500, "width": 200, "height": 100, "name": "Panel"})));
    let content = idv(&ex(s, "frame.create", json!({"x": 0, "y": 0, "width": 200, "height": 100, "parent": f.0, "name": "Content"})));
    let main = idv(&ex(s, "component.create", json!({"ids": [f.0]})));
    ex(s, "component.makeSlot", json!({"id": content.0}));
    let i = idv(&ex(s, "instance.create", json!({"component": main.0, "x": 0, "y": 700})));
    let slot = s.doc().unwrap().node(i).unwrap().children[0];
    (i, slot)
}

#[test]
fn an_instance_placed_in_a_slots_content_counts_on_its_own() {
    let (mut s, lib, _, dark) = user();
    let (i, slot) = panel(&mut s);
    let chip = idv(&ex(&mut s, "frame.create", json!({"x": 400, "y": 0, "width": 40, "height": 20, "name": "Chip"})));
    let chip = idv(&ex(&mut s, "component.create", json!({"ids": [chip.0]})));
    ex(&mut s, "instance.slotInsert", json!({"id": i.0, "slot": "Content", "component": chip.0, "replace": true}));
    let inner = s.doc().unwrap().node(slot).unwrap().children[0];
    assert!(!crate::components::inside_instance(s.doc().unwrap(), inner), "slot content stands alone");
    set(&mut s, &lib, "Dark", &[inner]);
    assert_eq!((inserted(&s, &dark), layers(&s, &lib, &dark)), (1, 1), "its layer and its insertion both count");
    ex(&mut s, "select.set", json!({"ids": [inner.0]}));
    ex(&mut s, "edit.duplicate", json!({}));
    assert_eq!((inserted(&s, &dark), layers(&s, &lib, &dark)), (2, 2), "a copy of it in the slot counts too");
}

#[test]
fn a_layer_inside_an_instance_counts_no_insertion() {
    let (mut s, lib, _, dark) = user();
    let (_, slot) = panel(&mut s);
    assert!(crate::components::inside_instance(s.doc().unwrap(), slot));
    set(&mut s, &lib, "Dark", &[slot]);
    assert_eq!((inserted(&s, &dark), layers(&s, &lib, &dark)), (0, 0), "the instance's layers aren't counted");
    // A duplicate of a layer inside an instance is still inside it, so it counts nothing either.
    let before = s.doc().unwrap().libraries.asset_counts.clone();
    let parent = s.doc().unwrap().node(slot).unwrap().parent.unwrap();
    let doc = s.doc_mut().unwrap();
    let copy = crate::components::copy_in_file(doc, slot, parent, None).unwrap();
    crate::library::count_inserted(doc, &[copy]);
    assert_eq!(s.doc().unwrap().libraries.asset_counts, before);
    assert_eq!(layers(&s, &lib, &dark), 0);
}
