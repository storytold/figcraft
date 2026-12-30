//! The listener for people on other networks: where it listens, and what becomes of whoever came in
//! through it when it is shut. No router is asked for anything.

use std::net::TcpStream;
use std::sync::mpsc;

use figcraft_engine::live::{Access, Event};

use super::*;
use crate::host::Host;
use crate::invite::Invite;
use crate::loopback_tests::fast_limits;
use crate::private_tests::{failed, invite, join, knock, private_host, private_host_on, waiting, welcomes};

/// Opens `host`'s door: its port, what makes the router say no when it is dropped, and what hears
/// once that is told.
fn open_door(host: &mut Host) -> (u16, mpsc::Sender<()>, mpsc::Receiver<()>) {
    let (refuses, wait) = mpsc::channel::<()>();
    let (told, hears) = mpsc::channel();
    let find = move |_: &dyn Fn() -> bool| {
        let _ = wait.recv();
        Err("no".to_string())
    };
    let forward = |at, tell: Box<dyn Fn(Report) + Send>| {
        let tell = move |r| {
            tell(r);
            let _ = told.send(());
        };
        Forward::with(at, Arc::default(), find, tell)
    };
    host.let_in(Ipv4Addr::LOCALHOST, forward).unwrap();
    (host.door().unwrap(), refuses, hears)
}

/// The same invite, through the door.
fn through(host: &Host, door: u16, invite: &Invite) -> Invite {
    Invite { server: host.endpoint(format!("127.0.0.1:{door}")), ..invite.clone() }
}

fn dropped(e: &[Event]) -> bool {
    use figcraft_engine::live::Status;
    e.iter().any(|e| matches!(e, Event::Ended { .. } | Event::Status(Status::Reconnecting { .. } | Status::Failed { .. })))
}

fn until(what: &str, f: impl Fn() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Turned off, or the router says no: whoever came in through the door and waits is turned away,
/// and leaves the host's list. Whoever was let in stays, and so does who waits from this network.
/// The invite of who was turned away still works for them, here.
#[test]
fn shutting_the_door_turns_away_who_waits_behind_it() {
    for router_says_no in [false, true] {
        let (mut host, mut hp) = private_host(fast_limits());
        let (door, refuses, _told) = open_door(&mut host);
        let invites = [invite(&host, Access::Edit), invite(&host, Access::Edit), invite(&host, Access::View)];
        let (_a, mut ada) = join(&through(&host, door, &invites[0]), "Ada");
        let k = knock(&mut hp, 1);
        host.answer(k.id, true).unwrap();
        ada.wait("the welcome", |e| welcomes(e) == 1);
        let (_b, mut bo) = join(&through(&host, door, &invites[1]), "Bo");
        let bos = knock(&mut hp, 1);
        let (_c, mut cy) = join(&invites[2], "Cy");
        let cys = knock(&mut hp, 2);

        if router_says_no {
            drop(refuses);
        } else {
            host.outside(false).unwrap();
        }
        bo.wait("a refusal", failed);
        hp.wait("one left", |e| waiting(e).len() == 1);
        assert_eq!(waiting(&hp.events)[0].id, cys.id);
        assert!(host.answer(bos.id, true).is_err());
        host.answer(cys.id, true).unwrap();
        cy.wait("the welcome", |e| welcomes(e) == 1);

        let (_b, mut bo) = join(&invites[1], "Bo");
        let k = knock(&mut hp, 1);
        host.answer(k.id, true).unwrap();
        bo.wait("the welcome", |e| welcomes(e) == 1);
        ada.events.extend(ada.inbox.drain());
        assert!(!dropped(&ada.events), "she was let in before: {:?}", ada.events);
        host.stop();
    }
}

/// A connection that came through the door and says hello only after it was shut, and one that the
/// host lets in at the very moment it shuts: neither gets in.
#[test]
fn nobody_gets_in_through_a_door_that_was_just_shut() {
    let (mut host, mut hp) = private_host(fast_limits());
    let (door, refuses, told) = open_door(&mut host);
    let invites = [invite(&host, Access::Edit), invite(&host, Access::Edit)];
    let (_a, mut ada) = join(&through(&host, door, &invites[0]), "Ada");
    let adas = knock(&mut hp, 1);

    let busy = host.hold_hub();
    let connections = host.connections();
    let (_b, mut bo) = join(&through(&host, door, &invites[1]), "Bo");
    until("the connection", || host.connections() > connections);
    // The host's answer waits for the session, and the door shuts before it gets to it.
    let shuts = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(200));
        drop(refuses);
        told.recv_timeout(Duration::from_secs(10)).unwrap();
        drop(busy);
    });
    let answer = host.answer(adas.id, true);
    shuts.join().unwrap();
    assert!(answer.is_err_and(|why| why.contains("another network")), "the host is told she didn't get in");
    ada.wait("a refusal", failed);
    bo.wait("a refusal", failed);
    hp.wait("nobody waits", |e| waiting(e).is_empty());
    assert!(welcomes(&ada.events) + welcomes(&bo.events) == 0 && hp.joined().is_empty());
    let knocked = hp.events.iter().any(|e| matches!(e, Event::Lobby { waiting, .. } if waiting.iter().any(|k| k.name == "Bo")));
    assert!(!knocked, "the host isn't asked about who can't get in");
    host.stop();
}

/// Two sessions let other networks in, one that listens on every address of this computer and one
/// on a single address. Each has a door of its own: had the first one's been on every address too,
/// some systems would give the other the same port, and the router's people to either.
#[test]
fn two_sessions_never_share_a_door() {
    let (mut wide, _wp) = private_host_on([0, 0, 0, 0], fast_limits());
    let (mut narrow, _np) = private_host(fast_limits());
    let ((first, _r1, _t1), (second, _r2, _t2)) = (open_door(&mut wide), open_door(&mut narrow));
    assert_ne!(first, second);
    assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, first)).is_ok());
    // (An address of this computer too, on the systems that have all of 127.0.0.0/8.)
    let elsewhere = std::net::SocketAddr::from(([127, 0, 0, 2], first));
    assert!(TcpStream::connect_timeout(&elsewhere, Duration::from_secs(2)).is_err(), "only where the router leads people");
    wide.stop();
    narrow.stop();
}
