//! The browser's connection with an image cache ([`ImageStore`]): it announces the cache, holds a
//! lean welcome (and what follows it) until the welcome's images are filled in, from the cache
//! first and then from the server, keeps what the server sends, and checks it. Driven against a
//! real session server ([`Server`]) through a scripted socket.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use figcraft_collab::delta_snapshot::DEFAULT_MAX_MATERIALIZED_BYTES;
use figcraft_collab::message::{self, CatchUp, ClientMsg, ImageBytes, ImageRef, ServerMsg};
use figcraft_collab::{Client, Limits, Outgoing, Server};
use figcraft_doc::{Document, ImageData};
use figcraft_engine::live::Event;

use crate::driver::{Driver, IMAGE_BATCH, IMAGES_IN_FLIGHT, ImageStore, LOOKUP_TIMEOUT, Lookup, MAX_HELD, Socket};
use crate::inbox::Inbox;
use crate::invite::Invite;
use crate::join::GuestConfig;

const TOKEN: &str = "AbCdEfGhIjKlMnOpQrStUv";
const FILE: &str = "0123456789abcdef";

/// A socket that keeps what the driver sends.
#[derive(Default)]
struct Wire {
    sent: Vec<ClientMsg>,
    /// Everything sent, also what the session already took.
    log: Vec<ClientMsg>,
}

impl Socket for Wire {
    fn open(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn send(&mut self, bytes: &[u8]) -> bool {
        let m: ClientMsg = message::decode(bytes, usize::MAX).unwrap();
        self.log.push(m.clone());
        self.sent.push(m);
        true
    }
    fn close(&mut self) {}
}

/// A cache in memory: what it keeps, and the lookups asked of it.
#[derive(Default)]
struct Kept {
    images: HashMap<String, Arc<Vec<u8>>>,
    lookups: Vec<(u64, Vec<(String, u64)>)>,
}

#[derive(Clone, Default)]
struct Memory(Rc<RefCell<Kept>>);

impl ImageStore for Memory {
    fn find(&mut self, lookup: u64, wanted: Vec<(String, u64)>) {
        self.0.borrow_mut().lookups.push((lookup, wanted));
    }
    fn keep(&mut self, images: Vec<(String, Arc<Vec<u8>>)>) {
        self.0.borrow_mut().images.extend(images);
    }
}

impl Memory {
    /// Answer the last lookup with what is kept (as the browser's cache does, later, and through a
    /// [`Lookup`] as it does).
    fn answer(&self, d: &mut Driver<Wire>, now: Instant) {
        let (lookup, wanted) = self.0.borrow_mut().lookups.pop().expect("a lookup");
        let keys: Vec<String> = wanted.iter().map(|(k, _)| k.clone()).collect();
        let mut taken = Lookup::new(wanted);
        for k in keys {
            if let Some(b) = self.0.borrow().images.get(&k) {
                taken.offer(&k, b.len() as u64, || b.to_vec());
            }
        }
        d.found(lookup, taken.found(), now);
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    ring::digest::digest(&ring::digest::SHA256, bytes).as_ref().iter().map(|b| format!("{b:02x}")).collect()
}

/// A file of `count` pictures of 32 KiB that don't compress.
fn pictures(count: u8) -> Document {
    let mut doc = Document::new("Mood board");
    doc.repair();
    for i in 0..count {
        let bytes: Vec<u8> = (0..32u32 << 10).map(|j| (j.wrapping_mul(2_654_435_761).rotate_left(u32::from(i) + 3) >> 7) as u8 ^ i).collect();
        doc.images.insert(sha256_hex(&bytes), ImageData::new(Arc::new(bytes), 64, 48));
    }
    doc
}

/// The server's side of one connection: the driver's messages go to `server`, its answers back.
struct Session {
    server: Server,
    id: Option<u32>,
    /// Bytes the server sent this connection.
    received: usize,
}

impl Session {
    fn new(doc: Document) -> Self {
        Self { server: Server::new(doc, TOKEN, Limits::default()), id: None, received: 0 }
    }

    /// Hand what the driver sent to the server, and the server's answers to the driver, until
    /// neither has anything more to say.
    fn pump(&mut self, d: &mut Driver<Wire>, now: Instant) {
        loop {
            let sent = std::mem::take(&mut d.sock.sent);
            if sent.is_empty() {
                return;
            }
            for msg in sent {
                let outs = match (msg, self.id) {
                    (ClientMsg::Hello(h), None) => {
                        let (id, outs) = self.server.join(h).unwrap();
                        self.id = Some(id);
                        outs
                    }
                    (m, Some(id)) => self.server.receive(id, m),
                    (m, None) => panic!("{m:?} before the hello"),
                };
                self.deliver(d, outs, now);
            }
        }
    }

    fn deliver(&mut self, d: &mut Driver<Wire>, outs: Vec<Outgoing>, now: Instant) {
        let me = self.id;
        for o in outs {
            let m = match o {
                Outgoing::To(to, m) if Some(to) == me => m,
                Outgoing::All(m) => m,
                Outgoing::Others(from, m) if Some(from) != me => m,
                _ => continue,
            };
            let bytes = message::encode(&m).unwrap();
            self.received += bytes.len();
            d.message(&bytes, now);
        }
    }

    /// The welcome the server has for the driver's hello, for a test to change before the driver
    /// gets it (as a hostile server would send it).
    fn welcome(&mut self, d: &mut Driver<Wire>) -> ServerMsg {
        let ClientMsg::Hello(h) = d.sock.sent.remove(0) else { panic!("not a hello") };
        let (id, outs) = self.server.join(h).unwrap();
        self.id = Some(id);
        outs.into_iter().find_map(|o| if let Outgoing::To(_, m @ ServerMsg::Welcome { .. }) = o { Some(m) } else { None }).expect("a welcome")
    }

    /// Someone else in the file makes a change (a new page).
    fn someone_edits(&mut self, d: &mut Driver<Wire>, now: Instant) {
        let ClientMsg::Hello(h) = Client::hello(FILE, TOKEN, "Bo", "") else { panic!("not a hello") };
        let (bo, _) = self.server.join(h).unwrap();
        let mut edited = self.server.document().clone();
        edited.set_client_id(bo);
        edited.add_page("Notes");
        let changes = figcraft_collab::diff(self.server.replica(), &edited).unwrap().changes;
        let outs = self.server.receive(bo, ClientMsg::Changes { base_seq: self.server.seq(), batch_id: 1, changes });
        self.deliver(d, outs, now);
    }
}

fn open(store: Option<Memory>, now: Instant) -> (Driver<Wire>, Inbox) {
    open_with(store, None, now)
}

/// [`open`], accepting messages of at most `max_server_message` bytes when given.
fn open_with(store: Option<Memory>, max_server_message: Option<usize>, now: Instant) -> (Driver<Wire>, Inbox) {
    let inbox = Inbox::new(Arc::new(|| {}));
    let mut cfg = GuestConfig::new(Invite::new("127.0.0.1:47900", FILE, TOKEN), "Ada".into());
    if let Some(max) = max_server_message {
        cfg.limits.max_server_message = max;
    }
    let d = Driver::start(Wire::default(), cfg, inbox.clone(), now);
    let mut d = match store {
        Some(s) => d.with_images(Box::new(s)),
        None => d,
    };
    d.opened(now);
    (d, inbox)
}

/// The document the engine opens from the welcome the connection handed it.
fn opened(events: &[Event]) -> Document {
    let welcome = events.iter().find_map(|e| if let Event::Sync(w @ ServerMsg::Welcome { .. }) = e { Some(w.clone()) } else { None });
    Client::join(welcome.expect("the welcome reached the engine")).unwrap().document().clone()
}

/// The images a lean welcome lists.
fn listed(welcome: &mut ServerMsg) -> &mut Vec<ImageRef> {
    match welcome {
        ServerMsg::Welcome { catch_up: CatchUp::Lean { images, .. }, .. } => images,
        other => panic!("not a lean welcome: {other:?}"),
    }
}

fn asked(d: &Driver<Wire>) -> Vec<String> {
    d.sock.sent.iter().flat_map(|m| if let ClientMsg::Images { keys } = m { keys.clone() } else { Vec::new() }).collect()
}

#[test]
fn a_file_opened_again_takes_its_pictures_from_the_cache() {
    let t0 = Instant::now();
    let doc = pictures(8);
    let store = Memory::default();
    let mut session = Session::new(doc.clone());
    // The first time: nothing is kept, so every picture comes from the server, and is kept.
    let (mut d, inbox) = open(Some(store.clone()), t0);
    let ClientMsg::Hello(h) = &d.sock.sent[0] else { panic!() };
    assert!(message::reads_image_cache(&h.client_version), "the hello says this browser keeps images");
    session.pump(&mut d, t0);
    assert!(inbox.drain().iter().all(|e| !matches!(e, Event::Sync(_))), "the welcome waits for its pictures");
    store.answer(&mut d, t0);
    session.pump(&mut d, t0);
    assert_eq!(opened(&inbox.drain()).images, doc.images);
    assert_eq!(store.0.borrow().images.len(), 8, "what came is kept");
    let first = session.received;
    // The second time (a new connection, as after reopening the page): nothing is asked for.
    let mut session = Session::new(doc.clone());
    let (mut d, inbox) = open(Some(store.clone()), t0);
    session.pump(&mut d, t0);
    store.answer(&mut d, t0);
    assert!(asked(&d).is_empty(), "no picture asked for");
    assert_eq!(opened(&inbox.drain()).images, doc.images);
    assert!(session.received * 20 < first, "the second open moves a small part of the bytes ({} vs {first})", session.received);
}

#[test]
fn only_the_pictures_not_kept_are_asked_for() {
    let t0 = Instant::now();
    let doc = pictures(6);
    let store = Memory::default();
    let kept: Vec<String> = doc.images.keys().take(4).cloned().collect();
    store.0.borrow_mut().images.extend(kept.iter().map(|k| (k.clone(), doc.images[k].bytes().unwrap())));
    let mut session = Session::new(doc.clone());
    let (mut d, inbox) = open(Some(store.clone()), t0);
    session.pump(&mut d, t0);
    store.answer(&mut d, t0);
    let mut wanted: Vec<String> = doc.images.keys().filter(|k| !kept.contains(k)).cloned().collect();
    let mut got = asked(&d);
    wanted.sort();
    got.sort();
    assert_eq!(got, wanted);
    session.pump(&mut d, t0);
    assert_eq!(opened(&inbox.drain()).images, doc.images);
}

#[test]
fn what_follows_a_lean_welcome_waits_for_it() {
    let t0 = Instant::now();
    let doc = pictures(2);
    let store = Memory::default();
    let mut session = Session::new(doc);
    let (mut d, inbox) = open(Some(store.clone()), t0);
    session.pump(&mut d, t0);
    // Someone edits while the pictures are on their way.
    session.someone_edits(&mut d, t0);
    assert!(inbox.drain().iter().all(|e| !matches!(e, Event::Sync(_))));
    store.answer(&mut d, t0);
    session.pump(&mut d, t0);
    let order: Vec<&str> = inbox
        .drain()
        .iter()
        .filter_map(|e| match e {
            Event::Sync(ServerMsg::Welcome { .. }) => Some("welcome"),
            Event::Sync(ServerMsg::Changes(_)) => Some("changes"),
            _ => None,
        })
        .collect();
    assert_eq!(order, ["welcome", "changes"], "the engine gets them in the order the server sent them");
}

#[test]
fn a_picture_with_other_bytes_than_its_key_ends_the_join() {
    let t0 = Instant::now();
    let doc = pictures(1);
    let key = doc.images.keys().next().unwrap().clone();
    let store = Memory::default();
    let mut session = Session::new(doc);
    let (mut d, inbox) = open(Some(store.clone()), t0);
    session.pump(&mut d, t0);
    store.answer(&mut d, t0);
    assert_eq!(asked(&d), vec![key.clone()]);
    // A hostile server answers with other bytes under the key.
    let forged =
        ServerMsg::Images { images: vec![ImageBytes { key, width: 1, height: 1, bytes: Arc::new(b"not it".to_vec()) }], missing: vec![], done: true };
    d.message(&message::encode(&forged).unwrap(), t0);
    assert!(store.0.borrow().images.is_empty(), "nothing forged is kept");
    let events = inbox.drain();
    assert!(events.iter().all(|e| !matches!(e, Event::Sync(_))), "nothing forged is shown");
    assert!(d.done(), "the join ends");
}

#[test]
fn a_cache_that_does_not_answer_is_given_up_on() {
    let t0 = Instant::now();
    let doc = pictures(3);
    let store = Memory::default();
    let mut session = Session::new(doc.clone());
    let (mut d, inbox) = open(Some(store.clone()), t0);
    session.pump(&mut d, t0);
    assert!(d.deadline().is_some_and(|t| t <= t0 + LOOKUP_TIMEOUT));
    d.tick(t0 + LOOKUP_TIMEOUT + Duration::from_millis(1));
    assert_eq!(asked(&d).len(), 3, "every picture is asked of the server");
    session.pump(&mut d, t0 + LOOKUP_TIMEOUT);
    assert_eq!(opened(&inbox.drain()).images, doc.images);
    // The cache's late answer changes nothing.
    store.answer(&mut d, t0 + LOOKUP_TIMEOUT * 2);
}

#[test]
fn without_a_cache_the_welcome_is_whole_as_before() {
    let t0 = Instant::now();
    let doc = pictures(2);
    let mut session = Session::new(doc.clone());
    let (mut d, inbox) = open(None, t0);
    let ClientMsg::Hello(h) = &d.sock.sent[0] else { panic!() };
    assert!(!message::reads_image_cache(&h.client_version));
    session.pump(&mut d, t0);
    let events = inbox.drain();
    assert!(events.iter().any(|e| matches!(e, Event::Sync(ServerMsg::Welcome { catch_up: CatchUp::DeltaSnapshot(_) | CatchUp::Snapshot(_), .. }))));
    assert_eq!(opened(&events).images, doc.images);
}

/// A file of `count` pictures of `size` bytes that don't compress.
fn big_pictures(count: u8, size: usize) -> Document {
    let mut doc = Document::new("Mood board");
    doc.repair();
    for i in 0..count {
        let mut x = u64::from(i).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let bytes: Vec<u8> = (0..size)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 24) as u8
            })
            .collect();
        doc.images.insert(sha256_hex(&bytes), ImageData::new(Arc::new(bytes), 64, 48));
    }
    doc
}

#[test]
fn image_requests_stay_within_their_byte_limits() {
    let t0 = Instant::now();
    // Twelve pictures of 3 MiB: two fit a request, ten fit the bytes on their way at once.
    let doc = big_pictures(12, 3 << 20);
    let len: HashMap<String, u64> = doc.images.iter().map(|(k, img)| (k.clone(), img.byte_len())).collect();
    let store = Memory::default();
    let mut session = Session::new(doc.clone());
    let (mut d, inbox) = open(Some(store.clone()), t0);
    session.pump(&mut d, t0);
    store.answer(&mut d, t0);
    let requests: Vec<u64> =
        d.sock.sent.iter().filter_map(|m| if let ClientMsg::Images { keys } = m { Some(keys.iter().map(|k| len[k]).sum()) } else { None }).collect();
    assert_eq!(requests.len(), 5, "{requests:?}");
    assert!(requests.iter().all(|b| *b <= IMAGE_BATCH), "each request within its budget: {requests:?}");
    assert!(requests.iter().sum::<u64>() <= IMAGES_IN_FLIGHT, "on their way at once within the budget: {requests:?}");
    session.pump(&mut d, t0);
    assert_eq!(opened(&inbox.drain()).images, doc.images, "the rest is asked for as answers come");
}

#[test]
fn a_picture_bigger_than_a_request_goes_alone() {
    let t0 = Instant::now();
    let mut doc = big_pictures(3, 1 << 20);
    let big = big_pictures(1, (IMAGE_BATCH + (1 << 20)) as usize);
    doc.images.extend(big.images.clone());
    let big_key = big.images.keys().next().unwrap().clone();
    let store = Memory::default();
    let mut session = Session::new(doc.clone());
    let (mut d, inbox) = open(Some(store.clone()), t0);
    session.pump(&mut d, t0);
    store.answer(&mut d, t0);
    session.pump(&mut d, t0);
    let with_big: Vec<&Vec<String>> = d
        .sock
        .log
        .iter()
        .filter_map(|m| if let ClientMsg::Images { keys } = m { Some(keys) } else { None })
        .filter(|k| k.contains(&big_key))
        .collect();
    assert_eq!(with_big, vec![&vec![big_key.clone()]], "asked for once, alone");
    assert_eq!(opened(&inbox.drain()).images, doc.images);
}

#[test]
fn pictures_beyond_the_message_limit_are_refused() {
    let t0 = Instant::now();
    // 8 pictures of 32 KiB: more than a whole welcome may carry here.
    let doc = pictures(8);
    let store = Memory::default();
    let mut session = Session::new(doc);
    let (mut d, inbox) = open_with(Some(store.clone()), Some(200 << 10), t0);
    session.pump(&mut d, t0);
    assert!(d.done(), "the join ends before anything is asked for");
    assert!(store.0.borrow().lookups.is_empty());
    assert!(inbox.drain().iter().all(|e| !matches!(e, Event::Sync(_))));
}

#[test]
fn messages_held_behind_a_lean_welcome_are_bounded() {
    let t0 = Instant::now();
    let store = Memory::default();
    let mut session = Session::new(pictures(2));
    let (mut d, inbox) = open(Some(store.clone()), t0);
    session.pump(&mut d, t0);
    // The cache doesn't answer; the server keeps talking.
    let pong = message::encode(&ServerMsg::Pong).unwrap();
    assert!(!d.done(), "waiting for the cache");
    let mut sent = 0;
    while !d.done() && sent <= MAX_HELD + 1 {
        d.message(&pong, t0);
        sent += 1;
    }
    // A few came with the welcome already; past the bound, the join ends.
    assert!(d.done(), "the join ends");
    assert!((MAX_HELD - 16..=MAX_HELD + 1).contains(&sent), "ended after {sent}");
    assert!(inbox.drain().iter().all(|e| !matches!(e, Event::Sync(_))));
}

#[test]
fn a_picture_longer_than_the_welcome_said_ends_the_join() {
    let t0 = Instant::now();
    let doc = pictures(1);
    let key = doc.images.keys().next().unwrap().clone();
    let store = Memory::default();
    let mut session = Session::new(doc);
    let (mut d, inbox) = open(Some(store.clone()), t0);
    // A hostile server says the picture is one byte long, so that it counts for nothing in what
    // is asked for at once and in what the document may take in all...
    let mut welcome = session.welcome(&mut d);
    listed(&mut welcome)[0].len = 1;
    d.message(&message::encode(&welcome).unwrap(), t0);
    store.answer(&mut d, t0);
    assert_eq!(asked(&d), vec![key]);
    // ...and then sends all of it: the bytes its key names, but more than it said.
    session.pump(&mut d, t0);
    assert!(d.done(), "the join ends");
    assert!(store.0.borrow().images.is_empty(), "nothing of it is kept");
    assert!(inbox.drain().iter().all(|e| !matches!(e, Event::Sync(_))), "nothing of it is shown");
}

#[test]
fn a_kept_picture_that_is_no_longer_what_its_key_names_is_asked_for_again() {
    let t0 = Instant::now();
    let doc = pictures(3);
    let store = Memory::default();
    store.0.borrow_mut().images.extend(doc.images.iter().map(|(k, img)| (k.clone(), img.bytes().unwrap())));
    // One entry of the cache is damaged: as long as it was, but other bytes.
    let damaged = doc.images.keys().next().unwrap().clone();
    let mut bytes = doc.images[&damaged].bytes().unwrap().to_vec();
    bytes[0] ^= 1;
    store.0.borrow_mut().images.insert(damaged.clone(), Arc::new(bytes));
    let mut session = Session::new(doc.clone());
    let (mut d, inbox) = open(Some(store.clone()), t0);
    session.pump(&mut d, t0);
    store.answer(&mut d, t0);
    assert_eq!(asked(&d), vec![damaged.clone()], "the server is asked for it, and only it");
    session.pump(&mut d, t0);
    assert_eq!(opened(&inbox.drain()).images, doc.images, "the file opens with the picture itself");
    assert_eq!(store.0.borrow().images[&damaged], doc.images[&damaged].bytes().unwrap(), "which is kept in its place");
}

#[test]
fn a_document_and_the_pictures_left_out_of_it_share_the_message_limit() {
    let t0 = Instant::now();
    let mut session = Session::new(pictures(4));
    let (mut d, _) = open(Some(Memory::default()), t0);
    let mut welcome = session.welcome(&mut d);
    let pictures = message::left_out_bytes(listed(&mut welcome));
    let bytes = message::encode(&welcome).unwrap();
    // A limit the welcome fits, and its pictures too, but not both: a whole welcome with this
    // document would have been refused.
    let limit = bytes.len() + pictures - 1;
    let store = Memory::default();
    let (mut d, inbox) = open_with(Some(store.clone()), Some(limit), t0);
    d.message(&bytes, t0);
    assert!(d.done(), "the join ends before anything is asked for");
    assert!(store.0.borrow().lookups.is_empty());
    assert!(inbox.drain().iter().all(|e| !matches!(e, Event::Sync(_))));
}

#[test]
fn pictures_beyond_what_a_delta_snapshot_may_build_are_not_fetched() {
    let t0 = Instant::now();
    let store = Memory::default();
    let mut session = Session::new(pictures(3));
    let (mut d, inbox) = open(Some(store.clone()), t0);
    let mut welcome = session.welcome(&mut d);
    assert!(matches!(&welcome, ServerMsg::Welcome { catch_up: CatchUp::Lean { base, .. }, .. } if matches!(**base, CatchUp::DeltaSnapshot(_))));
    // A hostile server lists pictures that fit the message limit, but together not the ceiling a
    // delta snapshot's reader has for the document it builds, pictures included.
    let len = u64::try_from(DEFAULT_MAX_MATERIALIZED_BYTES / 2).unwrap();
    for img in listed(&mut welcome).iter_mut() {
        img.len = len;
    }
    d.message(&message::encode(&welcome).unwrap(), t0);
    assert!(d.done(), "the join ends before anything is asked for");
    assert!(store.0.borrow().lookups.is_empty());
    assert!(inbox.drain().iter().all(|e| !matches!(e, Event::Sync(_))));
}

#[test]
fn a_cache_lookup_copies_only_what_the_welcome_declared() {
    let wanted = vec![("a".to_string(), 4096), ("b".to_string(), 8192)];
    let declared: u64 = wanted.iter().map(|(_, n)| n).sum();
    let mut lookup = Lookup::new(wanted);
    let copied = Cell::new(0u64);
    let copy = |n: u64| {
        let copied = &copied;
        move || {
            copied.set(copied.get() + n);
            vec![0; usize::try_from(n).unwrap()]
        }
    };
    // A kept value longer than the welcome says (a damaged entry, or a server that lists the image
    // shorter than it is) is measured where it is and not copied.
    lookup.offer("a", 4096 * 64, copy(4096 * 64));
    assert_eq!(copied.get(), 0, "a value of another length isn't copied");
    lookup.offer("c", 4096, copy(4096));
    assert_eq!(copied.get(), 0, "nor one the welcome doesn't list");
    lookup.offer("a", 4096, copy(4096));
    lookup.offer("a", 4096, copy(4096));
    lookup.offer("b", 8192, copy(8192));
    lookup.offer("b", 8192, copy(8192));
    assert!(copied.get() <= declared, "never more than the welcome's images");
    let found = lookup.found();
    assert_eq!(found.len(), 2, "each key once");
    assert!(found.iter().all(|(k, b)| (k == "a" && b.len() == 4096) || (k == "b" && b.len() == 8192)));
}
