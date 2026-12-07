//! The version history of shared branches in a live session: versions saved, renamed or deleted on
//! a shared branch (by hand, autosaved, or the branch's own entries for its creation and updates
//! from main) reach everyone in the session, and the server keeps them with the branch. A server
//! that doesn't say it syncs histories ([`BranchVersionEvent::Ready`]) leaves them on this
//! computer, as before.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use figcraft_collab::message::{BranchVersionEvent, BranchVersionReq, ClientMsg, SharedVersion};
use figcraft_collab::{Access, Mode, Replica, diff};
use figcraft_format::Version;

use super::types::SessionId;
use super::{DocState, Live, Session};

/// What this client knows of one shared branch's history on the server.
#[derive(Default)]
pub(super) struct KnownHistory {
    /// The versions the server holds, as far as this client knows (what it sent included): id →
    /// name and description.
    known: BTreeMap<String, (String, String)>,
    /// The versions the server said it holds (what was sent may have been lost on the way).
    confirmed: BTreeMap<String, (String, String)>,
    /// Versions the server refused: they stay on this computer and aren't sent again.
    refused: BTreeSet<String>,
    /// The server's history is in (or the branch is new there): changes made here go out.
    synced: bool,
    /// The base of a merged or archived branch, which has no synced replica any more.
    frozen_base: Option<Replica>,
}

/// The base the server's version diffs of branch `id` start from.
fn base_of<'a>(live: &'a Live, id: &str) -> Option<&'a Replica> {
    live.branch_replicas.get(id).map(|sb| &sb.base).or_else(|| live.branch_histories.get(id).and_then(|h| h.frozen_base.as_ref()))
}

/// Version `v` of a branch whose base is `base`.
fn decode(base: &Replica, v: &SharedVersion) -> Option<Version> {
    let mut doc = base.clone();
    doc.apply(&v.diff, Mode::Lenient).ok()?;
    let mut out = Version::new(v.id.clone(), &v.name, &v.description, v.time, Arc::new(doc.document().clone()));
    out.auto = v.auto;
    Some(out)
}

/// The tab showing branch `id` of the file in the tab with uid `main`.
fn tab_index(docs: &[DocState], main: u64, id: &str) -> Option<usize> {
    docs.iter().position(|d| d.branch_of.as_ref().is_some_and(|(m, b)| *m == main && b == id))
}

/// Branch `id`'s history as it is here: its tab's while it is open (the branch gets it before the
/// next command), else the branch's.
fn local_versions<'a>(docs: &'a [DocState], main: u64, id: &str) -> Option<&'a [Version]> {
    if let Some(t) = tab_index(docs, main, id) {
        return docs.get(t).map(|d| d.versions.as_slice());
    }
    docs.iter().find(|d| d.uid == main)?.branches.iter().find(|b| b.id == id).map(|b| b.versions.as_slice())
}

/// Change branch `id`'s history the same way in its tab (when open) and in the branch. What a peer
/// did isn't an edit of yours: the file isn't marked changed.
fn edit_versions(docs: &mut [DocState], main: u64, id: &str, f: impl Fn(&mut Vec<Version>)) {
    if let Some(tab) = tab_index(docs, main, id).and_then(|t| docs.get_mut(t)) {
        f(&mut tab.versions);
        if tab.preview.as_ref().is_some_and(|p| !tab.versions.iter().any(|v| v.id == p.id)) {
            tab.end_preview();
        }
    }
    if let Some(b) = docs.iter_mut().find(|d| d.uid == main).and_then(|m| m.branches.iter_mut().find(|b| b.id == id)) {
        f(&mut b.versions);
    }
}

/// Whether the server's history of a branch (`h`) has nothing to hear about `local`.
fn in_step(h: &KnownHistory, local: &[Version]) -> bool {
    let mut seen = 0;
    for v in local {
        match h.known.get(&v.id) {
            Some((name, description)) if *name == v.name && *description == v.description => seen += 1,
            None if h.refused.contains(&v.id) => {}
            _ => return false,
        }
    }
    seen == h.known.len()
}

/// What to send so the server's history of a branch (`h`) matches `local`, oldest first:
/// deletions, then renames, then new versions (a full history drops its oldest autosave before
/// saving the next one). `h` is brought up to date as if the server took them all.
fn requests(h: &mut KnownHistory, branch: &str, local: &[Version], base: &Replica) -> Vec<BranchVersionReq> {
    let mut out = Vec::new();
    let gone: Vec<String> = h.known.keys().filter(|id| !local.iter().any(|v| v.id == **id)).cloned().collect();
    for id in gone {
        h.known.remove(&id);
        out.push(BranchVersionReq::Delete { branch: branch.to_string(), id });
    }
    for v in local {
        match h.known.get_mut(&v.id) {
            Some(known) if known.0 != v.name || known.1 != v.description => {
                *known = (v.name.clone(), v.description.clone());
                let (name, description) = known.clone();
                out.push(BranchVersionReq::Rename { branch: branch.to_string(), id: v.id.clone(), name, description });
            }
            Some(_) => {}
            None if h.refused.contains(&v.id) => {}
            None => {
                let Ok(doc) = v.document() else {
                    h.refused.insert(v.id.clone());
                    continue;
                };
                let Ok(d) = diff(base, &doc) else { continue };
                h.known.insert(v.id.clone(), (v.name.clone(), v.description.clone()));
                let version = SharedVersion {
                    id: v.id.clone(),
                    name: v.name.clone(),
                    description: v.description.clone(),
                    time: v.time,
                    auto: v.auto,
                    diff: d.changes,
                };
                out.push(BranchVersionReq::Save { branch: branch.to_string(), version });
            }
        }
    }
    out
}

impl Session {
    /// Send what changed in the history of the shared branches of live document `main_uid` since
    /// the server last heard (every frame, like the branches' edits).
    pub(super) fn live_branch_versions_sync(&mut self, main_uid: u64) {
        let Some(live) = self.live.doc_mut(main_uid) else { return };
        if !live.shared_versions || live.client.as_ref().is_none_or(|c| c.access() != Access::Edit) {
            return;
        }
        let session_id = live.id;
        let ids: Vec<String> = live.branch_histories.iter().filter(|(_, h)| h.synced).map(|(id, _)| id.clone()).collect();
        let mut out = Vec::new();
        for id in ids {
            let Some(local) = local_versions(&self.docs, main_uid, &id) else { continue };
            let Some(live) = self.live.sessions.get_mut(&session_id) else { return };
            if live.branch_histories.get(&id).is_none_or(|h| in_step(h, local)) {
                continue;
            }
            let Some(base) = base_of(live, &id).cloned() else { continue };
            let Some(h) = live.branch_histories.get_mut(&id) else { continue };
            out.extend(requests(h, &id, local, &base).into_iter().map(|r| ClientMsg::BranchVersion(Box::new(r))));
        }
        if !out.is_empty() {
            self.live.send(session_id, out);
        }
    }

    /// Branch `id` is new on the server (created in the session): its history there starts empty,
    /// and what it has here goes out.
    pub(super) fn live_branch_history_new(&mut self, session_id: SessionId, id: &str) {
        if let Some(live) = self.live.sessions.get_mut(&session_id) {
            let h = live.branch_histories.entry(id.to_string()).or_default();
            h.known.clear();
            h.confirmed.clear();
            h.synced = true;
        }
    }

    /// Merged or archived branch `id` keeps its base `base` for the versions it still gets.
    pub(super) fn live_branch_history_freeze(&mut self, session_id: SessionId, id: &str, base: Replica) {
        if let Some(live) = self.live.sessions.get_mut(&session_id) {
            live.branch_histories.entry(id.to_string()).or_default().frozen_base = Some(base);
        }
    }

    /// A shared branch history update from the server.
    pub(super) fn live_branch_version_event(&mut self, session_id: SessionId, ev: BranchVersionEvent) {
        let Some((main_uid, me)) = self.live.sessions.get(&session_id).and_then(|l| Some((l.doc_uid?, l.client.as_ref()?.id()))) else {
            return;
        };
        match ev {
            BranchVersionEvent::Ready => {
                if let Some(live) = self.live.sessions.get_mut(&session_id) {
                    live.shared_versions = true;
                    // Nothing goes out for a branch until its history on the server is in.
                    for h in live.branch_histories.values_mut() {
                        h.synced = false;
                    }
                }
            }
            BranchVersionEvent::History { branch, versions } => self.install_history(session_id, main_uid, &branch, &versions),
            BranchVersionEvent::Saved { branch, author, version } => {
                let Some(live) = self.live.sessions.get(&session_id) else { return };
                let Some(v) = base_of(live, &branch).and_then(|b| decode(b, &version)) else { return };
                let own = author == me;
                edit_versions(&mut self.docs, main_uid, &branch, |list| {
                    if let Some(l) = list.iter_mut().find(|l| l.id == v.id) {
                        // The server keeps names cleaned: yours read as it has them.
                        (l.name, l.description, l.auto) = (v.name.clone(), v.description.clone(), v.auto);
                    } else if !own && list.len() < figcraft_format::MAX_VERSIONS {
                        list.push(v.clone());
                    }
                });
                let here = local_versions(&self.docs, main_uid, &branch).is_some_and(|l| l.iter().any(|l| l.id == v.id));
                if let Some(h) = self.live.sessions.get_mut(&session_id).map(|l| l.branch_histories.entry(branch).or_default()) {
                    h.refused.remove(&v.id);
                    // A version this client couldn't take in isn't known here: it isn't deleted
                    // for everyone because it's missing here.
                    if here {
                        h.known.insert(v.id.clone(), (v.name.clone(), v.description.clone()));
                        h.confirmed.insert(v.id.clone(), (v.name.clone(), v.description.clone()));
                    } else {
                        h.known.remove(&v.id);
                        h.confirmed.remove(&v.id);
                    }
                }
            }
            BranchVersionEvent::Renamed { branch, id, name, description, .. } => {
                edit_versions(&mut self.docs, main_uid, &branch, |list| {
                    if let Some(l) = list.iter_mut().find(|l| l.id == id) {
                        (l.name, l.description, l.auto) = (name.clone(), description.clone(), false);
                    }
                });
                if let Some(h) = self.live.sessions.get_mut(&session_id).and_then(|l| l.branch_histories.get_mut(&branch)) {
                    for known in [h.known.get_mut(&id), h.confirmed.get_mut(&id)].into_iter().flatten() {
                        *known = (name.clone(), description.clone());
                    }
                }
            }
            BranchVersionEvent::Deleted { branch, id, .. } => {
                edit_versions(&mut self.docs, main_uid, &branch, |list| list.retain(|l| l.id != id));
                if let Some(h) = self.live.sessions.get_mut(&session_id).and_then(|l| l.branch_histories.get_mut(&branch)) {
                    h.known.remove(&id);
                    h.confirmed.remove(&id);
                }
            }
            BranchVersionEvent::Rejected { branch, id, reason } => {
                if let Some(h) = self.live.sessions.get_mut(&session_id).and_then(|l| l.branch_histories.get_mut(&branch)) {
                    h.known.remove(&id);
                    h.refused.insert(id);
                }
                self.message = Some(format!("A branch version stays on this computer: {reason}"));
            }
        }
    }

    /// The server's history of branch `branch`, after a (re)join. Versions saved, renamed or
    /// deleted here while away from the session go out again; what others did meanwhile comes in.
    fn install_history(&mut self, session_id: SessionId, main_uid: u64, branch: &str, versions: &[SharedVersion]) {
        let Some(live) = self.live.sessions.get(&session_id) else { return };
        let Some(base) = base_of(live, branch) else { return };
        // What the server confirmed before: what was only sent may never have arrived.
        let before = live.branch_histories.get(branch).map(|h| h.confirmed.clone()).unwrap_or_default();
        let local: Vec<Version> = local_versions(&self.docs, main_uid, branch).map(<[Version]>::to_vec).unwrap_or_default();
        let mut list = Vec::new();
        let mut known = BTreeMap::new();
        for sv in versions {
            let server = (sv.name.clone(), sv.description.clone());
            known.insert(sv.id.clone(), server.clone());
            match (before.get(&sv.id), local.iter().find(|v| v.id == sv.id)) {
                // Deleted here while away: the deletion goes out.
                (Some(_), None) => {}
                // Renamed here while away (and not by others): the new name goes out.
                (Some(was), Some(v)) if (&v.name, &v.description) != (&was.0, &was.1) && *was == server => list.push(v.clone()),
                (_, Some(v)) => {
                    let mut v = v.clone();
                    (v.name, v.description, v.auto) = (sv.name.clone(), sv.description.clone(), sv.auto);
                    list.push(v);
                }
                (None, None) => list.extend(decode(base, sv)),
            }
        }
        // Saved here and never on the server: they go out. Those the server had and doesn't any
        // more were deleted by someone else.
        list.extend(local.iter().filter(|v| !known.contains_key(&v.id) && !before.contains_key(&v.id)).cloned());
        list.truncate(figcraft_format::MAX_VERSIONS);
        edit_versions(&mut self.docs, main_uid, branch, |l| l.clone_from(&list));
        if let Some(live) = self.live.sessions.get_mut(&session_id) {
            let h = live.branch_histories.entry(branch.to_string()).or_default();
            h.refused.retain(|id| !known.contains_key(id));
            h.confirmed.clone_from(&known);
            h.known = known;
            h.synced = true;
        }
    }
}
