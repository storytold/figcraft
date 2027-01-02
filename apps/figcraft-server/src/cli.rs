//! The command line: `figcraft-server` serves; `key`, `files`, `links` and `plugins` manage the
//! data directory. When a server is running on the directory they ask it (so revoking a link
//! disconnects whoever joined with it at once); otherwise they change the directory themselves.

use std::fmt::Write as _;
use std::io::{Read as _, Write as _};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use figcraft_collab::change::Prop;
use figcraft_collab::message::{Access, Admin, AdminReply, FileRow, LinkInfo, NewLink, PluginEntry, PluginReply, PluginReq, ReportInfo, ServerReads};
use figcraft_collab::{Change, Replica};
use figcraft_collab_net::hub::Backend;
use figcraft_collab_net::{Endpoint, Invite, manage};
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::disk;
use crate::store::{self, KEY, Store};

/// Where a running server says it listens.
pub const SERVER_JSON: &str = "server.json";

pub const USAGE: &str = "\
figcraft-server: FigCraft's collaboration server (files, share links, live sessions)

Usage:
  figcraft-server [serve] [--listen ADDR] [--data DIR] [--public-url URL] [--config FILE]
  figcraft-server key [--rotate]                 the address to publish to, with the server key
  figcraft-server check                          check the settings (after editing the --config file)
  figcraft-server healthcheck                    exit 0 if the server on the listen address answers /healthz
  figcraft-server files [list] [--sort size|age|idle]  the files kept (biggest, oldest or longest unopened first)
  figcraft-server files usage                    total files and storage used by snapshots and logs
  figcraft-server files add PATH [--name TEXT]   publish a .figcraft file (prints its id and an edit and a view link)
  figcraft-server files remove FILE              remove a file and its links for good
  figcraft-server links list FILE                a file's share links
  figcraft-server links create FILE --access edit|comment|view [--label TEXT] [--expires DAY|TIME]
                                                 a new link; with --expires it stops opening after
                                                 that day (2027-01-31, UTC) or at that time
                                                 (2027-01-31T18:00:00Z)
  figcraft-server links revoke FILE LINK         revoke a link (whoever joined with it is disconnected)
  figcraft-server plugins [list]                 the plugin directory: every plugin and its versions
  figcraft-server plugins remove ID [--version V]  unpublish a plugin (every version, or one)
  figcraft-server plugins clear-ratings ID       forget every rating of a plugin
  figcraft-server reports                        what people reported about files
  figcraft-server block-ip IP                    refuse an address (an IPv6 address: its /64) and drop its connections
  figcraft-server unblock-ip IP                  accept an address again
  figcraft-server blocked                        the blocked addresses

Options (also keys of the --config TOML file):
  --listen ADDR       where to listen (default 127.0.0.1:47900; 0.0.0.0:47900 for every network)
  --data DIR          the data directory (default ./figcraft-data)
  --public-url URL    how links name the server behind a reverse proxy (wss://host/path/)
  --config FILE       settings: listen, data, public_url, max_files, max_file_mb, max_links,
                      max_connections, max_people, compact_after, compact_mb, max_log_mb,
                      max_plugins, max_plugin_mb, max_plugins_mb, team_files, team_publish,
                      web_url;
                      for a public server: open_publish,
                      operator_contact, terms_url, trusted_proxy, idle_days, max_total_mb,
                      max_files_per_ip, max_mb_per_ip, max_connections_per_ip,
                      connects_per_minute, publishes_per_hour, messages_per_second
  -h, --help          this text
  -V, --version       the version

Logs go to standard output (RUST_LOG=debug for more); they never contain keys, tokens or file contents.
GET /healthz on the same port answers \"ok\" (for uptime checks).
";

/// How `files list` orders the files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    /// By id.
    #[default]
    Id,
    /// Biggest first.
    Size,
    /// Oldest first.
    Age,
    /// Longest unused first.
    Idle,
}

/// What to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Serve,
    Key { rotate: bool },
    Files { sort: Sort },
    FileUsage,
    AddFile { path: PathBuf, name: Option<String> },
    RemoveFile { file: String },
    Links { file: String },
    CreateLink { file: String, access: Access, label: String, expires: Option<u64> },
    Revoke { file: String, link: String },
    Plugins,
    RemovePlugin { id: String, version: Option<String> },
    ClearRatings { id: String },
    Reports,
    Check,
    Healthcheck,
    Block { ip: String },
    Unblock { ip: String },
    Blocked,
    Help,
    Version,
}

/// A parsed command line.
#[derive(Clone, Debug, PartialEq)]
pub struct Cli {
    pub config: Config,
    pub command: Command,
}

/// Read the arguments (after the program name) and the environment.
pub fn parse(args: &[String]) -> Result<Cli, String> {
    parse_env(args, |name| std::env::var(name).ok())
}

/// Read the arguments, with `var` reading an environment variable.
pub fn parse_env(args: &[String], var: impl Fn(&str) -> Option<String>) -> Result<Cli, String> {
    // The config file first, then the environment, then the flags: each overrides the one before.
    let mut config = match args.iter().position(|a| a == "--config") {
        Some(i) => Config::load(Path::new(args.get(i + 1).ok_or("--config needs a file")?))?,
        None => Config::default(),
    };
    // Its error waits until after the flags, so `--help` and `--version` still answer.
    let env = config.apply_env(var);
    let mut words = Vec::new();
    let mut access = None;
    let mut label = String::new();
    let mut expires = None;
    let mut name = None;
    let mut rotate = false;
    let mut version = None;
    let mut sort = Sort::Id;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or_else(|| format!("{name} needs a value"));
        match a.as_str() {
            "-h" | "--help" => return Ok(Cli { config, command: Command::Help }),
            // After `plugins remove ID`: the version to unpublish.
            "--version" if words.first().is_some_and(|w| w == "plugins") => version = Some(value("--version")?),
            "-V" | "--version" => return Ok(Cli { config, command: Command::Version }),
            "--config" => {
                value("--config")?;
            }
            "--listen" => config.listen = value("--listen")?,
            "--data" => config.data = PathBuf::from(value("--data")?),
            "--public-url" => config.public_url = Some(value("--public-url")?),
            "--access" => access = Some(Access::parse(&value("--access")?).ok_or("--access must be edit, comment or view")?),
            "--label" => label = value("--label")?,
            "--expires" => expires = Some(expiry(&value("--expires")?)?),
            "--name" => name = Some(value("--name")?),
            "--rotate" => rotate = true,
            "--sort" => {
                sort = match value("--sort")?.as_str() {
                    "size" => Sort::Size,
                    "age" => Sort::Age,
                    "idle" => Sort::Idle,
                    _ => return Err("--sort must be size, age or idle".into()),
                }
            }
            s if s.starts_with('-') => return Err(format!("unknown option {s}")),
            s => words.push(s.to_string()),
        }
    }
    env?;
    let w: Vec<&str> = words.iter().map(String::as_str).collect();
    let command = match w.as_slice() {
        [] | ["serve"] => Command::Serve,
        ["key"] => Command::Key { rotate },
        ["files"] | ["files", "list"] => Command::Files { sort },
        ["files", "usage"] => Command::FileUsage,
        ["files", "add", path] => Command::AddFile { path: PathBuf::from(path), name },
        ["files", "remove", file] => Command::RemoveFile { file: file.to_string() },
        ["links", "list", file] => Command::Links { file: file.to_string() },
        ["links", "create", file] => {
            Command::CreateLink { file: file.to_string(), access: access.ok_or("links create needs --access edit, comment or view")?, label, expires }
        }
        ["links", "revoke", file, link] => Command::Revoke { file: file.to_string(), link: link.to_string() },
        ["plugins"] | ["plugins", "list"] => Command::Plugins,
        ["plugins", "remove", id] => Command::RemovePlugin { id: id.to_string(), version },
        ["plugins", "clear-ratings", id] => Command::ClearRatings { id: id.to_string() },
        ["reports"] => Command::Reports,
        ["check"] => Command::Check,
        ["healthcheck"] => Command::Healthcheck,
        ["block-ip", ip] => Command::Block { ip: ip.to_string() },
        ["unblock-ip", ip] => Command::Unblock { ip: ip.to_string() },
        ["blocked"] => Command::Blocked,
        _ => return Err(format!("unknown command `{}`", words.join(" "))),
    };
    config.check()?;
    Ok(Cli { config, command })
}

/// `--expires`: a time (`2027-01-31T18:00:00Z`), or a day (`2027-01-31`: the link opens through
/// that day, UTC, and stops at the midnight after it); seconds since 1970.
fn expiry(s: &str) -> Result<u64, String> {
    let s = s.trim();
    let day_after = || chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?.succ_opt();
    let at = match chrono::DateTime::parse_from_rfc3339(s) {
        Ok(t) => Some(t.timestamp()),
        Err(_) => day_after().map(|d| d.and_time(chrono::NaiveTime::MIN).and_utc().timestamp()),
    };
    at.and_then(|t| u64::try_from(t).ok()).ok_or_else(|| format!("--expires must be a day (2027-01-31) or a time (2027-01-31T18:00:00Z), not `{s}`"))
}

/// What a running server writes into its data directory.
#[derive(Debug, Serialize, Deserialize)]
pub struct Running {
    pub listen: SocketAddr,
    pub pid: u32,
}

/// Note where the server listens (for the command line).
pub fn write_running(data: &Path, listen: SocketAddr) -> Result<(), String> {
    let text = serde_json::to_vec_pretty(&Running { listen, pid: std::process::id() }).map_err(|e| e.to_string())?;
    disk::write_atomic(&data.join(SERVER_JSON), &text).map_err(|e| format!("can't write {SERVER_JSON}: {e}"))
}

/// `addr` as something this machine can connect to (the loopback address for "every interface").
fn reachable(addr: SocketAddr) -> SocketAddr {
    match addr.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => SocketAddr::from(([127, 0, 0, 1], addr.port())),
        IpAddr::V6(ip) if ip.is_unspecified() => SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, addr.port())),
        _ => addr,
    }
}

/// How share links and the publish address name the server: `public_url`, else the listen
/// address (this machine's network address for "every interface").
pub fn public_endpoint(cfg: &Config, listen: SocketAddr) -> Result<Endpoint, String> {
    if let Some(e) = cfg.public()? {
        return Ok(e);
    }
    let ip = if listen.ip().is_unspecified() { figcraft_collab_net::lan_ip().unwrap_or(reachable(listen).ip()) } else { listen.ip() };
    Ok(Endpoint::plain(SocketAddr::new(ip, listen.port()).to_string()))
}

/// Run a command other than serving; what to print.
pub fn run(cli: &Cli) -> Result<String, String> {
    let cfg = &cli.config;
    match &cli.command {
        Command::Help => Ok(USAGE.to_string()),
        Command::Version => Ok(format!("figcraft-server {}\n", env!("CARGO_PKG_VERSION"))),
        Command::Serve => Err("serving runs in the foreground: run figcraft-server without a command".into()),
        Command::Key { rotate } => key(cfg, *rotate),
        Command::Files { sort } => match admin(cfg, Admin::Listing)? {
            AdminReply::Listing(files) => Ok(files_table(files, *sort, store::now())),
            other => unexpected(other),
        },
        Command::FileUsage => match admin(cfg, Admin::Files)? {
            AdminReply::Files(files) => {
                let bytes: u128 = files.iter().map(|f| u128::from(f.bytes)).sum();
                let noun = if files.len() == 1 { "file" } else { "files" };
                Ok(format!("{} {noun}, {bytes} bytes in snapshots and logs.\n", files.len()))
            }
            other => unexpected(other),
        },
        // `parse` checked them.
        Command::Check => {
            Ok(format!("The settings are fine{}.\n", if cfg.open_publish { ": open to the public (anyone may publish without the key)" } else { "" }))
        }
        Command::Healthcheck => healthcheck(cfg),
        Command::Reports => match admin(cfg, Admin::Reports)? {
            AdminReply::Reports(reports) => Ok(reports_table(&reports)),
            other => unexpected(other),
        },
        Command::Block { ip } => match admin(cfg, Admin::Block { ip: ip.clone() })? {
            AdminReply::Done => Ok(format!("Blocked {ip}: its connections were dropped and new ones are refused.\n")),
            other => unexpected(other),
        },
        Command::Unblock { ip } => match admin(cfg, Admin::Unblock { ip: ip.clone() })? {
            AdminReply::Done => Ok(format!("Unblocked {ip}.\n")),
            other => unexpected(other),
        },
        Command::Blocked => match admin(cfg, Admin::Blocked)? {
            AdminReply::Blocked(list) if list.is_empty() => Ok("No addresses are blocked.\n".into()),
            AdminReply::Blocked(list) => Ok(list.iter().map(|ip| format!("{ip}\n")).collect()),
            other => unexpected(other),
        },
        Command::AddFile { path, name } => add_file(cfg, path, name.as_deref()),
        Command::RemoveFile { file } => match admin(cfg, Admin::Remove { file: file.clone() })? {
            AdminReply::Done => Ok(format!("Removed file {file} and its links.\n")),
            other => unexpected(other),
        },
        Command::Links { file } => match admin(cfg, Admin::Links { file: file.clone() })? {
            AdminReply::Links(links) => Ok(links_table(&links)),
            other => unexpected(other),
        },
        Command::CreateLink { file, access, label, expires } => match admin(cfg, Admin::create_link(file, *access, label.clone(), *expires))? {
            AdminReply::Link(l) => Ok(new_link(cfg, &l)?),
            other => unexpected(other),
        },
        Command::Revoke { file, link } => match admin(cfg, Admin::Revoke { file: file.clone(), link: link.clone() })? {
            AdminReply::Done => Ok(format!("Revoked link {link}: it no longer joins, and whoever was in the file with it was disconnected.\n")),
            other => unexpected(other),
        },
        Command::Plugins => {
            let reply = directory(cfg, PluginReq::List { query: String::new() })?;
            match reply.clone().listing() {
                Some((entries, _)) => Ok(plugins_table(&entries)),
                None => unexpected_plugins(reply),
            }
        }
        Command::RemovePlugin { id, version } => match directory(cfg, PluginReq::Unpublish { id: id.clone(), version: version.clone() })? {
            PluginReply::Removed(versions) => Ok(format!("Unpublished {id} {}.\n", versions.join(", "))),
            other => unexpected_plugins(other),
        },
        Command::ClearRatings { id } => match directory(cfg, PluginReq::ClearRatings { id: id.clone() })? {
            PluginReply::RatingsCleared(n) => Ok(format!("Cleared {n} rating{} of {id}.\n", if n == 1 { "" } else { "s" })),
            other => unexpected_plugins(other),
        },
    }
}

fn unexpected_plugins(reply: PluginReply) -> Result<String, String> {
    match reply {
        PluginReply::Failed { reason } => Err(reason),
        _ => Err("the server answered something else".into()),
    }
}

/// Do one plugin directory request with the server key: through the running server, or on the
/// data directory.
fn directory(cfg: &Config, req: PluginReq) -> Result<PluginReply, String> {
    match Store::try_open(&cfg.data, cfg.store())? {
        Some(mut store) => Ok(store.directory().handle(true, req).plain()),
        None => {
            let addr = running(&cfg.data)?;
            let key = std::fs::read_to_string(cfg.data.join(KEY)).map_err(|e| format!("can't read the server key: {e}"))?;
            manage::plugins(&Endpoint::plain(addr.to_string()), key.trim(), req, &cfg.net(), Duration::from_secs(5))
        }
    }
}

fn plugins_table(entries: &[PluginEntry]) -> String {
    if entries.is_empty() {
        return "No plugins yet (publish one with `figcraft-cli plugin publish FOLDER --server ws://host:port/?key=KEY`).\n".into();
    }
    let mut out = String::from(
        "ID                                VERSIONS            NAME                  AUTHOR            ACCESS  INSTALLS  SIZE       RATING      SHA-256\n",
    );
    for e in entries {
        let rating = match e.rating.and_then(|r| Some((r.average()?, r.count))) {
            Some((average, count)) => format!("{average:.1} ({count})"),
            None => "-".into(),
        };
        let _ = writeln!(
            out,
            "{:<32}  {:<18}  {:<20}  {:<16}  {:<6}  {:<8}  {:<9}  {:<10}  {}",
            elide(&e.id, 32),
            elide(&e.versions.join(","), 18),
            elide(&e.name, 20),
            elide(&e.author, 16),
            e.access,
            e.installs.map_or_else(|| "-".to_string(), |n| n.to_string()),
            size(e.bytes),
            rating,
            e.sha256.get(..16).unwrap_or_default()
        );
    }
    out
}

fn unexpected(reply: AdminReply) -> Result<String, String> {
    match reply {
        AdminReply::Failed { reason } => Err(reason),
        other => Err(format!("the server answered {other:?}")),
    }
}

/// The running server's address, when one holds the data directory.
fn running(data: &Path) -> Result<SocketAddr, String> {
    let bytes = disk::read_capped(&data.join(SERVER_JSON), 1 << 16).map_err(|e| format!("a server is using {} but {e}", data.display()))?;
    let r: Running = serde_json::from_slice(&bytes).map_err(|e| format!("{SERVER_JSON} is damaged ({e})"))?;
    Ok(reachable(r.listen))
}

/// Do one request: through the running server, or on the data directory.
fn admin(cfg: &Config, req: Admin) -> Result<AdminReply, String> {
    match Store::try_open(&cfg.data, cfg.store())? {
        // On this machine, one request per command: never over the address's budget.
        Some(mut store) => Ok(store.admin(std::net::Ipv4Addr::LOCALHOST.into(), req, &|_| None).reply),
        None => {
            let addr = running(&cfg.data)?;
            let key = std::fs::read_to_string(cfg.data.join(KEY)).map_err(|e| format!("can't read the server key: {e}"))?;
            let replies = manage::request(&Endpoint::plain(addr.to_string()), key.trim(), vec![req], &cfg.net(), Duration::from_secs(5))?;
            replies.into_iter().next().ok_or_else(|| "the server didn't answer".to_string())
        }
    }
}

/// Ask the server on `listen` for `/healthz`: a container's health check, as the image has no curl.
fn healthcheck(cfg: &Config) -> Result<String, String> {
    let addr = reachable(cfg.addr()?);
    let fail = |e: std::io::Error| format!("no answer from {addr}: {e}");
    let wait = Duration::from_secs(5);
    let mut s = TcpStream::connect_timeout(&addr, wait).map_err(fail)?;
    s.set_read_timeout(Some(wait)).map_err(fail)?;
    s.write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\n\r\n").map_err(fail)?;
    let mut reply = Vec::new();
    s.take(64).read_to_end(&mut reply).map_err(fail)?;
    if reply.starts_with(b"HTTP/1.1 200") { Ok("ok\n".into()) } else { Err(format!("{addr} isn't a healthy figcraft-server")) }
}

/// The address to publish to, with the key.
fn key(cfg: &Config, rotate: bool) -> Result<String, String> {
    let mut store = Store::try_open(&cfg.data, cfg.store())?;
    let listen = match &store {
        Some(_) => cfg.addr()?,
        None => running(&cfg.data)?,
    };
    let key = match (store.as_mut(), rotate) {
        (Some(s), true) => s.rotate_key()?,
        (Some(s), false) => s.key().to_string(),
        (None, true) => return Err("stop the server to replace its key".into()),
        (None, false) => std::fs::read_to_string(cfg.data.join(KEY)).map_err(|e| format!("can't read the server key: {e}"))?.trim().to_string(),
    };
    let public = public_endpoint(cfg, listen)?;
    let mut out = String::new();
    if rotate {
        out.push_str("A new server key: the old one no longer works.\n");
    }
    let _ = writeln!(out, "Publish to this address (in FigCraft: File > Publish to server…):");
    let _ = writeln!(out, "  {}?key={key}", public.url());
    let _ = writeln!(out, "Whoever has it can publish files and manage their links: share it only with people you trust.");
    if cfg.open_publish {
        let _ = writeln!(out, "Open to the public: anyone can publish to {} without the key (each file gets an owner token).", public.url());
    }
    Ok(out)
}

/// The publish request for a snapshot: token properties ride along only when the receiving
/// server proved it reads them (its `ReadyGuid` or `ReadyWith` handshake answer — a local store
/// of this build always qualifies). Otherwise they are stripped: a daemon from before tokens
/// couldn't decode the property at all, and a current one derives tokens for the tokenless
/// creations. A snapshot with a repeat is refused for a daemon that doesn't read repeats: it
/// couldn't decode them, and leaving them out would publish another drawing.
pub(crate) fn publish_request(name: &str, snapshot: Vec<Change>, reads: ServerReads) -> Result<Admin, String> {
    let repeats = |c: &Change| match c {
        Change::Create { props, .. } => props.iter().any(|(p, _)| *p == Prop::Repeat),
        Change::Set { prop, .. } => *prop == Prop::Repeat,
        _ => false,
    };
    if !reads.repeat && snapshot.iter().any(repeats) {
        return Err(
            "the running server is older than repeats and couldn't keep them: apply the repeats or take them off first, or update the server".into(),
        );
    }
    let snapshot = if reads.node_guid { snapshot } else { figcraft_collab::change::strip_guid_changes(snapshot) };
    Ok(Admin::Publish { name: name.to_string(), snapshot })
}

/// Publish the file at `path` as the operator: on the data directory, or through the running
/// server with the key. Named `name`, else the file's name without its extension.
fn add_file(cfg: &Config, path: &Path, name: Option<&str>) -> Result<String, String> {
    let (doc, _) = figcraft_format::load_file(path).map_err(|e| format!("can't open {}: {e}", path.display()))?;
    let name = name.map_or_else(|| path.file_stem().unwrap_or_default().to_string_lossy().into_owned(), str::to_string);
    let snapshot = Replica::new(doc).snapshot().map_err(|e| e.to_string())?;
    // On this machine the store is this build (tokens kept); through a running daemon the
    // request is built only once its handshake answer is known (see `publish_request`).
    let reply = match Store::try_open(&cfg.data, cfg.store())? {
        Some(mut store) => store.admin(std::net::Ipv4Addr::LOCALHOST.into(), publish_request(&name, snapshot, ServerReads::ALL)?, &|_| None).reply,
        None => {
            let addr = running(&cfg.data)?;
            let key = std::fs::read_to_string(cfg.data.join(KEY)).map_err(|e| format!("can't read the server key: {e}"))?;
            let name = name.clone();
            let (replies, _) = manage::request_capable(
                &Endpoint::plain(addr.to_string()),
                key.trim(),
                move |reads| Ok(vec![publish_request(&name, snapshot, reads)?]),
                &cfg.net(),
                Duration::from_secs(5),
            )?;
            replies.into_iter().next().ok_or_else(|| "the server didn't answer".to_string())?
        }
    };
    match reply {
        AdminReply::Published { file, edit, view } => Ok(format!(
            "Added file {} ({})
{}{}",
            file.id,
            file.name,
            new_link(cfg, &edit)?,
            new_link(cfg, &view)?
        )),
        other => unexpected(other),
    }
}

fn new_link(cfg: &Config, l: &NewLink) -> Result<String, String> {
    let listen = match running(&cfg.data) {
        Ok(a) if store::lock(&cfg.data)?.is_none() => a,
        _ => cfg.addr()?,
    };
    let invite = Invite { server: public_endpoint(cfg, listen)?, file: l.link.file.clone(), token: l.token.clone() };
    let mut out = String::new();
    let _ = writeln!(out, "New {} link {} for file {}:", l.link.access.id(), l.link.id, l.link.file);
    let _ = writeln!(out, "  {}", invite.link());
    let _ = writeln!(out, "  {}", invite.url());
    if let Some(at) = l.link.expires {
        let _ = writeln!(out, "It stops opening at {}.", date(at));
    }
    let _ = writeln!(out, "This is the only time the link is shown (the server keeps only a hash of its token).");
    Ok(out)
}

/// When a listed file was last used (made, changed or opened).
fn used(f: &FileRow) -> u64 {
    f.info.created.max(f.info.updated).max(f.opened)
}

fn files_table(mut files: Vec<FileRow>, sort: Sort, now: u64) -> String {
    if files.is_empty() {
        return "No files yet (publish one from FigCraft: File > Publish to server…).\n".into();
    }
    match sort {
        Sort::Id => {}
        Sort::Size => files.sort_by_key(|f| std::cmp::Reverse(f.info.bytes)),
        Sort::Age => files.sort_by_key(|f| f.info.created),
        Sort::Idle => files.sort_by_key(used),
    }
    let mut out = String::from("ID                NAME                            PEOPLE  SIZE       CREATED     IDLE  EXPIRES     REPORTS  BY\n");
    for f in &files {
        let idle = format!("{}d", now.saturating_sub(used(f)) / 86_400);
        let expires = f.expires.map_or_else(|| "never".to_string(), day);
        let by = if f.open { f.ip.as_str() } else { "key" };
        let _ = writeln!(
            out,
            "{:<16}  {:<30}  {:>6}  {:<9}  {:<10}  {:>4}  {:<10}  {:>7}  {}",
            f.info.id,
            elide(&f.info.name, 30),
            f.info.people,
            size(f.info.bytes),
            day(f.info.created),
            idle,
            expires,
            f.reports,
            by
        );
    }
    out
}

fn reports_table(reports: &[ReportInfo]) -> String {
    if reports.is_empty() {
        return "No reports.\n".into();
    }
    let mut out = String::new();
    for r in reports {
        let _ = writeln!(out, "{}  file {} ({})  from {}  link {}", date(r.at), r.file, elide(&r.name, 40), r.ip, r.link);
        let _ = writeln!(out, "    {}", r.reason);
    }
    out
}

/// `YYYY-MM-DD` for seconds since 1970.
fn day(secs: u64) -> String {
    date(secs).chars().take(10).collect()
}

fn links_table(links: &[LinkInfo]) -> String {
    if links.is_empty() {
        return "No links (make one with `figcraft-server links create FILE --access view`).\n".into();
    }
    let mut out = String::from("LINK              ACCESS  CREATED               EXPIRES               LABEL\n");
    for l in links {
        let expires = l.expires.map_or_else(|| "never".to_string(), date);
        let _ = writeln!(out, "{:<16}  {:<6}  {:<20}  {:<20}  {}", l.id, l.access.id(), date(l.created), expires, l.label);
    }
    out
}

fn elide(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n - 1).collect::<String>()) }
}

fn size(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 20 => format!("{:.1} MiB", b as f64 / f64::from(1 << 20)),
        b if b >= 1 << 10 => format!("{:.1} KiB", b as f64 / 1024.0),
        b => format!("{b} B"),
    }
}

/// `YYYY-MM-DD HH:MM UTC` for seconds since 1970.
pub use figcraft_collab::message::utc_date as date;
