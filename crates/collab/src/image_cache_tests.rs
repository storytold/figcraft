//! A client that keeps the images it has seen ([`message::IMAGE_CACHE`]) gets a lean welcome: the
//! document without the bytes of its content-addressed images, listed by key, size and length
//! ([`CatchUp::Lean`]); it asks for the ones it lacks ([`ClientMsg::Images`]) and gets them in
//! messages within the size limit ([`ServerMsg::Images`]). Clients that don't announce it still
//! get every image in the welcome.

use std::sync::Arc;

use figcraft_doc::{Document, ImageData, ImageLoader};

use crate::delta_snapshot::DEFAULT_MAX_MATERIALIZED_BYTES;
use crate::image_tests::sha256_hex;
use crate::message::{self, CatchUp, ClientMsg, ImageRef, ServerMsg};
use crate::{Client, Error, Limits, Outgoing, Server};

/// `n` bytes that don't compress (a picture's, as far as deflate can tell).
fn noise(seed: u64, n: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        })
        .collect()
}

/// A file of `count` pictures of `size` bytes each, plus one image under a key that isn't a
/// content hash (the REST importer's placeholder kind).
fn pictures(count: u64, size: usize) -> Document {
    let mut doc = Document::new("Mood board");
    doc.repair();
    for i in 0..count {
        let bytes = noise(i + 1, size);
        doc.images.insert(sha256_hex(&bytes), ImageData::new(Arc::new(bytes), 640, 480));
    }
    doc.images.insert("rest-image-missing".into(), ImageData::new(Arc::new(noise(99, 64)), 2, 2));
    doc
}

/// What a current browser announces, with or without the image cache.
fn hello(cache: bool) -> crate::message::Hello {
    let ClientMsg::Hello(mut h) = Client::hello("f", "tok", "Ada", "") else { panic!("not a hello") };
    if cache {
        h.client_version = message::with_image_cache(&h.client_version);
    }
    h
}

/// Join `server` and return the client's id and its welcome, as it arrives over the wire.
fn join(server: &mut Server, h: crate::message::Hello) -> (u32, ServerMsg) {
    let (id, outs) = server.join(h).unwrap();
    let welcome = outs.into_iter().find_map(|o| if let Outgoing::To(_, m @ ServerMsg::Welcome { .. }) = o { Some(m) } else { None }).unwrap();
    (id, wire(&welcome))
}

/// `msg` after the binary encoding.
fn wire(msg: &ServerMsg) -> ServerMsg {
    message::decode_server(&message::encode(msg).unwrap(), usize::MAX).unwrap()
}

fn lean_images(welcome: &mut ServerMsg) -> &mut Vec<ImageRef> {
    match welcome {
        ServerMsg::Welcome { catch_up: CatchUp::Lean { images, .. }, .. } => images,
        other => panic!("not a lean welcome: {other:?}"),
    }
}

/// Ask `server` for `keys` as client `id`; the answers as they arrive over the wire.
fn ask(server: &mut Server, id: u32, keys: Vec<String>) -> Vec<ServerMsg> {
    let req: ClientMsg = message::decode(&message::encode(&ClientMsg::Images { keys }).unwrap(), usize::MAX).unwrap();
    server
        .receive(id, req)
        .iter()
        .map(|o| {
            if let Outgoing::To(to, m) = o {
                assert_eq!(*to, id);
                wire(m)
            } else {
                panic!("{o:?}")
            }
        })
        .collect()
}

#[test]
fn a_client_with_an_image_cache_gets_the_document_without_the_pictures() {
    let doc = pictures(12, 64 << 10);
    let mut server = Server::new(doc.clone(), "tok", Limits::default());
    let (_, plain) = join(&mut server, hello(false));
    let (_, mut lean) = join(&mut server, hello(true));
    let (plain_len, lean_len) = (message::encode(&plain).unwrap().len(), message::encode(&lean).unwrap().len());
    let pictures: usize = 12 * (64 << 10);
    assert!(plain_len > pictures, "a client without the cache still gets every picture ({plain_len} bytes)");
    assert!(lean_len * 20 < pictures, "the lean welcome carries none of them ({lean_len} bytes)");
    let listed = lean_images(&mut lean).clone();
    let hashed: Vec<&String> = doc.images.keys().filter(|k| ImageData::claims_content_hash(k)).collect();
    assert_eq!(listed.iter().map(|i| &i.key).collect::<Vec<_>>(), hashed, "every content-addressed image is listed");
    assert!(listed.iter().all(|i| i.len == 64 << 10 && (i.width, i.height) == (640, 480) && i.bytes.is_none()));
    // Opened as it came, the document has everything but those pictures: the placeholder, whose key
    // names no content, stays in.
    let ServerMsg::Welcome { catch_up: CatchUp::Lean { base, .. }, .. } = lean else { panic!("not lean") };
    let ServerMsg::Welcome { catch_up: full, .. } = plain else { panic!("not a welcome") };
    let without = |c: CatchUp| {
        let w = ServerMsg::Welcome {
            session: 1,
            client_id: 9,
            seq: 0,
            catch_up: c,
            processed: Default::default(),
            peers: vec![],
            access: Default::default(),
            secret: 0,
            guid_capable: false,
            repeat_capable: false,
        };
        Client::join(w).unwrap().document().images.keys().cloned().collect::<Vec<_>>()
    };
    assert_eq!(without(*base), vec!["rest-image-missing".to_string()]);
    assert_eq!(without(full).len(), 13);
}

#[test]
fn a_lean_welcome_filled_in_opens_the_servers_document() {
    for delta in [true, false] {
        let mut server = Server::new(pictures(6, 32 << 10), "tok", Limits::default());
        let mut h = hello(true);
        if !delta {
            // A client from before delta snapshots gets a (packed) snapshot as the base.
            h.client_version = message::with_image_cache("0.18.1 signals hosting comments packed design-review branches");
        }
        let (id, mut welcome) = join(&mut server, h);
        message::pack(&mut welcome).unwrap();
        let mut welcome = wire(&welcome);
        message::unpack(&mut welcome, usize::MAX).unwrap();
        let keys: Vec<String> = lean_images(&mut welcome).iter().map(|i| i.key.clone()).collect();
        let answers = ask(&mut server, id, keys);
        let mut got = Vec::new();
        for a in answers {
            let ServerMsg::Images { images, missing, .. } = a else { panic!("{a:?}") };
            assert!(missing.is_empty());
            got.extend(images);
        }
        for img in lean_images(&mut welcome) {
            let b = got.iter().find(|g| g.key == img.key).unwrap();
            assert!(crate::hashes_to(&img.key, &b.bytes));
            img.bytes = Some(b.bytes.clone());
        }
        let client = Client::join(welcome).unwrap();
        assert_eq!(client.document().images, server.document().images, "delta: {delta}");
        assert_eq!(client.document().pages, server.document().pages);
    }
}

#[test]
fn images_come_in_messages_within_the_size_limit() {
    let limits = Limits { max_message_bytes: 512 << 10, ..Limits::default() };
    let mut server = Server::new(pictures(10, 100 << 10), "tok", limits);
    let (id, mut welcome) = join(&mut server, hello(true));
    let mut keys: Vec<String> = lean_images(&mut welcome).iter().map(|i| i.key.clone()).collect();
    keys.push(sha256_hex(b"an image this file doesn't have"));
    let answers = ask(&mut server, id, keys.clone());
    assert!(answers.len() > 1, "split over several messages");
    let mut sent = Vec::new();
    for (i, a) in answers.iter().enumerate() {
        assert!(message::encode(a).unwrap().len() <= limits.max_message_bytes);
        let ServerMsg::Images { images, missing, done } = a else { panic!("{a:?}") };
        assert_eq!(*done, i + 1 == answers.len(), "the last one says it is the last");
        sent.extend(images.iter().map(|g| g.key.clone()));
        sent.extend(missing.iter().cloned());
    }
    sent.sort();
    keys.sort();
    assert_eq!(sent, keys, "every key asked for is answered once");
}

#[test]
fn image_bytes_never_come_from_the_wire_in_a_lean_welcome() {
    let forged = ImageRef { key: sha256_hex(b"the picture"), width: 1, height: 1, len: 5, bytes: Some(Arc::new(b"other".to_vec())) };
    let msg = ServerMsg::Welcome {
        session: 1,
        client_id: 2,
        seq: 0,
        catch_up: CatchUp::Lean { base: Box::new(CatchUp::Snapshot(Vec::new())), images: vec![forged] },
        processed: Default::default(),
        peers: vec![],
        access: Default::default(),
        secret: 0,
        guid_capable: false,
        repeat_capable: false,
    };
    let json: ServerMsg = message::decode_json(&message::encode_json(&msg).unwrap(), usize::MAX).unwrap();
    for mut m in [wire(&msg), json] {
        assert!(lean_images(&mut m).iter().all(|i| i.bytes.is_none()), "only the client's own transport fills them in");
    }
}

#[test]
fn an_image_the_server_no_longer_holds_is_left_out() {
    let doc = pictures(3, 1 << 10);
    let mut server = Server::new(doc.clone(), "tok", Limits::default());
    let (_, mut welcome) = join(&mut server, hello(true));
    // The picture goes before the client asks for it (a batch after the welcome removes it).
    let gone = lean_images(&mut welcome)[0].key.clone();
    let mut later = doc.clone();
    later.images.remove(&gone);
    let mut server = Server::new(later, "tok", Limits::default());
    let (id, _) = join(&mut server, hello(true));
    let answers = ask(&mut server, id, vec![gone.clone()]);
    let [ServerMsg::Images { images, missing, done: true }] = answers.as_slice() else { panic!("{answers:?}") };
    assert!(images.is_empty());
    assert_eq!(missing, &vec![gone.clone()]);
    // The client opens the file without it, with the others.
    for img in lean_images(&mut welcome).iter_mut().filter(|i| i.key != gone) {
        img.bytes = doc.images[&img.key].bytes();
    }
    let client = Client::join(welcome).unwrap();
    assert!(!client.document().images.contains_key(&gone));
    assert!(doc.images.keys().filter(|k| **k != gone).all(|k| client.document().images.get(k) == doc.images.get(k)));
}

#[test]
fn a_lean_welcome_inside_a_lean_welcome_is_refused_before_it_is_read() {
    let lean = |base: CatchUp| CatchUp::Lean { base: Box::new(base), images: Vec::new() };
    let welcome = |catch_up: CatchUp| ServerMsg::Welcome {
        session: 1,
        client_id: 2,
        seq: 0,
        catch_up,
        processed: Default::default(),
        peers: vec![],
        access: Default::default(),
        secret: 0,
        guid_capable: false,
        repeat_capable: false,
    };
    // One lean welcome reads; two nested don't.
    assert!(message::decode_server(&message::encode(&welcome(lean(CatchUp::Snapshot(Vec::new())))).unwrap(), usize::MAX).is_ok());
    let nested = message::encode(&welcome(lean(lean(CatchUp::Snapshot(Vec::new()))))).unwrap();
    assert!(message::decode_server(&nested, usize::MAX).is_err(), "refused while reading");
    // A million nested (a hostile server's message) is refused as quickly, without reading deeper:
    // `Lean` is variant 4, `Snapshot` 0, an empty list 0.
    let inner = [4u8, 4, 0, 0, 0, 0];
    assert_eq!(nested.windows(inner.len()).filter(|w| *w == inner).count(), 1);
    let at = nested.windows(inner.len()).position(|w| w == inner).unwrap();
    let mut deep = nested[..at].to_vec();
    deep.extend(std::iter::repeat_n(4u8, 1_000_000));
    deep.extend([0, 0]);
    deep.extend(std::iter::repeat_n(0u8, 1_000_000));
    deep.extend(&nested[at + inner.len()..]);
    assert!(message::decode_server(&deep, usize::MAX).is_err());
}

#[test]
fn a_picture_too_big_for_one_message_stays_in_the_document() {
    let limits = Limits { max_message_bytes: 512 << 10, ..Limits::default() };
    let mut doc = pictures(3, 32 << 10);
    let big = noise(77, 600 << 10);
    let big_key = sha256_hex(&big);
    doc.images.insert(big_key.clone(), ImageData::new(Arc::new(big), 800, 600));
    let mut server = Server::new(doc.clone(), "tok", limits);
    let (id, mut welcome) = join(&mut server, hello(true));
    assert!(lean_images(&mut welcome).iter().all(|i| i.key != big_key), "not left out of the document");
    // Filled in with the pictures left out, the welcome opens the whole file: the big one came in it.
    let pictures_left_out: Vec<String> = lean_images(&mut welcome).iter().map(|i| i.key.clone()).collect();
    for (img, key) in lean_images(&mut welcome).iter_mut().zip(&pictures_left_out) {
        img.bytes = doc.images[key].bytes();
    }
    message::unpack(&mut welcome, usize::MAX).unwrap();
    assert_eq!(Client::join(welcome).unwrap().document().images, doc.images, "it stays in the document itself");
    // Asked for anyway, it isn't sent: a message can't hold it.
    let answers = ask(&mut server, id, vec![big_key.clone()]);
    let ServerMsg::Images { images, missing, done: true } = &answers[0] else { panic!("{answers:?}") };
    assert!(images.is_empty());
    assert_eq!(missing, &vec![big_key]);
}

#[test]
fn a_picture_asked_for_twice_comes_once() {
    let mut server = Server::new(pictures(2, 4 << 10), "tok", Limits::default());
    let (id, mut welcome) = join(&mut server, hello(true));
    let key = lean_images(&mut welcome)[0].key.clone();
    let answers = ask(&mut server, id, vec![key.clone(), key.clone(), key.clone()]);
    let sent: Vec<&String> = answers
        .iter()
        .flat_map(|a| if let ServerMsg::Images { images, .. } = a { images.iter().map(|i| &i.key).collect() } else { Vec::new() })
        .collect();
    assert_eq!(sent, vec![&key]);
}

/// A store that holds nothing: for images that only say how long they are.
#[derive(Debug)]
struct Nowhere;

impl ImageLoader for Nowhere {
    fn store_id(&self) -> u64 {
        0
    }
    fn load(&self, _: &str) -> Option<Arc<Vec<u8>>> {
        None
    }
    fn stream_to(&self, _: &str, _: &mut dyn std::io::Write) -> std::io::Result<bool> {
        Ok(false)
    }
}

/// A file of `count` pictures that say they are `len` bytes each (nothing here reads them).
fn declared(count: u64, len: u64) -> Document {
    let mut doc = Document::new("Mood board");
    doc.repair();
    for i in 0..count {
        let key = sha256_hex(&i.to_le_bytes());
        doc.images.insert(key.clone(), ImageData::lazy(key, len, 640, 480, Arc::new(Nowhere)));
    }
    doc
}

#[test]
fn the_document_comes_as_a_delta_snapshot_only_while_it_fits_the_ceiling_with_its_pictures() {
    // A delta snapshot's reader builds at most this much, the images of the document included:
    // left out of it, they still count.
    let ceiling = u64::try_from(DEFAULT_MAX_MATERIALIZED_BYTES).unwrap();
    let each = 48 << 20;
    let base_of = |count: u64| {
        let mut server = Server::new(declared(count, each), "tok", Limits::default());
        let (_, mut welcome) = join(&mut server, hello(true));
        assert_eq!(lean_images(&mut welcome).len() as u64, count, "every picture is left out");
        let ServerMsg::Welcome { catch_up: CatchUp::Lean { base, .. }, .. } = welcome.clone() else { panic!("not lean") };
        (*base, welcome)
    };
    let (within, welcome) = base_of(ceiling / each - 1);
    assert!(matches!(within, CatchUp::DeltaSnapshot(_)), "{within:?}");
    assert!(Client::join(welcome).is_ok(), "what the server sends, a client opens");
    let (beyond, welcome) = base_of(ceiling / each + 1);
    assert!(matches!(beyond, CatchUp::Snapshot(_)), "past the ceiling the document comes as a snapshot");
    assert!(Client::join(welcome).is_ok());
}

#[test]
fn a_delta_snapshot_and_the_pictures_left_out_of_it_share_one_ceiling() {
    let doc = pictures(2, 1 << 10);
    let mut server = Server::new(doc.clone(), "tok", Limits::default());
    let (_, mut welcome) = join(&mut server, hello(true));
    assert!(matches!(&welcome, ServerMsg::Welcome { catch_up: CatchUp::Lean { base, .. }, .. } if matches!(**base, CatchUp::DeltaSnapshot(_))));
    for img in lean_images(&mut welcome) {
        img.bytes = doc.images[&img.key].bytes();
    }
    assert!(Client::join(welcome.clone()).is_ok(), "as the server sent it, it opens");
    // A hostile server lists two more pictures. Alone they fit the ceiling, and so does the
    // document, but they leave it a few bytes: together they don't.
    let listed = message::left_out_bytes(lean_images(&mut welcome));
    let key_len = sha256_hex(b"").len();
    let len = u64::try_from((DEFAULT_MAX_MATERIALIZED_BYTES - listed - 8) / 2 - key_len).unwrap();
    assert!(len <= ImageData::MAX_BYTES);
    for i in 0..2u8 {
        lean_images(&mut welcome).push(ImageRef { key: sha256_hex(&[i]), width: 1, height: 1, len, bytes: None });
    }
    assert!(message::left_out_bytes(lean_images(&mut welcome)) <= DEFAULT_MAX_MATERIALIZED_BYTES);
    assert!(matches!(Client::join(welcome), Err(Error::TooLarge(_))));
}

#[test]
fn a_picture_of_another_length_than_the_welcome_said_is_refused() {
    let doc = pictures(2, 1 << 10);
    let mut server = Server::new(doc.clone(), "tok", Limits::default());
    let (_, mut welcome) = join(&mut server, hello(true));
    for img in lean_images(&mut welcome) {
        img.bytes = doc.images[&img.key].bytes();
    }
    // The limits on the document count with the lengths the welcome gives.
    lean_images(&mut welcome)[0].len -= 1;
    assert!(Client::join(welcome).is_err());
}

#[test]
fn an_answer_stays_within_the_size_limit_whatever_is_asked_for() {
    let limits = Limits { max_message_bytes: 512 << 10, ..Limits::default() };
    let mut server = Server::new(pictures(4, 50 << 10), "tok", limits);
    let (id, mut welcome) = join(&mut server, hello(true));
    let mut real: Vec<String> = lean_images(&mut welcome).iter().map(|i| i.key.clone()).collect();
    // A thousand keys that name no content, a kibibyte each: echoed back as missing, they alone
    // would be twice what a message may be.
    let junk: Vec<String> = (0..1000).map(|i| format!("{i:-<1024}")).collect();
    let answers = ask(&mut server, id, real.iter().chain(&junk).cloned().collect());
    let mut sent = Vec::new();
    for a in &answers {
        assert!(message::encode(a).unwrap().len() <= limits.max_message_bytes);
        let ServerMsg::Images { images, missing, .. } = a else { panic!("{a:?}") };
        sent.extend(images.iter().map(|g| g.key.clone()));
        sent.extend(missing.iter().cloned());
    }
    sent.sort();
    real.sort();
    assert_eq!(sent, real, "only keys that can name an image of the file are answered");
}
