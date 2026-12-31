//! A replica: one copy of the synced document state (the document plus every node's fractional
//! position), and applying changes to it.

use std::collections::BTreeSet;

use figcraft_doc::{Document, Node, NodeGuid, NodeId, NodeKind};

use crate::change::{Change, Json, Prop, Target};
use crate::frac::{self, FIRST_KEY};
use crate::{Error, docprops};

mod deleted_strokes;
pub use deleted_strokes::DeletedStrokes;

/// Fractional position keys by node.
pub type Positions = imbl::OrdMap<NodeId, String>;

/// Largest coordinate, size or transform coefficient a synced node may have.
pub const MAX_COORD: f64 = 1e9;

/// One copy of the synced state: the document and the position key of every node. Children are
/// always ordered by `(key, id)` (pages too, as children of the document), so applying the same
/// changes in the same order gives the same document everywhere. Cloning is cheap (persistent maps).
#[derive(Clone, Debug, PartialEq)]
pub struct Replica {
    doc: Document,
    positions: Positions,
}

/// How strictly [`Replica::apply`] treats a change it can't apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Stop at the first invalid change and also check the result (types, numbers, tree rules).
    /// The replica is left partly changed: apply to a clone and keep it only on success.
    Strict,
    /// Skip changes that can't be applied (a client replaying its own unconfirmed edits on top of
    /// newer server state).
    Lenient,
}

/// What [`Replica::apply`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Applied {
    /// Nodes added, edited or removed (as the document's dirty set records them).
    pub touched: BTreeSet<NodeId>,
    /// Nodes deleted (subtrees included).
    pub deleted: Vec<NodeId>,
    /// The generation token of each deleted node as it was when the delete applied — including
    /// nodes moved into, or created inside, a subtree this same batch then deletes (a pre-batch
    /// walk of the delete roots would miss both).
    pub deleted_guids: std::collections::BTreeMap<NodeId, figcraft_doc::NodeGuid>,
    /// The repeat of each deleted group that had one, captured likewise: a restoration from a peer
    /// that doesn't read repeats arrives without it, and the server puts it back.
    pub deleted_repeats: std::collections::BTreeMap<NodeId, Box<figcraft_doc::Repeat>>,
    /// Settings an older editor cannot put on the edges of a restored vector.
    pub deleted_strokes: DeletedStrokes,
    /// Changes skipped in [`Mode::Lenient`].
    pub skipped: usize,
}

impl Replica {
    /// Start syncing `doc`: every node gets a position key in its current order (pages by the
    /// page list). The published library isn't synced and is dropped from the replica.
    pub fn new(mut doc: Document) -> Replica {
        let mut positions = Positions::new();
        let mut assign = |ids: &[NodeId]| {
            for (id, k) in ids.iter().zip(frac::n_between(None, None, ids.len()).unwrap_or_default()) {
                positions.insert(*id, k);
            }
        };
        assign(&doc.pages);
        for n in doc.nodes() {
            assign(&n.children);
        }
        // Pages that aren't listed (the library store) still need a key.
        let roots: Vec<NodeId> = doc.nodes().filter(|n| n.parent.is_none()).map(|n| n.id).filter(|id| !positions.contains_key(id)).collect();
        for id in roots {
            positions.insert(id, FIRST_KEY.to_string());
        }
        doc.published = None;
        doc.take_dirty();
        Replica { doc, positions }
    }

    /// Rebuild a replica from a [`snapshot`](Self::snapshot). It takes the changes, so a large
    /// file's snapshot isn't copied on the way in (#2041): the few that need it (review settings
    /// past the limits) are rewritten in place.
    pub fn from_snapshot(changes: Vec<Change>) -> Result<Replica, Error> {
        Self::from_snapshot_leaving_out(changes).map(|(r, _, _)| r)
    }

    /// [`from_snapshot`](Self::from_snapshot), and how many image entries it left out: a
    /// snapshot saved before the image checks may hold one they refuse, and opens without it.
    /// Review settings past the current limits are clamped to them, not dropped (see
    /// [`docprops::clamp_snapshot_design_review`]); the last value says whether that happened,
    /// because a session whose settings had to be clamped can no longer replay its saved batches
    /// for clients that resume (they hold the value past the limits).
    pub(crate) fn from_snapshot_leaving_out(mut changes: Vec<Change>) -> Result<(Replica, usize, bool), Error> {
        let _reading = crate::heap::reading();
        let mut r = Replica { doc: Document::without_pages(""), positions: Positions::new() };
        let clamped = docprops::clamp_snapshot_design_review(&mut changes);
        let left_out = r.apply_kept(&mut changes, Change::is_image)?;
        if r.doc.pages.is_empty() {
            return Err(Error::Invalid("a snapshot needs a page".into()));
        }
        Ok((r, left_out, clamped))
    }

    /// Apply the batch strictly. On failure, retry the batch without refused images that `may_leave_out` permits.
    /// If that batch fails, try each change in order. Return the number of changes left out.
    pub(crate) fn apply_kept(&mut self, changes: &mut Vec<Change>, may_leave_out: impl Fn(&Change) -> bool) -> Result<usize, Error> {
        let mut all = self.clone();
        if all.apply(changes, Mode::Strict).is_ok() {
            *self = all;
            return Ok(0);
        }
        let given = changes.len();
        // Image puts and removals validate before mutating the document. Check each one
        // at its original position, but validate the document only once the batch has pages.
        let mut candidate = self.clone();
        let mut omitted = Vec::new();
        if candidate
            .apply_batch(changes, Mode::Strict, |_| {}, |i, c| {
                if c.is_image() && may_leave_out(c) {
                    omitted.push(i);
                    true
                } else {
                    false
                }
            })
            .is_ok()
        {
            let mut i = 0;
            let mut skips = omitted.iter().copied().peekable();
            changes.retain(|_| {
                let keep = skips.next_if_eq(&i).is_none();
                i += 1;
                keep
            });
            *self = candidate;
            return Ok(omitted.len());
        }
        let mut kept = Vec::with_capacity(given);
        for c in changes.drain(..) {
            let mut t = self.clone();
            match t.apply(std::slice::from_ref(&c), Mode::Strict) {
                Ok(_) => {
                    *self = t;
                    kept.push(c);
                }
                Err(e) if !may_leave_out(&c) => return Err(e),
                Err(_) => {}
            }
        }
        let left_out = given - kept.len();
        *changes = kept;
        Ok(left_out)
    }

    /// The whole state as changes that build it from nothing (pages and their trees in order,
    /// then the document-level data).
    pub fn snapshot(&self) -> Result<Vec<Change>, Error> {
        let mut out = Vec::with_capacity(self.doc.node_count() + 8);
        let mut roots = self.doc.pages.clone();
        roots.extend(self.doc.nodes().filter(|n| n.parent.is_none() && !self.doc.pages.contains(&n.id)).map(|n| n.id));
        for r in roots {
            for id in self.doc.subtree(r) {
                if let Some(n) = self.doc.node(id) {
                    // A snapshot is an identity-exact serialization (catch-up, save/restore):
                    // tokenless layers keep their explicit zero token through it, exactly as
                    // `Server::new` holds them — derivation is only for genuinely tokenless
                    // creations arriving from elsewhere.
                    out.push(create_change_restoring(n, self.key(id))?);
                }
            }
        }
        docprops::diff(&Document::without_pages(""), &self.doc, &mut out)?;
        Ok(out)
    }

    /// The synced document.
    pub fn document(&self) -> &Document {
        &self.doc
    }

    /// Take ownership of the synced document when the replica is no longer needed.
    pub fn into_document(self) -> Document {
        self.doc
    }

    /// Mutable access to the document for allocation settings (client id, id counter). Edits made
    /// here bypass syncing: make them with [`diff`](crate::diff) and [`apply`](Self::apply).
    pub fn document_mut(&mut self) -> &mut Document {
        &mut self.doc
    }

    /// Every node's position key.
    pub fn positions(&self) -> &Positions {
        &self.positions
    }

    /// Node `id`'s position key ("" when it has none, which sorts first).
    pub fn key(&self, id: NodeId) -> &str {
        self.positions.get(&id).map_or("", String::as_str)
    }

    /// The current value of `target` (`None`: its node or entry doesn't exist).
    pub fn value(&self, target: &Target) -> Result<Option<Json>, Error> {
        match target {
            Target::Node(id, prop) => {
                let Some(n) = self.doc.node(*id) else { return Ok(None) };
                match prop {
                    Prop::Parent => Json::of(&n.parent),
                    Prop::Position => Json::of(self.key(*id)),
                    p => p.get(n),
                }
                .map(Some)
            }
            Target::Doc(prop) => docprops::get(&self.doc, *prop).map(Some),
            Target::Entry(entry) => docprops::entry_value(&self.doc, entry),
        }
    }

    pub(crate) fn from_parts(doc: Document, positions: Positions) -> Replica {
        Replica { doc, positions }
    }

    /// Where `id` with `key` goes among `siblings` (sorted by `(key, id)`; `id` itself skipped):
    /// how many of them sort before it. A binary search on each side of `id`, which may still
    /// sit where its old key put it.
    fn slot(&self, siblings: &[NodeId], id: NodeId, key: &str) -> usize {
        let before = |c: &NodeId| (self.key(*c), *c) < (key, id);
        let (head, tail) = match siblings.iter().position(|c| *c == id) {
            Some(i) => (siblings.get(..i).unwrap_or_default(), siblings.get(i + 1..).unwrap_or_default()),
            None => (siblings, &[][..]),
        };
        head.partition_point(before) + tail.partition_point(before)
    }

    /// Apply `changes` in order. Node changes come first in a batch made by [`diff`](crate::diff);
    /// any order is accepted. Pages are re-listed by their keys at the end.
    pub fn apply(&mut self, changes: &[Change], mode: Mode) -> Result<Applied, Error> {
        self.apply_observed(changes, mode, |_| {})
    }

    /// Report only the operations that took effect. In a lenient batch a
    /// skipped creation must not supply the identity of an earlier layer.
    pub(crate) fn apply_observed(&mut self, changes: &[Change], mode: Mode, accepted: impl FnMut(usize)) -> Result<Applied, Error> {
        self.apply_batch(changes, mode, accepted, |_, _| false)
    }

    fn apply_batch(
        &mut self,
        changes: &[Change],
        mode: Mode,
        mut accepted: impl FnMut(usize),
        mut omit: impl FnMut(usize, &Change) -> bool,
    ) -> Result<Applied, Error> {
        self.doc.take_dirty();
        let mut out = Applied::default();
        let mut edges_left = crate::server::MAX_DELETED;
        let (mut relist, mut relist_all) = (BTreeSet::new(), false);
        let mut index = docprops::Index::default();
        for (i, c) in changes.iter().enumerate() {
            // While a snapshot is applied, on the web the heap grows in large steps instead of
            // page by page ([`crate::heap`]); a live batch doesn't reserve anything.
            crate::heap::keep_ahead();
            match self.apply_one(c, &mut out, &mut index, &mut edges_left) {
                Ok(Relist::No) => {}
                Ok(Relist::Page(p)) => {
                    relist.insert(p);
                }
                Ok(Relist::All) => relist_all = true,
                Err(e) if mode == Mode::Strict && !omit(i, c) => return Err(e),
                Err(_) => {
                    out.skipped += 1;
                    continue;
                }
            }
            accepted(i);
        }
        if relist_all || !relist.is_empty() {
            self.relist_pages(relist, relist_all);
        }
        out.touched = self.doc.take_dirty();
        if mode == Mode::Strict {
            self.check(&out.touched)?;
        }
        Ok(out)
    }

    /// Apply one change. Returns what of the page list needs rebuilding.
    fn apply_one(&mut self, c: &Change, out: &mut Applied, index: &mut docprops::Index, edges_left: &mut usize) -> Result<Relist, Error> {
        match c {
            Change::Create { id, kind, parent, position, props } => {
                frac::validate(position).map_err(|e| Error::Invalid(e.to_string()))?;
                if self.doc.contains(*id) {
                    return Err(Error::Invalid(format!("node {id} already exists")));
                }
                let has_guid = props.iter().any(|(p, _)| *p == Prop::Guid);
                let kind_value = kind;
                let kind: NodeKind = kind.read("kind")?;
                let mut node = Node::new(*id, kind, "", 0.0, 0.0);
                for (p, v) in props {
                    if *p == Prop::Kind {
                        return Err(Error::Invalid("a created node's kind is its own field".into()));
                    }
                    p.set(&mut node, v)?;
                }
                // A creation with no token property (an older peer's, or a pre-token snapshot's)
                // must land on the same token everywhere, or replicas applying the same change
                // diverge and a restart's replay changes tokens. The token `Node::new` minted is
                // process-local, so it is replaced by one derived from the change itself; a
                // creation that carries its token keeps the author's. The derivation (which
                // serializes the change to hash it) runs only for those tokenless creations.
                if !has_guid {
                    node.guid = replay_guid(id, kind_value, parent, position, props);
                }
                let is_page = node.is_page();
                match (is_page, parent) {
                    (true, None) => {
                        self.doc.insert_page(node).map_err(doc_err)?;
                    }
                    (false, Some(p)) => {
                        // A new id sits in no sibling list yet: no scan for it, just the binary search.
                        let siblings = &self.doc.get(*p).map_err(doc_err)?.children;
                        let at = siblings.partition_point(|c| (self.key(*c), *c) < (position.as_str(), *id));
                        self.doc.insert(node, *p, Some(at)).map_err(doc_err)?;
                    }
                    _ => return Err(Error::Invalid("pages, and only pages, have no parent".into())),
                }
                self.positions.insert(*id, position.clone());
                Ok(if is_page { Relist::Page(*id) } else { Relist::No })
            }
            Change::Set { id, prop: Prop::Parent, value } => {
                let parent: Option<NodeId> = value.read("parent")?;
                let node = self.doc.get(*id).map_err(doc_err)?;
                match (node.is_page(), parent) {
                    (true, None) => Ok(Relist::No),
                    (false, Some(p)) => {
                        let at = self.slot(&self.doc.get(p).map_err(doc_err)?.children, *id, self.key(*id));
                        self.doc.place(*id, p, at).map_err(doc_err)?;
                        Ok(Relist::No)
                    }
                    _ => Err(Error::Invalid("pages, and only pages, have no parent".into())),
                }
            }
            Change::Set { id, prop: Prop::Position, value } => {
                let key: String = value.read("position")?;
                frac::validate(&key).map_err(|e| Error::Invalid(e.to_string()))?;
                let node = self.doc.get(*id).map_err(doc_err)?;
                let parent = node.parent;
                self.positions.insert(*id, key.clone());
                match parent {
                    None => Ok(Relist::Page(*id)),
                    Some(p) => {
                        let at = self.slot(&self.doc.get(p).map_err(doc_err)?.children, *id, &key);
                        self.doc.reorder(*id, at).map_err(doc_err)?;
                        Ok(Relist::No)
                    }
                }
            }
            Change::Set { id, prop: Prop::Kind, value } => {
                let kind: NodeKind = value.read("kind")?;
                let node = self.doc.get_mut(*id).map_err(doc_err)?;
                if node.is_page() != matches!(kind, NodeKind::Page { .. }) {
                    return Err(Error::Invalid("a node can't become or stop being a page".into()));
                }
                node.kind = kind;
                Ok(Relist::No)
            }
            Change::Set { id, prop, value } => {
                let node = self.doc.get_mut(*id).map_err(doc_err)?;
                prop.set(node, value)?;
                Ok(Relist::No)
            }
            Change::Delete { id } => {
                let Some(n) = self.doc.node(*id) else { return Ok(Relist::No) };
                let page = n.is_page();
                let gone = self.doc.subtree(*id);
                // Capture tokens as the subtree stands *now* (batch-internal moves and creations
                // included): this is the walk the delete itself already pays, so it stays linear
                // whatever order the batch lists deletions in.
                for g in &gone {
                    if let Some(n) = self.doc.node(*g) {
                        out.deleted_guids.insert(*g, n.guid);
                        out.deleted_strokes.capture(n, edges_left);
                        if let Some(r) = &n.repeat {
                            out.deleted_repeats.insert(*g, r.clone());
                        } else {
                            out.deleted_repeats.remove(g);
                        }
                    }
                }
                self.doc.remove(*id).map_err(doc_err)?;
                for g in &gone {
                    self.positions.remove(g);
                }
                out.deleted.extend(gone);
                Ok(if page { Relist::Page(*id) } else { Relist::No })
            }
            Change::SetDoc { .. } | Change::Put { .. } | Change::Remove { .. } => {
                Ok(if docprops::apply_indexed(&mut self.doc, c, index)? { Relist::All } else { Relist::No })
            }
        }
    }

    /// List the pages (all but the library store) ordered by `(key, id)`: the listed ones and
    /// `extra`, or every page node when `all` (the library store may have changed).
    fn relist_pages(&mut self, extra: BTreeSet<NodeId>, all: bool) {
        let store = self.doc.libraries.store;
        let mut ids: BTreeSet<NodeId> = extra;
        ids.extend(self.doc.pages.iter().copied());
        if all {
            ids.extend(self.doc.nodes().filter(|n| n.parent.is_none()).map(|n| n.id));
        }
        let mut pages: Vec<NodeId> =
            ids.into_iter().filter(|p| Some(*p) != store && self.doc.node(*p).is_some_and(|n| n.is_page() && n.parent.is_none())).collect();
        pages.sort_by(|a, b| (self.key(*a), *a).cmp(&(self.key(*b), *b)));
        self.doc.pages = pages;
    }

    /// The checks a server makes on what a batch touched.
    pub(crate) fn check(&self, touched: &BTreeSet<NodeId>) -> Result<(), Error> {
        if self.doc.pages.is_empty() {
            return Err(Error::Invalid("a file needs at least one page".into()));
        }
        let finite = |v: f64| v.is_finite() && v.abs() <= MAX_COORD;
        for id in touched {
            let Some(n) = self.doc.node(*id) else { continue };
            if !n.children.is_empty() && !n.kind.is_container() {
                return Err(Error::Invalid(format!("{id} can't contain layers")));
            }
            if !(finite(n.width) && finite(n.height) && n.width >= 0.0 && n.height >= 0.0) {
                return Err(Error::Invalid(format!("{id} has an invalid size")));
            }
            if !n.transform.as_coeffs().into_iter().all(finite) {
                return Err(Error::Invalid(format!("{id} has an invalid transform")));
            }
            if !(n.opacity.is_finite() && (0.0..=1.0).contains(&n.opacity)) {
                return Err(Error::Invalid(format!("{id} has an invalid opacity")));
            }
        }
        Ok(())
    }
}

/// The change that creates node `n` as it is, at position `key`: its kind, place and the
/// properties that differ from a new node of its kind.
pub(crate) fn create_change(n: &Node, key: &str) -> Result<Change, Error> {
    create_change_inner(n, key, false)
}

/// [`create_change`] for a creation that brings back a layer that already existed — snapshot
/// serialization, an undo/redo coming back, a server repair, a merge bringing a layer back: the
/// token always travels as a property, zero included, so replay reproduces the layer's identity
/// exactly and derivation never runs for it. (For peers that can't decode the property the
/// server strips it as usual; their copies then derive, as any tokenless creation does.)
pub(crate) fn create_change_restoring(n: &Node, key: &str) -> Result<Change, Error> {
    create_change_inner(n, key, true)
}

fn create_change_inner(n: &Node, key: &str, explicit_token: bool) -> Result<Change, Error> {
    // The blank's token is zeroed like a file from before tokens existed (unless `explicit_token`):
    // a tokenless layer's ordinary creation then carries no `Guid` property at all, so replaying
    // it derives a token (see `replay_guid`) instead of pinning every legacy layer to the shared
    // zero token. A layer that has a token (minted, or derived on an earlier replay) differs
    // from the blank and carries it either way.
    let mut blank = Node::new(n.id, n.kind.clone(), "", 0.0, 0.0);
    if !explicit_token {
        blank.guid = NodeGuid::ZERO;
    }
    let mut props = Vec::new();
    for p in Prop::FIELDS {
        if *p != Prop::Kind && p.differs(&blank, n) {
            props.push((*p, p.get(n)?));
        }
    }
    Ok(Change::Create { id: n.id, kind: Json::of(&n.kind)?, parent: n.parent, position: key.to_string(), props })
}

/// The token for a creation that carries no [`Prop::Guid`]: derived from the change itself (the
/// node's id, kind, place and properties, in the order sent), so every replica applying the same
/// change derives the same token, and replaying a pre-token snapshot after a restart changes no
/// token. Derivation is only the fallback for tokenless input: once derived (or minted by an
/// author), a token travels as a property in later snapshots ([`create_change`]) and is never
/// re-derived from content that may since have changed. A genuinely new creation by a
/// token-aware peer never comes through here: its change carries the author's randomly minted
/// token as a property, which also keeps a recreated layer (same id, same content) from reusing
/// the token of the layer it replaces.
fn replay_guid(id: &NodeId, kind: &Json, parent: &Option<NodeId>, position: &str, props: &[(Prop, Json)]) -> NodeGuid {
    // One canonical byte string for the change (JSON texts are key-sorted, so the same change
    // serializes the same everywhere), hashed twice with FNV-1a variants and splitmix-mixed.
    fn mix(mut x: u64) -> u64 {
        x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        x ^ (x >> 31)
    }
    fn hash(seed: u64, bytes: &[u8]) -> u64 {
        bytes.iter().fold(seed, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0000_0100_0000_01B3))
    }
    let mut buf = Vec::new();
    buf.extend_from_slice(&id.0.to_le_bytes());
    buf.push(u8::from(parent.is_some()));
    if let Some(p) = parent {
        buf.extend_from_slice(&p.0.to_le_bytes());
    }
    buf.extend_from_slice(position.as_bytes());
    buf.push(0xFF);
    buf.extend_from_slice(serde_json::to_string(&kind.0).unwrap_or_default().as_bytes());
    buf.push(0xFF);
    for (p, v) in props {
        // Property discriminants are append-only on the wire, so numbering is stable.
        buf.push(*p as u8);
        buf.extend_from_slice(serde_json::to_string(&v.0).unwrap_or_default().as_bytes());
        buf.push(0xFF);
    }
    let lo = mix(hash(0xCBF2_9CE4_8422_2325, &buf));
    let hi = mix(hash(0x8422_2325_CBF2_9CE4, &buf) ^ lo);
    let v = ((u128::from(hi)) << 64) | u128::from(lo);
    NodeGuid(if v == 0 { 1 } else { v })
}

/// What a change needs of the page list.
enum Relist {
    No,
    /// This page was added, moved or removed.
    Page(NodeId),
    /// The library store may have changed: look at every root.
    All,
}

fn doc_err(e: figcraft_doc::DocError) -> Error {
    match e {
        figcraft_doc::DocError::NoNode(id) => Error::Unknown(id),
        other => Error::Invalid(other.to_string()),
    }
}
