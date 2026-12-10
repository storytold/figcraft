//! One member on several devices (`Admin::LinkDevice`) against a real server: a link to one more
//! device gives its member one more key, under their name and with their access, and works once;
//! only the server key makes one for someone else (an admin's from before no longer works); a
//! member has one at most, a member's own works at most a month, and they leave the invitations
//! room; removing the member ends every device and the links made for them; a member has at most
//! `MAX_DEVICES` keys; a `members.json` from before several devices still opens.

use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;

use figcraft_collab::message::{Access, Admin, AdminReply, InviteInfo, MAX_DEVICES, MAX_INVITES};
use serde_json::json;

use crate::members_tests::{crew, failed, hello, member, open_team, operator, publish, redeem, refusal, request};
use crate::store::members::{GONE, MAX_DEVICE_LINK_DAYS, MEMBERS, NAME_THE_MEMBER, NOT_MEMBER, OTHERS_DEVICE, REMOVED, WRONG_INVITE};
use crate::store::{Store, hash, now, set_date};
use crate::test_util::{Raw, TempDir};

/// A new link to one more device, asked for on member connection `raw`.
fn device_link(raw: &mut Raw, member: Option<&str>, expires: Option<u64>) -> InviteInfo {
    match request(raw, Admin::LinkDevice { member: member.map(str::to_string), expires }) {
        AdminReply::Invited(i) => i,
        other => panic!("no device link: {other:?}"),
    }
}

/// A new link to one more device of member `id`, made with the server key.
fn operator_link(dir: &Path, addr: std::net::SocketAddr, id: &str) -> InviteInfo {
    match operator(dir, addr, Admin::LinkDevice { member: Some(id.to_string()), expires: None }) {
        AdminReply::Invited(i) => i,
        other => panic!("no device link: {other:?}"),
    }
}

/// The open invitations, as an admin's connection `raw` lists them.
fn invites(raw: &mut Raw) -> Vec<InviteInfo> {
    match request(raw, Admin::Invites) {
        AdminReply::Invites(list) => list,
        other => panic!("no invitations: {other:?}"),
    }
}

/// A `members.json` with `members` (as the server writes them, or wrote them before) and no
/// invitations.
fn seed(dir: &Path, members: serde_json::Value) {
    std::fs::write(dir.join(MEMBERS), json!({ "members": members, "invites": [] }).to_string()).unwrap();
}

#[test]
fn a_device_link_gives_the_member_one_more_key_with_their_name_and_access() {
    let dir = TempDir::new("devices-link");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (mut ada, _) = open_team(addr, &ada_key).unwrap();
    let file = publish(&mut ada, "Homepage");
    let (bob_key, bob) = member(dir.path(), addr, "Bob", Access::Comment, false);
    let (mut team, _) = open_team(addr, &bob_key).unwrap();
    // Bob asks for a link for his other computer: it is for one use, and it ends.
    let link = device_link(&mut team, None, None);
    assert!(link.max_uses == 1 && link.expires.is_some_and(|at| at > now()), "{link:?}");
    // Joining with it needs no name: it is Bob, with his access.
    let joined = redeem(addr, &link.code, "").unwrap();
    assert_ne!(joined.key, bob_key, "a key of the new device's own");
    let me = &joined.team.me;
    assert_eq!((me.id.as_str(), me.name.as_str(), me.access, me.admin), (bob.id.as_str(), "Bob", Access::Comment, false));
    // Both keys open the team's files as Bob, and the team has no one new.
    for key in [&bob_key, &joined.key] {
        let (_, access, shown) = hello(addr, &file, key, "Someone").unwrap();
        assert_eq!((access, shown.as_str()), (Access::Comment, "Bob"));
    }
    let AdminReply::Members(people) = request(&mut ada, Admin::Members) else { panic!("no members") };
    assert_eq!(people.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Ada", "Bob"]);
    // Admins see the links that still work, with whose they are; a used one is gone.
    assert!(invites(&mut ada).is_empty(), "used once, it no longer works");
    let pending = operator_link(dir.path(), addr, &bob.id);
    let listed = invites(&mut ada);
    assert_eq!(
        listed.iter().map(|i| (i.id.as_str(), i.label.as_str(), i.access)).collect::<Vec<_>>(),
        [(pending.id.as_str(), "Another device for Bob", Access::Comment)]
    );
}

/// A device link signs whoever opens it in as its member: an admin who could make one for someone
/// else would hold a key that acts as them, unseen, and outlives the admin's own removal.
#[test]
fn only_the_server_key_makes_a_device_link_for_someone_else() {
    let dir = TempDir::new("devices-rights");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (eve_key, eve_me) = member(dir.path(), addr, "Eve", Access::Edit, true);
    let (cy_key, cy) = member(dir.path(), addr, "Cy", Access::Edit, true);
    let (bob_key, bob) = member(dir.path(), addr, "Bob", Access::Edit, false);
    let (mut eve, _) = open_team(addr, &eve_key).unwrap();
    let (mut cy_team, _) = open_team(addr, &cy_key).unwrap();
    let (mut team, _) = open_team(addr, &bob_key).unwrap();
    let secret = publish(&mut cy_team, "Cy's secret");
    assert_eq!(request(&mut cy_team, Admin::SetPrivate { file: secret.clone(), member: Some(cy.id.clone()) }), AdminReply::Done);
    let ask = |raw: &mut Raw, whose: Option<&str>| request(raw, Admin::LinkDevice { member: whose.map(str::to_string), expires: None });
    // Eve, an admin, gets no link for Cy (another admin) or Bob; Bob none for Cy.
    assert!(failed(&ask(&mut eve, Some(&cy.id)), OTHERS_DEVICE), "Eve can't become Cy on a device");
    assert!(failed(&ask(&mut eve, Some(&bob.id)), OTHERS_DEVICE));
    assert!(failed(&ask(&mut team, Some(&cy.id)), OTHERS_DEVICE), "Bob can't become Cy on a device");
    assert!(invites(&mut eve).is_empty(), "no link was made");
    // Removed, Eve keeps nothing that opens the team or Cy's private file.
    assert_eq!(request(&mut cy_team, Admin::RemoveMember { id: eve_me.id }), AdminReply::Done);
    assert!(open_team(addr, &eve_key).is_err());
    assert!(hello(addr, &secret, &eve_key, "Eve").is_err());
    // Each member makes one for themself, named or not.
    assert!(matches!(ask(&mut team, Some(&bob.id)), AdminReply::Invited(_)), "naming himself");
    assert!(matches!(ask(&mut cy_team, None), AdminReply::Invited(_)));
    // The server key names the member: it is nobody itself.
    let by_operator = |whose: Option<&str>| operator(dir.path(), addr, Admin::LinkDevice { member: whose.map(str::to_string), expires: None });
    assert!(failed(&by_operator(None), NAME_THE_MEMBER));
    assert!(failed(&by_operator(Some("000000000000")), "no member"));
    let AdminReply::Invited(link) = by_operator(Some(&cy.id)) else { panic!("no device link") };
    assert_eq!(redeem(addr, &link.code, "").unwrap().team.me.id, cy.id);
}

/// A link to one more device an admin made for someone else on a server from before the rule above
/// no longer works; the member's own and the server key's still do.
#[test]
fn a_device_link_an_admin_made_for_someone_else_no_longer_works() {
    let dir = TempDir::new("devices-old-links");
    let member = |id: &str, name: &str, admin: bool, key: &str| json!({ "id": id, "name": name, "access": "edit", "admin": admin, "joined": 1, "keys": [hash(key)], "via": "operator" });
    let link = |id: &str, code: &str, by: &str| {
        json!({ "id": id, "code_sha256": hash(code), "access": "edit", "admin": true, "label": "Another device for Cy", "uses": 0,
            "max_uses": 1, "expires": now() + 86_400, "created": 1, "by": by, "for_member": "0c0c0c0c0c0c" })
    };
    let (eves, cys, operators) = ("EveMadeThisCode00000001", "CyMadeThisCode000000001", "OperatorMadeCode0000001");
    let roster = json!({
        "members": [member("0e0e0e0e0e0e", "Eve", true, "EvesKeyEvesKey00000001"), member("0c0c0c0c0c0c", "Cy", true, "CysKeyCysKey0000000001")],
        "invites": [link("0a0000000001", eves, "0e0e0e0e0e0e"), link("0a0000000002", cys, "0c0c0c0c0c0c"), link("0a0000000003", operators, "operator")],
    });
    std::fs::write(dir.path().join(MEMBERS), roster.to_string()).unwrap();
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (mut cy, _) = open_team(addr, "CysKeyCysKey0000000001").unwrap();
    assert_eq!(invites(&mut cy).iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), ["0a0000000002", "0a0000000003"]);
    assert_eq!(redeem(addr, eves, "").err().as_deref(), Some(WRONG_INVITE));
    for code in [cys, operators] {
        assert_eq!(redeem(addr, code, "").unwrap().team.me.id, "0c0c0c0c0c0c");
    }
}

#[test]
fn removing_the_member_ends_every_device_and_the_links_made_for_them() {
    let dir = TempDir::new("devices-removed");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (mut ada, _) = open_team(addr, &ada_key).unwrap();
    let file = publish(&mut ada, "Homepage");
    let (bob_key, bob) = member(dir.path(), addr, "Bob", Access::Edit, false);
    let (mut team, _) = open_team(addr, &bob_key).unwrap();
    let laptop = redeem(addr, &device_link(&mut team, None, None).code, "").unwrap().key;
    // A link the server key made for him is still waiting.
    let waiting = operator_link(dir.path(), addr, &bob.id);
    let (mut in_file, ..) = hello(addr, &file, &laptop, "Bob").unwrap();
    // Removed, Bob's connections on both devices end, and neither key opens anything.
    assert_eq!(request(&mut ada, Admin::RemoveMember { id: bob.id.clone() }), AdminReply::Done);
    assert_eq!(refusal(&mut team), REMOVED);
    assert_eq!(refusal(&mut in_file), REMOVED);
    for key in [&bob_key, &laptop] {
        assert_eq!(open_team(addr, key).err().as_deref(), Some(NOT_MEMBER));
        assert!(hello(addr, &file, key, "Bob").is_err());
    }
    // The link for him leaves the list and says why it no longer works.
    assert!(invites(&mut ada).is_empty());
    assert_eq!(redeem(addr, &waiting.code, "").err().as_deref(), Some(GONE));
}

/// A member's links to more devices: one at most, a new one taking the place of the one before; a
/// member's own works at most a month; and they leave room for the invitations, so a member who
/// only views can't fill the team's invitations with links that never end and stop the admins
/// inviting anyone.
#[test]
fn a_member_has_one_device_link_at_most_and_it_ends_within_a_month() {
    let dir = TempDir::new("devices-one-link");
    let mut store = Store::open(dir.path(), crew(dir.path()).store()).unwrap();
    // Each request from an address of its own, so no address's budget is what stops it.
    let mut next_ip = 0u32;
    let mut ask = |store: &mut Store, by: Option<&str>, req: Admin| {
        next_ip += 1;
        store.team_request(IpAddr::from(Ipv4Addr::from(0x0a00_0000 + next_ip)), by, req, &|_| None, &|_| false).reply
    };
    let code = |reply: AdminReply| match reply {
        AdminReply::Invited(i) => i.code,
        other => panic!("not invited: {other:?}"),
    };
    let invite = |access, admin| Admin::Invite { access, admin, label: String::new(), max_uses: 1, expires: None };
    let at = IpAddr::from(Ipv4Addr::LOCALHOST);
    let (admin, view) = (code(ask(&mut store, None, invite(Access::Edit, true))), code(ask(&mut store, None, invite(Access::View, false))));
    let ada = store.redeem(at, &admin, "Ada").unwrap().team.me.id;
    let viewer = store.redeem(at, &view, "Viewer").unwrap().team.me.id;
    // Never ending, or ending later than a month from now, is refused for a member's own.
    let month = now() + MAX_DEVICE_LINK_DAYS * 86_400;
    for too_late in [u64::MAX, month + 86_400] {
        let reply = ask(&mut store, Some(&viewer), Admin::LinkDevice { member: None, expires: Some(too_late) });
        assert!(failed(&reply, &format!("at most {MAX_DEVICE_LINK_DAYS} days")), "{reply:?}");
    }
    // Asked for again and again (by an app whose clock is a minute ahead, for a month), one link
    // waits: the latest, and the ones before no longer work.
    let mut links = Vec::new();
    for _ in 0..MAX_INVITES + 5 {
        links.push(code(ask(&mut store, Some(&viewer), Admin::LinkDevice { member: None, expires: Some(month + 60) })));
    }
    let AdminReply::Invites(waiting) = ask(&mut store, Some(&ada), Admin::Invites) else { panic!("no invitations") };
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    // The admins still invite as many people as ever, and links to more devices come on top.
    for _ in 0..MAX_INVITES {
        code(ask(&mut store, Some(&ada), invite(Access::Edit, false)));
    }
    assert!(failed(&ask(&mut store, Some(&ada), invite(Access::Edit, false)), &format!("at most {MAX_INVITES}")));
    code(ask(&mut store, Some(&ada), Admin::LinkDevice { member: None, expires: None }));
    // The server key's link for the viewer takes the place of theirs too, and may work longer.
    let longer = Admin::LinkDevice { member: Some(viewer.clone()), expires: Some(month + 30 * 86_400) };
    let operators = code(ask(&mut store, None, longer));
    let latest = links.last().cloned().unwrap_or_default();
    assert_eq!(store.redeem(at, &latest, "").err().as_deref(), Some(WRONG_INVITE));
    assert_eq!(store.redeem(at, &operators, "").map(|m| m.team.me.id).ok(), Some(viewer));
}

#[test]
fn expired_and_used_device_links_are_refused() {
    let dir = TempDir::new("devices-dead");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (mut ada, _) = open_team(addr, &ada_key).unwrap();
    let once = device_link(&mut ada, None, None);
    assert!(redeem(addr, &once.code, "").is_ok());
    assert!(redeem(addr, &once.code, "").is_err_and(|e| e.contains("used up")));
    assert!(failed(&request(&mut ada, Admin::LinkDevice { member: None, expires: Some(now() - 60) }), "in the past"));
    let soon = now() + 3600;
    let expiring = device_link(&mut ada, None, Some(soon));
    set_date(dir.path(), soon);
    assert!(redeem(addr, &expiring.code, "").is_err_and(|e| e.contains("expired")));
    // Unless told, a link works for a week.
    set_date(dir.path(), now());
    let week = device_link(&mut ada, None, None);
    set_date(dir.path(), now() + 8 * 86_400);
    assert!(redeem(addr, &week.code, "").is_err_and(|e| e.contains("expired")));
}

#[test]
fn a_member_uses_the_team_on_at_most_ten_devices() {
    let dir = TempDir::new("devices-cap");
    // Ada already has every device but one, and two links waiting (from a server that let a member
    // have more than one).
    let keys: Vec<String> = (1..MAX_DEVICES).map(|n| format!("AdaDeviceKey{n:010}")).collect();
    let ada = json!({ "id": "0a0a0a0a0a0a", "name": "Ada", "access": "edit", "admin": false, "joined": 1,
        "keys": keys.iter().map(|k| hash(k)).collect::<Vec<_>>(), "via": "operator" });
    let (last, one_too_many) = ("AdaLastDeviceCode000001", "AdaOneTooManyCode000001");
    let link = |id: &str, code: &str| {
        json!({ "id": id, "code_sha256": hash(code), "access": "edit", "admin": false, "label": "Another device for Ada", "uses": 0,
            "max_uses": 1, "created": 1, "by": "operator", "for_member": "0a0a0a0a0a0a" })
    };
    let roster = json!({ "members": [ada], "invites": [link("0b0000000001", last), link("0b0000000002", one_too_many)] });
    std::fs::write(dir.path().join(MEMBERS), roster.to_string()).unwrap();
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let tenth = redeem(addr, last, "").unwrap().key;
    let refused = redeem(addr, one_too_many, "").unwrap_err();
    assert!(refused.contains(&format!("{MAX_DEVICES} devices")), "{refused}");
    // Every key still opens the team, and no more links are made for her.
    let (mut team, _) = open_team(addr, &tenth).unwrap();
    assert!(open_team(addr, &keys[0]).is_ok());
    assert!(failed(&request(&mut team, Admin::LinkDevice { member: None, expires: None }), "you already use the team"));
    let by_operator = operator(dir.path(), addr, Admin::LinkDevice { member: Some("0a0a0a0a0a0a".into()), expires: None });
    assert!(failed(&by_operator, "Ada already uses the team"), "{by_operator:?}");
}

#[test]
fn a_member_list_from_before_several_devices_still_opens() {
    let dir = TempDir::new("devices-old-file");
    let old_key = "OldMembersKey000000001";
    let ada = json!({ "id": "0b0b0b0b0b0b", "name": "Ada", "access": "edit", "admin": true, "joined": 1,
        "key_sha256": hash(old_key), "via": "0c0c0c0c0c0c" });
    seed(dir.path(), json!([ada]));
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (mut team, info) = open_team(addr, old_key).unwrap();
    assert_eq!((info.me.id.as_str(), info.me.name.as_str(), info.me.admin), ("0b0b0b0b0b0b", "Ada", true));
    // The next change writes the new form, which keeps her key.
    assert_eq!(request(&mut team, Admin::RenameMember { id: info.me.id.clone(), name: "Ada L.".into() }), AdminReply::Done);
    let kept = std::fs::read_to_string(dir.path().join(MEMBERS)).unwrap();
    assert!(!kept.contains("key_sha256") && kept.contains(&hash(old_key)), "{kept}");
    drop(server);
    let server = crate::start(&crew(dir.path())).unwrap();
    assert!(open_team(server.addr(), old_key).is_ok_and(|(_, t)| t.me.name == "Ada L."));
}
