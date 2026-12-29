//! A hostile server can't grow a guest's memory without bound (#1121): the presence waiting for
//! the UI and the people a connection has seen hold at most [`MAX_PEERS`] others; past it,
//! someone new is left out, and someone leaving (or the UI taking the presence) makes room.

use std::sync::{Arc, Mutex};

use figcraft_collab::message::{Access, CatchUp, Peer, Presence, Processed, ServerMsg};
use figcraft_engine::live::{Event, MAX_PEERS};

use crate::guest::GuestConfig;
use crate::inbox::Inbox;
use crate::invite::Invite;
use crate::join::{Seen, take};

fn inbox() -> Inbox {
    Inbox::new(Arc::new(|| {}))
}

#[test]
fn presence_from_more_people_than_the_cap_is_left_out() {
    let inbox = inbox();
    let over = MAX_PEERS as u32 + 500;
    for id in 0..over {
        inbox.presence(id, Presence::default());
    }
    // Someone already waiting is still updated.
    let moved = Presence { selection: Some(Vec::new()), ..Presence::default() };
    inbox.presence(3, moved.clone());
    let out = inbox.drain();
    assert_eq!(out.len(), MAX_PEERS);
    assert!(out.iter().all(|e| matches!(e, Event::Presence(id, _) if (*id as usize) < MAX_PEERS)));
    assert!(out.iter().any(|e| matches!(e, Event::Presence(3, p) if *p == moved)));
    // Taken by the UI: room again.
    inbox.presence(over, Presence::default());
    assert!(matches!(inbox.drain().as_slice(), [Event::Presence(id, _)] if *id == over));
}

#[test]
fn joins_past_the_cap_are_left_out_until_someone_leaves() {
    let inbox = inbox();
    let cfg = GuestConfig::new(Invite::new("127.0.0.1:47900", "0123456789abcdef", "AbCdEfGhIjKlMnOpQrStUv"), "Ada".into());
    let resume = Mutex::new(None);
    let mut seen = Seen::default();
    let mut send = |m: ServerMsg| {
        take(m, &cfg, &inbox, &mut seen, &resume, &|| {});
    };
    let joined = |id: u32| ServerMsg::PeerJoined(Peer { client_id: id, name: format!("P{id}"), color: String::new() });
    let over = MAX_PEERS as u32 + 500;
    for id in 0..over {
        send(joined(id));
    }
    let count = |events: &[Event]| events.iter().filter(|e| matches!(e, Event::PeerJoined(_))).count();
    assert_eq!(count(&inbox.drain()), MAX_PEERS, "joins past the cap reach the UI");
    // Someone already here may be renamed; someone left out stays out until someone leaves.
    send(joined(5));
    send(joined(over));
    assert!(matches!(inbox.drain().as_slice(), [Event::PeerJoined(p)] if p.client_id == 5));
    send(ServerMsg::PeerLeft { client_id: 7 });
    send(joined(over));
    assert!(matches!(inbox.drain().as_slice(), [Event::PeerLeft(7), Event::PeerJoined(p)] if p.client_id == over));
}

#[test]
fn a_hosts_long_names_and_colours_are_cut_where_they_are_kept() {
    let inbox = inbox();
    let cfg = GuestConfig::new(Invite::new("127.0.0.1:47900", "0123456789abcdef", "AbCdEfGhIjKlMnOpQrStUv"), "Ada".into());
    let resume = Mutex::new(None);
    let mut seen = Seen::default();
    let long = "x".repeat(100_000);
    take(ServerMsg::PeerJoined(Peer { client_id: 1, name: long.clone(), color: long }), &cfg, &inbox, &mut seen, &resume, &|| {});
    match inbox.drain().as_slice() {
        [Event::PeerJoined(p)] => assert_eq!((p.name.as_str(), p.color.as_str()), ("x".repeat(256).as_str(), "x".repeat(32).as_str())),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_welcome_handed_to_the_sync_client_carries_the_bounded_roster() {
    let inbox = inbox();
    let cfg = GuestConfig::new(Invite::new("127.0.0.1:47900", "0123456789abcdef", "AbCdEfGhIjKlMnOpQrStUv"), "Ada".into());
    let resume = Mutex::new(None);
    let long = "y".repeat(100_000);
    let welcome = ServerMsg::Welcome {
        session: 1,
        client_id: 9,
        seq: 0,
        catch_up: CatchUp::Snapshot(Vec::new()),
        processed: Processed::default(),
        peers: vec![Peer { client_id: 1, name: long.clone(), color: long }],
        access: Access::default(),
        secret: 0,
        guid_capable: false,
        repeat_capable: false,
    };
    take(welcome, &cfg, &inbox, &mut Seen::default(), &resume, &|| {});
    let events = inbox.drain();
    let Some(Event::Sync(ServerMsg::Welcome { peers, .. })) = events.iter().find(|e| matches!(e, Event::Sync(_))) else { panic!("{events:?}") };
    assert_eq!(peers.first().map(|p| (p.name.chars().count(), p.color.chars().count())), Some((256, 32)));
}
