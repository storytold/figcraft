//! The team list (`team_files`): everyone who reaches the server sees the files shared from it now
//! and opens them with a team link, one per file, that the server makes the first time someone
//! asks for it and keeps (its token readable, unlike other links') while the file stays shared. A
//! file is shared while a link of its own (not a team link) has a join code and hasn't expired: Share ▸ Start sharing
//! makes such links, Stop sharing revokes them, and with the last of them the team links go too
//! (whoever joined with one is disconnected, as with the links themselves). With `team_publish`,
//! anyone who reaches the server may also publish without the key: such a file is on the list
//! from the start until it is removed.
//!
//! With `members`, the list is for the team's members (see `members`): each opens its files with a
//! key of their own and their own access, and the list, its team links and publishing without the
//! key are closed to everyone else. A file private to a member (see `privacy`) is on the list only
//! for them (and the server key): to everyone else it is as if it weren't.

use figcraft_collab::message::{MAX_TEAM, TeamFile};

use super::members::MEMBERS_ONLY;
use super::privacy::Viewer;
use super::{Access, AdminReply, Entry, LINKS, Link, NewLink, OpenFile, Store, TeamToken, new_link, now, write_json};

/// What a server without a team list answers.
pub const NO_TEAM: &str = "this server keeps no team list (its operator can turn one on with team_files)";

/// What asking for the link of a file that isn't shared now answers.
pub const NOT_SHARED: &str = "this file isn't shared now (its owner stopped sharing it, or removed it)";

/// Why a member's key doesn't open a file: it isn't on the team list now, or it is private to
/// someone else (the same words, so nobody learns a private file is there).
pub const NOT_LISTED: &str = "this file isn't on the team list now (it may have been removed, or its sharing stopped)";

/// The label of a team link (as `figcraft-server links list` shows it).
fn label(access: Access) -> String {
    format!("Team ({})", access.id())
}

/// Whether `link` puts its file on the team list while it hasn't expired: a link of the file's own
/// (not a team link) with a join code.
fn lists(link: &Link) -> bool {
    link.team.is_none() && link.code.is_some()
}

/// Whether `entry` is shared at `today` (seconds since 1970): it was published for the team list,
/// or a link of its own that hasn't expired has a join code.
pub(super) fn shared(entry: &Entry, today: u64) -> bool {
    entry.meta.team || entry.links.iter().any(|l| lists(l) && l.expired(today).is_none())
}

impl Store {
    /// With members: when the next link that keeps a file on the team list expires (seconds since
    /// 1970), so [`expired_off_list`](Self::expired_off_list) is asked then.
    pub(super) fn listing_expires_at(&self) -> Option<u64> {
        if !self.cfg.hosting.members {
            return None;
        }
        let after = self.listing_checked;
        let links = self.files.values().filter(|e| !e.meta.team).flat_map(|e| &e.links);
        links.filter(|l| lists(l)).filter_map(|l| l.expires).filter(|&at| at > after).min()
    }

    /// With members: the files that left the team list since this was last asked because their
    /// links expired. The members in them by their keys are disconnected, as when sharing stops.
    pub(super) fn expired_off_list(&mut self) -> Vec<String> {
        let today = self.today();
        let since = std::mem::replace(&mut self.listing_checked, today);
        if !self.cfg.hosting.members {
            return Vec::new();
        }
        let expired_now = |l: &Link| lists(l) && l.expires.is_some_and(|at| since < at && at <= today);
        self.files.iter().filter(|(_, e)| !shared(e, today) && e.links.iter().any(expired_now)).map(|(id, _)| id.clone()).collect()
    }

    /// The files shared now as `viewer` sees them, most recently changed first (at most
    /// [`MAX_TEAM`]).
    pub(super) fn team(&self, viewer: Viewer, open: &dyn Fn(&str) -> Option<OpenFile>) -> AdminReply {
        let Some(access) = self.cfg.hosting.team else { return AdminReply::Failed { reason: NO_TEAM.into() } };
        self.team_with(access, viewer, open)
    }

    /// [`team`](Self::team) for someone who opens its files with `access` (a team member). The
    /// files private to someone else are left out; when that can't be told, only the server key
    /// gets a list.
    pub(super) fn team_with(&self, access: Access, viewer: Viewer, open: &dyn Fn(&str) -> Option<OpenFile>) -> AdminReply {
        if self.cfg.hosting.team.is_none() {
            return AdminReply::Failed { reason: NO_TEAM.into() };
        }
        if viewer != Viewer::Operator
            && let Err(reason) = self.team_files()
        {
            return AdminReply::Failed { reason };
        }
        let today = self.today();
        let seen = |id: &str| self.hidden(id, viewer).is_ok_and(|hidden| !hidden);
        let mut files: Vec<TeamFile> = self
            .files
            .iter()
            .filter(|(id, e)| shared(e, today) && seen(id))
            .map(|(id, e)| TeamFile { file: self.info(id, e, open(id)), access })
            .collect();
        files.sort_by(|a, b| b.file.updated.cmp(&a.file.updated).then_with(|| a.file.name.cmp(&b.file.name)));
        files.truncate(MAX_TEAM);
        AdminReply::Team { web: self.cfg.hosting.web.clone(), files }
    }

    /// The link the team joins `file` with: made now when it has none with the team list's access.
    /// It replaces a team link made with another access before the operator changed the setting
    /// (that took a restart, so nobody is in the file with it).
    pub(super) fn team_link(&mut self, file: &str) -> Result<NewLink, String> {
        if self.cfg.hosting.members {
            return Err(MEMBERS_ONLY.into());
        }
        let access = self.cfg.hosting.team.ok_or(NO_TEAM)?;
        // A private file is on nobody's list without a member's key (nor is any while that can't
        // be told).
        if self.hidden(file, Viewer::Anyone).unwrap_or(true) {
            return Err(NOT_SHARED.into());
        }
        let max = self.cfg.max_links;
        let path = self.dir(file).join(LINKS);
        let today = self.today();
        let entry = self.files.get_mut(file).filter(|e| shared(e, today)).ok_or(NOT_SHARED)?;
        let made = entry.links.iter().find_map(|l| match &l.team {
            Some(TeamToken(token)) if l.access == access => Some(NewLink { link: l.info(file), token: token.clone() }),
            _ => None,
        });
        if let Some(made) = made {
            return Ok(made);
        }
        // Made before the list changes: a failure leaves the links as they were.
        let (mut link, token) = new_link(access, &label(access), now())?;
        let before = entry.links.clone();
        entry.links.retain(|l| l.team.is_none());
        if entry.links.len() >= max {
            entry.links = before;
            return Err(format!("a file has at most {max} links: revoke one first"));
        }
        link.team = Some(TeamToken(token.clone()));
        entry.links.push(link.clone());
        if let Err(e) = write_json(&path, &entry.links) {
            entry.links = before;
            return Err(format!("couldn't keep the team link: {e}"));
        }
        log::info!("event=team_link file={file} link={}", link.id);
        Ok(NewLink { link: link.info(file), token })
    }

    /// At startup: the team links the list doesn't hand out now (it is off, gives another access,
    /// or is for the team's members) are removed for good, so setting `team_files` back doesn't
    /// bring them back. Nobody keeps a team link's token for later (a team list link names none),
    /// so nothing is lost: the next join makes a new one. One that can't be removed stays refused
    /// at the door, and the operator is told.
    pub(super) fn drop_stale_team_links(&mut self) {
        let team = if self.cfg.hosting.members { None } else { self.cfg.hosting.team };
        let stale = |l: &super::Link| l.team.is_some() && team != Some(l.access);
        let files: Vec<String> = self.files.iter().filter(|(_, e)| e.links.iter().any(stale)).map(|(id, _)| id.clone()).collect();
        for file in files {
            let path = self.dir(&file).join(LINKS);
            let Some(entry) = self.files.get_mut(&file) else { continue };
            entry.links.retain(|l| !stale(l));
            if let Err(e) = write_json(&path, &entry.links) {
                self.note(format!(
                    "file {file}: its old team links couldn't be removed ({e}); they are refused, but would work again if team_files were set back to their access"
                ));
            }
        }
    }

    /// `file` stopped being shared (a link was revoked): revoke its team links too. The ids
    /// revoked (whoever joined with them is disconnected); none while it is still shared.
    pub(super) fn team_unshared(&mut self, file: &str) -> Vec<String> {
        let path = self.dir(file).join(LINKS);
        let today = self.today();
        let Some(entry) = self.files.get_mut(file).filter(|e| !shared(e, today)) else { return Vec::new() };
        let gone: Vec<String> = entry.links.iter().filter(|l| l.team.is_some()).map(|l| l.id.clone()).collect();
        if gone.is_empty() {
            return gone;
        }
        let before = entry.links.clone();
        entry.links.retain(|l| l.team.is_none());
        if let Err(e) = write_json(&path, &entry.links) {
            // Still refused at the door ([`team_admits`]) while the file isn't shared.
            log::error!("file {file}: its team links couldn't be revoked: {e}");
            entry.links = before;
            return Vec::new();
        }
        log::info!("revoked the team links of file {file}: it isn't shared now");
        gone
    }
}

/// Whether link `at` of `entry` lets people in, on a server whose team list gives `team` (`None`
/// too when the list is for the team's members): a team link only while the list is on with its
/// access and the file is shared at `today` and not `hidden` (private, or whether it is can't be
/// told); any other link always (its own expiry is checked apart).
pub(super) fn team_admits(team: Option<Access>, entry: &Entry, at: usize, today: u64, hidden: bool) -> bool {
    entry.links.get(at).is_some_and(|l| l.team.is_none() || (team == Some(l.access) && shared(entry, today) && !hidden))
}
