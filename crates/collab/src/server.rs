//! The session server for one file: the single authority that orders, validates and rebroadcasts
//! batches. A pure state machine: the transport feeds it messages and delivers what it returns.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::{Duration, Instant};

use figcraft_doc::{Document, ImageData, NodeGuid, NodeId, NodeKind, Repeat, SegmentStroke, VectorNetwork};
use serde::{Deserialize, Serialize};

use crate::change::{Change, Entry, Family, Json, Prop, Reads, Target};
use crate::diff::diff_restoring;
use crate::message::{
    Accepted, Access, BranchEvent, BranchReq, BranchStatus, BranchVersionEvent, BranchVersionReq, CatchUp, ClientMsg, Hello, ImageBytes, ImageRef,
    MAX_IMAGES_PER_REQUEST, MAX_SHARED_BRANCHES, MAX_SHARED_VERSION_DESCRIPTION, MAX_SHARED_VERSION_NAME, MAX_SHARED_VERSIONS, PROTOCOL, Peer,
    Presence, Processed, Resume, ServerMsg, SharedBranch, SharedVersion, Signal, reads_branch_versions, reads_branches, reads_comments,
    reads_delta_snapshot, reads_high_fives, reads_image_cache, reads_repeat, reads_signals,
};
use crate::replica::{Applied, DeletedStrokes, Mode, Replica, create_change_restoring};
use crate::{Error, Limits, docprops, same_secret};

/// A message for the transport to deliver.
#[derive(Clone, Debug, PartialEq)]
pub enum Outgoing {
    /// To one client.
    To(u32, ServerMsg),
    /// To every client.
    All(ServerMsg),
    /// To every client but one.
    Others(u32, ServerMsg),
}

/// Why a viewer's batch is refused.
pub const VIEW_ONLY: &str = "you can only view this file (your link is view-only)";

/// Why a commenter's batch that changes more than comment threads is refused.
pub const COMMENT_ONLY: &str = "you can only view and comment on this file (your link is a comment link)";

/// A new style, variable, collection or comment may not take an id in a space at or above this
/// that isn't its creator's. Client ids start above every space in the document after a restart,
/// so no member can use them up: at least this many always remain. Lower spaces stay open, for
/// entries imported from other files' sessions.
pub const NO_SESSION_SPACE: u32 = 1 << 31;

/// What changed a server's lasting state, in order: what a store appends to its log between
/// snapshots ([`Server::journaling`]) and replays over the last snapshot after a restart
/// ([`Server::replay`]). Presence and who is connected aren't in it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Journal {
    /// A client id was handed out. `digest` is the digest of the secret it resumes with (never
    /// the secret), so a replay after a restart can check a later resume for it. Absent in
    /// entries written before digests were journaled: those ids keep the first-comer rule.
    Issued {
        client: u32,
        #[serde(default)]
        digest: Option<String>,
    },
    /// A batch was accepted.
    Accepted(Accepted),
    /// A client's batch was refused.
    Refused { client: u32, batch_id: u64 },
    /// A shared branch was created. Branch operations that include deletions
    /// keep the accepted changes in order. The net diff on the wire omits
    /// edits to a layer deleted in the same operation. Replaying the original
    /// changes recovers its final strokes atomically with the deletion.
    BranchCreate(SharedBranch),
    /// A shared branch was edited. `deleted_guids` is the tombstone delta the edit's own apply
    /// captured: the canonical diff can't represent every deletion the edit made (a layer
    /// deleted, recreated with a new token and deleted again nets to one delete of the
    /// original), so the tokens the deletes actually saw ride along — replaying the diff
    /// alone would rejoin the original layer's token instead. Empty in entries written before
    /// the field existed (decoded through the fallback in the server's log reader).
    BranchEdit {
        id: String,
        rev: u64,
        changes: Vec<Change>,
        #[serde(default)]
        deleted_guids: BTreeMap<NodeId, NodeGuid>,
    },
    /// A shared branch was updated from main, with each side's tombstone delta alongside its
    /// changes for the same reason as [`BranchEdit`](Journal::BranchEdit).
    BranchUpdateFromMain {
        id: String,
        rev: u64,
        base_changes: Vec<Change>,
        head_changes: Vec<Change>,
        #[serde(default)]
        base_deleted_guids: BTreeMap<NodeId, NodeGuid>,
        #[serde(default)]
        head_deleted_guids: BTreeMap<NodeId, NodeGuid>,
    },
    /// A shared branch changed state (merged or archived).
    BranchState { id: String, rev: u64, status: BranchStatus },
    /// A version was saved in a shared branch's history (`diff` from the branch's base then).
    BranchVersionSave { branch: String, version: SharedVersion },
    /// A version in a shared branch's history was renamed.
    BranchVersionRename { branch: String, id: String, name: String, description: String },
    /// A version was deleted from a shared branch's history.
    BranchVersionDelete { branch: String, id: String },
    /// The tombstones a shared branch's creation diffs captured, journaled right after its
    /// [`BranchCreate`](Journal::BranchCreate): older entries carry only the canonical
    /// net diffs, which cannot represent a layer the initial diffs created and deleted again,
    /// so replaying them alone would lose the tombstone (and with it, another editor's right
    /// to restore that id). Persisting the capture as metadata keeps the broadcast and
    /// snapshot wire diffs canonical and untouched.
    BranchCreateDeletedGuids {
        id: String,
        #[serde(default)]
        base_deleted_guids: BTreeMap<NodeId, NodeGuid>,
        #[serde(default)]
        head_deleted_guids: BTreeMap<NodeId, NodeGuid>,
    },
}

/// A shared branch's version history as saved with the session's state: each version's `diff`
/// turns the branch's base (as [`SessionState::branches`] holds it) into the version.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BranchHistory {
    pub branch: String,
    pub versions: Vec<SharedVersion>,
}

/// One version of a shared branch kept on the server.
#[derive(Clone, Debug)]
struct VersionData {
    id: String,
    name: String,
    description: String,
    time: u64,
    auto: bool,
    doc: Replica,
}

/// A kind write keeps the local layer, but says nothing about the identity
/// of a vector copied from another document.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StrokeOrigin {
    InPlace,
    TokenlessCreate,
    Supplied,
}

struct StrokeTokens {
    reads_guid: bool,
    changes: BTreeMap<NodeId, StrokeOrigin>,
}

impl StrokeTokens {
    /// An editor without node-guid can also omit the whole change when
    /// only the generation and edge settings differ.
    fn source_guid(&self, id: NodeId, guid: NodeGuid) -> NodeGuid {
        match self.changes.get(&id) {
            Some(StrokeOrigin::Supplied) => guid,
            None if self.reads_guid => guid,
            _ => NodeGuid::ZERO,
        }
    }
}

/// The vector left by an older editor's transfer or undo. A later delete
/// in the same batch can leave only the layer's identity.
#[derive(Clone, Copy)]
struct StrokeTarget<'a> {
    id: NodeId,
    guid: NodeGuid,
    in_place: bool,
    network: Option<&'a VectorNetwork>,
    // A create followed by a delete leaves its paint only in the undo record.
    captured: Option<&'a DeletedStrokes>,
}

impl StrokeTarget<'_> {
    fn same_generation(self, guid: NodeGuid) -> bool {
        !DeletedStrokes::distinct_generations(self.guid, guid)
    }

    fn local_to(self, replica: &Replica) -> bool {
        replica.document().node(self.id).is_some_and(|node| self.in_place || node.guid == self.guid)
    }

    fn source(self, replica: &Replica) -> Option<&VectorNetwork> {
        let node = replica.document().node(self.id)?;
        if !self.same_generation(node.guid) {
            return None;
        }
        let NodeKind::Vector { network } = &node.kind else { return None };
        Some(network)
    }

    fn same_strokes(self, other: &VectorNetwork) -> bool {
        fn edges(network: &VectorNetwork) -> impl Iterator<Item = (usize, usize, usize, SegmentStroke)> + '_ {
            network.segments.iter().enumerate().filter_map(|(i, s)| s.stroke.map(|stroke| (i, s.a, s.b, stroke)))
        }
        let Some(path) = self.network else {
            return self.captured.map_or_else(|| !other.has_segment_strokes(), |capture| capture.matches(self.id, other));
        };
        std::ptr::eq(path, other) || edges(path).eq(edges(other))
    }

    /// What an editor that doesn't read edge settings can see.
    fn same_shape(self, other: &VectorNetwork) -> bool {
        let Some(path) = self.network else { return true };
        path.vertices == other.vertices
            && path.regions == other.regions
            && path.segments.len() == other.segments.len()
            && path.segments.iter().zip(&other.segments).all(|(a, b)| (a.a, a.b, a.ta, a.tb) == (b.a, b.b, b.ta, b.tb))
    }

    fn loses_from(self, source: &Replica) -> bool {
        // A tombstone can also bring back ink the source explicitly cleared.
        self.source(source).is_some_and(|v| !self.same_strokes(v) && (v.has_segment_strokes() || self.same_shape(v)))
    }

    /// History restores arrive as ordinary edits. A checkpoint of a different
    /// shape must not prevent a local edit or undo on the same layer.
    fn conflicts_with_history(self, branch: &BranchData) -> bool {
        branch.versions.iter().filter_map(|v| self.source(&v.doc)).any(|v| self.same_shape(v) && !self.same_strokes(v))
    }
}

/// One shared branch kept on the server.
#[derive(Clone, Debug)]
struct BranchData {
    id: String,
    name: String,
    time: u64,
    client: u32,
    status: BranchStatus,
    rev: u64,
    base: Replica,
    /// The `rev` of the branch's last update from main (or what it was restored at): a version
    /// saved from another base is refused, to be sent again.
    base_rev: u64,
    head: Replica,
    /// Node ids deleted on this branch — in its base, its head, or both (so undo can bring a
    /// peer-created layer back with its id). The union both sides' guid maps below retain
    /// against; the maps themselves stay apart, because the same id can carry different tokens
    /// on the two sides (main's layer replaced on the branch, then deleted on each side).
    deleted: BTreeSet<NodeId>,
    /// The generation token of each layer deleted from this branch's head, captured as deletes
    /// apply (the branch counterpart of the main session's tombstones): a tokenless head
    /// restoration rejoins this identity instead of deriving a new one.
    head_deleted_guids: BTreeMap<NodeId, NodeGuid>,
    /// The generation token of each layer deleted from this branch's base (by a base diff at
    /// creation or an update from main), kept apart from the head's: a tokenless base
    /// restoration rejoins this identity, never the head layer's token for the same id.
    base_deleted_guids: BTreeMap<NodeId, NodeGuid>,
    /// The repeat of each group deleted from this branch's head (the branch counterpart of
    /// `Server::deleted_repeats`): an older client's head restoration, which can't carry it,
    /// gets it back.
    head_deleted_repeats: BTreeMap<NodeId, Box<Repeat>>,
    // The same id on the two sides can have different edge paints.
    base_deleted_strokes: DeletedStrokes,
    head_deleted_strokes: DeletedStrokes,
    /// Document-level entries removed on this branch (so undo can bring them back).
    removed: BTreeSet<Entry>,
    /// The branch's own version history, oldest first.
    versions: Vec<VersionData>,
}

impl BranchData {
    /// Keep the values present at the last deletion, including changes earlier
    /// in the same edit. Live requests and journal replay share this capture.
    fn remember_head(&mut self, applied: Applied) {
        self.head_deleted_strokes.forget(&applied.deleted_guids);
        for id in applied.deleted_guids.keys() {
            self.head_deleted_repeats.remove(id);
        }
        self.head_deleted_strokes.extend(applied.deleted_strokes);
        self.head_deleted_repeats.extend(applied.deleted_repeats);
        self.deleted.extend(applied.deleted);
        self.head_deleted_guids.extend(applied.deleted_guids);
    }

    /// Put saved version `v` (its diff from this branch's base) at the end of the history, unless
    /// the history has it or is full.
    fn add_version(&mut self, v: SharedVersion) -> Result<(), Error> {
        if self.versions.len() >= MAX_SHARED_VERSIONS || self.versions.iter().any(|o| o.id == v.id) {
            return Ok(());
        }
        let mut doc = self.base.clone();
        doc.apply(&v.diff, Mode::Lenient)?;
        self.versions.push(VersionData { id: v.id, name: v.name, description: v.description, time: v.time, auto: v.auto, doc });
        Ok(())
    }

    /// Forget tombstones a side no longer needs and cap the rest — the one rule every
    /// accumulation path follows (branch create/edit, update-from-main, journal replay, snapshot
    /// restore), so none of them can grow past the limit or keep a stale entry a later
    /// compaction persists: a layer a side has again leaves that side's token map, an id no
    /// side tombstones leaves the deleted set, and beyond [`MAX_DELETED`] remembered ids the
    /// lowest go first, tokens (both sides') with them.
    fn prune_deleted(&mut self) {
        self.head_deleted_guids.retain(|id, _| !self.head.document().contains(*id));
        self.base_deleted_guids.retain(|id, _| !self.base.document().contains(*id));
        self.head_deleted_repeats.retain(|id, _| !self.head.document().contains(*id));
        self.deleted.retain(|id| {
            self.head_deleted_guids.contains_key(id) || self.base_deleted_guids.contains_key(id) || self.head_deleted_repeats.contains_key(id)
        });
        while self.deleted.len() > MAX_DELETED {
            self.deleted.pop_first();
        }
        self.head_deleted_guids.retain(|id, _| self.deleted.contains(id));
        self.base_deleted_guids.retain(|id, _| self.deleted.contains(id));
        self.head_deleted_repeats.retain(|id, _| self.deleted.contains(id));
        self.base_deleted_strokes.prune(&self.base_deleted_guids);
        self.head_deleted_strokes.prune(&self.head_deleted_guids);
    }
}

/// A session server for one file.
#[derive(Clone)]
pub struct Server {
    /// This session's identity (random): clients resume only into the session they were in.
    session: u64,
    state: Replica,
    seq: u64,
    token: String,
    limits: Limits,
    next_client: u32,
    peers: BTreeMap<u32, Peer>,
    presence: BTreeMap<u32, Presence>,
    acked: BTreeMap<u32, u64>,
    /// Deleted node ids: only these may be created again (by undo); new ids must come from the
    /// creating client's id space. At most [`MAX_DELETED`].
    deleted: BTreeSet<NodeId>,
    /// The generation token of each remembered deleted layer (subtrees included): a restoration
    /// that arrives without one (a client that stripped it for an older server, or one from
    /// before tokens) is given the deleted layer's token before it applies, so every replica
    /// rejoins the same identity instead of deriving a new one. Bounded together with `deleted`.
    deleted_guids: BTreeMap<NodeId, NodeGuid>,
    /// The repeat of each remembered deleted group that had one: a restoration from a client that
    /// doesn't read repeats (`repeat`) arrives without it, and is given it back before it applies,
    /// so the group comes back repeated for everyone. Bounded together with `deleted`.
    deleted_repeats: BTreeMap<NodeId, Box<Repeat>>,
    deleted_strokes: DeletedStrokes,
    /// Removed document-level entries (styles, variables, collections, comments): these may be
    /// put back by anyone (undo); a new one must not have an id from another client's space.
    removed: BTreeSet<Entry>,
    /// Every client id handed out (a reconnecting client keeps its id) and what was done with
    /// its batches.
    issued: BTreeMap<u32, Processed>,
    /// The secret each client id resumes with (sent only in that client's welcome). Not saved
    /// itself: its digest is ([`SessionState::resume_digests`], restored into `verifiers`).
    secrets: BTreeMap<u32, u64>,
    /// A digest of the secret each restored client id was given (saved in [`SessionState`], where
    /// the secret itself is not): the first to come back for such an id must show a secret that
    /// matches it. Ids saved before digests existed have none, and keep the first-comer rule.
    verifiers: BTreeMap<u32, String>,
    /// The latest accepted batches, oldest first (a reconnecting client gets what it missed).
    log: VecDeque<Accepted>,
    /// Changes in `log`, and about how many bytes it holds ([`weight`]).
    log_changes: usize,
    log_bytes: usize,
    /// The connected clients that may not edit, and what they may do instead (view, or comment).
    limited: BTreeMap<u32, Access>,
    /// What changed the lasting state since it was last taken (`None`: not kept).
    journal: Option<Vec<Journal>>,
    /// Shared branches this server's journal replay created itself (not ones a restored
    /// snapshot already carried): their creation tombstone delta applies only to those, so
    /// replaying an old log over a newer snapshot (an interrupted compaction) cannot overwrite
    /// newer tombstones with creation-time tokens.
    replay_new_branches: BTreeSet<String>,
    /// The connected clients that read signals (cursor chat, spotlight).
    signals: BTreeSet<u32>,
    /// The connected clients that read shared branches.
    branches_capable: BTreeSet<u32>,
    /// Shared branches kept by this session, oldest first.
    branches: Vec<BranchData>,
    /// The connected clients that read shared branches' version histories.
    branch_versions_capable: BTreeSet<u32>,
    /// What each connected client reads of the document properties and entries added after the
    /// protocol (`DocProp::DesignReview`, `Entry::PluginData`): a peer that doesn't announce one
    /// can't decode its variant, so the server keeps those edits out of everything it sends them.
    reads: BTreeMap<u32, Reads>,
    /// Who spotlights now (a newcomer is told).
    spotlight: Option<u32>,
    /// The hand each connected client last raised that was passed on: high-fives are rate limited
    /// per sender (on top of the transport's signal limit), and matched with the one raised back on
    /// this clock.
    high_fives: BTreeMap<u32, RaisedHand>,
    /// The connected clients that read high-fives (they announced [`crate::message::HIGH_FIVES`] with signals).
    high_five_capable: BTreeSet<u32>,
    /// Saved history this server restored or replayed left image entries out (or may give a
    /// resuming client other bytes under a key it holds): every resuming client catches up with
    /// the snapshot, not the log.
    resync: bool,
    /// Cached compressed [`CatchUp::DeltaSnapshot`] for `self.seq`, so repeated joins of large
    /// files pay ~0 ms server CPU while no edit has arrived (#1819).
    delta_cache: Option<(u64, Vec<u8>)>,
    /// The same for the document without its content-addressed images ([`CatchUp::Lean`]): small
    /// even for a file that is mostly pictures, so it stays cached (unless images that stayed in
    /// make it bigger than [`MAX_DELTA_CACHE_BYTES`]).
    lean_cache: Option<(u64, Vec<u8>)>,
}

/// A hand a client raised, as the server passed it on.
#[derive(Clone, Copy, Debug)]
struct RaisedHand {
    /// Who it was raised to.
    to: u32,
    /// When, on the server's clock.
    at: Instant,
    /// It met the other's hand: the high-five (it can't make another).
    met: bool,
}

impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("session", &self.session)
            .field("seq", &self.seq)
            .field("token", &"<redacted>")
            .field("limits", &self.limits)
            .field("peers", &self.peers)
            .finish_non_exhaustive()
    }
}

/// The most client ids a session remembers for reconnecting (the oldest disconnected ones go
/// first; a forgotten client joins as new).
const MAX_REMEMBERED: usize = 65_536;

/// The most deleted node ids a session remembers for undo. Past it the lowest ids go first (the
/// earliest clients' first layers): undoing the delete of one of those is then refused, unless the
/// layer is in the undoing client's own id space, which it may always create.
pub(crate) const MAX_DELETED: usize = 1 << 18;

/// The biggest compressed delta snapshot a server keeps for the next join (the whole document's,
/// and the one without its content-addressed images): a bigger one is built again each time, so a
/// room's memory stays bounded.
const MAX_DELTA_CACHE_BYTES: usize = 16 << 20;

/// The repeat records in a persisted session, including snapshots predating edge strokes.
pub type DeletedRepeats = BTreeMap<NodeId, Box<Repeat>>;

/// What a session server needs to carry on after a restart: the document, the sequence number,
/// the client-id counter (so ids are never handed out twice), the clients that can reconnect,
/// the deleted ids and removed entries that may be created again and the log of recent batches.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionState {
    pub session: u64,
    pub snapshot: Vec<Change>,
    pub seq: u64,
    pub next_client: u32,
    pub issued: BTreeMap<u32, Processed>,
    pub deleted: BTreeSet<NodeId>,
    /// Absent in states saved before entries were tracked.
    #[serde(default)]
    pub removed: BTreeSet<Entry>,
    pub log: Vec<Accepted>,
    /// Absent in states saved before shared branches.
    #[serde(default)]
    pub branches: Vec<SharedBranch>,
    /// Absent in states saved before shared branch histories.
    #[serde(default)]
    pub branch_versions: Vec<BranchHistory>,
    /// Absent in states saved before deleted layers' tokens were tracked.
    #[serde(default)]
    pub deleted_guids: BTreeMap<NodeId, NodeGuid>,
    /// Branch id → the generation tokens of that branch's head-deleted layers: a layer created
    /// and deleted on a branch leaves no trace in either wire diff, so without this its token
    /// (and its deleted-id allowance for a restoration) would not survive a save/restore.
    /// Absent (empty) in states saved before branch tombstones were tracked.
    #[serde(default)]
    pub branch_deleted_guids: BTreeMap<String, BTreeMap<NodeId, NodeGuid>>,
    /// Branch id → the generation tokens of that branch's base-deleted layers, kept apart from
    /// the head's (the same id can carry a different token on each side). Absent (empty) in
    /// states saved before base tombstones were tracked apart.
    #[serde(default)]
    pub branch_base_deleted_guids: BTreeMap<String, BTreeMap<NodeId, NodeGuid>>,
    /// The repeats of deleted groups (see `Server::deleted_repeats`). Absent in states saved
    /// before repeats were tracked (last, so an older
    /// snapshot's layout is this one without it).
    #[serde(default)]
    pub deleted_repeats: DeletedRepeats,
    /// Branch id → the repeats of groups deleted from that branch's head (see
    /// `BranchData::head_deleted_repeats`). Saved beside `deleted_repeats` and absent with it.
    #[serde(default)]
    pub branch_deleted_repeats: BTreeMap<String, DeletedRepeats>,
    /// Edge overrides missing from a legacy restoration, alongside their generation.
    #[serde(default)]
    pub deleted_strokes: DeletedStrokes,
    /// The corresponding records for each shared branch's base and head.
    #[serde(default)]
    pub branch_deleted_strokes: BTreeMap<String, (DeletedStrokes, DeletedStrokes)>,
    /// Client id → a digest of the secret it resumes with (never the secret). Absent in states
    /// saved before digests were kept: those ids are taken back by the first to ask, as before.
    #[serde(default)]
    pub resume_digests: BTreeMap<u32, String>,
}

/// A digest of a resume secret, to keep in saved state in its place.
fn secret_digest(secret: u64) -> String {
    use sha2::{Digest as _, Sha256};
    Sha256::digest(secret.to_be_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

impl Server {
    /// A session for `doc`. Joining requires `token` (empty: no token). Client ids start above every
    /// client id space already used in the document (by layers, styles, variables, collections,
    /// modes or comments), so ids from earlier sessions are never handed out again.
    pub fn new(doc: Document, token: impl Into<String>, limits: Limits) -> Server {
        let next_client = doc.highest_id_space().saturating_add(1);
        Server {
            session: new_session_id(),
            state: Replica::new(doc),
            seq: 0,
            token: token.into(),
            limits,
            next_client,
            peers: BTreeMap::new(),
            presence: BTreeMap::new(),
            acked: BTreeMap::new(),
            deleted: BTreeSet::new(),
            deleted_guids: BTreeMap::new(),
            deleted_repeats: BTreeMap::new(),
            deleted_strokes: DeletedStrokes::default(),
            removed: BTreeSet::new(),
            issued: BTreeMap::new(),
            secrets: BTreeMap::new(),
            verifiers: BTreeMap::new(),
            log: VecDeque::new(),
            log_changes: 0,
            log_bytes: 0,
            limited: BTreeMap::new(),
            journal: None,
            replay_new_branches: BTreeSet::new(),
            signals: BTreeSet::new(),
            branches_capable: BTreeSet::new(),
            branches: Vec::new(),
            branch_versions_capable: BTreeSet::new(),
            reads: BTreeMap::new(),
            spotlight: None,
            high_fives: BTreeMap::new(),
            high_five_capable: BTreeSet::new(),
            resync: false,
            delta_cache: None,
            lean_cache: None,
        }
    }

    /// The session's state, to save (see [`restore`](Self::restore)).
    pub fn state(&self) -> Result<SessionState, Error> {
        Ok(SessionState {
            session: self.session,
            snapshot: self.state.snapshot()?,
            seq: self.seq,
            next_client: self.next_client,
            issued: self.issued.clone(),
            deleted: self.deleted.clone(),
            deleted_guids: self.deleted_guids.clone(),
            deleted_repeats: self.deleted_repeats.clone(),
            deleted_strokes: self.deleted_strokes.clone(),
            branch_deleted_strokes: self
                .branches
                .iter()
                .filter(|b| !b.base_deleted_strokes.is_empty() || !b.head_deleted_strokes.is_empty())
                .map(|b| (b.id.clone(), (b.base_deleted_strokes.clone(), b.head_deleted_strokes.clone())))
                .collect(),
            branch_deleted_repeats: self.branches.iter().map(|b| (b.id.clone(), b.head_deleted_repeats.clone())).collect(),
            resume_digests: self
                .issued
                .keys()
                .filter_map(|id| Some((*id, self.secrets.get(id).map(|s| secret_digest(*s)).or_else(|| self.verifiers.get(id).cloned())?)))
                .collect(),
            removed: self.removed.clone(),
            log: self.log.iter().cloned().collect(),
            branches: self.wire_branches(),
            branch_versions: self.branches.iter().map(|b| BranchHistory { branch: b.id.clone(), versions: wire_versions(b) }).collect(),
            // Every branch gets an entry, empty map included: presence is how a later restore
            // tells a current snapshot (whose recorded tombstones are authoritative) from a
            // legacy one that carries none and must infer from the wire diffs.
            branch_deleted_guids: self.branches.iter().map(|b| (b.id.clone(), b.head_deleted_guids.clone())).collect(),
            branch_base_deleted_guids: self.branches.iter().map(|b| (b.id.clone(), b.base_deleted_guids.clone())).collect(),
        })
    }

    /// A session carrying on from a saved [`state`](Self::state) (nobody is connected yet; clients
    /// reconnect with their ids). A log that doesn't lead up to the sequence number is dropped
    /// (clients then catch up with a snapshot).
    pub fn restore(state: SessionState, token: impl Into<String>, limits: Limits) -> Result<Server, Error> {
        let (replica, left_out, review_clamped) = Replica::from_snapshot_leaving_out(state.snapshot)?;
        let mut server = Server::new(replica.document().clone(), token, limits);
        server.state = replica;
        server.session = state.session;
        server.seq = state.seq;
        // A counter stuck at the top (saved while an out-of-range id in the document blocked
        // every join) carries on above the ids actually handed out.
        let saved = match state.next_client {
            u32::MAX => state.issued.keys().chain(state.log.iter().map(|a| &a.author)).max().map_or(0, |c| c.saturating_add(1)),
            n => n,
        };
        server.next_client = server.next_client.max(saved);
        server.issued = state.issued.into_iter().filter(|(id, _)| *id < server.next_client).collect();
        server.verifiers = state.resume_digests.into_iter().filter(|(id, _)| server.issued.contains_key(id)).collect();
        server.deleted = state.deleted;
        server.deleted_guids = state.deleted_guids;
        server.deleted_repeats = state.deleted_repeats;
        server.deleted_strokes = state.deleted_strokes;
        server.forget_deleted();
        server.removed = state.removed;
        let contiguous = state.log.windows(2).all(|w| matches!(w, [a, b] if a.seq + 1 == b.seq));
        // History saved before the image checks may hold image entries they refuse. The snapshot
        // opens without them, and a saved log putting images may give a resuming client other
        // bytes under a key it holds, which this state can't check: either way resuming clients
        // catch up with the snapshot. The same holds for review settings this build had to clamp:
        // a saved batch still carries the value past the limits, and a resuming client would
        // refuse it, so the clamped snapshot is what everyone catches up with.
        let puts_images = state.log.iter().flat_map(|a| &a.changes).any(Change::is_image);
        server.resync = left_out > 0 || puts_images || review_clamped;
        if contiguous && state.log.last().is_none_or(|a| a.seq == state.seq) {
            for a in state.log {
                server.remember(a);
            }
        }
        for wb in state.branches.into_iter().take(MAX_SHARED_BRANCHES) {
            // A snapshot that recorded this branch's tombstones (every current one does, entry
            // present even when empty) is their only source of truth: inferring them from the
            // wire diffs would turn main's later changes relative to the branch base (a layer
            // main gained after the branch was made shows up as a base deletion) into phantom
            // tombstones the live branch never had. Inference is only for legacy snapshots
            // carrying no recorded tombstones for the branch.
            let infer_tombstones = !state.branch_deleted_guids.contains_key(&wb.id) && !state.branch_base_deleted_guids.contains_key(&wb.id);
            if let Ok(b) = branch_from_wire(&server.state, wb, infer_tombstones) {
                if b.client < u32::MAX {
                    server.next_client = server.next_client.max(b.client.saturating_add(1));
                }
                server.branches.push(b);
            }
        }
        for h in state.branch_versions {
            if let Some(b) = server.branches.iter_mut().find(|b| b.id == h.branch) {
                for v in h.versions {
                    // A version that no longer applies is left out, not the rest of the state.
                    let _ = b.add_version(v);
                }
            }
        }
        // Branch tombstones saved alongside the diffs: their ids also rejoin the deleted set
        // (a layer created and deleted on the branch is in neither diff after compaction).
        for (id, guids) in state.branch_deleted_guids {
            if let Some(b) = server.branches.iter_mut().find(|b| b.id == id) {
                b.deleted.extend(guids.keys().copied());
                b.head_deleted_guids.extend(guids);
            }
        }
        for (id, guids) in state.branch_base_deleted_guids {
            if let Some(b) = server.branches.iter_mut().find(|b| b.id == id) {
                b.deleted.extend(guids.keys().copied());
                b.base_deleted_guids.extend(guids);
            }
        }
        for (id, (base, head)) in state.branch_deleted_strokes {
            if let Some(b) = server.branches.iter_mut().find(|b| b.id == id) {
                b.base_deleted_strokes = base;
                b.head_deleted_strokes = head;
            }
        }
        for (id, repeats) in state.branch_deleted_repeats {
            if let Some(b) = server.branches.iter_mut().find(|b| b.id == id) {
                b.deleted.extend(repeats.keys().copied());
                b.head_deleted_repeats.extend(repeats);
            }
        }
        // A saved state may carry more (or staler) tombstones than the cap allows —
        // compaction must not let them change restoration behavior after a restart.
        for b in &mut server.branches {
            b.prune_deleted();
        }
        Ok(server)
    }

    /// Keep a [`Journal`] of what changes the lasting state (`on`), or stop (dropping what wasn't
    /// taken).
    pub fn journaling(&mut self, on: bool) {
        self.journal = on.then(|| self.journal.take().unwrap_or_default());
    }

    /// What changed the lasting state since the last call, oldest first.
    pub fn take_journal(&mut self) -> Vec<Journal> {
        self.journal.as_mut().map(std::mem::take).unwrap_or_default()
    }

    fn note(&mut self, j: Journal) {
        if let Some(v) = self.journal.as_mut() {
            v.push(j);
        }
    }

    /// Apply a journal entry over a restored state (after a restart). What the state already has
    /// (a batch at or below its sequence number, a client id it knows, a refusal it noted)
    /// changes nothing; a batch that doesn't follow the sequence number, or doesn't apply, is an
    /// error (the rest of that log can't be trusted). Replayed entries aren't journaled again.
    pub fn replay(&mut self, j: Journal) -> Result<(), Error> {
        match j {
            Journal::Issued { client, digest } => {
                if let std::collections::btree_map::Entry::Vacant(v) = self.issued.entry(client) {
                    v.insert(Processed::default());
                    self.next_client = self.next_client.max(client.saturating_add(1));
                    self.forget_oldest();
                }
                // An id the replay keeps is checked against the secret it was issued with, unless
                // the state already holds a digest or a live secret for it.
                if let Some(d) = digest.filter(|_| self.issued.contains_key(&client) && !self.secrets.contains_key(&client)) {
                    self.verifiers.entry(client).or_insert(d);
                }
                Ok(())
            }
            Journal::Accepted(acc) if acc.seq <= self.seq => Ok(()),
            Journal::Accepted(mut acc) => {
                if acc.seq != self.seq + 1 {
                    return Err(Error::Protocol(format!("batch {} after {}", acc.seq, self.seq)));
                }
                // A log written before the image checks may hold an image entry they refuse: the
                // batch replays without it, so the edits after it aren't dropped with the rest of
                // the log, and resuming clients catch up with the snapshot.
                if acc.changes.iter().any(Change::is_image) && self.state.clone().apply_kept(&mut acc.changes, Change::is_image)? > 0 {
                    self.resync = true;
                }
                self.accept(acc.author, self.seq, &mut acc.changes, &BTreeSet::new())?;
                self.issued.entry(acc.author).or_default().note(acc.batch_id, false);
                self.next_client = self.next_client.max(acc.author.saturating_add(1));
                self.remember(acc);
                Ok(())
            }
            Journal::Refused { client, batch_id } => {
                if let Some(p) = self.issued.get_mut(&client).filter(|p| batch_id > p.last_batch) {
                    p.note(batch_id, true);
                }
                Ok(())
            }
            Journal::BranchCreate(wb) => {
                if !self.branches.iter().any(|b| b.id == wb.id) && self.branches.len() < MAX_SHARED_BRANCHES {
                    let b = branch_from_wire(&self.state, wb, true)?;
                    if b.client < u32::MAX {
                        self.next_client = self.next_client.max(b.client.saturating_add(1));
                    }
                    self.replay_new_branches.insert(b.id.clone());
                    self.branches.push(b);
                }
                Ok(())
            }
            Journal::BranchEdit { id, rev, changes, deleted_guids } => {
                if let Some(b) = self.branches.iter_mut().find(|b| b.id == id && rev > b.rev) {
                    let mut applied = b.head.apply(&changes, Mode::Lenient)?;
                    // Older journals can contain a canonical diff that collapsed
                    // delete-create-delete. The original captured tokens win.
                    b.deleted.extend(deleted_guids.keys().copied());
                    applied.deleted_guids.extend(deleted_guids);
                    b.remember_head(applied);
                    b.prune_deleted();
                    b.rev = rev;
                }
                Ok(())
            }
            Journal::BranchUpdateFromMain { id, rev, base_changes, head_changes, base_deleted_guids, head_deleted_guids } => {
                if let Some(b) = self.branches.iter_mut().find(|b| b.id == id && rev > b.rev) {
                    let base_applied = b.base.apply(&base_changes, Mode::Lenient)?;
                    let mut applied = b.head.apply(&head_changes, Mode::Lenient)?;
                    b.base_deleted_strokes.forget(&base_deleted_guids);
                    b.base_deleted_strokes.extend(base_applied.deleted_strokes);
                    b.deleted.extend(base_applied.deleted.iter().copied());
                    b.base_deleted_guids.extend(base_applied.deleted_guids.iter().map(|(id, g)| (*id, *g)));
                    b.deleted.extend(base_deleted_guids.keys().copied());
                    b.deleted.extend(head_deleted_guids.keys().copied());
                    b.base_deleted_guids.extend(base_deleted_guids.iter().map(|(id, g)| (*id, *g)));
                    applied.deleted_guids.extend(head_deleted_guids);
                    b.remember_head(applied);
                    b.prune_deleted();
                    b.rev = rev;
                    b.base_rev = rev;
                }
                Ok(())
            }
            Journal::BranchCreateDeletedGuids { id, base_deleted_guids, head_deleted_guids } => {
                // Only for a branch this replay just created (like `BranchCreate` itself): over
                // a snapshot that already carries the branch, the creation-time tokens are
                // stale — the snapshot's later tombstones stand, and the delta must not
                // overwrite them when an old log replays over a newer snapshot. The marker is
                // consumed as it applies, so replaying the same journal again on this instance
                // (creation skipped, edits revision-skipped) cannot reapply it either.
                if self.replay_new_branches.remove(&id)
                    && let Some(b) = self.branches.iter_mut().find(|b| b.id == id)
                {
                    b.deleted.extend(base_deleted_guids.keys().copied());
                    b.deleted.extend(head_deleted_guids.keys().copied());
                    b.base_deleted_guids.extend(base_deleted_guids.iter().map(|(id, g)| (*id, *g)));
                    b.head_deleted_guids.extend(head_deleted_guids.iter().map(|(id, g)| (*id, *g)));
                    b.prune_deleted();
                }
                Ok(())
            }
            Journal::BranchState { id, rev, status } => {
                if let Some(b) = self.branches.iter_mut().find(|b| b.id == id && rev > b.rev) {
                    b.status = status;
                    b.rev = rev;
                }
                Ok(())
            }
            Journal::BranchVersionSave { branch, version } => {
                if let Some(b) = self.branches.iter_mut().find(|b| b.id == branch) {
                    b.add_version(version)?;
                }
                Ok(())
            }
            Journal::BranchVersionRename { branch, id, name, description } => {
                if let Some(v) = self.branches.iter_mut().find(|b| b.id == branch).and_then(|b| b.versions.iter_mut().find(|v| v.id == id)) {
                    v.name = name;
                    v.description = description;
                    v.auto = false;
                }
                Ok(())
            }
            Journal::BranchVersionDelete { branch, id } => {
                if let Some(b) = self.branches.iter_mut().find(|b| b.id == branch) {
                    b.versions.retain(|v| v.id != id);
                }
                Ok(())
            }
        }
    }

    /// Beyond [`MAX_DELETED`] deleted ids, forget the lowest.
    fn forget_deleted(&mut self) {
        while self.deleted.len() > MAX_DELETED {
            self.deleted.pop_first();
        }
        self.deleted_guids.retain(|id, _| self.deleted.contains(id));
        self.deleted_repeats.retain(|id, _| self.deleted.contains(id));
        self.deleted_strokes.prune(&self.deleted_guids);
    }

    /// Beyond [`MAX_REMEMBERED`] client ids, forget the oldest one that isn't connected.
    fn forget_oldest(&mut self) {
        if self.issued.len() > MAX_REMEMBERED
            && let Some(old) = self.issued.keys().copied().find(|k| !self.peers.contains_key(k))
        {
            self.issued.remove(&old);
            self.secrets.remove(&old);
            self.verifiers.remove(&old);
        }
    }

    /// The authoritative document.
    pub fn document(&self) -> &Document {
        self.state.document()
    }

    /// The authoritative state (document and positions).
    pub fn replica(&self) -> &Replica {
        &self.state
    }

    /// The sequence number of the last accepted batch (0: none yet).
    pub fn seq(&self) -> u64 {
        self.seq
    }

    /// Who is in the session.
    pub fn peers(&self) -> impl Iterator<Item = &Peer> {
        self.peers.values()
    }

    /// The highest sequence number client `id` reported applying.
    pub fn acked(&self, id: u32) -> Option<u64> {
        self.acked.get(&id).copied()
    }

    /// A new connection says hello: on success its client id and the messages to send (its
    /// `Welcome`, everyone else's `PeerJoined`); otherwise the `Refused` to send back. A client
    /// coming back ([`Hello::resume`]) keeps its id (taking over from its old connection if that
    /// is still open: the transport closes the old one) and gets the batches it missed, or a
    /// snapshot when they are no longer in the log; an id this session never gave out joins as
    /// new.
    pub fn join(&mut self, hello: Hello) -> Result<(u32, Vec<Outgoing>), ServerMsg> {
        self.join_as(hello, Access::Edit)
    }

    /// [`join`](Self::join) with what the client may do: every batch of a viewer is refused, and
    /// every batch of a commenter that changes more than comment threads. A client that can't
    /// read comment links joins with one as a viewer.
    pub fn join_as(&mut self, hello: Hello, access: Access) -> Result<(u32, Vec<Outgoing>), ServerMsg> {
        let access = access.for_reader(reads_comments(&hello.client_version));
        let refuse = |reason: &str| ServerMsg::Refused { reason: reason.to_string() };
        if hello.protocol != PROTOCOL {
            return Err(refuse(&format!("protocol {} isn't supported (this server speaks {PROTOCOL})", hello.protocol)));
        }
        if !same_secret(&hello.token, &self.token) {
            return Err(refuse("wrong session token"));
        }
        let resume = hello.resume.filter(|r| r.session == self.session && self.issued.contains_key(&r.client_id) && self.may_resume(r));
        if self.peers.len() >= self.limits.max_peers && resume.is_none_or(|r| !self.peers.contains_key(&r.client_id)) {
            return Err(refuse("the session is full"));
        }
        if hello.name.chars().count() > self.limits.max_name || hello.color.chars().count() > self.limits.max_name {
            return Err(refuse("name or colour too long"));
        }
        if resume.is_none() && self.next_client == u32::MAX {
            return Err(refuse("no client ids left in this session"));
        }
        // The log holds every batch after `floor`.
        let floor = self.log.front().map_or(self.seq, |a| a.seq.saturating_sub(1));
        let reads = Reads::of(&hello.client_version);
        let reads_delta = reads_delta_snapshot(&hello.client_version);
        let delta_fits = self.state.document().node_count() <= Limits::default().max_nodes;
        let catch_up = match resume {
            Some(r) if !self.resync && r.seq <= self.seq && r.seq >= floor => {
                CatchUp::Delta(self.log.iter().filter(|a| a.seq > r.seq).cloned().collect())
            }
            // A client that keeps the images it has seen gets the document without the bytes of
            // its content-addressed images, and takes them from its cache or asks for them.
            _ if reads_image_cache(&hello.client_version) && self.state.document().images.keys().any(|k| ImageData::claims_content_hash(k)) => self
                .lean_catch_up(reads_delta && reads.design_review && reads.node_guid && reads.repeat && delta_fits)
                .map_err(|e| refuse(&e.to_string()))?,
            // Only send the cached delta snapshot to peers that also read `design-review`, the
            // layer tokens (`node-guid`) and the groups' repeats (`repeat`), since the compressed
            // payload carries the document's review config, its layers' tokens and their repeats
            // without per-peer filtering, and only when the document fits within the client
            // decoder's default node cap. (Its plugin data is a key older decoders pass over.)
            // Everyone else catches up with a snapshot, filtered per peer by `filter_catch_up` below.
            // If delta encoding fails (e.g. materialized budget exceeded), fall back to `Snapshot`.
            _ if reads_delta && reads.design_review && reads.node_guid && reads.repeat && delta_fits => match self.cached_delta_snapshot() {
                Ok(bytes) => CatchUp::DeltaSnapshot(bytes),
                Err(_) => CatchUp::Snapshot(self.state.snapshot().map_err(|e| refuse(&e.to_string()))?),
            },
            _ => CatchUp::Snapshot(self.state.snapshot().map_err(|e| refuse(&e.to_string()))?),
        };
        // A peer that doesn't read the review settings or the plugin data can't decode them: its
        // catch-up carries everything else.
        let catch_up = filter_catch_up(catch_up, reads);
        let (id, secret) = match resume {
            Some(r) => (r.client_id, *self.secrets.entry(r.client_id).or_insert(r.secret)),
            None => {
                let id = self.next_client;
                self.next_client += 1;
                self.issued.insert(id, Processed::default());
                let secret = new_session_id().max(1);
                self.secrets.insert(id, secret);
                self.forget_oldest();
                self.note(Journal::Issued { client: id, digest: Some(secret_digest(secret)) });
                (id, secret)
            }
        };
        let processed = self.issued.get(&id).cloned().unwrap_or_default();
        self.presence.remove(&id);
        let signals = reads_signals(&hello.client_version);
        let hello_version = hello.client_version.clone();
        let branches = reads_branches(&hello.client_version);
        let branch_versions = branches && reads_branch_versions(&hello.client_version);
        let peer = Peer { client_id: id, name: hello.name, color: hello.color };
        let others = self.peers.values().filter(|p| p.client_id != id).cloned().collect();
        // The welcome itself carries the token capability (only serialized when true, so
        // older clients decode this exactly as before): the client applies it before its
        // first flush on this connection, with no signal round-trip to race against.
        let welcome = ServerMsg::Welcome {
            session: self.session,
            client_id: id,
            seq: self.seq,
            catch_up,
            processed,
            peers: others,
            access,
            secret,
            guid_capable: reads.node_guid,
            // After `guid_capable` on the wire: said only beside it (see the field).
            repeat_capable: reads.node_guid && reads.repeat,
        };
        self.peers.insert(id, peer.clone());
        if access == Access::Edit {
            self.limited.remove(&id);
        } else {
            self.limited.insert(id, access);
        }
        let mut outs = vec![Outgoing::To(id, welcome), Outgoing::Others(id, ServerMsg::PeerJoined(peer))];
        if signals {
            self.signals.insert(id);
            outs.push(Outgoing::To(id, ServerMsg::Signal { client_id: id, signal: Signal::ready() }));
            // This server reads layer tokens: say so, so a client that can send them only sends
            // them to a server that can decode them (an older server never says this, and its
            // clients keep stripping the token properties).
            outs.push(Outgoing::To(id, ServerMsg::Signal { client_id: id, signal: Signal::ready_for(Signal::NODE_GUID) }));
            // And groups' repeats, likewise, to a client that knows them: it sends them, and lets
            // them be edited, only once its server said so.
            if reads_repeat(&hello_version) {
                outs.push(Outgoing::To(id, ServerMsg::Signal { client_id: id, signal: Signal::ready_for(Signal::REPEAT) }));
            }
            if reads_high_fives(&hello_version) {
                self.high_five_capable.insert(id);
                outs.push(Outgoing::To(id, ServerMsg::Signal { client_id: id, signal: Signal::ready_for(Signal::HIGH_FIVE) }));
            } else {
                self.high_five_capable.remove(&id);
            }
            if let Some(p) = self.spotlight.filter(|p| *p != id) {
                outs.push(Outgoing::To(id, ServerMsg::Signal { client_id: p, signal: Signal::spotlight(true) }));
            }
        } else {
            self.signals.remove(&id);
            self.high_five_capable.remove(&id);
        }
        if branches {
            self.branches_capable.insert(id);
            outs.push(Outgoing::To(id, readable(ServerMsg::Branches(self.wire_branches_within_limit()), reads)));
        } else {
            self.branches_capable.remove(&id);
        }
        if branch_versions {
            self.branch_versions_capable.insert(id);
            outs.push(Outgoing::To(id, ServerMsg::BranchVersion(Box::new(BranchVersionEvent::Ready))));
            for b in &self.branches {
                outs.extend(self.history_messages(b).into_iter().map(|h| Outgoing::To(id, readable(ServerMsg::BranchVersion(Box::new(h)), reads))));
            }
        } else {
            self.branch_versions_capable.remove(&id);
        }
        self.reads.insert(id, reads);
        Ok((id, outs))
    }

    /// What peer `id` reads of the newer document properties.
    fn reads(&self, id: u32) -> Reads {
        self.reads.get(&id).copied().unwrap_or(Reads::ALL)
    }

    /// Whether `r` may take its client id back: it carries the secret that id was given with, or
    /// (after a restart, which keeps only a digest of each secret) a secret matching the saved
    /// digest for an id nobody is connected as. An id saved without a digest (before digests were
    /// kept) goes to the first to come back for it.
    fn may_resume(&self, r: &Resume) -> bool {
        r.secret != 0
            && match self.secrets.get(&r.client_id) {
                Some(s) => *s == r.secret,
                // After a restart: the saved digest decides when there is one.
                None => match self.verifiers.get(&r.client_id) {
                    Some(d) => !self.peers.contains_key(&r.client_id) && crate::same_secret(d, &secret_digest(r.secret)),
                    None => !self.peers.contains_key(&r.client_id),
                },
            }
    }

    /// `r` proves it is a client this session welcomed: its secret is the one that client got. (Not
    /// `may_resume`, which can also check a saved digest or accept a legacy id.)
    pub fn proves(&self, r: &Resume) -> bool {
        r.secret != 0 && r.session == self.session && self.secrets.get(&r.client_id).is_some_and(|s| *s == r.secret)
    }

    /// Client `id`'s connection closed.
    pub fn leave(&mut self, id: u32) -> Vec<Outgoing> {
        self.presence.remove(&id);
        self.acked.remove(&id);
        self.limited.remove(&id);
        self.signals.remove(&id);
        self.high_five_capable.remove(&id);
        self.branches_capable.remove(&id);
        self.branch_versions_capable.remove(&id);
        self.reads.remove(&id);
        self.high_fives.remove(&id);
        // Hands raised to the leaver can't meet one any more (clients took them down; it may
        // resume under the same id), but their senders keep their gap.
        self.high_fives.values_mut().filter(|h| h.to == id).for_each(|h| h.met = true);
        if self.spotlight == Some(id) {
            self.spotlight = None;
        }
        match self.peers.remove(&id) {
            Some(_) => vec![Outgoing::Others(id, ServerMsg::PeerLeft { client_id: id })],
            None => Vec::new(),
        }
    }

    /// Client `from` raises a hand to client `to` at `now` (the server's clock). `None` when it may
    /// not: `from` didn't announce it reads high-fives, `to` isn't someone else in the session, or
    /// `from`'s last hand passed on is less than [`Signal::HIGH_FIVE_GAP_MS`] old. Otherwise noted
    /// as `from`'s latest hand, and whether it is the high-five: `to`'s latest hand was raised to
    /// `from` less than [`Signal::HIGH_FIVE_WAIT_MS`] ago and hasn't met one yet (both have then).
    pub(crate) fn high_five_ok(&mut self, from: u32, to: u32, now: Instant) -> Option<bool> {
        let gap = Duration::from_millis(Signal::HIGH_FIVE_GAP_MS);
        let too_soon = self.high_fives.get(&from).is_some_and(|h| now.saturating_duration_since(h.at) < gap);
        if !self.high_five_capable.contains(&from) || to == from || !self.peers.contains_key(&to) || too_soon {
            return None;
        }
        let wait = Duration::from_millis(Signal::HIGH_FIVE_WAIT_MS);
        let theirs = self.high_fives.get_mut(&to).filter(|h| h.to == from && !h.met && now.saturating_duration_since(h.at) < wait);
        let met = theirs.map(|h| h.met = true).is_some();
        self.high_fives.insert(from, RaisedHand { to, at: now, met });
        Some(met)
    }

    /// A message from client `from` (which has joined).
    pub fn receive(&mut self, from: u32, msg: ClientMsg) -> Vec<Outgoing> {
        if !self.peers.contains_key(&from) {
            return vec![Outgoing::To(from, ServerMsg::Refused { reason: "say hello first".into() })];
        }
        match msg {
            ClientMsg::Hello(_) => vec![Outgoing::To(from, ServerMsg::Refused { reason: "already joined".into() })],
            // A batch already processed (a copy sent again around a reconnect) is ignored: the
            // client learned what happened to it from the catch-up.
            ClientMsg::Changes { batch_id, .. } if self.issued.get(&from).is_some_and(|p| batch_id <= p.last_batch) => Vec::new(),
            ClientMsg::Changes { base_seq, batch_id, mut changes } => {
                // A restoration that arrives without its token (the sender stripped it for an
                // older server, or predates tokens) is given the deleted layer's token from the
                // tombstone before it applies, so every replica rejoins the same identity
                // instead of deriving a new one; relays to peers that can't decode the property
                // strip it again as usual.
                // Likewise a deleted group's repeat, from a client that can't send one.
                let injected = Self::inject_tombstone_guids(&mut changes, &self.deleted_guids);
                if !self.reads(from).repeat {
                    Self::inject_tombstone_repeats(&mut changes, &self.deleted_repeats);
                }
                let mut denied = true;
                let result = match self.limited.get(&from) {
                    Some(Access::View) => Err(Error::Invalid(VIEW_ONLY.into())),
                    Some(Access::Comment) if !changes.iter().all(Change::is_comment) => Err(Error::Invalid(COMMENT_ONLY.into())),
                    _ => {
                        denied = false;
                        self.accept(from, base_seq, &mut changes, &injected)
                    }
                };
                if let Some(p) = self.issued.get_mut(&from) {
                    p.note(batch_id, result.is_err());
                }
                match result {
                    Ok(()) => {
                        let acc = Accepted { seq: self.seq, author: from, batch_id, changes };
                        self.remember(acc.clone());
                        self.note(Journal::Accepted(acc.clone()));
                        self.relay_changes(acc)
                    }
                    Err(e) => {
                        self.note(Journal::Refused { client: from, batch_id });
                        // A refusal for lack of permission costs no repair: the client's confirmed copy
                        // already is the server's state, so the fixes would only repeat it.
                        // The fixes are built from the server's state, so they can carry what the
                        // author can't decode (a restored node's token or repeat property, from a
                        // change an older author never sent): only what the author reads goes back.
                        let fixes = if denied { Vec::new() } else { self.reads(from).keep(self.fixes(&changes).unwrap_or_default()) };
                        vec![Outgoing::To(from, ServerMsg::Reject { batch_id, reason: reason(&e), fixes })]
                    }
                }
            }
            ClientMsg::Presence(p) => {
                self.presence.insert(from, p.clone());
                vec![Outgoing::Others(from, ServerMsg::Presence { client_id: from, presence: p })]
            }
            // Checked and cleaned, then passed on to those who read signals; never stored but the
            // current spotlight.
            ClientMsg::Signal(sig) => {
                let Some(sig) = sig.clean().filter(|s| s.kind != Signal::READY) else { return Vec::new() };
                if sig.kind == Signal::NAME {
                    return self.rename(from, sig.text);
                }
                // A high-five goes on with the server's verdict (whatever the client claimed), to
                // every client that reads them, its sender too: they all show what the server
                // decided, whenever it reaches them.
                if let Some((to, _)) = sig.high_five_of() {
                    let Some(clap) = self.high_five_ok(from, to, Instant::now()) else { return Vec::new() };
                    let sig = if clap { Signal::high_five_clap(to) } else { Signal::high_five(to) };
                    let to = self.high_five_capable.iter();
                    return to.map(|id| Outgoing::To(*id, ServerMsg::Signal { client_id: from, signal: sig.clone() })).collect();
                }
                if sig.kind == Signal::SPOTLIGHT {
                    if sig.on() {
                        self.spotlight = Some(from);
                    } else if self.spotlight == Some(from) {
                        self.spotlight = None;
                    }
                }
                let to = self.signals.iter().filter(|id| **id != from);
                to.map(|id| Outgoing::To(*id, ServerMsg::Signal { client_id: from, signal: sig.clone() })).collect()
            }
            ClientMsg::Ack { seq } => {
                self.acked.insert(from, seq.min(self.seq));
                Vec::new()
            }
            ClientMsg::Ping => vec![Outgoing::To(from, ServerMsg::Pong)],
            ClientMsg::Branch(req) => self.branch_request(from, *req),
            ClientMsg::BranchVersion(req) => self.branch_version_request(from, *req),
            ClientMsg::Images { keys } => self.images_for(from, keys),
            ClientMsg::Manage(_)
            | ClientMsg::Admin(_)
            | ClientMsg::OpenLibrary(_)
            | ClientMsg::Library(_)
            | ClientMsg::OpenPlugins(_)
            | ClientMsg::Plugins(_)
            | ClientMsg::OpenHosting(_)
            | ClientMsg::Resolve(_)
            | ClientMsg::ResolveTeam(_)
            | ClientMsg::Report { .. } => {
                vec![Outgoing::To(from, ServerMsg::Refused { reason: "managing files and libraries needs a connection of its own".into() })]
            }
        }
    }

    /// Send an accepted batch to every connected peer. A peer that doesn't read the review
    /// settings, the plugin data, the layer tokens or the groups' repeats can't decode them, so it
    /// gets the same batch (its seq, batch id and the peer's own accounting included) with those
    /// edits left out (a creation's token or repeat property stripped, its other properties kept)
    /// and everything else in order.
    fn relay_changes(&self, acc: Accepted) -> Vec<Outgoing> {
        if acc.changes.iter().all(|c| Reads::NONE.reads(c)) || self.peers.keys().all(|id| self.reads(*id) == Reads::ALL) {
            return vec![Outgoing::All(ServerMsg::Changes(acc))];
        }
        // Every peer hears the batch, even one with nothing left for it: the batch still carries
        // the next sequence number, and a peer that skipped it would reject its next ordinary
        // batch as out of order.
        self.peers
            .keys()
            .copied()
            .map(|id| {
                let mut sent = acc.clone();
                // Every recipient gets only what it can decode — the author included: a batch
                // the server itself amended (a tombstone token rejoined into a restoration) can
                // carry more than the author's build reads, and its ack is a copy like any other.
                sent.changes = self.reads(id).keep(sent.changes);
                Outgoing::To(id, ServerMsg::Changes(sent))
            })
            .collect()
    }

    /// Client `from` is called `name` from now on (cleaned): everyone, itself too, hears it as its
    /// `PeerJoined`, and newcomers' welcomes list it so.
    fn rename(&mut self, from: u32, name: String) -> Vec<Outgoing> {
        let max = self.limits.max_name;
        let Some(peer) = self.peers.get_mut(&from).filter(|p| p.name != name && name.chars().count() <= max) else { return Vec::new() };
        peer.name = name;
        vec![Outgoing::All(ServerMsg::PeerJoined(peer.clone()))]
    }

    /// Keep an accepted batch in the log (dropping the oldest beyond the limits).
    fn remember(&mut self, acc: Accepted) {
        self.log_changes += acc.changes.len();
        self.log_bytes = self.log_bytes.saturating_add(weight(&acc.changes));
        self.log.push_back(acc);
        while !self.log.is_empty()
            && (self.log.len() > self.limits.max_log_batches
                || self.log_changes > self.limits.max_log_changes
                || self.log_bytes > self.limits.max_log_bytes)
        {
            if let Some(old) = self.log.pop_front() {
                self.log_changes = self.log_changes.saturating_sub(old.changes.len());
                self.log_bytes = self.log_bytes.saturating_sub(weight(&old.changes));
            }
        }
    }

    /// About how many bytes the batches kept for reconnecting clients hold.
    pub fn log_bytes(&self) -> usize {
        self.log_bytes
    }

    /// Validate and apply a batch; on success it has the next sequence number.
    fn accept(&mut self, from: u32, base_seq: u64, changes: &mut [Change], injected: &BTreeSet<usize>) -> Result<(), Error> {
        if changes.len() > self.limits.max_changes {
            return Err(Error::Invalid(format!("{} changes in one batch (at most {})", changes.len(), self.limits.max_changes)));
        }
        if base_seq > self.seq {
            return Err(Error::Protocol(format!("based on sequence {base_seq}, but the server is at {}", self.seq)));
        }
        for c in changes.iter() {
            if let Change::Create { id, .. } = c
                && !self.state.document().contains(*id)
                && !self.deleted.contains(id)
                && id.0 >> 32 != u64::from(from)
                && !self.in_branch(*id)
            {
                return Err(Error::Invalid(format!("new node {id} isn't in client {from}'s id space")));
            }
        }
        if !self.reads(from).segment_strokes {
            self.deleted_strokes.restore(&self.state, changes, Mode::Strict)?;
        }
        // Capture each deleted layer as it stood at deletion, including any
        // restored strokes that another editor's undo will need.
        let (next, applied, tokens) = self.apply_with_tokens(from, &self.state, changes, injected, Mode::Strict)?;
        // The merge arrives as ordinary changes, without a source branch id.
        // A deletion on main may have restored an older weight. Compare it
        // to the active head, even when both vectors have edge settings.
        let from_branch = |target: StrokeTarget<'_>| {
            let id = target.id;
            let restoring = self.deleted.contains(&id);
            let local = restoring || self.state.document().contains(id);
            self.branches.iter().any(|b| {
                if local && b.status != BranchStatus::Active {
                    return false;
                }
                target.loses_from(&b.head) || (!restoring && target.loses_from(&b.base))
            })
        };
        if Self::loses_segment_strokes(&self.state, &next, &tokens, &applied, from_branch) {
            return Err(Error::Invalid("Update FigCraft to edit a vector with per-segment strokes.".into()));
        }
        if next.document().node_count() > self.limits.max_nodes {
            return Err(Error::Invalid(format!("more than {} layers", self.limits.max_nodes)));
        }
        let entries = self.check_entries(from, changes, next.document())?;
        for c in changes.iter() {
            if let Change::Create { id, .. } = c {
                self.deleted.remove(id);
                self.deleted_guids.remove(id);
                self.deleted_repeats.remove(id);
            }
        }
        // Only deletions that stay deleted tombstone: a layer deleted and recreated in this
        // batch is live in `next`, and counting it against the cap would evict a genuinely
        // deleted layer's remembered id for another editor's undo. (Delete-create-delete
        // ends absent, so its final capture — the recreated token — is kept.)
        self.deleted.extend(applied.deleted.iter().filter(|id| !next.document().contains(**id)));
        self.deleted_guids.extend(applied.deleted_guids.iter().filter(|(id, _)| !next.document().contains(**id)).map(|(id, g)| (*id, *g)));
        self.deleted_repeats.extend(applied.deleted_repeats.iter().filter(|(id, _)| !next.document().contains(**id)).map(|(id, r)| (*id, r.clone())));
        self.deleted_strokes.forget(&applied.deleted_guids);
        self.deleted_strokes.extend(applied.deleted_strokes);
        // Pruning walks the tombstone map: only pay it when this batch changed the deleted set
        // (a deletion, or a creation resurrecting a remembered id), never on ordinary edits.
        if !applied.deleted.is_empty() || changes.iter().any(|c| matches!(c, Change::Create { .. })) {
            self.forget_deleted();
        }
        for (entry, now) in entries {
            if now {
                self.removed.remove(&entry);
            } else {
                self.removed.insert(entry);
            }
        }
        self.state = next;
        self.seq += 1;
        self.delta_cache = None;
        self.lean_cache = None;
        Ok(())
    }

    /// Return the cached compressed delta snapshot for `self.seq`, building it once on cache miss.
    /// Snapshots larger than 16 MiB compressed (e.g. files with large embedded images) are still
    /// sent, but are not pinned in `self.delta_cache` so room memory stays bounded.
    fn cached_delta_snapshot(&mut self) -> Result<Vec<u8>, Error> {
        if let Some((seq, bytes)) = &self.delta_cache
            && *seq == self.seq
        {
            return Ok(bytes.clone());
        }
        let bytes = crate::delta_snapshot::encode_delta_snapshot(&self.state)?;
        if bytes.len() <= MAX_DELTA_CACHE_BYTES {
            self.delta_cache = Some((self.seq, bytes.clone()));
        }
        Ok(bytes)
    }

    /// The document without the bytes of its content-addressed images, and those images by key,
    /// size and length ([`CatchUp::Lean`]): as a delta snapshot when `delta` (cached like
    /// [`cached_delta_snapshot`](Self::cached_delta_snapshot), and as long as the document and
    /// the images left out of it fit a delta snapshot reader's ceiling together), else as a
    /// snapshot.
    fn lean_catch_up(&mut self, delta: bool) -> Result<CatchUp, Error> {
        use crate::delta_snapshot::{DEFAULT_MAX_MATERIALIZED_BYTES, encode_delta_snapshot_with_budget};
        // An image too big for one images message stays in the document: it couldn't be sent alone.
        let room = self.image_room();
        let left_out = |k: &String, img: &ImageData| ImageData::claims_content_hash(k) && image_message_bytes(k, img.byte_len()) <= room;
        let images: Vec<ImageRef> = self
            .state
            .document()
            .images
            .iter()
            .filter(|(k, img)| left_out(k, img))
            .map(|(k, img)| ImageRef { key: k.clone(), width: img.width, height: img.height, len: img.byte_len(), bytes: None })
            .collect();
        let mut lean = self.state.clone();
        lean.document_mut().images.retain(|k, img| !left_out(k, img));
        // The client counts the images against the ceiling its reader has for the delta snapshot
        // (as when the snapshot carries them): what they take, the snapshot may not.
        let left = DEFAULT_MAX_MATERIALIZED_BYTES.saturating_sub(crate::message::left_out_bytes(&images));
        let cached = self.lean_cache.as_ref().filter(|(seq, _)| *seq == self.seq).map(|(_, b)| b.clone());
        let base = match cached {
            Some(bytes) if delta => CatchUp::DeltaSnapshot(bytes),
            _ if delta => match encode_delta_snapshot_with_budget(&lean, left) {
                Ok(bytes) => {
                    // Small without the images left out; with big ones that stayed in, it is
                    // sent but not kept, like the whole document's.
                    if bytes.len() <= MAX_DELTA_CACHE_BYTES {
                        self.lean_cache = Some((self.seq, bytes.clone()));
                    }
                    CatchUp::DeltaSnapshot(bytes)
                }
                Err(_) => CatchUp::Snapshot(lean.snapshot()?),
            },
            _ => CatchUp::Snapshot(lean.snapshot()?),
        };
        Ok(CatchUp::Lean { base: Box::new(base), images })
    }

    /// How many bytes of images one [`ServerMsg::Images`] may carry: the message size limit, less
    /// room for the message's own fields and the keys it names as missing (at most
    /// [`MAX_IMAGES_PER_REQUEST`] content hashes of 64 characters, about a quarter of the margin).
    fn image_room(&self) -> usize {
        const MARGIN: usize = 256 << 10;
        self.limits.max_message_bytes.saturating_sub(MARGIN).max(1)
    }

    /// The answer to client `to`'s [`ClientMsg::Images`]: the bytes of the content-addressed
    /// images it asks for (at most [`MAX_IMAGES_PER_REQUEST`]), in as many messages as the message
    /// size limit takes, the last one `done`, with the keys the document doesn't hold (or can't
    /// read) as `missing`. A key that isn't a content hash names no image a lean welcome leaves
    /// out: it gets no answer, so whatever a client asks for, the answer stays within the limit.
    fn images_for(&self, to: u32, keys: Vec<String>) -> Vec<Outgoing> {
        let room = self.image_room();
        let mut outs = Vec::new();
        let (mut images, mut missing, mut size) = (Vec::new(), Vec::new(), 0usize);
        let mut seen = std::collections::HashSet::new();
        // Each key once: a repeated one would take another slot and send the bytes again.
        let keys = keys.into_iter().take(MAX_IMAGES_PER_REQUEST).filter(|k| ImageData::claims_content_hash(k) && seen.insert(k.clone()));
        for key in keys {
            let found = self.state.document().images.get(&key).and_then(|img| img.bytes().map(|b| (img.width, img.height, b)));
            // One too big for a message on its own isn't sent (a lean welcome keeps such images).
            let Some((width, height, bytes)) =
                found.filter(|(_, _, b)| image_message_bytes(&key, u64::try_from(b.len()).unwrap_or(u64::MAX)) <= room)
            else {
                missing.push(key);
                continue;
            };
            let n = image_message_bytes(&key, u64::try_from(bytes.len()).unwrap_or(u64::MAX));
            if !images.is_empty() && size.saturating_add(n) > room {
                outs.push(Outgoing::To(to, ServerMsg::Images { images: std::mem::take(&mut images), missing: Vec::new(), done: false }));
                size = 0;
            }
            size = size.saturating_add(n);
            images.push(ImageBytes { key, width, height, bytes });
        }
        outs.push(Outgoing::To(to, ServerMsg::Images { images, missing, done: true }));
        outs
    }

    /// The document-level entries (styles, variables, collections, comments) a batch adds or
    /// removes, each with whether it is there afterwards. A new one is refused when its id lies in
    /// the space of another client this session gave an id to, or in a space at or above
    /// [`NO_SESSION_SPACE`] (unless it was removed before: undo puts entries back); ids from
    /// before the session (space 0, earlier sessions, other files) are fine.
    fn check_entries(&self, from: u32, changes: &[Change], after: &Document) -> Result<Vec<(Entry, bool)>, Error> {
        let out = touched_entries(self.state.document(), changes, after);
        for (entry, now) in &out {
            if *now
                && !self.removed.contains(entry)
                && !self.entry_in_branch(entry)
                && let Some(space) = entry.id_space().filter(|s| *s != from && (self.issued.contains_key(s) || *s >= NO_SESSION_SPACE))
            {
                return Err(Error::Invalid(format!("new {} isn't in client {from}'s id space (it is client {space}'s)", entry.describe())));
            }
        }
        Ok(out)
    }

    /// The current values of what a refused batch touched, so a client can roll its optimistic
    /// copy back: nodes that don't exist are deleted, deleted subtrees come back whole, edited
    /// properties get their current values, document-level data likewise.
    fn fixes(&self, changes: &[Change]) -> Result<Vec<Change>, Error> {
        let doc = self.state.document();
        let mut props: BTreeMap<NodeId, BTreeSet<Prop>> = BTreeMap::new();
        let mut gone: BTreeSet<NodeId> = BTreeSet::new();
        let (mut asked, mut sent) = (BTreeSet::new(), BTreeSet::new());
        let mut out = Vec::new();
        for c in changes {
            match c {
                Change::Create { id, .. } => {
                    props.entry(*id).or_default().extend(Prop::FIELDS.iter().copied().chain([Prop::Parent, Prop::Position]));
                }
                Change::Set { id, prop, .. } => {
                    props.entry(*id).or_default().insert(*prop);
                }
                Change::Delete { id } => {
                    gone.insert(*id);
                }
                // The same target has the same fix: look each one up once, and send each fix once.
                other => {
                    if Target::of(other).is_some_and(|t| asked.insert(t))
                        && let Some(fix) = docprops::current(doc, other)?
                        && Target::of(&fix).is_some_and(|t| sent.insert(t))
                    {
                        out.push(fix);
                    }
                }
            }
        }
        let mut nodes = Vec::new();
        for (id, ps) in props {
            if !doc.contains(id) {
                nodes.push(Change::Delete { id });
                continue;
            }
            for p in ps {
                let t = Target::Node(id, p);
                nodes.extend(t.write(self.state.value(&t)?.as_ref()));
            }
        }
        // Each deleted node's subtree, pre-order, every node once: a restored node's whole subtree
        // went out with it, so the walk stops there (deleting a deep chain stays linear).
        let mut restored = BTreeSet::new();
        for id in gone {
            if !doc.contains(id) {
                nodes.push(Change::Delete { id });
                continue;
            }
            let mut stack = vec![id];
            while let Some(d) = stack.pop() {
                let Some(n) = doc.node(d) else { continue };
                if restored.insert(d) {
                    // A repair restoring a deleted subtree is authoritative: the layers come
                    // back with their tokens explicit (zero included), never re-derived.
                    nodes.push(create_change_restoring(n, self.state.key(d))?);
                    stack.extend(n.children.iter().rev());
                }
            }
        }
        nodes.extend(out);
        Ok(nodes)
    }

    /// The shared branches encoded relative to the server's current main state.
    fn wire_branches(&self) -> Vec<SharedBranch> {
        self.branches
            .iter()
            .filter_map(|b| {
                let base_diff = diff_restoring(&self.state, b.base.document()).ok()?.changes;
                let head_diff = diff_restoring(&b.base, b.head.document()).ok()?.changes;
                Some(SharedBranch {
                    id: b.id.clone(),
                    name: b.name.clone(),
                    time: b.time,
                    client: b.client,
                    status: b.status,
                    rev: b.rev,
                    base_diff,
                    head_diff,
                })
            })
            .collect()
    }

    /// Whether node `id` exists in any shared branch kept by this server.
    fn in_branch(&self, id: NodeId) -> bool {
        self.branches.iter().any(|b| b.head.document().contains(id) || b.base.document().contains(id))
    }

    /// Whether document-level entry `entry` exists in any shared branch kept by this server.
    fn entry_in_branch(&self, entry: &Entry) -> bool {
        self.branches.iter().any(|b| docprops::has(b.head.document(), entry) || docprops::has(b.base.document(), entry))
    }

    /// The shared branches encoded relative to the server's current main state, bounded to fit
    /// within [`Limits::max_message_bytes`] so a welcome never disconnects a joining client.
    fn wire_branches_within_limit(&self) -> Vec<SharedBranch> {
        let all = self.wire_branches();
        if crate::message::encode(&ServerMsg::Branches(all.clone())).is_ok_and(|b| b.len() <= self.limits.max_message_bytes) {
            return all;
        }
        let mut out = Vec::new();
        for b in all {
            out.push(b);
            if !crate::message::encode(&ServerMsg::Branches(out.clone())).is_ok_and(|enc| enc.len() <= self.limits.max_message_bytes) {
                out.pop();
                break;
            }
        }
        out
    }

    fn branches_fit_wire(&self, replace: Option<usize>, candidate: &BranchData) -> bool {
        let mut list: Vec<SharedBranch> = Vec::with_capacity(self.branches.len() + 1);
        for (i, b) in self.branches.iter().enumerate() {
            let item = if replace == Some(i) { candidate } else { b };
            let Some(wb) = self.wire_branch(item) else { return false };
            list.push(wb);
        }
        if replace.is_none() {
            let Some(wb) = self.wire_branch(candidate) else { return false };
            list.push(wb);
        }
        crate::message::encode(&ServerMsg::Branches(list)).is_ok_and(|enc| enc.len() <= self.limits.max_message_bytes)
    }

    fn wire_branch(&self, b: &BranchData) -> Option<SharedBranch> {
        let base_diff = diff_restoring(&self.state, b.base.document()).ok()?.changes;
        let head_diff = diff_restoring(&b.base, b.head.document()).ok()?.changes;
        Some(SharedBranch {
            id: b.id.clone(),
            name: b.name.clone(),
            time: b.time,
            client: b.client,
            status: b.status,
            rev: b.rev,
            base_diff,
            head_diff,
        })
    }

    fn branch_reject(&self, from: u32, id: &str, reason: impl Into<String>) -> Vec<Outgoing> {
        if !self.branches_capable.contains(&from) {
            return Vec::new();
        }
        vec![Outgoing::To(from, ServerMsg::Branch(Box::new(BranchEvent::Rejected { id: id.to_string(), reason: reason.into() })))]
    }

    fn broadcast_branch(&self, skip: Option<u32>, ev: BranchEvent) -> Vec<Outgoing> {
        self.branches_capable
            .iter()
            .copied()
            .filter(|id| Some(*id) != skip)
            .map(|id| Outgoing::To(id, readable(ServerMsg::Branch(Box::new(ev.clone())), self.reads(id))))
            .collect()
    }

    fn branch_request(&mut self, from: u32, req: BranchReq) -> Vec<Outgoing> {
        if let Some(access) = self.limited.get(&from) {
            let why = if *access == Access::View { VIEW_ONLY } else { COMMENT_ONLY };
            return self.branch_reject(from, req.id(), why);
        }
        match req {
            BranchReq::Create { id, name, time, base_seq: _, base_diff, head_diff } => {
                self.branch_create(from, NewBranch { id, name, time, base_diff, head_diff })
            }
            BranchReq::Edit { id, changes } => self.branch_edit(from, &id, &changes),
            BranchReq::UpdateFromMain { id, base_changes, head_changes } => self.branch_update_from_main(from, &id, &base_changes, &head_changes),
            BranchReq::SetState { id, status } => self.branch_set_state(from, &id, status),
        }
    }

    fn branch_node_ids_ok(&self, from: u32, changes: &[Change], existing: &[&Document], deleted: Option<&BTreeSet<NodeId>>) -> bool {
        changes.iter().all(|c| match c {
            Change::Create { id, .. } => {
                id.0 >> 32 == u64::from(from)
                    || self.state.document().contains(*id)
                    || self.deleted.contains(id)
                    || deleted.is_some_and(|d| d.contains(id))
                    || existing.iter().any(|d| d.contains(*id))
            }
            _ => true,
        })
    }

    fn branch_entries_ok(
        &self,
        from: u32,
        before: &Document,
        changes: &[Change],
        after: &Document,
        existing: &[&Document],
        removed: Option<&BTreeSet<Entry>>,
    ) -> Option<Vec<(Entry, bool)>> {
        let entries = touched_entries(before, changes, after);
        for (entry, now) in &entries {
            if *now
                && !self.removed.contains(entry)
                && !removed.is_some_and(|r| r.contains(entry))
                && !existing.iter().any(|d| docprops::has(d, entry))
                && entry.id_space().is_some_and(|s| s != from && (self.issued.contains_key(&s) || s >= NO_SESSION_SPACE))
            {
                return None;
            }
        }
        Some(entries)
    }

    /// Give tokenless restoration creations their tombstone tokens (see `deleted_guids` on the
    /// main session and on [`BranchData`]): the identity a deleted layer had is rejoined before
    /// the creation applies, so replicas keep it instead of deriving a new one. Creations that
    /// carry their token are untouched. Remember operation indexes rather
    /// than ids because a batch can create a layer more than once.
    fn inject_tombstone_guids(changes: &mut [Change], tombstones: &BTreeMap<NodeId, NodeGuid>) -> BTreeSet<usize> {
        let mut injected = BTreeSet::new();
        for (i, c) in changes.iter_mut().enumerate() {
            if let Change::Create { id, props, .. } = c
                && !props.iter().any(|(p, _)| *p == Prop::Guid)
                && let Some(g) = tombstones.get(id).copied()
                && let Ok(v) = Json::of(&g)
            {
                props.push((Prop::Guid, v));
                injected.insert(i);
            }
        }
        injected
    }

    /// Give an older client's restoration creations (which can't carry a repeat) the repeat the
    /// deleted group had (see `deleted_repeats` on the main session and on [`BranchData`]).
    fn inject_tombstone_repeats(changes: &mut [Change], tombstones: &BTreeMap<NodeId, Box<Repeat>>) {
        for c in changes.iter_mut() {
            if let Change::Create { id, props, .. } = c
                && let Some(r) = tombstones.get(id)
                && let Ok(v) = Json::of(&Some(r))
            {
                props.retain(|(p, _)| *p != Prop::Repeat);
                props.push((Prop::Repeat, v));
            }
        }
    }

    /// An older editor may send no vector change at all. Check the actual
    /// source against the common base, then each proposed destination.
    fn misses_stroke_changes(base: &Replica, source: &Replica, destinations: &[&Replica], reads_guid: bool) -> bool {
        source.document().nodes().any(|n| {
            let NodeKind::Vector { network } = &n.kind else { return false };
            // A plain replacement is invisible to peers missing both fields.
            // Compare by id as well when the previous generation carried ink.
            let guid = if reads_guid || network.has_segment_strokes() { n.guid } else { NodeGuid::ZERO };
            let path = StrokeTarget { id: n.id, guid, in_place: false, network: Some(network), captured: None };
            let matches = |other: &Replica| path.source(other).map_or_else(|| !network.has_segment_strokes(), |v| path.same_strokes(v));
            !matches(base) && destinations.iter().any(|d| !matches(d))
        })
    }

    /// Main can delete the source while a branch transfer is in flight.
    /// A tokenless transfer cannot prove it was a different generation.
    fn loses_from_main(&self, target: StrokeTarget<'_>) -> bool {
        if target.loses_from(&self.state) {
            return true;
        }
        let Some(&guid) = self.deleted_guids.get(&target.id) else { return false };
        if !target.same_generation(guid) {
            return false;
        }
        if let Some(network) = target.network {
            return !self.deleted_strokes.matches(target.id, network);
        }
        target.captured.is_some_and(|capture| !self.deleted_strokes.matches_capture(target.id, capture))
    }

    fn misses_update_from_main(
        &self,
        base: &Replica,
        next_base: &Replica,
        next_head: &Replica,
        base_tokens: &StrokeTokens,
        head_tokens: &StrokeTokens,
    ) -> bool {
        if Self::misses_stroke_changes(base, &self.state, &[next_base, next_head], base_tokens.reads_guid) {
            return true;
        }
        // A stroke-only change followed by deletion can leave no incoming
        // vector diff. Taking the deletion into the base still permits a
        // local resolution that keeps the branch's own head.
        self.deleted_guids.iter().any(|(&id, &guid)| {
            let source = StrokeTarget { id, guid: base_tokens.source_guid(id, guid), in_place: false, network: None, captured: None };
            let Some(before) = source.source(base) else { return false };
            let Some(after) = source.source(next_base) else { return false };
            let head = StrokeTarget { guid: head_tokens.source_guid(id, guid), ..source };
            let differs = |path| !self.deleted_strokes.matches(id, path);
            differs(before) && (differs(after) || head.source(next_head).is_some_and(differs))
        })
    }

    /// A named version can be in flight when its source is deleted. Even an
    /// empty diff can bring back the base's old paint for that generation.
    fn misses_deleted_strokes(branch: &BranchData, version: &Replica, tokens: &StrokeTokens) -> bool {
        if branch.head_deleted_guids.is_empty() {
            return false;
        }
        branch.head_deleted_guids.iter().any(|(&id, &guid)| {
            let deleted = StrokeTarget { id, guid: tokens.source_guid(id, guid), in_place: false, network: None, captured: None };
            deleted.source(version).is_some_and(|network| !branch.head_deleted_strokes.matches(id, network))
        })
    }

    fn apply_with_tokens(
        &self,
        from: u32,
        before: &Replica,
        changes: &[Change],
        injected: &BTreeSet<usize>,
        mode: Mode,
    ) -> Result<(Replica, Applied, StrokeTokens), Error> {
        let mut next = before.clone();
        let reads = self.reads(from);
        let mut changed = StrokeTokens { reads_guid: reads.node_guid, changes: BTreeMap::new() };
        if reads.segment_strokes {
            let applied = next.apply(changes, mode)?;
            return Ok((next, applied, changed));
        }
        let applied = next.apply_observed(changes, mode, |i| {
            match &changes[i] {
                // A creation starts a new lifetime. A successful token write
                // can also identify an existing vector, in either field order.
                Change::Create { id, props, .. } => {
                    let supplied = !injected.contains(&i) && props.iter().any(|(p, _)| *p == Prop::Guid);
                    changed.changes.insert(*id, if supplied { StrokeOrigin::Supplied } else { StrokeOrigin::TokenlessCreate });
                }
                Change::Set { id, prop: Prop::Guid, .. } => {
                    changed.changes.insert(*id, StrokeOrigin::Supplied);
                }
                Change::Set { id, prop: Prop::Kind, .. } => {
                    changed.changes.entry(*id).or_insert(StrokeOrigin::InPlace);
                }
                _ => {}
            }
        })?;
        Ok((next, applied, changed))
    }

    /// An older editor may send either a replacement or a creation when bringing
    /// a vector across documents. Refuse a lossy batch rather than guessing how
    /// to reattach edge settings after points have been reordered.
    fn loses_segment_strokes(
        before: &Replica,
        after: &Replica,
        tokens: &StrokeTokens,
        applied: &Applied,
        loses_source: impl Fn(StrokeTarget<'_>) -> bool,
    ) -> bool {
        tokens.changes.iter().any(|(&id, &origin)| {
            // A later deletion in this batch leaves the replacement only in
            // the undo record. An ignored change has no capture at all.
            let (guid, network) = match after.document().node(id) {
                Some(n) => {
                    let NodeKind::Vector { network } = &n.kind else { return false };
                    (n.guid, Some(network.as_ref()))
                }
                None => {
                    let Some(&guid) = applied.deleted_guids.get(&id) else { return false };
                    (guid, None)
                }
            };
            let captured = network.is_none().then_some(&applied.deleted_strokes);
            let target = StrokeTarget { id, guid: tokens.source_guid(id, guid), in_place: origin == StrokeOrigin::InPlace, network, captured };
            let unstyled = network.map_or_else(|| !applied.deleted_strokes.contains(id), |n| !n.has_segment_strokes());
            (unstyled && target.source(before).is_some_and(VectorNetwork::has_segment_strokes)) || loses_source(target)
        })
    }

    fn apply_branch(
        &self,
        from: u32,
        replica: &Replica,
        changes: &[Change],
        injected: &BTreeSet<usize>,
        loses_source: impl Fn(StrokeTarget<'_>) -> bool,
    ) -> Option<(Replica, Applied, StrokeTokens)> {
        for c in changes {
            if matches!(c, Change::Put { entry: Entry::Image(_), .. }) {
                let mut probe = replica.clone();
                probe.apply(std::slice::from_ref(c), Mode::Strict).ok()?;
            }
        }
        let (next, applied, tokens) = self.apply_with_tokens(from, replica, changes, injected, Mode::Lenient).ok()?;
        if Self::loses_segment_strokes(replica, &next, &tokens, &applied, loses_source) {
            return None;
        }
        next.check(&applied.touched).ok()?;
        (next.document().node_count() <= self.limits.max_nodes).then_some((next, applied, tokens))
    }

    fn branch_create(&mut self, from: u32, req: NewBranch) -> Vec<Outgoing> {
        let NewBranch { id, name, time, base_diff, head_diff } = req;
        if !valid_branch_id(&id) {
            return self.branch_reject(from, &id, "invalid branch id");
        }
        if self.branches.len() >= MAX_SHARED_BRANCHES {
            return self.branch_reject(from, &id, format!("the session has the most shared branches it can keep ({MAX_SHARED_BRANCHES})"));
        }
        if self.branches.iter().any(|b| b.id == id) {
            return self.branch_reject(from, &id, "a shared branch with that id already exists");
        }
        if base_diff.len() > self.limits.max_changes || head_diff.len() > self.limits.max_changes {
            return self.branch_reject(from, &id, "too many changes in one branch request");
        }
        if !self.branch_node_ids_ok(from, &base_diff, &[], None) {
            return self.branch_reject(from, &id, "branch base uses a node id outside your id space");
        }
        let name = clean_branch_name(&name);
        if name.is_empty() {
            return self.branch_reject(from, &id, "branch name can't be empty");
        }
        let from_main = |target: StrokeTarget<'_>| self.loses_from_main(target);
        let Some((base, base_applied, _)) = self.apply_branch(from, &self.state, &base_diff, &BTreeSet::new(), from_main) else {
            return self.branch_reject(from, &id, "branch base couldn't be applied");
        };
        if self.branch_entries_ok(from, self.state.document(), &base_diff, base.document(), &[], None).is_none()
            || !self.branch_node_ids_ok(from, &head_diff, &[base.document()], None)
        {
            return self.branch_reject(from, &id, "branch uses an id outside your id space");
        }
        let Some((head, head_applied, _)) = self.apply_branch(from, &base, &head_diff, &BTreeSet::new(), from_main) else {
            return self.branch_reject(from, &id, "branch edits couldn't be applied");
        };
        if self.branch_entries_ok(from, base.document(), &head_diff, head.document(), &[self.state.document()], None).is_none() {
            return self.branch_reject(from, &id, "branch uses an entry id outside your id space");
        }
        let mut candidate = BranchData {
            id: id.clone(),
            name: name.clone(),
            time,
            client: from,
            status: BranchStatus::Active,
            rev: 0,
            base,
            base_rev: 0,
            head,
            // Deleted ids from both diffs start the tombstone set (a base layer the head diff
            // deletes included): starting empty would let the next unrelated edit's prune drop
            // its captured token before any restoration could rejoin it.
            head_deleted_repeats: head_applied.deleted_repeats,
            deleted: base_applied.deleted.into_iter().chain(head_applied.deleted).collect(),
            head_deleted_guids: head_applied.deleted_guids,
            base_deleted_guids: base_applied.deleted_guids,
            base_deleted_strokes: base_applied.deleted_strokes,
            head_deleted_strokes: head_applied.deleted_strokes,
            removed: BTreeSet::new(),
            versions: Vec::new(),
        };
        candidate.prune_deleted();
        if !self.branches_fit_wire(None, &candidate) {
            return self.branch_reject(from, &id, "shared branches would exceed the session's message size limit");
        }
        let Some(wb) = self.wire_branch(&candidate) else {
            return self.branch_reject(from, &id, "branch couldn't be encoded");
        };
        let journal_base_guids = candidate.base_deleted_guids.clone();
        let journal_head_guids = candidate.head_deleted_guids.clone();
        self.branches.push(candidate);
        let mut creation = wb.clone();
        if !journal_base_guids.is_empty() || !journal_head_guids.is_empty() {
            creation.base_diff = base_diff;
            creation.head_diff = head_diff;
        }
        self.note(Journal::BranchCreate(creation));
        if !journal_base_guids.is_empty() || !journal_head_guids.is_empty() {
            self.note(Journal::BranchCreateDeletedGuids {
                id: id.clone(),
                base_deleted_guids: journal_base_guids,
                head_deleted_guids: journal_head_guids,
            });
        }
        self.broadcast_branch(None, BranchEvent::Created { author: from, branch: wb })
    }

    fn branch_edit(&mut self, from: u32, id: &str, changes: &[Change]) -> Vec<Outgoing> {
        if changes.is_empty() || changes.len() > self.limits.max_changes {
            return self.branch_reject(from, id, "invalid branch edit size");
        }
        let Some(bi) = self.branches.iter().position(|b| b.id == id && b.status == BranchStatus::Active) else {
            return self.branch_reject(from, id, "the branch isn't active");
        };
        let branch = &self.branches[bi];
        // A version in the branch's history may bring back what was deleted since (a restore).
        let versions = branch.versions.iter().map(|v| v.doc.document());
        let existing: Vec<&Document> = [branch.head.document(), branch.base.document()].into_iter().chain(versions.clone()).collect();
        if !self.branch_node_ids_ok(from, changes, &existing, Some(&branch.deleted)) {
            return self.branch_reject(from, id, "branch edit uses a node id outside your id space");
        }
        // As on the main path: a restoration that arrives without its token (a legacy peer's
        // undo) is given the branch tombstone's token before it applies, so the head, the
        // broadcast and the journal all keep the deleted layer's identity; relays to peers
        // that can't decode the property strip it again (broadcast_branch filters per peer).
        let mut changes = changes.to_vec();
        let injected = Self::inject_tombstone_guids(&mut changes, &branch.head_deleted_guids);
        if !self.reads(from).repeat {
            Self::inject_tombstone_repeats(&mut changes, &branch.head_deleted_repeats);
        }
        if !self.reads(from).segment_strokes
            && let Err(e) = branch.head_deleted_strokes.restore(&branch.head, &mut changes, Mode::Lenient)
        {
            return self.branch_reject(from, id, e.to_string());
        }
        // Local edits use the branch's own layers and Undo records, even
        // when main paints the same path differently.
        let source = |target: StrokeTarget<'_>| {
            let local = target.local_to(&branch.head) || branch.head_deleted_guids.get(&target.id).is_some_and(|&g| target.same_generation(g));
            target.conflicts_with_history(branch) || (!local && self.loses_from_main(target))
        };
        let Some((next, captured, _)) = self.apply_branch(from, &branch.head, &changes, &injected, source) else {
            return self.branch_reject(from, id, "branch edit couldn't be applied");
        };
        let existing: Vec<&Document> = [self.state.document(), branch.base.document()].into_iter().chain(versions).collect();
        let Some(entries) = self.branch_entries_ok(from, branch.head.document(), &changes, next.document(), &existing, Some(&branch.removed)) else {
            return self.branch_reject(from, id, "branch edit uses an entry id outside your id space");
        };
        // The committed edit's diff is what broadcasts: serialize it restoring-style
        // (explicit tokens, zero included) like snapshots, so a tokenless layer in the head keeps
        // its identity on every peer and on replay instead of deriving a fresh one there.
        let Ok(applied) = diff_restoring(&branch.head, next.document()) else {
            return self.branch_reject(from, id, "branch edit couldn't be diffed");
        };
        let mut candidate = branch.clone();
        candidate.head = next;
        // The journal delta is the apply's own capture, before the candidate takes it: the
        // canonical diff below cannot represent every deletion this edit made.
        let journal_guids = captured.deleted_guids.clone();
        candidate.remember_head(captured);
        candidate.prune_deleted();
        for (entry, now) in entries {
            if now {
                candidate.removed.remove(&entry);
            } else {
                candidate.removed.insert(entry);
            }
        }
        // An edit whose document diff is empty can still commit: creating and deleting a
        // layer in one batch leaves the head unchanged but a new tombstone behind, which
        // another editor's restoration depends on. Only an edit that changes neither the
        // document nor the tombstones is a no-op (echoed so pending queues drain cleanly,
        // without a revision or journal entry).
        let tombstones_changed = candidate.deleted != branch.deleted
            || candidate.head_deleted_guids != branch.head_deleted_guids
            || candidate.base_deleted_guids != branch.base_deleted_guids
            || candidate.head_deleted_repeats != branch.head_deleted_repeats
            || candidate.head_deleted_strokes != branch.head_deleted_strokes;
        if applied.changes.is_empty() && !tombstones_changed {
            return vec![Outgoing::To(
                from,
                ServerMsg::Branch(Box::new(BranchEvent::Edited { id: id.to_string(), author: from, rev: branch.rev, changes: Vec::new() })),
            )];
        }
        candidate.rev = branch.rev.saturating_add(1);
        if !self.branches_fit_wire(Some(bi), &candidate) {
            return self.branch_reject(from, id, "shared branches would exceed the session's message size limit");
        }
        let rev = candidate.rev;
        if let Some(b) = self.branches.get_mut(bi) {
            *b = candidate;
        }
        let changes = if journal_guids.is_empty() { applied.changes.clone() } else { changes };
        self.note(Journal::BranchEdit { id: id.to_string(), rev, changes, deleted_guids: journal_guids });
        self.broadcast_branch(None, BranchEvent::Edited { id: id.to_string(), author: from, rev, changes: applied.changes })
    }

    fn branch_update_from_main(&mut self, from: u32, id: &str, base_changes: &[Change], head_changes: &[Change]) -> Vec<Outgoing> {
        if base_changes.len() > self.limits.max_changes || head_changes.len() > self.limits.max_changes {
            return self.branch_reject(from, id, "too many changes in branch update");
        }
        let Some(bi) = self.branches.iter().position(|b| b.id == id && b.status == BranchStatus::Active) else {
            return self.branch_reject(from, id, "the branch isn't active");
        };
        let branch = &self.branches[bi];
        if !self.branch_node_ids_ok(from, base_changes, &[branch.base.document(), branch.head.document()], Some(&branch.deleted))
            || !self.branch_node_ids_ok(from, head_changes, &[branch.base.document(), branch.head.document()], Some(&branch.deleted))
        {
            return self.branch_reject(from, id, "branch update uses a node id outside your id space");
        }
        // As in `branch_edit`: a merge that resurrects a branch-deleted layer (conflict picked
        // from main) arrives tokenless from an ordinary diff (a zero token is omitted there) —
        // rejoin its tombstone token before applying, each side from its own map: the same id
        // can carry the base layer's token and the head replacement's, and neither may stand
        // in for the other side's restoration.
        let mut base_changes = base_changes.to_vec();
        let mut head_changes = head_changes.to_vec();
        let base_injected = Self::inject_tombstone_guids(&mut base_changes, &branch.base_deleted_guids);
        let head_injected = Self::inject_tombstone_guids(&mut head_changes, &branch.head_deleted_guids);
        if !self.reads(from).repeat {
            Self::inject_tombstone_repeats(&mut head_changes, &branch.head_deleted_repeats);
        }
        if !self.reads(from).segment_strokes
            && let Err(e) = branch
                .base_deleted_strokes
                .restore(&branch.base, &mut base_changes, Mode::Lenient)
                .and_then(|()| branch.head_deleted_strokes.restore(&branch.head, &mut head_changes, Mode::Lenient))
        {
            return self.branch_reject(from, id, e.to_string());
        }
        let from_main = |target: StrokeTarget<'_>| self.loses_from_main(target);
        let Some((next_base, base_applied, base_tokens)) = self.apply_branch(from, &branch.base, &base_changes, &base_injected, from_main) else {
            return self.branch_reject(from, id, "branch base update couldn't be applied");
        };
        let Some((next_head, head_applied, head_tokens)) = self.apply_branch(from, &branch.head, &head_changes, &head_injected, from_main) else {
            return self.branch_reject(from, id, "branch head update couldn't be applied");
        };
        if !self.reads(from).segment_strokes && self.misses_update_from_main(&branch.base, &next_base, &next_head, &base_tokens, &head_tokens) {
            return self.branch_reject(from, id, "Update FigCraft and reconnect to sync a branch with per-segment strokes.");
        }
        if self
            .branch_entries_ok(
                from,
                branch.base.document(),
                &base_changes,
                next_base.document(),
                &[self.state.document(), branch.head.document()],
                Some(&branch.removed),
            )
            .is_none()
        {
            return self.branch_reject(from, id, "branch base update uses an entry id outside your id space");
        }
        let Some(entries) = self.branch_entries_ok(
            from,
            branch.head.document(),
            &head_changes,
            next_head.document(),
            &[self.state.document(), branch.base.document(), next_base.document()],
            Some(&branch.removed),
        ) else {
            return self.branch_reject(from, id, "branch head update uses an entry id outside your id space");
        };
        let Ok(bd) = diff_restoring(&branch.base, next_base.document()) else {
            return self.branch_reject(from, id, "branch base update couldn't be diffed");
        };
        let Ok(hd) = diff_restoring(&branch.head, next_head.document()) else {
            return self.branch_reject(from, id, "branch head update couldn't be diffed");
        };
        let mut candidate = branch.clone();
        candidate.base = next_base;
        candidate.head = next_head;
        candidate.rev = branch.rev.saturating_add(1);
        candidate.base_rev = candidate.rev;
        // Every version still goes out in a message of its own from the new base: a history is
        // sent whole, never cut short.
        if !candidate.versions.iter().all(|v| wire_version(&candidate, v).is_some_and(|w| self.version_fits(&candidate, &w))) {
            return self.branch_reject(from, id, "a version in the branch's history would exceed the session's message size limit");
        }
        let Applied { deleted: base_deleted, deleted_guids: base_guids, deleted_strokes: base_strokes, .. } = base_applied;
        candidate.base_deleted_strokes.forget(&base_guids);
        candidate.base_deleted_strokes.extend(base_strokes);
        candidate.deleted.extend(base_deleted);
        let journal_base_guids = base_guids.clone();
        let journal_head_guids = head_applied.deleted_guids.clone();
        candidate.base_deleted_guids.extend(base_guids);
        candidate.remember_head(head_applied);
        candidate.prune_deleted();
        for (entry, now) in entries {
            if now {
                candidate.removed.remove(&entry);
            } else {
                candidate.removed.insert(entry);
            }
        }
        if !self.branches_fit_wire(Some(bi), &candidate) {
            return self.branch_reject(from, id, "shared branches would exceed the session's message size limit");
        }
        let rev = candidate.rev;
        if let Some(b) = self.branches.get_mut(bi) {
            *b = candidate;
        }
        self.note(Journal::BranchUpdateFromMain {
            id: id.to_string(),
            rev,
            base_changes: if journal_base_guids.is_empty() { bd.changes.clone() } else { base_changes },
            head_changes: if journal_head_guids.is_empty() { hd.changes.clone() } else { head_changes },
            base_deleted_guids: journal_base_guids,
            head_deleted_guids: journal_head_guids,
        });
        self.broadcast_branch(
            None,
            BranchEvent::UpdatedFromMain { id: id.to_string(), author: from, rev, base_changes: bd.changes, head_changes: hd.changes },
        )
    }

    fn branch_set_state(&mut self, from: u32, id: &str, status: BranchStatus) -> Vec<Outgoing> {
        if status == BranchStatus::Active {
            return self.branch_reject(from, id, "can't reopen a merged or archived branch");
        }
        let reads = self.reads(from);
        let legacy_merge = status == BranchStatus::Merged && !reads.segment_strokes;
        let Some(b) = self.branches.iter_mut().find(|b| b.id == id && b.status == BranchStatus::Active) else {
            return self.branch_reject(from, id, "the branch isn't active");
        };
        if legacy_merge && Self::misses_stroke_changes(&b.base, &b.head, &[&self.state], reads.node_guid) {
            // The sender already marked the branch merged. A rejection
            // alone rolls back its edits but leaves that local status set.
            let current = BranchEvent::State { id: id.into(), author: from, rev: b.rev, status: b.status };
            let mut out = self.branch_reject(from, id, "Update FigCraft to merge a branch with per-segment strokes.");
            if !out.is_empty() {
                out.push(Outgoing::To(from, ServerMsg::Branch(Box::new(current))));
            }
            return out;
        }
        b.status = status;
        b.rev = b.rev.saturating_add(1);
        let rev = b.rev;
        self.note(Journal::BranchState { id: id.to_string(), rev, status });
        self.broadcast_branch(None, BranchEvent::State { id: id.to_string(), author: from, rev, status })
    }

    /// The bytes a history message of branch `b` has for its versions: the limit less an empty
    /// part, its base revision at its widest and the most its lists' length prefixes can grow, so
    /// the room never shrinks after a version was let in.
    fn version_room(&self, b: &BranchData) -> usize {
        let empty = BranchVersionEvent::History { branch: b.id.clone(), base_rev: u64::MAX, versions: Vec::new(), withheld: Vec::new(), done: true };
        let empty = crate::message::encode(&ServerMsg::BranchVersion(Box::new(empty))).map_or(usize::MAX, |e| e.len());
        self.limits.max_message_bytes.saturating_sub(empty.saturating_add(2 * LIST_PREFIX))
    }

    /// Whether version `v` of branch `b` goes out in a history message: the one rule saves,
    /// renames, updates from main and [`history_messages`](Self::history_messages) share.
    fn version_fits(&self, b: &BranchData, v: &SharedVersion) -> bool {
        encoded_len(v) <= self.version_room(b)
    }

    /// Branch `b`'s whole history for a joining client, in as many messages as it takes to stay
    /// within the message size limit (at least one, the last `done`). Saves, renames and updates
    /// from main keep every version within [`version_fits`](Self::version_fits); one that isn't
    /// (the limit was lowered since) goes by name only, `withheld`, never left out.
    fn history_messages(&self, b: &BranchData) -> Vec<BranchVersionEvent> {
        let chunk = |versions: Vec<SharedVersion>, withheld: Vec<String>, done: bool| BranchVersionEvent::History {
            branch: b.id.clone(),
            base_rev: b.base_rev,
            versions,
            withheld,
            done,
        };
        let room = self.version_room(b);
        let mut out = Vec::new();
        let (mut versions, mut withheld, mut used) = (Vec::new(), Vec::new(), 0usize);
        for data in &b.versions {
            let (v, held, n) = match wire_version(b, data) {
                Some(v) if encoded_len(&v) <= room => {
                    let n = encoded_len(&v);
                    (v, None, n)
                }
                _ => {
                    let v = name_only(data, room);
                    let n = encoded_len(&v).saturating_add(encoded_len(&v.id));
                    (v, Some(data.id.clone()), n)
                }
            };
            if used.saturating_add(n) > room && !versions.is_empty() {
                out.push(chunk(std::mem::take(&mut versions), std::mem::take(&mut withheld), false));
                used = 0;
            }
            used = used.saturating_add(n);
            versions.push(v);
            withheld.extend(held);
        }
        out.push(chunk(versions, withheld, true));
        out
    }

    fn version_reject(&self, from: u32, branch: &str, id: &str, reason: impl Into<String>) -> Vec<Outgoing> {
        self.version_refuse(from, branch, id, reason, false)
    }

    fn version_refuse(&self, from: u32, branch: &str, id: &str, reason: impl Into<String>, retry: bool) -> Vec<Outgoing> {
        if !self.branch_versions_capable.contains(&from) {
            return Vec::new();
        }
        let ev = BranchVersionEvent::Rejected { branch: branch.to_string(), id: id.to_string(), reason: reason.into(), retry };
        vec![Outgoing::To(from, ServerMsg::BranchVersion(Box::new(ev)))]
    }

    fn broadcast_version(&self, ev: BranchVersionEvent) -> Vec<Outgoing> {
        self.branch_versions_capable
            .iter()
            .map(|id| Outgoing::To(*id, readable(ServerMsg::BranchVersion(Box::new(ev.clone())), self.reads(*id))))
            .collect()
    }

    fn branch_version_request(&mut self, from: u32, req: BranchVersionReq) -> Vec<Outgoing> {
        let (branch, id) = (req.branch().to_string(), req.version().to_string());
        if let Some(access) = self.limited.get(&from) {
            let why = if *access == Access::View { VIEW_ONLY } else { COMMENT_ONLY };
            return self.version_reject(from, &branch, &id, why);
        }
        let Some(bi) = self.branches.iter().position(|b| b.id == branch) else {
            return self.version_reject(from, &branch, &id, "no such shared branch");
        };
        match req {
            BranchVersionReq::Save { base_rev, version, .. } => self.version_save(from, bi, base_rev, version),
            BranchVersionReq::Rename { name, description, .. } => {
                let name = clean_version_text(&name, MAX_SHARED_VERSION_NAME, false);
                if name.is_empty() {
                    return self.version_reject(from, &branch, &id, "a version name can't be empty");
                }
                let description = clean_version_text(&description, MAX_SHARED_VERSION_DESCRIPTION, true);
                let Some(b) = self.branches.get(bi) else { return Vec::new() };
                let Some(mut renamed) = b.versions.iter().find(|v| v.id == id).cloned() else {
                    return self.version_reject(from, &branch, &id, "no such version in the branch's history");
                };
                (renamed.name, renamed.description) = (name.clone(), description.clone());
                // A longer name or description mustn't push the version out of the history sent to
                // whoever joins next.
                if !wire_version(b, &renamed).is_some_and(|w| self.version_fits(b, &w)) {
                    return self.version_reject(from, &branch, &id, "the version would exceed the session's message size limit");
                }
                let Some(v) = self.branches.get_mut(bi).and_then(|b| b.versions.iter_mut().find(|v| v.id == id)) else {
                    return self.version_reject(from, &branch, &id, "no such version in the branch's history");
                };
                v.name = name.clone();
                v.description = description.clone();
                v.auto = false;
                self.note(Journal::BranchVersionRename {
                    branch: branch.clone(),
                    id: id.clone(),
                    name: name.clone(),
                    description: description.clone(),
                });
                self.broadcast_version(BranchVersionEvent::Renamed { branch, author: from, id, name, description })
            }
            BranchVersionReq::Delete { .. } => {
                let Some(b) = self.branches.get_mut(bi).filter(|b| b.versions.iter().any(|v| v.id == id)) else {
                    return self.version_reject(from, &branch, &id, "no such version in the branch's history");
                };
                b.versions.retain(|v| v.id != id);
                self.note(Journal::BranchVersionDelete { branch: branch.clone(), id: id.clone() });
                self.broadcast_version(BranchVersionEvent::Deleted { branch, author: from, id })
            }
        }
    }

    /// Keep version `v` at the end of branch `bi`'s history. It may hold only what the branch, its
    /// base, main or another version has, or what is new in its sender's id space (restoring it is
    /// a branch edit, checked the same way).
    fn version_save(&mut self, from: u32, bi: usize, base_rev: u64, v: SharedVersion) -> Vec<Outgoing> {
        let Some(b) = self.branches.get(bi) else { return Vec::new() };
        let reject = |why: &str| self.version_reject(from, &b.id, &v.id, why);
        // Diffed from another base, the version would take that base's values for what it left
        // out: the sender makes it again from the base it hears of next.
        if base_rev != b.base_rev {
            return self.version_refuse(from, &b.id, &v.id, "the branch was updated from main meanwhile", true);
        }
        if !valid_branch_id(&v.id) {
            return reject("invalid version id");
        }
        if b.versions.iter().any(|o| o.id == v.id) {
            return reject("a version with that id already exists");
        }
        if b.versions.len() >= MAX_SHARED_VERSIONS {
            return reject(&format!("the branch's history is full ({MAX_SHARED_VERSIONS} versions)"));
        }
        if v.diff.len() > self.limits.max_changes {
            return reject("too many changes in one version");
        }
        let name = clean_version_text(&v.name, MAX_SHARED_VERSION_NAME, false);
        if name.is_empty() {
            return reject("a version name can't be empty");
        }
        let existing: Vec<&Document> =
            [b.head.document(), b.base.document(), self.state.document()].into_iter().chain(b.versions.iter().map(|o| o.doc.document())).collect();
        if !self.branch_node_ids_ok(from, &v.diff, &existing, Some(&b.deleted)) {
            return reject("the version uses a node id outside your id space");
        }
        let source = |target: StrokeTarget<'_>| target.conflicts_with_history(b) || (!target.local_to(&b.base) && self.loses_from_main(target));
        let Some((doc, _, tokens)) = self.apply_branch(from, &b.base, &v.diff, &BTreeSet::new(), source) else {
            return reject("the version couldn't be applied");
        };
        // A checkpoint is a diff from the base. The head can be the only
        // copy of a styled vector, even when the diff itself is empty.
        if !self.reads(from).segment_strokes
            && (Self::misses_stroke_changes(&b.base, &b.head, &[&doc], tokens.reads_guid) || Self::misses_deleted_strokes(b, &doc, &tokens))
        {
            return reject("Update FigCraft to save a version with per-segment strokes.");
        }
        if self.branch_entries_ok(from, b.base.document(), &v.diff, doc.document(), &existing, Some(&b.removed)).is_none() {
            return reject("the version uses an entry id outside your id space");
        }
        let description = clean_version_text(&v.description, MAX_SHARED_VERSION_DESCRIPTION, true);
        let data = VersionData { id: v.id.clone(), name, description, time: v.time, auto: v.auto, doc };
        // What every client and the journal get is what the server holds.
        let Some(wire) = wire_version(b, &data) else {
            return reject("the version couldn't be encoded");
        };
        if !self.version_fits(b, &wire) {
            return reject("the version would exceed the session's message size limit");
        }
        let branch = b.id.clone();
        if let Some(b) = self.branches.get_mut(bi) {
            b.versions.push(data);
        }
        self.note(Journal::BranchVersionSave { branch: branch.clone(), version: wire.clone() });
        self.broadcast_version(BranchVersionEvent::Saved { branch, author: from, version: wire })
    }
}

/// Document-level entries (styles, variables, collections, comments) that `changes` added or
/// removed between `before` and `after`, each paired with whether it exists in `after`.
fn touched_entries(before: &Document, changes: &[Change], after: &Document) -> Vec<(Entry, bool)> {
    let mut touched: BTreeSet<Entry> = BTreeSet::new();
    let mut listed: BTreeMap<Family, (BTreeSet<Entry>, BTreeSet<Entry>)> = BTreeMap::new();
    for c in changes {
        match c {
            Change::Put { entry, .. } | Change::Remove { entry } if entry.id_space().is_some() => {
                touched.insert(entry.clone());
            }
            // A whole list replaced (the fallback for lists whose ids aren't unique).
            Change::SetDoc { prop, .. } => {
                if let Some(Ok(family)) = prop.list() {
                    let (b, a) = (docprops::entries(before, family), docprops::entries(after, family));
                    touched.extend(b.iter().chain(&a).cloned());
                    // Looked up in sets below: a linear search per entry would be quadratic.
                    listed.entry(family).or_insert_with(|| (b.into_iter().collect(), a.into_iter().collect()));
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for entry in touched {
        let (was, now) = match entry.family().and_then(|f| listed.get(&f)) {
            Some((b, a)) => (b.contains(&entry), a.contains(&entry)),
            None => (docprops::has(before, &entry), docprops::has(after, &entry)),
        };
        if was != now {
            out.push((entry, now));
        }
    }
    out
}

struct NewBranch {
    id: String,
    name: String,
    time: u64,
    base_diff: Vec<Change>,
    head_diff: Vec<Change>,
}

fn valid_branch_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// What an image of `len` bytes under `key` takes in a [`ServerMsg::Images`].
fn image_message_bytes(key: &str, len: u64) -> usize {
    usize::try_from(len).unwrap_or(usize::MAX).saturating_add(key.len()).saturating_add(16)
}

fn clean_branch_name(name: &str) -> String {
    name.trim().chars().filter(|c| !c.is_control()).take(256).collect()
}

fn branch_from_wire(main: &Replica, wb: SharedBranch, infer_tombstones: bool) -> Result<BranchData, Error> {
    let mut base = main.clone();
    let base_applied = base.apply(&wb.base_diff, Mode::Lenient)?;
    let mut head = base.clone();
    let head_applied = head.apply(&wb.head_diff, Mode::Lenient)?;
    // Inference is only for legacy snapshots (and journal replay, whose following delta entry
    // overrides it): the wire diffs are restoring-style (explicit tokens), so replay observes
    // the same deletions it would live, each side in its own map. Current snapshots record
    // their tombstones separately, and those are authoritative — a base_diff deletion can be
    // main having gained a layer after the branch was made, which the branch never deleted.
    let head_deleted_repeats = if infer_tombstones { head_applied.deleted_repeats } else { BTreeMap::new() };
    let (deleted, base_deleted_guids, head_deleted_guids) = if infer_tombstones {
        let mut deleted: BTreeSet<NodeId> = base_applied.deleted.iter().copied().collect();
        deleted.extend(head_applied.deleted.iter().copied());
        let mut base_deleted_guids: BTreeMap<NodeId, NodeGuid> = BTreeMap::new();
        base_deleted_guids.extend(base_applied.deleted_guids.iter().map(|(id, g)| (*id, *g)));
        base_deleted_guids.retain(|id, _| deleted.contains(id));
        let mut head_deleted_guids: BTreeMap<NodeId, NodeGuid> = BTreeMap::new();
        head_deleted_guids.extend(head_applied.deleted_guids.iter().map(|(id, g)| (*id, *g)));
        head_deleted_guids.retain(|id, _| deleted.contains(id));
        (deleted, base_deleted_guids, head_deleted_guids)
    } else {
        (BTreeSet::new(), BTreeMap::new(), BTreeMap::new())
    };
    let mut branch = BranchData {
        id: wb.id,
        name: wb.name,
        time: wb.time,
        client: wb.client,
        status: wb.status,
        rev: wb.rev,
        base,
        base_rev: wb.rev,
        head,
        deleted,
        head_deleted_guids,
        base_deleted_guids,
        head_deleted_repeats,
        base_deleted_strokes: if infer_tombstones { base_applied.deleted_strokes } else { DeletedStrokes::default() },
        head_deleted_strokes: if infer_tombstones { head_applied.deleted_strokes } else { DeletedStrokes::default() },
        removed: BTreeSet::new(),
        versions: Vec::new(),
    };
    branch.prune_deleted();
    Ok(branch)
}

/// A branch's history as sent and saved: each version as the diff from the branch's base (a
/// version whose diff can't be made is left out).
fn wire_versions(b: &BranchData) -> Vec<SharedVersion> {
    b.versions.iter().filter_map(|v| wire_version(b, v)).collect()
}

fn wire_version(b: &BranchData, v: &VersionData) -> Option<SharedVersion> {
    Some(SharedVersion {
        id: v.id.clone(),
        name: v.name.clone(),
        description: v.description.clone(),
        time: v.time,
        auto: v.auto,
        diff: diff_restoring(&b.base, v.doc.document()).ok()?.changes,
    })
}

/// Version `v` by name only (a withheld version in a history message): no diff or description,
/// and its name cut short so that it and its id in `withheld` take no more than `room` bytes.
fn name_only(v: &VersionData, room: usize) -> SharedVersion {
    let mut out = SharedVersion { id: v.id.clone(), name: String::new(), description: String::new(), time: v.time, auto: v.auto, diff: Vec::new() };
    let fixed = encoded_len(&out).saturating_add(encoded_len(&out.id)).saturating_add(LIST_PREFIX);
    let budget = room.saturating_sub(fixed);
    let mut end = v.name.len().min(budget);
    while !v.name.is_char_boundary(end) {
        end -= 1;
    }
    out.name = v.name[..end].to_string();
    out
}

/// The most a list's length prefix can grow as items go in (a varint of a `usize`).
const LIST_PREFIX: usize = 10;

/// The bytes `v` takes in a message.
fn encoded_len<T: Serialize>(v: &T) -> usize {
    crate::message::encode(v).map_or(usize::MAX, |e| e.len())
}

fn clean_version_text(text: &str, max: usize, lines: bool) -> String {
    text.trim().chars().filter(|c| !c.is_control() || (lines && *c == '\n')).take(max).collect()
}

/// A fresh session identity: random per server (std's hasher keys are seeded from the OS).
fn new_session_id() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    let mut h = std::collections::hash_map::RandomState::new().build_hasher();
    h.write_u8(0);
    h.finish()
}

/// Why a batch was refused, for the person who made it.
fn reason(e: &Error) -> String {
    match e {
        Error::Unknown(_) => "a layer it changes was deleted by someone else".into(),
        e => e.to_string(),
    }
}

/// About how many bytes `changes` take in memory: their values' text and a little per change.
pub fn weight(changes: &[Change]) -> usize {
    fn json(v: &serde_json::Value) -> usize {
        match v {
            serde_json::Value::String(s) => s.len() + 2,
            serde_json::Value::Array(a) => a.iter().map(json).fold(2, usize::saturating_add),
            serde_json::Value::Object(o) => o.iter().map(|(k, v)| k.len() + 3 + json(v)).fold(2, usize::saturating_add),
            _ => 8,
        }
    }
    changes
        .iter()
        .map(|c| match c {
            Change::Create { kind, position, props, .. } => {
                props.iter().map(|(_, v)| 16 + json(&v.0)).fold(64 + json(&kind.0) + position.len(), usize::saturating_add)
            }
            Change::Set { value, .. } | Change::SetDoc { value, .. } => 32 + json(&value.0),
            Change::Put { value, .. } => 64 + json(&value.0),
            Change::Delete { .. } => 16,
            Change::Remove { .. } => 64,
        })
        .fold(0, usize::saturating_add)
}

/// `msg` as a peer that reads only `reads` of the newer document properties can decode: the
/// changes a shared branch or branch version message carries leave out the others' edits.
fn readable(mut msg: ServerMsg, reads: Reads) -> ServerMsg {
    if reads == Reads::ALL {
        return msg;
    }
    let keep = |v: &mut Vec<Change>| *v = reads.keep(std::mem::take(v));
    let shared = |b: &mut SharedBranch| {
        keep(&mut b.base_diff);
        keep(&mut b.head_diff);
    };
    match &mut msg {
        ServerMsg::Branches(list) => list.iter_mut().for_each(shared),
        ServerMsg::Branch(ev) => match ev.as_mut() {
            BranchEvent::Created { branch, .. } => shared(branch),
            BranchEvent::Edited { changes, .. } => keep(changes),
            BranchEvent::UpdatedFromMain { base_changes, head_changes, .. } => {
                keep(base_changes);
                keep(head_changes);
            }
            BranchEvent::State { .. } | BranchEvent::Rejected { .. } => {}
        },
        ServerMsg::BranchVersion(ev) => match ev.as_mut() {
            BranchVersionEvent::History { versions, .. } => versions.iter_mut().for_each(|v| keep(&mut v.diff)),
            BranchVersionEvent::Saved { version, .. } => keep(&mut version.diff),
            _ => {}
        },
        _ => {}
    }
    msg
}

/// A catch-up a peer that reads only `reads` of the newer document properties can decode: the
/// others' edits are left out of a delta and out of a snapshot, everything else as it was.
fn filter_catch_up(cu: CatchUp, reads: Reads) -> CatchUp {
    if reads == Reads::ALL {
        return cu;
    }
    match cu {
        CatchUp::Delta(list) => CatchUp::Delta(
            list.into_iter()
                .map(|mut a| {
                    a.changes = reads.keep(a.changes);
                    a
                })
                .collect(),
        ),
        CatchUp::Snapshot(changes) => CatchUp::Snapshot(reads.keep(changes)),
        CatchUp::Lean { base, images } => CatchUp::Lean { base: Box::new(filter_catch_up(*base, reads)), images },
        packed => packed,
    }
}
