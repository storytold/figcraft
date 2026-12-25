//! The version history of shared branches in a live session: versions saved, renamed or deleted on
//! a shared branch (by hand, autosaved, or the branch's own entries for its creation and updates
//! from main) reach everyone in the session, and the server keeps them with the branch. A server
//! that doesn't say it syncs histories ([`BranchVersionEvent::Ready`]) leaves them on this
//! computer, as before.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use figcraft_collab::message::{BranchVersionEvent, BranchVersionReq, ClientMsg, SharedVersion};
use figcraft_collab::{Access, Change, Mode, Replica, diff_restoring};
use figcraft_format::Version;

use super::types::SessionId;
use super::{DocState, Session};

/// How often a version refused for being made from an older base goes out again before it stays
/// on this computer (each refusal follows the update from main it missed, so one is the norm).
const MAX_RETRIES: u8 = 3;

/// What this client knows of one shared branch's history on the server.
#[derive(Default)]
pub(super) struct KnownHistory {
    /// The versions the server holds, as far as this client knows (what it sent included): id →
    /// name and description.
    known: BTreeMap<String, (String, String)>,
    /// The versions the server said it holds, in its order (what was sent may have been lost on
    /// the way): id, name and description.
    confirmed: Vec<(String, String, String)>,
    /// Versions the server refused: they stay on this computer and aren't sent again.
    refused: BTreeSet<String>,
    /// Versions the server refused for being made from an older base, and how often.
    retries: BTreeMap<String, u8>,
    /// The server's history is in (or the branch is new there): changes made here go out.
    synced: bool,
    /// The branch's base as the server holds it (never this client's own update from main before
    /// the server confirms it): versions go out and come in as diffs from it.
    base: Option<Replica>,
    /// The server's revision of that base (what a save names).
    base_rev: u64,
    /// The parts of a history still coming in.
    incoming: Vec<SharedVersion>,
    /// Of those, the ones the server sent by name only (see [`BranchVersionEvent::History`]).
    withheld: BTreeSet<String>,
}

impl KnownHistory {
    fn confirmed(&self, id: &str) -> Option<(&String, &String)> {
        self.confirmed.iter().find(|(i, ..)| i == id).map(|(_, n, d)| (n, d))
    }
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

/// Put `list` in the server's order: the versions it confirmed as it holds them, then those still
/// on their way (or kept here), in the order they were made.
fn server_order(list: &mut [Version], confirmed: &[(String, String, String)]) {
    list.sort_by_key(|v| confirmed.iter().position(|(id, ..)| *id == v.id).unwrap_or(usize::MAX));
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
                // Restoring diff (the merge-plan pattern): a version holding a layer the base
                // lacks (kept on the branch through an update-from-main conflict) carries its
                // token explicitly — zero included — so the server saves the layer under the
                // branch's identity instead of deriving a fresh one from a tokenless creation.
                let Ok(d) = diff_restoring(base, &doc) else { continue };
                h.known.insert(v.id.clone(), (v.name.clone(), v.description.clone()));
                let version = SharedVersion {
                    id: v.id.clone(),
                    name: v.name.clone(),
                    description: v.description.clone(),
                    time: v.time,
                    auto: v.auto,
                    diff: d.changes,
                };
                out.push(BranchVersionReq::Save { branch: branch.to_string(), base_rev: h.base_rev, version });
            }
        }
    }
    out
}

impl Session {
    /// The session tracks this branch's history across reconnects and after merge or archive.
    /// A newly shared branch has only its replica until the server confirms its creation.
    pub(crate) fn live_branch_history_shared(&self, main_uid: u64, id: &str) -> bool {
        self.live.doc(main_uid).is_some_and(|l| l.branch_histories.contains_key(id) || l.branch_replicas.contains_key(id))
    }

    /// Send what changed in the history of the shared branches of live document `main_uid` since
    /// the server last heard (every frame, like the branches' edits).
    pub(super) fn live_branch_versions_sync(&mut self, main_uid: u64) {
        // A publication a later step of the batch can still take back waits for the batch's end
        // (its entry then goes out once): peers keep no history the author's file won't have.
        if self.holds_pending_publication(main_uid) {
            return;
        }
        let Some(live) = self.live.doc_mut(main_uid) else { return };
        if !live.shared_versions || live.client.as_ref().is_none_or(|c| c.access() != Access::Edit) {
            return;
        }
        let session_id = live.id;
        let ids: Vec<String> = live.branch_histories.iter().filter(|(_, h)| h.synced && h.base.is_some()).map(|(id, _)| id.clone()).collect();
        let mut out = Vec::new();
        for id in ids {
            let Some(local) = local_versions(&self.docs, main_uid, &id) else { continue };
            let Some(h) = self.live.sessions.get_mut(&session_id).and_then(|l| l.branch_histories.get_mut(&id)) else { return };
            if in_step(h, local) {
                continue;
            }
            let Some(base) = h.base.clone() else { continue };
            out.extend(requests(h, &id, local, &base).into_iter().map(|r| ClientMsg::BranchVersion(Box::new(r))));
        }
        if !out.is_empty() {
            self.live.send(session_id, out);
        }
    }

    /// Branch `id`'s base as the server holds it (from its welcome or its creation).
    pub(super) fn live_branch_history_base(&mut self, session_id: SessionId, id: &str, base: Replica) {
        if let Some(live) = self.live.sessions.get_mut(&session_id) {
            live.branch_histories.entry(id.to_string()).or_default().base = Some(base);
        }
    }

    /// Branch `id` is new on the server (created in the session, with base `base`): its history
    /// there starts empty, and what it has here goes out.
    pub(super) fn live_branch_history_new(&mut self, session_id: SessionId, id: &str, base: Replica) {
        if let Some(live) = self.live.sessions.get_mut(&session_id) {
            let h = live.branch_histories.entry(id.to_string()).or_default();
            h.known.clear();
            h.confirmed.clear();
            h.base = Some(base);
            h.base_rev = 0;
            h.synced = true;
        }
    }

    /// The server updated branch `id` from main (revision `rev`): its base moves on, and what is
    /// saved next is diffed from the new one.
    pub(super) fn live_branch_history_rebase(&mut self, session_id: SessionId, id: &str, rev: u64, base_changes: &[Change]) {
        if let Some(h) = self.live.sessions.get_mut(&session_id).and_then(|l| l.branch_histories.get_mut(id))
            && let Some(base) = h.base.as_mut()
        {
            if base.apply(base_changes, Mode::Lenient).is_err() {
                // A base out of step can't take versions in: the next welcome brings it again.
                h.base = None;
            }
            h.base_rev = rev;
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
                        h.incoming.clear();
                        h.withheld.clear();
                    }
                }
            }
            BranchVersionEvent::History { branch, base_rev, versions, withheld, done } => {
                let Some(h) = self.live.sessions.get_mut(&session_id).map(|l| l.branch_histories.entry(branch.clone()).or_default()) else {
                    return;
                };
                h.incoming.extend(versions);
                h.withheld.extend(withheld);
                if done {
                    h.base_rev = base_rev;
                    let versions = std::mem::take(&mut h.incoming);
                    let withheld = std::mem::take(&mut h.withheld);
                    self.install_history(session_id, main_uid, &branch, &versions, &withheld);
                }
            }
            BranchVersionEvent::Saved { branch, author, version } => {
                let Some(h) = self.live.sessions.get(&session_id).and_then(|l| l.branch_histories.get(&branch)) else { return };
                let Some(v) = h.base.as_ref().and_then(|b| decode(b, &version)) else { return };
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
                let Some(h) = self.live.sessions.get_mut(&session_id).and_then(|l| l.branch_histories.get_mut(&branch)) else { return };
                h.refused.remove(&v.id);
                h.retries.remove(&v.id);
                // A version this client couldn't take in isn't known here: it isn't deleted for
                // everyone because it's missing here.
                if here {
                    h.known.insert(v.id.clone(), (v.name.clone(), v.description.clone()));
                    h.confirmed.retain(|(id, ..)| *id != v.id);
                    h.confirmed.push((v.id.clone(), v.name.clone(), v.description.clone()));
                    // Saves crossing on their way to the server end in its order everywhere.
                    let order = h.confirmed.clone();
                    edit_versions(&mut self.docs, main_uid, &branch, |list| server_order(list, &order));
                } else {
                    h.known.remove(&v.id);
                    h.confirmed.retain(|(id, ..)| *id != v.id);
                }
            }
            BranchVersionEvent::Renamed { branch, id, name, description, .. } => {
                edit_versions(&mut self.docs, main_uid, &branch, |list| {
                    if let Some(l) = list.iter_mut().find(|l| l.id == id) {
                        (l.name, l.description, l.auto) = (name.clone(), description.clone(), false);
                    }
                });
                if let Some(h) = self.live.sessions.get_mut(&session_id).and_then(|l| l.branch_histories.get_mut(&branch)) {
                    if let Some(known) = h.known.get_mut(&id) {
                        *known = (name.clone(), description.clone());
                    }
                    if let Some(c) = h.confirmed.iter_mut().find(|(i, ..)| *i == id) {
                        (c.1, c.2) = (name, description);
                    }
                }
            }
            BranchVersionEvent::Deleted { branch, id, .. } => {
                edit_versions(&mut self.docs, main_uid, &branch, |list| list.retain(|l| l.id != id));
                if let Some(h) = self.live.sessions.get_mut(&session_id).and_then(|l| l.branch_histories.get_mut(&branch)) {
                    h.known.remove(&id);
                    h.confirmed.retain(|(i, ..)| *i != id);
                }
            }
            BranchVersionEvent::Rejected { branch, id, reason, retry } => {
                let Some(h) = self.live.sessions.get_mut(&session_id).and_then(|l| l.branch_histories.get_mut(&branch)) else { return };
                h.known.remove(&id);
                // Made from a base the server had moved on from: the update from main that moved it
                // came first, so the next sync diffs it from the new base.
                let tries = h.retries.entry(id.clone()).or_default();
                *tries = tries.saturating_add(1);
                if retry && *tries <= MAX_RETRIES {
                    return;
                }
                h.retries.remove(&id);
                h.refused.insert(id);
                self.message = Some(format!("A branch version stays on this computer: {reason}"));
            }
        }
    }

    /// The server's history of branch `branch`, after a (re)join. Versions saved, renamed or
    /// deleted here while away from the session go out again; what others did meanwhile comes in.
    /// A `withheld` version (sent by name only) stays as this client has it; one it doesn't have
    /// isn't known here, so it is never deleted for everyone for being missing here.
    fn install_history(&mut self, session_id: SessionId, main_uid: u64, branch: &str, versions: &[SharedVersion], withheld: &BTreeSet<String>) {
        let Some(h) = self.live.sessions.get(&session_id).and_then(|l| l.branch_histories.get(branch)) else { return };
        let Some(base) = h.base.as_ref() else { return };
        // What the server confirmed before: what was only sent may never have arrived.
        let local: Vec<Version> = local_versions(&self.docs, main_uid, branch).map(<[Version]>::to_vec).unwrap_or_default();
        let mut list = Vec::new();
        let mut confirmed = Vec::new();
        for sv in versions {
            let here = local.iter().find(|v| v.id == sv.id);
            let before = h.confirmed(&sv.id);
            if withheld.contains(&sv.id) {
                // Its name may be cut short and its description left out: what this client last
                // had from the server (or has) stands.
                let Some((name, description)) = before.or(here.map(|v| (&v.name, &v.description))) else { continue };
                confirmed.push((sv.id.clone(), name.clone(), description.clone()));
                list.extend(here.cloned());
                continue;
            }
            confirmed.push((sv.id.clone(), sv.name.clone(), sv.description.clone()));
            match (before, here) {
                // Deleted here while away: the deletion goes out.
                (Some(_), None) => {}
                // Renamed here while away (and not by others): the new name goes out.
                (Some((name, description)), Some(v))
                    if (&v.name, &v.description) != (name, description) && (name, description) == (&sv.name, &sv.description) =>
                {
                    list.push(v.clone())
                }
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
        let on_server = |id: &str| confirmed.iter().any(|(i, ..)| i == id);
        list.extend(local.iter().filter(|v| !on_server(&v.id) && h.confirmed(&v.id).is_none()).cloned());
        list.truncate(figcraft_format::MAX_VERSIONS);
        edit_versions(&mut self.docs, main_uid, branch, |l| l.clone_from(&list));
        if let Some(h) = self.live.sessions.get_mut(&session_id).and_then(|l| l.branch_histories.get_mut(branch)) {
            h.refused.retain(|id| !confirmed.iter().any(|(i, ..)| i == id));
            h.known = confirmed.iter().map(|(id, name, description)| (id.clone(), (name.clone(), description.clone()))).collect();
            h.confirmed = confirmed;
            h.synced = true;
        }
    }
}
