//! The browser's connection with an image cache ([`ImageStore`]): it announces the cache, holds a
//! lean welcome (and what follows it) until the welcome's images are filled in, from the cache
//! first and then from the server, keeps what the server sends, and checks it. Driven against a
//! real session server ([`Server`]) through a scripted socket.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use figcraft_collab::message::{self, CatchUp, ClientMsg, ImageBytes, ServerMsg};
use figcraft_collab::{Client, Limits, Outgoing, Server};
use figcraft_doc::{Document, ImageData};
use figcraft_engine::live::Event;

use crate::driver::{Driver, ImageStore, LOOKUP_TIMEOUT, Socket};
use crate::inbox::Inbox;
use crate::invite::Invite;
use crate::join::GuestConfig;

const TOKEN: &str = "AbCdEfGhIjKlMnOpQrStUv";
const FILE: &str = "0123456789abcdef";

/// A socket that keeps what the driver sends.
#[derive(Default)]
struct Wire {
    sent: Vec<ClientMsg>,
}

impl Socket for Wire {
    fn open(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn send(&mut self, bytes: &[u8]) -> bool {
        self.sent.push(message::decode(bytes, usize::MAX).unwrap());
        true
    }
    fn close(&mut self) {}
}

/// A cache in memory: what it keeps, and the lookups asked of it.
#[derive(Default)]
struct Kept {
    images: HashMap<String, Arc<Vec<u8>>>,
    lookups: Vec<(u64, Vec<String>)>,
}

#[derive(Clone, Default)]
struct Memory(Rc<RefCell<Kept>>);

impl ImageStore for Memory {
    fn find(&mut self, lookup: u64, keys: Vec<String>) {
        self.0.borrow_mut().lookups.push((lookup, keys));
    }
    fn keep(&mut self, images: Vec<(String, Arc<Vec<u8>>)>) {
        self.0.borrow_mut().images.extend(images);
    }
}

impl Memory {
    /// Answer the last lookup with what is kept (as the browser's cache does, later).
    fn answer(&self, d: &mut Driver<Wire>, now: Instant) {
        let (lookup, keys) = self.0.borrow_mut().lookups.pop().expect("a lookup");
        let found = keys.iter().filter_map(|k| self.0.borrow().images.get(k).map(|b| (k.clone(), b.clone()))).collect();
        d.found(lookup, found, now);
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
    let inbox = Inbox::new(Arc::new(|| {}));
    let d = Driver::start(Wire::default(), GuestConfig::new(Invite::new("127.0.0.1:47900", FILE, TOKEN), "Ada".into()), inbox.clone(), now);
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
