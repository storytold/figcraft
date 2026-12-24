//! Shared branches in a live session: sync branch creation, edits, updates from main, and
//! merge/archive state changes across everyone connected to the same server file.

use std::sync::Arc;

use figcraft_doc::branch_review::{BranchReview, Decision, Reviewers};

use figcraft_collab::message::{BranchEvent, BranchReq, BranchStatus, ClientMsg, SharedBranch};
use figcraft_collab::{Access, Change, Mode, Replica, diff, diff_restoring};
use figcraft_doc::Document;
use figcraft_format::{Branch, BranchState};

use super::types::SessionId;
use super::{Session, busy};
use crate::branches;

/// Synced state of one shared branch on this client.
pub(super) struct SyncedBranch {
    /// Server revision of the branch state used for a merge.
    rev: u64,
    /// Confirmed base on the server.
    pub(super) base: Replica,
    /// Confirmed head on the server (updated only from server events).
    pub(super) confirmed: Replica,
    /// Optimistic local view (`confirmed` with `pending` applied on top).
    pub(super) view: Replica,
    /// Local edits awaiting server echo (or reconnect).
    pub(super) pending: Vec<Vec<Change>>,
    /// The tab document as last diffed or installed.
    pub(super) synced: Arc<Document>,
    /// The design the open tab was last in step with, while the branch moved on without it (the
    /// tab was busy: a version preview, a gesture): its own changes since go on top of the branch
    /// as it is now before anything of it is sent ([`Session::live_branch_edit`]).
    tab_base: Option<Arc<Document>>,
    /// Whether the server has confirmed this branch exists.
    pub(super) confirmed_on_server: bool,
    /// Original create request while awaiting server confirmation.
    pub(super) pending_create: Option<BranchReq>,
    reviews_ready: bool,
}

pub(super) struct PendingReview {
    reviewer: String,
    previous: Option<BranchReview>,
    review: BranchReview,
}

impl PendingReview {
    fn message(&self, id: &str) -> ClientMsg {
        ClientMsg::Branch(Box::new(BranchReq::Review { id: id.to_owned(), reviewer: self.reviewer.clone(), review: self.review.clone() }))
    }
}

impl SyncedBranch {
    fn rebuild_view(&mut self) {
        let mut next = self.confirmed.clone();
        for batch in &self.pending {
            let _ = next.apply(batch, Mode::Lenient);
        }
        self.view = next;
    }

    /// The branch moved on to `head`: until its open tab takes it, the tab stays where it was.
    fn moved_to(&mut self, head: Arc<Document>) {
        self.tab_base = Some(self.since());
        self.synced = head;
    }

    /// The design the open tab was last in step with.
    fn since(&self) -> Arc<Document> {
        self.tab_base.clone().unwrap_or_else(|| self.synced.clone())
    }
}

/// `head` as a branch tab with client id `client` that made ids up to `next` shows it.
fn for_tab(head: &Document, client: u32, next: figcraft_doc::NodeId) -> Document {
    let mut doc = head.clone();
    doc.set_client_id(client);
    if next.0 > doc.next_id().0 {
        doc.reserve_ids(figcraft_doc::NodeId(next.0 - 1));
    }
    doc
}

/// The tab's own changes from `base` to `tab`, made to `head`; where both changed the same thing,
/// the tab's change, as the later one. `None` when they can't be combined.
fn on_top(base: &Document, tab: &Document, head: &Document) -> Option<Document> {
    use figcraft_collab::merge::{self, Side};
    let plan = merge::plan(base, tab, head).ok()?;
    let (mut doc, touched) = plan.merge(head, Side::Branch, &|_| Some(Side::Branch)).ok()?;
    doc.mark_dirty(touched);
    Some(doc)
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

/// Review notes of one branch the server never took: kept by the tab they were written in and the
/// file it showed (its path, its session on the server), so they are there when the file opens
/// again in another tab.
pub(super) struct ReviewDrafts {
    tab: u64,
    path: Option<String>,
    session: Option<u64>,
    branch: String,
    notes: Vec<(String, BranchReview)>,
}

impl ReviewDrafts {
    /// Of the file in tab `tab`, saved at `path`, in server session `session`.
    fn of(&self, tab: u64, path: Option<&str>, session: Option<u64>) -> bool {
        let same_path = self.path.as_deref().zip(path).is_some_and(|(a, b)| crate::file_access::same_file(a, b));
        self.tab == tab || same_path || (session.is_some() && self.session == session)
    }
}

/// The server session `live` is in (the same for the file each time it is joined).
fn server_session(live: &super::Live) -> Option<u64> {
    live.client.as_ref().map(|c| c.resume().session)
}

impl super::Lives {
    /// Keep `pending` as drafts of branch `id` of the file in tab `main`, saved at `path` (for a tab
    /// closed since: where it was) and in server session `session`.
    fn keep_review_drafts(
        &mut self,
        main: u64,
        path: Option<String>,
        session: Option<u64>,
        id: &str,
        pending: impl IntoIterator<Item = PendingReview>,
    ) {
        let mut notes = pending.into_iter().map(|p| (p.reviewer, p.review)).peekable();
        if notes.peek().is_none() {
            return;
        }
        let path = path.or_else(|| self.closed_files.get(&main).cloned());
        let drafts = match self.review_drafts.iter().position(|d| d.tab == main && d.branch == id) {
            Some(i) => &mut self.review_drafts[i],
            None => {
                self.review_drafts.push(ReviewDrafts { tab: main, path: None, session: None, branch: id.to_owned(), notes: Vec::new() });
                let last = self.review_drafts.len() - 1;
                &mut self.review_drafts[last]
            }
        };
        // Where the file is now (a Save As moves it).
        drafts.path = path.or(drafts.path.take());
        drafts.session = drafts.session.or(session);
        drafts.notes.extend(notes);
    }

    /// A session that is over (left, or failed for good) keeps the notes the server never
    /// acknowledged as drafts.
    pub(super) fn keep_unacknowledged_reviews(&mut self, live: &mut super::Live) {
        let Some(main) = live.doc_uid else { return };
        let session = server_session(live);
        for (id, pending) in std::mem::take(&mut live.pending_reviews) {
            self.keep_review_drafts(main, None, session, &id, pending);
        }
        self.closed_files.remove(&main);
    }
}

impl Session {
    /// Whether branch `id` of document `uid` is synced with the live session's server.
    pub(crate) fn live_branch_shared(&self, uid: u64, id: &str) -> bool {
        self.live.doc(uid).is_some_and(|l| l.syncing() && l.shared_branches && l.branch_replicas.contains_key(id))
    }

    pub fn branch_reviewer_name(&self, main: u64) -> String {
        self.live.doc(main).and_then(|l| l.info.as_ref()).map(|i| i.name.clone()).unwrap_or_else(|| crate::cmd::comment::user_name(self))
    }

    /// Unsent notes stay available even after the server closes the branch, and after the file
    /// is closed and opened again (from the same path, or joined in the same session).
    pub fn branch_review_drafts(&self, main: u64, id: &str) -> Vec<(String, BranchReview)> {
        let (path, session) = self.drafts_file(main);
        self.live
            .review_drafts
            .iter()
            .filter(|d| d.branch == id && d.of(main, path.as_deref(), session))
            .flat_map(|d| d.notes.iter().cloned())
            .collect()
    }

    pub(crate) fn dismiss_review_drafts(&mut self, main: u64, id: String) {
        let (path, session) = self.drafts_file(main);
        self.live.review_drafts.retain(|d| !(d.branch == id && d.of(main, path.as_deref(), session)));
    }

    pub(super) fn keep_review_drafts(&mut self, main: u64, id: &str, pending: impl IntoIterator<Item = PendingReview>) {
        let (path, session) = self.drafts_file(main);
        self.live.keep_review_drafts(main, path, session, id, pending);
    }

    /// The tab with uid `main` closes: the review notes its session keeps belong to its file, where
    /// it is saved now (Save As may have moved it since the notes were kept).
    pub(crate) fn review_drafts_tab_closed(&mut self, main: u64) {
        let Some(path) = self.docs.iter().find(|d| d.uid == main).and_then(|d| d.path.clone()) else { return };
        for d in self.live.review_drafts.iter_mut().filter(|d| d.tab == main) {
            d.path = Some(path.clone());
        }
        if self.live.doc(main).is_some_and(|l| !l.pending_reviews.is_empty()) {
            self.live.closed_files.insert(main, path);
        }
    }

    /// Where the file in tab `main` is saved, and the server session it is in.
    fn drafts_file(&self, main: u64) -> (Option<String>, Option<u64>) {
        let path = self.docs.iter().find(|d| d.uid == main).and_then(|d| d.path.clone());
        (path, self.live.doc(main).and_then(server_session))
    }

    /// Shared decisions become visible on server confirmation, in the same order for all peers.
    pub(crate) fn send_branch_review(&mut self, main: u64, id: &str, reviewer: &str, review: &BranchReview) -> Result<bool, &'static str> {
        let Some(live) = self.live.doc_mut(main) else { return Ok(false) };
        let connected = live.shared_branches && !live.disconnected();
        let Some(branch) = live.branch_replicas.get_mut(id) else { return Ok(false) };
        if !branch.reviews_ready || !connected {
            return Err("branch reviews require a connected server with review support");
        }
        let queue = live.pending_reviews.entry(id.to_owned()).or_default();
        if queue.iter().any(|p| p.reviewer == reviewer) {
            return Err("waiting for the previous review for this person");
        }
        let previous = self
            .docs
            .iter()
            .find(|d| d.uid == main)
            .and_then(|m| m.branches.iter().find(|b| b.id == id))
            .and_then(|b| b.reviewers.get(reviewer))
            .cloned();
        let pending = PendingReview { reviewer: reviewer.to_owned(), previous, review: review.clone() };
        let msg = pending.message(id);
        let session_id = live.id;
        queue.push_back(pending);
        self.live.send(session_id, [msg]);
        Ok(true)
    }

    /// A submission still waiting for the server, including across a reconnect.
    pub fn branch_reviews_pending(&self, main: u64, id: &str) -> bool {
        self.live.doc(main).and_then(|l| l.pending_reviews.get(id)).is_some_and(|q| !q.is_empty())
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
                    synced,
                    tab_base: None,
                    rev: 0,
                    confirmed_on_server: false,
                    reviews_ready: false,
                    pending_create: Some(req.clone()),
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
        let mut doc = tab.document_itself().clone();
        let (tab_uid, client, next) = (tab.uid, doc.client_id(), doc.next_id());
        let Some(live) = self.live.doc_mut(main_uid) else { return };
        if !live.client.as_ref().is_some_and(|c| c.access() == Access::Edit) {
            return;
        }
        let session_id = live.id;
        let send_now = live.shared_branches;
        let Some(sb) = live.branch_replicas.get_mut(branch_id) else { return };
        // The branch moved on while the tab was busy: the tab takes it, keeping its own changes
        // since, rather than sending back the design it still shows (that would undo the rest).
        // When its changes and the branch's can't go together (each moving a frame into the
        // other), it takes the branch, and its own design opens beside the file.
        let (mut caught_up, mut lost) = (None, None);
        if let Some(base) = sb.tab_base.take() {
            let head = sb.view.document();
            let merged = on_top(&base, &doc, head).unwrap_or_else(|| {
                lost = Some(doc.clone());
                head.clone()
            });
            doc = Arc::new(for_tab(&merged, client, next));
            caught_up = Some(doc.clone());
        }
        if Arc::ptr_eq(&sb.synced, &doc) {
            return;
        }
        let Ok(d) = diff(&sb.view, &doc) else { return };
        sb.view = d.replica;
        sb.synced = doc.clone();
        if let Some(doc) = caught_up {
            if let Some(m) = self.docs.iter_mut().find(|d| d.uid == main_uid)
                && let Some(b) = m.branches.iter_mut().find(|b| b.id == branch_id)
            {
                b.head = doc.clone();
            }
            self.apply_remote(tab_uid, doc);
        }
        if let Some(mine) = lost {
            self.branch_design_beside(main_uid, branch_id, &mine, true);
        }
        let Some(live) = self.live.doc_mut(main_uid) else { return };
        let Some(sb) = live.branch_replicas.get_mut(branch_id) else { return };
        if !d.changes.is_empty() {
            sb.pending.push(d.changes.clone());
            if let Some(m) = self.docs.iter_mut().find(|d| d.uid == main_uid)
                && let Some(b) = m.branches.iter_mut().find(|b| b.id == branch_id)
            {
                b.head = doc;
            }
            if send_now {
                self.live.send(session_id, [ClientMsg::Branch(Box::new(BranchReq::Edit { id: branch_id.to_string(), changes: d.changes }))]);
            }
        }
    }

    /// Your design `mine` of shared branch `branch_id` of main file `main_uid` couldn't go together
    /// with what was synced meanwhile: it opens beside the file, and you are told.
    fn branch_design_beside(&mut self, main_uid: u64, branch_id: &str, mine: &Arc<Document>, active: bool) {
        let name = format!("{} (your changes that couldn't sync)", mine.name);
        let mut copy = crate::DocState::new((**mine).clone(), None);
        Arc::make_mut(&mut copy.doc).name = name.clone();
        self.docs.push(copy);
        let branch = self.docs.iter().find(|d| d.uid == main_uid).and_then(|m| m.branches.iter().find(|b| b.id == branch_id)).map(|b| b.name.clone());
        let branch = branch.unwrap_or_else(|| mine.name.clone());
        self.message = Some(if active {
            format!("Your changes on branch “{branch}” couldn't go together with what was synced meanwhile: they are open beside it as “{name}”")
        } else {
            format!(
                "Branch “{branch}” was closed while you were away, before your changes on it reached the server: they are open beside it as “{name}”"
            )
        });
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

    /// Tell the server that shared branch `branch_id` was updated from main.
    pub(crate) fn live_branch_update_from_main(&mut self, main_uid: u64, branch_id: &str, new_base: &Arc<Document>, new_head: &Arc<Document>) {
        let Some(live) = self.live.doc_mut(main_uid) else { return };
        if !live.shared_branches || !live.client.as_ref().is_some_and(|c| c.access() == Access::Edit) {
            return;
        }
        let session_id = live.id;
        let Some(sb) = live.branch_replicas.get_mut(branch_id) else { return };
        // Restoring diffs: a layer main brings into this branch for the first time carries its
        // token explicitly (zero included) — an ordinary diff omits a zero, and the branch has
        // no tombstone for a layer it never held, so the server would derive a fresh identity
        // for it. (For a server not yet proven token-capable, `Lives::send` strips again.)
        let Ok(bd) = diff_restoring(&sb.base, new_base) else { return };
        let Ok(hd) = diff_restoring(&sb.view, new_head) else { return };
        sb.base = bd.replica;
        sb.view = hd.replica;
        sb.synced = new_head.clone();
        sb.pending.push(hd.changes.clone());
        let req = BranchReq::UpdateFromMain { id: branch_id.to_string(), base_changes: bd.changes, head_changes: hd.changes };
        self.live.send(session_id, [ClientMsg::Branch(Box::new(req))]);
    }

    /// A shown merge is the file's to save once its session's client no longer waits on it:
    /// accepted, refused (and rolled back), or dropped by a rejoin that replaced the design. A tab
    /// whose session is gone (left, or over for good with nothing to rejoin) never hears, nor does
    /// one whose session can't go on by itself until it is joined again: it goes back to its
    /// design without the merge, keeping the edits made since (joining again then starts from the
    /// server's state without the merge, and the server's version has it if it took it). Whether
    /// any tab changed.
    pub(crate) fn live_merges_decided(&mut self) -> bool {
        let mut changed = false;
        for i in 0..self.docs.len() {
            let ds = &self.docs[i];
            let uid = ds.uid;
            let Some(p) = &ds.pending_merge else { continue };
            let live = self.live.doc(uid);
            let stranded = live.is_some_and(|l| l.client.is_none() && l.rejoinable());
            if !stranded && live.is_some_and(|l| l.client.as_ref().is_none_or(|c| c.merging(&p.branch))) {
                continue;
            }
            if live.is_none() || stranded {
                // Not inside a command group: a failed one puts its documents back as they were,
                // the merge in them, so the marker that keeps it out of saves stays until it ends.
                if self.group_depth > 0 {
                    continue;
                }
                self.merge_left_undecided(i);
                if let Some(held) = self.live.doc_mut(uid).and_then(|l| l.stranded.as_mut()) {
                    held.confirmed = held.before_merges.clone();
                }
            }
            self.docs[i].pending_merge = None;
            changed = true;
        }
        changed
    }

    /// Document `uid` shows a merge whose session is gone and that wasn't undone yet.
    pub(crate) fn live_merge_left_undecided(&self, uid: u64) -> bool {
        self.docs.iter().any(|d| d.uid == uid && d.pending_merge.is_some()) && self.live.doc(uid).is_none()
    }

    /// Tab `i` left its session while the server still had its merge to decide.
    fn merge_left_undecided(&mut self, i: usize) {
        let ds = &mut self.docs[i];
        // The merge is rolled back in the design itself: a gesture under way is cancelled (its
        // start still holds the merge) and previews shown over it end first.
        if let Some(gesture) = ds.interaction.take() {
            ds.doc = gesture.doc;
            ds.selection = gesture.selection;
        }
        if let Some(base) = ds.text_preview.take() {
            ds.doc = base;
        }
        ds.end_preview();
        let Some(p) = ds.pending_merge.clone() else { return };
        let (uid, name) = (ds.uid, ds.doc.name.clone());
        let (doc, mine) = match ds.saved_design() {
            Ok(doc) => (doc, None),
            // An edit made since builds on the merge: the whole version opens beside it.
            Err(_) => (p.before.clone(), Some(ds.doc.clone())),
        };
        // As a document from elsewhere: the page shown, the selection and edits stay where they can.
        self.apply_remote(uid, doc);
        // The steps since the merge (a batch's or group's taken before this ran too) go back to
        // designs that hold it: each is taken out of them, so undo and redo keep the edits but
        // never bring the merge back. A step that can't do without it ends the history there.
        if let Some(ds) = self.docs.get_mut(i) {
            for steps in [&mut ds.history.undo, &mut ds.history.redo] {
                // Newest first: an older step is only reached through the newer ones.
                let mut kept = steps.len();
                for (at, step) in steps.iter_mut().enumerate().rev() {
                    match p.taken_out_of(&step.doc) {
                        Ok(doc) => step.doc = doc,
                        Err(_) => {
                            kept = steps.len() - at - 1;
                            break;
                        }
                    }
                }
                let cut = steps.len() - kept;
                steps.drain(..cut);
            }
        }
        self.message = Some(format!("The session ended before the server decided the branch merge: {name} is back as it was without it"));
        if let Some(mine) = mine {
            let mut copy = crate::DocState::new((*mine).clone(), None);
            Arc::make_mut(&mut copy.doc).name = format!("{name} (with the undecided merge)");
            self.docs.push(copy);
        }
    }

    /// Shared branch `id` of the file in tab `uid` is open in a tab that hasn't taken the branch as
    /// the server has it: it is busy (a version preview, a gesture), or it still has to catch up.
    pub(crate) fn live_branch_tab_behind(&self, uid: u64, id: &str) -> bool {
        let Some(sb) = self.live.doc(uid).and_then(|l| l.branch_replicas.get(id)) else { return false };
        let tab = branches::tab_of(self, uid, id).and_then(|ti| self.docs.get(ti));
        tab.is_some_and(|t| busy(t) || sb.tab_base.is_some())
    }

    pub fn branch_merge_pending(&self, uid: u64, id: &str) -> bool {
        self.live.doc(uid).and_then(|l| l.client.as_ref()).is_some_and(|c| c.merging(id))
    }

    /// Queue the merge as a single server decision, including when its document diff is empty.
    pub(crate) fn submit_reviewed_merge(&mut self, uid: u64, branch: &str, doc: &Arc<Document>, confirmed: bool) -> Result<bool, String> {
        let Some(live) = self.live.doc_mut(uid) else { return Ok(false) };
        let Some(replica) = live.branch_replicas.get(branch) else { return Ok(false) };
        if !live.shared_branches || live.disconnected() {
            return Err("reconnect before merging a shared branch".into());
        }
        if !live.reviewed_merges {
            return Err("upgrade the session server to merge a shared branch atomically".into());
        }
        if !replica.confirmed_on_server || !replica.pending.is_empty() {
            return Err("waiting for the server to confirm branch edits before merging".into());
        }
        if live.hold > 0 {
            return Err("finish the command group before merging a shared branch".into());
        }
        let client = live.client.as_mut().ok_or("waiting for the session")?;
        let msg = client.merge_branch(doc, branch, replica.rev, confirmed).map_err(|e| e.to_string())?;
        live.synced = Some(doc.clone());
        let id = live.id;
        self.live.send(id, msg);
        Ok(true)
    }

    /// Whether shared branch `id` of document `uid` merges the way a server from before reviews
    /// takes it: its main batch first, then the branch's state.
    pub(crate) fn live_merges_in_two_steps(&self, uid: u64, id: &str) -> bool {
        self.live_branch_shared(uid, id) && self.live.doc(uid).is_some_and(|l| !l.reviewed_merges)
    }

    /// Most recent main-document `ClientMsg::Changes` batch id sent for live document `main_uid`.
    pub(crate) fn live_last_batch(&self, main_uid: u64) -> Option<u64> {
        self.live.doc(main_uid).and_then(|l| l.last_batch)
    }

    /// On a server from before reviews: flush the main-document merge batch for shared branch
    /// `branch_id` and defer `SetState(Merged)` until the server confirms that batch
    /// (`before_batch`: the last batch id sent before the merge was recorded).
    pub(crate) fn live_branch_merge(&mut self, main_uid: u64, branch_id: &str, before_batch: Option<u64>) {
        self.live_edit(main_uid, Some("Merge branch"));
        let sent = self.live_last_batch(main_uid).filter(|b| Some(*b) != before_batch);
        if let Some(batch_id) = sent {
            if let Some(live) = self.live.doc_mut(main_uid) {
                live.pending_merges.insert(batch_id, branch_id.to_string());
            }
        } else {
            self.live_branch_set_state(main_uid, branch_id, BranchState::Merged);
        }
    }

    /// Complete or roll back a deferred two-step merge once the server accepts or rejects its
    /// main-document batch.
    pub(super) fn live_branch_merge_finished(&mut self, main_uid: u64, branch_id: &str, accepted: bool) {
        if accepted {
            self.live_branch_set_state(main_uid, branch_id, BranchState::Merged);
        } else if let Some(m) = self.docs.iter_mut().find(|d| d.uid == main_uid)
            && let Some(b) = m.branches_mut().iter_mut().find(|b| b.id == branch_id && b.state == BranchState::Merged)
        {
            b.state = BranchState::Active;
        }
    }

    /// Tell the server that shared branch `branch_id` was merged or archived.
    pub(crate) fn live_branch_set_state(&mut self, main_uid: u64, branch_id: &str, state: BranchState) {
        let Some(session_id) = self
            .live
            .doc(main_uid)
            .filter(|l| {
                l.shared_branches && l.branch_replicas.contains_key(branch_id) && l.client.as_ref().is_some_and(|c| c.access() == Access::Edit)
            })
            .map(|l| l.id)
        else {
            return;
        };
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
            if let Some(msg) = self.install_welcome_branch(session_id, main_uid, &confirmed, wb, old, can_edit) {
                resend.push(msg);
            }
        }
        // Re-send any branch created right before a disconnect that never reached the server.
        for (id, old) in previous {
            if can_edit
                && !old.confirmed_on_server
                && let Some(create_req) = old.pending_create.clone()
            {
                resend.push(ClientMsg::Branch(Box::new(create_req)));
                for batch in &old.pending {
                    if !batch.is_empty() {
                        resend.push(ClientMsg::Branch(Box::new(BranchReq::Edit { id: id.clone(), changes: batch.clone() })));
                    }
                }
                if let Some(live) = self.live.sessions.get_mut(&session_id) {
                    live.branch_replicas.insert(id, old);
                }
            } else {
                let pending = self.live.doc_mut(main_uid).and_then(|l| l.pending_reviews.remove(&id)).unwrap_or_default();
                self.keep_review_drafts(main_uid, &id, pending);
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
    ) -> Option<ClientMsg> {
        let mut base_rep = confirmed.clone();
        if base_rep.apply(&wb.base_diff, Mode::Lenient).is_err() {
            return None;
        }
        let mut head_rep = base_rep.clone();
        if head_rep.apply(&wb.head_diff, Mode::Lenient).is_err() {
            return None;
        }
        let mut pending = Vec::new();
        let mut view_rep = head_rep.clone();
        let mut to_send = None;
        let tab_base = previous.as_ref().map(SyncedBranch::since);
        let mut beside = false;
        if can_edit
            && let Some(old) = previous
            && !old.pending.is_empty()
        {
            // Edits of yours that no longer go on the branch as the server has it (a frame moved
            // into one that was moved into it meanwhile), or that can't go on it at all (it was
            // merged or archived meanwhile), aren't sent: the design they were in opens beside
            // the file, so none is lost. A layer the server already has was made by an edit it
            // took before the connection dropped (the layer's id is yours, and the replay up to
            // that edit has it): that edit isn't lost.
            let mut replayed = head_rep.clone();
            let mut partial = false;
            for batch in &old.pending {
                let made = replayed.document();
                let batch: Vec<Change> =
                    batch.iter().filter(|c| !matches!(c, Change::Create { id, .. } if made.node(*id).is_some())).cloned().collect();
                partial |= !replayed.apply(&batch, Mode::Lenient).is_ok_and(|a| a.skipped == 0);
            }
            let net = diff(&head_rep, replayed.document()).ok().filter(|net| !net.changes.is_empty());
            let active = wb.status == BranchStatus::Active;
            if partial || !active && net.is_some() {
                let tab = branches::tab_of(self, main_uid, &wb.id).and_then(|t| self.docs.get(t));
                let mine = tab.map_or_else(|| Arc::new(old.view.document().clone()), |t| t.document_itself().clone());
                self.branch_design_beside(main_uid, &wb.id, &mine, active);
                beside = true;
            }
            if let Some(net) = net.filter(|_| active) {
                view_rep = net.replica;
                pending.push(net.changes.clone());
                to_send = Some(ClientMsg::Branch(Box::new(BranchReq::Edit { id: wb.id.clone(), changes: net.changes })));
            }
        }
        let base_doc = Arc::new(base_rep.document().clone());
        let head_doc = Arc::new(view_rep.document().clone());
        let id = wb.id.clone();
        let state = from_status(wb.status);
        // Closed while you were away (rather than closed before, its tab reopened here).
        let closed_meanwhile = state != BranchState::Active
            && self
                .docs
                .iter()
                .find(|d| d.uid == main_uid)
                .and_then(|m| m.branches.iter().find(|b| b.id == id))
                .is_some_and(|b| b.state == BranchState::Active);
        self.live_branch_history_base(session_id, &id, base_rep.clone());
        if state == BranchState::Active
            && let Some(live) = self.live.sessions.get_mut(&session_id)
        {
            live.branch_replicas.insert(
                id.clone(),
                SyncedBranch {
                    base: base_rep,
                    confirmed: head_rep,
                    view: view_rep,
                    pending,
                    synced: head_doc.clone(),
                    tab_base: tab_base.clone(),
                    rev: wb.rev,
                    confirmed_on_server: true,
                    reviews_ready: false,
                    pending_create: None,
                },
            );
        }
        if let Some(m) = self.docs.iter_mut().find(|d| d.uid == main_uid) {
            if let Some(existing) = m.branches.iter_mut().find(|b| b.id == id) {
                existing.name = wb.name;
                existing.state = state;
                existing.base = base_doc;
                existing.head = head_doc.clone();
            } else {
                m.branches.push(Branch {
                    reviewers: Default::default(),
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
        if state == BranchState::Active {
            self.update_open_branch_tab(session_id, main_uid, &id, head_doc);
        } else if closed_meanwhile && let Some(tab) = branches::tab_of(self, main_uid, &id).and_then(|t| self.docs.get(t)) {
            // The branch was closed while you were away: its tab closes, as when it is closed
            // while you are here. What the tab has that it never sent (it was busy, showing a
            // version, or nothing was synced of it yet) opens beside the file first. A branch
            // closed before keeps its reopened tab, with what it has, as it does while connected.
            let mine = tab.document_itself().clone();
            let since = tab_base.unwrap_or_else(|| head_doc.clone());
            let unsent = diff(&Replica::new((*since).clone()), &mine).is_ok_and(|d| !d.changes.is_empty());
            if unsent && !beside {
                self.branch_design_beside(main_uid, &id, &mine, false);
            }
            self.close_branch_tabs(main_uid, &id);
        }
        to_send
    }

    /// Branch `id` of main file `main_uid` was closed: its tabs close, and main shows where the
    /// branch did.
    fn close_branch_tabs(&mut self, main_uid: u64, id: &str) {
        let was_active = branches::tab_of(self, main_uid, id) == Some(self.active);
        branches::close_tabs(self, main_uid, Some(id));
        if was_active && let Some(mi) = self.docs.iter().position(|d| d.uid == main_uid) {
            self.active = mi;
        }
    }

    /// The server's list of branch `id`'s reviews (on joining, or once a review of yours was
    /// decided): it settles the reviews of yours still waiting, sending again those it doesn't
    /// have, and replaces the branch's reviews.
    fn live_branch_reviews(&mut self, session_id: SessionId, main_uid: u64, id: &str, reviewers: Reviewers) {
        if !figcraft_doc::branch_review::valid_reviewers(&reviewers) {
            return;
        }
        // A request for you this file hasn't seen yet (made while you were away), unless it is
        // your own one the list confirms, or its branch was merged or archived since: that one
        // can't be answered any more.
        let you = self.branch_reviewer_name(main_uid);
        let branch = self.docs.iter().find(|d| d.uid == main_uid).and_then(|m| m.branches.iter().find(|b| b.id == id));
        let active = branch.is_some_and(|b| b.state == BranchState::Active);
        let seen = branch.and_then(|b| b.reviewers.get(&you)).cloned();
        let mut invited = active && reviewers.get(&you).is_some_and(|r| r.decision == Decision::Requested && seen.as_ref() != Some(r));
        if let Some(live) = self.live.doc_mut(main_uid) {
            if live.pending_reviews.get(id).is_some_and(|q| q.iter().any(|p| p.reviewer == you && reviewers.get(&you) == Some(&p.review))) {
                invited = false;
            }
            let branch = live.branch_replicas.get_mut(id);
            let can_retry = branch.is_some() && live.client.as_ref().is_some_and(|c| c.access() == Access::Edit);
            if let Some(b) = branch {
                b.reviews_ready = true;
            }
            let mut resend = Vec::new();
            let mut failed = Vec::new();
            for p in live.pending_reviews.remove(id).unwrap_or_default() {
                let current = reviewers.get(&p.reviewer);
                if current == Some(&p.review) {
                    continue;
                }
                if !can_retry || current != p.previous.as_ref() {
                    self.message = Some(format!("Unsubmitted review for {}. Your note: {}", p.reviewer, p.review.note));
                    failed.push(p);
                    continue;
                }
                resend.push(p.message(id));
                live.pending_reviews.entry(id.to_owned()).or_default().push_back(p);
            }
            // Saying a review of yours wasn't submitted comes first.
            invited &= failed.is_empty();
            self.keep_review_drafts(main_uid, id, failed);
            self.live.send(session_id, resend);
        }
        let name = self.store_reviews(main_uid, id, false, |rows| (*rows != reviewers).then_some(reviewers));
        if let Some(name) = name.filter(|_| invited) {
            self.announce_invite(name);
        }
    }

    /// Branch `name` asks for your review: said with the other requests this poll or sync brought
    /// (a reconnect brings each branch's list) once it is done.
    fn announce_invite(&mut self, name: String) {
        self.live.invites.push(name);
    }

    /// A poll or sync is done: the review requests it brought are said in one message, ahead of
    /// any other notice it left (a peer joining after them doesn't hide them). While batches are
    /// left over for the next pass they wait, so a reconnect taken in over several frames still
    /// says them together.
    pub(super) fn live_invites_say(&mut self) {
        if self.live.sliced {
            return;
        }
        let names: Vec<String> = self.live.invites.drain(..).map(|n| format!("“{n}”")).collect();
        let Some((last, rest)) = names.split_last() else { return };
        let said = if rest.is_empty() {
            format!("You were asked to review branch {last}")
        } else {
            format!("You were asked to review branches {} and {last}", rest.join(", "))
        };
        self.message = Some(match self.message.take() {
            Some(other) => format!("{said}. {other}"),
            None => said,
        });
    }

    /// A live shared-branch update from the server.
    pub(super) fn live_branch_event(&mut self, session_id: SessionId, ev: BranchEvent) {
        let Some((main_uid, me, confirmed)) =
            self.live.sessions.get(&session_id).and_then(|l| Some((l.doc_uid?, l.client.as_ref()?.id(), l.client.as_ref()?.confirmed().clone())))
        else {
            return;
        };
        // Every change to a branch raises its revision. An event no newer than the branch as this
        // client holds it waited for a busy tab while a reconnect installed the branch from the
        // server's list: that list already has it, and applying it again would take the branch
        // (and the revision a merge is checked against) back.
        // An edit of yours that changed nothing (someone made the same change first) is
        // acknowledged at the revision the branch already has: it settles that edit.
        let covered = match &ev {
            BranchEvent::Edited { id, rev, author, changes } if *author == me && changes.is_empty() => {
                self.live.doc(main_uid).and_then(|l| l.branch_replicas.get(id)).is_some_and(|b| *rev < b.rev || b.pending.is_empty())
            }
            BranchEvent::Edited { id, rev, .. } | BranchEvent::UpdatedFromMain { id, rev, .. } | BranchEvent::Reviewed { id, rev, .. } => {
                self.live.doc(main_uid).and_then(|l| l.branch_replicas.get(id)).is_some_and(|b| *rev <= b.rev)
            }
            // A branch is created once: when the server's list already has it (in step, or no longer
            // active), its creation is old news.
            BranchEvent::Created { branch, .. } => {
                let replica = self.live.doc(main_uid).and_then(|l| l.branch_replicas.get(&branch.id));
                let closed = self
                    .docs
                    .iter()
                    .find(|d| d.uid == main_uid)
                    .and_then(|m| m.branches.iter().find(|b| b.id == branch.id))
                    .is_some_and(|b| b.state != BranchState::Active);
                closed || replica.is_some_and(|b| b.confirmed_on_server && branch.rev <= b.rev)
            }
            _ => false,
        };
        if covered {
            return;
        }
        let theirs = matches!(
            &ev,
            BranchEvent::Created { author, .. } | BranchEvent::Edited { author, .. } | BranchEvent::UpdatedFromMain { author, .. } | BranchEvent::State { author, .. }
                if *author != me
        );
        self.live_branch_event_applied(session_id, main_uid, me, &confirmed, ev);
        if theirs {
            self.branch_changes_kept(main_uid);
        }
    }

    /// Someone else's change to the file's branches: unsaved work in a file this computer keeps
    /// ([`Session::reviews_kept_here`]), so closing it asks first.
    pub(super) fn branch_changes_kept(&mut self, main: u64) {
        if self.reviews_kept_here(main)
            && let Some(m) = self.docs.iter_mut().find(|d| d.uid == main)
        {
            m.branches_mut();
        }
    }

    /// [`Session::live_branch_event`] once it is known to be news: client `me`, whose confirmed
    /// main state is `confirmed`, takes it in.
    fn live_branch_event_applied(&mut self, session_id: SessionId, main_uid: u64, me: u32, confirmed: &Replica, ev: BranchEvent) {
        match ev {
            BranchEvent::ReviewsReady => {
                if let Some(live) = self.live.sessions.get_mut(&session_id) {
                    live.reviewed_merges = true;
                }
            }
            BranchEvent::ReviewRejected { id, reason } => {
                let pending = self.finish_branch_review(main_uid, &id);
                self.message = Some(match &pending {
                    Some(p) if !p.review.note.is_empty() => format!("Branch review refused: {reason}. Note: {}", p.review.note),
                    _ => format!("Branch review refused: {reason}"),
                });
                self.keep_review_drafts(main_uid, &id, pending);
            }
            BranchEvent::Reviewed { id, rev, author, reviewer, review } => {
                if let Some(b) = self.live.doc_mut(main_uid).and_then(|l| l.branch_replicas.get_mut(&id)) {
                    b.rev = rev;
                }
                let invited = author != me && review.decision == Decision::Requested && reviewer == self.branch_reviewer_name(main_uid);
                if author == me {
                    self.finish_branch_review(main_uid, &id);
                }
                let name = self.store_reviews(main_uid, &id, author == me, |rows| {
                    review.validate(&reviewer, rows).is_ok().then(|| {
                        let mut rows = rows.clone();
                        rows.insert(reviewer, review);
                        rows
                    })
                });
                if let Some(name) = name.filter(|_| invited) {
                    self.announce_invite(name);
                }
            }
            BranchEvent::Reviews { id, reviewers } => self.live_branch_reviews(session_id, main_uid, &id, reviewers),
            BranchEvent::Created { author, branch } => {
                let (id, name) = (branch.id.clone(), branch.name.clone());
                // The base as the server made it: the history's versions are diffs from it.
                let mut base = confirmed.clone();
                if base.apply(&branch.base_diff, Mode::Lenient).is_ok() {
                    self.live_branch_history_new(session_id, &id, base);
                }
                self.install_shared_branch(session_id, main_uid, confirmed, branch, author == me);
                if author != me {
                    let who = self.peer_name(session_id, author);
                    self.message = Some(format!("{who} created branch “{name}”"));
                }
            }
            BranchEvent::Edited { id, author, rev, changes } => {
                self.apply_remote_branch_edit(session_id, main_uid, &id, rev, author == me, &changes);
            }
            BranchEvent::UpdatedFromMain { id, author, rev, base_changes, head_changes } => {
                self.live_branch_history_rebase(session_id, &id, rev, &base_changes);
                self.apply_remote_branch_update(session_id, main_uid, &id, rev, author == me, &base_changes, &head_changes);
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
                    if let Some(live) = self.live.doc_mut(main_uid) {
                        live.branch_replicas.remove(&id);
                        let pending = live.pending_reviews.remove(&id).unwrap_or_default();
                        self.keep_review_drafts(main_uid, &id, pending);
                    }
                    if author != me {
                        self.close_branch_tabs(main_uid, &id);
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
        }
    }

    /// Review decisions from the session are unsaved work in a file this computer keeps: a local
    /// file, or one no expiry-free server keeps (an app-hosted session keeps nothing once it ends).
    fn reviews_kept_here(&self, main: u64) -> bool {
        let kept_online = self.live.doc(main).is_some_and(|l| l.hosting.as_ref().is_some_and(|h| h.expires.is_none()));
        !kept_online || self.docs.iter().any(|d| d.uid == main && d.path.is_some())
    }

    /// Replace branch `id`'s reviews with what `update` makes of them (`None`: leave them), as
    /// unsaved work when they are yours or kept here; the branch's name when they changed.
    fn store_reviews(&mut self, main: u64, id: &str, mine: bool, update: impl FnOnce(&Reviewers) -> Option<Reviewers>) -> Option<String> {
        let unsaved = mine || self.reviews_kept_here(main);
        let m = self.docs.iter_mut().find(|d| d.uid == main)?;
        let i = m.branches.iter().position(|b| b.id == id)?;
        let rows = update(&m.branches[i].reviewers)?;
        let branch = if unsaved { &mut m.branches_mut()[i] } else { &mut m.branches[i] };
        branch.reviewers = rows;
        let name = branch.name.clone();
        // A recovery copy taken before is of the reviews as they were.
        m.revision += 1;
        Some(name)
    }

    fn finish_branch_review(&mut self, main: u64, id: &str) -> Option<PendingReview> {
        self.live.doc_mut(main)?.pending_reviews.get_mut(id)?.pop_front()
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
        sb.pending.clear();
        sb.view = sb.confirmed.clone();
        let rollback = Arc::new(sb.confirmed.document().clone());
        sb.moved_to(rollback.clone());
        if let Some(m) = self.docs.iter_mut().find(|d| d.uid == main_uid)
            && let Some(b) = m.branches.iter_mut().find(|b| b.id == id)
        {
            b.head = rollback.clone();
        }
        self.update_open_branch_tab(session_id, main_uid, id, rollback);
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
                sb.rev = wb.rev;
                sb.confirmed_on_server = true;
                sb.pending_create = None;
                sb.base = base_rep;
                sb.confirmed = head_rep;
                sb.rebuild_view();
                let doc = Arc::new(sb.view.document().clone());
                sb.moved_to(doc.clone());
                Some(doc)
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
            let tab_base = live.branch_replicas.get(&id).map(SyncedBranch::since);
            live.branch_replicas.insert(
                id.clone(),
                SyncedBranch {
                    base: base_rep,
                    confirmed: head_rep.clone(),
                    view: head_rep,
                    pending: Vec::new(),
                    synced: head_doc.clone(),
                    tab_base,
                    rev: wb.rev,
                    confirmed_on_server: true,
                    reviews_ready: false,
                    pending_create: None,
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
                    reviewers: Default::default(),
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

    fn apply_remote_branch_edit(&mut self, session_id: SessionId, main_uid: u64, id: &str, rev: u64, own_echo: bool, changes: &[Change]) {
        let Some(live) = self.live.sessions.get_mut(&session_id) else { return };
        let Some(sb) = live.branch_replicas.get_mut(id) else { return };
        if !changes.is_empty() && sb.confirmed.apply(changes, Mode::Lenient).is_err() {
            return;
        }
        sb.rev = rev;
        if own_echo && !sb.pending.is_empty() {
            sb.pending.remove(0);
        }
        sb.rebuild_view();
        let head_doc = Arc::new(sb.view.document().clone());
        sb.moved_to(head_doc.clone());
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
        rev: u64,
        own_echo: bool,
        base_changes: &[Change],
        head_changes: &[Change],
    ) {
        let Some(live) = self.live.sessions.get_mut(&session_id) else { return };
        let Some(sb) = live.branch_replicas.get_mut(id) else { return };
        if sb.base.apply(base_changes, Mode::Lenient).is_err() || sb.confirmed.apply(head_changes, Mode::Lenient).is_err() {
            return;
        }
        sb.rev = rev;
        if own_echo && !sb.pending.is_empty() {
            sb.pending.remove(0);
        }
        sb.rebuild_view();
        let base_doc = Arc::new(sb.base.document().clone());
        let head_doc = Arc::new(sb.view.document().clone());
        sb.moved_to(head_doc.clone());
        if let Some(m) = self.docs.iter_mut().find(|d| d.uid == main_uid)
            && let Some(b) = m.branches.iter_mut().find(|b| b.id == id)
        {
            b.base = base_doc;
            b.head = head_doc.clone();
        }
        self.update_open_branch_tab(session_id, main_uid, id, head_doc);
    }

    fn update_open_branch_tab(&mut self, session_id: SessionId, main_uid: u64, id: &str, head_doc: Arc<Document>) {
        let tab = branches::tab_of(self, main_uid, id).and_then(|ti| self.docs.get(ti));
        // A busy tab stays behind ([`SyncedBranch::tab_base`]) until it can take the branch.
        if tab.is_some_and(busy) {
            return;
        }
        let tab = tab.map(|t| (t.uid, t.doc.client_id(), t.doc.next_id()));
        let mut sb = self.live.sessions.get_mut(&session_id).and_then(|l| l.branch_replicas.get_mut(id));
        if let Some(sb) = sb.as_mut() {
            sb.tab_base = None;
        }
        if let Some((tab_uid, client_id, next_id)) = tab {
            let doc = Arc::new(for_tab(&head_doc, client_id, next_id));
            if let Some(sb) = sb {
                sb.synced = doc.clone();
            }
            if let Some(m) = self.docs.iter_mut().find(|d| d.uid == main_uid)
                && let Some(b) = m.branches.iter_mut().find(|b| b.id == id)
            {
                b.head = doc.clone();
            }
            self.apply_remote(tab_uid, doc);
        }
    }
}
