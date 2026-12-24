//! Swapping a library: instances, styles and variables move to the other library's assets of the
//! same names (overrides kept), what has no match stays and is reported, one undo step.

use figcraft_doc::*;
use serde_json::{Value, json};

use crate::Session;
use crate::library::{is_remote_style, library_of};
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

/// A scratch directory, removed when dropped.
struct Scratch(std::path::PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A library file at `path` with "Button" (filled `color`, a "Label" text), a "Brand" paint style,
/// a "Theme" collection with an `accent` colour, and `extra` components; returns its id.
fn library(path: &str, color: &str, extra: &[&str]) -> String {
    library_with(path, color, extra, false)
}

/// [`library`], and with `linked` also "Badge", filled by the Brand style, and "Dot", its fill
/// bound to `accent`: components whose own layers link the library's style and variable.
fn library_with(path: &str, color: &str, extra: &[&str], linked: bool) -> String {
    let mut s = Session::new();
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 40, "name": "Button"})));
    ex(&mut s, "text.create", json!({"text": "OK", "x": 10, "y": 10, "parent": f, "props": {"name": "Label"}}));
    ex(&mut s, "node.set", json!({"id": f, "props": {"fill": color}}));
    ex(&mut s, "component.create", json!({"ids": [f]}));
    let r = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 100, "width": 10, "height": 10})));
    ex(&mut s, "node.set", json!({"id": r, "props": {"fill": color}}));
    ex(&mut s, "style.create", json!({"type": "paint", "name": "Brand", "from": r}));
    ex(&mut s, "variable.createCollection", json!({"name": "Theme", "modes": ["Light", "Dark"]}));
    ex(&mut s, "variable.create", json!({"collection": "Theme", "name": "accent", "type": "color", "value": color}));
    if linked {
        let badge = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 300, "width": 30, "height": 30, "name": "Badge"})));
        ex(&mut s, "style.apply", json!({"ids": [badge], "style": "Brand"}));
        let dot = idv(&ex(&mut s, "frame.create", json!({"x": 50, "y": 300, "width": 30, "height": 30, "name": "Dot"})));
        ex(&mut s, "variable.bind", json!({"ids": [dot], "field": "fill", "variable": "accent"}));
        ex(&mut s, "component.create", json!({"ids": [badge]}));
        ex(&mut s, "component.create", json!({"ids": [dot]}));
        // A Theme variable no other library has, with a value of its own in Dark.
        ex(&mut s, "variable.create", json!({"collection": "Theme", "name": "glow", "type": "color", "value": "#111111"}));
        ex(&mut s, "variable.set", json!({"variable": "glow", "mode": "Dark", "value": "#222222"}));
    }
    for (i, name) in extra.iter().enumerate() {
        let e = idv(&ex(&mut s, "frame.create", json!({"x": 200 + 50 * i, "y": 0, "width": 20, "height": 20, "name": name})));
        ex(&mut s, "component.create", json!({"ids": [e]}));
    }
    let id = ex(&mut s, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut s, "file.saveAs", json!({"path": path}));
    id
}

fn main_of(s: &Session, inst: NodeId) -> NodeId {
    match s.doc().unwrap().node(inst).unwrap().kind {
        NodeKind::Instance { component, .. } => component,
        _ => panic!("not an instance"),
    }
}

/// A session with libraries A (blue, plus `extra_a` components) and B (green) enabled, files in a
/// scratch directory named by `tag`; returns the directory guard, the session and both library ids.
fn two_libraries(tag: &str, extra_a: &[&str]) -> (Scratch, Session, String, String) {
    two_libraries_with(tag, extra_a, false)
}

/// [`two_libraries`], with A made by [`library_with`] and `linked_a`.
fn two_libraries_with(tag: &str, extra_a: &[&str], linked_a: bool) -> (Scratch, Session, String, String) {
    libraries_with_extras(tag, extra_a, linked_a, &[])
}

fn libraries_with_extras(tag: &str, extra_a: &[&str], linked_a: bool, extra_b: &[&str]) -> (Scratch, Session, String, String) {
    let dir = Scratch(std::env::temp_dir().join(format!("figcraft-libswap-{tag}-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let (pa, pb) = (dir.0.join("a.figcraft").to_string_lossy().into_owned(), dir.0.join("b.figcraft").to_string_lossy().into_owned());
    let a = library_with(&pa, "#0000ff", extra_a, linked_a);
    let b = library(&pb, "#00ff00", extra_b);
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": pa}));
    ex(&mut s, "library.add", json!({"path": pb}));
    (dir, s, a, b)
}

#[test]
fn review_and_swap_only_selected_components() {
    let (_dir, mut s, a, b) = libraries_with_extras("review", &[], true, &["Badge"]);
    let place = |s: &mut Session, name: &str| idv(&ex(s, "library.place", json!({"library": a, "component": name, "x": 0, "y": 0})));
    let button = place(&mut s, "Button");
    let second = place(&mut s, "Button");
    let badge = place(&mut s, "Badge");
    let dot = place(&mut s, "Dot");
    let before = s.doc().unwrap().clone();
    let review = ex(&mut s, "library.swapMatches", json!({"from": a, "to": b}));
    let matches = review["components"].as_array().unwrap();
    assert_eq!(matches.len(), 2);
    assert!(matches.iter().any(|m| m["name"] == "Badge"));
    assert_eq!(review["unmatched"], json!(["component Dot"]));
    let id = &matches.iter().find(|m| m["name"] == "Button").unwrap()["id"];
    for invalid in [json!(null), json!("Button"), json!([id, "Dot"]), json!([id, 0])] {
        assert!(s.execute("library.swap", &json!({"from": a, "to": b, "components": invalid})).is_err());
    }
    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b, "components": [id, "Button"]}));
    assert_eq!(r["components"], 1);
    assert_eq!(r["unmatched"], review["unmatched"]);
    assert_eq!(r["removed"], false);
    let doc = s.doc().unwrap();
    for inst in [button, second] {
        assert_eq!(library_of(doc, main_of(&s, inst)), Some(b.as_str()));
    }
    assert_eq!(library_of(doc, main_of(&s, badge)), Some(a.as_str()));
    assert_eq!(doc.node(badge).unwrap().styles.fill, before.node(badge).unwrap().styles.fill);
    assert_eq!(doc.node(dot).unwrap().bound, before.node(dot).unwrap().bound);
    assert!(doc.validate().is_empty());
    // Nothing selected moves nothing and leaves no undo step of its own.
    let empty = ex(&mut s, "library.swap", json!({"from": a, "to": b, "components": []}));
    assert_eq!((&empty["components"], &empty["styles"], &empty["variables"]), (&json!(0), &json!(0), &json!(0)));
    assert_eq!(library_of(s.doc().unwrap(), main_of(&s, button)), Some(b.as_str()));
    s.undo().unwrap();
    let doc = s.doc().unwrap();
    assert_eq!(doc.libraries, before.libraries);
    for inst in [button, second, badge] {
        assert_eq!(library_of(doc, main_of(&s, inst)), Some(a.as_str()));
    }
}

/// The review lists the styles and variables the file links too, and each moves only when chosen:
/// Button can move while a rectangle keeps the old library's fill style.
#[test]
fn review_lists_styles_and_variables_and_swaps_only_the_chosen_ones() {
    let (_dir, mut s, a, b) = two_libraries("styles", &[]);
    let button = idv(&ex(&mut s, "library.place", json!({"library": a, "component": "Button", "x": 0, "y": 0})));
    let rect = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 200, "width": 10, "height": 10})));
    ex(&mut s, "library.applyStyle", json!({"library": a, "style": "Brand", "ids": [rect]}));
    let dot = idv(&ex(&mut s, "shape.rectangle", json!({"x": 50, "y": 200, "width": 10, "height": 10})));
    ex(&mut s, "library.bindVariable", json!({"library": a, "variable": "accent", "field": "fill", "ids": [dot]}));
    let review = ex(&mut s, "library.swapMatches", json!({"from": a, "to": b}));
    assert_eq!(review["styles"][0]["name"], "Brand", "{review}");
    assert_eq!(review["variables"][0]["name"], "Theme/accent", "{review}");
    let (style, variable) = (review["styles"][0]["id"].clone(), review["variables"][0]["id"].clone());
    let button_id = review["components"][0]["id"].clone();
    assert!(s.execute("library.swap", &json!({"from": a, "to": b, "styles": ["nope"]})).is_err());

    let r =
        ex(&mut s, "library.swap", json!({"from": a, "to": b, "components": [button_id], "styles": [], "variables": [variable], "expect": review}));
    assert_eq!((&r["components"], &r["styles"], &r["variables"]), (&json!(1), &json!(0), &json!(1)), "{r}");
    let doc = s.doc().unwrap();
    assert_eq!(library_of(doc, main_of(&s, button)), Some(b.as_str()));
    let style_lib = |doc: &Document, id: NodeId| {
        doc.node(id).unwrap().styles.fill.as_ref().and_then(|st| doc.libraries.style_import(st)).map(|r| r.library.clone())
    };
    assert_eq!(style_lib(doc, rect), Some(a.clone()), "the unchosen style stays");
    let bound = doc.node(dot).unwrap().bound.values().next().cloned().unwrap();
    assert!(doc.libraries.variable_import(&bound).is_some_and(|r| r.library == b), "the chosen variable moved");

    // The style alone, chosen next.
    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b, "styles": [style]}));
    assert_eq!(r["styles"], 1, "{r}");
    assert_eq!(style_lib(s.doc().unwrap(), rect), Some(b.clone()));
}

/// A collection the file uses only for a frame's mode is a review choice of its own: chosen, the
/// frame's Dark moves to B's Theme with Button, and one undo puts both back.
#[test]
fn review_lists_collections_used_only_for_modes() {
    let (_dir, mut s, a, b) = two_libraries("modes-only", &[]);
    let button = idv(&ex(&mut s, "library.place", json!({"library": a, "component": "Button", "x": 0, "y": 0})));
    let frame = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 200, "width": 100, "height": 100})));
    ex(&mut s, "library.setVariableMode", json!({"library": a, "collection": "Theme", "mode": "Dark", "ids": [frame]}));
    let review = ex(&mut s, "library.swapMatches", json!({"from": a, "to": b}));
    assert_eq!((review["variables"].as_array().map(Vec::len), &review["collections"][0]["name"]), (Some(0), &json!("Theme")), "{review}");
    let (button_id, theme) = (review["components"][0]["id"].clone(), review["collections"][0]["id"].clone());
    let mode_of = |s: &Session| {
        let doc = s.doc().unwrap();
        let (c, m) = doc.node(frame).unwrap().var_modes.iter().next().map(|(c, m)| (c.clone(), m.clone())).unwrap();
        let name = doc.variables.collection_by_id(&c).and_then(|x| x.mode_by_id(&m)).map(|x| x.name.clone());
        (doc.libraries.collection_import(&c).map(|r| r.library.clone()), name)
    };

    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b, "components": [button_id], "collections": [theme], "expect": review}));
    assert_eq!((&r["components"], &r["collections"]), (&json!(1), &json!(1)), "the collection's move is counted: {r}");
    assert_eq!(library_of(s.doc().unwrap(), main_of(&s, button)), Some(b.as_str()));
    assert_eq!(s.doc().unwrap().node(frame).unwrap().var_modes.len(), 1, "A's mode went with its collection");
    assert_eq!(mode_of(&s), (Some(b.clone()), Some("Dark".to_string())));
    s.undo().unwrap();
    assert_eq!(mode_of(&s), (Some(a.clone()), Some("Dark".to_string())));
    assert_eq!(library_of(s.doc().unwrap(), main_of(&s, button)), Some(a.as_str()));
}

/// A chosen variable moves its binding, but a layer's mode of its collection moves only when the
/// collection is chosen too.
#[test]
fn an_unchosen_collection_keeps_its_modes_when_its_variable_moves() {
    let (_dir, mut s, a, b) = two_libraries("var-not-coll", &[]);
    let dot = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})));
    ex(&mut s, "library.bindVariable", json!({"library": a, "variable": "accent", "field": "fill", "ids": [dot]}));
    ex(&mut s, "library.setVariableMode", json!({"library": a, "collection": "Theme", "mode": "Dark", "ids": [dot]}));
    let review = ex(&mut s, "library.swapMatches", json!({"from": a, "to": b}));
    assert_eq!(review["collections"][0]["name"], "Theme", "{review}");
    let accent = review["variables"][0]["id"].clone();
    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b, "variables": [accent], "collections": [], "expect": review}));
    assert_eq!((&r["variables"], &r["collections"]), (&json!(1), &json!(0)), "{r}");
    let doc = s.doc().unwrap();
    let node = doc.node(dot).unwrap();
    assert!(node.bound.values().all(|v| doc.libraries.variable_import(v).is_some_and(|i| i.library == b)), "the binding moved");
    let owners: Vec<Option<String>> = node.var_modes.keys().map(|c| doc.libraries.collection_import(c).map(|i| i.library.clone())).collect();
    assert_eq!(owners, [Some(a.clone())], "the Dark choice stays on A's Theme");
}

/// A library file at `path` with "Button" and a "Theme" collection of the `modes`; returns its id.
fn themed_library(path: &str, modes: &[&str]) -> String {
    let mut s = Session::new();
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 40, "name": "Button"})));
    ex(&mut s, "component.create", json!({"ids": [f]}));
    if !modes.is_empty() {
        ex(&mut s, "variable.createCollection", json!({"name": "Theme", "modes": modes}));
        ex(&mut s, "variable.create", json!({"collection": "Theme", "name": "accent", "type": "color", "value": "#0000ff"}));
    }
    let id = ex(&mut s, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut s, "file.saveAs", json!({"path": path}));
    id
}

/// Libraries A (Theme with Light and Dark) and B (Theme with `b_modes`, none without), both added
/// to a session that places A's Button and sets a frame to A's Dark.
fn dark_frame_and_libraries(tag: &str, b_modes: &[&str]) -> (Scratch, Session, String, String) {
    let dir = Scratch(std::env::temp_dir().join(format!("figcraft-libswap-{tag}-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let (pa, pb) = (dir.0.join("a.figcraft").to_string_lossy().into_owned(), dir.0.join("b.figcraft").to_string_lossy().into_owned());
    let a = themed_library(&pa, &["Light", "Dark"]);
    let b = themed_library(&pb, b_modes);
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": pa}));
    ex(&mut s, "library.add", json!({"path": pb}));
    ex(&mut s, "library.place", json!({"library": a, "component": "Button", "x": 0, "y": 0}));
    let dark = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 100, "width": 50, "height": 50})));
    ex(&mut s, "library.setVariableMode", json!({"library": a, "collection": "Theme", "mode": "Dark", "ids": [dark]}));
    (dir, s, a, b)
}

fn names_dark(v: &Value) -> bool {
    v["unmatched"].as_array().unwrap().contains(&json!("mode Theme/Dark"))
}

/// The review names the chosen modes the other library's collection lacks: a collection none of
/// whose chosen modes can move isn't offered, and Button stays available. A swap names them too.
#[test]
fn review_names_modes_the_other_collection_lacks() {
    let (_dir, mut s, a, b) = dark_frame_and_libraries("missing-modes", &["Light"]);
    let review = ex(&mut s, "library.swapMatches", json!({"from": a, "to": b}));
    assert_eq!(review["collections"], json!([]), "Dark can't move: {review}");
    assert!(names_dark(&review), "{review}");
    assert_eq!(review["components"][0]["name"], "Button");

    let light = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 200, "width": 50, "height": 50})));
    ex(&mut s, "library.setVariableMode", json!({"library": a, "collection": "Theme", "mode": "Light", "ids": [light]}));
    let review = ex(&mut s, "library.swapMatches", json!({"from": a, "to": b}));
    assert_eq!(review["collections"][0]["missing"], json!(["Dark"]), "{review}");
    let pick =
        json!({"from": a, "to": b, "components": [review["components"][0]["id"]], "collections": [review["collections"][0]["id"]], "expect": review});
    let r = ex(&mut s, "library.swap", pick);
    assert_eq!((&r["components"], &r["collections"]), (&json!(1), &json!(1)), "{r}");
    assert!(names_dark(&r), "the swap names Dark as staying: {r}");
}

/// With no collection of that name in B, the chosen modes are named as staying, in the review and
/// in the swap, and Button still moves.
#[test]
fn modes_of_a_collection_the_other_library_lacks_are_named() {
    let (_dir, mut s, a, b) = dark_frame_and_libraries("no-collection", &[]);
    let review = ex(&mut s, "library.swapMatches", json!({"from": a, "to": b}));
    assert_eq!(review["collections"], json!([]), "{review}");
    assert!(names_dark(&review), "{review}");
    let pick = json!({"from": a, "to": b, "components": [review["components"][0]["id"]], "expect": review});
    let r = ex(&mut s, "library.swap", pick);
    assert_eq!(r["components"], 1, "{r}");
    assert!(names_dark(&r), "{r}");
}

/// A mode of A's that B's choice on the same layer blocks stays named, in the review and in a
/// swap that moves Button.
#[test]
fn a_mode_b_lacks_is_named_on_a_layer_that_chooses_b() {
    let (_dir, mut s, a, b) = dark_frame_and_libraries("dest-choice", &["Light"]);
    let frame = s.doc().unwrap().nodes().find(|n| !n.var_modes.is_empty()).unwrap().id;
    ex(&mut s, "library.setVariableMode", json!({"library": b, "collection": "Theme", "mode": "Light", "ids": [frame]}));
    let review = ex(&mut s, "library.swapMatches", json!({"from": a, "to": b}));
    assert_eq!(review["collections"], json!([]), "{review}");
    assert!(names_dark(&review), "{review}");
    let pick = json!({"from": a, "to": b, "components": [review["components"][0]["id"]], "expect": review});
    let r = ex(&mut s, "library.swap", pick);
    assert_eq!(r["components"], 1, "{r}");
    assert!(names_dark(&r), "{r}");
}

/// Where B's choice blocks A's mode, the layer keeps both; another layer's moves, and only that
/// counts.
#[test]
fn a_blocked_mode_stays_while_another_layer_moves() {
    let (_dir, mut s, a, b) = two_libraries("blocked", &[]);
    let frame = |s: &mut Session, x: f64| idv(&ex(s, "frame.create", json!({"x": x, "y": 0, "width": 50, "height": 50})));
    let (kept, moves) = (frame(&mut s, 0.0), frame(&mut s, 100.0));
    ex(&mut s, "library.setVariableMode", json!({"library": a, "collection": "Theme", "mode": "Dark", "ids": [kept, moves]}));
    ex(&mut s, "library.setVariableMode", json!({"library": b, "collection": "Theme", "mode": "Light", "ids": [kept]}));
    let modes = |s: &Session, id: NodeId| {
        let doc = s.doc().unwrap();
        let mut v: Vec<(String, String)> = doc
            .node(id)
            .unwrap()
            .var_modes
            .iter()
            .map(|(c, m)| {
                let lib = doc.libraries.collection_import(c).map(|r| r.library.clone()).unwrap_or_default();
                let name = doc.variables.collection_by_id(c).and_then(|c| c.modes.iter().find(|x| x.id == *m)).map(|x| x.name.clone());
                (lib, name.unwrap_or_default())
            })
            .collect();
        v.sort();
        v
    };
    let before = modes(&s, kept);
    let review = ex(&mut s, "library.swapMatches", json!({"from": a, "to": b}));
    let theme = review["collections"][0]["id"].clone();
    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b, "collections": [theme], "expect": review}));
    assert_eq!(r["collections"], 1, "{r}");
    assert_eq!(modes(&s, kept), before, "A's Dark stays next to B's Light");
    assert_eq!(modes(&s, moves), [(b.clone(), "Dark".to_string())], "B's Dark only");
}

/// A layer's own mode of B's collection wins over A's moved onto it, so A's isn't offered or
/// counted as moved; with A's variable still read, both choices stay as they were.
#[test]
fn a_mode_already_chosen_of_the_other_collection_is_not_counted_as_moved() {
    let (_dir, mut s, a, b) = two_libraries_with("conflict", &[], true);
    let frame = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100})));
    ex(&mut s, "library.bindVariable", json!({"library": a, "variable": "glow", "field": "fill", "ids": [frame]}));
    ex(&mut s, "library.setVariableMode", json!({"library": a, "collection": "Theme", "mode": "Dark", "ids": [frame]}));
    ex(&mut s, "library.setVariableMode", json!({"library": b, "collection": "Theme", "mode": "Light", "ids": [frame]}));
    let before = s.doc().unwrap().node(frame).unwrap().var_modes.clone();
    let review = ex(&mut s, "library.swapMatches", json!({"from": a, "to": b}));
    assert_eq!(review["collections"], json!([]), "{review}");
    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b}));
    assert_eq!(r["collections"], 0, "{r}");
    assert_eq!(s.doc().unwrap().node(frame).unwrap().var_modes, before, "both choices kept");
}

/// A variant B lacks that nothing in the file shows isn't listed as left behind.
#[test]
fn swap_lists_only_placed_variants_as_unmatched() {
    let dir = Scratch(std::env::temp_dir().join(format!("figcraft-libswap-placed-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let (pa, pb) = (dir.0.join("a.figcraft").to_string_lossy().into_owned(), dir.0.join("b.figcraft").to_string_lossy().into_owned());
    let a = set_library(&pa, &["Light", "Dark"]);
    let b = set_library(&pb, &["Light"]);
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": pa}));
    ex(&mut s, "library.add", json!({"path": pb}));
    let inst = idv(&ex(&mut s, "library.place", json!({"library": a, "component": "Mode", "x": 0, "y": 0})));
    ex(&mut s, "instance.setProperties", json!({"ids": [inst], "properties": {"Theme": "Light"}}));
    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b}));
    assert_eq!((&r["components"], &r["unmatched"], &r["removed"]), (&json!(1), &json!([]), &json!(true)), "{r}");
    assert_eq!(library_of(s.doc().unwrap(), main_of(&s, inst)), Some(b.as_str()));
}

/// A library file at `path` with a "Mode" set of the `themes` variants; returns its id.
fn set_library(path: &str, themes: &[&str]) -> String {
    set_library_session(path, themes).1
}

/// [`set_library`], with the library file's session to publish it again.
fn set_library_session(path: &str, themes: &[&str]) -> (Session, String) {
    let mut s = Session::new();
    let variants: Vec<NodeId> = themes
        .iter()
        .enumerate()
        .map(|(k, t)| {
            let f = idv(&ex(&mut s, "frame.create", json!({"x": k * 50, "y": 0, "width": 40, "height": 40, "name": format!("Theme={t}")})));
            idv(&ex(&mut s, "component.create", json!({"ids": [f]})))
        })
        .collect();
    let set = idv(&ex(&mut s, "component.combineVariants", json!({"ids": variants})));
    ex(&mut s, "node.set", json!({"id": set, "props": {"name": "Mode"}}));
    let id = ex(&mut s, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut s, "file.saveAs", json!({"path": path}));
    (s, id)
}

/// The review names a placed variant the other library's set of the same name lacks, which the
/// swap then leaves on the old library.
#[test]
fn review_flags_placed_variants_the_other_set_lacks() {
    let dir = Scratch(std::env::temp_dir().join(format!("figcraft-libswap-variants-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let (pa, pb) = (dir.0.join("a.figcraft").to_string_lossy().into_owned(), dir.0.join("b.figcraft").to_string_lossy().into_owned());
    let a = set_library(&pa, &["Light", "Dark"]);
    let b = set_library(&pb, &["Light"]);
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": pa}));
    ex(&mut s, "library.add", json!({"path": pb}));
    let inst = idv(&ex(&mut s, "library.place", json!({"library": a, "component": "Mode", "x": 0, "y": 0})));
    ex(&mut s, "instance.setProperties", json!({"ids": [inst], "properties": {"Theme": "Dark"}}));
    let review = ex(&mut s, "library.swapMatches", json!({"from": a, "to": b}));
    assert_eq!(review["components"][0]["name"], "Mode", "{review}");
    assert_eq!(review["components"][0]["missing"], json!(["Theme=Dark"]), "{review}");
    let id = review["components"][0]["id"].clone();
    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b, "components": [id]}));
    assert_eq!(library_of(s.doc().unwrap(), main_of(&s, inst)), Some(a.as_str()), "Dark stays on A");
    assert_eq!(r["components"], 0, "{r}");
}

/// The swap reuses B's set already copied into the file, so the review checks that copy, not a
/// newer publish that has the variant.
#[test]
fn review_checks_the_copy_of_the_other_set_the_swap_reuses() {
    let dir = Scratch(std::env::temp_dir().join(format!("figcraft-libswap-copy-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let (pa, pb) = (dir.0.join("a.figcraft").to_string_lossy().into_owned(), dir.0.join("b.figcraft").to_string_lossy().into_owned());
    let a = set_library(&pa, &["Light", "Dark"]);
    let (mut lib_b, b) = set_library_session(&pb, &["Light"]);
    let mut s = Session::new();
    ex(&mut s, "library.add", json!({"path": pa}));
    ex(&mut s, "library.add", json!({"path": pb}));
    let inst = idv(&ex(&mut s, "library.place", json!({"library": a, "component": "Mode", "x": 0, "y": 0})));
    ex(&mut s, "instance.setProperties", json!({"ids": [inst], "properties": {"Theme": "Dark"}}));
    ex(&mut s, "library.import", json!({"library": b, "component": "Mode"}));
    // B publishes Dark afterwards; the file keeps its Light-only copy.
    let set = lib_b.doc().unwrap().nodes().find(|n| n.name == "Mode").unwrap().id;
    ex(&mut lib_b, "component.addVariant", json!({"id": set, "property": "Theme", "value": "Dark"}));
    ex(&mut lib_b, "library.publish", json!({}));
    ex(&mut lib_b, "file.saveAs", json!({"path": pb}));
    ex(&mut s, "library.list", json!({}));
    let published = s.doc().unwrap().libraries.enabled.iter().find(|l| l.id == b).map(|l| l.path.clone()).unwrap();
    let version = s.libraries.cached(&published).and_then(|r| r.ok()).map(|l| l.manifest.version);
    assert_eq!(version, Some(2), "the newer publish is read");

    let review = ex(&mut s, "library.swapMatches", json!({"from": a, "to": b}));
    assert_eq!(review["components"][0]["missing"], json!(["Theme=Dark"]), "{review}");
    let id = review["components"][0]["id"].clone();
    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b, "components": [id]}));
    assert_eq!(library_of(s.doc().unwrap(), main_of(&s, inst)), Some(a.as_str()), "as the review said");
    assert_eq!(r["components"], 0, "nothing placed moved: {r}");
}

/// A swap given the review it was confirmed with swaps nothing when the matches are no longer
/// those, and answers the current review instead.
#[test]
fn swap_refuses_matches_other_than_the_reviewed_ones() {
    let (_dir, mut s, a, b) = libraries_with_extras("expect", &[], true, &["Badge"]);
    let button = idv(&ex(&mut s, "library.place", json!({"library": a, "component": "Button", "x": 0, "y": 0})));
    let reviewed = ex(&mut s, "library.swapMatches", json!({"from": a, "to": b}));
    let badge = idv(&ex(&mut s, "library.place", json!({"library": a, "component": "Badge", "x": 0, "y": 0})));
    let before = s.ds().unwrap().doc.clone();
    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b, "expect": reviewed}));
    assert_eq!(r["changed"], true, "{r}");
    assert!(r["review"]["components"].as_array().unwrap().iter().any(|m| m["name"] == "Badge"), "{r}");
    assert!(std::sync::Arc::ptr_eq(&s.ds().unwrap().doc, &before), "the document is untouched, no undo step");
    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b, "expect": r["review"]}));
    assert_eq!(r["components"], 2, "{r}");
    let doc = s.doc().unwrap();
    assert_eq!((library_of(doc, main_of(&s, button)), library_of(doc, main_of(&s, badge))), (Some(b.as_str()), Some(b.as_str())));
}

#[test]
fn swap_moves_instances_styles_and_variables_by_name() {
    let (_dir, mut s, a, b) = two_libraries("main", &["Only in A"]);
    let inst = idv(&ex(&mut s, "library.place", json!({"library": a, "component": "Button", "x": 0, "y": 0})));
    let label = s.doc().unwrap().node(inst).unwrap().children[0];
    ex(&mut s, "text.set", json!({"id": label, "characters": "Buy"}));
    let only = idv(&ex(&mut s, "library.place", json!({"library": a, "component": "Only in A", "x": 300, "y": 0})));
    let rect = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 200, "width": 10, "height": 10})));
    ex(&mut s, "library.applyStyle", json!({"library": a, "style": "Brand", "ids": [rect]}));
    let dot = idv(&ex(&mut s, "shape.rectangle", json!({"x": 50, "y": 200, "width": 10, "height": 10})));
    ex(&mut s, "library.bindVariable", json!({"library": a, "variable": "accent", "field": "fill", "ids": [dot]}));
    let extended = ex(&mut s, "library.extendCollection", json!({"library": a, "collection": "Theme"}))["id"].clone();
    let before = s.doc().unwrap().clone();

    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b}));
    assert_eq!((r["components"].as_u64(), r["styles"].as_u64(), r["variables"].as_u64()), (Some(1), Some(1), Some(1)), "{r}");
    assert_eq!(r["unmatched"], json!(["component Only in A", "extended collection Theme (extended)"]));
    assert_eq!(r["removed"], false, "Only in A and the extension still use library A");
    let doc = s.doc().unwrap();
    assert_eq!(library_of(doc, main_of(&s, inst)), Some(b.as_str()), "the instance shows B's Button");
    assert_eq!(library_of(doc, main_of(&s, only)), Some(a.as_str()), "no match: still A's");
    let label = doc.node(inst).unwrap().children[0];
    assert_eq!(doc.node(label).unwrap().kind.text().map(|t| t.characters.as_str()), Some("Buy"), "the override stays");
    let fill = |id: NodeId| doc.node(id).unwrap().fills.first().and_then(|p| p.solid_color()).map(|c| c.to_hex()).unwrap_or_default();
    assert_eq!(fill(inst), "00FF00", "B's Button");
    let style = doc.node(rect).unwrap().styles.fill.clone().unwrap();
    assert!(is_remote_style(doc, &style) && doc.libraries.style_import(&style).is_some_and(|r| r.library == b));
    assert_eq!(fill(rect), "00FF00", "the style's paint follows");
    let var = doc.node(dot).unwrap().bound.get("fills/0/color").or_else(|| doc.node(dot).unwrap().bound.values().next()).cloned().unwrap();
    assert!(doc.libraries.variable_import(&var).is_some_and(|r| r.library == b), "bound to B's accent");
    assert!(doc.libraries.styles.iter().all(|r| r.library == b), "A's unused style copy is gone");
    assert!(doc.validate().is_empty(), "{:?}", doc.validate());

    // One undo step brings A back.
    s.undo().unwrap();
    let doc = s.doc().unwrap();
    assert_eq!(library_of(doc, main_of(&s, inst)), Some(a.as_str()));
    assert_eq!(doc.libraries.as_ref(), before.libraries.as_ref());

    // Swapping what has a match for everything removes the old library.
    ex(&mut s, "edit.delete", json!({"ids": [only]}));
    ex(&mut s, "variable.deleteCollection", json!({"collection": extended}));
    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b}));
    assert_eq!((r["unmatched"].as_array().map(Vec::len), &r["removed"]), (Some(0), &json!(true)), "{r}");
    assert!(s.doc().unwrap().libraries.enabled.iter().all(|l| l.id != a));
    // The same library, or one not enabled, is refused.
    assert!(s.execute("library.swap", &json!({"from": b, "to": b})).is_err());
    assert!(s.execute("library.swap", &json!({"from": a, "to": b})).is_err());
}

#[test]
fn stored_variable_ids_keep_library_swap_matches_on_the_real_copies() {
    let dir = Scratch(std::env::temp_dir().join(format!("figcraft-libswap-ids-{}", std::process::id())));
    std::fs::create_dir_all(&dir.0).unwrap();
    let (pa, pb) = (dir.0.join("a.figcraft").to_string_lossy().into_owned(), dir.0.join("b.figcraft").to_string_lossy().into_owned());
    let a = library(&pa, "#0000ff", &[]);
    let b = library(&pb, "#00ff00", &[]);
    let mut s = Session::new();
    let shadow_collection = ex(&mut s, "variable.createCollection", json!({"name": "Shadow"}));
    let shadow = ex(&mut s, "variable.create", json!({"collection": "Shadow", "name": "shadow", "type": "color", "value": "#ff0000"}));
    ex(&mut s, "library.add", json!({"path": pa}));
    ex(&mut s, "library.add", json!({"path": pb}));
    let dot = idv(&ex(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})));
    ex(&mut s, "library.bindVariable", json!({"library": a, "variable": "accent", "field": "fill", "ids": [dot]}));
    ex(&mut s, "library.setVariableMode", json!({"library": a, "collection": "Theme", "mode": "Dark", "ids": [dot]}));
    let doc = s.doc().unwrap();
    let target = doc.libraries.variables[0].local.clone();
    let collection = doc.libraries.collections[0].local.clone();
    ex(&mut s, "variable.update", json!({"variable": shadow["id"], "name": target}));
    ex(&mut s, "variable.renameCollection", json!({"collection": shadow_collection["id"], "name": collection}));
    let result = ex(&mut s, "library.swap", json!({"from": a, "to": b}));
    assert_eq!(result["variables"], 1);
    assert_eq!(result["unmatched"], json!([]));
    let doc = s.doc().unwrap();
    let node = doc.node(dot).unwrap();
    assert_eq!(node.fills[0].solid_color().unwrap().to_hex(), "00FF00");
    assert!(!node.bound.is_empty());
    assert!(!node.var_modes.is_empty());
    assert!(node.bound.values().all(|v| doc.libraries.variable_import(v).is_some_and(|r| r.library == b)));
    assert!(node.var_modes.keys().all(|c| doc.libraries.collection_import(c).is_some_and(|r| r.library == b)));
}

/// A local colour calculation reading a library variable moves to the other library's variable of
/// the same name, as a binding does.
#[test]
fn swap_repoints_colour_calculations() {
    let (_dir, mut s, a, b) = two_libraries("calc", &[]);
    let accent = ex(&mut s, "library.importVariable", json!({"library": a, "variable": "accent"}))["variable"].clone();
    ex(&mut s, "variable.createCollection", json!({"name": "App"}));
    ex(
        &mut s,
        "variable.create",
        json!({"collection": "App", "name": "veil", "type": "color", "value": {"alpha": {"variable": accent, "opacity": 0.5}}}),
    );
    let wash = json!({"mix": {"from": {"variable": accent}, "to": {"literal": "#ffffff"}, "t": 0.5}});
    ex(&mut s, "variable.create", json!({"collection": "App", "name": "wash", "type": "color", "value": wash}));

    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b}));
    assert_eq!(r["variables"].as_u64(), Some(1), "{r}");
    let doc = s.doc().unwrap();
    let vars = &doc.variables;
    let shown = |name: &str| match vars.resolve(&vars.get(name).unwrap().id, &Default::default()) {
        Some(VariableValue::Color(c)) => c.to_css_hex(),
        other => panic!("{name}: {other:?}"),
    };
    assert_eq!((shown("veil"), shown("wash")), ("#00FF0080".to_string(), "#80FF80".to_string()));
    let reads: Vec<&VariableId> = ["veil", "wash"].iter().flat_map(|n| vars.get(n).unwrap().values.values()).flat_map(|v| v.references()).collect();
    assert!(reads.iter().all(|r| doc.libraries.variable_import(r).is_some_and(|i| i.library == b)), "{reads:?}");
}

/// Copies of A nothing uses (a component imported but not placed, a variable imported but not
/// bound) go with the swap, as they did; the result now names them (#2569). A copy the swap moves
/// to B isn't among them.
#[test]
fn swap_lists_the_unused_copies_it_removes() {
    let (_dir, mut s, a, b) = two_libraries("unused", &["Only in A"]);
    let placed = idv(&ex(&mut s, "library.place", json!({"library": a, "component": "Button", "x": 0, "y": 0})));
    let only = id_of(&ex(&mut s, "library.import", json!({"library": a, "component": "Only in A"}))["component"]).unwrap();
    ex(&mut s, "library.importVariable", json!({"library": a, "variable": "accent"}));

    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b}));
    assert_eq!(r["dropped"], json!(["component Only in A", "variable Theme/accent", "collection Theme"]), "{r}");
    assert_eq!((r["components"].as_u64(), r["variables"].as_u64(), &r["unmatched"]), (Some(1), Some(0), &json!([])), "{r}");
    assert_eq!(r["removed"], true, "{r}");
    let doc = s.doc().unwrap();
    assert!(!doc.contains(only), "the dropped copy is gone");
    assert_eq!(library_of(doc, main_of(&s, placed)), Some(b.as_str()), "the placed Button moved, so it isn't listed");
    assert!(doc.variables.variables.is_empty() && doc.variables.collections.is_empty(), "{:?}", doc.variables);

    // One undo step brings them back.
    s.undo().unwrap();
    let doc = s.doc().unwrap();
    assert!(doc.contains(only) && library_of(doc, only) == Some(a.as_str()));
    assert_eq!(doc.variables.variables.len(), 1);

    // A deleted instance leaves its copy unused, so it is listed too; a placed copy B has no match
    // for stays and is listed as unmatched.
    ex(&mut s, "edit.delete", json!({"ids": [placed]}));
    let kept = idv(&ex(&mut s, "library.place", json!({"library": a, "component": "Only in A", "x": 0, "y": 0})));
    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b}));
    assert_eq!(r["dropped"], json!(["component Button", "variable Theme/accent", "collection Theme"]), "{r}");
    assert_eq!((&r["unmatched"], &r["removed"]), (&json!(["component Only in A"]), &json!(false)), "{r}");
    assert_eq!(library_of(s.doc().unwrap(), main_of(&s, kept)), Some(a.as_str()));
}

/// A component B has no match for stays on A, but the Brand style and `accent` variable its own
/// layers link do have matches (#2568). The swap re-points them in A's read-only copy as on the
/// placed instances, so an instance placed after the swap looks like the ones placed before it,
/// and A's style and variable copies nothing links any more go.
#[test]
fn swap_repoints_the_styles_and_variables_of_component_copies_it_keeps() {
    let (_dir, mut s, a, b) = two_libraries_with("copies", &[], true);
    let badge = idv(&ex(&mut s, "library.place", json!({"library": a, "component": "Badge", "x": 0, "y": 0})));
    let dot = idv(&ex(&mut s, "library.place", json!({"library": a, "component": "Dot", "x": 100, "y": 0})));
    let fill = |s: &Session, id: NodeId| s.doc().unwrap().node(id).unwrap().fills[0].solid_color().unwrap().to_hex();
    assert_eq!((fill(&s, badge), fill(&s, dot)), ("0000FF".to_string(), "0000FF".to_string()));

    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b}));
    assert_eq!((r["components"].as_u64(), r["styles"].as_u64(), r["variables"].as_u64()), (Some(0), Some(1), Some(1)), "{r}");
    assert_eq!(r["unmatched"], json!(["component Badge", "component Dot"]), "{r}");
    let (badge_main, dot_main) = (main_of(&s, badge), main_of(&s, dot));
    let doc = s.doc().unwrap();
    assert_eq!((library_of(doc, badge_main), library_of(doc, dot_main)), (Some(a.as_str()), Some(a.as_str())), "no match: still A's");
    // The copies link B's style and variable, as the instances do.
    for (id, what) in [(badge_main, "the Badge copy"), (badge, "the Badge instance")] {
        let style = doc.node(id).unwrap().styles.fill.clone().unwrap_or_default();
        assert!(doc.libraries.style_import(&style).is_some_and(|i| i.library == b), "{what} links {style}");
    }
    for (id, what) in [(dot_main, "the Dot copy"), (dot, "the Dot instance")] {
        let bound = doc.node(id).unwrap().bound.get("fill").cloned().unwrap_or_default();
        assert!(doc.libraries.variable_import(&bound).is_some_and(|i| i.library == b), "{what} binds {bound}");
    }
    assert!(doc.libraries.styles.iter().all(|i| i.library == b), "A's Brand copy is linked by nothing: {:?}", doc.libraries.styles);
    assert!(doc.libraries.variables.iter().all(|i| i.library == b), "A's accent copy is bound by nothing: {:?}", doc.libraries.variables);
    assert!(doc.validate().is_empty(), "{:?}", doc.validate());

    // Instances placed after the swap show B's colours, as those placed before it.
    let late_badge = idv(&ex(&mut s, "instance.create", json!({"component": badge_main, "x": 0, "y": 100})));
    let late_dot = idv(&ex(&mut s, "instance.create", json!({"component": dot_main, "x": 100, "y": 100})));
    let shown: Vec<String> = [badge, dot, late_badge, late_dot].iter().map(|i| fill(&s, *i)).collect();
    assert_eq!(shown, ["00FF00"; 4]);

    // One undo of each instance and the swap puts the copies back on A's style and variable.
    s.undo().unwrap();
    s.undo().unwrap();
    s.undo().unwrap();
    let doc = s.doc().unwrap();
    let style = doc.node(badge_main).unwrap().styles.fill.clone().unwrap_or_default();
    assert!(doc.libraries.style_import(&style).is_some_and(|i| i.library == a), "{style}");
    let bound = doc.node(dot_main).unwrap().bound.get("fill").cloned().unwrap_or_default();
    assert!(doc.libraries.variable_import(&bound).is_some_and(|i| i.library == a), "{bound}");
    assert_eq!((fill(&s, badge), fill(&s, dot)), ("0000FF".to_string(), "0000FF".to_string()));
}

/// A frame choosing A's Theme mode Dark holds a layer bound to `accent` (B has it) and one bound
/// to `glow` (only A has it). The swap gives the frame B's Dark for `accent` and keeps A's Dark for
/// `glow`, which stays on A, so it doesn't fall back to Light.
#[test]
fn swap_keeps_the_mode_of_a_collection_that_still_has_a_variable_on_the_old_library() {
    let (_dir, mut s, a, b) = two_libraries_with("modes", &[], true);
    let frame = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 100})));
    let rect = |s: &mut Session, x: f64| idv(&ex(s, "shape.rectangle", json!({"x": x, "y": 0, "width": 10, "height": 10, "parent": frame})));
    let (accent, glow) = (rect(&mut s, 0.0), rect(&mut s, 20.0));
    ex(&mut s, "library.bindVariable", json!({"library": a, "variable": "accent", "field": "fill", "ids": [accent]}));
    ex(&mut s, "library.bindVariable", json!({"library": a, "variable": "glow", "field": "fill", "ids": [glow]}));
    ex(&mut s, "library.setVariableMode", json!({"library": a, "collection": "Theme", "mode": "Dark", "ids": [frame]}));
    let fill = |s: &Session, id: NodeId| s.doc().unwrap().node(id).unwrap().fills[0].solid_color().unwrap().to_hex();
    assert_eq!(fill(&s, glow), "222222", "Dark before the swap");

    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b}));
    assert_eq!((r["variables"].as_u64(), &r["unmatched"]), (Some(1), &json!(["variable Theme/glow"])), "{r}");
    let doc = s.doc().unwrap();
    let modes = &doc.node(frame).unwrap().var_modes;
    let lib = |c: &str| doc.libraries.collection_import(c).map(|r| r.library.clone());
    let mut owners: Vec<Option<String>> = modes.keys().map(|c| lib(c)).collect();
    owners.sort();
    let mut expected = vec![Some(a.clone()), Some(b.clone())];
    expected.sort();
    assert_eq!(owners, expected, "B's Theme mode, and A's kept: {modes:?}");
    assert_eq!((fill(&s, accent), fill(&s, glow)), ("00FF00".to_string(), "222222".to_string()), "glow stays on A's Dark");

    // A mode chosen of B's Theme since wins over A's Dark moved onto it by a second swap.
    ex(&mut s, "library.setVariableMode", json!({"library": b, "collection": "Theme", "mode": "Light", "ids": [frame]}));
    ex(&mut s, "library.swap", json!({"from": a, "to": b}));
    assert_eq!(fill(&s, accent), "00FF00", "B's Light kept");
    let doc = s.doc().unwrap();
    let b_mode = doc
        .node(frame)
        .unwrap()
        .var_modes
        .iter()
        .find(|(c, _)| doc.libraries.collection_import(c).is_some_and(|r| r.library == b))
        .map(|(c, m)| (c.clone(), m.clone()));
    let (b_coll, mode) = b_mode.unwrap();
    assert_eq!(doc.variables.collection_by_id(&b_coll).and_then(|c| c.mode_by_id(&mode)).map(|m| m.name.as_str()), Some("Light"));

    // With nothing left on A's Theme, B's Light still blocks A's Dark from moving, so the swap
    // leaves A's choice as it is rather than dropping it.
    ex(&mut s, "edit.delete", json!({"ids": [glow]}));
    let r = ex(&mut s, "library.swap", json!({"from": a, "to": b}));
    assert_eq!(r["collections"], 0, "{r}");
    let doc = s.doc().unwrap();
    let mut owners: Vec<Option<String>> =
        doc.node(frame).unwrap().var_modes.keys().map(|c| doc.libraries.collection_import(c).map(|r| r.library.clone())).collect();
    owners.sort();
    assert_eq!(owners, expected, "A's Dark kept next to B's Light");
}
