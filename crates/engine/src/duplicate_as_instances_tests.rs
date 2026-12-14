//! `mains: "instances"` on Duplicate and Paste (#2186): main components copied inside other layers
//! become instances of the originals instead of new mains.

use serde_json::{Value, json};

use crate::Session;
use crate::params::id_of;
use figcraft_doc::{NodeId, NodeKind};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn idv(v: &Value) -> NodeId {
    id_of(&v["id"]).unwrap()
}

struct Board {
    board: NodeId,
    badge: NodeId,
    set: NodeId,
    /// The instance of Badge on the board, its text overridden.
    used: NodeId,
}

/// A "Board" frame holding a "Badge" main (with a text), an instance of it whose text reads
/// "Override", and a "Button" set of two variants.
fn board(s: &mut Session) -> Board {
    let board = idv(&ex(s, "frame.create", json!({"x": 0, "y": 0, "width": 600, "height": 400, "name": "Board"})));
    let badge = idv(&ex(s, "frame.create", json!({"x": 10, "y": 10, "width": 80, "height": 24, "parent": board, "name": "Badge"})));
    ex(s, "text.create", json!({"text": "New", "x": 14, "y": 14, "parent": badge}));
    let badge = idv(&ex(s, "component.create", json!({"ids": [badge]})));
    let used = idv(&ex(s, "instance.create", json!({"component": badge, "x": 10, "y": 60, "parent": board})));
    let label = s.doc().unwrap().node(used).unwrap().children[0];
    ex(s, "node.set", json!({"id": label, "props": {"characters": "Override"}}));
    let variants: Vec<NodeId> = ["Default", "Hover"]
        .iter()
        .enumerate()
        .map(|(k, state)| {
            let p = json!({"x": 200.0 + k as f64 * 150.0, "y": 200, "width": 100, "height": 40, "parent": board, "name": format!("State={state}")});
            let f = idv(&ex(s, "frame.create", p));
            idv(&ex(s, "component.create", json!({"ids": [f]})))
        })
        .collect();
    let set = idv(&ex(s, "component.combineVariants", json!({"ids": variants})));
    Board { board, badge, set, used }
}

fn mains(s: &Session) -> usize {
    let doc = s.doc().unwrap();
    doc.nodes().filter(|n| matches!(n.kind, NodeKind::Component { .. } | NodeKind::ComponentSet { .. })).count()
}

fn main_of(s: &Session, id: NodeId) -> Option<NodeId> {
    match &s.doc().unwrap().node(id)?.kind {
        NodeKind::Instance { component, .. } => Some(*component),
        _ => None,
    }
}

fn text_of(s: &Session, id: NodeId) -> String {
    let doc = s.doc().unwrap();
    doc.subtree(id)
        .into_iter()
        .find_map(|i| match &doc.node(i)?.kind {
            NodeKind::Text(t) => Some(t.characters.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// The copy's children, in the order of the original's: the mains are instances of the originals,
/// the set's of its default variant, and the copied instance still shows the original Badge with
/// its override.
fn assert_linked(s: &Session, b: &Board, copy: NodeId) {
    let doc = s.doc().unwrap();
    let (orig, kids) = (&doc.node(b.board).unwrap().children, &doc.node(copy).unwrap().children);
    assert_eq!(orig.len(), kids.len(), "one copy per layer");
    let at = |id: NodeId| kids[orig.iter().position(|o| *o == id).unwrap()];
    assert_eq!(main_of(s, at(b.badge)), Some(b.badge), "the Badge main pastes as an instance of it");
    assert_eq!(main_of(s, at(b.set)), crate::components::default_variant(doc, b.set), "the set: its default variant");
    assert_eq!(main_of(s, at(b.used)), Some(b.badge), "the copied instance shows the original main");
    assert_eq!(text_of(s, at(b.used)), "Override", "and keeps its override");
}

#[test]
fn duplicate_with_mains_as_instances_adds_no_mains() {
    let mut s = Session::new();
    let b = board(&mut s);
    let before = mains(&s);
    let copy = id_of(&ex(&mut s, "edit.duplicate", json!({"ids": [b.board], "mains": "instances"}))["ids"][0]).unwrap();
    assert_eq!(mains(&s), before, "no new mains");
    assert_linked(&s, &b, copy);
    // The same through its own command; the default still makes new mains.
    let again = id_of(&ex(&mut s, "edit.duplicateAsInstances", json!({"ids": [b.board]}))["ids"][0]).unwrap();
    assert_linked(&s, &b, again);
    ex(&mut s, "edit.duplicate", json!({"ids": [b.board]}));
    assert!(mains(&s) > before, "a plain Duplicate copies the mains");
}

#[test]
fn duplicate_map_follows_the_instances() {
    let mut s = Session::new();
    let b = board(&mut s);
    let out = ex(&mut s, "edit.duplicate", json!({"ids": [b.board], "mains": "instances", "map": true}));
    let doc = s.doc().unwrap();
    for (_, c) in out["map"].as_object().unwrap() {
        assert!(doc.contains(id_of(c).unwrap()), "the map names only layers that exist: {c}");
    }
    let badge_copy = id_of(&out["map"][b.badge.to_string()]).unwrap();
    assert_eq!(main_of(&s, badge_copy), Some(b.badge));
}

#[test]
fn paste_with_mains_as_instances_links_while_the_mains_exist() {
    let mut s = Session::new();
    let b = board(&mut s);
    let before = mains(&s);
    ex(&mut s, "edit.copy", json!({"ids": [b.board]}));
    // Nothing selected: the copy goes on the page, not into the board.
    ex(&mut s, "select.set", json!({"ids": []}));
    let copy = id_of(&ex(&mut s, "edit.paste", json!({"x": 700, "y": 0, "mains": "instances"}))["ids"][0]).unwrap();
    assert_eq!(mains(&s), before, "no new mains");
    assert_linked(&s, &b, copy);
    // Cut: the originals are gone, so the paste keeps the mains.
    ex(&mut s, "edit.delete", json!({"ids": [copy]}));
    ex(&mut s, "edit.cut", json!({"ids": [b.board]}));
    assert_eq!(mains(&s), 0);
    ex(&mut s, "edit.paste", json!({"x": 0, "y": 0, "mains": "instances"}));
    assert_eq!(mains(&s), before, "with no originals left, the mains come back as mains");
}

#[test]
fn an_unknown_mains_value_is_refused() {
    let mut s = Session::new();
    let b = board(&mut s);
    let before = s.doc().unwrap().nodes().count();
    for cmd in ["edit.duplicate", "edit.paste"] {
        ex(&mut s, "edit.copy", json!({"ids": [b.board]}));
        assert!(s.execute(cmd, &json!({"ids": [b.board], "mains": "links"})).is_err(), "{cmd}");
    }
    assert_eq!(s.doc().unwrap().nodes().count(), before, "nothing was copied");
}
