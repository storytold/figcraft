//! The browser's requests to a server outside a session ([`crate::exchange`]), run by its
//! [`Driver`] over a scripted socket with a made-up clock: publishing (with and without the
//! server's key, sharing or not, then joining the new file), what a failure leaves, and the
//! background requests the browser can send.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use figcraft_collab::message::{
    self, Access, Admin, AdminReply, ClientMsg, Detached, FileInfo, HostInfo, LibraryReply, LibraryReq, LinkInfo, MemberInfo, Membership, NewLink,
    PluginEntry, PluginReply, PluginReq, Presence, ServerMsg, TeamInfo,
};
use figcraft_doc::{Document, NodeId};
use figcraft_engine::live::{Event, NetReply, NetRequest, Secret, Shared, Status};

use crate::driver::{Driver, Socket};
use crate::exchange::{self, Next};
use crate::inbox::Inbox;
use crate::invite::{Endpoint, Invite};
use crate::join::GuestConfig;
use crate::requests::Publish;

pub(crate) const FILE: &str = "0123456789abcdef";
pub(crate) const TOKEN: &str = "AbCdEfGhIjKlMnOpQrStUv";
const SERVER: &str = "ws://127.0.0.1:47910/";

/// A socket that records what the driver does.
#[derive(Default)]
struct Script {
    opened: Vec<String>,
    sent: Vec<ClientMsg>,
    closes: usize,
}

impl Socket for Script {
    fn open(&mut self, url: &str) -> Result<(), String> {
        self.opened.push(url.to_string());
        Ok(())
    }
    fn send(&mut self, bytes: &[u8]) -> bool {
        self.sent.push(message::decode(bytes, usize::MAX).unwrap());
        true
    }
    fn close(&mut self) {
        self.closes += 1;
    }
}

fn server() -> Endpoint {
    Endpoint::parse(SERVER).unwrap().0
}

fn job(key: Option<&str>, share: bool) -> Publish {
    let mut doc = Document::new("Poster");
    doc.repair();
    Publish {
        server: server(),
        key: key.map(String::from),
        name: "Poster".into(),
        doc: Arc::new(doc),
        share,
        expires: None,
        member: None,
        project: None,
    }
}

fn config() -> GuestConfig {
    GuestConfig::new(Invite { server: server(), file: String::new(), token: String::new() }, "Ada".into())
}

/// A background request's driver.
fn run(next: Next, t0: Instant) -> (Driver<Script>, Inbox) {
    let inbox = Inbox::new(Arc::new(|| {}));
    (Driver::asking(Script::default(), config(), next, inbox.clone(), t0), inbox)
}

/// A publish's driver.
fn publish(job: Publish, t0: Instant) -> (Driver<Script>, Inbox) {
    let inbox = Inbox::new(Arc::new(|| {}));
    (Driver::publish(Script::default(), config(), job, inbox.clone(), t0), inbox)
}

fn new_link(id: &str, access: Access, token: &str) -> NewLink {
    NewLink { link: LinkInfo { id: id.into(), file: FILE.into(), access, label: String::new(), created: 0, expires: None }, token: token.into() }
}

fn file() -> FileInfo {
    FileInfo { id: FILE.into(), name: "Poster".into(), created: 0, updated: 0, seq: 0, bytes: 0, people: 0 }
}

fn hosting() -> ServerMsg {
    ServerMsg::Hosting(Box::new(HostInfo { open: true, operator: "ops@example.com".into(), ..HostInfo::default() }))
}

fn admin(r: AdminReply) -> ServerMsg {
    ServerMsg::Admin(Box::new(r))
}

fn hosted() -> ServerMsg {
    admin(AdminReply::Hosted {
        file: file(),
        edit: new_link("e0", Access::Edit, TOKEN),
        view: new_link("v0", Access::View, "ViewViewViewViewViewVi"),
        owner: "owner-token".into(),
        expires: Some(9),
    })
}

/// The server says `m` to the driver.
fn say(d: &mut Driver<Script>, m: &ServerMsg, at: Instant) {
    d.message(&message::encode(m).unwrap(), at);
}

fn last(d: &Driver<Script>) -> &ClientMsg {
    d.sock.sent.last().unwrap()
}

fn failure(events: &[Event]) -> Option<&str> {
    events.iter().find_map(|e| if let Event::Status(Status::Failed { reason }) = e { Some(reason.as_str()) } else { None })
}

/// The welcome a server sends Ada in the published file, encoded.
fn welcome() -> ServerMsg {
    let mut doc = Document::new("Poster");
    doc.repair();
    let mut server = figcraft_collab::Server::new(doc, TOKEN, figcraft_collab::Limits::default());
    let ClientMsg::Hello(h) = figcraft_collab::Client::hello(FILE, TOKEN, "Ada", "") else { panic!("no hello") };
    let (_, outs) = server.join(h).unwrap();
    outs.into_iter().find_map(|o| if let figcraft_collab::Outgoing::To(_, w @ ServerMsg::Welcome { .. }) = o { Some(w) } else { None }).unwrap()
}

/// The server makes the links and codes for others, each step checked.
fn make_links(d: &mut Driver<Script>, t0: Instant) {
    // As the file's owner, on a connection of its own.
    assert_eq!((d.sock.opened.len(), d.sock.closes), (2, 1));
    d.opened(t0);
    assert!(matches!(last(d), ClientMsg::OpenHosting(o) if o.file == FILE && o.owner == "owner-token"));
    say(d, &hosting(), t0);
    assert!(matches!(last(d), ClientMsg::Admin(Admin::CreateLink { access: Access::Edit, .. })));
    say(d, &admin(AdminReply::Link(new_link("e1", Access::Edit, "EditEditEditEditEditEd"))), t0);
    assert!(matches!(last(d), ClientMsg::Admin(Admin::CreateLink { access: Access::View, .. })));
    say(d, &admin(AdminReply::Link(new_link("v1", Access::View, "SeeSeeSeeSeeSeeSeeSeeS"))), t0);
    // The comment link, on another.
    d.opened(t0);
    say(d, &hosting(), t0);
    assert!(matches!(last(d), ClientMsg::Admin(Admin::CreateLink { access: Access::Comment, .. })));
    say(d, &admin(AdminReply::Link(new_link("c1", Access::Comment, "SaySaySaySaySaySaySayS"))), t0);
    // Their codes, on another.
    d.opened(t0);
    say(d, &ServerMsg::Pong, t0);
    say(d, &hosting(), t0);
    assert!(matches!(last(d), ClientMsg::Admin(Admin::Code { token, .. }) if token == "EditEditEditEditEditEd"));
    say(d, &admin(AdminReply::Code { code: "ABCDEFGHJ".into() }), t0);
    say(d, &admin(AdminReply::Code { code: "KLMNPQRST".into() }), t0);
    say(d, &admin(AdminReply::Code { code: "VWXYZ0123".into() }), t0);
}

#[test]
fn publishing_without_the_key_uploads_shares_then_joins() {
    let t0 = Instant::now();
    let (mut d, inbox) = publish(job(None, true), t0);
    assert_eq!(d.sock.opened, vec![SERVER], "no key or token in the URL");
    assert_eq!(inbox.drain().len(), 1, "connecting");
    d.opened(t0);
    assert!(matches!(last(&d), ClientMsg::OpenHosting(o) if o.file.is_empty() && o.owner.is_empty()));
    // Presence waits for the session.
    d.presence(Presence { cursor: Some((NodeId(1), 1.0, 2.0)), ..Presence::default() }, t0);
    say(&mut d, &hosting(), t0);
    assert!(matches!(last(&d), ClientMsg::Admin(Admin::Publish { name, .. }) if name == "Poster"));
    say(&mut d, &hosted(), t0);
    make_links(&mut d, t0);
    let events = inbox.drain();
    let [Event::Hosting(h), Event::Published(p), Event::Shared(Ok(Shared { edit, view: Some(view), comment: Some(comment), expires: None }))] =
        events.as_slice()
    else {
        panic!("{events:#?}")
    };
    assert_eq!(h.operator, "ops@example.com");
    assert_eq!((p.file.as_str(), p.owner.as_deref(), p.expires), (FILE, Some("owner-token"), Some(9)));
    assert_eq!((edit.id.as_str(), edit.code.as_deref(), view.code.as_deref()), ("e1", Some("ABCDEFGHJ"), Some("KLMNPQRST")));
    assert!(edit.link.contains("token=EditEditEditEditEditEd"));
    assert_eq!((comment.id.as_str(), comment.code.as_deref()), ("c1", Some("VWXYZ0123")));
    assert!(comment.link.contains("token=SaySaySaySaySaySaySayS"));
    // Then the file, with the owner's edit link.
    assert_eq!(d.sock.opened.len(), 5);
    d.opened(t0);
    let ClientMsg::Hello(hello) = last(&d) else { panic!("{:?}", last(&d)) };
    assert_eq!((hello.file.as_str(), hello.token.as_str()), (FILE, TOKEN));
    say(&mut d, &welcome(), t0);
    assert!(matches!(last(&d), ClientMsg::Presence(_)), "the presence that waited goes out with the welcome");
    assert!(matches!(inbox.drain().first(), Some(Event::Welcome { .. })));
    assert!(!d.done());
}

#[test]
fn publishing_with_the_key_joins_without_sharing() {
    let t0 = Instant::now();
    let (mut d, inbox) = publish(job(Some("k3y"), false), t0);
    d.opened(t0);
    assert!(matches!(last(&d), ClientMsg::Manage(m) if m.key == "k3y"));
    say(&mut d, &admin(AdminReply::Ready), t0);
    let published = AdminReply::Published { file: file(), edit: new_link("e0", Access::Edit, TOKEN), view: new_link("v0", Access::View, TOKEN) };
    say(&mut d, &admin(published), t0);
    let events = inbox.drain();
    assert!(matches!(events.as_slice(), [Event::Status(Status::Connecting), Event::Published(p)] if p.owner.is_none()), "{events:#?}");
    d.opened(t0);
    assert!(matches!(last(&d), ClientMsg::Hello(h) if h.token == TOKEN));
}

#[test]
fn a_failed_publish_says_why_and_joins_nothing() {
    let t0 = Instant::now();
    let refusals = [
        (ServerMsg::Refused { reason: "that message couldn't be read".into() }, "takes files only with its key (it is older than this app)"),
        (ServerMsg::Refused { reason: "this server takes files only with its key".into() }, "the server refused: this server takes files"),
        (admin(AdminReply::Ready), "something other than an answer"),
    ];
    for (m, why) in refusals {
        let (mut d, inbox) = publish(job(None, true), t0);
        d.opened(t0);
        say(&mut d, &m, t0);
        let events = inbox.drain();
        assert!(failure(&events).is_some_and(|r| r.starts_with("Couldn't publish to the server: ") && r.contains(why)), "{events:#?}");
        assert!(d.done() && d.sock.opened.len() == 1, "nothing more is tried");
    }
    // The upload's own answer fails, or the key is wrong.
    let (mut d, inbox) = publish(job(Some("bad"), false), t0);
    d.opened(t0);
    say(&mut d, &admin(AdminReply::Failed { reason: "the file is too large".into() }), t0);
    assert!(failure(&inbox.drain()).is_some_and(|r| r.contains("answered Failed")));
    let (mut d, inbox) = publish(job(Some("k"), false), t0);
    d.opened(t0);
    say(&mut d, &admin(AdminReply::Ready), t0);
    say(&mut d, &admin(AdminReply::Failed { reason: "the file is too large".into() }), t0);
    assert!(failure(&inbox.drain()).is_some_and(|r| r.ends_with("the file is too large")));
    // The server goes away, or never answers.
    let (mut d, inbox) = publish(job(None, false), t0);
    d.opened(t0);
    d.closed(1000, "busy", t0);
    assert!(failure(&inbox.drain()).is_some_and(|r| r.ends_with("the server closed the connection: busy")));
    let (mut d, inbox) = publish(job(None, false), t0);
    d.closed(1006, "", t0);
    assert!(failure(&inbox.drain()).is_some_and(|r| r.contains("no answer from 127.0.0.1:47910")));
    let (mut d, inbox) = publish(job(None, false), t0);
    d.opened(t0);
    d.text(t0);
    assert!(failure(&inbox.drain()).is_some_and(|r| r.ends_with("the server sent a text message")));
}

#[test]
fn a_publish_waits_for_the_server_then_gives_up() {
    let t0 = Instant::now();
    let (mut d, inbox) = publish(job(None, false), t0);
    // Until the connection opens, then as long as a large upload may take.
    assert_eq!(d.deadline(), Some(t0 + Duration::from_secs(5)));
    d.opened(t0);
    let wait = crate::limits::NetLimits::default().request_reply_timeout;
    assert_eq!(d.deadline(), Some(t0 + wait));
    d.tick(t0 + wait - Duration::from_secs(1));
    assert!(!d.done());
    d.tick(t0 + wait);
    assert!(failure(&inbox.drain()).is_some_and(|r| r.contains("no answer from the server")));
    assert!(d.done() && d.deadline().is_none());
    // One that never opens.
    let (mut d, inbox) = publish(job(None, false), t0);
    d.tick(t0 + Duration::from_secs(5));
    assert!(failure(&inbox.drain()).is_some_and(|r| r.contains("no answer from 127.0.0.1:47910")));
}

#[test]
fn leaving_while_publishing_stops_there() {
    let t0 = Instant::now();
    let (mut d, inbox) = publish(job(None, false), t0);
    d.opened(t0);
    inbox.drain();
    d.leave(t0);
    assert!(d.done() && d.sock.closes == 1);
    say(&mut d, &hosting(), t0);
    assert!(inbox.drain().is_empty(), "nothing more happens");
}

#[test]
fn sharing_that_fails_still_joins_the_file() {
    let t0 = Instant::now();
    let (mut d, inbox) = publish(job(None, true), t0);
    d.opened(t0);
    say(&mut d, &hosting(), t0);
    say(&mut d, &hosted(), t0);
    d.opened(t0);
    say(&mut d, &ServerMsg::Refused { reason: "wrong owner token".into() }, t0);
    let events = inbox.drain();
    assert!(matches!(events.last(), Some(Event::Shared(Err(e))) if e.contains("wrong owner token")), "{events:#?}");
    assert_eq!(d.sock.opened.len(), 3, "the file is joined anyway");
    // A server from before join codes (and comment links) shares the edit and view links without
    // codes.
    let (mut d, inbox) = publish(job(None, true), t0);
    d.opened(t0);
    say(&mut d, &hosting(), t0);
    say(&mut d, &hosted(), t0);
    d.opened(t0);
    say(&mut d, &hosting(), t0);
    say(&mut d, &admin(AdminReply::Link(new_link("e1", Access::Edit, TOKEN))), t0);
    say(&mut d, &admin(AdminReply::Link(new_link("v1", Access::View, TOKEN))), t0);
    for _ in ["the comment link", "the codes"] {
        d.opened(t0);
        say(&mut d, &hosting(), t0);
        d.closed(1000, "that message couldn't be read", t0);
    }
    let events = inbox.drain();
    assert!(
        matches!(events.last(), Some(Event::Shared(Ok(s))) if s.edit.code.is_none() && s.view.as_ref().is_some_and(|v| v.code.is_none()) && s.comment.is_none())
    );
}

/// Run background request `req` to its answer against `answers` (one per message the driver sends).
pub(crate) fn background(req: NetRequest, answers: &[ServerMsg]) -> (NetReply, Vec<ClientMsg>) {
    let t0 = Instant::now();
    let (mut d, inbox) = run(exchange::background(7, req).unwrap(), t0);
    let mut connections = 0;
    for m in answers {
        // Each exchange on a connection of its own: it opens, then the server answers.
        if d.sock.opened.len() > connections {
            connections = d.sock.opened.len();
            d.opened(t0);
        }
        say(&mut d, m, t0);
    }
    assert!(d.done(), "{:?}", d.sock.sent);
    let events = inbox.drain();
    let [Event::Net { job: 7, reply }] = events.as_slice() else { panic!("{events:#?}") };
    ((**reply).clone(), d.sock.sent.clone())
}

#[test]
fn background_requests_ask_about_hosting_and_sharing() {
    let req = |r| NetRequest::Hosting { server: SERVER.into(), file: FILE.into(), owner: "owner-token".into(), req: r };
    let (reply, sent) = background(req(None), &[hosting()]);
    assert!(matches!(reply, NetReply::Hosting(Ok((h, None))) if h.open));
    assert!(matches!(sent.as_slice(), [ClientMsg::OpenHosting(o)] if o.owner == "owner-token"));
    // A link it makes comes back whole.
    let create = Admin::CreateLink { file: FILE.into(), access: Access::View, label: String::new() };
    let (reply, _) = background(req(Some(create)), &[hosting(), admin(AdminReply::Link(new_link("v2", Access::View, TOKEN)))]);
    assert!(
        matches!(reply, NetReply::Hosting(Ok((_, Some(AdminReply::Link(l))))) if l.token.starts_with("figcraft://join?") && l.token.contains(TOKEN))
    );
    // Stopping a share revokes its links, with the key when the address carries it.
    let stop = NetRequest::Share {
        server: format!("{SERVER}?key=k3y"),
        file: FILE.into(),
        owner: String::new(),
        revoke: vec!["e1".into()],
        create: false,
        expires: None,
    };
    let (reply, sent) = background(stop, &[admin(AdminReply::Ready), admin(AdminReply::Done)]);
    assert!(matches!(reply, NetReply::Share(Ok(None))));
    assert!(matches!(sent.as_slice(), [ClientMsg::Manage(m), ClientMsg::Admin(Admin::Revoke { link, .. })] if m.key == "k3y" && link == "e1"));
    // Addresses that aren't one answer at once; what the browser doesn't send stays the engine's.
    let bad_hosting = NetRequest::Hosting { server: "nope".into(), file: String::new(), owner: String::new(), req: None };
    let bad_share =
        NetRequest::Share { server: "http://x".into(), file: FILE.into(), owner: String::new(), revoke: Vec::new(), create: true, expires: None };
    for bad in [bad_hosting, bad_share] {
        let Some(Next::Done(events, None)) = exchange::background(1, bad) else { panic!("not answered at once") };
        assert!(matches!(events.as_slice(), [Event::Net { reply, .. }] if matches!(**reply, NetReply::Hosting(Err(_)) | NetReply::Share(Err(_)))));
    }
}

/// Sharing with an expiry asks for links that stop opening then (and only then), and the links
/// come back with it; a server older than link expiry says it can't.
#[test]
fn sharing_with_an_expiry_asks_for_links_that_stop_opening() {
    let at = 1_900_000_000;
    let share = || NetRequest::Share {
        server: format!("{SERVER}?key=k3y"),
        file: FILE.into(),
        owner: String::new(),
        revoke: Vec::new(),
        create: true,
        expires: Some(at),
    };
    let ready = || admin(AdminReply::Ready);
    let made = |id: &str, access, token: &str| {
        let l = new_link(id, access, token);
        admin(AdminReply::LinkWithExpiry(NewLink { link: LinkInfo { expires: Some(at), ..l.link }, token: l.token }))
    };
    let code = |c: &str| admin(AdminReply::Code { code: c.into() });
    let answers = [
        ready(),
        made("e1", Access::Edit, "EditEditEditEditEditEd"),
        made("v1", Access::View, "SeeSeeSeeSeeSeeSeeSeeS"),
        ready(),
        made("c1", Access::Comment, "NoteNoteNoteNoteNoteNo"),
        ready(),
        code("K7M2QX9TD"),
        code("4FHJ8R2WN"),
        code("C0MM3NT00"),
    ];
    let (reply, sent) = background(share(), &answers);
    let NetReply::Share(Ok(Some(shared))) = reply else { panic!("{reply:?}") };
    assert_eq!(shared.expires, Some(at));
    let asked: Vec<(Access, u64)> = sent
        .iter()
        .filter_map(|m| if let ClientMsg::Admin(Admin::CreateExpiringLink { access, expires, .. }) = m { Some((*access, *expires)) } else { None })
        .collect();
    assert_eq!(asked, [(Access::Edit, at), (Access::View, at), (Access::Comment, at)]);
    assert!(!sent.iter().any(|m| matches!(m, ClientMsg::Admin(Admin::CreateLink { .. }))));
    // An older server can't read the request.
    let (reply, _) = background(share(), &[ready(), ServerMsg::Refused { reason: "that message couldn't be read".into() }]);
    assert!(matches!(&reply, NetReply::Share(Err(e)) if e.contains("can't make links that expire")), "{reply:?}");
}

#[test]
fn a_file_request_with_the_server_key_goes_as_its_operator() {
    let keyed = |server: &str, r| NetRequest::Hosting { server: format!("{server}?key=k3y"), file: String::new(), owner: String::new(), req: r };
    let (reply, sent) = background(keyed(SERVER, Some(Admin::Files)), &[admin(AdminReply::Ready), admin(AdminReply::Files(Vec::new()))]);
    assert!(matches!(reply, NetReply::Hosting(Ok((_, Some(AdminReply::Files(f))))) if f.is_empty()));
    assert!(matches!(sent.as_slice(), [ClientMsg::Manage(m), ClientMsg::Admin(Admin::Files)] if m.key == "k3y"));
    // Only asking about the hosting needs no key: it isn't sent.
    let (_, sent) = background(keyed(SERVER, None), &[hosting()]);
    assert!(matches!(sent.as_slice(), [ClientMsg::OpenHosting(_)]));
    // Never in the clear to another machine.
    let Some(Next::Done(events, None)) = exchange::background(1, keyed("ws://10.0.0.9:47910/", Some(Admin::Files))) else {
        panic!("not answered at once")
    };
    assert!(matches!(events.as_slice(), [Event::Net { reply, .. }] if matches!(&**reply, NetReply::Hosting(Err(e)) if e.contains("wss://"))));
}

pub(crate) fn library(r: LibraryReply) -> ServerMsg {
    ServerMsg::Library(Box::new(r))
}

fn directory(r: PluginReply) -> ServerMsg {
    ServerMsg::Plugins(Box::new(r))
}

fn link() -> String {
    format!("figcraft://join?host=127.0.0.1:47910&file={FILE}&token={TOKEN}")
}

/// The browser opens a team library, asks, and takes the answer; failures come back as answers.
#[test]
fn background_requests_ask_a_team_library() {
    let ready = library(LibraryReply::Ready { access: Access::View });
    let req = |req| NetRequest::Library { link: link(), req };
    let (reply, sent) = background(req(LibraryReq::Usage), &[ready.clone(), library(LibraryReply::Usage(Vec::new()))]);
    assert!(matches!(reply, NetReply::Library(Ok(LibraryReply::Usage(u))) if u.is_empty()));
    assert!(matches!(sent.as_slice(), [ClientMsg::OpenLibrary(o), ClientMsg::Library(LibraryReq::Usage)] if o.file == FILE && o.token == TOKEN));
    // A refusal, and a link that isn't one.
    let (reply, _) = background(req(LibraryReq::Usage), &[ServerMsg::Refused { reason: "that link was revoked".into() }]);
    assert!(matches!(reply, NetReply::Library(Err(e)) if e.contains("revoked")));
    let bad = NetRequest::Library { link: "nope".into(), req: LibraryReq::Usage };
    let Some(Next::Done(events, None)) = exchange::background(1, bad) else { panic!("not answered at once") };
    assert!(matches!(events.as_slice(), [Event::Net { reply, .. }] if matches!(**reply, NetReply::Library(Err(_)))));
    // Anything but the opening's answer first is no answer.
    let (reply, _) = background(req(LibraryReq::Usage), &[library(LibraryReply::Empty)]);
    assert!(matches!(reply, NetReply::Library(Err(e)) if e.contains("instead of opening the library")));
}

/// The browser asks a plugin directory, with the address's key when it has one.
#[test]
fn background_requests_ask_a_plugin_directory() {
    let ready = directory(PluginReply::Ready { publisher: true });
    let req = PluginReq::List { query: String::new() };
    let ask = NetRequest::Plugins { server: format!("{SERVER}?key=k3y"), req: req.clone() };
    let (reply, sent) = background(ask, &[ready, directory(PluginReply::List(Vec::new()))]);
    assert!(matches!(reply, NetReply::Plugins(Ok(PluginReply::List(entries))) if entries.is_empty()));
    assert!(matches!(sent.as_slice(), [ClientMsg::OpenPlugins(o), ClientMsg::Plugins(_)] if o.key == "k3y"));
    // A server from before directories can't read the opening.
    let older = NetRequest::Plugins { server: SERVER.into(), req };
    let (reply, _) = background(older, &[ServerMsg::Refused { reason: "that couldn't be read".into() }]);
    assert!(matches!(reply, NetReply::Plugins(Err(e)) if e.contains("has no plugin directory")));
    let bad = NetRequest::Plugins { server: "nope".into(), req: PluginReq::List { query: String::new() } };
    assert!(matches!(exchange::background(1, bad), Some(Next::Done(..))));
}

/// A plugin that reads the web is published only to a directory that lists its hosts: an older
/// server (which opens with `ready`) isn't sent it; a newer one's answers keep the hosts.
#[test]
fn a_plugin_that_reads_the_web_goes_only_to_a_directory_that_lists_hosts() {
    let publish = || NetRequest::Plugins { server: format!("{SERVER}?key=k3y"), req: PluginReq::PublishWithHosts { bundle: vec![1] } };
    let (reply, sent) = background(publish(), &[directory(PluginReply::Ready { publisher: true })]);
    assert!(matches!(reply, NetReply::Plugins(Ok(PluginReply::Failed { reason })) if reason == message::NO_PLUGIN_HOSTS));
    assert!(matches!(sent.as_slice(), [ClientMsg::OpenPlugins(o)] if message::reads_plugin_hosts(&o.client_version)), "nothing was sent");
    let entry = PluginEntry { id: "org.example.web".into(), hosts: vec!["api.example.org".into()], ..PluginEntry::default() };
    let answers = [directory(PluginReply::ReadyWithHosts { publisher: true }), directory(PluginReply::PublishedWithHosts(entry.clone()))];
    let (reply, sent) = background(publish(), &answers);
    assert!(matches!(reply, NetReply::Plugins(Ok(PluginReply::Published(e))) if e == entry));
    assert!(matches!(sent.as_slice(), [ClientMsg::OpenPlugins(_), ClientMsg::Plugins(PluginReq::PublishWithHosts { .. })]));
}

/// A plugin that enables team libraries is published only to a directory that lists them: a server
/// that lists hosts alone isn't sent it; a newer one's answers keep the libraries.
#[test]
fn a_plugin_that_enables_team_libraries_goes_only_to_a_directory_that_lists_them() {
    let publish = || NetRequest::Plugins { server: format!("{SERVER}?key=k3y"), req: PluginReq::PublishWithTeamLibraries { bundle: vec![1] } };
    for opening in [PluginReply::Ready { publisher: true }, PluginReply::ReadyWithHosts { publisher: true }] {
        let (reply, sent) = background(publish(), &[directory(opening)]);
        assert!(matches!(reply, NetReply::Plugins(Ok(PluginReply::Failed { reason })) if reason == message::NO_PLUGIN_TEAM_LIBRARIES));
        assert!(
            matches!(sent.as_slice(), [ClientMsg::OpenPlugins(o)] if message::plugin_reads(&o.client_version) >= message::PluginReads::TeamLibraries)
        );
    }
    let lib = figcraft_collab::address::TeamLibrary { server: "ws://127.0.0.1:7878/".into(), file: Some("f1".into()) };
    let entry = PluginEntry { id: "org.example.team".into(), team_libraries: vec![lib], ..PluginEntry::default() };
    let answers =
        [directory(PluginReply::ReadyWithTeamLibraries { publisher: true }), directory(PluginReply::PublishedWithTeamLibraries(entry.clone()))];
    let (reply, sent) = background(publish(), &answers);
    assert!(matches!(reply, NetReply::Plugins(Ok(PluginReply::Published(e))) if e == entry));
    assert!(matches!(sent.as_slice(), [ClientMsg::OpenPlugins(_), ClientMsg::Plugins(PluginReq::PublishWithTeamLibraries { .. })]));
}

/// A file's check of its team libraries runs its requests in order, each on a connection of its
/// own; only fetches come back, whatever a report's answer, and a bad link doesn't stop the rest.
#[test]
fn a_library_check_runs_in_order_and_answers_only_its_fetches() {
    let fetch = LibraryReq::Fetch { have: None, usage: None };
    let jobs = vec![
        ("nope".to_string(), fetch.clone()),
        (link(), fetch),
        (link(), LibraryReq::ReportDetached(Detached::default())),
        (link(), LibraryReq::ReportInserted(Detached::default())),
    ];
    let fetching = Arc::new(AtomicBool::new(true));
    let t0 = Instant::now();
    let (mut d, inbox) = run(exchange::libraries(jobs.into(), fetching.clone()), t0);
    let ready = library(LibraryReply::Ready { access: Access::View });
    d.opened(t0);
    say(&mut d, &ready, t0);
    say(&mut d, &library(LibraryReply::Empty), t0);
    d.opened(t0);
    say(&mut d, &ready, t0);
    // An older server refuses the report: the check goes on.
    say(&mut d, &library(LibraryReply::Failed { reason: "no".into() }), t0);
    d.opened(t0);
    say(&mut d, &ServerMsg::Refused { reason: "couldn't be read".into() }, t0);
    assert!(!fetching.load(Ordering::SeqCst), "the next check may start");
    let events = inbox.drain();
    let replies: Vec<_> = events.iter().filter_map(|e| if let Event::Library { reply, .. } = e { Some(reply) } else { None }).collect();
    assert_eq!(replies.len(), 2, "{events:#?}");
    assert!(replies[0].is_err());
    assert!(matches!(replies[1], Ok(LibraryReply::Empty)));
}

/// A check whose last request is a report hands the UI nothing at the end, yet wakes it once the
/// way is clear for the next check: a fetch a library notice queued behind it goes on that frame.
#[test]
fn a_library_check_ending_in_a_report_still_wakes_the_ui() {
    let wakes = Arc::new(AtomicUsize::new(0));
    let w = wakes.clone();
    let inbox = Inbox::new(Arc::new(move || {
        w.fetch_add(1, Ordering::SeqCst);
    }));
    let jobs = vec![(link(), LibraryReq::ReportDetached(Detached::default()))];
    let fetching = Arc::new(AtomicBool::new(true));
    let t0 = Instant::now();
    let mut d = Driver::asking(Script::default(), config(), exchange::libraries(jobs.into(), fetching.clone()), inbox.clone(), t0);
    d.opened(t0);
    say(&mut d, &library(LibraryReply::Ready { access: Access::View }), t0);
    let before = wakes.load(Ordering::SeqCst);
    say(&mut d, &library(LibraryReply::Noted), t0);
    assert!(!fetching.load(Ordering::SeqCst) && d.done());
    assert!(inbox.drain().is_empty(), "a report's answer isn't handed over");
    assert!(wakes.load(Ordering::SeqCst) > before, "the UI is woken once the check is over");
}

/// A fetch's answer reaches the UI as it comes, not at the end of the check: a report after it
/// whose server never answers holds the first library back no longer than its own connection.
#[test]
fn a_library_check_hands_each_fetch_over_as_it_comes() {
    let fetch = LibraryReq::Fetch { have: None, usage: None };
    let jobs = vec![(link(), fetch.clone()), (link(), LibraryReq::ReportDetached(Detached::default())), (link(), fetch)];
    let fetching = Arc::new(AtomicBool::new(true));
    let t0 = Instant::now();
    let (mut d, inbox) = run(exchange::libraries(jobs.into(), fetching.clone()), t0);
    let fetched = |events: &[Event]| events.iter().filter(|e| matches!(e, Event::Library { .. })).count();
    let ready = library(LibraryReply::Ready { access: Access::View });
    d.opened(t0);
    say(&mut d, &ready, t0);
    say(&mut d, &library(LibraryReply::Empty), t0);
    assert_eq!(fetched(&inbox.drain()), 1, "the first library is in while the report's server is asked");
    // The report's connection never opens: the check gives up on it and goes on, saying nothing.
    let t1 = t0 + Duration::from_secs(5);
    d.tick(t1);
    assert_eq!(fetched(&inbox.drain()), 0);
    assert!(fetching.load(Ordering::SeqCst), "the check is still running");
    d.opened(t1);
    say(&mut d, &ready, t1);
    say(&mut d, &library(LibraryReply::Empty), t1);
    assert_eq!(fetched(&inbox.drain()), 1);
    assert!(!fetching.load(Ordering::SeqCst) && d.done());
}

/// A team member's key, and an invitation's code.
const KEY: &str = "MemberKeyMemberKey0001";
const CODE: &str = "InviteCodeInviteCode01";

fn team_ready() -> ServerMsg {
    let me = MemberInfo { id: "m1".into(), name: "Ada".into(), access: Access::Edit, admin: true, joined: 1, online: true };
    ServerMsg::TeamReady(Box::new(TeamInfo { name: "Studio".into(), web: String::new(), me }))
}

/// The browser asks the team on a member connection with the key (never in the address), and an
/// invitation's code makes a member; a key the server refuses is its refusal.
#[test]
fn the_browser_asks_the_team_with_the_members_key_and_joins_it_with_a_code() {
    let ask = |req| NetRequest::Team { server: SERVER.into(), key: Secret(KEY.into()), req };
    let (reply, sent) = background(ask(Some(Admin::Members)), &[team_ready(), admin(AdminReply::Members(Vec::new()))]);
    assert!(matches!(&reply, NetReply::Team(Ok((info, Some(AdminReply::Members(m))))) if info.me.id == "m1" && m.is_empty()), "{reply:?}");
    assert!(matches!(sent.as_slice(), [ClientMsg::OpenTeam(o), ClientMsg::Admin(Admin::Members)] if o.key == KEY), "{sent:?}");

    let refused = ServerMsg::Refused { reason: "that key isn't a member's".into() };
    let (reply, _) = background(ask(Some(Admin::Members)), &[refused]);
    assert!(matches!(&reply, NetReply::Team(Err(e)) if e.contains("isn't a member's") && !e.contains(KEY)), "{reply:?}");

    let joined = Membership {
        key: KEY.into(),
        team: TeamInfo {
            name: "Studio".into(),
            web: String::new(),
            me: MemberInfo { id: "m2".into(), name: "Bo".into(), access: Access::View, admin: false, joined: 1, online: false },
        },
    };
    let redeem = NetRequest::Redeem { server: SERVER.into(), code: Secret(CODE.into()), name: "Bo".into() };
    let (reply, sent) = background(redeem, &[ServerMsg::Joined(Box::new(joined))]);
    assert!(matches!(&reply, NetReply::Redeem(Ok(m)) if m.key == KEY && m.team.me.id == "m2"), "{reply:?}");
    assert!(matches!(sent.as_slice(), [ClientMsg::Redeem(r)] if r.code == CODE && r.name == "Bo"), "{sent:?}");
}

/// A file put in the team from the browser goes up on a member connection (into a project when it
/// names one); then the browser joins it with the key, and the file's links are its team link (no
/// token).
#[test]
fn the_browser_puts_a_file_in_the_team_then_joins_it_with_the_key() {
    let t0 = Instant::now();
    let (mut d, inbox) = publish(Publish { member: Some(KEY.into()), ..job(None, false) }, t0);
    assert_eq!(d.sock.opened, vec![SERVER], "no key in the address");
    d.opened(t0);
    assert!(matches!(last(&d), ClientMsg::OpenTeam(o) if o.key == KEY));
    say(&mut d, &team_ready(), t0);
    assert!(matches!(last(&d), ClientMsg::Admin(Admin::Publish { name, .. }) if name == "Poster"));
    // A member's file has no share links: the server answers with the file alone.
    say(&mut d, &admin(AdminReply::Files(vec![file()])), t0);
    let events = inbox.drain();
    let Some(Event::Published(p)) = events.last() else { panic!("{events:#?}") };
    assert!(p.file == FILE && p.edit.contains("team=1") && !p.edit.contains(KEY) && p.view.is_empty() && p.owner.is_none(), "{p:?}");
    d.opened(t0);
    assert!(matches!(last(&d), ClientMsg::Hello(h) if h.token == KEY && h.file == FILE), "the join's hello carries the key");

    // Into one of the team's projects: the server is asked to put it there.
    let (mut d, _) = publish(Publish { member: Some(KEY.into()), project: Some("p1".into()), ..job(None, false) }, t0);
    d.opened(t0);
    say(&mut d, &team_ready(), t0);
    let into = matches!(last(&d), ClientMsg::Admin(Admin::PublishInto { name, project, .. }) if name == "Poster" && project.as_deref() == Some("p1"));
    assert!(into, "{:?}", last(&d));
}

/// A server that keeps sending pongs without answering doesn't keep a browser's team request
/// waiting: each answer is due within the reply timeout from when it was asked.
#[test]
fn a_pinging_server_doesnt_keep_a_team_request_waiting() {
    let t0 = Instant::now();
    let ask = NetRequest::Team { server: SERVER.into(), key: Secret(KEY.into()), req: Some(Admin::Members) };
    let (mut d, inbox) = run(exchange::background(7, ask).unwrap(), t0);
    d.opened(t0);
    let wait = crate::limits::NetLimits::default().request_reply_timeout;
    say(&mut d, &ServerMsg::Pong, t0 + wait - Duration::from_secs(1));
    d.tick(t0 + wait);
    assert!(d.done(), "given up at the reply timeout");
    let events = inbox.drain();
    assert!(matches!(events.as_slice(), [Event::Net { reply, .. }] if matches!(**reply, NetReply::Team(Err(_)))), "{events:#?}");
}
