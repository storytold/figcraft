//! Native layer paste retains genuine main components, deduplicates their dependencies, and links
//! earlier instances by file-scoped identity. All source documents here are constructed in code.

use base64::Engine as _;
use figcraft_format::fig::kiwi::Kv;
use serde_json::json;

use figcraft_doc::NodeKind;

use super::{NodeId, Session, params};
use crate::cmd::edit::{CLIP_CLOSE, CLIP_OPEN};

const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

type Fields = Vec<(&'static str, Kv<'static>)>;

fn o(f: Fields) -> Kv<'static> {
    Kv::Object(f)
}

fn g(local: u64) -> Kv<'static> {
    o(vec![("sessionID", Kv::Uint(1)), ("localID", Kv::Uint(local))])
}

fn xy(x: f32, y: f32) -> Kv<'static> {
    o(vec![("x", Kv::Float(x)), ("y", Kv::Float(y))])
}

fn node(id: u64, parent: Option<(u64, &str)>, ty: &'static str, name: &str, mut more: Fields) -> Kv<'static> {
    let mut v = vec![("guid", if id == 0 { o(vec![("sessionID", Kv::Uint(0)), ("localID", Kv::Uint(0))]) } else { g(id) })];
    if let Some((p, pos)) = parent {
        let pg = if p == 0 { o(vec![("sessionID", Kv::Uint(0)), ("localID", Kv::Uint(0))]) } else { g(p) };
        v.push(("parentIndex", o(vec![("guid", pg), ("position", Kv::Str(pos.into()))])));
    }
    v.push(("type", Kv::Enum(ty)));
    v.push(("name", Kv::Str(name.into())));
    v.append(&mut more);
    o(v)
}

fn main_nodes(parent: u64, id: u64, key: Option<&'static str>) -> Vec<Kv<'static>> {
    let mut f = vec![("size", xy(40.0, 20.0))];
    if let Some(k) = key {
        f.push(("key", Kv::Str(k.into())));
    }
    vec![node(id, Some((parent, "!")), "SYMBOL", "Button", f), node(id + 1, Some((id, "!")), "RECTANGLE", "Face", vec![("size", xy(40.0, 20.0))])]
}

/// A paste of the main alone, as the first copy.
fn payload_main(id: u64, key: Option<&'static str>) -> Vec<Kv<'static>> {
    let mut v = vec![node(0, None, "DOCUMENT", "Document", vec![]), node(1, Some((0, "!")), "CANVAS", "Page", vec![])];
    v.extend(main_nodes(1, id, key));
    v
}

/// A paste of an instance of the main `id`, whose definition travels in the hidden canvas.
fn payload_instance(id: u64, key: Option<&'static str>, with_main: bool) -> Vec<Kv<'static>> {
    let mut v = vec![
        node(0, None, "DOCUMENT", "Document", vec![]),
        node(1, Some((0, "!")), "CANVAS", "Page", vec![]),
        node(2, Some((0, "~")), "CANVAS", "Internal", vec![("internalOnly", Kv::Bool(true))]),
        node(30, Some((1, "!")), "INSTANCE", "Copy", vec![("size", xy(40.0, 20.0)), ("symbolData", o(vec![("symbolID", g(id))]))]),
    ];
    if with_main {
        v.extend(main_nodes(2, id, key));
    }
    v
}

fn html(nodes: Vec<Kv<'static>>, file: &str) -> String {
    let bytes = figcraft_format::fig::pack_canvas(&schema(), &o(vec![("nodeChanges", Kv::Array(nodes))])).expect("packs");
    let meta = B64.encode(json!({"fileKey": file}).to_string());
    format!(
        r#"<meta charset="utf-8"><span data-metadata="<!--(figmeta){meta}(/figmeta)-->"></span><span data-buffer="<!--{CLIP_OPEN}{}{CLIP_CLOSE}-->"></span>"#,
        B64.encode(bytes)
    )
}

fn paste(s: &mut Session, html: String) -> serde_json::Value {
    // A paste goes into the selected frame: the main just pasted is not a place for its instances.
    s.execute("select.set", &json!({"ids": []})).expect("clears");
    s.execute("edit.pasteDesignLayers", &json!({ "html": html })).expect("pastes")
}

fn ids(r: &serde_json::Value) -> Vec<NodeId> {
    r["ids"].as_array().unwrap().iter().filter_map(params::id_of).collect()
}

fn components(s: &Session) -> Vec<NodeId> {
    s.doc().unwrap().nodes().filter(|n| matches!(n.kind, NodeKind::Component { .. })).map(|n| n.id).collect()
}

fn instance_main(s: &Session, instance: NodeId) -> NodeId {
    match &s.doc().unwrap().node(instance).unwrap().kind {
        NodeKind::Instance { component, .. } => *component,
        k => panic!("not an instance: {k:?}"),
    }
}

#[test]
fn instances_pasted_after_their_mains_link_to_them() {
    let mut s = Session::new();
    let a = paste(&mut s, html(payload_main(20, None), "F1"));
    let main = ids(&a)[0];
    assert_eq!(components(&s), [main]);
    let r = paste(&mut s, html(payload_instance(20, None, true), "F1"));
    let copy = ids(&r)[0];
    assert_eq!(instance_main(&s, copy), main, "the instance shows the main pasted first");
    assert_eq!(components(&s), [main], "no second component came along");
    let doc = s.doc().unwrap();
    let face = doc.node(copy).unwrap().children[0];
    let source = doc.node(face).unwrap().source.expect("the layer is linked to the main's layer");
    assert!(doc.is_ancestor(main, source), "inside the main");
    assert!(r.get("warnings").is_none_or(|w| w.as_array().is_some_and(|w| w.is_empty())), "{r}");
    s.execute("select.set", &json!({"ids": [copy]})).unwrap();
    s.execute("component.goToMain", &json!({"id": copy})).expect("goToMain succeeds");
}

#[test]
fn one_undo_removes_the_pasted_instance_and_keeps_the_main() {
    let mut s = Session::new();
    let main = ids(&paste(&mut s, html(payload_main(20, None), "F1")))[0];
    let copy = ids(&paste(&mut s, html(payload_instance(20, None, true), "F1")))[0];
    assert!(s.undo().unwrap());
    let doc = s.doc().unwrap();
    assert!(!doc.contains(copy));
    assert!(doc.contains(main));
    assert_eq!(components(&s), [main]);
}

#[test]
fn a_main_from_another_figma_file_is_not_matched_by_guid_alone() {
    let mut s = Session::new();
    let main = ids(&paste(&mut s, html(payload_main(20, None), "F1")))[0];
    let r = paste(&mut s, html(payload_instance(20, None, true), "F2"));
    let copy = ids(&r)[0];
    assert_ne!(instance_main(&s, copy), main, "the same guid in another file is another component");
    assert_eq!(components(&s).len(), 2);
    let source = s.doc().unwrap().node(instance_main(&s, copy)).unwrap();
    assert_eq!(source.plugin_data["fig.file"], "F2");
    assert!(!s.doc().unwrap().is_remote(source.id));
}

#[test]
fn the_same_library_key_links_whatever_the_guids() {
    let mut s = Session::new();
    let main = ids(&paste(&mut s, html(payload_main(20, Some("btn")), "F1")))[0];
    let r = paste(&mut s, html(payload_instance(77, Some("btn"), true), "F2"));
    let copy = ids(&r)[0];
    assert_eq!(instance_main(&s, copy), main);
    assert_eq!(components(&s), [main], "the pasted main did not come along as a second component");
    // Its layers follow the main's too, though their guids name nothing in this file.
    let doc = s.doc().unwrap();
    let face = doc.node(copy).unwrap().children[0];
    let source = doc.node(face).unwrap().source.expect("linked");
    assert!(doc.contains(source) && doc.is_ancestor(main, source), "inside the main");
    s.execute("node.set", &json!({"ids": [source], "props": {"visible": false}})).unwrap();
    assert!(!s.doc().unwrap().node(face).unwrap().visible, "an edit to the main reaches the instance");
}

/// Write a genuine published key in the native copy's componentKey field, leaving GUIDs free
/// to differ in the two source files.
fn published(nodes: Vec<Kv<'static>>, key: &'static str) -> Vec<Kv<'static>> {
    nodes
        .into_iter()
        .map(|mut node| {
            if node.get("type").and_then(Kv::str) == Some("SYMBOL")
                && let Kv::Object(fields) = &mut node
            {
                fields.push(("componentKey", Kv::Str(key.into())));
            }
            node
        })
        .collect()
}

#[test]
fn native_component_keys_link_genuine_mains_across_files_and_after_removal() {
    const KEY: &str = "abcdef0123456789abcdef0123456789abcdef01";
    let mut s = Session::new();
    let a = ids(&paste(&mut s, html(published(payload_instance(20, None, true), KEY), "SourceA")))[0];
    let main = instance_main(&s, a);
    assert_eq!(s.doc().unwrap().node(main).unwrap().plugin_data["fig.key"], KEY);
    let b = ids(&paste(&mut s, html(published(payload_instance(70, None, true), KEY), "SourceB")))[0];
    assert_eq!(instance_main(&s, b), main);
    assert_eq!(components(&s), [main]);
    assert_eq!(s.doc().unwrap().node(a).unwrap().plugin_data[figcraft_doc::FIGMA_MAIN_KEY], KEY);
    s.doc_mut().unwrap().remove(main).unwrap();
    let replacement = ids(&paste(&mut s, html(published(payload_main(90, None), KEY), "LibraryFile")))[0];
    assert_eq!(instance_main(&s, a), replacement);
    assert_eq!(instance_main(&s, b), replacement);
    assert_eq!(s.doc().unwrap().node(a).unwrap().plugin_data[figcraft_doc::FIGMA_MAIN_KEY], KEY, "a relink keeps the published identity");
}

#[test]
fn same_file_copies_teach_published_keys_to_mains_from_older_saves() {
    const KEY: &str = "abcdef0123456789abcdef0123456789abcdef01";
    let mut s = Session::new();
    let original = ids(&paste(&mut s, html(payload_instance(20, None, true), "First")))[0];
    let main = instance_main(&s, original);
    assert!(!s.doc().unwrap().node(main).unwrap().plugin_data.contains_key("fig.key"));
    paste(&mut s, html(published(payload_instance(20, None, true), KEY), "First"));
    assert_eq!(s.doc().unwrap().node(main).unwrap().plugin_data["fig.key"], KEY);
    assert_eq!(s.doc().unwrap().node(original).unwrap().plugin_data[figcraft_doc::FIGMA_MAIN_KEY], KEY);
    let cross_file = ids(&paste(&mut s, html(published(payload_instance(70, None, true), KEY), "Second")))[0];
    assert_eq!(instance_main(&s, cross_file), main);
    assert_eq!(components(&s), [main]);
}

#[test]
fn swapping_a_pasted_instance_retargets_its_published_and_scoped_identity() {
    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let mut s = Session::new();
    let copy = ids(&paste(&mut s, html(published(payload_instance(20, None, true), A), "First")))[0];
    let other = ids(&paste(&mut s, html(published(payload_main(50, None), B), "Second")))[0];
    s.execute("instance.swap", &json!({"ids":[copy],"component":other})).unwrap();
    let identity = &s.doc().unwrap().node(copy).unwrap().plugin_data;
    assert_eq!(identity["fig.file"], "First");
    assert_eq!(identity["fig.mainFile"], "Second");
    assert_eq!(identity["fig.main"], "1:50");
    assert_eq!(identity[figcraft_doc::FIGMA_MAIN_KEY], B);
    s.doc_mut().unwrap().remove(other).unwrap();
    paste(&mut s, html(payload_main(50, None), "First"));
    assert_eq!(instance_main(&s, copy), other, "the original main and a colliding guid cannot take this instance");
    let replacement = ids(&paste(&mut s, html(published(payload_main(80, None), B), "PublishedLibrary")))[0];
    assert_eq!(instance_main(&s, copy), replacement);

    let local = ids(&paste(&mut s, html(payload_main(90, None), "Anonymous")))[0];
    s.doc_mut().unwrap().node_mut(local).unwrap().plugin_data.clear();
    s.execute("instance.swap", &json!({"ids":[copy],"component":local})).unwrap();
    let data = &s.doc().unwrap().node(copy).unwrap().plugin_data;
    for key in ["fig.main", "fig.mainFile", figcraft_doc::FIGMA_MAIN_KEY] {
        assert!(!data.contains_key(key));
    }
    s.doc_mut().unwrap().remove(local).unwrap();
    paste(&mut s, html(published(payload_main(70, None), B), "Third"));
    assert_eq!(instance_main(&s, copy), local, "a local swap must not revert to a former published target");
}

#[test]
fn explicitly_detaching_a_published_instance_survives_later_pastes() {
    const KEY: &str = "0123456789abcdef0123456789abcdef01234567";
    let mut s = Session::new();
    let copy = ids(&paste(&mut s, html(published(payload_instance(20, None, true), KEY), "F1")))[0];
    s.execute("component.detach", &json!({"ids":[copy]})).unwrap();
    paste(&mut s, html(published(payload_instance(70, None, true), KEY), "F2"));
    let detached = s.doc().unwrap().node(copy).unwrap();
    assert!(matches!(detached.kind, NodeKind::Frame));
    assert!(!detached.plugin_data.contains_key(figcraft_doc::FIGMA_MAIN_KEY));
    assert!(!detached.plugin_data.contains_key("fig.main"));
}

/// A paste from file `file` of an instance of library main `btn` whose layers are `layers` (name,
/// kind), in that order: the main there is another version of the one pasted first.
fn versioned(s: &mut Session, file: &str, layers: &[(&str, &'static str)]) -> NodeId {
    let mut v = vec![
        node(0, None, "DOCUMENT", "Document", vec![]),
        node(1, Some((0, "!")), "CANVAS", "Page", vec![]),
        node(2, Some((0, "~")), "CANVAS", "Internal", vec![("internalOnly", Kv::Bool(true))]),
        node(30, Some((1, "!")), "INSTANCE", "Copy", vec![("size", xy(40.0, 20.0)), ("symbolData", o(vec![("symbolID", g(70))]))]),
        node(70, Some((2, "!")), "SYMBOL", "Button", vec![("size", xy(40.0, 20.0)), ("key", Kv::Str("btn".into()))]),
    ];
    for (i, (name, kind)) in layers.iter().enumerate() {
        let at = ["!", "\"", "#"][i];
        v.push(node(71 + i as u64, Some((70, at)), kind, name, vec![("size", xy(10.0, 10.0))]));
    }
    ids(&paste(s, html(v, file)))[0]
}

/// Each layer of instance `copy` by name, with the name of the main layer it mirrors (`None` when
/// that layer is not in the document).
fn mirrored(s: &Session, copy: NodeId, main: NodeId) -> Vec<(String, Option<String>)> {
    let doc = s.doc().unwrap();
    doc.node(copy)
        .unwrap()
        .children
        .iter()
        .map(|c| {
            let n = doc.node(*c).unwrap();
            let src = n.source.and_then(|id| doc.node(id)).filter(|m| doc.is_ancestor(main, m.id));
            (n.name.clone(), src.map(|m| m.name.clone()))
        })
        .collect()
}

#[test]
fn layers_of_another_version_of_a_library_main_link_by_name() {
    let two = [("Icon", "FRAME"), ("Label", "FRAME")];
    let mut first = vec![
        node(0, None, "DOCUMENT", "Document", vec![]),
        node(1, Some((0, "!")), "CANVAS", "Page", vec![]),
        node(20, Some((1, "!")), "SYMBOL", "Button", vec![("size", xy(40.0, 20.0)), ("key", Kv::Str("btn".into()))]),
    ];
    for (i, (name, kind)) in two.iter().enumerate() {
        first.push(node(21 + i as u64, Some((20, ["!", "\""][i])), kind, name, vec![("size", xy(10.0, 10.0))]));
    }
    let mut s = Session::new();
    let main = ids(&paste(&mut s, html(first, "F1")))[0];
    // The same layers in the other order: each still mirrors its namesake, not the one in its place.
    let swapped = versioned(&mut s, "F2", &[("Label", "FRAME"), ("Icon", "FRAME")]);
    assert_eq!(instance_main(&s, swapped), main);
    for (name, src) in mirrored(&s, swapped, main) {
        assert_eq!(src.as_deref(), Some(name.as_str()), "{name}");
    }
    // A layer the main here doesn't have: the others still link; none points outside the main.
    let more = versioned(&mut s, "F3", &[("Icon", "FRAME"), ("Label", "FRAME"), ("Badge", "FRAME")]);
    assert_eq!(instance_main(&s, more), main);
    let layers = mirrored(&s, more, main);
    assert!(layers.iter().all(|(name, src)| src.as_deref() == Some(name.as_str())), "{layers:?}");
    assert!(layers.iter().any(|(name, _)| name == "Label"), "{layers:?}");
    let doc = s.doc().unwrap();
    let label = doc.node(more).unwrap().children.iter().copied().find(|c| doc.node(*c).is_some_and(|n| n.name == "Label")).unwrap();
    let source = doc.node(label).unwrap().source.unwrap();
    s.execute("node.set", &json!({"ids": [source], "props": {"visible": false}})).unwrap();
    assert!(!s.doc().unwrap().node(label).unwrap().visible, "an edit to the main reaches the instance");
}

#[test]
fn a_copy_without_a_definition_never_fabricates_a_main() {
    let mut s = Session::new();
    let r = paste(&mut s, html(payload_instance(20, None, false), "F1"));
    let copy = ids(&r)[0];
    assert!(components(&s).is_empty());
    let n = s.doc().unwrap().node(copy).unwrap();
    assert_eq!(n.plugin_data["fig.main"], "1:20");
    assert!(r["warnings"].to_string().contains("absent"), "{r}");
}

/// A component set of two variants (`v1`, `v2`; each with one layer after it) under `parent`.
fn set_nodes(parent: u64, set: u64, v1: u64, v2: u64) -> Vec<Kv<'static>> {
    let flag = vec![("isStateGroup", Kv::Bool(true)), ("size", xy(100.0, 20.0))];
    let mut v = vec![node(set, Some((parent, "!")), "FRAME", "Button", flag)];
    for (at, id, name) in [("!", v1, "State=Default"), ("\"", v2, "State=Hover")] {
        v.push(node(id, Some((set, at)), "SYMBOL", name, vec![("size", xy(40.0, 20.0))]));
        v.push(node(id + 1, Some((id, "!")), "RECTANGLE", "Face", vec![("size", xy(40.0, 20.0))]));
    }
    v
}

fn page_nodes() -> Vec<Kv<'static>> {
    vec![node(0, None, "DOCUMENT", "Document", vec![]), node(1, Some((0, "!")), "CANVAS", "Page", vec![])]
}

fn hidden_canvas() -> Kv<'static> {
    node(2, Some((0, "~")), "CANVAS", "Internal", vec![("internalOnly", Kv::Bool(true))])
}

fn instance_of(id: u64, main: u64, parent: u64, pos: &'static str) -> Kv<'static> {
    node(id, Some((parent, pos)), "INSTANCE", "Copy", vec![("size", xy(40.0, 20.0)), ("symbolData", o(vec![("symbolID", g(main))]))])
}

fn sets(s: &Session) -> usize {
    s.doc().unwrap().nodes().filter(|n| matches!(n.kind, NodeKind::ComponentSet { .. })).count()
}

#[test]
fn a_variant_instance_links_to_the_set_pasted_earlier() {
    let mut s = Session::new();
    let mut first = page_nodes();
    first.extend(set_nodes(1, 20, 21, 23));
    paste(&mut s, html(first, "F1"));
    let before = components(&s);
    assert_eq!(before.len(), 2);
    assert_eq!(sets(&s), 1);
    let mut second = page_nodes();
    second.push(hidden_canvas());
    second.push(instance_of(30, 23, 1, "!"));
    second.extend(set_nodes(2, 20, 21, 23));
    let r = paste(&mut s, html(second, "F1"));
    let main = instance_main(&s, ids(&r)[0]);
    assert!(before.contains(&main), "the instance's main is a variant already in the file");
    assert_eq!(s.doc().unwrap().node(main).unwrap().name, "State=Hover");
    assert_eq!(components(&s), before, "no variant came along");
    assert_eq!(sets(&s), 1, "no second set came along");
}

#[test]
fn promoting_a_partial_set_adds_new_variants_and_keeps_edited_ones() {
    let mut s = Session::new();
    let mut first = page_nodes();
    first.push(hidden_canvas());
    first.push(instance_of(30, 21, 1, "!"));
    first.extend(set_nodes(2, 20, 21, 23).into_iter().take(3));
    let copy = ids(&paste(&mut s, html(first, "F1")))[0];
    let default = instance_main(&s, copy);
    let set = s.doc().unwrap().node(default).unwrap().parent.unwrap();
    let face = s.doc().unwrap().node(default).unwrap().children[0];
    s.execute("node.set", &json!({"ids":[face], "props":{"visible":false}})).unwrap();
    let mut full = page_nodes();
    full.extend(set_nodes(1, 20, 21, 23));
    let promoted = ids(&paste(&mut s, html(full, "F1")));
    assert_eq!(promoted, [set]);
    let doc = s.doc().unwrap();
    let children = &doc.node(set).unwrap().children;
    assert_eq!(children.len(), 2);
    assert_eq!(children[0], default);
    assert!(!doc.node(face).unwrap().visible);
    assert_eq!(doc.node(children[1]).unwrap().name, "State=Hover");
    assert_eq!(doc.node(children[1]).unwrap().children.len(), 1);
    assert_eq!(instance_main(&s, copy), default);
}

#[test]
fn additional_cached_variants_join_the_existing_set() {
    let mut s = Session::new();
    let mut first = page_nodes();
    first.push(hidden_canvas());
    first.push(instance_of(30, 21, 1, "!"));
    first.extend(set_nodes(2, 20, 21, 23).into_iter().take(3));
    let a = ids(&paste(&mut s, html(first, "F1")))[0];
    let default = instance_main(&s, a);
    let set = s.doc().unwrap().node(default).unwrap().parent.unwrap();
    let mut second = page_nodes();
    second.push(hidden_canvas());
    second.push(instance_of(30, 23, 1, "!"));
    second.extend(set_nodes(2, 20, 21, 23));
    let b = ids(&paste(&mut s, html(second, "F1")))[0];
    let hover = instance_main(&s, b);
    assert_eq!(s.doc().unwrap().node(hover).unwrap().parent, Some(set));
    assert_eq!(s.doc().unwrap().node(set).unwrap().children, [default, hover]);
    assert_eq!(components(&s).len(), 2);
    assert_eq!(sets(&s), 1);
}

#[test]
fn pasting_a_missing_main_updates_a_component_and_its_existing_follower() {
    let mut s = Session::new();
    let mut outer = page_nodes();
    outer.push(node(20, Some((1, "!")), "SYMBOL", "Outer", vec![]));
    outer.push(instance_of(25, 40, 20, "!"));
    let main = ids(&paste(&mut s, html(outer, "F1")))[0];
    let copy = ids(&paste(&mut s, html(payload_instance(20, None, false), "F1")))[0];
    assert_eq!(instance_main(&s, copy), main);
    let inner = ids(&paste(&mut s, html(payload_main(40, None), "F1")))[0];
    let doc = s.doc().unwrap();
    for parent in [main, copy] {
        let nested = doc.get(parent).unwrap().children[0];
        assert_eq!(instance_main(&s, nested), inner);
        assert_eq!(doc.get(nested).unwrap().children.len(), 1);
    }
}

#[test]
fn pasting_an_instance_recovers_its_nested_main_when_outer_already_exists() {
    let mut s = Session::new();
    let outer = ids(&paste(&mut s, html(payload_main(20, None), "F1")))[0];
    let mut second = payload_instance(40, None, false);
    second.extend(main_nodes(2, 20, None));
    second.extend(main_nodes(20, 40, None));
    let copy = ids(&paste(&mut s, html(second, "F1")))[0];
    let inner = instance_main(&s, copy);
    assert_ne!(outer, inner);
    assert!(matches!(s.doc().unwrap().get(inner).unwrap().kind, NodeKind::Component { .. }));
    assert_eq!(components(&s).len(), 2);
    assert_eq!(s.doc().unwrap().get(outer).unwrap().children.len(), 1);
}

#[test]
fn a_nested_instance_inside_a_pasted_main_links_too() {
    let mut s = Session::new();
    let outer = |parent: u64| {
        vec![
            node(20, Some((parent, "!")), "SYMBOL", "Outer", vec![("size", xy(80.0, 40.0))]),
            node(21, Some((20, "!")), "RECTANGLE", "Face", vec![("size", xy(80.0, 40.0))]),
            instance_of(25, 40, 20, "\""),
        ]
    };
    let inner = |parent: u64, pos: &'static str| {
        vec![
            node(40, Some((parent, pos)), "SYMBOL", "Inner", vec![("size", xy(40.0, 20.0))]),
            node(41, Some((40, "!")), "RECTANGLE", "Face", vec![("size", xy(40.0, 20.0))]),
        ]
    };
    let mut first = page_nodes();

    first.extend(outer(1));
    first.extend(inner(1, "\""));
    paste(&mut s, html(first, "F1"));
    let main = s.doc().unwrap().nodes().find(|n| n.name == "Outer").unwrap().id;
    let before = components(&s);
    let mut second = page_nodes();
    second.push(hidden_canvas());
    second.push(instance_of(30, 20, 1, "!"));
    second.extend(outer(2));
    second.extend(inner(2, "\""));
    let r = paste(&mut s, html(second, "F1"));
    let copy = ids(&r)[0];
    assert_eq!(instance_main(&s, copy), main, "the copy shows the main pasted first");
    assert_eq!(components(&s), before, "no component came along");
    let doc = s.doc().unwrap();
    let nested: Vec<NodeId> =
        doc.subtree(copy).into_iter().filter(|i| *i != copy && matches!(doc.node(*i).unwrap().kind, NodeKind::Instance { .. })).collect();
    assert_eq!(nested.len(), 1);
    let in_main: Vec<NodeId> = doc.subtree(main).into_iter().filter(|i| matches!(doc.node(*i).unwrap().kind, NodeKind::Instance { .. })).collect();
    assert_eq!(in_main.len(), 1);
    let inner = instance_main(&s, in_main[0]);
    assert_eq!(instance_main(&s, nested[0]), inner, "the nested instance shows the inner main the first paste brought");
    assert!(doc.contains(inner));
}

#[test]
fn cached_nested_mains_keep_real_defaults_and_their_per_instance_overrides() {
    let mut payload = page_nodes();
    payload.push(hidden_canvas());
    payload.push(node(20, Some((2, "!")), "SYMBOL", "Outer", vec![("size", xy(80.0, 40.0))]));
    payload.push(instance_of(25, 40, 20, "!"));
    payload.extend(main_nodes(2, 40, None));
    payload.push(instance_of(30, 20, 1, "!"));
    let override_row = o(vec![("guidPath", o(vec![("guids", Kv::Array(vec![g(41)]))])), ("visible", Kv::Bool(false))]);
    let symbol = o(vec![("symbolID", g(40)), ("symbolOverrides", Kv::Array(vec![override_row]))]);
    payload.push(node(31, Some((1, "#")), "INSTANCE", "Hidden Face", vec![("size", xy(40.0, 20.0)), ("symbolData", symbol)]));
    let mut s = Session::new();
    let placed = ids(&paste(&mut s, html(payload, "F1")));
    let outer = instance_main(&s, placed[0]);
    let inner = instance_main(&s, placed[1]);
    assert_eq!(components(&s).len(), 2);
    let doc = s.doc().unwrap();
    let slot = doc.node(outer).unwrap().children[0];
    let nested = doc.node(placed[0]).unwrap().children[0];
    assert_eq!(instance_main(&s, slot), inner);
    assert_eq!(instance_main(&s, nested), inner);
    let face = doc.node(inner).unwrap().children[0];
    let overridden = doc.node(placed[1]).unwrap().children[0];
    assert!(doc.node(face).unwrap().visible, "genuine main retains its visible face");
    assert!(!doc.node(overridden).unwrap().visible, "explicit override stays on this instance");
    assert_eq!(doc.node(overridden).unwrap().source, Some(face));
    s.execute("node.set", &json!({"ids":[face], "props":{"opacity":0.25}})).unwrap();
    let doc = s.doc().unwrap();
    assert!(!doc.node(overridden).unwrap().visible);
    assert_eq!(doc.node(overridden).unwrap().opacity, 0.25);
    assert_eq!(doc.node(doc.node(nested).unwrap().children[0]).unwrap().opacity, 0.25);
}

#[test]
fn a_duplicated_main_does_not_take_later_pastes() {
    let mut s = Session::new();
    let main = ids(&paste(&mut s, html(payload_main(20, Some("btn")), "F1")))[0];
    // An instance, detached, then made a component: a copy of the main that FigCraft made.
    let inst = ids(&s.execute("edit.duplicate", &json!({"ids": [main]})).unwrap())[0];
    s.execute("component.detach", &json!({"ids": [inst]})).unwrap();
    s.execute("component.create", &json!({"ids": [inst]})).unwrap();
    assert!(matches!(s.doc().unwrap().node(inst).unwrap().kind, NodeKind::Component { .. }));
    let copy_data = &s.doc().unwrap().node(inst).unwrap().plugin_data;
    assert!(copy_data.keys().all(|k| !matches!(k.as_str(), "fig.guid" | "fig.key" | "fig.file")), "{copy_data:?}");
    let r = paste(&mut s, html(payload_instance(20, Some("btn"), true), "F1"));
    assert_eq!(instance_main(&s, ids(&r)[0]), main, "the original takes the paste");
    // Without the original, the copy is not the pasted main.
    s.execute("edit.delete", &json!({"ids": [main]})).unwrap();
    let r = paste(&mut s, html(payload_instance(20, Some("btn"), true), "F1"));
    assert_ne!(instance_main(&s, ids(&r)[0]), inst, "the copy never carried the main's identity");
}

#[test]
fn a_duplicated_variant_does_not_carry_the_identity() {
    let mut s = Session::new();
    let mut first = page_nodes();
    first.extend(set_nodes(1, 20, 21, 23));
    paste(&mut s, html(first, "F1"));
    let before = components(&s);
    let guids = |s: &Session| s.doc().unwrap().nodes().filter(|n| n.plugin_data.contains_key("fig.guid")).count();
    let n = guids(&s);
    s.execute("edit.duplicate", &json!({"ids": [before[0]]})).unwrap();
    assert_eq!(components(&s).len(), 3, "the copy is a new variant");
    assert_eq!(guids(&s), n, "the copy carries none of the identity");
}

/// A `.fig` file with a main (guid 20) and an instance of it, as File > Open reads it.
fn fig_file(main_name: &str) -> String {
    let mut v = page_nodes();
    v.push(node(20, Some((1, "!")), "SYMBOL", main_name, vec![("size", xy(40.0, 20.0)), ("key", Kv::Str("lib".into()))]));
    v.push(node(21, Some((20, "!")), "RECTANGLE", "Face", vec![("size", xy(40.0, 20.0))]));
    v.push(instance_of(30, 20, 1, "\""));
    let bytes = figcraft_format::fig::pack_canvas(&schema(), &o(vec![("nodeChanges", Kv::Array(v))])).expect("packs");
    B64.encode(bytes)
}

#[test]
fn mains_from_opened_files_carry_no_figma_identity() {
    let mut s = Session::empty();
    s.execute("file.open", &json!({"data": fig_file("Button"), "name": "A.fig"})).unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.nodes().any(|n| matches!(n.kind, NodeKind::Component { .. })));
    assert!(doc.nodes().all(|n| n.plugin_data.keys().all(|k| !k.starts_with("fig."))));
}

#[test]
fn an_instance_copied_between_two_opened_files_stays_unlinked() {
    let mut s = Session::empty();
    s.execute("file.open", &json!({"data": fig_file("Button"), "name": "A.fig"})).unwrap();
    let a_main = components(&s)[0];
    s.execute("file.open", &json!({"data": fig_file("Other"), "name": "B.fig"})).unwrap();
    let instance = s.doc().unwrap().nodes().find(|n| matches!(n.kind, NodeKind::Instance { .. })).unwrap().id;
    s.execute("edit.copy", &json!({"ids": [instance]})).unwrap();
    s.active = 0;
    s.execute("select.set", &json!({"ids": []})).unwrap();
    let r = s.execute("edit.paste", &json!({})).unwrap();
    assert_ne!(instance_main(&s, ids(&r)[0]), a_main, "the same guid in an unrelated file is not the same component");
}

#[test]
fn a_main_from_an_opened_file_is_not_matched_to_a_pasted_one() {
    let mut s = Session::empty();
    s.execute("file.open", &json!({"data": fig_file("Other"), "name": "B.fig"})).unwrap();
    let instance = s.doc().unwrap().nodes().find(|n| matches!(n.kind, NodeKind::Instance { .. })).unwrap().id;
    s.execute("edit.copy", &json!({"ids": [instance]})).unwrap();
    s.execute("file.new", &json!({})).unwrap();
    let main = ids(&paste(&mut s, html(payload_main(20, None), "F1")))[0];
    // The paste above replaced the clipboard: copy again from the opened file.
    s.active = 0;
    s.execute("edit.copy", &json!({"ids": [instance]})).unwrap();
    s.active = 1;
    s.execute("select.set", &json!({"ids": []})).unwrap();
    let r = s.execute("edit.paste", &json!({})).unwrap();
    assert_ne!(instance_main(&s, ids(&r)[0]), main);
}

/// The export schema, with the library `key` field the payloads of a library's components carry.
fn schema() -> String {
    let schema =
        figcraft_format::fig::EXPORT_SCHEMA.replacen("message NodeChange ", "message NodeChange string componentKey=9998, string key=9999, ", 1);
    assert_ne!(schema, figcraft_format::fig::EXPORT_SCHEMA, "the key field was injected");
    schema
}

fn data(nodes: Vec<Kv<'static>>) -> String {
    B64.encode(figcraft_format::fig::pack_canvas(&schema(), &o(vec![("nodeChanges", Kv::Array(nodes))])).expect("packs"))
}

fn paste_data(s: &mut Session, data: String, file: Option<&str>) -> serde_json::Value {
    s.execute("select.set", &json!({"ids": []})).expect("clears");
    let mut p = json!({ "data": data });
    if let Some(f) = file {
        p["fileKey"] = json!(f);
    }
    s.execute("edit.pasteDesignLayers", &p).expect("pastes")
}

#[test]
fn data_with_a_file_key_links_by_guid_and_without_one_only_by_library_key() {
    let mut s = Session::new();
    let main = ids(&paste(&mut s, html(payload_main(20, None), "F1")))[0];
    let r = paste_data(&mut s, data(payload_instance(20, None, true)), Some("F1"));
    assert_eq!(instance_main(&s, ids(&r)[0]), main, "data + fileKey links by guid");
    // No file key: a guid alone never links, a library key does.
    let mut s = Session::new();
    let main = ids(&paste(&mut s, html(payload_main(20, Some("btn")), "F1"))).first().copied().unwrap();
    let r = paste_data(&mut s, data(payload_instance(20, None, true)), None);
    assert_ne!(instance_main(&s, ids(&r)[0]), main, "guid alone does not link");
    let supplied = instance_main(&s, ids(&r)[0]);
    assert_eq!(components(&s).len(), 2, "the copy supplied its own definition");
    assert!(s.doc().unwrap().contains(supplied));
    let r = paste_data(&mut s, data(payload_instance(77, Some("btn"), true)), None);
    assert_eq!(instance_main(&s, ids(&r)[0]), main, "the library key links without a file key");
}

#[test]
fn the_first_main_with_a_library_key_takes_the_paste() {
    let mut s = Session::new();
    let first = ids(&paste(&mut s, html(payload_main(20, Some("btn")), "F1")))[0];
    let second = ids(&paste(&mut s, html(payload_main(30, Some("btn")), "F2")))[0];
    assert_ne!(first, second);
    let r = paste(&mut s, html(payload_instance(77, Some("btn"), true), "F3"));
    assert_eq!(instance_main(&s, ids(&r)[0]), first, "the older component wins, every time");
    assert_eq!(components(&s).len(), 2, "no third component came along");
}

#[test]
fn pasting_a_genuine_main_later_repairs_just_its_source_instances() {
    let mut s = Session::new();
    let copy = ids(&paste(&mut s, html(payload_instance(20, None, false), "F1")))[0];
    let duplicate = ids(&s.execute("edit.duplicate", &json!({"ids":[copy]})).unwrap())[0];
    s.execute("edit.copy", &json!({"ids":[copy]})).unwrap();
    let parent = s.doc().unwrap().pages[0];
    let pasted_copy = ids(&s.execute("edit.paste", &json!({"parent": parent})).unwrap())[0];
    let other = ids(&paste(&mut s, html(payload_instance(20, None, false), "F2")))[0];
    let main = ids(&paste(&mut s, html(payload_main(20, None), "F1")))[0];
    assert_eq!(instance_main(&s, copy), main);
    let doc = s.doc().unwrap();
    assert!(matches!(doc.node(other).unwrap().kind, NodeKind::Frame));
    let face = doc.node(copy).unwrap().children[0];
    let original = doc.node(main).unwrap().children[0];
    assert_eq!(doc.node(face).unwrap().source, Some(original));
    let bytes = figcraft_format::save_bytes(doc, None).unwrap();
    let (reopened, _) = figcraft_format::load_bytes(&bytes).unwrap();
    for repaired in [copy, duplicate, pasted_copy] {
        assert!(matches!(reopened.node(repaired).unwrap().kind, NodeKind::Instance {component,..} if component==main));
    }
    assert_eq!(reopened.node(face).unwrap().source, Some(original));
    assert!(s.undo().unwrap());
    assert!(!s.doc().unwrap().contains(main));
    assert!(matches!(s.doc().unwrap().node(copy).unwrap().kind, NodeKind::Frame));
}

#[test]
fn supplied_main_is_editable_shared_and_saved_with_its_instances() {
    let mut s = Session::new();
    let copy = ids(&paste(&mut s, html(payload_instance(20, None, true), "F1")))[0];
    let copy2 = ids(&paste(&mut s, html(payload_instance(20, None, true), "F1")))[0];
    let main = instance_main(&s, copy);
    assert_eq!(instance_main(&s, copy2), main);
    assert_eq!(components(&s), [main]);
    let doc = s.doc().unwrap();
    assert_ne!(doc.page_of(copy), doc.page_of(main));
    assert!(!doc.is_remote(main));
    let face = doc.node(main).unwrap().children[0];
    s.execute("node.set", &json!({"ids":[face], "props":{"visible":false}})).unwrap();
    let doc = s.doc().unwrap();
    for inst in [copy, copy2] {
        let layer = doc.node(doc.node(inst).unwrap().children[0]).unwrap();
        assert!(!layer.visible);
        assert_eq!(layer.source, Some(face));
    }
}

#[test]
fn legacy_dangling_instances_relink_and_keep_edits_after_reopening() {
    let mut s = Session::new();
    let copy = ids(&paste(&mut s, html(payload_instance(20, None, true), "F1")))[0];
    let old = instance_main(&s, copy);
    let face = s.doc().unwrap().node(copy).unwrap().children[0];
    s.execute("node.set", &json!({"ids":[face],"props":{"visible":false}})).unwrap();
    // Earlier versions kept the expanded layers and override groups but no definition.
    s.doc_mut().unwrap().remove(old).unwrap();
    let duplicated = ids(&s.execute("edit.duplicate", &json!({"ids":[copy]})).unwrap())[0];
    assert_eq!(instance_main(&s, duplicated), old);
    let bytes = figcraft_format::save_bytes(s.doc().unwrap(), None).unwrap();
    let mut s = Session::empty();
    s.execute("file.open", &json!({"data": B64.encode(bytes), "name": "Older.figcraft"})).unwrap();
    let main = ids(&paste(&mut s, html(payload_main(20, None), "F1")))[0];
    assert_ne!(main, old);
    assert_eq!(instance_main(&s, copy), main);
    assert_eq!(instance_main(&s, duplicated), main);
    let doc = s.doc().unwrap();
    let visible = doc.node(main).unwrap().children[0];
    assert!(doc.node(visible).unwrap().visible);
    let face = doc.node(copy).unwrap().children[0];
    assert!(!doc.node(face).unwrap().visible);
    assert_eq!(doc.node(face).unwrap().source, Some(visible));
    s.execute("node.set", &json!({"ids":[visible],"props":{"opacity":0.5}})).unwrap();
    assert_eq!(s.doc().unwrap().node(face).unwrap().opacity, 0.5);
}

#[test]
fn copying_the_main_explicitly_promotes_its_editable_definition() {
    let mut s = Session::new();
    let inst = ids(&paste(&mut s, html(payload_instance(20, None, true), "F1")))[0];
    let main = instance_main(&s, inst);
    let components_page = s.doc().unwrap().page_of(main);
    let placed = ids(&paste(&mut s, html(payload_main(20, None), "F1")))[0];
    assert_eq!(placed, main);
    assert_eq!(components(&s), [main]);
    assert_eq!(s.doc().unwrap().page_of(main), s.doc().unwrap().page_of(inst));
    assert!(s.undo().unwrap());
    assert_eq!(s.doc().unwrap().page_of(main), components_page);
    assert_eq!(instance_main(&s, inst), main);
}

#[test]
fn a_copy_of_a_pasted_instance_keeps_its_main_pointer_and_drops_the_guid() {
    let mut s = Session::new();
    let copy = ids(&paste(&mut s, html(payload_instance(20, None, true), "F1")))[0];
    let data = |s: &Session, i: NodeId| s.doc().unwrap().node(i).unwrap().plugin_data.clone();
    assert_eq!(data(&s, copy).get("fig.main").map(String::as_str), Some("1:20"));
    let dup = ids(&s.execute("edit.duplicate", &json!({"ids": [copy]})).unwrap())[0];
    let d = data(&s, dup);
    assert_eq!(d.get("fig.main").map(String::as_str), Some("1:20"), "{d:?}");
    assert!(!d.contains_key("fig.guid") && !d.contains_key("fig.key") && !d.contains_key("fig.file"), "{d:?}");
}

#[test]
fn layers_an_instance_expands_carry_no_identity() {
    let mut s = Session::new();
    let mut first = page_nodes();
    first.extend([
        node(20, Some((1, "!")), "SYMBOL", "Outer", vec![("size", xy(80.0, 40.0))]),
        instance_of(25, 40, 20, "!"),
        node(40, Some((1, "\"")), "SYMBOL", "Inner", vec![("size", xy(40.0, 20.0))]),
        node(41, Some((40, "!")), "RECTANGLE", "Face", vec![("size", xy(40.0, 20.0))]),
    ]);
    paste(&mut s, html(first, "F1"));
    let doc = s.doc().unwrap();
    let inside: Vec<_> =
        doc.nodes().filter(|n| doc.ancestors(n.id).into_iter().any(|a| matches!(doc.node(a).unwrap().kind, NodeKind::Instance { .. }))).collect();
    assert!(!inside.is_empty(), "the instance has layers of its own");
    assert!(inside.iter().all(|n| !n.plugin_data.contains_key("fig.guid")), "{:?}", inside.iter().map(|n| &n.plugin_data).collect::<Vec<_>>());
}

#[test]
fn a_file_key_is_read_from_the_clipboard_metadata_only_when_it_is_sound() {
    use crate::cmd::edit::design_clipboard_file;
    let meta = |json: &str| format!("<span>(figmeta){}(/figmeta)</span>", B64.encode(json));
    assert_eq!(design_clipboard_file(&meta(r#"{"fileKey":"F1"}"#)).as_deref(), Some("F1"));
    assert_eq!(design_clipboard_file(&meta(r#"{"fileKey":""}"#)), None, "empty");
    assert_eq!(design_clipboard_file(&meta(&format!(r#"{{"fileKey":"{}"}}"#, "k".repeat(129)))), None, "over 128 characters");
    assert_eq!(design_clipboard_file(&meta(&format!(r#"{{"fileKey":"{}"}}"#, "k".repeat(128)))).map(|k| k.len()), Some(128));
    assert_eq!(design_clipboard_file(&meta(r#"{"fileKey":7}"#)), None, "not a string");
    assert_eq!(design_clipboard_file("(figmeta)!!not base64!!(/figmeta)"), None, "malformed");
    assert_eq!(design_clipboard_file(&format!("(figmeta){}(/figmeta)", B64.encode("not json"))), None, "not json");
    assert_eq!(design_clipboard_file("(figmeta)e30="), None, "unclosed");
    assert_eq!(design_clipboard_file(&format!("(figmeta){}(/figmeta)", "A".repeat(64 * 1024 + 1))), None, "oversized");
    assert_eq!(design_clipboard_file(""), None, "empty html");
}

#[test]
fn selected_render_ids_are_bounded_numeric_source_ids() {
    let read = |records: &str| {
        let wrapper = format!("<span>(figmeta){}(/figmeta)</span>", B64.encode(json!({"fileKey":"Copy123","selectedNodeData":records}).to_string()));
        crate::cmd::edit::design_clipboard_metadata(&wrapper).unwrap().selected_nodes
    };
    assert_eq!(read("4:27|4|0|0"), ["4:27"]);
    assert_eq!(read("4:27|4|0|0;3:20|4|0|0"), ["4:27", "3:20"]);
    for invalid in ["4:27|4|0", "0:0|0|0|0", "4:27&version=x|4|0|0", "4:27|4|x|0", "4294967296:1|4|0|0"] {
        assert!(read(invalid).is_empty());
    }
}

#[test]
fn overlapping_recovered_definitions_have_one_parent_per_child() {
    use figcraft_doc::{Document, PropDef};
    use std::collections::BTreeMap;
    let main = || NodeKind::Component { description: String::new(), props: Default::default(), prop_order: Vec::new() };
    let mut src = Document::new("Source");
    let store = src.ensure_library_store();
    let a = src.create(store, main(), "A", 0., 0., 10., 10.).unwrap();
    let b = src.create(a, main(), "B", 0., 0., 10., 10.).unwrap();
    let c = src.create(b, main(), "C", 0., 0., 10., 10.).unwrap();
    let source_page = src.pages[0];
    let instance = src.create(source_page, NodeKind::Instance { component: c, props: Default::default() }, "Copy", 0., 0., 10., 10.).unwrap();
    let NodeKind::Component { props, .. } = &mut src.get_mut(c).unwrap().kind else { panic!("fixture requires a main component") };
    props.insert("Swap".into(), PropDef::InstanceSwap { default: b, preferred: vec![] });
    let mut doc = Document::new("Destination");
    let dest_page = doc.pages[0];
    let existing = doc.create(dest_page, main(), "A", 0., 0., 10., 10.).unwrap();
    for n in [src.get_mut(a).unwrap(), doc.get_mut(existing).unwrap()] {
        n.plugin_data.insert("fig.guid".into(), "1:11".into());
        n.plugin_data.insert("fig.file".into(), "Source".into());
        n.plugin_data.insert("fig.key".into(), "outer".into());
    }
    let mut pasted = BTreeMap::from([(instance, doc.alloc_id())]);
    crate::library::retain_design_mains(&mut doc, &src, &mut pasted).unwrap();
    assert_eq!(doc.nodes().filter(|n| n.name == "A").map(|n| n.id).collect::<Vec<_>>(), [existing]);
    let (inner, outer) = (pasted[&c], pasted[&b]);
    assert!(
        matches!(&doc.get(inner).unwrap().kind, NodeKind::Component {props,..} if matches!(props.get("Swap"),Some(PropDef::InstanceSwap{default,..}) if *default==outer))
    );
    for parent in doc.nodes() {
        for &child in &parent.children {
            assert_eq!(doc.get(child).unwrap().parent, Some(parent.id));
        }
    }
}
