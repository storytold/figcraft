//! The ports home routers kept open after they were asked to close them, of every private session
//! together: the one place that says which are still to be removed by hand. A port is the router's,
//! not a session's, so what one session opens settles what another one left.
//!
//! Invariants:
//! - A port some session has open is never here: people come in through it, and the host must not
//!   be told to remove it. It goes when a session opens it ([`KeptPorts::taken`]), and news of it
//!   that comes later is dropped ([`outside_kept`]).
//! - While any session waits for its router, nothing new is said: that session may take the port
//!   over. Its answer, its end or turning it off settles it.
//! - A session shows its first one here whenever it has nothing open or asked for ([`refresh`]).
//! - What is here outlives its session until it was said ([`say_kept`]), or the app quits and keeps
//!   it for the next start ([`KeptPorts::unsaid`]).

use super::private::{Kept, Outside, Private, port_of};
use super::types::SessionId;
use super::{Live, Session, Status};

struct Left {
    /// The session that opened it (it may be over).
    session: SessionId,
    port: Kept,
    /// The person hosting was told.
    said: bool,
}

/// See the module docs.
#[derive(Default)]
pub(crate) struct KeptPorts(Vec<Left>);

impl KeptPorts {
    /// A router kept `port`, which `session` had opened.
    pub(super) fn add(&mut self, session: SessionId, port: Kept) {
        let same = |l: &&mut Left| l.session == session && (&l.port.router, l.port.port) == (&port.router, port.port);
        match self.0.iter_mut().find(same) {
            Some(l) => (l.port, l.said) = (port, false),
            None => self.0.push(Left { session, port, said: false }),
        }
    }

    /// A session has outside `port` on `router` open now, whoever had it before.
    fn taken(&mut self, router: &str, port: u16) {
        self.0.retain(|l| (l.port.router.as_str(), l.port.port) != (router, port));
    }

    /// `session` asks its router again: what it left is said once more, unless that takes it over.
    pub(super) fn asked_again(&mut self, session: SessionId) {
        self.0.iter_mut().filter(|l| l.session == session).for_each(|l| l.said = false);
    }

    fn of(&self, session: SessionId) -> Option<&Kept> {
        self.0.iter().find(|l| l.session == session).map(|l| &l.port)
    }

    /// Those nobody was told of, for the next start to tell.
    pub(super) fn unsaid(&self) -> Vec<Kept> {
        self.0.iter().filter(|l| !l.said).map(|l| l.port.clone()).collect()
    }
}

/// `live` is a private session that waits for its router's answer.
fn asks(live: &Live) -> bool {
    live.status == Status::Live && live.private.as_ref().is_some_and(|p| p.outside == Outside::Asking)
}

/// There is a kept port to tell the person hosting of now.
pub(super) fn to_say(s: &Session) -> bool {
    s.live.kept.0.iter().any(|l| !l.said) && !s.live.iter().any(asks)
}

/// A router didn't remove an outside port of private session `id`. The session may be over (Stop
/// sharing): the port is the router's to keep either way. Said by [`say_kept`].
pub(super) fn outside_kept(s: &mut Session, id: SessionId, kept: Kept) {
    // Open for a session: this one asked again, or another took it over, before the news came.
    let has = |p: &Private| matches!(&p.outside, Outside::Open(at) if p.router == kept.router && port_of(at) == Some(kept.port));
    if !s.live.iter().filter_map(|l| l.private.as_ref()).any(has) {
        s.live.kept.add(id, kept);
    }
}

/// A session opened outside `port` on `router`.
pub(super) fn opened(s: &mut Session, router: &str, port: u16) {
    s.live.kept.taken(router, port);
    refresh(s);
}

/// What each private session shows of its kept ports: the first one while it has no port open or
/// asked for, and none once another session took it over.
pub(super) fn refresh(s: &mut Session) {
    let lives = &mut s.live;
    // Said, and its session is over: nothing shows it any more.
    lives.kept.0.retain(|l| !l.said || lives.sessions.contains_key(&l.session));
    for (id, live) in &mut lives.sessions {
        let Some(p) = live.private.as_mut() else { continue };
        match (&p.outside, lives.kept.of(*id)) {
            (Outside::Off | Outside::Failed(_) | Outside::Kept(_), Some(k)) => p.outside = Outside::Kept(k.clone()),
            (Outside::Kept(_), None) => p.outside = Outside::Off,
            _ => {}
        }
    }
}

/// Bring what the sessions show up to date and say what is to be said, ahead of whatever else
/// there is to say. A session has one message, and the last note wins: said one by one, a join or
/// another port in the same pass would replace the only word the host gets about a port left open.
pub(super) fn say_kept(s: &mut Session) {
    refresh(s);
    if !to_say(s) {
        return;
    }
    let mut said: Vec<String> = Vec::new();
    for l in s.live.kept.0.iter_mut().filter(|l| !l.said) {
        l.said = true;
        said.push(l.port.told());
    }
    said.extend(s.message.take());
    s.message = Some(said.join(". "));
}
