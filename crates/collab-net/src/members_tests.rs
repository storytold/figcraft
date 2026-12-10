//! A team member's requests over loopback, against a scripted team server (the real server's
//! admission is tested with the server): the desktop link asks the team on a member connection
//! with the key, waiting or in the background; an invitation's code makes a member; a key or code
//! the server refuses is its refusal, never echoed; and a file put in the team goes up on a member
//! connection (into a project when it names one), then is joined with a hello whose token is the
//! key.

use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use figcraft_collab::message::{self, Access, Admin, AdminReply, ClientMsg, FileInfo, MemberInfo, Membership, ServerMsg, TeamInfo};
use figcraft_collab::{Limits, Outgoing, Server};
use figcraft_doc::Document;
use figcraft_engine::live::{Event, LiveLink, NetReply, NetRequest, PublishOptions, Secret};
use tungstenite::{Bytes, Message};

use crate::NetLink;

const KEY: &str = "MemberKeyMemberKey0001";
const CODE: &str = "InviteCodeInviteCode01";
const FILE: &str = "0123456789abcdef";
const WAIT: Duration = Duration::from_secs(10);

fn me() -> MemberInfo {
    MemberInfo { id: "m1".into(), name: "Ada".into(), access: Access::Edit, admin: false, joined: 1, online: true }
}

fn team() -> TeamInfo {
    TeamInfo { name: "Studio".into(), web: String::new(), me: me() }
}

fn doc() -> Document {
    let mut d = Document::new("Poster");
    d.repair();
    d
}

/// What the scripted server was sent: each connection's first message, the project of each file
/// put in the team (`None`: in none), and every hello's token.
#[derive(Default)]
struct Seen {
    opened: Vec<ClientMsg>,
    put_in: Vec<Option<String>>,
    hello_tokens: Vec<String>,
}

/// A team server on loopback that knows member [`KEY`] and invitation [`CODE`], keeps a file put
/// in the team, and welcomes hellos into it: its address.
fn team_server(seen: Arc<Mutex<Seen>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { return };
            let seen = seen.clone();
            std::thread::spawn(move || {
                let Ok(mut ws) = tungstenite::accept(stream) else { return };
                let send = |ws: &mut tungstenite::WebSocket<_>, m: &ServerMsg| ws.send(Message::Binary(Bytes::from(message::encode(m).unwrap())));
                let read = |ws: &mut tungstenite::WebSocket<std::net::TcpStream>| loop {
                    match ws.read() {
                        Ok(Message::Binary(b)) => return message::decode::<ClientMsg>(&b, usize::MAX).ok(),
                        Ok(Message::Close(_)) | Err(_) => return None,
                        Ok(_) => {}
                    }
                };
                let Some(first) = read(&mut ws) else { return };
                seen.lock().unwrap().opened.push(first.clone());
                match first {
                    ClientMsg::OpenTeam(o) if o.key == KEY => {
                        let _ = send(&mut ws, &ServerMsg::TeamReady(Box::new(team())));
                        while let Some(ClientMsg::Admin(req)) = read(&mut ws) {
                            let reply = match req.clone() {
                                Admin::Members => AdminReply::Members(vec![me()]),
                                // A member's file has no share links: the file alone.
                                Admin::Publish { name, .. } | Admin::PublishInto { name, .. } => {
                                    let project = if let Admin::PublishInto { project, .. } = &req { project.clone() } else { None };
                                    seen.lock().unwrap().put_in.push(project);
                                    AdminReply::Files(vec![FileInfo { id: FILE.into(), name, created: 1, updated: 1, seq: 0, bytes: 1, people: 0 }])
                                }
                                _ => AdminReply::Failed { reason: "team admins only".into() },
                            };
                            let _ = send(&mut ws, &ServerMsg::Admin(Box::new(reply)));
                        }
                    }
                    ClientMsg::Redeem(r) if r.code == CODE => {
                        let _ = send(&mut ws, &ServerMsg::Joined(Box::new(Membership { key: KEY.into(), team: team() })));
                        let _ = ws.close(None);
                    }
                    ClientMsg::Hello(h) => {
                        seen.lock().unwrap().hello_tokens.push(h.token.clone());
                        let mut server = Server::new(doc(), KEY, Limits::default());
                        let Ok((_, outs)) = server.join(h) else { return };
                        for o in outs {
                            if let Outgoing::To(_, m) = o {
                                let _ = send(&mut ws, &m);
                            }
                        }
                        while read(&mut ws).is_some() {}
                    }
                    ClientMsg::OpenTeam(_) => {
                        let _ = send(&mut ws, &ServerMsg::Refused { reason: "that key isn't a member's".into() });
                    }
                    _ => {
                        let _ = send(&mut ws, &ServerMsg::Refused { reason: "that invitation doesn't work".into() });
                    }
                }
            });
        }
    });
    format!("ws://{addr}/")
}

fn link() -> NetLink {
    NetLink::new(Arc::new(|| {}))
}

/// The events `link` hands out until `f` holds for them.
fn poll_until(link: &mut NetLink, what: &str, f: impl Fn(&[(u64, Event)]) -> bool) -> Vec<(u64, Event)> {
    let start = Instant::now();
    let mut events = Vec::new();
    loop {
        events.extend(link.poll());
        if f(&events) {
            return events;
        }
        assert!(start.elapsed() < WAIT, "timed out waiting for {what}: {events:#?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_member_asks_the_team_with_their_key_and_an_invitation_makes_a_member() {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let server = team_server(seen.clone());
    let mut link = link();
    let (info, reply) = link.team(&server, KEY, Some(Admin::Members)).unwrap();
    assert_eq!(info.me.id, "m1");
    assert!(matches!(reply, Some(AdminReply::Members(m)) if m.len() == 1));
    assert!(matches!(seen.lock().unwrap().opened.last(), Some(ClientMsg::OpenTeam(o)) if o.key == KEY), "the key in the opening, not the address");

    let joined = link.redeem(&server, CODE, "Ada").unwrap();
    assert_eq!((joined.key.as_str(), joined.team.me.id.as_str()), (KEY, "m1"));

    let e = link.team(&server, "WrongKeyWrongKeyWrong1", None).unwrap_err();
    assert!(e.contains("isn't a member's") && !e.contains("WrongKey"), "{e}");
    let e = link.redeem(&server, "WrongCodeWrongCode0001", "Ada").unwrap_err();
    assert!(e.contains("doesn't work") && !e.contains("WrongCode"), "{e}");

    // In the background, as the window sends it.
    assert!(link.background(9, NetRequest::Team { server: server.clone(), key: Secret(KEY.into()), req: Some(Admin::Members) }));
    let events = poll_until(&mut link, "the answer", |e| e.iter().any(|(_, e)| matches!(e, Event::Net { .. })));
    assert!(events.iter().any(|(_, e)| matches!(e, Event::Net { job: 9, reply } if matches!(**reply, NetReply::Team(Ok(_))))), "{events:#?}");
}

/// Put a new file in the team on `server` as session `session`, into `project`: the events until
/// the welcome.
fn put_in_team(link: &mut NetLink, session: u64, server: &str, project: Option<&str>) -> Vec<(u64, Event)> {
    let opts = PublishOptions {
        server: server.to_string(),
        key: None,
        name: "Poster".into(),
        me: "Ada".into(),
        doc: Arc::new(doc()),
        share: false,
        expires: None,
        member: Some(Secret(KEY.into())),
        project: project.map(String::from),
    };
    link.publish(session, opts).unwrap();
    poll_until(link, "the welcome", |e| e.iter().any(|(s, e)| *s == session && matches!(e, Event::Welcome { .. })))
}

#[test]
fn a_member_puts_a_file_in_the_team_then_joins_it_with_their_key() {
    let seen = Arc::new(Mutex::new(Seen::default()));
    let server = team_server(seen.clone());
    let mut link = link();
    let events = put_in_team(&mut link, 1, &server, None);
    let published = events.iter().find_map(|(_, e)| if let Event::Published(p) = e { Some(p.clone()) } else { None }).unwrap();
    assert_eq!(published.file, FILE);
    assert!(published.edit.contains("team=1") && !published.edit.contains(KEY) && published.owner.is_none(), "{published:?}");
    {
        let seen = seen.lock().unwrap();
        assert!(matches!(seen.opened.first(), Some(ClientMsg::OpenTeam(o)) if o.key == KEY), "uploaded on a member connection");
        assert_eq!(seen.hello_tokens, [KEY], "joined with the key");
    }
    link.leave(1);

    // Straight into one of the team's projects.
    put_in_team(&mut link, 2, &server, Some("p1"));
    assert_eq!(seen.lock().unwrap().put_in, [None, Some("p1".to_string())], "the first in no project, the second in p1");
    link.leave(2);
}

/// A member taken out of the team, or one who left, stops trying to get back into a file they were
/// in, as does one whose file became private to someone else; one whose access changed joins again
/// (and gets the new access).
#[test]
fn a_removed_member_stops_and_a_changed_one_joins_again() {
    use crate::join::{GuestConfig, Next, Outcome, after};
    let cfg = GuestConfig::new(crate::invite::Invite::new("127.0.0.1:9", FILE, KEY), "Ada".into());
    let inbox = crate::inbox::Inbox::new(Arc::new(|| {}));
    for why in [
        "you were removed from the team",
        "you left the team",
        "that key isn't a team member's (you may have been removed from the team)",
        "this file isn't on the team list now (it may have been removed, or its sharing stopped)",
        "This file left the team list, so your key no longer opens it. Your copy stays open",
        "this file was made private",
    ] {
        let next = after(Outcome::Refused(why.into()), &cfg, true, &mut 0, &inbox);
        assert!(matches!(next, Next::Stop(Some(_))), "{why}: tried again");
    }
    let next = after(Outcome::Refused("your access changed: join again".into()), &cfg, true, &mut 0, &inbox);
    assert!(matches!(next, Next::Reconnect(_)), "a changed member joins again");
}

/// The link a member joins a file with (the engine makes it) reads as an invite whose token is the
/// key, with the certificate pin of a server whose links name one.
#[test]
fn a_members_link_is_an_invite_with_the_key_and_the_servers_pin() {
    let pin = "PinPinPinPinPinPinPinPinPinPinPinPinPinPin0";
    let (server, _) =
        figcraft_engine::team::parse_invite(&format!("figcraft://team?server=wss://team.example:443/&cert={pin}&invite={KEY}")).unwrap();
    let invite = crate::invite::Invite::parse(&figcraft_engine::team::member_link(&server, FILE, KEY)).unwrap();
    assert_eq!((invite.file.as_str(), invite.token.as_str()), (FILE, KEY));
    assert!(invite.server.secure && invite.server.cert.is_some(), "the pin is kept: {:?}", invite.server);
    let plain = crate::invite::Invite::parse(&figcraft_engine::team::member_link("wss://team.example/", FILE, KEY)).unwrap();
    assert_eq!(plain.server.cert, None);
    // A team link names no token: the server is asked, or the member's key used.
    assert!(
        crate::invite::Invite::parse_join(&figcraft_engine::team::team_link(&server, FILE))
            .is_ok_and(|(i, l)| i.server.cert.is_some() && l.is_some())
    );
}
