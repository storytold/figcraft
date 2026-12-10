//! Team members (`members`) against a real server: an invitation makes a member with a key of
//! their own, which opens a member connection (the team list with their access, the members,
//! publishing for those who may edit, inviting and changing members for admins) and joins the
//! team's files with their access and under their name. Changing or removing a member ends their
//! connections, library connections included, and takes back the invitations an admin made; a file
//! that leaves the team list (its sharing stops or expires) ends its members' sessions in it; the
//! last admin stays one unless the server key says otherwise; without a key the team list is
//! closed; the team survives a restart.

use std::net::SocketAddr;
use std::time::Duration;

use figcraft_collab::Client;
use figcraft_collab::message::{
    Access, Admin, AdminReply, ClientMsg, LibraryReply, Manage, MemberInfo, Membership, OpenHosting, OpenLibrary, OpenTeam, PROTOCOL, Redeem,
    ResolveTeam, ServerMsg, Signal, TeamInfo,
};
use figcraft_collab_net::hub::UNLISTED;
use figcraft_collab_net::{Endpoint, NetLimits, manage};

use crate::config::Config;
use crate::store::members::{ADMINS_ONLY, CHANGED, EDITORS_ONLY, LAST_ADMIN, LEFT, MEMBERS, MEMBERS_ONLY, NEEDS_KEY, NOT_MEMBER, REMOVED};
use crate::store::{Store, now, set_date};
use crate::team_tests::ask;
use crate::test_util::{Raw, TempDir, config, ip, key, snapshot};

/// A server whose team list is for its members.
pub(crate) fn crew(dir: &std::path::Path) -> Config {
    Config {
        members: true,
        team_files: "edit".into(),
        team_name: "Studio".into(),
        web_url: "https://figcraft.example.com/app/".into(),
        ..config(dir)
    }
}

/// One request with the server key (the operator).
pub(crate) fn operator(dir: &std::path::Path, addr: SocketAddr, req: Admin) -> AdminReply {
    let mut replies = manage::request(&Endpoint::plain(addr.to_string()), &key(dir), vec![req], &NetLimits::default(), Duration::from_secs(10));
    replies.as_mut().map(|r| r.remove(0)).unwrap()
}

/// A new invitation's code.
fn invitation(dir: &std::path::Path, addr: SocketAddr, access: Access, admin: bool, max_uses: u32, expires: Option<u64>) -> String {
    match operator(dir, addr, Admin::Invite { access, admin, label: "Test".into(), max_uses, expires }) {
        AdminReply::Invited(i) => i.code,
        other => panic!("not invited: {other:?}"),
    }
}

/// Join the team with `code` as `name`.
pub(crate) fn redeem(addr: SocketAddr, code: &str, name: &str) -> Result<Membership, String> {
    let mut raw = Raw::connect(addr);
    raw.send(&ClientMsg::Redeem(Redeem { protocol: PROTOCOL, client_version: "test".into(), code: code.into(), name: name.into() }));
    match raw.next() {
        ServerMsg::Joined(m) => Ok(*m),
        ServerMsg::Refused { reason } => Err(reason),
        other => panic!("answered {other:?}"),
    }
}

/// A member joined with a fresh invitation: their key and who they are.
pub(crate) fn member(dir: &std::path::Path, addr: SocketAddr, name: &str, access: Access, admin: bool) -> (String, MemberInfo) {
    let m = redeem(addr, &invitation(dir, addr, access, admin, 1, None), name).unwrap();
    (m.key, m.team.me)
}

/// A member connection opened with `key`, and the team it says.
pub(crate) fn open_team(addr: SocketAddr, key: &str) -> Result<(Raw, TeamInfo), String> {
    let mut raw = Raw::connect(addr);
    raw.send(&ClientMsg::OpenTeam(OpenTeam { protocol: PROTOCOL, client_version: figcraft_collab::message::client_version(), key: key.into() }));
    match raw.next() {
        ServerMsg::TeamReady(t) => Ok((raw, *t)),
        ServerMsg::Refused { reason } => Err(reason),
        other => panic!("answered {other:?}"),
    }
}

/// One request on a member connection.
pub(crate) fn request(raw: &mut Raw, req: Admin) -> AdminReply {
    raw.send(&ClientMsg::Admin(req));
    match raw.next() {
        ServerMsg::Admin(r) => *r,
        other => panic!("answered {other:?}"),
    }
}

pub(crate) fn failed(reply: &AdminReply, why: &str) -> bool {
    matches!(reply, AdminReply::Failed { reason } if reason.contains(why))
}

/// A new file of the team, published on member connection `raw`: its id.
pub(crate) fn publish(raw: &mut Raw, name: &str) -> String {
    match request(raw, Admin::Publish { name: name.into(), snapshot: snapshot(name) }) {
        AdminReply::Files(files) if files.len() == 1 => files[0].id.clone(),
        other => panic!("not published: {other:?}"),
    }
}

/// Read until a message `f` takes (anything before it is skipped).
fn until<T>(raw: &mut Raw, f: impl Fn(ServerMsg) -> Option<T>) -> T {
    loop {
        if let Some(t) = f(raw.next()) {
            return t;
        }
    }
}

/// The reason a connection was refused with, skipping what came before it.
pub(crate) fn refusal(raw: &mut Raw) -> String {
    until(raw, |m| if let ServerMsg::Refused { reason } = m { Some(reason) } else { None })
}

/// A hello into `file` with `token` as `name`: the access it was welcomed with and the name the
/// file shows for it.
pub(crate) fn hello(addr: SocketAddr, file: &str, token: &str, name: &str) -> Result<(Raw, Access, String), String> {
    let mut raw = Raw::connect(addr);
    raw.send(&Client::hello(file, token, name, "#112233"));
    let (access, id) = until(&mut raw, |m| match m {
        ServerMsg::Welcome { access, client_id, .. } => Some(Ok((access, client_id))),
        ServerMsg::Refused { reason } => Some(Err(reason)),
        _ => None,
    })?;
    let shown = until(&mut raw, |m| if let ServerMsg::PeerJoined(p) = m { (p.client_id == id).then_some(p.name) } else { None });
    Ok((raw, access, shown))
}

#[test]
fn members_need_a_private_server_with_a_team_list() {
    let dir = TempDir::new("members-check");
    assert!(crew(dir.path()).check().is_ok());
    for bad in [
        Config { members: true, ..config(dir.path()) },
        Config { open_publish: true, ..crew(dir.path()) },
        Config { team_name: "x".repeat(65), ..crew(dir.path()) },
    ] {
        assert!(bad.check().is_err(), "refused: {bad:?}");
    }
    assert!(Config { team_files: "view".into(), ..crew(dir.path()) }.check().is_ok(), "any access of the list");
}

#[test]
fn an_invitation_makes_a_member_whose_key_opens_the_team_and_its_list() {
    let dir = TempDir::new("members-join");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let joined = redeem(addr, &invitation(dir.path(), addr, Access::Edit, true, 1, None), "  Ada  ").unwrap();
    let (name, web) = (joined.team.name.clone(), joined.team.web.clone());
    assert_eq!((name.as_str(), web.as_str()), ("Studio", "https://figcraft.example.com/app/"));
    assert_eq!((joined.team.me.name.as_str(), joined.team.me.access, joined.team.me.admin), ("Ada", Access::Edit, true));
    // Her key opens a member connection, which says who she is.
    let (mut ada, team) = open_team(addr, &joined.key).unwrap();
    assert_eq!((team.me.id.as_str(), team.me.online), (joined.team.me.id.as_str(), true));
    // She puts a file in the team: on the list at once, with no share links, kept as hers.
    let file = publish(&mut ada, "Homepage");
    let files = |raw: &mut Raw| match request(raw, Admin::Team) {
        AdminReply::Team { files, .. } => files.into_iter().map(|f| (f.file.id, f.access)).collect::<Vec<_>>(),
        other => panic!("not a team list: {other:?}"),
    };
    assert_eq!(files(&mut ada), vec![(file.clone(), Access::Edit)]);
    let on_disk = |name: &str| std::fs::read_to_string(dir.path().join("files").join(&file).join(name)).unwrap();
    assert_eq!(on_disk("links.json").trim(), "[]", "members join with their keys");
    assert!(on_disk("meta.json").contains(&team.me.id), "its owner is the member who published it");
    // A viewer sees the same list with their own access, and who is in the team.
    let (bob_key, _) = member(dir.path(), addr, "Bob", Access::View, false);
    let (mut bob, _) = open_team(addr, &bob_key).unwrap();
    assert_eq!(files(&mut bob), vec![(file, Access::View)]);
    let AdminReply::Members(people) = request(&mut bob, Admin::Members) else { panic!("no members") };
    let seen: Vec<(&str, bool, bool)> = people.iter().map(|m| (m.name.as_str(), m.admin, m.online)).collect();
    assert_eq!(seen, vec![("Ada", true, true), ("Bob", false, true)], "admins first, both connected");
    // A key that isn't a member's opens nothing.
    assert_eq!(open_team(addr, "AAAAAAAAAAAAAAAAAAAAAA").err().as_deref(), Some(NOT_MEMBER));
}

#[test]
fn a_hello_with_a_members_key_joins_with_their_access_and_name() {
    let dir = TempDir::new("members-hello");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (mut ada, _) = open_team(addr, &ada_key).unwrap();
    let file = publish(&mut ada, "Homepage");
    let (bob_key, _) = member(dir.path(), addr, "Bob", Access::Comment, false);
    // Whatever name the hello gives, the file shows the member's, with the member's access.
    let (mut in_file, access, shown) = hello(addr, &file, &ada_key, "Someone else").unwrap();
    assert_eq!((access, shown.as_str()), (Access::Edit, "Ada"));
    let (mut bob, access, shown) = hello(addr, &file, &bob_key, "Mallory").unwrap();
    assert_eq!((access, shown.as_str()), (Access::Comment, "Bob"));
    // A rename of their own is dropped: Ada hears of no new name for Bob before her answer.
    bob.send(&ClientMsg::Signal(Signal::name("Mallory")));
    bob.send(&ClientMsg::Ping);
    until(&mut bob, |m| matches!(m, ServerMsg::Pong).then_some(()));
    in_file.send(&ClientMsg::Ping);
    let renamed = until(&mut in_file, |m| match m {
        ServerMsg::PeerJoined(p) if p.name == "Mallory" => Some(true),
        ServerMsg::Pong => Some(false),
        _ => None,
    });
    assert!(!renamed, "a member's rename reached the others");
    // A key opens only files on the team list.
    let mut c = Raw::connect(addr);
    let unlisted = match operator(dir.path(), addr, Admin::Publish { name: "Private".into(), snapshot: snapshot("Private") }) {
        AdminReply::Published { file, .. } => file.id,
        other => panic!("not published: {other:?}"),
    };
    c.send(&Client::hello(&unlisted, &ada_key, "Ada", "#112233"));
    assert!(refusal(&mut c).contains("isn't on the team list"));
}

#[test]
fn wrong_used_up_and_expired_invitations_are_refused() {
    let dir = TempDir::new("members-codes");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let once = invitation(dir.path(), addr, Access::Edit, false, 1, None);
    assert!(redeem(addr, &once, "Ada").is_ok());
    assert!(redeem(addr, &once, "Bob").is_err_and(|e| e.contains("used up")));
    let soon = now() + 3600;
    let expiring = invitation(dir.path(), addr, Access::View, false, 0, Some(soon));
    set_date(dir.path(), soon);
    assert!(redeem(addr, &expiring, "Cy").is_err_and(|e| e.contains("expired")));
    assert!(redeem(addr, "AAAAAAAAAAAAAAAAAAAAAA", "Di").is_err_and(|e| e.contains("isn't valid")));
    // A name must be one: nothing is made for an empty one.
    let open = invitation(dir.path(), addr, Access::View, false, 0, None);
    assert!(redeem(addr, &open, " \u{202e} ").is_err_and(|e| e.contains("name")));
    // A revoked invitation joins nobody, and the ones that still work are listed without codes.
    let AdminReply::Invites(list) = operator(dir.path(), addr, Admin::Invites) else { panic!("no invites") };
    assert_eq!(list.len(), 1, "only the open-ended one still works: {list:?}");
    assert!(list[0].code.is_empty());
    assert_eq!(operator(dir.path(), addr, Admin::RevokeInvite { id: list[0].id.clone() }), AdminReply::Done);
    assert!(redeem(addr, &open, "Eve").is_err_and(|e| e.contains("isn't valid")));
    let AdminReply::Members(people) = operator(dir.path(), addr, Admin::Members) else { panic!("no members") };
    assert_eq!(people.len(), 1, "only Ada joined: {people:?}");
}

#[test]
fn wrong_invitation_codes_lock_an_address_out_as_wrong_join_codes_do() {
    let dir = TempDir::new("members-lockout");
    let mut store = Store::open(dir.path(), crew(dir.path()).store()).unwrap();
    let t = std::time::Instant::now();
    store.frozen = Some(t);
    let code = match store
        .team_request(
            ip("127.0.0.1"),
            None,
            Admin::Invite { access: Access::Edit, admin: false, label: String::new(), max_uses: 0, expires: None },
            &|_| None,
            &|_| false,
        )
        .reply
    {
        AdminReply::Invited(i) => i.code,
        other => panic!("not invited: {other:?}"),
    };
    let (attacker, neighbour) = (ip("203.0.113.7"), ip("198.51.100.9"));
    for _ in 0..crate::abuse::WRONG_CODES {
        assert!(store.redeem(attacker, "AAAAAAAAAAAAAAAAAAAAAA", "X").is_err());
    }
    // Long after the rate of tries recovered, the address is still locked out: the right code too.
    store.frozen = Some(t + Duration::from_secs(120));
    assert!(store.redeem(attacker, &code, "X").is_err_and(|e| e.contains("Too many wrong codes")));
    assert!(store.redeem(neighbour, &code, "Ada").is_ok(), "other addresses aren't held back");
}

#[test]
fn only_admins_invite_and_change_members_and_only_editors_publish() {
    let dir = TempDir::new("members-rights");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (_, ada) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (bob_key, bob_info) = member(dir.path(), addr, "Bob", Access::View, false);
    let (mut bob, _) = open_team(addr, &bob_key).unwrap();
    let invite = Admin::Invite { access: Access::Edit, admin: true, label: String::new(), max_uses: 1, expires: None };
    for req in [
        invite,
        Admin::Invites,
        Admin::SetMember { id: bob_info.id.clone(), access: Access::Edit, admin: true },
        Admin::RemoveMember { id: ada.id.clone() },
        Admin::RenameMember { id: ada.id.clone(), name: "Nobody".into() },
    ] {
        let what = format!("{req:?}");
        assert!(failed(&request(&mut bob, req), ADMINS_ONLY), "{what}");
    }
    assert!(failed(&request(&mut bob, Admin::Publish { name: "Mine".into(), snapshot: snapshot("Mine") }), EDITORS_ONLY));
    assert!(failed(&request(&mut bob, Admin::Files), NEEDS_KEY));
    // About themself, any member may: a new name everyone sees.
    assert_eq!(request(&mut bob, Admin::RenameMember { id: bob_info.id.clone(), name: "Robert".into() }), AdminReply::Done);
    let AdminReply::Members(people) = request(&mut bob, Admin::Members) else { panic!("no members") };
    assert!(people.iter().any(|m| m.id == bob_info.id && m.name == "Robert"));
}

#[test]
fn changing_or_removing_a_member_ends_their_connections() {
    let dir = TempDir::new("members-end");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (mut ada, _) = open_team(addr, &ada_key).unwrap();
    let file = publish(&mut ada, "Homepage");
    let (bob_key, bob) = member(dir.path(), addr, "Bob", Access::Edit, false);
    // Bob is in the file and on his member connection; Cy joined too.
    let (mut in_file, ..) = hello(addr, &file, &bob_key, "Bob").unwrap();
    let (mut team, _) = open_team(addr, &bob_key).unwrap();
    let AdminReply::Invited(cy_invite) =
        operator(dir.path(), addr, Admin::Invite { access: Access::View, admin: false, label: "Cy".into(), max_uses: 2, expires: None })
    else {
        panic!("not invited")
    };
    let cy = redeem(addr, &cy_invite.code, "Cy").unwrap();
    let (mut cy_team, _) = open_team(addr, &cy.key).unwrap();
    // Revoking the invitation Cy came with (it still works) ends nothing: nobody else joins with it.
    assert_eq!(request(&mut ada, Admin::RevokeInvite { id: cy_invite.id.clone() }), AdminReply::Done);
    assert!(matches!(request(&mut cy_team, Admin::Members), AdminReply::Members(_)), "still connected");
    assert!(redeem(addr, &cy_invite.code, "Dee").is_err(), "revoked");
    // Ada changes Bob to view: both his connections end, and he joins again as a viewer.
    assert_eq!(request(&mut ada, Admin::SetMember { id: bob.id.clone(), access: Access::View, admin: false }), AdminReply::Done);
    assert_eq!(refusal(&mut in_file), CHANGED);
    assert_eq!(refusal(&mut team), CHANGED);
    let (mut in_file, access, _) = hello(addr, &file, &bob_key, "Bob").unwrap();
    assert_eq!(access, Access::View);
    let (mut team, _) = open_team(addr, &bob_key).unwrap();
    // Removed, his connections end and his key opens nothing.
    assert_eq!(request(&mut ada, Admin::RemoveMember { id: bob.id.clone() }), AdminReply::Done);
    assert_eq!(refusal(&mut in_file), REMOVED);
    assert_eq!(refusal(&mut team), REMOVED);
    assert_eq!(open_team(addr, &bob_key).err().as_deref(), Some(NOT_MEMBER));
    assert!(hello(addr, &file, &bob_key, "Bob").is_err_and(|e| e.contains("isn't valid")));
    // Leaving is removing yourself.
    assert_eq!(request(&mut cy_team, Admin::RemoveMember { id: cy.team.me.id.clone() }), AdminReply::Done);
    assert_eq!(refusal(&mut cy_team), LEFT);
}

#[test]
fn the_last_admin_stays_one() {
    let dir = TempDir::new("members-admin");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, ada) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (_, bob) = member(dir.path(), addr, "Bob", Access::Edit, false);
    let (mut team, _) = open_team(addr, &ada_key).unwrap();
    assert!(failed(&request(&mut team, Admin::SetMember { id: ada.id.clone(), access: Access::Edit, admin: false }), LAST_ADMIN));
    assert!(failed(&request(&mut team, Admin::RemoveMember { id: ada.id.clone() }), LAST_ADMIN));
    // With another admin, she may stop being one.
    assert_eq!(request(&mut team, Admin::SetMember { id: bob.id.clone(), access: Access::Edit, admin: true }), AdminReply::Done);
    assert_eq!(request(&mut team, Admin::SetMember { id: ada.id.clone(), access: Access::Edit, admin: false }), AdminReply::Done);
    let admins = || match operator(dir.path(), addr, Admin::Members) {
        AdminReply::Members(people) => people.into_iter().filter(|m| m.admin).map(|m| m.name).collect::<Vec<_>>(),
        other => panic!("no members: {other:?}"),
    };
    assert_eq!(admins(), ["Bob"]);
    // The server key always manages the team: it may demote or remove the last admin.
    assert_eq!(operator(dir.path(), addr, Admin::SetMember { id: bob.id.clone(), access: Access::Edit, admin: false }), AdminReply::Done);
    assert!(admins().is_empty());
}

#[test]
fn a_removed_or_demoted_admin_loses_the_invitations_they_made() {
    let dir = TempDir::new("members-invites-back");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let open = invitation(dir.path(), addr, Access::Edit, true, 0, None);
    let (_boss, _) = member(dir.path(), addr, "Boss", Access::Edit, true);
    let stash = |key: &str| {
        let (mut team, _) = open_team(addr, key).unwrap();
        match request(&mut team, Admin::Invite { access: Access::Edit, admin: true, label: String::new(), max_uses: 0, expires: None }) {
            AdminReply::Invited(i) => i.code,
            other => panic!("not invited: {other:?}"),
        }
    };
    // Mallory, an admin, keeps an invitation for later, then is removed: it no longer joins.
    let mallory = redeem(addr, &open, "Mallory").unwrap();
    let kept = stash(&mallory.key);
    assert_eq!(operator(dir.path(), addr, Admin::RemoveMember { id: mallory.team.me.id.clone() }), AdminReply::Done);
    assert!(redeem(addr, &kept, "Mallory").is_err_and(|e| e.contains("isn't valid")));
    // Demoted, the same.
    let (eve_key, eve) = member(dir.path(), addr, "Eve", Access::Edit, true);
    let kept = stash(&eve_key);
    assert_eq!(operator(dir.path(), addr, Admin::SetMember { id: eve.id.clone(), access: Access::Edit, admin: false }), AdminReply::Done);
    assert!(redeem(addr, &kept, "Eve again").is_err_and(|e| e.contains("isn't valid")));
    // The invitation Mallory joined with is the operator's: it works until it is revoked.
    assert!(redeem(addr, &open, "Mallory").is_ok());
}

#[test]
fn a_library_connection_opened_with_a_members_key_ends_with_them() {
    let dir = TempDir::new("members-library");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (bob_key, bob) = member(dir.path(), addr, "Bob", Access::Edit, false);
    let (mut team, _) = open_team(addr, &bob_key).unwrap();
    let file = publish(&mut team, "Library");
    let library = || {
        let mut raw = Raw::connect(addr);
        raw.send(&ClientMsg::OpenLibrary(OpenLibrary {
            protocol: PROTOCOL,
            file: file.clone(),
            token: bob_key.clone(),
            client_version: figcraft_collab::message::client_version(),
        }));
        match raw.next() {
            ServerMsg::Library(r) => match *r {
                LibraryReply::Ready { access } => (raw, access),
                other => panic!("answered {other:?}"),
            },
            other => panic!("answered {other:?}"),
        }
    };
    let (mut lib, access) = library();
    assert_eq!(access, Access::Edit);
    assert_eq!(operator(dir.path(), addr, Admin::SetMember { id: bob.id.clone(), access: Access::View, admin: false }), AdminReply::Done);
    assert_eq!(refusal(&mut lib), CHANGED);
    let (mut lib, access) = library();
    assert_eq!(access, Access::View, "opened again with the access he has now");
    assert_eq!(operator(dir.path(), addr, Admin::RemoveMember { id: bob.id.clone() }), AdminReply::Done);
    assert_eq!(refusal(&mut lib), REMOVED);
}

#[test]
fn a_member_in_a_file_that_leaves_the_team_list_is_disconnected() {
    let dir = TempDir::new("members-unlisted");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (bob_key, _) = member(dir.path(), addr, "Bob", Access::Edit, false);
    // The operator shares a file of their own with a join code: it is on the team list.
    let (file, edit, view) = match operator(dir.path(), addr, Admin::Publish { name: "Shared".into(), snapshot: snapshot("Shared") }) {
        AdminReply::Published { file, edit, view } => (file.id, edit, view),
        other => panic!("not published: {other:?}"),
    };
    assert!(matches!(operator(dir.path(), addr, Admin::Code { file: file.clone(), token: view.token.clone() }), AdminReply::Code { .. }));
    let (mut inside, ..) = hello(addr, &file, &bob_key, "Bob").unwrap();
    let mut lib = Raw::connect(addr);
    let version = figcraft_collab::message::client_version();
    lib.send(&ClientMsg::OpenLibrary(OpenLibrary { protocol: PROTOCOL, file: file.clone(), token: bob_key.clone(), client_version: version }));
    assert!(matches!(lib.next(), ServerMsg::Library(_)));
    // Someone with the file's own edit link is in it too.
    let (mut guest, ..) = hello(addr, &file, &edit.token, "Cy").unwrap();
    // Sharing stops: the file leaves the list, and Bob's key no longer keeps him in it.
    assert_eq!(operator(dir.path(), addr, Admin::Revoke { file: file.clone(), link: view.link.id.clone() }), AdminReply::Done);
    assert!(refusal(&mut inside).contains("left the team list"));
    assert!(refusal(&mut lib).contains("left the team list"));
    assert!(hello(addr, &file, &bob_key, "Bob").is_err());
    // The link holder stays.
    guest.send(&ClientMsg::Ping);
    until(&mut guest, |m| match m {
        ServerMsg::Pong => Some(()),
        ServerMsg::Refused { reason } => panic!("the link holder was disconnected: {reason}"),
        _ => None,
    });
}

#[test]
fn a_member_in_a_file_whose_sharing_expires_is_disconnected() {
    let dir = TempDir::new("members-expired");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (bob_key, _) = member(dir.path(), addr, "Bob", Access::Edit, false);
    // The operator shares a file of their own with a join code on a link that expires: it is on
    // the team list until then.
    let file = match operator(dir.path(), addr, Admin::Publish { name: "Shared".into(), snapshot: snapshot("Shared") }) {
        AdminReply::Published { file, .. } => file.id,
        other => panic!("not published: {other:?}"),
    };
    let soon = now() + 3600;
    let AdminReply::Link(shared) = operator(dir.path(), addr, Admin::create_link(&file, Access::View, String::new(), Some(soon))) else {
        panic!("no link")
    };
    assert!(matches!(operator(dir.path(), addr, Admin::Code { file: file.clone(), token: shared.token }), AdminReply::Code { .. }));
    let (mut inside, ..) = hello(addr, &file, &bob_key, "Bob").unwrap();
    let mut lib = Raw::connect(addr);
    let version = figcraft_collab::message::client_version();
    lib.send(&ClientMsg::OpenLibrary(OpenLibrary { protocol: PROTOCOL, file: file.clone(), token: bob_key.clone(), client_version: version }));
    assert!(matches!(lib.next(), ServerMsg::Library(_)));
    // The link expires while Bob is in the file: the file leaves the list, as when sharing stops,
    // and his key no longer keeps him in it or on its library. (Anything the server hears lets it
    // see the time has come; the clock is held for the test, so nothing else would.)
    set_date(dir.path(), soon);
    inside.send(&ClientMsg::Ping);
    assert_eq!(refusal(&mut inside), UNLISTED);
    assert_eq!(refusal(&mut lib), UNLISTED);
    assert!(hello(addr, &file, &bob_key, "Bob").is_err());
}

/// A file whose last listing link expired is shared again with a join code on another link: the
/// members who were in it are still disconnected, as the expiry came first.
#[test]
fn a_member_stays_disconnected_when_the_file_is_shared_again_after_its_link_expired() {
    let dir = TempDir::new("members-relisted");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (bob_key, _) = member(dir.path(), addr, "Bob", Access::Edit, false);
    let file = match operator(dir.path(), addr, Admin::Publish { name: "Shared".into(), snapshot: snapshot("Shared") }) {
        AdminReply::Published { file, .. } => file.id,
        other => panic!("not published: {other:?}"),
    };
    let soon = now() + 3600;
    let AdminReply::Link(expiring) = operator(dir.path(), addr, Admin::create_link(&file, Access::View, String::new(), Some(soon))) else {
        panic!("no link")
    };
    let AdminReply::Link(other) = operator(dir.path(), addr, Admin::create_link(&file, Access::View, String::new(), None)) else { panic!("no link") };
    assert!(matches!(operator(dir.path(), addr, Admin::Code { file: file.clone(), token: expiring.token }), AdminReply::Code { .. }));
    let (mut inside, ..) = hello(addr, &file, &bob_key, "Bob").unwrap();
    // The operator's connection is open before the link expires, so the code is its next message.
    let mut op = Raw::connect(addr);
    op.send(&ClientMsg::Manage(Manage { protocol: PROTOCOL, key: key(dir.path()), client_version: figcraft_collab::message::client_version() }));
    assert!(matches!(op.next(), ServerMsg::Admin(r) if *r == AdminReply::Ready));
    // Everything sent to Bob so far is read: his ping is answered.
    inside.send(&ClientMsg::Ping);
    until(&mut inside, |m| matches!(m, ServerMsg::Pong).then_some(()));
    set_date(dir.path(), soon);
    assert!(matches!(request(&mut op, Admin::Code { file: file.clone(), token: other.token }), AdminReply::Code { .. }));
    inside.send(&ClientMsg::Ping);
    assert_eq!(inside.next(), ServerMsg::Refused { reason: UNLISTED.into() });
}

#[test]
fn member_names_are_unique_in_the_team() {
    let dir = TempDir::new("members-names");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, ada) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let code = invitation(dir.path(), addr, Access::Edit, false, 0, None);
    assert!(redeem(addr, &code, " ada ").is_err_and(|e| e.contains("already")));
    let bob = redeem(addr, &code, "Bob").unwrap().team.me;
    let (mut team, _) = open_team(addr, &ada_key).unwrap();
    assert!(failed(&request(&mut team, Admin::RenameMember { id: bob.id.clone(), name: "ADA".into() }), "already"));
    assert_eq!(request(&mut team, Admin::RenameMember { id: ada.id.clone(), name: "ADA".into() }), AdminReply::Done, "her own name, cased anew");
}

#[test]
fn too_many_wrong_codes_from_everyone_pause_invitations() {
    let dir = TempDir::new("members-paused");
    let mut store = Store::open(dir.path(), crew(dir.path()).store()).unwrap();
    store.frozen = Some(std::time::Instant::now());
    let invite = Admin::Invite { access: Access::Edit, admin: false, label: String::new(), max_uses: 0, expires: None };
    let AdminReply::Invited(i) = store.team_request(ip("127.0.0.1"), None, invite, &|_| None, &|_| false).reply else { panic!("not invited") };
    // Many addresses, one wrong code each: none is locked out, but everyone's budget runs out.
    for n in 0..crate::abuse::WRONG_CODES_PER_HOUR as u32 {
        let from = std::net::IpAddr::from(std::net::Ipv4Addr::from(0x0a00_0000 + n));
        assert!(store.redeem(from, "AAAAAAAAAAAAAAAAAAAAAA", "X").is_err());
    }
    assert!(store.redeem(ip("198.51.100.9"), &i.code, "Ada").is_err_and(|e| e.contains("paused")));
}

#[test]
fn without_a_members_key_the_team_list_is_closed() {
    let dir = TempDir::new("members-closed");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (mut ada, _) = open_team(addr, &ada_key).unwrap();
    let file = publish(&mut ada, "Homepage");
    let mut raw = Raw::connect(addr);
    raw.send(&ClientMsg::ResolveTeam(ResolveTeam { protocol: PROTOCOL, client_version: "test".into(), file: file.clone() }));
    assert_eq!(refusal(&mut raw), MEMBERS_ONLY);
    assert!(failed(&ask(addr, Admin::Team), MEMBERS_ONLY));
    assert!(failed(&ask(addr, Admin::Publish { name: "Mine".into(), snapshot: snapshot("Mine") }), MEMBERS_ONLY));
    // A server open to the public was refused; this one takes no files without a key either.
    let mut raw = Raw::connect(addr);
    raw.send(&ClientMsg::OpenHosting(OpenHosting { protocol: PROTOCOL, client_version: "test".into(), file: String::new(), owner: String::new() }));
    assert!(matches!(raw.next(), ServerMsg::Hosting(h) if !h.open));
    // The server key still sees every file on the list.
    assert!(matches!(operator(dir.path(), addr, Admin::Team), AdminReply::Team { files, .. } if files.len() == 1));
}

#[test]
fn the_team_survives_a_restart() {
    let dir = TempDir::new("members-restart");
    let (ada_key, file) = {
        let server = crate::start(&crew(dir.path())).unwrap();
        let addr = server.addr();
        let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
        let (mut ada, _) = open_team(addr, &ada_key).unwrap();
        (ada_key, publish(&mut ada, "Homepage"))
    };
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (mut ada, team) = open_team(addr, &ada_key).unwrap();
    assert_eq!((team.me.name.as_str(), team.me.admin), ("Ada", true));
    assert!(matches!(request(&mut ada, Admin::Team), AdminReply::Team { files, .. } if files.iter().any(|f| f.file.id == file)));
    // Only hashes are kept: no key in the data directory.
    let kept = std::fs::read_to_string(dir.path().join(MEMBERS)).unwrap();
    assert!(!kept.contains(&ada_key) && kept.contains(&crate::store::hash(&ada_key)));
    // Turned off, the keys open nothing (and the team is still there when it is turned on again).
    drop(server);
    let off = crate::start(&Config { members: false, ..crew(dir.path()) }).unwrap();
    assert!(open_team(off.addr(), &ada_key).is_err_and(|e| e.contains("no team members")));
}

/// A `members.json` that isn't JSON, or that misses one of its lists (an incomplete one would read
/// as a team nobody joined): each counts as damaged.
#[test]
fn a_damaged_member_list_is_reported_and_never_written_over() {
    let damaged: [&[u8]; 4] = [b"{ not json", b"{}", br#"{"members": []}"#, br#"{"invites": []}"#];
    for kept in damaged {
        let what = String::from_utf8_lossy(kept);
        let dir = TempDir::new("members-damaged");
        std::fs::write(dir.path().join(MEMBERS), kept).unwrap();
        let mut store = Store::open(dir.path(), crew(dir.path()).store()).unwrap();
        assert!(store.problems().iter().any(|p| p.contains(MEMBERS)), "{what}");
        let invite = Admin::Invite { access: Access::Edit, admin: true, label: String::new(), max_uses: 1, expires: None };
        assert!(failed(&store.team_request(ip("127.0.0.1"), None, invite, &|_| None, &|_| false).reply, "can't be read"), "{what}");
        assert!(store.redeem(ip("127.0.0.1"), "AAAAAAAAAAAAAAAAAAAAAA", "Ada").is_err(), "{what}");
        assert_eq!(std::fs::read(dir.path().join(MEMBERS)).unwrap(), kept, "{what}");
    }
}
