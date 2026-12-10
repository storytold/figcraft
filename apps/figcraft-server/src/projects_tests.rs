//! Team projects (`projects`) against a real server: members who may edit make, rename and fill
//! projects (moving the team's files, publishing straight into one), admins remove them and their
//! files stay on the list in no project; names are unique, case aside, and a team has at most
//! [`MAX_PROJECTS`]; a removed file drops out of its project; projects survive a restart;
//! `projects from-names` moves the files named "PROJECT · NAME" (its dry run changes nothing); a
//! server without members keeps none; a damaged `projects.json` is reported and never written over.

use std::collections::BTreeMap;

use figcraft_collab::message::{Access, Admin, AdminReply, MAX_PROJECTS, ProjectFile, ProjectInfo};
use serde_json::json;

use crate::cli::{self, Cli, Command};
use crate::config::Config;
use crate::members_tests::{crew, failed, member, open_team, operator, publish, request};
use crate::store::Store;
use crate::store::members::{ADMINS_ONLY, EDITORS_ONLY, MEMBERS_ONLY, NOT_TEAM_FILE};
use crate::store::projects::{NO_PROJECT, NO_PROJECTS, PROJECTS};
use crate::team_tests::ask;
use crate::test_util::{Raw, TempDir, config, ip, snapshot};

/// The team list with its projects, as the member on `raw` sees it.
fn listing(raw: &mut Raw) -> (Vec<ProjectFile>, Vec<ProjectInfo>) {
    match request(raw, Admin::TeamProjects) {
        AdminReply::TeamProjects { files, projects, .. } => (files, projects),
        other => panic!("no projects: {other:?}"),
    }
}

/// Each listed file's name and project, by id.
fn files(raw: &mut Raw) -> BTreeMap<String, (String, Option<String>)> {
    listing(raw).0.into_iter().map(|f| (f.team.file.id, (f.team.file.name, f.project))).collect()
}

/// The project `file` is in.
fn project_of(raw: &mut Raw, file: &str) -> Option<String> {
    files(raw).remove(file).unwrap_or_else(|| panic!("{file} isn't on the team list")).1
}

/// The projects' names, in the order they are listed.
fn names(raw: &mut Raw) -> Vec<String> {
    listing(raw).1.into_iter().map(|p| p.name).collect()
}

fn create(raw: &mut Raw, name: &str) -> ProjectInfo {
    match request(raw, Admin::CreateProject { name: name.into() }) {
        AdminReply::Project(p) => p,
        other => panic!("not made: {other:?}"),
    }
}

fn publish_into(raw: &mut Raw, name: &str, project: Option<&str>) -> AdminReply {
    request(raw, Admin::PublishInto { name: name.into(), snapshot: snapshot(name), project: project.map(str::to_string) })
}

/// The id of the one file a publish answered with.
fn published(reply: AdminReply) -> String {
    match reply {
        AdminReply::Files(files) if files.len() == 1 => files[0].id.clone(),
        other => panic!("not published: {other:?}"),
    }
}

/// What `projects.json` holds now.
fn kept(dir: &std::path::Path) -> String {
    std::fs::read_to_string(dir.join(PROJECTS)).unwrap_or_default()
}

#[test]
fn members_make_list_rename_and_remove_projects() {
    let dir = TempDir::new("projects-crud");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (cy_key, _) = member(dir.path(), addr, "Cy", Access::View, false);
    let (mut ada, _) = open_team(addr, &ada_key).unwrap();
    let (mut cy, _) = open_team(addr, &cy_key).unwrap();
    let file = publish(&mut ada, "Homepage");
    let website = create(&mut ada, "  Website  ");
    assert_eq!(website.name, "Website");
    let app = create(&mut ada, "App");
    assert_ne!(website.id, app.id);
    // Every member sees them, by name, and the team's files with their own access, in no project.
    let (listed, projects) = listing(&mut cy);
    assert_eq!(projects.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["App", "Website"]);
    assert_eq!(
        listed.iter().map(|f| (f.team.file.id.as_str(), f.team.access, f.project.as_deref())).collect::<Vec<_>>(),
        [(file.as_str(), Access::View, None)]
    );
    // Renamed, a project keeps its id.
    assert_eq!(request(&mut ada, Admin::RenameProject { id: website.id.clone(), name: "Site".into() }), AdminReply::Done);
    assert!(listing(&mut cy).1.iter().any(|p| p.id == website.id && p.name == "Site"));
    // Removed, it is gone.
    assert_eq!(request(&mut ada, Admin::RemoveProject { id: app.id.clone() }), AdminReply::Done);
    assert_eq!(names(&mut cy), ["Site"]);
    assert!(failed(&request(&mut ada, Admin::RenameProject { id: app.id.clone(), name: "App".into() }), NO_PROJECT));
    // The server key does all of it too.
    let ops = match operator(dir.path(), addr, Admin::CreateProject { name: "Ops".into() }) {
        AdminReply::Project(p) => p,
        other => panic!("not made: {other:?}"),
    };
    assert_eq!(names(&mut cy), ["Ops", "Site"]);
    assert_eq!(operator(dir.path(), addr, Admin::RemoveProject { id: ops.id }), AdminReply::Done);
    assert!(matches!(operator(dir.path(), addr, Admin::TeamProjects), AdminReply::TeamProjects { projects, .. } if projects.len() == 1));
}

#[test]
fn only_editors_change_projects_and_only_admins_remove_them() {
    let dir = TempDir::new("projects-rights");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (bob_key, _) = member(dir.path(), addr, "Bob", Access::Edit, false);
    let (cy_key, _) = member(dir.path(), addr, "Cy", Access::View, false);
    let (mut ada, _) = open_team(addr, &ada_key).unwrap();
    let (mut bob, _) = open_team(addr, &bob_key).unwrap();
    let (mut cy, _) = open_team(addr, &cy_key).unwrap();
    let website = create(&mut ada, "Website");
    let file = publish(&mut ada, "Homepage");
    // A viewer sees the projects but changes nothing.
    for req in [
        Admin::CreateProject { name: "Mine".into() },
        Admin::RenameProject { id: website.id.clone(), name: "Mine".into() },
        Admin::MoveFile { file: file.clone(), project: Some(website.id.clone()) },
        Admin::PublishInto { name: "Mine".into(), snapshot: snapshot("Mine"), project: None },
    ] {
        let what = format!("{req:?}");
        assert!(failed(&request(&mut cy, req), EDITORS_ONLY), "{what}");
    }
    assert!(failed(&request(&mut cy, Admin::RemoveProject { id: website.id.clone() }), ADMINS_ONLY));
    assert_eq!((names(&mut cy), project_of(&mut cy, &file)), (vec!["Website".to_string()], None));
    // An editor makes, renames and fills projects, but only an admin removes one.
    let app = create(&mut bob, "App");
    assert_eq!(request(&mut bob, Admin::RenameProject { id: app.id.clone(), name: "Apps".into() }), AdminReply::Done);
    assert_eq!(request(&mut bob, Admin::MoveFile { file: file.clone(), project: Some(app.id.clone()) }), AdminReply::Done);
    assert!(failed(&request(&mut bob, Admin::RemoveProject { id: app.id.clone() }), ADMINS_ONLY));
    assert_eq!(names(&mut bob), ["Apps", "Website"]);
    assert_eq!(request(&mut ada, Admin::RemoveProject { id: app.id }), AdminReply::Done);
}

#[test]
fn project_names_are_unique_and_projects_limited() {
    let dir = TempDir::new("projects-names");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (mut ada, _) = open_team(addr, &ada_key).unwrap();
    let website = create(&mut ada, "Website");
    assert!(failed(&request(&mut ada, Admin::CreateProject { name: " website ".into() }), "already"));
    for bad in [String::new(), " \u{202e} ".into(), "x".repeat(65)] {
        assert!(failed(&request(&mut ada, Admin::CreateProject { name: bad.clone() }), "1 to 64"), "{bad:?}");
    }
    let app = create(&mut ada, "App");
    assert!(failed(&request(&mut ada, Admin::RenameProject { id: app.id, name: "WEBSITE".into() }), "already"));
    assert_eq!(request(&mut ada, Admin::RenameProject { id: website.id, name: "WEBSITE".into() }), AdminReply::Done, "its own name, cased anew");
    assert_eq!(names(&mut ada), ["App", "WEBSITE"]);
    // A team that has the most projects makes no more.
    let full = TempDir::new("projects-full");
    let many: Vec<_> =
        (0..MAX_PROJECTS).map(|i| json!({"id": format!("{i:012x}"), "name": format!("P{i}"), "created": 0, "by": "operator"})).collect();
    std::fs::write(full.path().join(PROJECTS), json!({ "projects": many }).to_string()).unwrap();
    let mut store = Store::open(full.path(), crew(full.path()).store()).unwrap();
    let reply = store.team_request(ip("127.0.0.1"), None, Admin::CreateProject { name: "One more".into() }, &|_| None, &|_| false).reply;
    assert!(failed(&reply, "at most"), "{reply:?}");
}

#[test]
fn moving_and_publishing_into_a_project_put_the_file_there() {
    let dir = TempDir::new("projects-move");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (mut ada, _) = open_team(addr, &ada_key).unwrap();
    let site = create(&mut ada, "Website").id;
    let file = publish(&mut ada, "Homepage");
    assert_eq!(request(&mut ada, Admin::MoveFile { file: file.clone(), project: Some(site.clone()) }), AdminReply::Done);
    assert_eq!(project_of(&mut ada, &file).as_ref(), Some(&site));
    let pricing = published(publish_into(&mut ada, "Pricing", Some(&site)));
    assert_eq!(project_of(&mut ada, &pricing).as_ref(), Some(&site));
    let notes = published(publish_into(&mut ada, "Notes", None));
    assert_eq!(project_of(&mut ada, &notes), None);
    // Into a project the team doesn't have: refused, and nothing is published or moved.
    let before = files(&mut ada);
    assert!(failed(&publish_into(&mut ada, "Lost", Some("000000000000")), NO_PROJECT));
    assert!(failed(&request(&mut ada, Admin::MoveFile { file: file.clone(), project: Some("000000000000".into()) }), NO_PROJECT));
    assert_eq!(files(&mut ada), before);
    // Out of its project.
    assert_eq!(request(&mut ada, Admin::MoveFile { file: file.clone(), project: None }), AdminReply::Done);
    assert_eq!(project_of(&mut ada, &file), None);
    // A file that isn't on the team list isn't moved.
    let unlisted = match operator(dir.path(), addr, Admin::Publish { name: "Private".into(), snapshot: snapshot("Private") }) {
        AdminReply::Published { file, .. } => file.id,
        other => panic!("not published: {other:?}"),
    };
    assert!(failed(&request(&mut ada, Admin::MoveFile { file: unlisted.clone(), project: Some(site.clone()) }), NOT_TEAM_FILE));
    assert!(!kept(dir.path()).contains(&unlisted));
    // The server key publishes into a project too: a team file, without share links.
    let brand =
        published(operator(dir.path(), addr, Admin::PublishInto { name: "Brand".into(), snapshot: snapshot("Brand"), project: Some(site.clone()) }));
    assert_eq!(project_of(&mut ada, &brand), Some(site));
    assert_eq!(std::fs::read_to_string(dir.path().join("files").join(&brand).join("links.json")).unwrap().trim(), "[]");
}

#[test]
fn removing_a_project_leaves_its_files_in_no_project() {
    let dir = TempDir::new("projects-remove");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (mut ada, _) = open_team(addr, &ada_key).unwrap();
    let site = create(&mut ada, "Website").id;
    let home = published(publish_into(&mut ada, "Homepage", Some(&site)));
    let pricing = published(publish_into(&mut ada, "Pricing", Some(&site)));
    assert_eq!(request(&mut ada, Admin::RemoveProject { id: site }), AdminReply::Done);
    let listed = files(&mut ada);
    assert_eq!((listed.get(&home).map(|f| &f.1), listed.get(&pricing).map(|f| &f.1)), (Some(&None), Some(&None)), "still listed, in no project");
    let on_disk = kept(dir.path());
    assert!(!on_disk.contains(&home) && !on_disk.contains(&pricing), "{on_disk}");
}

#[test]
fn removing_a_file_forgets_its_project() {
    let dir = TempDir::new("projects-file-gone");
    let server = crate::start(&crew(dir.path())).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (mut ada, _) = open_team(addr, &ada_key).unwrap();
    let site = create(&mut ada, "Website").id;
    let home = published(publish_into(&mut ada, "Homepage", Some(&site)));
    let kept_too = published(publish_into(&mut ada, "Pricing", Some(&site)));
    assert!(kept(dir.path()).contains(&home));
    assert_eq!(request(&mut ada, Admin::Remove { file: home.clone() }), AdminReply::Done);
    assert!(!kept(dir.path()).contains(&home));
    assert!(!files(&mut ada).contains_key(&home));
    assert_eq!(project_of(&mut ada, &kept_too), Some(site), "the others stay in it");
}

#[test]
fn projects_survive_a_restart() {
    let dir = TempDir::new("projects-restart");
    let (ada_key, site, file) = {
        let server = crate::start(&crew(dir.path())).unwrap();
        let addr = server.addr();
        let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
        let (mut ada, _) = open_team(addr, &ada_key).unwrap();
        let site = create(&mut ada, "Website");
        let file = published(publish_into(&mut ada, "Homepage", Some(&site.id)));
        (ada_key, site, file)
    };
    let server = crate::start(&crew(dir.path())).unwrap();
    let (mut ada, _) = open_team(server.addr(), &ada_key).unwrap();
    let (_, projects) = listing(&mut ada);
    assert_eq!(projects, std::slice::from_ref(&site));
    assert_eq!(project_of(&mut ada, &file), Some(site.id));
}

#[test]
fn from_names_moves_named_files_into_projects_and_its_dry_run_changes_nothing() {
    let dir = TempDir::new("projects-from-names");
    let cfg = crew(dir.path());
    let run = |command: Command| cli::run(&Cli { config: cfg.clone(), command });
    let server = crate::start(&cfg).unwrap();
    let addr = server.addr();
    let (ada_key, _) = member(dir.path(), addr, "Ada", Access::Edit, true);
    let (mut ada, _) = open_team(addr, &ada_key).unwrap();
    // Through the running server: "App" is there already; one file is in it.
    assert!(run(Command::CreateProject { name: "App".into() }).unwrap().contains("App"));
    let app = listing(&mut ada).1.remove(0).id;
    let old = publish(&mut ada, "Old · Thing");
    assert_eq!(request(&mut ada, Admin::MoveFile { file: old.clone(), project: Some(app.clone()) }), AdminReply::Done);
    let home = publish(&mut ada, "Website · Home");
    let pricing = publish(&mut ada, "website · Pricing");
    let login = publish(&mut ada, "app · Login");
    let loose = publish(&mut ada, "Loose");
    let before = (files(&mut ada), names(&mut ada));
    let dry = run(Command::ProjectsFromNames { dry_run: true }).unwrap();
    assert!(dry.contains("Would move 3 files") && dry.contains("Would make project Website."), "{dry}");
    assert_eq!((files(&mut ada), names(&mut ada)), before, "a dry run changes nothing");
    let done = run(Command::ProjectsFromNames { dry_run: false }).unwrap();
    assert!(done.contains("Moved 3 files"), "{done}");
    // One new project for both spellings; the one there is kept for its own.
    let (_, projects) = listing(&mut ada);
    assert_eq!(projects.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["App", "Website"]);
    let site = projects.iter().find(|p| p.name == "Website").map(|p| p.id.clone());
    let after = files(&mut ada);
    assert_eq!(after[&home], ("Home".to_string(), site.clone()));
    assert_eq!(after[&pricing], ("Pricing".to_string(), site));
    assert_eq!(after[&login], ("Login".to_string(), Some(app.clone())));
    assert_eq!(after[&loose], ("Loose".to_string(), None), "no project in its name");
    assert_eq!(after[&old], ("Old · Thing".to_string(), Some(app)), "already in a project");
    assert!(run(Command::Projects).unwrap().contains("Website"));
    assert!(run(Command::ProjectsFromNames { dry_run: false }).unwrap().contains("nothing to do"));
}

#[test]
fn from_names_on_the_data_directory_makes_more_changes_than_an_address_may_at_once() {
    let dir = TempDir::new("projects-from-names-many");
    let cfg = crew(dir.path());
    let run = |command: Command| cli::run(&Cli { config: cfg.clone(), command });
    // More moves (and renames) than the address may make at once.
    let n = 70;
    {
        let mut store = Store::open(dir.path(), cfg.store()).unwrap();
        for i in 0..n {
            let name = format!("Big · Part {i}");
            store.publish_member("operator", &name, &snapshot(&name)).unwrap();
        }
    }
    assert!(n > crate::abuse::ADMIN_PER_MINUTE as usize);
    let done = run(Command::ProjectsFromNames { dry_run: false }).unwrap();
    assert!(done.contains(&format!("Moved {n} files")), "{done}");
    let mut store = Store::open(dir.path(), cfg.store()).unwrap();
    let AdminReply::TeamProjects { files, projects, .. } =
        store.team_request(ip("127.0.0.1"), None, Admin::TeamProjects, &|_| None, &|_| false).reply
    else {
        panic!("no projects")
    };
    assert_eq!(projects.len(), 1);
    assert!(files.iter().all(|f| f.project.as_ref() == Some(&projects[0].id) && f.team.file.name.starts_with("Part ")), "{files:?}");
    drop(store);
    // The other commands, on the directory.
    let id = projects[0].id.clone();
    assert!(run(Command::Projects).unwrap().contains(&format!("{id}  Big")));
    assert!(run(Command::RenameProject { id: id.clone(), name: "Huge".into() }).is_ok());
    let file = files[0].team.file.id.clone();
    assert!(run(Command::MoveFile { file, project: None }).unwrap().contains("no project"));
    assert!(run(Command::RemoveProject { id }).is_ok());
    assert!(run(Command::Projects).unwrap().contains(&format!("{n} files of the team list in no project")));
}

#[test]
fn without_members_projects_are_refused() {
    let dir = TempDir::new("projects-no-members");
    let server = crate::start(&Config { team_files: "edit".into(), ..config(dir.path()) }).unwrap();
    let addr = server.addr();
    for req in [Admin::TeamProjects, Admin::CreateProject { name: "Website".into() }] {
        assert!(failed(&operator(dir.path(), addr, req.clone()), NO_PROJECTS), "{req:?}");
        assert!(failed(&ask(addr, req.clone()), NO_PROJECTS), "{req:?}");
    }
    assert!(!dir.path().join(PROJECTS).exists());
    // With members, a connection without a member's key gets none either.
    let crew_dir = TempDir::new("projects-no-key");
    let server = crate::start(&crew(crew_dir.path())).unwrap();
    assert!(failed(&ask(server.addr(), Admin::TeamProjects), MEMBERS_ONLY));
}

#[test]
fn a_damaged_project_list_is_reported_and_never_written_over() {
    let dir = TempDir::new("projects-damaged");
    std::fs::write(dir.path().join(PROJECTS), b"{ not json").unwrap();
    let mut store = Store::open(dir.path(), crew(dir.path()).store()).unwrap();
    assert!(store.problems().iter().any(|p| p.contains(PROJECTS)));
    let mut ask = |req: Admin| store.team_request(ip("127.0.0.1"), None, req, &|_| None, &|_| false).reply;
    assert!(failed(&ask(Admin::CreateProject { name: "Website".into() }), "can't be read"));
    assert!(failed(&ask(Admin::TeamProjects), "can't be read"));
    let file = store.publish_member("operator", "Homepage", &snapshot("Homepage")).unwrap().id;
    store.remove(&file).unwrap();
    assert_eq!(std::fs::read(dir.path().join(PROJECTS)).unwrap(), b"{ not json");
}
