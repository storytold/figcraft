//! Live sessions (milestone M9, step 2 of `docs/collab-protocol.md`): people edit the same file
//! together and see each other's cursors, selections and viewports, and can follow one another.
//!
//! The engine holds what everyone sees ([`Live`]: status, peers and their presence, who you
//! follow) and the `collab.*` commands. The networking lives in a higher layer
//! (`figcraft-collab-net`), which the app installs as a [`LiveLink`]: the engine never opens a
//! socket, so nothing below the UI layer depends on networking. Without a link (the CLI, tests)
//! the commands say live sessions aren't available.
//!
//! Peers, presence and document changes are the wire types of the collaboration core
//! ([`figcraft_collab::message`]). Each participant runs a core [`Client`]: the host's session
//! document is the one it shared, a guest gets the host's file as a new tab from the welcome.
//! Every command, gesture or group on the session document is synced as one batch and is one step
//! of the user's own undo history ([`Session::record`]); undo and redo there take back only the
//! user's own steps ([`figcraft_collab::Client::undo`]). Batches from the host's server are applied
//! through the client and installed with [`Session::apply_remote`], which never touches the undo
//! history. After a dropped connection the client resumes with its id and catches up; what it
//! made meanwhile goes out then.
//!
//! A file can also live on a `figcraft-server`: `collab.publish` uploads the open document and
//! syncs that tab through the server, whose share links let others edit or only view. A view link
//! makes the synced document read-only here (every edit is refused before it is sent; the server
//! refuses it too).
//!
//! Sessions are per document ([`Lives`]): each open document has its own session or none, several
//! run at once (host one file, join another, publish a third), and they keep syncing while their
//! tab isn't in front. The commands act on the active document's session ([`Session::live`]);
//! closing a document ends its session only. One link carries them all, each under its
//! [`SessionId`].
//!
//! Sharing with a join code (`collab.share`): online, the open document is published to the
//! server in Preferences and the server names its links with short codes; on the local network
//! the app hosts and the code carries the host's address and the session's secret
//! ([`figcraft_collab::code`]). `collab.join` takes a code of either kind, or an invite link.
//!
//! Cursor chat (`collab.cursorChat`) and spotlights (`collab.spotlight`) travel as signals:
//! short-lived presence the host passes on to everyone, never stored. A spotlight makes everyone
//! follow the person who started it; moving your own view stops following, as with any follow.
//! High-fives (`collab.highFive`, or a wave of the pointer next to someone's cursor) travel the
//! same way.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::sync::Arc;

use figcraft_collab::Client;
use figcraft_collab::code::{self, Code};
pub use figcraft_collab::message::Signal;
use figcraft_collab::message::{Admin, AdminReply, ClientMsg, EditingText, LibraryReply, LibraryReq, PluginReply, PluginReq, ServerMsg};

pub use figcraft_collab::message::{Access, HostInfo, Resume, utc_date};
use figcraft_doc::{Document, NodeId};
use serde::Serialize;
use serde_json::{Value, json};

pub use figcraft_collab::message::{Peer, Presence};

use crate::cmd::CommandSpec;
use crate::collab::EngineRecompute;
use crate::params::{get, num, req_string, string};
use crate::tools::ToolId;
use crate::{DocState, EngineError, Result, Session, TextEdit, ViewState, bad, spec};

mod branch_versions;
mod branches;
mod embed;
mod events;
mod high_five;
mod host;
mod join;
mod sync;
mod types;

pub use high_five::{HIGH_FIVE_CLAP, HIGH_FIVE_FADE, HIGH_FIVE_WAIT, Hand, Hands, WAVE_NEAR, Wave};
use host::unavailable;
pub use host::{MAX_REPORT, hosting_json, with_key};
pub(crate) use host::{clean_shared, share_answer};
pub(crate) use join::start_join;
pub use join::{can_remove_people, specs};
pub use types::{
    Bind, DEFAULT_SERVER, Event, HostOptions, HttpResponse, LiveLink, MAX_NAME, MAX_PEERS, MAX_SELECTION, MAX_WEB_BYTES, NO_HOSTING, NO_HTTP,
    NO_SESSION, NO_WEB, NetReply, NetRequest, ONLINE_OFF, PEOPLE, PageInfo, PublishOptions, Published, Role, SessionId, SessionInfo, Share, Shared,
    SharedLink, Status, TOO_LARGE_TO_JOIN, Upload, Via, WayIn, WebPage, join_target, parse_color,
};

/// The view a follow last applied, and the canvas size it was fitted to: any other view means the
/// user moved; another size (the canvas got its first size, or the window was resized) fits it again.
/// `from` is the peer's viewport it showed: until that changes, news from the session (a cursor,
/// a selection) leaves the view as it is.
#[derive(Clone, Copy, Debug, PartialEq)]
struct FollowedView {
    from: (NodeId, f64, f64, f64, f64),
    page: NodeId,
    cx: f64,
    cy: f64,
    zoom: f64,
    vw: f64,
    vh: f64,
}

/// One live session (see the module docs): a document's, or a join on its way to its own tab.
#[derive(Default)]
pub struct Live {
    /// Its number on the link (0: no session, the state of a document that isn't in one).
    pub id: SessionId,
    pub status: Status,
    pub info: Option<SessionInfo>,
    /// Everyone else in the session, by client id.
    pub peers: BTreeMap<u32, Peer>,
    /// Their latest presence (only while they're in the session).
    pub presence: BTreeMap<u32, Presence>,
    /// The peer whose viewport you follow.
    pub follow: Option<u32>,
    followed: Option<FollowedView>,
    /// Your pointer over the canvas (page coordinates): the UI sets it, or `collab.cursor`.
    pub cursor: Option<(f64, f64)>,
    /// The presence last handed to the link.
    sent: Option<Presence>,
    /// The document sync client (from the welcome).
    client: Option<Client>,
    /// The open document the session syncs (its `DocState::uid`).
    pub doc_uid: Option<u64>,
    /// The document whose tab shows the session: `doc_uid`, or for a join the document it was
    /// started from, until the session's file opens in a tab of its own (`None`: none was open).
    pub tab: Option<u64>,
    /// The session document as last sent or installed: a different one has local edits to send.
    synced: Option<Arc<Document>>,
    /// Server batches waiting for a gesture or preview on the session document to end.
    deferred: Vec<ServerMsg>,
    /// Nesting of [`Session::grouped`] on the session document: its edits sync once, at the end.
    hold: u32,
    /// The address of the server this session's file was published to, or is yours on (empty
    /// otherwise; it may carry the server's key: never shown).
    pub server: String,
    /// The file you published to a server in this session, or one of yours you opened again
    /// (`collab.openFile`: without its owner token, which stays in the record), with its links.
    pub published: Option<Published>,
    /// The session was started by sharing with a join code (`collab.share`): how, and its codes.
    pub share: Option<Share>,
    /// What the server of the file you're in says about its hosting (operator, terms, expiry);
    /// a server that says it takes reports (`collab.report`).
    pub hosting: Option<HostInfo>,
    /// The host passes cursor chat and spotlights on (it said so after the welcome).
    pub signals: bool,
    /// Others' open cursor chat messages.
    pub chats: BTreeMap<u32, String>,
    /// Your cursor chat message (empty: none).
    pub chat: String,
    /// Who spotlights (you follow them until you move your view).
    pub spotlight: Option<u32>,
    /// You spotlight: everyone follows you.
    pub spotlighting: bool,
    /// You already followed the spotlighter by hand when their spotlight started (with
    /// `pref.followSpotlight` off): that follow outlasts the spotlight.
    follow_kept: bool,
    /// The host passes high-fives on (it said so after its `ready`; a host that reads signals but
    /// is older than high-fives doesn't).
    pub high_fives: bool,
    /// The host reads layer tokens (it said so with `ready_for(nodeGuid)`): this session's sync
    /// client sends token properties from then on. Kept on the session, not just the client, so
    /// a client replaced by a welcome inherits it for the same connection (and a signal that
    /// lands before its welcome isn't lost).
    pub server_reads_guid: bool,
    /// The host reads groups' repeats (it said so with `ready_for(repeat)`), kept as
    /// [`server_reads_guid`](Self::server_reads_guid) is: until then a repeat edit couldn't reach
    /// it, so the app refuses one.
    pub server_reads_repeat: bool,
    /// The hands raised for high-fives, yours among them (under your client id).
    pub hands: Hands,
    /// The branches of the session's file made or last updated from main in this session: every
    /// layer of their base was in it (see [`crate::branches`]).
    branch_bases: BTreeSet<String>,
    /// The server supports shared branches (it sent [`ServerMsg::Branches`] after the welcome).
    pub shared_branches: bool,
    /// Synced replicas of each shared branch on this client.
    branch_replicas: BTreeMap<String, branches::SyncedBranch>,
    /// The server syncs shared branches' version histories (it said so after the welcome).
    pub shared_versions: bool,
    /// What this client knows of each shared branch's history on the server.
    branch_histories: BTreeMap<String, branch_versions::KnownHistory>,
    /// Shared-branch merges waiting for their main `ClientMsg::Changes` batch (`batch_id`) to be
    /// accepted by the server before marking the branch `Merged` (`batch_id` -> `branch_id`).
    pending_merges: BTreeMap<u64, String>,
    /// Batch id of the most recent main-document `ClientMsg::Changes` sent in this session.
    last_batch: Option<u64>,
    /// You were in this session and aren't now: what joining it again takes (`collab.reconnect`).
    stranded: Option<Stranded>,
    /// Bytes the connection has sent of what it was handed ([`Event::Upload`]).
    upload_bytes: (u64, u64),
    /// When the server last confirmed everything you did (seconds since 1970).
    pub confirmed_at: Option<u64>,
    /// Since when something of yours has been on its way and not confirmed.
    unconfirmed_since: Option<web_time::Instant>,
    /// A publish stopped before the server had the file: its failure is the upload's.
    publish_failed: bool,
    /// The layer the join link named (`&node=`): the file opens on it when it first arrives.
    open_on: Option<NodeId>,
    /// The pictures (by hash) of PDF pages placed in a document this session sends, kept while
    /// one of its documents holds them unsent: until they go out, a command that leaves more
    /// pictures waiting in that document than one message carries is refused
    /// ([`crate::board_pdf`]). Shared, so the copy kept before each command for a rollback is cheap.
    pub(crate) pdf_pictures: Arc<BTreeSet<String>>,
}

/// What's kept of a session you joined once it can't go on by itself. The tab stays yours to work
/// in, and says so.
#[derive(Clone)]
struct Stranded {
    /// The invite link you joined with (it holds the token: never shown).
    link: String,
    /// The server's state when it stopped: what's different from it in the tab is your own work.
    confirmed: Box<figcraft_collab::Replica>,
    /// Who you were: the layers you made are in that client's id space.
    resume: Resume,
}

impl Live {
    pub fn role(&self) -> Option<Role> {
        self.info.as_ref().map(|i| i.role)
    }

    /// The session's invite link and WebSocket URL as `collab.peers` gives them. A file shared
    /// on the local network gives the ones that go with the code shown: the session's own link
    /// and URL are the edit way in, and a view-only share must not hand them out. Otherwise the
    /// session's own (online, the owner's: `share` has the links for others).
    pub fn invite(&self) -> (Option<&str>, Option<&str>) {
        let info = self.info.as_ref();
        match &self.share {
            Some(sh) if sh.via == Via::Local => info.and_then(|i| i.way_in(sh.access)).unzip(),
            _ => (info.map(|i| i.link.as_str()), info.map(|i| i.url.as_str())),
        }
    }

    /// Stop following. False when you weren't following anyone.
    fn unfollow(&mut self) -> bool {
        self.followed = None;
        self.follow_kept = false;
        self.follow.take().is_some()
    }

    /// Back to no session, still shown on its tab (a failure's reason stays there).
    fn reset(&mut self) {
        *self = Live { id: self.id, tab: self.tab, ..Live::default() };
    }

    /// Remember what joining this session again takes, if it is one you joined (see [`Stranded`]).
    fn hold(&mut self) {
        let joined = self.info.as_ref().filter(|i| i.role == Role::Guest && !i.link.is_empty());
        if let (None, Some(client), Some(info)) = (&self.stranded, &self.client, joined) {
            self.stranded = Some(Stranded { link: info.link.clone(), confirmed: Box::new(client.confirmed().clone()), resume: client.resume() });
        }
    }

    /// Keep this session on its tab for joining again: a session you joined, or one that already
    /// is; any other goes back to no session.
    fn strand(&mut self) {
        self.hold();
        let Some(held) = self.stranded.take() else {
            let publishing = self.publishing();
            self.reset();
            self.publish_failed = publishing;
            return;
        };
        *self = Live {
            id: self.id,
            tab: self.tab,
            doc_uid: self.doc_uid,
            info: self.info.take(),
            server: std::mem::take(&mut self.server),
            published: self.published.take(),
            share: self.share.take(),
            stranded: Some(held),
            confirmed_at: self.confirmed_at,
            ..Live::default()
        };
    }

    /// You were in this session and aren't now: the connection dropped and it is trying again, or
    /// it can't go on by itself. What you do in its tab isn't reaching anyone.
    pub fn disconnected(&self) -> bool {
        matches!(self.status, Status::Reconnecting { .. }) || self.stranded.is_some()
    }

    /// The session can be joined again in its tab (`collab.reconnect`).
    pub fn rejoinable(&self) -> bool {
        self.stranded.is_some() && !self.status.active()
    }

    /// The document sync client (once the welcome arrived): peers, pending batches, the user's
    /// undo history.
    pub fn client(&self) -> Option<&Client> {
        self.client.as_ref()
    }

    /// Document changes are syncing (the welcome arrived).
    pub fn syncing(&self) -> bool {
        self.client.is_some()
    }

    /// Where your changes stand on their way to the server; `None` when nothing of yours goes to
    /// one (no session, a session this app hosts, or one you only view).
    pub fn upload(&self) -> Option<Upload> {
        let changes = self.client.as_ref().map_or(0, Client::pending);
        let (sent, total) = self.upload_bytes;
        let publishing = self.publishing();
        let joined = self.role() == Some(Role::Guest) || publishing || self.published.is_some() || self.publish_failed;
        let viewing = self.info.as_ref().is_some_and(|i| i.access == Access::View);
        match &self.status {
            _ if !joined || viewing => None,
            Status::Off => None,
            Status::Failed { reason } => Some(Upload::Failed { reason: reason.clone() }),
            Status::Reconnecting { attempt } => Some(Upload::Retrying { attempt: *attempt, changes }),
            _ if sent < total => Some(Upload::Uploading { sent, total }),
            Status::Connecting if publishing && self.published.is_none() => {
                Some(if total == 0 { Upload::Preparing } else { Upload::Waiting { changes: 0 } })
            }
            _ if changes > 0 => Some(Upload::Waiting { changes }),
            _ => Some(Upload::Saved),
        }
    }

    /// Connecting with a tab already chosen and nobody's welcome yet: a publish.
    fn publishing(&self) -> bool {
        self.status == Status::Connecting && self.info.is_none() && self.doc_uid.is_some()
    }

    /// How long something of yours has been on its way to the server unconfirmed.
    pub fn unconfirmed_for(&self) -> Option<std::time::Duration> {
        self.unconfirmed_since.map(|t| t.elapsed())
    }

    /// Note when the server confirmed everything ([`confirmed_at`](Self::confirmed_at)) and since
    /// when it hasn't.
    fn note_confirmed(&mut self) {
        match self.upload() {
            Some(Upload::Saved) if self.syncing() => {
                if self.unconfirmed_since.take().is_some() || self.confirmed_at.is_none() {
                    self.confirmed_at = Some(crate::cmd::comment::now_secs());
                }
            }
            Some(Upload::Preparing | Upload::Uploading { .. } | Upload::Waiting { .. }) => {
                self.unconfirmed_since.get_or_insert_with(web_time::Instant::now);
            }
            _ => {}
        }
    }

    /// What the file's tab says about its session: `Some(true)` others get in (a session this app
    /// hosts, one you joined, a file of yours shared with a code or links), `Some(false)` a file of
    /// yours on a server that only you get into now, `None` no session (or one still on its way).
    pub fn shared(&self) -> Option<bool> {
        let there = matches!(self.status, Status::Live | Status::Reconnecting { .. });
        there.then(|| self.share.as_ref().is_none_or(|s| s.links.is_some()))
    }

    /// The name of the session's file, once known.
    fn file_name(&self) -> Option<&str> {
        self.info.as_ref().map(|i| i.file_name.as_str()).or(self.published.as_ref().map(|p| p.name.as_str())).filter(|n| !n.is_empty())
    }
}

/// The app's live sessions, one per document at most, and what they share: the networking and
/// the invite-link registration.
#[derive(Default)]
pub struct Lives {
    link: Option<Box<dyn LiveLink>>,
    sessions: BTreeMap<SessionId, Live>,
    /// The last session id handed out.
    last: SessionId,
    /// A pass over the server's waiting batches ran out of time with some left
    /// ([`Session::live_backlog`]).
    pub(crate) sliced: bool,
    /// What a document that isn't in a session shows.
    off: Live,
    /// Registers the app as the opener of `figcraft://` invite links (the desktop app on Windows
    /// installs one; see [`crate::invite_links`]).
    pub links: Option<Box<dyn crate::invite_links::LinkRegistrar>>,
    /// The recorded online files or your team libraries changed since the app last saved the
    /// preferences (it saves them at once: a crash must not lose an owner token).
    pub unsaved: bool,
    /// Servers that couldn't say what became of your files at the last `collab.files {refresh}`.
    pub servers: crate::online::Problems,
    /// The team list of the server in Preferences, as it answered at the last `collab.files
    /// {refresh}` ([`crate::team`]).
    pub team: Option<crate::team::Team>,
    /// Recovery copies of your online files waiting for their file to arrive from its server
    /// (`collab.recoverFile`).
    pub(crate) recovering: Vec<crate::online::Recovering>,
    /// Team library fetches a server's notice asked for that waited for an earlier check to finish
    /// (sent from [`Session::live_poll`]).
    pub(crate) library_notices: Vec<(String, LibraryReq)>,
}

impl Lives {
    /// Install the networking (the app does this once at startup).
    pub fn install(&mut self, link: Box<dyn LiveLink>) {
        self.link = Some(link);
    }

    /// The installed networking, if any.
    pub(crate) fn link(&mut self) -> Option<&mut (dyn LiveLink + 'static)> {
        self.link.as_deref_mut()
    }

    /// A link is installed: sessions can be joined (and hosted, when [`can_host`](Self::can_host)).
    pub fn available(&self) -> bool {
        self.link.is_some()
    }

    /// Sessions can be hosted from here (a link is installed and it isn't the browser's).
    pub fn can_host(&self) -> bool {
        self.link.as_ref().is_some_and(|l| l.can_host())
    }

    /// Session `id`, while it runs or shows why it failed.
    pub fn get(&self, id: SessionId) -> Option<&Live> {
        self.sessions.get(&id)
    }

    /// A recovery copy started with session `id` still waits for its outcome (the app keeps the
    /// copy's file until it doesn't).
    pub fn recovering(&self, id: SessionId) -> bool {
        self.recovering.iter().any(|r| r.session == id)
    }

    /// Every session, oldest first.
    pub fn iter(&self) -> impl Iterator<Item = &Live> {
        self.sessions.values()
    }

    pub(crate) fn sessions_mut(&mut self) -> impl Iterator<Item = &mut Live> {
        self.sessions.values_mut()
    }

    /// The session the tab of document `tab` shows (`None`: no document is open): the one that
    /// syncs it, else the latest join started from it.
    fn shown(&self, tab: Option<u64>) -> Option<SessionId> {
        self.sessions.values().filter(|l| l.tab == tab).max_by_key(|l| (l.doc_uid.is_some(), l.id)).map(|l| l.id)
    }

    /// What the tab of document `tab` shows: its session, or no session.
    fn on(&self, tab: Option<u64>) -> &Live {
        self.shown(tab).and_then(|id| self.sessions.get(&id)).unwrap_or(&self.off)
    }

    /// The session of document `uid`: the one that syncs it, or will once it is published.
    fn doc(&self, uid: u64) -> Option<&Live> {
        self.sessions.values().find(|l| l.doc_uid == Some(uid))
    }

    fn doc_mut(&mut self, uid: u64) -> Option<&mut Live> {
        self.sessions.values_mut().find(|l| l.doc_uid == Some(uid))
    }

    /// Start a session on the link for command `cmd`: `start` gets the link and the new
    /// session's id, which comes back with what it returned. `target` is what the session reaches:
    /// the invite link of a join, the server address a file is published to; while automation
    /// roots confine the work, only one on a server they allow may be reached.
    fn start<T>(&mut self, cmd: &str, target: Option<&str>, start: impl FnOnce(&mut dyn LiveLink, SessionId) -> Result<T>) -> Result<(SessionId, T)> {
        let id = self.last.saturating_add(1);
        let link = self.reach(cmd, target)?;
        let out = start(link, id)?;
        self.last = id;
        Ok((id, out))
    }

    /// The link, for command `cmd` to reach `target` (the invite link of a join or of a session
    /// joined again, the server address a file is published to). While automation roots confine
    /// the work, only one on a server they allow may be reached.
    fn reach(&mut self, cmd: &str, target: Option<&str>) -> Result<&mut dyn LiveLink> {
        let link = self.link.as_deref_mut().ok_or_else(|| unavailable(cmd))?;
        if let Some(roots) = crate::file_access::current() {
            let allowed = target.is_some_and(|t| match cmd {
                "collab.join" | "collab.reconnect" => link.automation_join_allowed(t, roots.allowed_servers()),
                "collab.publish" | "collab.share" => link.automation_server_allowed(t, roots.allowed_servers()),
                _ => false,
            });
            if !allowed {
                return Err(EngineError::Disabled(cmd.to_string(), crate::file_access::NETWORK_REFUSED.into()));
            }
        }
        Ok(link)
    }

    /// Session `live` started on the link: it takes its tab over from what was there (a session
    /// that failed; for a document's own session, the one it was in). Joins on their way from
    /// that tab go on.
    fn open(&mut self, live: Live) {
        let own = live.doc_uid.is_some();
        let over: Vec<SessionId> =
            self.sessions.values().filter(|l| l.tab == live.tab && (!l.status.active() || (own && l.doc_uid.is_some()))).map(|l| l.id).collect();
        for id in over {
            self.end(id);
        }
        self.sessions.insert(live.id, live);
    }

    /// End session `id` (stop hosting or leave) and forget it.
    pub(crate) fn end(&mut self, id: SessionId) -> Option<Live> {
        self.leave(id);
        self.sessions.remove(&id)
    }

    /// Tell the link session `id` is over.
    fn leave(&mut self, id: SessionId) {
        if let Some(l) = self.link.as_mut() {
            l.leave(id);
        }
    }

    /// Messages for session `id`'s server, in order. Every message goes through the session
    /// client's outgoing negotiation first (token properties stripped until the server said it
    /// reads them), so branch and branch-version sends — which bypass the client's own flush —
    /// are covered too.
    fn send(&mut self, id: SessionId, msgs: impl IntoIterator<Item = ClientMsg>) {
        let msgs: Vec<ClientMsg> = {
            let client = self.sessions.get(&id).and_then(|l| l.client.as_ref());
            msgs.into_iter()
                .map(|m| match client {
                    Some(c) => c.outgoing(m),
                    None => m,
                })
                .collect()
        };
        if let Some(l) = self.link.as_mut() {
            for m in msgs {
                l.send(id, m);
            }
        }
    }
}

impl Session {
    /// The live session that sends the edits of tab `uid` to a server, with the tab's document as
    /// it last sent it (edits since then, which a group of commands holds, go out together in the
    /// next message): the tab's own session, or for a shared branch's tab its main document's
    /// session and the branch as last sent. `None` when nothing of the tab's goes to a server.
    pub(crate) fn live_outgoing(&self, uid: u64) -> Option<(&Live, Option<Arc<Document>>)> {
        self.live_outgoing_of(self.docs.iter().find(|d| d.uid == uid)?)
    }

    /// [`Session::live_outgoing`] of tab `tab`.
    pub(crate) fn live_outgoing_of(&self, tab: &DocState) -> Option<(&Live, Option<Arc<Document>>)> {
        let uid = tab.uid;
        match &tab.branch_of {
            Some((main, id)) => {
                let live = self.live.doc(*main).filter(|l| l.syncing())?;
                Some((live, live.branch_replicas.get(id).map(|b| b.synced.clone())))
            }
            None => self.live.doc(uid).filter(|l| l.syncing()).map(|l| (l, l.synced.clone())),
        }
    }

    /// [`Session::live_outgoing`]'s session, to change.
    pub(crate) fn live_outgoing_mut(&mut self, uid: u64) -> Option<&mut Live> {
        let uid = self.docs.iter().find(|d| d.uid == uid)?.branch_of.as_ref().map_or(uid, |(main, _)| *main);
        self.live.doc_mut(uid).filter(|l| l.syncing())
    }

    /// When tab `uid` is a shared branch's: the bytes, encoded as the server sends them, of the
    /// changes its server keeps for every shared branch of the file (each one's base against the
    /// file, its head against its base: an active one's as its open tab has it now, edits not yet
    /// synced included). The server keeps merged and archived branches too (the ones it told this
    /// client about, which have a history record here), and refuses a branch edit after which they
    /// all pass one message.
    pub(crate) fn live_branch_list_bytes(&self, uid: u64) -> Option<usize> {
        let tab = self.docs.iter().find(|d| d.uid == uid)?;
        let (main, id) = tab.branch_of.as_ref()?;
        let live = self.live.doc(*main).filter(|l| l.syncing() && l.branch_replicas.contains_key(id))?;
        let file = live.client.as_ref()?.confirmed();
        let encoded = |changes: &Vec<figcraft_collab::Change>| figcraft_collab::message::encode(changes).ok().map(|b| b.len());
        let mut total = 0usize;
        for (branch, sb) in &live.branch_replicas {
            let open = self.docs.iter().find(|d| d.branch_of.as_ref().is_some_and(|(m, b)| m == main && b == branch));
            let head = open.map_or(sb.view.document(), |d| d.document_itself().as_ref());
            let base = figcraft_collab::diff_restoring(file, sb.base.document()).ok()?.changes;
            let head = figcraft_collab::diff_restoring(&sb.base, head).ok()?.changes;
            total = total.saturating_add(encoded(&base)?).saturating_add(encoded(&head)?);
        }
        let retired = self.docs.iter().find(|d| d.uid == *main)?.branches.iter().filter(|b| {
            b.state != figcraft_format::BranchState::Active && !live.branch_replicas.contains_key(&b.id) && live.branch_histories.contains_key(&b.id)
        });
        for b in retired {
            let base = figcraft_collab::diff_restoring(file, &b.base).ok()?;
            let head = figcraft_collab::diff_restoring(&base.replica, &b.head).ok()?.changes;
            total = total.saturating_add(encoded(&base.changes)?).saturating_add(encoded(&head)?);
        }
        Some(total)
    }

    /// Whether any live session has PDF pages marked ([`Live::pdf_pictures`]).
    pub(crate) fn live_pdf_marked(&self) -> bool {
        self.live.sessions.values().any(|l| !l.pdf_pictures.is_empty())
    }

    /// Every live session's marked PDF pages ([`Live::pdf_pictures`]), to put back with
    /// [`Session::restore_live_pdf_pictures`] when a command fails.
    pub(crate) fn live_pdf_pictures(&self) -> Vec<(SessionId, Arc<BTreeSet<String>>)> {
        self.live.sessions.iter().filter(|(_, l)| !l.pdf_pictures.is_empty()).map(|(id, l)| (*id, l.pdf_pictures.clone())).collect()
    }

    /// Put the marked PDF pages back as [`Session::live_pdf_pictures`] found them: a failed command
    /// (a batch among them) is rolled back, the pages it placed with it.
    pub(crate) fn restore_live_pdf_pictures(&mut self, marked: Vec<(SessionId, Arc<BTreeSet<String>>)>) {
        let mut marked: BTreeMap<SessionId, Arc<BTreeSet<String>>> = marked.into_iter().collect();
        for (id, live) in &mut self.live.sessions {
            live.pdf_pictures = marked.remove(id).unwrap_or_default();
        }
    }
}

impl Drop for Lives {
    fn drop(&mut self) {
        for id in std::mem::take(&mut self.sessions).into_keys() {
            self.leave(id);
        }
    }
}

/// The page a presence is on (its viewport's, else its cursor's).
pub fn presence_page(p: &Presence) -> Option<NodeId> {
    p.viewport.map(|v| v.0).or(p.cursor.map(|c| c.0))
}

/// Presence ready to send: non-finite numbers and empty viewports dropped, the selection capped.
pub fn sanitize(mut p: Presence) -> Presence {
    p.cursor = p.cursor.filter(|c| c.1.is_finite() && c.2.is_finite());
    p.viewport = p.viewport.filter(|v| v.1.is_finite() && v.2.is_finite() && v.3.is_finite() && v.4.is_finite() && v.3 > 0.0 && v.4 > 0.0);
    if let Some(s) = p.selection.as_mut() {
        s.truncate(MAX_SELECTION);
    }
    p
}

/// The name others see: the name from Preferences, or empty for the default ("You"), which the
/// host replaces.
pub fn display_name(prefs: &crate::Prefs) -> String {
    let n = prefs.user_name.trim();
    if n == crate::cmd::comment::DEFAULT_AUTHOR { String::new() } else { n.chars().filter(|c| !c.is_control()).take(MAX_NAME).collect() }
}

/// Initials for an avatar ("Ada Lovelace" → "AL"; "Claude (agent)" → "C": words that start with a
/// letter or digit, when there are any; "?" for none).
pub fn initials(name: &str) -> String {
    let firsts = |alnum: bool| -> String {
        name.split_whitespace().filter_map(|w| w.chars().next()).filter(|c| !alnum || c.is_alphanumeric()).take(2).collect()
    };
    let mut out = firsts(true);
    if out.is_empty() {
        out = firsts(false);
    }
    if out.is_empty() {
        out.push('?');
    }
    out.to_uppercase()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

/// What others are told about your text editing: the layer, caret and selected characters.
fn editing_of(t: &TextEdit) -> EditingText {
    let (a, b) = (t.anchor.min(t.caret), t.anchor.max(t.caret));
    EditingText { node: t.id, caret: t.caret, selection: (a != b).then_some((a, b)) }
}

/// The note shown while others type in the text layer you look at: "Hana is editing this text",
/// "Hana and Ada are…", "Hana and 2 others are…" (`None`: nobody).
pub fn editing_hint(names: &[&str]) -> Option<String> {
    let verb = "editing this text";
    Some(match names {
        [] => return None,
        [one] => format!("{one} is {verb}"),
        [a, b] => format!("{a} and {b} are {verb}"),
        [first, rest @ ..] => format!("{first} and {} others are {verb}", rest.len()),
    })
}

/// The end of the message saying someone started a spotlight you don't follow
/// (`pref.followSpotlight` off): their name comes before it, and the UI says it in its language.
pub const SPOTLIGHTING_SUFFIX: &str = " is spotlighting";

/// Why team libraries aren't available (no network link, or the browser build).
pub const NO_TEAM_LIBRARIES: &str = "team libraries on a server need the desktop app or the MCP server";

/// Why an edit of a server file you joined with a view link is refused.
pub const VIEW_ONLY: &str = "View only: the link you joined with lets you see this file, not change it";
/// Why an edit other than to comment threads of a server file you joined with a comment link is
/// refused.
pub const COMMENT_ONLY: &str = "Can comment: the link you joined with lets you see this file and comment on it, not change it";

/// Why a session document can't be edited with `access` (`None`: it can).
pub(crate) fn limited_by(access: Access) -> Option<&'static str> {
    match access {
        Access::Edit => None,
        Access::View => Some(VIEW_ONLY),
        Access::Comment => Some(COMMENT_ONLY),
    }
}

/// Whether `tool` is one a file you can't edit now leaves you (`why`: what
/// [`Session::live_read_only`] says): moving around and, with a comment link, commenting.
pub fn tool_left(why: &str, tool: ToolId) -> bool {
    matches!(tool, ToolId::Move | ToolId::Hand) || (why == COMMENT_ONLY && tool == ToolId::Comment)
}
/// Why an edit of a file on its way to a server is refused.
pub const PUBLISHING: &str = "The file is being published: you can edit it again once it is on the server";

/// A gesture, version preview or live text preview shows a document that isn't the edit to
/// sync yet.
fn busy(ds: &DocState) -> bool {
    ds.interaction.is_some() || ds.preview.is_some() || ds.text_preview.is_some()
}
