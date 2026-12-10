//! The command line: `figcraft-server` serves; `key`, `files`, `links`, `members`, `projects` and
//! `plugins` manage the data directory. When a server is running on the directory they ask it (so
//! revoking a link or removing a member disconnects them at once); otherwise they change the
//! directory themselves.

use std::fmt::Write as _;
use std::io::{Read as _, Write as _};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use figcraft_collab::Replica;
use figcraft_collab::message::{
    Access, Admin, AdminReply, FileRow, InviteInfo, LinkInfo, MAX_PROJECTS, MemberInfo, NewLink, PluginEntry, PluginReply, PluginReq, ProjectFile,
    ProjectInfo, ReportInfo,
};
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
  figcraft-server files add PATH [--name TEXT]   publish a .figcraft file (prints its id and an edit and a view link)
  figcraft-server files remove FILE              remove a file and its links for good
  figcraft-server files private FILE MEMBER|off  make a team file private to a member (only they see
                                                 and open it; the others in it are disconnected),
                                                 or the team's again
  figcraft-server files archive FILE on|off      archive a team file (kept and still opened, but
                                                 listed apart) or bring it back
  figcraft-server links list FILE                a file's share links
  figcraft-server links create FILE --access edit|comment|view [--label TEXT] [--expires DAY|TIME]
                                                 a new link; with --expires it stops opening after
                                                 that day (2027-01-31, UTC) or at that time
                                                 (2027-01-31T18:00:00Z)
  figcraft-server links revoke FILE LINK         revoke a link (whoever joined with it is disconnected)
  figcraft-server members [list]                 the team's members (with members = true)
  figcraft-server members invite [--access edit|comment|view] [--admin] [--uses N] [--days N] [--label TEXT]
                                                 an invitation to the team (edit, one person, no
                                                 expiry unless told): prints its code and links
  figcraft-server members invites                the invitations that still work
  figcraft-server members revoke-invite ID       stop an invitation working
  figcraft-server members set ID [--access edit|comment|view] [--admin|--no-admin]
                                                 change a member (their open connections end)
  figcraft-server members rename ID NAME         rename a member
  figcraft-server members remove ID              take a member out of the team (their keys stop working)
  figcraft-server members device-link ID [--days N]
                                                 a link that adds one more device to a member (for
                                                 one who lost theirs; works once, for 7 days unless
                                                 told): prints its code and links
  figcraft-server projects [list]                the team's projects (with members = true)
  figcraft-server projects create NAME           a new project
  figcraft-server projects rename ID NAME        rename a project
  figcraft-server projects remove ID             remove a project (its files stay, in no project)
  figcraft-server projects move FILE ID|none     put a team file in a project, or in none
  figcraft-server projects from-names [--dry-run]
                                                 put each team file named \"PROJECT · NAME\" in
                                                 project PROJECT (made when missing), renamed NAME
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
                      web_url, members (--members), team_name (--team-name);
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
    AddFile { path: PathBuf, name: Option<String> },
    RemoveFile { file: String },
    SetPrivate { file: String, member: Option<String> },
    SetArchived { file: String, archived: bool },
    Links { file: String },
    CreateLink { file: String, access: Access, label: String, expires: Option<u64> },
    Revoke { file: String, link: String },
    Members,
    Invite { access: Access, admin: bool, uses: u32, days: Option<u64>, label: String },
    Invites,
    RevokeInvite { id: String },
    SetMember { id: String, access: Option<Access>, admin: Option<bool> },
    RenameMember { id: String, name: String },
    RemoveMember { id: String },
    DeviceLink { id: String, days: Option<u64> },
    Projects,
    CreateProject { name: String },
    RenameProject { id: String, name: String },
    RemoveProject { id: String },
    MoveFile { file: String, project: Option<String> },
    ProjectsFromNames { dry_run: bool },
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
    let mut admin = None;
    let mut uses = 1;
    let mut days = None;
    let mut dry_run = false;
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
            "--dry-run" => dry_run = true,
            "--members" => config.members = true,
            "--team-name" => config.team_name = value("--team-name")?,
            "--admin" => admin = Some(true),
            "--no-admin" => admin = Some(false),
            "--uses" => uses = value("--uses")?.parse().map_err(|_| "--uses must be a whole number (0: any number of people)")?,
            "--days" => days = Some(value("--days")?.parse().ok().filter(|d| (1..=3650).contains(d)).ok_or("--days must be from 1 to 3650")?),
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
        ["files", "add", path] => Command::AddFile { path: PathBuf::from(path), name },
        ["files", "remove", file] => Command::RemoveFile { file: file.to_string() },
        ["files", "private", file, "off"] => Command::SetPrivate { file: file.to_string(), member: None },
        ["files", "private", file, member] => Command::SetPrivate { file: file.to_string(), member: Some(member.to_string()) },
        ["files", "archive", file, "on"] => Command::SetArchived { file: file.to_string(), archived: true },
        ["files", "archive", file, "off"] => Command::SetArchived { file: file.to_string(), archived: false },
        ["files", "private", ..] => return Err("files private needs a file and a member's id, or off".into()),
        ["files", "archive", ..] => return Err("files archive needs a file and on or off".into()),
        ["links", "list", file] => Command::Links { file: file.to_string() },
        ["links", "create", file] => {
            Command::CreateLink { file: file.to_string(), access: access.ok_or("links create needs --access edit, comment or view")?, label, expires }
        }
        ["links", "revoke", file, link] => Command::Revoke { file: file.to_string(), link: link.to_string() },
        ["members"] | ["members", "list"] => Command::Members,
        ["members", "invite"] => {
            Command::Invite { access: access.unwrap_or(Access::Edit), admin: admin.unwrap_or(false), uses, days, label: label.clone() }
        }
        ["members", "invites"] => Command::Invites,
        ["members", "revoke-invite", id] => Command::RevokeInvite { id: id.to_string() },
        ["members", "set", id] if access.is_some() || admin.is_some() => Command::SetMember { id: id.to_string(), access, admin },
        ["members", "set", _] => return Err("members set needs --access edit, comment or view, or --admin or --no-admin".into()),
        ["members", "rename", id, name] => Command::RenameMember { id: id.to_string(), name: name.to_string() },
        ["members", "remove", id] => Command::RemoveMember { id: id.to_string() },
        ["members", "device-link", id] => Command::DeviceLink { id: id.to_string(), days },
        ["projects"] | ["projects", "list"] => Command::Projects,
        ["projects", "create", name] => Command::CreateProject { name: name.to_string() },
        ["projects", "rename", id, name] => Command::RenameProject { id: id.to_string(), name: name.to_string() },
        ["projects", "remove", id] => Command::RemoveProject { id: id.to_string() },
        ["projects", "move", file, "none"] => Command::MoveFile { file: file.to_string(), project: None },
        ["projects", "move", file, id] => Command::MoveFile { file: file.to_string(), project: Some(id.to_string()) },
        ["projects", "from-names"] => Command::ProjectsFromNames { dry_run },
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
        Command::SetPrivate { file, member } => set_private(cfg, file, member.as_deref()),
        Command::SetArchived { file, archived } => set_archived(cfg, file, *archived),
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
        Command::Members => members_list(cfg),
        Command::Invite { access, admin, uses, days, label } => {
            let expires = days.map(|d| store::now().saturating_add(d.saturating_mul(86_400)));
            let req = Admin::Invite { access: *access, admin: *admin, label: label.clone(), max_uses: *uses, expires };
            match self::admin(cfg, req)? {
                AdminReply::Invited(i) => invited(cfg, &i),
                other => unexpected(other),
            }
        }
        Command::Invites => match admin(cfg, Admin::Invites)? {
            AdminReply::Invites(list) => Ok(invites_table(&list)),
            other => unexpected(other),
        },
        Command::RevokeInvite { id } => match admin(cfg, Admin::RevokeInvite { id: id.clone() })? {
            AdminReply::Done => Ok(format!("Revoked invitation {id}: nobody joins with it any more (whoever did stays a member).\n")),
            other => unexpected(other),
        },
        Command::SetMember { id, access, admin: is_admin } => {
            let m = members(cfg)?.into_iter().find(|m| m.id == *id).ok_or_else(|| format!("the team has no member {id}"))?;
            let (access, is_admin) = (access.unwrap_or(m.access), is_admin.unwrap_or(m.admin));
            match admin(cfg, Admin::SetMember { id: id.clone(), access, admin: is_admin })? {
                AdminReply::Done => Ok(format!(
                    "Member {id} now has {} access{}; if they were connected, they join again with it.\n",
                    access.id(),
                    if is_admin { " and is an admin" } else { "" }
                )),
                other => unexpected(other),
            }
        }
        Command::RenameMember { id, name } => match admin(cfg, Admin::RenameMember { id: id.clone(), name: name.clone() })? {
            AdminReply::Done => Ok(format!("Renamed member {id} (the new name shows from their next join).\n")),
            other => unexpected(other),
        },
        Command::RemoveMember { id } => match admin(cfg, Admin::RemoveMember { id: id.clone() })? {
            AdminReply::Done => Ok(format!("Removed member {id} from the team: their keys no longer work, and they were disconnected.\n")),
            other => unexpected(other),
        },
        Command::DeviceLink { id, days } => {
            let expires = days.map(|d| store::now().saturating_add(d.saturating_mul(86_400)));
            match admin(cfg, Admin::LinkDevice { member: Some(id.clone()), expires })? {
                AdminReply::Invited(i) => device_linked(cfg, &i),
                other => unexpected(other),
            }
        }
        Command::Projects => projects_list(cfg),
        Command::CreateProject { name } => match admin(cfg, Admin::CreateProject { name: name.clone() })? {
            AdminReply::Project(p) => Ok(format!("New project {} ({}).\n", p.id, p.name)),
            other => unexpected(other),
        },
        Command::RenameProject { id, name } => match admin(cfg, Admin::RenameProject { id: id.clone(), name: name.clone() })? {
            AdminReply::Done => Ok(format!("Renamed project {id}.\n")),
            other => unexpected(other),
        },
        Command::RemoveProject { id } => match admin(cfg, Admin::RemoveProject { id: id.clone() })? {
            AdminReply::Done => Ok(format!("Removed project {id}: its files stay on the team list, in no project.\n")),
            other => unexpected(other),
        },
        Command::MoveFile { file, project } => match admin(cfg, Admin::MoveFile { file: file.clone(), project: project.clone() })? {
            AdminReply::Done => Ok(match project {
                Some(id) => format!("File {file} is in project {id} now.\n"),
                None => format!("File {file} is in no project now.\n"),
            }),
            other => unexpected(other),
        },
        Command::ProjectsFromNames { dry_run } => from_names(cfg, *dry_run),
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

/// `files private FILE MEMBER|off`.
fn set_private(cfg: &Config, file: &str, member: Option<&str>) -> Result<String, String> {
    match admin(cfg, Admin::SetPrivate { file: file.to_string(), member: member.map(str::to_string) })? {
        AdminReply::Done => Ok(match member {
            Some(id) => format!(
                "File {file} is private to member {id} now: only they see it on the team list and open it with their key (the other members in it were disconnected; share links still open it).\n"
            ),
            None => format!("File {file} is the team's again: every member sees it on the team list.\n"),
        }),
        other => unexpected(other),
    }
}

/// `files archive FILE on|off`.
fn set_archived(cfg: &Config, file: &str, archived: bool) -> Result<String, String> {
    match admin(cfg, Admin::SetArchived { file: file.to_string(), archived })? {
        AdminReply::Done if archived => Ok(format!("Archived file {file}: it is kept and still opens, but the apps list it apart.\n")),
        AdminReply::Done => Ok(format!("Brought file {file} back from the archive.\n")),
        other => unexpected(other),
    }
}

/// `members [list]`: with how many files are private to each, when the team list can be read
/// (not when `projects.json` is damaged, say).
fn members_list(cfg: &Config) -> Result<String, String> {
    let mut replies = batch(cfg, vec![Admin::Members, Admin::TeamProjects])?.0.into_iter();
    let members = match replies.next() {
        Some(AdminReply::Members(list)) => list,
        other => return unexpected(other.unwrap_or(AdminReply::Failed { reason: "the server didn't answer".into() })),
    };
    let files = match replies.next() {
        Some(AdminReply::TeamProjects { files, .. }) => Some(files),
        _ => None,
    };
    Ok(members_table(&members, files.as_deref()))
}

/// `projects [list]`: with the private files' members by name, when the members can be read.
fn projects_list(cfg: &Config) -> Result<String, String> {
    let mut replies = batch(cfg, vec![Admin::TeamProjects, Admin::Members])?.0.into_iter();
    let (files, projects) = match replies.next() {
        Some(AdminReply::TeamProjects { files, projects, .. }) => (files, projects),
        other => return unexpected(other.unwrap_or(AdminReply::Failed { reason: "the server didn't answer".into() })),
    };
    let members = match replies.next() {
        Some(AdminReply::Members(list)) => list,
        _ => Vec::new(),
    };
    Ok(projects_table(&files, &projects, &members))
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
        "ID                                VERSIONS            NAME                  AUTHOR            ACCESS  SIZE       RATING      SHA-256\n",
    );
    for e in entries {
        let rating = match e.rating.and_then(|r| Some((r.average()?, r.count))) {
            Some((average, count)) => format!("{average:.1} ({count})"),
            None => "-".into(),
        };
        let _ = writeln!(
            out,
            "{:<32}  {:<18}  {:<20}  {:<16}  {:<6}  {:<9}  {:<10}  {}",
            elide(&e.id, 32),
            elide(&e.versions.join(","), 18),
            elide(&e.name, 20),
            elide(&e.author, 16),
            e.access,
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
    // On this machine, one request per command: never over the address's budget.
    batch(cfg, vec![req])?.0.into_iter().next().ok_or_else(|| "the server didn't answer".to_string())
}

/// Do `requests` in order, through the running server or on the data directory: their replies,
/// and whether a server answered them.
fn batch(cfg: &Config, requests: Vec<Admin>) -> Result<(Vec<AdminReply>, bool), String> {
    match Store::try_open(&cfg.data, cfg.store())? {
        Some(mut store) => {
            Ok((requests.into_iter().map(|req| store.admin(std::net::Ipv4Addr::LOCALHOST.into(), req, &|_| None).reply).collect(), false))
        }
        None => {
            let addr = running(&cfg.data)?;
            let key = std::fs::read_to_string(cfg.data.join(KEY)).map_err(|e| format!("can't read the server key: {e}"))?;
            let n = requests.len();
            let replies = manage::request(&Endpoint::plain(addr.to_string()), key.trim(), requests, &cfg.net(), Duration::from_secs(5))?;
            if replies.len() != n {
                return Err("the server didn't answer every request".into());
            }
            Ok((replies, true))
        }
    }
}

/// [`batch`] for many changes: those turned away because they came faster than an address may
/// make them ([`store::BUSY_ADMIN`]) are made again once there is room (a server gives an address
/// one a second; the data directory, opened anew, a fresh budget). Those still turned away after
/// three rounds in a row that made none of them fail with it, and those made keep their replies.
fn changes(cfg: &Config, requests: Vec<Admin>) -> Result<Vec<AdminReply>, String> {
    retried(requests, |left| batch(cfg, left))
}

/// [`changes`] with `batch` doing each round of requests.
pub(crate) fn retried(
    requests: Vec<Admin>,
    mut batch: impl FnMut(Vec<Admin>) -> Result<(Vec<AdminReply>, bool), String>,
) -> Result<Vec<AdminReply>, String> {
    if requests.is_empty() {
        return Ok(Vec::new());
    }
    let mut replies: Vec<Option<AdminReply>> = vec![None; requests.len()];
    let mut left: Vec<usize> = (0..requests.len()).collect();
    let mut stuck = 0;
    while !left.is_empty() {
        let (answers, remote) = batch(left.iter().filter_map(|&i| requests.get(i).cloned()).collect())?;
        let mut busy = Vec::new();
        for (i, answer) in left.iter().zip(answers) {
            match answer {
                AdminReply::Failed { reason } if reason == store::BUSY_ADMIN => busy.push(*i),
                answer => replies[*i] = Some(answer),
            }
        }
        stuck = if busy.len() == left.len() { stuck + 1 } else { 0 };
        if stuck > 2 {
            for i in busy {
                replies[i] = Some(AdminReply::Failed { reason: store::BUSY_ADMIN.into() });
            }
            break;
        }
        if remote && !busy.is_empty() {
            std::thread::sleep(Duration::from_secs(busy.len().clamp(1, 60) as u64));
        }
        left = busy;
    }
    Ok(replies.into_iter().map(|r| r.unwrap_or(AdminReply::Failed { reason: "not made".into() })).collect())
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

/// Publish the file at `path` as the operator: on the data directory, or through the running
/// server with the key. Named `name`, else the file's name without its extension.
fn add_file(cfg: &Config, path: &Path, name: Option<&str>) -> Result<String, String> {
    let (doc, _) = figcraft_format::load_file(path).map_err(|e| format!("can't open {}: {e}", path.display()))?;
    let name = name.map_or_else(|| path.file_stem().unwrap_or_default().to_string_lossy().into_owned(), str::to_string);
    let snapshot = Replica::new(doc).snapshot().map_err(|e| e.to_string())?;
    match admin(cfg, Admin::Publish { name, snapshot })? {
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

/// How links name the server: the running server's address, else the configured one.
fn link_endpoint(cfg: &Config) -> Result<Endpoint, String> {
    let listen = match running(&cfg.data) {
        Ok(a) if store::lock(&cfg.data)?.is_none() => a,
        _ => cfg.addr()?,
    };
    public_endpoint(cfg, listen)
}

fn new_link(cfg: &Config, l: &NewLink) -> Result<String, String> {
    let invite = Invite { server: link_endpoint(cfg)?, file: l.link.file.clone(), token: l.token.clone() };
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

/// The team's members, through the running server or on the data directory.
fn members(cfg: &Config) -> Result<Vec<MemberInfo>, String> {
    match admin(cfg, Admin::Members)? {
        AdminReply::Members(list) => Ok(list),
        other => Err(unexpected(other).err().unwrap_or_default()),
    }
}

/// The team list with each file's project, and the projects.
fn team_projects(cfg: &Config) -> Result<(Vec<ProjectFile>, Vec<ProjectInfo>), String> {
    match admin(cfg, Admin::TeamProjects)? {
        AdminReply::TeamProjects { files, projects, .. } => Ok((files, projects)),
        other => Err(unexpected(other).err().unwrap_or_default()),
    }
}

/// The projects (how many files are in each, and how many of those are archived), the files in
/// none, and the private files with the member each is private to (named from `members`).
fn projects_table(files: &[ProjectFile], projects: &[ProjectInfo], members: &[MemberInfo]) -> String {
    // How many files are in a project (or in none), and how many of those are archived.
    let count = |project: Option<&str>| {
        files.iter().filter(|f| f.project.as_deref() == project).fold((0, 0), |(n, archived), f| (n + 1, archived + usize::from(f.archived)))
    };
    let mut out = String::new();
    if projects.is_empty() {
        out.push_str("No projects yet (make one with `figcraft-server projects create NAME`).\n");
    } else {
        out.push_str("ID            NAME                            FILES  ARCHIVED  CREATED\n");
        for p in projects {
            let (n, archived) = count(Some(&p.id));
            let _ = writeln!(out, "{:<12}  {:<30}  {n:>5}  {archived:>8}  {}", p.id, elide(&p.name, 30), day(p.created));
        }
    }
    let (loose, archived) = count(None);
    let _ = write!(out, "{} of the team list in no project", files_count(loose));
    match archived {
        0 => out.push_str(".\n"),
        n => {
            let _ = writeln!(out, " ({n} of them archived).");
        }
    }
    let private: Vec<&ProjectFile> = files.iter().filter(|f| f.private_to.is_some()).collect();
    if !private.is_empty() {
        out.push_str("Private files (only their member sees them on the team list and opens them with a key):\n");
        for f in private {
            let to = f.private_to.as_deref().unwrap_or_default();
            let whom = match members.iter().find(|m| m.id == to) {
                Some(m) => format!("{} ({to})", m.name),
                None => format!("{to} (no longer in the team)"),
            };
            let _ = writeln!(out, "  {:<16}  {:<30}  private to {whom}", f.team.file.id, elide(&f.team.file.name, 30));
        }
    }
    out
}

/// A file's project and name by the naming convention teams used before projects: the part of its
/// name before ` · `, and the rest (both trimmed, neither empty).
fn project_of(name: &str) -> Option<(&str, &str)> {
    let (project, title) = name.split_once(" · ")?;
    let (project, title) = (project.trim(), title.trim());
    (!project.is_empty() && !title.is_empty()).then_some((project, title))
}

/// `projects from-names`: each team file in no project whose name is `PROJECT · NAME` goes into
/// project PROJECT (an existing one by that name, case aside, or a new one) and is renamed NAME. A
/// file private to a member is skipped: the whole team sees a project's name. What it did (or,
/// with `dry_run`, would do); `Err` with the same report when something failed.
fn from_names(cfg: &Config, dry_run: bool) -> Result<String, String> {
    let (mut files, projects) = team_projects(cfg)?;
    // By name: the same list makes the same projects, spelled the same, whatever changed last.
    files.sort_by(|a, b| a.team.file.name.cmp(&b.team.file.name).then_with(|| a.team.file.id.cmp(&b.team.file.id)));
    let key = |name: &str| name.to_lowercase();
    // The projects by name: those there are (their ids), then those to make, as first spelled.
    let mut known: std::collections::BTreeMap<String, (String, Option<String>)> =
        projects.iter().map(|p| (key(&p.name), (p.name.clone(), Some(p.id.clone())))).collect();
    let mut moves = Vec::new();
    let mut out = String::new();
    let mut failed = false;
    for f in files.iter().filter(|f| f.project.is_none()) {
        let Some((project, title)) = project_of(&f.team.file.name) else { continue };
        if f.private_to.is_some() {
            let _ = writeln!(
                out,
                "Skipped file {} ({}): it is private to a member, and the whole team sees a project.",
                f.team.file.id, f.team.file.name
            );
            continue;
        }
        let project = match store::projects::project_name(project) {
            Ok(p) => p,
            Err(e) => {
                let _ = writeln!(out, "Skipped file {} ({}): {e}.", f.team.file.id, f.team.file.name);
                continue;
            }
        };
        let name = known.entry(key(&project)).or_insert_with(|| (project.clone(), None)).0.clone();
        moves.push((f.team.file.id.clone(), f.team.file.name.clone(), name, title.to_string()));
    }
    let new: Vec<String> = known.values().filter(|(_, id)| id.is_none()).map(|(name, _)| name.clone()).collect();
    if moves.is_empty() {
        out.push_str("No team file in no project is named \"PROJECT · NAME\": nothing to do.\n");
        return Ok(out);
    }
    if projects.len() + new.len() > MAX_PROJECTS {
        return Err(format!("that would make {} projects, and a team has at most {MAX_PROJECTS}: remove some first", projects.len() + new.len()));
    }
    let would = if dry_run { "Would make" } else { "Made" };
    if !dry_run {
        let made = changes(cfg, new.iter().map(|name| Admin::CreateProject { name: name.clone() }).collect())?;
        for (name, reply) in new.iter().zip(made) {
            match reply {
                AdminReply::Project(p) => {
                    if let Some(entry) = known.get_mut(&key(name)) {
                        entry.1 = Some(p.id);
                    }
                }
                AdminReply::Failed { reason } => {
                    failed = true;
                    let _ = writeln!(out, "Couldn't make project {name}: {reason}.");
                }
                other => return unexpected(other),
            }
        }
    }
    for name in &new {
        if let Some((_, Some(id))) = known.get(&key(name)) {
            let _ = writeln!(out, "{would} project {id} ({name}).");
        } else if dry_run {
            let _ = writeln!(out, "{would} project {name}.");
        }
    }
    let id_of = |name: &str| known.get(&key(name)).and_then(|(_, id)| id.clone());
    let (todo, without): (Vec<_>, Vec<_>) = moves.iter().partition(|m| dry_run || id_of(&m.2).is_some());
    for (file, before, project, _) in without {
        let _ = writeln!(out, "Left file {file} ({before}) as it is: its project {project} couldn't be made.");
    }
    if dry_run {
        for (file, before, project, title) in &todo {
            let _ = writeln!(out, "Would move file {file} ({before}) into {project} as {title}.");
        }
        let _ = writeln!(out, "Would move {} (a dry run: nothing changed).", files_count(todo.len()));
        return Ok(out);
    }
    // Into its project first, then renamed: a file that couldn't be moved keeps its name (and with
    // it the project it names).
    let moved = changes(cfg, todo.iter().map(|(file, _, project, _)| Admin::MoveFile { file: file.clone(), project: id_of(project) }).collect())?;
    let mut renames = Vec::new();
    for (m, reply) in todo.into_iter().zip(moved) {
        match reply {
            AdminReply::Done => renames.push(m),
            other => {
                failed = true;
                let _ = writeln!(out, "Couldn't move file {} ({}) into {}: {}.", m.0, m.1, m.2, why(other));
            }
        }
    }
    let renamed = changes(cfg, renames.iter().map(|(file, _, _, title)| Admin::Rename { file: file.clone(), name: title.clone() }).collect())?;
    let mut done = 0;
    for ((file, before, project, title), reply) in renames.into_iter().zip(renamed) {
        match reply {
            AdminReply::Done => {
                done += 1;
                let _ = writeln!(out, "Moved file {file} ({before}) into {project} as {title}.");
            }
            other => {
                failed = true;
                let _ = writeln!(out, "Moved file {file} ({before}) into {project}, but couldn't rename it to {title}: {}.", why(other));
            }
        }
    }
    let _ = writeln!(out, "Moved {} into projects.", files_count(done));
    if failed { Err(out) } else { Ok(out) }
}

/// "1 file", "2 files".
fn files_count(n: usize) -> String {
    format!("{n} file{}", if n == 1 { "" } else { "s" })
}

/// Why a request wasn't done.
fn why(reply: AdminReply) -> String {
    match reply {
        AdminReply::Failed { reason } => reason,
        other => format!("the server answered {other:?}"),
    }
}

/// The app link of an invitation to the team on `server`, `figcraft://team?server=…&invite=<code>`
/// (with the server's certificate pin, `cert=`, as its other links have it; with `&device=1` for a
/// link to one more device of a member), and the browser link to it in the browser build at `web`
/// (`<web>#team=<the app link, escaped>`; none without one). The browser never sends an address's
/// fragment to the web server.
pub fn invitation_links(server: &Endpoint, web: &str, code: &str, device: bool) -> (String, Option<String>) {
    let device = if device { "&device=1" } else { "" };
    let link = format!("figcraft://team?server={}&{}invite={code}{device}", server.url(), server.cert_pair());
    let escaped: String = link
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => char::from(b).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    let browser = (!web.is_empty()).then(|| format!("{web}#team={escaped}"));
    (link, browser)
}

/// A new invitation, with its code and links: shown this once.
fn invited(cfg: &Config, i: &InviteInfo) -> Result<String, String> {
    let (link, browser) = invitation_links(&link_endpoint(cfg)?, &cfg.web()?, &i.code, false);
    let uses = match i.max_uses {
        0 => "any number of people".to_string(),
        1 => "one person".to_string(),
        n => format!("{n} people"),
    };
    let until = i.expires.map_or_else(|| "it doesn't expire".to_string(), |at| format!("it works until {}", date(at)));
    let mut out = String::new();
    let _ = writeln!(out, "New invitation {} for {uses} ({} access{}); {until}.", i.id, i.access.id(), if i.admin { ", admin" } else { "" });
    let _ = writeln!(out, "  Code:    {}", i.code);
    let _ = writeln!(out, "  App:     {link}");
    match browser {
        Some(b) => {
            let _ = writeln!(out, "  Browser: {b}");
        }
        None => out.push_str("  (set web_url for a link that opens in the browser)\n"),
    }
    let _ = writeln!(out, "Send the link to whoever you invite: this is the only time the code is shown (the server keeps only a hash).");
    Ok(out)
}

/// A new link to one more device of a member, with its code and links: shown this once.
fn device_linked(cfg: &Config, i: &InviteInfo) -> Result<String, String> {
    let (link, browser) = invitation_links(&link_endpoint(cfg)?, &cfg.web()?, &i.code, true);
    let until = i.expires.map_or_else(String::new, |at| format!(", until {}", date(at)));
    let mut out = String::new();
    let _ = writeln!(out, "New link {}: {} ({} access{}); it works once{until}.", i.id, i.label, i.access.id(), if i.admin { ", admin" } else { "" });
    let _ = writeln!(out, "  Code:    {}", i.code);
    let _ = writeln!(out, "  App:     {link}");
    match browser {
        Some(b) => {
            let _ = writeln!(out, "  Browser: {b}");
        }
        None => out.push_str("  (set web_url for a link that opens in the browser)\n"),
    }
    let _ = writeln!(out, "Send it to the member only: opened on their new device, it signs that device in as them, with their name and access.");
    let _ = writeln!(out, "It takes the place of the link to another device made for them before, which no longer works.");
    let _ = writeln!(out, "Their other devices keep working: to end those, remove the member and invite them again.");
    let _ = writeln!(out, "This is the only time the code is shown (the server keeps only a hash).");
    Ok(out)
}

/// The members, with how many files are private to each when the team list could be read
/// (`files`).
fn members_table(members: &[MemberInfo], files: Option<&[ProjectFile]>) -> String {
    if members.is_empty() {
        return "No members yet (invite someone with `figcraft-server members invite --admin`).\n".into();
    }
    let private = |id: &str| files.map(|f| f.iter().filter(|f| f.private_to.as_deref() == Some(id)).count());
    let mut out = String::from("ID            NAME                            ACCESS   ADMIN  JOINED      ONLINE");
    out.push_str(if files.is_some() { "  PRIVATE FILES\n" } else { "\n" });
    for m in members {
        let line = format!(
            "{:<12}  {:<30}  {:<7}  {:<5}  {:<10}  {:<6}  {}",
            m.id,
            elide(&m.name, 30),
            m.access.id(),
            if m.admin { "yes" } else { "" },
            day(m.joined),
            if m.online { "yes" } else { "" },
            private(&m.id).filter(|n| *n > 0).map_or_else(String::new, |n| n.to_string())
        );
        let _ = writeln!(out, "{}", line.trim_end());
    }
    out
}

fn invites_table(invites: &[InviteInfo]) -> String {
    if invites.is_empty() {
        return "No invitations work now (make one with `figcraft-server members invite`).\n".into();
    }
    let mut out = String::from("ID            ACCESS   ADMIN  USES     EXPIRES               CREATED     LABEL\n");
    for i in invites {
        let uses = if i.max_uses == 0 { format!("{}/any", i.uses) } else { format!("{}/{}", i.uses, i.max_uses) };
        let expires = i.expires.map_or_else(|| "never".to_string(), date);
        let _ = writeln!(
            out,
            "{:<12}  {:<7}  {:<5}  {:<7}  {:<20}  {:<10}  {}",
            i.id,
            i.access.id(),
            if i.admin { "yes" } else { "" },
            uses,
            expires,
            day(i.created),
            i.label
        );
    }
    out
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
