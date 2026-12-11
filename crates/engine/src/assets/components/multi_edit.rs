//! Editing variants together: with the mode on, a property edit to a layer inside a variant also
//! goes to the layers with the same name path in the other variants of its set.

use figcraft_geom::{Affine, Point, Vec2};
use serde_json::{Map, Value};

use super::{BTreeSet, Document, Node, NodeId, NodeKind, owning_component, refused_override, variant_set};
use crate::cmd::{lists, styles};

/// Fields an edit never carries to another layer: its type, identity and place in the tree; what
/// ties it to a main component (the main layer it mirrors, its overrides, property bindings, an
/// instance's main and property values: a swap or a detach is structural); a vector's own path;
/// and data attached to the layer. The transform goes over as a move ([`Move`]), the size through
/// `set_size` (a vector's path scales with its box).
const OWN: &[&str] = &[
    "type",
    "id",
    "parent",
    "children",
    "source",
    "overrides",
    "prop_refs",
    "exposed",
    "component",
    "props",
    "description",
    "prop_order",
    "network",
    "plugin_data",
    "annotations",
    "code_links",
    "dev_resources",
    "measurements",
    "dev_status",
    "dev_changed",
    "dev_note",
    "board",
    "markdown",
    "transform",
    "width",
    "height",
];

/// A text's characters and what is laid over their ranges: copied whole when the characters
/// change; otherwise the ranges are each text's own and a range edit stays in its layer.
const TEXT_CONTENT: &[&str] = &["characters", "runs", "paragraphs"];

/// What places a layer, which a layer inside an instance takes from its main.
const PLACING: &[&str] = &["constraints", "child_layout", "layout"];

/// Lists whose items an edit changes field by field when the counterpart's list is like the edited
/// layer's (as long, each changed item of the same kind); otherwise the list goes over whole.
const LISTS: &[&str] = &["fills", "strokes", "effects", "grids"];

/// One step of a path into a layer's JSON.
#[derive(Clone, Debug, PartialEq)]
enum Seg {
    Key(String),
    Index(usize),
}

/// A field the edit changed, at `path`, and its new value (`None`: back to its default).
#[derive(Clone, Debug)]
struct Change {
    path: Vec<Seg>,
    value: Option<Value>,
    /// A text style field the edit set on the whole text: the counterpart's ranges take it too.
    runs: bool,
    /// In an item of a [`LISTS`] list: the list's length and the item's kind before the edit, and
    /// the whole list after it, written instead where the counterpart's list differs.
    list: Option<(usize, Option<Value>, Value)>,
}

impl Change {
    fn new(path: Vec<Seg>, value: Option<Value>) -> Self {
        Self { path, value, runs: false, list: None }
    }

    fn key(&self) -> &str {
        match self.path.first() {
            Some(Seg::Key(k)) => k,
            _ => "",
        }
    }
}

/// A layer's new width and height where the edit changed them (`None`: the counterpart keeps its own).
#[derive(Clone, Copy, Debug)]
struct Size(Option<f64>, Option<f64>);

/// How a layer moved in its parent's space: turned (scaled, flipped) about its centre by `turn`,
/// its centre moved by `by`.
#[derive(Clone, Copy, Debug)]
struct Move {
    turn: Affine,
    by: Vec2,
}

impl Move {
    fn of(old: &Node, new: &Node) -> Option<Self> {
        if old.transform == new.transform || old.transform.determinant().abs() < 1e-12 {
            return None;
        }
        let [a, b, c, d, ..] = (new.transform * old.transform.inverse()).as_coeffs();
        let centre = |t: Affine| t * Point::new(old.width / 2.0, old.height / 2.0);
        Some(Self { turn: Affine::new([a, b, c, d, 0.0, 0.0]), by: centre(new.transform) - centre(old.transform) })
    }

    /// The transform of layer `n` moved the same way, from where it is.
    fn on(&self, n: &Node) -> Affine {
        let c = (n.transform * Point::new(n.width / 2.0, n.height / 2.0)).to_vec2();
        Affine::translate(self.by + c) * self.turn * Affine::translate(-c) * n.transform
    }
}

/// What goes to one counterpart: the changed fields, the move, the new size, and whether the
/// edit set the layer's fills (its characters' own fills go).
type Plan = (NodeId, Vec<Change>, Option<Move>, Size, bool);

/// Carry the property edits made to layers inside variants since `before` to their counterparts:
/// the layers at the same name path ([`name_path`]) in each other variant of the set, whatever
/// their type. Each changed field goes over on its own, and only where the counterpart has such a
/// field; a move or turn goes to each counterpart from where it is. A layer the edit added,
/// removed, moved in the tree or changed into another type, a layer the edit changed itself and
/// the variants themselves are left alone, as is what a counterpart inside an instance takes from
/// its main. With `text` (a text edit of that layer), only that layer's fields go over.
pub fn mirror_variant_edits(doc: &mut Document, before: &Document, text: Option<NodeId>) {
    // shortcut: an edit of more layers than this (a file replaced whole) isn't mirrored; raise it if
    // a real variant edit ever goes past it.
    let Some(changed) = doc.changed_ids(before, 10_000) else { return };
    let edited: BTreeSet<NodeId> = changed.iter().copied().collect();
    // Layers the edit added, removed, moved in the tree or changed into another type (a detach):
    // what it changed inside them is part of that, not an edit of their own.
    let structural: BTreeSet<NodeId> = changed
        .iter()
        .copied()
        .filter(|i| match (before.node(*i), doc.node(*i)) {
            (Some(old), Some(new)) => old.parent != new.parent || old.kind.type_name() != new.kind.type_name(),
            _ => true,
        })
        .collect();
    let mut plans: Vec<Plan> = Vec::new();
    for id in changed.iter().filter(|i| text.is_none_or(|t| t == **i)) {
        if structural.contains(id) || before.ancestors(*id).iter().any(|a| structural.contains(a)) {
            continue;
        }
        let (Some(old), Some(new)) = (before.node(*id), doc.node(*id)) else { continue };
        let Some(variant) = owning_component(before, *id).filter(|v| v != id) else { continue };
        let Some(set) = variant_set(before, variant) else { continue };
        let changes = changes(old, new);
        // New characters lay a text out anew: its size and place follow from them, and each
        // counterpart lays its own text out.
        let typed = old.kind.text().map(|t| &t.characters) != new.kind.text().map(|t| &t.characters);
        let moved = if text.is_some() || typed { None } else { Move::of(old, new) };
        let size = if typed {
            Size(None, None)
        } else {
            Size((old.width != new.width).then_some(new.width), (old.height != new.height).then_some(new.height))
        };
        if changes.is_empty() && moved.is_none() && size.0.is_none() && size.1.is_none() {
            continue;
        }
        let Some(path) = name_path(before, variant, *id) else { continue };
        // A layer-level fill edit reaches every character of a text counterpart too.
        let fills = changes.iter().any(|c| c.path.first() == Some(&Seg::Key("fills".into()))) && !lists::has_character_fills(new);
        for other in before.node(set).map(|n| n.children.as_slice()).unwrap_or_default() {
            if *other == variant || owning_component(before, *other) != Some(*other) {
                continue;
            }
            if let Some(twin) = find(before, *other, &path).filter(|t| !edited.contains(t)) {
                plans.push((twin, changes.clone(), moved, size, fills));
            }
        }
    }
    let twins: Vec<NodeId> = plans.iter().map(|p| p.0).collect();
    let bound = styles::bound_before(doc, &twins);
    for (twin, changes, moved, size, fills) in plans {
        let Some(orig) = doc.node_arc(twin).cloned() else { continue };
        // A counterpart inside an instance takes only what an instance overrides: the edit without
        // the move and placing, or nothing.
        let unplaced: Vec<Change> = changes.iter().filter(|c| !PLACING.contains(&c.key())).cloned().collect();
        let taken = [(changes, moved), (unplaced, None)].into_iter().any(|(changes, moved)| {
            let mut n = apply(&orig, &changes, fills);
            if let Some(m) = moved {
                n.transform = m.on(&orig);
            }
            if let Some(slot) = doc.node_mut(twin) {
                *slot = n;
            }
            figcraft_layout::set_size(doc, twin, size.0.unwrap_or(orig.width), size.1.unwrap_or(orig.height));
            refused_override(before, doc, twin).is_none()
        });
        if !taken && let Some(slot) = doc.node_mut(twin) {
            *slot = Node::clone(&orig);
        }
    }
    // A field the edit set drops the counterpart's binding, which would write its old value back.
    styles::detach_edited(doc, &bound);
}

/// The fields of `new` that differ from `old`, each as deep as both still have the same shape.
fn changes(old: &Node, new: &Node) -> Vec<Change> {
    let (Some(Value::Object(a)), Some(Value::Object(b))) = (json(old), json(new)) else { return Vec::new() };
    let text = a.get("characters") != b.get("characters");
    let mut out = Vec::new();
    let keys: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    for k in keys.into_iter().filter(|k| !OWN.contains(&k.as_str()) && a.get(*k) != b.get(*k)) {
        let path = vec![Seg::Key(k.clone())];
        match (text, TEXT_CONTENT.contains(&k.as_str())) {
            (true, true) => out.push(Change::new(path, b.get(k).cloned())),
            (false, true) if k == "runs" => {}
            _ => {
                let from = out.len();
                diff(path, a.get(k), b.get(k), &mut out);
                if let (true, Some(Value::Array(x)), Some(Value::Array(y))) = (LISTS.contains(&k.as_str()), a.get(k), b.get(k))
                    && x.len() == y.len()
                {
                    for c in &mut out[from..] {
                        let kind = match c.path.get(1) {
                            Some(Seg::Index(i)) => x.get(*i).and_then(|item| item.get("type")).cloned(),
                            _ => None,
                        };
                        c.list = Some((x.len(), kind, Value::Array(y.clone())));
                    }
                }
            }
        }
    }
    if !text {
        let runs = b.get("runs").and_then(Value::as_array).cloned().unwrap_or_default();
        for c in out.iter_mut().filter(|c| c.path.first() == Some(&Seg::Key("style".into()))) {
            c.runs = runs.iter().all(|r| get(r, &c.path) == c.value.as_ref());
        }
    }
    out
}

/// The changes from `a` to `b` below `path`: objects key by key, lists of the same length item by
/// item, anything else whole.
fn diff(path: Vec<Seg>, a: Option<&Value>, b: Option<&Value>, out: &mut Vec<Change>) {
    let deeper = |seg: Seg| {
        let mut p = path.clone();
        p.push(seg);
        p
    };
    match (a, b) {
        // A colour is one value: its channels don't go over one by one.
        (Some(Value::Object(x)), Some(Value::Object(y))) if !is_color(x) && !is_color(y) => {
            let keys: BTreeSet<&String> = x.keys().chain(y.keys()).collect();
            for k in keys.into_iter().filter(|k| x.get(*k) != y.get(*k)) {
                diff(deeper(Seg::Key(k.clone())), x.get(k), y.get(k), out);
            }
        }
        (Some(Value::Array(x)), Some(Value::Array(y))) if x.len() == y.len() => {
            for (i, (p, q)) in x.iter().zip(y).enumerate().filter(|(_, (p, q))| p != q) {
                diff(deeper(Seg::Index(i)), Some(p), Some(q), out);
            }
        }
        _ => out.push(Change::new(path, b.cloned())),
    }
}

fn is_color(m: &Map<String, Value>) -> bool {
    ["r", "g", "b"].iter().all(|k| m.contains_key(*k)) && m.keys().all(|k| matches!(k.as_str(), "r" | "g" | "b" | "a"))
}

/// Whether a layer of kind `kind` takes field `key`, as `node.set` decides: auto layout, clipping,
/// layout grids and scrolling on frame-like layers, corner radii where corners round.
fn takes(kind: &NodeKind, key: &str) -> bool {
    match key {
        "layout" | "clip" | "grids" | "overflow" | "scroll_position" => kind.is_frame_like(),
        "corners" => kind.has_corner_radius(),
        _ => true,
    }
}

/// `twin` with each change written over it that it takes (a field it has, a value it reads back
/// as written); `fills`: its characters' own fills go first, as for a layer-level fill edit.
fn apply(twin: &Node, changes: &[Change], fills: bool) -> Node {
    let mut base = twin.clone();
    if fills {
        lists::take_character_fills(&mut base);
    }
    let Some(mut v) = json(&base) else { return base };
    let runs = v.get("runs").and_then(Value::as_array).map_or(0, Vec::len);
    for c in changes.iter().filter(|c| takes(&twin.kind, c.key())) {
        // An item of a list unlike the edited layer's: the list goes over whole.
        let c = match &c.list {
            Some((len, kind, whole)) => {
                let list = v.get(c.key()).and_then(Value::as_array);
                let item = match c.path.get(1) {
                    Some(Seg::Index(i)) => list.and_then(|l| l.get(*i)),
                    _ => None,
                };
                if list.map(Vec::len) == Some(*len) && item.is_some_and(|it| it.get("type") == kind.as_ref()) {
                    c.clone()
                } else {
                    Change::new(vec![Seg::Key(c.key().to_string())], Some(whole.clone()))
                }
            }
            None => c.clone(),
        };
        let ranges = if c.runs { runs } else { 0 };
        let at_runs = (0..ranges).map(|j| [vec![Seg::Key("runs".into()), Seg::Index(j)], c.path.clone()].concat());
        for path in std::iter::once(c.path.clone()).chain(at_runs) {
            let mut next = v.clone();
            if !set(&mut next, &path, c.value.clone()) {
                continue;
            }
            let Some(back) = serde_json::from_value::<Node>(next).ok().and_then(|n| json(&n)) else { continue };
            if get(&back, &path) == c.value.as_ref() {
                v = back;
            }
        }
    }
    let mut out: Node = serde_json::from_value(v).unwrap_or(base);
    drop_edited_paint_bindings(twin, &mut out);
    out
}

/// A layer as JSON with its settings at their defaults written in full (they are left out of a
/// file), so an edit of one of their fields is that field alone.
fn json(n: &Node) -> Option<Value> {
    let mut v = serde_json::to_value(n).ok()?;
    let m = v.as_object_mut()?;
    let full = [
        ("stroke", serde_json::to_value(&n.stroke)),
        ("corners", serde_json::to_value(n.corners)),
        ("constraints", serde_json::to_value(n.constraints)),
        ("child_layout", serde_json::to_value(&n.child_layout)),
        ("styles", serde_json::to_value(&n.styles)),
        ("bound", serde_json::to_value(&n.bound)),
        ("var_modes", serde_json::to_value(&n.var_modes)),
    ];
    for (k, f) in full {
        m.insert(k.into(), f.ok()?);
    }
    Some(v)
}

/// A fill or stroke of `out` the edit changed from `twin`'s drops the variable bound to what changed,
/// which would write its colour back; a binding the edit made stays.
fn drop_edited_paint_bindings(twin: &Node, out: &mut Node) {
    let made: Vec<_> = out.bound.iter().filter(|(k, v)| twin.bound.get(*k) != Some(v)).map(|(k, v)| (k.clone(), v.clone())).collect();
    for (fills, old) in [(true, &twin.fills), (false, &twin.strokes)] {
        for (i, p) in old.iter().enumerate() {
            if (if fills { &out.fills } else { &out.strokes }).get(i) != Some(p) {
                lists::rebind_edited_paint(out, fills, i, p);
            }
        }
    }
    out.bound.extend(made);
}

fn get<'a>(v: &'a Value, path: &[Seg]) -> Option<&'a Value> {
    path.iter().try_fold(v, |v, s| match s {
        Seg::Key(k) => v.get(k),
        Seg::Index(i) => v.get(i),
    })
}

/// Write `value` at `path` in `v` (`None`: take the field away), making the objects on the way;
/// false when the path leads nowhere in `v`.
fn set(v: &mut Value, path: &[Seg], value: Option<Value>) -> bool {
    let Some((last, init)) = path.split_last() else { return false };
    let mut cur = v;
    for s in init {
        cur = match (s, cur) {
            (Seg::Key(k), Value::Object(m)) => m.entry(k.clone()).or_insert_with(|| Value::Object(Map::new())),
            (Seg::Index(i), Value::Array(a)) => match a.get_mut(*i) {
                Some(x) => x,
                None => return false,
            },
            _ => return false,
        };
    }
    match (last, cur, value) {
        (Seg::Key(k), Value::Object(m), Some(x)) => {
            m.insert(k.clone(), x);
        }
        (Seg::Key(k), Value::Object(m), None) => {
            m.remove(k);
        }
        (Seg::Index(i), Value::Array(a), Some(x)) if *i < a.len() => a[*i] = x,
        _ => return false,
    }
    true
}

/// The way from `root` down to `id`: each layer's name and its place among the layers of that name
/// beside it (the first is 0), so a name holding `/` or `#` can't stand for another layer.
fn name_path(doc: &Document, root: NodeId, id: NodeId) -> Option<Vec<(String, usize)>> {
    let mut out = Vec::new();
    let mut cur = id;
    while cur != root {
        let n = doc.node(cur)?;
        let parent = doc.node(n.parent?)?;
        let k = parent.children.iter().take_while(|c| **c != cur).filter(|c| doc.node(**c).is_some_and(|s| s.name == n.name)).count();
        out.push((n.name.clone(), k));
        cur = parent.id;
        if out.len() > 10_000 {
            return None;
        }
    }
    out.reverse();
    Some(out)
}

/// The layer at `path` ([`name_path`]) below `root`.
fn find(doc: &Document, root: NodeId, path: &[(String, usize)]) -> Option<NodeId> {
    path.iter()
        .try_fold(root, |at, (name, k)| doc.node(at)?.children.iter().copied().filter(|c| doc.node(*c).is_some_and(|n| &n.name == name)).nth(*k))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_holding_a_separator_is_not_a_nested_layer() {
        let mut doc = Document::new("t");
        let page = doc.first_page().unwrap();
        let frame = |doc: &mut Document, parent, name| doc.create(parent, figcraft_doc::NodeKind::Frame, name, 0.0, 0.0, 10.0, 10.0).unwrap();
        let (a, b) = (frame(&mut doc, page, "A"), frame(&mut doc, page, "B"));
        let inner = frame(&mut doc, a, "Frame");
        let nested = frame(&mut doc, inner, "Label");
        let flat = frame(&mut doc, b, "Frame/Label");
        let dots = [frame(&mut doc, b, "Dot"), frame(&mut doc, b, "Dot#1"), frame(&mut doc, b, "Dot")];
        assert_eq!(find(&doc, b, &name_path(&doc, a, nested).unwrap()), None, "a Label in a Frame isn't a layer named Frame/Label");
        assert_eq!(find(&doc, b, &name_path(&doc, b, flat).unwrap()), Some(flat));
        assert_eq!(name_path(&doc, b, dots[2]).unwrap(), [("Dot".to_string(), 1)], "the second Dot, whatever Dot#1 is called");
        assert_eq!(find(&doc, b, &[("Dot".into(), 1)]), Some(dots[2]));
    }
}
