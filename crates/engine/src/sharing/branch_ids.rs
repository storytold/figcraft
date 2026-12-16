//! New ids for what a branch made outside a live session adds, so the session can take its merge.
//!
//! A branch made outside the session (offline, or in an earlier session) makes its layers, styles,
//! variables, collections and comments in an id space of its own, which the session server doesn't
//! take from the person merging it (see [`figcraft_collab::Server`]); even when that space happens
//! to be the merging person's, its ids may be ones main already used or deleted. So before
//! merging, everything such a branch adds gets a new id in the merging person's own client space,
//! starting where a branch made in the session would start (far above the main file's ids there),
//! and every reference to it follows. A branch made in the session (its base taken in this
//! session) already makes its ids there, above the window: only what it adds outside the space,
//! under an id main has, or under a number below that window, is renamed. That catches ids
//! from outside the session however they come back into such a branch (a version of it saved
//! before it was updated from main, restored).
//!
//! References are renamed field by field, never by matching text: styles, variables, collections
//! and their modes as a file being imported renames them ([`Renames`]); layers in what names a
//! layer (its parent and children, an instance's main and instance-swap values, component property
//! defaults, prototype destinations and flow starts, measurements, board connectors, labels,
//! stamps and mind map nodes, pattern sources (in layers, text ranges, paint and text styles),
//! pages, comment pins, dev snapshots, timelines, votes and library copies); comment threads by
//! their id. Names, text, plugin data and every other value stay as they are.
//!
//! A layer of the branch's base that the main file deleted since and the merge brings back (a
//! conflict resolved for the branch) comes back under a new id the same way, after the merge
//! ([`restored`]): the server takes a deleted layer back under its own id only when it saw it
//! deleted, which it didn't when the branch was made outside the session.

use std::collections::BTreeMap;
use std::sync::Arc;

use figcraft_color::PaintKind;
use figcraft_doc::ids::{COLLECTION_ID_PREFIX, STYLE_ID_PREFIX, VARIABLE_ID_PREFIX, id_number, mode_number, space_of};
use figcraft_doc::proto::{self, Action};
use figcraft_doc::{BoardItem, Document, Node, NodeId, NodeKind, PropDef};
use serde_json::Value;

use super::branches::WINDOW;
use crate::cmd::file::import_ids::Renames;

/// What [`added`] and [`restored`] give: the document with its new ids, and the highest of them.
pub(crate) struct Rekeyed {
    pub doc: Document,
    pub last: NodeId,
}

const FULL: &str = "no id space is left for what the branch adds";

/// `head` (a branch of `base`) with what it adds under new ids in client space `client`, from
/// `start` up and above every id `main` has there. A branch made outside the session
/// (`in_session` false) renames every layer, numbered style, variable or collection
/// (`S:<n>`, `VariableID:<n>`, `VariableCollectionId:<n>`; library copies keep their ids) and
/// comment thread it adds; one made in the session only those outside the space, whose id main
/// already uses, or whose number lies below the window above main's next id there (where the
/// session makes the branch's own ids): one main made and deleted, or one made outside the
/// session that a branch can still hold, through a version saved before it was updated from main
/// for instance.
/// `Ok(None)`: nothing to rename. `Err`: the space has no room (`start` is `None`).
pub(crate) fn added(
    base: &Document,
    head: &Document,
    main: &Document,
    client: u32,
    in_session: bool,
    start: Option<NodeId>,
) -> Result<Option<Rekeyed>, String> {
    wanted(base, head, main, client, in_session).rename(head, main, client, start)
}

/// Git copies have no reserved client range. Keep non-colliding additions
/// stable. A replacement must be unused even in the ancestor and incoming
/// copy, since those ids still participate in the three-way comparison, and in
/// every saved branch version. An incoming branch or version that holds what is
/// renamed is renamed with it. A style, variable or collection both sides added
/// alike stays one.
/// Returns theirs renamed and what was renamed (under its old ids).
pub(super) fn independent(
    base: &Document,
    local: &figcraft_format::Loaded,
    remote: &mut figcraft_format::Loaded,
) -> Result<Option<(Rekeyed, Wanted)>, String> {
    let (ours, theirs) = (&local.doc, &remote.doc);
    let client = ours.client_id();
    let mut collisions = wanted(base, theirs, ours, client, false);
    collisions.styles.retain(|id| ours.styles.iter().any(|s| s.id == *id));
    collisions.variables.retain(|id| ours.variables.get_by_id(id).is_some());
    collisions.collections.retain(|id| ours.variables.collection_by_id(id).is_some());
    collisions.comments.retain(|id| ours.comments.iter().any(|c| c.id == *id));
    // Restoring either history keeps today's comments. Compare layer
    // identities even when neither layer is still live.
    // A single-user allocator owns every space, including numbers from
    // branches already merged into the main file.
    let owns = |n: u64| client == 0 || space_of(n) == client;
    let mut highest = None;
    let mut reserve = |doc: &Document| {
        for d in std::iter::once(doc).chain(doc.published.as_deref().map(|p| p.doc.as_ref())) {
            highest = highest.max(numbers(d).filter(|n| owns(*n)).max());
            if owns(d.next_id().0) {
                highest = highest.max(d.next_id().0.checked_sub(1));
            }
        }
    };
    reserve(base);
    let mut identities = |file: &figcraft_format::Loaded| -> Result<_, String> {
        for branch in &file.branches {
            reserve(&branch.base);
            reserve(&branch.head);
        }
        let mut layers = BTreeMap::new();
        let mut visit = |doc: &Document| {
            reserve(doc);
            for node in doc.nodes().filter(|n| !base.contains(n.id)) {
                // Undo may reuse a number within one file. It matters only
                // when the other file also has a claim on that number.
                let identity = layers.entry(node.id).or_insert(Some(node.guid));
                if *identity != Some(node.guid) {
                    *identity = None;
                }
            }
        };
        visit(&file.doc);
        for v in file.versions.iter().chain(file.branches.iter().flat_map(|b| &b.versions)) {
            visit(&*v.document().map_err(|e| e.to_string())?);
        }
        Ok(layers)
    };
    let local_layers = identities(local)?;
    collisions.nodes.clear();
    for (id, incoming) in identities(remote)? {
        let Some(local) = local_layers.get(&id) else { continue };
        let (Some(a), Some(b)) = (local, incoming) else {
            return Err(format!("layer {} has different identities in saved snapshots", id.0));
        };
        if a.is_zero() || *a != b {
            collisions.nodes.push(id);
        }
    }
    let start = highest.unwrap_or(0).checked_add(1).map(NodeId);
    let (branches, versions) = (&mut remote.branches, &mut remote.versions);
    // Alike on both sides: one asset, unless something it names is renamed.
    let mut styles = take_alike(&mut collisions.styles, |id| theirs.style(id) == ours.style(id));
    let mut variables = take_alike(&mut collisions.variables, |id| theirs.variables.get_by_id(id) == ours.variables.get_by_id(id));
    let mut collections = take_alike(&mut collisions.collections, |id| theirs.variables.collection_by_id(id) == ours.variables.collection_by_id(id));
    let allocation_space = start.filter(|_| client == 0).map_or(client, |id| space_of(id.0));
    let ids = loop {
        let mut ids = Ids::new(ours, allocation_space, start);
        ids.give(&collisions)?;
        let renamed = ids.applied(theirs);
        let count = styles.len() + variables.len() + collections.len();
        collisions.styles.extend(take_alike(&mut styles, |id| renamed.style(id) != ours.style(id)));
        collisions.variables.extend(take_alike(&mut variables, |id| renamed.variables.get_by_id(id) != ours.variables.get_by_id(id)));
        collisions
            .collections
            .extend(take_alike(&mut collections, |id| renamed.variables.collection_by_id(id) != ours.variables.collection_by_id(id)));
        if count == styles.len() + variables.len() + collections.len() {
            break ids;
        }
    };
    let Some(last) = ids.last() else {
        return Ok(highest.filter(|n| *n >= ours.next_id().0).map(|n| (Rekeyed { doc: theirs.clone(), last: NodeId(n) }, collisions)));
    };
    let remap = |doc: &Document| {
        let mut copy = ids.applied(doc);
        copy.reserve_ids(last);
        Arc::new(copy)
    };
    let holds = |d: &Document| {
        collisions.nodes.iter().any(|id| d.contains(*id))
            || d.styles.iter().any(|s| ids.styles.contains_key(&s.id))
            || collisions.variables.iter().any(|id| d.variables.get_by_id(id).is_some())
            || collisions.collections.iter().any(|id| d.variables.collection_by_id(id).is_some())
            || d.comments.iter().any(|c| ids.comments.contains_key(&c.id))
    };
    let renamed_version = |v: &figcraft_format::Version, snapshot: &Document| {
        let mut updated = figcraft_format::Version::new(v.id.clone(), &v.name, &v.description, v.time, remap(snapshot));
        updated.auto = v.auto;
        updated
    };
    // The file's own history: restoring a version keeps today's comments, which
    // must not land on whatever kept one of its old ids.
    for v in versions {
        let snapshot = v.document().map_err(|e| e.to_string())?;
        if holds(&snapshot) {
            *v = renamed_version(v, &snapshot);
        }
    }
    for branch in branches {
        // Branches created or updated after the addition share the main
        // document's identity. Keep their saved snapshots in the same space.
        if holds(&branch.base) || holds(&branch.head) {
            branch.base = remap(&branch.base);
            branch.head = remap(&branch.head);
        }
        for v in &mut branch.versions {
            let snapshot = v.document().map_err(|e| e.to_string())?;
            if holds(&snapshot) {
                *v = renamed_version(v, &snapshot);
            }
        }
    }
    Ok(Some((Rekeyed { doc: ids.applied(theirs), last }, collisions)))
}

/// Move the ids `alike` picks out of `ids`.
fn take_alike(ids: &mut Vec<String>, alike: impl Fn(&str) -> bool) -> Vec<String> {
    let (taken, kept) = std::mem::take(ids).into_iter().partition(|id| alike(id));
    *ids = kept;
    taken
}

/// What [`added`] renames.
fn wanted(base: &Document, head: &Document, main: &Document, client: u32, in_session: bool) -> Wanted {
    // Every number main may have handed out in the space lies below `handed`; a branch made in the
    // session makes its own from the window above it, so anything under that came from elsewhere.
    let next = main.next_id().0;
    let handed = highest_in(main, client).map_or(0, |h| h.saturating_add(1)).max(if space_of(next) == client { next } else { 0 });
    let floor = handed.saturating_add(WINDOW);
    let renamed = |n: u64, on_main: bool| !in_session || space_of(n) != client || on_main || n < floor;
    let numbered = |id: &str, prefix: &str, on_main: bool| id_number(id, prefix).is_some_and(|n| renamed(n, on_main));
    let styles = head.styles.iter().filter(|st| base.style(&st.id).is_none());
    let vars = head.variables.variables.iter().filter(|v| base.variables.get_by_id(&v.id).is_none());
    let colls = head.variables.collections.iter().filter(|c| base.variables.collection_by_id(&c.id).is_none());
    let has_comment = |d: &Document, id: u64| d.comments.iter().any(|c| c.id == id);
    Wanted {
        nodes: head.ids().filter(|n| !base.contains(*n) && renamed(n.0, main.contains(*n))).collect(),
        styles: styles.filter(|st| numbered(&st.id, STYLE_ID_PREFIX, main.style(&st.id).is_some())).map(|st| st.id.clone()).collect(),
        variables: vars.filter(|v| numbered(&v.id, VARIABLE_ID_PREFIX, main.variables.get_by_id(&v.id).is_some())).map(|v| v.id.clone()).collect(),
        collections: colls
            .filter(|c| numbered(&c.id, COLLECTION_ID_PREFIX, main.variables.collection_by_id(&c.id).is_some()))
            .map(|c| c.id.clone())
            .collect(),
        comments: head.comments.iter().map(|c| c.id).filter(|id| !has_comment(base, *id) && renamed(*id, has_comment(main, *id))).collect(),
    }
}

/// The saved `versions` of a branch of `base` made outside the session (`head` as it was), as it
/// is first updated from `main` in the session and moves into client space `client`. Each version
/// keeps its design as saved; only what it adds is renamed as [`added`] renames `head` from
/// `start` up: under the same new id wherever the head has it too, so a layer keeps one id (and
/// its comments) across the branch and its history, and above those where only versions have it.
/// A version saved before the update and restored after it then never holds an id main gives
/// another layer, style, variable or comment. Restored, a version makes its ids above `above` and
/// above every id given. Also the highest id given (`None`: none). Versions that can't be read
/// stay as they are.
pub(crate) fn versions(
    base: &Document,
    head: &Document,
    main: &Document,
    client: u32,
    start: Option<NodeId>,
    above: NodeId,
    versions: &[figcraft_format::Version],
) -> Result<(Vec<figcraft_format::Version>, Option<NodeId>), String> {
    let docs: Vec<Option<Arc<Document>>> = versions.iter().map(|v| v.document().ok()).collect();
    let mut ids = Ids::new(main, client, start);
    // The head first, as [`added`] numbers it.
    ids.give(&wanted(base, head, main, client, false))?;
    for doc in docs.iter().flatten() {
        ids.give(&wanted(base, doc, main, client, false))?;
    }
    let top = ids.last().map_or(NodeId(above.0.saturating_sub(1)), |l| l.max(NodeId(above.0.saturating_sub(1))));
    let out = versions
        .iter()
        .zip(docs)
        .map(|(v, doc)| {
            let Some(doc) = doc else { return v.clone() };
            let mut doc = ids.applied(&doc);
            doc.set_client_id(client);
            doc.reserve_ids(top);
            let mut out = figcraft_format::Version::new(v.id.clone(), &v.name, &v.description, v.time, Arc::new(doc));
            out.auto = v.auto;
            out
        })
        .collect();
    Ok((out, ids.last()))
}

/// `merged` (the main file `main` with a branch made outside the session merged into it) with
/// the layers it has that main doesn't and that lie outside client space `client` (layers of the
/// branch's base that main deleted and the merge brings back) under new ids in that space, from
/// `start` up. References to them anywhere in the file follow.
pub(crate) fn restored(main: &Document, merged: &Document, client: u32, start: Option<NodeId>) -> Result<Option<Rekeyed>, String> {
    let want = Wanted { nodes: merged.ids().filter(|n| !main.contains(*n) && space_of(n.0) != client).collect(), ..Wanted::default() };
    want.rename(merged, main, client, start)
}

/// What to give new ids: layers, styles, variables, collections and comment threads.
#[derive(Default)]
pub(super) struct Wanted {
    pub(super) nodes: Vec<NodeId>,
    pub(super) styles: Vec<String>,
    pub(super) variables: Vec<String>,
    pub(super) collections: Vec<String>,
    comments: Vec<u64>,
}

impl Wanted {
    /// `doc` with everything wanted under new numbers in client space `client`, from `start` up
    /// and above every number `main` uses there.
    fn rename(self, doc: &Document, main: &Document, client: u32, start: Option<NodeId>) -> Result<Option<Rekeyed>, String> {
        let mut ids = Ids::new(main, client, start);
        ids.give(&self)?;
        Ok(ids.last().map(|last| Rekeyed { doc: ids.applied(doc), last }))
    }
}

/// New ids handed out in one client space, and what each replaces.
struct Ids {
    client: u32,
    /// The next number to give (`None`: the space has no room).
    next: Option<u64>,
    last: Option<u64>,
    nodes: BTreeMap<NodeId, NodeId>,
    styles: BTreeMap<String, String>,
    variables: BTreeMap<String, String>,
    collections: BTreeMap<String, String>,
    comments: BTreeMap<u64, u64>,
}

impl Ids {
    /// Giving numbers in `client` from `start` up, above every number `main` uses there (what an
    /// earlier merge brought in).
    fn new(main: &Document, client: u32, start: Option<NodeId>) -> Self {
        let next = start.map(|s| highest_in(main, client).map_or(s.0, |h| s.0.max(h.saturating_add(1))));
        Self {
            client,
            next,
            last: None,
            nodes: BTreeMap::new(),
            styles: BTreeMap::new(),
            variables: BTreeMap::new(),
            collections: BTreeMap::new(),
            comments: BTreeMap::new(),
        }
    }

    fn fresh(&mut self) -> Result<u64, String> {
        let n = self.next.filter(|n| space_of(*n) == self.client).ok_or(FULL)?;
        self.next = Some(n.checked_add(1).ok_or(FULL)?);
        self.last = Some(n);
        Ok(n)
    }

    /// A new id for everything in `want` that has none yet.
    fn give(&mut self, want: &Wanted) -> Result<(), String> {
        for n in &want.nodes {
            if !self.nodes.contains_key(n) {
                let m = NodeId(self.fresh()?);
                self.nodes.insert(*n, m);
            }
        }
        for (list, prefix) in [(&want.styles, STYLE_ID_PREFIX), (&want.variables, VARIABLE_ID_PREFIX), (&want.collections, COLLECTION_ID_PREFIX)] {
            for id in list {
                if !self.entries(prefix).contains_key(id) {
                    let m = format!("{prefix}{}", self.fresh()?);
                    self.entries(prefix).insert(id.clone(), m);
                }
            }
        }
        for c in &want.comments {
            if !self.comments.contains_key(c) {
                let m = self.fresh()?;
                self.comments.insert(*c, m);
            }
        }
        Ok(())
    }

    fn entries(&mut self, prefix: &str) -> &mut BTreeMap<String, String> {
        match prefix {
            STYLE_ID_PREFIX => &mut self.styles,
            VARIABLE_ID_PREFIX => &mut self.variables,
            _ => &mut self.collections,
        }
    }

    /// The highest id given.
    fn last(&self) -> Option<NodeId> {
        self.last.map(NodeId)
    }

    /// `doc` with everything given renamed, and every reference to it.
    fn applied(&self, doc: &Document) -> Document {
        let mut out = if self.styles.is_empty() && self.variables.is_empty() && self.collections.is_empty() {
            doc.clone()
        } else {
            Renames::from_maps(self.styles.clone(), self.variables.clone(), self.collections.clone()).applied(doc)
        };
        for c in &mut out.comments {
            if let Some(m) = self.comments.get(&c.id) {
                c.id = *m;
            }
        }
        rename_layers(&mut out, &self.nodes);
        if !self.nodes.is_empty() || !self.variables.is_empty() {
            let replace = |url: &str| match figcraft_doc::md_target(url)? {
                figcraft_doc::MdTarget::Layer(id) => self.nodes.get(&id).map(|new| new.link()),
                figcraft_doc::MdTarget::Variable(id) => self.variables.get(&id).map(|new| format!("{}{new}", figcraft_doc::MD_VARIABLE_LINK)),
                figcraft_doc::MdTarget::Bad => None,
            };
            let documents: Vec<_> = out.nodes().filter(|n| n.markdown.is_some()).map(|n| n.id).collect();
            for id in documents {
                let Some(node) = out.node_mut(id) else { continue };
                let Some(source) = &node.markdown else { continue };
                if let Some(updated) = figcraft_doc::md_rewrite_links(source, replace) {
                    node.markdown = Some(updated.into());
                }
                // Branches and versions open without rebuilding text runs.
                for child in node.children.clone() {
                    if let Some(text) = out.node_mut(child).and_then(|n| n.kind.text_mut()) {
                        for run in &mut text.runs {
                            if let Some(url) = run.style.link.as_deref().and_then(replace) {
                                run.style.link = Some(url);
                            }
                        }
                    }
                }
            }
        }
        out
    }
}

/// The highest number `doc` uses in client space `client` (layers, styles, variables, collections,
/// modes, comments).
pub(super) fn highest_in(doc: &Document, client: u32) -> Option<u64> {
    numbers(doc).filter(|n| space_of(*n) == client).max()
}

fn numbers(doc: &Document) -> impl Iterator<Item = u64> + '_ {
    let modes = doc.variables.collections.iter().flat_map(|c| c.modes.iter().filter_map(|m| mode_number(&m.id)));
    allocated_ids(doc).map(|(n, _)| n).chain(modes)
}

/// Numbered ids, distinguished by which document table owns them.
pub(super) fn allocated_ids(doc: &Document) -> impl Iterator<Item = (u64, &'static str)> + '_ {
    let nodes = doc.ids().map(|id| id.0);
    let comments = doc.comments.iter().map(|c| c.id);
    let styles = doc.styles.iter().filter_map(|s| id_number(&s.id, STYLE_ID_PREFIX));
    let vars = doc.variables.variables.iter().filter_map(|v| id_number(&v.id, VARIABLE_ID_PREFIX));
    let colls = doc.variables.collections.iter().filter_map(|c| id_number(&c.id, COLLECTION_ID_PREFIX));
    nodes
        .map(|n| (n, "layer"))
        .chain(comments.map(|n| (n, "comment")))
        .chain(styles.map(|n| (n, "style")))
        .chain(vars.map(|n| (n, "variable")))
        .chain(colls.map(|n| (n, "collection")))
}

/// Rename the layers of `doc` by `map`, and every place that names a layer.
fn rename_layers(doc: &mut Document, map: &BTreeMap<NodeId, NodeId>) {
    if map.is_empty() {
        return;
    }
    let to = |id: &mut NodeId| {
        if let Some(m) = map.get(id) {
            *id = *m;
        }
    };
    // Instance-swap property values are layer ids in JSON: the properties that are, by main.
    let swaps = |component: NodeId| -> Vec<String> {
        match doc.node(component).map(|c| &c.kind) {
            Some(NodeKind::Component { props, .. }) => {
                props.iter().filter(|(_, d)| matches!(d, PropDef::InstanceSwap { .. })).map(|(k, _)| k.clone()).collect()
            }
            _ => Vec::new(),
        }
    };
    let mut nodes = Vec::new();
    for arc in doc.ids().filter_map(|id| doc.node_arc(id)) {
        let mut n = (**arc).clone();
        let keys = match &n.kind {
            NodeKind::Instance { component, .. } => swaps(*component),
            _ => Vec::new(),
        };
        rename_in_node(&mut n, map, &keys);
        let id = n.id;
        // Layers that name nothing renamed keep their allocation (and compare as unchanged).
        let kept = n == **arc;
        nodes.push((id, if kept { arc.clone() } else { Arc::new(n) }));
    }
    let next = doc.next_id();
    doc.set_raw_nodes(nodes, next);
    doc.pages.iter_mut().for_each(to);
    if let Some(p) = doc.current_page.as_mut() {
        to(p);
    }
    for c in &mut doc.comments {
        to(&mut c.page);
        if let Some(a) = c.anchor.as_mut() {
            to(a);
        }
    }
    doc.dev_snapshots = std::mem::take(&mut doc.dev_snapshots)
        .into_iter()
        .map(|(mut k, snap)| {
            to(&mut k);
            let nodes = snap
                .nodes
                .iter()
                .map(|n| {
                    let mut c = (**n).clone();
                    rename_in_node(&mut c, map, &[]);
                    Arc::new(c)
                })
                .collect();
            (k, Arc::new(figcraft_doc::DevSnapshot { nodes }))
        })
        .collect();
    doc.timelines = std::mem::take(&mut doc.timelines)
        .into_iter()
        .map(|(mut k, v)| {
            to(&mut k);
            (k, v)
        })
        .collect();
    let rename_votes = |ballots: &mut figcraft_doc::Ballots, scope: &mut figcraft_doc::VoteScope| {
        ballots.values_mut().flatten().for_each(to);
        if let figcraft_doc::VoteScope::Only { ids } = scope {
            ids.iter_mut().for_each(to);
        }
    };
    if let Some(v) = doc.vote.as_mut() {
        rename_votes(&mut doc.votes, &mut v.scope);
    } else {
        doc.votes.values_mut().flatten().for_each(to);
    }
    for r in &mut doc.vote_history {
        rename_votes(&mut r.ballots, &mut r.vote.scope);
    }
    let libs = Arc::make_mut(&mut doc.libraries);
    if let Some(s) = libs.store.as_mut() {
        to(s);
    }
    for c in &mut libs.components {
        to(&mut c.root);
        c.ids.values_mut().for_each(to);
    }
    for marked in [&mut libs.stickers.pages, &mut libs.stickers.components] {
        *marked = std::mem::take(marked)
            .into_iter()
            .map(|mut id| {
                to(&mut id);
                id
            })
            .collect();
    }
    // Paint and text styles keep paints of their own: a pattern in one tiles a layer too.
    for st in &mut doc.styles {
        match &mut st.kind {
            figcraft_doc::StyleKind::Paint { paints } => paints.iter_mut().for_each(|p| rename_pattern(&mut p.kind, map)),
            figcraft_doc::StyleKind::Text { style, .. } => rename_text_paints(style, map),
            _ => {}
        }
    }
    let renamed: Vec<NodeId> = map.values().copied().collect();
    doc.mark_dirty(renamed);
}

/// Rename the layers `n` names (and its own id) by `map`. `swaps`: its instance-swap properties.
fn rename_in_node(n: &mut Node, map: &BTreeMap<NodeId, NodeId>, swaps: &[String]) {
    let to = |id: &mut NodeId| {
        if let Some(m) = map.get(id) {
            *id = *m;
        }
    };
    to(&mut n.id);
    if let Some(p) = n.parent.as_mut() {
        to(p);
    }
    n.children.iter_mut().for_each(to);
    if let Some(s) = n.source.as_mut() {
        to(s);
    }
    match &mut n.kind {
        NodeKind::Instance { component, props } => {
            to(component);
            for k in swaps {
                if let Some(v) = props.get_mut(k) {
                    rename_value(v, map);
                }
            }
        }
        NodeKind::Component { props, .. } => {
            for d in props.values_mut() {
                match d {
                    PropDef::InstanceSwap { default, preferred } => {
                        to(default);
                        preferred.iter_mut().for_each(to);
                    }
                    PropDef::Slot { preferred, .. } => preferred.iter_mut().for_each(to),
                    _ => {}
                }
            }
        }
        NodeKind::Page { flows, .. } => flows.iter_mut().for_each(|f| to(&mut f.start)),
        // Characters carry paints of their own: the text's style and each range's.
        NodeKind::Text(t) => {
            let styles = std::iter::once(&t.style).chain(t.runs.iter().map(|r| &r.style));
            if styles.flat_map(|s| s.fills.iter().flatten()).any(|p| names_pattern(&p.kind, map)) {
                let t = &mut **t;
                rename_text_paints(&mut t.style, map);
                t.runs.iter_mut().for_each(|r| rename_text_paints(&mut r.style, map));
            }
        }
        NodeKind::Vector { network } => {
            let named = |p: &figcraft_color::Paint| matches!(&p.kind, PaintKind::Pattern(pt) if map.contains_key(&NodeId(pt.source)));
            if network.regions.iter().filter_map(|r| r.fills.as_deref()).flatten().any(named) {
                for p in network.regions.iter_mut().filter_map(|r| r.fills.as_mut()).flatten() {
                    rename_pattern(&mut p.kind, map);
                }
            }
        }
        _ => {}
    }
    for it in &mut n.interactions {
        proto::walk_mut(&mut it.actions, &mut |a| {
            if let Action::Navigate { dest, .. }
            | Action::ScrollTo { dest, .. }
            | Action::OpenOverlay { dest, .. }
            | Action::SwapOverlay { dest }
            | Action::ChangeTo { dest }
            | Action::Video { dest, .. } = a
            {
                to(dest);
            }
        });
    }
    for m in &mut n.measurements {
        if let Some(t) = m.to.as_mut() {
            to(t);
        }
    }
    for p in n.fills.iter_mut().chain(n.strokes.iter_mut()) {
        rename_pattern(&mut p.kind, map);
    }
    match n.board.as_mut() {
        Some(BoardItem::Connector(c)) => {
            for end in [&mut c.from, &mut c.to] {
                if let figcraft_doc::End::Node { node, .. } = end {
                    to(node);
                }
            }
        }
        Some(BoardItem::Label { connector }) => to(connector),
        Some(BoardItem::Stamp { on, .. } | BoardItem::Sticker { on, .. }) => {
            if let Some(o) = on.as_mut() {
                to(o);
            }
        }
        Some(BoardItem::Tape { outline, print, .. }) => {
            for part in [outline, print].into_iter().flatten() {
                to(part);
            }
        }
        Some(BoardItem::MindNode { kept_hidden, .. }) => {
            *kept_hidden = std::mem::take(kept_hidden)
                .into_iter()
                .map(|mut k| {
                    to(&mut k);
                    k
                })
                .collect();
        }
        _ => {}
    }
}

/// Whether `kind` is a pattern tiling a layer `map` renames.
fn names_pattern(kind: &PaintKind, map: &BTreeMap<NodeId, NodeId>) -> bool {
    matches!(kind, PaintKind::Pattern(pt) if map.contains_key(&NodeId(pt.source)))
}

/// Rename the pattern sources among the fills of characters styled `style`.
fn rename_text_paints(style: &mut figcraft_doc::TextStyle, map: &BTreeMap<NodeId, NodeId>) {
    style.fills.iter_mut().flatten().for_each(|p| rename_pattern(&mut p.kind, map));
}

fn rename_pattern(kind: &mut PaintKind, map: &BTreeMap<NodeId, NodeId>) {
    if let PaintKind::Pattern(pt) = kind
        && let Some(m) = map.get(&NodeId(pt.source))
    {
        pt.source = m.0;
    }
}

/// An instance-swap value (a layer id, as a number or as text) renamed by `map`, in the same form.
fn rename_value(v: &mut Value, map: &BTreeMap<NodeId, NodeId>) {
    let Some(id) = crate::params::id_of(v) else { return };
    let Some(m) = map.get(&id) else { return };
    *v = if v.is_string() { Value::String(m.0.to_string()) } else { Value::from(m.0) };
}
