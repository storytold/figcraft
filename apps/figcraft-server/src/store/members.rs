//! The team's members (`members`): people who joined with an invitation and hold a key of their
//! own, each with an access to the team's files (edit, comment or view) and maybe an admin. A
//! member's key opens a member connection (the team list, the members, publishing a team file,
//! and for admins inviting people and changing or removing members) and joins any file on the
//! team list with the member's access and under their name. The server key may do everything an
//! admin may, and also demote or remove the last admin. An admin who is removed or stops being one
//! takes back the invitations they made for others; two members never go by the same name.
//!
//! One person uses the team on several devices (computers, browsers) as one member: a link to one
//! more device ([`Admin::LinkDevice`]) is an invitation for that member, which works once and
//! gives them one more key instead of making a member, up to [`MAX_DEVICES`] keys. A member makes
//! one only for themself, working at most [`MAX_DEVICE_LINK_DAYS`]; the server key makes one for
//! any member. A member has one such link at most (a new one takes the place of the one before),
//! and they don't count toward the invitations that work at once. Removing the member ends every
//! key.
//!
//! Kept in `<data>/members.json`, written atomically: the members (id, name, access, admin, when
//! they joined, the SHA-256 of each of their keys and the invitation they came with) and the
//! invitations (id, the SHA-256 of their code, what they give, a label, uses and the most, expiry,
//! when and by whom they were made, and the member a link to one more device is for). Keys and
//! codes are 128 random bits, shown once and never kept; a presented one is hashed and compared
//! with every key's or invitation's hash in constant time. A file that can't be read is reported
//! and left alone: nobody joins or changes the team until it is restored, and nothing is written
//! over it. A file from before several devices, with one `key_sha256` per member, is read as one
//! key each and written in the new form with the next change.

use figcraft_collab::message::{InviteInfo, MAX_DEVICES, MAX_INVITES, MAX_MEMBERS, MemberInfo, Membership, Signal, TeamInfo};

use super::privacy::{NO_PRIVACY, Viewer, about_privacy};
use super::projects::{NO_PROJECTS, about_projects};
use super::team::shared;
use super::{
    Access, Action, Admin, AdminReply, BUSY_ADMIN, Handled, IpAddr, OpenFile, Path, Store, clean_name, disk, hash, is_bidi_control, now, same_secret,
    token, write_json,
};
use serde::{Deserialize, Serialize};

/// The team's members and invitations.
pub const MEMBERS: &str = "members.json";

/// Why a file of the team, or its list, isn't open to someone who has no member's key.
pub const MEMBERS_ONLY: &str = "this team's files are for its members: join with an invitation";

/// What a server without members answers.
pub const NO_MEMBERS: &str = "this server has no team members (its operator can turn them on with members = true)";

/// Why a member's request is refused that only the server key may make.
pub const NEEDS_KEY: &str = "that needs the server key";

/// Why a key isn't let in.
pub const NOT_MEMBER: &str = "that key isn't a team member's (you may have been removed from the team)";

/// Why a member who isn't an admin can't do something.
pub const ADMINS_ONLY: &str = "only the team's admins may do that";

/// Why a member who may only view or comment can't change the team's files.
pub const EDITORS_ONLY: &str = "that needs edit access to the team's files";

/// Why the last admin stays one (the server key may still demote or remove them).
pub const LAST_ADMIN: &str = "the team's last admin can't leave or stop being an admin: make someone else an admin first";

/// Why a code that is no invitation's is refused.
pub const WRONG_INVITE: &str = "that invitation isn't valid (it may have been revoked)";

/// Why invitations are refused while everyone together tried too many wrong codes (see `abuse`).
pub const INVITES_PAUSED: &str = "Joining with invitations is paused on this server for a while (too many wrong codes were tried): try again later";

/// What a member's open connections are told when they end, by why.
pub const REMOVED: &str = "you were removed from the team";
pub const LEFT: &str = "you left the team";
pub const CHANGED: &str = "your access changed: join again";

/// Why a file that isn't on the team list can't be managed on a member connection.
pub const NOT_TEAM_FILE: &str = "that file isn't one of the team's files";

/// Why a link to one more device of a member who has left the team since is refused.
pub const GONE: &str = "that link was for someone who is no longer in the team";

/// Why a member, an admin too, can't make a link to one more device of someone else's: it would
/// sign in whoever opens it as that member.
pub const OTHERS_DEVICE: &str = "only the server's operator may make a device link for someone else";

/// Why the server key, which is no member, names the member a link to one more device is for.
pub const NAME_THE_MEMBER: &str = "the server key isn't a team member: say which member the link to another device is for";

/// How long a link to one more device works unless told (days).
const DEVICE_LINK_DAYS: u64 = 7;

/// The longest a member's own link to one more device may work (days; the server key's may work
/// longer).
pub const MAX_DEVICE_LINK_DAYS: u64 = 30;

/// How far past [`MAX_DEVICE_LINK_DAYS`] a member's link may be asked to work (seconds): an app
/// counts the days from its own clock, which may be ahead of the server's.
const CLOCK_LEEWAY: u64 = 3_600;

/// Why an invitation is refused whose expiry is now or before.
const PAST: &str = "that expiry is in the past: an invitation must stop working later than now";

/// Why a member who uses the team on the most devices gets no more: told to them (`you`), or about
/// them, `name`, to whoever asked for the link.
fn too_many_devices(you: bool, name: &str) -> String {
    match you {
        true => format!(
            "you already use the team on {MAX_DEVICES} devices, the most one member may: to start over, ask an admin to remove you and invite you again"
        ),
        false => format!(
            "{name} already uses the team on {MAX_DEVICES} devices, the most one member may: to start over, remove them and invite them again"
        ),
    }
}

/// The label of a link to one more device of member `name`.
fn device_label(name: &str) -> String {
    format!("Another device for {name}")
}

/// Who made an invitation when it wasn't a member.
pub(super) const OPERATOR: &str = "operator";

/// The team as kept in [`MEMBERS`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Roster {
    #[serde(default)]
    members: Vec<Member>,
    #[serde(default)]
    invites: Vec<Invitation>,
}

/// A member: their key is never kept, only its SHA-256.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Member {
    id: String,
    name: String,
    access: Access,
    admin: bool,
    /// When they joined (seconds since 1970, UTC).
    joined: u64,
    /// SHA-256 of each of their keys, hex: one per device they use the team on, at most
    /// [`MAX_DEVICES`]. A file from before several devices kept one, as `key_sha256`.
    #[serde(alias = "key_sha256", deserialize_with = "one_or_more")]
    keys: Vec<String>,
    /// The invitation they joined with.
    via: String,
}

/// A member's `keys` as they are written (a list), or as a file from before several devices kept
/// them (one hash).
fn one_or_more<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<String>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Keys {
        One(String),
        More(Vec<String>),
    }
    Ok(match Keys::deserialize(d)? {
        Keys::One(key) => vec![key],
        Keys::More(keys) => keys,
    })
}

impl Member {
    fn info(&self, online: bool) -> MemberInfo {
        MemberInfo { id: self.id.clone(), name: self.name.clone(), access: self.access, admin: self.admin, joined: self.joined, online }
    }
}

/// An invitation: its code is never kept, only its SHA-256.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Invitation {
    id: String,
    /// SHA-256 of its code, hex.
    code_sha256: String,
    access: Access,
    admin: bool,
    label: String,
    /// How many joined with it, and how many may (0: any number).
    uses: u32,
    max_uses: u32,
    /// When it stops working (seconds since 1970, UTC); `None`: never.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expires: Option<u64>,
    created: u64,
    /// The member who made it, or `operator`.
    by: String,
    /// A link to one more device: the member (an id) whom joining with it gives one more key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    for_member: Option<String>,
}

impl Invitation {
    /// Why it no longer works at `today` (seconds since 1970), if it doesn't.
    fn dead(&self, today: u64) -> Option<String> {
        if let Some(at) = self.expires.filter(|&at| at <= today) {
            return Some(format!("that invitation expired on {}: ask for a new one", figcraft_collab::message::utc_date(at)));
        }
        (self.max_uses > 0 && self.uses >= self.max_uses).then(|| "that invitation was used up: ask for a new one".to_string())
    }

    /// Made by member `id` for someone else (not a link to one more device of their own): such
    /// invitations stop working when their maker stops being an admin.
    fn made_for_others(&self, id: &str) -> bool {
        self.by == id && self.for_member.as_deref() != Some(id)
    }

    /// As a reply shows it, with its `code` only when it was just made.
    fn info(&self, code: String) -> InviteInfo {
        InviteInfo {
            id: self.id.clone(),
            code,
            access: self.access,
            admin: self.admin,
            label: self.label.clone(),
            uses: self.uses,
            max_uses: self.max_uses,
            expires: self.expires,
            created: self.created,
        }
    }
}

/// Read the team at `root` (none kept yet: an empty one), or why it can't be read (also when
/// whether it is there can't be told).
pub(super) fn load(root: &Path) -> Result<Roster, String> {
    let path = root.join(MEMBERS);
    if !path.try_exists().map_err(|e| format!("{MEMBERS} can't be read ({e})"))? {
        return Ok(Roster::default());
    }
    disk::read_capped(&path, 16 << 20).and_then(|b| serde_json::from_slice(&b).map_err(|e| format!("{MEMBERS} is damaged ({e})")))
}

/// A member's name as everyone sees it: trimmed, without control or bidi characters, 1 to 64
/// characters (as long as a renamed cursor's).
fn member_name(s: &str) -> Result<String, String> {
    let name: String = s.chars().filter(|c| !c.is_control() && !is_bidi_control(*c)).collect();
    let name = name.trim();
    if !(1..=Signal::MAX_NAME).contains(&name.chars().count()) {
        return Err(format!("a member's name is 1 to {} characters", Signal::MAX_NAME));
    }
    Ok(name.to_string())
}

/// Whether `req` changes the team or its files: such requests count against the address's budget
/// ([`Action::Admin`]); looking doesn't.
fn changes_team(req: &Admin) -> bool {
    !matches!(req, Admin::Team | Admin::Members | Admin::Invites | Admin::TeamProjects)
}

/// What a member's request is refused with when they may not make it.
fn refused(reason: &str) -> Handled {
    AdminReply::Failed { reason: reason.to_string() }.into()
}

impl Roster {
    /// A new id (12 hex digits), not a member's or an invitation's yet (nor that of a member a
    /// link to one more device is for, who may have left).
    fn new_id(&self) -> Result<String, String> {
        loop {
            let id = format!("{:012x}", token::random()? >> 16);
            let taken = |i: &Invitation| i.id == id || i.for_member.as_deref() == Some(id.as_str());
            if !self.members.iter().any(|m| m.id == id) && !self.invites.iter().any(taken) {
                return Ok(id);
            }
        }
    }

    /// Why invitation `inv` no longer works at `today`, if it doesn't: it expired or was used up,
    /// or it is a link to one more device of a member who has left the team since, or one an admin
    /// made for someone else before only the server key could.
    fn why_dead(&self, inv: &Invitation, today: u64) -> Option<String> {
        let Some(id) = &inv.for_member else { return inv.dead(today) };
        if inv.by != OPERATOR && inv.by != *id {
            return Some(WRONG_INVITE.to_string());
        }
        inv.dead(today).or_else(|| self.at(id).is_err().then(|| GONE.to_string()))
    }

    /// Forget the invitations that no longer work at `today`.
    fn forget_dead(&mut self, today: u64) {
        self.invites = self.invites.iter().filter(|i| self.why_dead(i, today).is_none()).cloned().collect();
    }

    fn admins(&self) -> usize {
        self.members.iter().filter(|m| m.admin).count()
    }

    fn at(&self, id: &str) -> Result<usize, String> {
        self.members.iter().position(|m| m.id == id).ok_or_else(|| "the team has no member with that id".to_string())
    }

    /// Whether no member but `me` goes by `name` (case aside): two people under one name couldn't
    /// be told apart on their cursors and comments.
    fn name_free(&self, name: &str, me: Option<&str>) -> Result<(), String> {
        let taken = |m: &&Member| Some(m.id.as_str()) != me && m.name.to_lowercase() == name.to_lowercase();
        match self.members.iter().find(taken) {
            Some(_) => Err(format!("someone in the team already goes by {name}: choose another name")),
            None => Ok(()),
        }
    }
}

impl Store {
    /// The team, when the operator turned members on and its file could be read.
    fn roster(&self) -> Result<&Roster, String> {
        if !self.cfg.hosting.members {
            return Err(NO_MEMBERS.into());
        }
        self.roster.as_ref().map_err(|e| format!("the team's members can't be read on the server ({e}): tell its operator"))
    }

    /// Keep `next` as the team (nothing changes when it can't be written).
    fn keep_roster(&mut self, next: Roster) -> Result<(), String> {
        write_json(&self.root.join(MEMBERS), &next).map_err(|e| format!("couldn't keep the team's members: {e}"))?;
        self.roster = Ok(next);
        Ok(())
    }

    /// The member one of whose keys `key` is: every key's hash is compared, in constant time, so
    /// timing doesn't tell which one matched.
    fn member_of(&self, key: &str) -> Option<&Member> {
        let roster = self.roster().ok()?;
        let presented = hash(key);
        let mut found = None;
        for m in &roster.members {
            for k in &m.keys {
                if same_secret(&presented, k) {
                    found = Some(m);
                }
            }
        }
        found
    }

    /// The member whose key `token` is, as a hello with it is admitted (`None`: no member's, or
    /// the server has no members): who they are and their access.
    pub(super) fn member_by_key(&self, token: &str) -> Option<(figcraft_collab_net::hub::Member, Access)> {
        let m = self.member_of(token)?;
        Some((figcraft_collab_net::hub::Member { id: m.id.clone(), name: m.name.clone() }, m.access))
    }

    /// The team as a member of it is told: its name, the browser build's address and `me`.
    fn team_info(&self, me: MemberInfo) -> TeamInfo {
        TeamInfo { name: self.cfg.hosting.team_name.clone(), web: self.cfg.hosting.web.clone(), me }
    }

    /// The team's name, when the operator didn't give one: the server's address.
    pub fn name_team(&mut self, address: &str) {
        if self.cfg.hosting.team_name.is_empty() {
            self.cfg.hosting.team_name = address.to_string();
        }
    }

    /// Join the team with an invitation's `code` typed at `ip`, as `name`: the new member's key
    /// (shown this once) and the team. A link to one more device of a member gives that member one
    /// more key instead, whatever `name` is. Wrong codes count against the address as wrong join
    /// codes do (see `abuse`), and nothing is looked up for an address that is locked out.
    pub fn redeem(&mut self, ip: IpAddr, code: &str, name: &str) -> Result<Membership, String> {
        self.roster()?;
        let at = self.clock();
        if let Some(left) = self.abuse.code_locked(ip, at) {
            return Err(format!("Too many wrong codes from your address: try again in {} minutes", left.as_secs() / 60 + 1));
        }
        if !self.abuse.allow(ip, Action::Code, at) {
            return Err("Too many codes tried from your address: wait a minute and try again".into());
        }
        if !self.abuse.codes_open(at) {
            return Err(INVITES_PAUSED.into());
        }
        let presented = hash(code);
        let mut found = None;
        for (i, inv) in self.roster()?.invites.iter().enumerate() {
            if same_secret(&presented, &inv.code_sha256) {
                found = Some(i);
            }
        }
        self.abuse.code_tried(ip, found.is_some(), at);
        let found = found.ok_or(WRONG_INVITE)?;
        let today = self.today();
        let mut next = self.roster()?.clone();
        let inv = next.invites.get(found).ok_or(WRONG_INVITE)?;
        if let Some(why) = next.why_dead(inv, today) {
            return Err(why);
        }
        if let Some(id) = inv.for_member.clone() {
            return self.add_device(ip, next, found, &id);
        }
        let name = member_name(name)?;
        // Only for a code that works: nobody else learns who is in the team.
        next.name_free(&name, None)?;
        let inv = next.invites.get_mut(found).ok_or(WRONG_INVITE)?;
        inv.uses = inv.uses.saturating_add(1);
        let (access, admin, via) = (inv.access, inv.admin, inv.id.clone());
        if next.members.len() >= MAX_MEMBERS {
            return Err(format!("this team is full: it has {MAX_MEMBERS} members, the most it may"));
        }
        let key = token::secret()?;
        let member = Member { id: next.new_id()?, name, access, admin, joined: now(), keys: vec![hash(&key)], via };
        next.members.push(member.clone());
        self.keep_roster(next)?;
        log::info!("event=member_joined member={} invite={} ip={ip}", member.id, member.via);
        Ok(Membership { key, team: self.team_info(member.info(false)) })
    }

    /// Join from `ip` with invitation `found` of `next` (the team as it will be kept), a link to
    /// one more device of member `id`: one more key of theirs (shown this once) and their team.
    fn add_device(&mut self, ip: IpAddr, mut next: Roster, found: usize, id: &str) -> Result<Membership, String> {
        let at = next.at(id).map_err(|_| GONE)?;
        let inv = next.invites.get_mut(found).ok_or(WRONG_INVITE)?;
        inv.uses = inv.uses.saturating_add(1);
        let via = inv.id.clone();
        let m = next.members.get_mut(at).ok_or(GONE)?;
        if m.keys.len() >= MAX_DEVICES {
            return Err(too_many_devices(true, &m.name));
        }
        let key = token::secret()?;
        m.keys.push(hash(&key));
        let (me, devices) = (m.info(false), m.keys.len());
        self.keep_roster(next)?;
        log::info!("event=device_linked member={id} invite={via} devices={devices} ip={ip}");
        Ok(Membership { key, team: self.team_info(me) })
    }

    /// A member connection with `key` from `ip`: the member's id and their team.
    pub fn open_team(&mut self, ip: IpAddr, key: &str) -> Result<(String, TeamInfo), String> {
        self.roster()?;
        let m = self.member_of(key).ok_or(NOT_MEMBER)?;
        let (id, me) = (m.id.clone(), m.info(true));
        log::info!("event=team_opened member={id} ip={ip}");
        Ok((id, self.team_info(me)))
    }

    /// A request about the team from `ip`, by member `by` (`None`: the operator, as its top
    /// admin); `online` tells whether a member has a connection open now.
    pub fn team_request(
        &mut self,
        ip: IpAddr,
        by: Option<&str>,
        req: Admin,
        open: &dyn Fn(&str) -> Option<OpenFile>,
        online: &dyn Fn(&str) -> bool,
    ) -> Handled {
        // Projects, private and archived files are the members': a server without them has none.
        if about_projects(&req) && !self.cfg.hosting.members {
            return refused(NO_PROJECTS);
        }
        if about_privacy(&req) && !self.cfg.hosting.members {
            return refused(NO_PRIVACY);
        }
        let roster = match self.roster() {
            Ok(r) => r,
            Err(e) => return refused(&e),
        };
        // Who asks, as they are now: a member (by id), or the operator (everything).
        let (member, access, admin) = match by {
            None => (None, Access::Edit, true),
            Some(id) => match roster.members.iter().find(|m| m.id == id) {
                Some(m) => (Some(m.id.clone()), m.access, m.admin),
                None => return refused(NOT_MEMBER),
            },
        };
        let me = |id: &str| member.as_deref() == Some(id);
        if changes_team(&req) && !self.abuse.allow(ip, Action::Admin, self.clock()) {
            log::info!("event=refused ip={ip} reason=admin_per_address");
            return refused(BUSY_ADMIN);
        }
        let done = |r: Result<(), String>| r.map_or_else(|reason| refused(&reason), |()| AdminReply::Done.into());
        let viewer = Viewer::of(member.as_deref());
        // Another member's private file is answered as one that isn't the team's.
        let unseen = match &req {
            Admin::Rename { file, .. } | Admin::Remove { file } => self.sees(file, viewer).err(),
            _ => None,
        };
        match req {
            req if about_projects(&req) => self.project_request(member.as_deref(), access, admin, req, open),
            req if about_privacy(&req) => self.privacy_request(member.as_deref(), access, admin, req),
            Admin::Team => self.team_with(access, viewer, open).into(),
            Admin::Members => AdminReply::Members(self.members(online)).into(),
            Admin::Invite { .. } | Admin::Invites | Admin::RevokeInvite { .. } | Admin::SetMember { .. } if !admin => refused(ADMINS_ONLY),
            Admin::Invite { access, admin, label, max_uses, expires } => {
                let by = member.as_deref().unwrap_or(OPERATOR);
                self.invite(by, access, admin, &label, max_uses, expires).map_or_else(|reason| refused(&reason), |i| AdminReply::Invited(i).into())
            }
            Admin::Invites => AdminReply::Invites(self.invites()).into(),
            // Someone else's device: the server key only, for a member who lost theirs.
            Admin::LinkDevice { member: Some(whose), .. } if member.is_some() && !me(&whose) => refused(OTHERS_DEVICE),
            Admin::LinkDevice { member: whose, expires } => {
                // Yourself, unless told; the server key is no member, so it names one.
                let Some(whose) = whose.or_else(|| member.clone()) else { return refused(NAME_THE_MEMBER) };
                let by = member.as_deref().unwrap_or(OPERATOR);
                self.link_device(by, &whose, expires).map_or_else(|reason| refused(&reason), |i| AdminReply::Invited(i).into())
            }
            Admin::RevokeInvite { id } => done(self.revoke_invite(&id)),
            Admin::SetMember { id, access, admin } => self.set_member(&id, access, admin, by.is_none()),
            Admin::RemoveMember { id } | Admin::RenameMember { id, .. } if !admin && !me(&id) => refused(ADMINS_ONLY),
            Admin::RemoveMember { id } => {
                let why = if me(&id) { LEFT } else { REMOVED };
                self.remove_member(&id, why, by.is_none())
            }
            Admin::RenameMember { id, name } => done(self.rename_member(&id, &name)),
            Admin::Publish { .. } | Admin::Rename { .. } if access != Access::Edit => refused(EDITORS_ONLY),
            Admin::Publish { name, snapshot } => match &member {
                Some(id) => self.publish_member(id, &name, &snapshot).map_or_else(|reason| refused(&reason), |f| AdminReply::Files(vec![f]).into()),
                None => refused(NEEDS_KEY),
            },
            Admin::Rename { .. } | Admin::Remove { .. } if unseen.is_some() => refused(unseen.as_deref().unwrap_or(NOT_TEAM_FILE)),
            Admin::Rename { file, name } => done(self.rename(&file, &name)),
            Admin::Remove { .. } if !admin => refused(ADMINS_ONLY),
            Admin::Remove { file } => {
                let reply = self.remove(&file).map_or_else(|reason| AdminReply::Failed { reason }, |()| AdminReply::Done);
                Handled { reply, removed: Some(file), ..Handled::from(AdminReply::Done) }
            }
            _ => refused(NEEDS_KEY),
        }
    }

    /// Whether member `id` is in the team.
    pub(super) fn has_member(&self, id: &str) -> Result<(), String> {
        self.roster()?.at(id).map(|_| ())
    }

    /// `file` is on the team list now.
    pub(super) fn team_file(&self, file: &str) -> bool {
        let today = self.today();
        self.files.get(file).is_some_and(|e| shared(e, today))
    }

    /// The members, admins first, then by name.
    fn members(&self, online: &dyn Fn(&str) -> bool) -> Vec<MemberInfo> {
        let mut list: Vec<MemberInfo> = self.roster().map(|r| r.members.iter().map(|m| m.info(online(&m.id))).collect()).unwrap_or_default();
        list.sort_by(|a, b| b.admin.cmp(&a.admin).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())).then_with(|| a.id.cmp(&b.id)));
        list
    }

    /// The invitations that still work, without their codes, oldest first. A link to one more
    /// device shows its member's access and name as they are now.
    fn invites(&self) -> Vec<InviteInfo> {
        let today = self.today();
        let Ok(r) = self.roster() else { return Vec::new() };
        let info = |i: &Invitation| {
            let mut info = i.info(String::new());
            if let Some(m) = i.for_member.as_ref().and_then(|id| r.members.iter().find(|m| m.id == *id)) {
                (info.access, info.admin, info.label) = (m.access, m.admin, device_label(&m.name));
            }
            info
        };
        r.invites.iter().filter(|i| r.why_dead(i, today).is_none()).map(info).collect()
    }

    /// The team as a new invitation that stops working at `expires` is added to it: with the
    /// invitations that no longer work forgotten, or why it can't stop working then.
    fn before_invitation(&self, expires: Option<u64>) -> Result<Roster, String> {
        let today = self.today();
        if expires.is_some_and(|at| at <= today) {
            return Err(PAST.into());
        }
        let mut next = self.roster()?.clone();
        next.forget_dead(today);
        Ok(next)
    }

    /// Keep invitation `inv` in `next` (from [`before_invitation`](Self::before_invitation)) with a
    /// new id and code: it, with its code (shown this once).
    fn add_invitation(&mut self, mut next: Roster, inv: Invitation) -> Result<InviteInfo, String> {
        let code = token::secret()?;
        let inv = Invitation { id: next.new_id()?, code_sha256: hash(&code), ..inv };
        next.invites.push(inv.clone());
        self.keep_roster(next)?;
        Ok(inv.info(code))
    }

    /// A new invitation made `by` a member (an id) or the operator: it, with its code (shown this
    /// once). Invitations that no longer work are forgotten first.
    fn invite(&mut self, by: &str, access: Access, admin: bool, label: &str, max_uses: u32, expires: Option<u64>) -> Result<InviteInfo, String> {
        let next = self.before_invitation(expires)?;
        // Links to more devices don't count: each member has at most one.
        if next.invites.iter().filter(|i| i.for_member.is_none()).count() >= MAX_INVITES {
            return Err(format!("a team has at most {MAX_INVITES} invitations that work at once: revoke one first"));
        }
        let label: String = clean_name(label).chars().take(100).collect();
        let inv = Invitation {
            id: String::new(),
            code_sha256: String::new(),
            access,
            admin,
            label,
            uses: 0,
            max_uses,
            expires,
            created: now(),
            by: by.to_string(),
            for_member: None,
        };
        let inv = self.add_invitation(next, inv)?;
        log::info!("event=invited invite={} by={by} access={} admin={admin}", inv.id, access.id());
        Ok(inv)
    }

    /// A link to one more device of member `id`, made `by` that member or the operator: it, with
    /// its code (shown this once). It works once, until `expires` (`None`: for
    /// [`DEVICE_LINK_DAYS`]; a member's own at most [`MAX_DEVICE_LINK_DAYS`] from now), and shows
    /// the member's access and name. A member has one such link at most: it takes the place of the
    /// one made for them before, which stops working. Invitations that no longer work are
    /// forgotten first; links to more devices don't count toward [`MAX_INVITES`].
    fn link_device(&mut self, by: &str, id: &str, expires: Option<u64>) -> Result<InviteInfo, String> {
        let today = self.today();
        let expires = expires.unwrap_or_else(|| today.saturating_add(DEVICE_LINK_DAYS * 86_400));
        if by != OPERATOR && expires > today.saturating_add(MAX_DEVICE_LINK_DAYS * 86_400 + CLOCK_LEEWAY) {
            return Err(format!("a link to another device works for at most {MAX_DEVICE_LINK_DAYS} days: choose an earlier expiry"));
        }
        let mut next = self.before_invitation(Some(expires))?;
        let m = next.members.get(next.at(id)?).ok_or("the team has no member with that id")?;
        if m.keys.len() >= MAX_DEVICES {
            return Err(too_many_devices(by == id, &m.name));
        }
        let inv = Invitation {
            id: String::new(),
            code_sha256: String::new(),
            access: m.access,
            admin: m.admin,
            label: device_label(&m.name),
            uses: 0,
            max_uses: 1,
            expires: Some(expires),
            created: now(),
            by: by.to_string(),
            for_member: Some(id.to_string()),
        };
        next.invites.retain(|i| i.for_member.as_deref() != Some(id));
        let inv = self.add_invitation(next, inv)?;
        log::info!("event=device_link invite={} by={by} member={id}", inv.id);
        Ok(inv)
    }

    /// Stop invitation `id` working (whoever joined with it stays a member).
    fn revoke_invite(&mut self, id: &str) -> Result<(), String> {
        let mut next = self.roster()?.clone();
        let at = next.invites.iter().position(|i| i.id == id).ok_or("the team has no invitation with that id")?;
        next.invites.remove(at);
        self.keep_roster(next)?;
        log::info!("event=invite_revoked invite={id}");
        Ok(())
    }

    /// Change member `id`'s access and whether they are an admin: their open connections end (they
    /// join again with what they may do now), and an admin who stops being one takes back the
    /// invitations they made for others. The last admin stays one, unless the `operator` says
    /// otherwise (the server key always manages the team).
    fn set_member(&mut self, id: &str, access: Access, admin: bool, operator: bool) -> Handled {
        let changed = self.roster().and_then(|r| {
            let at = r.at(id)?;
            let m = r.members.get(at).ok_or("the team has no member with that id")?;
            if m.admin && !admin && r.admins() == 1 && !operator {
                return Err(LAST_ADMIN.to_string());
            }
            if (m.access, m.admin) == (access, admin) {
                return Ok(None);
            }
            let mut next = r.clone();
            if m.admin && !admin {
                next.invites.retain(|i| !i.made_for_others(id));
            }
            if let Some(m) = next.members.get_mut(at) {
                (m.access, m.admin) = (access, admin);
            }
            Ok(Some(next))
        });
        match changed {
            Err(reason) => refused(&reason),
            Ok(None) => AdminReply::Done.into(),
            Ok(Some(next)) => match self.keep_roster(next) {
                Err(reason) => refused(&reason),
                Ok(()) => {
                    log::info!("event=member_changed member={id} access={} admin={admin}", access.id());
                    Handled { ended: vec![(id.to_string(), CHANGED.into())], ..Handled::from(AdminReply::Done) }
                }
            },
        }
    }

    /// Take member `id` out of the team: their keys stop working, their open connections (on every
    /// device) end, told `why`, and the invitations they made stop working. The links to more
    /// devices of theirs stop working too: they leave the list at once, and are kept until the
    /// next invitation so that whoever follows one is told why. The files private to them are the
    /// team's again, archived. The last admin stays, unless the `operator` says otherwise.
    fn remove_member(&mut self, id: &str, why: &str, operator: bool) -> Handled {
        let next = self.roster().and_then(|r| {
            let at = r.at(id)?;
            if r.members.get(at).is_some_and(|m| m.admin) && r.admins() == 1 && !operator {
                return Err(LAST_ADMIN.to_string());
            }
            let mut next = r.clone();
            next.members.remove(at);
            next.invites.retain(|i| !i.made_for_others(id));
            Ok(next)
        });
        match next.and_then(|n| self.keep_roster(n)) {
            Err(reason) => refused(&reason),
            Ok(()) => {
                log::info!("event=member_removed member={id}");
                // Nothing of the team's is lost: their private files are the team's again, archived.
                self.release_private(id);
                Handled { ended: vec![(id.to_string(), why.into())], ..Handled::from(AdminReply::Done) }
            }
        }
    }

    /// Member `id`'s name, as everyone sees it from their next join on.
    fn rename_member(&mut self, id: &str, name: &str) -> Result<(), String> {
        let name = member_name(name)?;
        let mut next = self.roster()?.clone();
        let at = next.at(id)?;
        next.name_free(&name, Some(id))?;
        if let Some(m) = next.members.get_mut(at) {
            m.name = name;
        }
        self.keep_roster(next)?;
        log::info!("event=member_renamed member={id}");
        Ok(())
    }
}
