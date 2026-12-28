//! Branches share their file's people, but never its canvas coordinates.
//! Use an optional signal so clients without branch cursors see an idle Main tab.
use std::collections::BTreeMap;
use web_time::{Duration, Instant};

use figcraft_collab::message::BranchCursor;

use super::{ClientMsg, Live, Presence, Session, SessionId, Signal};

#[derive(Default)]
pub(super) struct BranchPresence {
    pub(super) peers: BTreeMap<u32, (String, Presence)>,
    pointer: Option<(u64, f64, f64)>,
    sent: Option<BranchCursor>,
    last: Option<Instant>,
    pub(super) reconnecting: bool,
}

impl BranchPresence {
    pub(super) fn receive(&mut self, peer: u32, signal: &Signal) {
        if let Some(c) = signal.branch_cursor_of() {
            self.peers.insert(peer, (c.branch, Presence { cursor: c.point, ..Presence::default() }));
        } else if signal.text.is_empty() {
            self.peers.remove(&peer);
        }
    }

    pub(super) fn resend(&mut self) {
        self.last = None;
    }
}

impl Live {
    /// The peer's branch id. Names are resolved locally, never supplied by the peer.
    pub fn peer_branch(&self, peer: u32) -> Option<&str> {
        self.branch_presence.peers.get(&peer).map(|(id, _)| id.as_str())
    }

    /// Only coordinates for this canvas, even when two branches share page ids.
    pub fn peer_presence(&self, peer: u32, branch: Option<&str>) -> Option<&Presence> {
        match (branch, self.branch_presence.peers.get(&peer)) {
            (Some(id), Some((other, p))) if id == other => Some(p),
            (None, None) => self.presence.get(&peer),
            _ => None,
        }
    }
}

impl Session {
    /// The parent and branch id only for an active, shared branch tab.
    pub fn presence_branch(&self) -> Option<(u64, &str)> {
        let (uid, id) = self.ds().ok()?.branch_of.as_ref()?;
        self.live_branch_shared(*uid, id).then_some((*uid, id.as_str()))
    }

    /// Share people with the parent without routing edit or host commands to it.
    pub fn people_live(&self) -> &Live {
        self.presence_branch().and_then(|(uid, _)| self.live.doc(uid)).unwrap_or_else(|| self.live())
    }

    /// A branch name from this file, for the people menu.
    pub fn people_branch_name(&self, id: &str) -> Option<&str> {
        let uid = self.people_live().doc_uid?;
        self.docs.iter().find(|d| d.uid == uid)?.branches.iter().find(|b| b.id == id).map(|b| b.name.as_str())
    }

    pub(super) fn branch_pointer(&mut self, at: Option<(f64, f64)>, immediate: bool) -> bool {
        let Some((uid, _)) = self.presence_branch() else { return false };
        let tab = self.docs[self.active].uid;
        if let Some(live) = self.live.doc_mut(uid) {
            // Explicit collab.cursor calls may have no later frame to flush a pending update.
            if immediate {
                live.branch_presence.resend();
            }
            live.branch_presence.pointer = at.filter(|(x, y)| x.is_finite() && y.is_finite()).map(|(x, y)| (tab, x, y));
        }
        true
    }

    /// Coalesce motion below the signal budget. Send tab transitions immediately.
    pub(super) fn present_branch(&mut self, id: SessionId) {
        let Some(live) = self.live.get(id).filter(|l| l.signals && l.shared_branches) else { return };
        let active = self.presence_branch().filter(|(uid, _)| Some(*uid) == live.doc_uid);
        let state = &live.branch_presence;
        let cursor = active.map(|(_, branch)| {
            let tab = &self.docs[self.active];
            let point = state.pointer.filter(|(uid, _, _)| *uid == tab.uid).map(|(_, x, y)| (tab.page, x, y));
            BranchCursor { branch: branch.to_owned(), point }
        });
        if !state.reconnecting && cursor == state.sent && (state.last.is_some() || cursor.is_none()) {
            return;
        }
        if cursor.as_ref().map(|c| &c.branch) == state.sent.as_ref().map(|c| &c.branch)
            && state.last.is_some_and(|t| t.elapsed() < Duration::from_millis(70))
        {
            return;
        }
        let signal = Signal::branch_cursor(cursor.as_ref());
        if let Some(live) = self.live.sessions.get_mut(&id) {
            live.branch_presence.reconnecting = false;
            live.branch_presence.sent = cursor;
            live.branch_presence.last = Some(Instant::now());
        }
        self.live.send(id, [ClientMsg::Signal(signal)]);
    }
}
