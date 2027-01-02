//! The server's files on disk and reading them back without trusting them: atomic writes (a
//! temporary file beside the target, flushed, then renamed over it), the snapshot format and the
//! append-only log format.
//!
//! - `snapshot.bin`: `FCSN`, a format byte, the generation (u64 LE), a CRC-32 of the rest (u32 LE),
//!   then the session state ([`SessionState`] in the wire encoding).
//! - `log.bin`: `FCLG`, a format byte, the generation of the snapshot it continues, then records:
//!   length (u32 LE), CRC-32 (u32 LE), one [`Journal`] entry in the wire encoding.
//!
//! Compaction writes the next generation's snapshot, then an empty log of that generation. A log
//! whose generation isn't the snapshot's is usually from before a compaction that was cut short
//! (what it holds is in the snapshot already), but no checksum covers either generation, so the
//! store replays such a log anyway and reports any change the snapshot lacked. A log ends at its
//! first damaged record (a write cut short).

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use figcraft_collab::message;
use figcraft_collab::{Accepted, BranchStatus, Change, Journal, SessionState, SharedBranch, SharedVersion};

pub const SNAPSHOT: &str = "snapshot.bin";
pub const LOG: &str = "log.bin";
pub const META: &str = "meta.json";
pub const LINKS: &str = "links.json";
pub const LIBRARY: &str = "library.bin";
pub const USAGE: &str = "usage.json";
pub const ACTIONS: &str = "actions.json";
pub const ASSET_ACTIONS: &str = "asset-actions.json";

const SNAP_MAGIC: &[u8; 4] = b"FCSN";
const LOG_MAGIC: &[u8; 4] = b"FCLG";
const FORMAT: u8 = 1;
// Older servers must recognize an incompatible snapshot in their directory
// scan, before listing a file they cannot open. Log records keep format 1.
const STROKE_SNAPSHOT: u8 = 2;
const RESUME_SNAPSHOT: u8 = 3;
const SNAP_HEADER: usize = 4 + 1 + 8 + 4;
pub const LOG_HEADER: usize = 4 + 1 + 8;
const RECORD_HEADER: usize = 8;

/// Free space on the disk holding `path`, in bytes, where it can be told (Unix).
pub fn free_bytes(path: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        rustix::fs::statvfs(path).ok().map(|s| s.f_bavail.saturating_mul(s.f_frsize))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

/// `path` with `.tmp` added: where its next version is written first.
pub fn temp_of(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(OsStr::to_os_string).unwrap_or_default();
    name.push(".tmp");
    path.with_file_name(name)
}

/// Replace `path` with `bytes` atomically: a reader sees the old or the new content, never a mix.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic_as(path, bytes, false)
}

/// [`write_atomic`] for a secret: on Unix only the owner can read it, from the moment it exists.
pub fn write_atomic_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic_as(path, bytes, true)
}

fn write_atomic_as(path: &Path, bytes: &[u8], private: bool) -> io::Result<()> {
    let tmp = temp_of(path);
    {
        let mut o = fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        if private {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        #[cfg(not(unix))]
        let _ = private;
        let mut f = o.open(&tmp)?;
        counted(true);
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    sync_dir(path.parent());
    Ok(())
}

/// Make a rename in `dir` durable (directories can't be opened for that on Windows).
pub fn sync_dir(dir: Option<&Path>) {
    #[cfg(unix)]
    if let Some(d) = dir {
        match File::open(d) {
            Ok(f) => {
                if let Err(e) = f.sync_all() {
                    log::warn!("can't sync {}: {e}", d.display());
                }
            }
            Err(e) => log::warn!("can't open {} to sync: {e}", d.display()),
        }
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Remove a leftover file; one that is already gone is fine, any other failure is logged.
pub fn remove_stale(path: &Path) {
    if let Err(e) = fs::remove_file(path)
        && e.kind() != io::ErrorKind::NotFound
    {
        log::warn!("can't remove {}: {e}", path.display());
    }
}

/// A file's size, or `None` when it is missing (any other failure is logged).
pub fn len_of(path: &Path) -> Option<u64> {
    match fs::metadata(path) {
        Ok(m) => Some(m.len()),
        Err(e) => {
            if e.kind() != io::ErrorKind::NotFound {
                log::warn!("can't read the size of {}: {e}", path.display());
            }
            None
        }
    }
}

/// Read a file of at most `max` bytes (a longer one is refused without being read).
pub fn read_capped(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let f = File::open(path).map_err(|e| format!("can't open {}: {e}", name(path)))?;
    counted(false);
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    if len > max {
        return Err(format!("{} is {} bytes, over the {max}-byte cap", name(path), len));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(len).unwrap_or(0));
    f.take(max).read_to_end(&mut bytes).map_err(|e| format!("can't read {}: {e}", name(path)))?;
    Ok(bytes)
}

#[cfg(test)]
thread_local! {
    /// Files read and written on this thread (tests: what an action costs, #1074).
    static IO: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) };
}

/// Count a file read or write (a log append counts as a write).
pub(crate) fn counted(write: bool) {
    #[cfg(test)]
    IO.with(|io| {
        let (r, w) = io.get();
        io.set(if write { (r, w + 1) } else { (r + 1, w) });
    });
    #[cfg(not(test))]
    let _ = write;
}

/// The files read and written on this thread since the last call: `(reads, writes)`.
#[cfg(test)]
pub(crate) fn take_io() -> (u32, u32) {
    IO.with(|io| io.replace((0, 0)))
}

fn name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn crc(bytes: &[u8]) -> u32 {
    crc32fast::hash(bytes)
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at + 4).and_then(|s| s.try_into().ok()).map(u32::from_le_bytes)
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    b.get(at..at + 8).and_then(|s| s.try_into().ok()).map(u64::from_le_bytes)
}

/// Snapshot state before shared branches (fallback decoder for existing snapshots on disk).
#[derive(serde::Deserialize)]
struct SessionStateV1 {
    session: u64,
    snapshot: Vec<figcraft_collab::Change>,
    seq: u64,
    next_client: u32,
    issued: std::collections::BTreeMap<u32, figcraft_collab::Processed>,
    deleted: std::collections::BTreeSet<figcraft_collab::NodeId>,
    #[serde(default)]
    removed: std::collections::BTreeSet<figcraft_collab::Entry>,
    log: Vec<figcraft_collab::Accepted>,
}

/// Snapshot state before shared branch histories (fallback decoder for existing snapshots on disk).
#[derive(serde::Deserialize)]
struct SessionStateV2 {
    session: u64,
    snapshot: Vec<figcraft_collab::Change>,
    seq: u64,
    next_client: u32,
    issued: std::collections::BTreeMap<u32, figcraft_collab::Processed>,
    deleted: std::collections::BTreeSet<figcraft_collab::NodeId>,
    removed: std::collections::BTreeSet<figcraft_collab::Entry>,
    log: Vec<figcraft_collab::Accepted>,
    branches: Vec<figcraft_collab::SharedBranch>,
}

/// Before the edge stroke records. Postcard encodes struct fields in order,
/// so the unchanged prefix can use the previous reader.
#[derive(serde::Deserialize)]
struct SessionStateV7 {
    previous: SessionStateV6,
    deleted_repeats: figcraft_collab::server::DeletedRepeats,
    branch_deleted_repeats: std::collections::BTreeMap<String, figcraft_collab::server::DeletedRepeats>,
}

/// Snapshot state before deleted groups' repeats were tracked (the layout before
/// `deleted_repeats` joined `SessionState`): decodes with no repeat tombstones.
#[derive(serde::Deserialize)]
struct SessionStateV6 {
    session: u64,
    snapshot: Vec<figcraft_collab::Change>,
    seq: u64,
    next_client: u32,
    issued: std::collections::BTreeMap<u32, figcraft_collab::Processed>,
    deleted: std::collections::BTreeSet<figcraft_collab::NodeId>,
    removed: std::collections::BTreeSet<figcraft_collab::Entry>,
    log: Vec<figcraft_collab::Accepted>,
    branches: Vec<figcraft_collab::SharedBranch>,
    branch_versions: Vec<figcraft_collab::BranchHistory>,
    deleted_guids: std::collections::BTreeMap<figcraft_collab::NodeId, figcraft_collab::NodeGuid>,
    branch_deleted_guids: std::collections::BTreeMap<String, std::collections::BTreeMap<figcraft_collab::NodeId, figcraft_collab::NodeGuid>>,
    branch_base_deleted_guids: std::collections::BTreeMap<String, std::collections::BTreeMap<figcraft_collab::NodeId, figcraft_collab::NodeGuid>>,
}

/// Snapshot state before base/head branch tombstones were tracked apart (the layout before
/// `branch_base_deleted_guids` joined `SessionState`): its single map reads as the head's,
/// because head restorations are the ones a tokenless branch undo rejoins.
#[derive(serde::Deserialize)]
struct SessionStateV5 {
    session: u64,
    snapshot: Vec<figcraft_collab::Change>,
    seq: u64,
    next_client: u32,
    issued: std::collections::BTreeMap<u32, figcraft_collab::Processed>,
    deleted: std::collections::BTreeSet<figcraft_collab::NodeId>,
    removed: std::collections::BTreeSet<figcraft_collab::Entry>,
    log: Vec<figcraft_collab::Accepted>,
    branches: Vec<figcraft_collab::SharedBranch>,
    branch_versions: Vec<figcraft_collab::BranchHistory>,
    deleted_guids: std::collections::BTreeMap<figcraft_collab::NodeId, figcraft_collab::NodeGuid>,
    branch_deleted_guids: std::collections::BTreeMap<String, std::collections::BTreeMap<figcraft_collab::NodeId, figcraft_collab::NodeGuid>>,
}

/// Snapshot state before branch tombstones were tracked (the layout before
/// `branch_deleted_guids` joined `SessionState`): decodes with empty branch tombstones.
#[derive(serde::Deserialize)]
struct SessionStateV4 {
    session: u64,
    snapshot: Vec<figcraft_collab::Change>,
    seq: u64,
    next_client: u32,
    issued: std::collections::BTreeMap<u32, figcraft_collab::Processed>,
    deleted: std::collections::BTreeSet<figcraft_collab::NodeId>,
    removed: std::collections::BTreeSet<figcraft_collab::Entry>,
    log: Vec<figcraft_collab::Accepted>,
    branches: Vec<figcraft_collab::SharedBranch>,
    branch_versions: Vec<figcraft_collab::BranchHistory>,
    deleted_guids: std::collections::BTreeMap<figcraft_collab::NodeId, figcraft_collab::NodeGuid>,
}

/// Snapshot state before deleted layers' tokens were tracked (the layout before
/// `deleted_guids` joined `SessionState`): decodes with empty tombstones.
#[derive(serde::Deserialize)]
struct SessionStateV3 {
    session: u64,
    snapshot: Vec<figcraft_collab::Change>,
    seq: u64,
    next_client: u32,
    issued: std::collections::BTreeMap<u32, figcraft_collab::Processed>,
    deleted: std::collections::BTreeSet<figcraft_collab::NodeId>,
    removed: std::collections::BTreeSet<figcraft_collab::Entry>,
    log: Vec<figcraft_collab::Accepted>,
    branches: Vec<figcraft_collab::SharedBranch>,
    branch_versions: Vec<figcraft_collab::BranchHistory>,
}

/// The positional layout an earlier server can read, without copying its
/// document or history. Postcard encodes these fields in declaration order.
fn previous_snapshot(s: &SessionState) -> impl serde::Serialize + '_ {
    (
        s.session,
        &s.snapshot,
        s.seq,
        s.next_client,
        &s.issued,
        &s.deleted,
        &s.removed,
        &s.log,
        &s.branches,
        &s.branch_versions,
        &s.deleted_guids,
        &s.branch_deleted_guids,
        &s.branch_base_deleted_guids,
        &s.deleted_repeats,
        &s.branch_deleted_repeats,
    )
}

/// A snapshot file's bytes.
pub fn encode_snapshot(generation: u64, state: &SessionState) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(SNAP_HEADER);
    out.extend_from_slice(SNAP_MAGIC);
    let format = if !state.resume_digests.is_empty() {
        RESUME_SNAPSHOT
    } else if !state.deleted_strokes.is_empty() || !state.branch_deleted_strokes.is_empty() {
        STROKE_SNAPSHOT
    } else {
        FORMAT
    };
    out.push(format);
    out.extend_from_slice(&generation.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    let mut out = match format {
        RESUME_SNAPSHOT => message::encode_into(state, out),
        STROKE_SNAPSHOT => message::encode_into(&(previous_snapshot(state), &state.deleted_strokes, &state.branch_deleted_strokes), out),
        _ => message::encode_into(&previous_snapshot(state), out),
    }
    .map_err(|e| e.to_string())?;
    let sum = crc(&out[SNAP_HEADER..]);
    out[SNAP_HEADER - 4..SNAP_HEADER].copy_from_slice(&sum.to_le_bytes());
    Ok(out)
}

/// A snapshot's generation and body, when its header and checksum are right.
fn snapshot_body(bytes: &[u8]) -> Result<(u64, &[u8]), String> {
    if bytes.get(..4) != Some(SNAP_MAGIC.as_slice()) {
        return Err("the snapshot isn't one (wrong header)".into());
    }
    if !matches!(bytes.get(4).copied(), Some(FORMAT | STROKE_SNAPSHOT | RESUME_SNAPSHOT)) {
        return Err("the snapshot is in a format this version doesn't read".into());
    }
    let (Some(generation), Some(sum), Some(body)) = (u64_at(bytes, 5), u32_at(bytes, 13), bytes.get(SNAP_HEADER..)) else {
        return Err("the snapshot is cut short".into());
    };
    if crc(body) != sum {
        return Err("the snapshot is damaged (checksum mismatch)".into());
    }
    Ok((generation, body))
}

/// A snapshot's generation, after checking its header and checksum (no decoding).
pub fn check_snapshot(bytes: &[u8]) -> Result<u64, String> {
    snapshot_body(bytes).map(|(g, _)| g)
}

/// A snapshot's generation and session state.
pub fn decode_snapshot(bytes: &[u8]) -> Result<(u64, SessionState), String> {
    let (generation, body) = snapshot_body(bytes)?;
    let unreadable = |e| format!("the snapshot can't be read: {e}");
    if bytes.get(4) == Some(&RESUME_SNAPSHOT) {
        let state = message::decode::<SessionState>(body, body.len()).map_err(unreadable)?;
        return Ok((generation, state));
    }
    let upgrade = |v6: SessionStateV6| SessionState {
        session: v6.session,
        snapshot: v6.snapshot,
        seq: v6.seq,
        next_client: v6.next_client,
        issued: v6.issued,
        deleted: v6.deleted,
        removed: v6.removed,
        log: v6.log,
        branches: v6.branches,
        branch_versions: v6.branch_versions,
        deleted_guids: v6.deleted_guids,
        branch_deleted_guids: v6.branch_deleted_guids,
        branch_base_deleted_guids: v6.branch_base_deleted_guids,
        deleted_repeats: std::collections::BTreeMap::new(),
        branch_deleted_repeats: std::collections::BTreeMap::new(),
        deleted_strokes: Default::default(),
        branch_deleted_strokes: Default::default(),
        resume_digests: Default::default(),
    };
    let upgrade_v7 = |v: SessionStateV7| SessionState {
        deleted_repeats: v.deleted_repeats,
        branch_deleted_repeats: v.branch_deleted_repeats,
        ..upgrade(v.previous)
    };
    if bytes.get(4) == Some(&STROKE_SNAPSHOT) {
        let (v7, deleted_strokes, branch_deleted_strokes) = message::decode(body, body.len()).map_err(unreadable)?;
        return Ok((generation, SessionState { deleted_strokes, branch_deleted_strokes, ..upgrade_v7(v7) }));
    }
    let state = match message::decode::<SessionStateV7>(body, body.len()) {
        Ok(v7) => upgrade_v7(v7),
        Err(err) => {
            // The first writer with resume digests used format 1 and put the map directly after V7.
            if let Ok((v7, resume_digests)) = message::decode(body, body.len()) {
                return Ok((generation, SessionState { resume_digests, ..upgrade_v7(v7) }));
            }
            let v6 = message::decode::<SessionStateV6>(body, body.len()).map(upgrade);
            let v5 = message::decode::<SessionStateV5>(body, body.len()).map(|v5| SessionState {
                session: v5.session,
                snapshot: v5.snapshot,
                seq: v5.seq,
                next_client: v5.next_client,
                issued: v5.issued,
                deleted: v5.deleted,
                removed: v5.removed,
                log: v5.log,
                branches: v5.branches,
                branch_versions: v5.branch_versions,
                deleted_guids: v5.deleted_guids,
                branch_deleted_guids: v5.branch_deleted_guids,
                branch_base_deleted_guids: std::collections::BTreeMap::new(),
                deleted_repeats: std::collections::BTreeMap::new(),
                branch_deleted_repeats: std::collections::BTreeMap::new(),
                deleted_strokes: Default::default(),
                branch_deleted_strokes: Default::default(),
                resume_digests: Default::default(),
            });
            let v4 = message::decode::<SessionStateV4>(body, body.len()).map(|v4| SessionState {
                session: v4.session,
                snapshot: v4.snapshot,
                seq: v4.seq,
                next_client: v4.next_client,
                issued: v4.issued,
                deleted: v4.deleted,
                removed: v4.removed,
                log: v4.log,
                branches: v4.branches,
                branch_versions: v4.branch_versions,
                deleted_guids: v4.deleted_guids,
                branch_deleted_guids: std::collections::BTreeMap::new(),
                branch_base_deleted_guids: std::collections::BTreeMap::new(),
                deleted_repeats: std::collections::BTreeMap::new(),
                branch_deleted_repeats: std::collections::BTreeMap::new(),
                deleted_strokes: Default::default(),
                branch_deleted_strokes: Default::default(),
                resume_digests: Default::default(),
            });
            let v3 = message::decode::<SessionStateV3>(body, body.len()).map(|v3| SessionState {
                session: v3.session,
                snapshot: v3.snapshot,
                seq: v3.seq,
                next_client: v3.next_client,
                issued: v3.issued,
                deleted: v3.deleted,
                removed: v3.removed,
                log: v3.log,
                branches: v3.branches,
                branch_versions: v3.branch_versions,
                deleted_guids: std::collections::BTreeMap::new(),
                branch_deleted_guids: std::collections::BTreeMap::new(),
                branch_base_deleted_guids: std::collections::BTreeMap::new(),
                deleted_repeats: std::collections::BTreeMap::new(),
                branch_deleted_repeats: std::collections::BTreeMap::new(),
                deleted_strokes: Default::default(),
                branch_deleted_strokes: Default::default(),
                resume_digests: Default::default(),
            });
            let v2 = message::decode::<SessionStateV2>(body, body.len()).map(|v2| SessionState {
                session: v2.session,
                snapshot: v2.snapshot,
                seq: v2.seq,
                next_client: v2.next_client,
                issued: v2.issued,
                deleted: v2.deleted,
                removed: v2.removed,
                log: v2.log,
                branches: v2.branches,
                branch_versions: Vec::new(),
                deleted_guids: std::collections::BTreeMap::new(),
                branch_deleted_guids: std::collections::BTreeMap::new(),
                branch_base_deleted_guids: std::collections::BTreeMap::new(),
                deleted_repeats: std::collections::BTreeMap::new(),
                branch_deleted_repeats: std::collections::BTreeMap::new(),
                deleted_strokes: Default::default(),
                branch_deleted_strokes: Default::default(),
                resume_digests: Default::default(),
            });
            let v1 = message::decode::<SessionStateV1>(body, body.len()).map(|v1| SessionState {
                session: v1.session,
                snapshot: v1.snapshot,
                seq: v1.seq,
                next_client: v1.next_client,
                issued: v1.issued,
                deleted: v1.deleted,
                removed: v1.removed,
                log: v1.log,
                branches: Vec::new(),
                branch_versions: Vec::new(),
                deleted_guids: std::collections::BTreeMap::new(),
                branch_deleted_guids: std::collections::BTreeMap::new(),
                branch_base_deleted_guids: std::collections::BTreeMap::new(),
                deleted_repeats: std::collections::BTreeMap::new(),
                branch_deleted_repeats: std::collections::BTreeMap::new(),
                deleted_strokes: Default::default(),
                branch_deleted_strokes: Default::default(),
                resume_digests: Default::default(),
            });
            v6.or(v5).or(v4).or(v3).or(v2).or(v1).map_err(|_| format!("the snapshot can't be read: {err}"))?
        }
    };
    Ok((generation, state))
}

/// An empty log continuing snapshot `generation`.
pub fn log_header(generation: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(LOG_HEADER);
    out.extend_from_slice(LOG_MAGIC);
    out.push(FORMAT);
    out.extend_from_slice(&generation.to_le_bytes());
    out
}

/// One log record.
pub fn record(entry: &Journal) -> Result<Vec<u8>, String> {
    let body = message::encode(entry).map_err(|e| e.to_string())?;
    let len = u32::try_from(body.len()).map_err(|_| "a journal entry over 4 GiB".to_string())?;
    let mut out = Vec::with_capacity(RECORD_HEADER + body.len());
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&crc(&body).to_le_bytes());
    out.extend_from_slice(&body);
    Ok(out)
}

/// What a log holds.
#[derive(Debug)]
pub struct LogRead {
    pub generation: u64,
    pub entries: Vec<Journal>,
    /// Why it ends before the end of the file (a damaged or cut-short record), if it does.
    pub damaged: Option<String>,
}

/// A journal entry as written before branch tombstone deltas joined `BranchEdit` and
/// `BranchUpdateFromMain` (the layout before their guid fields): decoded with empty deltas, so
/// replaying it captures tombstones from the canonical diff alone, as it did when written.
#[derive(serde::Serialize, serde::Deserialize)]
enum LegacyJournal {
    Issued { client: u32 },
    Accepted(Accepted),
    Refused { client: u32, batch_id: u64 },
    BranchCreate(SharedBranch),
    BranchEdit { id: String, rev: u64, changes: Vec<Change> },
    BranchUpdateFromMain { id: String, rev: u64, base_changes: Vec<Change>, head_changes: Vec<Change> },
    BranchState { id: String, rev: u64, status: BranchStatus },
    BranchVersionSave { branch: String, version: SharedVersion },
    BranchVersionRename { branch: String, id: String, name: String, description: String },
    BranchVersionDelete { branch: String, id: String },
}

impl From<LegacyJournal> for Journal {
    fn from(j: LegacyJournal) -> Journal {
        match j {
            LegacyJournal::Issued { client } => Journal::Issued { client, digest: None },
            LegacyJournal::Accepted(acc) => Journal::Accepted(acc),
            LegacyJournal::Refused { client, batch_id } => Journal::Refused { client, batch_id },
            LegacyJournal::BranchCreate(branch) => Journal::BranchCreate(branch),
            LegacyJournal::BranchEdit { id, rev, changes } => {
                Journal::BranchEdit { id, rev, changes, deleted_guids: std::collections::BTreeMap::new() }
            }
            LegacyJournal::BranchUpdateFromMain { id, rev, base_changes, head_changes } => Journal::BranchUpdateFromMain {
                id,
                rev,
                base_changes,
                head_changes,
                base_deleted_guids: std::collections::BTreeMap::new(),
                head_deleted_guids: std::collections::BTreeMap::new(),
            },
            LegacyJournal::BranchState { id, rev, status } => Journal::BranchState { id, rev, status },
            LegacyJournal::BranchVersionSave { branch, version } => Journal::BranchVersionSave { branch, version },
            LegacyJournal::BranchVersionRename { branch, id, name, description } => Journal::BranchVersionRename { branch, id, name, description },
            LegacyJournal::BranchVersionDelete { branch, id } => Journal::BranchVersionDelete { branch, id },
        }
    }
}

/// Read a log: its generation and the entries up to the first damaged record. Only a header that
/// isn't a log's is an error.
pub fn read_log(bytes: &[u8]) -> Result<LogRead, String> {
    if bytes.get(..4) != Some(LOG_MAGIC.as_slice()) {
        return Err("the log isn't one (wrong header)".into());
    }
    if bytes.get(4) != Some(&FORMAT) {
        return Err("the log is in a format this version doesn't read".into());
    }
    let generation = u64_at(bytes, 5).ok_or("the log is cut short")?;
    let mut at = LOG_HEADER;
    let mut entries = Vec::new();
    let mut damaged = None;
    while at < bytes.len() {
        let (Some(len), Some(sum)) = (u32_at(bytes, at), u32_at(bytes, at + 4)) else {
            damaged = Some(format!("a record cut short at byte {at}"));
            break;
        };
        let start = at + RECORD_HEADER;
        let Some(body) = usize::try_from(len).ok().and_then(|n| bytes.get(start..start.checked_add(n)?)) else {
            damaged = Some(format!("a record cut short at byte {at}"));
            break;
        };
        if crc(body) != sum {
            damaged = Some(format!("a damaged record at byte {at}"));
            break;
        }
        match message::decode::<Journal>(body, body.len()).or_else(|_| message::decode::<LegacyJournal>(body, body.len()).map(Journal::from)) {
            Ok(e) => entries.push(e),
            Err(e) => {
                damaged = Some(format!("an unreadable record at byte {at} ({e})"));
                break;
            }
        }
        at = start + body.len();
    }
    Ok(LogRead { generation, entries, damaged })
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use figcraft_collab::message;
    use figcraft_collab::server::DeletedRepeats;

    use super::*;

    #[derive(serde::Serialize)]
    struct LegacySessionStateV1 {
        session: u64,
        snapshot: Vec<figcraft_collab::Change>,
        seq: u64,
        next_client: u32,
        issued: BTreeMap<u32, figcraft_collab::Processed>,
        deleted: BTreeSet<figcraft_collab::NodeId>,
        removed: BTreeSet<figcraft_collab::Entry>,
        log: Vec<figcraft_collab::Accepted>,
    }

    #[cfg(unix)]
    #[test]
    fn sync_dir_logs_when_the_directory_cannot_be_opened() {
        let missing = std::env::temp_dir().join("figcraft-sync-dir-missing-dir");
        let (_, captured) = crate::test_log::capture(|| sync_dir(Some(&missing)));
        assert!(
            captured.iter().any(|line| line.contains("can't open") && line.contains("figcraft-sync-dir-missing-dir")),
            "the open failure is warned about, got {captured:?}"
        );
    }

    #[test]
    fn decode_snapshot_reads_pre_branch_v1_snapshots() {
        let v1 = LegacySessionStateV1 {
            session: 42,
            snapshot: Vec::new(),
            seq: 7,
            next_client: 3,
            issued: BTreeMap::new(),
            deleted: BTreeSet::new(),
            removed: BTreeSet::new(),
            log: Vec::new(),
        };
        let (generation, state) = decode_snapshot(&fixture_snapshot(1, &v1)).unwrap();
        assert_eq!(generation, 9);
        assert_eq!(state.session, 42);
        assert_eq!(state.seq, 7);
        assert_eq!(state.next_client, 3);
        assert!(state.branches.is_empty());
    }

    /// A snapshot file (generation 9) holding `body` as the state.
    fn fixture_snapshot<T: serde::Serialize>(format: u8, body: &T) -> Vec<u8> {
        let mut out = Vec::with_capacity(SNAP_HEADER);
        out.extend_from_slice(SNAP_MAGIC);
        out.push(format);
        out.extend_from_slice(&9u64.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        let mut out = message::encode_into(body, out).unwrap();
        let sum = crc(&out[SNAP_HEADER..]);
        out[SNAP_HEADER - 4..SNAP_HEADER].copy_from_slice(&sum.to_le_bytes());
        out
    }

    #[derive(serde::Serialize)]
    struct LegacySessionStateV2 {
        session: u64,
        snapshot: Vec<figcraft_collab::Change>,
        seq: u64,
        next_client: u32,
        issued: BTreeMap<u32, figcraft_collab::Processed>,
        deleted: BTreeSet<figcraft_collab::NodeId>,
        removed: BTreeSet<figcraft_collab::Entry>,
        log: Vec<figcraft_collab::Accepted>,
        branches: Vec<figcraft_collab::SharedBranch>,
    }

    #[test]
    fn decode_snapshot_reads_snapshots_from_before_branch_histories() {
        let branch = figcraft_collab::SharedBranch {
            id: "b1".into(),
            name: "Explore".into(),
            time: 1,
            client: 2,
            status: figcraft_collab::BranchStatus::Active,
            rev: 3,
            base_diff: Vec::new(),
            head_diff: Vec::new(),
        };
        let v2 = LegacySessionStateV2 {
            session: 42,
            snapshot: Vec::new(),
            seq: 7,
            next_client: 3,
            issued: BTreeMap::new(),
            deleted: BTreeSet::new(),
            removed: BTreeSet::new(),
            log: Vec::new(),
            branches: vec![branch.clone()],
        };
        let (_, state) = decode_snapshot(&fixture_snapshot(1, &v2)).unwrap();
        assert_eq!(state.branches, [branch], "the shared branches are kept");
        assert!(state.branch_versions.is_empty());
    }

    /// The layout before deleted layers' tokens were tracked (branch histories present,
    /// `deleted_guids` absent): branch histories survive the decode, tombstones come up empty.
    #[derive(serde::Serialize)]
    struct LegacySessionStateV3 {
        session: u64,
        snapshot: Vec<figcraft_collab::Change>,
        seq: u64,
        next_client: u32,
        issued: BTreeMap<u32, figcraft_collab::Processed>,
        deleted: BTreeSet<figcraft_collab::NodeId>,
        removed: BTreeSet<figcraft_collab::Entry>,
        log: Vec<figcraft_collab::Accepted>,
        branches: Vec<figcraft_collab::SharedBranch>,
        branch_versions: Vec<figcraft_collab::BranchHistory>,
    }

    #[test]
    fn decode_snapshot_reads_snapshots_from_before_deleted_guids() {
        let v3 = LegacySessionStateV3 {
            session: 42,
            snapshot: Vec::new(),
            seq: 7,
            next_client: 3,
            issued: BTreeMap::new(),
            deleted: BTreeSet::new(),
            removed: BTreeSet::new(),
            log: Vec::new(),
            branches: Vec::new(),
            branch_versions: vec![figcraft_collab::BranchHistory { branch: "b1".into(), versions: Vec::new() }],
        };
        let (_, state) = decode_snapshot(&fixture_snapshot(1, &v3)).unwrap();
        assert_eq!(state.branch_versions.len(), 1, "branch histories are kept");
        assert_eq!(state.branch_versions[0].branch, "b1");
        assert!(state.deleted_guids.is_empty(), "tombstones start empty");
        // And a current-layout snapshot (with tombstones) round-trips through the same reader.
        let mut current = state;
        current.deleted_guids.insert(figcraft_collab::NodeId(9), figcraft_doc::NodeGuid(7));
        let (generation, back) = decode_snapshot(&encode_snapshot(9, &current).unwrap()).unwrap();
        assert_eq!(generation, 9);
        assert_eq!(back.deleted_guids.get(&figcraft_collab::NodeId(9)), Some(&figcraft_doc::NodeGuid(7)));
        assert_eq!(back.branch_versions.len(), 1);
    }

    /// The layout before branch tombstones were tracked (`deleted_guids` present,
    /// `branch_deleted_guids` absent): main tombstones survive the decode, branch tombstones
    /// come up empty.
    #[derive(serde::Serialize)]
    struct LegacySessionStateV4 {
        session: u64,
        snapshot: Vec<figcraft_collab::Change>,
        seq: u64,
        next_client: u32,
        issued: BTreeMap<u32, figcraft_collab::Processed>,
        deleted: BTreeSet<figcraft_collab::NodeId>,
        removed: BTreeSet<figcraft_collab::Entry>,
        log: Vec<figcraft_collab::Accepted>,
        branches: Vec<figcraft_collab::SharedBranch>,
        branch_versions: Vec<figcraft_collab::BranchHistory>,
        deleted_guids: BTreeMap<figcraft_collab::NodeId, figcraft_doc::NodeGuid>,
    }

    #[test]
    fn decode_snapshot_reads_snapshots_from_before_branch_deleted_guids() {
        let v4 = LegacySessionStateV4 {
            session: 42,
            snapshot: Vec::new(),
            seq: 7,
            next_client: 3,
            issued: BTreeMap::new(),
            deleted: BTreeSet::new(),
            removed: BTreeSet::new(),
            log: Vec::new(),
            branches: Vec::new(),
            branch_versions: vec![figcraft_collab::BranchHistory { branch: "b1".into(), versions: Vec::new() }],
            deleted_guids: BTreeMap::from([(figcraft_collab::NodeId(9), figcraft_doc::NodeGuid(7))]),
        };
        let (_, state) = decode_snapshot(&fixture_snapshot(1, &v4)).unwrap();
        assert_eq!(state.deleted_guids.get(&figcraft_collab::NodeId(9)), Some(&figcraft_doc::NodeGuid(7)), "main tombstones are kept");
        assert_eq!(state.branch_versions.len(), 1, "branch histories are kept");
        assert!(state.branch_deleted_guids.is_empty(), "branch tombstones start empty");
    }

    /// The layout before base/head branch tombstones were tracked apart (`branch_deleted_guids`
    /// present, `branch_base_deleted_guids` absent): the single map reads as the head's.
    #[derive(serde::Serialize)]
    struct LegacySessionStateV5 {
        session: u64,
        snapshot: Vec<figcraft_collab::Change>,
        seq: u64,
        next_client: u32,
        issued: BTreeMap<u32, figcraft_collab::Processed>,
        deleted: BTreeSet<figcraft_collab::NodeId>,
        removed: BTreeSet<figcraft_collab::Entry>,
        log: Vec<figcraft_collab::Accepted>,
        branches: Vec<figcraft_collab::SharedBranch>,
        branch_versions: Vec<figcraft_collab::BranchHistory>,
        deleted_guids: BTreeMap<figcraft_collab::NodeId, figcraft_doc::NodeGuid>,
        branch_deleted_guids: BTreeMap<String, BTreeMap<figcraft_collab::NodeId, figcraft_doc::NodeGuid>>,
    }

    #[test]
    fn decode_snapshot_reads_snapshots_from_before_base_branch_deleted_guids() {
        let v5 = LegacySessionStateV5 {
            session: 42,
            snapshot: Vec::new(),
            seq: 7,
            next_client: 3,
            issued: BTreeMap::new(),
            deleted: BTreeSet::new(),
            removed: BTreeSet::new(),
            log: Vec::new(),
            branches: Vec::new(),
            branch_versions: Vec::new(),
            deleted_guids: BTreeMap::new(),
            branch_deleted_guids: BTreeMap::from([("b1".into(), BTreeMap::from([(figcraft_collab::NodeId(9), figcraft_doc::NodeGuid(7))]))]),
        };
        let (_, state) = decode_snapshot(&fixture_snapshot(1, &v5)).unwrap();
        assert_eq!(
            state.branch_deleted_guids.get("b1").and_then(|m| m.get(&figcraft_collab::NodeId(9))),
            Some(&figcraft_doc::NodeGuid(7)),
            "the single map survives as the head tombstones"
        );
        assert!(state.branch_base_deleted_guids.is_empty(), "base tombstones start empty");
    }

    /// The layout before deleted groups' repeats were tracked: everything else is kept.
    #[derive(serde::Serialize)]
    struct LegacySessionStateV6 {
        session: u64,
        snapshot: Vec<figcraft_collab::Change>,
        seq: u64,
        next_client: u32,
        issued: BTreeMap<u32, figcraft_collab::Processed>,
        deleted: BTreeSet<figcraft_collab::NodeId>,
        removed: BTreeSet<figcraft_collab::Entry>,
        log: Vec<figcraft_collab::Accepted>,
        branches: Vec<figcraft_collab::SharedBranch>,
        branch_versions: Vec<figcraft_collab::BranchHistory>,
        deleted_guids: BTreeMap<figcraft_collab::NodeId, figcraft_doc::NodeGuid>,
        branch_deleted_guids: BTreeMap<String, BTreeMap<figcraft_collab::NodeId, figcraft_doc::NodeGuid>>,
        branch_base_deleted_guids: BTreeMap<String, BTreeMap<figcraft_collab::NodeId, figcraft_doc::NodeGuid>>,
    }

    fn repeat_fixture() -> (LegacySessionStateV6, DeletedRepeats, BTreeMap<String, DeletedRepeats>) {
        let v6 = LegacySessionStateV6 {
            session: 42,
            snapshot: Vec::new(),
            seq: 7,
            next_client: 3,
            issued: BTreeMap::from([(1, figcraft_collab::Processed::default())]),
            deleted: BTreeSet::new(),
            removed: BTreeSet::new(),
            log: Vec::new(),
            branches: Vec::new(),
            branch_versions: Vec::new(),
            deleted_guids: BTreeMap::new(),
            branch_deleted_guids: BTreeMap::new(),
            branch_base_deleted_guids: BTreeMap::from([("b1".into(), BTreeMap::from([(figcraft_collab::NodeId(9), figcraft_doc::NodeGuid(7))]))]),
        };
        let repeat = |id, count| {
            let record = figcraft_doc::Repeat { kind: figcraft_doc::RepeatKind::Radial, count, offset: 30.0 };
            BTreeMap::from([(figcraft_collab::NodeId(id), Box::new(record))])
        };
        (v6, repeat(10, 8), BTreeMap::from([("b1".into(), repeat(11, 4))]))
    }

    #[test]
    fn decode_snapshot_reads_snapshots_from_before_deleted_repeats() {
        let prefix = repeat_fixture();
        let (v6, saved, branches) = &prefix;
        let (_, state) = decode_snapshot(&fixture_snapshot(1, v6)).unwrap();
        assert_eq!(state.branch_base_deleted_guids, v6.branch_base_deleted_guids);
        assert!(state.deleted_repeats.is_empty());
        assert!(state.resume_digests.is_empty());

        let legacy = fixture_snapshot(1, &prefix);
        let (_, v7) = decode_snapshot(&legacy).unwrap();
        assert_eq!(encode_snapshot(9, &v7).unwrap(), legacy, "an older server can still open this exact file");
        assert_eq!(&v7.deleted_repeats, saved);
        assert_eq!(&v7.branch_deleted_repeats, branches);
        assert_eq!(v7.branch_base_deleted_guids, v6.branch_base_deleted_guids);
        assert!(v7.deleted_strokes.is_empty());
        assert!(v7.branch_deleted_strokes.is_empty());
        assert!(v7.resume_digests.is_empty());
    }

    #[test]
    fn format_one_reads_the_authored_verifier_tail() {
        let prefix = repeat_fixture();
        let (_, legacy) = decode_snapshot(&fixture_snapshot(1, &prefix)).unwrap();
        for digests in [BTreeMap::new(), BTreeMap::from([(1u32, "ab".repeat(32))])] {
            let authored = fixture_snapshot(1, &(&prefix, &digests));
            let expected = SessionState { resume_digests: digests, ..legacy.clone() };
            let (generation, loaded) = decode_snapshot(&authored).unwrap();
            assert_eq!(generation, 9);
            assert_eq!(loaded, expected);
            let written = encode_snapshot(generation, &loaded).unwrap();
            assert_eq!(written[4], if expected.resume_digests.is_empty() { 1 } else { 3 });
            assert_eq!(decode_snapshot(&written).unwrap(), (generation, expected));
        }
    }

    #[test]
    fn format_two_and_three_preserve_the_stroke_fields() {
        #[derive(serde::Serialize)]
        struct Edge {
            index: usize,
            a: usize,
            b: usize,
            rgba: Option<[f32; 4]>,
            weight: Option<f64>,
        }
        #[derive(serde::Serialize)]
        struct Saved {
            guid: figcraft_doc::NodeGuid,
            segments: usize,
            edges: Vec<Edge>,
        }
        let rows = |guid, weight| {
            let edges = vec![
                Edge { index: 0, a: 1, b: 2, rgba: Some([0.25, 0.5, 0.75, 1.0]), weight: None },
                Edge { index: 3, a: 1, b: 2, rgba: None, weight: Some(weight) },
            ];
            BTreeMap::from([(figcraft_collab::NodeId(12), Saved { guid: figcraft_doc::NodeGuid(guid), segments: 4, edges })])
        };
        let prefix = repeat_fixture();
        for (main, branches) in [
            (BTreeMap::new(), BTreeMap::from([("b1", Default::default())])),
            (rows(101, 1.5), BTreeMap::new()),
            (rows(101, 1.5), BTreeMap::from([("b1", (rows(102, 2.5), rows(103, 3.5)))])),
        ] {
            let (_, mut state) = decode_snapshot(&fixture_snapshot(1, &prefix)).unwrap();
            // Read the expected state by field name so it does not depend on disk field order.
            let named = serde_json::to_value((&main, &branches)).unwrap();
            (state.deleted_strokes, state.branch_deleted_strokes) = serde_json::from_value(named).unwrap();
            let old = fixture_snapshot(2, &(&prefix, &main, &branches));
            assert_eq!(check_snapshot(&old).unwrap(), 9);
            assert_eq!(decode_snapshot(&old).unwrap(), (9, state.clone()));
            assert_eq!(encode_snapshot(9, &state).unwrap(), old);

            state.resume_digests.insert(1, "cd".repeat(32));
            let current = fixture_snapshot(3, &(&prefix, &main, &branches, &state.resume_digests));
            assert_eq!(check_snapshot(&current).unwrap(), 9);
            assert_eq!(encode_snapshot(9, &state).unwrap(), current);
            assert_eq!(decode_snapshot(&current).unwrap(), (9, state));
        }
    }

    #[test]
    fn a_snapshot_tag_requires_its_complete_layout() {
        let prefix = repeat_fixture();
        let (_, state) = decode_snapshot(&fixture_snapshot(1, &prefix)).unwrap();
        let edges = (&prefix, &state.deleted_strokes, &state.branch_deleted_strokes);
        let digests = BTreeMap::from([(1u32, "ef".repeat(32))]);
        assert!(decode_snapshot(&fixture_snapshot(2, &prefix)).is_err());
        assert!(decode_snapshot(&fixture_snapshot(3, &edges)).is_err());
        assert!(decode_snapshot(&fixture_snapshot(2, &(&edges, &digests))).is_err());
        assert!(decode_snapshot(&fixture_snapshot(1, &(&prefix, &digests, 0u8))).is_err());
        assert!(check_snapshot(&fixture_snapshot(4, &prefix)).is_err());
        let mut damaged = fixture_snapshot(3, &(&edges, &digests));
        *damaged.last_mut().unwrap() ^= 1;
        assert!(check_snapshot(&damaged).is_err());
        assert!(decode_snapshot(&damaged).is_err());
    }

    /// An `Issued` entry written before it carried the secret's digest decodes with none, and one
    /// with a digest reads back as written.
    #[test]
    fn read_log_reads_issued_entries_with_and_without_a_digest() {
        let mut bytes = log_header(9);
        bytes.extend(record(&Journal::Issued { client: 4, digest: Some("ab".repeat(32)) }).unwrap());
        let old = message::encode(&LegacyJournal::Issued { client: 5 }).unwrap();
        bytes.extend((old.len() as u32).to_le_bytes());
        bytes.extend(crc(&old).to_le_bytes());
        bytes.extend(&old);
        let read = read_log(&bytes).unwrap();
        assert!(read.damaged.is_none(), "{:?}", read.damaged);
        assert_eq!(read.entries, [Journal::Issued { client: 4, digest: Some("ab".repeat(32)) }, Journal::Issued { client: 5, digest: None }]);
    }

    /// Journal entries written before tombstone deltas joined the branch variants decode
    /// through the fallback with empty deltas (replay then captures from the diff alone).
    #[test]
    fn read_log_reads_journal_entries_from_before_tombstone_deltas() {
        let record = |body: &[u8]| {
            let mut rec = Vec::new();
            rec.extend_from_slice(&(body.len() as u32).to_le_bytes());
            rec.extend_from_slice(&crc(body).to_le_bytes());
            rec.extend_from_slice(body);
            rec
        };
        let mut bytes = log_header(9);
        let edit =
            LegacyJournal::BranchEdit { id: "b1".into(), rev: 2, changes: vec![figcraft_collab::Change::Delete { id: figcraft_collab::NodeId(3) }] };
        bytes.extend(record(&message::encode(&edit).unwrap()));
        let update = LegacyJournal::BranchUpdateFromMain {
            id: "b1".into(),
            rev: 3,
            base_changes: Vec::new(),
            head_changes: vec![figcraft_collab::Change::Delete { id: figcraft_collab::NodeId(4) }],
        };
        bytes.extend(record(&message::encode(&update).unwrap()));
        let read = read_log(&bytes).unwrap();
        assert!(read.damaged.is_none(), "{:?}", read.damaged);
        assert_eq!(
            read.entries,
            [
                Journal::BranchEdit {
                    id: "b1".into(),
                    rev: 2,
                    changes: vec![figcraft_collab::Change::Delete { id: figcraft_collab::NodeId(3) }],
                    deleted_guids: BTreeMap::new(),
                },
                Journal::BranchUpdateFromMain {
                    id: "b1".into(),
                    rev: 3,
                    base_changes: Vec::new(),
                    head_changes: vec![figcraft_collab::Change::Delete { id: figcraft_collab::NodeId(4) }],
                    base_deleted_guids: BTreeMap::new(),
                    head_deleted_guids: BTreeMap::new(),
                },
            ]
        );
    }
}
