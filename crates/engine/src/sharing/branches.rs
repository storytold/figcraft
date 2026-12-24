//! Branches of a file: a copy of the document to work on separately (in its own tab), reviewed
//! against the main file and merged back. A branch remembers the main document as it was when
//! the branch was made or last updated from main (its base); [`figcraft_collab::merge`] compares
//! both sides with it. Branches are saved in the main file ([`figcraft_format::Branch`]); a
//! branch tab's edits and its own version history go into its branch ([`sync`]) and are saved with
//! the main file. Merging adds a version to the main file's history; the branch keeps its own.
//!
//! In a live session whose server supports shared branches, branches sync across everyone in the
//! session (creation, edits, updates from main, merge and archive) so any editor can open, edit,
//! review and merge a peer's branch. On older servers without shared branches a branch stays with
//! the person who made it. Merging is one edit of the session document, which syncs to everyone
//! like any other. Each editor allocates new branch ids in their own client space, far above the
//! ids the main file makes there ([`WINDOW`]). What a branch made outside the session adds (layers,
//! styles, variables, comments, in another id space) gets new ids there as it merges
//! ([`super::branch_ids`]).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

pub use figcraft_collab::merge::Side;
use figcraft_collab::merge::{self, Conflict, Key, Plan};
use figcraft_collab::{Change, Entry, Prop, Target};
use figcraft_doc::ids::space_of;
use figcraft_doc::plugin_store::{MAX_PLUGIN_STORES, plugin_store_refusal};
use figcraft_doc::{Document, NodeId, PublishedLibrary};
use figcraft_format::Branch;
pub use figcraft_format::BranchState;
use serde::Serialize;
use serde_json::{Value, json};

use crate::cmd::CommandSpec;
use crate::devcompare::{self, ChangeKind, LayerChange, PropChange};
use crate::params::{get, string};
use crate::{DocState, EngineError, Result, Session, bad, normalize, spec};

/// Merge independently saved copies of a design. Both copies may have allocated
/// the same ids since the fork. Move incoming additions and their references
/// above the ids in all three copies before comparing properties. Incoming
/// embedded branches and saved versions that hold those additions follow the
/// same mapping.
pub fn merge_documents(base: &Document, local_file: &figcraft_format::Loaded, remote_file: &mut figcraft_format::Loaded) -> Result<Document> {
    let (ours, theirs) = (&local_file.doc, &remote_file.doc);
    // A later merge from a branch whose ids changed can otherwise apply an
    // edit to an unrelated layer that still occupies the old number.
    for node in base.nodes() {
        if [ours, theirs].iter().any(|doc| doc.node(node.id).is_some_and(|n| n.guid != node.guid)) {
            return Err(EngineError::Other(format!("layer {} has changed identity", node.id.0)));
        }
    }
    for side in [ours, theirs] {
        check_moved_assets(base, side)?;
    }
    let renamed = super::branch_ids::independent(base, local_file, remote_file).map_err(EngineError::Other)?;
    let theirs = &remote_file.doc;
    let incoming = renamed.as_ref().map_or(theirs, |(r, _)| &r.doc);
    let plan = merge::plan(base, incoming, ours).map_err(|e| EngineError::Other(e.to_string()))?;
    let (mut merged, touched) = plan.merge(ours, Side::Branch, &|_| None).map_err(|e| EngineError::Other(e.to_string()))?;
    if let Some((r, moved)) = &renamed {
        merged.reserve_ids(r.last);
        record_moved_assets(&mut merged, ours, theirs, moved)?;
    }
    // Past these limits a file keeps only some of its plugin data.
    let stores = &merged.plugin_data;
    if stores.len() > MAX_PLUGIN_STORES || stores.iter().any(|(id, data)| plugin_store_refusal(id, data).is_some()) {
        return Err(EngineError::Other("the merged file would hold more plugin data than it can keep".into()));
    }
    // In-app branches have their own names and opening pages. Independent
    // copies share these fields. Publications live outside the merge plan too.
    merged.name = file_field("name", &base.name, &ours.name, &incoming.name)?;
    let choice = crate::cmd::page::opening_choice;
    let opening = file_field("opening page", &choice(base), &choice(ours), &choice(incoming))?;
    merged.current_page = opening.or_else(|| ours.current_page.filter(|id| merged.pages.contains(id))).or_else(|| merged.first_page());
    // PublishedLibrary's PartialEq only compares manifests. Two concurrent
    // publishes can have identical version counters and different content.
    let publication = |doc: &Document| {
        doc.published
            .as_ref()
            .map(|p| figcraft_format::to_json(&p.doc).map(|value| (p.manifest.clone(), value)))
            .transpose()
            .map_err(|e| EngineError::Other(e.to_string()))
    };
    let (original, local, remote) = (publication(base)?, publication(ours)?, publication(incoming)?);
    let publisher = if local == original {
        incoming
    } else if remote != original && local != remote {
        return Err(EngineError::Other("conflicting published library snapshots".into()));
    } else {
        ours
    };
    merged.published = publisher.published.clone();
    // A publication names what it published by number. Check the final design
    // so that neither incoming edits nor renumbering can reuse that number.
    if let Some(publication) = merged.published.as_deref() {
        let components = published_layers(publication);
        let moved = local == original && renamed.as_ref().is_some_and(|(_, ids)| ids.nodes.iter().any(|id| components.contains_key(id)));
        if moved || different_layers(&components, base, &merged) || claims_another(publication, base, publisher, &merged) {
            return Err(EngineError::Other("conflicting published library: it would name the other side's layers or assets".into()));
        }
    }
    merged.mark_dirty(touched);
    normalize(&mut merged, ours);
    if let Some(problem) = merged.validate().first() {
        return Err(EngineError::Other(format!("invalid merged design: {problem}")));
    }
    Ok(merged)
}

/// Document plugin data under which a Git merge records the style, variable and collection ids
/// that two copies had both given out, each with what kept the id (`<id>@<content>`).
pub(crate) const MOVED_ASSETS: &str = "figcraft.merge";

/// The content of the style, variable or collection `id`, as a short token.
fn asset_token(doc: &Document, id: &str) -> Result<Option<String>> {
    let json = if let Some(style) = doc.styles.iter().find(|s| s.id == id) {
        serde_json::to_vec(style)
    } else if let Some(variable) = doc.variables.get_by_id(id) {
        serde_json::to_vec(variable)
    } else if let Some(collection) = doc.variables.collection_by_id(id) {
        serde_json::to_vec(collection)
    } else {
        return Ok(None);
    };
    let json = json.map_err(|e| EngineError::Other(e.to_string()))?;
    // FNV-1a: stored in files, so it must not change between builds.
    let hash = json.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3));
    Ok(Some(format!("{hash:016x}")))
}

// Assets have no layer GUID. Where a merge since `base` moved one off an id,
// `base` may be from the line it came from: then its references by that number
// mean the moved asset, so only a base holding what kept the number can be used.
fn check_moved_assets(base: &Document, side: &Document) -> Result<()> {
    let Some(records) = side.plugin_data.get(MOVED_ASSETS) else { return Ok(()) };
    let known = base.plugin_data.get(MOVED_ASSETS);
    for record in records.keys().filter(|r| known.is_none_or(|k| !k.contains_key(*r))) {
        let Some((id, kept)) = record.rsplit_once('@') else { continue };
        if asset_token(base, id)?.is_some_and(|token| token != kept) {
            return Err(EngineError::Other(format!("ambiguous asset id {id} after renumbering")));
        }
    }
    Ok(())
}

fn record_moved_assets(merged: &mut Document, ours: &Document, theirs: &Document, moved: &super::branch_ids::Wanted) -> Result<()> {
    for id in moved.styles.iter().chain(&moved.variables).chain(&moved.collections) {
        if let Some(token) = asset_token(ours, id)? {
            // A token shared by both original assets cannot identify which
            // line of development a later base came from.
            let kept = if asset_token(theirs, id)?.as_deref() == Some(&token) { "" } else { &token };
            merged.plugin_data.entry(MOVED_ASSETS.into()).or_default().insert(format!("{id}@{kept}"), String::new());
        }
    }
    Ok(())
}

fn published_layers(publication: &PublishedLibrary) -> BTreeMap<NodeId, figcraft_doc::NodeGuid> {
    let mut layers = BTreeMap::new();
    for component in &publication.manifest.components {
        for id in publication.doc.subtree(component.id) {
            if let Some(node) = publication.doc.node(id) {
                layers.insert(id, node.guid);
            }
        }
    }
    layers
}

fn different_layers(layers: &BTreeMap<NodeId, figcraft_doc::NodeGuid>, base: &Document, doc: &Document) -> bool {
    layers.iter().any(|(&id, &guid)| doc.node(id).is_some_and(|n| n.guid != guid || (guid.is_zero() && !base.contains(id))))
}

/// Restoring a retained version keeps the file's current publication. Even a
/// number missing from the live design can then name an unrelated component.
pub fn check_published_history(base: &Document, main: &Document, versions: &[figcraft_format::Version]) -> Result<()> {
    let Some(publication) = main.published.as_deref() else { return Ok(()) };
    let layers = published_layers(publication);
    if !layers.is_empty() {
        for v in versions {
            let doc = v.document().map_err(|e| EngineError::Other(e.to_string()))?;
            if different_layers(&layers, base, &doc) {
                return Err(EngineError::Other("conflicting published library: restoring a version would change component identity".into()));
            }
        }
    }
    Ok(())
}

/// Whether a published id would now name a different item in the merged design.
fn claims_another(publication: &PublishedLibrary, base: &Document, publisher: &Document, merged: &Document) -> bool {
    let manifest = &publication.manifest;
    // Assets have no GUID. Compare with the publisher's live assets after
    // remapping, which may include unpublished edits to the same asset.
    manifest.styles.iter().any(|s| base.style(&s.id).is_none() && merged.style(&s.id).is_some_and(|o| publisher.style(&s.id) != Some(o)))
        || manifest.variables.iter().any(|v| {
            base.variables.get_by_id(&v.id).is_none()
                && merged.variables.get_by_id(&v.id).is_some_and(|o| publisher.variables.get_by_id(&v.id) != Some(o))
        })
        || manifest.collections.iter().any(|c| {
            base.variables.collection_by_id(&c.id).is_none()
                && merged.variables.collection_by_id(&c.id).is_some_and(|o| publisher.variables.collection_by_id(&c.id) != Some(o))
        })
}

/// Check that each active embedded branch of a Git-merged `main` can still be reviewed and merged
/// in the app. Opening a branch hands out ids above the branch's own layers in its id space, so one
/// whose space `main` now uses further, or another branch has, moves to a space of its own.
/// Existing additions can share a space when their ids do not overlap.
pub fn keep_reviewable(branches: &mut [Branch], main: &Document) -> Result<()> {
    let spaces = branches.iter().flat_map(|b| [b.client, b.head.highest_id_space()]);
    let mut top = spaces.chain([main.highest_id_space()]).max().unwrap_or(0);
    let mut additions = BTreeSet::new();
    let mut clients = BTreeMap::<u32, usize>::new();
    for branch in branches.iter().filter(|b| b.state == BranchState::Active) {
        *clients.entry(branch.client).or_default() += 1;
        let old: BTreeSet<_> = super::branch_ids::allocated_ids(&branch.base).collect();
        for id in super::branch_ids::allocated_ids(&branch.head).collect::<BTreeSet<_>>().difference(&old) {
            if !additions.insert(*id) {
                return Err(EngineError::Other(format!("embedded branch {} has overlapping layer ids", branch.id)));
            }
        }
    }
    for branch in branches.iter_mut().filter(|b| b.state == BranchState::Active) {
        let shared_space = clients.get(&branch.client).is_some_and(|count| *count > 1);
        let (base, head) = (&branch.base, &branch.head);
        let refused = |why: &str| EngineError::Other(format!("embedded branch {} {why}", branch.id));
        if base.nodes().any(|n| main.node(n.id).is_some_and(|m| m.guid != n.guid)) {
            return Err(refused("has overlapping layer ids"));
        }
        let style = head.styles.iter().any(|s| base.style(&s.id).is_none() && main.style(&s.id).is_some_and(|m| m != s));
        let variable = head
            .variables
            .variables
            .iter()
            .any(|v| base.variables.get_by_id(&v.id).is_none() && main.variables.get_by_id(&v.id).is_some_and(|m| m != v));
        let collection = head
            .variables
            .collections
            .iter()
            .any(|c| base.variables.collection_by_id(&c.id).is_none() && main.variables.collection_by_id(&c.id).is_some_and(|m| m != c));
        let added = |d: &Document, id: u64| d.comments.iter().find(|c| c.id == id).cloned();
        let comment = head.comments.iter().any(|c| added(base, c.id).is_none() && added(main, c.id).is_some_and(|m| m != *c));
        if style || variable || collection || comment {
            return Err(refused("adds something under an id the merged file gave to something else"));
        }
        merge::plan(base, head, main).map_err(|e| refused(&format!("could not be reviewed: {e}")))?;
        let own = head.ids().filter(|n| space_of(n.0) == branch.client).map(|n| n.0).max();
        if branch.client != 0 && (shared_space || super::branch_ids::highest_in(main, branch.client) > own) {
            top = top.checked_add(1).ok_or_else(|| refused("has no id space left"))?;
            branch.client = top;
        }
    }
    Ok(())
}

fn file_field<T: PartialEq + Clone>(name: &str, base: &T, ours: &T, theirs: &T) -> Result<T> {
    if ours == base {
        Ok(theirs.clone())
    } else if theirs == base || ours == theirs {
        Ok(ours.clone())
    } else {
        Err(EngineError::Other(format!("conflicting edits to the file's {name}")))
    }
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "branch.create",
            "Create branch",
            "{name?}  a copy of the file to work on separately, opened in a new tab; it remembers the file as it is now (its base); in a live session it syncs to peers when the server supports shared branches → {id, name, index (its tab)}",
            false,
            create
        ),
        spec!(
            "branch.list",
            "List branches",
            "{}  the branches of the file shown (or of the file a branch tab belongs to), oldest first → [{id, name, time (Unix seconds), state: active|merged|archived, index? (its open tab)}]",
            false,
            |s, _| list(s)
        ),
        spec!("branch.open", "Open branch", "{id}  open the branch in a tab (or switch to its tab) → {index}", false, |s, p| {
            let (mi, bi) = locate(s, "branch.open", string(p, "id").as_deref())?;
            let (uid, id) = s.docs.get(mi).and_then(|m| Some((m.uid, m.branches.get(bi)?.id.clone()))).ok_or(EngineError::NoDocument)?;
            Ok(json!({"index": open_tab(s, uid, &id)?}))
        }),
        spec!(
            "branch.review",
            "Review branch",
            "{id? (default: the branch tab shown)}  what changed on the branch and on the main file since the branch was made or last updated from main, and where they conflict (the same property changed on both sides, or a layer deleted on one side and edited on the other) → {id, name, state, branch: {layers, document, truncated}, main: {…}, conflicts: [{key, id?, name, property, branch, main, deletedBy?}]}",
            false,
            |s, p| serde_json::to_value(review(s, string(p, "id").as_deref())?).map_err(|e| EngineError::Other(e.to_string()))
        ),
        spec!(
            "branch.updateFromMain",
            "Update from main",
            "{id?, resolutions? ({<conflict key>: \"branch\" | \"main\"})}  bring the main file's changes since the branch was made into the branch (a version in its history); refused while a conflict has no resolution. Not undoable (the branch tab's undo history starts over) → {updated, changes, conflicts}",
            false,
            |s, p| combine(s, p, Side::Main)
        ),
        spec!(
            "branch.merge",
            "Merge branch",
            "{id?, resolutions? ({<conflict key>: \"branch\" | \"main\"})}  merge the branch into the main file as one undo step (in a live session one edit everyone gets; refused on a view link), then archive it and show the main file; refused while a conflict has no resolution → {merged, changes, conflicts, index}",
            false,
            |s, p| combine(s, p, Side::Branch)
        ),
        spec!(
            "branch.archive",
            "Archive branch",
            "{id?}  set the branch aside without merging (it stays in the file and can still be opened) and close its tab",
            false,
            archive
        ),
    ]
}

/// Everything shown for reviewing a branch.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Review {
    pub id: String,
    pub name: String,
    pub state: BranchState,
    /// What changed on the branch since its base.
    pub branch: SideChanges,
    /// What changed on the main file since the branch's base.
    pub main: SideChanges,
    pub conflicts: Vec<ConflictRow>,
}

/// One side's changes since the base.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SideChanges {
    /// Layers added, removed or changed (property changes formatted like Inspect).
    pub layers: Vec<LayerChange>,
    /// Styles, variables, comments and file settings.
    pub document: Vec<DocChange>,
    /// More than [`devcompare::MAX_CHANGES`] layers changed: the list stops there.
    pub truncated: bool,
}

/// A document-level change: a style, variable or comment added, changed or removed, or a file
/// setting changed.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DocChange {
    pub what: String,
    pub change: ChangeKind,
}

/// A conflict, described for choosing a side.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictRow {
    /// What resolutions name it by.
    pub key: String,
    /// The layer it is about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<NodeId>,
    /// The layer, style, variable… it is about.
    pub name: String,
    /// What conflicts: a layer property ("opacity"), "layer" (deleted on one side and edited on
    /// the other), a file setting, or what the entry is ("style").
    pub property: String,
    /// What the branch has.
    pub branch: String,
    /// What the main file has.
    pub main: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deleted_by: Option<Side>,
}

/// Put each branch tab's document into its branch, so saving the main file (and its unsaved
/// state) covers the branch. Runs before every command.
pub(crate) fn sync(s: &mut Session) {
    if !s.docs.iter().any(|d| d.branch_of.is_some()) {
        return;
    }
    let mut tabs = Vec::new();
    for d in s.docs.iter_mut() {
        let Some((m, id)) = d.branch_of.clone() else { continue };
        // Versions saved, renamed or deleted on the tab since the last sync.
        let versions = std::mem::take(&mut d.versions_changed).then(|| d.versions.clone());
        tabs.push((m, id, d.document_itself().clone(), versions));
    }
    for (main, id, doc, versions) in tabs {
        let Some(ds) = s.docs.iter_mut().find(|d| d.uid == main) else { continue };
        let Some(i) = ds.branches.iter().position(|b| b.id == id && (versions.is_some() || !Arc::ptr_eq(&b.head, &doc))) else { continue };
        if let Some(b) = ds.branches_mut().get_mut(i) {
            b.head = doc;
            if let Some(v) = versions {
                b.versions = v;
            }
        }
    }
}

/// The branches of the file in tab `uid` as saving it now would write them: [`sync`] only puts a
/// branch tab's latest edits in before the next command.
pub fn current(s: &Session, uid: u64) -> Vec<Branch> {
    let Some(ds) = s.docs.iter().find(|d| d.uid == uid) else { return Vec::new() };
    let mut branches = ds.branches.clone();
    for d in &s.docs {
        let Some((_, id)) = d.branch_of.as_ref().filter(|(main, _)| *main == uid) else { continue };
        let Some(b) = branches.iter_mut().find(|b| b.id == *id) else { continue };
        b.head = d.document_itself().clone();
        if d.versions_changed {
            b.versions = d.versions.clone();
        }
    }
    branches
}

/// The tabs showing branches of the file in tab `uid`.
pub fn tabs(s: &Session, uid: u64) -> impl Iterator<Item = &DocState> {
    s.docs.iter().filter(move |t| t.branch_of.as_ref().is_some_and(|(main, _)| *main == uid))
}

/// A file whose changes would be lost, so it needs a recovery copy: in its document, its history
/// or one of its branch tabs (a branch tab's edits are saved with its main file, so the tab has no
/// copy of its own).
pub fn needs_copy(s: &Session, d: &DocState) -> bool {
    d.branch_of.is_none() && (d.is_dirty() || tabs(s, d.uid).any(DocState::is_dirty))
}

/// What a recovery copy of `d` holds: the document itself (not a version or live text preview
/// shown in its place: a crash during a preview must bring the file back, not the version),
/// its version history and its branches as they are now ([`current`]).
pub fn recovery_copy(s: &Session, d: &DocState) -> (Arc<Document>, Vec<figcraft_format::Version>, Vec<Branch>) {
    (d.document_itself().clone(), d.versions.clone(), current(s, d.uid))
}

/// The file a recovery copy of `d` is of, as the note kept beside the copy: its path, then (when
/// known) the file as `d` last read or wrote it, which `file.recover` takes back as `file` and
/// `stamp`, so a save refuses to replace what was written to the file since (#3470).
/// None when some of the file's images were never loaded ([`DocState::images_lost_saving_to`]):
/// the copy lacks them, so it comes back with no path rather than as a file a save would cut them
/// from.
pub fn recovery_file(d: &DocState) -> Option<String> {
    let path = d.path.as_ref().filter(|p| d.images_lost_saving_to(p).is_none())?;
    Some(match &d.on_disk {
        Some(stamp) => format!("{path}\n{}", stamp.to_text()),
        None => path.clone(),
    })
}

/// The revisions a recovery copy of `d` is of: its own and its branch tabs' (a branch tab's edits
/// change only its own revision). A new copy is due when they change.
pub fn stamp(s: &Session, d: &DocState) -> Vec<u64> {
    std::iter::once(d.revision).chain(tabs(s, d.uid).map(|t| t.revision)).collect()
}

/// The tab a save writes: the main file's for a branch tab, else the active tab.
pub fn file_tab(s: &Session) -> usize {
    s.ds().ok().and_then(|d| d.branch_of.as_ref()).and_then(|(m, _)| s.docs.iter().position(|d| d.uid == *m)).unwrap_or(s.active)
}

/// The tab showing branch `id` of the file in the tab with uid `main`.
pub fn tab_of(s: &Session, main: u64, id: &str) -> Option<usize> {
    s.docs.iter().position(|d| d.branch_of.as_ref().is_some_and(|(m, b)| *m == main && b == id))
}

/// Close the tabs showing branches of the file in the tab with uid `main` (`id`: only that
/// branch's). Their edits are already in the branches ([`sync`]).
pub(crate) fn close_tabs(s: &mut Session, main: u64, id: Option<&str>) {
    let active = s.docs.get(s.active).map(|d| d.uid);
    s.remove_tabs(|d| d.branch_of.as_ref().is_some_and(|(m, b)| *m == main && id.is_none_or(|i| i == b)));
    s.active = active.and_then(|a| s.docs.iter().position(|d| d.uid == a)).unwrap_or(s.active).min(s.docs.len().saturating_sub(1));
}

/// The main file's tab: the active tab, or the file a branch tab belongs to.
fn main_index(s: &Session, cmd: &str) -> Result<usize> {
    let ds = s.ds()?;
    let main = ds.branch_of.as_ref().map_or(ds.uid, |(m, _)| *m);
    s.docs.iter().position(|d| d.uid == main).ok_or_else(|| EngineError::Disabled(cmd.into(), "the branch's main file isn't open".into()))
}

/// The main file's tab and branch `id` in it (default: the branch the active tab shows).
pub fn locate(s: &Session, cmd: &str, id: Option<&str>) -> Result<(usize, usize)> {
    let mi = main_index(s, cmd)?;
    let id = id.map(str::to_string).or_else(|| s.ds().ok().and_then(|d| d.branch_of.as_ref()).map(|(_, b)| b.clone()));
    let id = id.ok_or_else(|| bad(cmd, "pass the branch `id`"))?;
    let bi = s.docs.get(mi).and_then(|m| m.branches.iter().position(|b| b.id == id)).ok_or_else(|| bad(cmd, format!("no branch `{id}`")))?;
    Ok((mi, bi))
}

/// Branch `bi` of the file in tab `mi`: its base, its document (from its tab when open) and the
/// main document.
pub fn documents(s: &Session, mi: usize, bi: usize) -> Option<(Arc<Document>, Arc<Document>, Arc<Document>)> {
    let m = s.docs.get(mi)?;
    let b = m.branches.get(bi)?;
    let head = tab_of(s, m.uid, &b.id).and_then(|t| s.docs.get(t)).map_or_else(|| b.head.clone(), |t| t.document_itself().clone());
    Some((b.base.clone(), head, m.document_itself().clone()))
}

/// Base, head and main of branch `bi` of the file in tab `mi` as merging it now sees them, so
/// Review and merge shows the same changes and conflicts the merge goes by. In a live session
/// where you are client `live`, a branch the session doesn't share gets what it adds under new ids
/// in your space ([`super::branch_ids::added`]); with them, the highest id given. `Ok(None)`: no
/// such branch. `Err`: your id space has no room left.
#[allow(clippy::type_complexity)]
fn for_merge(
    s: &Session,
    mi: usize,
    bi: usize,
    live: Option<u32>,
) -> std::result::Result<Option<(Arc<Document>, Arc<Document>, Arc<Document>, Option<NodeId>)>, String> {
    let Some((base, head, main)) = documents(s, mi, bi) else { return Ok(None) };
    let Some((uid, id, state)) = s.docs.get(mi).and_then(|m| Some((m.uid, m.branches.get(bi)?.id.clone(), m.branches.get(bi)?.state))) else {
        return Ok(None);
    };
    let Some(client) = live.filter(|_| state == BranchState::Active && !s.live_branch_shared(uid, &id)) else {
        return Ok(Some((base, head, main, None)));
    };
    let in_session = s.live_branch_in_session(uid, &id);
    Ok(Some(match super::branch_ids::added(&base, &head, &main, client, in_session, live_window(s, uid, client))? {
        Some(r) => (base, Arc::new(r.doc), main, Some(r.last)),
        None => (base, head, main, None),
    }))
}

fn disabled(cmd: &str, why: impl Into<String>) -> EngineError {
    EngineError::Disabled(cmd.into(), why.into())
}

/// shortcut: in a live session a branch makes ids in your own client space starting this far
/// above every id made there on the main file or its other branches, so neither side makes the
/// other's ids before the merge unless one makes 16 million first; have the server hand out
/// branch id spaces if that ever matters.
pub(super) const WINDOW: u64 = 1 << 24;

/// Where a new branch of the file in tab `main` starts making ids in your live session's client
/// space `client`: [`WINDOW`] above the main file's and every branch's next id there (`None`: the
/// space is full).
fn live_window(s: &Session, main: u64, client: u32) -> Option<NodeId> {
    let m = s.docs.iter().find(|d| d.uid == main)?;
    let tabs = s.docs.iter().filter(|d| d.branch_of.as_ref().is_some_and(|(t, _)| *t == main)).map(|d| d.doc.next_id());
    let next = m.branches.iter().map(|b| b.head.next_id()).chain(tabs).chain([m.document_itself().next_id()]);
    let top = next.filter(|n| space_of(n.0) == client).max()?;
    let start = top.0.checked_add(WINDOW)?;
    (space_of(start) == client).then_some(NodeId(start))
}

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "branch.create";
    let ds = s.ds()?;
    if ds.branch_of.is_some() {
        return Err(disabled(CMD, "this tab is a branch: make branches from the main file"));
    }
    let live = s.live_client_id(CMD, ds.uid)?;
    if ds.branches.len() >= figcraft_format::MAX_BRANCHES {
        return Err(disabled(CMD, format!("the file has the most branches it can keep ({})", figcraft_format::MAX_BRANCHES)));
    }
    let name =
        string(p, "name").map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| format!("Branch {}", ds.branches.len() + 1));
    let name = figcraft_format::clip(&name, figcraft_format::MAX_VERSION_NAME);
    let base = ds.document_itself().clone();
    let no_space = || disabled(CMD, "no id space left for a new branch");
    // In a live session: your own client space, far above the main file's ids there. Otherwise its
    // own id space, above every space the file, its live sessions and its branches used.
    let (client, start) = match live {
        Some(c) => (c, Some(live_window(s, ds.uid, c).ok_or_else(no_space)?)),
        None => {
            let top = ds.branches.iter().map(|b| b.client).chain([base.highest_id_space(), base.client_id()]).max().unwrap_or(0);
            (top.checked_add(1).ok_or_else(no_space)?, None)
        }
    };
    let mut head = (*base).clone();
    head.name = name.clone();
    head.set_client_id(client);
    if let Some(start) = start {
        head.reserve_ids(NodeId(start.0 - 1));
    }
    let id = crate::cmd::file::unique_id(|id| ds.branches.iter().any(|b| b.id == id));
    let uid = ds.uid;
    let time = crate::cmd::comment::now_secs();
    let branch =
        Branch { id: id.clone(), name: name.clone(), time, client, state: BranchState::Active, base, head: Arc::new(head), versions: Vec::new() };
    s.ds_mut()?.branches_mut().push(branch.clone());
    if live.is_some() {
        s.live_branch_base(uid, &id);
        s.live_branch_create(uid, &branch);
    }
    let index = open_tab(s, uid, &id)?;
    if let Some(tab) = s.docs.get_mut(index) {
        crate::cmd::file::add_version(tab, CREATED, "", false);
    }
    Ok(json!({"id": id, "name": name, "index": index}))
}

/// Open branch `id` of the file in the tab with uid `main` in a tab, or switch to its tab.
pub(crate) fn open_tab(s: &mut Session, main: u64, id: &str) -> Result<usize> {
    if let Some(i) = tab_of(s, main, id) {
        s.active = i;
        return Ok(i);
    }
    let live = s.live_client_id("branch.open", main)?;
    let shared = s.live_branch_shared(main, id);
    let m = s.docs.iter().find(|d| d.uid == main).ok_or(EngineError::NoDocument)?;
    let b = m.branches.iter().find(|b| b.id == id).ok_or_else(|| bad("branch.open", format!("no branch `{id}`")))?;
    let mut doc = (*b.head).clone();
    // A branch read from a file has no client id yet. On a shared branch in a live session,
    // allocate new ids in your own client space so multiple people can edit the same branch.
    let owner_client = if shared { live.unwrap_or(b.client) } else { b.client };
    doc.set_client_id(owner_client);
    // In your live session, a branch that would make ids right where the main file makes them (one
    // read from a file that made none yet, or a peer's shared branch you opened) moves up.
    if live == Some(owner_client)
        && doc.next_id().0.abs_diff(m.doc.next_id().0) < WINDOW
        && let Some(start) = live_window(s, main, owner_client)
    {
        doc.reserve_ids(NodeId(start.0 - 1));
    }
    let m = s.docs.iter_mut().find(|d| d.uid == main).ok_or(EngineError::NoDocument)?;
    let b = m.branches.iter_mut().find(|b| b.id == id).ok_or_else(|| bad("branch.open", format!("no branch `{id}`")))?;
    // The branch's own version history: the tab's versions while it is open ([`sync`]).
    let mut tab = DocState::new(doc, None).with_versions(b.versions.clone());
    tab.branch_of = Some((main, id.to_string()));
    // The same content: opening isn't an edit of the main file.
    b.head = tab.doc.clone();
    s.docs.push(tab);
    s.active = s.docs.len() - 1;
    Ok(s.active)
}

fn list(s: &Session) -> Result<Value> {
    let m = s.docs.get(main_index(s, "branch.list")?).ok_or(EngineError::NoDocument)?;
    Ok(Value::Array(
        m.branches
            .iter()
            .map(|b| {
                let mut j = json!({"id": b.id, "name": b.name, "time": b.time, "state": b.state});
                if let Some(i) = tab_of(s, m.uid, &b.id) {
                    j["index"] = json!(i);
                }
                j
            })
            .collect(),
    ))
}

fn archive(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "branch.archive";
    let (mi, bi) = locate(s, CMD, string(p, "id").as_deref())?;
    let m = s.docs.get_mut(mi).ok_or(EngineError::NoDocument)?;
    if m.branches.get(bi).is_none_or(|b| b.state != BranchState::Active) {
        return Err(disabled(CMD, "the branch was already merged or archived"));
    }
    let (uid, id) = (m.uid, m.branches.get(bi).map(|b| b.id.clone()).unwrap_or_default());
    if let Some(b) = m.branches_mut().get_mut(bi) {
        b.state = BranchState::Archived;
    }
    s.live_branch_set_state(uid, &id, BranchState::Archived);
    close_tabs(s, uid, Some(&id));
    Ok(json!({"archived": true}))
}

/// The side for each conflict key in `resolutions`.
fn resolutions(cmd: &str, p: &Value) -> Result<BTreeMap<String, Side>> {
    let Some(v) = get(p, "resolutions") else { return Ok(BTreeMap::new()) };
    let obj = v.as_object().ok_or_else(|| bad(cmd, "`resolutions` is an object: {<conflict key>: \"branch\" | \"main\"}"))?;
    obj.iter()
        .map(|(k, v)| {
            let side = v.as_str().and_then(Side::parse).ok_or_else(|| bad(cmd, format!("the resolution of `{k}` is \"branch\" or \"main\"")))?;
            Ok((k.clone(), side))
        })
        .collect()
}

/// `branch.merge` (`from` the branch into main) and `branch.updateFromMain` (`from` main into
/// the branch).
fn combine(s: &mut Session, p: &Value, from: Side) -> Result<Value> {
    let cmd = if from == Side::Branch { "branch.merge" } else { "branch.updateFromMain" };
    let (mi, bi) = locate(s, cmd, string(p, "id").as_deref())?;
    let m = s.docs.get_mut(mi).ok_or(EngineError::NoDocument)?;
    let main_uid = m.uid;
    let (id, state) = m.branches.get(bi).map(|b| (b.id.clone(), b.state)).ok_or(EngineError::NoDocument)?;
    if state != BranchState::Active {
        return Err(disabled(cmd, "the branch was merged or archived"));
    }
    let evict = if from == Side::Branch {
        crate::cmd::file::merge_evictions(m)?
    } else {
        m.end_preview();
        Vec::new()
    };
    // Merging edits the session document, which a view link (or a file on its way) can't.
    if from == Side::Branch
        && let Some(why) = s.live_read_only(main_uid)
    {
        return Err(disabled(cmd, why));
    }
    let live = s.live_client_id(cmd, main_uid)?;
    let picks = resolutions(cmd, p)?;
    // Flush any local edits on a shared branch before merging into main so the server already
    // holds every node/entry the merge brings in.
    if from == Side::Branch {
        s.live_branch_edit(main_uid, &id);
    }
    let no_ids = |why: String| disabled(cmd, format!("can't give what the branch adds ids in this live session: {why}"));
    // The branch as Review and merge shows it ([`for_merge`]), merging or updating from main.
    let (base, head, main, mut reserve) = for_merge(s, mi, bi, live).map_err(no_ids)?.ok_or(EngineError::NoDocument)?;
    // A branch of yours the session doesn't share.
    let own = live.filter(|_| !s.live_branch_shared(main_uid, &id));
    let unshared = own.filter(|_| from == Side::Branch);
    let plan = merge::plan(&base, &head, &main).map_err(|e| EngineError::Other(e.to_string()))?;
    let pick = |k: &Key| picks.get(&k.to_string()).copied();
    let open: Vec<String> = plan.unresolved(&pick).iter().map(|c| c.key.to_string()).collect();
    if !open.is_empty() {
        return Err(disabled(cmd, format!("resolve every conflict first (\"branch\" or \"main\" in `resolutions`): {}", open.join(", "))));
    }
    let into = if from == Side::Branch { &main } else { &head };
    let (mut doc, touched) = plan.merge(into, from, &pick).map_err(|e| EngineError::Other(format!("can't merge: {e}")))?;
    // Layers of the branch's base that main deleted since and the branch brings back: under new ids
    // too, unless the base was taken in this session (the server saw them deleted and takes them
    // back under their own).
    if let Some(client) = unshared.filter(|_| !s.live_branch_in_session(main_uid, &id)) {
        let start = reserve.map_or_else(|| live_window(s, main_uid, client), |l: NodeId| l.0.checked_add(1).map(NodeId));
        if let Some(r) = super::branch_ids::restored(&main, &doc, client, start).map_err(no_ids)? {
            doc = r.doc;
            let fresh: Vec<NodeId> = doc.ids().filter(|n| !main.contains(*n)).collect();
            doc.mark_dirty(fresh);
            reserve = Some(r.last);
        }
    }
    // The main file goes on making ids above what the merge brought in.
    if let Some(last) = reserve {
        doc.reserve_ids(last);
    }
    doc.mark_dirty(touched);
    normalize(&mut doc, into);
    // Updated from main in the session, a branch of yours takes its base from the session: from
    // now on it makes its ids in your own space above the window, as a branch made here does, so
    // nothing it makes (or made outside the session, renamed above) can take an id main used.
    let adopted = own.filter(|_| from == Side::Main);
    let mut versions = None;
    if let Some(client) = adopted {
        let window = live_window(s, main_uid, client);
        doc.set_client_id(client);
        if doc.next_id().0 < main.next_id().0.saturating_add(WINDOW)
            && let Some(start) = window
        {
            doc.reserve_ids(NodeId(start.0 - 1));
        }
        // Coming from outside the session, its saved versions follow, their designs as saved: what
        // they add under the ids the head gave it ([`super::branch_ids::versions`]).
        if !s.live_branch_in_session(main_uid, &id) {
            let saved = match tab_of(s, main_uid, &id).and_then(|t| s.docs.get(t)) {
                Some(t) => &t.versions,
                None => s.docs.get(mi).and_then(|m| m.branches.get(bi)).map(|b| &b.versions).ok_or(EngineError::NoDocument)?,
            };
            let (_, made, _) = documents(s, mi, bi).ok_or(EngineError::NoDocument)?;
            let (renamed, last) = super::branch_ids::versions(&base, &made, &main, client, window, doc.next_id(), saved).map_err(no_ids)?;
            if let Some(last) = last {
                doc.reserve_ids(last);
            }
            versions = Some(renamed);
        }
    }
    let doc = Arc::new(doc);
    let mut out = json!({"changes": plan.changes(from).len(), "conflicts": plan.conflicts.len()});
    if from == Side::Branch {
        let m = s.docs.get_mut(mi).ok_or(EngineError::NoDocument)?;
        m.end_preview();
        for i in evict.into_iter().rev() {
            m.versions_mut().remove(i);
        }
        let (selection, page) = (m.selection.clone(), m.page);
        // The main file's history keeps it as it was before the merge, then the merge itself; the
        // branch keeps its own history.
        crate::cmd::file::keep_in_history(m);
        show(m, doc);
        let name = m.branches.get(bi).map(|b| b.name.clone()).unwrap_or_default();
        crate::cmd::file::add_version(m, &format!("Merged “{name}”"), "", false);
        if let Some(b) = m.branches_mut().get_mut(bi) {
            b.state = BranchState::Merged;
        }
        let before_batch = s.live_last_batch(main_uid);
        s.record(main_uid, Some("Merge branch"), main, selection, page);
        s.live_branch_merge(main_uid, &id, before_batch);
        close_tabs(s, main_uid, Some(&id));
        // The branch keeps what it added under the ids it merged with, and the highest id the
        // merge gave: later branches and merges in your space start above it ([`live_window`]),
        // even once the merge is undone.
        if let (Some(client), Some(last)) = (unshared, reserve)
            && let Some(b) = s.docs.get_mut(mi).and_then(|m| m.branches_mut().get_mut(bi))
        {
            let mut kept = (*head).clone();
            kept.set_client_id(client);
            kept.reserve_ids(last);
            b.head = Arc::new(kept);
        }
        s.active = s.docs.iter().position(|d| d.uid == main_uid).unwrap_or(s.active);
        out["merged"] = json!(true);
        out["index"] = json!(s.active);
    } else {
        if let Some(t) = tab_of(s, main_uid, &id).and_then(|t| s.docs.get_mut(t)) {
            show(t, doc.clone());
            if let Some(v) = &versions {
                t.versions = v.clone();
            }
            // Undo can't step back past the new base: that would undo main's changes on the branch.
            t.history.undo.clear();
            t.history.redo.clear();
        }
        if let Some(b) = s.docs.get_mut(mi).and_then(|m| m.branches_mut().get_mut(bi)) {
            b.base = main.clone();
            b.head = doc.clone();
            // Reopened, its tab makes ids in your space too.
            if let Some(client) = adopted {
                b.client = client;
            }
            if let Some(v) = versions {
                b.versions = v;
            }
        }
        if live.is_some() {
            s.live_branch_base(main_uid, &id);
            s.live_branch_update_from_main(main_uid, &id, &main, &doc);
        }
        note(s, mi, bi, UPDATED);
        out["updated"] = json!(true);
    }
    Ok(out)
}

/// The branch's own history entries for its creation and its updates from main.
const CREATED: &str = "Branch created";
const UPDATED: &str = "Updated from main";

/// Add version `name` to the history of branch `bi` of the file in tab `mi`: its tab's when it is
/// open (it goes into the branch with [`sync`]), else the branch's.
fn note(s: &mut Session, mi: usize, bi: usize, name: &str) {
    let Some((uid, id)) = s.docs.get(mi).and_then(|m| Some((m.uid, m.branches.get(bi)?.id.clone()))) else { return };
    if let Some(tab) = tab_of(s, uid, &id).and_then(|t| s.docs.get_mut(t)) {
        crate::cmd::file::add_version(tab, name, "", false);
        return;
    }
    let Some(b) = s.docs.get_mut(mi).and_then(|m| m.branches_mut().get_mut(bi)) else { return };
    let mut tab = DocState::new((*b.head).clone(), None).with_versions(std::mem::take(&mut b.versions));
    crate::cmd::file::add_version(&mut tab, name, "", false);
    b.versions = tab.versions;
}

/// Show merged `doc` in tab `ds`.
fn show(ds: &mut DocState, doc: Arc<Document>) {
    ds.doc = doc;
    ds.text_edit = None;
    ds.vector_edit = None;
    ds.clean_selection();
    if !ds.doc.pages.contains(&ds.page)
        && let Some(p) = ds.doc.first_page()
    {
        ds.page = p;
    }
    ds.revision += 1;
}

/// What changed on branch `id` (default: the branch tab shown) and on its main file, and their
/// conflicts.
pub fn review(s: &Session, id: Option<&str>) -> Result<Review> {
    let (mi, bi) = locate(s, "branch.review", id)?;
    review_at(s, mi, bi)
}

/// [`review`] of branch `bi` of the file in tab `mi`.
pub fn review_at(s: &Session, mi: usize, bi: usize) -> Result<Review> {
    review_with_documents(s, mi, bi).map(|(r, _, _)| r)
}

/// [`review_at`], with the branch and main file it was worked out from, for showing them: the
/// layer ids it names are theirs (a branch made outside a live session shows what it adds under
/// the ids merging gives it).
pub fn review_with_documents(s: &Session, mi: usize, bi: usize) -> Result<(Review, Arc<Document>, Arc<Document>)> {
    let b = s.docs.get(mi).and_then(|m| m.branches.get(bi)).ok_or(EngineError::NoDocument)?;
    // What merging would go by; when your id space is full the merge says so, and the review shows
    // the branch as it is.
    let live = s.docs.get(mi).and_then(|m| s.live_client_id("branch.review", m.uid).ok().flatten());
    let (base, head, main) = match for_merge(s, mi, bi, live) {
        Ok(Some((base, head, main, _))) => (base, head, main),
        _ => documents(s, mi, bi).ok_or(EngineError::NoDocument)?,
    };
    let plan = merge::plan(&base, &head, &main).map_err(|e| EngineError::Other(e.to_string()))?;
    let review = Review {
        id: b.id.clone(),
        name: b.name.clone(),
        state: b.state,
        branch: side_changes(&plan, Side::Branch, &base, &head),
        main: side_changes(&plan, Side::Main, &base, &main),
        conflicts: plan.conflicts.iter().map(|c| conflict_row(&plan, c, &base, &head, &main)).collect(),
    };
    Ok((review, head, main))
}

fn side_changes(plan: &Plan, side: Side, base: &Document, doc: &Document) -> SideChanges {
    let cmp = devcompare::compare_docs(base, doc);
    let document = plan.changes(side).iter().filter_map(|c| doc_change(plan, c)).collect();
    SideChanges { layers: cmp.changes, document, truncated: cmp.truncated }
}

/// `prop`'s name in words: `childLayout` → "child layout".
fn words<T: Serialize>(prop: &T) -> String {
    let name = serde_json::to_value(prop).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let mut out = String::new();
    for ch in name.chars() {
        if ch.is_uppercase() {
            out.push(' ');
            out.extend(ch.to_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn capitalized(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// "Style “Primary”", "Variable “gap”"… (`None` for entries not worth listing: images, ready-for-dev
/// snapshots).
fn entry_label(plan: &Plan, entry: &Entry, value: Option<&Value>) -> Option<(&'static str, String)> {
    let kind = match entry {
        Entry::Style(_) => "style",
        Entry::Variable(_) => "variable",
        Entry::Collection(_) => "variable collection",
        Entry::Comment(_) => "comment",
        // A timeline has no name of its own; it is the settings of a page, so it is listed by that
        // page. Returning `None` dropped every timeline change from the review.
        Entry::Timeline(page) => {
            let name = plan.base().document().node(*page).map(|n| n.name.clone()).unwrap_or_else(|| format!("page {}", page.0));
            return Some(("timeline", figcraft_format::clip(&name, 60)));
        }
        Entry::DevSnapshot(_) | Entry::Image(_) | Entry::Ballot(_) | Entry::PluginData(..) => return None,
    };
    let base = plan.base().value(&Target::Entry(entry.clone())).ok().flatten();
    let named = value.or(base.as_ref().map(|j| &j.0)).and_then(|v| v.get("name").or_else(|| v.get("text"))).and_then(Value::as_str);
    Some((kind, figcraft_format::clip(named.unwrap_or_default(), 60)))
}

/// What `c` did to its entry: added, changed or removed.
fn entry_change(plan: &Plan, c: &Change) -> ChangeKind {
    match c {
        Change::Put { entry, .. } if plan.base().value(&Target::Entry(entry.clone())).ok().flatten().is_none() => ChangeKind::Added,
        Change::Remove { .. } => ChangeKind::Removed,
        _ => ChangeKind::Changed,
    }
}

fn doc_change(plan: &Plan, c: &Change) -> Option<DocChange> {
    let what = match c {
        Change::SetDoc { prop, .. } => capitalized(&words(prop)),
        Change::Put { entry, value } => entry_label(plan, entry, Some(&value.0)).map(|(k, n)| format!("{} “{n}”", capitalized(k)))?,
        Change::Remove { entry } => entry_label(plan, entry, None).map(|(k, n)| format!("{} “{n}”", capitalized(k)))?,
        _ => return None,
    };
    Some(DocChange { what, change: entry_change(plan, c) })
}

/// One side's value of an auto layout field in conflict, in words: `16`, `8, 8, 8, 8`, `min`,
/// `on`, `none`.
fn field_text(v: &Value) -> String {
    match v {
        Value::Null => "none".to_string(),
        Value::Bool(on) => if *on { "on" } else { "off" }.to_string(),
        Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), |x| x.to_string()),
        Value::String(s) => words(s),
        Value::Array(items) => items.iter().map(field_text).collect::<Vec<_>>().join(", "),
        Value::Object(_) => v.to_string(),
    }
}

/// The review's row for conflict `c`: the layer (or file entry) and property, and what each side
/// changed it to.
fn conflict_row(plan: &Plan, c: &Conflict, base: &Document, head: &Document, main: &Document) -> ConflictRow {
    let layer = |id: NodeId| main.node(id).or(head.node(id)).or(base.node(id)).map_or_else(|| id.to_string(), |n| n.name.clone());
    let text = |side: Side| match c.changes(side).first().and_then(|i| plan.changes(side).get(*i)) {
        Some(ch) => entry_change(plan, ch).label().to_lowercase(),
        None => "unchanged".to_string(),
    };
    let (id, name, property, branch, main_text) = match &c.key {
        Key::Node(id, prop) => {
            // Main's layer, and main's layer with only the branch's change to this property.
            let with = plan.with_changes(main, Side::Branch, &c.branch);
            let changes = devcompare::layer_changes(main, &with, *id);
            let join = |f: fn(&PropChange) -> &str| changes.iter().map(|pc| format!("{} {}", pc.property, f(pc))).collect::<Vec<_>>().join(", ");
            let (b, m) = if changes.is_empty() { ("changed".into(), "changed".into()) } else { (join(|pc| &pc.after), join(|pc| &pc.before)) };
            let property = if *prop == Prop::Parent { "place in layers".to_string() } else { words(prop) };
            (Some(*id), layer(*id), property, b, m)
        }
        Key::Field(id, prop, field) => {
            let (b, m) = plan.field_values(&c.key).map_or_else(|| ("changed".into(), "changed".into()), |(b, m)| (field_text(b), field_text(m)));
            let owner = if *prop == Prop::Layout { "auto layout".to_string() } else { words(prop) };
            (Some(*id), layer(*id), format!("{owner} {}", field.replace('_', " ")), b, m)
        }
        Key::Layer(id) => {
            let (b, m) = if c.deleted_by == Some(Side::Branch) { ("deleted", "edited") } else { ("edited", "deleted") };
            (Some(*id), layer(*id), "layer".to_string(), b.to_string(), m.to_string())
        }
        Key::Doc(prop) => (None, "File".to_string(), words(prop), "changed".to_string(), "changed".to_string()),
        Key::Entry(entry) => {
            let changes = c.branch.iter().filter_map(|i| plan.branch.get(*i)).chain(c.main.iter().filter_map(|i| plan.main.get(*i)));
            let value = changes.into_iter().find_map(|ch| match ch {
                Change::Put { value, .. } => Some(value.0.clone()),
                _ => None,
            });
            let (kind, name) = entry_label(plan, entry, value.as_ref()).unwrap_or(("entry", String::new()));
            (None, name, kind.to_string(), text(Side::Branch), text(Side::Main))
        }
    };
    ConflictRow { key: c.key.to_string(), id, name, property, branch, main: main_text, deleted_by: c.deleted_by }
}
