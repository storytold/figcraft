//! Your own board templates: board objects saved under a name (`board.saveTemplate`), kept with
//! the preferences rather than in the file, so every board offers them. They keep what Copy keeps
//! (each layer with everything in it, the images their paints show, where they were), and
//! `board.template` places one as a paste places a copy: new ids, connectors joined to the copies,
//! one undo step. `board.deleteTemplate` removes one.
//!
//! A template keeps nothing that names something else in its file: an instance of a main that
//! isn't saved with it is detached and a layer bound to a variable keeps the value it showed,
//! unbound, so a file that happens to hold another main or variable under the same id can't change
//! what is placed.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use base64::Engine as _;
use figcraft_doc::{BoardItem, Document, End, ImageData, Node, NodeId, NodeKind};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::board::require;
use crate::cmd::CommandSpec;
use crate::params::{boolean, req_targets, string};
use crate::{Clipboard, EngineError, Result, Session, bad, spec};

/// The longest template name, in characters.
pub const MAX_NAME: usize = 80;

/// The most a template may take, saved (images included).
pub const MAX_BYTES: usize = 2 * 1024 * 1024;

/// The most all your templates may take together, saved: half of what the desktop app reads back
/// as its preferences file, so the other preferences always fit beside them.
pub const MAX_TOTAL_BYTES: usize = 32 * 1024 * 1024;

/// The most layers (counting everything inside them) a template may hold.
pub const MAX_LAYERS: usize = 2000;

const SAVE: &str = "board.saveTemplate";
const DELETE: &str = "board.deleteTemplate";

/// A saved template: the copied layers (each root's transform in page space), their bounds then,
/// and the images their paints show.
#[derive(Serialize, Deserialize)]
struct Stored {
    name: String,
    layers: Vec<(NodeId, Vec<Node>)>,
    bounds: [f64; 4],
    #[serde(default)]
    images: BTreeMap<String, StoredImage>,
}

#[derive(Serialize, Deserialize)]
struct StoredImage {
    /// The encoded image, base64.
    data: String,
    width: u32,
    height: u32,
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "board.saveTemplate",
            "Save as template",
            "{name (1–80 characters, not a built-in template's), ids? (default: the selection), replace? (true: save over your template of that name; otherwise refused)} → {name, layers, kept: preferences|session, warnings?}  the board objects as your own template, kept with the preferences (a headless session doesn't save them: kept: session)",
            false,
            save_cmd
        ),
        spec!(
            "board.deleteTemplate",
            "Delete board template",
            "{name (one of your own templates, or the #n id board.templates lists one without a name under)} → {name}",
            false,
            delete_cmd
        ),
    ]
}

/// Reads the saved templates: anything but an array reads as none, so a settings file edited by
/// hand never costs the other preferences. Entries are kept as they are and read when used.
pub(crate) fn read<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Vec<Value>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Array(a) => a,
        _ => Vec::new(),
    })
}

/// Runs a change to your templates on the list the app keeps now and keeps what it returns, with
/// every other app window's saves waiting meanwhile, so a save is checked against the templates
/// another window saved since this one read them. Its answer is the list kept, or why nothing was.
/// The desktop app sets it ([`Session::template_store`]); without one a session's templates last
/// while it runs.
pub type Store = Arc<dyn Fn(&mut dyn FnMut(Vec<Value>) -> Result<Vec<Value>>) -> Result<Vec<Value>> + Send + Sync>;

/// The names of your own templates, in the order they were saved (entries without one left out).
pub fn names(s: &Session) -> impl Iterator<Item = &str> {
    s.prefs.board_templates.iter().filter_map(entry_name)
}

/// A saved entry's name, when it has one.
fn entry_name(v: &Value) -> Option<&str> {
    v.get("name").and_then(Value::as_str)
}

/// Whether two template names are the same, in any case (in every script, not only English), as
/// Unicode's default case folding matches them: `σ` and `ς` match, and `ß`, `ẞ` and `ss`, while
/// the dotless `ı` stays its own letter, so `kır` and `kir` are two names.
pub fn same_name(a: &str, b: &str) -> bool {
    fold(a) == fold(b)
}

/// `s` trimmed and case-folded: each letter written small, its capitals, then those written small
/// (so `ẞ` becomes `ß`, then `ss`), which matches as Unicode's default case folding does, except
/// for `ı`, the one letter whose capital `I` folds elsewhere.
fn fold(s: &str) -> String {
    let small = |c: char| c.to_lowercase().flat_map(char::to_uppercase).flat_map(char::to_lowercase).collect();
    s.trim().chars().map(|c| if c == 'ı' { c.to_string() } else { small(c) }).collect()
}

/// Whether you have a template called `name` (any case).
pub fn has(s: &Session, name: &str) -> bool {
    index(&s.prefs.board_templates, name).is_some()
}

/// Where the template `id` is in `list`: the one of that name (any case), or the entry without a
/// name `board.templates` lists under that `#n` id ([`nameless_id`]).
fn index(list: &[Value], id: &str) -> Option<usize> {
    list.iter()
        .position(|t| entry_name(t).is_some_and(|n| same_name(n, id)))
        .or_else(|| nameless_at(id).filter(|i| list.get(*i).is_some_and(|t| entry_name(t).is_none())))
}

/// The id `board.templates` lists a saved entry without a name under: `#` and its place in the
/// list, counted from 1. Names of that form are refused, so it names nothing else.
fn nameless_id(i: usize) -> String {
    format!("#{}", i + 1)
}

/// The place `#n` names, when it is one ([`nameless_id`]).
fn nameless_at(id: &str) -> Option<usize> {
    id.trim().strip_prefix('#').filter(|d| !d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))?.parse::<usize>().ok()?.checked_sub(1)
}

/// A saved template with its images decoded, or why it can't be read.
fn parse(v: &Value) -> std::result::Result<(Stored, BTreeMap<String, ImageData>), String> {
    let mut t: Stored = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
    let count: usize = t.layers.iter().map(|(_, n)| n.len()).sum();
    if t.layers.is_empty() || t.layers.iter().any(|(_, n)| n.is_empty()) {
        return Err("it holds no layers".into());
    }
    if !whole(&t.layers) {
        return Err("its layers don't fit together".into());
    }
    if count > MAX_LAYERS {
        return Err(format!("it holds more than {MAX_LAYERS} layers"));
    }
    let [x0, y0, x1, y1] = t.bounds;
    if !(t.bounds.iter().all(|v| v.is_finite()) && x1 >= x0 && y1 >= y0) {
        return Err("its bounds aren't numbers".into());
    }
    let images = std::mem::take(&mut t.images)
        .into_iter()
        .map(|(k, im)| match base64::engine::general_purpose::STANDARD.decode(im.data) {
            Ok(bytes) => Ok((k, ImageData::new(Arc::new(bytes), im.width, im.height))),
            Err(_) => Err(format!("its image {k} is damaged")),
        })
        .collect::<std::result::Result<_, String>>()?;
    Ok((t, images))
}

/// Whether `layers` are whole layers as Copy keeps them, as a paste needs them: each led by its
/// root, no layer twice in the template, and every one inside its root reached once, down the
/// children each lists, from the layer it names as its parent, which is one that may hold layers.
fn whole(layers: &[(NodeId, Vec<Node>)]) -> bool {
    let mut seen = BTreeSet::new();
    layers.iter().all(|(root, nodes)| {
        let by_id: BTreeMap<NodeId, &Node> = nodes.iter().map(|n| (n.id, n)).collect();
        if by_id.len() != nodes.len() || nodes.first().map(|n| n.id) != Some(*root) || !by_id.keys().all(|i| seen.insert(*i)) {
            return false;
        }
        let mut reached = BTreeSet::from([*root]);
        let mut stack: Vec<&Node> = nodes.first().into_iter().collect();
        while let Some(n) = stack.pop() {
            if !n.children.is_empty() && !n.kind.is_container() {
                return false;
            }
            for c in &n.children {
                match by_id.get(c) {
                    Some(child) if child.parent == Some(n.id) && reached.insert(*c) => stack.push(child),
                    _ => return false,
                }
            }
        }
        reached.len() == nodes.len()
    })
}

/// `board.templates`' entries for your own templates: name, size, and a warning for one that
/// can't be read (which can still be deleted).
pub fn list(s: &Session) -> Vec<Value> {
    s.prefs
        .board_templates
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let name = entry_name(v).map_or_else(|| nameless_id(i), str::to_string);
            match parse(v) {
                Ok((t, _)) => {
                    let [x0, y0, x1, y1] = t.bounds;
                    json!({"id": name, "name": name, "builtIn": false, "width": x1 - x0, "height": y1 - y0})
                }
                Err(e) => json!({"id": name, "name": name, "builtIn": false, "warning": format!("can't be read ({e}): it is skipped")}),
            }
        })
        .collect()
}

/// Whether this session's templates are kept from one run to the next ([`Store`]): the desktop app
/// keeps them; the browser, the CLI and the headless MCP server don't.
fn kept(s: &Session) -> &'static str {
    if s.template_store.is_some() { "preferences" } else { "session" }
}

/// Applies `change` to your templates as the app keeps them now ([`Store`]) or, where nothing keeps
/// them, as this session has them; this session then has what was kept.
fn change(s: &mut Session, mut change: impl FnMut(Vec<Value>) -> Result<Vec<Value>>) -> Result<()> {
    s.prefs.board_templates = match s.template_store.clone() {
        Some(store) => store(&mut change)?,
        None => change(s.prefs.board_templates.clone())?,
    };
    s.prefs_unsaved = true;
    Ok(())
}

/// A preview of your template `name`: a board with it at the page's origin and nothing else.
pub fn preview(s: &Session, name: &str) -> Result<figcraft_doc::Document> {
    let mut p = Session::new();
    p.prefs.board_templates = index(&s.prefs.board_templates, name).and_then(|i| s.prefs.board_templates.get(i)).cloned().into_iter().collect();
    p.execute("file.newBoard", &json!({"name": name}))?;
    p.execute("board.template", &json!({"name": name, "x": 0, "y": 0}))?;
    let ds = p.docs.pop().ok_or(EngineError::NoDocument)?;
    Ok(Arc::try_unwrap(ds.doc).unwrap_or_else(|d| (*d).clone()))
}

/// Place your template `name` with its top-left at the page point `origin(size)` gives, as a
/// paste places a copy; `None` when you have none of that name.
pub(crate) fn place(
    s: &mut Session,
    cmd: &str,
    name: &str,
    origin: impl FnOnce(&Session, (f64, f64)) -> Result<(f64, f64)>,
) -> Result<Option<Value>> {
    let Some(i) = index(&s.prefs.board_templates, name) else { return Ok(None) };
    let (t, images) = parse(&s.prefs.board_templates[i])
        .map_err(|e| bad(cmd, format!("your template “{name}” can't be read ({e}): delete it with board.deleteTemplate")))?;
    let [x0, y0, x1, y1] = t.bounds;
    let at = origin(s, (x1 - x0, y1 - y0))?;
    let mut layers = t.layers;
    isolate(&mut layers);
    // A connector's free end is a point on the page: it moves with the copy.
    let (dx, dy) = (at.0 - x0, at.1 - y0);
    for n in layers.iter_mut().flat_map(|(_, n)| n) {
        if let Some(BoardItem::Connector(c)) = &mut n.board {
            for end in [&mut c.from, &mut c.to] {
                if let End::Point { x, y } = end {
                    (*x, *y) = (*x + dx, *y + dy);
                }
            }
        }
    }
    // Pasted from no open file (no file has this id): copies, joined among themselves.
    let clip =
        Clipboard { nodes: layers, images, bounds: Some(figcraft_geom::Rect::new(x0, y0, x1, y1)), source_doc: u64::MAX, ..Default::default() };
    let kept = std::mem::replace(&mut s.clipboard, clip);
    let placed = s.page().and_then(|page| crate::cmd::edit::paste_into(s, page, Some(at)));
    s.clipboard = kept;
    let ids = placed?;
    s.set_selection(ids.clone());
    Ok(Some(json!({"name": t.name, "ids": ids})))
}

/// Saved layers (`layers`, each with everything in it) that name nothing outside them: an
/// instance of a main not in the same saved layer becomes a frame (a paste joins an instance to a
/// copied main only within one layer) and variable bindings go, each layer keeping the values it
/// shows. A guard for a template saved without [`isolated`]'s care.
fn isolate(layers: &mut [(NodeId, Vec<Node>)]) {
    for (_, nodes) in layers.iter_mut() {
        let ids: BTreeSet<NodeId> = nodes.iter().map(|n| n.id).collect();
        for n in nodes.iter_mut() {
            n.bound.retain(|k, _| k.starts_with(crate::components::PROP_BINDING));
            if matches!(n.kind, NodeKind::Instance { component, .. } if !ids.contains(&component)) {
                n.kind = NodeKind::Frame;
                n.source = None;
                n.overrides.clear();
            }
        }
    }
}

/// `doc` with the layers `layers` (and everything in them) made to name nothing outside them, as
/// Detach instance would leave them: each instance of a main that isn't in the same saved layer
/// is detached (the outermost instance holding it, so the ones inside follow), since a paste joins
/// an instance to a copied main only within one layer, and their variable bindings go, the values
/// they show staying. `None` when there is nothing to change.
fn isolated(doc: &Document, layers: &[NodeId]) -> Result<Option<Document>> {
    let saved = |doc: &Document| -> BTreeSet<NodeId> { layers.iter().flat_map(|i| doc.subtree(*i)).collect() };
    let outside = |doc: &Document, ids: &BTreeSet<NodeId>| -> Vec<NodeId> {
        let instance = |i: &NodeId| doc.node(*i).is_some_and(|n| matches!(n.kind, NodeKind::Instance { .. }));
        // The saved layer `i` is in: its outermost ancestor (or itself) among those saved.
        let home = |i: NodeId| doc.ancestors(i).into_iter().rfind(|a| layers.contains(a)).unwrap_or(i);
        let stray = ids.iter().filter(|i| {
            doc.node(**i)
                .is_some_and(|n| matches!(n.kind, NodeKind::Instance { component, .. } if !ids.contains(&component) || home(component) != home(**i)))
        });
        // The outermost instance that holds it, saved or not (a nested instance is detached only
        // after the instance it is in; this is the scratch copy, so what is saved stays the same).
        let tops: BTreeSet<NodeId> = stray.map(|i| doc.ancestors(*i).into_iter().rfind(instance).unwrap_or(*i)).collect();
        tops.into_iter().collect()
    };
    let bound = |doc: &Document, ids: &BTreeSet<NodeId>| {
        ids.iter().any(|i| doc.node(*i).is_some_and(|n| n.bound.keys().any(|k| !k.starts_with(crate::components::PROP_BINDING))))
    };
    let ids = saved(doc);
    if outside(doc, &ids).is_empty() && !bound(doc, &ids) {
        return Ok(None);
    }
    let mut scratch = Session::new();
    scratch.docs = vec![crate::DocState::new(doc.clone(), None)];
    scratch.active = 0;
    // Each round detaches the outermost ones; the instances inside them are then their own. Every
    // round detaches at least one instance, so there are never more rounds than layers.
    for _ in 0..=doc.nodes().count() {
        let ids = saved(scratch.doc()?);
        let detach = outside(scratch.doc()?, &ids);
        if detach.is_empty() {
            break;
        }
        scratch.execute("component.detach", &json!({"ids": detach}))?;
    }
    let ids = saved(scratch.doc()?);
    let doc = scratch.doc_mut()?;
    for i in ids {
        if let Some(n) = doc.node_mut(i).filter(|n| !n.bound.is_empty()) {
            n.bound.retain(|k, _| k.starts_with(crate::components::PROP_BINDING));
        }
    }
    let ds = scratch.docs.pop().ok_or(EngineError::NoDocument)?;
    Ok(Some(Arc::try_unwrap(ds.doc).unwrap_or_else(|d| (*d).clone())))
}

/// A template name from `p`: trimmed, not empty, at most [`MAX_NAME`] characters and not a
/// built-in template's.
fn valid_name(cmd: &str, p: &Value) -> Result<String> {
    let name = string(p, "name").map(|n| n.trim().to_string()).unwrap_or_default();
    if name.is_empty() {
        return Err(bad(cmd, "`name` is the template's name"));
    }
    if name.chars().count() > MAX_NAME {
        return Err(bad(cmd, format!("a template's name is at most {MAX_NAME} characters")));
    }
    if crate::board_templates::find(&name).is_some() {
        return Err(bad(cmd, format!("“{name}” is a built-in template's name: choose another")));
    }
    if nameless_at(&name).is_some() {
        return Err(bad(cmd, format!("“{name}” is how a template without a name is listed: choose another")));
    }
    Ok(name)
}

fn save_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    require(s, SAVE)?;
    let name = valid_name(SAVE, p)?;
    let replace = boolean(p, "replace") == Some(true);
    let ids = req_targets(SAVE, s, p)?;
    let doc = s.doc()?;
    let layers: Vec<NodeId> = ids.into_iter().filter(|i| doc.node(*i).is_some_and(|n| !n.is_page())).collect();
    if layers.is_empty() {
        return Err(EngineError::Disabled(SAVE.into(), "select the board objects to save".into()));
    }
    let scratch = isolated(doc, &layers)?;
    let doc = scratch.as_ref().unwrap_or(doc);
    // Base64 takes 4 bytes for every 3: refused from the declared sizes, before any image is read.
    let keys = image_keys(doc, &layers);
    let image_bytes: u64 = keys.iter().filter_map(|k| doc.images.get(*k)).map(|d| d.byte_len().div_ceil(3) * 4).sum();
    if image_bytes > MAX_BYTES as u64 {
        return Err(too_big(usize::try_from(image_bytes).unwrap_or(usize::MAX)));
    }
    let (nodes, images, bounds) = crate::cmd::edit::copied(doc, &layers);
    let count: usize = nodes.iter().map(|(_, n)| n.len()).sum();
    if count > MAX_LAYERS {
        return Err(bad(SAVE, format!("a template holds at most {MAX_LAYERS} layers; these are {count}")));
    }
    let b = bounds.ok_or_else(|| bad(SAVE, "the selection has no size to place"))?;
    // An image the file doesn't have is missing from the original too: said, not hidden.
    let mut warnings: Vec<String> =
        keys.iter().filter(|k| !doc.images.contains_key(**k)).map(|k| format!("an image ({k}) isn't in the file and is left out")).collect();
    let images = images
        .into_iter()
        .filter_map(|(k, d)| match d.bytes() {
            Some(bytes) => {
                Some((k, StoredImage { data: base64::engine::general_purpose::STANDARD.encode(bytes.as_slice()), width: d.width, height: d.height }))
            }
            None => {
                warnings.push(format!("an image ({k}) couldn't be read and is left out"));
                None
            }
        })
        .collect();
    let stored = Stored { name: name.clone(), layers: nodes, bounds: [b.x0, b.y0, b.x1, b.y1], images };
    let v = serde_json::to_value(&stored).map_err(|e| EngineError::Other(e.to_string()))?;
    let size = serde_json::to_vec(&v).map_or(usize::MAX, |b| b.len());
    if size > MAX_BYTES {
        return Err(too_big(size));
    }
    // Checked against the templates kept now: another app window may have saved one since.
    let mut kept_now = None;
    let saved = change(s, |mut list| {
        let held = index(&list, &name);
        if held.is_some() && !replace {
            kept_now = Some(list);
            return Err(bad(SAVE, format!("you have a template called “{name}”: pass `replace: true` to save over it")));
        }
        let others = list
            .iter()
            .enumerate()
            .filter(|(i, _)| Some(*i) != held)
            .map(|(_, t)| serde_json::to_vec(t).map_or(usize::MAX, |b| b.len()))
            .fold(0, usize::saturating_add);
        if others.saturating_add(size) > MAX_TOTAL_BYTES {
            return Err(bad(SAVE, format!("your templates take at most {} MB together: delete some to save this one", MAX_TOTAL_BYTES >> 20)));
        }
        match held {
            Some(i) => list[i] = v.clone(),
            None => list.push(v.clone()),
        }
        Ok(list)
    });
    // Refused for a name saved elsewhere since: this session now has it, so it can ask to replace it.
    if let Some(list) = kept_now {
        s.prefs.board_templates = list;
    }
    saved?;
    let mut out = json!({"name": name, "layers": count, "kept": kept(s)});
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(out)
}

/// The image keys the paints in `layers` (and everything inside them) show.
fn image_keys<'a>(doc: &'a Document, layers: &[NodeId]) -> BTreeSet<&'a str> {
    layers
        .iter()
        .flat_map(|i| doc.subtree(*i))
        .filter_map(|x| doc.node(x))
        .flat_map(|n| n.fills.iter().chain(&n.strokes))
        .filter_map(|p| match &p.kind {
            figcraft_color::PaintKind::Image(img) => Some(img.image.as_str()),
            _ => None,
        })
        .collect()
}

fn too_big(size: usize) -> EngineError {
    bad(SAVE, format!("a template takes at most 2 MB saved; this one takes {:.1} MB (images count)", size as f64 / 1_048_576.0))
}

fn delete_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let name = string(p, "name").unwrap_or_default();
    // Found as this session lists it: a template without a name by the id it is listed under.
    let i = index(&s.prefs.board_templates, &name).ok_or_else(|| bad(DELETE, format!("you have no template called “{}”", name.trim())))?;
    let gone = s.prefs.board_templates[i].clone();
    let id = entry_name(&gone).map_or_else(|| nameless_id(i), str::to_string);
    // Removed from the templates kept now, where it may sit elsewhere: by its name, or as it is.
    change(s, |mut list| {
        if let Some(j) = entry_name(&gone).map_or_else(|| list.iter().position(|t| *t == gone), |n| index(&list, n)) {
            list.remove(j);
        }
        Ok(list)
    })?;
    Ok(json!({"name": id}))
}
