//! Stickers: small pictures drawn for FigCraft ([`Sticker`]), placed as a frame holding their parts
//! (vectors that scale with it), larger than a stamp, resized and turned like any layer; and the
//! stickers of the file's enabled libraries ([`sticker_libraries`]), placed as instances of their
//! components. Like a stamp, a sticker sticks to the object it lands on and moves with it
//! ([`super::settle_stamps`]). The stickers placed last are kept with the preferences
//! ([`crate::Prefs::sticker_recents`]).

use std::sync::Arc;

use figcraft_doc::{LibraryLink, NodeId, PublishedLibrary, STICKER_SIZE, Sticker};
use serde::{Deserialize, Serialize};

use super::code::coord;
use super::items::{add, soft_shadow};
use super::{
    BoardItem, Constraints, EngineError, HConstraint, NodeKind, Paint, Result, Session, VConstraint, Value, VectorNetwork, author, bad, get, id_of,
    json, require,
};
use crate::cmd::CommandSpec;
use crate::spec;

/// How many stickers the Recents row keeps.
pub const MAX_RECENT_STICKERS: usize = 8;

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "board.sticker",
            "Sticker",
            "{name (a sticker id from board.stickers, or its name) | component (a library sticker from board.stickers: its component id, or its name), library? (the component's library: id, name or path; needed only when two enabled libraries have it), x?, y? (its centre on the page; default the middle of the view)} → {id, name} (a library sticker: {id, name, component, library})  a built-in sticker is a picture 100 across; a library sticker is an instance of its component, at the component's size, counted as an insertion in the library's usage. Either sticks to the object it lands on and moves with it, as a stamp does; it resizes and turns like any layer, and goes first in the stickers used last (board.stickers {recents})",
            true,
            sticker_cmd
        ),
        spec!(
            "board.stickers",
            "List stickers",
            "{query? (only the stickers whose name holds it, any case), recents? (true: the stickers used last instead, newest first, those that can still be placed)} → [{id, name}] for the built-in stickers, then [{component, name, library, libraryName}] for each enabled library's stickers (what its file marked with library.setStickers: every published component of a sticker library, else those from its pages marked for stickers)",
            false,
            stickers_cmd
        ),
    ]
}

/// A sticker as the Stamp tool and the Recents row keep it: a built-in one, or a component of an
/// enabled library (the library's id and the component's id in the library).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum StickerRef {
    Builtin { sticker: Sticker },
    Library { library: String, component: NodeId },
}

impl From<Sticker> for StickerRef {
    fn from(sticker: Sticker) -> Self {
        StickerRef::Builtin { sticker }
    }
}

/// A sticker of an enabled library: its component's id in the library, and its name.
#[derive(Clone, Debug, PartialEq)]
pub struct LibrarySticker {
    pub component: NodeId,
    pub name: String,
}

/// An enabled library's stickers.
#[derive(Clone, Debug)]
pub struct StickerLibrary {
    pub id: String,
    pub name: String,
    pub library: Arc<PublishedLibrary>,
    pub stickers: Vec<LibrarySticker>,
}

/// Whether a sticker named `name` shows for search `query`: its name holds it, in any case (an
/// empty query shows every sticker).
pub fn sticker_matches(name: &str, query: &str) -> bool {
    let q = query.trim();
    q.is_empty() || name.to_lowercase().contains(&q.to_lowercase())
}

/// The stickers library `lib` offers, as its file marked them (`library.setStickers`): every
/// published component of a sticker library, else the published components from its pages marked
/// for stickers.
pub fn library_stickers(lib: &PublishedLibrary) -> Vec<LibrarySticker> {
    let marks = &lib.doc.libraries.stickers;
    lib.manifest
        .components
        .iter()
        .filter(|a| a.published && marks.offers(a.id))
        .map(|a| LibrarySticker { component: a.id, name: a.name.clone() })
        .collect()
}

/// The active file's enabled libraries that have stickers (only library `only` when given, by its
/// id), with all their stickers, in the order the file enabled them. Libraries that can't be read
/// now are left out. With `fetch`, a library is read (a team library not fetched yet is asked for,
/// when you added or checked it: [`Session::library_allowed`]); without it only the libraries
/// already read are looked at (the Stamp flyout, every frame: the app re-reads them now and then).
pub fn sticker_libraries(s: &mut Session, fetch: bool, only: Option<&str>) -> Vec<StickerLibrary> {
    let links: Vec<LibraryLink> =
        s.doc().map(|d| d.libraries.enabled.iter().filter(|l| only.is_none_or(|o| l.id == o)).cloned().collect()).unwrap_or_default();
    let mut out = Vec::new();
    for l in links {
        // A file names its team libraries itself: one you never added or checked isn't asked (#1097).
        let ask = fetch && (!crate::library_server::is_server_link(&l.path) || s.library_allowed(&l.path));
        let lib = if ask { s.load_library(&l.path).ok() } else { s.libraries.cached(&l.path).and_then(|r| r.ok()).cloned() };
        let Some(lib) = lib.filter(|lib| lib.manifest.id == l.id) else { continue };
        let stickers = library_stickers(&lib);
        if !stickers.is_empty() {
            out.push(StickerLibrary { id: l.id, name: lib.manifest.name.clone(), library: lib, stickers });
        }
    }
    out
}

/// `libraries` with only the stickers whose name holds `query` (any case), and only the libraries
/// left with any.
pub fn matching_stickers(libraries: &[StickerLibrary], query: &str) -> Vec<StickerLibrary> {
    libraries
        .iter()
        .filter_map(|l| {
            let stickers: Vec<LibrarySticker> = l.stickers.iter().filter(|k| sticker_matches(&k.name, query)).cloned().collect();
            (!stickers.is_empty()).then(|| StickerLibrary { id: l.id.clone(), name: l.name.clone(), library: l.library.clone(), stickers })
        })
        .collect()
}

/// The stickers used last, `recents`, that can still be placed (a library one while `libraries`
/// still offers it), newest first, with their names.
pub fn recent_stickers(recents: &[StickerRef], libraries: &[StickerLibrary]) -> Vec<(StickerRef, String)> {
    recents
        .iter()
        .filter_map(|r| {
            let name = match r {
                StickerRef::Builtin { sticker } => sticker.label().to_string(),
                StickerRef::Library { library, component } => {
                    libraries.iter().find(|l| l.id == *library)?.stickers.iter().find(|k| k.component == *component)?.name.clone()
                }
            };
            Some((r.clone(), name))
        })
        .collect()
}

/// Put `used` first among the stickers used last; kept with the preferences once the command (and
/// any batch around it) succeeds ([`settle_recents`]).
fn remember(s: &mut Session, used: StickerRef) {
    let recents = &mut s.prefs.sticker_recents;
    if recents.first() == Some(&used) {
        return;
    }
    recents.retain(|r| *r != used);
    recents.insert(0, used);
    recents.truncate(MAX_RECENT_STICKERS);
}

/// The stickers used last as a command or group about to run finds them. Pass it to
/// [`settle_recents`].
pub(crate) fn recents_mark(s: &Session) -> Vec<StickerRef> {
    s.prefs.sticker_recents.clone()
}

/// End a command or group (`ok`: it succeeded) for the stickers used last, `mark` being
/// [`recents_mark`] from its start. One that failed puts them back, as its documents are put back
/// (a placement refused after it was made, a batch with a later step refused). Once the outermost
/// one has succeeded with them changed, the preferences are saved.
pub(crate) fn settle_recents(s: &mut Session, mark: Vec<StickerRef>, ok: bool) {
    if !ok {
        s.prefs.sticker_recents = mark;
    } else if s.at_outermost() && s.prefs.sticker_recents != mark {
        s.prefs_unsaved = true;
    }
}

/// Reads the stickers used last: unreadable entries are left out and at most
/// [`MAX_RECENT_STICKERS`] kept, so a settings file edited by hand never costs the other
/// preferences.
pub(crate) fn read_recents<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Vec<StickerRef>, D::Error> {
    let v = Value::deserialize(d)?;
    let mut out: Vec<StickerRef> = Vec::new();
    for r in v.as_array().into_iter().flatten().filter_map(|r| serde_json::from_value::<StickerRef>(r.clone()).ok()) {
        if !out.contains(&r) && out.len() < MAX_RECENT_STICKERS {
            out.push(r);
        }
    }
    Ok(out)
}

/// The sticker `v` names, or why not.
pub(super) fn sticker_of(cmd: &str, v: &str) -> Result<Sticker> {
    Sticker::from_id(v).ok_or_else(|| {
        let known: Vec<&str> = Sticker::ALL.iter().map(|k| k.id()).collect();
        bad(cmd, format!("unknown sticker `{v}` ({})", known.join("|")))
    })
}

/// The library sticker `p`'s `component` (an id or a name) and `library?` name: (library id, its
/// library, the component's id in it), or why not.
fn library_sticker_of(s: &mut Session, cmd: &str, p: &Value) -> Result<(String, Arc<PublishedLibrary>, LibrarySticker)> {
    let v = get(p, "component").ok_or_else(|| bad(cmd, "`component` is a library sticker from board.stickers"))?;
    let (by_id, by_name) = (id_of(v), v.as_str().map(str::trim));
    if by_id.is_none() && by_name.is_none_or(str::is_empty) {
        return Err(bad(cmd, "`component` is a library sticker's component id or name, from board.stickers"));
    }
    let only = match get(p, "library") {
        None | Some(Value::Null) => None,
        Some(Value::String(k)) => Some(
            crate::library::find_link(s.doc()?, k)
                .map(|l| l.id.clone())
                .ok_or_else(|| bad(cmd, format!("no enabled library `{k}` (library.list shows them)")))?,
        ),
        Some(_) => return Err(bad(cmd, "`library` is an enabled library's id, name or path")),
    };
    let mut found = Vec::new();
    for l in sticker_libraries(s, true, only.as_deref()) {
        // An id names the component; a name is looked up only when no id matches in that library.
        let hit = l.stickers.iter().find(|k| Some(k.component) == by_id).or_else(|| l.stickers.iter().find(|k| Some(k.name.as_str()) == by_name));
        if let Some(k) = hit.cloned() {
            found.push((l.id, l.library, k));
        }
    }
    match found.len() {
        0 => Err(bad(cmd, format!("no enabled library has the sticker {v} (board.stickers lists them)"))),
        1 => Ok(found.remove(0)),
        _ => Err(bad(cmd, format!("more than one enabled library has the sticker {v}: name its `library`"))),
    }
}

fn sticker_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.sticker";
    require(s, cmd)?;
    // Everything is checked before anything is placed or copied in.
    let view = &s.ds()?.view;
    let (x, y) = (coord(cmd, p, "x", view.cx)?, coord(cmd, p, "y", view.cy)?);
    let (r, used) = match (get(p, "name"), get(p, "component")) {
        (Some(_), Some(_)) => return Err(bad(cmd, "give `name` or `component`, not both")),
        (None, Some(_)) => {
            let (library, lib, k) = library_sticker_of(s, cmd, p)?;
            let used = StickerRef::Library { library: library.clone(), component: k.component };
            (place_library_sticker(s, (x, y), library, &lib, k)?, used)
        }
        (Some(Value::String(v)), None) => {
            let sticker = sticker_of(cmd, v)?;
            (place_builtin(s, (x, y), sticker)?, sticker.into())
        }
        _ => return Err(bad(cmd, "`name` is a sticker id from board.stickers")),
    };
    remember(s, used);
    Ok(r)
}

/// Place built-in sticker `sticker` centred on `(x, y)`.
fn place_builtin(s: &mut Session, (x, y): (f64, f64), sticker: Sticker) -> Result<Value> {
    let author = author(s);
    let page = s.page()?;
    let doc = s.doc_mut()?;
    let half = STICKER_SIZE / 2.0;
    // It sticks to the object it lands on (it moves with it), as a stamp does.
    let on = figcraft_doc::stamp_target(doc, page, figcraft_geom::Point::new(x, y), None);
    let id = add(doc, page, NodeKind::Frame, sticker.label(), (x - half, y - half), (STICKER_SIZE, STICKER_SIZE), |n| {
        n.fills.clear();
        n.clip = false;
        n.constrain_proportions = true;
        n.board = Some(BoardItem::Sticker { sticker: Some(sticker), author, on });
    })?;
    for (i, part) in sticker.parts().iter().enumerate() {
        let path = figcraft_geom::BezPath::from_svg(part.d).map_err(|e| EngineError::Other(format!("sticker part: {e}")))?;
        let name = if i == 0 { "Backing" } else { "Part" };
        add(doc, id, NodeKind::Vector { network: VectorNetwork::from_path(&path).into() }, name, (0.0, 0.0), (STICKER_SIZE, STICKER_SIZE), |n| {
            n.fills = vec![Paint::solid(part.color)];
            n.strokes.clear();
            // The picture scales with the sticker as it is resized.
            n.constraints = Constraints { horizontal: HConstraint::Scale, vertical: VConstraint::Scale };
            if i == 0 {
                n.effects = vec![soft_shadow()];
            }
        })?;
    }
    s.set_selection(vec![id]);
    Ok(json!({"id": id, "name": sticker.id()}))
}

/// Place library sticker `k` of library `library` (`lib`) centred on `(x, y)`: its component is
/// copied in and an instance of it placed on the page, counted as an insertion.
fn place_library_sticker(s: &mut Session, (x, y): (f64, f64), library: String, lib: &PublishedLibrary, k: LibrarySticker) -> Result<Value> {
    let author = author(s);
    let page = s.page()?;
    let doc = s.doc_mut()?;
    let on = figcraft_doc::stamp_target(doc, page, figcraft_geom::Point::new(x, y), None);
    let map = crate::library::import(doc, lib, &[k.component], false)?;
    let local = map.get(&k.component).copied().ok_or_else(|| EngineError::Other("the sticker's component didn't import".into()))?;
    let main = crate::cmd::component::main_of(doc, local).ok_or_else(|| EngineError::Other("the sticker's component didn't import".into()))?;
    let (w, h) = doc.node(main).map(|n| (n.width, n.height)).unwrap_or((STICKER_SIZE, STICKER_SIZE));
    let id = crate::components::create_instance(doc, main, page, x - w / 2.0, y - h / 2.0)?;
    let n = doc.get_mut(id)?;
    n.constrain_proportions = true;
    n.board = Some(BoardItem::Sticker { sticker: None, author, on });
    crate::library::count_inserted(doc, &[id]);
    s.set_selection(vec![id]);
    Ok(json!({"id": id, "name": k.name, "component": k.component, "library": library}))
}

/// `board.stickers`: the built-in stickers and the enabled libraries' (or the stickers used last).
fn stickers_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "board.stickers";
    let query = match get(p, "query") {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(q)) => q.clone(),
        Some(_) => return Err(bad(cmd, "`query` is text a sticker's name holds")),
    };
    let recents = match get(p, "recents") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, "`recents` is true or false")),
    };
    let names: Vec<(String, String)> =
        s.doc().map(|d| d.libraries.enabled.iter().map(|l| (l.id.clone(), l.name.clone())).collect()).unwrap_or_default();
    let library_name = |id: &str| names.iter().find(|(i, _)| i == id).map(|(_, n)| n.clone()).unwrap_or_default();
    let entry = |r: &StickerRef, name: &str| match r {
        StickerRef::Builtin { sticker } => json!({"id": sticker.id(), "name": name}),
        StickerRef::Library { library, component } => {
            json!({"component": component, "name": name, "library": library, "libraryName": library_name(library)})
        }
    };
    let libraries = sticker_libraries(s, true, None);
    if recents {
        let list = recent_stickers(&s.prefs.sticker_recents, &libraries);
        return Ok(Value::Array(list.iter().filter(|(_, n)| sticker_matches(n, &query)).map(|(r, n)| entry(r, n)).collect()));
    }
    let mut out: Vec<Value> =
        Sticker::ALL.iter().filter(|k| sticker_matches(k.label(), &query)).map(|k| json!({"id": k.id(), "name": k.label()})).collect();
    for l in matching_stickers(&libraries, &query) {
        out.extend(l.stickers.iter().map(|k| json!({"component": k.component, "name": k.name, "library": l.id, "libraryName": l.name})));
    }
    Ok(Value::Array(out))
}

/// `tool.stamp`'s `sticker`, or `component` and `library?`: the sticker its clicks place instead of
/// a stamp (`None` when neither is given). Anything but a sticker's id or name, or a library
/// sticker, is refused.
pub(super) fn tool_sticker(s: &mut Session, p: &Value) -> Result<Option<StickerRef>> {
    let cmd = "tool.stamp";
    let component = get(p, "component").is_some_and(|v| !v.is_null());
    match (get(p, "sticker").filter(|v| !v.is_null()), component) {
        (Some(_), true) => Err(bad(cmd, "give `sticker` or `component`, not both")),
        (None, true) => {
            let (library, _, k) = library_sticker_of(s, cmd, p)?;
            Ok(Some(StickerRef::Library { library, component: k.component }))
        }
        (None, false) => Ok(None),
        (Some(Value::String(v)), false) => sticker_of(cmd, v).map(|k| Some(k.into())),
        (Some(_), false) => Err(bad(cmd, "`sticker` is a sticker id from board.stickers")),
    }
}

/// The sticker the Stamp tool places now. A library sticker the active file doesn't enable (another
/// board came to the front, or its library was removed), or one its library no longer offers as
/// the library was last read (republished without it), is let go, so the tool places stamps again
/// instead of failing at every click.
pub(super) fn picked_sticker(s: &mut Session) -> Option<StickerRef> {
    let gone = match &s.tool.board.sticker {
        Some(StickerRef::Library { library, component }) => {
            let path = s.doc().ok().and_then(|d| d.libraries.enabled.iter().find(|l| l.id == *library)).map(|l| l.path.as_str());
            // A library not read yet can't say; the command placing the sticker reads it.
            path.is_none_or(|p| {
                s.libraries
                    .cached(p)
                    .and_then(|r| r.ok())
                    .is_some_and(|lib| lib.manifest.id != *library || !library_stickers(lib).iter().any(|k| k.component == *component))
            })
        }
        _ => false,
    };
    if gone {
        s.tool.board.sticker = None;
    }
    s.tool.board.sticker.clone()
}

/// The params `board.sticker` places picked sticker `k` with, at `(x, y)`.
pub(super) fn place_params(k: &StickerRef, x: f64, y: f64) -> Value {
    match k {
        StickerRef::Builtin { sticker } => json!({"name": sticker.id(), "x": x, "y": y}),
        StickerRef::Library { library, component } => json!({"component": component, "library": library, "x": x, "y": y}),
    }
}
