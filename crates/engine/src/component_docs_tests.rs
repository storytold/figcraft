//! A component's documentation link: set through `node.set`, refused unless it is a web link,
//! shown on instances of a set's variants, and kept through save, reopen and library publish.

use figcraft_doc::{NodeId, NodeKind};
use serde_json::{Value, json};

use crate::Session;
use crate::components::component_docs;
use crate::params::id_of;

const URL: &str = "https://design.example.com/button";

fn ok(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn idv(v: &Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

fn docs_url(s: &Session, id: NodeId) -> String {
    component_docs(s.doc().unwrap(), id).1
}

/// A "Button" set of two variants with `URL` on the set, and an instance of its second variant.
fn button_set(s: &mut Session) -> (NodeId, [NodeId; 2], NodeId) {
    let mut v = [NodeId(0); 2];
    for (i, name) in ["State=Default", "State=Hover"].into_iter().enumerate() {
        let f = idv(&ok(s, "frame.create", json!({"x": 100 * i, "y": 0, "width": 80, "height": 40, "name": name})));
        v[i] = idv(&ok(s, "component.create", json!({"ids": [f]})));
    }
    let set = idv(&ok(s, "component.combineVariants", json!({"ids": v})));
    ok(s, "node.set", json!({"id": set, "props": {"name": "Button", "docsUrl": URL}}));
    let inst = idv(&ok(s, "instance.create", json!({"component": v[1], "x": 0, "y": 300})));
    (set, v, inst)
}

#[test]
fn a_set_link_shows_on_its_variants_instances_and_only_web_links_are_taken() {
    let mut s = Session::new();
    let (set, v, inst) = button_set(&mut s);
    assert_eq!(docs_url(&s, inst), URL, "an instance of a variant shows its set's link");
    // A variant's own link comes first; clearing it falls back to the set's again.
    ok(&mut s, "node.set", json!({"id": v[1], "props": {"docsUrl": "https://design.example.com/hover"}}));
    assert_eq!(docs_url(&s, inst), "https://design.example.com/hover");
    ok(&mut s, "node.set", json!({"id": v[1], "props": {"docsUrl": ""}}));
    assert_eq!(docs_url(&s, inst), URL);
    // Anything but an http(s) link is refused and changes nothing.
    let before = s.doc().unwrap().clone();
    // Malformed links a browser couldn't open are refused too, so every link taken opens.
    let bad_links = [
        json!("javascript:alert(1)"),
        json!("ftp://example.com"),
        json!("mailto:design@example.com"),
        json!("example.com"),
        json!("https://"),
        json!("https://example.com/a<b"),
        json!("https://exa|mple.com"),
        json!("https://example.com/\"x\""),
        json!(42),
    ];
    for bad in bad_links {
        assert!(s.execute("node.set", &json!({"id": set, "props": {"docsUrl": bad}})).is_err(), "{bad} is refused");
        assert_eq!(s.doc().unwrap(), &before, "a refused {bad} changes nothing");
    }
    // Only components and sets have one.
    assert!(s.execute("node.set", &json!({"id": inst, "props": {"docsUrl": URL}})).is_err());
    // Plain web links with a path, query, fragment or port are taken.
    for good in ["http://example.com", "https://example.com:8443/docs/button?tab=usage#states"] {
        ok(&mut s, "node.set", json!({"id": v[0], "props": {"docsUrl": good}}));
        assert_eq!(docs_url(&s, v[0]), good);
    }
    // Agents read it.
    let read = ok(&mut s, "node.get", json!({"id": set}));
    assert_eq!(read["docsUrl"], URL, "{read}");
}

#[test]
fn a_variant_shows_its_sets_guidance_and_its_own_note_each_named() {
    let mut s = Session::new();
    let (set, v, inst) = button_set(&mut s);
    let description = |s: &Session, id| component_docs(s.doc().unwrap(), id).0;
    assert_eq!(description(&s, inst), "", "neither has one");
    ok(&mut s, "node.set", json!({"id": v[1], "props": {"description": "Only on hover"}}));
    assert_eq!(description(&s, inst), "Only on hover", "only the variant's, unlabelled");
    ok(&mut s, "node.set", json!({"id": set, "props": {"description": " Use one per form "}}));
    let name = |id| s.doc().unwrap().node(id).unwrap().name.clone();
    let both = format!("Set {}: Use one per form\n\nVariant {}: Only on hover", name(set), name(v[1]));
    assert_eq!(description(&s, inst), both, "both, the set's first, each under its source");
    // A set and its variant can share a name: the role still tells the notes apart.
    ok(&mut s, "node.set", json!({"id": v[1], "props": {"name": "Button"}}));
    assert_eq!(description(&s, inst), "Set Button: Use one per form\n\nVariant Button: Only on hover");
    use crate::components::{NoteSource, component_docs_with_labels};
    let (localized, _) = component_docs_with_labels(s.doc().unwrap(), inst, |source, name, note| match source {
        NoteSource::Set => format!("{name} (ensemble) — {note}"),
        NoteSource::Variant => format!("{name} (variante) — {note}"),
    });
    assert_eq!(localized, "Button (ensemble) — Use one per form\n\nButton (variante) — Only on hover");
    // A variant without its own note shows the set's guidance once.
    assert_eq!(description(&s, v[0]), "Use one per form");
    ok(&mut s, "node.set", json!({"id": v[1], "props": {"description": "Use one per form"}}));
    assert_eq!(description(&s, inst), "Use one per form", "the same note isn't repeated");
    assert_eq!(description(&s, set), "Use one per form", "a set shows only its own");
}

#[test]
fn the_design_context_gives_the_link_the_instance_shows() {
    let mut s = Session::new();
    let (set, v, inst) = button_set(&mut s);
    let own = "https://design.example.com/hover";
    ok(&mut s, "node.set", json!({"id": v[1], "props": {"docsUrl": own}}));
    let ctx = ok(&mut s, "inspect.designContext", json!({"ids": [inst]}));
    assert_eq!(ctx["nodes"][0]["docsUrl"], own, "the variant's own link, not the set's: {ctx}");
    assert_eq!(ctx["components"][set.to_string()]["docsUrl"], URL, "{ctx}");
}

#[test]
fn the_link_survives_save_reopen_and_library_publish() {
    let dir = std::env::temp_dir().join(format!("figcraft-docs-url-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("kit.figcraft").to_string_lossy().into_owned();
    let mut lib = Session::new();
    let (set, _, inst) = button_set(&mut lib);
    let published = ok(&mut lib, "library.publish", json!({}));
    ok(&mut lib, "file.saveAs", json!({"path": path}));
    // Reopened.
    let mut back = Session::empty();
    ok(&mut back, "file.open", json!({"path": path}));
    assert_eq!(docs_url(&back, set), URL);
    assert_eq!(docs_url(&back, inst), URL);
    // Another file using the library: an instance placed from it shows the link.
    let mut user = Session::new();
    ok(&mut user, "library.add", json!({"path": path}));
    let lid = published["id"].as_str().unwrap();
    let placed = idv(&ok(&mut user, "library.place", json!({"library": lid, "component": "Button", "x": 0, "y": 0})));
    assert!(matches!(user.doc().unwrap().node(placed).map(|n| &n.kind), Some(NodeKind::Instance { .. })));
    assert_eq!(docs_url(&user, placed), URL);
    let _ = std::fs::remove_dir_all(&dir);
}
