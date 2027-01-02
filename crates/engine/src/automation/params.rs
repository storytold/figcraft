//! Parameter parsing helpers shared by commands (lenient: agents send numbers as strings, ids as
//! "12" or "0:12", colours as hex or CSS).

use figcraft_color::{BlendMode, Color, Paint};
use figcraft_doc::NodeId;
pub use figcraft_params::{color_of, f64_of, id_of, normalize_paint};
use serde_json::Value;

use crate::{EngineError, Result, Session, bad};

pub fn get<'a>(p: &'a Value, key: &str) -> Option<&'a Value> {
    p.get(key).filter(|v| !v.is_null())
}

/// A 0-1 fraction: a `%` suffix or a number above 1 is a percentage ("1%" is 0.01, 50 is 0.5).
pub fn fraction_of(v: &Value) -> Option<f64> {
    let f = f64_of(v)?;
    let percent = v.as_str().is_some_and(|s| s.trim().ends_with('%'));
    Some(if percent || f > 1.0 { f / 100.0 } else { f })
}

pub fn num(p: &Value, key: &str) -> Option<f64> {
    get(p, key).and_then(f64_of)
}

pub fn num_or(p: &Value, key: &str, d: f64) -> f64 {
    num(p, key).unwrap_or(d)
}

pub fn req_num(cmd: &str, p: &Value, key: &str) -> Result<f64> {
    num(p, key).ok_or_else(|| bad(cmd, format!("`{key}` must be a number")))
}

/// A list index from params: a whole number, never negative (no casting -1 to 0).
pub fn req_index(cmd: &str, p: &Value, key: &str) -> Result<usize> {
    let k = req_num(cmd, p, key)?;
    if !(0.0..1e9).contains(&k) || k.fract() != 0.0 {
        return Err(bad(cmd, format!("`{key}` out of range")));
    }
    Ok(k as usize)
}

pub fn string(p: &Value, key: &str) -> Option<String> {
    match get(p, key)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

pub fn req_string(cmd: &str, p: &Value, key: &str) -> Result<String> {
    string(p, key).ok_or_else(|| bad(cmd, format!("`{key}` must be a string")))
}

pub fn boolean(p: &Value, key: &str) -> Option<bool> {
    bool_of(get(p, key)?)
}

/// A lenient boolean: `true`, `1`, `"yes"`, `"on"`…
pub fn bool_of(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => n.as_f64().map(|f| f != 0.0),
        Value::String(s) => match s.to_ascii_lowercase().as_str() {
            "true" | "yes" | "on" | "1" => Some(true),
            "false" | "no" | "off" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

pub fn id(p: &Value, key: &str) -> Option<NodeId> {
    get(p, key).and_then(id_of)
}

pub fn req_id(cmd: &str, p: &Value, key: &str) -> Result<NodeId> {
    match get(p, key) {
        Some(v) => id_of(v).ok_or_else(|| not_an_id(cmd, format!("`{key}` must be a node id"), v)),
        None => Err(bad(cmd, format!("`{key}` must be a node id"))),
    }
}

/// A string that looks like a guessed reference to an earlier step (`"$0"`, `"$prev"`).
fn is_guessed_ref(v: &Value) -> bool {
    matches!(v, Value::String(s) if s.starts_with('$'))
}

pub(crate) const REF_HINT: &str = ". To use an earlier step's result, name that step with \"as\": \"name\" and pass";

/// Whether a layer id nested in `v` (an action's `dest`, a paint slot's `id`) is a guessed
/// reference. The depth is bounded by the JSON parser's.
fn has_guessed_ref(v: &Value) -> bool {
    match v {
        Value::Array(a) => a.iter().any(has_guessed_ref),
        Value::Object(o) => o.iter().any(|(k, v)| (matches!(k.as_str(), "id" | "dest") && is_guessed_ref(v)) || has_guessed_ref(v)),
        _ => false,
    }
}

/// Params that hold a layer id, except where [`names_something_else`].
const ID_KEYS: [&str; 8] = ["id", "parent", "layer", "frame", "page", "within", "mobile", "tablet"];
/// The same for lists of layer ids.
const ID_LIST_KEYS: [&str; 4] = ["ids", "targets", "marked", "closeGaps"];

/// Commands whose `key` is not a layer id: a comment's, a library's, a category's name (which may
/// well start with `$`), or `selection.*`'s paint slots.
fn names_something_else(cmd: &str, key: &str) -> bool {
    let is = |prefixes: &[&str]| prefixes.iter().any(|p| cmd.starts_with(p));
    // Their `id` is a layer's, unlike the rest of `collab.*` and `library.*`.
    if matches!(cmd, "collab.embedCode" | "library.applyStyle" | "library.bindVariable" | "library.setVariableMode") {
        return false;
    }
    match key {
        "id" => is(&[
            "annotation.editCategory",
            "annotation.removeCategory",
            "branch.",
            "collab.",
            "comment.",
            "library.",
            "motion.audio",
            "motion.clipDelete",
            "motion.clipUpdate",
            "plugin.",
            "pref.",
            "template.",
            "version.",
            "window.",
        ]),
        "ids" => {
            is(&["comment.", "design.configure", "library.acceptUpdates", "library.publish", "variable.copy", "variable.export", "variable.move"])
        }
        "targets" => is(&["selection."]),
        _ => false,
    }
}

/// Params of some commands that hold a layer id (or a list of them) under another name.
fn other_id_keys(cmd: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match cmd {
        "style.create" | "style.update" => (&["from"], &[]),
        "text.onPath" => (&["text", "path"], &[]),
        "measure.distances" => (&["to"], &[]),
        "comment.add" | "comment.move" => (&["anchor"], &[]),
        "arrange.spacing" => (&[], &["between"]),
        _ if cmd.starts_with("proto.") => (&["start", "dest"], &[]),
        _ if cmd.starts_with("component.") => (&[], &["preferred"]),
        _ if cmd.starts_with("library.") => (&[], &["pages"]),
        _ => (&[], &[]),
    }
}

/// Refuse a guessed reference in `v`, where one layer id belongs.
pub(crate) fn refuse_guessed_ref(cmd: &str, key: &str, v: &Value) -> Result<()> {
    if is_guessed_ref(v) { Err(not_an_id(cmd, format!("`{key}` must be a node id"), v)) } else { Ok(()) }
}

/// Refuse a guessed reference in an id param before the command runs: many commands take an id
/// they can't read as left out, and would act on the selection or the page instead.
pub(crate) fn refuse_guessed_refs(cmd: &str, p: &Value) -> Result<()> {
    let (more, more_lists) = other_id_keys(cmd);
    let ours = |key: &&str| !names_something_else(cmd, key);
    for key in ID_KEYS.iter().copied().filter(ours).chain(more.iter().copied()) {
        if let Some(v) = get(p, key) {
            refuse_guessed_ref(cmd, key, v)?;
        }
    }
    for key in ID_LIST_KEYS.iter().copied().filter(ours).chain(more_lists.iter().copied()) {
        match get(p, key) {
            Some(Value::Array(a)) => {
                if let Some(v) = a.iter().find(|v| is_guessed_ref(v)) {
                    return Err(not_an_id(cmd, format!("`{key}`: every entry must be a node id"), v));
                }
            }
            Some(v) if is_guessed_ref(v) => {
                return Err(bad(cmd, format!("`{key}` must be an array (got {}){REF_HINT} [{{\"$ref\": \"name\"}}]", shown(v))));
            }
            _ => {}
        }
    }
    Ok(())
}

/// The error for `v` where one layer id belongs: `what` is wrong, the value, and for a guessed
/// reference how a step really uses an earlier result.
pub(crate) fn not_an_id(cmd: &str, what: impl std::fmt::Display, v: &Value) -> EngineError {
    let hint = if is_guessed_ref(v) { format!("{REF_HINT} {{\"$ref\": \"name\"}}") } else { String::new() };
    bad(cmd, format!("{what} (got {}){hint}", shown(v)))
}

/// The offending value for an error message, cut to a few dozen characters so a huge param
/// doesn't end up in the error whole.
pub(crate) fn shown(v: &Value) -> String {
    const MAX: usize = 40;
    let text = v.to_string();
    match text.char_indices().nth(MAX) {
        Some((cut, _)) => format!("{}…", &text[..cut]),
        None => text,
    }
}

/// `key` when it is there: a layer id, or an error naming it. Missing and `null` mean "none", so a
/// command can tell "no parent given" (use the page) from "a parent was given that isn't an id" —
/// which is a mistake, not the default. Without this, `{"$step": 0}` reaching a param that isn't
/// resolved yet silently becomes "no parent" and the layer lands on the page.
pub fn opt_id(cmd: &str, p: &Value, key: &str) -> Result<Option<NodeId>> {
    match get(p, key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => id_of(v).map(Some).ok_or_else(|| not_an_id(cmd, format!("`{key}` must be a node id"), v)),
    }
}

/// `key` when it is there: a whole, non-negative number, or an error. Missing means "none".
pub fn opt_index(cmd: &str, p: &Value, key: &str) -> Result<Option<usize>> {
    match get(p, key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => req_index(cmd, p, key).map(Some),
    }
}

/// `ids` (array), `id` (single), or the current selection.
pub fn targets(s: &Session, p: &Value) -> Vec<NodeId> {
    if let Some(Value::Array(a)) = get(p, "ids") {
        return a.iter().filter_map(id_of).collect();
    }
    if let Some(i) = id(p, "id") {
        return vec![i];
    }
    s.selection()
}

/// Like [`targets`] but an unparseable `ids` entry, an unparseable `id`, or an empty result is an
/// error: naming something that isn't a layer is a mistake, not an empty selection. An explicit
/// `null` says the same as leaving the key out.
pub fn req_targets(cmd: &str, s: &Session, p: &Value) -> Result<Vec<NodeId>> {
    match get(p, "ids") {
        Some(Value::Array(a)) => {
            if let Some(v) = a.iter().find(|v| id_of(v).is_none()) {
                return Err(bad(cmd, format!("`ids`: every entry must be a node id (got {})", shown(v))));
            }
        }
        Some(Value::Null) | None => {
            if let Some(v) = get(p, "id").filter(|v| !v.is_null())
                && id_of(v).is_none()
            {
                return Err(bad(cmd, format!("`id` must be a node id (got {})", shown(v))));
            }
        }
        Some(v) => return Err(bad(cmd, format!("`ids` must be an array (got {})", shown(v)))),
    }
    let t = targets(s, p);
    if t.is_empty() {
        return Err(EngineError::nothing_selected(cmd));
    }
    if let Ok(doc) = s.doc() {
        for i in &t {
            if !doc.contains(*i) {
                return Err(EngineError::NoNode(*i));
            }
        }
    }
    Ok(t)
}

pub fn color(p: &Value, key: &str) -> Option<Color> {
    get(p, key).and_then(color_of)
}

/// A paint from JSON: a colour string/object (solid), a full paint object or its shorthand
/// ([`normalize_paint`]).
pub fn paint_of(v: &Value) -> Option<Paint> {
    if let Some(c) = color_of(v) {
        return Some(Paint::solid(c));
    }
    let mut v = v.clone();
    normalize_paint(&mut v);
    let mut p: Paint = serde_json::from_value(v).ok()?;
    p.opacity = if p.opacity.is_finite() { p.opacity.clamp(0.0, 1.0) } else { 1.0 };
    Some(p)
}

pub fn paints_of(v: &Value) -> Option<Vec<Paint>> {
    match v {
        Value::Array(a) => a.iter().map(paint_of).collect(),
        other => paint_of(other).map(|p| vec![p]),
    }
}

pub fn blend(p: &Value, key: &str) -> Option<BlendMode> {
    string(p, key).and_then(|s| BlendMode::from_name(&s))
}

/// Serde-deserialize `key` leniently into `T`.
pub fn parse<T: serde::de::DeserializeOwned>(cmd: &str, p: &Value, key: &str) -> Result<Option<T>> {
    match get(p, key) {
        None => Ok(None),
        Some(v) => serde_json::from_value(v.clone()).map(Some).map_err(|e| {
            // Only once it failed: an action's `dest` may be a frame's name, `$` and all.
            let hint = if has_guessed_ref(v) { format!("{REF_HINT} {{\"$ref\": \"name\"}}") } else { String::new() };
            bad(cmd, format!("`{key}`: {e}{hint}"))
        }),
    }
}
