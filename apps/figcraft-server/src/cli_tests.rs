//! The command line: parsing (flags over the config file), and managing a data directory both
//! on its own and through the server running on it.

use figcraft_collab::Replica;
use figcraft_collab::message::{Access, Admin, AdminReply};
use figcraft_doc::Document;

use crate::cli::{self, Cli, Command, Sort, date, parse, parse_env};
use crate::config::Config;
use crate::store::{BUSY_ADMIN, Store};
use crate::test_util::{TempDir, config};

fn args(s: &[&str]) -> Vec<String> {
    s.iter().map(ToString::to_string).collect()
}

fn run(dir: &std::path::Path, command: Command) -> Result<String, String> {
    cli::run(&Cli { config: config(dir), command })
}

/// A data directory with one published file: its id.
fn with_file(dir: &std::path::Path) -> String {
    let mut store = Store::open(dir, config(dir).store()).unwrap();
    let snapshot = Replica::new(Document::new("Board")).snapshot().unwrap();
    store.publish("Board", &snapshot).unwrap().0.id
}

#[test]
fn parsing() {
    let c = parse(&[]).unwrap();
    assert_eq!(c.command, Command::Serve);
    assert_eq!(c.config, Config::default());
    let c = parse(&args(&["serve", "--listen", "0.0.0.0:47900", "--data", "d", "--public-url", "wss://f.example.com/live/"])).unwrap();
    assert_eq!((c.config.listen.as_str(), c.config.data.to_str()), ("0.0.0.0:47900", Some("d")));
    assert_eq!(
        parse(&args(&["links", "create", "f1", "--access", "view", "--label", "Client"])).unwrap().command,
        Command::CreateLink { file: "f1".into(), access: Access::View, label: "Client".into(), expires: None }
    );
    // An expiry: a day opens through it (UTC), a time is exact.
    let expiring = |at: &str| match parse(&args(&["links", "create", "f1", "--access", "view", "--expires", at])).map(|c| c.command) {
        Ok(Command::CreateLink { expires, .. }) => expires.map(date),
        other => panic!("{other:?}"),
    };
    assert_eq!(expiring("2027-01-31").as_deref(), Some("2027-02-01 00:00 UTC"));
    assert_eq!(expiring("2027-01-31T18:30:00+01:00").as_deref(), Some("2027-01-31 17:30 UTC"));
    for bad in ["tomorrow", "31/01/2027", "1960-01-01", ""] {
        assert!(parse(&args(&["links", "create", "f1", "--access", "view", "--expires", bad])).unwrap_err().contains("--expires"), "{bad}");
    }
    assert_eq!(parse(&args(&["files"])).unwrap().command, Command::Files { sort: Sort::Id });
    assert_eq!(
        parse(&args(&["files", "add", "d.figcraft", "--name", "Home"])).unwrap().command,
        Command::AddFile { path: "d.figcraft".into(), name: Some("Home".into()) }
    );
    assert_eq!(parse(&args(&["key", "--rotate"])).unwrap().command, Command::Key { rotate: true });
    assert_eq!(parse(&args(&["-h"])).unwrap().command, Command::Help);
    for bad in
        [&["--nope"][..], &["links", "create", "f1"], &["--listen", "nowhere"], &["--listen"], &["frobnicate"], &["--public-url", "ws://h/?key=k"]]
    {
        assert!(parse(&args(bad)).is_err(), "{bad:?}");
    }
    // A config file, with flags over it; unknown keys are errors.
    let dir = TempDir::new("cli-config");
    let file = dir.path().join("server.toml");
    std::fs::write(&file, "listen = \"0.0.0.0:47901\"\nmax_files = 7\ncompact_after = 50\n").unwrap();
    let c = parse(&args(&["--config", file.to_str().unwrap(), "--listen", "127.0.0.1:1"])).unwrap();
    assert_eq!((c.config.listen.as_str(), c.config.max_files, c.config.compact_after), ("127.0.0.1:1", 7, 50));
    std::fs::write(&file, "max_files = 0\n").unwrap();
    assert!(parse(&args(&["--config", file.to_str().unwrap()])).unwrap_err().contains("max_files"));
    std::fs::write(&file, "colour = \"blue\"\n").unwrap();
    assert!(parse(&args(&["--config", file.to_str().unwrap()])).is_err());
}

#[test]
fn managing_a_directory_on_its_own() {
    let dir = TempDir::new("cli-offline");
    let file = with_file(dir.path());
    let list = run(dir.path(), Command::Files { sort: Sort::Id }).unwrap();
    assert!(list.contains(&file) && list.contains("Board"), "{list}");
    let made = run(dir.path(), Command::CreateLink { file: file.clone(), access: Access::View, label: "Client".into(), expires: None }).unwrap();
    assert!(made.contains("New view link") && made.contains(&format!("file={file}&token=")), "{made}");
    assert!(!made.contains("stops opening"), "{made}");
    let soon = crate::store::now() + 86_400;
    let expiring = Command::CreateLink { file: file.clone(), access: Access::View, label: "Agency".into(), expires: Some(soon) };
    assert!(run(dir.path(), expiring).unwrap().contains(&format!("It stops opening at {}.", date(soon))));
    let past = Command::CreateLink { file: file.clone(), access: Access::View, label: String::new(), expires: Some(1) };
    assert!(run(dir.path(), past).unwrap_err().contains("in the past"));
    let links = run(dir.path(), Command::Links { file: file.clone() }).unwrap();
    assert_eq!(links.lines().count(), 5, "a header and four links: {links}");
    let row = |label: &str| links.lines().find(|l| l.contains(label)).unwrap().to_string();
    assert!(row("Agency").contains(&date(soon)) && row("Client").contains("never"), "{links}");
    let id = links.lines().find(|l| l.contains("Client")).and_then(|l| l.split_whitespace().next()).unwrap().to_string();
    run(dir.path(), Command::Revoke { file: file.clone(), link: id.clone() }).unwrap();
    assert!(run(dir.path(), Command::Revoke { file: file.clone(), link: id }).unwrap_err().contains("no such link"));
    // The key: printed as the address to publish to; replaced on request.
    let key = run(dir.path(), Command::Key { rotate: false }).unwrap();
    assert!(key.contains("ws://127.0.0.1:") && key.contains("?key="), "{key}");
    let rotated = run(dir.path(), Command::Key { rotate: true }).unwrap();
    assert_ne!(key.lines().nth(1), rotated.lines().nth(2));
    run(dir.path(), Command::RemoveFile { file: file.clone() }).unwrap();
    assert!(run(dir.path(), Command::Files { sort: Sort::Id }).unwrap().contains("No files yet"));
    assert!(run(dir.path(), Command::Links { file }).is_err());
}

#[test]
fn managing_through_the_running_server() {
    let dir = TempDir::new("cli-online");
    let file = with_file(dir.path());
    let mut server = crate::start(&config(dir.path())).unwrap();
    // The directory is the server's now: commands ask it.
    let made = run(dir.path(), Command::CreateLink { file: file.clone(), access: Access::Edit, label: "Team".into(), expires: None }).unwrap();
    assert!(made.contains(&format!("host={}", server.addr())), "links name the running server: {made}");
    let links = run(dir.path(), Command::Links { file: file.clone() }).unwrap();
    assert!(links.contains("Team"), "{links}");
    let id = links.lines().find(|l| l.contains("Team")).and_then(|l| l.split_whitespace().next()).unwrap().to_string();
    assert!(run(dir.path(), Command::Revoke { file: file.clone(), link: id }).unwrap().contains("Revoked"));
    assert!(run(dir.path(), Command::Files { sort: Sort::Id }).unwrap().contains("Board"));
    assert!(run(dir.path(), Command::Key { rotate: true }).unwrap_err().contains("stop the server"));
    assert!(run(dir.path(), Command::Key { rotate: false }).unwrap().contains(&format!("ws://{}/?key=", server.addr())));
    server.stop();
    // Stopped: the directory is free again.
    assert!(run(dir.path(), Command::Files { sort: Sort::Id }).unwrap().contains("Board"));
}

#[test]
fn adding_a_file_from_disk() {
    let dir = TempDir::new("cli-add");
    let design = dir.path().join("Landing page.figcraft");
    figcraft_format::save_file(&Document::new("Landing"), &design, None).unwrap();
    let add = |name: Option<&str>| run(dir.path(), Command::AddFile { path: design.clone(), name: name.map(str::to_string) });
    // On the directory: named after the file.
    let out = add(None).unwrap();
    assert!(out.contains("Landing page") && out.contains("New edit link") && out.contains("New view link"), "{out}");
    // Through the running server, with the name given.
    let mut server = crate::start(&config(dir.path())).unwrap();
    let out = add(Some("Pricing")).unwrap();
    assert!(out.contains(&format!("host={}", server.addr())), "links name the running server: {out}");
    let list = run(dir.path(), Command::Files { sort: Sort::Id }).unwrap();
    assert!(list.contains("Landing page") && list.contains("Pricing"), "{list}");
    server.stop();
    // Not a design: refused, nothing kept.
    std::fs::write(&design, b"not a design").unwrap();
    assert!(add(None).unwrap_err().contains("can't open"));
    assert_eq!(run(dir.path(), Command::Files { sort: Sort::Id }).unwrap().lines().count(), 3, "a header and two files");
}

#[test]
fn dates() {
    assert_eq!(date(0), "1970-01-01 00:00 UTC");
    assert_eq!(date(951_782_400), "2000-02-29 00:00 UTC");
    assert_eq!(date(1_791_986_580), "2026-10-14 14:03 UTC");
}

#[test]
fn the_environment_overrides_the_config_file_and_flags_override_it() {
    let dir = TempDir::new("env");
    let file = dir.path().join("server.toml");
    std::fs::write(&file, "listen = \"127.0.0.1:1\"\npublic_url = \"wss://file.example.com/\"\nmax_files = 5\n").unwrap();
    let file = file.to_str().unwrap();
    let env = |name: &str| {
        let value = match name {
            "FIGCRAFT_SERVER_LISTEN" => "0.0.0.0:47900",
            "FIGCRAFT_SERVER_PUBLIC_URL" => "wss://env.example.com/",
            "FIGCRAFT_SERVER_TRUSTED_PROXY" => "10.0.0.1",
            "FIGCRAFT_SERVER_MAX_FILE_MB" => "8",
            "FIGCRAFT_SERVER_OPEN_PUBLISH" => "true",
            "FIGCRAFT_SERVER_IDLE_DAYS" => "0.5",
            // Another program's variable with the same prefix is left alone.
            "FIGCRAFT_SERVER_KEY" => "not a setting",
            _ => return None,
        };
        Some(value.to_string())
    };
    let c = parse_env(&args(&["--config", file]), env).unwrap().config;
    assert_eq!((c.listen.as_str(), c.public_url.as_deref()), ("0.0.0.0:47900", Some("wss://env.example.com/")));
    assert_eq!((c.trusted_proxy.as_deref(), c.max_file_mb, c.open_publish), (Some("10.0.0.1"), Some(8), true));
    assert!(c.idle_days < 1.0);
    assert_eq!(c.max_files, 5, "a key without its variable keeps the file's value");
    assert!(c.check().is_ok());
    let c = parse_env(&args(&["--config", file, "--listen", "127.0.0.1:2"]), env).unwrap().config;
    assert_eq!(c.listen, "127.0.0.1:2", "flags win");
    // Empty counts as unset.
    let c = parse_env(&args(&["--config", file]), |name| (name == "FIGCRAFT_SERVER_LISTEN").then(|| " ".to_string())).unwrap().config;
    assert_eq!(c.listen, "127.0.0.1:1");
    // A value that isn't one is an error naming the variable.
    let bad = |name: &str| (name == "FIGCRAFT_SERVER_MAX_FILES").then(|| "many".to_string());
    let e = parse_env(&args(&[]), bad).unwrap_err();
    assert!(e.contains("FIGCRAFT_SERVER_MAX_FILES"), "{e}");
    // Help and version still answer.
    assert_eq!(parse_env(&args(&["--help"]), bad).unwrap().command, Command::Help);
    assert_eq!(parse_env(&args(&["--version"]), bad).unwrap().command, Command::Version);
}

#[test]
fn healthcheck_needs_a_server_answering() {
    let dir = TempDir::new("healthcheck");
    let mut server = crate::start(&config(dir.path())).unwrap();
    let cfg = Config { listen: server.addr().to_string(), ..config(dir.path()) };
    let check = || cli::run(&Cli { config: cfg.clone(), command: Command::Healthcheck });
    assert!(check().is_ok());
    server.stop();
    assert!(check().is_err());
}

#[test]
fn parsing_the_members_commands() {
    let team = |name: &str| (name == "FIGCRAFT_SERVER_TEAM_FILES").then(|| "edit".to_string());
    let parsed = |a: &[&str]| parse_env(&args(a), team).map(|c| c.command);
    assert_eq!(
        parsed(&["members", "invite", "--access", "view", "--admin", "--uses", "0", "--days", "7", "--label", "Agency", "--members"]),
        Ok(Command::Invite { access: Access::View, admin: true, uses: 0, days: Some(7), label: "Agency".into() })
    );
    assert_eq!(
        parsed(&["members", "invite", "--members"]),
        Ok(Command::Invite { access: Access::Edit, admin: false, uses: 1, days: None, label: String::new() }),
        "one person, to edit, unless told"
    );
    assert_eq!(
        parsed(&["members", "set", "a1", "--no-admin", "--members"]),
        Ok(Command::SetMember { id: "a1".into(), access: None, admin: Some(false) })
    );
    assert_eq!(parsed(&["members", "device-link", "a1", "--days", "3", "--members"]), Ok(Command::DeviceLink { id: "a1".into(), days: Some(3) }));
    for bad in
        [&["members", "set", "a1", "--members"][..], &["members", "invite", "--days", "0", "--members"], &["members", "invite", "--uses", "-1"]]
    {
        assert!(parsed(bad).is_err(), "{bad:?}");
    }
    let c = parse_env(&args(&["--members", "--team-name", "Studio"]), team).unwrap().config;
    assert!(c.members && c.team_name == "Studio");
    assert!(parse_env(&args(&["--members"]), |_| None).unwrap_err().contains("team_files"), "members need a team list");
}

#[test]
fn parsing_the_projects_commands() {
    let team = |name: &str| (name == "FIGCRAFT_SERVER_TEAM_FILES").then(|| "edit".to_string());
    let parsed = |a: &[&str]| parse_env(&args(a), team).map(|c| c.command);
    assert_eq!(parsed(&["projects", "move", "f1", "none", "--members"]), Ok(Command::MoveFile { file: "f1".into(), project: None }));
    assert_eq!(
        parsed(&["projects", "move", "f1", "0a1b2c3d4e5f", "--members"]),
        Ok(Command::MoveFile { file: "f1".into(), project: Some("0a1b2c3d4e5f".into()) })
    );
    assert_eq!(parsed(&["projects", "from-names", "--members"]), Ok(Command::ProjectsFromNames { dry_run: false }));
    assert_eq!(parsed(&["projects", "from-names", "--dry-run", "--members"]), Ok(Command::ProjectsFromNames { dry_run: true }));
    for bad in [&["projects", "create", "--members"][..], &["projects", "move", "f1", "--members"], &["projects", "rename", "p1", "--members"]] {
        assert!(parsed(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn parsing_the_private_and_archive_commands() {
    let team = |name: &str| (name == "FIGCRAFT_SERVER_TEAM_FILES").then(|| "edit".to_string());
    let parsed = |a: &[&str]| parse_env(&args(a), team).map(|c| c.command);
    assert_eq!(
        parsed(&["files", "private", "f1", "0a1b2c3d4e5f", "--members"]),
        Ok(Command::SetPrivate { file: "f1".into(), member: Some("0a1b2c3d4e5f".into()) })
    );
    assert_eq!(parsed(&["files", "private", "f1", "off", "--members"]), Ok(Command::SetPrivate { file: "f1".into(), member: None }));
    assert_eq!(parsed(&["files", "archive", "f1", "on", "--members"]), Ok(Command::SetArchived { file: "f1".into(), archived: true }));
    assert_eq!(parsed(&["files", "archive", "f1", "off", "--members"]), Ok(Command::SetArchived { file: "f1".into(), archived: false }));
    for bad in
        [&["files", "private", "f1", "--members"][..], &["files", "archive", "f1", "--members"], &["files", "archive", "f1", "yes", "--members"]]
    {
        assert!(parsed(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn managing_the_team_from_the_command_line() {
    let dir = TempDir::new("cli-members");
    let cfg = crate::members_tests::crew(dir.path());
    let run = |command: Command| cli::run(&Cli { config: cfg.clone(), command });
    let code_of = |out: &str| out.lines().find_map(|l| l.trim().strip_prefix("Code:")).map(|c| c.trim().to_string()).unwrap();
    // On the directory: an invitation for the first admin, its code and both links.
    let first = run(Command::Invite { access: Access::Edit, admin: true, uses: 1, days: Some(7), label: "Ada".into() }).unwrap();
    let code = code_of(&first);
    assert!(
        first.contains(&format!("&invite={code}")) && first.contains("https://figcraft.example.com/app/#team=figcraft%3A%2F%2Fteam%3Fserver%3D"),
        "{first}"
    );
    // Through the running server: she joins with it, and the commands ask the server.
    let mut server = crate::start(&cfg).unwrap();
    let addr = server.addr();
    let ada = crate::members_tests::redeem(addr, &code, "Ada").unwrap().team.me;
    let list = run(Command::Members).unwrap();
    assert!(list.contains(&ada.id) && list.contains("Ada"), "{list}");
    // A link to one more device of hers, for both the app and the browser: it signs in as her.
    let device = run(Command::DeviceLink { id: ada.id.clone(), days: Some(3) }).unwrap();
    let code = code_of(&device);
    assert!(device.contains(&format!("&invite={code}&device=1")) && device.contains(&format!("%26invite%3D{code}%26device%3D1")), "{device}");
    assert_eq!(crate::members_tests::redeem(addr, &code, "").unwrap().team.me.id, ada.id);
    let second = run(Command::Invite { access: Access::View, admin: false, uses: 1, days: None, label: "Bob".into() }).unwrap();
    let code = code_of(&second);
    assert!(second.contains(&format!("figcraft://team?server=ws://{addr}/&invite={code}")), "links name the running server: {second}");
    assert!(run(Command::Invites).unwrap().contains("Bob"));
    let bob = crate::members_tests::redeem(addr, &code, "Bob").unwrap().team.me;
    assert!(run(Command::Invites).unwrap().contains("No invitations"), "used up");
    // The server key always manages the team: it may demote even the last admin.
    let demoted = run(Command::SetMember { id: ada.id.clone(), access: None, admin: Some(false) }).unwrap();
    assert!(demoted.contains("edit access") && !demoted.contains("admin"), "{demoted}");
    assert!(run(Command::SetMember { id: bob.id.clone(), access: Some(Access::Comment), admin: None }).unwrap().contains("comment access"));
    run(Command::RenameMember { id: bob.id.clone(), name: "Robert".into() }).unwrap();
    assert!(run(Command::Members).unwrap().contains("Robert"));
    assert!(run(Command::RemoveMember { id: bob.id.clone() }).unwrap().contains("Removed"));
    assert!(!run(Command::Members).unwrap().contains(&bob.id));
    server.stop();
}

#[test]
fn an_invitation_names_the_servers_certificate_as_its_links_do() {
    let dir = TempDir::new("cli-members-cert");
    let pin = "A".repeat(43);
    let public = format!("wss://figcraft.example.com/?cert={pin}");
    let cfg = Config { public_url: Some(public), ..crate::members_tests::crew(dir.path()) };
    let out =
        cli::run(&Cli { config: cfg, command: Command::Invite { access: Access::View, admin: false, uses: 1, days: None, label: String::new() } })
            .unwrap();
    assert!(out.contains(&format!("figcraft://team?server=wss://figcraft.example.com:443/&cert={pin}&invite=")), "{out}");
    assert!(out.contains(&format!("cert%3D{pin}%26invite%3D")), "the browser link carries it too: {out}");
}

/// Changes the server turns away for good fail, and those it made keep their replies: `projects
/// from-names` then renames the files it moved and reports the rest, so none is left in its
/// project under its old name.
#[test]
fn changes_still_turned_away_fail_and_those_made_keep_their_replies() {
    let busy = || AdminReply::Failed { reason: BUSY_ADMIN.into() };
    let moves: Vec<Admin> = (0..3).map(|i| Admin::MoveFile { file: format!("f{i}"), project: None }).collect();
    // Room for one change, then none.
    let mut full = false;
    let replies = cli::retried(moves, |round| {
        Ok((round.iter().map(|_| if std::mem::replace(&mut full, true) { busy() } else { AdminReply::Done }).collect(), false))
    });
    assert_eq!(replies, Ok(vec![AdminReply::Done, busy(), busy()]));
}
