//! The browser client's connection logic, free of the browser so it runs (and is tested) on any
//! target: a [`Driver`] reacts to socket events and to the clock the way the native guest's
//! threads do — hello on open (resuming as the same client after a drop), presence held until the
//! welcome and changes made for an earlier connection dropped (the sync client sends again what
//! the server didn't get), presence throttled to about 30 a second (latest wins), a ping every
//! keep-alive interval, a connection that goes silent counted as dropped, and reconnects with
//! growing pauses after a live connection drops. The browser layer (`web.rs`) feeds it the
//! WebSocket's events and wakes it at [`Driver::deadline`].
//!
//! A join by code ([`GuestConfig::code`]) first asks the server which file the code opens on a
//! connection of its own, then joins that file as with a link; a server that doesn't know the
//! code (or can't be reached) ends the join with the reason.
//!
//! Publishing ([`Driver::publish`]) and the requests sent in the background
//! ([`Driver::asking`]) first ask a server things on managing connections of their own (see
//! `exchange.rs`), each waiting for its answers as long as a large upload may take; a publish then
//! joins the new file.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use figcraft_collab::delta_snapshot::DEFAULT_MAX_MATERIALIZED_BYTES;
use figcraft_collab::message::{self, CatchUp, ClientMsg, ImageBytes, MAX_IMAGES_PER_REQUEST, Presence, ServerMsg};
use figcraft_engine::live::{Event, Status};
// `std::time::Instant` on native builds; the browser's clock in the web build.
use web_time::Instant;

use crate::exchange::{self, Exchange, Then};
use crate::inbox::Inbox;
use crate::invite::Endpoint;
use crate::join::{GuestConfig, Next, Outcome, Resuming, Seen, Taken, after, ask, closed, hello, resolved, take, too_large, unresolved};
use crate::limits::NetLimits;
use crate::requests::Publish;
use crate::throttle::{PRESENCE_INTERVAL, Paced, Throttle, earliest};

/// A WebSocket the driver opens, writes and closes; what it receives comes back through the
/// driver's event methods.
pub(crate) trait Socket {
    /// Start connecting to `url` (one connection at a time: the driver closes the last first).
    fn open(&mut self, url: &str) -> Result<(), String>;
    /// Send one binary message; false when the connection can't take it.
    fn send(&mut self, bytes: &[u8]) -> bool;
    /// Close the connection normally; it reports nothing more.
    fn close(&mut self);
}

/// Where a client keeps the images it has seen, by content hash (the browser's IndexedDB), so a
/// file it opens again comes without them ([`message::IMAGE_CACHE`]).
pub(crate) trait ImageStore {
    /// Look up `wanted`, each key with the length the welcome gives its image, copying out only
    /// what a [`Lookup`] of them takes; what is found comes back through [`Driver::found`] with
    /// `lookup` (later, never from inside this call), which takes only bytes that still hash to
    /// their key.
    fn find(&mut self, lookup: u64, wanted: Vec<(String, u64)>);
    /// Keep these images (their bytes hash to their keys).
    fn keep(&mut self, images: Vec<(String, Arc<Vec<u8>>)>);
}

/// What a cache lookup copies out of the cache as its values come: a value is copied only if it is
/// as long as the welcome says its key's image is, each key once, and no more bytes in all than
/// the welcome's images declare. So whatever the cache holds, a lookup holds no more than the
/// images the welcome's limits were checked with; a value of another length is passed over, and
/// the server is asked for that image (and what it sends is kept in its place).
pub(crate) struct Lookup {
    lens: HashMap<String, u64>,
    left: u64,
    found: Vec<(String, Arc<Vec<u8>>)>,
}

impl Lookup {
    pub(crate) fn new(wanted: Vec<(String, u64)>) -> Self {
        let left = wanted.iter().fold(0u64, |sum, (_, n)| sum.saturating_add(*n));
        Self { lens: wanted.into_iter().collect(), left, found: Vec::new() }
    }

    /// A kept value of `len` bytes under `key`: `copy` makes its bytes, and runs only if the
    /// lookup takes it.
    pub(crate) fn offer(&mut self, key: &str, len: u64, copy: impl FnOnce() -> Vec<u8>) {
        if self.lens.get(key) != Some(&len) || len > self.left {
            return;
        }
        self.lens.remove(key);
        self.left -= len;
        self.found.push((key.to_string(), Arc::new(copy())));
    }

    /// What was taken, for [`Driver::found`].
    pub(crate) fn found(self) -> Vec<(String, Arc<Vec<u8>>)> {
        self.found
    }
}

/// How long the cache may take to answer before the server is asked for every image.
pub(crate) const LOOKUP_TIMEOUT: Duration = Duration::from_secs(10);
/// Image bytes asked for at once ([`ClientMsg::Images`]): at least one image per request, as
/// many as fit this, so a server never queues more for one client than its limits take.
pub(crate) const IMAGE_BATCH: u64 = 8 << 20;
/// Image bytes asked for and not yet received.
pub(crate) const IMAGES_IN_FLIGHT: u64 = 32 << 20;
/// Messages held behind a lean welcome while its images come, at most: a busy file's edits of a
/// few minutes. Their bytes count against the message size limit too.
pub(crate) const MAX_HELD: usize = 65_536;

/// A lean welcome ([`CatchUp::Lean`]) waiting for its images: from the cache first, then from
/// the server. The messages after it wait too, so the engine gets everything in order.
struct Filling {
    welcome: ServerMsg,
    /// The images still without bytes: their place in the welcome's list.
    wanted: HashMap<String, usize>,
    /// This connection's cache lookup ([`Driver::found`]).
    lookup: u64,
    looked_up: bool,
    /// Keys to ask the server for, in order, and those asked for, with their lengths.
    to_ask: VecDeque<String>,
    asked: HashMap<String, u64>,
    in_flight: u64,
    held: Vec<ServerMsg>,
    /// The bytes of the held messages as they came.
    held_bytes: usize,
    started: Instant,
    progress: Instant,
    from_cache: (usize, u64),
    from_server: (usize, u64),
}

impl Filling {
    /// The welcome's images.
    fn images(&mut self) -> Option<&mut Vec<figcraft_collab::message::ImageRef>> {
        match &mut self.welcome {
            ServerMsg::Welcome { catch_up: CatchUp::Lean { images, .. }, .. } => Some(images),
            _ => None,
        }
    }

    /// Fill in `key`'s bytes, if it is wanted and they are as long as the welcome said (every
    /// limit here counts with that length): true if so.
    fn fill(&mut self, key: &str, bytes: Arc<Vec<u8>>) -> bool {
        let Some(&at) = self.wanted.get(key) else { return false };
        let Some(img) = self.images().and_then(|list| list.get_mut(at)) else { return false };
        if u64::try_from(bytes.len()).ok() != Some(img.len) {
            return false;
        }
        img.bytes = Some(bytes);
        self.wanted.remove(key);
        true
    }

    /// The length the welcome gave `key`.
    fn len_of(&mut self, key: &str) -> u64 {
        let Some(&at) = self.wanted.get(key) else { return 0 };
        self.images().and_then(|list| list.get(at)).map_or(0, |img| img.len)
    }

    fn whole(&self) -> bool {
        self.looked_up && self.wanted.is_empty()
    }
}

/// One connection attempt.
struct Conn {
    started: Instant,
    opened: bool,
    welcomed: bool,
    seen: Seen,
    /// The last ping (or the connection's start): one goes out every keep-alive interval, whatever
    /// else is sent, since presence gets no answer and only what the host sends counts as heard.
    last_ping: Instant,
    last_heard: Instant,
    /// When a managing connection's last request went out: its answer is due within the
    /// request-reply timeout from then, however much else the server sends meanwhile (pongs don't
    /// renew it), as on the native connections.
    asked: Instant,
    /// A lean welcome waiting for its images.
    filling: Option<Box<Filling>>,
}

impl Conn {
    fn new(now: Instant) -> Self {
        Self { started: now, opened: false, welcomed: false, seen: Seen::default(), last_ping: now, last_heard: now, asked: now, filling: None }
    }

    /// How long the host may stay silent. Until the welcome is whole, the document is arriving as
    /// one message that doesn't count as heard before it is complete, so a large file on a slow
    /// link gets the long reply timeout instead of the idle one.
    fn silence_limit(&self, l: &NetLimits) -> Duration {
        if self.welcomed { l.idle_timeout } else { l.request_reply_timeout }
    }
}

/// A joined (or joining) session over a [`Socket`].
pub(crate) struct Driver<S: Socket> {
    pub(crate) sock: S,
    cfg: GuestConfig,
    inbox: Inbox,
    conn: Option<Conn>,
    was_live: bool,
    attempt: u32,
    /// What a reconnect resumes with.
    resume: Resuming,
    /// Your latest presence while not welcomed (sent with the welcome).
    pending: Option<Presence>,
    throttle: Throttle<Presence>,
    /// Sync messages waiting their turn (a long queue from while offline).
    paced: Paced<ClientMsg>,
    reconnect_at: Option<Instant>,
    /// What this connection asks a server (a managing one), and what follows its answers.
    asking: Option<(Box<Exchange>, Then)>,
    done: bool,
    /// Where the images seen are kept (`None`: nowhere; the server sends whole welcomes).
    images: Option<Box<dyn ImageStore>>,
    /// The last cache lookup started.
    lookups: u64,
}

impl<S: Socket> Driver<S> {
    fn new(sock: S, cfg: GuestConfig, inbox: Inbox, now: Instant) -> Self {
        Self {
            sock,
            cfg,
            inbox,
            conn: None,
            was_live: false,
            attempt: 0,
            resume: Resuming::default(),
            pending: None,
            throttle: Throttle::new(PRESENCE_INTERVAL),
            paced: Paced::new(now),
            reconnect_at: None,
            asking: None,
            done: false,
            images: None,
            lookups: 0,
        }
    }

    /// Keep the images this connection sees in `store`, and announce it to servers: they then
    /// leave the images out of the welcome that it has (or asks for).
    pub(crate) fn with_images(mut self, store: Box<dyn ImageStore>) -> Self {
        self.images = Some(store);
        self
    }

    /// Start joining (progress arrives in `inbox`).
    pub(crate) fn start(sock: S, cfg: GuestConfig, inbox: Inbox, now: Instant) -> Self {
        let mut d = Self::new(sock, cfg, inbox, now);
        d.inbox.push(Event::Status(Status::Connecting));
        d.connect(now);
        d
    }

    /// Start with what `next` asks a server (a background request): the events it ends in go to
    /// `inbox`, then the join it ends in, if any, as `cfg` says.
    pub(crate) fn asking(sock: S, cfg: GuestConfig, next: exchange::Next, inbox: Inbox, now: Instant) -> Self {
        let mut d = Self::new(sock, cfg, inbox, now);
        d.follow(next, now);
        d
    }

    /// Start publishing `job`, then join the new file as `cfg` says (its invite is the new file's).
    pub(crate) fn publish(sock: S, cfg: GuestConfig, job: Publish, inbox: Inbox, now: Instant) -> Self {
        inbox.push(Event::Status(Status::Connecting));
        Self::asking(sock, cfg, exchange::publish(job), inbox, now)
    }

    /// The session is over (left, refused, ended or given up): nothing more will happen.
    pub(crate) fn done(&self) -> bool {
        self.done
    }

    /// Ask the next server, or tell the UI and join (or stop).
    fn follow(&mut self, next: exchange::Next, now: Instant) {
        match next {
            exchange::Next::Ask(ex, then) => {
                self.asking = Some((ex, then));
                self.connect(now);
            }
            exchange::Next::Done(events, join) => {
                // Done without a word (a library check whose last request was a report): the UI
                // is still woken, so what waited for the exchange (a fetch a library notice
                // queued) goes on its next frame.
                if events.is_empty() {
                    self.inbox.wake();
                }
                for e in events {
                    self.inbox.push(e);
                }
                match join {
                    Some(invite) => {
                        self.cfg.invite = invite;
                        self.connect(now);
                    }
                    None => self.done = true,
                }
            }
            exchange::Next::Tell(events, then) => {
                for e in events {
                    self.inbox.push(e);
                }
                self.follow(*then, now);
            }
        }
    }

    /// The server this connection is to.
    fn server(&self) -> &Endpoint {
        self.asking.as_ref().map_or(&self.cfg.invite.server, |(ex, _)| &ex.server)
    }

    fn connect(&mut self, now: Instant) {
        self.reconnect_at = None;
        // A server counts per connection, and these were made for the last one.
        self.paced = Paced::new(now);
        self.conn = Some(Conn::new(now));
        if let Err(e) = self.sock.open(&self.server().url()) {
            self.dropped(e, now);
        }
    }

    /// The connection broke for this reason: a managing one fails, a session's tries again.
    fn dropped(&mut self, why: String, now: Instant) {
        if self.asking.is_some() { self.answered(Err(why), now) } else { self.end(Outcome::Retry(why), now) }
    }

    /// The managing connection is over (with why it failed): close it, then what follows.
    fn answered(&mut self, r: Result<(), String>, now: Instant) {
        let Some((ex, then)) = self.asking.take() else { return };
        if self.conn.take().is_some() {
            self.sock.close();
        }
        let answers = match r {
            Ok(()) => Ok(ex.answers()),
            Err(e) => Err(ex.failed(e)),
        };
        self.follow(then(answers), now);
    }

    /// The connection is open: say hello (or ask about the join code first, or open what is asked).
    pub(crate) fn opened(&mut self, now: Instant) {
        let Some(c) = self.conn.as_mut() else { return };
        c.opened = true;
        c.last_heard = now;
        c.asked = now;
        let hello = match (&self.asking, &self.cfg.lookup) {
            (Some((ex, _)), _) => ex.opening().clone(),
            (None, Some(lookup)) => ask(&self.cfg.invite, lookup),
            (None, None) => {
                let mut hello = hello(&self.cfg, &self.resume);
                if let (ClientMsg::Hello(h), Some(_)) = (&mut hello, &self.images) {
                    h.client_version = message::with_image_cache(&h.client_version);
                }
                hello
            }
        };
        if !self.write(&hello) {
            self.dropped("the connection dropped".into(), now);
        }
    }

    /// A binary message on a managing connection: the next request, or what follows the answers.
    fn answer(&mut self, bytes: &[u8], now: Instant) {
        let Some((ex, _)) = self.asking.as_mut() else { return };
        let next = match message::decode::<ServerMsg>(bytes, self.cfg.limits.max_server_message) {
            Ok(m) => ex.take(m),
            Err(e) => Err(format!("the server sent a message this version can't read ({e})")),
        };
        let done = ex.done();
        match next {
            Err(e) => self.answered(Err(e), now),
            Ok(Some(req)) if !self.write(&req) => self.answered(Err("the connection to the server dropped".into()), now),
            Ok(_) if done => self.answered(Ok(()), now),
            Ok(Some(_)) => {
                if let Some(c) = self.conn.as_mut() {
                    c.asked = now;
                }
            }
            Ok(None) => {}
        }
    }

    /// A binary message from the host (or the server asked).
    pub(crate) fn message(&mut self, bytes: &[u8], now: Instant) {
        let Some(c) = self.conn.as_mut() else { return };
        c.last_heard = now;
        if self.asking.is_some() {
            return self.answer(bytes, now);
        }
        if bytes.len() > self.cfg.limits.max_server_message {
            return self.end(too_large(&self.cfg.limits), now);
        }
        let m = match message::decode_server(bytes, self.cfg.limits.max_server_message) {
            // The join code's answer (or the team list's): join the file, on a new connection.
            Ok(ServerMsg::Resolved { file, token }) if self.cfg.lookup.is_some() => {
                return match resolved(&mut self.cfg, file, token) {
                    Ok(()) => {
                        self.sock.close();
                        self.connect(now);
                    }
                    Err(o) => self.end(o, now),
                };
            }
            Ok(m) => m,
            Err(e) => return self.end(Outcome::Refused(format!("the host sent a message this version can't read ({e})")), now),
        };
        if c.filling.is_some() {
            return self.filling(m, bytes.len(), now);
        }
        if let ServerMsg::Welcome { catch_up: CatchUp::Lean { .. }, .. } = &m {
            return self.start_filling(m, bytes.len(), now);
        }
        self.deliver(m, now);
    }

    /// Take in one message from the host (a lean welcome once it is whole).
    fn deliver(&mut self, m: ServerMsg, now: Instant) {
        let Some(c) = self.conn.as_mut() else { return };
        // Images others add are kept too, so the next welcome needs fewer.
        if let (ServerMsg::Changes(acc), Some(store)) = (&m, self.images.as_mut()) {
            let added = figcraft_collab::put_images(&acc.changes);
            if !added.is_empty() {
                store.keep(added);
            }
        }
        // Single-threaded: the connection counts as welcomed below, before the engine polls.
        let taken = take(m, &self.cfg, &self.inbox, &mut c.seen, &self.resume, &|| {});
        match taken {
            Taken::Continue => {}
            Taken::End(o) => self.end(o, now),
            Taken::Welcomed => {
                c.welcomed = true;
                self.was_live = true;
                self.attempt = 0;
                if let Some(p) = self.pending.take() {
                    self.presence(p, now);
                }
            }
        }
    }

    /// A lean welcome of `len` bytes arrived: hold it (and what follows) until its images are
    /// filled in, asking the cache first.
    fn start_filling(&mut self, welcome: ServerMsg, len: usize, now: Instant) {
        let mut welcome = welcome;
        let ServerMsg::Welcome { catch_up: CatchUp::Lean { images, .. }, .. } = &welcome else { return };
        // Filled in, the document may take no more than a whole welcome could have: what its
        // images will take is room the document they were left out of doesn't have.
        let held = message::left_out_bytes(images);
        let Some(room) = self.cfg.limits.max_server_message.checked_sub(held).filter(|room| len <= *room) else {
            return self.end(crate::join::too_large(&self.cfg.limits), now);
        };
        // A packed document inside is read now, within that room (as `take` would).
        match message::unpack(&mut welcome, room) {
            Ok(()) => {}
            Err(figcraft_collab::Error::TooLarge(_)) => return self.end(crate::join::too_large(&self.cfg.limits), now),
            Err(e) => return self.end(Outcome::Refused(format!("the host sent a document this version can't read ({e})")), now),
        }
        let ServerMsg::Welcome { catch_up: CatchUp::Lean { base, images }, .. } = &welcome else { return };
        // A delta snapshot's reader has one ceiling for all it builds, these images included (the
        // sync client holds the document to it): images that exceed it by themselves aren't
        // fetched first.
        if matches!(**base, CatchUp::DeltaSnapshot(_)) && held > DEFAULT_MAX_MATERIALIZED_BYTES {
            return self.end(crate::join::too_large(&self.cfg.limits), now);
        }
        let wanted: HashMap<String, usize> = images.iter().enumerate().map(|(i, img)| (img.key.clone(), i)).collect();
        // Each key once, with the length its bytes are filled in with (`Filling::fill`).
        let keys: Vec<(String, u64)> =
            images.iter().enumerate().filter(|(i, img)| wanted.get(&img.key) == Some(i)).map(|(_, img)| (img.key.clone(), img.len)).collect();
        self.lookups = self.lookups.wrapping_add(1);
        let f = Filling {
            welcome,
            wanted,
            lookup: self.lookups,
            looked_up: false,
            to_ask: VecDeque::new(),
            asked: HashMap::new(),
            in_flight: 0,
            held: Vec::new(),
            held_bytes: 0,
            started: now,
            progress: now,
            from_cache: (0, 0),
            from_server: (0, 0),
        };
        let Some(c) = self.conn.as_mut() else { return };
        c.filling = Some(Box::new(f));
        match self.images.as_mut() {
            Some(store) => store.find(self.lookups, keys),
            None => self.found(self.lookups, Vec::new(), now),
        }
    }

    /// The cache's answer to lookup `lookup`: these images are on this computer. The server is
    /// asked for the rest.
    pub(crate) fn found(&mut self, lookup: u64, images: Vec<(String, Arc<Vec<u8>>)>, now: Instant) {
        let Some(f) = self.conn.as_mut().and_then(|c| c.filling.as_deref_mut()) else { return };
        if f.lookup != lookup || f.looked_up {
            return;
        }
        for (key, bytes) in images {
            let n = bytes.len() as u64;
            // Checked like what the server sends: kept bytes that are no longer what the key
            // names, or not as long as the welcome says, count as not kept, and the server is asked.
            if f.len_of(&key) == n && figcraft_collab::hashes_to(&key, &bytes) && f.fill(&key, bytes) {
                f.from_cache.0 += 1;
                f.from_cache.1 += n;
            }
        }
        f.looked_up = true;
        f.progress = now;
        let mut rest: Vec<(usize, String)> = f.wanted.iter().map(|(k, i)| (*i, k.clone())).collect();
        rest.sort_unstable();
        f.to_ask = rest.into_iter().map(|(_, k)| k).collect();
        self.ask_images(now);
    }

    /// Ask the server for more of the images still wanted, as many as may be on their way at once;
    /// once there are none left to wait for, the welcome goes on.
    fn ask_images(&mut self, now: Instant) {
        let mut requests = Vec::new();
        if let Some(f) = self.conn.as_mut().and_then(|c| c.filling.as_deref_mut()) {
            loop {
                let (mut keys, mut bytes) = (Vec::new(), 0u64);
                while keys.len() < MAX_IMAGES_PER_REQUEST {
                    let Some(key) = f.to_ask.front().cloned() else { break };
                    let n = f.len_of(&key);
                    // An image goes only where it fits, in its request and beside those on their
                    // way; one bigger than that goes alone, once nothing else is.
                    let alone = keys.is_empty() && f.in_flight == 0;
                    let fits = bytes.saturating_add(n) <= IMAGE_BATCH && f.in_flight.saturating_add(bytes).saturating_add(n) <= IMAGES_IN_FLIGHT;
                    if !alone && !fits {
                        break;
                    }
                    f.to_ask.pop_front();
                    bytes = bytes.saturating_add(n);
                    f.asked.insert(key.clone(), n);
                    keys.push(key);
                }
                if keys.is_empty() {
                    break;
                }
                f.in_flight = f.in_flight.saturating_add(bytes);
                requests.push(ClientMsg::Images { keys });
            }
        }
        for r in requests {
            if !self.write(&r) {
                return self.end(Outcome::Retry("the connection dropped".into()), now);
            }
        }
        if self.conn.as_ref().and_then(|c| c.filling.as_deref()).is_some_and(Filling::whole) {
            self.filled(now);
        }
    }

    /// A message while a lean welcome waits for its images: images go into it, the rest waits.
    fn filling(&mut self, m: ServerMsg, len: usize, now: Instant) {
        let Some(f) = self.conn.as_mut().and_then(|c| c.filling.as_deref_mut()) else { return };
        match m {
            ServerMsg::Images { images, missing, .. } => {
                let mut keep = Vec::with_capacity(images.len());
                for ImageBytes { key, bytes, .. } in images {
                    let Some(n) = f.asked.remove(&key) else { continue };
                    f.in_flight = f.in_flight.saturating_sub(n);
                    // The server is as untrusted as any peer: kept and shown only if the bytes are
                    // as many as its welcome said (what was asked for at once, and what the
                    // document may take in all, were counted with that) and what the key names.
                    if u64::try_from(bytes.len()).ok() != Some(n) {
                        return self.end(Outcome::Refused(format!("the host sent image {key} with another length than it said")), now);
                    }
                    if !figcraft_collab::hashes_to(&key, &bytes) {
                        return self.end(Outcome::Refused(format!("the host sent image {key} with other bytes")), now);
                    }
                    let len = bytes.len() as u64;
                    if f.fill(&key, bytes.clone()) {
                        f.from_server.0 += 1;
                        f.from_server.1 += len;
                        keep.push((key, bytes));
                    }
                }
                for key in missing {
                    // No longer in the file: a batch after the welcome removes it.
                    if let Some(n) = f.asked.remove(&key) {
                        f.in_flight = f.in_flight.saturating_sub(n);
                        f.wanted.remove(&key);
                    }
                }
                f.progress = now;
                if let (Some(store), false) = (self.images.as_mut(), keep.is_empty()) {
                    store.keep(keep);
                }
                self.ask_images(now);
            }
            ServerMsg::Refused { reason } => self.end(Outcome::Refused(reason), now),
            other => {
                f.held_bytes = f.held_bytes.saturating_add(len);
                f.held.push(other);
                if f.held.len() > MAX_HELD || f.held_bytes > self.cfg.limits.max_server_message {
                    self.end(crate::join::too_large(&self.cfg.limits), now);
                }
            }
        }
    }

    /// The lean welcome is whole: the engine gets it, then what waited behind it.
    fn filled(&mut self, now: Instant) {
        let Some(f) = self.conn.as_mut().and_then(|c| c.filling.take()) else { return };
        let Filling { welcome, held, started, from_cache, from_server, .. } = *f;
        log::info!(
            "live session: the file's images came from this computer's cache ({} images, {} KiB) and the server ({} images, {} KiB) in {} ms",
            from_cache.0,
            from_cache.1 >> 10,
            from_server.0,
            from_server.1 >> 10,
            now.saturating_duration_since(started).as_millis()
        );
        self.deliver(welcome, now);
        for m in held {
            if self.done || self.conn.is_none() {
                return;
            }
            self.deliver(m, now);
        }
    }

    /// A text message: not something the host sends.
    pub(crate) fn text(&mut self, now: Instant) {
        if self.conn.is_none() {
            return;
        }
        if self.asking.is_some() {
            return self.answered(Err("the server sent a text message".into()), now);
        }
        self.end(Outcome::Refused("the host sent a text message".into()), now);
    }

    /// The connection closed (`code` and `reason` from the close frame; 1006 when it just broke).
    pub(crate) fn closed(&mut self, code: u16, reason: &str, now: Instant) {
        let Some(opened) = self.conn.as_ref().map(|c| c.opened) else { return };
        if self.asking.is_some() {
            let why = match (opened, reason) {
                (false, _) => format!("no answer from {}", self.server().display()),
                (true, "") => "the server closed the connection".to_string(),
                (true, r) => format!("the server closed the connection: {r}"),
            };
            return self.answered(Err(why), now);
        }
        let outcome = match closed(code, reason) {
            Outcome::Retry(_) if !opened => Outcome::Retry(format!("no answer from {}", self.cfg.invite.server.display())),
            Outcome::Retry(_) if code == 1006 => Outcome::Retry("the connection dropped".into()),
            o => o,
        };
        self.end(outcome, now);
    }

    /// Your latest presence (throttled; held until the welcome).
    pub(crate) fn presence(&mut self, p: Presence, now: Instant) {
        if !self.conn.as_ref().is_some_and(|c| c.welcomed) {
            self.pending = Some(p);
            return;
        }
        if let Some(p) = self.throttle.offer(p, now)
            && !self.write(&ClientMsg::Presence(p))
        {
            self.end(Outcome::Retry("the connection dropped".into()), now);
        }
    }

    /// A message from the sync client, in order, on a welcomed connection; dropped otherwise (it
    /// was made for an earlier connection: the sync client sends again what the server didn't get
    /// once it has caught up with the next welcome).
    pub(crate) fn send(&mut self, msg: ClientMsg, now: Instant) {
        if !self.conn.as_ref().is_some_and(|c| c.welcomed) {
            return;
        }
        self.paced.push(msg);
        if !self.send_paced(now) {
            self.end(Outcome::Retry("the connection dropped".into()), now);
        }
    }

    /// Send the sync messages whose turn has come; false when one couldn't go.
    fn send_paced(&mut self, now: Instant) -> bool {
        while let Some(msg) = self.paced.take_due(now) {
            if !self.write(&msg) {
                return false;
            }
        }
        true
    }

    /// Reconnect now, if it is waiting to: the pauses grow from the beginning again.
    pub(crate) fn retry(&mut self, now: Instant) {
        if !self.done && self.reconnect_at.is_some() {
            self.attempt = 0;
            self.connect(now);
        }
    }

    /// Leave the session.
    pub(crate) fn leave(&mut self, now: Instant) {
        // What may go now still reaches the others. The rest would get the connection refused, and
        // a page can't wait: the sync client says so when you leave.
        let _ = self.send_paced(now);
        self.end(Outcome::Left, now);
    }

    /// When [`tick`](Self::tick) should run next.
    pub(crate) fn deadline(&self) -> Option<Instant> {
        if self.done {
            return None;
        }
        let l = &self.cfg.limits;
        let conn = self.conn.as_ref().map(|c| match (c.opened, self.asking.is_some()) {
            (false, _) => [Some(c.started + self.cfg.connect_timeout), None, None],
            // A managing connection waits for each answer, from when it was asked.
            (true, true) => [Some(c.asked + l.request_reply_timeout), None, None],
            (true, false) => {
                [Some(c.last_ping + l.keepalive), Some(c.last_heard + c.silence_limit(l)), if c.welcomed { self.throttle.due() } else { None }]
            }
        });
        let filling = self
            .conn
            .as_ref()
            .and_then(|c| c.filling.as_deref())
            .map(|f| if f.looked_up { f.progress + l.request_reply_timeout } else { f.started + LOOKUP_TIMEOUT });
        earliest(conn.into_iter().flatten().chain([self.reconnect_at, self.paced.due(), filling]))
    }

    /// Do what's due at `now`: reconnect, send held presence or a ping, give up on a connection
    /// that doesn't answer.
    pub(crate) fn tick(&mut self, now: Instant) {
        if self.done {
            return;
        }
        if self.reconnect_at.is_some_and(|t| t <= now) {
            return self.connect(now);
        }
        let l = self.cfg.limits;
        let Some(c) = self.conn.as_ref() else { return };
        let (opened, started, last_heard, last_ping, asked, silence) = (c.opened, c.started, c.last_heard, c.last_ping, c.asked, c.silence_limit(&l));
        if !opened {
            if now >= started + self.cfg.connect_timeout {
                self.dropped(format!("no answer from {}", self.server().display()), now);
            }
            return;
        }
        if self.asking.is_some() {
            if now >= asked + l.request_reply_timeout {
                self.answered(Err("no answer from the server".into()), now);
            }
            return;
        }
        if now >= last_heard + silence {
            return self.end(Outcome::Retry("the host stopped answering".into()), now);
        }
        // A cache that doesn't answer: the server is asked for every image. A server that stops
        // sending them (while still answering pings): try again.
        match c.filling.as_deref().map(|f| (f.looked_up, f.lookup, f.started, f.progress)) {
            Some((false, lookup, started, _)) if now >= started + LOOKUP_TIMEOUT => {
                log::warn!("live session: this computer's image cache didn't answer; asking the server for every image");
                self.found(lookup, Vec::new(), now);
            }
            Some((true, _, _, progress)) if now >= progress + l.request_reply_timeout => {
                return self.end(Outcome::Retry("the host stopped sending the file's images".into()), now);
            }
            _ => {}
        }
        let ok = self.send_paced(now) && self.throttle.take_due(now).is_none_or(|p| self.write(&ClientMsg::Presence(p)));
        let ok = ok && (now < last_ping + l.keepalive || self.ping(now));
        if !ok {
            self.end(Outcome::Retry("the connection dropped".into()), now);
        }
    }

    /// Send a ping; false when it couldn't go.
    fn ping(&mut self, now: Instant) -> bool {
        if let Some(c) = self.conn.as_mut() {
            c.last_ping = now;
        }
        self.write(&ClientMsg::Ping)
    }

    /// Send one message; false when it couldn't go.
    fn write(&mut self, msg: &ClientMsg) -> bool {
        message::encode(msg).is_ok_and(|b| self.sock.send(&b))
    }

    /// The connection ended: close it, then stop or plan the reconnect.
    fn end(&mut self, outcome: Outcome, now: Instant) {
        // Left while asking a server: what it was asked stays done (a file uploaded stays there),
        // nothing follows.
        self.asking = None;
        // Still asking about the join code (or the team list's file): whatever went wrong is final.
        let outcome = if self.cfg.lookup.is_some() { unresolved(&self.cfg, outcome) } else { outcome };
        if self.conn.take().is_some() {
            self.sock.close();
        }
        self.throttle = Throttle::new(PRESENCE_INTERVAL);
        // Made for this connection: the sync client sends again what the server didn't get.
        self.paced = Paced::new(now);
        match after(outcome, &self.cfg, self.was_live, &mut self.attempt, &self.inbox) {
            Next::Stop(e) => {
                if let Some(e) = e {
                    self.inbox.push(*e);
                }
                self.done = true;
            }
            Next::Reconnect(pause) => self.reconnect_at = Some(now + pause),
        }
    }
}
