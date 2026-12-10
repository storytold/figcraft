//! Archived team files (`archive`): with team members on, a file of the team list can be archived:
//! kept and still opened, but listed apart. Members who may edit archive the team's files and bring
//! them back; the server key may do it to any file it keeps. Archiving ends nothing.
//!
//! Kept in `<data>/team-files.json`, written atomically: when and by whom each archived file was
//! archived, by file id. A removed file drops out of it. A `team-files.json` that can't be read, or
//! whose records are incomplete, is reported and left alone: the team list with its projects isn't
//! sent and nothing is archived or brought back until it is restored, and nothing is written over
//! it.
//!
//! An earlier, unreleased version also kept the files private to one member there (`private`). This
//! one keeps no private files, so a `team-files.json` that still names one would open it to the
//! whole team: the store doesn't open until those entries are taken out (an empty `private` is
//! read as nothing, and dropped at the next change).

use serde::de::IgnoredAny;
use serde::{Deserialize, Serialize};

use super::members::{EDITORS_ONLY, NEEDS_KEY, NOT_TEAM_FILE, OPERATOR};
use super::{Access, Admin, AdminReply, BTreeMap, Handled, Path, Store, disk, now, write_json};

/// The team's archived files.
pub const TEAM_FILES: &str = "team-files.json";

/// What a server without team members answers about archived files.
pub const NO_ARCHIVE: &str = "archived files need team members (members = true)";

/// Why a file that isn't kept here can't be archived with the server key.
const NOT_KEPT: &str = "this file isn't on the server (it may have been removed)";

/// A request about the team's archived files (answered on a member connection, or for the server
/// key as the team's top admin).
pub(super) fn about_archive(req: &Admin) -> bool {
    matches!(req, Admin::SetArchived { .. })
}

/// The archived files as kept in [`TEAM_FILES`]. The map is always written, so a file without it
/// is damaged.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct TeamFiles {
    /// When and by whom each archived file was archived, by file id.
    archived: BTreeMap<String, Archived>,
}

/// When and by whom a file was archived.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Archived {
    /// Seconds since 1970, UTC.
    at: u64,
    /// The member who archived it, or `operator`.
    by: String,
}

impl TeamFiles {
    /// Why what was read can't be what the server wrote: a record that names no file, or no member.
    fn check(&self) -> Result<(), String> {
        if let Some((file, _)) = self.archived.iter().find(|(file, a)| file.is_empty() || a.by.is_empty()) {
            return Err(format!("the file {file:?} was archived by nobody"));
        }
        Ok(())
    }

    /// `file` is archived.
    pub(super) fn archived(&self, file: &str) -> bool {
        self.archived.contains_key(file)
    }
}

/// Read the archived files at `root` (none kept yet: none), or why they can't be read (also when
/// whether it is there can't be told).
pub(super) fn load(root: &Path) -> Result<TeamFiles, String> {
    let path = root.join(TEAM_FILES);
    if !path.try_exists().map_err(|e| format!("{TEAM_FILES} can't be read ({e})"))? {
        return Ok(TeamFiles::default());
    }
    let files: TeamFiles =
        disk::read_capped(&path, 16 << 20).and_then(|b| serde_json::from_slice(&b).map_err(|e| format!("{TEAM_FILES} is damaged ({e})")))?;
    files.check().map_err(|e| format!("{TEAM_FILES} is damaged ({e})"))?;
    Ok(files)
}

/// Why the store at `root` mustn't open: its [`TEAM_FILES`] still names files private to a member,
/// as an earlier, unreleased version kept them, and they would open to the whole team now. One
/// that can't be read is left to [`load`] to report.
pub(super) fn no_private_files(root: &Path) -> Result<(), String> {
    #[derive(Deserialize)]
    struct Earlier {
        #[serde(default)]
        private: BTreeMap<String, IgnoredAny>,
    }
    let Ok(bytes) = disk::read_capped(&root.join(TEAM_FILES), 16 << 20) else { return Ok(()) };
    let Ok(earlier) = serde_json::from_slice::<Earlier>(&bytes) else { return Ok(()) };
    if earlier.private.is_empty() {
        return Ok(());
    }
    let files: Vec<&str> = earlier.private.keys().map(String::as_str).collect();
    Err(format!(
        "{TEAM_FILES} still makes files private to a member ({}), which this version of the server doesn't keep: they would open to the whole team. Take them out of \"private\" in {TEAM_FILES} (first delete the folders under files/ of those that mustn't be the team's), then start the server again",
        files.join(", ")
    ))
}

impl Store {
    /// The archived files, or why they can't be read.
    pub(super) fn team_files(&self) -> Result<&TeamFiles, String> {
        self.team_files.as_ref().map_err(|e| format!("the team's archived files can't be read on the server ({e}): tell its operator"))
    }

    /// Keep `next` as the archived files (nothing changes when it can't be written). What it says
    /// about files that are gone is forgotten on the way.
    fn keep_team_files(&mut self, mut next: TeamFiles) -> Result<(), String> {
        // A file skipped at startup (damaged) keeps its mark: it may be restored. So does one
        // whose folder can't be looked at: only a folder surely gone drops it.
        next.archived.retain(|file, _| self.files.contains_key(file) || self.dir(file).try_exists().unwrap_or(true));
        write_json(&self.root.join(TEAM_FILES), &next).map_err(|e| format!("couldn't keep the team's archived files: {e}"))?;
        self.team_files = Ok(next);
        Ok(())
    }

    /// File `file` was removed: it isn't archived any more. When that can't be written, the next
    /// change forgets it (it is never listed meanwhile: it is gone).
    pub(super) fn forget_team_file(&mut self, file: &str) {
        let Ok(marks) = &self.team_files else { return };
        if !marks.archived(file) {
            return;
        }
        let mut next = marks.clone();
        next.archived.remove(file);
        if let Err(e) = self.keep_team_files(next) {
            log::warn!("file {file}: removed, but {e}");
        }
    }

    /// A request about the team's archived files by member `by` (`None`: the operator), who opens
    /// the team's files with `access`.
    pub(super) fn archive_request(&mut self, by: Option<&str>, access: Access, req: Admin) -> Handled {
        match req {
            Admin::SetArchived { file, archived } => self
                .set_archived(by, access, &file, archived)
                .map_or_else(|reason| AdminReply::Failed { reason }.into(), |()| AdminReply::Done.into()),
            _ => AdminReply::Failed { reason: NEEDS_KEY.into() }.into(),
        }
    }

    /// Archive `file` or bring it back, asked by member `by` (`None`: the operator) with
    /// `access`.
    fn set_archived(&mut self, by: Option<&str>, access: Access, file: &str, archived: bool) -> Result<(), String> {
        let marks = self.team_files()?;
        match by {
            None if !self.files.contains_key(file) => return Err(NOT_KEPT.into()),
            None => {}
            Some(_) if !self.team_file(file) => return Err(NOT_TEAM_FILE.into()),
            Some(_) if access != Access::Edit => return Err(EDITORS_ONLY.into()),
            Some(_) => {}
        }
        if marks.archived(file) == archived {
            return Ok(());
        }
        let mut next = marks.clone();
        let by = by.unwrap_or(OPERATOR);
        if archived {
            next.archived.insert(file.to_string(), Archived { at: now(), by: by.to_string() });
        } else {
            next.archived.remove(file);
        }
        self.keep_team_files(next)?;
        log::info!("event={} file={file} by={by}", if archived { "file_archived" } else { "file_restored" });
        Ok(())
    }
}
