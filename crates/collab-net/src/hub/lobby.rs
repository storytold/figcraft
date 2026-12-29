//! The lobby of a private session an app hosts: nobody gets in on a link alone. Each invite is for
//! one person and works once; whoever says hello with it waits, seeing nothing of the file, until
//! the person hosting lets them in or turns them away. Once in, the invite only brings back the
//! same client after a dropped connection, proven by the reconnect secret its welcome carried.
//!
//! Nothing here is new on the wire: a hello that waits is simply not answered yet, and a `Pong`
//! every few seconds (which clients ignore) keeps the connection from counting as dead. So an app
//! from before private sessions waits and joins like this one, as long as it reads links that pin
//! the host's certificate (0.19.0 and later). Don't add a message clients must understand here
//! without gating it on their `client_version`.

use figcraft_collab::message::{PROTOCOL, shows_code};
use figcraft_collab::same_secret;
use figcraft_engine::live::Knock;

use super::backend::Backend;
use super::conn::{encode, refuse};
use super::door;
use super::hosting::clean_name;
use super::limits::Admission;
use super::queue::{Charges, Line};
use super::{Access, BARRED, BTreeMap, Duration, Event, Hello, Hub, Inbox, Instant, Pending, ServerMsg, TcpStream, earliest, unsupported};

/// How long someone may wait.
const MAX_WAIT: Duration = Duration::from_secs(600);
/// Most people waiting, and most of them with the same invite (a link that got around).
const MAX_WAITING: usize = 16;
const MAX_PER_INVITE: usize = 2;
/// Most invites a session keeps.
const MAX_INVITES: usize = 256;

/// Why a used invite is refused ("isn't valid" is final for clients: they don't keep trying).
const USED: &str = "this invite isn't valid any more: it was used already (ask the host for a new one)";
/// Why someone the host turned away is refused.
const DECLINED: &str = "the host didn't let you in";

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Open,
    /// Client `id` came in with it.
    Used(u32),
}

struct Ticket {
    id: u32,
    token: String,
    access: Access,
    state: State,
}

struct Waiting {
    conn: u64,
    hello: Hello,
    c: Pending,
    ticket: u32,
    access: Access,
    since: Instant,
    pong: Instant,
}

/// See the module docs.
pub(super) struct Lobby {
    tickets: Vec<Ticket>,
    waiting: BTreeMap<u32, Waiting>,
    /// The last request's number.
    last: u32,
    /// How often someone waiting hears a `Pong`, well within the silence a client gives up after
    /// (45 s); it also finds out who hung up.
    every: Duration,
    /// Tells the person hosting.
    inbox: Inbox,
}

impl Lobby {
    pub(super) fn new(inbox: Inbox, every: Duration) -> Self {
        Self { tickets: Vec::new(), waiting: BTreeMap::new(), last: 0, every, inbox }
    }

    /// When it next has something to do.
    pub(super) fn due(&self) -> Option<Instant> {
        earliest(self.waiting.values().map(|w| Some(w.pong)))
    }

    /// The connections waiting.
    pub(super) fn lines(&self) -> impl Iterator<Item = (&Line, &TcpStream)> {
        self.waiting.values().map(|w| (&w.c.out, &w.c.sock))
    }

    /// Client `id` was removed: their invite doesn't bring them back.
    pub(super) fn revoke(&mut self, id: u32) {
        self.tickets.retain(|t| t.state != State::Used(id));
    }

    /// The invite `token` is (every one is compared, so the time taken tells nothing).
    fn ticket(&self, token: &str) -> Option<&Ticket> {
        self.tickets.iter().fold(None, |found, t| if same_secret(token, &t.token) { Some(t) } else { found })
    }

    /// Turn away everyone waiting with invite `ticket`, saying `why`.
    fn turn_away(&mut self, ticket: u32, why: &str) {
        self.waiting.retain(|_, w| {
            let goes = w.ticket == ticket;
            if goes {
                refuse(&w.c.out, why);
            }
            !goes
        });
    }

    /// Tell the person hosting who waits, and that invites `closed` don't let anyone in any more.
    fn tell(&self, closed: Vec<u32>) {
        let waiting = self.waiting.iter().map(|(&id, w)| Knock {
            id,
            name: match clean_name(&w.hello.name) {
                n if n.is_empty() => "Guest".to_string(),
                n => n,
            },
            address: w.c.ip.to_string(),
            access: w.access,
            code: w.c.code.clone(),
            shows_code: shows_code(&w.hello.client_version),
        });
        self.inbox.push(Event::Lobby { waiting: waiting.collect(), closed });
    }
}

impl<B: Backend> Hub<B> {
    /// Keep invite `id`: whether there was room for it. The person hosting waits for the answer,
    /// so an invite the lobby didn't keep is never handed out.
    pub(super) fn invite(&mut self, id: u32, token: String, access: Access) -> bool {
        let Some(l) = self.lobby.as_mut().filter(|l| l.tickets.len() < MAX_INVITES) else { return false };
        l.tickets.push(Ticket { id, token, access, state: State::Open });
        true
    }

    /// A hello to a private session: a client coming back goes in, someone new waits.
    pub(super) fn knock(&mut self, conn: u64, mut hello: Hello, c: Pending) {
        let (Some(l), Some(file)) = (self.lobby.as_mut(), self.local.as_ref()) else { return };
        if hello.protocol != PROTOCOL {
            return refuse(&c.out, &unsupported(hello.protocol));
        }
        if hello.file != *file {
            return refuse(&c.out, "this invite is for another file or an earlier session");
        }
        let Some(t) = l.ticket(&hello.token) else { return refuse(&c.out, "wrong session token") };
        let (ticket, access, state) = (t.id, t.access, t.state);
        // Nothing needs the secret from here.
        hello.token.clear();
        if self.barred.get(file).is_some_and(|b| b.contains(&c.ip)) {
            log::info!("event=refused ip={} reason=removed", c.ip);
            return refuse(&c.out, BARRED);
        }
        if let State::Used(id) = state {
            let back = hello.resume.filter(|r| r.client_id == id);
            let proven = back.is_some_and(|r| self.rooms.get(file).is_some_and(|room| room.server.proves(&r)));
            if !proven {
                return refuse(&c.out, USED);
            }
            self.seat(conn, hello, c, Admission { access, link: None });
            return;
        }
        // Someone new: whoever they say they were doesn't count.
        hello.resume = None;
        let same = l.waiting.values().filter(|w| w.ticket == ticket).count();
        if l.waiting.len() >= MAX_WAITING || same >= MAX_PER_INVITE {
            return refuse(&c.out, "too many people are waiting to be let in: try again later");
        }
        l.last = l.last.saturating_add(1);
        let now = Instant::now();
        l.waiting.insert(l.last, Waiting { conn, hello, c, ticket, access, since: now, pong: now + l.every });
        l.tell(Vec::new());
    }

    /// The person hosting lets in, or turns away, who waits as `request`.
    /// What came of it: an error says why someone who was to be let in didn't get in.
    pub(super) fn answer_knock(&mut self, request: u32, admit: bool) -> Result<(), String> {
        let gone = || "they stopped waiting before you answered".to_string();
        let l = self.lobby.as_mut().ok_or_else(gone)?;
        let w = l.waiting.remove(&request).ok_or_else(gone)?;
        let ticket = w.ticket;
        if !admit {
            // The invite goes too: whoever holds it isn't who it was for.
            refuse(&w.c.out, DECLINED);
            l.tickets.retain(|t| t.id != ticket);
            l.turn_away(ticket, USED);
            l.tell(vec![ticket]);
            return Ok(());
        }
        // Someone at their address was removed while they waited: that address stays out, as it
        // does for a new hello. The invite is still theirs, from another address.
        if self.local.as_ref().and_then(|file| self.barred.get(file)).is_some_and(|b| b.contains(&w.c.ip)) {
            log::info!("event=refused ip={} reason=removed", w.c.ip);
            refuse(&w.c.out, BARRED);
            l.tell(Vec::new());
            return Err("they weren't let in: someone at their address was removed from this session".into());
        }
        // They came from another network, and that was turned off while this answer was on its way
        // ([`door_shut`](Self::door_shut) hasn't got to them yet). The invite is still theirs too.
        if w.c.way.is_shut() {
            refuse(&w.c.out, door::SHUT);
            l.tell(Vec::new());
            return Err("they weren't let in: they came from another network, and you stopped letting those in".into());
        }
        let seated = self.seat(w.conn, w.hello, w.c, Admission { access: w.access, link: None });
        let l = self.lobby.as_mut().ok_or_else(gone)?;
        // The session refused them (it is full): the invite is still theirs.
        let Some(id) = seated else {
            l.tell(Vec::new());
            return Err("they weren't let in: the session had no room for them".into());
        };
        for t in l.tickets.iter_mut().filter(|t| t.id == ticket) {
            t.state = State::Used(id);
        }
        l.turn_away(ticket, USED);
        l.tell(vec![ticket]);
        Ok(())
    }

    /// The way in for other networks was shut: whoever came by it and waits is turned away. Their
    /// invite stays theirs, for another way in or another time.
    pub(super) fn door_shut(&mut self) {
        let Some(l) = self.lobby.as_mut() else { return };
        let before = l.waiting.len();
        l.waiting.retain(|_, w| {
            let goes = w.c.way.is_shut();
            if goes {
                refuse(&w.c.out, door::SHUT);
            }
            !goes
        });
        if l.waiting.len() != before {
            l.tell(Vec::new());
        }
    }

    /// Keep who waits connected; let go of who hung up or waited too long.
    pub(super) fn tend_lobby(&mut self, now: Instant) {
        let Some(l) = self.lobby.as_mut().filter(|l| l.due().is_some_and(|d| d <= now)) else { return };
        let Some(pong) = encode(&ServerMsg::Pong) else { return };
        let (before, every) = (l.waiting.len(), l.every);
        l.waiting.retain(|_, w| {
            if now.saturating_duration_since(w.since) >= MAX_WAIT {
                refuse(&w.c.out, "nobody let you in: ask the host, then try again");
                return false;
            }
            if w.pong > now {
                return true;
            }
            w.pong = now + every;
            w.c.out.push(&pong, &mut Charges::default(), false).is_ok()
        });
        if l.waiting.len() != before {
            l.tell(Vec::new());
        }
    }
}
