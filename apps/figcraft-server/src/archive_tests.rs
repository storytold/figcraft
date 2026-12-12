//! Archived team files (`archive`) against a real server: who may archive a file and bring it back;
//! archiving ends nothing; it survives a restart, a removed file drops out, a damaged
//! `team-files.json` is never written over, and one that still names private files keeps the store
//! shut; without members, archiving is refused; the command line. Also: a member's key is refused
//! every file it doesn't open in the same words.

use std::collections::BTreeMap;
use std::net::SocketAddr;

use figcraft_collab::message::{Access, Admin, AdminReply, ClientMsg, LibraryReply, OpenLibrary, PROTOCOL, ProjectFile, ServerMsg};
use figcraft_collab_net::hub::Backend;
use serde_json::json;

use crate::cli::{self, Cli, Command};
use crate::config::Config;
use crate::members_tests::{crew, failed, hello, member, open_team, operator, publish, request};
use crate::store::Store;
use crate::store::archive::{NO_ARCHIVE, TEAM_FILES};
use crate::store::members::{EDITORS_ONLY, MEMBERS, MEMBERS_ONLY, NOT_TEAM_FILE};
use crate::team_tests::ask;
use crate::test_util::{Raw, TempDir, config, ip, snapshot};

/// The team list as the member on `raw` sees it: whether each file is archived, by id.
fn marks(raw: &mut Raw) -> BTreeMap<String, bool> {
    match request(raw, Admin::TeamProjects) {
        AdminReply::TeamProjects { files, .. } => files.into_iter().map(|f: ProjectFile| (f.team.file.id, f.archived)).collect(),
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

/// A member's key is refused a file that isn't on the server and a file off the team list in the
/// same words, in the file and on its library, so the refusal tells neither apart.
#[test]
fn a_member_is_refused_every_file_they_may_not_open_in_the_same_words() {
    let dir = TempDir::new("archive-refusals");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (bob_key, _) = member(dir.path(), addr, "Bob", Access::Edit, true);
    let off_list = unlisted(dir.path(), addr);
    let missing = "0000000000000000".to_string();
    let words = hello(addr, &off_list, &bob_key, "Bob").err();
    assert!(words.is_some(), "{off_list} opened");
    for file in [&off_list, &missing] {
        assert_eq!(hello(addr, file, &bob_key, "Bob").err(), words, "{file}");
        assert_eq!(library(addr, file, &bob_key).err(), words, "{file}");
    }
}

#[test]
fn archiving_keeps_a_file_open_and_needs_edit_access() {
    let dir = TempDir::new("archive-rights");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (bob_key, _) = member(dir.path(), addr, "Bob", Access::Edit, false);
    let (cy_key, _) = member(dir.path(), addr, "Cy", Access::View, false);
    let (mut ada_team, _) = open_team(addr, &ada_key).unwrap();
    let (mut bob_team, _) = open_team(addr, &bob_key).unwrap();
    let (mut cy_team, _) = open_team(addr, &cy_key).unwrap();
    let file = publish(&mut bob_team, "Old ideas");
    let (mut cy_in, ..) = hello(addr, &file, &cy_key, "Cy").unwrap();
    assert!(failed(&archive(&mut cy_team, &file, true), EDITORS_ONLY));
    // Archived, it is marked for everyone, still listed and opened, and nobody was disconnected.
    assert_eq!(archive(&mut bob_team, &file, true), AdminReply::Done);
    assert_eq!(marks(&mut cy_team).get(&file), Some(&true));
    assert!(team_ids(&mut cy_team).contains(&file), "the older list still has it");
    assert!(still_open(&mut cy_in));
    assert!(hello(addr, &file, &cy_key, "Cy").is_ok());
    assert!(kept(dir.path()).contains(&file));
    // Back again.
    assert_eq!(archive(&mut ada_team, &file, false), AdminReply::Done);
    assert_eq!(marks(&mut cy_team).get(&file), Some(&false));
    // Only files of the team list.
    assert!(failed(&archive(&mut ada_team, &unlisted(dir.path(), addr), true), NOT_TEAM_FILE));
    // The server key archives and brings back any file it keeps.
    assert_eq!(operator(dir.path(), addr, Admin::SetArchived { file: file.clone(), archived: true }), AdminReply::Done);
    assert_eq!(marks(&mut cy_team).get(&file), Some(&true));
    let missing = Admin::SetArchived { file: "0000000000000000".into(), archived: true };
    assert!(failed(&operator(dir.path(), addr, missing), "isn't on the server"));
}

/// A `team-files.json` or `members.json` whose presence can't be told (here: a link to itself) is
/// one that can't be read, never one that isn't there.
#[cfg(unix)]
#[test]
fn lists_that_cant_be_looked_at_are_reported_as_unreadable() {
    let dir = TempDir::new("archive-unstattable");
    for name in [TEAM_FILES, MEMBERS] {
        std::os::unix::fs::symlink(name, dir.path().join(name)).unwrap();
    }
    let store = Store::open(dir.path(), crew(dir.path()).store()).unwrap();
    for name in [TEAM_FILES, MEMBERS] {
        assert!(store.problems().iter().any(|p| p.contains(name)), "{name}: {:?}", store.problems());
    }
}

#[test]
fn archived_files_survive_a_restart_and_a_removed_file_drops_out() {
    let dir = TempDir::new("archive-restart");
    let (ada_key, old) = {
        let server = crate::start(&crew(dir.path())).unwrap();
        let addr = server.addr();
        let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
        let (mut team, _) = open_team(addr, &ada_key).unwrap();
        let old = publish(&mut team, "Old");
        assert_eq!(archive(&mut team, &old, true), AdminReply::Done);
        (ada_key, old)
    };
    let server = crate::start(&crew(dir.path())).unwrap();
    let (mut team, _) = open_team(server.addr(), &ada_key).unwrap();
    assert_eq!(marks(&mut team).get(&old), Some(&true));
    // Removed, a file isn't archived any more.
    assert_eq!(request(&mut team, Admin::Remove { file: old.clone() }), AdminReply::Done);
    assert!(!kept(dir.path()).contains(old.as_str()));
}

/// An archived file whose folder can't be looked at (here a link to itself) is skipped at startup
/// but stays archived when another file is archived: only a folder surely gone drops its mark.
#[test]
fn a_file_whose_folder_cant_be_looked_at_stays_archived() {
    let dir = TempDir::new("archive-unlooked");
    let at = ip("127.0.0.1");
    let mut store = Store::open(dir.path(), crew(dir.path()).store()).unwrap();
    let publish = |store: &mut Store, name: &str| store.publish(name, &snapshot(name)).unwrap().0.id;
    let (old, new) = (publish(&mut store, "Old"), publish(&mut store, "New"));
    let archive = |store: &mut Store, file: &str| {
        store.team_request(at, None, Admin::SetArchived { file: file.into(), archived: true }, &|_| None, &|_| false).reply
    };
    assert_eq!(archive(&mut store, &old), AdminReply::Done);
    drop(store);
    let folder = dir.path().join("files").join(&old);
    std::fs::remove_dir_all(&folder).unwrap();
    std::os::unix::fs::symlink(&folder, &folder).unwrap();
    let mut store = Store::open(dir.path(), crew(dir.path()).store()).unwrap();
    assert_eq!(archive(&mut store, &new), AdminReply::Done);
    assert!(kept(dir.path()).contains(old.as_str()), "{}", kept(dir.path()));
}

/// A `team-files.json` that isn't JSON, or whose records are incomplete or hold no one: each
/// counts as damaged. Members still open the team's files; archiving waits until it is restored.
#[test]
fn a_damaged_list_of_archived_files_is_reported_and_never_written_over() {
    let damaged: [&[u8]; 4] = [b"{ not json", b"{}", br#"{"archived": {"f": {"at": 1}}}"#, br#"{"archived": {"g": {"at": 1, "by": ""}}}"#];
    for kept in damaged {
        let what = String::from_utf8_lossy(kept);
        let dir = TempDir::new("archive-damaged");
        std::fs::write(dir.path().join(TEAM_FILES), kept).unwrap();
        let mut store = Store::open(dir.path(), crew(dir.path()).store()).unwrap();
        assert!(store.problems().iter().any(|p| p.contains(TEAM_FILES)), "{what}");
        let at = ip("127.0.0.1");
        let invite = Admin::Invite { access: Access::Edit, admin: true, label: String::new(), max_uses: 1, expires: None };
        let AdminReply::Invited(i) = store.team_request(at, None, invite, &|_| None, &|_| false).reply else { panic!("not invited") };
        let joined = store.redeem(at, &i.code, "Ada").unwrap();
        let ada = joined.team.me.id;
        let file = store.publish_member(&ada, "Homepage", &snapshot("Homepage")).unwrap().id;
        let mut ask = |by: Option<&str>, req: Admin| store.team_request(at, by, req, &|_| None, &|_| false).reply;
        assert!(failed(&ask(Some(&ada), Admin::TeamProjects), "can't be read"), "{what}");
        assert!(failed(&ask(Some(&ada), Admin::SetArchived { file: file.clone(), archived: true }), "can't be read"), "{what}");
        assert!(failed(&ask(None, Admin::SetArchived { file: file.clone(), archived: true }), "can't be read"), "{what}");
        assert!(matches!(ask(Some(&ada), Admin::Team), AdminReply::Team { files, .. } if files.len() == 1), "{what}");
        assert!(store.admit(&file, &joined.key).is_ok(), "{what}");
        store.remove(&file).unwrap();
        assert_eq!(std::fs::read(dir.path().join(TEAM_FILES)).unwrap(), kept, "{what}");
    }
}

/// A `team-files.json` from the earlier version that kept private files: with files still private
/// in it, the store doesn't open (they would open to the whole team) and it is left as it is; with
/// none, its archived files are read and the empty `private` is dropped at the next change.
#[test]
fn a_list_that_still_names_private_files_keeps_the_store_shut() {
    let dir = TempDir::new("archive-earlier");
    let earlier = json!({"private": {"0a1b2c3d4e5f6a7b": "0a1b2c3d4e5f"}, "archived": {}}).to_string();
    std::fs::write(dir.path().join(TEAM_FILES), &earlier).unwrap();
    let refused = Store::open(dir.path(), crew(dir.path()).store()).err().unwrap_or_default();
    assert!(refused.contains("0a1b2c3d4e5f6a7b") && refused.contains("private"), "{refused}");
    assert!(crate::start(&crew(dir.path())).is_err());
    assert_eq!(kept(dir.path()), earlier);
    // Without private files, it opens as it was.
    let (ada_key, old) = {
        std::fs::remove_file(dir.path().join(TEAM_FILES)).unwrap();
        let server = crate::start(&crew(dir.path())).unwrap();
        let (ada_key, _) = member(dir.path(), server.addr(), "Ada", Access::Edit, true);
        let (mut team, _) = open_team(server.addr(), &ada_key).unwrap();
        (ada_key, publish(&mut team, "Old"))
    };
    std::fs::write(dir.path().join(TEAM_FILES), json!({"private": {}, "archived": {&old: {"at": 1, "by": "operator"}}}).to_string()).unwrap();
    let server = crate::start(&crew(dir.path())).unwrap();
    let (mut team, _) = open_team(server.addr(), &ada_key).unwrap();
    assert_eq!(marks(&mut team).get(&old), Some(&true));
    assert_eq!(archive(&mut team, &old, false), AdminReply::Done);
    assert!(!kept(dir.path()).contains("private"), "{}", kept(dir.path()));
}

#[test]
fn without_members_archiving_is_refused() {
    let dir = TempDir::new("archive-no-members");
    let cfg = Config { team_files: "edit".into(), ..config(dir.path()) };
    let server = crate::start(&cfg).unwrap();
    let addr = server.addr();
    let file = match operator(dir.path(), addr, Admin::Publish { name: "Shared".into(), snapshot: snapshot("Shared") }) {
        AdminReply::Published { file, .. } => file.id,
        other => panic!("not published: {other:?}"),
    };
    let req = Admin::SetArchived { file: file.clone(), archived: true };
    assert!(failed(&operator(dir.path(), addr, req.clone()), NO_ARCHIVE));
    assert!(failed(&ask(addr, req), NO_ARCHIVE));
    assert!(!dir.path().join(TEAM_FILES).exists());
    // With members, a connection without a member's key gets nothing either.
    let crew_dir = TempDir::new("archive-no-key");
    let server = crate::start(&crew(crew_dir.path())).unwrap();
    assert!(failed(&ask(server.addr(), Admin::SetArchived { file, archived: true }), MEMBERS_ONLY));
}

#[test]
fn the_command_line_archives_files_and_lists_them_so() {
    let dir = TempDir::new("archive-cli");
    let cfg = crew(dir.path());
    let run = |command: Command| cli::run(&Cli { config: cfg.clone(), command });
    let mut server = crate::start(&cfg).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (mut team, _) = open_team(addr, &ada_key).unwrap();
    let file = publish(&mut team, "Game Exploration");
    // Through the running server.
    assert!(run(Command::SetArchived { file: file.clone(), archived: true }).unwrap().contains("Archived"));
    assert_eq!(marks(&mut team).get(&file), Some(&true));
    let projects = run(Command::Projects).unwrap();
    assert!(projects.contains("1 of them archived"), "{projects}");
    assert!(run(Command::SetArchived { file: "0000000000000000".into(), archived: true }).is_err());
    server.stop();
    // On the data directory.
    assert!(run(Command::SetArchived { file: file.clone(), archived: false }).unwrap().contains("back"));
    let projects = run(Command::Projects).unwrap();
    assert!(!projects.contains("archived"), "{projects}");
}
