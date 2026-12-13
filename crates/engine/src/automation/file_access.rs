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
#[derive(Clone, Debug)]
pub struct Roots {
    read: Vec<PathBuf>,
    write: Vec<PathBuf>,
    /// Handles to the write roots, opened once when the roots are made and kept beside their
    /// paths (same order): confined creation and writes operate through these, so the folder
    /// they act in is the folder that was authorized, never a same-named replacement opened
    /// by path later (#3559). Not part of equality: two `Roots` are the same roots when their
    /// folders are.
    #[cfg(not(target_arch = "wasm32"))]
    write_dirs: Vec<Arc<cap_std::fs::Dir>>,
    allowed_servers: Vec<String>,
}

impl PartialEq for Roots {
    fn eq(&self, other: &Self) -> bool {
        self.read == other.read && self.write == other.write && self.allowed_servers == other.allowed_servers
    }
}

impl Eq for Roots {}

/// Whether `p` is on another computer (a UNC path: verbatim `\\?\UNC\...` as
/// canonicalization produces it, or plain `\\server\share\...`). cap-primitives
/// cannot build paths under such a root: winx retrieves the directory's final
/// path with `GetFinalPathNameByHandleW` (always an extended path), the prefix
/// is stripped, and the result (`\UNC\server\...`) is a path Windows rejects —
/// so its directory creation, rename and removal fail on shares and can leave
/// staging files behind. Its handle-relative opens (`open_dir`, `open_with`)
/// do work, so UNC roots use [`write_anchored_unc`] / [`ensure_dir_anchored`]:
/// anchored traversal throughout, with `std` (which handles verbatim paths)
/// only for the `mkdir` syscall and the final rename, each bracketed by
/// identity checks against the anchored handles (and verified again after
/// the rename, with rollback on mismatch).
#[cfg(not(target_arch = "wasm32"))]
fn is_unc_root(p: &Path) -> bool {
    let s = p.to_string_lossy();
    s.starts_with(r"\\?\UNC\") || (s.starts_with(r"\\") && !s.starts_with(r"\\?\") && !s.starts_with(r"\\.\"))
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
        let write = resolve("--automation-write-root", write)?;
        // Open each write root's handle now, while its path is being authorized: later
        // operations reuse these handles instead of opening the pathname again.
        #[cfg(not(target_arch = "wasm32"))]
        let write_dirs = write
            .iter()
            .map(|p| {
                cap_std::fs::Dir::open_ambient_dir(p, cap_std::ambient_authority())
                    .map(Arc::new)
                    .map_err(|e| format!("--automation-write-root {}: {e}", p.display()))
            })
            .collect::<std::result::Result<Vec<_>, String>>()?;
        Ok(Self {
            read: resolve("--automation-read-root", read)?,
            write,
            #[cfg(not(target_arch = "wasm32"))]
            write_dirs,
            allowed_servers: Vec::new(),
        })
    }

    /// Roots that let nothing be read or written: for agents whose folders couldn't be opened.
    pub fn none() -> Self {
        Self {
            read: Vec::new(),
            write: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            write_dirs: Vec::new(),
            allowed_servers: Vec::new(),
        }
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
    // Looked at before opening: opening a pipe waits for whoever writes it.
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
    let f = std::fs::File::open(p).map_err(io(path))?;
    // What was opened, not what was looked at: the path could have been swapped in between.
    let meta = f.metadata().map_err(io(path))?;
    if !meta.is_file() {
        return Err(refuse("isn't a regular file (a device or a pipe?), so it isn't read".into()));
    }
    if meta.len() > max {
        return Err(refuse(format!("is {}, more than the {} allowed here", size(meta.len()), size(max))));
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
    metadata(path).is_ok_and(|m| m.is_dir())
}

/// Whether `path` exists (false when it may not be read).
pub fn exists(path: impl AsRef<Path>) -> bool {
    metadata(path).is_ok()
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

/// Which write root `resolved` lies in (the longest match), as an index into `roots.write`
/// (and the parallel `roots.write_dirs`).
#[cfg(not(target_arch = "wasm32"))]
fn write_root_index(roots: &Roots, resolved: &Path) -> Option<usize> {
    roots
        .write
        .iter()
        .enumerate()
        .filter(|(_, r)| resolved.starts_with(r.as_path()))
        .max_by_key(|(i, r)| (r.components().count(), *i))
        .map(|(i, _)| i)
}

/// Write `bytes` to `resolved` (already authorized, inside `root`) with every step anchored
/// at a handle to `root` or a folder under it: the missing parents are created through the
/// root handle, the staging file is created exclusively in the parent handle, and the rename
/// happens between two names in that same handle. A component swapped for a link mid-write
/// can therefore not redirect the creation or the file outside the root, which pathname
/// checks alone could not guarantee (#3559). The one thing a handle cannot show is its own
/// pathname moving under it (a relocated parent on Unix), so the parent's pathname identity
/// is re-verified around the rename and a mismatch rolls back and refuses. Mirrors
/// [`figcraft_format::write_file_atomic`]'s staging discipline.
#[cfg(not(target_arch = "wasm32"))]
fn write_anchored(root: &Path, root_dir: &cap_std::fs::Dir, resolved: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    static STAGING: AtomicU64 = AtomicU64::new(0);
    let refused = |why: &str| std::io::Error::new(std::io::ErrorKind::InvalidInput, why.to_string());
    let rel = resolved.strip_prefix(root).map_err(|_| refused("resolved path is outside its write root"))?;
    let file_name = rel.file_name().ok_or_else(|| refused("the destination has no file name"))?;
    let parent_rel = rel.parent().unwrap_or_else(|| Path::new(""));
    if !parent_rel.as_os_str().is_empty() {
        root_dir.create_dir_all(parent_rel)?;
    }
    // The parent handle is opened from (or cloned from) the authorized root's handle:
    // the pathname is never opened again.
    let parent_dir = if parent_rel.as_os_str().is_empty() { root_dir.try_clone()? } else { root_dir.open_dir(parent_rel)? };
    let mut options = cap_std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    for _ in 0..3 {
        let mut tmp = file_name.to_os_string();
        tmp.push(format!(".tmp-figcraft-{}-{}", std::process::id(), STAGING.fetch_add(1, Relaxed)));
        let tmp = PathBuf::from(tmp);
        match parent_dir.open_with(&tmp, &options) {
            Ok(mut file) => {
                // The replacement keeps the destination's permissions from the start, as in
                // `write_file_atomic`, so a private file is never readable under default ones.
                if let Ok(old) = parent_dir.metadata(file_name) {
                    let _ = file.set_permissions(old.permissions());
                }
                if let Err(e) = file.write_all(bytes) {
                    let _ = parent_dir.remove_file(&tmp);
                    return Err(e);
                }
                // The parent handle is not a pathname: on Unix the folder can
                // be moved while its handle is open, and a handle-relative
                // rename would then land in the moved folder while reporting
                // the original destination. Verify the parent still sits at
                // its authorized pathname before the rename, and again after
                // it — a mismatch rolls the file back to its staging name in
                // the same handle and refuses, so a relocated parent never
                // reports a successful export at the new location.
                let parent_path = root.join(parent_rel);
                if !same_folder(&parent_dir, &parent_path) {
                    let _ = parent_dir.remove_file(&tmp);
                    return Err(refused("the destination folder changed while it was being written"));
                }
                return match parent_dir.rename(&tmp, &parent_dir, file_name) {
                    Ok(()) => {
                        if same_folder(&parent_dir, &parent_path) {
                            Ok(())
                        } else {
                            let _ = parent_dir.rename(Path::new(file_name), &parent_dir, &tmp);
                            let _ = parent_dir.remove_file(&tmp);
                            Err(refused("the destination folder changed while it was being written"))
                        }
                    }
                    Err(e) => {
                        let _ = parent_dir.remove_file(&tmp);
                        Err(e)
                    }
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free staging name next to the file"))
}

/// Whether the retained handle `dir` and the pathname `root` still identify the
/// authorized write root: the folder is there, its pathname still resolves to
/// the authorized path, and both name the same folder. Runs before every
/// confined creation/write, so a root that was removed or relocated (with a
/// different folder at its pathname) is refused instead of silently writing
/// to the original folder away from the reported destination.
#[cfg(not(target_arch = "wasm32"))]
fn verify_root_itself(dir: &cap_std::fs::Dir, root: &Path, asked: &Path) -> Result<()> {
    let meta = dir.metadata(".").map_err(io(asked))?;
    if !meta.is_dir() {
        return Err(EngineError::Other(format!("{}: not a folder", shown(asked))));
    }
    let at_path = std::fs::metadata(root).map_err(io(asked))?;
    if !at_path.is_dir() {
        return Err(EngineError::Other(format!("{}: not a folder", shown(asked))));
    }
    if std::fs::canonicalize(root).map_err(io(asked))? != root {
        return Err(EngineError::Other(format!("automation path rejected: {} is no longer the authorized write root", shown(asked))));
    }
    let handle_file = dir.try_clone().map_err(io(asked))?.into_std_file();
    let handle_id = same_file::Handle::from_file(handle_file).map_err(io(asked))?;
    let path_id = same_file::Handle::from_path(root).map_err(io(asked))?;
    if handle_id != path_id {
        return Err(EngineError::Other(format!("automation path rejected: {} is a different folder than the authorized write root", shown(asked))));
    }
    Ok(())
}

/// Remove the staging file `name` in the anchored `parent` directory through its
/// handle (cap-primitives' `remove_file` builds the broken UNC path, see
/// [`is_unc_root`]): on Windows the file is opened relative to the handle with
/// `DELETE_ON_CLOSE` and deleted when that handle drops; the caller must have
/// closed its own handle to the file first.
#[cfg(not(target_arch = "wasm32"))]
fn remove_anchored(parent: &cap_std::fs::Dir, name: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use cap_std::fs::OpenOptionsExt as _;
        // FILE_FLAG_DELETE_ON_CLOSE: delete the file when the last handle closes.
        // FILE_OPEN_REPARSE_POINT is essential beside it: without it the open
        // follows a swapped-in link and delete-on-close would delete the link's
        // target outside the root; with it the handle names the link itself, so
        // closing deletes the link, never what it points at.
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
        const FILE_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        let mut options = cap_std::fs::OpenOptions::new();
        options.read(true).custom_flags(FILE_FLAG_DELETE_ON_CLOSE | FILE_OPEN_REPARSE_POINT);
        let file = parent.open_with(name, &options)?;
        drop(file);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        parent.remove_file(name)
    }
}

/// Whether the anchored directory `dir` and the pathname `at` are the same folder.
#[cfg(not(target_arch = "wasm32"))]
fn same_folder(dir: &cap_std::fs::Dir, at: &Path) -> bool {
    let anchored = dir.try_clone().and_then(|d| same_file::Handle::from_file(d.into_std_file()));
    let by_path = same_file::Handle::from_path(at);
    matches!((anchored, by_path), (Ok(a), Ok(b)) if a == b)
}

/// The identity of an open file, for comparing against the pathname it was
/// renamed to: opening a second handle to the staging file we just wrote
/// names the bytes we are about to move, whatever the pathnames then do.
#[cfg(not(target_arch = "wasm32"))]
fn file_identity(file: &cap_std::fs::File) -> Option<same_file::Handle> {
    file.try_clone().ok().and_then(|f| same_file::Handle::from_file(f.into_std()).ok())
}

/// Whether `path` itself (not through a link) is a folder.
#[cfg(not(target_arch = "wasm32"))]
fn plain_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir() && !m.file_type().is_symlink())
}

/// Walk (creating as needed) `rel` under the anchored `root_dir`, returning the
/// handle to the deepest folder. Each component is opened relative to the
/// current anchored handle — cap-std's sandboxed open refuses a link out of the
/// root — and verified by identity against its pathname before descending, so
/// nothing is ever created through an unverified component. The single missing
/// component's `mkdir` is `std`'s on the verbatim path: cap-primitives' own
/// relative creation is the broken one (see [`is_unc_root`]), and the workspace
/// forbids `unsafe`, so no direct `NtCreateFile` either. That `mkdir` runs only
/// for a name the anchored parent just reported missing, and the result is
/// immediately re-opened anchored and identity-checked before anything is
/// created through it. Cleanup never acts on an unverified pathname: when the
/// re-open fails, the folder `mkdir` just made is removed only after every
/// anchored ancestor has been re-verified against its pathname and the final
/// component is a plain folder; on an identity mismatch after a successful
/// re-open the pathname is not touched at all (the anchored folder we opened
/// is inside the root, and removing by pathname could act on whatever the
/// pathname now resolves to). A swap raced against that one `mkdir` syscall
/// can therefore create at most one empty folder at the pathname it resolves
/// to, which is then left alone and reported by the refusal — never descended
/// into, and never removed through a pathname nobody verified.
#[cfg(not(target_arch = "wasm32"))]
fn ensure_dir_anchored(root_dir: &cap_std::fs::Dir, root: &Path, rel: &Path) -> std::io::Result<cap_std::fs::Dir> {
    let refused = |why: &str| std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("automation path rejected: {why}"));
    // The anchored handles walked so far, beside their pathnames: the cleanup
    // below may act on a pathname only while every one of these still verifies.
    let mut chain: Vec<(cap_std::fs::Dir, PathBuf)> = vec![(root_dir.try_clone()?, root.to_path_buf())];
    let mut cur = root_dir.try_clone()?;
    let mut at = root.to_path_buf();
    for component in rel.components() {
        let Component::Normal(name) = component else {
            return Err(refused("a folder on the way is not a plain name"));
        };
        at.push(name);
        cur = match cur.open_dir(name) {
            Ok(next) => next,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&at)?;
                match cur.open_dir(name) {
                    Ok(next) => next,
                    Err(e) => {
                        if chain.iter().all(|(dir, path)| same_folder(dir, path)) && plain_dir(&at) {
                            let _ = std::fs::remove_dir(&at);
                        }
                        return Err(e);
                    }
                }
            }
            Err(e) => return Err(e),
        };
        if !same_folder(&cur, &at) {
            return Err(refused("a folder on the way changed while it was being created"));
        }
        // Opening a directory must never accept a regular file as a folder
        // component (backup-semantics opens can otherwise succeed on files).
        if !cur.metadata(".")?.is_dir() {
            return Err(refused("a folder on the way is not a folder"));
        }
        chain.push((cur.try_clone()?, at.clone()));
    }
    Ok(cur)
}

/// The [`write_anchored`] counterpart for a root on another computer, where
/// cap-primitives' path-building operations (create-dir, rename, remove) are
/// broken (see [`is_unc_root`]). Parents are ensured by anchored traversal
/// ([`ensure_dir_anchored`]), the staging file is created exclusively in the
/// anchored parent handle, and only the final rename goes by pathname — after
/// the parent pathname is verified to still be the anchored folder. That
/// rename is then verified after the fact: the destination pathname must
/// still resolve to the anchored parent and to the very file that was staged
/// (identity captured from its open handle before the rename). A swap raced
/// into either side of the rename therefore refuses and rolls back (the file
/// is moved back by pathname only when that pathname still resolves to our
/// staged file, then removed through the anchored handle) instead of
/// reporting a successful export outside the root. The rename syscall itself
/// is the one pathname operation cap-std leaves us on a share (#453, and the
/// workspace forbids the `unsafe` alternative); everything around it is
/// verified, and a mismatch is an error, never a success.
#[cfg(not(target_arch = "wasm32"))]
fn write_anchored_unc(root: &Path, root_dir: &cap_std::fs::Dir, resolved: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    static STAGING: AtomicU64 = AtomicU64::new(0);
    let refused = |why: &str| std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("automation path rejected: {why}"));
    let rel = resolved.strip_prefix(root).map_err(|_| refused("resolved path is outside its write root"))?;
    let file_name = rel.file_name().ok_or_else(|| refused("the destination has no file name"))?;
    let parent_rel = rel.parent().unwrap_or_else(|| Path::new(""));
    let parent_dir = ensure_dir_anchored(root_dir, root, parent_rel)?;
    let parent_path = resolved.parent().unwrap_or(root);
    let mut options = cap_std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    for _ in 0..3 {
        let mut tmp = file_name.to_os_string();
        tmp.push(format!(".tmp-figcraft-{}-{}", std::process::id(), STAGING.fetch_add(1, Relaxed)));
        let tmp = PathBuf::from(&tmp);
        let staging_path = parent_path.join(&tmp);
        match parent_dir.open_with(&tmp, &options) {
            Ok(mut file) => {
                if let Ok(old) = parent_dir.metadata(file_name) {
                    let _ = file.set_permissions(old.permissions());
                }
                if let Err(e) = file.write_all(bytes) {
                    drop(file);
                    let _ = remove_anchored(&parent_dir, &tmp);
                    return Err(e);
                }
                if !same_folder(&parent_dir, parent_path) {
                    drop(file);
                    let _ = remove_anchored(&parent_dir, &tmp);
                    return Err(refused("the destination folder changed while it was being written"));
                }
                // Identity of the bytes about to move, from the open handle:
                // after the pathname rename, the destination must still
                // resolve to this file inside this parent.
                let Some(staged_id) = file_identity(&file) else {
                    drop(file);
                    let _ = remove_anchored(&parent_dir, &tmp);
                    return Err(refused("the staged file could not be verified before replacing the destination"));
                };
                return match std::fs::rename(&staging_path, resolved) {
                    Ok(()) => {
                        drop(file);
                        let landed = same_file::Handle::from_path(resolved).ok();
                        if same_folder(&parent_dir, parent_path) && landed.as_ref() == Some(&staged_id) {
                            Ok(())
                        } else {
                            // Roll back only through a pathname that still
                            // resolves to our staged file; anything else is
                            // not ours to move. The staging name is then
                            // removed through the anchored handle either way.
                            if landed.as_ref() == Some(&staged_id) {
                                let _ = std::fs::rename(resolved, &staging_path);
                            }
                            let _ = remove_anchored(&parent_dir, &tmp);
                            Err(refused("the destination folder changed while it was being written"))
                        }
                    }
                    Err(e) => {
                        drop(file);
                        let _ = remove_anchored(&parent_dir, &tmp);
                        Err(e)
                    }
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free staging name next to the file"))
}

/// Write `bytes` to `path` through a uniquely named staging file and one atomic rename (see
/// [`figcraft_format::write_file_atomic`]).
pub fn write(path: impl AsRef<Path>, bytes: &[u8]) -> Result<()> {
    let path = path.as_ref();
    // Authorize and resolve the complete destination first (so an existing
    // link into a write root is allowed even when the link itself sits
    // outside it), then create its resolved parent when missing.
    let resolved = allow(path, Access::Write)?;
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(roots) = current()
        && let Some(index) = write_root_index(&roots, &resolved)
    {
        verify_root_itself(roots.write_dirs[index].as_ref(), &roots.write[index], path)?;
        if is_unc_root(&roots.write[index]) {
            return write_anchored_unc(&roots.write[index], roots.write_dirs[index].as_ref(), &resolved, bytes).map_err(io(path));
        }
        return write_anchored(&roots.write[index], roots.write_dirs[index].as_ref(), &resolved, bytes).map_err(io(path));
    }
    // Unconfined or in the browser: no root to anchor at, parents by path as before.
    if let Some(parent) = resolved.parent()
        && !parent.as_os_str().is_empty()
    {
        create_dir_all(parent)?;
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
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(roots) = current()
        && let Some(index) = write_root_index(&roots, &resolved)
    {
        // Confined: the root must still be the folder its retained handle was
        // opened for, then folders are created through that handle (or, on
        // another computer, by anchored traversal — see `is_unc_root`), so a
        // component swapped for a link while they are being made cannot
        // redirect creation outside the root (#3559).
        let root = &roots.write[index];
        let dir = &roots.write_dirs[index];
        verify_root_itself(dir.as_ref(), root, path)?;
        let rel = resolved
            .strip_prefix(root)
            .map_err(|_| EngineError::Other(format!("automation path rejected: {} is outside its write root", shown(path))))?;
        if rel.as_os_str().is_empty() {
            return Ok(());
        }
        if is_unc_root(root) {
            ensure_dir_anchored(dir.as_ref(), root, rel).map_err(io(path))?;
            return Ok(());
        }
        return dir.create_dir_all(rel).map_err(io(path));
    }
    // Unconfined or in the browser.
    std::fs::create_dir_all(&resolved).map_err(io(path))
}

/// Remove folder `path` and everything in it.
pub fn remove_dir_all(path: impl AsRef<Path>) -> Result<()> {
    let path = path.as_ref();
    std::fs::remove_dir_all(allow(path, Access::Write)?).map_err(io(path))
}

/// Rename `from` to `to` (both written).
pub fn rename(from: impl AsRef<Path>, to: impl AsRef<Path>) -> Result<()> {
    let from = from.as_ref();
    std::fs::rename(allow(from, Access::Write)?, allow(to, Access::Write)?).map_err(io(from))
}

#[cfg(test)]
mod tests;
