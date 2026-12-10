use figcraft_collab::message::{Membership, TeamInfo};
use figcraft_collab_net::hub::about_members;

use super::journal::flush_log;
use super::members::MEMBERS_ONLY;
use super::privacy::{NO_PRIVACY, Viewer, about_privacy};
use super::projects::{NO_PROJECTS, about_projects};
use super::team::{NOT_LISTED, shared, team_admits};
use super::{
    Access, Action, Admin, AdminReply, Admission, BUSY_ADMIN, BUSY_DOWNLOADS, Backend, ClientMsg, Closing, Handled, HostInfo, IpAddr, LibraryReply,
    LibraryReq, OpenFile, PluginReply, PluginReq, Server, Store, disk, hash, now, same_secret,
};

/// Whether `req` changes the server's files (a write, a removal or a join code's stretching):
/// such requests count against the address's budget ([`Action::Admin`]); looking doesn't.
fn changes_files(req: &Admin) -> bool {
    !matches!(
        req,
        Admin::Files
            | Admin::Links { .. }
            | Admin::Listing
            | Admin::Reports
            | Admin::Blocked
            | Admin::Owned { .. }
            | Admin::RemovePeer { .. }
            | Admin::Team
            | Admin::Members
            | Admin::Invites
            | Admin::Web
    )
}

impl Store {
    /// Revoke link `link` of `file`, and the file's team links once it isn't shared any more:
    /// whoever joined with any of them is disconnected, and so are the team's members in it when it
    /// left the team list.
    fn revoke_all(&mut self, file: String, link: String) -> Handled {
        match self.revoke(&file, &link) {
            Ok(()) => {
                let mut revoked = vec![(file.clone(), link)];
                revoked.extend(self.team_unshared(&file).into_iter().map(|l| (file.clone(), l)));
                let unlisted = if self.cfg.hosting.members && !self.team_file(&file) { vec![file] } else { Vec::new() };
                Handled { revoked, unlisted, ..Handled::from(AdminReply::Done) }
            }
            Err(reason) => AdminReply::Failed { reason }.into(),
        }
    }
}

impl Backend for Store {
    fn admit(&mut self, file: &str, token: &str) -> Result<Admission, String> {
        let members = self.cfg.hosting.members;
        // The team's members join with their keys: team links don't let anyone in then.
        let (team, today) = (if members { None } else { self.cfg.hosting.team }, self.today());
        // Looked up whatever the token is, so timing doesn't tell a link from a key.
        let member = self.member_by_key(token);
        // Whom the file is private to: a key (or a team link) opens it only for them. While that
        // can't be told, no key or team link opens any file (its own links still do).
        let private = self.team_files().map(|t| t.private_to(file).map(str::to_string));
        let entry = match self.entry(file) {
            Ok(entry) => entry,
            // A member's key is refused every file it doesn't open in the same words, so a file
            // that isn't on the server reads like one private to someone else or off the list.
            Err(_) if member.is_some() => return Err(private.err().unwrap_or_else(|| NOT_LISTED.into())),
            Err(why) => return Err(why),
        };
        let hidden = !matches!(private, Ok(None));
        let link = Self::link_of(entry, token).filter(|&i| team_admits(team, entry, i, today, hidden)).and_then(|i| entry.links.get(i));
        if let Some(l) = link {
            return match l.expired(today) {
                Some(why) => Err(why),
                None => Ok(Admission { access: l.access, link: Some(l.id.clone()), member: None }),
            };
        }
        match member {
            // Another member's private file is answered as one that isn't on the list.
            Some((member, access)) if shared(entry, today) => match private {
                Ok(Some(to)) if to != member.id => Err(NOT_LISTED.into()),
                Ok(_) => Ok(Admission { access, link: None, member: Some(member) }),
                Err(why) => Err(why),
            },
            Some(_) => Err(NOT_LISTED.into()),
            None if members => Err("this link or key isn't valid (it may have been revoked, or you were removed from the team)".into()),
            None => Err("this link isn't valid (it may have been revoked)".into()),
        }
    }

    fn open(&mut self, file: &str) -> Result<Server, String> {
        self.load(file).map_err(|e| {
            let why = format!("file {file} can't be opened: {e}");
            log::error!("{why}");
            self.note(why);
            "this file can't be opened on the server (its data is damaged); tell the server's owner".to_string()
        })
    }

    fn changed(&mut self, file: &str, server: &mut Server) {
        let journal = server.take_journal();
        if journal.is_empty() {
            return;
        }
        let (after, max_bytes) = (self.cfg.compact_after, self.cfg.compact_bytes);
        let Some(e) = self.files.get_mut(file) else { return };
        let Some(log) = e.log.as_mut() else { return };
        for j in &journal {
            match disk::record(j) {
                Ok(r) => log.pending.extend(r),
                Err(err) => log::error!("file {file}: a change couldn't be logged: {err}"),
            }
        }
        // A refusal changes nothing in the document: it counts toward the log's size (bytes), but
        // not toward the entries that make a snapshot rewrite worthwhile.
        log.entries += journal.iter().filter(|j| !matches!(j, figcraft_collab::Journal::Refused { .. })).count();
        if journal.iter().any(super::is_branch_journal) {
            log.branch_dirty = true;
        }
        log.dirty = true;
        e.meta.updated = now();
        if log.entries >= after || log.bytes + log.pending.len() as u64 >= max_bytes {
            // The snapshot holds what's pending too.
            self.compact(file, server);
        }
    }

    fn flush(&mut self) -> Vec<String> {
        self.flush_all()
    }

    fn room(&mut self, file: &str, server: &Server, bytes: usize) -> Result<(), String> {
        self.room_for(file, server, bytes as u64)
    }

    fn idle(&mut self, file: &str, server: &mut Server) -> bool {
        let mut synced = false;
        let compact = self.files.get_mut(file).is_some_and(|entry| {
            let snapshot_seq = entry.meta.seq;
            entry.log.as_mut().is_some_and(|log| {
                // Issued client ids and refusals are durable in the log; edits (on main or
                // shared branches) need a new snapshot. Still try a snapshot if syncing failed.
                synced = flush_log(file, log).is_ok();
                !synced || (log.dirty && (server.seq() > snapshot_seq || log.branch_dirty))
            })
        });
        if compact {
            self.compact(file, server);
        }
        // It closes anyway, with its state in the snapshot and durable log.
        self.cut_short.retain(|f| f != file);
        let log = self.files.get_mut(file).and_then(|e| e.log.take());
        // Kept loaded a while, when its log was sound: a join soon after reads and rewrites
        // nothing (#1074). The hub drops its room as this returns: the session moves here.
        if let Some(log) = log.filter(|l| synced && l.pending.is_empty()) {
            let left = std::mem::replace(server, Server::new(figcraft_collab::Document::new(""), "", self.cfg.core));
            self.park(file, left, log);
        }
        // Everyone just left: idle time counts from now.
        self.touch(file);
        true
    }

    fn wake_at(&self) -> Option<std::time::Instant> {
        let in_secs = |at: u64| std::time::Duration::from_secs(at.saturating_sub(self.today()));
        let listing = self.listing_expires_at().and_then(|at| std::time::Instant::now().checked_add(in_secs(at)));
        self.unpark_at().into_iter().chain(listing).min()
    }

    fn wake(&mut self) -> Vec<String> {
        self.unpark_due();
        self.expired_off_list()
    }

    fn stop(&mut self, open: Vec<(&str, &mut Server)>) {
        self.write_usage(true);
        self.flush_all();
        // The open times not written yet (they are written at most hourly while files are used).
        let unwritten: Vec<String> = self.files.iter().filter(|(_, e)| e.meta.opened > e.opened_written).map(|(id, _)| id.clone()).collect();
        for file in unwritten {
            self.write_opened(&file);
        }
        for (file, server) in open {
            if self.files.get(file).and_then(|e| e.log.as_ref()).is_some_and(|l| l.dirty) {
                self.compact(file, server);
            }
        }
    }

    fn manage(&mut self, key: &str) -> Result<(), String> {
        // Both sides are SHA-256 digests, so the comparison sees equal lengths whatever was sent.
        match same_secret(&hash(key), &hash(&self.key)) {
            true => Ok(()),
            false if self.cfg.hosting.open => {
                Err("wrong server key (this server is open to the public: publish without a key, with an up-to-date FigCraft)".into())
            }
            false => Err("wrong server key".into()),
        }
    }

    fn connect(&mut self, ip: IpAddr) -> Result<(), String> {
        if now() >= self.next_sweep {
            self.sweep();
            self.write_usage(false);
        }
        if self.blocked.contains(&ip) {
            return Err("this server doesn't accept connections from your address".into());
        }
        if !self.abuse.allow(ip, Action::Connect, self.clock()) {
            return Err("too many connections from your address lately: wait a minute and try again".into());
        }
        Ok(())
    }

    fn message(&mut self, ip: IpAddr, msg: &ClientMsg) -> bool {
        // Cursors and cursor chat (many people behind one address each send ~30 a second while
        // they move) have a budget of their own, beside everything else.
        let what = if matches!(msg, ClientMsg::Presence(_) | ClientMsg::Signal(_) | ClientMsg::Ping) { Action::Presence } else { Action::Message };
        self.abuse.allow(ip, what, self.clock())
    }

    fn hosting(&mut self, file: &str) -> Option<HostInfo> {
        Some(self.host_info(Some(file)))
    }

    fn open_hosting(&mut self, _ip: IpAddr, file: &str, owner: &str) -> Result<HostInfo, String> {
        if file.is_empty() && owner.is_empty() {
            return Ok(self.host_info(None));
        }
        if !self.owns(file, owner) {
            return Err("that owner token doesn't manage a file of that id here (it may have been removed or expired)".into());
        }
        Ok(self.host_info(Some(file)))
    }

    fn hosted(&mut self, ip: IpAddr, owns: Option<&str>, req: Admin, open: &dyn Fn(&str) -> Option<OpenFile>) -> Handled {
        let failed = |reason: &str| Handled::from(AdminReply::Failed { reason: reason.to_string() });
        let file = match &req {
            // A team with members publishes and lists its files on its members' connections.
            Admin::Publish { .. } | Admin::Team if self.cfg.hosting.members => return failed(MEMBERS_ONLY),
            // A workspace for the team: published straight to the team list, kept as with the key.
            Admin::Publish { name, snapshot } if self.cfg.hosting.team_publish => {
                if !self.abuse.allow(ip, Action::Admin, self.clock()) {
                    log::info!("event=refused ip={ip} reason=admin_per_address");
                    return failed(BUSY_ADMIN);
                }
                return match self.publish_team(name, snapshot) {
                    Ok((file, edit, view, owner)) => AdminReply::Hosted { file, edit, view, owner, expires: None }.into(),
                    Err(e) => {
                        log::info!("event=publish_refused ip={ip} reason={e:?}");
                        failed(&e)
                    }
                };
            }
            Admin::Publish { name, snapshot } => {
                return match self.publish_open(ip, name, snapshot) {
                    Ok((file, edit, view, owner)) => {
                        let expires = self.files.get(&file.id).and_then(|e| self.expires(&e.meta));
                        AdminReply::Hosted { file, edit, view, owner, expires }.into()
                    }
                    Err(e) => {
                        log::info!("event=publish_refused ip={ip} reason={e:?}");
                        Handled::from(AdminReply::Failed { reason: e })
                    }
                };
            }
            Admin::Owned { files } => return self.owned(files).into(),
            // A team's projects, private and archived files are its members' (on their connections).
            r if about_projects(r) => return failed(if self.cfg.hosting.members { MEMBERS_ONLY } else { NO_PROJECTS }),
            r if about_privacy(r) => return failed(if self.cfg.hosting.members { MEMBERS_ONLY } else { NO_PRIVACY }),
            // Anyone who reaches the server, when its operator turned the team list on.
            Admin::Team => return self.team(Viewer::Anyone, open).into(),
            // Anyone who reaches the server: every embed code of its files points there.
            Admin::Web => return AdminReply::Web { web: self.cfg.hosting.web.clone() }.into(),
            Admin::Links { file }
            | Admin::CreateLink { file, .. }
            | Admin::CreateExpiringLink { file, .. }
            | Admin::Revoke { file, .. }
            | Admin::Rename { file, .. }
            | Admin::Code { file, .. }
            | Admin::Remove { file } => file,
            _ => return failed("that needs the server key"),
        };
        if owns != Some(file.as_str()) {
            return failed("an owner token manages only its own file");
        }
        self.admin(ip, req, open)
    }

    fn report(&mut self, file: &str, link: Option<&str>, ip: IpAddr, reason: &str) -> Result<(), String> {
        self.keep_report(file, link, ip, reason)
    }

    fn admin(&mut self, ip: IpAddr, req: Admin, open: &dyn Fn(&str) -> Option<OpenFile>) -> Handled {
        let failed = |reason: String| Handled::from(AdminReply::Failed { reason });
        // The operator as the team's top admin (the hub sends the members' requests to
        // `team_request` itself, with who is online; on the data directory nobody is).
        if about_members(&req) || about_projects(&req) || about_privacy(&req) {
            return self.team_request(ip, None, req, open, &|_| false);
        }
        if changes_files(&req) && !self.abuse.allow(ip, Action::Admin, self.clock()) {
            log::info!("event=refused ip={ip} reason=admin_per_address");
            return failed(BUSY_ADMIN.into());
        }
        match req {
            Admin::Publish { name, snapshot } => match self.publish(&name, &snapshot) {
                Ok((file, edit, view)) => AdminReply::Published { file, edit, view }.into(),
                Err(e) => failed(e),
            },
            Admin::Files => AdminReply::Files(self.list(open)).into(),
            Admin::Links { file } => self.links(&file).map_or_else(failed, |l| AdminReply::Links(l).into()),
            Admin::CreateLink { file, access, label } => {
                self.create_link(&file, access, &label, None).map_or_else(failed, |l| AdminReply::Link(l).into())
            }
            Admin::CreateExpiringLink { file, access, label, expires } => {
                self.create_link(&file, access, &label, Some(expires)).map_or_else(failed, |l| AdminReply::Link(l).into())
            }
            Admin::Revoke { file, link } => self.revoke_all(file, link),
            Admin::Rename { file, name } => self.rename(&file, &name).map_or_else(failed, |()| AdminReply::Done.into()),
            Admin::Listing => AdminReply::Listing(self.listing(open)).into(),
            Admin::Reports => AdminReply::Reports(self.reports.clone()).into(),
            Admin::Block { ip } => match self.block(&ip, true) {
                Ok(ip) => Handled { blocked: Some(ip), ..Handled::from(AdminReply::Done) },
                Err(e) => failed(e),
            },
            Admin::Unblock { ip } => self.block(&ip, false).map_or_else(failed, |_| AdminReply::Done.into()),
            Admin::Blocked => AdminReply::Blocked(self.blocked()).into(),
            // Answered above.
            Admin::Members
            | Admin::Invite { .. }
            | Admin::Invites
            | Admin::RevokeInvite { .. }
            | Admin::SetMember { .. }
            | Admin::RemoveMember { .. }
            | Admin::RenameMember { .. }
            | Admin::TeamProjects
            | Admin::CreateProject { .. }
            | Admin::RenameProject { .. }
            | Admin::RemoveProject { .. }
            | Admin::MoveFile { .. }
            | Admin::PublishInto { .. }
            | Admin::LinkDevice { .. }
            | Admin::SetPrivate { .. }
            | Admin::SetArchived { .. } => self.team_request(ip, None, req, open, &|_| false),
            Admin::Code { file, token } => self.set_code(&file, &token).map_or_else(failed, |code| AdminReply::Code { code }.into()),
            Admin::Owned { files } => self.owned(&files).into(),
            Admin::Team => self.team(Viewer::Operator, open).into(),
            Admin::Web => AdminReply::Web { web: self.cfg.hosting.web.clone() }.into(),
            // The hub removes people itself (it knows who is connected); it never asks the store.
            Admin::RemovePeer { .. } => failed("removing someone from a file is done by the server's hub".into()),
            Admin::Remove { file } => {
                if !self.files.contains_key(&file) {
                    return failed("this file isn't on the server (it may have been removed)".into());
                }
                let reply = match self.remove(&file) {
                    Ok(()) => AdminReply::Done,
                    Err(reason) => AdminReply::Failed { reason },
                };
                Handled { reply, removed: Some(file), ..Handled::from(AdminReply::Done) }
            }
        }
    }

    fn library(&mut self, ip: IpAddr, file: &str, access: Access, req: LibraryReq) -> LibraryReply {
        let failed = |reason: String| LibraryReply::Failed { reason };
        match req {
            LibraryReq::Fetch { have, usage } => {
                if let Some(u) = usage
                    && let Err(e) = self.report_usage(file, u)
                {
                    log::warn!("file {file}: a library usage report couldn't be kept: {e}");
                }
                self.fetch_library(ip, file, have).unwrap_or_else(failed)
            }
            LibraryReq::Publish { .. } if access != Access::Edit => {
                failed("you can only view this file: publishing its library needs an edit link".into())
            }
            LibraryReq::Publish { archive } => {
                self.publish_library(file, &archive).map_or_else(failed, |version| LibraryReply::Published { version })
            }
            LibraryReq::Usage => self.library_usage(file).map_or_else(failed, LibraryReply::Usage),
            LibraryReq::ReportDetached(d) => self.report_detached(file, d).map_or_else(failed, |()| LibraryReply::Noted),
            LibraryReq::Detached => self.library_detached(file).map_or_else(failed, LibraryReply::Detached),
            LibraryReq::ReportInserted(d) => self.report_inserted(file, d).map_or_else(failed, |()| LibraryReply::Noted),
            LibraryReq::Actions => self.library_actions(file).map_or_else(failed, LibraryReply::Actions),
            LibraryReq::ReportAssets(a) => self.report_assets(file, a).map_or_else(failed, |()| LibraryReply::Noted),
            LibraryReq::Assets => self.library_assets(file).map_or_else(failed, LibraryReply::Assets),
            LibraryReq::ReportAssetActions(a) => self.report_asset_actions(file, a).map_or_else(failed, |()| LibraryReply::Noted),
            LibraryReq::AssetActions => self.library_asset_actions(file).map_or_else(failed, LibraryReply::AssetActions),
        }
    }

    fn plugins(&mut self, ip: IpAddr, publisher: bool, req: PluginReq) -> PluginReply {
        // One address's share first (before everyone's budget is spent or anything is read).
        if let PluginReq::Fetch { id, version } = &req
            && let Some(size) = self.directory.size_of(id, version.as_deref())
            && !self.abuse.allow(ip, Action::Download(usize::try_from(size).unwrap_or(usize::MAX)), self.clock())
        {
            return PluginReply::Failed { reason: BUSY_DOWNLOADS.into() };
        }
        // A rating changes what the server keeps: it counts as such requests do.
        if req.needs_ratings() && !self.abuse.allow(ip, Action::Admin, self.clock()) {
            log::info!("event=refused ip={ip} reason=admin_per_address");
            return PluginReply::Failed { reason: BUSY_ADMIN.into() };
        }
        self.directory.handle(publisher, req)
    }

    fn resolve(&mut self, ip: IpAddr, code: &str) -> Result<(String, String), String> {
        self.resolve_code(ip, code)
    }

    fn resolve_team(&mut self, _ip: IpAddr, file: &str) -> Result<String, String> {
        self.team_link(file).map(|l| l.token)
    }

    fn redeem(&mut self, ip: IpAddr, code: &str, name: &str) -> Result<Membership, String> {
        Store::redeem(self, ip, code, name)
    }

    fn open_team(&mut self, ip: IpAddr, key: &str) -> Result<(String, TeamInfo), String> {
        Store::open_team(self, ip, key)
    }

    fn team_request(
        &mut self,
        ip: IpAddr,
        member: Option<&str>,
        req: Admin,
        open: &dyn Fn(&str) -> Option<OpenFile>,
        online: &dyn Fn(&str) -> bool,
    ) -> Handled {
        Store::team_request(self, ip, member, req, open, online)
    }

    fn closing(&self) -> Closing {
        Closing::Restarting
    }
}
