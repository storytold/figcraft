//! Private and archived team files (`privacy`): with team members on, a file of the team list can
//! be private to one member, so that only they see it on the list and open it with their key, and
//! it can be archived: kept and still opened, but listed apart. A member who may edit makes a file
//! they published (`meta.json` keeps them as its owner) private to themself, and no other file;
//! the member a file is private to gives it back to the team; team admins make any file of the
//! team private to any member, or the team's again; the server key may do all of it, on any file.
//! Making a file private ends the other members' connections into it (in the file and on its team
//! library); people who joined with one of the file's own share links stay, as they hold a link.
//! Members who may edit archive the files they see and bring them back (a private file: only its
//! member, whatever their access), which ends nothing.
//!
//! To every member but its own, a private file is as if it weren't on the team list: it isn't
//! listed, a key doesn't open it, and moving, renaming, archiving or removing it is refused with
//! the words a file that isn't the team's gets, so nobody learns it is there. Without members
//! (a team list open to everyone who reaches the server) a private file isn't listed or opened
//! with a team link either.
//!
//! Kept in `<data>/team-files.json`, written atomically: the member each private file is private
//! to, and when and by whom each archived file was archived, by file id. A removed file drops out
//! of it. When a member leaves the team, the files private to them become the team's again,
//! archived (by them), so nothing is lost and nobody's list fills up with them; when that couldn't
//! be done then (the server stopped between writing `members.json` and `team-files.json`, or
//! `team-files.json` couldn't be read or written), it is done when the store next opens. A
//! `team-files.json` that can't be read, or whose records are incomplete, is reported and left
//! alone: as nobody can tell which files are private, members get no team list and open no team
//! file with their keys until it is restored (the server key still does, and share links still
//! open their files), and nothing is written over it.

use serde::{Deserialize, Serialize};

use super::members::{ADMINS_ONLY, EDITORS_ONLY, MEMBERS, NEEDS_KEY, NOT_TEAM_FILE, OPERATOR};
use super::{Access, Admin, AdminReply, BTreeMap, BTreeSet, Handled, Path, Store, disk, now, write_json};

/// The team's private and archived files.
pub const TEAM_FILES: &str = "team-files.json";

/// What a server without team members answers about private and archived files.
pub const NO_PRIVACY: &str = "private and archived files need team members (members = true)";

/// Why a member who isn't an admin can't make a file someone else published private.
pub const NOT_PUBLISHER: &str = "only the member who published that file, or a team admin, may make it private";

/// Why a file that isn't kept here can't be made private or archived with the server key.
const NOT_KEPT: &str = "this file isn't on the server (it may have been removed)";

/// A request about the team's private and archived files (answered on a member connection, or for
/// the server key as the team's top admin).
pub(super) fn about_privacy(req: &Admin) -> bool {
    matches!(req, Admin::SetPrivate { .. } | Admin::SetArchived { .. })
}

/// The private and archived files as kept in [`TEAM_FILES`]. Both maps are always written, so one
/// that is missing means the file is damaged.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct TeamFiles {
    /// The member each private file is private to, by file id.
    private: BTreeMap<String, String>,
    /// When and by whom each archived file was archived, by file id.
    archived: BTreeMap<String, Archived>,
}

/// When and by whom a file was archived.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Archived {
    /// Seconds since 1970, UTC.
    at: u64,
    /// The member who archived it (or who left the team, for a file that was private to them), or
    /// `operator`.
    by: String,
}

impl TeamFiles {
    /// Why what was read can't be what the server wrote: a record that names no file, or no member.
    fn check(&self) -> Result<(), String> {
        if let Some((file, _)) = self.private.iter().find(|(file, to)| file.is_empty() || to.is_empty()) {
            return Err(format!("the file {file:?} is private to nobody"));
        }
        if let Some((file, _)) = self.archived.iter().find(|(file, a)| file.is_empty() || a.by.is_empty()) {
            return Err(format!("the file {file:?} was archived by nobody"));
        }
        Ok(())
    }

    /// The member `file` is private to (`None`: the whole team's).
    pub(super) fn private_to(&self, file: &str) -> Option<&str> {
        self.private.get(file).map(String::as_str)
    }

    /// `file` is archived.
    pub(super) fn archived(&self, file: &str) -> bool {
        self.archived.contains_key(file)
    }
}

/// Read the private and archived files at `root` (none kept yet: none), or why they can't be read
/// (also when whether it is there can't be told).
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

/// Who looks at the team's files: whom a private file is shown to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Viewer<'a> {
    /// The server key: every file.
    Operator,
    /// A team member (an id): the team's files and their own private ones.
    Member(&'a str),
    /// Anyone who reaches a server whose team list is open to them (no members): the files that
    /// are private to nobody.
    Anyone,
}

impl<'a> Viewer<'a> {
    /// Whoever asks on a request about the team: member `by` (an id), or the server key (`None`).
    pub(super) fn of(by: Option<&'a str>) -> Self {
        by.map_or(Viewer::Operator, Viewer::Member)
    }
}

impl Store {
    /// The private and archived files, or why they can't be read.
    pub(super) fn team_files(&self) -> Result<&TeamFiles, String> {
        self.team_files.as_ref().map_err(|e| format!("the team's private and archived files can't be read on the server ({e}): tell its operator"))
    }

    /// Whether `file` is kept from `viewer` (it is private to someone else), or why that can't be
    /// told. The server key sees every file, whatever is kept.
    pub(super) fn hidden(&self, file: &str, viewer: Viewer) -> Result<bool, String> {
        if viewer == Viewer::Operator {
            return Ok(false);
        }
        Ok(match (self.team_files()?.private_to(file), viewer) {
            (None, _) => false,
            (Some(to), Viewer::Member(me)) => to != me,
            (Some(_), _) => true,
        })
    }

    /// Whether `viewer` finds `file` on the team list: why not, when not. Another member's private
    /// file is answered as one that isn't the team's.
    pub(super) fn sees(&self, file: &str, viewer: Viewer) -> Result<(), String> {
        if !self.team_file(file) || self.hidden(file, viewer)? {
            return Err(NOT_TEAM_FILE.into());
        }
        Ok(())
    }

    /// Whether member `id` published `file`: `meta.json` keeps them as its owner.
    fn published_by(&self, file: &str, id: &str) -> bool {
        self.files.get(file).is_some_and(|e| e.meta.member.as_deref() == Some(id))
    }

    /// Keep `next` as the private and archived files (nothing changes when it can't be written).
    /// What it says about files that are gone is forgotten on the way.
    fn keep_team_files(&mut self, mut next: TeamFiles) -> Result<(), String> {
        // A file skipped at startup (damaged) keeps its marks: it may be restored.
        let kept = |file: &String| self.files.contains_key(file) || self.dir(file).exists();
        next.private.retain(|file, _| kept(file));
        next.archived.retain(|file, _| kept(file));
        write_json(&self.root.join(TEAM_FILES), &next).map_err(|e| format!("couldn't keep the team's private and archived files: {e}"))?;
        self.team_files = Ok(next);
        Ok(())
    }

    /// File `file` was removed: it is neither private nor archived any more. When that can't be
    /// written, the next change forgets it (it is never listed meanwhile: it is gone).
    pub(super) fn forget_team_file(&mut self, file: &str) {
        let Ok(marks) = &self.team_files else { return };
        if marks.private_to(file).is_none() && !marks.archived(file) {
            return;
        }
        let mut next = marks.clone();
        next.private.remove(file);
        next.archived.remove(file);
        if let Err(e) = self.keep_team_files(next) {
            log::warn!("file {file}: removed, but {e}");
        }
    }

    /// Member `id` left the team: the files private to them are the team's again, archived (by
    /// them) unless they were already. When that can't be done (`team-files.json` can't be read,
    /// or written) they stay hidden from everyone but the server key, which can give them back to
    /// the team (`files private FILE off`), until the store next opens
    /// ([`release_departed`](Self::release_departed)).
    pub(super) fn release_private(&mut self, id: &str) {
        let Ok(marks) = &self.team_files else {
            let why = format!(
                "member {id} left the team, but {TEAM_FILES} can't be read: the files private to them stay hidden until it is restored and the server starts again"
            );
            log::warn!("{why}");
            self.note(why);
            return;
        };
        let theirs: Vec<String> = marks.private.iter().filter(|(_, to)| *to == id).map(|(file, _)| file.clone()).collect();
        if theirs.is_empty() {
            return;
        }
        let mut next = marks.clone();
        let at = now();
        for file in &theirs {
            next.private.remove(file);
            next.archived.entry(file.clone()).or_insert_with(|| Archived { at, by: id.to_string() });
        }
        match self.keep_team_files(next) {
            Ok(()) => log::info!("event=private_released member={id} files={}", theirs.len()),
            Err(e) => {
                let why =
                    format!("member {id} left the team, but the {} files private to them couldn't be given back to the team: {e}", theirs.len());
                log::warn!("{why}");
                self.note(why);
            }
        }
    }

    /// As the store opens, with members on: the files private to someone who is no longer in the
    /// team are the team's again, archived, as when they left. That is left to do when the server
    /// stopped between writing `members.json` and `team-files.json` as a member left, or when
    /// `team-files.json` couldn't be read or written then. While either can't be read, or
    /// `members.json` is missing although files are private to members (a team nobody joined has
    /// none: it was lost), nothing is given back, and that is said.
    pub(super) fn release_departed(&mut self) {
        if !self.cfg.hosting.members {
            return;
        }
        let (Ok(marks), Ok(_)) = (&self.team_files, &self.roster) else {
            log::warn!(
                "files private to members who left the team aren't given back to it now: {TEAM_FILES} or {MEMBERS} can't be read (it is, once both are restored and the server starts again)"
            );
            return;
        };
        if !marks.private.is_empty() && !self.root.join(MEMBERS).exists() {
            let why = format!(
                "{MEMBERS} is missing, but files are private to team members: they stay private, and aren't given back to the team, until it is restored and the server starts again"
            );
            log::warn!("{why}");
            self.note(why);
            return;
        }
        let gone: BTreeSet<String> = marks.private.values().filter(|id| self.has_member(id).is_err()).cloned().collect();
        for id in gone {
            log::warn!("member {id} is no longer in the team, but files are still private to them: they are the team's again, archived");
            self.release_private(&id);
        }
    }

    /// A request about the team's private and archived files by member `by` (`None`: the
    /// operator), who opens the team's files with `access` and may be an `admin`.
    pub(super) fn privacy_request(&mut self, by: Option<&str>, access: Access, admin: bool, req: Admin) -> Handled {
        let refused = |reason: String| Handled::from(AdminReply::Failed { reason });
        match req {
            Admin::SetPrivate { file, member } => match self.set_private(by, access, admin, &file, member.as_deref()) {
                Ok(Some(to)) => Handled { private: vec![(file, to)], ..Handled::from(AdminReply::Done) },
                Ok(None) => AdminReply::Done.into(),
                Err(reason) => refused(reason),
            },
            Admin::SetArchived { file, archived } => {
                self.set_archived(by, access, &file, archived).map_or_else(refused, |()| AdminReply::Done.into())
            }
            _ => refused(NEEDS_KEY.into()),
        }
    }

    /// Make `file` private to `member` (`None`: the team's again), asked by member `by` (`None`:
    /// the operator) with `access`, maybe an `admin`. The member it became private to, whose
    /// connections are the only members' that stay in it (`None`: it didn't become private).
    fn set_private(&mut self, by: Option<&str>, access: Access, admin: bool, file: &str, member: Option<&str>) -> Result<Option<String>, String> {
        let before = self.team_files()?.private_to(file).map(str::to_string);
        match by {
            // The server key: any file it keeps.
            None if !self.files.contains_key(file) => return Err(NOT_KEPT.into()),
            None => {}
            // Admins: any file of the team, and any member.
            Some(_) if admin => {
                if !self.team_file(file) {
                    return Err(NOT_TEAM_FILE.into());
                }
            }
            // A member: a file they published, private to themself (with edit access), or their
            // own private file the team's again.
            Some(me) => {
                self.sees(file, Viewer::Member(me))?;
                match member {
                    Some(to) if to != me => return Err(ADMINS_ONLY.into()),
                    Some(_) if before.is_none() && access != Access::Edit => return Err(EDITORS_ONLY.into()),
                    Some(_) if before.is_none() && !self.published_by(file, me) => return Err(NOT_PUBLISHER.into()),
                    _ => {}
                }
            }
        }
        if let Some(to) = member {
            self.has_member(to)?;
        }
        if before.as_deref() == member {
            return Ok(None);
        }
        let mut next = self.team_files()?.clone();
        if let Some(to) = member {
            next.private.insert(file.to_string(), to.to_string());
        } else {
            next.private.remove(file);
        }
        self.keep_team_files(next)?;
        let by = by.unwrap_or(OPERATOR);
        match member {
            Some(to) => log::info!("event=file_private file={file} member={to} by={by}"),
            None => log::info!("event=file_shared file={file} by={by}"),
        }
        Ok(member.map(str::to_string))
    }

    /// Archive `file` or bring it back, asked by member `by` (`None`: the operator) with
    /// `access`.
    fn set_archived(&mut self, by: Option<&str>, access: Access, file: &str, archived: bool) -> Result<(), String> {
        let marks = self.team_files()?;
        let mine = by.is_some_and(|me| marks.private_to(file) == Some(me));
        match by {
            None if !self.files.contains_key(file) => return Err(NOT_KEPT.into()),
            None => {}
            Some(me) => {
                self.sees(file, Viewer::Member(me))?;
                if !mine && access != Access::Edit {
                    return Err(EDITORS_ONLY.into());
                }
            }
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
