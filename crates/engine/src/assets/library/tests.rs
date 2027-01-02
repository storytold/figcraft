//! Local libraries: publish, enable, place, update, read-only copies, damaged files.

use super::*;
use crate::components::mirror_issues;
use crate::{EngineError, Session};
use serde_json::{Value, json};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    match s.execute(cmd, &p) {
        Ok(v) => v,
        Err(e) => panic!("{cmd} {p}: {e}"),
    }
}

fn idv(v: &Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

fn node(s: &Session, id: NodeId) -> Node {
    s.doc().unwrap().node(id).unwrap().clone()
}

fn fill(s: &Session, id: NodeId) -> String {
    node(s, id).fills.first().and_then(|p| p.solid_color()).map(|c| c.to_hex()).unwrap_or_default()
}

fn chars(s: &Session, id: NodeId) -> String {
    node(s, id).kind.text().map(|t| t.characters.clone()).unwrap_or_default()
}

fn healthy(s: &Session) {
    let doc = s.doc().unwrap();
    assert!(doc.validate().is_empty(), "{:?}", doc.validate());
    assert!(mirror_issues(doc).is_empty(), "{:?}", mirror_issues(doc));
}

/// A scratch directory for one test.
fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("figcraft-lib-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn path_str(p: &std::path::Path) -> String {
    p.to_string_lossy().into_owned()
}

fn dirty_library_document() -> (Document, NodeId) {
    let mut doc = Document::new("Dirty library cache");
    let store = doc.ensure_library_store();
    let remote = doc.alloc_id();
    doc.insert(Node::new(remote, NodeKind::Frame, "Remote", 10.0, 10.0), store, None).unwrap();
    (doc, remote)
}

/// An imported cache is dirty until the first edit; that alone is no edit of the library copies.
#[test]
fn read_only_allows_unchanged_predirty_remote_nodes() {
    let (before, remote) = dirty_library_document();
    assert!(before.dirty().contains(&remote));

    let mut after = before.clone();
    after.add_page("Unrelated page");
    assert!(after.dirty().contains(&remote), "the imported remote node remains in the pending dirty set");
    check_read_only("page.add", &before, &after).unwrap();

    let mut edited = before.clone();
    edited.get_mut(remote).unwrap().opacity = 0.5;
    assert_eq!(check_read_only("node.set", &before, &edited), Err(READ_ONLY.into()));

    let mut moved = before.clone();
    moved.reparent(remote, before.first_page().unwrap(), None).unwrap();
    assert_eq!(check_read_only("node.reparent", &before, &moved), Err(READ_ONLY.into()));

    let mut deleted = before.clone();
    deleted.remove(remote).unwrap();
    assert_eq!(check_read_only("edit.delete", &before, &deleted), Err(READ_ONLY.into()));
}

/// The library file's layers.
struct Kit {
    button: NodeId,
    label: NodeId,
    card: NodeId,
}

/// A library file: "Button" (blue, "OK" label, its fill linked to the "Brand" paint style) and
/// "Card" (a frame holding a Button instance), plus a private "_Draft" component.
fn kit(s: &mut Session) -> Kit {
    let f = idv(&ex(s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 40, "name": "Button"})));
    let label = idv(&ex(s, "text.create", json!({"text": "OK", "x": 10, "y": 10, "parent": f, "props": {"name": "Label"}})));
    ex(s, "node.set", json!({"id": f, "props": {"fill": "#0000ff"}}));
    ex(s, "style.create", json!({"type": "paint", "name": "Brand", "from": f}));
    let button = idv(&ex(s, "component.create", json!({"ids": [f]})));
    let c = idv(&ex(s, "frame.create", json!({"x": 0, "y": 100, "width": 200, "height": 100, "name": "Card"})));
    ex(s, "instance.create", json!({"component": button, "x": 10, "y": 10, "parent": c}));
    let card = idv(&ex(s, "component.create", json!({"ids": [c]})));
    let d = idv(&ex(s, "frame.create", json!({"x": 300, "y": 0, "width": 10, "height": 10, "name": "_Draft"})));
    ex(s, "component.create", json!({"ids": [d]}));
    Kit { button, label, card }
}

/// Publish the active document and save it to `path`; returns the library id.
fn publish_to(s: &mut Session, path: &str) -> String {
    let r = ex(s, "library.publish", json!({"description": "Kit"}));
    ex(s, "file.saveAs", json!({"path": path}));
    r["id"].as_str().unwrap().to_string()
}

/// `publish_manifest_roundtrip`: the file saved and read back keeps the manifest.
fn saved_and_read_back(doc: &Document, lib: &PublishedLibrary) {
    let m = &lib.manifest;
    // Saved and read back: the author's file and a reader of the library see the same manifest.
    let bytes = figcraft_format::save_bytes(doc, None).unwrap();
    let (back, issues) = figcraft_format::load_bytes(&bytes).unwrap();
    assert!(issues.is_empty(), "{issues:?}");
    assert_eq!(back.published.as_ref().map(|p| &p.manifest), Some(m));
    let read = figcraft_format::read_library(std::io::Cursor::new(&bytes)).unwrap().unwrap();
    assert_eq!(read.manifest, *m);
    assert_eq!(read.doc.node_count(), lib.doc.node_count());
    // Older files and files never published have no library; readers that don't know libraries
    // are unaffected (the entries are extra archive members).
    let plain = figcraft_format::save_bytes(&Document::new("x"), None).unwrap();
    assert!(figcraft_format::read_library(std::io::Cursor::new(&plain)).unwrap().is_none());
    assert!(figcraft_format::load_bytes(&plain).unwrap().0.published.is_none());
}

/// `publish_manifest_roundtrip`: a republish bumps only what changed.
fn republish_bumps_touched(s: &mut Session, k: &Kit) {
    // Nothing changed: refused. A change bumps only what it touches (and what uses it).
    let e = s.execute("library.publish", &json!({})).unwrap_err();
    assert!(e.to_string().contains("no changes"), "{e}");
    ex(s, "node.set", json!({"id": k.card, "props": {"fill": "#eeeeee"}}));
    let r = ex(s, "library.publish", json!({}));
    assert_eq!(r["version"], 2);
    let m = s.doc().unwrap().published.clone().unwrap().manifest.clone();
    assert_eq!(m.component(k.card).map(|a| a.version), Some(2));
    assert_eq!(m.component(k.button).map(|a| a.version), Some(1), "untouched assets keep their version");
    assert_eq!(m.description, "Our kit", "the description carries over");
    // Excluding an asset; a used component still comes along (not offered).
    let r = ex(s, "library.publish", json!({"exclude": ["Button"]}));
    assert_eq!(r["components"], 1);
    let m = s.doc().unwrap().published.clone().unwrap().manifest.clone();
    assert!(m.component(k.button).is_some_and(|a| !a.published));
    // Unknown assets are an error, not ignored.
    assert!(s.execute("library.publish", &json!({"include": ["Nope"]})).is_err());
    assert!(s.execute("library.publish", &json!({"include": "Button"})).is_err());
    // Undo takes the publish back.
    s.undo().unwrap();
    assert_eq!(s.doc().unwrap().published.as_ref().map(|p| p.manifest.version), Some(2));
}

#[test]
fn publish_manifest_roundtrip() {
    let mut s = Session::new();
    let k = kit(&mut s);
    let r = ex(&mut s, "library.publish", json!({"description": "Our kit"}));
    assert_eq!(r["version"], 1);
    assert_eq!((r["components"].as_u64(), r["styles"].as_u64()), (Some(2), Some(1)), "{r}");
    let doc = s.doc().unwrap();
    let lib = doc.published.clone().unwrap();
    let m = &lib.manifest;
    assert!(figcraft_format::is_valid_library_id(&m.id));
    assert_eq!(m.description, "Our kit");
    assert!(m.component(k.button).is_some_and(|a| a.published && a.version == 1));
    assert!(m.component(k.card).is_some_and(|a| a.published));
    assert!(m.components.iter().all(|a| a.name != "_Draft"), "names starting with _ stay private");
    // The snapshot holds the assets with the file's ids, and nothing else of the file.
    assert!(lib.doc.node(k.label).is_some());
    assert!(lib.doc.validate().is_empty());
    assert_eq!(lib.doc.styles.len(), 1);
    saved_and_read_back(doc, &lib);

    republish_bumps_touched(&mut s, &k);
}

/// Renaming only a component's page is a change to publish: readers file it under the new name.
#[test]
fn renaming_a_source_folder_republishes() {
    let mut s = Session::new();
    let k = kit(&mut s);
    ex(&mut s, "library.publish", json!({}));
    ex(&mut s, "page.rename", json!({"name": "Renamed"}));
    let r = ex(&mut s, "library.publish", json!({}));
    assert_eq!(r["version"], 2);
    let snap = s.doc().unwrap().published.clone().unwrap().doc.clone();
    assert_eq!(asset_folder(&snap, k.button).0.first().map(String::as_str), Some("Renamed"));
}

/// `add_place_and_update_keep_overrides`: library copies refuse every edit and roll back.
fn assert_remote_read_only(s: &mut Session, b: NodeId, remote_button: NodeId) {
    let unchanged = s.doc().unwrap().clone();
    let e = s.execute("node.set", &json!({"id": remote_button, "props": {"fill": "#ff0000"}})).unwrap_err();
    assert!(e.to_string().contains("can't be edited"), "{e}");
    assert_eq!(s.doc().unwrap(), &unchanged, "a refused remote edit rolls back");
    for (cmd, args) in
        [("node.reparent", json!({"ids": [remote_button], "parent": s.page().unwrap()})), ("edit.delete", json!({"ids": [remote_button]}))]
    {
        assert!(s.execute(cmd, &args).is_err(), "{cmd} must preserve read-only copies");
        assert_eq!(s.doc().unwrap(), &unchanged, "refused {cmd} rolls back");
    }
    let style = s.doc().unwrap().styles[0].id.clone();
    assert!(s.execute("style.update", &json!({"style": style, "name": "Mine"})).is_err());
    assert!(s.execute("style.delete", &json!({"style": style})).is_err());
    assert!(s.execute("select.set", &json!({"ids": [remote_button]})).is_err(), "library copies can't be selected");
    assert!(s.doc().unwrap().pages.contains(&s.page().unwrap()));
    assert!(s.execute("component.pushChanges", &json!({"id": b})).is_err());
    assert_eq!(fill(s, remote_button), "0000FF");
}

/// `add_place_and_update_keep_overrides`: the library changes and publishes; the copies follow. Returns the Card's instance.
fn library_updates_flow(s: &mut Session, lib: &mut Session, k: &Kit, lid: &str, [b, b_label, remote_button, main]: [NodeId; 4]) -> NodeId {
    // The library changes the Button (fill via its style, and its label) and publishes again.
    ex(lib, "style.update", json!({"style": "Brand", "value": "#00ff00"}));
    ex(lib, "text.set", json!({"id": k.label, "characters": "Go"}));
    ex(lib, "library.publish", json!({}));
    ex(lib, "file.save", json!({}));

    let u = ex(s, "library.updates", json!({}));
    assert_eq!(u["count"], 3, "Button, Card and the style: {u}");
    let label_ids: Vec<NodeId> = s.doc().unwrap().subtree(b);
    ex(s, "library.acceptUpdates", json!({}));
    assert_eq!(fill(s, b), "00FF00", "the instance follows the updated main");
    assert_eq!(chars(s, b_label), "Buy", "its override is kept");
    assert_eq!(s.doc().unwrap().subtree(b), label_ids, "layer ids are kept");
    assert_eq!(fill(s, remote_button), "00FF00");
    let style = s.doc().unwrap().styles[0].clone();
    assert!(matches!(&style.kind, StyleKind::Paint { paints } if paints[0].solid_color().unwrap().to_hex() == "00FF00"));
    let doc = s.doc().unwrap();
    assert_eq!(doc.libraries.link(lid).map(|l| l.version), Some(2));
    // The Card's nested Button follows too.
    let card_inst = doc.nodes().find(|n| matches!(n.kind, NodeKind::Instance { component, .. } if component == main)).map(|n| n.id).unwrap();
    let nested = node(s, card_inst).children[0];
    assert_eq!(fill(s, nested), "00FF00");
    assert_eq!(ex(s, "library.updates", json!({}))["count"], 0);
    healthy(s);
    // A structural change: the Button gains a layer (the Card's nested Button too).
    ex(lib, "shape.ellipse", json!({"x": 80, "y": 10, "width": 8, "height": 8, "parent": k.button, "props": {"name": "Dot"}}));
    ex(lib, "library.publish", json!({}));
    ex(lib, "file.save", json!({}));
    ex(s, "library.acceptUpdates", json!({"ids": [lid]}));
    assert_eq!(node(s, b).children.len(), 2);
    assert_eq!(node(s, nested).children.len(), 2);
    assert_eq!(chars(s, b_label), "Buy", "overrides survive a structural update");
    assert_eq!(s.doc().unwrap().libraries.link(lid).map(|l| l.version), Some(3));
    healthy(s);
    // Overrides still work after the update; resetting shows the library's text.
    ex(s, "component.resetInstance", json!({"ids": [b]}));
    assert_eq!(chars(s, node(s, b).children[0]), "Go");
    card_inst
}

#[test]
fn update_review_distinguishes_older_snapshots_with_identical_manifests() {
    let mut s = Session::new();
    let k = kit(&mut s);
    ex(&mut s, "library.publish", json!({}));
    let mut lib = s.doc().unwrap().published.as_deref().unwrap().clone();
    let doc = Arc::make_mut(&mut lib.doc);
    let page = doc.pages[0];
    doc.node_mut(page).unwrap().guid = NodeGuid::ZERO;
    let before = release_token(&lib).unwrap();
    let bytes = crate::library_server::archive(&lib).unwrap();
    let reread = crate::library_server::read_archive(&bytes).unwrap();
    assert_eq!(release_token(&reread).unwrap(), before);
    Arc::make_mut(&mut lib.doc).node_mut(k.label).unwrap().name = "Caption".into();
    assert_ne!(release_token(&lib).unwrap(), before);
}

/// Reviewing updates shows each library's release note beside its name and version, and leaves
/// every update pending.
#[test]
fn update_review_shows_each_publishers_note() {
    let d = dir("notes");
    let mut s = Session::new();
    let mut libs = Vec::new();
    for (file, note) in [("alpha.figcraft", "Rounder buttons"), ("beta.figcraft", "New brand blue")] {
        let path = path_str(&d.join(file));
        let mut lib = Session::new();
        let k = kit(&mut lib);
        let lid = publish_to(&mut lib, &path);
        ex(&mut s, "library.add", json!({"path": path}));
        ex(&mut s, "library.place", json!({"library": lid, "component": "Button", "x": 0, "y": 0}));
        ex(&mut lib, "text.set", json!({"id": k.label, "characters": "Go"}));
        ex(&mut lib, "library.publish", json!({"description": note}));
        ex(&mut lib, "file.save", json!({}));
        libs.push((lid, note));
    }
    let review = |s: &mut Session| ex(s, "library.updates", json!({}));
    let first = review(&mut s);
    for (lid, note) in &libs {
        let row = first["libraries"].as_array().unwrap().iter().find(|l| l["id"] == *lid).unwrap_or_else(|| panic!("{lid} listed: {first}"));
        assert_eq!((row["description"].as_str(), row["version"].as_u64()), (Some(*note), Some(2)), "{row}");
        assert!(row["name"].as_str().is_some_and(|n| !n.is_empty()), "{row}");
    }
    assert_eq!(review(&mut s), first, "reviewing accepts nothing");
    let doc = s.doc().unwrap();
    assert!(libs.iter().all(|(lid, _)| doc.libraries.link(lid).map(|l| l.version) == Some(1)), "both revisions stay pending");
    let rows = first["libraries"].as_array().unwrap();
    libs.sort_by(|a, b| a.0.cmp(&b.0));
    let (first, second) = (&libs[0].0, &libs[1].0);
    for invalid in [json!(1), json!("unknown")] {
        assert!(s.execute("library.acceptUpdates", &json!({"ids": {first: 2, second: invalid}})).is_err());
        assert!(s.doc().unwrap().libraries.enabled.iter().all(|l| l.version == 1), "check both revisions before applying either");
    }
    let token = &rows.iter().find(|row| row["id"] == *first).unwrap()["release"];
    assert!(token.is_string());
    ex(&mut s, "library.acceptUpdates", json!({"ids": {first: token}}));
    let remaining = review(&mut s);
    assert_eq!(remaining["libraries"].as_array().unwrap().len(), 1);
    assert_eq!(remaining["libraries"][0]["id"], *second);
}

/// Detaching an instance of a library component counts it, for the library's analytics: kept with
/// the file and reported to the library's server with its usage.
fn detaching_a_library_instance_counts_it(s: &mut Session, d: &std::path::Path, lid: &str, inst: NodeId) {
    ex(s, "component.detach", json!({"ids": [inst]}));
    let detached = s.doc().unwrap().libraries.detached.clone();
    assert_eq!(detached.len(), 1, "{detached:?}");
    assert_eq!((detached[0].library.as_str(), detached[0].count), (lid, 1));
    let report = crate::library_server::detached(s.doc().unwrap(), lid).expect("a report");
    assert_eq!(report.components, [(detached[0].key, 1)]);
    let again = path_str(&d.join("app-detached.figcraft"));
    ex(s, "file.saveAs", json!({"path": again}));
    let mut t = Session::empty();
    ex(&mut t, "file.open", json!({"path": again}));
    assert_eq!(t.doc().unwrap().libraries.detached, detached, "kept with the file");
    // A plain frame detaches nothing (and counts nothing).
    assert!(s.execute("component.detach", &json!({"ids": [inst]})).is_err());
    assert_eq!(s.doc().unwrap().libraries.detached, detached);
}

/// Placing, duplicating, Alt-dragging, creating and pasting an instance of a library component
/// count it as inserted, for the library's analytics: kept with the file and reported with its
/// usage. Instances nested in another instance don't count; an instance in a duplicated frame does.
#[test]
fn inserting_library_instances_counts_them() {
    let d = dir("inserted");
    let lib_path = path_str(&d.join("kit.figcraft"));
    let mut lib = Session::new();
    kit(&mut lib);
    let lid = publish_to(&mut lib, &lib_path);
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": lib_path}));
    let counts = |s: &Session| -> Vec<u32> {
        let doc = s.doc().unwrap();
        let name = |key| doc.libraries.components.iter().find(|r| r.key == key).map(|r| r.root);
        let mut c: Vec<_> = doc.libraries.inserted.iter().map(|c| (name(c.key).and_then(|r| doc.node(r)).map(|n| n.name.clone()), c.count)).collect();
        c.sort();
        c.into_iter().map(|c| c.1).collect()
    };
    // The Card holds a Button: only the Card counts.
    let card = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Card", "x": 300, "y": 300})));
    assert_eq!(counts(&s), [1]);
    assert_eq!(node(&s, node(&s, card).parent.unwrap()).id, s.page().unwrap());
    let main = match node(&s, card).kind {
        NodeKind::Instance { component, .. } => component,
        _ => panic!("not an instance"),
    };
    ex(&mut s, "edit.duplicate", json!({"ids": [card]}));
    assert_eq!(counts(&s), [2], "duplicated");
    ex(&mut s, "instance.create", json!({"component": main, "x": 900, "y": 0}));
    assert_eq!(counts(&s), [3], "created from the copy");
    // A frame holding one, pasted: the instance inside counts.
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 600, "width": 400, "height": 400})));
    let inside = idv(&ex(&mut s, "instance.create", json!({"component": main, "x": 10, "y": 10, "parent": f})));
    assert_eq!(counts(&s), [4]);
    assert_eq!(node(&s, inside).parent, Some(f));
    ex(&mut s, "edit.copy", json!({"ids": [f]}));
    ex(&mut s, "edit.paste", json!({}));
    assert_eq!(counts(&s), [5], "pasted inside a frame");
    // Undo takes the count back with the insert.
    s.undo().unwrap();
    assert_eq!(counts(&s), [4]);
    // Alt-dragging a copy out counts once, however far it was dragged.
    ex(&mut s, "select.set", json!({"ids": [card]}));
    let bounds = s.doc().unwrap().world_bounds(card).unwrap();
    let (x, y) = (bounds.center().x, bounds.center().y);
    let ev = |kind, dx: f64| crate::tools::PointerEvent { alt: true, ..crate::tools::PointerEvent::at(kind, x + dx, y, 1.0) };
    s.pointer(&ev(crate::tools::PointerKind::Down, 0.0)).unwrap();
    for dx in [40.0, 80.0, 120.0] {
        s.pointer(&ev(crate::tools::PointerKind::Move, dx)).unwrap();
    }
    s.pointer(&ev(crate::tools::PointerKind::Up, 120.0)).unwrap();
    assert_eq!(counts(&s), [5], "Alt-dragged");
    let report = crate::library_server::inserted(s.doc().unwrap(), &lid).expect("a report");
    assert_eq!(report.components.iter().map(|c| c.1).collect::<Vec<_>>(), [5]);
    // Kept with the file.
    let saved = path_str(&d.join("app.figcraft"));
    ex(&mut s, "file.saveAs", json!({"path": saved}));
    let mut t = Session::empty();
    ex(&mut t, "file.open", json!({"path": saved}));
    assert_eq!(t.doc().unwrap().libraries.inserted, s.doc().unwrap().libraries.inserted);
    // Local components count nothing.
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 10, "height": 10, "name": "Mine"})));
    let mine = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    ex(&mut s, "instance.create", json!({"component": mine, "x": 50, "y": 0}));
    assert_eq!(counts(&s), [5]);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn add_place_and_update_keep_overrides() {
    let d = dir("flow");
    let lib_path = path_str(&d.join("kit.figcraft"));
    let mut lib = Session::new();
    let k = kit(&mut lib);
    let lid = publish_to(&mut lib, &lib_path);

    let mut s = Session::new();
    let r = ex(&mut s, "library.add", json!({"path": lib_path}));
    assert_eq!(r["id"], lid.as_str());
    assert_eq!(r["components"].as_array().map(Vec::len), Some(2));
    let list = ex(&mut s, "library.list", json!({"assets": true}));
    assert_eq!(list["libraries"][0]["updates"], 0);
    assert_eq!(list["libraries"][0]["components"].as_array().map(Vec::len), Some(2));

    // Place the Card: it comes with the Button it uses and the style the Button links to.
    let r = ex(&mut s, "library.place", json!({"library": lid, "component": "Card", "x": 300, "y": 300}));
    let inst = idv(&r);
    let main = id_of(&r["component"]).unwrap();
    {
        let doc = s.doc().unwrap();
        assert!(doc.is_remote(main) && !doc.is_remote(inst));
        assert!(!doc.pages.contains(&doc.library_store().unwrap()), "the store is not a page");
        assert_eq!(doc.libraries.components.len(), 2, "Card and the Button it uses");
        assert_eq!(doc.styles.len(), 1);
        assert!(is_remote_style(doc, &doc.styles[0].id));
        assert!(local_components(doc).is_empty(), "library copies aren't local components");
    }
    healthy(&s);
    // Placing again reuses the copies.
    let r2 = ex(&mut s, "library.place", json!({"library": lid, "component": k.card.0, "x": 600, "y": 300}));
    assert_eq!(id_of(&r2["component"]), Some(main));
    assert_eq!(s.doc().unwrap().libraries.components.len(), 2);
    s.undo().unwrap();
    // A Button on its own, with its label overridden.
    let b = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Button", "x": 0, "y": 0})));
    let b_label = node(&s, b).children[0];
    ex(&mut s, "text.set", json!({"id": b_label, "characters": "Buy"}));
    assert!(node(&s, b_label).overrides.contains("characters"));
    assert_eq!(fill(&s, b), "0000FF");
    healthy(&s);

    // Library copies are read-only.
    let remote_button = match node(&s, b).kind {
        NodeKind::Instance { component, .. } => component,
        _ => panic!("not an instance"),
    };
    assert_remote_read_only(&mut s, b, remote_button);

    let card_inst = library_updates_flow(&mut s, &mut lib, &k, &lid, [b, b_label, remote_button, main]);

    // Saved and reopened, the document keeps its links, copies and records.
    let user_path = path_str(&d.join("app.figcraft"));
    ex(&mut s, "file.saveAs", json!({"path": user_path}));
    let mut t = Session::empty();
    ex(&mut t, "file.open", json!({"path": user_path}));
    healthy(&t);
    assert_eq!(t.doc().unwrap().libraries, s.doc().unwrap().libraries);

    detaching_a_library_instance_counts_it(&mut s, &d, &lid, card_inst);

    // Removing the library keeps the copies instances use and drops the rest.
    ex(&mut s, "library.remove", json!({"id": lid}));
    let doc = s.doc().unwrap();
    assert!(doc.libraries.enabled.is_empty());
    assert_eq!(doc.libraries.components.len(), 1, "only the Button is still used");
    assert!(doc.contains(remote_button) && !doc.contains(main));
    healthy(&s);
    let _ = std::fs::remove_dir_all(&d);
}

fn go_to_main(s: &mut Session, id: NodeId) -> Value {
    s.active = 0;
    ex(s, "component.goToMain", json!({"id": id}))
}

#[test]
fn going_to_a_library_main_opens_the_library_file() {
    let d = dir("go-to-main");
    let lib_path = path_str(&d.join("kit.figcraft"));
    let mut lib = Session::new();
    let k = kit(&mut lib);
    let mut chips = Vec::new();
    for (i, color) in ["#ff0000", "#00ff00"].iter().enumerate() {
        let f = idv(&ex(&mut lib, "frame.create", json!({"x": 400.0 + i as f64 * 100.0, "y": 0, "width": 60, "height": 20, "name": "Chip"})));
        ex(&mut lib, "node.set", json!({"id": f, "props": {"fill": color}}));
        chips.push(idv(&ex(&mut lib, "component.create", json!({"ids": [f]}))));
    }
    ex(&mut lib, "component.combineVariants", json!({"ids": chips}));
    let kit_page = lib.doc().unwrap().page_of(k.card).unwrap();
    ex(&mut lib, "page.add", json!({"name": "Notes"}));
    let lid = publish_to(&mut lib, &lib_path);

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": lib_path}));
    let card = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Card", "x": 0, "y": 0})));
    let nested_button = node(&s, card).children[0];
    let chip = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Chip", "x": 0, "y": 200})));
    ex(&mut s, "instance.setProperties", json!({"ids": [chip], "properties": {"Property 1": "Variant2"}}));
    s.ds_mut().unwrap().view.vw = 900.0;
    s.ds_mut().unwrap().view.vh = 500.0;
    let using = s.doc().unwrap().clone();

    let r = go_to_main(&mut s, card);
    assert_eq!((id_of(&r["id"]), r["index"].as_u64()), (Some(k.card), Some(1)), "{r}");
    let ds = s.ds().unwrap();
    assert_eq!(ds.path.as_deref(), Some(lib_path.as_str()));
    assert_eq!((ds.selection.clone(), ds.page), (vec![k.card], kit_page));
    assert_eq!((ds.view.vw, ds.view.vh), (900.0, 500.0), "the canvas it opens on is the one shown, so the fit stands");
    let shown = ds.doc.world_bounds(k.card).unwrap().center();
    assert_eq!((ds.view.cx, ds.view.cy), (shown.x, shown.y));
    // Return to instance brings the file the instance is in back to the front, on the instance,
    // fitted to the canvas as it is now (the window was resized while the library was shown).
    s.ds_mut().unwrap().view.vw = 1300.0;
    s.ds_mut().unwrap().view.vh = 760.0;
    let r = ex(&mut s, "component.returnToInstance", json!({}));
    assert_eq!((id_of(&r["id"]), r["index"].as_u64(), s.active), (Some(card), Some(0), 0), "{r}");
    let ds = s.ds().unwrap();
    assert_eq!(ds.selection, vec![card]);
    assert_eq!((ds.view.vw, ds.view.vh), (1300.0, 760.0), "the canvas it returns on is the one shown");
    let shown = ds.doc.world_bounds(card).unwrap().center();
    assert_eq!((ds.view.cx, ds.view.cy), (shown.x, shown.y));

    for (layer, main) in [(nested_button, k.button), (chip, chips[1])] {
        let r = go_to_main(&mut s, layer);
        assert_eq!((id_of(&r["id"]), r["index"].as_u64()), (Some(main), Some(1)), "{r}");
        assert_eq!(s.ds().unwrap().selection, vec![main]);
    }
    assert_eq!(s.docs.len(), 2, "the open library file comes to the front");
    assert_eq!(s.docs[0].doc.as_ref(), &using, "the file going there is unchanged");

    s.active = 1;
    ex(&mut s, "edit.delete", json!({"ids": [k.card]}));
    let r = go_to_main(&mut s, card);
    assert!(r["id"].is_null() && r["index"] == 1, "{r}");
    assert!(s.message.take().is_some_and(|m| m.contains("isn't in this file any more")));

    ex(&mut s, "file.close", json!({"index": 1, "force": true}));
    std::fs::rename(&lib_path, d.join("moved.figcraft")).unwrap();
    s.active = 0;
    let e = s.execute("component.goToMain", &json!({"id": card})).unwrap_err();
    assert!(e.to_string().contains("isn't at"), "{e}");
    assert_eq!(s.docs.len(), 1);

    let NodeKind::Instance { component: copy, .. } = node(&s, card).kind else { panic!("not an instance") };
    s.doc_mut().unwrap().libraries_mut().components.retain(|r| r.root != copy);
    let e = s.execute("component.goToMain", &json!({"id": card})).unwrap_err();
    assert!(e.to_string().contains("no link to its library"), "an imported copy without its record: {e}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn library_styles_apply_and_import_with_pages() {
    let d = dir("styles");
    let lib_path = path_str(&d.join("kit.figcraft"));
    let mut lib = Session::new();
    kit(&mut lib);
    let lid = publish_to(&mut lib, &lib_path);

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": lib_path}));
    let r = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})));
    let st = ex(&mut s, "library.applyStyle", json!({"library": lid, "style": "Brand", "ids": [r]}));
    let local = st["style"].as_str().unwrap().to_string();
    assert_eq!(node(&s, r).styles.fill.as_deref(), Some(local.as_str()));
    assert_eq!(fill(&s, r), "0000FF");
    // Applying it again reuses the copy.
    ex(&mut s, "library.applyStyle", json!({"library": lid, "style": "Brand", "ids": [r]}));
    assert_eq!(s.doc().unwrap().styles.len(), 1);
    assert!(s.execute("library.applyStyle", &json!({"library": lid, "style": "Nope", "ids": [r]})).is_err());
    let inst = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Card", "x": 0, "y": 100})));
    let path = path_str(&d.join("user.figcraft"));
    ex(&mut s, "file.saveAs", json!({"path": path}));

    // Importing that file's pages into another document brings the copies along.
    let mut t = Session::new();
    ex(&mut t, "file.import", json!({"path": path}));
    healthy(&t);
    let doc = t.doc().unwrap();
    assert_eq!(doc.libraries.components.len(), 2);
    assert!(doc.libraries.link(&lid).is_some());
    let copy = doc.nodes().find(|n| n.name == node(&s, inst).name && matches!(n.kind, NodeKind::Instance { .. }) && !doc.is_remote(n.id)).unwrap();
    let NodeKind::Instance { component, .. } = copy.kind else { panic!("not an instance") };
    assert!(doc.is_remote(component));
    let store_roots = |s: &Session| {
        let doc = s.doc().unwrap();
        doc.library_store().and_then(|id| doc.node(id)).map_or(0, |n| n.children.len())
    };
    assert_eq!(store_roots(&t), 2, "recorded copies are not copied twice");
    // A second import shares the copies it already has.
    ex(&mut t, "file.import", json!({"path": path}));
    healthy(&t);
    assert_eq!(t.doc().unwrap().libraries.components.len(), 2);
    assert_eq!(store_roots(&t), 2);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn bad_library_files_are_errors() {
    let d = dir("bad");
    let mut s = Session::new();
    let missing = path_str(&d.join("missing.figcraft"));
    assert!(matches!(s.execute("library.add", &json!({"path": missing})), Err(EngineError::Other(_))));
    let junk = d.join("junk.figcraft");
    std::fs::write(&junk, b"not a zip at all").unwrap();
    assert!(s.execute("library.add", &json!({"path": path_str(&junk)})).is_err());
    std::fs::write(&junk, b"{\"name\": \"json\"}").unwrap();
    assert!(s.execute("library.add", &json!({"path": path_str(&junk)})).is_err());
    // A FigCraft file that was never published.
    let plain = d.join("plain.figcraft");
    std::fs::write(&plain, figcraft_format::save_bytes(&Document::new("Plain"), None).unwrap()).unwrap();
    let e = s.execute("library.add", &json!({"path": path_str(&plain)})).unwrap_err();
    assert!(e.to_string().contains("no published library"), "{e}");
    // A truncated library (damaged entries are covered by the format crate's tests).
    let mut lib = Session::new();
    kit(&mut lib);
    ex(&mut lib, "library.publish", json!({}));
    let good = figcraft_format::save_bytes(lib.doc().unwrap(), None).unwrap();
    let cut = d.join("cut.figcraft");
    std::fs::write(&cut, &good[..good.len() / 2]).unwrap();
    assert!(s.execute("library.add", &json!({"path": path_str(&cut)})).is_err());
    // Oversized files are refused before they are read.
    let ok = d.join("ok.figcraft");
    std::fs::write(&ok, &good).unwrap();
    let mut cache = Cache::default();
    let e = cache.load_limited(&path_str(&ok), 16).unwrap_err();
    assert!(e.to_string().contains("too large"), "{e}");
    assert!(cache.load(&path_str(&ok)).is_ok());
    // Its own library can't be added to a file.
    let own = d.join("own.figcraft");
    ex(&mut lib, "file.saveAs", json!({"path": path_str(&own)}));
    assert!(lib.execute("library.add", &json!({"path": path_str(&own)})).is_err());
    // Commands naming no library fail cleanly, and nothing was enabled.
    for cmd in ["library.place", "library.import", "library.applyStyle", "library.remove"] {
        assert!(s.execute(cmd, &json!({"library": "x", "id": "x", "component": 1, "style": "x"})).is_err(), "{cmd}");
    }
    assert!(s.doc().unwrap().libraries.is_empty());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn library_variants_swaps_and_undo() {
    let d = dir("variants");
    let lib_path = path_str(&d.join("chips.figcraft"));
    let mut lib = Session::new();
    let mut variants = Vec::new();
    for (i, color) in ["#ff0000", "#00ff00"].iter().enumerate() {
        let f = idv(&ex(&mut lib, "frame.create", json!({"x": i as f64 * 100.0, "y": 0, "width": 60, "height": 20, "name": "Chip"})));
        ex(&mut lib, "node.set", json!({"id": f, "props": {"fill": color}}));
        variants.push(idv(&ex(&mut lib, "component.create", json!({"ids": [f]}))));
    }
    ex(&mut lib, "component.combineVariants", json!({"ids": variants}));
    for name in ["Icon A", "Icon B"] {
        let f = idv(&ex(&mut lib, "frame.create", json!({"x": 0, "y": 100, "width": 16, "height": 16, "name": name})));
        ex(&mut lib, "component.create", json!({"ids": [f]}));
    }
    let lid = publish_to(&mut lib, &lib_path);

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": lib_path}));
    let before = s.doc().unwrap().clone();
    let chip = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Chip", "x": 0, "y": 0})));
    assert_eq!(fill(&s, chip), "FF0000");
    // Variant properties switch between the library's variants.
    ex(&mut s, "instance.setProperties", json!({"ids": [chip], "properties": {"Property 1": "Variant2"}}));
    assert_eq!(fill(&s, chip), "00FF00");
    let NodeKind::Instance { component, .. } = node(&s, chip).kind else { panic!("not an instance") };
    assert!(s.doc().unwrap().is_remote(component));
    // Swapping to another library component (imported first).
    let icon = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Icon A", "x": 100, "y": 0})));
    let b = id_of(&ex(&mut s, "library.import", json!({"library": lid, "component": "Icon B"}))["component"]).unwrap();
    ex(&mut s, "instance.swap", json!({"ids": [icon], "component": b}));
    assert!(matches!(node(&s, icon).kind, NodeKind::Instance { component, .. } if component == b));
    healthy(&s);
    // Undo goes back step by step, to before the first copy.
    for _ in 0..5 {
        s.undo().unwrap();
    }
    assert_eq!(s.doc().unwrap().libraries, before.libraries);
    assert_eq!(s.doc().unwrap().node_count(), before.node_count());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn library_survives_saving_with_versions() {
    let d = dir("versions");
    let path = path_str(&d.join("kit.figcraft"));
    let mut lib = Session::new();
    kit(&mut lib);
    let r = ex(&mut lib, "library.publish", json!({}));
    ex(&mut lib, "file.saveVersion", json!({"name": "Published"}));
    ex(&mut lib, "file.saveAs", json!({"path": path}));
    // Reopened: both the version history and the library are there.
    let mut back = Session::empty();
    ex(&mut back, "file.open", json!({"path": path}));
    assert_eq!(ex(&mut back, "version.list", json!({})).as_array().map(Vec::len), Some(1));
    assert_eq!(back.doc().unwrap().published.as_ref().map(|p| p.manifest.id.clone()), r["id"].as_str().map(str::to_string));
    // Restoring a version keeps what the file published; saved again, other files can use it.
    ex(&mut back, "version.restore", json!({"index": 0}));
    assert!(back.doc().unwrap().published.is_some());
    ex(&mut back, "file.save", json!({}));
    let mut user = Session::new();
    let added = ex(&mut user, "library.add", json!({"path": path}));
    assert_eq!(added["id"], r["id"]);
    ex(&mut user, "library.place", json!({"library": added["id"], "component": "Card", "x": 0, "y": 0}));
    healthy(&user);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_file_stamp_from_the_moment_it_was_read_does_not_prove_it_unchanged() {
    use std::time::{Duration, SystemTime};
    let read_at = SystemTime::now();
    let entry = |modified: SystemTime| Entry {
        stamp: Some(Stamp { len: 10, modified: Some(modified), identity: None }),
        read_at: Some(read_at),
        result: Err("unused".into()),
    };
    // Written in the same coarse tick as the read: a same-length rewrite would keep this stamp.
    let fresh = entry(read_at);
    assert!(!fresh.still_valid(&Stamp { len: 10, modified: Some(read_at), identity: None }));
    // Written well before the read: an unchanged stamp means an unchanged file.
    let old = read_at - Duration::from_secs(10);
    assert!(entry(old).still_valid(&Stamp { len: 10, modified: Some(old), identity: None }));
    assert!(!entry(old).still_valid(&Stamp { len: 11, modified: Some(old), identity: None }));
}

/// Library `lid` is listed without an error, and `library.updates` reports no errors.
fn link_found(s: &mut Session, lid: &str) {
    let list = ex(s, "library.list", json!({}));
    let l = list["libraries"].as_array().unwrap().iter().find(|l| l["id"] == lid).unwrap_or_else(|| panic!("{list}"));
    assert!(l.get("error").is_none_or(Value::is_null), "{l}");
    let u = ex(s, "library.updates", json!({}));
    assert_eq!(u["errors"], json!([]), "{u}");
}

/// A library next to the documents that use it stays linked when their folder is moved or cloned;
/// files from before relative links, and relative paths written by hand, keep working too.
#[test]
fn library_links_follow_a_moved_folder() {
    let d = dir("moved-folder");
    let (a, b) = (d.join("a"), d.join("b"));
    std::fs::create_dir_all(a.join("lib")).unwrap();
    std::fs::create_dir_all(a.join("pages")).unwrap();
    let mut lib = Session::new();
    kit(&mut lib);
    let lid = publish_to(&mut lib, &path_str(&a.join("lib").join("kit.figcraft")));

    let mut s = Session::new();
    ex(&mut s, "file.saveAs", json!({"path": path_str(&a.join("pages").join("Page.figcraft"))}));
    ex(&mut s, "library.add", json!({"path": path_str(&a.join("lib").join("kit.figcraft"))}));
    ex(&mut s, "library.place", json!({"library": lid, "component": "Card", "x": 0, "y": 0}));
    ex(&mut s, "file.save", json!({}));
    // The folder moves (or is cloned elsewhere): the library keeps its place next to the page.
    std::fs::rename(&a, &b).unwrap();
    let mut moved = Session::empty();
    ex(&mut moved, "file.open", json!({"path": path_str(&b.join("pages").join("Page.figcraft"))}));
    link_found(&mut moved, &lid);

    // A file from before relative links: the absolute path is followed.
    let old = d.join("old");
    std::fs::create_dir_all(&old).unwrap();
    let mut doc = Document::new("Old");
    let abs = path_str(&b.join("lib").join("kit.figcraft"));
    doc.libraries_mut().enabled.push(LibraryLink { id: lid.clone(), name: "Kit".into(), path: abs, version: 1, ..Default::default() });
    std::fs::write(old.join("Old.figcraft"), figcraft_format::save_bytes(&doc, None).unwrap()).unwrap();
    let mut s = Session::empty();
    ex(&mut s, "file.open", json!({"path": path_str(&old.join("Old.figcraft"))}));
    link_found(&mut s, &lid);

    // A relative path written by hand goes by the document's folder, not the working directory.
    let mut doc = Document::new("Hand");
    let rel = "../lib/kit.figcraft".to_string();
    doc.libraries_mut().enabled.push(LibraryLink { id: lid.clone(), name: "Kit".into(), path: rel, version: 1, ..Default::default() });
    std::fs::write(b.join("pages").join("Hand.figcraft"), figcraft_format::save_bytes(&doc, None).unwrap()).unwrap();
    let mut s = Session::empty();
    ex(&mut s, "file.open", json!({"path": path_str(&b.join("pages").join("Hand.figcraft"))}));
    link_found(&mut s, &lid);
    let _ = std::fs::remove_dir_all(&d);
}

/// A component with a layer, both carrying the identity a paste from a design app records.
fn identified(d: &mut Document, name: &str, file: &str, main: &str, layer: &str, key: Option<&str>) -> (NodeId, NodeId) {
    let page = d.pages[0];
    let kind = || NodeKind::Component { description: String::new(), props: Default::default(), prop_order: Vec::new() };
    let c = d.create(page, kind(), name, 0.0, 0.0, 40.0, 20.0).unwrap();
    let l = d.create(c, NodeKind::Frame, "Face", 0.0, 0.0, 40.0, 20.0).unwrap();
    for (id, guid) in [(c, main), (l, layer)] {
        let n = d.get_mut(id).unwrap();
        n.plugin_data.insert("fig.guid".into(), guid.into());
        n.plugin_data.insert("fig.file".into(), file.into());
    }
    if let Some(k) = key {
        d.get_mut(c).unwrap().plugin_data.insert("fig.key".into(), k.into());
    }
    (c, l)
}

#[test]
fn a_main_matched_by_library_key_maps_layers_by_guid_only_within_one_file() {
    let relink = |their_file: &str, their_main: &str, extra: bool| {
        let mut doc = Document::new("mine");
        let (mine, my_face) = identified(&mut doc, "Button", "F1", "1:20", "1:21", Some("btn"));
        let mut src = Document::new("theirs");
        // Their layer carries the guid of `mine`'s main: unrelated layers in another file.
        let (theirs, their_face) = identified(&mut src, "Button", their_file, their_main, "1:20", Some("btn"));
        if extra {
            src.create(theirs, NodeKind::Frame, "Badge", 0.0, 0.0, 4.0, 4.0).unwrap();
        }
        let mut remote = BTreeMap::new();
        relink_by_identity(&doc, &src, &BTreeSet::from([theirs]), &BTreeMap::new(), &mut remote);
        (remote, mine, my_face, theirs, their_face)
    };
    let (remote, mine, my_face, theirs, their_face) = relink("F2", "1:19", false);
    assert_eq!(remote.get(&theirs), Some(&mine), "the library key still links the main");
    assert_eq!(remote.get(&their_face), Some(&my_face), "another file: the layer in the same place, not the guid's");
    let (remote, mine, my_face, theirs, their_face) = relink("F2", "1:19", true);
    assert_eq!(remote.get(&theirs), Some(&mine), "a main of another shape still links");
    assert_eq!(remote.get(&their_face), Some(&my_face), "and so does the layer both have");
    assert_eq!(remote.len(), 2, "the layer only theirs has pairs with nothing");
    let (remote, mine, _, theirs, their_face) = relink("F1", "1:19", false);
    assert_eq!(remote.get(&theirs), Some(&mine));
    assert_eq!(remote.get(&their_face), Some(&mine), "the same file: the guid is the layer");
}

/// A main component copied from a library file and pasted into another file is an instance of it
/// from that library, which gets enabled, as pasting an instance of it is; a variant is an instance
/// of that variant. A component the library doesn't offer pastes as a copy of itself, also one the
/// library holds because an offered component uses it.
#[test]
fn a_main_pasted_from_its_library_file_is_an_instance_of_it() {
    let d = dir("paste-main");
    let lib_path = path_str(&d.join("kit.figcraft"));
    let mut s = Session::new();
    let k = kit(&mut s);
    let sizes: Vec<NodeId> = ["Size=S", "Size=L"]
        .iter()
        .enumerate()
        .map(|(n, name)| {
            idv(&ex(
                &mut s,
                "node.create",
                json!({"type": "component", "name": name, "x": 600.0 + n as f64 * 100.0, "y": 0, "width": 40, "height": 20}),
            ))
        })
        .collect();
    ex(&mut s, "component.combineVariants", json!({"ids": sizes.clone()}));
    let spare = idv(&ex(&mut s, "frame.create", json!({"x": 300, "y": 300, "width": 10, "height": 10, "name": "_Spare"})));
    let spare = idv(&ex(&mut s, "component.create", json!({"ids": [spare]})));
    let icon = idv(&ex(&mut s, "frame.create", json!({"x": 400, "y": 300, "width": 10, "height": 10, "name": "_Icon"})));
    let icon = idv(&ex(&mut s, "component.create", json!({"ids": [icon]})));
    let badge = idv(&ex(&mut s, "frame.create", json!({"x": 500, "y": 300, "width": 30, "height": 30, "name": "Badge"})));
    ex(&mut s, "instance.create", json!({"component": icon, "x": 5, "y": 5, "parent": badge}));
    ex(&mut s, "component.create", json!({"ids": [badge]}));
    let lid = publish_to(&mut s, &lib_path);
    assert!(s.doc().unwrap().published.as_ref().unwrap().manifest.component(icon).is_some_and(|a| !a.published));
    let at = s.doc().unwrap().world_bounds(k.button).unwrap();
    ex(&mut s, "file.new", json!({"name": "Design"}));
    let paste = |s: &mut Session, main: NodeId| -> NodeId {
        ex(s, "doc.switch", json!({"index": 0}));
        ex(s, "edit.copy", json!({"ids": [main]}));
        ex(s, "doc.switch", json!({"index": 1}));
        id_of(&ex(s, "edit.paste", json!({}))["ids"][0]).unwrap()
    };
    let main_of = |s: &Session, id: NodeId| match node(s, id).kind {
        NodeKind::Instance { component, .. } => component,
        k => panic!("not an instance: {k:?}"),
    };
    let button = paste(&mut s, k.button);
    let doc = s.doc().unwrap();
    assert_eq!(library_source(doc, main_of(&s, button)), Some((lid.as_str(), k.button)));
    assert_eq!(doc.libraries.enabled.iter().map(|l| l.path.as_str()).collect::<Vec<_>>(), [lib_path.as_str()]);
    assert_eq!(doc.world_bounds(button), Some(at), "where the main was");
    let label = node(&s, button).children[0];
    assert_eq!(chars(&s, label), "OK");
    healthy(&s);
    let copies = s.doc().unwrap().libraries.components.len();
    let again = paste(&mut s, k.button);
    assert_eq!(main_of(&s, again), main_of(&s, button), "the same library copy");
    assert_eq!(s.doc().unwrap().libraries.components.len(), copies);
    let large = paste(&mut s, sizes[1]);
    assert_eq!(library_source(s.doc().unwrap(), main_of(&s, large)), Some((lid.as_str(), sizes[1])));
    let card = paste(&mut s, k.card);
    assert_eq!(library_source(s.doc().unwrap(), main_of(&s, card)), Some((lid.as_str(), k.card)));
    let copy = paste(&mut s, spare);
    assert!(matches!(node(&s, copy).kind, NodeKind::Component { .. }), "not offered by the library: a copy");
    assert!(!s.doc().unwrap().is_remote(copy));
    let icon_copy = paste(&mut s, icon);
    assert!(matches!(node(&s, icon_copy).kind, NodeKind::Component { .. }), "only used by an offered component: a copy");
    assert!(!s.doc().unwrap().is_remote(icon_copy));
    healthy(&s);
    let _ = std::fs::remove_dir_all(d);
}

/// A publish whose `include` leaves out a component, style or collection the last version offered
/// is refused, naming them, unless `exclude` names them: listing the one changed component no
/// longer takes every other asset out of the library.
#[test]
fn an_include_that_leaves_out_offered_assets_is_refused() {
    let mut s = Session::new();
    let k = kit(&mut s);
    ex(&mut s, "variable.createCollection", json!({"name": "Theme"}));
    ex(&mut s, "variable.create", json!({"collection": "Theme", "name": "ink", "type": "color", "value": "#000000"}));
    let r = ex(&mut s, "library.publish", json!({}));
    assert_eq!((r["components"].as_u64(), r["styles"].as_u64(), r["collections"].as_u64()), (Some(2), Some(1), Some(1)), "{r}");
    ex(&mut s, "node.set", json!({"id": k.card, "props": {"fill": "#eeeeee"}}));
    let e = s.execute("library.publish", &json!({"include": [k.card]})).unwrap_err().to_string();
    for name in ["\"Button\"", "\"Brand\"", "\"Theme\""] {
        assert!(e.contains(name), "the refusal names {name}: {e}");
    }
    assert_eq!(s.doc().unwrap().published.as_ref().map(|p| p.manifest.version), Some(1), "nothing was published");
    // Listing them keeps them offered; naming them in `exclude` withdraws them.
    let r = ex(&mut s, "library.publish", json!({"include": [k.card, "Button", "Brand", "Theme"]}));
    assert_eq!((r["components"].as_u64(), r["styles"].as_u64(), r["collections"].as_u64()), (Some(2), Some(1), Some(1)), "{r}");
    ex(&mut s, "node.set", json!({"id": k.card, "props": {"fill": "#dddddd"}}));
    let r = ex(&mut s, "library.publish", json!({"include": [k.card], "exclude": ["Button", "Brand", "Theme"]}));
    assert_eq!((r["components"].as_u64(), r["styles"].as_u64(), r["collections"].as_u64()), (Some(1), Some(0), Some(0)), "{r}");
    // What the last version didn't offer can stay out without naming it.
    ex(&mut s, "node.set", json!({"id": k.card, "props": {"fill": "#cccccc"}}));
    ex(&mut s, "library.publish", json!({"include": [k.card]}));
}

/// The refusal names a left-out asset as it is called now, not by its name in the last version,
/// and gives the id that selects only it: a name can be shared, or read as a style's id.
#[test]
fn a_refusal_names_a_renamed_asset_by_its_current_name() {
    let mut s = Session::new();
    let k = kit(&mut s);
    ex(&mut s, "library.publish", json!({}));
    ex(&mut s, "node.set", json!({"id": k.button, "props": {"name": "Primary button"}}));
    let e = s.execute("library.publish", &json!({"include": [k.card, "Brand"]})).unwrap_err().to_string();
    assert!(e.contains(&format!("\"Primary button\" ({})", k.button.0)), "{e}");
    assert!(!e.contains("\"Button\""), "{e}");
    // Renamed to the style's id, the component's name would select the style; its id selects it.
    let style = s.doc().unwrap().styles[0].id.clone();
    ex(&mut s, "node.set", json!({"id": k.button, "props": {"name": style}}));
    let e = s.execute("library.publish", &json!({"include": [k.card, style]})).unwrap_err().to_string();
    assert!(e.contains(&format!("\"{style}\" ({})", k.button.0)), "{e}");
    let r = ex(&mut s, "library.publish", json!({"include": [k.card, style], "exclude": [k.button.0]}));
    assert_eq!((r["components"].as_u64(), r["styles"].as_u64()), (Some(1), Some(1)), "{r}");
}

/// A component's interaction timing bound to a library variable stays bound once placed, to the
/// copy of that variable the file takes along.
#[test]
fn interaction_timing_bindings_follow_a_placed_component() {
    let d = dir("interaction-vars");
    let lib_path = path_str(&d.join("kit.figcraft"));
    let mut lib = Session::new();
    ex(&mut lib, "variable.createCollection", json!({"name": "Motion"}));
    ex(&mut lib, "variable.create", json!({"collection": "Motion", "name": "speed", "type": "number", "value": 640}));
    let f = idv(&ex(&mut lib, "frame.create", json!({"x": 0, "y": 0, "width": 50, "height": 50, "name": "Fade"})));
    ex(&mut lib, "proto.interaction.add", json!({"id": f, "action": {"type": "back"}}));
    ex(&mut lib, "proto.interaction.bind", json!({"id": f, "index": 0, "field": "duration", "variable": "speed"}));
    ex(&mut lib, "component.create", json!({"ids": [f]}));
    let lid = publish_to(&mut lib, &lib_path);

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": lib_path}));
    let inst = idv(&ex(&mut s, "library.place", json!({"library": lid, "component": "Fade", "x": 0, "y": 0})));
    let doc = s.doc().unwrap();
    let NodeKind::Instance { component, .. } = node(&s, inst).kind else { panic!("not an instance") };
    let it = &doc.node(component).unwrap().interactions[0];
    let var = it.bound.get("duration").and_then(|v| doc.variables.get_by_id(v));
    assert_eq!(var.map(|v| v.name.as_str()), Some("speed"), "bound to the file's copy: {:?}", it.bound);
    assert_eq!(it.duration_ms, 640);
    let _ = std::fs::remove_dir_all(d);
}

#[test]
fn a_code_shader_in_an_effect_style_carries_through_a_library() {
    let d = dir("shader-style");
    let lib_path = path_str(&d.join("kit.figcraft"));
    let mut lib = Session::new();
    let r = idv(&ex(&mut lib, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})));
    let shader = json!({"type": "shader", "pattern": "code", "source": "fract(x + speed * time)", "params": [{"name": "speed", "value": 2}]});
    ex(&mut lib, "effect.add", json!({"ids": [r], "effect": shader}));
    ex(&mut lib, "style.create", json!({"type": "effect", "name": "Moving", "from": r.0}));
    let lid = publish_to(&mut lib, &lib_path);

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": lib_path}));
    let r = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})));
    ex(&mut s, "library.applyStyle", json!({"library": lid, "style": "Moving", "ids": [r]}));
    let applied = node(&s, r).effects;
    let Some(figcraft_doc::EffectKind::Shader(sh)) = applied.first().map(|e| &e.kind) else { panic!("no shader: {applied:?}") };
    assert_eq!((sh.source.as_str(), sh.params.len()), ("fract(x + speed * time)", 1));
    assert!(matches!(sh.code(), Some(Ok(p)) if p.reads(figcraft_doc::ShaderInput::Time)), "it still plays");
    let _ = std::fs::remove_dir_all(&d);
}

/// A library carries its file's guideline documents (but those named to stay private); a file
/// using it reads them, and a guideline edit alone is a change worth a new version.
#[test]
fn guideline_documents_go_with_the_library() {
    let d = dir("guidelines");
    let path = path_str(&d.join("kit.figcraft"));
    let mut lib = Session::new();
    kit(&mut lib);
    let voice = idv(&ex(&mut lib, "node.create", json!({"type": "document", "name": "Voice", "markdown": "Short sentences."})));
    ex(&mut lib, "node.create", json!({"type": "document", "name": "_Notes", "markdown": "Not ready."}));
    publish_to(&mut lib, &path);

    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": path}));
    assert!(ex(&mut s, "library.list", json!({}))["libraries"][0].get("documents").is_none(), "only when asked");
    let docs = ex(&mut s, "library.list", json!({"documents": true}))["libraries"][0]["documents"].clone();
    assert_eq!(docs, json!([{"name": "Voice", "markdown": "Short sentences."}]));

    ex(&mut lib, "node.set", json!({"id": voice, "props": {"markdown": "Short sentences. No jargon."}}));
    assert_eq!(ex(&mut lib, "library.publish", json!({}))["version"], 2, "a guideline edit alone publishes");
    ex(&mut lib, "file.save", json!({}));
    let docs = ex(&mut s, "library.list", json!({"documents": true}))["libraries"][0]["documents"].clone();
    assert_eq!(docs[0]["markdown"], "Short sentences. No jargon.");
    let _ = std::fs::remove_dir_all(&d);
}

/// Confined to automation roots, a team library's server isn't asked for a newer version, but the
/// guidelines of the version this file already has are still read.
#[test]
fn a_cached_team_library_gives_its_guidelines_when_confined() {
    let mut lib = Session::new();
    kit(&mut lib);
    ex(&mut lib, "node.create", json!({"type": "document", "name": "Voice", "markdown": "Short sentences."}));
    ex(&mut lib, "library.publish", json!({}));
    let published = lib.doc().unwrap().published.clone().unwrap();
    let link = "figcraft://library.test/guidelines";
    let mut s = Session::new();
    s.libraries.insert(link, Ok(published));
    ex(&mut s, "library.add", json!({"path": link}));
    let d = dir("guidelines-confined");
    let roots = Arc::new(crate::file_access::Roots::new(&[], &[path_str(&d)]).unwrap());
    let l = crate::file_access::confined(Some(&roots), || ex(&mut s, "library.list", json!({"documents": true})));
    let entry = &l["libraries"][0];
    assert!(entry["error"].as_str().is_some_and(|e| e.contains(crate::file_access::NETWORK_REFUSED)), "{l}");
    assert_eq!(entry["documents"], json!([{"name": "Voice", "markdown": "Short sentences."}]), "{l}");
    let _ = std::fs::remove_dir_all(&d);
}

/// `library.place` given the content that was looked at (`snapshot`) or its `version` places
/// nothing once other content was published, even under the same version number (publish, undo,
/// edit, publish again), nor with a malformed check; it places from the content it was given.
#[test]
fn place_refuses_content_it_was_not_given() {
    let d = dir("place-snapshot");
    let lib_path = path_str(&d.join("kit.figcraft"));
    let mut lib = Session::new();
    let k = kit(&mut lib);
    let lid = publish_to(&mut lib, &lib_path);
    ex(&mut lib, "node.set", json!({"id": k.card.0, "props": {"name": "Panel"}}));
    let v2 = ex(&mut lib, "library.publish", json!({}))["version"].clone();
    ex(&mut lib, "file.save", json!({}));
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": lib_path}));
    let seen = crate::cmd::library::snapshot_tag(&s.load_library(&lib_path).unwrap().doc);
    lib.undo().unwrap();
    ex(&mut lib, "node.set", json!({"id": k.card.0, "props": {"name": "Tile"}}));
    assert_eq!(ex(&mut lib, "library.publish", json!({}))["version"], v2, "the same version number again");
    ex(&mut lib, "file.save", json!({}));
    let count = |s: &Session| s.doc().unwrap().nodes().count();
    let before = count(&s);
    for check in [
        json!({"snapshot": seen}),
        json!({"version": 1}),
        json!({"version": "2"}),
        json!({"version": -1}),
        json!({"version": null}),
        json!({"snapshot": 7}),
        json!({"snapshot": null}),
    ] {
        let mut p = json!({"library": lid, "component": k.button.0});
        p.as_object_mut().unwrap().extend(check.as_object().unwrap().clone());
        assert!(s.execute("library.place", &p).is_err(), "{p}");
        assert_eq!(count(&s), before, "{p} placed nothing");
    }
    let now = crate::cmd::library::snapshot_tag(&s.load_library(&lib_path).unwrap().doc);
    ex(&mut s, "library.place", json!({"library": lid, "component": k.button.0, "snapshot": now, "version": v2}));
    let placed = count(&s);
    assert!(placed > before);
    ex(&mut s, "library.place", json!({"library": lid, "component": k.button.0}));
    assert!(count(&s) > placed, "without a check it places as before");
    let _ = std::fs::remove_dir_all(&d);
}

/// A library snapshot's tag covers its images' bytes, which its JSON leaves out: the same document
/// without an image it references, or with other bytes of the same size under the image's key, is
/// other content.
#[test]
fn a_snapshot_tag_changes_with_an_images_bytes() {
    let image = |bytes: Vec<u8>| figcraft_doc::ImageData::new(Arc::new(bytes), 1, 1);
    let mut with = Document::new("Kit");
    with.images.insert("a1b2".into(), image(vec![1, 2, 3]));
    let tag = crate::cmd::library::snapshot_tag;
    assert_eq!(tag(&with), tag(&with.clone()), "the same content, the same tag");
    let mut without = with.clone();
    without.images.clear();
    assert_ne!(tag(&with), tag(&without), "a missing image");
    let mut swapped = with.clone();
    swapped.images.insert("a1b2".into(), image(vec![3, 2, 1]));
    assert_ne!(tag(&with), tag(&swapped), "other bytes under the same key, size and length");
}

/// #4383: an asset that existed at the last publish and was left unselected (via `include` or
/// `exclude`) stays unselected on subsequent publishes when `include` is omitted — including
/// after saving and reopening the file — while brand-new assets are still selected by default.
#[test]
fn unselected_assets_stay_excluded_when_republishing_without_include() {
    let d = dir("unselected-republish");
    let lib_path = path_str(&d.join("starter.figcraft"));
    let mut s = Session::new();
    let comp = |s: &mut Session, name: &str, x: f64| {
        let f = idv(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": 60, "height": 40, "name": name})));
        idv(&ex(s, "component.create", json!({"ids": [f]})))
    };
    let a = comp(&mut s, "A", 0.0);
    let b = comp(&mut s, "B", 100.0);
    ex(&mut s, "style.create", json!({"type": "paint", "name": "Alpha", "value": [{"type": "solid", "color": "#111111"}]}));
    ex(&mut s, "style.create", json!({"type": "paint", "name": "Beta", "value": [{"type": "solid", "color": "#222222"}]}));
    ex(&mut s, "variable.createCollection", json!({"name": "Colors"}));
    ex(&mut s, "variable.createCollection", json!({"name": "Spacing"}));

    // v1 offers only A, Alpha, and Colors; B, Beta, and Spacing existed and were left out.
    let v1 = ex(&mut s, "library.publish", json!({"include": ["A", "Alpha", "Colors"]}));
    assert_eq!((v1["components"].as_u64(), v1["styles"].as_u64(), v1["collections"].as_u64()), (Some(1), Some(1), Some(1)));
    let lid = v1["id"].as_str().unwrap().to_string();
    ex(&mut s, "file.saveAs", json!({"path": lib_path}));

    // Reopen from disk: B, Beta, and Spacing must remain unselected in `library.list` and in a
    // default republish (`{}`), while A stays offered under the same library id.
    let mut reopened = Session::empty();
    ex(&mut reopened, "file.open", json!({"path": lib_path}));
    let listed = ex(&mut reopened, "library.list", json!({"assets": true}));
    let selected = |section: &str, name: &str| {
        listed["publishable"][section].as_array().unwrap().iter().find(|r| r["name"] == name).and_then(|r| r["selected"].as_bool())
    };
    assert_eq!(selected("components", "A"), Some(true));
    assert_eq!(selected("components", "B"), Some(false), "B stayed unselected after reopen: {listed}");
    assert_eq!(selected("styles", "Alpha"), Some(true));
    assert_eq!(selected("styles", "Beta"), Some(false), "Beta stayed unselected after reopen: {listed}");
    assert_eq!(selected("collections", "Colors"), Some(true));
    assert_eq!(selected("collections", "Spacing"), Some(false), "Spacing stayed unselected after reopen: {listed}");

    ex(&mut reopened, "node.set", json!({"id": a, "props": {"opacity": 0.78}}));
    let v2 = ex(&mut reopened, "library.publish", json!({}));
    assert_eq!(v2["id"].as_str(), Some(lid.as_str()));
    assert_eq!(v2["version"].as_u64(), Some(2));
    assert_eq!((v2["components"].as_u64(), v2["styles"].as_u64(), v2["collections"].as_u64()), (Some(1), Some(1), Some(1)));
    let m2 = &reopened.doc().unwrap().published.as_ref().unwrap().manifest;
    assert!(m2.components.iter().any(|c| c.id == a && c.published));
    assert!(!m2.components.iter().any(|c| c.id == b && c.published), "B was not added to v2: {:?}", m2.components);

    // A brand-new component created after v2 IS selected by default, while B still stays out.
    let c = comp(&mut reopened, "C", 200.0);
    let v3 = ex(&mut reopened, "library.publish", json!({}));
    assert_eq!(v3["components"].as_u64(), Some(2));
    let m3 = &reopened.doc().unwrap().published.as_ref().unwrap().manifest;
    assert!(m3.components.iter().any(|x| x.id == a && x.published));
    assert!(m3.components.iter().any(|x| x.id == c && x.published));
    assert!(!m3.components.iter().any(|x| x.id == b && x.published));

    // Explicitly opting B in later adds it and keeps it selected on subsequent default publishes.
    let v4 = ex(&mut reopened, "library.publish", json!({"include": ["A", "B", "C", "Alpha", "Colors"]}));
    assert_eq!(v4["components"].as_u64(), Some(3));
    ex(&mut reopened, "node.set", json!({"id": a, "props": {"opacity": 0.5}}));
    let v5 = ex(&mut reopened, "library.publish", json!({}));
    assert_eq!(v5["components"].as_u64(), Some(3));
    let _ = std::fs::remove_dir_all(&d);
}

/// Style-only libraries have no offered components (`component_folders` is empty), so
/// `publish_excluded` is the only non-empty field on the snapshot's `Libraries`; saving and
/// reopening must still keep unselected styles out of `library.list` and default `library.publish`.
#[test]
fn style_only_library_keeps_unselected_styles_excluded_after_reopen() {
    let d = dir("style-only-excluded");
    let lib_path = path_str(&d.join("styles.figcraft"));
    let mut s = Session::new();
    ex(&mut s, "style.create", json!({"type": "paint", "name": "Alpha", "value": [{"type": "solid", "color": "#111111"}]}));
    ex(&mut s, "style.create", json!({"type": "paint", "name": "Beta", "value": [{"type": "solid", "color": "#222222"}]}));

    let v1 = ex(&mut s, "library.publish", json!({"include": ["Alpha"]}));
    assert_eq!((v1["components"].as_u64(), v1["styles"].as_u64()), (Some(0), Some(1)));
    ex(&mut s, "file.saveAs", json!({"path": lib_path}));

    let mut reopened = Session::empty();
    ex(&mut reopened, "file.open", json!({"path": lib_path}));
    let listed = ex(&mut reopened, "library.list", json!({"assets": true}));
    let selected =
        |name: &str| listed["publishable"]["styles"].as_array().unwrap().iter().find(|r| r["name"] == name).and_then(|r| r["selected"].as_bool());
    assert_eq!(selected("Alpha"), Some(true));
    assert_eq!(selected("Beta"), Some(false), "Beta stayed unselected after reopen: {listed}");

    ex(&mut reopened, "style.update", json!({"style": "Alpha", "value": "#333333"}));
    let v2 = ex(&mut reopened, "library.publish", json!({}));
    assert_eq!((v2["version"].as_u64(), v2["styles"].as_u64()), (Some(2), Some(1)));
    let m2 = &reopened.doc().unwrap().published.as_ref().unwrap().manifest;
    assert!(m2.styles.iter().any(|st| st.name == "Alpha" && st.published));
    assert!(!m2.styles.iter().any(|st| st.name == "Beta" && st.published), "{:?}", m2.styles);
    let _ = std::fs::remove_dir_all(&d);
}

/// Recording a newly excluded asset when the offered assets themselves did not change is a real
/// publication update and must not be rejected as "no changes to publish".
#[test]
fn selection_only_exclusion_changes_save_when_offered_assets_are_unchanged() {
    let mut s = Session::new();
    let comp = |s: &mut Session, name: &str, x: f64| {
        let f = idv(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": 60, "height": 40, "name": name})));
        idv(&ex(s, "component.create", json!({"ids": [f]})))
    };
    let a = comp(&mut s, "A", 0.0);
    let v1 = ex(&mut s, "library.publish", json!({}));
    assert_eq!((v1["version"].as_u64(), v1["components"].as_u64()), (Some(1), Some(1)));

    // Create B and explicitly publish only A without editing A: B's exclusion must be saved.
    let b = comp(&mut s, "B", 100.0);
    let v2 = ex(&mut s, "library.publish", json!({"include": ["A"]}));
    assert_eq!((v2["version"].as_u64(), v2["components"].as_u64()), (Some(2), Some(1)));

    // Repeating the same publish immediately with nothing new is still rejected as unchanged.
    let err = s.execute("library.publish", &json!({"include": ["A"]})).unwrap_err();
    assert!(err.to_string().contains("no changes"), "{err}");

    // Editing A and publishing with `{}` keeps B excluded.
    ex(&mut s, "node.set", json!({"id": a, "props": {"opacity": 0.75}}));
    let v3 = ex(&mut s, "library.publish", json!({}));
    assert_eq!((v3["version"].as_u64(), v3["components"].as_u64()), (Some(3), Some(1)));
    let m3 = &s.doc().unwrap().published.as_ref().unwrap().manifest;
    assert!(m3.components.iter().any(|c| c.id == a && c.published));
    assert!(!m3.components.iter().any(|c| c.id == b && c.published), "{:?}", m3.components);
}

/// Restoring an earlier saved version rewinds the document's `NodeId` allocator while preserving
/// the file's published library; a brand-new component that reuses an excluded `NodeId` carries a
/// distinct generation token and must be selected by default.
#[test]
fn new_component_reusing_excluded_id_after_version_restore_is_selected() {
    let mut s = Session::new();
    let comp = |s: &mut Session, name: &str, x: f64| {
        let f = idv(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": 60, "height": 40, "name": name})));
        idv(&ex(s, "component.create", json!({"ids": [f]})))
    };
    let a = comp(&mut s, "A", 0.0);
    let saved = ex(&mut s, "file.saveVersion", json!({"name": "Only A"}))["id"].clone();

    let b = comp(&mut s, "B", 100.0);
    let b_guid = s.doc().unwrap().node(b).unwrap().guid;
    ex(&mut s, "library.publish", json!({"include": ["A"]}));

    ex(&mut s, "version.restore", json!({"id": saved}));
    let c = comp(&mut s, "C", 200.0);
    let c_guid = s.doc().unwrap().node(c).unwrap().guid;
    assert_eq!(c, b, "restored allocator reuses B's NodeId for C");
    assert_ne!(c_guid, b_guid, "C carries a fresh generation token");

    let listed = ex(&mut s, "library.list", json!({"assets": true}));
    let c_selected = listed["publishable"]["components"].as_array().unwrap().iter().find(|r| r["name"] == "C").and_then(|r| r["selected"].as_bool());
    assert_eq!(c_selected, Some(true), "brand-new C is selected despite reusing B's NodeId: {listed}");

    let v2 = ex(&mut s, "library.publish", json!({}));
    assert_eq!((v2["version"].as_u64(), v2["components"].as_u64()), (Some(2), Some(2)));
    let m2 = &s.doc().unwrap().published.as_ref().unwrap().manifest;
    assert!(m2.components.iter().any(|x| x.id == a && x.published));
    assert!(m2.components.iter().any(|x| x.id == c && x.name == "C" && x.published));
}

/// Files published by 0.21.0 carry `publish_excluded = None` in their snapshot; reopening and
/// republishing them must not silently expand the library with previously unselected assets, while
/// upgrading the snapshot to `Some(...)` so subsequent new components ARE selected by default.
#[test]
fn republishing_legacy_library_without_exclusion_metadata_does_not_silently_expand() {
    let d = dir("legacy-0210-republish");
    let lib_path = path_str(&d.join("legacy.figcraft"));
    let mut s = Session::new();
    let comp = |s: &mut Session, name: &str, x: f64| {
        let f = idv(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": 60, "height": 40, "name": name})));
        idv(&ex(s, "component.create", json!({"ids": [f]})))
    };
    let a = comp(&mut s, "A", 0.0);
    let b = comp(&mut s, "B", 100.0);
    ex(&mut s, "library.publish", json!({"include": ["A"]}));
    // Strip `publish_excluded` from the v1 snapshot to simulate a 0.21.0 archive on disk.
    {
        let doc = s.doc_mut().unwrap();
        let pub_lib = Arc::make_mut(doc.published.as_mut().unwrap());
        Arc::make_mut(&mut pub_lib.doc).libraries_mut().publish_excluded = None;
    }
    ex(&mut s, "file.saveAs", json!({"path": lib_path}));

    let mut reopened = Session::empty();
    ex(&mut reopened, "file.open", json!({"path": lib_path}));
    assert_eq!(reopened.doc().unwrap().published.as_ref().unwrap().doc.libraries.publish_excluded, None);

    let listed = ex(&mut reopened, "library.list", json!({"assets": true}));
    let selected =
        |name: &str| listed["publishable"]["components"].as_array().unwrap().iter().find(|r| r["name"] == name).and_then(|r| r["selected"].as_bool());
    assert_eq!(selected("A"), Some(true));
    assert_eq!(selected("B"), Some(false), "legacy unselected B is not checked: {listed}");

    ex(&mut reopened, "node.set", json!({"id": a, "props": {"opacity": 0.8}}));
    let v2 = ex(&mut reopened, "library.publish", json!({}));
    assert_eq!((v2["version"].as_u64(), v2["components"].as_u64()), (Some(2), Some(1)));
    let pub2 = reopened.doc().unwrap().published.as_ref().unwrap();
    assert!(pub2.manifest.components.iter().any(|x| x.id == a && x.published));
    assert!(!pub2.manifest.components.iter().any(|x| x.id == b && x.published));
    assert!(pub2.doc.libraries.publish_excluded.is_some(), "v2 records exclusion metadata");

    // Once upgraded in v2, a newly created component C is selected by default on v3 while B stays out.
    let c = comp(&mut reopened, "C", 200.0);
    let v3 = ex(&mut reopened, "library.publish", json!({}));
    assert_eq!((v3["version"].as_u64(), v3["components"].as_u64()), (Some(3), Some(2)));
    let m3 = &reopened.doc().unwrap().published.as_ref().unwrap().manifest;
    assert!(m3.components.iter().any(|x| x.id == a && x.published));
    assert!(m3.components.iter().any(|x| x.id == c && x.published));
    assert!(!m3.components.iter().any(|x| x.id == b && x.published));
    let _ = std::fs::remove_dir_all(&d);
}

/// Deleting an excluded style or variable collection and creating a new one that reuses the same
/// id selects the new asset by default, while renaming an excluded style/collection keeps it
/// excluded.
#[test]
fn reused_style_and_collection_ids_select_new_assets_while_rename_stays_excluded() {
    let mut s = Session::new();
    let alpha = ex(&mut s, "style.create", json!({"type": "paint", "name": "Alpha", "value": [{"type": "solid", "color": "#111111"}]}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let beta = ex(&mut s, "style.create", json!({"type": "paint", "name": "Beta", "value": [{"type": "solid", "color": "#222222"}]}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let coll_a = ex(&mut s, "variable.createCollection", json!({"name": "CollA"}))["id"].as_str().unwrap().to_string();
    let coll_b = ex(&mut s, "variable.createCollection", json!({"name": "CollB"}))["id"].as_str().unwrap().to_string();

    ex(&mut s, "library.publish", json!({"include": [alpha, coll_a]}));

    let style_selected = |s: &mut Session, name: &str| {
        ex(s, "library.list", json!({"assets": true}))["publishable"]["styles"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == name)
            .and_then(|r| r["selected"].as_bool())
    };
    let coll_selected = |s: &mut Session, name: &str| {
        ex(s, "library.list", json!({"assets": true}))["publishable"]["collections"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["name"] == name)
            .and_then(|r| r["selected"].as_bool())
    };

    // Renaming excluded assets keeps them excluded.
    ex(&mut s, "style.update", json!({"style": beta, "name": "BetaRenamed"}));
    ex(&mut s, "variable.renameCollection", json!({"collection": coll_b, "name": "CollBRenamed"}));
    assert_eq!(style_selected(&mut s, "BetaRenamed"), Some(false), "renamed excluded style stays excluded");
    assert_eq!(coll_selected(&mut s, "CollBRenamed"), Some(false), "renamed excluded collection stays excluded");

    // Deleting and recreating reuses the same ids outside live sessions, yet selects the new assets.
    ex(&mut s, "style.delete", json!({"style": beta}));
    let gamma = ex(&mut s, "style.create", json!({"type": "paint", "name": "Gamma", "value": [{"type": "solid", "color": "#333333"}]}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(gamma, beta, "outside live session style id is reused");
    assert_eq!(style_selected(&mut s, "Gamma"), Some(true), "brand-new Gamma reusing Beta's id is selected");

    ex(&mut s, "variable.deleteCollection", json!({"collection": coll_b}));
    let coll_c = ex(&mut s, "variable.createCollection", json!({"name": "CollC"}))["id"].as_str().unwrap().to_string();
    assert_eq!(coll_c, coll_b, "outside live session collection id is reused");
    assert_eq!(coll_selected(&mut s, "CollC"), Some(true), "brand-new CollC reusing CollB's id is selected");

    let v2 = ex(&mut s, "library.publish", json!({}));
    assert_eq!(v2["version"].as_u64(), Some(2));
    let m2 = &s.doc().unwrap().published.as_ref().unwrap().manifest;
    assert!(m2.styles.iter().any(|st| st.id == gamma && st.name == "Gamma" && st.published));
    assert!(m2.collections.iter().any(|c| c.id == coll_c && c.name == "CollC" && c.published));
}

/// Deleting an excluded style that was also pulled into the previous snapshot as a hidden
/// dependency (`manifest.styles` has `published: false`) and recreating a new style reusing its
/// id still selects the new style.
#[test]
fn reused_style_id_of_hidden_dependency_is_selected_and_legacy_styles_stamp_on_publish() {
    let mut s = Session::new();
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 40, "name": "Card"})));
    let comp = idv(&ex(&mut s, "component.create", json!({"ids": [f]})));
    let _alpha = ex(&mut s, "style.create", json!({"type": "paint", "name": "Alpha", "value": [{"type": "solid", "color": "#111111"}]}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let beta = ex(&mut s, "style.create", json!({"type": "paint", "name": "Beta", "value": [{"type": "solid", "color": "#222222"}]}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    ex(&mut s, "style.apply", json!({"ids": [comp], "style": beta}));

    // Simulate a pre-fix document whose styles lack generation tokens before publishing.
    for st in &mut s.doc_mut().unwrap().styles {
        st.guid = NodeGuid::ZERO;
    }

    ex(&mut s, "library.publish", json!({"include": [comp, "Alpha"]}));
    let pub1 = s.doc().unwrap().published.as_ref().unwrap();
    assert!(pub1.manifest.style(&beta).is_some_and(|st| !st.published), "Beta carried as hidden dependency");
    assert!(!s.doc().unwrap().style(&beta).unwrap().guid.is_zero(), "publish stamped Beta's token");
    assert_eq!(pub1.manifest.style(&beta).unwrap().version, 1);

    ex(&mut s, "style.delete", json!({"style": beta}));
    let gamma = ex(&mut s, "style.create", json!({"type": "paint", "name": "Gamma", "value": [{"type": "solid", "color": "#333333"}]}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(gamma, beta);

    let listed = ex(&mut s, "library.list", json!({"assets": true}));
    let selected = listed["publishable"]["styles"].as_array().unwrap().iter().find(|r| r["name"] == "Gamma").and_then(|r| r["selected"].as_bool());
    assert_eq!(selected, Some(true), "Gamma reusing Beta's dependency id is selected: {listed}");
}

/// First-time token stamping on a legacy published library must not bump unchanged asset versions.
#[test]
fn stamping_legacy_style_and_collection_tokens_keeps_unchanged_versions() {
    let mut s = Session::new();
    let alpha = ex(&mut s, "style.create", json!({"type": "paint", "name": "Alpha", "value": [{"type": "solid", "color": "#111111"}]}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let beta = ex(&mut s, "style.create", json!({"type": "paint", "name": "Beta", "value": [{"type": "solid", "color": "#222222"}]}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let coll = ex(&mut s, "variable.createCollection", json!({"name": "Tokens"}))["id"].as_str().unwrap().to_string();

    // Simulate a pre-fix doc + v1 snapshot where styles and collections have zero GUIDs.
    {
        let doc = s.doc_mut().unwrap();
        for st in &mut doc.styles {
            st.guid = NodeGuid::ZERO;
        }
        for c in &mut doc.variables.collections {
            c.guid = NodeGuid::ZERO;
        }
    }
    ex(&mut s, "library.publish", json!({"include": [alpha, coll]}));
    let v1_lib = s.doc().unwrap().published.clone().unwrap();
    let mut legacy_v1 = (*v1_lib).clone();
    {
        let snap = Arc::make_mut(&mut legacy_v1.doc);
        for st in &mut snap.styles {
            st.guid = NodeGuid::ZERO;
        }
        for c in &mut snap.variables.collections {
            c.guid = NodeGuid::ZERO;
        }
        snap.libraries_mut().publish_excluded = Some(figcraft_doc::PublishExcluded { styles: BTreeSet::from([beta.clone()]), ..Default::default() });
    }
    {
        let doc = s.doc_mut().unwrap();
        for st in &mut doc.styles {
            st.guid = NodeGuid::ZERO;
        }
        for c in &mut doc.variables.collections {
            c.guid = NodeGuid::ZERO;
        }
        doc.published = Some(Arc::new(legacy_v1));
    }

    ex(&mut s, "library.publish", json!({}));
    let v2 = s.doc().unwrap().published.as_ref().unwrap();
    assert_eq!(v2.manifest.version, 2);
    assert_eq!(v2.manifest.style(&alpha).unwrap().version, 1, "unchanged style version preserved when stamping");
    assert_eq!(v2.manifest.collection(&coll).unwrap().version, 1, "unchanged collection version preserved when stamping");
    assert!(!s.doc().unwrap().style(&beta).unwrap().guid.is_zero());
}

/// Deleting an excluded hidden-dependency component, restoring an earlier version, and creating a
/// new component that reuses the same `NodeId` selects the new component by default.
#[test]
fn reused_component_id_of_hidden_dependency_after_version_restore_is_selected() {
    let mut s = Session::new();
    let comp = |s: &mut Session, name: &str, x: f64| {
        let f = idv(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": 60, "height": 40, "name": name})));
        idv(&ex(s, "component.create", json!({"ids": [f]})))
    };
    let a = comp(&mut s, "A", 0.0);
    let saved = ex(&mut s, "file.saveVersion", json!({"name": "Only A"}))["id"].clone();

    let b = comp(&mut s, "B", 100.0);
    ex(&mut s, "instance.create", json!({"component": b, "x": 10, "y": 10, "parent": a}));
    ex(&mut s, "library.publish", json!({"include": [a]}));
    assert!(s.doc().unwrap().published.as_ref().unwrap().manifest.component(b).is_some_and(|x| !x.published));

    ex(&mut s, "version.restore", json!({"id": saved}));
    let c = comp(&mut s, "C", 200.0);
    assert_eq!(c, b, "restored allocator reuses B's NodeId");

    let listed = ex(&mut s, "library.list", json!({"assets": true}));
    let selected = listed["publishable"]["components"].as_array().unwrap().iter().find(|r| r["name"] == "C").and_then(|r| r["selected"].as_bool());
    assert_eq!(selected, Some(true), "new component C reusing hidden-dependency B's id is selected: {listed}");
}

/// Appending pages from another document that carry a local style or collection reusing a deleted
/// excluded id assigns a fresh generation token so the imported assets are selected by default.
#[test]
fn append_pages_reusing_deleted_excluded_style_and_collection_ids_selects_imported_assets() {
    let mut s = Session::new();
    let alpha = ex(&mut s, "style.create", json!({"type": "paint", "name": "Alpha", "value": [{"type": "solid", "color": "#111111"}]}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let beta = ex(&mut s, "style.create", json!({"type": "paint", "name": "Beta", "value": [{"type": "solid", "color": "#222222"}]}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let coll_a = ex(&mut s, "variable.createCollection", json!({"name": "CollA"}))["id"].as_str().unwrap().to_string();
    let coll_b = ex(&mut s, "variable.createCollection", json!({"name": "CollB"}))["id"].as_str().unwrap().to_string();
    ex(&mut s, "library.publish", json!({"include": [alpha, coll_a]}));

    let beta_guid = s.doc().unwrap().style(&beta).unwrap().guid;
    let coll_b_guid = s.doc().unwrap().variables.collection_by_id(&coll_b).unwrap().guid;
    let mut other = Document::new("Other");
    other.styles.push(Style {
        id: beta.clone(),
        guid: beta_guid,
        name: "ImportedGamma".into(),
        description: String::new(),
        kind: StyleKind::Paint { paints: Vec::new() },
        bound: Default::default(),
    });
    other.variables.collections.push(Collection {
        id: coll_b.clone(),
        guid: coll_b_guid,
        name: "ImportedCollC".into(),
        modes: Vec::new(),
        extends: None,
    });

    ex(&mut s, "style.delete", json!({"style": beta}));
    ex(&mut s, "variable.deleteCollection", json!({"collection": coll_b}));
    let d = dir("append-pages-reused-ids");
    let other_path = path_str(&d.join("other.figcraft"));
    figcraft_format::save_file(&other, std::path::Path::new(&other_path), None).unwrap();
    ex(&mut s, "file.import", json!({"path": other_path}));
    let _ = std::fs::remove_dir_all(&d);

    assert_ne!(s.doc().unwrap().style(&beta).unwrap().guid, beta_guid);
    assert_ne!(s.doc().unwrap().variables.collection_by_id(&coll_b).unwrap().guid, coll_b_guid);
    let listed = ex(&mut s, "library.list", json!({"assets": true}));
    let st_sel =
        listed["publishable"]["styles"].as_array().unwrap().iter().find(|r| r["name"] == "ImportedGamma").and_then(|r| r["selected"].as_bool());
    let co_sel =
        listed["publishable"]["collections"].as_array().unwrap().iter().find(|r| r["name"] == "ImportedCollC").and_then(|r| r["selected"].as_bool());
    assert_eq!(st_sel, Some(true), "{listed}");
    assert_eq!(co_sel, Some(true), "{listed}");
}

#[test]
fn published_archive_keeps_omitted_penpot_token_names_private_across_republishes() {
    use std::io::{Cursor, Read, Write};

    // Build a minimal in-memory export with a compound style and a scalar variable.
    let file = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
    let page = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
    let root = "00000000-0000-0000-0000-000000000000";
    let tokens = json!({"sets":{"ConfidentialSet":{"tokens":{
        "PrivateShadow":{"type":"boxShadow","value":[{"color":"#112233","x":"2px","y":"4px","blur":"6px","spread":"1px"}]},
        "SecretInk":{"type":"color","value":"#123456"}
    }}}});
    let mut input = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (path, value) in [
        ("manifest.json".to_string(), json!({"type":"penpot/export-files","version":1,"files":[{"id":file,"name":"Kit"}]})),
        (format!("files/{file}/pages/{page}.json"), json!({"id":page,"name":"Page","index":0})),
        (format!("files/{file}/pages/{page}/{root}.json"), json!({"id":root,"type":"frame","shapes":[]})),
        (format!("files/{file}/tokens.json"), tokens),
    ] {
        input.start_file(path, zip::write::SimpleFileOptions::default()).unwrap();
        input.write_all(value.to_string().as_bytes()).unwrap();
    }
    let (doc, _) = figcraft_format::penpot::import(&input.finish().unwrap().into_inner()).unwrap();
    assert!(doc.styles.iter().any(|s| s.id.contains("PrivateShadow")));
    assert!(doc.variables.collections.iter().any(|c| c.id.contains("ConfidentialSet")));
    assert!(doc.variables.variables.iter().any(|v| v.id.contains("SecretInk")));
    let mut s = Session::new();
    *s.doc_mut().unwrap() = doc;
    ex(&mut s, "style.create", json!({"type":"paint","name":"Public","value":[{"type":"solid","color":"#123456"}]}));
    for params in [json!({"include":["Public"]}), json!({"description":"Next revision"})] {
        ex(&mut s, "library.publish", params);
        let bytes = crate::library_server::archive(s.doc().unwrap().published.as_ref().unwrap()).unwrap();
        let mut zip = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
        assert!(zip.by_name("library/document.json").is_ok());
        for i in 0..zip.len() {
            let mut member = zip.by_index(i).unwrap();
            let mut data = Vec::new();
            member.read_to_end(&mut data).unwrap();
            for name in ["ConfidentialSet", "PrivateShadow", "SecretInk"] {
                assert!(!String::from_utf8_lossy(&data).contains(name), "{name} leaked into {:?}", member.name());
            }
        }
        let lib = crate::library_server::read_archive(&bytes).unwrap();
        assert_eq!(lib.manifest.styles.len(), 1);
        assert_eq!(lib.manifest.styles[0].name, "Public");
        assert!(lib.manifest.collections.is_empty() && lib.manifest.variables.is_empty());
        s.doc_mut().unwrap().published = Some(Arc::new(lib));
    }
}

/// When `library.publishToServer` replays after the background upload finishes (Pass 3), the
/// document is stamped with the exact tokens carried in Pass 2's uploaded archive.
#[test]
fn publish_to_server_replay_stamps_tokens_from_uploaded_archive() {
    use crate::live::{Event as LiveEvent, HostOptions, LiveLink, NetReply, NetRequest, Presence, SessionInfo};
    use figcraft_collab::message::{ClientMsg, LibraryReply, LibraryReq};
    use std::sync::Mutex;

    #[derive(Default)]
    struct Wire {
        events: Vec<(u64, LiveEvent)>,
        uploaded: Option<Vec<u8>>,
    }
    struct Stub(Arc<Mutex<Wire>>);
    impl LiveLink for Stub {
        fn host(&mut self, _: u64, _: HostOptions) -> std::result::Result<SessionInfo, String> {
            Err("unused".into())
        }
        fn join(&mut self, _: u64, _: &str, _: &str) -> std::result::Result<(), String> {
            Ok(())
        }
        fn leave(&mut self, _: u64) {}
        fn presence(&mut self, _: u64, _: &Presence) {}
        fn send(&mut self, _: u64, _: ClientMsg) {}
        fn poll(&mut self) -> Vec<(u64, LiveEvent)> {
            std::mem::take(&mut self.0.lock().unwrap().events)
        }
        fn background(&mut self, job: u64, req: NetRequest) -> bool {
            let NetRequest::Library { req, .. } = req else { return false };
            let mut w = self.0.lock().unwrap();
            let reply = match req {
                LibraryReq::Fetch { .. } => Ok(LibraryReply::Empty),
                LibraryReq::Publish { archive } => {
                    w.uploaded = Some(archive);
                    Ok(LibraryReply::Published { version: 1 })
                }
                _ => Err("unexpected".into()),
            };
            w.events.push((0, LiveEvent::Net { job, reply: Box::new(NetReply::Library(reply)) }));
            true
        }
    }

    let mut s = Session::new();
    let alpha = ex(&mut s, "style.create", json!({"type": "paint", "name": "Alpha", "value": [{"type": "solid", "color": "#111111"}]}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let beta = ex(&mut s, "style.create", json!({"type": "paint", "name": "Beta", "value": [{"type": "solid", "color": "#222222"}]}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let coll = ex(&mut s, "variable.createCollection", json!({"name": "Tokens"}))["id"].as_str().unwrap().to_string();
    // Simulate a legacy doc whose styles & collections have zero GUIDs.
    {
        let doc = s.doc_mut().unwrap();
        for st in &mut doc.styles {
            st.guid = NodeGuid::ZERO;
        }
        for c in &mut doc.variables.collections {
            c.guid = NodeGuid::ZERO;
        }
    }

    let wire = Arc::new(Mutex::new(Wire::default()));
    s.live.install(Box::new(Stub(wire.clone())));
    let link = "figcraft://join?host=127.0.0.1:47900&file=f&token=t".to_string();
    assert_eq!(s.start_background("library.publishToServer", json!({"server": link, "include": [alpha, coll]})).unwrap(), None);
    // Pass 1 -> Fetch reply -> Pass 2 (uploads archive with minted GUIDs).
    s.live_poll();
    assert!(s.take_background_done().is_none() && s.waiting_for("library.publishToServer"));
    // Pass 2 -> Published reply -> Pass 3 (replays and stamps from Pass 2's archive, not fresh GUIDs).
    s.live_poll();
    let (_, res) = s.take_background_done().unwrap();
    assert_eq!(res.unwrap()["version"], 1);

    let uploaded_bytes = wire.lock().unwrap().uploaded.clone().expect("archive uploaded in Pass 2");
    let uploaded_lib = crate::library_server::read_archive(&uploaded_bytes).unwrap();
    let doc = s.doc().unwrap();
    assert_eq!(doc.style(&alpha).unwrap().guid, uploaded_lib.doc.style(&alpha).unwrap().guid);
    assert_eq!(Some(doc.style(&beta).unwrap().guid), uploaded_lib.doc.libraries.publish_excluded.as_ref().unwrap().style_guid(&beta));
    assert_eq!(doc.variables.collection_by_id(&coll).unwrap().guid, uploaded_lib.doc.variables.collection_by_id(&coll).unwrap().guid);
}

#[test]
fn publish_to_server_rejects_nonzero_expected_base_version_before_upload() {
    use crate::live::{Event as LiveEvent, HostOptions, LiveLink, NetRequest, Presence, PublishOptions, Published, SessionInfo};
    use figcraft_collab::message::ClientMsg;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct CountUploads(Arc<AtomicUsize>);
    impl LiveLink for CountUploads {
        fn host(&mut self, _: u64, _: HostOptions) -> std::result::Result<SessionInfo, String> {
            Err("unused".into())
        }
        fn join(&mut self, _: u64, _: &str, _: &str) -> std::result::Result<(), String> {
            Ok(())
        }
        fn leave(&mut self, _: u64) {}
        fn presence(&mut self, _: u64, _: &Presence) {}
        fn send(&mut self, _: u64, _: ClientMsg) {}
        fn poll(&mut self) -> Vec<(u64, LiveEvent)> {
            Vec::new()
        }
        fn upload(&mut self, _: PublishOptions) -> std::result::Result<Published, String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Err("upload reached".into())
        }
        fn background(&mut self, _: u64, req: NetRequest) -> bool {
            if matches!(req, NetRequest::Upload(_)) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
            false
        }
    }

    let uploads = Arc::new(AtomicUsize::new(0));
    let mut s = Session::new();
    s.live.install(Box::new(CountUploads(uploads.clone())));
    ex(&mut s, "style.create", json!({"type": "paint", "name": "Alpha", "value": [{"type": "solid", "color": "#111111"}]}));

    // Nonzero expectedBaseVersion is rejected before issuing any Upload request (sync and background).
    let err = s
        .execute("library.publishToServer", &json!({"server": "http://127.0.0.1:47900", "key": "secret", "expectedBaseVersion": 1}))
        .unwrap_err()
        .to_string();
    assert!(err.contains("expectedBaseVersion"), "{err}");
    assert_eq!(uploads.load(Ordering::SeqCst), 0, "must not upload a server file on incompatible base version");

    let bg_err = s
        .start_background("library.publishToServer", json!({"server": "http://127.0.0.1:47900", "key": "secret", "expectedBaseVersion": 1}))
        .unwrap_err()
        .to_string();
    assert!(bg_err.contains("expectedBaseVersion"), "{bg_err}");
    assert_eq!(uploads.load(Ordering::SeqCst), 0, "background path must not upload on incompatible base version");

    // Control: expectedBaseVersion == 0 reaches LiveLink::upload() and increments the counter.
    let ctrl_err = s
        .execute("library.publishToServer", &json!({"server": "http://127.0.0.1:47900", "key": "secret", "expectedBaseVersion": 0}))
        .unwrap_err()
        .to_string();
    assert!(ctrl_err.contains("upload reached"), "{ctrl_err}");
    assert_eq!(uploads.load(Ordering::SeqCst), 1, "zero-version control must reach upload()");
}

#[test]
fn publish_to_server_replay_recovers_excluded_style_token_by_exact_id() {
    use crate::live::{Event as LiveEvent, HostOptions, LiveLink, NetReply, NetRequest, Presence, SessionInfo};
    use figcraft_collab::message::{ClientMsg, LibraryReply, LibraryReq};
    use std::sync::Mutex;

    #[derive(Default)]
    struct Wire {
        events: Vec<(u64, LiveEvent)>,
        latest: Option<Vec<u8>>,
        version: u64,
    }
    struct Stub(Arc<Mutex<Wire>>);
    impl LiveLink for Stub {
        fn host(&mut self, _: u64, _: HostOptions) -> std::result::Result<SessionInfo, String> {
            Err("unused".into())
        }
        fn join(&mut self, _: u64, _: &str, _: &str) -> std::result::Result<(), String> {
            Ok(())
        }
        fn leave(&mut self, _: u64) {}
        fn presence(&mut self, _: u64, _: &Presence) {}
        fn send(&mut self, _: u64, _: ClientMsg) {}
        fn poll(&mut self) -> Vec<(u64, LiveEvent)> {
            std::mem::take(&mut self.0.lock().unwrap().events)
        }
        fn background(&mut self, job: u64, req: NetRequest) -> bool {
            let NetRequest::Library { req, .. } = req else { return false };
            let mut w = self.0.lock().unwrap();
            let reply = match req {
                LibraryReq::Fetch { .. } => match w.latest.clone() {
                    Some(archive) => Ok(LibraryReply::Library { version: w.version, archive }),
                    None => Ok(LibraryReply::Empty),
                },
                LibraryReq::Publish { archive } => {
                    w.version += 1;
                    w.latest = Some(archive);
                    Ok(LibraryReply::Published { version: w.version })
                }
                _ => Err("unexpected".into()),
            };
            w.events.push((0, LiveEvent::Net { job, reply: Box::new(NetReply::Library(reply)) }));
            true
        }
    }

    let mut s = Session::new();
    let alpha = ex(&mut s, "style.create", json!({"type": "paint", "name": "Alpha", "value": [{"type": "solid", "color": "#111111"}]}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    let beta = ex(&mut s, "style.create", json!({"type": "paint", "name": "Beta", "value": [{"type": "solid", "color": "#222222"}]}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    // Rename Alpha to Beta's exact ID and clear generation tokens on both styles.
    {
        let doc = s.doc_mut().unwrap();
        for st in &mut doc.styles {
            if st.id == alpha {
                st.name = beta.clone();
            }
            st.guid = NodeGuid::ZERO;
        }
    }

    let wire = Arc::new(Mutex::new(Wire::default()));
    s.live.install(Box::new(Stub(wire.clone())));
    let link = "figcraft://join?host=127.0.0.1:47900&file=f&token=t".to_string();

    // First publish: include only Alpha by ID; Beta is excluded.
    assert_eq!(s.start_background("library.publishToServer", json!({"server": link, "include": [alpha]})).unwrap(), None);
    s.live_poll();
    s.live_poll();
    let (_, res) = s.take_background_done().unwrap();
    assert_eq!(res.unwrap()["version"], 1);

    let v1_lib = crate::library_server::read_archive(wire.lock().unwrap().latest.as_ref().unwrap()).unwrap();
    let doc = s.doc().unwrap();
    let alpha_guid = doc.styles.iter().find(|st| st.id == alpha).unwrap().guid;
    let beta_guid = doc.styles.iter().find(|st| st.id == beta).unwrap().guid;
    assert_ne!(alpha_guid, beta_guid, "omitted style must not inherit offered style's guid via name fallback");
    assert_eq!(Some(beta_guid), v1_lib.doc.libraries.publish_excluded.as_ref().unwrap().style_guid(&beta));

    // Second publish without `include`: Beta must stay excluded (not re-offered as new).
    assert_eq!(s.start_background("library.publishToServer", json!({"server": link, "description": "v2"})).unwrap(), None);
    s.live_poll();
    s.live_poll();
    let (_, res2) = s.take_background_done().unwrap();
    let v2 = res2.unwrap();
    assert_eq!(v2["version"], 2);
    let v2_lib = crate::library_server::read_archive(wire.lock().unwrap().latest.as_ref().unwrap()).unwrap();
    assert!(v2_lib.manifest.style(&alpha).is_some_and(|st| st.published));
    assert!(v2_lib.manifest.style(&beta).is_none(), "omitted style must remain excluded on default republish");
}
