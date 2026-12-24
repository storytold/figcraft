use figcraft_collab::message::{BranchEvent, BranchVersionEvent};
use figcraft_doc::NodeId;

use super::host::hosting_json;
use super::types::{NO_SESSION, SessionId, Share, SharedLink, Status};
use super::{
    Access, Arc, Client, EditingText, EngineError, EngineRecompute, FollowedView, Live, Result, ServerMsg, Session, Value, ViewState, bad, busy,
    close, code, editing_of, json,
};
use crate::session::undo::{PagePick, pick_for_page};

impl Session {
    /// Your client id in document `uid`'s live session (`None`: it isn't in one). Refused for
    /// `cmd` while the session is on its way: there is no id yet.
    pub(crate) fn live_client_id(&self, cmd: &str, uid: u64) -> Result<Option<u32>> {
        let Some(live) = self.live.doc(uid) else { return Ok(None) };
        match &live.client {
            Some(c) => Ok(Some(c.id())),
            None if live.status.active() => Err(EngineError::Disabled(cmd.into(), "wait until the file's live session has started".into())),
            None => Ok(None),
        }
    }

    /// Branch `id` of document `uid` got its base from the session document just now.
    pub(crate) fn live_branch_base(&mut self, uid: u64, id: &str) {
        if let Some(live) = self.live.doc_mut(uid).filter(|l| l.syncing()) {
            live.branch_bases.insert(id.to_string());
        }
    }

    /// Whether branch `id` of document `uid` got its base in the live session it is in now.
    pub(crate) fn live_branch_in_session(&self, uid: u64, id: &str) -> bool {
        self.live.doc(uid).is_some_and(|l| l.syncing() && l.branch_bases.contains(id))
    }

    /// Whether document `uid` is a live session's synced document: its edits sync and its undo
    /// history is the user's own.
    pub fn live_doc(&self, uid: u64) -> bool {
        self.live.doc(uid).is_some_and(Live::syncing)
    }

    /// Sync the edits of session document `uid` as one batch: one step of the user's undo history
    /// called `label`, or not undoable (`None`: also what changed it outside a command). Nothing
    /// while a gesture or preview shows, or inside a group (it syncs when the group ends).
    pub(crate) fn live_edit(&mut self, uid: u64, label: Option<&str>) {
        let Some(ds) = self.docs.iter().find(|d| d.uid == uid) else { return };
        let Some(live) = self.live.doc(uid) else { return };
        if live.hold > 0 || busy(ds) || live.synced.as_ref().is_some_and(|s| Arc::ptr_eq(s, &ds.doc)) {
            return;
        }
        let (id, doc, synced) = (live.id, ds.doc.clone(), live.synced.clone());
        if self.live_read_only(uid).is_some() && !self.live_comment_edit(uid, &doc) {
            // Nothing goes out: what changed outside a command is put back.
            if let Some(s) = synced {
                self.apply_remote(uid, s);
            }
            return;
        }
        let Some(live) = self.live.sessions.get_mut(&id) else { return };
        let Some(client) = live.client.as_mut() else { return };
        match client.edit_with(&doc, label) {
            Ok(msg) => {
                if let Some(figcraft_collab::ClientMsg::Changes { batch_id, .. }) = &msg {
                    live.last_batch = Some(*batch_id);
                }
                live.synced = Some(doc);
                self.live.send(id, msg);
            }
            Err(e) => {
                self.live_fail(id, format!("Couldn't sync an edit: {e}"));
            }
        }
    }

    /// A group of commands on document `uid` starts (`on`) or ends: in between its edits don't
    /// sync on their own.
    pub(crate) fn live_hold(&mut self, uid: u64, on: bool) {
        if let Some(live) = self.live.doc_mut(uid).filter(|l| l.syncing()) {
            live.hold = if on { live.hold.saturating_add(1) } else { live.hold.saturating_sub(1) };
        }
    }

    /// Undo (`back`) or redo the user's own last step on the active document, in its session:
    /// what it wrote goes back where nobody else wrote since. With `page_only` the step is the
    /// newest one that belongs to the page shown, taken back on its own when your steps on other
    /// pages came after it (#3421). Returns whether there was a step to take back.
    pub(crate) fn live_travel_page(&mut self, back: bool, page_only: bool) -> bool {
        if !page_only {
            return self.live_travel_at(back, None);
        }
        // A step that no longer changes anything leaves the history: look again.
        loop {
            let Some(PagePick::Step(i)) = self.live_pick(back) else { return false };
            let Some(uid) = self.tab() else { return false };
            let len = self.live.doc_mut(uid).and_then(|l| l.client.as_ref()).map(|c| c.history_len());
            if self.live_travel_at(back, Some(i)) {
                return true;
            }
            let now = self.live.doc_mut(uid).and_then(|l| l.client.as_ref()).map(|c| c.history_len());
            if now == len {
                return false;
            }
        }
    }

    /// Your last edit of document `uid` in its live session, when it became an undo step, was
    /// made with `page` shown; the document's page now is the one shown right after it. The
    /// first of them left is the step's page once the pages it changed are gone (#3421).
    pub(crate) fn live_note_step_page(&mut self, uid: u64, page: NodeId) {
        let landed = self.docs.iter().find(|d| d.uid == uid).map_or(page, |d| d.page);
        if let Some(client) = self.live.doc_mut(uid).and_then(|l| l.client.as_mut()) {
            client.note_step_pages(page, landed);
        }
    }

    /// Which of your undo (`back`) or redo steps in the live session of the file shown undo or
    /// redo of the page shown takes (`None`: no live session).
    pub(crate) fn live_pick(&self, back: bool) -> Option<PagePick> {
        let ds = self.ds().ok()?;
        let client = self.live().client()?;
        let pages = client.history_pages(!back, &ds.doc);
        let fallback = client.history_fallback_pages(!back);
        let doc = &ds.doc;
        let open = |p: &NodeId| doc.pages.contains(p) && !doc.is_divider(*p);
        // As for a file of your own (`Footprint::owners`): the pages it changed layers on, else
        // (a deleted page) the page it was made on, else the one shown right after it, else
        // every page.
        let owners = |i: usize| {
            let on: Vec<NodeId> = pages[i].iter().copied().filter(open).collect();
            if !on.is_empty() {
                return Some(on);
            }
            fallback.get(i)?.iter().copied().find(open).map(|p| vec![p])
        };
        Some(pick_for_page(pages.len(), ds.page, owners, |i, j| client.history_independent(!back, i, j)))
    }

    /// Undo (`back`) or redo your step `at` (oldest first; `None`: the last) in the live session
    /// of the file shown.
    fn live_travel_at(&mut self, back: bool, at: Option<usize>) -> bool {
        let Some(uid) = self.tab() else { return false };
        // Edits not synced yet go first.
        self.live_edit(uid, None);
        let Some(live) = self.live.doc_mut(uid) else { return false };
        let Some(client) = live.client.as_mut() else { return false };
        let (undo, redo) = client.history_len();
        let msgs = match (back, at) {
            (true, None) => client.undo(&EngineRecompute),
            (false, None) => client.redo(&EngineRecompute),
            (true, Some(i)) => client.undo_at(i, &EngineRecompute),
            (false, Some(i)) => client.redo_at(i, &EngineRecompute),
        };
        let msgs = match msgs {
            Ok(m) => m,
            Err(e) => {
                log::warn!("live session: {} failed: {e}", if back { "undo" } else { "redo" });
                return false;
            }
        };
        let (u, r) = client.history_len();
        let did = if back { r > redo } else { u > undo };
        let doc = super::events::with_own_library(&self.docs, uid, client.document().clone());
        if did {
            live.synced = Some(doc.clone());
        }
        let id = live.id;
        self.live.send(id, msgs);
        if did {
            self.apply_remote(uid, doc);
        }
        did
    }

    /// Whether others' batches are left over because a pass ran out of time: the next
    /// [`live_poll`](Self::live_poll) takes more of them (the UI asks for another frame).
    pub fn live_backlog(&self) -> bool {
        self.live.sliced
    }

    /// Apply the server's batches that waited in session `id` (none while a gesture or preview
    /// shows on its document).
    pub(super) fn live_deferred(&mut self, id: SessionId) {
        // Nor inside a command group: a failed one puts its documents back as they were, which
        // would undo what the server said there (a refused merge back in, without its marker).
        if self.group_depth > 0 {
            return;
        }
        let Some(live) = self.live.sessions.get(&id).filter(|l| !l.deferred.is_empty() && l.syncing()) else { return };
        let Some(uid) = live.doc_uid else { return };
        if self.docs.iter().find(|d| d.uid == uid).is_none_or(busy) {
            return;
        }
        // Your own edits first: the client replays them over what others did.
        self.live_edit(uid, None);
        self.live_branches_sync(uid);
        let waiting = {
            let Some(live) = self.live.sessions.get_mut(&id) else { return };
            std::mem::take(&mut live.deferred)
        };
        let mut waiting = waiting.into_iter();
        let mut still_waiting = Vec::new();
        let mut out = Vec::new();
        let mut changed_main = false;
        // Branches whose merges the server accepted in this pass.
        let mut accepted = Vec::new();
        let started = web_time::Instant::now();
        let mut processed = 0usize;
        while let Some(m) = waiting.next() {
            // A branch event for a busy tab waits, unchanged, for the gesture there to end. It is
            // not progress: counted as processed, a long run of them could cut every pass short
            // with nothing applied, and the headless drain (`while live_poll && live_backlog`)
            // would spin until that gesture ends, which only a later call can do.
            let branch = match &m {
                ServerMsg::Branch(ev) => ev.id(),
                // After the branch's own events, in order: a version's diff is from its base then.
                ServerMsg::BranchVersion(ev) => ev.branch(),
                _ => None,
            };
            if let Some(branch) = branch
                && crate::branches::tab_of(self, uid, branch).and_then(|ti| self.docs.get(ti)).is_some_and(busy)
            {
                still_waiting.push(m);
                continue;
            }
            // Keep the UI event loop responsive when a peer sends a burst of large batches:
            // apply at least one batch per frame, then yield the rest to the next tick.
            if processed > 0 && started.elapsed() >= std::time::Duration::from_millis(12) {
                still_waiting.push(m);
                still_waiting.extend(waiting);
                self.live.sliced = true;
                break;
            }
            processed += 1;
            match m {
                ServerMsg::Branches(list) => {
                    // What waited for a busy tab came before this list (a reconnect's), which has
                    // it. An acknowledgement of an edit of yours that changed nothing would settle
                    // the edit the reconnect sends again instead, so it goes. So do the reviews of a
                    // listed branch: its list of them follows, and once it closes the branch's tab,
                    // an older one would come after it.
                    let me = self.live.sessions.get(&id).and_then(|l| l.client.as_ref()).map(|c| c.id());
                    still_waiting.retain(|m| {
                        let ServerMsg::Branch(ev) = m else { return true };
                        match &**ev {
                            BranchEvent::Edited { author, changes, .. } => Some(*author) != me || !changes.is_empty(),
                            BranchEvent::Reviewed { id, .. } | BranchEvent::Reviews { id, .. } => !list.iter().any(|b| b.id == *id),
                            _ => true,
                        }
                    });
                    self.live_branches_welcome(id, list);
                    continue;
                }
                ServerMsg::Branch(ev) => {
                    self.live_branch_event(id, *ev);
                    continue;
                }
                ServerMsg::BranchVersion(ev) => {
                    self.live_branch_version_taken(id, *ev);
                    continue;
                }
                _ => {}
            }
            // A merge made the way a server from before reviews takes it: its main batch decides.
            let merge_outcome = match &m {
                ServerMsg::Changes(acc) => self.live.sessions.get_mut(&id).and_then(|live| {
                    let me = live.client.as_ref()?.id();
                    (acc.author == me).then(|| live.pending_merges.remove(&acc.batch_id)).flatten().map(|bid| (bid, true))
                }),
                ServerMsg::Reject { batch_id, .. } => {
                    self.live.sessions.get_mut(&id).and_then(|live| live.pending_merges.remove(batch_id)).map(|bid| (bid, false))
                }
                _ => None,
            };
            let Some(live) = self.live.sessions.get_mut(&id) else { return };
            let Some(client) = live.client.as_mut() else { return };
            // The server no longer knows this client (it restarted without its saved state, say):
            // it welcomed you as someone new. What you did goes on top like after any rejoin.
            if let ServerMsg::Welcome { session, client_id, .. } = &m {
                let me = client.resume();
                if (*session, *client_id) != (me.session, me.client_id) {
                    live.hold();
                    live.client = None;
                    let mut rest: Vec<_> = still_waiting;
                    rest.extend(waiting);
                    self.live_welcome(id, m);
                    if let Some(live) = self.live.sessions.get_mut(&id) {
                        live.deferred = rest;
                    }
                    return;
                }
            }
            match client.receive(m, &EngineRecompute) {
                Ok(more) => {
                    out.extend(more);
                    changed_main = true;
                }
                Err(e) => {
                    self.live_fail(id, format!("The live session got out of step ({e})"));
                    // A fresh join has nothing to get out of step with.
                    if let Err(e) = self.live_rejoin("collab.reconnect", id) {
                        log::warn!("live session: couldn't join again: {e}");
                    }
                    return;
                }
            }
            let merges = client.take_merges();
            accepted.extend(merges.iter().map(|(branch, _)| branch.clone()));
            self.record_merges(uid, merges);
            if let Some((branch_id, accepted)) = merge_outcome {
                self.live_branch_merge_finished(uid, &branch_id, accepted);
            }
        }
        if !still_waiting.is_empty()
            && let Some(live) = self.live.sessions.get_mut(&id)
        {
            still_waiting.extend(std::mem::take(&mut live.deferred));
            live.deferred = still_waiting;
        }
        if changed_main {
            let Some(live) = self.live.sessions.get_mut(&id) else { return };
            let Some(client) = live.client.as_mut() else { return };
            let doc = super::events::with_own_library(&self.docs, uid, client.document().clone());
            // Edits the server refused were rolled back: say why (the UI's toast).
            let notices: Vec<String> = client.take_notices().iter().map(figcraft_collab::Notice::message).collect();
            // A merge the server refused, with edits made on top of it that can't do without it
            // (they waited for its decision and went without it): the design as you had it.
            let refused = self.docs.iter_mut().find(|d| d.uid == uid).and_then(|ds| {
                let p = ds.pending_merge.as_ref().filter(|p| !client.merging(&p.branch) && !accepted.contains(&p.branch))?;
                let mine = p.taken_out_of(&ds.doc).is_err().then(|| ds.doc.clone());
                ds.pending_merge = None;
                mine
            });
            live.synced = Some(doc.clone());
            let mut said = notices.join("; ");
            if let Some(mine) = refused {
                let name = format!("{} (with the refused merge)", mine.name);
                let mut copy = crate::DocState::new((*mine).clone(), None);
                std::sync::Arc::make_mut(&mut copy.doc).name = name.clone();
                self.docs.push(copy);
                said = format!("{said}; your edits that build on the merge are open beside it as “{name}”").trim_start_matches("; ").to_owned();
            }
            if !said.is_empty() {
                self.message = Some(said);
            }
            self.live.send(id, out);
            self.apply_remote(uid, doc);
        }
    }

    /// Branch merges the server accepted in document `uid`: each branch is merged, and main keeps a
    /// version of the design the merge made.
    fn record_merges(&mut self, uid: u64, merges: Vec<(String, figcraft_doc::Document)>) {
        for (branch, doc) in merges {
            let doc = super::events::with_own_library(&self.docs, uid, doc);
            if let Some(m) = self.docs.iter_mut().find(|m| m.uid == uid)
                && let Some(b) = m.branches_mut().iter_mut().find(|b| b.id == branch)
            {
                b.state = figcraft_format::BranchState::Merged;
                let name = format!("Merged “{}”", b.name);
                crate::cmd::file::add_version_of(m, doc, &name, "", false);
            }
        }
    }

    /// Session `id` is ending: what the server decided before it ended still stands, though it
    /// waited here (behind a gesture or preview, or in this same poll). The file's tab stops what
    /// it shows over its design (a gesture is cancelled, previews end, as when an undecided merge
    /// is rolled back) so that all of it applies; behind a busy branch tab, the branch's events
    /// (edits, updates from main, versions, review answers and lists, closures) still do, in
    /// order, so a closed branch keeps its last edit and version. A review or merge the server
    /// accepted is then neither kept as a draft nor rolled back as undecided.
    pub(super) fn live_take_decisions(&mut self, id: SessionId) {
        let Some(uid) = self.live.sessions.get(&id).filter(|l| !l.deferred.is_empty()).and_then(|l| l.doc_uid) else { return };
        if let Some(ds) = self.docs.iter_mut().find(|d| d.uid == uid) {
            if let Some(gesture) = ds.interaction.take() {
                ds.doc = gesture.doc;
                ds.selection = gesture.selection;
            }
            if let Some(base) = ds.text_preview.take() {
                ds.doc = base;
            }
            ds.end_preview();
        }
        loop {
            let left = self.live.sessions.get(&id).map_or(0, |l| l.deferred.len());
            self.live_deferred(id);
            if self.live.sessions.get(&id).is_none_or(|l| l.deferred.is_empty() || l.deferred.len() >= left) {
                break;
            }
        }
        let waiting = self.live.sessions.get_mut(&id).map(|l| std::mem::take(&mut l.deferred)).unwrap_or_default();
        for m in waiting {
            match m {
                ServerMsg::Branch(ev) => self.live_branch_event(id, *ev),
                ServerMsg::BranchVersion(ev) => self.live_branch_version_taken(id, *ev),
                _ => {}
            }
        }
        // Merges the client heard back about are decided while the session is still here.
        self.live_merges_decided();
    }

    /// A change to a shared branch's version history from session `id`; someone else's is
    /// unsaved work where the file keeps its branches ([`Session::branch_changes_kept`]).
    fn live_branch_version_taken(&mut self, id: SessionId, ev: BranchVersionEvent) {
        let me = self.live.sessions.get(&id).and_then(|l| l.client.as_ref()).map(Client::id);
        let uid = self.live.sessions.get(&id).and_then(|l| l.doc_uid);
        let theirs = matches!(
            &ev,
            BranchVersionEvent::Saved { author, .. } | BranchVersionEvent::Renamed { author, .. } | BranchVersionEvent::Deleted { author, .. }
                if Some(*author) != me
        );
        self.live_branch_version_event(id, ev);
        if theirs && let Some(uid) = uid {
            self.branch_changes_kept(uid);
        }
    }

    /// Show the peer followed in session `id`: their viewport (and their page, in the session's
    /// document) on the session's tab.
    pub(super) fn live_follow_apply(&mut self, id: SessionId) {
        let Some(live) = self.live.sessions.get_mut(&id) else { return };
        let Some(peer) = live.follow else { return };
        if !live.peers.contains_key(&peer) {
            live.unfollow();
            return;
        }
        let Some((page, x, y, w, h)) = live.presence.get(&peer).and_then(|p| p.viewport) else { return };
        let Some(ds) = self.docs.iter_mut().find(|d| Some(d.uid) == live.tab) else { return };
        if live.syncing() && page != ds.page && ds.doc.pages.contains(&page) {
            ds.page = page;
            ds.selection.clear();
            ds.text_edit = None;
        }
        if !(w > 0.0 && h > 0.0 && x.is_finite() && y.is_finite()) {
            return;
        }
        ds.view.cx = x + w / 2.0;
        ds.view.cy = y + h / 2.0;
        let zoom = (ds.view.vw / w).min(ds.view.vh / h);
        if zoom.is_finite() {
            ds.view.zoom = zoom.clamp(ViewState::MIN_ZOOM, ViewState::MAX_ZOOM);
        }
        ds.revision += 1;
        // The canvas keeps the followed view when it first gets its size (no page or `&node=` fit).
        ds.fit_when_sized = false;
        live.followed = Some(FollowedView { page: ds.page, cx: ds.view.cx, cy: ds.view.cy, zoom: ds.view.zoom, vw: ds.view.vw, vh: ds.view.vh });
    }

    /// Session `id`'s file is kept by a server that never expires it, and the server confirmed all
    /// of it: a tab with no file of its own on this computer then has nothing to save, so closing
    /// it or quitting doesn't ask. Not for a session an app hosts (nothing keeps it once the host
    /// leaves), a file with an expiry time (a public server keeps no backups), a branch tab,
    /// versions or a local file the tab has (they stay on this computer), or edits that are
    /// unconfirmed, deferred or held. Also notes when the server last confirmed everything.
    pub(super) fn live_kept(&mut self, id: SessionId) {
        let Some(live) = self.live.sessions.get_mut(&id) else { return };
        live.note_confirmed();
        let kept = live.status == Status::Live && live.hosting.as_ref().is_some_and(|h| h.expires.is_none());
        let confirmed = live.client.as_ref().is_some_and(|c| c.pending() == 0) && live.deferred.is_empty() && live.hold == 0;
        let (Some(uid), Some(synced)) = (live.doc_uid, live.synced.clone()) else { return };
        if !kept || !confirmed {
            return;
        }
        if let Some(ds) = self.docs.iter_mut().find(|d| d.uid == uid && d.path.is_none() && d.branch_of.is_none() && !d.versions_changed)
            && Arc::ptr_eq(ds.document_itself(), &synced)
            && ds.is_dirty()
        {
            ds.saved_doc = synced;
        }
    }

    /// Sessions whose tab was closed end (hosts stop hosting, guests leave); the others go on. A
    /// join still on its way from a closed tab shows on the one in front.
    pub(super) fn live_closed(&mut self) {
        let (docs, tab) = (&self.docs, self.tab());
        let mut gone = Vec::new();
        for l in self.live.sessions.values_mut().filter(|l| l.tab != tab && !docs.iter().any(|d| Some(d.uid) == l.tab)) {
            if l.doc_uid.is_none() && l.status.active() {
                l.tab = tab;
            } else {
                gone.push((l.id, l.status == Status::Live));
            }
        }
        for (id, was_live) in gone {
            self.live.end(id);
            if was_live {
                self.message = Some("The live session's file was closed, so you left the session".into());
            }
        }
    }

    /// Send your edits and presence in every session when they changed (headless sessions call
    /// it after each command). A view you moved yourself stops following.
    pub fn live_sync(&mut self) {
        self.live_sync_in(|_| true);
    }

    /// [`live_sync`](Self::live_sync) for the sessions whose document (`None`: a join on its way)
    /// `mine` picks: a window calls it every frame it draws, after input, for the documents it
    /// holds.
    pub fn live_sync_in(&mut self, mine: impl Fn(Option<u64>) -> bool) {
        // A recovery copy whose session was left has its outcome too.
        if !self.live.recovering.is_empty() {
            self.online_recoveries();
        }
        if self.live.sessions.is_empty() {
            return;
        }
        self.live_closed();
        let ids: Vec<SessionId> = self.live.sessions.values().filter(|l| l.status == Status::Live && mine(l.doc_uid)).map(|l| l.id).collect();
        for id in ids {
            self.live_deferred(id);
            if let Some(uid) = self.live.get(id).and_then(|l| l.doc_uid) {
                self.live_edit(uid, None);
                self.live_branches_sync(uid);
            }
            self.live_present(id);
            self.live_kept(id);
        }
        self.live_invites_say();
    }

    /// Hand your presence in session `id` to the link when it changed.
    fn live_present(&mut self, id: SessionId) {
        let Some(live) = self.live.get(id).filter(|l| l.status == Status::Live) else { return };
        // Against the view the follow applied, before a resize fits it again: a move made in the
        // same frame as the resize still stops following.
        let (moved, resized) = live
            .followed
            .and_then(|f| {
                let ds = self.docs.iter().find(|d| Some(d.uid) == live.tab)?;
                let moved = ds.page != f.page || !close(ds.view.cx, f.cx) || !close(ds.view.cy, f.cy) || !close(ds.view.zoom, f.zoom);
                Some((moved, !close(ds.view.vw, f.vw) || !close(ds.view.vh, f.vh)))
            })
            .unwrap_or_default();
        if resized && !moved {
            self.live_follow_apply(id);
        }
        let Some(live) = self.live.get(id) else { return };
        let p = self.presence_in(live);
        let changed = live.sent.as_ref() != Some(&p);
        let Some(live) = self.live.sessions.get_mut(&id) else { return };
        if moved {
            live.unfollow();
        }
        if changed {
            if let Some(link) = self.live.link.as_mut() {
                link.presence(id, &p);
            }
            live.sent = Some(p);
        }
    }

    /// Stop following in the active document's session (Escape, `collab.follow {}`). False when
    /// you weren't following anyone.
    pub fn live_unfollow(&mut self) -> bool {
        self.live_mut().is_some_and(Live::unfollow)
    }

    /// Follow `peer`'s viewport in the active document's session (shown at once when known).
    pub fn live_follow(&mut self, peer: u32) -> Result<()> {
        let Some(live) = self.live_mut().filter(|l| l.peers.contains_key(&peer)) else {
            return Err(bad("collab.follow", format!("nobody with client id {peer} is in the session")));
        };
        live.follow = Some(peer);
        live.followed = None;
        live.follow_kept = false;
        let id = live.id;
        // One view follows one at a time: following a person stops following an AI agent.
        self.agent_unfollow();
        self.live_follow_apply(id);
        Ok(())
    }

    /// The active document's session as JSON (`collab.peers`), with every session in brief.
    pub fn live_summary(&self) -> Value {
        self.summary(self.live())
    }

    /// The index of the open document session `l` syncs.
    fn live_index(&self, l: &Live) -> Option<usize> {
        l.doc_uid.and_then(|u| self.docs.iter().position(|d| d.uid == u))
    }

    pub(super) fn summary(&self, l: &Live) -> Value {
        let info = l.info.as_ref();
        let reason = |l: &Live| match &l.status {
            Status::Failed { reason } => Some(reason.clone()),
            _ => None,
        };
        let synced = self.live_index(l).and_then(|i| self.docs.get(i));
        // Who types in which layer of the session document.
        let editing = |e: &EditingText| {
            let layer = synced.and_then(|d| d.doc.node(e.node)).map(|n| n.name.as_str());
            json!({"node": e.node, "layer": layer, "caret": e.caret, "selection": e.selection})
        };
        let peers: Vec<Value> = l
            .peers
            .values()
            .map(|p| {
                let presence = l.presence.get(&p.client_id);
                let typing = presence.and_then(|pr| pr.editing_text.as_deref()).map(editing);
                let chat = l.chats.get(&p.client_id);
                let hand = super::high_five::hand_json(&l.hands, p.client_id);
                json!({"id": p.client_id, "name": p.name, "color": p.color, "editing": typing, "chat": chat, "highFive": hand, "presence": presence})
            })
            .collect();
        let mine = synced.and_then(|d| d.text_edit.as_ref()).map(|t| editing(&editing_of(t)));
        let (link, url) = l.invite();
        let sessions: Vec<Value> = self
            .live
            .iter()
            .map(|o| {
                let info = o.info.as_ref();
                json!({
                    "session": o.id,
                    "document": self.live_index(o),
                    "status": o.status.id(),
                    "reason": reason(o),
                    "role": o.role(),
                    "fileName": info.map(|i| i.file_name.as_str()),
                    "link": o.invite().0,
                    "peers": o.peers.len(),
                    "upload": o.upload(),
                })
            })
            .collect();
        json!({
            "available": self.live.available(),
            "canHost": self.live.can_host(),
            "session": (l.id != NO_SESSION).then_some(l.id),
            "status": l.status.id(),
            "reason": reason(l),
            "attempt": match l.status { Status::Reconnecting { attempt } => Some(attempt), _ => None },
            "role": info.map(|i| i.role),
            "me": info.map(|i| i.me),
            "name": info.map(|i| i.name.as_str()),
            "color": info.map(|i| i.color.as_str()),
            "fileName": info.map(|i| i.file_name.as_str()),
            "pages": info.map(|i| &i.pages),
            "link": link,
            "url": url,
            "address": info.map(|i| i.address.as_str()),
            "network": info.map(|i| i.network),
            "access": l.client.as_ref().map(Client::access).or(info.map(|i| i.access)),
            "readOnly": l.doc_uid.is_some_and(|u| self.live_read_only(u).is_some()),
            "published": l.published,
            "code": l.share.as_ref().and_then(Share::code),
            "share": l.share.as_ref().map(|sh| {
                let of = |a| sh.links.as_ref().and_then(|s| s.of(a));
                let (edit, view, comment) = (of(Access::Edit), of(Access::View), of(Access::Comment));
                let code = |l: Option<&SharedLink>| l.and_then(|l| l.code.as_deref()).map(code::grouped);
                json!({
                    "via": sh.via,
                    "access": sh.access.id(),
                    "shared": sh.links.is_some(),
                    "editCode": code(edit),
                    "viewCode": code(view),
                    "commentCode": code(comment),
                    "editLink": edit.map(|l| l.link.as_str()),
                    "viewLink": view.map(|l| l.link.as_str()),
                    "commentLink": comment.map(|l| l.link.as_str()),
                    "expires": sh.links.as_ref().and_then(|s| s.expires),
                })
            }),
            "hosting": l.hosting.as_ref().map(hosting_json),
            "follow": l.follow,
            "signals": l.signals,
            "chat": l.chat,
            "highFives": l.high_fives,
            "highFive": info.map_or(Value::Null, |i| super::high_five::hand_json(&l.hands, i.me)),
            "spotlight": l.spotlight,
            "spotlighting": l.spotlighting,
            "syncing": l.syncing(),
            "upload": l.upload(),
            "confirmedAt": l.confirmed_at,
            "document": self.live_index(l),
            "editing": mine,
            "peers": peers,
            "sessions": sessions,
        })
    }
}
