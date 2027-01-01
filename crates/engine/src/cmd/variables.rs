//! Editing variables, modes and collections (the Variables editor): rename, describe, scope,
//! duplicate and delete; extended collections (overrides, keeping them in step with what they
//! extend); alias checks; and which scope a bindable property belongs to.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use figcraft_doc::{
    CODE_PLATFORMS, Collection, CollectionId, ColorOperand, Document, Mode, ModeId, NodeId, NodeKind, NumberCalcOp, NumberOperand, Variable,
    VariableId, VariableType, VariableValue, Variables, normalize_scopes, scope_known,
};
use serde_json::{Value, json};

use super::lists::BoundList;
use super::{CommandSpec, ok};
use crate::params::{boolean, get, req_index, req_string, string};
use crate::{Result, Session, bad, spec};

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "variable.update",
            "Edit variable",
            "{variable, name?, description?, scopes? ([scope ids]; null or [\"ALL_SCOPES\"] = every supported property, [] = hidden from pickers), hiddenFromPublishing? (left out when the file is published as a library), codeSyntax? {WEB?, iOS?, ANDROID?: name code uses (\"\" clears)}}; an inherited variable takes its name, description and scopes from the variable it extends",
            true,
            update
        ),
        spec!("variable.duplicate", "Duplicate variable", "{variable} → {id}", true, duplicate),
        spec!(
            "variable.copy",
            "Copy variables",
            "{variables [ids or names, in the order to paste them]}  → {text}: the variables (name, type, description and the value each mode shows, aliases and calculations resolved) as text that variable.paste reads, in this file or another",
            false,
            copy_variables
        ),
        spec!(
            "variable.paste",
            "Paste variables",
            "{collection (this file's, not a library's), variables (the text variable.copy returned)}  → {ids}: a new variable per copied one; each mode takes the value of the copied mode of its name, else of the copied default mode; a name the collection has already gets \" copy\" (\" copy 2\"…)",
            true,
            paste_variables
        ),
        spec!(
            "variable.move",
            "Move variables",
            "{variables [ids or names, one collection], before? (variable of that collection; default: the end)}  the order the Variables window and pickers list them in",
            true,
            move_variables
        ),
        spec!(
            "variable.sort",
            "Sort variables",
            "{collection, group? (\"color/indigo\"; default: the whole collection), descending? (Z to A)}  by name, numbers by value (50 before 100)",
            true,
            sort_variables
        ),
        spec!(
            "variable.sortCollections",
            "Sort collections",
            "{descending? (Z to A)}  this file's collections by name, numbers by value; their variables keep their order",
            true,
            sort_collections
        ),
        spec!(
            "variable.moveCollection",
            "Move collection",
            "{collection, before? (another of this file's collections; default: the end)}  the order the Variables window lists this file's collections in; copies of library collections don't move",
            true,
            move_collection
        ),
        spec!("variable.renameMode", "Rename mode", "{collection, mode, name}", true, rename_mode),
        spec!("variable.removeMode", "Delete mode", "{collection, mode} (a collection keeps at least one mode)", true, remove_mode),
        spec!("variable.moveMode", "Move mode", "{collection, mode, to (index; 0 = the default mode, layers on Auto follow it)}", true, move_mode),
        spec!("variable.renameCollection", "Rename collection", "{collection, name}", true, rename_collection),
        spec!(
            "variable.deleteCollection",
            "Delete collection",
            "{collection} (with its variables; bound layers keep their values; variables elsewhere aliasing them take their values and calculations reading them keep the values they show)",
            true,
            delete_collection
        ),
        spec!(
            "variable.resetOverride",
            "Reset variable override",
            "{variable (a variable of an extended collection inherited from the collection it extends), mode? (id or name; every overridden mode when omitted)}  the value follows the inherited one again",
            true,
            reset_override
        ),
        spec!(
            "variable.extendCollection",
            "Extend collection",
            "{collection (id or name of a collection of this file), name? (default \"<name> (extended)\")}  → {id}: a collection with its modes and variables that follows its edits (an extended collection can be extended again); override their values per mode with variable.set (variable.resetOverride goes back to the inherited value)",
            true,
            extend_collection
        ),
    ]
}

/// Props, `variable.bind` and `variable.create` aliases resolve an exact id first, then an
/// unambiguous exact name or `Collection/name`. Compare whole names: both collection and variable
/// names can contain `/`. Other commands keep their existing first-match lookup.
pub(crate) fn resolve_strict(cmd: &str, doc: &Document, name: &str) -> Result<VariableId> {
    let vars = &doc.variables;
    if let Some(v) = vars.variables.iter().find(|v| v.id == name) {
        return Ok(v.id.clone());
    }
    let collections: std::collections::BTreeMap<_, _> = vars.collections.iter().map(|c| (c.id.as_str(), c.name.as_str())).collect();
    let mut candidates = std::collections::BTreeMap::new();
    for v in &vars.variables {
        let collection = collections.get(v.collection.as_str()).copied().unwrap_or(v.collection.as_str());
        let qualified = format!("{collection}/{}", v.name);
        if v.name == name || qualified == name {
            candidates.insert(v.id.as_str(), qualified);
        }
    }
    match candidates.keys().next().copied() {
        None => Err(bad(cmd, format!("no such variable `{name}`"))),
        Some(id) if candidates.len() == 1 => Ok(id.to_string()),
        Some(_) => {
            let mut names: Vec<_> = candidates.into_values().collect();
            names.sort();
            Err(bad(cmd, format!("ambiguous variable `{name}`: {} (use a variable id to choose)", names.join(", "))))
        }
    }
}

/// The first of `base`, `base 2`, `base 3`… that no collection is named.
pub(crate) fn free_collection_name(doc: &Document, base: &str) -> String {
    (1..1000)
        .map(|k| if k == 1 { base.to_string() } else { format!("{base} {k}") })
        .find(|n| !doc.variables.collections.iter().any(|c| c.name == *n))
        .unwrap_or_else(|| base.to_string())
}

/// The error for editing what an extended collection inherits.
fn inherited(cmd: &str, what: &str) -> crate::EngineError {
    bad(cmd, format!("{what} comes from the collection it extends (edit it there)"))
}

/// Refuse mode edits of extended collections (they have the modes of the collection they extend).
pub(crate) fn check_modes_editable(doc: &Document, cmd: &str, collection: &str) -> Result<()> {
    match doc.variables.collection_by_id(collection) {
        Some(c) if c.extends.is_some() => Err(inherited(cmd, "an extended collection's modes")),
        _ => Ok(()),
    }
}

/// The most characters a variable's name keeps: a longer one is cut to this many.
pub const NAME_MAX: usize = 500;

/// A variable name with each `/`-separated group part trimmed and empty parts dropped: the name
/// `variable.update` keeps, before it cuts a long one.
pub fn tidy_name(name: &str) -> String {
    name.split('/').map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join("/")
}

/// A variable name with each `/`-separated group part trimmed; None when nothing is left.
pub(crate) fn clean_name(name: &str) -> Option<String> {
    let out = tidy_name(name);
    (!out.is_empty()).then(|| out.chars().take(NAME_MAX).collect())
}

fn update(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "variable.update";
    let v = req_string(cmd, p, "variable")?;
    let doc = s.doc_mut()?;
    let var = doc.variables.get(&v).cloned().ok_or_else(|| bad(cmd, "no such variable"))?;
    let name = match string(p, "name") {
        Some(_) if var.extends.is_some() => return Err(inherited(cmd, "an inherited variable's name")),
        Some(n) => {
            let n = clean_name(&n).ok_or_else(|| bad(cmd, "name can't be empty"))?;
            if doc.variables.variables.iter().any(|x| x.id != var.id && x.collection == var.collection && x.name == n) {
                return Err(bad(cmd, format!("a variable named `{n}` already exists in this collection")));
            }
            Some(n)
        }
        None => None,
    };
    if var.extends.is_some() {
        if p.get("description").is_some() {
            return Err(inherited(cmd, "an inherited variable's description"));
        }
        if p.get("scopes").is_some() {
            return Err(inherited(cmd, "an inherited variable's scopes"));
        }
    }
    let scopes = match p.get("scopes") {
        None => None,
        Some(Value::Null) => Some(None),
        Some(Value::Array(a)) => {
            let mut ids = Vec::with_capacity(a.len());
            for x in a {
                let id = x.as_str().ok_or_else(|| bad(cmd, "scopes: [scope ids]"))?;
                if !scope_known(var.kind, id) {
                    return Err(bad(cmd, format!("`{id}` isn't a scope for {} variables", var.kind.id())));
                }
                ids.push(id);
            }
            // Every scope listed is the same as no limit.
            Some(normalize_scopes(var.kind, ids))
        }
        Some(_) => return Err(bad(cmd, "scopes: [scope ids] or null")),
    };
    let mut code = var.code_syntax.clone();
    match get(p, "codeSyntax") {
        None => {}
        Some(Value::Object(m)) => {
            for (k, x) in m {
                if !CODE_PLATFORMS.contains(&k.as_str()) {
                    return Err(bad(cmd, format!("codeSyntax: `{k}` isn't a platform (WEB, iOS, ANDROID)")));
                }
                match x {
                    Value::String(n) if !n.trim().is_empty() => {
                        code.insert(k.clone(), n.trim().chars().take(500).collect());
                    }
                    Value::String(_) | Value::Null => {
                        code.remove(k);
                    }
                    _ => return Err(bad(cmd, "codeSyntax: names are strings")),
                }
            }
        }
        Some(_) => return Err(bad(cmd, "codeSyntax: {WEB?, iOS?, ANDROID?}")),
    }
    let slot = doc.variables.variables.iter_mut().find(|x| x.id == var.id).ok_or_else(|| bad(cmd, "no such variable"))?;
    slot.code_syntax = code;
    if let Some(n) = name {
        slot.name = n;
    }
    if let Some(d) = string(p, "description") {
        slot.description = d.chars().take(10_000).collect();
    }
    if let Some(sc) = scopes {
        slot.scopes = sc;
    }
    if let Some(h) = boolean(p, "hiddenFromPublishing") {
        slot.hidden_from_publishing = h;
    }
    ok()
}

fn duplicate(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "variable.duplicate";
    let v = req_string(cmd, p, "variable")?;
    let doc = s.doc_mut()?;
    // An exact id first, then a name: an earlier variable named like another's id must not be the
    // one copied.
    let vars = &doc.variables.variables;
    let pos = vars.iter().position(|x| x.id == v).or_else(|| vars.iter().position(|x| x.name == v)).ok_or_else(|| bad(cmd, "no such variable"))?;
    let mut copy = doc.variables.variables.get(pos).cloned().ok_or_else(|| bad(cmd, "no such variable"))?;
    let name = copy_name(&copy.name, |n| doc.variables.variables.iter().any(|x| x.collection == copy.collection && x.name == n))
        .ok_or_else(|| bad(cmd, "too many copies"))?;
    copy.id = doc.new_variable_id();
    copy.name = name;
    // A copy of an inherited variable is the extended collection's own.
    copy.extends = None;
    copy.overrides.clear();
    let id = copy.id.clone();
    doc.variables.variables.insert(pos + 1, copy);
    Ok(json!({"id": id}))
}

/// The first of `<name> copy`, `<name> copy 2`… that `taken` doesn't hold.
fn copy_name(name: &str, taken: impl Fn(&str) -> bool) -> Option<String> {
    (1..1000).map(|k| if k == 1 { format!("{name} copy") } else { format!("{name} copy {k}") }).find(|n| !taken(n))
}

/// The key of the list in the text `variable.copy` writes.
const COPIED: &str = "figcraftVariables";

/// At most this many variables are read from a paste.
const MAX_PASTE: usize = 10_000;

/// The copied variables in `v`: the text `variable.copy` returned (or that text read as JSON).
fn copied(v: &Value) -> Option<Vec<Value>> {
    let parsed;
    let v = match v {
        Value::String(t) => {
            parsed = serde_json::from_str::<Value>(t).ok()?;
            &parsed
        }
        v => v,
    };
    v.get(COPIED)?.as_array().cloned()
}

/// Whether `text` is variables `variable.copy` wrote, which `variable.paste` reads.
pub fn is_copied_variables(text: &str) -> bool {
    text.contains(COPIED) && copied(&Value::String(text.to_string())).is_some()
}

/// A resolved value as `variable.create` reads it.
fn plain_value(v: &VariableValue) -> Option<Value> {
    match v {
        VariableValue::Color(c) => serde_json::to_value(c).ok(),
        VariableValue::Number(x) => Some(json!(x)),
        VariableValue::String(t) => Some(json!(t)),
        VariableValue::Boolean(b) => Some(json!(b)),
        VariableValue::Easing(e) => serde_json::to_value(e).ok(),
        VariableValue::Alias(_) | VariableValue::ColorAlpha { .. } | VariableValue::ColorMix { .. } | VariableValue::NumberCalc { .. } => None,
    }
}

fn copy_variables(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "variable.copy";
    let vars = &s.doc()?.variables;
    let keys = get(p, "variables").and_then(Value::as_array).filter(|a| !a.is_empty()).ok_or_else(|| bad(cmd, "variables: [ids or names]"))?;
    let mut list = Vec::with_capacity(keys.len());
    for k in keys {
        let v = k.as_str().and_then(|k| vars.get(k)).ok_or_else(|| bad(cmd, format!("no variable {k}")))?;
        let coll = vars.collection_by_id(&v.collection).ok_or_else(|| bad(cmd, "variable has no collection"))?;
        // The value each mode shows: aliases and calculations read variables the paste's file may lack.
        let mut values = serde_json::Map::new();
        let mut default_value = None;
        for (i, m) in coll.modes.iter().enumerate() {
            if let Some(value) =
                vars.resolve(&v.id, &std::collections::BTreeMap::from([(coll.id.clone(), m.id.clone())])).and_then(|v| plain_value(&v))
            {
                if i == 0 {
                    default_value = Some(value.clone());
                }
                values.insert(m.name.clone(), value);
            }
        }
        list.push(json!({"name": v.name, "type": v.kind.id(), "description": v.description, "defaultValue": default_value, "values": values}));
    }
    Ok(json!({"text": json!({COPIED: list}).to_string()}))
}

fn paste_variables(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "variable.paste";
    let c = req_string(cmd, p, "collection")?;
    let list = get(p, "variables").and_then(copied).ok_or_else(|| bad(cmd, "variables: the text variable.copy returned"))?;
    if list.len() > MAX_PASTE {
        return Err(bad(cmd, format!("at most {MAX_PASTE} variables paste at once")));
    }
    let doc = s.doc()?;
    let coll = doc
        .variables
        .collection(&c)
        .filter(|x| !crate::library::is_remote_collection(doc, &x.id))
        .cloned()
        .ok_or_else(|| bad(cmd, "no such collection of this file"))?;
    let mut ids = Vec::with_capacity(list.len());
    for v in &list {
        let name = v.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "a copied variable has no name"))?;
        let vars = &s.doc()?.variables.variables;
        let taken = |n: &str| vars.iter().any(|x| x.collection == coll.id && x.name == n);
        let name = if taken(name) { copy_name(name, taken).ok_or_else(|| bad(cmd, "too many copies"))? } else { name.to_owned() };
        let copied = v.get("values").and_then(Value::as_object).cloned().unwrap_or_default();
        let values: serde_json::Map<String, Value> =
            copied.iter().filter(|(k, _)| coll.modes.iter().any(|m| &m.name == *k)).map(|(k, x)| (k.clone(), x.clone())).collect();
        let mut params = json!({"collection": coll.id, "name": name, "type": v["type"], "description": v["description"], "values": values});
        if let Some(d) =
            v.get("defaultValue").filter(|d| !d.is_null()).or_else(|| v.get("default").and_then(Value::as_str).and_then(|d| copied.get(d)))
        {
            params["value"] = d.clone();
        }
        ids.push(super::styles::var_create(s, &params)?["id"].clone());
    }
    Ok(json!({"ids": ids}))
}

/// Rearrange the variables at list positions `slots` (in list order) with `order`; each slot takes
/// the variable `order` leaves at its place.
fn rearrange(doc: &mut Document, slots: &[usize], order: impl FnOnce(&mut Vec<Variable>)) {
    let vars = &mut doc.variables.variables;
    let mut list: Vec<Variable> = slots.iter().filter_map(|&i| vars.get(i).cloned()).collect();
    order(&mut list);
    for (&i, v) in slots.iter().zip(list) {
        if let Some(slot) = vars.get_mut(i) {
            *slot = v;
        }
    }
}

fn move_variables(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "variable.move";
    let doc = s.doc_mut()?;
    let keys: Vec<&str> = match get(p, "variables") {
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        _ => return Err(bad(cmd, "`variables` must be a list of variable ids")),
    };
    let find = |k: &str| doc.variables.get(k).ok_or_else(|| bad(cmd, format!("no variable `{k}`")));
    let picked: Vec<&Variable> = keys.iter().map(|k| find(k)).collect::<Result<_>>()?;
    let cid = picked.first().map(|v| v.collection.clone()).ok_or_else(|| bad(cmd, "no variables to move"))?;
    if picked.iter().any(|v| v.collection != cid) {
        return Err(bad(cmd, "the variables to move must be in one collection"));
    }
    let picked: BTreeSet<VariableId> = picked.into_iter().map(|v| v.id.clone()).collect();
    let before = match string(p, "before") {
        Some(b) => {
            let v = find(&b)?;
            if v.collection != cid {
                return Err(bad(cmd, "`before` must be in the same collection"));
            }
            if picked.contains(&v.id) {
                return Err(bad(cmd, "`before` can't be one of the variables moved"));
            }
            Some(v.id.clone())
        }
        None => None,
    };
    let slots: Vec<usize> = doc.variables.variables.iter().enumerate().filter(|(_, v)| v.collection == cid).map(|(i, _)| i).collect();
    rearrange(doc, &slots, |list| {
        let (moved, mut rest): (Vec<Variable>, Vec<Variable>) = std::mem::take(list).into_iter().partition(|v| picked.contains(&v.id));
        let at = before.and_then(|b| rest.iter().position(|v| v.id == b)).unwrap_or(rest.len());
        rest.splice(at..at, moved);
        *list = rest;
    });
    ok()
}

fn sort_variables(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "variable.sort";
    let doc = s.doc_mut()?;
    let ci = collection_index(doc, cmd, &req_string(cmd, p, "collection")?)?;
    let cid = doc.variables.collections.get(ci).map(|c| c.id.clone()).ok_or_else(|| bad(cmd, "no such collection"))?;
    let group = string(p, "group").and_then(|g| clean_name(&g));
    let prefix = group.as_ref().map(|g| format!("{g}/"));
    let slots: Vec<usize> = doc
        .variables
        .variables
        .iter()
        .enumerate()
        .filter(|(_, v)| v.collection == cid && prefix.as_ref().is_none_or(|g| v.name.starts_with(g.as_str())))
        .map(|(i, _)| i)
        .collect();
    if let Some(g) = group.filter(|_| slots.is_empty()) {
        return Err(bad(cmd, format!("no variables in group `{g}`")));
    }
    let descending = boolean(p, "descending").unwrap_or(false);
    rearrange(doc, &slots, |list| {
        list.sort_by(|a, b| {
            let o = natural_cmp(&a.name, &b.name);
            if descending { o.reverse() } else { o }
        });
    });
    ok()
}

fn sort_collections(s: &mut Session, p: &Value) -> Result<Value> {
    let descending = boolean(p, "descending").unwrap_or(false);
    reorder_own_collections(s.doc_mut()?, |own| {
        own.sort_by(|a, b| {
            let o = natural_cmp(&a.name, &b.name);
            if descending { o.reverse() } else { o }
        });
        Ok(())
    })?;
    ok()
}

/// Reorder this file's own collections with `order`, among the slots they hold: copies of library
/// collections keep their places. Nothing changes when `order` fails.
fn reorder_own_collections(doc: &mut Document, order: impl FnOnce(&mut Vec<Collection>) -> Result<()>) -> Result<()> {
    let slots: Vec<usize> =
        (0..doc.variables.collections.len()).filter(|&i| !crate::library::is_remote_collection(doc, &doc.variables.collections[i].id)).collect();
    let mut own: Vec<Collection> = slots.iter().filter_map(|&i| doc.variables.collections.get(i).cloned()).collect();
    order(&mut own)?;
    for (i, c) in slots.into_iter().zip(own) {
        if let Some(slot) = doc.variables.collections.get_mut(i) {
            *slot = c;
        }
    }
    Ok(())
}

fn move_collection(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "variable.moveCollection";
    let doc = s.doc_mut()?;
    // This file's own collection, by exact id first, then by name (a name can look like another
    // collection's id); copies of library collections have no place of their own.
    let own = |doc: &Document, c: &str| {
        let id = doc.variables.collection(c).map(|x| x.id.clone()).ok_or_else(|| bad(cmd, "no such collection"))?;
        if crate::library::is_remote_collection(doc, &id) {
            return Err(bad(cmd, format!("`{c}` is a copy of a library collection, which keeps its place")));
        }
        Ok(id)
    };
    let id = own(doc, &req_string(cmd, p, "collection")?)?;
    let before = match string(p, "before") {
        Some(b) => {
            let b = own(doc, &b)?;
            if b == id {
                return Err(bad(cmd, "`before` can't be the collection moved"));
            }
            Some(b)
        }
        None => None,
    };
    // Only this file's collections change places, as in a sort.
    reorder_own_collections(doc, |own| {
        let from = own.iter().position(|x| x.id == id).ok_or_else(|| bad(cmd, "no such collection"))?;
        let c = own.remove(from);
        let at = before.and_then(|b| own.iter().position(|x| x.id == b)).unwrap_or(own.len());
        own.insert(at, c);
        Ok(())
    })?;
    ok()
}

/// Compare names with each run of digits as a number ("50" < "100" < "950") and letters ignoring
/// case; names equal that way compare as plain text.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    fn digits(it: &mut std::iter::Peekable<std::str::Chars>) -> String {
        std::iter::from_fn(|| it.next_if(char::is_ascii_digit)).collect()
    }
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        let o = match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let (n, m) = (digits(&mut x), digits(&mut y));
                let (n, m) = (n.trim_start_matches('0'), m.trim_start_matches('0'));
                n.len().cmp(&m.len()).then_with(|| n.cmp(m))
            }
            (Some(c), Some(d)) => {
                x.next();
                y.next();
                c.to_lowercase().cmp(d.to_lowercase())
            }
        };
        if o.is_ne() {
            return o;
        }
    }
}

/// The index of collection `c` (id or name).
fn collection_index(doc: &Document, cmd: &str, c: &str) -> Result<usize> {
    doc.variables.collections.iter().position(|x| x.id == c || x.name == c).ok_or_else(|| bad(cmd, "no such collection"))
}

/// Collection `c`'s index and the id of its mode `m` (id or name).
fn mode_of(doc: &Document, cmd: &str, p: &Value) -> Result<(usize, ModeId)> {
    let ci = collection_index(doc, cmd, &req_string(cmd, p, "collection")?)?;
    let m = req_string(cmd, p, "mode")?;
    let mode = doc
        .variables
        .collections
        .get(ci)
        .and_then(|c| c.modes.iter().find(|x| x.id == m || x.name == m))
        .map(|x| x.id.clone())
        .ok_or_else(|| bad(cmd, "no such mode"))?;
    check_modes_editable(doc, cmd, doc.variables.collections.get(ci).map_or("", |c| &c.id))?;
    Ok((ci, mode))
}

fn rename_mode(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "variable.renameMode";
    let name = req_string(cmd, p, "name")?.trim().chars().take(200).collect::<String>();
    if name.is_empty() {
        return Err(bad(cmd, "name can't be empty"));
    }
    let doc = s.doc_mut()?;
    let (ci, mode) = mode_of(doc, cmd, p)?;
    if let Some(m) = doc.variables.collections.get_mut(ci).and_then(|c| c.modes.iter_mut().find(|x| x.id == mode)) {
        m.name = name;
    }
    ok()
}

fn remove_mode(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "variable.removeMode";
    let doc = s.doc_mut()?;
    let (ci, mode) = mode_of(doc, cmd, p)?;
    let coll = doc.variables.collections.get_mut(ci).ok_or_else(|| bad(cmd, "no such collection"))?;
    if coll.modes.len() < 2 {
        return Err(bad(cmd, "a collection keeps at least one mode"));
    }
    coll.modes.retain(|m| m.id != mode);
    let cid = coll.id.clone();
    for v in doc.variables.variables.iter_mut().filter(|v| v.collection == cid) {
        v.values.remove(&mode);
    }
    clear_retired_modes(doc, &cid);
    ok()
}

/// Layers set to a mode collection `cid` no longer has go back to the mode they inherit.
pub(crate) fn clear_retired_modes(doc: &mut Document, cid: &CollectionId) {
    let Some(modes) = doc.variables.collection_by_id(cid).map(|c| c.modes.iter().map(|m| m.id.clone()).collect::<BTreeSet<_>>()) else { return };
    let users: Vec<NodeId> = doc.nodes().filter(|n| n.var_modes.get(cid).is_some_and(|m| !modes.contains(m))).map(|n| n.id).collect();
    for id in users {
        if let Ok(n) = doc.get_mut(id) {
            n.var_modes.remove(cid);
        }
    }
}

fn move_mode(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "variable.moveMode";
    let to = req_index(cmd, p, "to")?;
    let doc = s.doc_mut()?;
    let (ci, mode) = mode_of(doc, cmd, p)?;
    let coll = doc.variables.collections.get_mut(ci).ok_or_else(|| bad(cmd, "no such collection"))?;
    let from = coll.modes.iter().position(|m| m.id == mode).ok_or_else(|| bad(cmd, "no such mode"))?;
    let m = coll.modes.remove(from);
    let at = to.min(coll.modes.len());
    coll.modes.insert(at, m);
    ok()
}

fn rename_collection(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "variable.renameCollection";
    let name = req_string(cmd, p, "name")?.trim().chars().take(200).collect::<String>();
    if name.is_empty() {
        return Err(bad(cmd, "name can't be empty"));
    }
    let doc = s.doc_mut()?;
    let ci = collection_index(doc, cmd, &req_string(cmd, p, "collection")?)?;
    if doc.variables.collections.iter().enumerate().any(|(i, c)| i != ci && c.name == name) {
        return Err(bad(cmd, format!("a collection named `{name}` already exists")));
    }
    if let Some(c) = doc.variables.collections.get_mut(ci) {
        c.name = name;
    }
    ok()
}

fn delete_collection(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "variable.deleteCollection";
    let doc = s.doc_mut()?;
    let ci = collection_index(doc, cmd, &req_string(cmd, p, "collection")?)?;
    let cid = doc.variables.collections.get(ci).map(|c| c.id.clone()).ok_or_else(|| bad(cmd, "no such collection"))?;
    let gone: BTreeSet<VariableId> = doc.variables.variables.iter().filter(|v| v.collection == cid).map(|v| v.id.clone()).collect();
    forget_variables(doc, &gone)?;
    doc.variables.collections.retain(|c| c.id != cid);
    // Layers no longer follow the deleted modes either.
    let users: Vec<NodeId> = doc.nodes().filter(|n| n.var_modes.contains_key(&cid)).map(|n| n.id).collect();
    for id in users {
        doc.get_mut(id)?.var_modes.remove(&cid);
    }
    Ok(json!({"deletedVariables": gone.len()}))
}

fn extend_collection(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "variable.extendCollection";
    let doc = s.doc_mut()?;
    let ci = collection_index(doc, cmd, &req_string(cmd, p, "collection")?)?;
    let parent = doc.variables.collections.get(ci).map(|c| (c.id.clone(), c.name.clone())).ok_or_else(|| bad(cmd, "no such collection"))?;
    Ok(json!({"id": add_extension(doc, parent.0, &parent.1, p)}))
}

/// Add a collection extending `parent` (named `name` from `p`, else "<parent_name> (extended)",
/// made unique) with its modes and inheriting variables; returns its id.
pub(crate) fn add_extension(doc: &mut Document, parent: CollectionId, parent_name: &str, p: &Value) -> CollectionId {
    let base = string(p, "name").map(|n| n.trim().chars().take(200).collect::<String>()).filter(|n| !n.is_empty());
    let name = free_collection_name(doc, &base.unwrap_or_else(|| format!("{parent_name} (extended)")));
    let id = doc.new_collection_id();
    doc.variables.collections.push(Collection { id: id.clone(), name, modes: Vec::new(), extends: Some(parent) });
    sync_extensions(doc);
    id
}

/// Delete variables `gone`: layers bound to them keep the values they show but no longer follow
/// them; a variable aliasing one takes its value and a colour calculation reading one keeps the
/// colour it shows (per mode: what the reader resolves to in that mode, other collections in their
/// default modes).
pub(crate) fn forget_variables(doc: &mut Document, gone: &BTreeSet<VariableId>) -> Result<()> {
    // Every reader is resolved before anything is written, so a reader of a reader resolves
    // through the values as they were.
    let vars = &doc.variables;
    let mut detached: Vec<(VariableId, ModeId, VariableValue)> = Vec::new();
    for v in vars.variables.iter().filter(|v| !gone.contains(&v.id)) {
        for (m, val) in &v.values {
            if !val.references().iter().any(|r| gone.contains(*r)) {
                continue;
            }
            let modes = std::collections::BTreeMap::from([(v.collection.clone(), m.clone())]);
            if let Some(r) = vars.resolve(&v.id, &modes) {
                detached.push((v.id.clone(), m.clone(), r));
            }
        }
    }
    for (vid, m, r) in detached {
        if let Some(slot) = doc.variables.variables.iter_mut().find(|x| x.id == vid) {
            slot.values.insert(m, r);
        }
    }
    doc.variables.variables.retain(|v| !gone.contains(&v.id));
    let users: Vec<NodeId> = doc.nodes().filter(|n| n.bound_variables().any(|v| gone.contains(v))).map(|n| n.id).collect();
    for id in users {
        let n = doc.get_mut(id)?;
        for (field, _) in n.bound.iter().filter(|(_, v)| gone.contains(*v)) {
            super::styles::rebind_paint_alpha(&mut n.fills, &mut n.strokes, field, false);
        }
        n.bound.retain(|_, v| !gone.contains(v));
        // Interactions keep the timing the variables gave them.
        n.map_interaction_variables(|v| (!gone.contains(v)).then(|| v.to_string()));
        // Region paints keep the colours the variables gave them.
        if let figcraft_doc::NodeKind::Vector { network } = &mut n.kind {
            for region in network.regions.iter_mut().filter(|r| r.bound.values().any(|v| gone.contains(v))) {
                super::styles::unbind_region(region, |v| gone.contains(v));
            }
        }
    }
    Ok(())
}

fn reset_override(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "variable.resetOverride";
    let v = req_string(cmd, p, "variable")?;
    let doc = s.doc_mut()?;
    let var = doc.variables.get(&v).cloned().ok_or_else(|| bad(cmd, "no such variable"))?;
    let parent = var.extends.as_deref().and_then(|x| doc.variables.get_by_id(x)).cloned();
    let parent = parent.ok_or_else(|| bad(cmd, "only variables an extended collection inherits have overrides"))?;
    let modes: Vec<ModeId> = match string(p, "mode") {
        Some(m) => {
            let coll = doc.variables.collection_by_id(&var.collection).ok_or_else(|| bad(cmd, "variable has no collection"))?;
            vec![coll.find_mode(&m).ok_or_else(|| bad(cmd, "no such mode"))?.id.clone()]
        }
        None => var.overrides.iter().cloned().collect(),
    };
    validate_reset_overrides(cmd, &doc.variables, &var.id, &modes)?;
    if let Some(slot) = doc.variables.variables.iter_mut().find(|x| x.id == var.id) {
        for m in modes {
            slot.overrides.remove(&m);
            if let Some(val) = parent.values.get(&m) {
                slot.values.insert(m, val.clone());
            }
        }
    }
    ok()
}

/// Propagates values from parent variables to unoverridden inheriting variables across extended
/// collections in extension-depth order (without creating missing variables or touching nodes).
fn sync_inherited_values(vars: &mut Variables) {
    let mut exts: Vec<(Option<usize>, CollectionId)> =
        vars.collections.iter().filter(|c| c.extends.is_some()).map(|c| (extension_depth(vars, c), c.id.clone())).collect();
    exts.sort_by_key(|(depth, _)| depth.unwrap_or(usize::MAX));
    for (depth, cid) in exts {
        let parent = depth.and_then(|_| vars.collection_by_id(&cid)?.extends.as_ref()).and_then(|p| vars.collection_by_id(p)).cloned();
        let Some(parent) = parent else { continue };
        let parents: Vec<Variable> = vars.variables.iter().filter(|v| v.collection == parent.id).cloned().collect();
        let modes: Vec<ModeId> = parent.modes.iter().map(|m| m.id.clone()).collect();
        for v in vars.variables.iter_mut().filter(|v| v.collection == cid) {
            if let Some(Some(p)) = v.extends.as_ref().map(|e| parents.iter().find(|p| p.id == *e)) {
                let own = std::mem::take(&mut v.values);
                v.values = p
                    .values
                    .iter()
                    .map(|(m, x)| (m.clone(), own.get(m).filter(|_| v.overrides.contains(m) && modes.contains(m)).unwrap_or(x).clone()))
                    .collect();
            } else if v.extends.is_none() {
                let first = modes.iter().find_map(|m| v.values.get(m)).or_else(|| v.values.values().next()).cloned();
                v.values.retain(|m, _| modes.contains(m));
                if let Some(f) = first {
                    for m in &modes {
                        v.values.entry(m.clone()).or_insert_with(|| f.clone());
                    }
                }
            }
        }
        if let Some(c) = vars.collections.iter_mut().find(|c| c.id == cid)
            && c.modes != parent.modes
        {
            c.modes = parent.modes.clone();
        }
    }
}

/// All collections that transitively extend `root`.
fn descendant_collections(vars: &Variables, root: &CollectionId) -> BTreeSet<CollectionId> {
    let mut out = BTreeSet::new();
    let mut queue = vec![root.clone()];
    while let Some(cur) = queue.pop() {
        for c in &vars.collections {
            if c.extends.as_ref() == Some(&cur) && out.insert(c.id.clone()) {
                queue.push(c.id.clone());
            }
        }
    }
    out
}

/// Collects `root` and every transitive inheriting descendant whose `mode` is not overridden.
fn affected_by_inheritance(vars: &Variables, root: &VariableId, mode: &ModeId) -> Vec<VariableId> {
    let mut out = vec![root.clone()];
    let mut i = 0;
    while i < out.len() {
        let cur = out[i].clone();
        i += 1;
        for v in &vars.variables {
            if v.extends.as_ref() == Some(&cur) && !v.overrides.contains(mode) && !out.contains(&v.id) {
                out.push(v.id.clone());
            }
        }
    }
    out
}

fn loop_message(val: &VariableValue) -> &'static str {
    match val {
        VariableValue::NumberCalc { .. } => "the number calculation would refer back to itself",
        VariableValue::ColorAlpha { .. } | VariableValue::ColorMix { .. } => "the colour calculation would refer back to itself",
        _ => "the alias would refer back to itself",
    }
}

fn validate_affected(cmd: &str, staged: &Variables, affected: &[VariableId], mode: &ModeId) -> Result<()> {
    // Check reference loops across every affected descendant before evaluating values so an
    // inherited self-loop on a child reports the cycle message rather than a generic resolve error
    // on its parent.
    for aid in affected {
        let Some(v) = staged.get_by_id(aid) else { continue };
        let Some(val) = v.values.get(mode) else { continue };
        if val.references().into_iter().any(|r| r == aid || reaches_back(staged, r, Some(aid))) {
            return Err(bad(cmd, loop_message(val)));
        }
    }
    for aid in affected {
        let Some(v) = staged.get_by_id(aid) else { continue };
        let Some(val) = v.values.get(mode) else { continue };
        check_resolves(cmd, staged, &v.id, &v.collection, mode, val)?;
    }
    Ok(())
}

/// Validates that setting `var_id` in `mode` to `new_val` does not introduce a reference loop or
/// unresolvable calculation once extended collections inherit the new value.
pub(crate) fn validate_set_with_extensions(cmd: &str, vars: &Variables, var_id: &VariableId, mode: &ModeId, new_val: &VariableValue) -> Result<()> {
    let mut staged = vars.clone();
    if let Some(slot) = staged.variables.iter_mut().find(|x| x.id == *var_id) {
        if slot.extends.is_some() {
            slot.overrides.insert(mode.clone());
        }
        slot.values.insert(mode.clone(), new_val.clone());
    }
    sync_inherited_values(&mut staged);
    let affected = affected_by_inheritance(&staged, var_id, mode);
    validate_affected(cmd, &staged, &affected, mode)
}

/// Validates that resetting overrides on `var_id` for `modes` does not introduce a reference loop
/// or unresolvable calculation once inherited values propagate.
fn validate_reset_overrides(cmd: &str, vars: &Variables, var_id: &VariableId, modes: &[ModeId]) -> Result<()> {
    if modes.is_empty() {
        return Ok(());
    }
    let mut staged = vars.clone();
    if let Some(slot) = staged.variables.iter_mut().find(|x| x.id == *var_id) {
        for m in modes {
            slot.overrides.remove(m);
        }
    }
    sync_inherited_values(&mut staged);
    for m in modes {
        let affected = affected_by_inheritance(&staged, var_id, m);
        validate_affected(cmd, &staged, &affected, m)?;
    }
    Ok(())
}

/// Validates that adding a new mode (copied from `from_mode`, if any) to `collection` does not
/// introduce a reference loop or unresolvable calculation once extended collections inherit it.
pub(crate) fn validate_add_mode(cmd: &str, vars: &Variables, collection: &CollectionId, from_mode: Option<&ModeId>) -> Result<()> {
    let descendants = descendant_collections(vars, collection);
    if descendants.is_empty() {
        return Ok(());
    }
    let mut staged = vars.clone();
    let mut new_mode = format!("{collection}/__staged_mode__");
    while staged.collections.iter().any(|c| c.modes.iter().any(|m| m.id == new_mode))
        || staged.variables.iter().any(|v| v.values.contains_key(&new_mode) || v.overrides.contains(&new_mode))
    {
        new_mode.push('_');
    }
    if let Some(c) = staged.collections.iter_mut().find(|c| c.id == *collection) {
        c.modes.push(Mode { id: new_mode.clone(), name: String::new() });
    }
    for v in staged.variables.iter_mut().filter(|v| v.collection == *collection) {
        if let Some(val) = from_mode.and_then(|f| v.values.get(f)).cloned() {
            v.values.insert(new_mode.clone(), val);
        }
    }
    sync_inherited_values(&mut staged);
    let affected: Vec<VariableId> = staged.variables.iter().filter(|v| descendants.contains(&v.collection)).map(|v| v.id.clone()).collect();
    validate_affected(cmd, &staged, &affected, &new_mode)
}

/// Validates that changes `after` made to `before` do not introduce a reference loop or
/// unresolvable calculation once extended collections inherit them.
pub(crate) fn validate_import_extensions(cmd: &str, before: &Variables, after: &Variables) -> Result<()> {
    let mut staged = after.clone();
    sync_inherited_values(&mut staged);
    let mut by_mode: BTreeMap<ModeId, Vec<VariableId>> = BTreeMap::new();
    for v in &staged.variables {
        if staged.collection_by_id(&v.collection).is_none_or(|c| c.extends.is_none()) {
            continue;
        }
        let prev = before.get_by_id(&v.id);
        for (m, val) in &v.values {
            if prev.and_then(|p| p.values.get(m)) != Some(val) {
                by_mode.entry(m.clone()).or_default().push(v.id.clone());
            }
        }
    }
    for (mode, affected) in by_mode {
        validate_affected(cmd, &staged, &affected, &mode)?;
    }
    Ok(())
}

/// Keep extended collections in step with the collections they extend (after extending one or
/// updating library copies): the same modes, one inheriting variable per variable of the parent
/// (named like it, with its values in every mode not overridden) and values in every mode for
/// their own variables. When a parent collection or variable is gone, what extended it becomes a
/// plain collection or variable, keeping its values (so does one in a loop of extensions).
pub fn sync_extensions(doc: &mut Document) {
    // Parents first: an extension of an extended collection follows what its parent just took.
    let mut exts: Vec<(Option<usize>, CollectionId)> =
        doc.variables.collections.iter().filter(|c| c.extends.is_some()).map(|c| (extension_depth(&doc.variables, c), c.id.clone())).collect();
    exts.sort_by_key(|(depth, _)| depth.unwrap_or(usize::MAX));
    for (depth, cid) in exts {
        let parent =
            depth.and_then(|_| doc.variables.collection_by_id(&cid)?.extends.as_ref()).and_then(|p| doc.variables.collection_by_id(p)).cloned();
        let vars = &mut doc.variables.variables;
        let Some(parent) = parent else {
            for v in vars.iter_mut().filter(|v| v.collection == cid) {
                v.extends = None;
                v.overrides.clear();
            }
            if let Some(c) = doc.variables.collections.iter_mut().find(|c| c.id == cid) {
                c.extends = None;
            }
            continue;
        };
        let parents: Vec<Variable> = vars.iter().filter(|v| v.collection == parent.id).cloned().collect();
        let modes: Vec<ModeId> = parent.modes.iter().map(|m| m.id.clone()).collect();
        for v in vars.iter_mut().filter(|v| v.collection == cid) {
            match v.extends.as_ref().map(|e| parents.iter().find(|p| p.id == *e)) {
                Some(Some(p)) => {
                    if v.kind != p.kind {
                        v.kind = p.kind;
                        v.overrides.clear();
                    }
                    v.name.clone_from(&p.name);
                    v.description.clone_from(&p.description);
                    v.scopes.clone_from(&p.scopes);
                    v.overrides.retain(|m| modes.contains(m));
                    let own = std::mem::take(&mut v.values);
                    v.values =
                        p.values.iter().map(|(m, x)| (m.clone(), own.get(m).filter(|_| v.overrides.contains(m)).unwrap_or(x).clone())).collect();
                }
                Some(None) => {
                    v.extends = None;
                    v.overrides.clear();
                }
                None => {}
            }
            // Its own variables (and orphans) keep a value in every mode: new modes start with the
            // default mode's.
            if v.extends.is_none() {
                let first = modes.iter().find_map(|m| v.values.get(m)).or_else(|| v.values.values().next()).cloned();
                v.values.retain(|m, _| modes.contains(m));
                if let Some(f) = first {
                    for m in &modes {
                        v.values.entry(m.clone()).or_insert_with(|| f.clone());
                    }
                }
            }
        }
        let missing: Vec<Variable> =
            parents.into_iter().filter(|p| !vars.iter().any(|v| v.collection == cid && v.extends.as_ref() == Some(&p.id))).collect();
        if let Some(c) = doc.variables.collections.iter_mut().find(|c| c.id == cid)
            && c.modes != parent.modes
        {
            c.modes = parent.modes.clone();
            clear_retired_modes(doc, &cid);
        }
        for p in missing {
            let id = doc.new_variable_id();
            let extends = Some(p.id.clone());
            // The parent's own overrides (it may be an extension too) aren't this one's.
            doc.variables.variables.push(Variable {
                id,
                collection: cid.clone(),
                extends,
                hidden_from_publishing: false,
                overrides: BTreeSet::new(),
                ..p
            });
        }
    }
}

/// How many extensions deep `c` is (1 for one extending a plain collection; a gone parent ends the
/// chain); None in a loop of extensions.
fn extension_depth(vars: &Variables, c: &Collection) -> Option<usize> {
    let mut at = c;
    for depth in 0..=vars.collections.len() {
        let Some(next) = at.extends.as_ref().and_then(|p| vars.collection_by_id(p)) else { return Some(depth) };
        at = next;
    }
    None
}

/// Why a variable can't be read by an alias or a calculation.
enum TargetError {
    Missing,
    Kind(VariableType),
    Loop,
}

/// The id of `target` (the variable a value would read, None when there is none) as something a
/// value may read: it is of `kind` and doesn't lead back to `from` (the variable being set, once it
/// exists).
fn reference_target(
    vars: &Variables,
    target: Option<&Variable>,
    kind: VariableType,
    from: Option<&VariableId>,
) -> std::result::Result<VariableId, TargetError> {
    let t = target.ok_or(TargetError::Missing)?;
    if t.kind != kind {
        return Err(TargetError::Kind(t.kind));
    }
    if reaches_back(vars, &t.id, from) {
        return Err(TargetError::Loop);
    }
    Ok(t.id.clone())
}

/// Check that `var` may alias `target` (id or name): it exists, has the same type and doesn't
/// lead back to `var`. Returns the target's id.
pub fn alias_target(vars: &Variables, var: &Variable, target: &str) -> std::result::Result<VariableId, String> {
    let t = vars.get(target).ok_or_else(|| format!("no variable `{target}` to alias"))?;
    alias_target_by_id(vars, var, &t.id)
}

/// Check an alias whose target is already a stored or remapped id, without matching names.
pub(crate) fn alias_target_by_id(vars: &Variables, var: &Variable, target: &str) -> std::result::Result<VariableId, String> {
    reference_target(vars, vars.get_by_id(target), var.kind, Some(&var.id)).map_err(|e| match e {
        TargetError::Missing => format!("no variable `{target}` to alias"),
        TargetError::Kind(k) => format!("can't alias a {} variable to a {} one", var.kind.id(), k.id()),
        TargetError::Loop => "the alias would refer back to itself".into(),
    })
}

/// Whether what `seed` references (aliases and colour-calculation operands, in every mode) can
/// lead back to `only`. Bounded at 10,000 variables for hand-crafted files with bigger graphs.
fn reaches_back(vars: &Variables, seed: &VariableId, only: Option<&VariableId>) -> bool {
    let Some(only) = only else { return false };
    let mut stack = vec![seed.clone()];
    let mut seen = BTreeSet::new();
    while let Some(cur) = stack.pop() {
        if cur == *only {
            return true;
        }
        if !seen.insert(cur.clone()) || seen.len() > 10_000 {
            continue;
        }
        for v in vars.get_by_id(&cur).map(|x| x.values.values()).into_iter().flatten() {
            stack.extend(v.references().into_iter().cloned());
        }
    }
    false
}

/// `{"alpha": …}` / `{"mix": …}` values: a colour derived from what it reads, checked the moment it
/// is set (unknown operand, non-colour operand, bad parameter, a reference back to the variable
/// being defined). Names bind to ids here, the way aliases bind at the call sites.
pub(crate) fn colour_calc(cmd: &str, vars: &Variables, kind: VariableType, for_id: Option<&VariableId>, v: &Value) -> Result<VariableValue> {
    if kind != VariableType::Color {
        return Err(bad(cmd, "colour calculations only fit colour variables"));
    }
    // One operation per value: a second key beside it (another operation, `alias`, a typo) would
    // otherwise be dropped without a word.
    let obj = v.as_object().filter(|o| o.len() == 1).ok_or_else(|| bad(cmd, "a colour calculation is {alpha: …} or {mix: …} on its own"))?;
    match obj.get("alpha") {
        Some(a) => {
            // Only these two keys: an extra one (a typo beside `opacity`, an option this doesn't take)
            // must not be dropped without a word.
            let a = a
                .as_object()
                .filter(|a| a.keys().all(|k| k == "variable" || k == "opacity"))
                .ok_or_else(|| bad(cmd, "alpha: {variable, opacity}"))?;
            let name = a.get("variable").and_then(Value::as_str).ok_or_else(|| bad(cmd, "alpha needs the variable to fade"))?;
            // Parameters before operands: their errors don't depend on what the operands are.
            let opacity = unit(cmd, a, "opacity")?;
            Ok(VariableValue::ColorAlpha { variable: calc_operand(cmd, vars, for_id, name)?, opacity })
        }
        None => match obj.get("mix") {
            Some(m) => {
                let m = m
                    .as_object()
                    .filter(|m| m.keys().all(|k| matches!(k.as_str(), "from" | "to" | "t")))
                    .ok_or_else(|| bad(cmd, "mix: {from, to, t}"))?;
                let t = unit(cmd, m, "t")?;
                Ok(VariableValue::ColorMix {
                    from: mix_operand(cmd, vars, for_id, m.get("from"))?,
                    to: mix_operand(cmd, vars, for_id, m.get("to"))?,
                    t,
                })
            }
            None => Err(bad(cmd, "not a colour calculation")),
        },
    }
}

/// `{"calc": {"op": "add"|"sub"|"mul"|"div", "args": [operand, operand]}}`: a number derived from
/// two operands (`{variable: name-or-id}` or `{literal: number}`), checked the moment it is set
/// (unknown operand, non-number operand, bad op/args, a reference back to the variable being
/// defined). Names bind to ids here, matching [`colour_calc`].
pub(crate) fn number_calc(cmd: &str, vars: &Variables, kind: VariableType, for_id: Option<&VariableId>, v: &Value) -> Result<VariableValue> {
    if kind != VariableType::Number {
        return Err(bad(cmd, "number calculations only fit number variables"));
    }
    let obj = v.as_object().filter(|o| o.len() == 1).ok_or_else(|| bad(cmd, "a number calculation is {calc: …} on its own"))?;
    let c = obj
        .get("calc")
        .and_then(Value::as_object)
        .filter(|c| c.keys().all(|k| k == "op" || k == "args"))
        .ok_or_else(|| bad(cmd, "calc: {op, args}"))?;
    let op = c.get("op").and_then(Value::as_str).and_then(NumberCalcOp::parse).ok_or_else(|| bad(cmd, "`op` must be add, sub, mul or div"))?;
    let args = c
        .get("args")
        .and_then(Value::as_array)
        .filter(|a| a.len() == 2)
        .ok_or_else(|| bad(cmd, "`args` must be two operands: [{variable: …} or {literal: number}, …]"))?;
    let left = number_operand(cmd, vars, for_id, &args[0])?;
    let right = number_operand(cmd, vars, for_id, &args[1])?;
    Ok(VariableValue::NumberCalc { op, left, right })
}

/// A calculation whose operands all exist can still fail to resolve (a mix of two long alias
/// chains past the 32-variable limit, a divide by zero, or arithmetic overflow): refused when it is
/// set, rather than left showing nothing. It is checked in `mode` with every other collection in
/// its default mode, the modes exports write it in; another mode of a collection it reads, or a
/// later change to what it reads, can still take it past the limit or to zero, as an alias chain
/// can.
pub(crate) fn check_resolves(cmd: &str, vars: &Variables, id: &str, collection: &str, mode: &str, val: &VariableValue) -> Result<()> {
    match val {
        VariableValue::ColorAlpha { .. } | VariableValue::ColorMix { .. } => {
            if vars.flattened_as(id, collection, mode, val).is_none() {
                return Err(bad(cmd, format!("the colour calculation reads more than {} variables", Variables::RESOLVE_LIMIT)));
            }
        }
        VariableValue::NumberCalc { op, right, .. } => {
            if *op == NumberCalcOp::Div && matches!(right, NumberOperand::Literal { literal } if *literal == 0.0) {
                return Err(bad(cmd, "the number calculation divides by zero"));
            }
            if vars.flattened_as(id, collection, mode, val).is_none() {
                if *op == NumberCalcOp::Div
                    && let NumberOperand::Variable { variable } = right
                    && let Some(VariableValue::Number(x)) =
                        vars.resolve(variable, &std::collections::BTreeMap::from([(collection.to_string(), mode.to_string())]))
                    && x == 0.0
                {
                    return Err(bad(cmd, "the number calculation divides by zero"));
                }
                return Err(bad(
                    cmd,
                    format!("the number calculation doesn't resolve to a finite number (or reads more than {} variables)", Variables::RESOLVE_LIMIT),
                ));
            }
        }
        _ => {}
    }
    Ok(())
}

/// A number calculation operand given by name: an existing number variable, never one that leads
/// back to the variable being set. Returns its id.
fn num_calc_operand(cmd: &str, vars: &Variables, for_id: Option<&VariableId>, name: &str) -> Result<VariableId> {
    reference_target(vars, vars.get(name), VariableType::Number, for_id).map_err(|e| match e {
        TargetError::Missing => bad(cmd, format!("no variable `{name}` to calculate from")),
        TargetError::Kind(k) => bad(cmd, format!("number calculations take number variables: `{name}` is a {} one", k.id())),
        TargetError::Loop => bad(cmd, "the number calculation would refer back to itself"),
    })
}

/// A number calculation operand: `{variable: name-or-id}` or `{literal: number}` (strict JSON
/// number, finite; `-0.0` stored as `0.0`).
fn number_operand(cmd: &str, vars: &Variables, for_id: Option<&VariableId>, v: &Value) -> Result<NumberOperand> {
    let shape = || bad(cmd, "calc operands are {variable: …} or {literal: number}");
    let o = v.as_object().filter(|o| o.len() == 1).ok_or_else(shape)?;
    if let Some(var) = o.get("variable") {
        let name = var.as_str().ok_or_else(shape)?;
        return Ok(NumberOperand::Variable { variable: num_calc_operand(cmd, vars, for_id, name)? });
    }
    let x = o.get("literal").ok_or_else(shape)?.as_f64().filter(|x| x.is_finite()).ok_or_else(|| bad(cmd, "calc literal must be a finite number"))?;
    Ok(NumberOperand::Literal { literal: if x == 0.0 { 0.0 } else { x } })
}

/// `obj[key]` as a number from 0 to 1. Strict, unlike `fraction_of` (which reads numbers past 1 as
/// percentages): a mistyped 1.5 is refused instead of being stored as 1.5%. -0.0 is stored as 0.0
/// so saved files read cleanly.
fn unit(cmd: &str, obj: &serde_json::Map<String, Value>, key: &str) -> Result<f32> {
    let x = obj.get(key).and_then(Value::as_f64).filter(|x| (0.0..=1.0).contains(x));
    let x = x.ok_or_else(|| bad(cmd, format!("`{key}` must be a number from 0 to 1")))?;
    Ok(if x == 0.0 { 0.0 } else { x as f32 })
}

/// A calculation operand given by name: an existing colour variable, never one that leads back to
/// the variable being set. Returns its id.
fn calc_operand(cmd: &str, vars: &Variables, for_id: Option<&VariableId>, name: &str) -> Result<VariableId> {
    reference_target(vars, vars.get(name), VariableType::Color, for_id).map_err(|e| match e {
        TargetError::Missing => bad(cmd, format!("no variable `{name}` to calculate from")),
        TargetError::Kind(k) => bad(cmd, format!("colour calculations take colour variables: `{name}` is a {} one", k.id())),
        TargetError::Loop => bad(cmd, "the colour calculation would refer back to itself"),
    })
}

/// A mix operand: `{variable: name-or-id}` or `{literal: colour}` — a bare string is a colour name
/// as easily as a variable name, so the kind is always spelled out.
fn mix_operand(cmd: &str, vars: &Variables, for_id: Option<&VariableId>, v: Option<&Value>) -> Result<ColorOperand> {
    let shape = || bad(cmd, "mix operands are {variable: …} or {literal: colour}");
    let o = v.and_then(Value::as_object).filter(|o| o.len() == 1).ok_or_else(shape)?;
    if let Some(name) = o.get("variable").and_then(Value::as_str) {
        return Ok(ColorOperand::Variable { variable: calc_operand(cmd, vars, for_id, name)? });
    }
    let literal = crate::params::color_of(o.get("literal").ok_or_else(shape)?).ok_or_else(|| bad(cmd, "mix literal must be a colour"))?;
    Ok(ColorOperand::Literal { literal })
}

/// The variable scope of bindable property `field` on `node` (None: any variable of the type fits).
pub fn field_scope(doc: &Document, node: NodeId, field: &str) -> Option<&'static str> {
    Some(match field {
        "width" | "height" | "minWidth" | "maxWidth" | "minHeight" | "maxHeight" => "WIDTH_HEIGHT",
        "gap" | "columnGap" | "rowGap" | "crossGap" | "padding" | "paddingHorizontal" | "paddingVertical" | "paddingTop" | "paddingRight"
        | "paddingBottom" | "paddingLeft" => "GAP",
        "cornerRadius" | "topLeftRadius" | "topRightRadius" | "bottomRightRadius" | "bottomLeftRadius" => "CORNER_RADIUS",
        "opacity" => "OPACITY",
        "strokeWeight" | "strokeTopWeight" | "strokeRightWeight" | "strokeBottomWeight" | "strokeLeftWeight" => "STROKE_FLOAT",
        "fontSize" => "FONT_SIZE",
        "fontWeight" => "FONT_WEIGHT",
        "paragraphSpacing" => "PARAGRAPH_SPACING",
        "paragraphIndent" => "PARAGRAPH_INDENT",
        "lineHeight" => "LINE_HEIGHT",
        "letterSpacing" => "LETTER_SPACING",
        "characters" => "TEXT_CONTENT",
        "fontFamily" => "FONT_FAMILY",
        "fontStyle" => "FONT_STYLE",
        // What shows behind a page's frames is filled like a frame.
        "background" => "FRAME_FILL",
        f => match super::lists::list_binding(f)? {
            (BoundList::Strokes, _, _) => "STROKE_COLOR",
            (BoundList::Effects, _, "color") => "EFFECT_COLOR",
            (BoundList::Effects, _, _) => "EFFECT_FLOAT",
            (BoundList::Fills, _, _) => match doc.node(node).map(|n| &n.kind) {
                Some(NodeKind::Text(_)) => "TEXT_FILL",
                Some(k) if k.is_frame_like() => "FRAME_FILL",
                _ => "SHAPE_FILL",
            },
            // Layout grid fields take any number variable.
            (BoundList::Grids, _, _) => return None,
        },
    })
}

/// The type of variable effect `i` of `node` takes on `field`, as an effect style's does: None when
/// the layer has no effect `i` or that effect has no such field.
fn effect_field(doc: &Document, node: NodeId, i: usize, field: &str) -> Option<VariableType> {
    crate::style_vars::effect_field_type(&doc.node(node)?.effects.get(i)?.kind, field)
}

/// Whether `node` has the field a binding key names. Only effect fields are checked: a layer has
/// `effects/<i>/<field>` when its effect `i` has that field (a drop shadow has no `refraction`),
/// and an `effects…` key naming no effect's field (`effects/x/radius`, `effects/0`) has none.
pub fn has_field(doc: &Document, node: NodeId, field: &str) -> bool {
    // A page's background colour (#2343) is the only field a page binds, and only a page has it.
    let page = doc.node(node).is_some_and(|n| matches!(n.kind, NodeKind::Page { .. }));
    if field == "background" || page {
        return field == "background" && page;
    }
    match super::lists::list_binding(field) {
        Some((BoundList::Effects, i, f)) => effect_field(doc, node, i, f).is_some(),
        _ => field.split('/').next() != Some(BoundList::Effects.prefix()),
    }
}

/// Whether property `field` of `node` takes a variable of type `kind`: the type its scope belongs
/// to (number variables also fill text content), booleans for visibility, numbers for layout grid
/// fields, an effect's field the type its effect takes there; fields without a known type take any.
pub fn field_takes(doc: &Document, node: NodeId, field: &str, kind: VariableType) -> bool {
    if let Some((BoundList::Effects, i, f)) = super::lists::list_binding(field) {
        return effect_field(doc, node, i, f) == Some(kind);
    }
    match (field, field_scope(doc, node, field)) {
        ("visible", _) => kind == VariableType::Boolean,
        (_, Some(scope)) => scope_known(kind, scope),
        (f, None) => !matches!(super::lists::list_binding(f), Some((BoundList::Grids, _, _))) || kind == VariableType::Number,
    }
}
