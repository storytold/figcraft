//! Automation roots (#715): the folders the files an agent's commands read and write must lie in.
//!
//! `figcraft-cli mcp --automation-read-root DIR --automation-write-root DIR` and the desktop app
//! started with the same flags run their work [`confined`] to [`Roots`]: while a scope is active on
//! the thread, every file the engine reads must lie inside a read or a write root and every file it
//! writes inside a write root; anything else is an ordinary error. The engine reaches the file
//! system only through this module (`crates/engine/clippy.toml` denies `std::fs` and friends
//! anywhere else), so every command, present or future, is covered. Without a scope nothing changes.
//!
//! A path is made absolute against the working directory and resolved before it is compared: its
//! links are followed (`std::fs::canonicalize`), and for a file that doesn't exist yet its nearest
//! existing folder is resolved and the rest must be plain names. The comparison is by whole
//! components (`/work2` is not inside `/work`), and the I/O uses the resolved path, so what was
//! checked is what is opened.
//!
//! On Windows, resolving a path opens it, and opening a path on another computer contacts that
//! computer and may send it the signed-in user's credentials. So on Windows, before anything is
//! resolved, a path on another computer whose share no root is on, a device path, or one reached
//! through a link that leads to them is refused by how it is spelled (#1094).
#![allow(clippy::disallowed_methods)]

use std::cell::RefCell;
use std::ffi::{OsStr, OsString};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use craft_docpath::Refused;

use crate::{EngineError, Result};

/// What a command does with a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}

/// The folders automation may read (read and write roots) and write (write roots), resolved.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Roots {
    read: Vec<PathBuf>,
    write: Vec<PathBuf>,
    allowed_servers: Vec<String>,
}

impl Roots {
    /// Roots from the folders given (relative ones against the working directory). Each must be an
    /// existing folder.
    pub fn new(read: &[String], write: &[String]) -> std::result::Result<Self, String> {
        let resolve = |flag: &str, dirs: &[String]| {
            dirs.iter()
                .map(|d| match std::fs::canonicalize(d) {
                    Ok(p) if p.is_dir() => Ok(p),
                    Ok(_) => Err(format!("{flag} {d}: not a folder")),
                    Err(e) => Err(format!("{flag} {d}: {e}")),
                })
                .collect::<std::result::Result<Vec<_>, String>>()
        };
        Ok(Self { read: resolve("--automation-read-root", read)?, write: resolve("--automation-write-root", write)?, allowed_servers: Vec::new() })
    }

    /// Roots that let nothing be read or written: for agents whose folders couldn't be opened.
    pub fn none() -> Self {
        Self { read: Vec::new(), write: Vec::new(), allowed_servers: Vec::new() }
    }

    /// Also allow headless collaboration joins to explicitly approved servers.
    pub fn with_allowed_servers(mut self, servers: Vec<String>) -> Self {
        self.allowed_servers = servers;
        self
    }

    /// Servers an automation session may join through its collaboration link.
    pub fn allowed_servers(&self) -> &[String] {
        &self.allowed_servers
    }

    /// The resolved path to use for `access` to `path`, or why it is refused.
    pub fn check(&self, path: &Path, access: Access) -> std::result::Result<PathBuf, String> {
        let asked = taken_as(path);
        let (roots, what) = match access {
            Access::Read => ([self.read.as_slice(), self.write.as_slice()].concat(), "read"),
            Access::Write => (self.write.clone(), "written"),
        };
        if cfg!(windows) {
            match refused_unresolved(path, &roots) {
                Some(Unresolved::Spelled(Refused::Network)) => {
                    return Err(format!(
                        "automation path rejected: {asked} is on another computer, and no folder that may be {what} is on its share"
                    ));
                }
                Some(Unresolved::Spelled(_)) => return Err(format!("automation path rejected: {asked} names a device, not a file")),
                // Where a link leads is only told by the usual message: it would say what is there.
                Some(Unresolved::Linked) => return Err(outside(&asked, &roots, what)),
                None => {}
            }
        }
        match resolve(path) {
            Ok(resolved) if roots.iter().any(|r| resolved.starts_with(r)) => return Ok(resolved),
            Ok(_) => {}
            // Why a path can't be resolved says what exists there: only told for paths inside a root.
            Err(why) if inside_as_far_as_it_exists(path, &roots) => return Err(format!("automation path rejected: {asked}: {why}")),
            Err(_) => {}
        }
        Err(outside(&asked, &roots, what))
    }

    /// Whether `resolved`, a path already resolved (links followed, as [`resolved`] gives it), lies
    /// in a folder that may be accessed so. Nothing is resolved again: a link made there since
    /// can't move it into a root.
    pub fn holds(&self, resolved: &Path, access: Access) -> bool {
        let write = self.write.iter().any(|r| resolved.starts_with(r));
        write || (access == Access::Read && self.read.iter().any(|r| resolved.starts_with(r)))
    }

    /// The folders as JSON, resolved: `{read: [every folder that may be read], write: [the write roots]}`.
    pub fn to_json(&self) -> serde_json::Value {
        let list = |v: &[PathBuf]| v.iter().map(|p| shown(p)).collect::<Vec<_>>();
        serde_json::json!({
            "read": list(&[self.read.as_slice(), self.write.as_slice()].concat()),
            "write": list(&self.write),
            "allowedServers": self.allowed_servers
        })
    }

    /// The folder files may be opened from (the first read root, else the first write root) and
    /// the one they may be saved to (the first write root): what `agent_folders` names.
    pub fn folders(&self) -> (Option<&Path>, Option<&Path>) {
        let write = self.write.first().map(PathBuf::as_path);
        (self.read.first().map(PathBuf::as_path).or(write), write)
    }
}

/// The `agent_folders` answer (`agent.folders`) for requests confined to `roots`: the suite's
/// `{read_folder, write_folder}` (`null` for a direction they may not use) with `confined`
/// (`false`: not confined, as on the `--control` channel of an app started without roots) and
/// `roots`, every folder they may read and write ([`Roots::to_json`], `null` when not confined).
#[cfg(not(target_arch = "wasm32"))]
pub fn folders_answer(roots: Option<&Roots>) -> serde_json::Value {
    let mut folders = craft_control::agents::AgentFolders::default();
    // As the person typed them, without the `\\?\` a resolved Windows path carries.
    if let Some((read, write)) = roots.map(Roots::folders) {
        folders.read = read.map(|p| PathBuf::from(shown(p)));
        folders.write = write.map(|p| PathBuf::from(shown(p)));
    }
    let mut answer = craft_control::agents::folders_answer(&folders);
    answer["confined"] = serde_json::json!(roots.is_some());
    answer["roots"] = roots.map_or(serde_json::Value::Null, Roots::to_json);
    answer
}

/// The key under which `figcraft-cli mcp` sends the open window the roots it was given, with the
/// request's own parameters under [`WITHIN_PARAMS`]: only `method` and `params` reach the window's
/// agents forwarder, which takes them apart again ([`unwrap_within`]).
pub const WITHIN: &str = "automationWithin";
/// The request's own parameters beside [`WITHIN`].
pub const WITHIN_PARAMS: &str = "automationParams";
/// What `figcraft-cli mcp` asks the open window right after signing in, before it sends a call
/// with its roots ([`wrap_within`]): only a window whose agents forwarder checks them
/// ([`lies_within`]) answers `{"within": true}`. An older one doesn't know the request, and gets no
/// call, as it would run the wrapped parameters as they are and confine nothing to the roots.
pub const WITHIN_PROBE: &str = "agent.within";

/// `params` sent with `within` (a [`Roots::to_json`]): the window runs the request only while the
/// folders it confines the request to lie inside them ([`lies_within`]).
pub fn wrap_within(params: serde_json::Value, within: &serde_json::Value) -> serde_json::Value {
    serde_json::json!({ WITHIN: within, WITHIN_PARAMS: params })
}

/// `params` as [`wrap_within`] sent them, and the roots they came with; anything else as it is.
pub fn unwrap_within(params: serde_json::Value) -> (serde_json::Value, Option<serde_json::Value>) {
    match params {
        serde_json::Value::Object(mut fields) if fields.len() == 2 && fields.contains_key(WITHIN) && fields.contains_key(WITHIN_PARAMS) => {
            let within = fields.remove(WITHIN);
            (fields.remove(WITHIN_PARAMS).unwrap_or_default(), within)
        }
        other => (other, None),
    }
}

/// Whether a request confined to `roots` (`None`: not confined) stays inside `within`, the roots
/// the sender was given ([`wrap_within`]): every folder it may read inside one `within` may read,
/// every folder it may write inside one `within` may write. Checked with the very roots the request
/// then runs under, so nothing can change them between the check and the run (rule 18). The folders
/// in `within` come with the request, so they are compared by name and never looked up on disk
/// (a lookup of a network path would contact that computer, #1094): each must be absolute, without
/// `.` or `..`, as the sender's own resolved roots are, and anything else is refused.
pub fn lies_within(roots: Option<&Roots>, within: &serde_json::Value) -> std::result::Result<(), String> {
    let refuse = |why: String| Err(format!("this request may reach files outside the folders `figcraft-cli mcp` was given: {why}"));
    let Some(roots) = roots else {
        return refuse("the window doesn't confine it to any folder".into());
    };
    let list = |key: &str| -> Option<Vec<String>> { within.get(key)?.as_array()?.iter().map(|p| p.as_str().map(str::to_string)).collect() };
    let (Some(read), Some(write)) = (list("read"), list("write")) else {
        return refuse(format!("no folders came with it ({within})"));
    };
    let named = |dirs: Vec<String>| -> std::result::Result<Vec<PathBuf>, String> {
        dirs.into_iter()
            .map(|d| {
                let path = PathBuf::from(&d);
                let plain = path.is_absolute() && path.components().all(|c| !matches!(c, Component::CurDir | Component::ParentDir));
                if plain { Ok(path) } else { Err(format!("{d}: not an absolute folder")) }
            })
            .collect()
    };
    let (given_read, given_write) = match (named(read), named(write)) {
        (Ok(read), Ok(write)) => (read, write),
        (Err(e), _) | (_, Err(e)) => return refuse(e),
    };
    let given_any = [given_read.as_slice(), given_write.as_slice()].concat();
    let inside = |folder: &Path, given: &[PathBuf]| given.iter().any(|g| Path::new(&shown(folder)).starts_with(g));
    let reads = roots.read.iter().chain(&roots.write).all(|f| inside(f, &given_any));
    let writes = roots.write.iter().all(|f| inside(f, &given_write));
    if reads && writes {
        return Ok(());
    }
    refuse(format!(
        "the window's folders are {}, those it was given {within}; give it automation roots that hold FigCraft's agent folders (Preferences › AI agents), or the roots FigCraft was started with",
        roots.to_json()
    ))
}

/// `path` as a refusal names it. A relative path also says what it was taken as: it is made absolute
/// against the working folder, which differs between a headless server and an app it attaches to.
/// That is done by name, so it tells nothing about what is on disk.
fn taken_as(path: &Path) -> String {
    match std::path::absolute(path) {
        Ok(abs) if path.is_relative() => format!("{} (taken as {})", path.display(), shown(&abs)),
        _ => path.display().to_string(),
    }
}

/// Why `asked` is refused: it is outside every one of `roots`, the folders that may be `what`
/// ("read" or "written"). The message lists those folders, or says that no folder may be `what`
/// when `roots` is empty.
fn outside(asked: &str, roots: &[PathBuf], what: &str) -> String {
    if roots.is_empty() {
        return format!("automation path rejected: no folder may be {what} (no root for it was given): {asked}");
    }
    let shown: Vec<String> = roots.iter().map(|r| shown(r)).collect();
    format!("automation path rejected: {asked} is outside the folders that may be {what}: {}", shown.join(", "))
}

/// Why a path is refused before it is resolved (#1094).
#[derive(Debug, PartialEq, Eq)]
enum Unresolved {
    /// Its spelling leads to another computer ([`Refused::Network`]) or a device ([`Refused::Device`]).
    Spelled(Refused),
    /// A link on the way leads there, or the way there can't be looked at: a link or folder on it
    /// can't be read, it has more than [`MAX_LINKS`] links, or the path can't be made absolute.
    Linked,
}

/// How many links are followed on the way to a path before it is given up on, as on Linux.
const MAX_LINKS: u8 = 40;

/// Why `path` is refused before anything on the way to it is opened, if it is: resolving it would
/// open a path on another computer, which on Windows contacts that computer and may send it the
/// signed-in user's credentials, or open a device (#1094). That is the case when the path as
/// given or made absolute is refused by its spelling ([`refused_spelling`]), or when a link on
/// the way, or on the way on from where one leads, leads to such a path ([`link_refused`]). A path
/// on the share of one of `roots` goes on to the usual check. A path that can't be made absolute
/// is refused as well, rather than left to what comes next.
fn refused_unresolved(path: &Path, roots: &[PathBuf]) -> Option<Unresolved> {
    // Win32 lookups trim a trailing period or space from a name, but not always from one in the middle of a path: refused as given.
    if has_trimmed_name(path) {
        return Some(Unresolved::Linked);
    }
    // Made absolute without looking at the disk (on Windows `GetFullPathNameW`, which also turns a
    // bare device name such as `NUL` into `\\.\NUL`, as opening it would). Like opening, it takes
    // `..` by name, so `link\..\x` is `x` and never goes through the link.
    let Ok(abs) = std::path::absolute(path) else { return Some(Unresolved::Linked) };
    if let Some(why) = [path, abs.as_path()].into_iter().find_map(|p| refused_spelling(&p.to_string_lossy(), roots)) {
        return Some(Unresolved::Spelled(why));
    }
    link_refused(&abs, roots, MAX_LINKS, &on_disk).then_some(Unresolved::Linked)
}

/// What is at a path, looked at without following a link there.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    /// Nothing ([`nothing_there`]): resolving the path meets the same there and goes no further.
    Missing,
    /// Something that can't be looked at (no permission, for one). It may be a link that resolving
    /// the path would still follow, so the path is refused.
    Unreadable,
    /// A file or a folder.
    Plain,
    /// A link, with where it leads (`None` when that can't be read).
    Link(Option<PathBuf>),
}

/// What is at `p` on disk (see [`Entry`]), looked at with [`std::fs::symlink_metadata`], which
/// doesn't follow a link there; a link's target is read with [`std::fs::read_link`].
fn on_disk(p: &Path) -> Entry {
    match std::fs::symlink_metadata(p) {
        Ok(m) if m.is_symlink() => Entry::Link(std::fs::read_link(p).ok()),
        Ok(_) => Entry::Plain,
        Err(e) if nothing_there(&e) => Entry::Missing,
        Err(_) => Entry::Unreadable,
    }
}

/// Whether looking at a path failed with `e` because nothing is there: no such name, a file where
/// a folder was expected, or a name no file can have. Any other failure says nothing about what is
/// there.
fn nothing_there(e: &std::io::Error) -> bool {
    use std::io::ErrorKind::{InvalidFilename, NotADirectory, NotFound};
    matches!(e.kind(), NotFound | NotADirectory | InvalidFilename)
}

/// Why path `p` is refused by its spelling alone, if it is (see [`craft_docpath::resolve`], which
/// reads both `/` and `\` as separators and compares names ignoring case):
/// - on another computer (`\\server\share`, `//server/share`, `\\?\UNC\…`, `\\.\UNC\…`, or a
///   server without a share) and on no root's share;
/// - a device path (`\\.\pipe\…`, `\\?\GLOBALROOT\…`, `\\.\C:\…`), other than a local volume's
///   `\\?\Volume{…}\` or `\\.\Volume{…}\`, which a folder can be mounted as;
/// - or with a device name (`CON`, `NUL`, `COM1.png`, `lpt1 `…) as any of its names: each folder on
///   the way is opened in turn while the path is resolved, and the device behind a name such as
///   `LPT1` can be a printer on another computer.
fn refused_spelling(p: &str, roots: &[PathBuf]) -> Option<Refused> {
    // A native NT name (`\Device\Mup\server\share`) has no prefix for `std` or `craft_docpath`, yet the system follows it to wherever it names.
    if is_native_name(Path::new(p)) {
        return Some(Refused::Device);
    }
    match craft_docpath::resolve(p, None) {
        // With a root passed as the document path (what a link would be relative to), a path on
        // that root's share is allowed.
        Err(Refused::Network) if !roots.iter().any(|r| craft_docpath::resolve(p, Some(r)) != Err(Refused::Network)) => {
            return Some(Refused::Network);
        }
        Err(Refused::Device) if !is_volume(p) => return Some(Refused::Device),
        _ => {}
    }
    // `craft_docpath` stops at the first name it refuses, which may not be the device's.
    p.split(['\\', '/']).any(device_name).then_some(Refused::Device)
}

/// Whether `p` is in a local volume by its `\\?\Volume{…}` (or `\\.\Volume{…}`) name.
fn is_volume(p: &str) -> bool {
    let mut names = p.split(['\\', '/']);
    let (Some(""), Some(""), Some("?" | "."), Some(volume)) = (names.next(), names.next(), names.next(), names.next()) else {
        return false;
    };
    let bytes = volume.as_bytes();
    bytes.len() == 44
        && volume.get(..7).is_some_and(|v| v.eq_ignore_ascii_case("Volume{"))
        && volume.ends_with('}')
        && bytes[7..43].iter().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { *b == b'-' } else { b.is_ascii_hexdigit() })
}

/// Whether a link on the way to `abs` (an absolute path) leads to a path [`refused_spelling`]
/// refuses, following at most `links` links: one that leads to another, or on through further
/// links, is followed too, as resolving the path would. A link that can't be read, a name on the
/// way that can't be looked at ([`Entry::Unreadable`]), or more links than that, are refused as
/// well. Each name on the way is looked at with `look` ([`on_disk`]), which doesn't follow a
/// link: where a link leads is looked at only once its spelling is known not to be refused.
fn link_refused(abs: &Path, roots: &[PathBuf], links: u8, look: &dyn Fn(&Path) -> Entry) -> bool {
    let mut at = PathBuf::new();
    let mut rest = abs.components();
    while let Some(c) = rest.next() {
        at.push(c);
        if !matches!(c, Component::Normal(_)) {
            continue;
        }
        let target = match look(&at) {
            Entry::Plain => continue,
            // Nothing is below what isn't there, so no link either.
            Entry::Missing => return false,
            Entry::Unreadable => return true,
            Entry::Link(target) => target,
        };
        let (Some(links), Some(target)) = (links.checked_sub(1), target) else { return true };
        // Judged as written too: joined onto the link's folder, a rooted target such as `\Device\Mup\x` would keep that folder's drive,
        // and Win32 trims a trailing period or space that the kernel follows as it is.
        if refused_spelling(&target.to_string_lossy(), roots).is_some() || is_rooted_without_drive(&target) || has_trimmed_name(&target) {
            return true;
        }
        // A relative target is relative to the link's folder; an absolute one replaces it.
        let next = lexical(&at.parent().unwrap_or(&at).join(target).join(rest.as_path()));
        return refused_spelling(&next.to_string_lossy(), roots).is_some() || link_refused(&next, roots, links, look);
    }
    false
}

/// Whether `path` is a native NT name (`\Device\…`, `\DosDevices\…`, `\GLOBAL??\…`, `\??\…`, `\Sessions\…`, `\GLOBALROOT\…`), which a link
/// may hold: no prefix for `std`, yet the system follows it to wherever it names.
fn is_native_name(path: &Path) -> bool {
    let bytes = path.as_os_str().as_encoded_bytes();
    [&br"\Device\"[..], &br"\DosDevices\"[..], &br"\GLOBAL??\"[..], &br"\??\"[..], &br"\Sessions\"[..], &br"\GLOBALROOT\"[..]].iter().any(|p| {
        bytes.get(..p.len() - 1).is_some_and(|b| b.eq_ignore_ascii_case(&p[..p.len() - 1])) && matches!(bytes.get(p.len() - 1), None | Some(b'\\'))
    })
}

/// Whether a link's target starts with one separator and no drive (`\RPC Control\x`, `\BaseNamedObjects\x`, `\work`): `std` sees no
/// prefix in it, yet the system reads it in its own object namespace or on the link's drive, and may follow it to wherever it names.
fn is_rooted_without_drive(path: &Path) -> bool {
    matches!(path.as_os_str().as_encoded_bytes(), [b'\\', rest @ ..] if rest.first() != Some(&b'\\'))
}

/// Whether any plain name in `path` ends in a period or a space, which Win32 path handling trims before it looks the name up.
fn has_trimmed_name(path: &Path) -> bool {
    path.components().any(|c| matches!(c, Component::Normal(n) if n.as_encoded_bytes().last().is_some_and(|b| matches!(b, b'.' | b' '))))
}

/// `p` with its `.` and `..` taken by name, as Windows takes them.
fn lexical(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            c => out.push(c),
        }
    }
    out
}

/// Whether `path` lies in one of `roots` once made absolute with its `.` and `..` taken by name and
/// its longest leading part that exists resolved, so links on the way are followed as the roots'
/// were (`/tmp/work/x` is inside root `/private/tmp/work`, a link out of a root leads out of it).
fn inside_as_far_as_it_exists(path: &Path, roots: &[PathBuf]) -> bool {
    let Ok(abs) = std::path::absolute(path) else { return false };
    let folded = lexical(&abs);
    let mut rest: Vec<&OsStr> = Vec::new();
    let mut at = folded.as_path();
    let resolved = loop {
        if let Ok(mut base) = std::fs::canonicalize(at) {
            base.extend(rest.iter().rev());
            break base;
        }
        let (Some(name), Some(parent)) = (at.file_name(), at.parent()) else { return false };
        rest.push(name);
        at = parent;
    };
    roots.iter().any(|r| resolved.starts_with(r))
}

/// Whether `path` lies in the app's own folder `folder`, both resolved (links and `..` followed);
/// false when either can't be resolved.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn within_app_folder(path: &Path, folder: &Path) -> bool {
    matches!((std::fs::canonicalize(path), std::fs::canonicalize(folder)), (Ok(p), Ok(f)) if p.starts_with(&f))
}

/// Whether `a` and `b` are the same file. Comparing opens both, so while roots confine this thread a
/// path that resolving would not be allowed to open (on another computer, or a device: see
/// [`refused_unresolved`]) is never opened. Whether it is the same file can't then be told, and the
/// callers guard against overwriting a file through another name for it, so it counts as the same:
/// the guard keeps asking (a path like that can't be written anyway). A local path outside the
/// roots is compared.
pub fn same_file(a: impl AsRef<Path>, b: impl AsRef<Path>) -> bool {
    let (a, b) = (a.as_ref(), b.as_ref());
    if a == b {
        return true;
    }
    if let Some(scope) = current() {
        let roots = [scope.read.as_slice(), scope.write.as_slice()].concat();
        if cfg!(windows) && [a, b].into_iter().any(|p| refused_unresolved(p, &roots).is_some()) {
            return true;
        }
    }
    same_file::is_same_file(a, b).unwrap_or(false)
}

/// `p` without Windows' `\\?\` prefix, for messages.
fn shown(p: &Path) -> String {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\UNC\") {
        Some(unc) => format!(r"\\{unc}"),
        None => s.strip_prefix(r"\\?\").unwrap_or(&s).to_string(),
    }
}

/// `path` made absolute and resolved: links followed, and for a path that doesn't exist yet its
/// nearest existing folder resolved with the rest appended (plain names only).
fn resolve(path: &Path) -> std::result::Result<PathBuf, String> {
    if path.as_os_str().is_empty() {
        return Err("not a file path".into());
    }
    let abs = std::path::absolute(path).map_err(|e| e.to_string())?;
    let mut rest: Vec<OsString> = Vec::new();
    let mut at = abs.as_path();
    loop {
        match std::fs::canonicalize(at) {
            Ok(mut base) => {
                base.extend(rest.iter().rev());
                return Ok(base);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Writing through a link that leads nowhere would create its target, wherever it is.
                if std::fs::symlink_metadata(at).is_ok() {
                    return Err("a link that leads nowhere".into());
                }
                match at.components().next_back() {
                    Some(Component::Normal(name)) => {
                        plain_name(name)?;
                        rest.push(name.to_os_string());
                    }
                    Some(Component::CurDir) => {}
                    _ => return Err("`..` (or a drive) below a folder that doesn't exist".into()),
                }
                at = at.parent().ok_or("no existing folder")?;
            }
            Err(e) => return Err(e.to_string()),
        }
    }
}

/// A name for a file or folder that doesn't exist yet: on Windows no device (`CON`, `NUL`, `COM1`…)
/// and no alternate data stream (`a:b`).
fn plain_name(name: &OsStr) -> std::result::Result<(), String> {
    if cfg!(windows) {
        let n = name.to_string_lossy();
        if device_name(&n) || n.contains(':') {
            return Err(format!("`{n}` is a device or stream name, not a file"));
        }
    }
    Ok(())
}

/// Whether Windows opens a device for file or folder name `n`: `CON`, `PRN`, `AUX`, `NUL`,
/// `CONIN$`, `CONOUT$`, `COM1`…`COM9` and `LPT1`…`LPT9` (also with `¹`, `²` or `³`), in any case,
/// and with anything after a dot or a colon or trailing spaces (`nul.txt`, `COM1 .png`, `con:x`).
pub(crate) fn device_name(n: &str) -> bool {
    let stem = n.split(['.', ':']).next().unwrap_or_default().trim_end().to_ascii_uppercase();
    matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.chars().count() == 4
            && stem.chars().last().is_some_and(|c| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³')))
}

/// Prefix Windows device-name components of a generated export path with `_`.
/// Apply after character filtering and suffix construction, so a safe suffix stays unchanged.
pub fn escape_device_names(path: &str) -> String {
    path.split('/').map(|name| if device_name(name) { format!("_{name}") } else { name.to_string() }).collect::<Vec<_>>().join("/")
}

thread_local! {
    static ROOTS: RefCell<Option<Arc<Roots>>> = const { RefCell::new(None) };
}

/// Run `f` with this thread's file access confined to `roots` (unchanged when `None`).
pub fn confined<R>(roots: Option<&Arc<Roots>>, f: impl FnOnce() -> R) -> R {
    match roots {
        Some(roots) => scoped(Some(roots.clone()), f),
        None => f(),
    }
}

/// Run `f` unconfined: only for the app's own files, never for a path a command was given.
// Only plugins read from disk use it, and the browser has no disk.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) fn app_owned<R>(f: impl FnOnce() -> R) -> R {
    scoped(None, f)
}

fn scoped<R>(roots: Option<Arc<Roots>>, f: impl FnOnce() -> R) -> R {
    /// Puts the outer scope's roots back, also when `f` panics.
    struct Restore(Option<Arc<Roots>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let outer = self.0.take();
            ROOTS.with(|r| *r.borrow_mut() = outer);
        }
    }
    let _restore = Restore(ROOTS.with(|r| std::mem::replace(&mut *r.borrow_mut(), roots)));
    f()
}

/// The roots this thread's file access is confined to now, if any.
pub fn current() -> Option<Arc<Roots>> {
    ROOTS.with(|r| r.borrow().clone())
}

thread_local! {
    static AUTOMATED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static BY_PERSON: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static WRITES_HELD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The folders a [`create_dir_all`] inside [`writes_held`] would have made ([`held_key`]s).
    static HELD_FOLDERS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    /// The files a [`write`] or save inside [`writes_held`] would have written ([`held_key`]s), with
    /// their bytes.
    static HELD_FILES: RefCell<Vec<(PathBuf, Vec<u8>)>> = const { RefCell::new(Vec::new()) };
    /// What [`folder_ignores_case`] found for each folder asked inside [`writes_held`].
    static CASE_RULES: RefCell<Vec<(PathBuf, Option<bool>)>> = const { RefCell::new(Vec::new()) };
}

/// Run `f` with every write checked as usual (the roots, the path, the folder it goes into) but not
/// made: nothing is written, created, renamed or removed, and a write that would work reports
/// success. A folder or file `f` would create counts as there for its later writes, and
/// [`read_capped`], [`exists`] and [`is_dir`] see it. For a run that only checks what a script
/// would do (`figcraft-cli run --check`).
pub fn writes_held<R>(f: impl FnOnce() -> R) -> R {
    held_writes_discarded(|| {
        HELD_FOLDERS.with(|d| d.take());
        HELD_FILES.with(|d| d.take());
        CASE_RULES.with(|d| d.take());
        with_flag(&WRITES_HELD, f)
    })
}

/// Whether writes are held now ([`writes_held`]): work that would write later, on a thread of its
/// own (a download), isn't started.
pub fn writes_are_held() -> bool {
    WRITES_HELD.with(std::cell::Cell::get)
}

/// `path` resolved for writing, or `None` inside [`writes_held`], where nothing is written.
fn allow_write(path: &Path) -> Result<Option<PathBuf>> {
    let resolved = allow(path, Access::Write)?;
    Ok((!writes_are_held()).then_some(resolved))
}

/// Run `f`, then drop what it held ([`writes_held`]): held files and folders are as before it.
pub fn held_writes_discarded<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(Vec<PathBuf>, Vec<(PathBuf, Vec<u8>)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let (folders, files) = (std::mem::take(&mut self.0), std::mem::take(&mut self.1));
            HELD_FOLDERS.with(|d| *d.borrow_mut() = folders);
            HELD_FILES.with(|d| *d.borrow_mut() = files);
        }
    }
    let _restore = Restore(HELD_FOLDERS.with(|d| d.borrow().clone()), HELD_FILES.with(|d| d.borrow().clone()));
    f()
}

/// `path` made absolute, the way held writes tell files apart: where the folder it goes into
/// ignores case in names, in one case, so two spellings of one file are one file.
fn held_key(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    if ignores_case(&abs) { abs.to_string_lossy().to_lowercase().into() } else { abs }
}

/// Whether the folder `abs` goes into ignores case in names (each folder may have rules of its own,
/// as on Windows, where a new folder takes its parent's): in the nearest folder above `abs` that
/// can be listed, a name in it is found in another case, or on Windows, that folder's own setting
/// says so. Where none can tell, the system's default.
fn ignores_case(abs: &Path) -> bool {
    for dir in abs.ancestors().skip(1) {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        let flipped = entries.flatten().find_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let flipped: String = name.chars().map(|c| if c.is_lowercase() { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() }).collect();
            (flipped != name).then(|| (entry.path(), dir.join(flipped)))
        });
        if let Some((name, flipped)) = flipped {
            return same_file::is_same_file(name, flipped).unwrap_or(false);
        }
        let known = CASE_RULES.with(|r| r.borrow().iter().find(|(d, _)| d == dir).map(|(_, rule)| *rule));
        let rule = known.unwrap_or_else(|| {
            let rule = folder_ignores_case(dir);
            CASE_RULES.with(|r| r.borrow_mut().push((dir.to_path_buf(), rule)));
            rule
        });
        if let Some(rule) = rule {
            return rule;
        }
    }
    cfg!(any(windows, target_os = "macos"))
}

/// Whether folder `dir` ignores case in names by its own setting, when the system keeps one per
/// folder (Windows) and says it: `fsutil` reports it in the system's language, so the report is
/// compared with the one for the Windows folder, which always ignores case.
fn folder_ignores_case(dir: &Path) -> Option<bool> {
    if !cfg!(windows) {
        return None;
    }
    let windows = PathBuf::from(std::env::var_os("SystemRoot")?);
    // Split at the folder's name: what the report says before it and after it.
    let report = |dir: &Path| -> Option<(String, String)> {
        let out = std::process::Command::new(windows.join(r"System32\fsutil.exe")).args(["file", "queryCaseSensitiveInfo"]).arg(dir).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let (before, after) = text.split_once(&*dir.to_string_lossy())?;
        out.status.success().then(|| (before.to_string(), after.to_string()))
    };
    let (mine, insensitive) = (report(dir)?, report(&windows)?);
    // Another sentence (an error) is no answer; the same with another ending is the other setting.
    (mine.0 == insensitive.0).then(|| mine.1 == insensitive.1)
}

/// Inside [`writes_held`]: whether `at` is a folder, or one a held [`create_dir_all`] made.
fn held_is_folder(at: &Path) -> bool {
    let key = held_key(at);
    HELD_FOLDERS.with(|d| d.borrow().iter().any(|made| made.starts_with(&key))) || std::fs::metadata(at).is_ok_and(|m| m.is_dir())
}

/// Inside [`writes_held`]: `f` of the bytes a held write gave file `at`, if one did.
fn held_file_at<R>(at: &Path, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
    HELD_FILES.with(|files| {
        let files = files.borrow();
        // Looked at before the key, which asks the file system: most reads hold nothing.
        if files.is_empty() {
            return None;
        }
        let key = held_key(at);
        files.iter().find(|(file, _)| *file == key).map(|(_, bytes)| f(bytes))
    })
}

/// Inside [`writes_held`]: a name in `abs` (or in `path`, as the caller named it, for the error)
/// that Windows can't give a file or folder, so writing it would fail or reach a device.
fn refuse_unwritable_name(path: &Path, abs: &Path) -> Result<()> {
    if !cfg!(windows) {
        return Ok(());
    }
    let refuse = |why: String| Err(EngineError::Other(format!("{}: {why} on Windows", shown(path))));
    for c in path.components().chain(abs.components()) {
        match c {
            Component::Prefix(p) if matches!(p.kind(), std::path::Prefix::DeviceNS(_)) => return refuse("names a device, not a file".into()),
            Component::Normal(name) => {
                let name = name.to_string_lossy();
                if let Some(c) = name.chars().find(|c| r#"<>"|?*"#.contains(*c) || c.is_control()) {
                    return refuse(format!("a file or folder name can't hold {c:?}"));
                }
                if is_device_name(&name) {
                    return refuse(format!("{name} is a name kept for a device"));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

/// Whether Windows keeps file `name` for a device (`NUL`, `com1.txt`…), with or without an extension.
fn is_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ').to_ascii_uppercase();
    let numbered = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT")).is_some_and(|n| {
        let mut chars = n.chars();
        chars.next().is_some_and(|c| c.is_ascii_digit() || "¹²³".contains(c)) && chars.next().is_none()
    });
    numbered || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
}

/// Inside [`writes_held`]: what would refuse making folder `dir` (`create`), or writing a file into
/// it, without making anything (`path` is what the caller named, for the error). A folder it
/// would make is remembered.
fn held_folder(path: &Path, dir: &Path, create: bool) -> Result<()> {
    let Ok(dir) = std::path::absolute(dir) else { return Ok(()) };
    if create {
        refuse_unwritable_name(path, &dir)?;
    }
    let mut missing = None;
    let mut at = dir.as_path();
    while !held_is_folder(at) {
        if held_file_at(at, |_| ()).is_some() {
            return Err(not_a_folder(path, at));
        }
        match std::fs::metadata(at) {
            Ok(_) => return Err(not_a_folder(path, at)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => missing = Some(at.to_path_buf()),
            // As for a write that is made: the OS says why (a file further up, say, on Unix).
            Err(e) => return Err(EngineError::Other(format!("{}: {}: {e}", shown(path), shown(at)))),
        }
        let Some(up) = at.parent() else { break };
        at = up;
    }
    // A folder would be made in `at`, or a file written into it (when no folder is missing, which
    // is the error then); `at` is on disk or held.
    if create == missing.is_some() {
        refuse_unwritable_folder(path, at)?;
    }
    match missing {
        Some(missing) if !create => Err(no_folder(path, &missing)),
        _ => {
            if create {
                HELD_FOLDERS.with(|d| d.borrow_mut().push(held_key(&dir)));
            }
            Ok(())
        }
    }
}

/// Inside [`writes_held`]: what would refuse writing `bytes` to file `resolved` (`path` as the
/// caller named it). The bytes are kept for later reads of it.
fn held_file(path: &Path, resolved: &Path, bytes: Vec<u8>) -> Result<()> {
    let abs = std::path::absolute(resolved).unwrap_or_else(|_| resolved.to_path_buf());
    refuse_unwritable_name(path, &abs)?;
    if held_is_folder(&abs) {
        return Err(EngineError::Other(format!("{}: is a folder, not a file", shown(path))));
    }
    abs.parent().map_or(Ok(()), |dir| held_folder(path, dir, false))?;
    let key = held_key(&abs);
    HELD_FILES.with(|f| {
        let mut files = f.borrow_mut();
        files.retain(|(file, _)| *file != key);
        files.push((key, bytes));
    });
    Ok(())
}

/// Inside [`writes_held`]: refuse when nothing may be created in folder `at` (`path` is what the
/// caller named, for the error), as making the file or folder would.
fn refuse_unwritable_folder(path: &Path, at: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use rustix::fs::{Access, access};
        // The OS answers for this process: owner, groups, access lists, read-only mounts, root.
        let refused = |e: rustix::io::Errno| matches!(e, rustix::io::Errno::ACCESS | rustix::io::Errno::PERM | rustix::io::Errno::ROFS);
        if std::fs::metadata(at).is_ok_and(|m| m.is_dir()) && access(at, Access::WRITE_OK | Access::EXEC_OK).is_err_and(refused) {
            return Err(EngineError::Other(format!("{}: nothing may be created in {}", shown(path), shown(at))));
        }
    }
    #[cfg(not(unix))]
    let _ = (path, at);
    Ok(())
}

fn not_a_folder(path: &Path, at: &Path) -> EngineError {
    EngineError::Other(format!("{}: {} is a file, not a folder", shown(path), shown(at)))
}

fn no_folder(path: &Path, missing: &Path) -> EngineError {
    EngineError::Other(format!("{}: folder does not exist: {} (create it first)", shown(path), shown(missing)))
}

/// Run `f` with the thread-local `flag` set, putting the outer value back, also when `f` panics.
fn with_flag<R>(flag: &'static std::thread::LocalKey<std::cell::Cell<bool>>, f: impl FnOnce() -> R) -> R {
    struct Restore(&'static std::thread::LocalKey<std::cell::Cell<bool>>, bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            self.0.with(|a| a.set(self.1));
        }
    }
    let _restore = Restore(flag, flag.with(|a| a.replace(true)));
    f()
}

/// Run `f` as a request from outside the person's own hands: the control channel (`--control`,
/// `--attach`), an agent in the open window, the in-app agent. What only the person may choose
/// ([`automated`]) is refused inside it, with or without automation roots, also within
/// [`by_person`].
pub fn from_automation<R>(f: impl FnOnce() -> R) -> R {
    with_flag(&AUTOMATED, f)
}

/// Run `f` as the person's own input in the window (their pointer and keys), which a window
/// started with automation roots confines too: there the roots alone don't make it automation, so
/// the person still changes what only they may choose. [`from_automation`] inside it still counts.
pub fn by_person<R>(f: impl FnOnce() -> R) -> R {
    with_flag(&BY_PERSON, f)
}

/// Whether this thread runs a request from automation now ([`from_automation`]) or confined to
/// automation roots outside the person's own input ([`by_person`]): then nothing may grant agents
/// more, such as letting them into the window.
pub fn automated() -> bool {
    AUTOMATED.with(std::cell::Cell::get) || (current().is_some() && !BY_PERSON.with(std::cell::Cell::get))
}

/// Why this thread's work may not reach the network now, if it may not (#1095): the automation
/// roots keep an agent to the folders it was given, so while they confine it nothing is published,
/// hosted, joined or fetched from a server either. The engine reaches the network only through the
/// live link (`crate::live::Lives`), which asks this first.
pub fn network_refused() -> Option<String> {
    current().map(|_| NETWORK_REFUSED.to_string())
}

/// What a confined command that would reach the network says.
pub const NETWORK_REFUSED: &str = "automation roots are set: commands don't reach the network (publishing, live sessions, team libraries, plugin directories, link previews and plugin web requests are off)";

/// The path to use for `access` to `path`: resolved when confined, else as given.
pub fn allow(path: impl AsRef<Path>, access: Access) -> Result<PathBuf> {
    let path = path.as_ref();
    match current() {
        Some(roots) => roots.check(path, access).map_err(EngineError::Other),
        None => Ok(path.to_path_buf()),
    }
}

/// `path` with its links followed, when it may be read now.
pub fn resolved(path: impl AsRef<Path>) -> Result<PathBuf> {
    resolve(&allow(path, Access::Read)?).map_err(EngineError::Other)
}

/// Whether `path` may be accessed so now.
pub fn allowed(path: impl AsRef<Path>, access: Access) -> bool {
    allow(path, access).is_ok()
}

fn io(path: &Path) -> impl Fn(std::io::Error) -> EngineError + '_ {
    move |e| EngineError::Other(format!("{}: {e}", path.display()))
}

/// `bytes` for a person: "300 bytes", "12 MB", "6.5 GB".
fn size(bytes: u64) -> String {
    match bytes {
        b if b < 1 << 20 => format!("{b} bytes"),
        b if b < 1 << 30 => format!("{} MB", b.div_ceil(1 << 20)),
        b => format!("{:.1} GB", b as f64 / f64::from(1u32 << 30)),
    }
}

/// The bytes of file `path`, at most `max` of them. A folder, a device, a pipe or a file larger
/// than `max` is refused before anything is read, so a path a caller gives can't fill memory or
/// wait forever (#1114). Every whole-file read of a path goes through here.
pub fn read_capped(path: impl AsRef<Path>, max: u64) -> Result<Vec<u8>> {
    use std::io::Read as _;
    let path = path.as_ref();
    let p = allow(path, Access::Read)?;
    let refuse = |why: String| EngineError::Other(format!("{}: {why}", path.display()));
    let too_large = |len: u64| refuse(format!("is {}, more than the {} allowed here", size(len), size(max)));
    // What an earlier held write gave it ([`writes_held`]), not what is on disk.
    if let Some(held) = held_file_at(&p, |bytes| if bytes.len() as u64 > max { Err(too_large(bytes.len() as u64)) } else { Ok(bytes.to_vec()) }) {
        return held;
    }
    // Looked at before opening: opening a pipe waits for whoever writes it.
    let meta = std::fs::metadata(&p).map_err(io(path))?;
    if meta.is_dir() {
        return Err(refuse("is a folder, not a file".into()));
    }
    if !meta.is_file() {
        return Err(refuse("isn't a regular file (a device or a pipe?), so it isn't read".into()));
    }
    if meta.len() > max {
        return Err(too_large(meta.len()));
    }
    let f = std::fs::File::open(p).map_err(io(path))?;
    // What was opened, not what was looked at: the path could have been swapped in between.
    let meta = f.metadata().map_err(io(path))?;
    if !meta.is_file() {
        return Err(refuse("isn't a regular file (a device or a pipe?), so it isn't read".into()));
    }
    if meta.len() > max {
        return Err(too_large(meta.len()));
    }
    let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
    f.take(max.saturating_add(1)).read_to_end(&mut bytes).map_err(io(path))?;
    // It grew after it was looked at.
    if bytes.len() as u64 > max {
        return Err(refuse(format!("grew past the {} allowed here while it was read", size(max))));
    }
    Ok(bytes)
}

/// File `path` opened for reading.
pub fn open(path: impl AsRef<Path>) -> Result<std::fs::File> {
    let path = path.as_ref();
    std::fs::File::open(allow(path, Access::Read)?).map_err(io(path))
}

/// What the file system says about `path` itself (a link is not followed).
pub fn link_metadata(path: impl AsRef<Path>) -> Result<std::fs::Metadata> {
    let path = path.as_ref();
    std::fs::symlink_metadata(allow(path, Access::Read)?).map_err(io(path))
}

/// What the file system says about `path` (links followed).
pub fn metadata(path: impl AsRef<Path>) -> Result<std::fs::Metadata> {
    let path = path.as_ref();
    std::fs::metadata(allow(path, Access::Read)?).map_err(io(path))
}

/// Whether `path` is a folder (false when it may not be read).
pub fn is_dir(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    match held_kind(path) {
        Some(folder) => folder,
        None => metadata(path).is_ok_and(|m| m.is_dir()),
    }
}

/// Whether `path` exists (false when it may not be read).
pub fn exists(path: impl AsRef<Path>) -> bool {
    let path = path.as_ref();
    held_kind(path).is_some() || metadata(path).is_ok()
}

/// Inside [`writes_held`], when a held write made `path` and it may be read: whether it is a folder.
fn held_kind(path: &Path) -> Option<bool> {
    let p = allow(path, Access::Read).ok().filter(|_| writes_are_held())?;
    let key = held_key(&p);
    match held_file_at(&p, |_| ()) {
        Some(()) => Some(false),
        None => HELD_FOLDERS.with(|d| d.borrow().iter().any(|made| made.starts_with(&key))).then_some(true),
    }
}

/// Whether the file system says `path` isn't there: not when it may not be read, or when looking
/// fails another way (no permission now, a drive not ready), which may pass.
pub fn is_gone(path: impl AsRef<Path>) -> bool {
    allow(path.as_ref(), Access::Read).is_ok_and(|p| std::fs::metadata(p).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound))
}

/// The paths of the entries of folder `path`.
pub fn read_dir(path: impl AsRef<Path>) -> Result<Vec<PathBuf>> {
    let path = path.as_ref();
    let dir = allow(path, Access::Read)?;
    Ok(std::fs::read_dir(&dir).map_err(io(path))?.flatten().map(|e| e.path()).collect())
}

/// Open a regular file at `path` for reading after checking automation roots and size cap `max`,
/// returning the resolved path, open file handle, and byte length (#1114, #1313).
#[cfg(not(target_arch = "wasm32"))]
pub fn open_capped(path: impl AsRef<Path>, max: u64) -> Result<(PathBuf, std::fs::File, u64)> {
    let path = path.as_ref();
    let p = allow(path, Access::Read)?;
    let refuse = |why: String| EngineError::Other(format!("{}: {why}", path.display()));
    let meta = std::fs::metadata(&p).map_err(io(path))?;
    if meta.is_dir() {
        return Err(refuse("is a folder, not a file".into()));
    }
    if !meta.is_file() {
        return Err(refuse("isn't a regular file (a device or a pipe?), so it isn't read".into()));
    }
    if meta.len() > max {
        return Err(refuse(format!("is {}, more than the {} allowed here", size(meta.len()), size(max))));
    }
    let f = std::fs::File::open(&p).map_err(io(path))?;
    let meta = f.metadata().map_err(io(path))?;
    if !meta.is_file() {
        return Err(refuse("isn't a regular file (a device or a pipe?), so it isn't read".into()));
    }
    if meta.len() > max {
        return Err(refuse(format!("is {}, more than the {} allowed here", size(meta.len()), size(max))));
    }
    Ok((p, f, meta.len()))
}

/// If `path` is a native `.figcraft` ZIP archive on disk, open it directly through the seekable
/// lazy-image reader without copying the whole file into memory (#1313). Returns `Ok(None)` if
/// the file is not a native `.figcraft` ZIP (e.g. bare JSON, `.fig`, `.sketch`), leaving the
/// caller to fall back to the byte-buffer loader.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_native_file(path: impl AsRef<Path>, max: u64) -> Result<Option<figcraft_format::Loaded>> {
    // A held save ([`writes_held`]) is read by the byte-buffer loader, through [`read_capped`].
    if held_file_at(&allow(path.as_ref(), Access::Read)?, |_| ()).is_some() {
        return Ok(None);
    }
    let (resolved, mut file, len) = open_capped(path, max)?;
    if !figcraft_format::is_native_archive_file(&mut file).map_err(|e| EngineError::Other(e.to_string()))? {
        return Ok(None);
    }
    figcraft_format::load_file_from(&resolved, file, len, figcraft_format::DEFAULT_ENCODED_CACHE_BYTES)
        .map(Some)
        .map_err(|e| EngineError::Other(e.to_string()))
}

/// Stream a `.figcraft` archive with history and branches directly to `path` through a sibling
/// staging file and atomic rename, enforcing automation write roots (#1313). `before_replace` runs
/// right before the rename and can still refuse it; what it returns is held until the rename is
/// done. Returns bytes written.
#[cfg(not(target_arch = "wasm32"))]
pub fn save_native_file<Held>(
    path: impl AsRef<Path>,
    doc: &figcraft_doc::Document,
    thumbnail_png: Option<&[u8]>,
    versions: &[figcraft_format::Version],
    branches: &[figcraft_format::Branch],
    extra_stores: &[Arc<dyn figcraft_doc::ImageLoader>],
    before_replace: impl FnOnce() -> Result<Held>,
) -> Result<u64> {
    let path = path.as_ref();
    let dest = allow(path, Access::Write)?;
    if writes_are_held() {
        // What would refuse the save still does.
        before_replace()?;
        // shortcut: images only `extra_stores` hold are left out of the held copy a later step
        // reads; stream them in if a check ever needs their pixels.
        let bytes =
            figcraft_format::save_bytes_with_history(doc, thumbnail_png, versions, branches).map_err(|e| EngineError::Other(e.to_string()))?;
        let len = bytes.len() as u64;
        held_file(path, &dest, bytes)?;
        return Ok(len);
    }
    let mut refused = None;
    let check = || {
        before_replace().map_err(|e| {
            let format_error = figcraft_format::FormatError::Io(e.to_string());
            refused = Some(e);
            format_error
        })
    };
    let written = figcraft_format::save_file_with_history(doc, &dest, thumbnail_png, versions, branches, extra_stores, check);
    // The refusal keeps its own error, not the format crate's wording of it.
    refused.map_or_else(|| written.map_err(|e| EngineError::Other(e.to_string())), Err)
}

/// The first folder on the way to `path` that does not exist yet (`None` when its parent folder
/// exists, or when it can't be looked at, so the OS error speaks for itself). A file where a
/// folder should be is not a missing folder.
#[cfg(not(target_arch = "wasm32"))]
fn missing_folder(path: &Path) -> Option<PathBuf> {
    let abs = std::path::absolute(path).ok()?;
    let mut at = abs.parent()?;
    let mut first = None;
    loop {
        match std::fs::metadata(at) {
            Ok(meta) => return if meta.is_dir() { first } else { None },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => first = Some(at.to_path_buf()),
            Err(_) => return None,
        }
        at = at.parent()?;
    }
}

/// Write `bytes` to `path` through a uniquely named staging file and one atomic rename (see
/// [`figcraft_format::write_file_atomic`]). A missing parent folder is named in the error instead
/// of leaving the caller with a raw OS error (#3559); nothing is created for it.
pub fn write(path: impl AsRef<Path>, bytes: &[u8]) -> Result<()> {
    let path = path.as_ref();
    let resolved = allow(path, Access::Write)?;
    if writes_are_held() {
        return held_file(path, &resolved, bytes.to_vec());
    }
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(missing) = missing_folder(&resolved) {
        return Err(no_folder(path, &missing));
    }
    write_atomic(&resolved, bytes).map_err(io(path))
}

#[cfg(not(target_arch = "wasm32"))]
fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    figcraft_format::write_file_atomic(path, bytes)
}

#[cfg(target_arch = "wasm32")]
fn write_atomic(_: &Path, _: &[u8]) -> std::io::Result<()> {
    Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "no file system in the browser"))
}

/// A file's saved generation. Identity distinguishes atomic replacements made within the same
/// filesystem timestamp tick, even when the encoded files have the same length (#1388).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub(crate) len: u64,
    pub(crate) modified: Option<std::time::SystemTime>,
    pub(crate) identity: Option<u64>,
}

impl Stamp {
    /// As one line of text, kept beside a recovery copy so the next run knows which saved file
    /// the copy's changes were made on (#3470); [`Self::parse`] reads it back.
    pub fn to_text(&self) -> String {
        let modified = self.modified.and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_nanos());
        let or_dash = |v: Option<String>| v.unwrap_or_else(|| "-".into());
        format!("{} {} {}", self.len, or_dash(modified.map(|m| m.to_string())), or_dash(self.identity.map(|i| i.to_string())))
    }

    /// A stamp written by [`Self::to_text`] (`None` when it isn't one).
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.trim().split(' ');
        let len = parts.next()?.parse().ok()?;
        let field = |p: Option<&str>| -> Option<Option<u128>> {
            match p? {
                "-" => Some(None),
                v => v.parse().ok().map(Some),
            }
        };
        let modified = field(parts.next())?;
        let identity = field(parts.next())?;
        if parts.next().is_some() {
            return None;
        }
        let modified = match modified {
            Some(n) => Some(std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_nanos(u64::try_from(n).ok()?))?),
            None => None,
        };
        Some(Self { len, modified, identity: identity.map(u64::try_from).transpose().ok()? })
    }
}

/// Read a confined file's size, modification time and native identity without retaining an open
/// descriptor. Non-files and paths outside the active read roots are refused.
pub fn stamp(path: impl AsRef<Path>) -> Result<Stamp> {
    use std::hash::{Hash, Hasher};

    let path = allow(path, Access::Read)?;
    let metadata = std::fs::metadata(&path).map_err(io(&path))?;
    if !metadata.is_file() {
        return Err(EngineError::Other(format!("{} is not a file", path.display())));
    }
    // same-file hashes its platform's file identity (device/inode or volume/file index). Drop
    // the handle here: watching many files must not keep one descriptor open for each of them.
    let identity = same_file::Handle::from_path(&path).ok().map(|handle| {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        handle.hash(&mut hash);
        hash.finish()
    });
    Ok(Stamp { len: metadata.len(), modified: metadata.modified().ok(), identity })
}

/// Create folder `path` and the folders above it that are missing.
pub fn create_dir_all(path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref();
    let resolved = allow(path, Access::Write)?;
    if writes_are_held() {
        return held_folder(path, &resolved, true);
    }
    std::fs::create_dir_all(resolved).map_err(io(path))
}

/// Remove folder `path` and everything in it.
pub fn remove_dir_all(path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref();
    let Some(resolved) = allow_write(path)? else { return Ok(()) };
    std::fs::remove_dir_all(resolved).map_err(io(path))
}

/// Rename `from` to `to` (both written).
pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<()> {
    let from = from.as_ref();
    let (Some(old), Some(new)) = (allow_write(from)?, allow_write(to.as_ref())?) else { return Ok(()) };
    std::fs::rename(old, new).map_err(io(from))
}

#[cfg(not(target_arch = "wasm32"))]
pub struct WatchfacePublish {
    /// The complete destination is already present. Only staging cleanup was not confirmed.
    pub cleanup_warning: bool,
}

#[cfg(not(target_arch = "wasm32"))]
fn watchface_new_path(path: &Path, captured: Option<&Arc<Roots>>) -> Result<(PathBuf, PathBuf)> {
    let reject = || EngineError::Other("Watchface export requires a new local .zip file in an existing authorized folder".into());
    let spelling = path.to_str().ok_or_else(reject)?;
    let leaf = path.file_name().and_then(OsStr::to_str).ok_or_else(reject)?;
    if !path.is_absolute()
        || spelling.ends_with(['/', '\\'])
        || spelling.ends_with("/.")
        || spelling.ends_with("\\.")
        || spelling.contains('\0')
        || leaf.contains([':', '/', '\\'])
        || leaf.ends_with(['.', ' '])
        || device_name(leaf)
        || path.extension().and_then(OsStr::to_str).is_none_or(|e| !e.eq_ignore_ascii_case("zip"))
        || path.components().any(|c| matches!(c, Component::ParentDir))
    {
        return Err(reject());
    }
    #[cfg(windows)]
    {
        use std::path::Prefix;
        if !matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
            || path.components().any(|c| matches!(c, Component::Normal(n) if n.to_string_lossy().contains(':') || device_name(&n.to_string_lossy())))
            || has_trimmed_name(path)
            || refused_spelling(spelling, &[]).is_some()
        {
            return Err(reject());
        }
    }
    #[cfg(windows)]
    if refused_unresolved(path, &[]).is_some() {
        return Err(reject());
    }
    let asked_parent = path.parent().ok_or_else(reject)?;
    let live = current();
    // Independently enforce both scopes. Never let a delayed callback replace its captured roots.
    let mut checked = Vec::new();
    for roots in [captured, live.as_ref()].into_iter().flatten() {
        checked.push((
            roots.check(asked_parent, Access::Write).map_err(EngineError::Other)?,
            roots.check(path, Access::Write).map_err(EngineError::Other)?,
        ));
    }
    let parent = std::fs::canonicalize(asked_parent).map_err(io(path))?;
    if !std::fs::metadata(&parent).map_err(io(path))?.is_dir() {
        return Err(reject());
    }
    let target = parent.join(leaf);
    if checked.iter().any(|(p, t)| p != &parent || t != &target) {
        return Err(reject());
    }
    match std::fs::symlink_metadata(&target) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((parent, target)),
        Ok(_) => Err(EngineError::Other("Watchface export destination already exists; choose a new file".into())),
        Err(e) => Err(io(path)(e)),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn watchface_parent_handle(parent: &Path) -> std::io::Result<same_file::Handle> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Pin the selected directory against rename/removal while publishing.
        opts.share_mode(0x1 | 0x2).custom_flags(0x0200_0000);
    }
    same_file::Handle::from_file(opts.open(parent)?)
}
#[cfg(not(target_arch = "wasm32"))]
fn watchface_same_entry(path: &Path, id: &same_file::Handle, dir: bool) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| if dir { m.is_dir() } else { m.is_file() })
        && same_file::Handle::from_path(path).is_ok_and(|h| &h == id)
}

/// Publish prevalidated Stage A ZIP bytes produced by the native kit engine. The signature and
/// size checks are only sanity checks, not a general ZIP parser. There is no replacement, direct-write
/// or copy fallback. A filesystem without same-directory hard links is an ordinary error. The user
/// selects a trusted local directory (including its Windows ACL); mapped-drive locality is not proved
/// by spelling. This is not a hostile-directory or power-loss durability guarantee.
#[cfg(not(target_arch = "wasm32"))]
pub fn write_watchface_zip_new(path: &Path, bytes: &[u8], captured: Option<&Arc<Roots>>) -> Result<WatchfacePublish> {
    watchface_publish_with(path, bytes, captured, |_, _| Ok(()), |s, t| std::fs::hard_link(s, t))
}
#[cfg(not(target_arch = "wasm32"))]
fn watchface_publish_with(
    path: &Path,
    bytes: &[u8],
    captured: Option<&Arc<Roots>>,
    before_link: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
    link: impl FnOnce(&Path, &Path) -> std::io::Result<()>,
) -> Result<WatchfacePublish> {
    use std::io::{self, Write};
    use std::sync::atomic::{AtomicU64, Ordering};
    if automated() {
        return Err(EngineError::Other("Only a person's native save dialog may publish a watchface ZIP".into()));
    }
    if !bytes.starts_with(b"PK\x03\x04") || bytes.len() > 32 * 1024 * 1024 {
        return Err(EngineError::Other("Invalid or oversized watchface resource ZIP".into()));
    }
    let (parent, target) = watchface_new_path(path, captured)?;
    let parent_id = watchface_parent_handle(&parent).map_err(self::io(path))?;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut stage_file = None;
    for _ in 0..3 {
        let stage = parent.join(format!(".figcraft-watchface-stage-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        let mut opts = std::fs::OpenOptions::new();
        opts.read(true).write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&stage) {
            Ok(file) => {
                stage_file = Some((stage, file));
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(self::io(path)(e)),
        }
    }
    let (stage, mut file) = stage_file.ok_or_else(|| EngineError::Other("Couldn't reserve a private watchface staging file".into()))?;
    let stage_id = match file.try_clone().and_then(same_file::Handle::from_file) {
        Ok(id) => id,
        Err(e) => return Err(EngineError::Other(format!("{}: {e}; staging cleanup unconfirmed", path.display()))), // identity unknown; do not delete a possibly replaced path
    };
    let owns_stage = || watchface_same_entry(&parent, &parent_id, true) && watchface_same_entry(&stage, &stage_id, false);
    let filled = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let result = filled.and_then(|()| before_link(&stage, &target)).and_then(|()| {
        if !owns_stage() {
            return Err(io::Error::other("Watchface staging file or parent changed"));
        }
        // Reapply the original spelling and scopes after staging too. This check alone is not
        // the no-overwrite guarantee: hard_link is the single atomic exclusive publication.
        if !matches!(watchface_new_path(path,captured), Ok((p,t)) if p==parent && t==target) {
            return Err(io::Error::other("Watchface destination or authority changed"));
        }
        link(&stage, &target)
    });
    let cleanup = owns_stage() && std::fs::remove_file(&stage).is_ok();
    match result {
        Ok(()) => Ok(WatchfacePublish { cleanup_warning: !cleanup }),
        Err(e) if !cleanup => Err(EngineError::Other(format!("{}: {e}; staging cleanup unconfirmed", path.display()))),
        Err(e) => Err(self::io(path)(e)),
    }
}

#[cfg(test)]
mod tests;
