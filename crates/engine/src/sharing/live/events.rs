use super::host::{clean_hosting, clean_shared};
use figcraft_collab::Change;
use figcraft_collab::merge::{self, Side};

use super::types::{Event, MAX_PEERS, PageInfo, Role, SessionId, SessionInfo, Status};
use super::{
    Access, Arc, Client, ClientMsg, DocState, Document, EngineError, LibraryMain, Live, NodeId, PUBLISHING, Peer, Presence, Result, Resume,
    ServerMsg, Session, Signal, ToolId, display_name, editing_hint, editing_of, limited_by, sanitize, tool_left,
};

/// What a live session's document holding components that contain each other's instances shows
/// (`names`: the loop): those instances stop expanding where they would show themselves again.
fn loop_notice(names: &str) -> String {
    format!("Components contain each other's instances ({names}): those instances stop where they would show themselves")
}

/// The page a file joined from a session opens on: the one set with `page.setOpening` (the page
/// flagged `opening`, which syncs with the page; see [`opening_choice`] for two chosen at once),
/// else the first page that isn't a divider. The page the file was saved or published on (its
/// `current_page`) doesn't decide; files and servers from before the flag open on the first page.
///
/// [`opening_choice`]: crate::cmd::page::opening_choice
fn joined_opening_page(doc: &Document) -> Option<NodeId> {
    crate::cmd::page::opening_choice(doc).or_else(|| doc.first_open_page())
}

/// A session that starts reconnecting forgets who's here (that comes again with the next welcome;
/// edits wait for it), and the host's signal support until it says it reads them again (a
/// spotlight of yours goes out again then).
fn reset_for_reconnect(live: &mut Live) {
    live.peers.clear();
    live.presence.clear();
    live.branch_presence = Default::default();
    // A resumed connection can replace the previous one without a PeerLeft.
    // Announce Main explicitly if we left a branch while disconnected.
    live.branch_presence.reconnecting = true;
    live.sent = None;
    live.signals = false;
    live.shared_branches = false;
    live.shared_versions = false;
    live.chats.clear();
    live.chat.clear();
    live.high_fives = false;
    live.server_reads_guid = false;
    live.server_reads_repeat = false;
    live.hands.clear();
    live.spotlight = None;
    // What the dropped connection had waiting goes again once it is back.
    live.upload_bytes = (0, 0);
    if let Some(c) = live.client.as_mut() {
        c.disconnect();
    }
}

/// Joined, or joined again: who you are and who else is here (at most [`MAX_PEERS`] of them).
fn welcome_in(live: &mut Live, mut info: SessionInfo, peers: Vec<Peer>) {
    // The shared file's name and pages come with the document (the sync welcome).
    if let Some(old) = live.info.as_ref().filter(|_| info.file_name.is_empty()) {
        info.file_name = old.file_name.clone();
        info.pages = old.pages.clone();
    }
    live.status = Status::Live;
    live.code = None;
    live.info = Some(info);
    live.peers = peers.into_iter().take(MAX_PEERS).map(|p| (p.client_id, p)).collect();
    live.presence.retain(|id, _| live.peers.contains_key(id));
    if live.follow.is_some_and(|f| !live.peers.contains_key(&f)) {
        live.unfollow();
    }
    // Others need your presence again.
    live.sent = None;
}

/// A session's copy `doc` of the shared file, for tab `uid`: with the published library the tab
/// had. The shared file leaves a published library out (it is the file's own, kept on disk or put
/// on a server separately), so without this the tab would lose it and saving the tab to its file
/// would remove it from the file.
pub(super) fn with_own_library(docs: &[DocState], uid: u64, mut doc: Document) -> Arc<Document> {
    if doc.published.is_none() {
        doc.published = docs.iter().find(|d| d.uid == uid).and_then(|d| d.doc.published.clone());
    }
    Arc::new(doc)
}

impl Session {
    /// The active document (`None`: no document is open).
    pub(super) fn tab(&self) -> Option<u64> {
        self.ds().ok().map(|d| d.uid)
    }

    /// The active document's live session (status off when it isn't in one). Everything the
    /// window shows and the `collab.*` commands act on is this one.
    pub fn live(&self) -> &Live {
        self.live.on(self.tab())
    }

    /// The active document's live session, when it has one (running, on its way or failed).
    pub fn live_mut(&mut self) -> Option<&mut Live> {
        let id = self.live.shown(self.tab())?;
        self.live.sessions.get_mut(&id)
    }

    /// Document `uid`'s live session (status off when it isn't in one).
    pub fn live_of(&self, uid: u64) -> &Live {
        self.live.on(Some(uid))
    }

    /// The active document is its session's synced document: page and layer ids in others'
    /// presence refer to it.
    pub fn live_shared(&self) -> bool {
        self.tab().is_some_and(|uid| self.live_doc(uid))
    }

    /// Install a document that came from the session (others' edits): the selection, page and view
    /// stay where they can, and the undo history isn't touched.
    pub fn apply_remote(&mut self, uid: u64, doc: Arc<Document>) {
        let Some(old) = self.docs.iter().find(|d| d.uid == uid).map(|d| d.doc.clone()) else { return };
        // Edits merged from others can close a loop of components containing each other.
        let changed = crate::derived::changed_nodes(&doc, &old);
        if let Some(names) = crate::components::new_cycle(&old, &doc, changed.iter()) {
            self.message = Some(loop_notice(&names));
        }
        let Some(ds) = self.docs.iter_mut().find(|d| d.uid == uid) else { return };
        ds.doc = doc;
        // The page shown stays while it opens: it may be gone, or a divider now (#3421).
        if !ds.doc.pages.contains(&ds.page) || ds.doc.is_divider(ds.page) {
            ds.page = ds.doc.first_open_page().or_else(|| ds.doc.first_page()).unwrap_or(ds.page);
        }
        if ds.text_edit.as_ref().is_some_and(|t| !ds.doc.contains(t.id)) {
            ds.text_edit = None;
        }
        if ds.vector_edit.as_ref().is_some_and(|v| !ds.doc.contains(v.id)) {
            ds.vector_edit = None;
        }
        ds.clean_selection();
        ds.revision += 1;
        crate::plugins::remote_panel_events(&mut self.plugins.panels, ds, &old);
        // A panel whose widget a collaborator deleted closes before it is called back; inside a
        // command or group (a live undo) it closes once that settles, which a failure rolls back.
        if self.at_outermost() {
            self.plugins.prune_panels(&self.docs);
        }
    }

    /// Your presence in the active document's session now: its page, selection, viewport and
    /// edited text, and the pointer.
    pub fn live_presence(&self) -> Presence {
        self.presence_in(self.live())
    }

    /// Your presence in `live` (nothing while another document than its own is in front).
    pub(super) fn presence_in(&self, live: &Live) -> Presence {
        let Some(ds) = self.ds().ok().filter(|ds| live.tab == Some(ds.uid)) else { return Presence::default() };
        let (x0, y0) = ds.view.origin();
        let z = ds.view.zoom.max(1e-9);
        sanitize(Presence {
            cursor: live.cursor.map(|(x, y)| (ds.page, x, y)),
            selection: Some(ds.selection.clone()),
            viewport: Some((ds.page, x0, y0, ds.view.vw / z, ds.view.vh / z)),
            editing_text: ds.text_edit.as_ref().map(|t| Box::new(editing_of(t))),
        })
    }

    /// The others typing in text layer `id` of the active document, in its session.
    pub fn live_text_editors(&self, id: NodeId) -> Vec<&Peer> {
        if !self.live_shared() {
            return Vec::new();
        }
        let live = self.live();
        live.presence.iter().filter(|(_, p)| p.editing_text.as_ref().is_some_and(|e| e.node == id)).filter_map(|(c, _)| live.peers.get(c)).collect()
    }

    /// You started typing in text layer `id`: say so when someone else is typing in it too (both
    /// edits sync when they finish; the one finished last wins).
    pub(crate) fn live_text_notice(&mut self, id: NodeId) {
        let names: Vec<&str> = self.live_text_editors(id).iter().map(|p| p.name.as_str()).collect();
        if let Some(hint) = editing_hint(&names) {
            self.message = Some(format!("{hint} too: the version finished last is kept"));
        }
    }

    /// The app starts: ports a router kept when it last quit are told at the next
    /// [`live_poll`](Self::live_poll), once ([`Lives::finish`](super::Lives::finish)).
    pub fn live_kept_ports(&mut self) {
        for port in std::mem::take(&mut self.prefs.kept_ports) {
            self.live.kept.add(super::types::NO_SESSION, port);
        }
    }

    /// Take in what happened in every session (the UI calls it every frame; the network wakes the
    /// UI when something arrives). Returns whether anything changed.
    pub fn live_poll(&mut self) -> bool {
        self.library_notices_due();
        let Some(link) = self.live.link.unchecked() else { return false };
        let events = link.poll();
        // This pass decides afresh whether time runs out with batches left.
        let sliced = std::mem::take(&mut self.live.sliced);
        if events.is_empty() && !sliced && !super::kept::to_say(self) {
            return false;
        }
        // A ready_for(nodeGuid) anywhere in this batch proves the server reads tokens on this
        // connection: apply it before anything flushes (a welcome below may merge offline work
        // and send it straight out), whatever order the batch lists the messages in. The signal
        // itself is still handled in order below (it flags the current client too).
        for (id, e) in &events {
            if let Event::Signal(peer, sig) = e
                && sig.kind == Signal::READY
                && (sig.text == Signal::NODE_GUID || sig.text == Signal::REPEAT)
                && let Some(live) = self.live.sessions.get_mut(id)
                && live.info.as_ref().is_none_or(|i| i.me == *peer)
            {
                if sig.text == Signal::NODE_GUID {
                    live.server_reads_guid = true;
                } else {
                    live.server_reads_repeat = true;
                }
            }
        }
        for (id, e) in events {
            self.live_event(id, e);
        }
        self.live_closed();
        for id in self.live.sessions.keys().copied().collect::<Vec<_>>() {
            self.live_deferred(id);
            self.live_follow_apply(id);
            self.live_kept(id);
        }
        self.online_recoveries();
        super::kept::say_kept(self);
        true
    }

    fn live_event(&mut self, id: SessionId, e: Event) {
        let e = match e {
            Event::Library { link, reply } => return self.library_answer(&link, reply),
            Event::LibraryPublished { library, version } => return self.library_published(id, &library, version),
            Event::Net { job, reply } => return self.background_answer(job, *reply),
            Event::Outside { attempt, result } => return super::private::outside_now(self, id, attempt, result),
            Event::OutsideLost { attempt } => return super::private::outside_lost(self, id, attempt),
            Event::OutsideKept { kept, .. } => return super::kept::outside_kept(self, id, kept),
            e => e,
        };
        // A session left meanwhile: what was still on its way is dropped.
        let front = self.tab();
        let Some(live) = self.live.sessions.get_mut(&id) else { return };
        // What happens in a file that isn't in front says which file (by its tab's name).
        let open = self.docs.iter().find(|d| Some(d.uid) == live.doc_uid).map(|d| d.doc.name.as_str());
        let behind = open.or(live.file_name()).filter(|_| live.tab != front).map(|n| format!(" {n}")).unwrap_or_default();
        match e {
            Event::Status(Status::Failed { reason }) => self.live_fail(id, reason),
            Event::Status(Status::Off) => {
                self.live.end(id);
            }
            Event::Status(st) => {
                if let Status::Reconnecting { .. } = st {
                    reset_for_reconnect(live);
                }
                live.status = st;
            }
            Event::Welcome { info, peers } => welcome_in(live, info, peers),
            Event::PeerJoined(p) => {
                // Someone already here was renamed: no newcomer to announce.
                if !live.peers.contains_key(&p.client_id) {
                    if live.peers.len() >= MAX_PEERS {
                        log::warn!("live session: {MAX_PEERS} people already here; leaving out another");
                        return;
                    }
                    live.branch_presence.resend();
                    self.message = Some(format!("{} joined{behind}", p.name));
                }
                live.peers.insert(p.client_id, p);
            }
            Event::Lobby { waiting, closed } => {
                if let Some(name) = live.private.as_mut().and_then(|p| p.update(waiting, &closed)) {
                    self.message = Some(format!("{name} asks to join{behind}: let them in or turn them away in Share"));
                }
            }
            Event::Code(code) => live.code = Some(code),
            Event::PeerLeft(peer) => {
                live.branch_presence.peers.remove(&peer);
                live.presence.remove(&peer);
                live.chats.remove(&peer);
                live.hands.forget(peer);
                if live.spotlight == Some(peer) {
                    live.spotlight = None;
                }
                if let Some(p) = live.peers.remove(&peer) {
                    self.message = Some(format!("{} left{behind}", p.name));
                }
                if live.follow == Some(peer) {
                    live.unfollow();
                }
            }
            Event::Presence(peer, p) => {
                if live.peers.contains_key(&peer) {
                    live.presence.insert(peer, p);
                }
            }
            Event::Signal(peer, sig) => self.live_signal_in(id, peer, sig),
            Event::Sync(welcome @ ServerMsg::Welcome { .. }) if live.client.is_none() => self.live_welcome(id, welcome),
            // Batches, and the welcome back after a dropped connection: the client catches up in
            // order.
            Event::Sync(msg) => live.deferred.push(msg),
            Event::Ended { reason } => {
                let joined = live.syncing() && live.role() == Some(Role::Guest);
                let text = if behind.is_empty() { reason.clone() } else { format!("{}: {reason}", behind.trim_start()) };
                if joined {
                    // The tab says so and stays yours: it doesn't pass for a file of your own.
                    self.live_fail(id, reason);
                } else {
                    self.live.end(id);
                }
                self.message = Some(text);
            }
            Event::Published(p) => {
                // Shared with a code: the popover shows it, nothing more to say.
                if live.share.is_none() {
                    self.message = Some(format!("Published {} to the server", p.name));
                }
                let server = live.server.clone();
                live.published = Some(p.clone());
                // The server has the file: its answer is the confirmation.
                live.confirmed_at = Some(crate::cmd::comment::now_secs());
                live.unconfirmed_since = None;
                self.online_published(&server, &p);
            }
            Event::Shared(Ok(links)) => {
                let links = clean_shared(links);
                match live.server_file() {
                    Some((server, file)) => self.online_shared(&server, &file, Some(links)),
                    None => {
                        if let Some(share) = live.share.as_mut() {
                            share.links = Some(links);
                        }
                    }
                }
            }
            Event::Shared(Err(why)) => self.message = Some(format!("The file is on the server, but couldn't be shared: {why}")),
            Event::Hosting(info) => live.hosting = Some(clean_hosting(info)),
            Event::Upload { sent, total } => live.upload_bytes = (sent, total),
            Event::Reported(error) => {
                self.message =
                    Some(error.map_or_else(|| "Your report was sent to the server's operator".into(), |e| format!("The report wasn't sent: {e}")));
            }
            // Answered above.
            Event::Library { .. } | Event::LibraryPublished { .. } | Event::Net { .. } => {}
            Event::Outside { .. } | Event::OutsideLost { .. } | Event::OutsideKept { .. } => {}
        }
    }

    /// Someone's cursor chat, spotlight, emote or high-five in session `id` (checked again: the host is untrusted
    /// too), or the host saying it reads them.
    fn live_signal_in(&mut self, id: SessionId, peer: u32, sig: Signal) {
        let Some(sig) = sig.clean() else { return };
        let Some(live) = self.live.sessions.get_mut(&id) else { return };
        let name = live.peers.get(&peer).map(|p| p.name.clone());
        match (sig.kind.as_str(), name) {
            // The host takes high-fives too.
            (Signal::READY, _) if sig.text == Signal::HIGH_FIVE && live.info.as_ref().is_some_and(|i| i.me == peer) => {
                live.high_fives = true;
            }
            // The host reads layer tokens: this session's client may send them from now on (it
            // strips them until told, so an older host never chokes on the property), and a
            // client created by a welcome later in this same poll inherits the session flag.
            (Signal::READY, _) if sig.text == Signal::NODE_GUID && live.info.as_ref().is_some_and(|i| i.me == peer) => {
                live.server_reads_guid = true;
                if let Some(c) = live.client.as_mut() {
                    c.note_server_reads_guid();
                }
            }
            // Likewise groups' repeats.
            (Signal::READY, _) if sig.text == Signal::REPEAT && live.info.as_ref().is_some_and(|i| i.me == peer) => {
                live.server_reads_repeat = true;
                if let Some(c) = live.client.as_mut() {
                    c.note_server_reads_repeat();
                }
            }
            (Signal::READY, _) if sig.text.is_empty() && live.info.as_ref().is_some_and(|i| i.me == peer) => {
                live.signals = true;
                if live.spotlighting {
                    self.live.send(id, [ClientMsg::Signal(Signal::spotlight(true))]);
                }
                // Renamed while away, or before the session read signals: the host's hello had
                // the old name.
                self.live_send_name(id);
            }
            (Signal::BRANCH_CURSOR, Some(_)) => live.branch_presence.receive(peer, &sig),
            (Signal::CHAT, Some(_)) if sig.text.is_empty() => {
                live.chats.remove(&peer);
            }
            (Signal::CHAT, Some(_)) => {
                live.chats.insert(peer, sig.text);
            }
            // Someone's hand, or yours passed back with the host's verdict (`live_hand_in` checks
            // who).
            (Signal::HIGH_FIVE, _) => {
                if let Some((to, met)) = sig.high_five_of() {
                    Session::live_hand_in(live, peer, to, met);
                }
            }
            (Signal::EMOTE, Some(name)) => {
                let (Some((kind, page, x, y)), Some(uid)) = (sig.emote_of(), live.doc_uid) else { return };
                let Some(emote) = crate::board::Emote::from_id(kind) else { return };
                if let Some(ds) = self.docs.iter_mut().find(|d| d.uid == uid) {
                    crate::board::record_emote(ds, crate::board::EmoteBurst { emote, page, x, y, at: web_time::Instant::now(), by: Some(name) });
                }
            }
            (Signal::SPOTLIGHT, Some(name)) if sig.on() => {
                // Theirs takes over from yours or anyone else's.
                let outgoing = live.spotlight.filter(|p| *p != peer);
                let new = live.spotlight != Some(peer);
                live.spotlight = Some(peer);
                live.spotlighting = false;
                // `pref.followSpotlight` off: your view stays; the banner offers to follow. A follow
                // of them you already had is yours, so it outlasts their spotlight; one taken up from
                // the spotlight they take over from ends with it.
                if !self.prefs.follow_spotlight {
                    if outgoing.is_some() && live.follow == outgoing && !live.follow_kept {
                        live.unfollow();
                    }
                    if new {
                        live.follow_kept = live.follow == Some(peer);
                    }
                    self.message = Some(format!("{name}{}", super::SPOTLIGHTING_SUFFIX));
                    return;
                }
                live.follow = Some(peer);
                live.followed = None;
                live.follow_kept = false;
                // Their view takes over from an AI agent's in the same file.
                if live.tab.is_some_and(|t| crate::agent::follows_in(self.agent_follow.as_ref(), t)) {
                    self.agent_follow = None;
                }
                self.message = Some(format!("{name} is spotlighting: you follow their view (move it to stop)"));
            }
            (Signal::SPOTLIGHT, Some(name)) if live.spotlight == Some(peer) => {
                live.spotlight = None;
                if live.follow == Some(peer) && !std::mem::take(&mut live.follow_kept) {
                    live.unfollow();
                }
                self.message = Some(format!("{name} stopped spotlighting"));
            }
            _ => {}
        }
    }

    /// Your name from Preferences changed: every session you're in shows you by it.
    pub(crate) fn live_rename(&mut self) {
        let ids: Vec<SessionId> = self.live.sessions.keys().copied().collect();
        for id in ids {
            self.live_send_name(id);
        }
    }

    /// Tell session `id` your name from Preferences when it shows you by another one. The default
    /// name isn't sent: the name the session gave you ("Guest N") stays. A host older than
    /// renaming ignores it.
    fn live_send_name(&mut self, id: SessionId) {
        let name = display_name(&self.prefs);
        let Some(live) = self.live.sessions.get_mut(&id) else { return };
        if name.is_empty() || !live.signals {
            return;
        }
        let Some(info) = live.info.as_mut().filter(|i| i.name != name) else { return };
        info.name.clone_from(&name);
        self.live.send(id, [ClientMsg::Signal(Signal::name(&name))]);
    }

    /// Why cursor chat or a spotlight can't go out now, if it can't.
    pub(super) fn signal_blocker(&self) -> Option<&'static str> {
        let live = self.live();
        if live.status != Status::Live {
            Some("cursor chat and spotlight need a live session")
        } else if !live.signals {
            Some("the session's host runs an older version without cursor chat and spotlight")
        } else {
            None
        }
    }

    /// Show `text` next to your pointer for everyone (empty closes it); returns it as sent
    /// (control characters out, at most [`Signal::MAX_CHAT`] characters).
    pub fn live_chat(&mut self, text: &str) -> Result<String> {
        let sig = Signal::chat(text).clean().unwrap_or_default();
        if sig.text.is_empty() && self.live().chat.is_empty() {
            return Ok(String::new());
        }
        if let Some(why) = self.signal_blocker() {
            return Err(EngineError::Disabled("collab.cursorChat".into(), why.into()));
        }
        let Some(live) = self.live_mut() else { return Ok(String::new()) };
        if sig.text != live.chat {
            live.chat.clone_from(&sig.text);
            let id = live.id;
            self.live.send(id, [ClientMsg::Signal(sig.clone())]);
        }
        Ok(sig.text)
    }

    /// Why an emote can't go to the others in the active document's session now, if it can't.
    pub fn emote_blocker(&self) -> Option<&'static str> {
        let live = self.live();
        if live.status != Status::Live {
            Some("emotes need a live session")
        } else if !live.signals {
            Some("the session's host runs an older version without emotes")
        } else if !self.live_shared() {
            Some("the file in front isn't the live session's file")
        } else {
            None
        }
    }

    /// Pass a `kind` emote at `(x, y)` on `page` on to the others in the active document's session.
    /// False when nobody else gets it: no live session, a host without signals, or a tab that isn't
    /// the session's document.
    pub(crate) fn live_emote(&mut self, kind: &str, page: NodeId, x: f64, y: f64) -> bool {
        if self.emote_blocker().is_some() {
            return false;
        }
        let Some(id) = self.live_mut().map(|l| l.id) else { return false };
        self.live.send(id, [ClientMsg::Signal(Signal::emote(kind, page, x, y))]);
        true
    }

    /// Start (`on`) or stop asking everyone to follow your view.
    pub fn live_spotlight(&mut self, on: bool) -> Result<()> {
        if on == self.live().spotlighting {
            return Ok(());
        }
        if on && let Some(why) = self.signal_blocker() {
            return Err(EngineError::Disabled("collab.spotlight".into(), why.into()));
        }
        let Some(live) = self.live_mut() else { return Ok(()) };
        if on {
            live.unfollow();
            live.spotlight = None;
        }
        live.spotlighting = on;
        let id = live.id;
        self.live.send(id, [ClientMsg::Signal(Signal::spotlight(on))]);
        Ok(())
    }

    /// Session `id`'s welcome: start the sync client; the host keeps editing the document it
    /// shared, a guest opens the host's file as a new tab (or gets it again in that tab after a
    /// reconnect).
    pub(super) fn live_welcome(&mut self, id: SessionId, welcome: ServerMsg) {
        let mut client = match Client::join(welcome) {
            Ok(c) => c,
            Err(e) => return self.live_fail(id, format!("Couldn't open the shared file: {e}")),
        };
        // This connection already proved it reads layer tokens (a signal from this poll or an
        // earlier one): hand that to the fresh client now, before anything it sends — including
        // offline work merged below, whose first flush would otherwise strip the tokens and let
        // the server derive different ones than the ones shown here.
        if self.live.sessions.get(&id).is_some_and(|l| l.server_reads_guid) {
            client.note_server_reads_guid();
        }
        if self.live.sessions.get(&id).is_some_and(|l| l.server_reads_repeat) {
            client.note_server_reads_repeat();
        }
        let mut merged = None;
        let Some(live) = self.live.sessions.get(&id) else { return };
        let existing = live.doc_uid.filter(|u| self.docs.iter().any(|d| d.uid == *u));
        let (uid, synced) = match (live.role(), existing) {
            (Some(Role::Host), Some(uid)) => {
                if let Some(ds) = self.docs.iter_mut().find(|d| d.uid == uid) {
                    let was_dirty = ds.is_dirty();
                    // Undo is per user from now on: earlier whole-document steps would revert
                    // others' edits.
                    ds.history.undo.clear();
                    ds.history.redo.clear();
                    ds.doc_mut().set_client_id(client.id());
                    if !was_dirty {
                        ds.mark_saved();
                    }
                }
                // Edits made since hosting started go out with the first sync.
                (uid, None)
            }
            (Some(Role::Guest), Some(uid)) => {
                // Joining again in this tab, or the file you published arriving from the server.
                merged = self.live_merge_offline_work(id, uid, &mut client);
                let doc = with_own_library(&self.docs, uid, client.document().clone());
                let was_dirty = self.docs.iter().find(|d| d.uid == uid).is_some_and(DocState::is_dirty);
                self.apply_remote(uid, doc.clone());
                if let Some(ds) = self.docs.iter_mut().find(|d| d.uid == uid) {
                    // Undo is per user from now on: earlier whole-document steps would revert
                    // others' edits.
                    ds.history.undo.clear();
                    ds.history.redo.clear();
                    if !was_dirty {
                        ds.mark_saved();
                    }
                }
                (uid, Some(doc))
            }
            (Some(Role::Guest), None) => {
                // The session's file gets a tab of its own, in front, on its opening page.
                let mut ds = DocState::new(client.document().clone(), None);
                if let Some(page) = joined_opening_page(&ds.doc).filter(|p| *p != ds.page) {
                    ds.page = page;
                    ds.zoom_to_fit();
                }
                self.message = Some(match crate::components::cycle_text(&ds.doc) {
                    Some(names) => format!("Joined {}. {}", ds.doc.name, loop_notice(&names)),
                    None => format!("Joined {}", ds.doc.name),
                });
                let opened = (ds.uid, Some(ds.doc.clone()));
                self.active = self.docs.len();
                self.docs.push(ds);
                opened
            }
            _ => return,
        };
        // A view or comment link: the editing tools are off.
        if let Some(why) = limited_by(client.access())
            && self.tab() == Some(uid)
            && !tool_left(why, self.tool.tool)
        {
            self.set_tool(ToolId::Move);
        }
        let Some(live) = self.live.sessions.get_mut(&id) else { return };
        let doc = client.document();
        if let Some(info) = live.info.as_mut() {
            info.file_name = doc.name.clone();
            info.pages = doc.pages.iter().map(|p| PageInfo { id: p.0, name: doc.node(*p).map(|n| n.name.clone()).unwrap_or_default() }).collect();
        }
        live.doc_uid = Some(uid);
        live.tab = Some(uid);
        live.synced = synced;
        live.client = Some(client);
        live.deferred.clear();
        live.stranded = None;
        let open_on = live.open_on.take();
        let library_main = live.library_main.take();
        self.live.send(id, merged);
        if let Some(layer) = open_on.filter(|_| self.tab() == Some(uid)) {
            self.live_open_on(layer);
            if let Some(back) = library_main {
                self.live_library_main_opened(layer, back);
            }
        }
    }

    /// A team library's file that Go to main component joined is open on `main`: with the main
    /// selected there, Return to instance goes back; a main the file no longer has is said so.
    fn live_library_main_opened(&mut self, main: NodeId, back: LibraryMain) {
        let found = self.ds().is_ok_and(|ds| {
            ds.selection == [main]
                && ds
                    .doc
                    .node(main)
                    .is_some_and(|n| matches!(n.kind, figcraft_doc::NodeKind::Component { .. } | figcraft_doc::NodeKind::ComponentSet { .. }))
        });
        if found {
            self.set_return_point(back.from, back.instance);
        } else {
            self.message = Some(format!("{}: the main component isn't in this file any more", back.name));
        }
    }

    /// The file a join link named a layer of (`&node=`) opens on it: its page, selected and zoomed
    /// to as Zoom to selection does; a page's id opens that page as `page.select` does. A layer that
    /// is gone, or isn't on a page, and a divider leave the file as it opened (no error: the join
    /// still worked).
    fn live_open_on(&mut self, layer: NodeId) {
        let Ok(ds) = self.ds_mut() else { return };
        if ds.doc.pages.contains(&layer) {
            if !ds.doc.is_divider(layer) {
                ds.open_page(layer);
                ds.selection.clear();
                ds.text_edit = None;
            }
            return;
        }
        if crate::cmd::edit::select_and_page(self, vec![layer]).is_err() {
            return;
        }
        if let Ok(ds) = self.ds_mut() {
            ds.fit_selection_when_sized = ds.zoom_to_selection();
        }
    }

    /// Session `id` is back on document `uid` after it couldn't go on, and the server's version is
    /// about to replace the tab's: what you did since goes on top of it as one edit of `client`,
    /// returned to send, the way two people's edits merge. What can't (the same thing changed both
    /// ways, or layers `client` can't make) leaves the server's as it is, and your whole version opens
    /// beside it, unsaved, so nothing is lost.
    fn live_merge_offline_work(&mut self, id: SessionId, uid: u64, client: &mut Client) -> Option<ClientMsg> {
        let held = self.live.sessions.get(&id)?.stranded.as_ref()?;
        let local = self.docs.iter().find(|d| d.uid == uid)?.doc.clone();
        let name = local.name.clone();
        let plan = merge::plan(held.confirmed.document(), &local, client.document()).ok();
        let mine = plan.as_ref().map(|p| p.changes(Side::Branch));
        if mine.is_some_and(<[Change]>::is_empty) {
            self.message = Some(format!("Reconnected to {name}"));
            return None;
        }
        let me = u64::from(client.id());
        let own = mine.is_some_and(|m| m.iter().all(|c| !matches!(c, Change::Create { id, .. } if id.0 >> 32 != me)));
        let merged = plan.as_ref().filter(|_| own).and_then(|p| p.merge(client.document(), Side::Branch, &|_| Some(Side::Main)).ok());
        let sent = merged.and_then(|(mut doc, touched)| {
            doc.mark_dirty(touched);
            client.edit_with(&doc, Some("Changes made while disconnected")).ok()
        });
        if sent.is_some() && plan.is_some_and(|p| p.conflicts.is_empty()) {
            self.message = Some(format!("Reconnected to {name}. What you changed while disconnected is in the file"));
            return sent.flatten();
        }
        let mut copy = DocState::new((*local).clone(), None);
        let copy_name = format!("{name} (offline copy)");
        Arc::make_mut(&mut copy.doc).name.clone_from(&copy_name);
        self.docs.push(copy);
        self.message = Some(format!(
            "Reconnected to {name}. Some of what you changed while disconnected couldn't go in: your whole version is open beside it as “{copy_name}”"
        ));
        sent.flatten()
    }

    /// Join session `id` again in its tab (see [`Live::strand`]): nothing is needed from the
    /// connection that was lost.
    pub(super) fn live_rejoin(&mut self, cmd: &str, id: SessionId) -> Result<()> {
        let name = display_name(&self.prefs);
        let Some((link, resume)) = self.live.sessions.get(&id).and_then(|l| l.stranded.as_ref()).map(|s| (s.link.clone(), s.resume)) else {
            return Err(crate::bad(cmd, "this file has no live session to join again"));
        };
        self.live.leave(id);
        let net = self.live.link.reach(cmd, Some(&link))?;
        // As the client you were when the server still knows it, so the layers you made are yours to
        // send; the whole document is asked for (no change is "after" this number).
        net.join_resuming(id, &link, &name, Some(Resume { seq: u64::MAX, ..resume })).map_err(|e| crate::bad(cmd, e))?;
        if let Some(live) = self.live.sessions.get_mut(&id) {
            live.status = Status::Connecting;
        }
        Ok(())
    }

    /// Session `id` is over with a message: it couldn't be joined, it was refused or ended for
    /// good, or sync broke. Its tab shows why, and a session you were in can be joined again there.
    pub(super) fn live_fail(&mut self, id: SessionId, reason: String) {
        log::warn!("live session: {reason}");
        self.live.leave(id);
        if let Some(live) = self.live.sessions.get_mut(&id) {
            live.strand();
            live.status = Status::Failed { reason: reason.clone() };
        }
        self.message = Some(reason);
    }

    /// Why document `uid` can't be edited now, if it can't: you may only view it (or view and
    /// comment on it: see [`live_comment_edit`](Self::live_comment_edit)) in its session, or it is
    /// on its way to a server, or it is the empty tab of an online file whose server couldn't be
    /// reached when the session was restored.
    pub fn live_read_only(&self, uid: u64) -> Option<&'static str> {
        if self.restore.unreachable(uid).is_some() {
            return Some(crate::restore::UNREACHABLE);
        }
        let live = self.live.doc(uid)?;
        match &live.client {
            Some(c) => limited_by(c.access()),
            None if live.status.active() && live.role() != Some(Role::Host) && !live.disconnected() => Some(PUBLISHING),
            None => None,
        }
    }

    /// Whether `doc` is session document `uid` with nothing but comment threads changed, and the
    /// link it was joined with lets you comment: such an edit goes through where others are refused.
    pub(crate) fn live_comment_edit(&self, uid: u64, doc: &Document) -> bool {
        let client = self.live.doc(uid).and_then(|l| l.client.as_ref());
        client.is_some_and(|c| c.access() == Access::Comment && c.changes_only_comments(doc))
    }

    /// Whether document `uid` is in a live session whose server hasn't said it reads groups'
    /// repeats (an older one couldn't decode them): a repeat edit there wouldn't be shared.
    pub(crate) fn live_drops_repeats(&self, uid: u64) -> bool {
        self.live.doc(uid).is_some_and(|l| !l.server_reads_repeat && !l.client.as_ref().is_some_and(|c| c.server_reads_repeat()))
    }

    /// The active document can't be edited now (see [`live_read_only`](Self::live_read_only)).
    pub fn active_read_only(&self) -> Option<&'static str> {
        self.tab().and_then(|uid| self.live_read_only(uid))
    }
}
