use figcraft_doc::NodeId;

use super::host::hosting_json;
use super::private::{Private, way_in};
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
        let _ = self.live_edit_batch(uid, label);
    }

    /// Like [`live_edit`](Self::live_edit), returning the sent `ClientMsg::Changes` batch id when
    /// one was produced.
    pub(crate) fn live_edit_batch(&mut self, uid: u64, label: Option<&str>) -> Option<u64> {
        let ds = self.docs.iter().find(|d| d.uid == uid)?;
        let live = self.live.doc(uid)?;
        if live.hold > 0 || busy(ds) || live.synced.as_ref().is_some_and(|s| Arc::ptr_eq(s, &ds.doc)) {
            return None;
        }
        if live.aside.is_some() {
            self.live_sync_aside(uid);
        }
        let ds = self.docs.iter().find(|d| d.uid == uid)?;
        let live = self.live.doc(uid)?;
        let (id, doc, synced) = (live.id, ds.doc.clone(), live.synced.clone());
        if self.live_read_only(uid).is_some() && !self.live_comment_edit(uid, &doc) {
            // Nothing goes out: what changed outside a command is put back.
            if let Some(s) = synced {
                self.apply_remote(uid, s);
            }
            return None;
        }
        let live = self.live.sessions.get_mut(&id)?;
        let client = live.client.as_mut()?;
        match client.edit_with(&doc, label) {
            Ok(msg) => {
                let batch_id = match &msg {
                    Some(figcraft_collab::ClientMsg::Changes { batch_id, .. }) => {
                        live.last_batch = Some(*batch_id);
                        Some(*batch_id)
                    }
                    _ => None,
                };
                live.synced = Some(doc);
                self.live.send(id, msg);
                batch_id
            }
            Err(e) => {
                self.live_fail(id, format!("Couldn't sync an edit: {e}"));
                None
            }
        }
    }

    /// Put `aside` in place of the gesture set aside on session document `uid` ([`Live::aside`]),
    /// returning what was there. `None` when `uid` isn't one, and then nothing is put.
    pub(crate) fn live_swap_aside(
        &mut self,
        uid: u64,
        aside: Option<(String, NodeId, Arc<figcraft_doc::Document>)>,
    ) -> Option<Option<(String, NodeId, Arc<figcraft_doc::Document>)>> {
        self.live.doc_mut(uid).filter(|l| l.syncing()).map(|l| {
            l.aside_stepped &= aside.is_none();
            std::mem::replace(&mut l.aside, aside)
        })
    }

    /// Sync the gesture set aside on document `uid` (if one waits) as a step of its own: the
    /// document as the gesture left it, whatever came after it. While nothing can sync (a
    /// preview, a group) it keeps waiting.
    pub(crate) fn live_sync_aside(&mut self, uid: u64) {
        let Some(ds) = self.docs.iter_mut().find(|d| d.uid == uid) else { return };
        let Some(live) = self.live.doc_mut(uid).filter(|l| l.hold == 0 && !busy(ds)) else { return };
        let Some((label, page, gesture)) = live.aside.take() else { return };
        let steps = |live: &Live| live.client.as_ref().map(|c| c.history_len().0);
        let before = steps(live);
        let now = std::mem::replace(&mut ds.doc, gesture);
        self.live_edit(uid, Some(&label));
        self.live_note_step_page(uid, page);
        if let Some(ds) = self.docs.iter_mut().find(|d| d.uid == uid) {
            ds.doc = now;
        }
        if let Some(live) = self.live.doc_mut(uid) {
            live.aside_stepped = steps(live) > before;
        }
    }

    /// Whether the gesture last set aside on document `uid` ([`Session::set_held_gesture_aside`])
    /// went out as an undo step of its own in its live session.
    pub fn live_aside_stepped(&self, uid: u64) -> bool {
        self.live.doc(uid).is_some_and(|l| l.aside_stepped)
    }

    /// Whether a gesture set aside on document `uid` still waits to sync (a preview kept it).
    pub fn live_aside_waiting(&self, uid: u64) -> bool {
        self.live.doc(uid).is_some_and(|l| l.aside.is_some())
    }

    /// Sync the starting snapshot of session document `uid`'s open gesture as a change that is not
    /// undoable, the gesture staying open: what was carried into that snapshot beside the gesture
    /// (a read receipt) then stays out of the gesture's undo step.
    pub fn live_sync_gesture_start(&mut self, uid: u64) {
        if !self.live_doc(uid) {
            return;
        }
        let Some(ds) = self.docs.iter_mut().find(|d| d.uid == uid) else { return };
        let Some(it) = ds.interaction.take() else { return };
        let shown = std::mem::replace(&mut ds.doc, it.doc.clone());
        self.live_edit(uid, None);
        if let Some(ds) = self.docs.iter_mut().find(|d| d.uid == uid) {
            ds.doc = shown;
            ds.interaction = Some(it);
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
        // A gesture set aside is the step to take back first.
        if let Some(uid) = self.tab() {
            self.live_sync_aside(uid);
        }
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
        let started = web_time::Instant::now();
        let mut processed = 0usize;
        while let Some(m) = waiting.next() {
            // A branch event for a busy tab waits, unchanged, for the gesture there to end. It is
            // not progress: counted as processed, a long run of them could cut every pass short
            // with nothing applied, and the headless drain (`while live_poll && live_backlog`)
            // would spin until that gesture ends, which only a later call can do.
            let branch = match &m {
                ServerMsg::Branch(ev) => Some(ev.id()),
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
                    self.live_branches_welcome(id, list);
                    continue;
                }
                ServerMsg::Branch(ev) => {
                    self.live_branch_event(id, *ev);
                    continue;
                }
                ServerMsg::BranchVersion(ev) => {
                    self.live_branch_version_event(id, *ev);
                    continue;
                }
                _ => {}
            }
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
            live.synced = Some(doc.clone());
            if !notices.is_empty() {
                self.message = Some(notices.join("; "));
            }
            self.live.send(id, out);
            self.apply_remote(uid, doc);
        }
    }

    /// Show the peer followed in session `id`: their viewport (and their page, in the session's
    /// document) on the session's tab. A view already showing that viewport at the canvas's
    /// current size stays as it is (panels kept the page in place around it).
    pub(super) fn live_follow_apply(&mut self, id: SessionId) {
        let Some(live) = self.live.sessions.get_mut(&id) else { return };
        let Some(peer) = live.follow else { return };
        if !live.peers.contains_key(&peer) {
            live.unfollow();
            return;
        }
        let Some(viewport @ (page, x, y, w, h)) = live.presence.get(&peer).and_then(|p| p.viewport) else { return };
        let Some(ds) = self.docs.iter_mut().find(|d| Some(d.uid) == live.tab) else { return };
        let to_page = live.syncing() && page != ds.page && ds.doc.pages.contains(&page);
        if !to_page && live.followed.is_some_and(|f| f.from == viewport && close(ds.view.vw, f.vw) && close(ds.view.vh, f.vh)) {
            return;
        }
        // Typing on the page left is a step of its own (synced), never a gesture left open.
        let left = to_page.then(|| (ds.uid, ds.doc.clone(), ds.page));
        if to_page {
            ds.page = page;
            ds.selection.clear();
            ds.text_edit = None;
        }
        if w > 0.0 && h > 0.0 && x.is_finite() && y.is_finite() {
            ds.view.cx = x + w / 2.0;
            ds.view.cy = y + h / 2.0;
            let zoom = (ds.view.vw / w).min(ds.view.vh / h);
            if zoom.is_finite() {
                ds.view.zoom = zoom.clamp(ViewState::MIN_ZOOM, ViewState::MAX_ZOOM);
            }
            ds.revision += 1;
            // The canvas keeps the followed view when it first gets its size (no page or `&node=` fit).
            ds.fit_when_sized = false;
            live.followed = Some(FollowedView {
                from: viewport,
                page: ds.page,
                cx: ds.view.cx,
                cy: ds.view.cy,
                zoom: ds.view.zoom,
                vw: ds.view.vw,
                vh: ds.view.vh,
            });
        }
        if let Some((uid, doc, page)) = left {
            self.end_left_text_session(uid, &doc, page);
        }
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
            if let Some(link) = self.live.link.unchecked() {
                link.presence(id, &p);
            }
            live.sent = Some(p);
        }
    }

    /// The canvas moved file `uid`'s view centre by (`dx`, `dy`) page units to keep the page in
    /// place as panels opened or closed around it: not a move of the user's, so a follow of a
    /// person or an agent in that file goes on (the view it last applied moves along). The canvas's
    /// new size is no window resize either: the person's view isn't fitted again until it moves.
    pub fn view_kept_in_place(&mut self, uid: u64, dx: f64, dy: f64) {
        let size = self.docs.iter().find(|d| d.uid == uid).map(|d| (d.view.vw, d.view.vh));
        for live in self.live.sessions.values_mut().filter(|l| l.tab == Some(uid)) {
            if let (Some(f), Some((vw, vh))) = (live.followed.as_mut(), size) {
                f.cx += dx;
                f.cy += dy;
                (f.vw, f.vh) = (vw, vh);
            }
        }
        self.agent_follow_shift(uid, dx, dy);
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
        let (link, url) = way_in(l);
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
                    "link": way_in(o).0,
                    "peers": o.peers.len(),
                    "upload": o.upload(),
                    "sessionCode": o.code,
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
                    "access": l.shared_access().map(Access::id),
                    "shared": sh.is_shared(),
                    "editCode": code(edit),
                    "viewCode": code(view),
                    "commentCode": code(comment),
                    "editLink": edit.map(|l| l.link.as_str()),
                    "viewLink": view.map(|l| l.link.as_str()),
                    "commentLink": comment.map(|l| l.link.as_str()),
                    "expires": sh.links.as_ref().and_then(|s| s.expires),
                })
            }),
            "private": l.private.as_ref().map(Private::json),
            "sessionCode": l.code,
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
