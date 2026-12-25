//! Shared branches in a live session: sync branch creation, edits, updates from main, and
//! merge/archive state changes across everyone connected to the same server file.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use figcraft_collab::message::{BranchEvent, BranchReq, BranchStatus, ClientMsg, SharedBranch};
use figcraft_collab::{Access, Change, Diff, Json, Mode, Prop, Replica, diff};
use figcraft_doc::{Document, NodeId};
use figcraft_format::{Branch, BranchState};
use serde_json::Value;

use super::types::SessionId;
use super::{Session, busy};
use crate::{DocState, HistoryEntry, branches};

/// Synced state of one shared branch on this client.
pub(super) struct SyncedBranch {
    /// Confirmed base on the server.
    pub(super) base: Replica,
    /// Confirmed head on the server (updated only from server events).
    pub(super) confirmed: Replica,
    /// Optimistic local view (`confirmed` with `pending` applied on top).
    pub(super) view: Replica,
    /// Local edits awaiting server echo (or reconnect), each under its own number: the reply to a
    /// request takes out its own batch, whatever was added or dropped meanwhile.
    pub(super) pending: Vec<Batch>,
    /// The number the next batch in `pending` takes.
    pub(super) next_batch: u64,
    /// The latest revision of the branch this client has seen.
    pub(super) rev: u64,
    /// The tab document as last diffed or installed.
    pub(super) synced: Arc<Document>,
    /// The open tab missed `view` during a gesture or preview: its own edits since `synced` go
    /// on top of `view` once it ends, before anything else is sent from it.
    pub(super) stale: bool,
    /// Whether the server has confirmed this branch exists.
    pub(super) confirmed_on_server: bool,
    /// Original create request while awaiting server confirmation.
    pub(super) pending_create: Option<BranchReq>,
    /// The update from main sent and not yet answered: one at a time.
    pub(super) update: Option<UpdateInFlight>,
    /// Edits and updates sent and not yet answered, oldest first: the server answers each (with
    /// its echo or a refusal) in this order.
    pub(super) sent: VecDeque<Sent>,
}

/// A request on its way to the server, with the number of its batch in `pending` (a merge or
/// archive has none).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Sent {
    Edit(u64),
    Update(u64),
    State,
}

/// Local edits of a shared branch, as one batch in [`SyncedBranch::pending`].
pub(super) struct Batch {
    n: u64,
    changes: Vec<Change>,
    /// What each property `changes` sets was where they were made.
    was: HashMap<(NodeId, Prop), Value>,
}

impl Batch {
    /// Its changes on top of `onto`, each property taking only what they changed of it
    /// ([`on_top`]).
    fn on_top(&self, onto: &Document) -> Vec<Change> {
        on_top(&self.changes, |id, prop| self.was.get(&(id, prop)).cloned(), onto)
    }
}

/// An update from main on its way to the server.
pub(super) struct UpdateInFlight {
    /// The number of its head changes' batch in `pending`.
    batch: u64,
    /// The branch's base before it: still the server's base on reconnect, it didn't get there.
    before: Arc<Document>,
    /// The branch tab's undo and redo history from before it, back if the server refuses it.
    undo: Vec<HistoryEntry>,
    redo: Vec<HistoryEntry>,
    /// Who sent it (this client's id then), and the branch's revision it was sent at: the server
    /// takes it under a later one.
    author: u32,
    after: u64,
    /// The server said on reconnect that it took it ([`BranchEvent::Updates`]).
    accepted: bool,
}

impl SyncedBranch {
    fn rebuild_view(&mut self) {
        let mut next = self.confirmed.clone();
        for b in &self.pending {
            let _ = next.apply(&b.changes, Mode::Lenient);
        }
        self.view = next;
    }

    /// Queue `d`, a diff from `view`, in `pending`: `view` becomes what it made. Its batch's number.
    fn queue(&mut self, d: Diff) -> u64 {
        let set = d.changes.iter().filter_map(|c| if let Change::Set { id, prop, .. } = c { Some((*id, *prop)) } else { None });
        let was = set.filter_map(|(id, prop)| Some(((id, prop), prop_value(self.view.document(), id, prop)?))).collect();
        self.view = d.replica;
        let n = self.next_batch;
        self.next_batch += 1;
        self.pending.push(Batch { n, changes: d.changes, was });
        n
    }

    /// Take batch `n` out of `pending`, when it is still there.
    fn answered(&mut self, n: u64) {
        self.pending.retain(|b| b.n != n);
    }

    /// After a reconnect, what waits in `pending` (none of it on its way any more) goes on top of
    /// `confirmed`, batch by batch, each property taking only what the batch changed of it: what a
    /// batch only carried along (the brush outline an update from main the server never took gave
    /// a stroke whose weight it changed) stays as the server has it. The batches to send.
    fn replay(&mut self) -> Vec<Vec<Change>> {
        self.sent.clear();
        self.view = self.confirmed.clone();
        let mut out = Vec::new();
        for b in std::mem::take(&mut self.pending) {
            let mut next = self.view.clone();
            let _ = next.apply(&b.on_top(self.view.document()), Mode::Lenient);
            let Ok(d) = diff(&self.view, next.document()) else { continue };
            if d.changes.is_empty() {
                continue;
            }
            out.push(d.changes.clone());
            let n = self.queue(d);
            self.sent.push_back(Sent::Edit(n));
        }
        out
    }
}

/// Property `prop` of node `id` in `doc`, as it syncs.
fn prop_value(doc: &Document, id: NodeId, prop: Prop) -> Option<Value> {
    doc.node(id).and_then(|n| prop.get(n).ok()).map(|j| j.0)
}

/// `mine`, changed from `was`, on top of `theirs`: an object takes only the fields `mine` changed
/// (field by field in a nested object too, such as a stroke's brush: its spacing, not its
/// outline), and keeps `theirs` for the rest. Anything else is `mine`.
fn merge(mine: Value, was: Option<&Value>, theirs: Option<&Value>) -> Value {
    match (mine, was, theirs) {
        (Value::Object(mine), Some(Value::Object(was)), Some(Value::Object(theirs))) => {
            let mut out = theirs.clone();
            for k in mine.keys().chain(was.keys()) {
                match (mine.get(k), was.get(k)) {
                    (a, b) if a == b => {}
                    (Some(v), w) => {
                        out.insert(k.clone(), merge(v.clone(), w, theirs.get(k)));
                    }
                    (None, _) => {
                        out.remove(k);
                    }
                }
            }
            Value::Object(out)
        }
        (mine, ..) => mine,
    }
}

/// `changes`, made where the properties they set had the values `was` gives, on top of `onto`:
/// each property they set takes only what they changed of it ([`merge`]), so nothing they only
/// carried along goes back with them.
fn on_top(changes: &[Change], was: impl Fn(NodeId, Prop) -> Option<Value>, onto: &Document) -> Vec<Change> {
    let set = |id: NodeId, prop: Prop, value: &Json| {
        let value = merge(value.0.clone(), was(id, prop).as_ref(), prop_value(onto, id, prop).as_ref());
        Change::Set { id, prop, value: Json(value) }
    };
    changes.iter().map(|c| if let Change::Set { id, prop, value } = c { set(*id, *prop, value) } else { c.clone() }).collect()
}

/// `doc`, made from `from` (what a tab showed), on top of `onto` (the branch as it is now): only
/// what it changed since `from` ([`on_top`]), so nothing the tab showed and the branch no longer
/// has comes back.
fn rebase(from: &Replica, onto: &Replica, doc: &Document) -> Document {
    let own = diff(from, doc).map(|d| d.changes).unwrap_or_default();
    let mut next = onto.clone();
    let _ = next.apply(&on_top(&own, |id, prop| prop_value(from.document(), id, prop), onto.document()), Mode::Lenient);
    next.document().clone()
}

/// [`rebase`] each undo and redo step of `tab`, so stepping back doesn't bring back what the
/// branch no longer has.
fn rebase_history(tab: &mut DocState, from: &Replica, onto: &Replica) {
    for step in tab.history.undo.iter_mut().chain(tab.history.redo.iter_mut()) {
        step.doc = Arc::new(rebase(from, onto, &step.doc));
    }
}

fn to_status(s: BranchState) -> BranchStatus {
    match s {
        BranchState::Active => BranchStatus::Active,
        BranchState::Merged => BranchStatus::Merged,
        BranchState::Archived => BranchStatus::Archived,
    }
}

fn from_status(s: BranchStatus) -> BranchState {
    match s {
        BranchStatus::Active => BranchState::Active,
        BranchStatus::Merged => BranchState::Merged,
        BranchStatus::Archived => BranchState::Archived,
    }
}

impl Session {
    /// Whether branch `id` of document `uid` is synced with the live session's server.
    pub(crate) fn live_branch_shared(&self, uid: u64, id: &str) -> bool {
        self.live.doc(uid).is_some_and(|l| l.syncing() && l.shared_branches && l.branch_replicas.contains_key(id))
    }

    /// Share a newly created branch of live document `uid` with the server.
    pub(crate) fn live_branch_create(&mut self, uid: u64, branch: &Branch) {
        let Some((session_id, base_seq, confirmed)) = self
            .live
            .doc(uid)
            .filter(|l| l.shared_branches && l.client.as_ref().is_some_and(|c| c.access() == Access::Edit))
            .and_then(|l| l.client.as_ref().map(|c| (l.id, c.seq(), c.confirmed().clone())))
        else {
            return;
        };
        let Ok(base_diff) = diff(&confirmed, &branch.base) else { return };
        let base_rep = base_diff.replica;
        let Ok(head_diff) = diff(&base_rep, &branch.head) else { return };
        let head_rep = head_diff.replica;
        let synced = branch.head.clone();
        let req = BranchReq::Create {
            id: branch.id.clone(),
            name: branch.name.clone(),
            time: branch.time,
            base_seq,
            base_diff: base_diff.changes,
            head_diff: head_diff.changes,
        };
        if let Some(live) = self.live.sessions.get_mut(&session_id) {
            live.branch_replicas.insert(
                branch.id.clone(),
                SyncedBranch {
                    base: base_rep,
                    confirmed: head_rep.clone(),
                    view: head_rep,
                    pending: Vec::new(),
                    next_batch: 0,
                    rev: 0,
                    synced,
                    stale: false,
                    confirmed_on_server: false,
                    pending_create: Some(req.clone()),
                    update: None,
                    sent: VecDeque::new(),
                },
            );
        }
        self.live.send(session_id, [ClientMsg::Branch(Box::new(req))]);
    }

    /// Push local edits of shared branch `branch_id` (of main document `main_uid`) to the server,
    /// or queue them in `pending` while disconnected.
    pub(crate) fn live_branch_edit(&mut self, main_uid: u64, branch_id: &str) {
        let Some(tab_idx) = branches::tab_of(self, main_uid, branch_id) else { return };
        let Some(tab) = self.docs.get(tab_idx) else { return };
        if busy(tab) {
            return;
        }
        let doc = tab.document_itself().clone();
        let Some(live) = self.live.doc_mut(main_uid) else { return };
        if !live.client.as_ref().is_some_and(|c| c.access() == Access::Edit) {
            return;
        }
        let session_id = live.id;
        let send_now = live.shared_branches;
        let Some(sb) = live.branch_replicas.get_mut(branch_id) else { return };
        let stale = std::mem::take(&mut sb.stale);
        if !stale && Arc::ptr_eq(&sb.synced, &doc) {
            return;
        }
        // A tab that missed the branch as the server sent it during a gesture or preview: only
        // what it did since it last synced goes on top of the branch, never a diff against what it
        // missed (which would send back what the server dropped or others changed). Its undo and
        // redo steps are made the same way, so stepping back doesn't bring back what it missed.
        // (What it last synced is taken in once for all of them.)
        let target = if stale {
            let from = Replica::new((*sb.synced).clone());
            if let Some(tab) = self.docs.get_mut(tab_idx) {
                rebase_history(tab, &from, &sb.view);
            }
            Arc::new(rebase(&from, &sb.view, &doc))
        } else {
            doc.clone()
        };
        let Ok(d) = diff(&sb.view, &target) else { return };
        sb.synced = doc.clone();
        let changes = d.changes.clone();
        if changes.is_empty() {
            sb.view = d.replica;
        } else {
            let n = sb.queue(d);
            if send_now {
                sb.sent.push_back(Sent::Edit(n));
            }
        }
        // What the tab shows from now on, when it isn't what it has.
        let reconciled = stale.then(|| Arc::new(sb.view.document().clone()));
        if !changes.is_empty() {
            if let Some(m) = self.docs.iter_mut().find(|d| d.uid == main_uid)
                && let Some(b) = m.branches.iter_mut().find(|b| b.id == branch_id)
            {
                b.head = target.clone();
            }
            if send_now {
                self.live.send(session_id, [ClientMsg::Branch(Box::new(BranchReq::Edit { id: branch_id.to_string(), changes }))]);
            }
        }
        if let Some(view) = reconciled {
            self.update_open_branch_tab(session_id, main_uid, branch_id, view);
        }
    }

    /// Sync edits on all open shared branch tabs belonging to live document `main_uid`.
    pub(super) fn live_branches_sync(&mut self, main_uid: u64) {
        let can_sync =
            self.live.doc(main_uid).is_some_and(|l| !l.branch_replicas.is_empty() && l.client.as_ref().is_some_and(|c| c.access() == Access::Edit));
        if can_sync {
            let ids: Vec<String> = branches::tabs(self, main_uid).filter_map(|t| t.branch_of.as_ref().map(|(_, id)| id.clone())).collect();
            for id in ids {
                self.live_branch_edit(main_uid, &id);
            }
        }
        self.live_branch_versions_sync(main_uid);
    }

    /// Why shared branch `branch_id` (of main document `main_uid`) can't be updated from main
    /// now, if it can't: its last update is still waiting for the server's answer (another would
    /// be made against a base the server may not end up with), or the session is reconnecting
    /// (both halves of an update go to the server together, or neither).
    pub(crate) fn live_branch_update_blocked(&self, main_uid: u64, branch_id: &str) -> Option<&'static str> {
        let live = self.live.doc(main_uid)?;
        let sb = live.branch_replicas.get(branch_id)?;
        if sb.update.is_some() {
            Some("the last update from main is still waiting for the server; try again when it has answered")
        } else if !(live.syncing() && live.shared_branches) {
            Some("the live session is reconnecting; update the branch from main once it's back")
        } else {
            None
        }
    }

    /// Tell the server that shared branch `branch_id` was updated from main. `history` is the
    /// branch tab's undo and redo history from before the update, back if the server refuses it.
    /// Whether it was sent: the branch's history records the update once the server accepts it.
    pub(crate) fn live_branch_update_from_main(
        &mut self,
        main_uid: u64,
        branch_id: &str,
        new_base: &Arc<Document>,
        new_head: &Arc<Document>,
        history: (Vec<HistoryEntry>, Vec<HistoryEntry>),
    ) -> bool {
        let Some(live) = self.live.doc_mut(main_uid) else { return false };
        if !live.shared_branches || !live.client.as_ref().is_some_and(|c| c.access() == Access::Edit) {
            return false;
        }
        let session_id = live.id;
        let Some(author) = live.client.as_ref().map(|c| c.id()) else { return false };
        let Some(sb) = live.branch_replicas.get_mut(branch_id) else { return false };
        let Ok(bd) = diff(&sb.base, new_base) else { return false };
        let Ok(hd) = diff(&sb.view, new_head) else { return false };
        // `sb.base` stays the server's until it echoes the update (or refuses it, when the
        // branch's base goes back to it).
        sb.synced = new_head.clone();
        let (undo, redo) = history;
        let before = Arc::new(sb.base.document().clone());
        let head_changes = hd.changes.clone();
        let batch = sb.queue(hd);
        sb.update = Some(UpdateInFlight { batch, before, undo, redo, author, after: sb.rev, accepted: false });
        sb.sent.push_back(Sent::Update(batch));
        let req = BranchReq::UpdateFromMain { id: branch_id.to_string(), base_changes: bd.changes, head_changes };
        self.live.send(session_id, [ClientMsg::Branch(Box::new(req))]);
        true
    }

    /// Most recent main-document `ClientMsg::Changes` batch id sent for live document `main_uid`.
    pub(crate) fn live_last_batch(&self, main_uid: u64) -> Option<u64> {
        self.live.doc(main_uid).and_then(|l| l.last_batch)
    }

    /// Flush the main-document merge batch for shared branch `branch_id` and defer
    /// `SetState(Merged)` until the server confirms that batch (`before_batch`: the last batch id
    /// sent before the merge was recorded).
    pub(crate) fn live_branch_merge(&mut self, main_uid: u64, branch_id: &str, before_batch: Option<u64>) {
        if !self.live_branch_shared(main_uid, branch_id) {
            return;
        }
        let _ = self.live_edit_batch(main_uid, Some("Merge branch"));
        let sent = self.live_last_batch(main_uid).filter(|b| Some(*b) != before_batch);
        if let Some(batch_id) = sent {
            if let Some(live) = self.live.doc_mut(main_uid) {
                live.pending_merges.insert(batch_id, branch_id.to_string());
            }
        } else {
            self.live_branch_set_state(main_uid, branch_id, BranchState::Merged);
        }
    }

    /// Complete or roll back a deferred shared-branch merge once the server accepts or rejects its
    /// main-document batch.
    pub(super) fn live_branch_merge_finished(&mut self, main_uid: u64, branch_id: &str, accepted: bool) {
        if accepted {
            self.live_branch_set_state(main_uid, branch_id, BranchState::Merged);
        } else if let Some(m) = self.docs.iter_mut().find(|d| d.uid == main_uid)
            && let Some(b) = m.branches.iter_mut().find(|b| b.id == branch_id && b.state == BranchState::Merged)
        {
            b.state = BranchState::Active;
        }
    }

    /// Tell the server that shared branch `branch_id` was merged or archived.
    pub(crate) fn live_branch_set_state(&mut self, main_uid: u64, branch_id: &str, state: BranchState) {
        let Some(live) = self.live.doc_mut(main_uid) else { return };
        if !live.shared_branches || live.client.as_ref().is_none_or(|c| c.access() != Access::Edit) {
            return;
        }
        let session_id = live.id;
        let Some(sb) = live.branch_replicas.get_mut(branch_id) else { return };
        // Its refusal answers it, not an edit sent before it.
        sb.sent.push_back(Sent::State);
        let req = BranchReq::SetState { id: branch_id.to_string(), status: to_status(state) };
        self.live.send(session_id, [ClientMsg::Branch(Box::new(req))]);
    }

    /// Initial list of shared branches sent by the server right after `Welcome` (or after a
    /// reconnect). Preserves and resends any pending or offline edits made on shared branches.
    pub(super) fn live_branches_welcome(&mut self, session_id: SessionId, list: Vec<SharedBranch>) {
        let Some((main_uid, can_edit, confirmed)) = self.live.sessions.get(&session_id).and_then(|l| {
            let uid = l.doc_uid?;
            let c = l.client.as_ref()?;
            Some((uid, c.access() == Access::Edit, c.confirmed().clone()))
        }) else {
            return;
        };
        // Capture any edits made on open branch tabs while disconnected before reconciling.
        self.live_branches_sync(main_uid);
        let mut previous = match self.live.sessions.get_mut(&session_id) {
            Some(l) => {
                l.shared_branches = true;
                std::mem::take(&mut l.branch_replicas)
            }
            None => return,
        };
        let mut resend = Vec::new();
        for wb in list {
            let old = previous.remove(&wb.id);
            resend.extend(self.install_welcome_branch(session_id, main_uid, &confirmed, wb, old, can_edit));
        }
        // Re-send any branch created right before a disconnect that never reached the server.
        if can_edit {
            for (id, mut old) in previous {
                if !old.confirmed_on_server
                    && let Some(create_req) = old.pending_create.clone()
                {
                    // An update from main made before the branch reached the server goes too (it
                    // can't have been applied): the branch is as it was made, with the edits made
                    // since on top, and its tab gets back its history.
                    let dropped = old.update.take();
                    if let Some(u) = &dropped {
                        old.answered(u.batch);
                        if let BranchReq::Create { name, .. } = &create_req {
                            self.message = Some(format!(
                                "The connection dropped before the server answered the update from main of branch “{name}”; update it again"
                            ));
                        }
                    }
                    resend.push(ClientMsg::Branch(Box::new(create_req)));
                    let edits = old.replay();
                    resend.extend(edits.into_iter().map(|changes| ClientMsg::Branch(Box::new(BranchReq::Edit { id: id.clone(), changes }))));
                    let (shown, onto) = (old.synced.clone(), old.view.clone());
                    let (base, head) = (Arc::new(old.base.document().clone()), Arc::new(old.view.document().clone()));
                    if let Some(live) = self.live.sessions.get_mut(&session_id) {
                        live.branch_replicas.insert(id.clone(), old);
                    }
                    if let Some(u) = dropped {
                        if let Some(b) = self.docs.iter_mut().find(|d| d.uid == main_uid).and_then(|m| m.branches.iter_mut().find(|b| b.id == id)) {
                            b.base = base;
                        }
                        self.update_open_branch_tab(session_id, main_uid, &id, head);
                        self.restore_history(main_uid, &id, (u.undo, u.redo), &shown, &onto);
                    }
                }
            }
        }
        if !resend.is_empty() {
            self.live.send(session_id, resend);
        }
    }

    fn install_welcome_branch(
        &mut self,
        session_id: SessionId,
        main_uid: u64,
        confirmed: &Replica,
        wb: SharedBranch,
        previous: Option<SyncedBranch>,
        can_edit: bool,
    ) -> Vec<ClientMsg> {
        let mut base_rep = confirmed.clone();
        if base_rep.apply(&wb.base_diff, Mode::Lenient).is_err() {
            return Vec::new();
        }
        let mut head_rep = base_rep.clone();
        if head_rep.apply(&wb.head_diff, Mode::Lenient).is_err() {
            return Vec::new();
        }
        // An update from main the server hadn't answered is never sent again (its base half can't
        // go as an edit): the server's branch has it if it got there. The server said whether it
        // took it ([`BranchEvent::Updates`]): then the branch's history records it, as its answer
        // would have. Otherwise the branch's base tells: still the one it was made against, the
        // update didn't get there, and the branch tab gets back the history it cleared; else main's
        // changes are in the branch from someone else's update, and that history, which would undo
        // them, stays cleared.
        let mut dropped = None;
        let mut taken = false;
        let previous = previous.map(|mut old| {
            if let Some(u) = old.update.take() {
                old.answered(u.batch);
                if u.accepted {
                    taken = true;
                } else if diff(&base_rep, &u.before).is_ok_and(|d| d.changes.is_empty()) {
                    self.message =
                        Some(format!("The connection dropped before the server got the update from main of branch “{}”; update it again", wb.name));
                    dropped = Some((u.undo, u.redo));
                } else {
                    self.message = Some(format!(
                        "The connection dropped before the server answered the update from main of branch “{}”; it has main's changes now",
                        wb.name
                    ));
                }
            }
            old
        });
        let id = wb.id.clone();
        let state = from_status(wb.status);
        let base_doc = Arc::new(base_rep.document().clone());
        let updated = taken.then(|| Arc::new(head_rep.document().clone()));
        // What waits goes on top of the server's branch (`replay`); the tab keeps what it last
        // synced, so a tab busy now catches up when it isn't.
        let (waiting, next_batch, synced, stale) = match previous {
            Some(old) => {
                let waiting = if can_edit && state == BranchState::Active { old.pending } else { Vec::new() };
                (waiting, old.next_batch, old.synced, old.stale)
            }
            None => (Vec::new(), 0, Arc::new(head_rep.document().clone()), false),
        };
        let mut sb = SyncedBranch {
            base: base_rep.clone(),
            confirmed: head_rep.clone(),
            view: head_rep,
            pending: waiting,
            next_batch,
            rev: wb.rev,
            synced,
            stale,
            confirmed_on_server: true,
            pending_create: None,
            update: None,
            sent: VecDeque::new(),
        };
        let to_send: Vec<ClientMsg> =
            sb.replay().into_iter().map(|changes| ClientMsg::Branch(Box::new(BranchReq::Edit { id: id.clone(), changes }))).collect();
        let head_doc = Arc::new(sb.view.document().clone());
        let (shown, onto) = (sb.synced.clone(), sb.view.clone());
        self.live_branch_history_base(session_id, &id, base_rep);
        if state == BranchState::Active
            && let Some(live) = self.live.sessions.get_mut(&session_id)
        {
            live.branch_replicas.insert(id.clone(), sb);
        }
        if let Some(m) = self.docs.iter_mut().find(|d| d.uid == main_uid) {
            if let Some(existing) = m.branches.iter_mut().find(|b| b.id == id) {
                existing.name = wb.name;
                existing.state = state;
                existing.base = base_doc;
                existing.head = head_doc.clone();
            } else {
                m.branches.push(Branch {
                    id: wb.id,
                    name: wb.name,
                    time: wb.time,
                    client: wb.client,
                    state,
                    base: base_doc,
                    head: head_doc.clone(),
                    versions: Vec::new(),
                });
            }
        }
        self.update_open_branch_tab(session_id, main_uid, &id, head_doc);
        // The dropped update gives the branch tab back the history it cleared, as a refused one does.
        if let Some(kept) = dropped {
            self.restore_history(main_uid, &id, kept, &shown, &onto);
        }
        if let Some(head) = updated {
            branches::note_updated(self, main_uid, &id, head);
        }
        to_send
    }

    /// Give the open tab of branch `id` back the undo and redo history an update from main took
    /// (`kept`), now that the server dropped or refused the update. The steps made since stay on
    /// top, rebased from `shown` (what the tab showed, the update in it) onto `onto` (the branch
    /// without it), so undoing one takes back only that step. A tab busy now has them rebased when
    /// it catches up ([`SyncedBranch::stale`]).
    fn restore_history(&mut self, main_uid: u64, id: &str, kept: (Vec<HistoryEntry>, Vec<HistoryEntry>), shown: &Document, onto: &Replica) {
        let Some(t) = branches::tab_of(self, main_uid, id).and_then(|t| self.docs.get_mut(t)) else { return };
        let (mut undo, redo) = kept;
        let made_since = !t.history.undo.is_empty() || !t.history.redo.is_empty();
        if made_since && !busy(t) {
            rebase_history(t, &Replica::new(shown.clone()), onto);
        }
        let since = std::mem::take(&mut t.history.undo);
        let redo_since = std::mem::take(&mut t.history.redo);
        // A step made since leaves nothing to redo from before the update.
        t.history.redo = if since.is_empty() && redo_since.is_empty() { redo } else { redo_since };
        undo.extend(since);
        let over = undo.len().saturating_sub(t.history.limit.max(1));
        undo.drain(..over);
        t.history.undo = undo;
    }

    /// A live shared-branch update from the server.
    pub(super) fn live_branch_event(&mut self, session_id: SessionId, ev: BranchEvent) {
        let Some((main_uid, me, confirmed)) =
            self.live.sessions.get(&session_id).and_then(|l| Some((l.doc_uid?, l.client.as_ref()?.id(), l.client.as_ref()?.confirmed().clone())))
        else {
            return;
        };
        // The latest revision seen: an update sent now gets a later one.
        if let BranchEvent::Edited { id, rev, .. } | BranchEvent::UpdatedFromMain { id, rev, .. } = &ev
            && let Some(sb) = self.live.sessions.get_mut(&session_id).and_then(|l| l.branch_replicas.get_mut(id))
        {
            sb.rev = sb.rev.max(*rev);
        }
        match ev {
            BranchEvent::Created { author, branch } => {
                let (id, name) = (branch.id.clone(), branch.name.clone());
                // The base as the server made it: the history's versions are diffs from it.
                let mut base = confirmed.clone();
                if base.apply(&branch.base_diff, Mode::Lenient).is_ok() {
                    self.live_branch_history_new(session_id, &id, base);
                }
                self.install_shared_branch(session_id, main_uid, &confirmed, branch, author == me);
                if author != me {
                    let who = self.peer_name(session_id, author);
                    self.message = Some(format!("{who} created branch “{name}”"));
                }
            }
            BranchEvent::Edited { id, author, changes, .. } => {
                self.apply_remote_branch_edit(session_id, main_uid, &id, author == me, &changes);
            }
            BranchEvent::UpdatedFromMain { id, author, rev, base_changes, head_changes } => {
                self.live_branch_history_rebase(session_id, &id, rev, &base_changes);
                self.apply_remote_branch_update(session_id, main_uid, &id, author == me, &base_changes, &head_changes);
            }
            BranchEvent::State { id, author, status, .. } => {
                let state = from_status(status);
                let mut name = None;
                if let Some(m) = self.docs.iter_mut().find(|d| d.uid == main_uid)
                    && let Some(b) = m.branches.iter_mut().find(|b| b.id == id)
                {
                    b.state = state;
                    name = Some(b.name.clone());
                }
                if state != BranchState::Active {
                    if let Some(live) = self.live.sessions.get_mut(&session_id) {
                        live.branch_replicas.remove(&id);
                    }
                    if author != me {
                        let was_active = branches::tab_of(self, main_uid, &id) == Some(self.active);
                        branches::close_tabs(self, main_uid, Some(&id));
                        if was_active && let Some(mi) = self.docs.iter().position(|d| d.uid == main_uid) {
                            self.active = mi;
                        }
                    }
                }
                if author != me
                    && let Some(name) = name
                {
                    let who = self.peer_name(session_id, author);
                    let verb = if state == BranchState::Merged { "merged" } else { "archived" };
                    self.message = Some(format!("{who} {verb} branch “{name}”"));
                }
            }
            BranchEvent::Rejected { id, reason } => {
                self.handle_branch_rejected(session_id, main_uid, &id, &reason);
            }
            // Before the branches on a reconnect: whether the server took this client's update
            // still waiting for its answer (under a revision later than the one it was sent at).
            BranchEvent::Updates { id, updates } => {
                if let Some(u) =
                    self.live.sessions.get_mut(&session_id).and_then(|l| l.branch_replicas.get_mut(&id)).and_then(|sb| sb.update.as_mut())
                {
                    u.accepted = updates.iter().any(|(author, rev)| *author == u.author && *rev > u.after);
                }
            }
        }
    }

    fn peer_name(&self, session_id: SessionId, peer_id: u32) -> String {
        self.live.sessions.get(&session_id).and_then(|l| l.peers.get(&peer_id)).map_or_else(|| "Someone".to_string(), |p| p.name.clone())
    }

    fn handle_branch_rejected(&mut self, session_id: SessionId, main_uid: u64, id: &str, reason: &str) {
        let Some(live) = self.live.sessions.get_mut(&session_id) else { return };
        let Some(sb) = live.branch_replicas.get_mut(id) else {
            self.message = Some(format!("Shared branch change refused: {reason}"));
            return;
        };
        if !sb.confirmed_on_server {
            live.branch_replicas.remove(id);
            self.message = Some(format!("Shared branch wasn't synced: {reason}"));
            return;
        }
        // The server answers in order, so this is the refusal of the oldest request still waiting:
        // only its batch leaves `pending`. What was sent after it waits for its own answer (and
        // goes again after a disconnect).
        let refused_update = match sb.sent.pop_front() {
            Some(Sent::Edit(n)) => {
                sb.answered(n);
                None
            }
            Some(Sent::Update(n)) => {
                sb.answered(n);
                sb.update.take()
            }
            Some(Sent::State) | None => None,
        };
        let shown = sb.synced.clone();
        sb.rebuild_view();
        let onto = sb.view.clone();
        let head = Arc::new(sb.view.document().clone());
        // A refused update from main leaves the base the server has too.
        let base = Arc::new(sb.base.document().clone());
        if let Some(m) = self.docs.iter_mut().find(|d| d.uid == main_uid)
            && let Some(b) = m.branches.iter_mut().find(|b| b.id == id)
        {
            b.base = base;
            b.head = head.clone();
        }
        self.update_open_branch_tab(session_id, main_uid, id, head);
        // A refused update from main gives the branch tab back the history it cleared.
        if let Some(u) = refused_update {
            self.restore_history(main_uid, id, (u.undo, u.redo), &shown, &onto);
        }
        self.message = Some(format!("Shared branch change refused: {reason}"));
    }

    fn install_shared_branch(&mut self, session_id: SessionId, main_uid: u64, confirmed: &Replica, wb: SharedBranch, own_echo: bool) {
        let mut base_rep = confirmed.clone();
        if base_rep.apply(&wb.base_diff, Mode::Lenient).is_err() {
            return;
        }
        let mut head_rep = base_rep.clone();
        if head_rep.apply(&wb.head_diff, Mode::Lenient).is_err() {
            return;
        }
        let base_doc = Arc::new(base_rep.document().clone());
        let id = wb.id.clone();
        if own_echo {
            // Confirm server creation and keep both base and confirmed head in step with the server
            // (replaying any local edits the author already made on top).
            let head_doc = if let Some(live) = self.live.sessions.get_mut(&session_id)
                && let Some(sb) = live.branch_replicas.get_mut(&id)
            {
                sb.confirmed_on_server = true;
                sb.pending_create = None;
                sb.rev = sb.rev.max(wb.rev);
                sb.base = base_rep;
                sb.confirmed = head_rep;
                sb.rebuild_view();
                Some(Arc::new(sb.view.document().clone()))
            } else {
                None
            };
            if let Some(head_doc) = head_doc {
                if let Some(m) = self.docs.iter_mut().find(|d| d.uid == main_uid)
                    && let Some(b) = m.branches.iter_mut().find(|b| b.id == id)
                {
                    b.base = base_doc;
                    b.head = head_doc.clone();
                }
                self.update_open_branch_tab(session_id, main_uid, &id, head_doc);
            }
            return;
        }
        let head_doc = Arc::new(head_rep.document().clone());
        if let Some(live) = self.live.sessions.get_mut(&session_id) {
            live.branch_replicas.insert(
                id.clone(),
                SyncedBranch {
                    base: base_rep,
                    confirmed: head_rep.clone(),
                    view: head_rep,
                    pending: Vec::new(),
                    next_batch: 0,
                    rev: wb.rev,
                    synced: head_doc.clone(),
                    stale: false,
                    confirmed_on_server: true,
                    pending_create: None,
                    update: None,
                    sent: VecDeque::new(),
                },
            );
        }
        let state = from_status(wb.status);
        if let Some(m) = self.docs.iter_mut().find(|d| d.uid == main_uid) {
            if let Some(existing) = m.branches.iter_mut().find(|b| b.id == id) {
                existing.name = wb.name;
                existing.state = state;
                existing.base = base_doc;
                existing.head = head_doc.clone();
            } else {
                m.branches.push(Branch {
                    id: wb.id,
                    name: wb.name,
                    time: wb.time,
                    client: wb.client,
                    state,
                    base: base_doc,
                    head: head_doc.clone(),
                    versions: Vec::new(),
                });
            }
        }
        self.update_open_branch_tab(session_id, main_uid, &id, head_doc);
    }

    fn apply_remote_branch_edit(&mut self, session_id: SessionId, main_uid: u64, id: &str, own_echo: bool, changes: &[Change]) {
        let Some(live) = self.live.sessions.get_mut(&session_id) else { return };
        let Some(sb) = live.branch_replicas.get_mut(id) else { return };
        if !changes.is_empty() && sb.confirmed.apply(changes, Mode::Lenient).is_err() {
            return;
        }
        if own_echo && let Some(Sent::Edit(n)) = sb.sent.pop_front() {
            sb.answered(n);
        }
        sb.rebuild_view();
        let head_doc = Arc::new(sb.view.document().clone());
        if let Some(m) = self.docs.iter_mut().find(|d| d.uid == main_uid)
            && let Some(b) = m.branches.iter_mut().find(|b| b.id == id)
        {
            b.head = head_doc.clone();
        }
        self.update_open_branch_tab(session_id, main_uid, id, head_doc);
    }

    fn apply_remote_branch_update(
        &mut self,
        session_id: SessionId,
        main_uid: u64,
        id: &str,
        own_echo: bool,
        base_changes: &[Change],
        head_changes: &[Change],
    ) {
        let Some(live) = self.live.sessions.get_mut(&session_id) else { return };
        let Some(sb) = live.branch_replicas.get_mut(id) else { return };
        if sb.base.apply(base_changes, Mode::Lenient).is_err() || sb.confirmed.apply(head_changes, Mode::Lenient).is_err() {
            return;
        }
        // Its own update answered: its head changes leave `pending` (when still there), and the
        // branch's history records it as the server made it.
        let mine = if own_echo && let Some(Sent::Update(n)) = sb.sent.pop_front() {
            sb.answered(n);
            sb.update.take()
        } else {
            None
        };
        let updated = mine.map(|_| Arc::new(sb.confirmed.document().clone()));
        sb.rebuild_view();
        let base_doc = Arc::new(sb.base.document().clone());
        let head_doc = Arc::new(sb.view.document().clone());
        if let Some(m) = self.docs.iter_mut().find(|d| d.uid == main_uid)
            && let Some(b) = m.branches.iter_mut().find(|b| b.id == id)
        {
            b.base = base_doc;
            b.head = head_doc.clone();
        }
        self.update_open_branch_tab(session_id, main_uid, id, head_doc);
        if let Some(head) = updated {
            branches::note_updated(self, main_uid, id, head);
        }
    }

    /// Show `head_doc` in branch `id`'s open tab, or (in a gesture or preview) mark the tab to
    /// catch up once that ends ([`SyncedBranch::stale`]).
    fn update_open_branch_tab(&mut self, session_id: SessionId, main_uid: u64, id: &str, head_doc: Arc<Document>) {
        let Some(tab) = branches::tab_of(self, main_uid, id).and_then(|ti| self.docs.get(ti)) else { return };
        if busy(tab) {
            if let Some(live) = self.live.sessions.get_mut(&session_id)
                && let Some(sb) = live.branch_replicas.get_mut(id)
            {
                sb.stale = true;
            }
            return;
        }
        let tab_uid = tab.uid;
        let client_id = tab.doc.client_id();
        let mut doc = (*head_doc).clone();
        doc.set_client_id(client_id);
        let next_id = tab.doc.next_id();
        if next_id.0 > doc.next_id().0 {
            doc.reserve_ids(figcraft_doc::NodeId(next_id.0 - 1));
        }
        let doc = Arc::new(doc);
        if let Some(live) = self.live.sessions.get_mut(&session_id)
            && let Some(sb) = live.branch_replicas.get_mut(id)
        {
            sb.synced = doc.clone();
            sb.stale = false;
        }
        if let Some(m) = self.docs.iter_mut().find(|d| d.uid == main_uid)
            && let Some(b) = m.branches.iter_mut().find(|b| b.id == id)
        {
            b.head = doc.clone();
        }
        self.apply_remote(tab_uid, doc);
    }
}
