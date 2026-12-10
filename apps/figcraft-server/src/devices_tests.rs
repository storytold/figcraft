//! One member on several devices against a real server: a `members.json` from before several
//! devices still opens.

use std::path::Path;

use figcraft_collab::message::{Admin, AdminReply};
use serde_json::json;

use crate::members_tests::{crew, open_team, request};
use crate::store::hash;
use crate::store::members::MEMBERS;
use crate::test_util::TempDir;

/// A `members.json` with `members` (as the server writes them, or wrote them before) and no
/// invitations.
fn seed(dir: &Path, members: serde_json::Value) {
    std::fs::write(dir.join(MEMBERS), json!({ "members": members, "invites": [] }).to_string()).unwrap();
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
