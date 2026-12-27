//! Private sessions over loopback: who waits sees nothing until they are let in, an invite works
//! once, and it brings back only the client that came in with it.

use std::net::SocketAddr;
use std::time::Duration;

use figcraft_collab::Limits;
use figcraft_collab::message::{Access, Resume};
use figcraft_doc::Document;
use figcraft_engine::live::{Event, Knock, Status};

use crate::guest::{Guest, GuestConfig};
use crate::host::{Host, HostConfig};
use crate::invite::Invite;
use crate::loopback_tests::{Probe, fast_limits, quick};
use crate::net::NetLimits;

pub(crate) fn private_host(limits: NetLimits) -> (Host, Probe) {
    private_host_on([127, 0, 0, 1], limits)
}

/// A private session that listens on `ip`, on any free port.
pub(crate) fn private_host_on(ip: [u8; 4], limits: NetLimits) -> (Host, Probe) {
    let probe = Probe::new();
    let mut doc = Document::new("Shared file");
    doc.repair();
    let cfg = HostConfig {
        addr: SocketAddr::from((ip, 0)),
        any_port_if_taken: false,
        file: "0123456789abcdef".into(),
        token: "AbCdEfGhIjKlMnOpQrStUv".into(),
        view_token: None,
        comment_token: None,
        doc,
        name: "Hana".into(),
        limits,
        core: Limits::default(),
        tls: false,
        private: true,
    };
    (Host::start(cfg, probe.inbox.clone()).unwrap(), probe)
}

pub(crate) fn invite(host: &Host, access: Access) -> Invite {
    let (_, token) = host.invite(access).unwrap();
    Invite { server: host.endpoint(host.addr().to_string()), file: host.file().to_string(), token }
}

fn join_with(cfg: GuestConfig) -> (Guest, Probe) {
    let probe = Probe::new();
    (Guest::start(cfg, probe.inbox.clone()).unwrap(), probe)
}

pub(crate) fn join(invite: &Invite, name: &str) -> (Guest, Probe) {
    join_with(quick(GuestConfig::new(invite.clone(), name.into())))
}

pub(crate) fn waiting(e: &[Event]) -> &[Knock] {
    e.iter().rev().find_map(|e| if let Event::Lobby { waiting, .. } = e { Some(waiting.as_slice()) } else { None }).unwrap_or(&[])
}

pub(crate) fn welcomes(e: &[Event]) -> usize {
    e.iter().filter(|e| matches!(e, Event::Sync(figcraft_collab::message::ServerMsg::Welcome { .. }))).count()
}

pub(crate) fn failed(e: &[Event]) -> bool {
    e.iter().any(|e| matches!(e, Event::Status(Status::Failed { .. })))
}

/// Wait until `n` people wait; the last of them.
pub(crate) fn knock(host: &mut Probe, n: usize) -> Knock {
    host.wait("a knock", |e| waiting(e).len() == n);
    waiting(&host.events).last().unwrap().clone()
}

#[test]
fn someone_waits_unseen_until_let_in_and_both_ends_have_one_code() {
    let (mut host, mut hp) = private_host(fast_limits());
    let inv = invite(&host, Access::View);
    assert!(inv.server.secure && inv.server.cert.is_some());
    let (mut g, mut gp) = join(&inv, "Ada");
    let k = knock(&mut hp, 1);
    gp.wait("the code", |e| e.iter().any(|e| matches!(e, Event::Code(_))));
    let code = gp.events.iter().find_map(|e| if let Event::Code(c) = e { Some(c.clone()) } else { None });
    assert!(code.is_some() && code == k.code && k.shows_code, "{code:?} {k:?}");
    assert_eq!((k.name.as_str(), k.access), ("Ada", Access::View));
    std::thread::sleep(Duration::from_millis(200));
    gp.events.extend(gp.inbox.drain());
    assert!(welcomes(&gp.events) == 0 && hp.joined().is_empty(), "nothing before being let in: {:?}", gp.events);
    host.answer(k.id, true).unwrap();
    gp.wait("the welcome", |e| welcomes(e) == 1);
    let access = gp.events.iter().find_map(|e| if let Event::Welcome { info, .. } = e { Some(info.access) } else { None });
    assert_eq!(access, Some(Access::View));
    hp.wait("the newcomer", |e| waiting(e).is_empty() && e.iter().any(|e| matches!(e, Event::PeerJoined(_))));
    g.leave();
    host.stop();
}

#[test]
fn an_invite_works_for_one_person_and_the_sessions_own_token_for_nobody() {
    let (mut host, mut hp) = private_host(fast_limits());
    let inv = invite(&host, Access::Edit);
    let (_a, mut ap) = join(&inv, "Ada");
    knock(&mut hp, 1);
    let (_b, mut bp) = join(&inv, "Bo");
    let second = knock(&mut hp, 2);
    let first = waiting(&hp.events)[0].clone();
    // The same link got around: each has a connection, so a code, of their own.
    assert_ne!(first.code, second.code);
    host.answer(first.id, true).unwrap();
    ap.wait("the welcome", |e| welcomes(e) == 1);
    bp.wait("a refusal", failed);
    let (_c, mut cp) = join(&inv, "Cy");
    cp.wait("a refusal", failed);
    let own = Invite { token: "AbCdEfGhIjKlMnOpQrStUv".into(), ..inv };
    let (_d, mut dp) = join(&own, "Di");
    dp.wait("a refusal", failed);
    host.stop();
}

#[test]
fn turning_someone_away_ends_their_invite() {
    let (mut host, mut hp) = private_host(fast_limits());
    let inv = invite(&host, Access::Edit);
    let (_a, mut ap) = join(&inv, "Ada");
    let k = knock(&mut hp, 1);
    host.answer(k.id, false).unwrap();
    ap.wait("a refusal", failed);
    let (_b, mut bp) = join(&inv, "Ada");
    bp.wait("a refusal", failed);
    assert_eq!(welcomes(&ap.events) + welcomes(&bp.events), 0);
    host.stop();
}

#[test]
fn a_dropped_guest_comes_back_without_asking_and_nobody_else_with_their_invite() {
    let (mut host, mut hp) = private_host(fast_limits());
    let inv = invite(&host, Access::Edit);
    let (_a, mut ap) = join(&inv, "Ada");
    let k = knock(&mut hp, 1);
    host.answer(k.id, true).unwrap();
    ap.wait("the welcome", |e| welcomes(e) == 1);
    let me = ap.me();
    host.cut_connections();
    ap.wait("the welcome back", |e| welcomes(e) == 2);
    assert_eq!(ap.me(), me);
    // Someone with the link who claims to be them, without the secret their welcome carried.
    let session = ap.events.iter().find_map(|e| match e {
        Event::Sync(figcraft_collab::message::ServerMsg::Welcome { session, .. }) => Some(*session),
        _ => None,
    });
    let resume = Some(Resume { session: session.unwrap(), client_id: me, seq: 0, secret: 1 });
    let (_b, mut bp) = join_with(GuestConfig { resume, ..quick(GuestConfig::new(inv.clone(), "Ada".into())) });
    bp.wait("a refusal", failed);
    // Removed: their invite no longer brings them back.
    host.remove(me);
    ap.wait("the end", |e| e.iter().any(|e| matches!(e, Event::Ended { .. })));
    let (_c, mut cp) = join(&inv, "Ada");
    cp.wait("a refusal", failed);
    host.stop();
}

#[test]
fn waiting_outlasts_the_silence_a_client_gives_up_after() {
    // As a released client does: it gives up once the host has been silent for its idle timeout.
    let (mut host, mut hp) = private_host(NetLimits { keepalive: Duration::from_millis(300), ..fast_limits() });
    let inv = invite(&host, Access::Edit);
    let mut cfg = quick(GuestConfig::new(inv, "Ada".into()));
    cfg.limits.idle_timeout = Duration::from_millis(1500);
    let (_a, mut ap) = join_with(cfg);
    let k = knock(&mut hp, 1);
    std::thread::sleep(Duration::from_millis(3500));
    ap.events.extend(ap.inbox.drain());
    assert!(!failed(&ap.events), "{:?}", ap.events);
    host.answer(k.id, true).unwrap();
    ap.wait("the welcome", |e| welcomes(e) == 1);
    host.stop();
}

#[test]
fn who_hangs_up_stops_waiting_and_stopping_lets_go_of_the_rest() {
    let (mut host, mut hp) = private_host(NetLimits { keepalive: Duration::from_millis(150), ..fast_limits() });
    let (inv, other) = (invite(&host, Access::Edit), invite(&host, Access::Edit));
    let (mut a, _ap) = join(&inv, "Ada");
    knock(&mut hp, 1);
    let (_b, mut bp) = join(&other, "Bo");
    knock(&mut hp, 2);
    a.leave();
    hp.wait("one left", |e| waiting(e).len() == 1 && waiting(e)[0].name == "Bo");
    host.stop();
    bp.wait("the end", |e| failed(e) || e.iter().any(|e| matches!(e, Event::Ended { .. })));
}

/// Removing someone bars their address. Whoever already waits from that address stays out too,
/// also when the host then presses Let in.
#[test]
fn someone_waiting_at_a_removed_address_isnt_let_in() {
    let (mut host, mut hp) = private_host(fast_limits());
    let (first, second) = (invite(&host, Access::Edit), invite(&host, Access::Edit));
    let (_a, mut ap) = join(&first, "Ada");
    let k = knock(&mut hp, 1);
    host.answer(k.id, true).unwrap();
    ap.wait("the welcome", |e| welcomes(e) == 1);
    let (_b, mut bp) = join(&second, "Bo");
    let waits = knock(&mut hp, 1);
    host.remove(ap.me());
    ap.wait("the end", |e| e.iter().any(|e| matches!(e, Event::Ended { .. })));
    assert!(host.answer(waits.id, true).is_err(), "the host is told they did not get in");
    bp.wait("a refusal", failed);
    assert_eq!(welcomes(&bp.events), 0);
    host.stop();
}

/// A session keeps only so many invites: past that, making one fails, and no link that can't
/// work is handed out. The ones made before still let people knock.
#[test]
fn an_invite_the_lobby_has_no_room_for_isnt_handed_out() {
    let (mut host, mut hp) = private_host(fast_limits());
    let first = invite(&host, Access::Edit);
    let made = (0..100_000).take_while(|_| host.invite(Access::View).is_ok()).count();
    assert!(made > 0 && host.invite(Access::View).is_err(), "{made}");
    let (_a, _ap) = join(&first, "Ada");
    knock(&mut hp, 1);
    host.stop();
}

/// Stop sharing while a port the router kept still waits unread in the session's inbox, and then
/// another is told once the session is over: the link, which outlives the session, hands on both.
#[test]
fn a_port_the_router_kept_is_told_through_stop_sharing() {
    use figcraft_engine::live::{Bind, HostOptions, LiveLink, NO_SESSION};

    use crate::portmap::Report;

    let mut link = crate::NetLink::new(std::sync::Arc::new(|| {}));
    let mut doc = Document::new("Shared file");
    doc.repair();
    let doc = std::sync::Arc::new(doc);
    let o = HostOptions { port: None, bind: Bind::Local, name: "Hana".into(), doc, short: false, view: false, comment: false, private: true };
    link.host(7, o).unwrap();
    let report = link.host_handle(7).unwrap().reporter(1);
    let kept = |port| Report::Kept { router: [192, 168, 1, 1].into(), port, why: "refused".into() };
    report(kept(47900));
    link.leave(7);
    report(kept(47901));
    let told = link.poll().into_iter().filter_map(|(id, e)| if let Event::OutsideKept { kept, .. } = e { Some((id, kept.port)) } else { None });
    assert_eq!(told.collect::<Vec<_>>(), [(NO_SESSION, 47900), (NO_SESSION, 47901)]);
}

/// A private session hosted for other machines with the app's own limits gives one address only a
/// share of its connections, so one address on the internet can't hold them all and keep the
/// people invited out. One on this computer only keeps the app's limits as they are.
#[test]
fn a_private_session_on_the_network_gives_one_address_only_a_share() {
    use std::io::Read;
    use std::net::TcpStream;

    let app = NetLimits::default();
    let limits = crate::link::private_limits(app, [192, 168, 1, 20].into());
    assert!(limits.max_per_address > 0 && limits.max_per_address < limits.max_connections && limits.reserve_for_sessions > 0);
    assert_eq!(crate::link::private_limits(app, [127, 0, 0, 1].into()).max_per_address, app.max_per_address);
    let (mut host, _hp) = private_host(NetLimits { hello_timeout: Duration::from_secs(30), ..limits });
    let _idle: Vec<TcpStream> = (0..limits.max_per_address).map(|_| TcpStream::connect(host.addr()).unwrap()).collect();
    let start = std::time::Instant::now();
    while host.connections() < limits.max_per_address {
        assert!(start.elapsed() < Duration::from_secs(10), "the idle connections never counted");
        std::thread::sleep(Duration::from_millis(5));
    }
    // Far shorter than the hello's deadline: the host closes one more instead of waiting for it.
    let mut more = TcpStream::connect(host.addr()).unwrap();
    more.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let read = more.read(&mut [0u8; 1]);
    assert!(
        matches!(read, Ok(0)) || read.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionReset),
        "a connection past its address's share was kept open: {read:?}"
    );
    host.stop();
}

/// The session is too busy to answer the person hosting in time. They are told that nothing was
/// done, so nothing is: an answer or an invite they gave up on isn't acted on once the session gets
/// to it. Whoever waits still does, with an invite that still works.
#[test]
fn an_answer_that_came_too_late_never_happens() {
    let (mut host, mut hp) = private_host(fast_limits());
    let inv = invite(&host, Access::Edit);
    let (_a, mut ap) = join(&inv, "Ada");
    let k = knock(&mut hp, 1);
    let busy = host.hold_hub();
    for admit in [true, false] {
        assert!(host.answer(k.id, admit).unwrap_err().contains("nothing was done"));
    }
    assert!(host.invite(Access::View).unwrap_err().contains("nothing was done"));
    drop(busy);
    // Answered in its turn, so the session has been past the three it was too late for.
    invite(&host, Access::View);
    hp.events.extend(hp.inbox.drain());
    ap.events.extend(ap.inbox.drain());
    assert!(hp.joined().is_empty() && welcomes(&ap.events) == 0 && !failed(&ap.events), "{:?}", ap.events);
    assert_eq!(waiting(&hp.events).iter().map(|k| k.id).collect::<Vec<_>>(), [k.id]);
    host.answer(k.id, true).unwrap();
    ap.wait("the welcome", |e| welcomes(e) == 1);
    host.stop();
}

/// The host decides on what they read, so the name of who waits holds nothing that can't be seen:
/// no mark that turns the text around it the other way, and no name that only looks empty.
#[test]
fn a_name_shows_the_host_only_what_can_be_seen() {
    let (mut host, mut hp) = private_host(fast_limits());
    let (first, second) = (invite(&host, Access::Edit), invite(&host, Access::Edit));
    let (_a, _ap) = join(&first, "\u{202E}A\u{200B}da\u{2066}");
    assert_eq!(knock(&mut hp, 1).name, "Ada");
    let (_b, _bp) = join(&second, "\u{200B}\u{2060}");
    assert_eq!(knock(&mut hp, 2).name, "Guest");
    host.stop();
}
