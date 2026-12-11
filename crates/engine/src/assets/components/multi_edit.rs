//! Editing variants together: with the mode on, a property edit to a layer inside a variant also
//! goes to the layers with the same name path in the other variants of its set.

use serde_json::{Map, Value};

use super::{BTreeMap, BTreeSet, Document, Node, NodeId, owning_component, path_map, variant_set};

/// A layer's fields an edit never carries to another layer: its identity, its place in the tree and
/// the main layer an instance's copy mirrors. The transform goes over as a change, not a value.
const OWN: &[&str] = &["id", "parent", "children", "source", "transform"];

/// Carry the property edits made to layers inside variants since `before` to their counterparts:
/// the layers with the same name path (`path_map`) in each other variant of the set and of the same
/// type. Layers the edit added, removed or moved in the tree, layers the edit changed itself and
/// variants themselves are left alone. Fields take the edited layer's new value; a move, turn or
/// resize from the transform is applied to each counterpart from where it is.
pub fn mirror_variant_edits(doc: &mut Document, before: &Document) {
    // shortcut: an edit of more layers than this (a file replaced whole) isn't mirrored; raise it if
    // a real variant edit ever goes past it.
    let Some(changed) = doc.changed_ids(before, 10_000) else { return };
    let edited: BTreeSet<NodeId> = changed.iter().copied().collect();
    let mut paths: BTreeMap<NodeId, BTreeMap<NodeId, String>> = BTreeMap::new();
    let mut writes: Vec<(NodeId, Map<String, Value>, &Node, &Node)> = Vec::new();
    for id in &changed {
        let (Some(old), Some(new)) = (before.node(*id), doc.node(*id)) else { continue };
        let Some(variant) = owning_component(before, *id).filter(|v| v != id) else { continue };
        let Some(set) = variant_set(before, variant) else { continue };
        if old.parent != new.parent {
            continue;
        }
        let fields = changed_fields(old, new);
        if fields.is_empty() && old.transform == new.transform {
            continue;
        }
        let Some(path) = paths.entry(variant).or_insert_with(|| path_map(before, variant, false)).get(id).cloned() else { continue };
        for other in before.node(set).map(|n| n.children.as_slice()).unwrap_or_default() {
            if *other == variant || owning_component(before, *other) != Some(*other) {
                continue;
            }
            let map = paths.entry(*other).or_insert_with(|| path_map(before, *other, false));
            let Some((&twin, _)) = map.iter().find(|(_, p)| **p == path) else { continue };
            let same_type = before.node(twin).is_some_and(|t| t.kind.type_name() == old.kind.type_name());
            if same_type && !edited.contains(&twin) {
                writes.push((twin, fields.clone(), old, new));
            }
        }
    }
    let writes: Vec<(NodeId, Node)> =
        writes.into_iter().filter_map(|(twin, fields, old, new)| Some((twin, apply(doc.node(twin)?, &fields, old, new)?))).collect();
    for (twin, node) in writes {
        if let Some(n) = doc.node_mut(twin) {
            *n = node;
        }
    }
}

/// The fields of `new` that differ from `old` (`Null`: back to the default, left out of the JSON).
fn changed_fields(old: &Node, new: &Node) -> Map<String, Value> {
    let (Ok(Value::Object(a)), Ok(Value::Object(b))) = (serde_json::to_value(old), serde_json::to_value(new)) else { return Map::new() };
    let keys: BTreeSet<&String> = a.keys().chain(b.keys()).filter(|k| !OWN.contains(&k.as_str())).collect();
    keys.into_iter().filter(|k| a.get(*k) != b.get(*k)).map(|k| (k.clone(), b.get(k).cloned().unwrap_or(Value::Null))).collect()
}

/// `twin` with `fields` written over it and the transform change from `old` to `new` applied in its
/// own frame; `None` when the result isn't a layer (fields that don't fit it).
fn apply(twin: &Node, fields: &Map<String, Value>, old: &Node, new: &Node) -> Option<Node> {
    let Ok(Value::Object(mut v)) = serde_json::to_value(twin) else { return None };
    for (k, f) in fields {
        match f {
            Value::Null => v.remove(k),
            _ => v.insert(k.clone(), f.clone()),
        };
    }
    let mut out: Node = serde_json::from_value(Value::Object(v)).ok()?;
    if old.transform != new.transform {
        out.transform = if old.transform.determinant() == 0.0 { new.transform } else { twin.transform * old.transform.inverse() * new.transform };
    }
    Some(out)
}
