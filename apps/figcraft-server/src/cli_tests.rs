//! The command line: parsing (flags over the config file), and managing a data directory both
//! on its own and through the server running on it.

use figcraft_collab::Replica;
use figcraft_collab::message::{Access, ServerReads};
use figcraft_doc::Document;

use crate::cli::{self, Cli, Command, Sort, date, parse, parse_env};
use crate::config::Config;
use crate::store::Store;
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
fn file_usage_agrees_with_the_store_online_and_offline() {
    let dir = TempDir::new("cli-usage");
    let usage = || {
        let args = args(&["files", "usage", "--data", dir.path().to_str().unwrap()]);
        cli::run(&parse_env(&args, |_| None).unwrap()).unwrap()
    };
    let bytes = {
        let mut store = Store::open(dir.path(), config(dir.path()).store()).unwrap();
        let snapshot = Replica::new(Document::new("Board")).snapshot().unwrap();
        let first = store.publish("Private title", &snapshot).unwrap().0;
        let second = store.publish("Other title", &snapshot).unwrap().0;
        first.bytes + second.bytes
    };
    let mut server = crate::start(&config(dir.path())).unwrap();
    let report = usage();
    assert!(report.contains("2 files") && report.contains(&format!("{bytes} bytes")), "{report}");
    assert!(!report.contains("Private title") && !report.contains("Other title"));
    server.stop();
    assert_eq!(usage(), report);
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

/// The CLI publish request strips token properties unless the daemon proved it reads them
/// (its `ReadyGuid` handshake answer): a pre-token daemon receives a snapshot it can decode,
/// a capable one receives the publisher's tokens untouched.
#[test]
fn a_publish_request_strips_tokens_unless_the_daemon_proved_it_reads_them() {
    use figcraft_collab::change::Prop;
    use figcraft_collab::message::Admin;
    let mut doc = Document::new("Up");
    let page = doc.first_page().unwrap();
    doc.create(page, figcraft_doc::NodeKind::Rectangle, "R", 0.0, 0.0, 10.0, 10.0).unwrap();
    let snapshot = || Replica::new(doc.clone()).snapshot().unwrap();
    let has_guid = |admin: &Admin| match admin {
        Admin::Publish { snapshot, .. } => snapshot.iter().any(|c| match c {
            figcraft_collab::Change::Create { props, .. } => props.iter().any(|(p, _)| *p == Prop::Guid),
            figcraft_collab::Change::Set { prop, .. } => *prop == Prop::Guid,
            _ => false,
        }),
        _ => false,
    };
    let tokens = ServerReads { node_guid: true, repeat: false };
    assert!(!has_guid(&cli::publish_request("Up", snapshot(), ServerReads::default()).unwrap()), "unproven daemon: stripped");
    assert!(has_guid(&cli::publish_request("Up", snapshot(), tokens).unwrap()), "proven daemon: tokens ride along");
}

/// A daemon that didn't say it reads repeats isn't sent a repeated group: it couldn't decode the
/// property, and dropping it would publish another drawing.
#[test]
fn a_publish_request_with_a_repeat_needs_a_daemon_that_reads_repeats() {
    let mut doc = Document::new("Up");
    let page = doc.first_page().unwrap();
    let g = doc.create(page, figcraft_doc::NodeKind::Group, "G", 0.0, 0.0, 10.0, 10.0).unwrap();
    doc.node_mut(g).unwrap().repeat = Some(Box::new(figcraft_doc::Repeat { kind: figcraft_doc::RepeatKind::Radial, count: 8, offset: 20.0 }));
    let snapshot = || Replica::new(doc.clone()).snapshot().unwrap();
    assert!(cli::publish_request("Up", snapshot(), ServerReads { node_guid: true, repeat: false }).is_err(), "an older daemon is refused");
    assert!(cli::publish_request("Up", snapshot(), ServerReads::ALL).is_ok(), "a daemon that reads repeats takes it");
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
