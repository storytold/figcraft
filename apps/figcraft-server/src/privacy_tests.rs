//! Private and archived team files (`privacy`) against a real server: a private file is listed and
//! opened only by its member (and the server key), and to everyone else answered as a file that
//! isn't the team's; making a file private ends the other members' connections into it, not its
//! member's or a share link holder's; who may make a file private, give it back and archive it;
//! archiving ends nothing; a removed member's private files become the team's, archived (at the
//! next start when the removal couldn't give them back); it all survives a restart, a removed file
//! drops out, a damaged `team-files.json` opens nothing to members and is never written over;
//! without members, private files are refused and kept off the open team list; the command line.

use std::collections::BTreeMap;
use std::net::SocketAddr;

use figcraft_collab::message::{Access, Admin, AdminReply, ClientMsg, LibraryReply, OpenLibrary, PROTOCOL, ProjectFile, ServerMsg};
use figcraft_collab_net::hub::{Backend, MADE_PRIVATE};
use serde_json::json;

use crate::cli::{self, Cli, Command};
use crate::config::Config;
use crate::members_tests::{crew, failed, hello, member, open_team, operator, publish, refusal, request};
use crate::store::Store;
use crate::store::members::{ADMINS_ONLY, EDITORS_ONLY, MEMBERS, MEMBERS_ONLY, NOT_TEAM_FILE};
use crate::store::privacy::{NO_PRIVACY, NOT_PUBLISHER, TEAM_FILES};
use crate::store::team::{NOT_LISTED, NOT_SHARED};
use crate::team_tests::{ask, listed, team_link};
use crate::test_util::{Raw, TempDir, config, ip, snapshot};

/// The team list with its marks as the member on `raw` sees it: each file's private member and
/// whether it is archived, by id.
fn marks(raw: &mut Raw) -> BTreeMap<String, (Option<String>, bool)> {
    match request(raw, Admin::TeamProjects) {
        AdminReply::TeamProjects { files, .. } => files.into_iter().map(|f: ProjectFile| (f.team.file.id, (f.private_to, f.archived))).collect(),
        other => panic!("no team list: {other:?}"),
    }
}

/// The ids on the older team list (`Team`) the member on `raw` gets.
fn team_ids(raw: &mut Raw) -> Vec<String> {
    match request(raw, Admin::Team) {
        AdminReply::Team { files, .. } => files.into_iter().map(|f| f.file.id).collect(),
        other => panic!("no team list: {other:?}"),
    }
}

fn private(raw: &mut Raw, file: &str, member: Option<&str>) -> AdminReply {
    request(raw, Admin::SetPrivate { file: file.into(), member: member.map(str::to_string) })
}

fn archive(raw: &mut Raw, file: &str, archived: bool) -> AdminReply {
    request(raw, Admin::SetArchived { file: file.into(), archived })
}

/// A library connection to `file` with `token`: the connection, or why it was refused.
fn library(addr: SocketAddr, file: &str, token: &str) -> Result<Raw, String> {
    let mut raw = Raw::connect(addr);
    let client_version = figcraft_collab::message::client_version();
    raw.send(&ClientMsg::OpenLibrary(OpenLibrary { protocol: PROTOCOL, file: file.into(), token: token.into(), client_version }));
    match raw.next() {
        ServerMsg::Library(r) if matches!(*r, LibraryReply::Ready { .. }) => Ok(raw),
        ServerMsg::Refused { reason } => Err(reason),
        other => panic!("answered {other:?}"),
    }
}

/// The connection on `raw` is still open: a ping is answered.
fn still_open(raw: &mut Raw) -> bool {
    raw.send(&ClientMsg::Ping);
    loop {
        match raw.next() {
            ServerMsg::Pong => return true,
            ServerMsg::Refused { .. } => return false,
            _ => {}
        }
    }
}

/// A file the server key published and keeps off the team list (no join code): its id.
fn unlisted(dir: &std::path::Path, addr: SocketAddr) -> String {
    match operator(dir, addr, Admin::Publish { name: "Unlisted".into(), snapshot: snapshot("Unlisted") }) {
        AdminReply::Published { file, .. } => file.id,
        other => panic!("not published: {other:?}"),
    }
}

/// What `team-files.json` holds now.
fn kept(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join(TEAM_FILES)).unwrap_or_default()
}

#[test]
fn a_private_file_is_listed_and_opened_only_by_its_member() {
    let dir = TempDir::new("privacy-hidden");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, ada) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (bob_key, _) = member(dir.path(), addr, "Bob", Access::Edit, true);
    let (mut ada_team, _) = open_team(addr, &ada_key).unwrap();
    let (mut bob_team, _) = open_team(addr, &bob_key).unwrap();
    let game = publish(&mut ada_team, "Game Exploration");
    let home = publish(&mut ada_team, "Homepage");
    assert_eq!(private(&mut ada_team, &game, Some(&ada.id)), AdminReply::Done);
    // Ada sees it, marked as hers, on both lists, and opens it and its library with her key.
    assert_eq!(marks(&mut ada_team).get(&game), Some(&(Some(ada.id.clone()), false)));
    assert!(team_ids(&mut ada_team).contains(&game));
    assert!(hello(addr, &game, &ada_key, "Ada").is_ok());
    assert!(library(addr, &game, &ada_key).is_ok());
    // Bob, an admin too, gets neither list entry, and his key opens neither the file nor its
    // library: in the same words as a file that isn't on the list, so nothing tells it is there.
    assert_eq!(marks(&mut bob_team).keys().collect::<Vec<_>>(), [&home]);
    assert_eq!(team_ids(&mut bob_team), std::slice::from_ref(&home));
    let off_list = unlisted(dir.path(), addr);
    let refused_with = |file: &str| hello(addr, file, &bob_key, "Bob").err();
    assert_eq!(refused_with(&game).as_deref(), Some(NOT_LISTED));
    assert_eq!(refused_with(&game), refused_with(&off_list));
    assert_eq!(library(addr, &game, &bob_key).err().as_deref(), Some(NOT_LISTED));
    // Nor does he move, rename, archive or remove it: it isn't the team's, as far as he can tell.
    let site = match request(&mut bob_team, Admin::CreateProject { name: "Website".into() }) {
        AdminReply::Project(p) => p.id,
        other => panic!("not made: {other:?}"),
    };
    for req in [
        Admin::MoveFile { file: game.clone(), project: Some(site) },
        Admin::Rename { file: game.clone(), name: "Mine".into() },
        Admin::SetArchived { file: game.clone(), archived: true },
        Admin::Remove { file: game.clone() },
    ] {
        let what = format!("{req:?}");
        assert!(failed(&request(&mut bob_team, req), NOT_TEAM_FILE), "{what}");
    }
    // The server key sees every file, with whom it is private to.
    match operator(dir.path(), addr, Admin::TeamProjects) {
        AdminReply::TeamProjects { files, .. } => {
            assert!(files.iter().any(|f| f.team.file.id == game && f.private_to.as_ref() == Some(&ada.id)), "{files:?}");
        }
        other => panic!("no team list: {other:?}"),
    }
    assert!(matches!(operator(dir.path(), addr, Admin::Team), AdminReply::Team { files, .. } if files.iter().any(|f| f.file.id == game)));
}

/// A member's key is refused a file that isn't on the server, another member's private file and a
/// file off the team list in the same words, in the file and on its library, so the refusal tells
/// none of them apart.
#[test]
fn a_member_is_refused_every_file_they_may_not_open_in_the_same_words() {
    let dir = TempDir::new("privacy-refusals");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, ada) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (bob_key, _) = member(dir.path(), addr, "Bob", Access::Edit, true);
    let (mut ada_team, _) = open_team(addr, &ada_key).unwrap();
    let game = publish(&mut ada_team, "Game Exploration");
    assert_eq!(private(&mut ada_team, &game, Some(&ada.id)), AdminReply::Done);
    let off_list = unlisted(dir.path(), addr);
    let missing = "0000000000000000".to_string();
    assert!(!marks(&mut ada_team).contains_key(&missing));
    for file in [&game, &off_list, &missing] {
        let in_file = hello(addr, file, &bob_key, "Bob").err();
        let on_library = library(addr, file, &bob_key).err();
        assert!(in_file.is_some(), "{file} opened");
        assert_eq!(in_file, on_library, "{file}");
        assert_eq!(in_file, hello(addr, &game, &bob_key, "Bob").err(), "{file}");
    }
}

#[test]
fn making_a_file_private_ends_the_other_members_connections_into_it() {
    let dir = TempDir::new("privacy-ends");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (bob_key, bob) = member(dir.path(), addr, "Bob", Access::Edit, false);
    let (mut bob_team, _) = open_team(addr, &bob_key).unwrap();
    let file = publish(&mut bob_team, "Sketches");
    // Ada is in the file and on its library, Bob is in it, and a guest holds a share link of it.
    let (mut ada_in, ..) = hello(addr, &file, &ada_key, "Ada").unwrap();
    let mut ada_library = library(addr, &file, &ada_key).unwrap();
    let (mut bob_in, ..) = hello(addr, &file, &bob_key, "Bob").unwrap();
    let link = match operator(dir.path(), addr, Admin::CreateLink { file: file.clone(), access: Access::View, label: "Client".into() }) {
        AdminReply::Link(l) => l.token,
        other => panic!("no link: {other:?}"),
    };
    let (mut guest, ..) = hello(addr, &file, &link, "Guest").unwrap();
    // Bob makes it his: Ada is told why and disconnected; he and the guest stay.
    assert_eq!(private(&mut bob_team, &file, Some(&bob.id)), AdminReply::Done);
    assert_eq!(refusal(&mut ada_in), MADE_PRIVATE);
    assert_eq!(refusal(&mut ada_library), MADE_PRIVATE);
    assert!(still_open(&mut bob_in) && still_open(&mut guest));
    assert!(hello(addr, &file, &ada_key, "Ada").is_err());
    // Given back to the team, it opens to her again, and nobody was disconnected for it.
    assert_eq!(private(&mut bob_team, &file, None), AdminReply::Done);
    assert!(still_open(&mut bob_in) && still_open(&mut guest));
    assert!(hello(addr, &file, &ada_key, "Ada").is_ok());
}

#[test]
fn members_who_may_edit_make_files_private_to_themselves_and_admins_to_anyone() {
    let dir = TempDir::new("privacy-rights");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (bob_key, bob) = member(dir.path(), addr, "Bob", Access::Edit, false);
    let (cy_key, cy) = member(dir.path(), addr, "Cy", Access::View, false);
    let (dee_key, dee) = member(dir.path(), addr, "Dee", Access::Edit, false);
    let (mut ada_team, _) = open_team(addr, &ada_key).unwrap();
    let (mut bob_team, _) = open_team(addr, &bob_key).unwrap();
    let (mut cy_team, _) = open_team(addr, &cy_key).unwrap();
    let (mut dee_team, _) = open_team(addr, &dee_key).unwrap();
    let file = publish(&mut bob_team, "Sketches");
    // A viewer takes no file from the team, and nobody but an admin names someone else.
    assert!(failed(&private(&mut cy_team, &file, Some(&cy.id)), EDITORS_ONLY));
    assert!(failed(&private(&mut cy_team, &file, Some(&bob.id)), ADMINS_ONLY));
    assert!(failed(&private(&mut bob_team, &file, Some(&dee.id)), ADMINS_ONLY));
    assert_eq!(marks(&mut dee_team).get(&file), Some(&(None, false)), "nothing changed");
    // A member who may edit makes a file they published theirs; to the others it isn't the team's.
    assert_eq!(private(&mut bob_team, &file, Some(&bob.id)), AdminReply::Done);
    assert!(failed(&private(&mut dee_team, &file, None), NOT_TEAM_FILE));
    assert!(failed(&private(&mut dee_team, &file, Some(&dee.id)), NOT_TEAM_FILE));
    // Its member gives it back to the team.
    assert_eq!(private(&mut bob_team, &file, None), AdminReply::Done);
    assert!(marks(&mut dee_team).contains_key(&file));
    // An admin makes any team file private to anyone, a viewer too, who may give it back.
    assert_eq!(private(&mut ada_team, &file, Some(&cy.id)), AdminReply::Done);
    assert_eq!(marks(&mut cy_team).get(&file), Some(&(Some(cy.id.clone()), false)));
    assert!(!marks(&mut bob_team).contains_key(&file), "not even to whoever published it");
    assert_eq!(private(&mut cy_team, &file, None), AdminReply::Done);
    // Even when it is someone else's, an admin takes it back for the team.
    assert_eq!(private(&mut bob_team, &file, Some(&bob.id)), AdminReply::Done);
    assert_eq!(private(&mut ada_team, &file, None), AdminReply::Done);
    assert!(marks(&mut dee_team).contains_key(&file));
    // Only members, and only files of the team list.
    assert!(failed(&private(&mut ada_team, &file, Some("000000000000")), "no member"));
    assert!(failed(&private(&mut ada_team, &unlisted(dir.path(), addr), Some(&bob.id)), NOT_TEAM_FILE));
    // The server key does all of it, on any file it keeps.
    assert_eq!(operator(dir.path(), addr, Admin::SetPrivate { file: file.clone(), member: Some(dee.id.clone()) }), AdminReply::Done);
    assert_eq!(marks(&mut dee_team).get(&file), Some(&(Some(dee.id.clone()), false)));
    assert_eq!(operator(dir.path(), addr, Admin::SetPrivate { file: file.clone(), member: None }), AdminReply::Done);
    assert!(failed(&operator(dir.path(), addr, Admin::SetPrivate { file: "0000000000000000".into(), member: None }), "isn't on the server"));
}

/// A member who may edit, but isn't an admin, makes only a file they published private: another
/// member's file stays the team's, its publisher stays in it, and the admins still have it.
#[test]
fn a_member_makes_only_a_file_they_published_private() {
    let dir = TempDir::new("privacy-publisher");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (bob_key, _) = member(dir.path(), addr, "Bob", Access::Edit, false);
    let (dee_key, dee) = member(dir.path(), addr, "Dee", Access::Edit, false);
    let (mut ada, _) = open_team(addr, &ada_key).unwrap();
    let (mut bob, _) = open_team(addr, &bob_key).unwrap();
    let (mut dee_team, _) = open_team(addr, &dee_key).unwrap();
    let file = publish(&mut bob, "Bob's work");
    let (mut bob_in, ..) = hello(addr, &file, &bob_key, "Bob").unwrap();
    // Dee may edit and sees the file, but didn't publish it: she can't take it from the team.
    assert!(failed(&private(&mut dee_team, &file, Some(&dee.id)), NOT_PUBLISHER));
    // Nothing changed: Bob stays in it and opens it again, and it is on everyone's list.
    assert!(still_open(&mut bob_in));
    assert!(hello(addr, &file, &bob_key, "Bob").is_ok());
    for raw in [&mut bob, &mut ada, &mut dee_team] {
        assert_eq!(marks(raw).get(&file), Some(&(None, false)));
    }
    assert!(!kept(dir.path()).contains(&file));
    // A file she published she makes private, and gives back to the team.
    let hers = publish(&mut dee_team, "Dee's draft");
    assert_eq!(private(&mut dee_team, &hers, Some(&dee.id)), AdminReply::Done);
    assert!(!marks(&mut bob).contains_key(&hers));
    assert_eq!(private(&mut dee_team, &hers, None), AdminReply::Done);
    // An admin still makes Bob's file private to her, and she gives it back as its member.
    assert_eq!(private(&mut ada, &file, Some(&dee.id)), AdminReply::Done);
    assert_eq!(private(&mut dee_team, &file, None), AdminReply::Done);
    assert_eq!(marks(&mut bob).get(&file), Some(&(None, false)));
}

#[test]
fn archiving_keeps_a_file_open_and_needs_edit_access_or_the_file_private_to_you() {
    let dir = TempDir::new("privacy-archive");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (bob_key, _) = member(dir.path(), addr, "Bob", Access::Edit, false);
    let (cy_key, cy) = member(dir.path(), addr, "Cy", Access::View, false);
    let (mut ada_team, _) = open_team(addr, &ada_key).unwrap();
    let (mut bob_team, _) = open_team(addr, &bob_key).unwrap();
    let (mut cy_team, _) = open_team(addr, &cy_key).unwrap();
    let file = publish(&mut bob_team, "Old ideas");
    let (mut cy_in, ..) = hello(addr, &file, &cy_key, "Cy").unwrap();
    assert!(failed(&archive(&mut cy_team, &file, true), EDITORS_ONLY));
    // Archived, it is marked for everyone, still listed and opened, and nobody was disconnected.
    assert_eq!(archive(&mut bob_team, &file, true), AdminReply::Done);
    assert_eq!(marks(&mut cy_team).get(&file), Some(&(None, true)));
    assert!(team_ids(&mut cy_team).contains(&file), "the older list still has it");
    assert!(still_open(&mut cy_in));
    assert!(hello(addr, &file, &cy_key, "Cy").is_ok());
    assert!(kept(dir.path()).contains(&file));
    // Back again.
    assert_eq!(archive(&mut ada_team, &file, false), AdminReply::Done);
    assert_eq!(marks(&mut cy_team).get(&file), Some(&(None, false)));
    // A private file: only its member, whatever their access, and nobody else.
    assert_eq!(private(&mut ada_team, &file, Some(&cy.id)), AdminReply::Done);
    assert!(failed(&archive(&mut bob_team, &file, true), NOT_TEAM_FILE));
    assert!(failed(&archive(&mut ada_team, &file, true), NOT_TEAM_FILE));
    assert_eq!(archive(&mut cy_team, &file, true), AdminReply::Done);
    assert_eq!(marks(&mut cy_team).get(&file), Some(&(Some(cy.id.clone()), true)));
    // The server key archives and brings back any file.
    assert_eq!(operator(dir.path(), addr, Admin::SetArchived { file: file.clone(), archived: false }), AdminReply::Done);
    assert_eq!(marks(&mut cy_team).get(&file), Some(&(Some(cy.id.clone()), false)));
}

#[test]
fn a_removed_members_private_files_become_the_teams_again_archived() {
    let dir = TempDir::new("privacy-removed");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (bob_key, bob) = member(dir.path(), addr, "Bob", Access::Edit, false);
    let (mut ada, _) = open_team(addr, &ada_key).unwrap();
    let (mut bob_team, _) = open_team(addr, &bob_key).unwrap();
    let sketches = publish(&mut bob_team, "Sketches");
    let shared = publish(&mut bob_team, "Shared");
    assert_eq!(private(&mut bob_team, &sketches, Some(&bob.id)), AdminReply::Done);
    assert!(!marks(&mut ada).contains_key(&sketches));
    assert_eq!(request(&mut ada, Admin::RemoveMember { id: bob.id.clone() }), AdminReply::Done);
    // His private file is the team's again, archived (by him); his other files are as they were.
    let after = marks(&mut ada);
    assert_eq!((after.get(&sketches), after.get(&shared)), (Some(&(None, true)), Some(&(None, false))));
    let on_disk: serde_json::Value = serde_json::from_str(&kept(dir.path())).unwrap();
    assert_eq!(on_disk["archived"][&sketches]["by"], json!(bob.id));
    assert!(on_disk["private"].as_object().is_none_or(serde_json::Map::is_empty), "{on_disk}");
}

/// A member's removal that couldn't give their private files back to the team (the server stopped
/// between writing the members and the private files, or the private files couldn't be read then)
/// leaves them hidden only until the server starts again: then they are the team's, archived.
#[test]
fn private_files_of_someone_no_longer_in_the_team_are_given_back_at_startup() {
    let dir = TempDir::new("privacy-departed");
    let (ada_key, bob, cy, sketches, plans, shared) = {
        let server = crate::start(&crew(dir.path())).unwrap();
        let addr = server.addr();
        let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
        let (bob_key, bob) = member(dir.path(), addr, "Bob", Access::Edit, false);
        let (cy_key, cy) = member(dir.path(), addr, "Cy", Access::Edit, false);
        let (mut bob_team, _) = open_team(addr, &bob_key).unwrap();
        let (mut cy_team, _) = open_team(addr, &cy_key).unwrap();
        let (sketches, shared, plans) = (publish(&mut bob_team, "Sketches"), publish(&mut bob_team, "Shared"), publish(&mut cy_team, "Plans"));
        assert_eq!(private(&mut bob_team, &sketches, Some(&bob.id)), AdminReply::Done);
        assert_eq!(private(&mut cy_team, &plans, Some(&cy.id)), AdminReply::Done);
        (ada_key, bob.id, cy.id, sketches, plans, shared)
    };
    // Bob's removal stopped after `members.json`: he is gone from it, his file is still his.
    let path = dir.path().join(MEMBERS);
    let mut roster: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    roster["members"].as_array_mut().unwrap().retain(|m| m["id"] != json!(bob));
    std::fs::write(&path, roster.to_string()).unwrap();
    // Cy is removed while the private files can't be read: they can't be given back then.
    let readable = kept(dir.path());
    std::fs::write(dir.path().join(TEAM_FILES), b"{ not json").unwrap();
    {
        let server = crate::start(&crew(dir.path())).unwrap();
        assert_eq!(operator(dir.path(), server.addr(), Admin::RemoveMember { id: cy.clone() }), AdminReply::Done);
    }
    assert_eq!(std::fs::read(dir.path().join(TEAM_FILES)).unwrap(), b"{ not json", "never written over");
    std::fs::write(dir.path().join(TEAM_FILES), readable).unwrap();
    // Started again, both files are the team's, archived (by whom they were private to), as on a
    // removal; the others are as they were.
    let server = crate::start(&crew(dir.path())).unwrap();
    let (mut ada, _) = open_team(server.addr(), &ada_key).unwrap();
    let after = marks(&mut ada);
    assert_eq!([after.get(&sketches), after.get(&plans), after.get(&shared)], [Some(&(None, true)), Some(&(None, true)), Some(&(None, false))]);
    let on_disk: serde_json::Value = serde_json::from_str(&kept(dir.path())).unwrap();
    assert_eq!((&on_disk["archived"][&sketches]["by"], &on_disk["archived"][&plans]["by"]), (&json!(bob), &json!(cy)));
    assert!(on_disk["private"].as_object().is_none_or(serde_json::Map::is_empty), "{on_disk}");
}

/// A `members.json` that is missing is a team nobody joined yet, never one that everyone left: the
/// files private to members stay theirs, and it is reported, until it is restored.
#[test]
fn a_missing_member_list_gives_no_private_file_back() {
    let dir = TempDir::new("privacy-no-roster");
    let (ada_key, ada, sketches) = {
        let server = crate::start(&crew(dir.path())).unwrap();
        let (ada_key, ada) = member(dir.path(), server.addr(), "Ada", Access::Edit, true);
        let (mut team, _) = open_team(server.addr(), &ada_key).unwrap();
        let sketches = publish(&mut team, "Sketches");
        assert_eq!(private(&mut team, &sketches, Some(&ada.id)), AdminReply::Done);
        (ada_key, ada.id, sketches)
    };
    let roster = std::fs::read(dir.path().join(MEMBERS)).unwrap();
    let marked = kept(dir.path());
    std::fs::remove_file(dir.path().join(MEMBERS)).unwrap();
    {
        let store = Store::open(dir.path(), crew(dir.path()).store()).unwrap();
        assert!(store.problems().iter().any(|p| p.contains(MEMBERS)), "{:?}", store.problems());
    }
    assert_eq!(kept(dir.path()), marked, "nothing given back");
    // Restored, the file is still hers alone.
    std::fs::write(dir.path().join(MEMBERS), roster).unwrap();
    let server = crate::start(&crew(dir.path())).unwrap();
    let (mut team, _) = open_team(server.addr(), &ada_key).unwrap();
    assert_eq!(marks(&mut team).get(&sketches), Some(&(Some(ada), false)));
}

/// A `team-files.json` or `members.json` whose presence can't be told (here: a link to itself) is
/// one that can't be read, never one that isn't there: no file is taken for the team's, and no
/// member for gone.
#[cfg(unix)]
#[test]
fn lists_that_cant_be_looked_at_are_reported_as_unreadable() {
    let dir = TempDir::new("privacy-unstattable");
    for name in [TEAM_FILES, MEMBERS] {
        std::os::unix::fs::symlink(name, dir.path().join(name)).unwrap();
    }
    let store = Store::open(dir.path(), crew(dir.path()).store()).unwrap();
    for name in [TEAM_FILES, MEMBERS] {
        assert!(store.problems().iter().any(|p| p.contains(name)), "{name}: {:?}", store.problems());
    }
}

#[test]
fn private_and_archived_files_survive_a_restart_and_a_removed_file_drops_out() {
    let dir = TempDir::new("privacy-restart");
    let (ada_key, ada_id, mine, old) = {
        let server = crate::start(&crew(dir.path())).unwrap();
        let addr = server.addr();
        let (ada_key, ada) = member(dir.path(), addr, "Ada", Access::Edit, true);
        let (mut team, _) = open_team(addr, &ada_key).unwrap();
        let (mine, old) = (publish(&mut team, "Mine"), publish(&mut team, "Old"));
        assert_eq!(private(&mut team, &mine, Some(&ada.id)), AdminReply::Done);
        assert_eq!(archive(&mut team, &old, true), AdminReply::Done);
        (ada_key, ada.id, mine, old)
    };
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (mut team, _) = open_team(addr, &ada_key).unwrap();
    let after = marks(&mut team);
    assert_eq!((after.get(&mine), after.get(&old)), (Some(&(Some(ada_id), false)), Some(&(None, true))));
    // Removed, a file is neither private nor archived any more.
    for file in [&mine, &old] {
        assert_eq!(request(&mut team, Admin::Remove { file: file.clone() }), AdminReply::Done);
        assert!(!kept(dir.path()).contains(file.as_str()));
    }
}

/// A removed file whose folder couldn't be deleted is back after a restart, and still private: its
/// mark goes with its folder, not before.
#[cfg(unix)]
#[test]
fn a_private_file_whose_folder_couldnt_be_deleted_stays_private() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new("privacy-undeleted");
    let folder = |file: &str| dir.path().join("files").join(file);
    let mode = |file: &str, mode: u32| std::fs::set_permissions(folder(file), std::fs::Permissions::from_mode(mode)).unwrap();
    let (ada_key, ada, bob_key, sketches) = {
        let server = crate::start(&crew(dir.path())).unwrap();
        let addr = server.addr();
        let (ada_key, ada) = member(dir.path(), addr, "Ada", Access::Edit, true);
        let (bob_key, _) = member(dir.path(), addr, "Bob", Access::Edit, false);
        let (mut team, _) = open_team(addr, &ada_key).unwrap();
        let sketches = publish(&mut team, "Sketches");
        assert_eq!(private(&mut team, &sketches, Some(&ada.id)), AdminReply::Done);
        // Its folder can't be emptied (as root it can: nothing to see then).
        mode(&sketches, 0o500);
        if std::fs::write(folder(&sketches).join("probe"), b"").is_ok() {
            mode(&sketches, 0o700);
            return;
        }
        let removed = request(&mut team, Admin::Remove { file: sketches.clone() });
        mode(&sketches, 0o700);
        assert!(failed(&removed, "couldn't be deleted"), "{removed:?}");
        (ada_key, ada.id, bob_key, sketches)
    };
    let server = crate::start(&crew(dir.path())).unwrap();
    let (mut bob, _) = open_team(server.addr(), &bob_key).unwrap();
    assert!(!marks(&mut bob).contains_key(&sketches), "hidden from Bob");
    let (mut ada_team, _) = open_team(server.addr(), &ada_key).unwrap();
    assert_eq!(marks(&mut ada_team).get(&sketches), Some(&(Some(ada), false)));
}

/// A `team-files.json` that isn't JSON, or whose records are incomplete or hold no one: each
/// counts as damaged.
#[test]
fn a_damaged_list_of_private_files_opens_nothing_to_members_and_is_never_written_over() {
    let damaged: [&[u8]; 6] = [
        b"{ not json",
        b"{}",
        br#"{"archived": {}}"#,
        br#"{"private": {"f": "m"}}"#,
        br#"{"private": {}, "archived": {"f": {"at": 1}}}"#,
        br#"{"private": {"f": ""}, "archived": {"g": {"at": 1, "by": ""}}}"#,
    ];
    for kept in damaged {
        let what = String::from_utf8_lossy(kept);
        let dir = TempDir::new("privacy-damaged");
        std::fs::write(dir.path().join(TEAM_FILES), kept).unwrap();
        let mut store = Store::open(dir.path(), crew(dir.path()).store()).unwrap();
        assert!(store.problems().iter().any(|p| p.contains(TEAM_FILES)), "{what}");
        let at = ip("127.0.0.1");
        let invite = Admin::Invite { access: Access::Edit, admin: true, label: String::new(), max_uses: 1, expires: None };
        let AdminReply::Invited(i) = store.team_request(at, None, invite, &|_| None, &|_| false).reply else { panic!("not invited") };
        let joined = store.redeem(at, &i.code, "Ada").unwrap();
        let ada = joined.team.me.id;
        let file = store.publish_member(&ada, "Homepage", &snapshot("Homepage")).unwrap().id;
        // Nobody can tell which files are private: members get no list and their keys open nothing.
        let mut ask = |by: Option<&str>, req: Admin| store.team_request(at, by, req, &|_| None, &|_| false).reply;
        assert!(failed(&ask(Some(&ada), Admin::Team), "can't be read"), "{what}");
        assert!(failed(&ask(Some(&ada), Admin::TeamProjects), "can't be read"), "{what}");
        assert!(failed(&ask(Some(&ada), Admin::SetArchived { file: file.clone(), archived: true }), "can't be read"), "{what}");
        assert!(failed(&ask(None, Admin::SetPrivate { file: file.clone(), member: None }), "can't be read"), "{what}");
        assert!(store.admit(&file, &joined.key).is_err_and(|e| e.contains("can't be read")), "{what}");
        // The server key still gets the list.
        assert!(matches!(store.admin(at, Admin::Team, &|_| None).reply, AdminReply::Team { files, .. } if files.len() == 1));
        store.remove(&file).unwrap();
        assert_eq!(std::fs::read(dir.path().join(TEAM_FILES)).unwrap(), kept, "{what}");
    }
}

#[test]
fn without_members_private_files_are_refused_and_kept_off_the_open_team_list() {
    let dir = TempDir::new("privacy-no-members");
    let cfg = Config { team_files: "edit".into(), ..config(dir.path()) };
    let (file, token) = {
        let server = crate::start(&cfg).unwrap();
        let addr = server.addr();
        let (file, view) = match operator(dir.path(), addr, Admin::Publish { name: "Shared".into(), snapshot: snapshot("Shared") }) {
            AdminReply::Published { file, view, .. } => (file.id, view),
            other => panic!("not published: {other:?}"),
        };
        assert!(matches!(operator(dir.path(), addr, Admin::Code { file: file.clone(), token: view.token }), AdminReply::Code { .. }));
        for req in [Admin::SetPrivate { file: file.clone(), member: None }, Admin::SetArchived { file: file.clone(), archived: true }] {
            assert!(failed(&operator(dir.path(), addr, req.clone()), NO_PRIVACY), "{req:?}");
            assert!(failed(&ask(addr, req.clone()), NO_PRIVACY), "{req:?}");
        }
        assert!(!dir.path().join(TEAM_FILES).exists());
        (file.clone(), team_link(addr, &file).unwrap())
    };
    // A file made private while members were on stays off the list everyone sees once they are off.
    std::fs::write(dir.path().join(TEAM_FILES), json!({"private": {&file: "0a1b2c3d4e5f"}, "archived": {}}).to_string()).unwrap();
    let server = crate::start(&cfg).unwrap();
    let addr = server.addr();
    assert!(listed(addr).1.is_empty());
    assert_eq!(team_link(addr, &file).err().as_deref(), Some(NOT_SHARED));
    assert!(hello(addr, &file, &token, "Someone").is_err(), "its team link no longer opens it");
    // With members, a connection without a member's key gets nothing either.
    let crew_dir = TempDir::new("privacy-no-key");
    let server = crate::start(&crew(crew_dir.path())).unwrap();
    assert!(failed(&ask(server.addr(), Admin::SetArchived { file, archived: true }), MEMBERS_ONLY));
}

/// `projects from-names` makes no project from a private file's name: the whole team sees
/// projects, so "Secret · Plan" would tell everyone there is a "Secret".
#[test]
fn from_names_skips_private_files_and_says_so() {
    let dir = TempDir::new("privacy-from-names");
    let cfg = crew(dir.path());
    let run = |command: Command| cli::run(&Cli { config: cfg.clone(), command });
    let server = crate::start(&cfg).unwrap();
    let addr = server.addr();
    let (ada_key, ada) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (mut team, _) = open_team(addr, &ada_key).unwrap();
    let secret = publish(&mut team, "Secret · Plan");
    let home = publish(&mut team, "Website · Home");
    assert_eq!(private(&mut team, &secret, Some(&ada.id)), AdminReply::Done);
    let skipped = format!("Skipped file {secret} (Secret · Plan): it is private");
    let dry = run(Command::ProjectsFromNames { dry_run: true }).unwrap();
    assert!(dry.contains(&skipped) && dry.contains("Would move 1 file") && !dry.contains("project Secret"), "{dry}");
    let done = run(Command::ProjectsFromNames { dry_run: false }).unwrap();
    assert!(done.contains(&skipped) && done.contains("Moved 1 file"), "{done}");
    let AdminReply::TeamProjects { files, projects, .. } = request(&mut team, Admin::TeamProjects) else { panic!("no team list") };
    assert_eq!(projects.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Website"]);
    let named = |id: &str| files.iter().find(|f| f.team.file.id == id).map(|f| (f.team.file.name.as_str(), f.project.is_some()));
    assert_eq!((named(&secret), named(&home)), (Some(("Secret · Plan", false)), Some(("Home", true))));
}

#[test]
fn the_command_line_makes_files_private_and_archives_them_and_lists_them_so() {
    let dir = TempDir::new("privacy-cli");
    let cfg = crew(dir.path());
    let run = |command: Command| cli::run(&Cli { config: cfg.clone(), command });
    let mut server = crate::start(&cfg).unwrap();
    let addr = server.addr();
    let (ada_key, ada) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (mut team, _) = open_team(addr, &ada_key).unwrap();
    let file = publish(&mut team, "Game Exploration");
    // Through the running server.
    let made = run(Command::SetPrivate { file: file.clone(), member: Some(ada.id.clone()) }).unwrap();
    assert!(made.contains("private to member"), "{made}");
    assert_eq!(marks(&mut team).get(&file), Some(&(Some(ada.id.clone()), false)));
    let members = run(Command::Members).unwrap();
    let row = members.lines().find(|l| l.starts_with(&ada.id)).unwrap_or_default();
    assert!(members.contains("PRIVATE") && row.trim_end().ends_with('1'), "{members}");
    assert!(run(Command::SetArchived { file: file.clone(), archived: true }).unwrap().contains("Archived"));
    let projects = run(Command::Projects).unwrap();
    assert!(
        projects.contains("1 of them archived") && projects.contains(&format!("{file}  Game Exploration")) && projects.contains("Ada"),
        "{projects}"
    );
    assert!(run(Command::SetPrivate { file: "0000000000000000".into(), member: None }).is_err());
    server.stop();
    // On the data directory.
    assert!(run(Command::SetPrivate { file: file.clone(), member: None }).unwrap().contains("the team's again"));
    assert!(run(Command::SetArchived { file: file.clone(), archived: false }).unwrap().contains("back"));
    let projects = run(Command::Projects).unwrap();
    assert!(!projects.contains("archived") && !projects.contains("Private files"), "{projects}");
}
