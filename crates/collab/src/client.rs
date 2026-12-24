//! The client side: the confirmed server state, this client's unconfirmed batches on top of it,
//! the optimistic view the user edits, the user's own undo history, and the queue of batches made
//! while the connection is down.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use figcraft_doc::{Document, ImageData, NodeId};

use crate::change::{Change, Prop, strip_guid_changes};
use crate::history::{BACK, BatchKind, FWD, Notice, Step, Touches};
use crate::message::{
    Accepted, Access, BranchReq, BranchVersionReq, CatchUp, ClientMsg, Hello, ImageRef, PROTOCOL, Peer, Presence, Processed, Resume, ServerMsg,
    Signal,
};
use crate::replica::{Mode, Replica};
use crate::{Diff, Error, NoRecompute, Recompute, diff};

/// The most undo steps a client keeps by default.
pub const HISTORY_LIMIT: usize = 1000;

/// A batch not yet confirmed or rejected: sent, or waiting to be sent.
#[derive(Clone, Debug)]
struct Pending {
    batch_id: u64,
    /// The server state it was made on (kept when it is sent again after a reconnect).
    base_seq: u64,
    changes: Vec<Change>,
    kind: BatchKind,
    merge: Option<(String, u64, bool)>,
    /// The undo step this batch applies (its edit, undo or redo).
    step: Option<u64>,
    /// Someone else's batch was ordered before this one: its derived data may be stale.
    rebased: bool,
    /// Sent on the current connection. Batches go out in order; one waits (with every batch
    /// after it) while the client is offline, and an undo or redo waits until every earlier batch
    /// is confirmed or refused: it is then made again from the confirmed state (what it shows
    /// meanwhile is a preview), so it never rests on an edit the server refused or on stale
    /// values.
    sent: bool,
}

/// One participant's sync state.
#[derive(Clone, Debug)]
pub struct Client {
    /// The session joined (see [`ServerMsg::Welcome`]).
    session: u64,
    id: u32,
    /// What this client resumes its id with (see [`Resume::secret`]).
    secret: u64,
    /// The server's state as of `seq`.
    confirmed: Replica,
    seq: u64,
    pending: VecDeque<Pending>,
    /// `confirmed` with the pending batches applied: what the user sees and edits. `None` when
    /// `pending` is empty (in which case `confirmed` *is* the view, avoiding a full `Replica` and
    /// `Document` clone on every incoming remote batch).
    view: Option<Replica>,
    next_batch: u64,
    /// Ids below this were handed out; rebuilding the view never hands them out again.
    next_id: NodeId,
    peers: BTreeMap<u32, Peer>,
    presence: BTreeMap<u32, Presence>,
    /// Connected (batches go out); otherwise they wait for [`reconnect`](Self::reconnect).
    online: bool,
    undo: Vec<Step>,
    redo: Vec<Step>,
    next_step: u64,
    history_limit: usize,
    notices: Vec<Notice>,
    merged: Vec<(String, Document)>,
    /// What the server lets this client do (a viewer's edits are refused).
    access: Access,
    /// Whether the server said it reads layer tokens ([`Signal::NODE_GUID`]): until it does
    /// (an older server never does, a restart resets it), outgoing batches leave the token
    /// properties out, as the server leaves them out for peers that don't announce `node-guid`.
    server_reads_guid: bool,
}

/// The document a catch-up with the whole document carries (a snapshot, a delta snapshot, or a lean
/// one whose images its transport filled in); `None` for missed batches or a packed document (the
/// transport unpacks it first).
fn whole(catch_up: CatchUp) -> Result<Option<Replica>, Error> {
    Ok(Some(match catch_up {
        CatchUp::Snapshot(snapshot) => Replica::from_snapshot(snapshot)?,
        CatchUp::DeltaSnapshot(bytes) => {
            let limits = crate::Limits::default();
            crate::delta_snapshot::decode_delta_snapshot(&bytes, 1 << 30, limits.max_nodes)?
        }
        CatchUp::Lean { base, images } => lean(*base, images)?,
        CatchUp::Delta(_) | CatchUp::Packed(_) => return Ok(None),
    }))
}

/// The document of a lean welcome: `base` with the `images` left out of it. A delta snapshot's
/// reader has one ceiling for all it builds, the images it carries included; the ones left out of
/// it count against that ceiling all the same, so a document doesn't get bigger than a whole
/// welcome could make it by coming in two parts.
fn lean(base: CatchUp, images: Vec<ImageRef>) -> Result<Replica, Error> {
    use crate::delta_snapshot::{DEFAULT_MAX_MATERIALIZED_BYTES, decode_delta_snapshot_with_budget};
    let limits = crate::Limits::default();
    let not_whole = || Error::Protocol("a lean welcome must carry a whole document".into());
    if images.len() > limits.max_nodes {
        return Err(not_whole());
    }
    let replica = match base {
        CatchUp::Snapshot(snapshot) => Replica::from_snapshot(snapshot)?,
        CatchUp::DeltaSnapshot(bytes) => {
            let ceiling = DEFAULT_MAX_MATERIALIZED_BYTES;
            let left = ceiling.checked_sub(crate::message::left_out_bytes(&images)).ok_or(Error::TooLarge(ceiling))?;
            decode_delta_snapshot_with_budget(&bytes, 1 << 30, limits.max_nodes, left)?
        }
        CatchUp::Delta(_) | CatchUp::Packed(_) | CatchUp::Lean { .. } => return Err(not_whole()),
    };
    with_images(replica, images)
}

/// `replica` with the images a lean welcome left out. Their bytes come from this client's
/// transport, never from the wire ([`ImageRef::bytes`]), which keeps only bytes that hash to their
/// key, so only the server's claims about them are checked here: the length among them, since the
/// limits on the document count with it. An image without bytes is one the server no longer
/// holds: a batch after the welcome removes it, so it is left out.
fn with_images(mut replica: Replica, images: Vec<ImageRef>) -> Result<Replica, Error> {
    for img in images {
        let Some(bytes) = img.bytes else { continue };
        if !ImageData::claims_content_hash(&img.key)
            || img.width > crate::docprops::MAX_IMAGE_SIDE
            || img.height > crate::docprops::MAX_IMAGE_SIDE
            || img.len > ImageData::MAX_BYTES
            || u64::try_from(bytes.len()).ok() != Some(img.len)
        {
            return Err(Error::Invalid(format!("image: {} isn't an image a welcome can leave out", img.key)));
        }
        replica.document_mut().images.insert(img.key, ImageData::new(bytes, img.width, img.height));
    }
    Ok(replica)
}

/// The step with id `id` in either stack.
fn find_step<'a>(undo: &'a mut [Step], redo: &'a mut [Step], id: u64) -> Option<&'a mut Step> {
    undo.iter_mut().chain(redo.iter_mut()).find(|s| s.id == id)
}

/// The styles layer `n` links to: its own, its text's and its regions' fills, and its clips'.
fn style_links(n: &figcraft_doc::Node) -> impl Iterator<Item = &String> {
    let chars =
        n.kind.text().into_iter().flat_map(|t| std::iter::once(&t.style).chain(t.runs.iter().map(|r| &r.style))).filter_map(|s| s.style_id.as_ref());
    let regions = n.linked_regions().filter_map(|(_, r)| r.fill_style.as_ref());
    let own = [&n.styles.fill, &n.styles.stroke, &n.styles.effect, &n.styles.grid, &n.styles.text].into_iter().flatten();
    own.chain(chars).chain(regions).chain(n.motion.clip_styles())
}

/// Whether a batch, which turned `with_before` into `with_after` where it was made, does nothing
/// more when made again without a refused merge (`made`, from `before`): every layer it deletes,
/// creates, moves or changes there ends up the same where it was made, and its document-level
/// changes were made there too. What it leaves out (a change to a layer only the merge brought)
/// is fine; what it adds is not: a layer it deletes that it didn't delete there (one the merge
/// had moved out of, or deleted from, a frame it deletes), or an order of children it changes
/// that isn't the order it made there (a layer the merge had moved elsewhere, reordered here
/// among other siblings).
fn same_effect(before: &Replica, made: &Diff, with_before: &Replica, with_after: &Replica) -> bool {
    let (vb, va, wb, wa) = (before.document(), made.replica.document(), with_before.document(), with_after.document());
    let Ok(there) = diff(with_before, wa) else { return false };
    if !made.changes.iter().filter(|c| c.node().is_none()).all(|c| there.changes.contains(c)) {
        return false;
    }
    // The children `n` has both here and where the batch was made are in the same order in both,
    // and the batch changed that order there too. A child only one of them has (one the merge
    // took out, back here) has no order there to keep.
    let same_order = |id: NodeId, n: &figcraft_doc::Node| {
        wb.node(id).zip(wa.node(id)).is_some_and(|(w, m)| {
            w.children != m.children && m.children.iter().filter(|c| n.children.contains(c)).eq(n.children.iter().filter(|c| m.children.contains(c)))
        })
    };
    // A style only the merge brought: a layer linking to it here would link to nothing.
    let merge_only = |s: &String| !va.styles.iter().any(|st| st.id == *s) && wa.styles.iter().any(|st| st.id == *s);
    let Some(ids) = va.changed_ids(vb, usize::MAX) else { return false };
    if ids.iter().filter_map(|id| va.node(*id)).any(|n| style_links(n).any(merge_only)) {
        return false;
    }
    ids.into_iter().all(|id| match (vb.node(id), va.node(id)) {
        (Some(_), None) => wb.node(id).is_some() && wa.node(id).is_none(),
        (None, Some(n)) => wb.node(id).is_none() && wa.node(id).is_some_and(|m| m.parent == n.parent),
        (Some(o), Some(n)) => {
            wa.node(id)
                .is_some_and(|m| (o.parent == n.parent || m.parent == n.parent) && Prop::FIELDS.iter().all(|p| !p.differs(o, n) || !p.differs(n, m)))
                && (o.children == n.children || same_order(id, n))
        }
        (None, None) => true,
    })
}

impl Client {
    /// The first message of a connection.
    pub fn hello(file: &str, token: &str, name: &str, color: &str) -> ClientMsg {
        ClientMsg::Hello(Hello {
            protocol: PROTOCOL,
            file: file.to_string(),
            token: token.to_string(),
            name: name.to_string(),
            color: color.to_string(),
            client_version: crate::message::client_version(),
            resume: None,
        })
    }

    /// Start from the server's `Welcome` (which must carry a snapshot).
    pub fn join(welcome: ServerMsg) -> Result<Client, Error> {
        let ServerMsg::Welcome { session, client_id, seq, catch_up, processed, peers, access, secret, guid_capable } = welcome else {
            return Err(Error::Protocol("expected a welcome with the document".into()));
        };
        let Some(mut confirmed) = whole(catch_up)? else {
            return Err(Error::Protocol("expected a welcome with the document".into()));
        };
        confirmed.document_mut().set_client_id(client_id);
        let next_id = confirmed.document().next_id();
        Ok(Client {
            session,
            id: client_id,
            secret,
            view: None,
            confirmed,
            seq,
            pending: VecDeque::new(),
            // After the batches the server already processed for this id (a client that starts
            // over under the id it had, e.g. after its app crashed: lower ids would be ignored).
            next_batch: processed.last_batch.saturating_add(1),
            next_id,
            peers: peers.into_iter().map(|p| (p.client_id, p)).collect(),
            presence: BTreeMap::new(),
            online: true,
            undo: Vec::new(),
            redo: Vec::new(),
            next_step: 1,
            history_limit: HISTORY_LIMIT,
            notices: Vec::new(),
            merged: Vec::new(),
            access,
            // The welcome itself carries the capability: applied atomically at join, before
            // any flush on this connection can race a separate signal.
            server_reads_guid: guid_capable,
        })
    }

    /// This client's id (its node ids are `id << 32 | counter`).
    pub fn id(&self) -> u32 {
        self.id
    }

    /// What the server lets this client do (from the latest welcome).
    pub fn access(&self) -> Access {
        self.access
    }

    /// The document as this user sees it (server state plus their unconfirmed edits). Edit a copy
    /// (it allocates ids in this client's space) and hand it to [`edit`](Self::edit).
    pub fn document(&self) -> &Document {
        self.view().document()
    }

    /// The optimistic state (document and positions).
    pub fn view(&self) -> &Replica {
        self.view.as_ref().unwrap_or(&self.confirmed)
    }

    fn view_mut(&mut self) -> &mut Replica {
        self.view.get_or_insert_with(|| self.confirmed.clone())
    }

    /// The last confirmed server state.
    pub fn confirmed(&self) -> &Replica {
        &self.confirmed
    }

    /// The sequence number of the last server batch applied.
    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// Batches not yet confirmed or rejected (sent or waiting).
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// What this client's unconfirmed batch `batch_id` is for.
    pub fn batch_kind(&self, batch_id: u64) -> Option<BatchKind> {
        self.pending.iter().find(|p| p.batch_id == batch_id).map(|p| p.kind)
    }

    /// Connected: batches go out as they are made.
    pub fn is_online(&self) -> bool {
        self.online
    }

    /// The other people in the session.
    pub fn peers(&self) -> impl Iterator<Item = &Peer> {
        self.peers.values()
    }

    /// The last presence each peer sent.
    pub fn presence_of(&self, id: u32) -> Option<&Presence> {
        self.presence.get(&id)
    }

    /// What happened that the user should hear about since the last call (rejected edits…).
    pub fn take_notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.notices)
    }

    /// Merge checkpoints in server order, before later optimistic edits.
    pub fn take_merges(&mut self) -> Vec<(String, Document)> {
        std::mem::take(&mut self.merged)
    }

    /// The confirmed state with this client's undecided merges applied: what recovery takes as
    /// already sent, so a merge the server never decided isn't replayed as an ordinary edit.
    pub fn confirmed_with_merges(&self) -> Replica {
        let mut out = self.confirmed.clone();
        for p in self.pending.iter().filter(|p| p.merge.is_some()) {
            let _ = out.apply(&p.changes, Mode::Lenient);
        }
        out
    }

    pub fn merging(&self, id: &str) -> bool {
        self.pending.iter().any(|p| p.merge.as_ref().is_some_and(|(branch, ..)| branch == id))
    }

    /// The most undo steps kept (at least one).
    pub fn set_history_limit(&mut self, limit: usize) {
        self.history_limit = limit.max(1);
        self.trim_history();
    }

    /// Undo steps, oldest first, by label.
    pub fn undo_labels(&self) -> impl DoubleEndedIterator<Item = &str> {
        self.undo.iter().map(|s| s.label.as_str())
    }

    /// Redo steps, the next one last, by label.
    pub fn redo_labels(&self) -> impl DoubleEndedIterator<Item = &str> {
        self.redo.iter().map(|s| s.label.as_str())
    }

    /// The user edited the document (`doc` is [`document`](Self::document) after a command): show
    /// it at once and return the batch to send, if anything synced changed and it can go now
    /// (otherwise it is queued: see [`Pending::sent`]). The edit is one undo step.
    pub fn edit(&mut self, doc: &Document) -> Result<Option<ClientMsg>, Error> {
        self.edit_with(doc, Some(""))
    }

    /// [`edit`](Self::edit) with the undo step's label (`None`: not undoable, e.g. a change no
    /// command made; the redo steps stay).
    pub fn edit_with(&mut self, doc: &Document, undo_label: Option<&str>) -> Result<Option<ClientMsg>, Error> {
        self.edit_batch(doc, undo_label, None)
    }

    /// Queue a merge with the decision the user made about outstanding reviews.
    pub fn merge_branch(&mut self, doc: &Document, id: &str, rev: u64, confirmed: bool) -> Result<Option<ClientMsg>, Error> {
        if self.merging(id) {
            return Err(Error::Invalid("waiting for the server to confirm the merge".into()));
        }
        // The merge's diff is taken against the optimistic view: an earlier batch the server could
        // still refuse would leave what it carried out of main once the branch closes.
        if !self.pending.is_empty() {
            return Err(Error::Invalid("waiting for the server to confirm earlier edits. Merge again once they sync".into()));
        }
        self.edit_batch(doc, Some("Merge branch"), Some((id.to_owned(), rev, confirmed)))
    }

    fn edit_batch(&mut self, doc: &Document, undo_label: Option<&str>, merge: Option<(String, u64, bool)>) -> Result<Option<ClientMsg>, Error> {
        let d = diff(self.view(), doc)?;
        if d.changes.is_empty() && merge.is_none() {
            return Ok(None);
        }
        let step = match undo_label.filter(|_| !d.changes.is_empty()) {
            Some(label) => {
                let id = self.next_step;
                self.next_step += 1;
                Some(Step::new(id, label, self.next_batch, self.view(), &d.replica, &d.changes)?)
            }
            None => None,
        };
        self.view = Some(d.replica);
        self.keep_ids();
        let step_id = step.as_ref().map(|s| s.id);
        if let Some(s) = step {
            self.undo.push(s);
            self.redo.clear();
            self.trim_history();
        }
        self.queue(d.changes, BatchKind::Edit, step_id);
        if let Some(pending) = self.pending.back_mut() {
            pending.merge = merge;
        }
        // Everything queued before this batch is waiting (or it would have gone already), so at
        // most this edit goes now, and no undo becomes ready to go.
        Ok(self.flush(&NoRecompute).pop())
    }

    /// Whether `doc` differs from what this client shows only in comment threads (what a comment
    /// link may send; nothing differing counts too).
    pub fn changes_only_comments(&self, doc: &Document) -> bool {
        diff(self.view(), doc).is_ok_and(|d| d.changes.iter().all(Change::is_comment))
    }

    /// Undo the user's last step that still changes something: write back the values it replaced
    /// where nobody else wrote since (their later writes win), delete what it created (unless
    /// others put layers inside) and bring back what it deleted. Returns the batches to send now
    /// (the undo, then any derived data `recompute` brings up to date as a follow-up); none when
    /// there is nothing to undo, or when they have to wait (offline, or the step's own edit is
    /// still unconfirmed).
    pub fn undo(&mut self, recompute: &dyn Recompute) -> Result<Vec<ClientMsg>, Error> {
        self.travel(BACK, recompute)
    }

    /// Redo the last undone step (the inverse of [`undo`](Self::undo)).
    pub fn redo(&mut self, recompute: &dyn Recompute) -> Result<Vec<ClientMsg>, Error> {
        self.travel(FWD, recompute)
    }

    /// How many undo and redo steps there are.
    pub fn history_len(&self) -> (usize, usize) {
        (self.undo.len(), self.redo.len())
    }

    /// Whether [`undo`](Self::undo) has a step to try.
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Whether [`redo`](Self::redo) has a step to try.
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The pages in `doc` that each undo step (`redo`: redo step) changed, oldest first.
    pub fn history_pages(&self, redo: bool, doc: &Document) -> Vec<BTreeSet<NodeId>> {
        let steps = if redo { &self.redo } else { &self.undo };
        steps.iter().map(|s| s.pages(doc)).collect()
    }

    /// For each undo step (`redo`: redo step), oldest first, the pages it belongs to, the first of
    /// them that is left, when none of its [`history_pages`](Self::history_pages) is: those
    /// shown when it was made and right after it ([`note_step_pages`](Self::note_step_pages));
    /// none for one that changed no layer.
    pub fn history_fallback_pages(&self, redo: bool) -> Vec<Vec<NodeId>> {
        let steps = if redo { &self.redo } else { &self.undo };
        steps.iter().map(|s| s.fallback_pages().to_vec()).collect()
    }

    /// The user's last edit, if it became an undo step that has no pages yet, was made with
    /// `made_on` shown and left `landed_on` shown.
    pub fn note_step_pages(&mut self, made_on: NodeId, landed_on: NodeId) {
        if let Some(step) = self.undo.last_mut().filter(|s| s.origin.is_empty()) {
            step.origin = vec![made_on, landed_on];
        }
    }

    /// Whether undo steps (`redo`: redo steps) `i` and `j` changed nothing in common, so either
    /// can go back (or again) on its own.
    pub fn history_independent(&self, redo: bool, i: usize, j: usize) -> bool {
        let steps = if redo { &self.redo } else { &self.undo };
        matches!((steps.get(i), steps.get(j)), (Some(a), Some(b)) if a.independent_of(b))
    }

    /// [`undo`](Self::undo) of undo step `i` (oldest first) out of turn: only what it changed
    /// goes back. The caller makes sure the later steps changed other things
    /// ([`history_independent`](Self::history_independent)). A step that no longer changes
    /// anything leaves the history and nothing is sent.
    pub fn undo_at(&mut self, i: usize, recompute: &dyn Recompute) -> Result<Vec<ClientMsg>, Error> {
        Ok(self.travel_at(BACK, i, recompute)?.unwrap_or_default())
    }

    /// [`redo`](Self::redo) of redo step `i` out of turn (as [`undo_at`](Self::undo_at)).
    pub fn redo_at(&mut self, i: usize, recompute: &dyn Recompute) -> Result<Vec<ClientMsg>, Error> {
        Ok(self.travel_at(FWD, i, recompute)?.unwrap_or_default())
    }

    fn travel(&mut self, side: usize, recompute: &dyn Recompute) -> Result<Vec<ClientMsg>, Error> {
        loop {
            let len = if side == BACK { self.undo.len() } else { self.redo.len() };
            let Some(last) = len.checked_sub(1) else { return Ok(Vec::new()) };
            if let Some(msgs) = self.travel_at(side, last, recompute)? {
                return Ok(msgs);
            }
        }
    }

    /// Take step `i` of one side's list towards `side`; `None` when it no longer changes
    /// anything (it leaves the list).
    fn travel_at(&mut self, side: usize, i: usize, recompute: &dyn Recompute) -> Result<Option<Vec<ClientMsg>>, Error> {
        let list = if side == BACK { &mut self.undo } else { &mut self.redo };
        if i >= list.len() {
            return Ok(Some(Vec::new()));
        }
        let mut step = list.remove(i);
        let changes = match step.toward(side, self.view()) {
            Ok(c) => c,
            Err(e) => {
                // Put it back: nothing was done.
                let list = if side == BACK { &mut self.undo } else { &mut self.redo };
                list.insert(i, step);
                return Err(e);
            }
        };
        if changes.is_empty() {
            // Everything it changed was changed again by others (or is gone): skip it.
            return Ok(None);
        }
        let before = self.view().clone();
        let applied = self.view_mut().apply(&changes, Mode::Lenient)?;
        self.keep_ids();
        step.batch = self.next_batch;
        let kind = if side == BACK { BatchKind::Undo } else { BatchKind::Redo };
        self.queue(changes, kind, Some(step.id));
        // The derived data that follows, as its own batch (possibly empty: it is made again
        // with the undo when that goes out).
        let follow = self.recomputed(self.view(), before.document(), &applied.touched, recompute)?;
        if !follow.changes.is_empty() {
            self.view = Some(follow.replica);
            self.keep_ids();
        }
        self.queue(follow.changes, BatchKind::FollowUp, Some(step.id));
        if side == BACK {
            self.redo.push(step)
        } else {
            self.undo.push(step)
        }
        Ok(Some(self.flush(recompute)))
    }

    fn trim_history(&mut self) {
        let over = self.undo.len().saturating_sub(self.history_limit);
        self.undo.drain(..over);
    }

    /// Queue `changes` as a new batch (already shown in the view).
    fn queue(&mut self, changes: Vec<Change>, kind: BatchKind, step: Option<u64>) {
        let batch_id = self.next_batch;
        // `next_batch` starts from the welcome's `last_batch`, the host's word: saturate.
        self.next_batch = self.next_batch.saturating_add(1);
        self.pending.push_back(Pending { batch_id, merge: None, base_seq: self.seq, changes, kind, step, rebased: false, sent: false });
    }

    /// The server said it reads layer tokens ([`Signal::NODE_GUID`]): batches may carry token
    /// properties again. Transport paths that never hand signals to [`receive`](Self::receive)
    /// (the engine's live events) report it here.
    pub fn note_server_reads_guid(&mut self) {
        self.server_reads_guid = true;
    }

    /// `msg` as this client may send it to its server: until the server said it reads layer
    /// tokens, token properties are stripped from every change-carrying message — document
    /// batches ([`flush`](Self::flush) included), branch create/edit/update diffs and
    /// branch-version saves alike — as the server strips them for peers that don't announce
    /// `node-guid`. Everything else goes whole.
    pub fn outgoing(&self, msg: ClientMsg) -> ClientMsg {
        if self.server_reads_guid {
            return msg;
        }
        match msg {
            ClientMsg::Changes { base_seq, batch_id, changes } => ClientMsg::Changes { base_seq, batch_id, changes: strip_guid_changes(changes) },
            ClientMsg::Merge { id, rev, confirmed, base_seq, batch_id, changes } => {
                ClientMsg::Merge { id, rev, confirmed, base_seq, batch_id, changes: strip_guid_changes(changes) }
            }
            ClientMsg::Branch(mut req) => {
                match &mut *req {
                    BranchReq::Create { base_diff, head_diff, .. } => {
                        *base_diff = strip_guid_changes(std::mem::take(base_diff));
                        *head_diff = strip_guid_changes(std::mem::take(head_diff));
                    }
                    BranchReq::Edit { changes, .. } => *changes = strip_guid_changes(std::mem::take(changes)),
                    BranchReq::UpdateFromMain { base_changes, head_changes, .. } => {
                        *base_changes = strip_guid_changes(std::mem::take(base_changes));
                        *head_changes = strip_guid_changes(std::mem::take(head_changes));
                    }
                    BranchReq::SetState { .. } | BranchReq::Review { .. } => {}
                }
                ClientMsg::Branch(req)
            }
            ClientMsg::BranchVersion(mut req) => {
                if let BranchVersionReq::Save { version, .. } = &mut *req {
                    version.diff = strip_guid_changes(std::mem::take(&mut version.diff));
                }
                ClientMsg::BranchVersion(req)
            }
            other => other,
        }
    }

    /// The waiting batches that can go now, in order (see [`Pending::sent`]).
    fn flush(&mut self, recompute: &dyn Recompute) -> Vec<ClientMsg> {
        let mut out = Vec::new();
        if !self.online {
            return out;
        }
        let mut i = 0;
        while let Some(p) = self.pending.get(i) {
            if p.sent {
                i += 1;
                continue;
            }
            // What was made on top of a merge the server hasn't decided waits for its decision:
            // refused, it is made again without the merge ([`Client::without_refused_merge`]).
            if self.pending.iter().take(i).any(|q| q.merge.is_some()) {
                break;
            }
            if matches!(p.kind, BatchKind::Undo | BatchKind::Redo) {
                if i > 0 {
                    break;
                }
                if !self.remake_front(recompute) {
                    // Nothing of it is left to do: it's gone; look at what came after it.
                    continue;
                }
            }
            let msg = {
                let Some(p) = self.pending.get_mut(i) else { break };
                if p.changes.is_empty() && p.merge.is_none() {
                    // A follow-up with nothing to bring up to date.
                    self.pending.remove(i);
                    continue;
                }
                p.sent = true;
                match &p.merge {
                    Some((id, rev, confirmed)) => ClientMsg::Merge {
                        rev: *rev,
                        id: id.clone(),
                        confirmed: *confirmed,
                        base_seq: p.base_seq,
                        batch_id: p.batch_id,
                        changes: p.changes.clone(),
                    },
                    None => ClientMsg::Changes { base_seq: p.base_seq, batch_id: p.batch_id, changes: p.changes.clone() },
                }
            };
            out.push(self.outgoing(msg));
            i += 1;
        }
        out
    }

    /// The undo or redo at the front of the queue goes out now: make it again from the confirmed
    /// state (others' writes since it was previewed are left alone, nodes that no longer fit are
    /// skipped), with its follow-up. False when nothing of it is left (it and its step are
    /// dropped).
    fn remake_front(&mut self, recompute: &dyn Recompute) -> bool {
        let Some((batch, step_id, side)) = self.pending.front().map(|p| (p.batch_id, p.step, if p.kind == BatchKind::Undo { BACK } else { FWD }))
        else {
            return true;
        };
        let Some(step) = step_id.and_then(|id| find_step(&mut self.undo, &mut self.redo, id)).filter(|s| s.batch == batch) else {
            // Its step left the history (the size limit): send it as previewed.
            return true;
        };
        let Ok(changes) = step.toward(side, &self.confirmed) else { return true };
        if changes.is_empty() {
            let id = step.id;
            self.pending.pop_front();
            self.undo.retain(|s| s.id != id);
            self.redo.retain(|s| s.id != id);
            self.pending.retain(|q| q.step != Some(id) || q.sent);
            self.rebuild();
            return false;
        }
        step.send(&changes);
        let mut after = self.confirmed.clone();
        let follow = after
            .apply(&changes, Mode::Lenient)
            .and_then(|a| self.recomputed(&after, self.confirmed.document(), &a.touched, recompute))
            .map(|d| d.changes)
            .unwrap_or_default();
        let seq = self.seq;
        if let Some(p) = self.pending.front_mut() {
            p.changes = changes;
            p.base_seq = seq;
        }
        if let Some(f) = self.pending.get_mut(1).filter(|q| q.kind == BatchKind::FollowUp && q.step == step_id && !q.sent) {
            f.changes = follow;
            f.base_seq = seq;
        }
        self.rebuild();
        true
    }

    /// Keep allocating in this client's space, after every id already handed out.
    fn keep_ids(&mut self) {
        let doc = self.view.as_mut().unwrap_or(&mut self.confirmed).document_mut();
        if doc.client_id() != self.id {
            doc.set_client_id(self.id);
        }
        if doc.next_id() < self.next_id {
            doc.reserve_ids(NodeId(self.next_id.0.saturating_sub(1)));
        }
        self.next_id = doc.next_id();
    }

    /// The connection dropped: keep editing; batches wait for [`reconnect`](Self::reconnect).
    /// The server's token readiness belonged to that connection: it is forgotten here, so a
    /// reconnect (even to a rolled-back build at the same address) starts strip-first until the
    /// new connection says otherwise. A welcome that replaces this client *within* a live
    /// connection (a session restart, [`restart`](Self::restart)) is not a disconnect and
    /// keeps it.
    pub fn disconnect(&mut self) {
        self.online = false;
        self.server_reads_guid = false;
    }

    /// The first message of a new connection after [`disconnect`](Self::disconnect): `hello`
    /// (as for the first join) with this client's session, id and last sequence number. The
    /// server's `Welcome` then goes to [`receive`](Self::receive), which returns the batches to
    /// send.
    pub fn reconnect(&mut self, hello: Hello) -> ClientMsg {
        self.online = false;
        ClientMsg::Hello(Hello { resume: Some(self.resume()), ..hello })
    }

    /// What a reconnect resumes with: this client's session, id, last sequence number and the
    /// secret its id was given with.
    pub fn resume(&self) -> Resume {
        Resume { session: self.session, client_id: self.id, seq: self.seq, secret: self.secret }
    }

    /// Handle a message from the server. Returns messages to send: batches that were waiting for
    /// this one, a follow-up batch when this client's confirmed batch was ordered after someone
    /// else's and `recompute` changes derived data over it, or after a reconnect's `Welcome`, the
    /// queued batches. Errors mean the connection is unusable (rejoin).
    pub fn receive(&mut self, msg: ServerMsg, recompute: &dyn Recompute) -> Result<Vec<ClientMsg>, Error> {
        match msg {
            ServerMsg::Changes(acc) => {
                self.accepted(acc, recompute)?;
                Ok(self.flush(recompute))
            }
            ServerMsg::Reject { batch_id, reason, fixes } => {
                let mine = self.pop_sent(batch_id, "rejection")?;
                // The confirmed copy already is the server's state (every batch ordered before
                // this rejection arrived first); the fixes change nothing there unless it drifted.
                let _ = self.confirmed.apply(&fixes, Mode::Lenient);
                self.refused(&mine, reason);
                self.rebuild();
                Ok(self.flush(recompute))
            }
            ServerMsg::Presence { client_id, presence } => {
                self.presence.insert(client_id, presence);
                Ok(Vec::new())
            }
            ServerMsg::PeerJoined(p) => {
                self.peers.insert(p.client_id, p);
                Ok(Vec::new())
            }
            ServerMsg::PeerLeft { client_id } => {
                self.peers.remove(&client_id);
                self.presence.remove(&client_id);
                Ok(Vec::new())
            }
            // The server saying it reads layer tokens: from here on they ride along in batches.
            ServerMsg::Signal { signal, .. } if signal.kind == Signal::READY && signal.text == Signal::NODE_GUID => {
                self.server_reads_guid = true;
                Ok(Vec::new())
            }
            // Cursor chat, spotlights, what a server says about its hosting and library notices
            // are the app's (the transport hands them over).
            // Images are the transport's: it fills them into a lean welcome.
            ServerMsg::Pong
            | ServerMsg::Images { .. }
            | ServerMsg::Signal { .. }
            | ServerMsg::Hosting(_)
            | ServerMsg::HostingGuid(_)
            | ServerMsg::Reported { .. }
            | ServerMsg::Resolved { .. }
            | ServerMsg::Branches(_)
            | ServerMsg::Branch(_)
            | ServerMsg::LibraryPublished { .. }
            | ServerMsg::BranchVersion(_) => Ok(Vec::new()),
            ServerMsg::Welcome { .. } if self.online => Err(Error::Protocol("already joined".into())),
            ServerMsg::Welcome { session, client_id, seq, catch_up, processed, peers, access, secret, guid_capable } => {
                if session != self.session || client_id != self.id {
                    return self.restart(ServerMsg::Welcome { session, client_id, seq, catch_up, processed, peers, access, secret, guid_capable });
                }
                // The welcome's own capability applies before the rejoin flushes queued batches.
                self.server_reads_guid = guid_capable;
                self.secret = secret;
                self.access = access;
                self.rejoin(seq, catch_up, &processed, peers, recompute)
            }
            ServerMsg::Refused { reason } => Err(Error::Protocol(reason)),
            ServerMsg::Admin(_) | ServerMsg::Library(_) | ServerMsg::Plugins(_) => {
                Err(Error::Protocol("an answer meant for a managing, library or plugin directory connection".into()))
            }
        }
    }

    /// The oldest pending batch, which the server just confirmed or rejected as `batch_id`.
    fn pop_sent(&mut self, batch_id: u64, what: &str) -> Result<Pending, Error> {
        match self.pending.front() {
            Some(p) if p.sent && p.batch_id == batch_id => {
                self.pending.pop_front().ok_or_else(|| Error::Protocol(format!("{what} of an unknown batch")))
            }
            Some(p) => Err(Error::Protocol(format!("{what} of batch {batch_id}, expected {}", p.batch_id))),
            None => Err(Error::Protocol(format!("{what} of an unknown batch"))),
        }
    }

    /// A batch the server accepted (in order). Follow-ups it causes are queued.
    fn accepted(&mut self, acc: Accepted, recompute: &dyn Recompute) -> Result<(), Error> {
        // The host's sequence number is untrusted: at `u64::MAX` it can't step past it.
        let Some(next) = self.seq.checked_add(1) else {
            return Err(Error::Protocol(format!("sequence {} after {}", acc.seq, self.seq)));
        };
        if acc.seq != next {
            return Err(Error::Protocol(format!("sequence {} after {}", acc.seq, self.seq)));
        }
        if acc.author != self.id {
            self.confirmed.apply(&acc.changes, Mode::Strict)?;
            self.seq = acc.seq;
            // Ordered after the steps the server confirmed already: those leave its targets alone.
            let touches = Touches::of(&acc.changes);
            for s in self.undo.iter_mut().chain(self.redo.iter_mut()) {
                s.others_wrote(&touches);
            }
            for p in &mut self.pending {
                p.rebased = true;
            }
            self.rebuild();
            return Ok(());
        }
        let mine = self.pop_sent(acc.batch_id, "confirmation")?;
        let before = self.confirmed.clone();
        let applied = self.confirmed.apply(&acc.changes, Mode::Strict)?;
        self.seq = acc.seq;
        if let Some((id, ..)) = mine.merge {
            self.merged.push((id, self.confirmed.document().clone()));
        }
        if mine.kind != BatchKind::FollowUp
            && let Some(s) = mine.step.and_then(|id| find_step(&mut self.undo, &mut self.redo, id))
        {
            // Later batches of the step haven't gone out yet (an undo waits for what came before).
            s.settle(mine.kind);
            s.refresh(&before, &self.confirmed, &acc.changes, mine.kind)?;
        }
        if mine.rebased {
            self.repair(&before, &applied.touched, recompute)?;
        }
        if self.pending.is_empty() {
            // View now matches confirmed; release the redundant optimistic copy.
            self.view = None;
            self.keep_ids();
        }
        Ok(())
    }

    /// Batch `p` was refused: its step leaves the undo history, with the batches of that step
    /// waiting behind it (an undo of the refused edit), and the user hears why.
    fn refused(&mut self, p: &Pending, reason: String) {
        if p.kind == BatchKind::FollowUp {
            return;
        }
        if let Some(id) = p.step {
            self.undo.retain(|s| s.id != id);
            self.redo.retain(|s| s.id != id);
            // Those never went out: an undo waits for its edit.
            self.pending.retain(|q| q.step != Some(id) || q.batch_id < p.batch_id || q.sent);
        }
        self.notices.push(Notice::Rejected { batch_id: p.batch_id, kind: p.kind, reason });
        if p.merge.is_some() {
            self.without_refused_merge(&p.changes);
        }
    }

    /// A merge was refused (the confirmed state is the server's): the batches made on top of it,
    /// which waited for its decision, keep what still applies without it. What built on the
    /// merge alone (an edit to a layer it brought) is left out rather than sent to be refused, and
    /// a batch that would do more without the merge than it did with it (deleting a frame the
    /// merge had emptied, which deletes the layers still inside it here) isn't sent at all, nor
    /// is what builds on it; the app keeps the design it was made in.
    fn without_refused_merge(&mut self, merge: &[Change]) {
        let mut with = self.confirmed.clone();
        let _ = with.apply(merge, Mode::Lenient);
        let mut v = self.confirmed.clone();
        for p in self.pending.iter_mut().filter(|p| !p.sent) {
            let (with_before, before) = (with.clone(), v.clone());
            let _ = with.apply(&p.changes, Mode::Lenient);
            let _ = v.apply(&p.changes, Mode::Lenient);
            match diff(&before, v.document()).ok().filter(|d| same_effect(&before, d, &with_before, &with)) {
                Some(d) => {
                    p.changes = d.changes;
                    v = d.replica;
                }
                None => {
                    p.changes.clear();
                    v = before;
                }
            }
        }
    }

    /// Back after a dropped connection: catch up (missed batches, or a snapshot when the server
    /// no longer has them), settle the batches the server processed meanwhile, and return the
    /// ones to send.
    fn rejoin(
        &mut self,
        seq: u64,
        catch_up: CatchUp,
        processed: &Processed,
        peers: Vec<Peer>,
        recompute: &dyn Recompute,
    ) -> Result<Vec<ClientMsg>, Error> {
        // The transport unpacks a packed document first (`message::unpack`).
        if matches!(catch_up, CatchUp::Packed(_)) {
            return Err(Error::Protocol("expected the document unpacked".into()));
        }
        let last_batch = processed.last_batch;
        // An undo or redo lost in flight is made again before it goes out, knowing what others did
        // meanwhile: its step conflicts with what they wrote while it was in flight, and with what
        // comes now, as if it had never been sent.
        for p in self.pending.iter().filter(|p| p.sent && p.batch_id > last_batch && matches!(p.kind, BatchKind::Undo | BatchKind::Redo)) {
            if let Some(s) = p.step.and_then(|id| find_step(&mut self.undo, &mut self.redo, id)) {
                s.lost();
            }
        }
        self.peers = peers.into_iter().map(|p| (p.client_id, p)).collect();
        self.presence.clear();
        let offline = || "it no longer applied when the connection came back".to_string();
        match catch_up {
            CatchUp::Packed(_) => {}
            CatchUp::Delta(batches) => {
                for acc in batches {
                    if acc.author == self.id {
                        // Batches the server processed before this one and didn't log were refused.
                        while let Some(p) = self.pending.front().filter(|p| p.batch_id < acc.batch_id).cloned() {
                            self.pending.pop_front();
                            self.refused(&p, offline());
                        }
                    }
                    self.accepted(acc, recompute)?;
                }
            }
            whole_document => {
                let Some(mut confirmed) = whole(whole_document)? else {
                    return Err(Error::Protocol("expected the document unpacked".into()));
                };
                confirmed.document_mut().set_client_id(self.id);
                self.rejoin_with_confirmed(confirmed, seq, last_batch, processed)?;
            }
        }
        if self.seq != seq {
            return Err(Error::Protocol(format!("caught up to sequence {}, the server is at {seq}", self.seq)));
        }
        // Processed by the server but neither logged nor confirmed: refused.
        while let Some(p) = self.pending.front().filter(|p| p.batch_id <= last_batch).cloned() {
            self.pending.pop_front();
            self.refused(&p, offline());
        }
        // The server never saw the rest: they go again, in order.
        for p in &mut self.pending {
            p.sent = false;
        }
        self.online = true;
        self.rebuild();
        Ok(self.flush(recompute))
    }

    fn rejoin_with_confirmed(&mut self, confirmed: Replica, seq: u64, last_batch: u64, processed: &Processed) -> Result<(), Error> {
        let offline = || "it no longer applied when the connection came back".to_string();
        // An accepted merge was based on this confirmed state plus this client's accepted
        // batches. The server refuses it if a foreign main edit intervened. Rebuild just that
        // prefix when catch-up has compacted away the individual confirmations. The server keeps
        // only its latest refusals: a merge older than all of them, with the list full, may have
        // been refused, so it is not taken as accepted (the snapshot has whatever was).
        let forgotten = |batch_id: u64| {
            processed.refused.len() >= crate::message::MAX_REFUSED && processed.refused.first().is_some_and(|&oldest| batch_id < oldest)
        };
        let accepted = |batch_id: u64| batch_id <= last_batch && !processed.refused.contains(&batch_id) && !forgotten(batch_id);
        if let Some(last_merge) = self.pending.iter().rev().find(|p| p.merge.is_some() && accepted(p.batch_id)) {
            let mut checkpoint = self.confirmed.clone();
            for p in self.pending.iter().take_while(|p| p.batch_id <= last_merge.batch_id).filter(|p| !processed.refused.contains(&p.batch_id)) {
                checkpoint.apply(&p.changes, Mode::Lenient)?;
                if let Some((id, ..)) = &p.merge
                    && accepted(p.batch_id)
                {
                    self.merged.push((id.clone(), checkpoint.document().clone()));
                }
            }
        }
        self.confirmed = confirmed;
        self.seq = seq;
        // What the server accepted meanwhile is in the snapshot. Which of the batches since
        // were others' isn't known, so the steps check every value they wrote below.
        while let Some(p) = self.pending.front().filter(|p| p.batch_id <= last_batch).cloned() {
            self.pending.pop_front();
            if processed.refused.contains(&p.batch_id) {
                self.refused(&p, offline());
            } else if p.kind != BatchKind::FollowUp
                && let Some(s) = p.step.and_then(|id| find_step(&mut self.undo, &mut self.redo, id))
            {
                s.settle(p.kind);
            }
        }
        for s in self.undo.iter_mut().chain(self.redo.iter_mut()).filter(|s| s.confirmed) {
            s.verify(&self.confirmed)?;
        }
        for p in &mut self.pending {
            p.rebased = true;
        }
        Ok(())
    }

    /// A session that doesn't know this client (it restarted without its saved state) welcomed
    /// it as new: start over from its document; unconfirmed work and the undo history are gone.
    fn restart(&mut self, welcome: ServerMsg) -> Result<Vec<ClientMsg>, Error> {
        let lost = self.pending.iter().filter(|p| p.kind != BatchKind::FollowUp).count();
        let notices = std::mem::take(&mut self.notices);
        let limit = self.history_limit;
        // No flag preservation here: the welcome itself carries this connection's capability
        // (applied by `join` before anything flushes), and a disconnect already cleared the
        // old connection's, so a rolled-back server's welcome read as incapable stands.
        *self = Client::join(welcome)?;
        self.notices = notices;
        self.history_limit = limit;
        if lost > 0 {
            self.notices.push(Notice::Lost { batches: lost });
        }
        Ok(Vec::new())
    }

    /// The view is the confirmed state with the pending batches replayed on top (changes that no
    /// longer apply are skipped; the server will reject their batch). A step whose batch is
    /// replayed learns the values that batch now replaces (not from an undo or redo that waits
    /// to go out: that is made again from the step when it goes).
    fn rebuild(&mut self) {
        if self.pending.is_empty() {
            self.view = None;
            self.keep_ids();
            return;
        }
        let mut v = self.confirmed.clone();
        for p in &self.pending {
            let learns = p.kind == BatchKind::Edit || (p.sent && p.kind != BatchKind::FollowUp);
            let step = p.step.filter(|_| learns).and_then(|id| find_step(&mut self.undo, &mut self.redo, id));
            let pre = step.as_ref().map(|_| v.clone());
            // Lenient application never fails.
            let _ = v.apply(&p.changes, Mode::Lenient);
            if let (Some(s), Some(pre)) = (step, pre) {
                let _ = s.refresh(&pre, &v, &p.changes, p.kind);
            }
        }
        self.view = Some(v);
        self.keep_ids();
    }

    /// `base`'s document with derived data recomputed over `touched` (`before`: the state before
    /// the edit that touched them), as a diff from `base`.
    fn recomputed(&self, base: &Replica, before: &Document, touched: &BTreeSet<NodeId>, recompute: &dyn Recompute) -> Result<Diff, Error> {
        let mut work = base.document().clone();
        // Ids the recompute makes must not collide with those of pending batches.
        work.reserve_ids(NodeId(self.next_id.0.saturating_sub(1)));
        recompute.recompute(&mut work, before, touched);
        diff(base, &work)
    }

    /// This client's batch landed after someone else's: recompute derived data over what it
    /// touched and queue what changes (minus properties a later pending batch writes anyway).
    fn repair(&mut self, before: &Replica, touched: &BTreeSet<NodeId>, recompute: &dyn Recompute) -> Result<(), Error> {
        let fix = self.recomputed(&self.confirmed, before.document(), touched, recompute)?;
        let later: BTreeSet<(NodeId, Prop)> = self
            .pending
            .iter()
            .flat_map(|p| &p.changes)
            .filter_map(|c| match c {
                Change::Set { id, prop, .. } => Some((*id, *prop)),
                _ => None,
            })
            .collect();
        let changes: Vec<Change> =
            fix.changes.into_iter().filter(|c| !matches!(c, Change::Set { id, prop, .. } if later.contains(&(*id, *prop)))).collect();
        if changes.is_empty() {
            return Ok(());
        }
        let _ = self.view_mut().apply(&changes, Mode::Lenient);
        self.keep_ids();
        self.queue(changes, BatchKind::FollowUp, None);
        Ok(())
    }
}
