//! New ids for what a branch made outside a live session adds, so the session can take its merge.
//!
//! A branch made outside the session makes its layers, styles, variables, collections and comments
//! in an id space of its own, which the session server doesn't take from the person merging it
//! (see [`figcraft_collab::Server`]). Before merging, every one of them gets a new id in the merging
//! person's own client space, starting where a branch made in the session would start (far above
//! the main file's ids there), and every reference to it follows: parents, instances' mains,
//! variable and style links, prototype destinations, comment pins, the order of lists.
//!
//! A layer of the branch's base that the main file deleted since and the branch brings back (a
//! conflict resolved for the branch) comes back under a new id the same way, after the merge:
//! the server takes a deleted layer back under its own id only when it saw it deleted, which it
//! didn't when the branch was made outside the session.
//!
//! It works on the changes as the session sends them ([`Change`]): every id in them is a node id,
//! an entry key or a value in their JSON, so renaming those covers what names a layer or entry
//! wherever it does. Applied to the document they were made from again, they give it as it would
//! have been had the ids been made in your space.

use std::collections::BTreeMap;

use figcraft_collab::{Change, Entry, Json, Mode, Replica};
use figcraft_doc::ids::{COLLECTION_ID_PREFIX, MODE_ID_INFIX, STYLE_ID_PREFIX, VARIABLE_ID_PREFIX, id_number, mode_number, space_of};
use figcraft_doc::{Document, NodeId};
use serde_json::Value;

/// What [`added`] and [`restored`] give: the document with its new ids, and the highest of them.
pub(crate) struct Rekeyed {
    pub doc: Document,
    pub last: NodeId,
}

const FULL: &str = "no id space is left for what the branch adds";

/// `head` (a branch of `base`) with everything it adds that the session wouldn't take from client
/// `client` under its id given a new one in that space, from `start` up and above every id `main`
/// already has there. What needs one: a layer outside the space, and a style, variable, collection
/// or comment in another client's space (ids of space 0, made before any session, go through as
/// they are), or either kind when `main` already uses its id. `Ok(None)`: nothing does.
/// `Err`: the branch can't be read back, or the space has no room (`start` is `None`).
pub(crate) fn added(base: &Document, head: &Document, main: &Document, client: u32, start: Option<NodeId>) -> Result<Option<Rekeyed>, String> {
    rekey(base, head, main, client, start, |c| match c {
        Change::Create { id, .. } if !base.contains(*id) && (space_of(id.0) != client || main.contains(*id)) => Some(id.0),
        Change::Put { entry, .. } => number(entry).filter(|n| {
            let space = space_of(*n);
            space != 0 && !has(base, entry) && (space != client || has(main, entry))
        }),
        _ => None,
    })
}

/// `merged` (the main file `main` with a branch merged into it) with the layers it brings back that
/// main deleted, outside client `client`'s space and not of `kept` (a base taken in this session:
/// the server takes those back under their ids), under new ids in that space from `start` up.
pub(crate) fn restored(
    main: &Document,
    merged: &Document,
    client: u32,
    start: Option<NodeId>,
    kept: Option<&Document>,
) -> Result<Option<Rekeyed>, String> {
    let out = rekey(main, merged, main, client, start, |c| match c {
        Change::Create { id, .. } if !main.contains(*id) && space_of(id.0) != client && !kept.is_some_and(|k| k.contains(*id)) => Some(id.0),
        _ => None,
    })?;
    // Rebuilt from `main`, which carries what doesn't sync (the published library) as the merge did.
    Ok(out.map(|mut r| {
        r.doc.published.clone_from(&merged.published);
        r
    }))
}

/// `to` (an edit of `from`) with the ids `pick` picks from its changes given new ones in client
/// space `client`, from `start` up and above every id `main` has there.
fn rekey(
    from: &Document,
    to: &Document,
    main: &Document,
    client: u32,
    start: Option<NodeId>,
    pick: impl Fn(&Change) -> Option<u64>,
) -> Result<Option<Rekeyed>, String> {
    let from_r = Replica::new(from.clone());
    let changes = figcraft_collab::diff(&from_r, to).map_err(|e| e.to_string())?.changes;
    let mut old: Vec<u64> = changes.iter().filter_map(&pick).collect();
    if old.is_empty() {
        return Ok(None);
    }
    old.sort_unstable();
    old.dedup();
    let start = start.ok_or(FULL)?;
    // Above what main already has in the space too: what an earlier merge brought in.
    let first = highest_in(main, client).map_or(start.0, |h| start.0.max(h.saturating_add(1)));
    let mut map = BTreeMap::new();
    for (k, n) in old.into_iter().enumerate() {
        let new = u64::try_from(k).ok().and_then(|k| first.checked_add(k)).filter(|m| space_of(*m) == client);
        map.insert(n, new.ok_or(FULL)?);
    }
    let last = NodeId(map.values().copied().max().unwrap_or(first));
    let rename = Rename(&map);
    let changes: Vec<Change> = changes.into_iter().map(|c| rename.change(c)).collect();
    let mut r = from_r;
    r.apply(&changes, Mode::Strict).map_err(|e| e.to_string())?;
    Ok(Some(Rekeyed { doc: r.document().clone(), last }))
}

/// The number of a style, variable, collection or comment id (`None` for other entries and ids of
/// other forms).
fn number(entry: &Entry) -> Option<u64> {
    match entry {
        Entry::Style(id) => id_number(id, STYLE_ID_PREFIX),
        Entry::Variable(id) => id_number(id, VARIABLE_ID_PREFIX),
        Entry::Collection(id) => id_number(id, COLLECTION_ID_PREFIX),
        Entry::Comment(n) => Some(*n),
        Entry::DevSnapshot(_) | Entry::Image(_) | Entry::Ballot(_) | Entry::Timeline(_) => None,
    }
}

/// Whether `doc` has a style, variable, collection or comment with `entry`'s id.
fn has(doc: &Document, entry: &Entry) -> bool {
    match entry {
        Entry::Style(id) => doc.style(id).is_some(),
        Entry::Variable(id) => doc.variables.get_by_id(id).is_some(),
        Entry::Collection(id) => doc.variables.collection_by_id(id).is_some(),
        Entry::Comment(n) => doc.comments.iter().any(|c| c.id == *n),
        Entry::DevSnapshot(_) | Entry::Image(_) | Entry::Ballot(_) | Entry::Timeline(_) => false,
    }
}

/// The highest number `doc` uses in client space `client` (layers, styles, variables, collections,
/// modes, comments).
fn highest_in(doc: &Document, client: u32) -> Option<u64> {
    let nodes = doc.ids().map(|id| id.0);
    let comments = doc.comments.iter().map(|c| c.id);
    let styles = doc.styles.iter().filter_map(|s| id_number(&s.id, STYLE_ID_PREFIX));
    let vars = doc.variables.variables.iter().filter_map(|v| id_number(&v.id, VARIABLE_ID_PREFIX));
    let colls = doc.variables.collections.iter().filter_map(|c| id_number(&c.id, COLLECTION_ID_PREFIX));
    let modes = doc.variables.collections.iter().flat_map(|c| c.modes.iter().filter_map(|m| mode_number(&m.id)));
    nodes.chain(comments).chain(styles).chain(vars).chain(colls).chain(modes).filter(|n| space_of(*n) == client).max()
}

/// Old number → new number, for layer ids and the numbers of style, variable, collection and
/// comment ids (one allocator hands them all out, so no two share a number).
struct Rename<'a>(&'a BTreeMap<u64, u64>);

impl Rename<'_> {
    fn node(&self, id: NodeId) -> NodeId {
        NodeId(self.0.get(&id.0).copied().unwrap_or(id.0))
    }

    fn change(&self, c: Change) -> Change {
        match c {
            Change::Create { id, kind, parent, position, props } => Change::Create {
                id: self.node(id),
                kind: self.json(kind),
                parent: parent.map(|p| self.node(p)),
                position,
                props: props.into_iter().map(|(p, v)| (p, self.json(v))).collect(),
            },
            Change::Set { id, prop, value } => Change::Set { id: self.node(id), prop, value: self.json(value) },
            Change::Delete { id } => Change::Delete { id: self.node(id) },
            Change::SetDoc { prop, value } => Change::SetDoc { prop, value: self.json(value) },
            Change::Put { entry, value } => Change::Put { entry: self.entry(entry), value: self.json(value) },
            Change::Remove { entry } => Change::Remove { entry: self.entry(entry) },
        }
    }

    fn entry(&self, e: Entry) -> Entry {
        match e {
            Entry::Style(id) => Entry::Style(self.string(id)),
            Entry::Variable(id) => Entry::Variable(self.string(id)),
            Entry::Collection(id) => Entry::Collection(self.string(id)),
            Entry::Comment(n) => Entry::Comment(self.0.get(&n).copied().unwrap_or(n)),
            Entry::DevSnapshot(id) => Entry::DevSnapshot(self.node(id)),
            Entry::Timeline(id) => Entry::Timeline(self.node(id)),
            other @ (Entry::Image(_) | Entry::Ballot(_)) => other,
        }
    }

    fn json(&self, v: Json) -> Json {
        Json(self.value(v.0))
    }

    /// Layer ids are whole numbers (and, as map keys, their digits); styles, variables and
    /// collections are prefixed strings; a mode id starts with its collection's.
    fn value(&self, v: Value) -> Value {
        match v {
            Value::Number(n) => match n.as_u64().and_then(|n| self.0.get(&n)) {
                Some(m) => Value::from(*m),
                None => Value::Number(n),
            },
            Value::String(s) => Value::String(self.string(s)),
            Value::Array(items) => Value::Array(items.into_iter().map(|i| self.value(i)).collect()),
            Value::Object(map) => Value::Object(map.into_iter().map(|(k, v)| (self.string(k), self.value(v))).collect()),
            other => other,
        }
    }

    fn string(&self, s: String) -> String {
        let renamed = |digits: &str| digits.parse::<u64>().ok().filter(|_| digits.bytes().all(|b| b.is_ascii_digit())).and_then(|n| self.0.get(&n));
        if let Some(m) = renamed(&s) {
            return m.to_string();
        }
        for prefix in [STYLE_ID_PREFIX, VARIABLE_ID_PREFIX, COLLECTION_ID_PREFIX] {
            if let Some(m) = s.strip_prefix(prefix).and_then(renamed) {
                return format!("{prefix}{m}");
            }
        }
        if let Some((coll, k)) = s.rsplit_once(MODE_ID_INFIX)
            && let Some(m) = coll.strip_prefix(COLLECTION_ID_PREFIX).and_then(renamed)
        {
            return format!("{COLLECTION_ID_PREFIX}{m}{MODE_ID_INFIX}{k}");
        }
        s
    }
}
