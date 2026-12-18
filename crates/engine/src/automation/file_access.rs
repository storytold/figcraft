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
/// staging files behind (upstream cap-std#453, still open). Handle-relative
/// opens work, but creation and rename are the two operations confinement
/// needs anchored, and the only remaining routes to them on a share are
/// pathname syscalls — whose race windows no surrounding identity check can
/// close (a check and the mutation it guards are separate operations) — or
/// direct `NtCreateFile` FFI, which the workspace `unsafe_code = forbid`
/// rules out. Confined writes into folders that already exist under a UNC
/// root therefore go through [`write_anchored_unc_existing`]: the parent is
/// walked anchored (no creation), staging is created exclusively in its
/// handle, and the single unavoidable pathname rename is bracketed by
/// identity checks with rollback — while creating *missing* parents there
/// fails closed ([`unc_confined_refusal`]), as before. Unconfined writes to
/// such paths are unaffected and keep the ordinary pathname behavior.
#[cfg(not(target_arch = "wasm32"))]
fn is_unc_root(p: &Path) -> bool {
    let s = p.to_string_lossy();
    s.starts_with(r"\\?\UNC\") || (s.starts_with(r"\\") && !s.starts_with(r"\\?\") && !s.starts_with(r"\\.\"))
}

/// The refusal for creating missing folders under a network (`UNC`) write
/// root: see [`is_unc_root`]. Writes into folders that already exist there
/// are not refused — they go through [`write_anchored_unc_existing`].
#[cfg(not(target_arch = "wasm32"))]
fn unc_confined_refusal(root: &Path, asked: &Path, missing: Option<&Path>) -> EngineError {
    let missing = missing.map(|m| format!("the folder {} does not exist; ", shown(m))).unwrap_or_default();
    EngineError::Other(format!(
        "automation path rejected: {} is under a network write root ({}); creating missing folders there is refused because folder creation cannot be anchored to a handle on a network share yet (cap-std#453) — {missing}use a local write root, or write into a folder that already exists",
        shown(asked),
        shown(root)
    ))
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

/// How many times [`resolve`] looks at a path again when a name it was told
/// doesn't exist turns out to be there (another writer created it meanwhile).
const SECOND_LOOKS: u8 = 8;

/// `path` made absolute and resolved: links followed, and for a path that doesn't exist yet its
/// nearest existing folder resolved with the rest appended (plain names only).
fn resolve(path: &Path) -> std::result::Result<PathBuf, String> {
    if path.as_os_str().is_empty() {
        return Err("not a file path".into());
    }
    let abs = std::path::absolute(path).map_err(|e| e.to_string())?;
    let mut rest: Vec<OsString> = Vec::new();
    let mut at = abs.as_path();
    // How often a name that exists after all is looked up again: another
    // writer creating the same missing folders can make one appear between
    // the two looks below. Bounded, so a path that keeps failing still fails.
    let mut second_looks = 0u8;
    loop {
        match std::fs::canonicalize(at) {
            Ok(mut base) => {
                base.extend(rest.iter().rev());
                return Ok(base);
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                match std::fs::symlink_metadata(at) {
                    // Writing through a link that leads nowhere would create its target, wherever it is.
                    Ok(meta) if meta.file_type().is_symlink() => return Err("a link that leads nowhere".into()),
                    // A folder (or file) that isn't a link is there after all:
                    // it was made while `at` was being looked up — a
                    // concurrent writer creating the same parent chain — so
                    // resolve it now instead of refusing it as a dead link.
                    Ok(_) if second_looks < SECOND_LOOKS => {
                        second_looks += 1;
                        continue;
                    }
                    Ok(_) => return Err(e.to_string()),
                    Err(_) => {}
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

/// A folder's identity from its metadata alone (device + inode/index),
/// without opening it: identity checks must not demand read access to a
/// write-only drop folder (`same_file` opens for reading on Unix).
#[cfg(not(target_arch = "wasm32"))]
fn identity_key(meta: &std::fs::Metadata) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        Some((meta.dev(), meta.ino()))
    }
    #[cfg(windows)]
    {
        // `MetadataExt::file_index` is unstable (`windows_by_handle`); fall
        // back to the open-handle comparison instead of a metadata key.
        let _ = meta;
        None
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = meta;
        None
    }
}

/// Whether the anchored directory `dir` and the pathname `at` are the same
/// folder, by metadata identity when available (no read open of either).
#[cfg(not(target_arch = "wasm32"))]
fn same_folder(dir: &cap_std::fs::Dir, at: &Path) -> bool {
    let anchored_meta = dir.try_clone().and_then(|d| d.into_std_file().metadata());
    if let (Ok(anchored_meta), Ok(path_meta)) = (anchored_meta, std::fs::metadata(at))
        && let (Some(a), Some(b)) = (identity_key(&anchored_meta), identity_key(&path_meta))
    {
        return a == b;
    }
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

/// The identity of the entry `name` in `parent`, opened through the parent
/// handle (attributes-only on Windows, read elsewhere; on Unix always
/// `None` — the metadata identity path in [`dest_is_staged`] applies there,
/// and opening the destination could block on a FIFO): captured for the
/// destination at backup time so the commit can re-verify that the file
/// about to be replaced is still the one the backup was taken from.
/// `None` (a write-only destination that cannot be opened even for
/// attributes) simply skips the handle check.
#[cfg(not(target_arch = "wasm32"))]
fn identity_at(parent: &cap_std::fs::Dir, name: &Path) -> Option<same_file::Handle> {
    // Unix never opens the destination here: `dest_is_staged` compares by
    // metadata (dev/ino) through the parent handle, and a read-open of a
    // destination that is (or was swapped for) a FIFO would block until a
    // writer appears — the backup branch accepts any non-directory entry,
    // FIFOs included, and hard-linking one succeeds.
    #[cfg(unix)]
    {
        let _ = (parent, name);
        None
    }
    #[cfg(not(unix))]
    {
        #[cfg(windows)]
        {
            use cap_std::fs::OpenOptionsExt as _;
            let mut attr_opts = cap_std::fs::OpenOptions::new();
            attr_opts.access_mode(0x0080).custom_flags(0x0200_0000);
            if let Ok(f) = parent.open_with(name, &attr_opts)
                && let Some(id) = file_identity(&f)
            {
                return Some(id);
            }
        }
        let mut read_opts = cap_std::fs::OpenOptions::new();
        read_opts.read(true);
        parent.open_with(name, &read_opts).ok().and_then(|f| file_identity(&f))
    }
}

/// Whether the anchored parent `parent_dir` still sits at its authorized
/// pathname `parent_path` — the same folder, reached without following any
/// link: identity alone (which follows symlinks) would still match when the
/// folder moved outside the root and a link at the pathname now resolves
/// back to it, so the pathname must also be its own canonical form (the
/// root's is, by construction, and every component below it is plain).
#[cfg(not(target_arch = "wasm32"))]
fn parent_still_at(parent_dir: &cap_std::fs::Dir, parent_path: &Path) -> bool {
    same_folder(parent_dir, parent_path) && std::fs::canonicalize(parent_path).is_ok_and(|c| c == parent_path)
}

/// One folder created by [`ensure_parent_anchored`]: its parent handle, its
/// name in that parent, and the open handle to the folder itself — the
/// identity recorded at creation.
#[cfg(not(target_arch = "wasm32"))]
type CreatedDir = (cap_std::fs::Dir, std::ffi::OsString, cap_std::fs::Dir);

/// The file identity of an open folder handle.
#[cfg(not(target_arch = "wasm32"))]
fn dir_identity(dir: &cap_std::fs::Dir) -> Option<same_file::Handle> {
    same_file::Handle::from_file(dir.try_clone().ok()?.into_std_file()).ok()
}

/// Remove exactly the folders `created` records, deepest first, through
/// their retained parent handles — and only while the name in that parent
/// still opens the folder this operation created (compared with the handle
/// recorded at creation). Removal goes through that recorded handle
/// (`remove_open_dir`), so a same-named replacement by another operation is
/// never deleted even if the name changes between the check and the removal.
#[cfg(not(target_arch = "wasm32"))]
fn remove_created(created: Vec<CreatedDir>) {
    for (parent, name, dir) in created.into_iter().rev() {
        let still_ours = parent
            .open_dir(&name)
            .ok()
            .and_then(|now| Some((dir_identity(&now)?, dir_identity(&dir)?)))
            .is_some_and(|(now, recorded)| now == recorded);
        if still_ours {
            // Handle-based removal: removes the folder this write created,
            // whatever the name now points at.
            let _ = dir.remove_open_dir();
        }
    }
}

/// Whether the entry `name` in the anchored `parent` still is the staged
/// file: `Some(true)`/`Some(false)` by metadata identity (device/inode on
/// Unix — a `stat` through the parent handle, no read-open of the
/// destination, so a write-only file verifies) where available, else by
/// open-handle identity; `None` when the destination could not be looked
/// at at all (the caller must not treat that as a confirmed replacement:
/// the recovery copy is kept, never discarded on an unknown).
///
/// The entry is looked at as itself, never through a link at the name
/// (`symlink_metadata`): `rename(2)` moves a symbolic link, not what it
/// points at, so a relative link to the moved staged file would pass an
/// identity check that followed it and publish a link while reporting the
/// staged bytes (and the post-commit check would follow it again and agree).
#[cfg(not(target_arch = "wasm32"))]
fn dest_is_staged(
    parent: &cap_std::fs::Dir,
    name: &Path,
    staged_meta: &Option<cap_std::fs::Metadata>,
    staged_id: Option<&same_file::Handle>,
) -> Option<bool> {
    let entry = parent.symlink_metadata(name).ok();
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt as _;
        // Compare the entry itself (lstat, never through a link) against the
        // recorded metadata: this also keeps a backed FIFO destination equal
        // to the metadata captured for it, without a read-open.
        if let (Some(sm), Some(dm)) = (staged_meta, entry.as_ref()) {
            return Some(sm.dev() == dm.dev() && sm.ino() == dm.ino());
        }
    }
    #[cfg(not(unix))]
    let _ = staged_meta;
    // Without a metadata identity to compare: a link or a special file
    // (FIFO/socket/device) is never the staged regular file, and a read-open
    // would follow a link or block on a FIFO.
    if let Some(m) = &entry
        && (m.is_symlink() || (!m.is_file() && !m.is_dir()))
    {
        return Some(false);
    }
    let staged_id = staged_id?;
    // Windows: an attributes-only handle (`FILE_READ_ATTRIBUTES`) identifies
    // the file without read access to its data — a destination replaced
    // under a write-only ACL still verifies instead of looking concurrent.
    #[cfg(windows)]
    {
        use cap_std::fs::OpenOptionsExt as _;
        let mut attr_opts = cap_std::fs::OpenOptions::new();
        // FILE_READ_ATTRIBUTES with FILE_OPEN_REPARSE_POINT (0x0020_0000): the
        // entry itself, never a link's target.
        attr_opts.access_mode(0x0080).custom_flags(0x0200_0000 | 0x0020_0000);
        if let Ok(f) = parent.open_with(name, &attr_opts) {
            return file_identity(&f).map(|now| &now == staged_id);
        }
    }
    // Non-blocking open: the entry may have been swapped for a FIFO after
    // the metadata check above, and a plain read-open would hang here.
    open_read_no_block(parent, name).ok().and_then(|f| file_identity(&f)).map(|now| &now == staged_id)
}

/// Remove the staging entry `name` in `parent` only while it is confirmed to
/// still be the file this call staged (`Some(true)`): an entry that is now
/// another writer's (`Some(false)`) and one that could not be looked at at
/// all (`None` — a dangling link, a file the account may not open) are both
/// left alone. Cleanup may never delete an entry this call cannot prove it
/// wrote; an unidentifiable replacement is exactly the case the guarantee
/// ("another writer's entry survives") is for.
#[cfg(not(target_arch = "wasm32"))]
fn remove_staged_if_ours(parent: &cap_std::fs::Dir, name: &Path, staged_meta: &Option<cap_std::fs::Metadata>, staged_id: Option<&same_file::Handle>) {
    if dest_is_staged(parent, name, staged_meta, staged_id) == Some(true) {
        let _ = parent.remove_file(name);
    }
}

/// A destination identity captured with its backup: its metadata and (where
/// available) an open handle, re-verified before the replacing commit.
#[cfg(not(target_arch = "wasm32"))]
type BackedDest = Option<(Option<cap_std::fs::Metadata>, Option<same_file::Handle>)>;

/// Whether the destination was confirmed replaced after its backup was
/// taken (see [`write_anchored`]): only a confirmed identity change counts,
/// an unknown (`None`) proceeds as before.
#[cfg(not(target_arch = "wasm32"))]
fn backed_dest_replaced(parent: &cap_std::fs::Dir, name: &Path, backed_dest: &BackedDest) -> bool {
    backed_dest.as_ref().is_some_and(|(meta, id)| dest_is_staged(parent, name, meta, id.as_ref()) == Some(false))
}

/// The refusal to commit at all, checked immediately before the replacing
/// rename in [`write_anchored`]: an unbacked commit whose destination
/// appeared during staging refuses with the "appeared" message (a probe
/// error propagates as itself), and a backed commit whose destination was
/// confirmed replaced after its backup was taken refuses instead of
/// overwriting the newer file and losing it when verification rejects.
/// The two are mutually exclusive (backed vs unbacked), unknown identity
/// (`None`) proceeds either way.
#[cfg(not(target_arch = "wasm32"))]
fn pre_commit_refusal(
    parent: &cap_std::fs::Dir,
    file_name: &std::ffi::OsStr,
    staging_name: &Path,
    staged_meta: &Option<cap_std::fs::Metadata>,
    staged_id: Option<&same_file::Handle>,
    linked: bool,
    backed_up: &Option<PathBuf>,
    backed_dest: &BackedDest,
    unbacked_replace: bool,
) -> Option<std::io::Error> {
    // A replacing rename (and the unbacked protected-link commit in
    // particular) must publish the bytes this call staged: if the staging
    // name was swapped for another writer's entry, renaming it would put
    // that file at the destination and, with no recovery copy, lose the
    // previous destination. Verify it immediately before the commit; the
    // single rename window remains the documented residual gap (gap 46).
    if !linked {
        match dest_is_staged(parent, staging_name, staged_meta, staged_id) {
            Some(true) => {}
            Some(false) => {
                return Some(std::io::Error::new(std::io::ErrorKind::InvalidInput, "the staged file changed while it was being written"));
            }
            None => {
                return Some(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "the staged file could not be verified before replacing the destination",
                ));
            }
        }
    }
    if !linked && backed_up.is_none() && !unbacked_replace {
        match dest_appeared_during_staging(parent, file_name) {
            Ok(true) => {
                return Some(std::io::Error::new(std::io::ErrorKind::InvalidInput, "the destination appeared while it was being written"));
            }
            Ok(false) => return None,
            Err(e) => return Some(e),
        }
    }
    if backed_dest_replaced(parent, Path::new(file_name), backed_dest) {
        return Some(std::io::Error::new(std::io::ErrorKind::InvalidInput, "the destination changed while it was being written"));
    }
    None
}

/// Whether a destination file appeared during staging (after the backup
/// lookup found none to back up): re-probed immediately before the
/// replacing commit so a concurrent writer's just-published file is never
/// erased without a recovery copy — the caller refuses instead. An error
/// other than NotFound is uncertain state and propagates as an error.
/// This probe can only add refusals; it never downgrades the backup
/// decision the primary lookup already made.
#[cfg(not(target_arch = "wasm32"))]
fn dest_appeared_during_staging(parent: &cap_std::fs::Dir, file_name: &std::ffi::OsStr) -> std::io::Result<bool> {
    match parent.metadata(file_name) {
        Ok(m) => Ok(!m.is_dir()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Verdict for one probe-link attempt by [`hardlink_probe`]: `Some(true)`
/// linked, `Some(false)` the attempt itself proved links unavailable in this
/// directory, `None` inconclusive. The probe links a file this call just
/// created in this directory, so an `EPERM` here is not a file-specific
/// denial (a protected destination the caller does not own — the probe file
/// is ours, and on a volume that supports links it links fine): on FAT32
/// `link(2)` answers `EPERM`, and a policy denying every link answers the
/// same — either way the rename/copy fallbacks, which create no hard link,
/// are the publication route in this anchored parent, while a probe on a
/// linking volume still succeeds and the original file-specific `EPERM`
/// keeps refusing.
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn probe_link_verdict(linked: &std::io::Result<()>) -> Option<bool> {
    match linked {
        Ok(()) => Some(true),
        Err(e) if e.kind() == std::io::ErrorKind::Unsupported || e.raw_os_error() == Some(1) => Some(false),
        Err(_) => None,
    }
}

/// Probe whether this directory's volume supports hard links at all, by
/// linking a fresh probe file in `parent` to a fresh name: `Some(true)` the
/// volume supports them, `Some(false)` the probe link itself failed as
/// unsupported (see [`probe_link_verdict`]) — positive evidence of a
/// hard-link-less volume, `None` when the probe is inconclusive (its file
/// could not be created after retries, or the link failed with an ambiguous
/// error). Callers must require `Some(false)` before treating a failure as
/// unsupported.
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn hardlink_probe(parent: &cap_std::fs::Dir) -> Option<bool> {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static PROBE_SEQ: AtomicU64 = AtomicU64::new(0);
    for _ in 0..4 {
        let stem = format!(".hlprobe-figcraft-{}-{}", std::process::id(), PROBE_SEQ.fetch_add(1, Relaxed));
        let src_name = PathBuf::from(format!("{stem}.src"));
        let dst_name = PathBuf::from(format!("{stem}.dst"));
        let mut opts = cap_std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        let mut src = match parent.open_with(&src_name, &opts) {
            Ok(f) => f,
            // Name taken (leftover/collision): retry with a fresh name; a
            // real access failure also lands here and ends inconclusive.
            Err(_) => continue,
        };
        let _ = src.write_all(b"link-probe");
        drop(src);
        let linked = parent.hard_link(&src_name, parent, &dst_name);
        let verdict = probe_link_verdict(&linked);
        if linked.is_ok() {
            let _ = parent.remove_file(&dst_name);
        }
        let _ = parent.remove_file(&src_name);
        return verdict;
    }
    None
}

/// Whether a hard-link failure in `parent` means "no hard links here"
/// (the copy/rename fallback is then the backed behaviour) as opposed to
/// a permission denial for that file on a volume that does support links
/// (refuse): positive evidence is required — an `Unsupported`-kind error,
/// or on Unix an `EPERM` whose [`hardlink_probe`] in this very directory
/// returned `Some(false)`. Bare `EPERM` with an inconclusive probe (a
/// policy may deny every link, the probe included) refuses rather than
/// falling back.
#[cfg(not(target_arch = "wasm32"))]
fn link_unsupported(parent: &cap_std::fs::Dir, e: &std::io::Error) -> bool {
    if e.kind() == std::io::ErrorKind::Unsupported {
        return true;
    }
    #[cfg(windows)]
    {
        let _ = parent;
        // Windows `ERROR_INVALID_FUNCTION` (1) — exFAT's hard-link answer,
        // which Rust classifies as Uncategorized.
        e.raw_os_error() == Some(1)
    }
    #[cfg(unix)]
    {
        if e.raw_os_error() != Some(1) {
            return false;
        }
        // EPERM: unsupported only on positive evidence — a probe link in
        // this very directory failing as unsupported. A probe that links
        // fine means this EPERM was file-specific; an inconclusive probe
        // (creation failed, or the probe link itself was denied — a
        // policy may deny every link) is not evidence either way, and
        // this classification refuses rather than guessing.
        matches!(hardlink_probe(parent), Some(false))
    }
    #[cfg(not(any(windows, unix)))]
    {
        let _ = parent;
        false
    }
}

/// Whether a hard-link failure is the file-specific denial of a protected
/// destination on a volume that does support links (Linux
/// `fs.protected_hardlinks`: linking a file we do not own is `EPERM` even in
/// a folder where links work). Only positive probe evidence counts; an
/// inconclusive probe keeps refusing.
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn protected_link_denied(parent: &cap_std::fs::Dir, e: &std::io::Error) -> bool {
    e.raw_os_error() == Some(1) && matches!(hardlink_probe(parent), Some(true))
}

/// Outcome of publishing a staged file by hard link instead of replacing
/// rename: linked (committed without replacing anything), appeared (a
/// destination already sits at the name — refuse, preserving it), or
/// rename (hard links unsupported here — the replacing rename, still
/// probe-guarded by the caller, remains the commit).
#[cfg(not(target_arch = "wasm32"))]
enum LinkCommit {
    Linked,
    Appeared,
    Rename,
}

/// Publish staged `tmp` onto `file_name` in `parent` by hard link (see
/// [`LinkCommit`]); on success the staging name is removed.
#[cfg(not(target_arch = "wasm32"))]
fn try_link_commit(parent: &cap_std::fs::Dir, tmp: &Path, file_name: &Path) -> std::io::Result<LinkCommit> {
    match parent.hard_link(tmp, parent, file_name) {
        Ok(()) => {
            let _ = parent.remove_file(tmp);
            Ok(LinkCommit::Linked)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(LinkCommit::Appeared),
        Err(e) if link_unsupported(parent, &e) => Ok(LinkCommit::Rename),
        Err(e) => Err(e),
    }
}

/// The [`try_link_commit`] counterpart for a share, where the link is by
/// pathname (cap-std#453) and staging removal goes through the anchored
/// parent by `tmp_name`.
#[cfg(not(target_arch = "wasm32"))]
fn try_link_commit_unc(parent_dir: &cap_std::fs::Dir, tmp_name: &Path, staging_path: &Path, resolved: &Path) -> Result<LinkCommit> {
    match std::fs::hard_link(staging_path, resolved) {
        Ok(()) => {
            let _ = remove_anchored(parent_dir, tmp_name);
            Ok(LinkCommit::Linked)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(LinkCommit::Appeared),
        Err(e) if link_unsupported(parent_dir, &e) => Ok(LinkCommit::Rename),
        Err(e) => Err(EngineError::Other(format!("{}: {e}", resolved.display()))),
    }
}

/// Verify the anchored parent still sits at its pathname before a
/// pathname publication (hard link / rename on a share, cap-std#453);
/// on failure remove staging and any backup through the parent handle
/// and refuse — the pathname may by now resolve to a different folder.
#[cfg(not(target_arch = "wasm32"))]
fn unc_parent_gate(parent_dir: &cap_std::fs::Dir, parent_path: &Path, backed_up: &Option<(PathBuf, PathBuf)>, tmp: &Path) -> Result<()> {
    if parent_still_at(parent_dir, parent_path) {
        return Ok(());
    }
    if let Some((bak_name, _)) = backed_up {
        let _ = remove_anchored(parent_dir, bak_name);
    }
    let _ = remove_anchored(parent_dir, tmp);
    Err(EngineError::Other("automation path rejected: the destination folder changed while it was being written".to_string()))
}

/// Open `name` in `parent` for reading without ever blocking on a FIFO:
/// on Unix the open carries `O_NONBLOCK`, so a source swapped for a named
/// pipe after the caller's metadata check opens immediately and the
/// caller's handle check rejects it — a plain read-open of a FIFO would
/// block until a writer appears, hanging the export. (`O_NONBLOCK` is a
/// no-op for the regular files this is used for.) Windows has no blocking
/// FIFO open here, so the plain read-open stands there.
#[cfg(not(target_arch = "wasm32"))]
fn open_read_no_block(parent: &cap_std::fs::Dir, name: &Path) -> std::io::Result<cap_std::fs::File> {
    let mut opts = cap_std::fs::OpenOptions::new();
    opts.read(true);
    // The 0o4000 literal is the generic-ABI value (x86/x86_64/aarch64/arm/
    // riscv64/s390x — this app's Linux targets); other Linux architectures
    // (MIPS/SPARC/PowerPC) use different values and keep the plain open.
    #[cfg(all(
        target_os = "linux",
        any(
            target_arch = "x86",
            target_arch = "x86_64",
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "riscv64",
            target_arch = "s390x"
        )
    ))]
    {
        use cap_std::fs::OpenOptionsExt as _;
        opts.custom_flags(0o4000); // O_NONBLOCK
    }
    #[cfg(any(target_os = "macos", target_os = "freebsd", target_os = "netbsd", target_os = "openbsd", target_os = "dragonfly"))]
    {
        use cap_std::fs::OpenOptionsExt as _;
        opts.custom_flags(0x0004); // O_NONBLOCK
    }
    parent.open_with(name, &opts)
}

/// Copy the destination `src_name` in `parent` to the fresh name `bak_name`
/// in the same handle — the backup fallback for filesystems without hard
/// links (FAT32/exFAT): contents and permissions preserved, the name claimed
/// exclusively (`create_new`), and a partial copy removed again on failure
/// so no half backup is ever mistaken for the previous file.
#[cfg(not(target_arch = "wasm32"))]
fn copy_backup(parent: &cap_std::fs::Dir, src_name: &Path, bak_name: &Path) -> std::io::Result<()> {
    use std::io::Write as _;
    // Refuse non-regular destinations BEFORE opening: a read-open of a
    // FIFO blocks until a writer appears, and only regular files have
    // bytes to preserve in a recovery copy. (The by-name stat can race a
    // replacement; the opened handle is re-checked just below, and the
    // non-blocking open on Unix means even that race cannot hang here.)
    match parent.metadata(src_name) {
        Ok(m) if m.is_file() => {}
        Ok(_) => {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "the existing destination is not a regular file — refusing to replace it without a recovery copy",
            ));
        }
        Err(e) => return Err(e),
    }
    let mut src = open_read_no_block(parent, src_name)?;
    if !src.metadata().is_ok_and(|m| m.is_file()) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the existing destination is not a regular file — refusing to replace it without a recovery copy",
        ));
    }
    let mut write_opts = cap_std::fs::OpenOptions::new();
    write_opts.write(true).create_new(true);
    // Claim the backup with no access for anybody else AT CREATION, before a
    // single source byte exists: the folder's default ACL (Unix) or the ACL
    // inherited from the folder (Windows) may grant other accounts access to a
    // newly created file, so a private source must not have its recovery copy
    // readable even for the moment until the source's own permissions are
    // applied below. Unix: the mode a file is created with becomes the ACL
    // mask, so named entries inherited from the folder stay ineffective even
    // then.
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt as _;
        write_opts.mode(0o600);
    }
    let mut dst = parent.open_with(bak_name, &write_opts)?;
    // Restrict the backup BEFORE any source bytes are written into it, and
    // propagate a failure to do so: the copy must not silently widen access
    // (on Windows the inherited ACL may still differ from the source's — no
    // ACL-carrying API is available without unsafe FFI — so a backup whose
    // permissions cannot be matched is removed and the write refuses).
    // Permissions come from the opened source handle, not a by-name stat:
    // a concurrent replacement of `src_name` must not lend its permissions
    // to this backup.
    let restricted = match src.metadata() {
        Ok(m) => dst.set_permissions(m.permissions()),
        Err(e) => Err(e),
    };
    let copied = restricted.and_then(|()| std::io::copy(&mut src, &mut dst)).and_then(|_| dst.flush());
    let verified = copied.and_then(|_| {
        let src_meta = src.metadata()?;
        let dst_meta = dst.metadata()?;
        if src_meta.permissions().readonly() != dst_meta.permissions().readonly() {
            return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "backup permissions do not match the destination"));
        }
        // Unix: the whole mode, not only the read-only bit — a backup left
        // with group or other access the source does not have (a partial
        // chmod, a filesystem that ignores one) would expose the source's
        // private contents through the retained copy.
        #[cfg(unix)]
        {
            use cap_std::fs::PermissionsExt as _;
            if src_meta.permissions().mode() & 0o7777 != dst_meta.permissions().mode() & 0o7777 {
                return Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "backup permissions do not match the destination"));
            }
        }
        Ok(())
    });
    match verified {
        Ok(()) => Ok(()),
        Err(e) => {
            drop(dst);
            drop(src);
            // Handle-relative cleanup (works on shares too); if even that
            // fails, say where the partial backup was left rather than
            // discarding the fact.
            match remove_anchored(parent, bak_name) {
                Ok(()) => Err(e),
                Err(ce) => Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    format!("{e}; partial backup kept at {} (removal failed: {ce})", bak_name.display()),
                )),
            }
        }
    }
}

/// Open the folder this call has just created at `name` in `parent`, to record
/// it as created: the entry must still be a real folder — not a link another
/// operation put at the name (a link followed here would record its target as
/// created, and cleanup would then remove a folder this write never made) — and
/// the handle opened must be the folder the name's own metadata names. A
/// vanished entry answers `NotFound` (the caller recreates it); anything else
/// refuses.
#[cfg(not(target_arch = "wasm32"))]
fn open_created_dir(parent: &cap_std::fs::Dir, name: &std::ffi::OsStr) -> std::io::Result<cap_std::fs::Dir> {
    let refused = |why: &str| std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("automation path rejected: {why}"));
    let entry = parent.symlink_metadata(name)?;
    if entry.is_symlink() || !entry.is_dir() {
        return Err(refused("a folder on the way is not a folder"));
    }
    let dir = parent.open_dir(name)?;
    let opened = dir.metadata(".")?;
    if !opened.is_dir() {
        return Err(refused("a folder on the way is not a folder"));
    }
    // The same folder by metadata identity where the platform gives one
    // (device and inode on Unix): a name swapped between the two lookups above
    // would otherwise record another folder as this call's creation.
    #[cfg(unix)]
    {
        use cap_std::fs::MetadataExt as _;
        if entry.dev() != opened.dev() || entry.ino() != opened.ino() {
            return Err(refused("the folder created was replaced while it was being created"));
        }
    }
    Ok(dir)
}

/// Test-only seams: callbacks that run at the two points no check can guard —
/// after a pathname check and immediately before the anchored operation it
/// guards, and after the replacing commit and before what it published is
/// verified. A retained folder handle follows its folder when it is renamed and
/// a replacing rename swaps whatever sits at the name (gap 46), so a test can
/// only put the race inside those windows through a seam like this. Production
/// builds compile them away.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod seams {
    use std::cell::RefCell;

    type Hook = Box<dyn FnOnce()>;
    type Slot = RefCell<Option<Hook>>;

    thread_local! {
        static AFTER_CHECK: Slot = const { RefCell::new(None) };
        static AFTER_COMMIT: Slot = const { RefCell::new(None) };
    }

    fn run(slot: &'static std::thread::LocalKey<Slot>) {
        let hook = slot.with(|slot| slot.borrow_mut().take());
        if let Some(hook) = hook {
            hook();
        }
    }

    /// Run the next check-to-operation window's callback, while `name` under
    /// `parent` is created or written into.
    pub(super) fn arm_after_check(hook: impl FnOnce() + 'static) {
        AFTER_CHECK.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    /// Run the next post-commit callback, while the verified destination is
    /// compared against what the commit published.
    pub(super) fn arm_after_commit(hook: impl FnOnce() + 'static) {
        AFTER_COMMIT.with(|slot| *slot.borrow_mut() = Some(Box::new(hook)));
    }

    pub(super) fn after_check() {
        run(&AFTER_CHECK);
    }

    pub(super) fn after_commit() {
        run(&AFTER_COMMIT);
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
use seams::{after_check as run_after_check, after_commit as run_after_commit};

/// Arm the check-to-operation seam for the next anchored creation or write
/// (tests only; see `seams`).
#[cfg(all(test, not(target_arch = "wasm32")))]
fn arm_after_check(hook: impl FnOnce() + 'static) {
    seams::arm_after_check(hook);
}

/// Arm the post-commit seam for the next replacing commit (tests only).
#[cfg(all(test, not(target_arch = "wasm32")))]
fn arm_after_commit(hook: impl FnOnce() + 'static) {
    seams::arm_after_commit(hook);
}

#[cfg(not(all(test, not(target_arch = "wasm32"))))]
fn run_after_check() {}

#[cfg(not(all(test, not(target_arch = "wasm32"))))]
fn run_after_commit() {}

/// Walk (creating as needed) `rel` under the anchored `root_dir`, returning
/// the deepest folder's handle plus every folder this call created. Each
/// component is opened relative to the current anchored handle and created
/// through it (`mkdir` in that handle, never by pathname), then verified
/// against its authorized pathname before descending further, so creation
/// follows handles component by component and a tree that moves mid-walk is
/// detected at the next component (its created folders stay reachable
/// through the retained handles for [`remove_created`]), and no descendant
/// is ever created through an unverified component. A concurrent creator
/// winning the `mkdir` race (`AlreadyExists`) is treated as found, not
/// created here; a component that vanishes between creation and open (a
/// concurrent operation's cleanup removing the still-empty folder it just
/// made) is recreated in a bounded retry, since parallel creations of the
/// same chain are routine for exports.
#[cfg(not(target_arch = "wasm32"))]
fn ensure_parent_anchored(root_dir: &cap_std::fs::Dir, root: &Path, rel: &Path) -> std::io::Result<(cap_std::fs::Dir, Vec<CreatedDir>)> {
    let refused = |why: &str| std::io::Error::new(std::io::ErrorKind::PermissionDenied, format!("automation path rejected: {why}"));
    let mut cur = root_dir.try_clone()?;
    let mut created: Vec<CreatedDir> = Vec::new();
    let mut at = root.to_path_buf();
    for component in rel.components() {
        let Component::Normal(name) = component else {
            drop(cur);
            remove_created(created);
            return Err(refused("a folder on the way is not a plain name"));
        };
        // Before descending or creating through `cur`: a retained handle
        // stays usable after its folder moves (possibly outside the root),
        // so verify `cur` is still at its pathname before it can create
        // the next component — the post-component check below alone would
        // only catch a move after the creation already happened.
        if !parent_still_at(&cur, &at) {
            drop(cur);
            remove_created(created);
            return Err(refused("a folder on the way changed while it was being created"));
        }
        at.push(name);
        let mut attempts = 0;
        cur = loop {
            attempts += 1;
            match cur.open_dir(name) {
                Ok(next) => {
                    if !next.metadata(".").is_ok_and(|m| m.is_dir()) {
                        drop(next);
                        drop(cur);
                        remove_created(created);
                        return Err(refused("a folder on the way is not a folder"));
                    }
                    break next;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    // Re-verify immediately before creating: `cur` may have
                    // moved since the pre-descent check at the loop top.
                    if !at.parent().is_some_and(|p| parent_still_at(&cur, p)) {
                        drop(cur);
                        remove_created(created);
                        return Err(refused("a folder on the way changed while it was being created"));
                    }
                    // The window between that check and the `mkdir` below
                    // cannot be closed (gap 46); a folder created in it is
                    // removed through its retained handle by the checks that
                    // follow, leaving the moved folder as it was.
                    run_after_check();
                    match cur.create_dir(name) {
                        Ok(()) => match open_created_dir(&cur, name) {
                            Ok(next) => {
                                // Record the open handle to the folder just
                                // created: it is the identity cleanup removes
                                // through, so a replacement that takes the
                                // name later is left in place.
                                match (cur.try_clone(), next.try_clone()) {
                                    (Ok(parent_clone), Ok(recorded)) => created.push((parent_clone, name.to_os_string(), recorded)),
                                    (Ok(_), Err(_)) => {
                                        drop(next);
                                        drop(cur);
                                        remove_created(created);
                                        return Err(refused("a created folder could not be verified"));
                                    }
                                    (Err(e), _) => {
                                        drop(next);
                                        drop(cur);
                                        remove_created(created);
                                        return Err(e);
                                    }
                                }
                                break next;
                            }
                            // Vanished between creation and open (a concurrent
                            // cleanup took the still-empty folder): recreate.
                            Err(e) if e.kind() == std::io::ErrorKind::NotFound && attempts < 4 => continue,
                            Err(e) => {
                                drop(cur);
                                remove_created(created);
                                return Err(e);
                            }
                        },
                        // Another creator won the race: the folder is there, but
                        // it is not this call's to remove on failure.
                        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => match cur.open_dir(name) {
                            Ok(next) if next.metadata(".").is_ok_and(|m| m.is_dir()) => break next,
                            _ => {
                                drop(cur);
                                remove_created(created);
                                return Err(refused("a folder on the way is not a folder"));
                            }
                        },
                        Err(e) => {
                            drop(cur);
                            remove_created(created);
                            return Err(e);
                        }
                    }
                }
                Err(e) => {
                    drop(cur);
                    remove_created(created);
                    return Err(e);
                }
            }
        };
        if !parent_still_at(&cur, &at) {
            drop(cur);
            remove_created(created);
            return Err(refused("a folder on the way changed while it was being created"));
        }
    }
    Ok((cur, created))
}

/// The error for a committed destination whose entry is not the staged
/// file (another writer published after us, or the staging name was
/// replaced before the rename): keep and name any recovery backup instead
/// of discarding it. Extracted so the mismatch wording and backup path are
/// covered by a unit test.
#[cfg(not(target_arch = "wasm32"))]
fn mismatch_after_commit_error(backed_up: &Option<PathBuf>) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        match backed_up {
            Some(bak) => format!("the entry at the destination is not the file that was written; the previous file is kept at {}", bak.display()),
            None => "the entry at the destination is not the file that was written (no backup was possible)".to_string(),
        },
    )
}

/// Write `bytes` to `resolved` (already authorized, inside `root`) with every step anchored
/// at a handle to `root` or a folder under it: the missing parents are created through the
/// root handle, the staging file is created exclusively in the parent handle, and the rename
/// happens between two names in that same handle. A component swapped for a link mid-write
/// can therefore not redirect the creation or the file outside the root, which pathname
/// checks alone could not guarantee (#3559). The one thing a handle cannot show is its own
/// pathname moving under it (a relocated parent on Unix, possibly reached back through a
/// link), so the parent's pathname is re-verified — same folder, reached without following
/// any link — before the staging file is created and again around the rename; a mismatch
/// refuses and removes any folders this write created. An existing destination is
/// hard-linked aside (never moved, so readers keep seeing it and the commit stays a
/// single atomic rename) and restored atomically on failure, so a refused write leaves
/// it as it was. Mirrors [`figcraft_format::write_file_atomic`]'s staging discipline.
#[cfg(not(target_arch = "wasm32"))]
// One long function on purpose: every step shares the staging file, the backup
// and the cleanup state; splitting it would thread those through helpers.
#[allow(clippy::cognitive_complexity)]
fn write_anchored(root: &Path, root_dir: &cap_std::fs::Dir, resolved: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    static STAGING: AtomicU64 = AtomicU64::new(0);
    let refused = |why: &str| std::io::Error::new(std::io::ErrorKind::InvalidInput, why.to_string());
    let rel = resolved.strip_prefix(root).map_err(|_| refused("resolved path is outside its write root"))?;
    let file_name = rel.file_name().ok_or_else(|| refused("the destination has no file name"))?;
    let parent_rel = rel.parent().unwrap_or_else(|| Path::new(""));
    // The root itself first, from inside the anchored writer: creation below
    // must not run against a root that moved after authorization.
    verify_root_itself(root_dir, root, root).map_err(|e| std::io::Error::new(std::io::ErrorKind::PermissionDenied, e.to_string()))?;
    let (parent_dir, created) = ensure_parent_anchored(root_dir, root, parent_rel)?;
    let parent_path = root.join(parent_rel);
    // Before any bytes are staged: a handle to a folder that moved outside
    // the tree would otherwise accept the staging file there. (A move during
    // the fill itself is caught by the checks around the rename below, and
    // the rollback removes the staging file through this same handle.)
    if !parent_still_at(&parent_dir, &parent_path) {
        drop(parent_dir);
        remove_created(created);
        return Err(refused("the destination folder changed while it was being written"));
    }
    // The window between that check and the staging file's creation cannot be
    // closed — a retained handle follows its folder when it is renamed
    // (gap 46) — so the byte-writing below is rolled back through the same
    // handle when the check after it fails, leaving the moved folder as it
    // was. (`run_after_check` is the test seam inside this window.)
    run_after_check();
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
                    drop(parent_dir);
                    remove_created(created);
                    return Err(e);
                }
                if !parent_still_at(&parent_dir, &parent_path) {
                    let _ = parent_dir.remove_file(&tmp);
                    drop(parent_dir);
                    remove_created(created);
                    return Err(refused("the destination folder changed while it was being written"));
                }
                // Identity of the bytes about to move, from the open handle:
                // rollback may act only while the destination still is this
                // file — never over a concurrent writer's completed output.
                let Some(staged_id) = file_identity(&file) else {
                    let _ = parent_dir.remove_file(&tmp);
                    drop(parent_dir);
                    remove_created(created);
                    return Err(refused("the staged file could not be verified before replacing the destination"));
                };
                // Metadata identity of the staged file, captured while its
                // handle is open: post-commit verification compares against
                // this without re-opening the destination for reading (a
                // write-only replacement must still verify).
                let staged_meta = file.metadata().ok();
                drop(file);
                // Preserve an existing destination until the replacement is
                // verified, without ever moving it: a hard link under a
                // fresh, exclusively claimed backup name (link creation
                // fails rather than overwriting, so a leftover backup can
                // never be clobbered). The commit below stays the single
                // atomic rename readers expect; the backup is removed only
                // after the verified commit, and restored by one atomic
                // rename if verification fails. If hard links are unsupported
                // here (FAT32/exFAT), fall back to a copy backup under the
                // same exclusively claimed name — overwrites keep working
                // there *with* a recovery copy; only if the copy also fails
                // (or every name is taken) does the write refuse, since an
                // unbacked replacement could lose the previous file on a
                // rejected commit. A destination that is a folder is never
                // backed up — the rename onto it fails by itself.
                // Identity of the destination the backup is taken from,
                // captured with it: re-verified immediately before the
                // replacing commit below, so a destination a concurrent
                // writer replaced after the backup was taken is refused
                // (and preserved) instead of being overwritten by the
                // rename and then lost when verification rejects the
                // commit. The remaining window is the rename itself.
                let mut backed_dest: BackedDest = None;
                // A protected hard link (Linux) may deny the backup while a
                // writable parent still allows replacing the entry: this
                // write then replaces it without a recovery copy.
                #[cfg(unix)]
                let mut unbacked_replace = false;
                #[cfg(not(unix))]
                let unbacked_replace = false;
                let backed_up: Option<PathBuf> = match parent_dir.metadata(file_name) {
                    Ok(old) if !old.is_dir() => {
                        // Capture BEFORE creating the backup: capturing by
                        // reopening the name after the backup could record
                        // a concurrent writer's replacement as the backup
                        // source (the backup still holds the older file),
                        // and the pre-commit check would then pass it.
                        backed_dest = Some((Some(old.clone()), identity_at(&parent_dir, Path::new(file_name))));
                        let mut bak = None;
                        let mut backup_error: Option<std::io::Error> = None;
                        for _ in 0..16 {
                            let mut name = file_name.to_os_string();
                            name.push(format!(".bak-figcraft-{}-{}", std::process::id(), STAGING.fetch_add(1, Relaxed)));
                            let candidate = PathBuf::from(name);
                            match parent_dir.hard_link(Path::new(file_name), &parent_dir, &candidate) {
                                Ok(()) => {
                                    bak = Some(candidate);
                                    break;
                                }
                                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                                // Copy fallback also when the link was denied
                                // for this file specifically (PermissionDenied
                                // with a successful own-file probe): in a
                                // shared, non-sticky folder with Linux
                                // protected_hardlinks, linking a teammate's
                                // export we cannot write is denied even though
                                // links work here — a copy backup preserves a
                                // readable destination the rename-only writer
                                // could replace. An unreadable destination
                                // fails the copy and refuses below, as before.
                                Err(e) if link_unsupported(&parent_dir, &e) || e.kind() == std::io::ErrorKind::PermissionDenied => {
                                    // A protected hard link (Linux
                                    // fs.protected_hardlinks) denies linking a
                                    // destination we do not own even though the
                                    // volume supports links: the base writer
                                    // could still replace the entry through a
                                    // writable parent folder, so replace it
                                    // without reading the old file (it may be
                                    // unreadable). The destination identity
                                    // captured above still guards against a
                                    // concurrent writer below.
                                    #[cfg(unix)]
                                    if protected_link_denied(&parent_dir, &e) {
                                        unbacked_replace = true;
                                        break;
                                    }
                                    match copy_backup(&parent_dir, Path::new(file_name), &candidate) {
                                        Ok(()) => {
                                            bak = Some(candidate);
                                            break;
                                        }
                                        Err(ce) if ce.kind() == std::io::ErrorKind::AlreadyExists => continue,
                                        Err(ce) => {
                                            backup_error = Some(ce);
                                            break;
                                        }
                                    }
                                }
                                Err(e) => {
                                    backup_error = Some(e);
                                    break;
                                }
                            }
                        }
                        match bak {
                            Some(bak) => Some(bak),
                            // The protected-link denial replaces the entry
                            // without a backup copy (the old file may be
                            // unreadable); the destination identity captured
                            // above still guards the commit.
                            None if unbacked_replace => None,
                            None => {
                                remove_staged_if_ours(&parent_dir, &tmp, &staged_meta, Some(&staged_id));
                                drop(parent_dir);
                                remove_created(created);
                                return Err(std::io::Error::new(
                                    std::io::ErrorKind::PermissionDenied,
                                    match backup_error {
                                        Some(e) => format!("could not back up the existing destination ({e}) — refusing to replace it unbacked"),
                                        None => "every generated backup name was taken — refusing to replace the existing destination unbacked"
                                            .to_string(),
                                    },
                                ));
                            }
                        }
                    }
                    Ok(_) => None,
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                    // Destination state uncertain (metadata failed): refuse
                    // rather than replacing without knowing whether a
                    // previous file needs a recovery copy.
                    Err(e) => {
                        remove_staged_if_ours(&parent_dir, &tmp, &staged_meta, Some(&staged_id));
                        drop(parent_dir);
                        remove_created(created);
                        return Err(e);
                    }
                };
                // Publish without replacing when there is no backup: where
                // hard links work, link the staged file onto the destination
                // name — the link fails if a destination appeared during
                // staging, so that file is refused-but-preserved instead of
                // erased unbacked by the replacing rename. On hard-link-less
                // volumes the rename below remains, still guarded by the
                // appeared-probe (which can only add refusals — it never
                // downgrades the single-lookup decision above).
                let linked = if backed_up.is_none() && !unbacked_replace {
                    match try_link_commit(&parent_dir, &tmp, Path::new(file_name)) {
                        Ok(LinkCommit::Linked) => true,
                        Ok(LinkCommit::Appeared) => {
                            remove_staged_if_ours(&parent_dir, &tmp, &staged_meta, Some(&staged_id));
                            drop(parent_dir);
                            remove_created(created);
                            return Err(refused("the destination appeared while it was being written"));
                        }
                        Ok(LinkCommit::Rename) => false,
                        Err(e) => {
                            remove_staged_if_ours(&parent_dir, &tmp, &staged_meta, Some(&staged_id));
                            drop(parent_dir);
                            remove_created(created);
                            return Err(e);
                        }
                    }
                } else {
                    false
                };
                // Immediately before the replacing rename: refuse a
                // destination that appeared during staging (unbacked) or
                // was confirmed replaced after its backup was taken
                // (backed) — the newer file stays in both cases, and the
                // staging file (plus the now-stale backup link, if any)
                // is removed. The remaining window is the rename itself.
                if let Some(e) = pre_commit_refusal(
                    &parent_dir,
                    file_name,
                    &tmp,
                    &staged_meta,
                    Some(&staged_id),
                    linked,
                    &backed_up,
                    &backed_dest,
                    unbacked_replace,
                ) {
                    // Remove the staging name only while it is confirmed to
                    // still be the file this call staged: a replacement there
                    // belongs to another writer (and an entry that cannot be
                    // identified at all is not proof of ours either), so it is
                    // left in place.
                    remove_staged_if_ours(&parent_dir, &tmp, &staged_meta, Some(&staged_id));
                    backed_up.iter().for_each(|bak| {
                        let _ = parent_dir.remove_file(bak);
                    });
                    drop(parent_dir);
                    remove_created(created);
                    return Err(e);
                }
                let commit_result = if linked { Ok(()) } else { parent_dir.rename(&tmp, &parent_dir, file_name) };
                // Test seam: the window between the replacing commit and the
                // verification of what it published.
                run_after_commit();
                return match commit_result {
                    Ok(()) => {
                        // Destination identity through the PARENT HANDLE,
                        // not the pathname: if the parent moved, the file we
                        // committed is still reachable by name in this
                        // handle, and rollback must act on it there — never
                        // on whatever the original pathname resolves to. The
                        // check itself needs no read access to the file
                        // (metadata identity where available).
                        let dest_match = dest_is_staged(&parent_dir, Path::new(file_name), &staged_meta, Some(&staged_id));
                        if parent_still_at(&parent_dir, &parent_path) && dest_match == Some(true) {
                            if let Some(bak) = &backed_up {
                                let _ = parent_dir.remove_file(bak);
                            }
                            Ok(())
                        } else if dest_match == Some(true) {
                            // Re-verify immediately before restoring: a writer
                            // that published between the first lookup and now
                            // must not be overwritten. The remaining gap is the
                            // single restoring rename itself.
                            let dest_now = dest_is_staged(&parent_dir, Path::new(file_name), &staged_meta, Some(&staged_id));
                            match dest_now {
                                Some(true) => {
                                    if let Some(bak) = &backed_up {
                                        match parent_dir.rename(bak, &parent_dir, Path::new(file_name)) {
                                            Ok(()) => {
                                                drop(parent_dir);
                                                remove_created(created);
                                                Err(refused("the destination folder changed while it was being written"))
                                            }
                                            Err(restore) => Err(std::io::Error::new(
                                                std::io::ErrorKind::PermissionDenied,
                                                format!(
                                                    "the destination folder changed while it was being written and restoring the previous file failed ({restore}); the previous file is kept at {}",
                                                    bak.display()
                                                ),
                                            )),
                                        }
                                    } else {
                                        // Unbacked: the previous file was already
                                        // replaced by the commit and there is no
                                        // copy to restore — leave the new file in
                                        // place and report, rather than deleting
                                        // the only remaining version.
                                        drop(parent_dir);
                                        remove_created(created);
                                        Err(refused(
                                            "the destination folder changed while it was being written; the replacement was left in place (no backup was possible)",
                                        ))
                                    }
                                }
                                Some(false) => {
                                    if let Some(bak) = &backed_up {
                                        let _ = parent_dir.remove_file(bak);
                                    }
                                    drop(parent_dir);
                                    remove_created(created);
                                    Err(refused("the destination was replaced by a concurrent write while it was being written"))
                                }
                                None => {
                                    drop(parent_dir);
                                    remove_created(created);
                                    Err(std::io::Error::new(
                                        std::io::ErrorKind::PermissionDenied,
                                        match &backed_up {
                                            Some(bak) => format!(
                                                "could not verify the destination after commit; the previous file is kept at {}",
                                                bak.display()
                                            ),
                                            None => "could not verify the destination after commit".to_string(),
                                        },
                                    ))
                                }
                            }
                        } else if dest_match == Some(false) {
                            // The entry at the destination is not the staged
                            // file we verified: either another writer published
                            // after us, or our staging name was replaced before
                            // the rename and that replacement was committed.
                            // We cannot tell which from here, so never discard
                            // the previous destination: keep the backup and
                            // say where it is.
                            drop(parent_dir);
                            remove_created(created);
                            Err(mismatch_after_commit_error(&backed_up))
                        } else {
                            // The destination could not be looked at at all:
                            // never discard the recovery copy on an unknown.
                            // The backup stays where it is and the error names
                            // it (unbacked: the destination is left as-is and
                            // simply reported unverified).
                            drop(parent_dir);
                            remove_created(created);
                            Err(std::io::Error::new(
                                std::io::ErrorKind::PermissionDenied,
                                match &backed_up {
                                    Some(bak) => {
                                        format!("could not verify the destination after commit; the previous file is kept at {}", bak.display())
                                    }
                                    None => "could not verify the destination after commit".to_string(),
                                },
                            ))
                        }
                    }
                    Err(e) => {
                        if let Some(bak) = &backed_up {
                            let _ = parent_dir.remove_file(bak);
                        }
                        remove_staged_if_ours(&parent_dir, &tmp, &staged_meta, Some(&staged_id));
                        drop(parent_dir);
                        remove_created(created);
                        Err(e)
                    }
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                drop(parent_dir);
                remove_created(created);
                return Err(e);
            }
        }
    }
    drop(parent_dir);
    remove_created(created);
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
    // Identity by metadata where available (no read open of the root, so a
    // write-only drop folder still verifies); the open-handle comparison is
    // the fallback where metadata carries no platform identity.
    let anchored_std = dir.try_clone().map_err(io(asked))?.into_std_file().metadata().map_err(io(asked))?;
    let same = match (identity_key(&anchored_std), identity_key(&at_path)) {
        (Some(a), Some(b)) => a == b,
        _ => {
            let handle_file = dir.try_clone().map_err(io(asked))?.into_std_file();
            let handle_id = same_file::Handle::from_file(handle_file).map_err(io(asked))?;
            let path_id = same_file::Handle::from_path(root).map_err(io(asked))?;
            handle_id == path_id
        }
    };
    if !same {
        return Err(EngineError::Other(format!("automation path rejected: {} is a different folder than the authorized write root", shown(asked))));
    }
    Ok(())
}

/// Remove the staging file `name` in the anchored `parent` directory through its
/// handle (cap-primitives' `remove_file` builds the broken UNC path, see
/// [`is_unc_root`]): on Windows the file is opened relative to the handle with
/// `DELETE_ON_CLOSE` and deleted when that handle drops; the caller must have
/// closed its own handle to the file first. On Windows, if the file has the
/// read-only attribute, it is cleared first because `DELETE_ON_CLOSE` is
/// refused for read-only files (MS-FSA 2.1.5.1) — through a handle to the entry
/// itself, and only while the entry is the file's one and only name: clearing
/// the attribute through the pathname fails on a share (cap-primitives rebuilds
/// the UNC path, cap-std#453) and its error used to be dropped, leaving
/// read-only staging and backup files behind, while a hard-linked backup shares
/// the destination's attributes and must not change them (if it is unlinked,
/// the destination is still the file the backup was taken from).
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
        // Windows refuses DELETE_ON_CLOSE for read-only files (MS-FSA 2.1.5.1).
        // Clear the read-only attribute first if present, then retry.
        let mut options = cap_std::fs::OpenOptions::new();
        options.read(true).custom_flags(FILE_FLAG_DELETE_ON_CLOSE | FILE_OPEN_REPARSE_POINT);
        match parent.open_with(name, &options) {
            Ok(file) => {
                drop(file);
                Ok(())
            }
            Err(e) if e.raw_os_error() == Some(5) => {
                // ERROR_ACCESS_DENIED (5) — likely read-only. Clear the attribute
                // on a handle to the entry (FILE_READ_ATTRIBUTES |
                // FILE_WRITE_ATTRIBUTES, reparse point not followed) and retry.
                const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
                use cap_std::fs::MetadataExt as _;
                let mut attr_opts = cap_std::fs::OpenOptions::new();
                attr_opts.access_mode(0x0080 | FILE_WRITE_ATTRIBUTES).custom_flags(FILE_OPEN_REPARSE_POINT);
                let entry = parent.open_with(name, &attr_opts)?;
                // A hard-linked backup still shares the destination's attributes:
                // clearing the read-only bit would change the destination too, so
                // only an entry with exactly one name may have it cleared (an
                // unavailable link count is no proof of that).
                let links = entry.metadata().ok().and_then(|m| m.number_of_links());
                if links != Some(1) {
                    return Err(e);
                }
                let mut perms = entry.metadata()?.permissions();
                perms.set_readonly(false);
                entry.set_permissions(perms)?;
                drop(entry);
                let file = parent.open_with(name, &options)?;
                drop(file);
                Ok(())
            }
            Err(e) => Err(e),
        }
    }
    #[cfg(not(windows))]
    {
        parent.remove_file(name)
    }
}

/// Back up the existing destination for the UNC writer: one metadata
/// lookup decides whether a backup is required and which destination
/// state we are in (an error other than NotFound is *uncertain* state and
/// refuses rather than replacing unbacked); the backup is a hard link by
/// pathname under an exclusively claimed name — readers keep seeing the
/// destination until the single commit rename, and a leftover backup can
/// never be clobbered — falling back to a copy under the same claimed name
/// where hard links are unsupported. Only if no backup can be made does
/// this refuse, since an unbacked replacement could lose the previous
/// file on a rejected commit.
#[cfg(not(target_arch = "wasm32"))]
fn unc_backup(
    parent_dir: &cap_std::fs::Dir,
    resolved: &Path,
    parent_path: &Path,
    file_name: &std::ffi::OsStr,
) -> Result<(Option<(PathBuf, PathBuf)>, BackedDest)> {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
    static BACKUP_SEQ: AtomicU64 = AtomicU64::new(0);
    let dest_meta = parent_dir.metadata(file_name);
    let dest_exists = dest_meta.as_ref().is_ok_and(|m| !m.is_dir());
    let mut backup_error: Option<std::io::Error> = None;
    // Identity of the destination the backup is taken from, captured with
    // it: re-verified immediately before the replacing commit so a
    // destination another writer replaced after the backup was taken is
    // refused (and preserved) instead of being overwritten.
    let mut backed_dest: BackedDest = None;
    let backed_up: Option<(PathBuf, PathBuf)> = match dest_meta {
        Ok(old) if !old.is_dir() => {
            backed_dest = Some((Some(old.clone()), identity_at(parent_dir, Path::new(file_name))));
            let mut bak = None;
            for _ in 0..16 {
                let mut name = file_name.to_os_string();
                name.push(format!(".bak-figcraft-{}-{}", std::process::id(), BACKUP_SEQ.fetch_add(1, Relaxed)));
                let bak_name = PathBuf::from(name);
                let bak_path = parent_path.join(&bak_name);
                match std::fs::hard_link(resolved, &bak_path) {
                    Ok(()) => {
                        bak = Some((bak_name, bak_path));
                        break;
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) if link_unsupported(parent_dir, &e) || e.kind() == std::io::ErrorKind::PermissionDenied => {
                        match copy_backup(parent_dir, Path::new(file_name), &bak_name) {
                            Ok(()) => {
                                bak = Some((bak_name, bak_path));
                                break;
                            }
                            Err(ce) if ce.kind() == std::io::ErrorKind::AlreadyExists => continue,
                            Err(ce) => {
                                backup_error = Some(ce);
                                break;
                            }
                        }
                    }
                    Err(e) => {
                        backup_error = Some(e);
                        break;
                    }
                }
            }
            bak
        }
        Ok(_) => None,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(EngineError::Other(format!("{}: {e}", resolved.display()))),
    };
    if dest_exists && backed_up.is_none() {
        return Err(EngineError::Other(format!(
            "automation path rejected: {}",
            match backup_error {
                Some(e) => format!("could not back up the existing destination ({e}) — refusing to replace it unbacked"),
                None => "every generated backup name was taken — refusing to replace the existing destination unbacked".to_string(),
            }
        )));
    }
    Ok((backed_up, backed_dest))
}

/// The [`write_anchored`] counterpart for a root on another computer, where
/// cap-primitives' path-building operations (create-dir, rename, remove) are
/// broken (see [`is_unc_root`]) but handle-relative opens work. The parent
/// is walked anchored, creating nothing (a missing component refuses,
/// naming the first missing folder — see [`unc_confined_refusal`]), the
/// parent pathname is verified before anything is staged, the staging file
/// is created exclusively in the anchored parent handle, an existing
/// destination is hard-linked aside by pathname under an exclusively
/// claimed backup name (no backup possible → the write refuses instead of
/// replacing unbacked), and the single pathname rename is then verified
/// after the fact (parent still at its pathname, destination still the
/// staged file, by identity captured from its open handle). Rollback acts
/// only while the destination still is that staged file — a concurrent
/// writer's completed replacement is never overwritten — restoring the
/// backup atomically (a failed restoration is surfaced with the backup
/// path, never discarded), or moving the destination back to the staging
/// name when there is no backup; staging removal goes through the anchored
/// handle.
#[cfg(not(target_arch = "wasm32"))]
fn write_anchored_unc_existing(root: &Path, root_dir: &cap_std::fs::Dir, resolved: &Path, bytes: &[u8]) -> Result<()> {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    static STAGING: AtomicU64 = AtomicU64::new(0);
    fn io_err(resolved: &Path, e: std::io::Error) -> EngineError {
        EngineError::Other(format!("{}: {e}", resolved.display()))
    }
    let refused = |why: &str| EngineError::Other(format!("automation path rejected: {why}"));
    let rel = resolved.strip_prefix(root).map_err(|_| refused("resolved path is outside its write root"))?;
    let file_name = rel.file_name().ok_or_else(|| refused("the destination has no file name"))?;
    let parent_rel = rel.parent().unwrap_or_else(|| Path::new(""));
    // Walk the parent anchored, creating nothing: exports into folders
    // that already exist on the share keep working (the previous writer's
    // behavior), while a missing parent — whose creation cannot be
    // anchored on a share yet — is refused up front.
    let mut parent_dir = root_dir.try_clone().map_err(|e| io_err(resolved, e))?;
    let mut at = root.to_path_buf();
    for component in parent_rel.components() {
        let Component::Normal(name) = component else {
            return Err(unc_confined_refusal(root, resolved, None));
        };
        at.push(name);
        match parent_dir.open_dir(name) {
            Ok(next) => match next.metadata(".") {
                Ok(m) if m.is_dir() => parent_dir = next,
                Ok(_) => return Err(refused("a folder on the way is not a folder")),
                Err(e) => return Err(io_err(resolved, e)),
            },
            // Only a genuinely missing folder gets the missing-folder
            // refusal (naming the folder that is missing); permission/
            // share/metadata failures keep their own error instead of
            // advice that cannot help (the folder exists).
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Err(unc_confined_refusal(root, resolved, Some(&at)));
            }
            Err(e) => return Err(io_err(resolved, e)),
        }
    }
    let parent_path = root.join(parent_rel);
    // Before any bytes are staged: a handle to a folder that moved outside
    // the tree would otherwise accept the staging file there. (The verbatim
    // UNC spelling `resolved` carries is its own canonical form, as the
    // local writer's root spelling is.)
    if !parent_still_at(&parent_dir, &parent_path) {
        return Err(refused("the destination folder changed while it was being written"));
    }
    let mut options = cap_std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    for _ in 0..3 {
        let mut tmp = file_name.to_os_string();
        tmp.push(format!(".tmp-figcraft-{}-{}", std::process::id(), STAGING.fetch_add(1, Relaxed)));
        let tmp = PathBuf::from(tmp);
        let staging_path = parent_path.join(&tmp);
        match parent_dir.open_with(&tmp, &options) {
            Ok(mut file) => {
                // The replacement keeps the destination's permissions from the start.
                if let Ok(old) = parent_dir.metadata(file_name) {
                    let _ = file.set_permissions(old.permissions());
                }
                if let Err(e) = file.write_all(bytes) {
                    drop(file);
                    let _ = remove_anchored(&parent_dir, &tmp);
                    return Err(io_err(resolved, e));
                }
                if !parent_still_at(&parent_dir, &parent_path) {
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
                if !parent_still_at(&parent_dir, &parent_path) {
                    drop(file);
                    let _ = remove_anchored(&parent_dir, &tmp);
                    return Err(refused("the destination folder changed while it was being written"));
                }
                // Metadata identity of the staged file, captured while its
                // handle is open: post-commit verification compares against
                // this without re-opening the destination for reading.
                let staged_meta = file.metadata().ok();
                drop(file);
                let (backed_up, backed_dest) = match unc_backup(&parent_dir, resolved, &parent_path, file_name) {
                    Ok(bak) => bak,
                    Err(e) => {
                        let _ = remove_anchored(&parent_dir, &tmp);
                        return Err(e);
                    }
                };
                // Fresh parent check immediately before the pathname rename:
                // backup creation above may have taken time (copy fallback),
                // and the rename must not run against a parent that has
                // since moved.
                // Parent gate before any pathname publication (link or
                // rename): a moved parent refuses before either can act
                // through the saved pathname.
                unc_parent_gate(&parent_dir, &parent_path, &backed_up, &tmp)?;
                // Publish without replacing when there is no backup: where
                // hard links work, link the staged file onto the destination
                // pathname — the link fails if a destination appeared during
                // staging, so that file is refused-but-preserved instead of
                // erased unbacked. Hard-link-less shares keep the bracketed
                // rename below. (Paths, not handles — cap-std#453.)
                let linked = if backed_up.is_none() {
                    match try_link_commit_unc(&parent_dir, &tmp, &staging_path, resolved) {
                        Ok(LinkCommit::Linked) => true,
                        Ok(LinkCommit::Appeared) => {
                            let _ = remove_anchored(&parent_dir, &tmp);
                            return Err(refused("the destination appeared while it was being written"));
                        }
                        Ok(LinkCommit::Rename) => false,
                        Err(e) => {
                            let _ = remove_anchored(&parent_dir, &tmp);
                            return Err(e);
                        }
                    }
                } else {
                    false
                };
                // Appeared-during-staging guard first (same as the local
                // writer): a destination published after the backup lookup
                // found none must not be erased by the replacing rename
                // unbacked. The parent re-verification below stays last,
                // immediately before the pathname rename.
                if !linked && backed_up.is_none() {
                    match dest_appeared_during_staging(&parent_dir, file_name) {
                        Ok(true) => {
                            let _ = remove_anchored(&parent_dir, &tmp);
                            return Err(refused("the destination appeared while it was being written"));
                        }
                        Ok(false) => {}
                        Err(e) => {
                            let _ = remove_anchored(&parent_dir, &tmp);
                            return Err(io_err(resolved, e));
                        }
                    }
                }
                // A destination confirmed replaced after its backup was
                // taken must not be overwritten: the newer export stays and
                // our now-stale backup is removed.
                if backed_dest_replaced(&parent_dir, Path::new(file_name), &backed_dest) {
                    let _ = remove_anchored(&parent_dir, &tmp);
                    if let Some((bak_name, _)) = &backed_up {
                        let _ = remove_anchored(&parent_dir, bak_name);
                    }
                    return Err(refused("the destination changed while it was being written"));
                }
                // Release the destination-identity handle the backup captured
                // (opened FILE_READ_ATTRIBUTES): on a share an open handle to
                // the destination makes the replacing pathname rename fail
                // with access denied even though it allows delete sharing, so
                // the overwrite would always be refused. Its last use was the
                // pre-commit identity check just above.
                drop(backed_dest);
                unc_parent_gate(&parent_dir, &parent_path, &backed_up, &tmp)?;
                // Same staging-entry guard as the local writer: the pathname
                // rename must publish the bytes this call staged, never a
                // replacement another writer put at the staging name.
                if !linked {
                    match dest_is_staged(&parent_dir, Path::new(&tmp), &staged_meta, Some(&staged_id)) {
                        Some(true) => {}
                        Some(false) => {
                            if let Some((bak_name, _)) = &backed_up {
                                let _ = remove_anchored(&parent_dir, bak_name);
                            }
                            return Err(refused("the staged file changed while it was being written"));
                        }
                        None => {
                            if let Some((bak_name, _)) = &backed_up {
                                let _ = remove_anchored(&parent_dir, bak_name);
                            }
                            return Err(refused("the staged file could not be verified before replacing the destination"));
                        }
                    }
                }
                let commit_result = if linked { Ok(()) } else { std::fs::rename(&staging_path, resolved) };
                return match commit_result {
                    Ok(()) => {
                        // Destination identity through the parent handle: if
                        // the parent moved, our committed file is still
                        // reachable by name there, and rollback must act on
                        // it — never on the original pathname's new target.
                        let dest_match = dest_is_staged(&parent_dir, Path::new(file_name), &staged_meta, Some(&staged_id));
                        if parent_still_at(&parent_dir, &parent_path) && dest_match == Some(true) {
                            if let Some((bak_name, _)) = &backed_up {
                                let _ = remove_anchored(&parent_dir, bak_name);
                            }
                            Ok(())
                        } else if dest_match == Some(true) {
                            // Parent first: the pathname restore may only run
                            // while the parent still verifies at its pathname;
                            // after a move it could act in a different
                            // directory than the one checked, so the backup is
                            // kept and named (by backup name — the pathname no
                            // longer verifies) instead. Then re-verify the
                            // destination identity immediately before restoring:
                            // a writer that published between the first lookup
                            // and now must not be overwritten. The remaining
                            // gap is the single restoring rename itself.
                            if let Some((bak_name, _)) = &backed_up
                                && !parent_still_at(&parent_dir, &parent_path)
                            {
                                return Err(EngineError::Other(format!(
                                    "automation path rejected: the destination folder changed while it was being written; the previous file is kept under backup name {} in the destination folder",
                                    bak_name.display()
                                )));
                            }
                            let dest_now = dest_is_staged(&parent_dir, Path::new(file_name), &staged_meta, Some(&staged_id));
                            match dest_now {
                                Some(true) => {
                                    if let Some((bak_name, bak_path)) = &backed_up {
                                        match std::fs::rename(bak_path, resolved) {
                                            Ok(()) => Err(refused("the destination folder changed while it was being written")),
                                            Err(restore) => {
                                                let restore = std::io::Error::new(
                                                    std::io::ErrorKind::PermissionDenied,
                                                    format!(
                                                        "the destination folder changed while it was being written and restoring the previous file failed ({restore}); the previous file is kept under backup name {} in the destination folder",
                                                        bak_name.display()
                                                    ),
                                                );
                                                Err(EngineError::Other(format!("{}: {restore}", resolved.display())))
                                            }
                                        }
                                    } else {
                                        // Unbacked: leave the new file in place
                                        // and report, rather than deleting the
                                        // only remaining version.
                                        Err(refused("the destination folder changed while it was being written; the replacement was left in place (no backup was possible)"))
                                    }
                                }
                                Some(false) => {
                                    if let Some((bak_name, _)) = &backed_up {
                                        let _ = remove_anchored(&parent_dir, bak_name);
                                    }
                                    Err(refused("the destination was replaced by a concurrent write while it was being written"))
                                }
                                _ => Err(EngineError::Other(match &backed_up {
                                    Some((bak_name, _)) => format!(
                                        "automation path rejected: the destination folder changed while it was being written; the previous file is kept under backup name {} in the destination folder",
                                        bak_name.display()
                                    ),
                                    None => "automation path rejected: the destination folder changed while it was being written; the replacement was left in place (no backup was possible)".to_string(),
                                })),
                            }
                        } else if dest_match == Some(false) {
                            // The entry at the destination is not the staged
                            // file we verified: another writer may have
                            // published, or the staging name may have been
                            // replaced before the pathname rename committed it.
                            // Keep the recovery copy in either case and name it.
                            Err(EngineError::Other(match &backed_up {
                                Some((bak_name, _)) => format!(
                                    "automation path rejected: the entry at the destination is not the file that was written; the previous file is kept under backup name {} in the destination folder",
                                    bak_name.display()
                                ),
                                None => {
                                    "automation path rejected: the entry at the destination is not the file that was written (no backup was possible)"
                                        .to_string()
                                }
                            }))
                        } else {
                            // The destination could not be looked at at all:
                            // never discard the recovery copy on an unknown.
                            // The backup stays where it is and the error names
                            // it (unbacked: the destination is left as-is and
                            // simply reported unverified).
                            Err(EngineError::Other(match &backed_up {
                                Some((bak_name, _)) => format!(
                                    "automation path rejected: could not verify the destination after commit; the previous file is kept under backup name {} in the destination folder",
                                    bak_name.display()
                                ),
                                None => "automation path rejected: could not verify the destination after commit".to_string(),
                            }))
                        }
                    }
                    Err(e) => {
                        if let Some((bak_name, _)) = &backed_up {
                            let _ = remove_anchored(&parent_dir, bak_name);
                        }
                        let _ = remove_anchored(&parent_dir, &tmp);
                        Err(io_err(resolved, e))
                    }
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_err(resolved, e)),
        }
    }
    Err(EngineError::Other(format!("{}: no free staging name next to the file", resolved.display())))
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
            return write_anchored_unc_existing(&roots.write[index], roots.write_dirs[index].as_ref(), &resolved, bytes);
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
        // opened for, then folders are created through that handle, so a
        // component swapped for a link while they are being made cannot
        // redirect creation outside the root (#3559). On another computer
        // creation cannot be anchored yet and fails closed (`is_unc_root`).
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
            // Existing folders on a share are no creation at all: succeed
            // only when the anchored walk finds the folder still at its
            // pathname; missing folders are refused (creation cannot be
            // anchored there yet — see `is_unc_root`). Walk component by
            // component like the export writer, so the refusal names the
            // first missing folder, not the deeper requested path, and
            // permission/share/metadata failures keep their own error
            // instead of advice that cannot help (the folder exists).
            let mut cur = match dir.try_clone() {
                Ok(clone) => clone,
                Err(e) => return Err(EngineError::Other(format!("{}: {e}", shown(path)))),
            };
            let mut at = root.to_path_buf();
            for component in rel.components() {
                let Component::Normal(name) = component else {
                    return Err(unc_confined_refusal(root, path, None));
                };
                at.push(name);
                match cur.open_dir(name) {
                    Ok(next) => match next.metadata(".") {
                        Ok(m) if m.is_dir() => cur = next,
                        Ok(_) => return Err(EngineError::Other(format!("automation path rejected: {} is not a folder", shown(path)))),
                        Err(e) => return Err(EngineError::Other(format!("{}: {e}", shown(path)))),
                    },
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                        return Err(unc_confined_refusal(root, path, Some(&at)));
                    }
                    Err(e) => return Err(EngineError::Other(format!("{}: {e}", shown(path)))),
                }
            }
            if parent_still_at(&cur, &resolved) {
                return Ok(());
            }
            return Err(EngineError::Other(format!("automation path rejected: {} changed while it was being created", shown(path))));
        }
        // Creation walks anchored handles component by component
        // (`ensure_parent_anchored`), so a tree that moves during creation
        // is detected by the post-creation pathname check and the folders
        // this call created are removed through their retained parent
        // handles — identities recorded at creation, nothing else removed.
        let (created_dir, created) = match ensure_parent_anchored(dir, root, rel) {
            Ok(pair) => pair,
            Err(e) => return Err(io(path)(e)),
        };
        if !parent_still_at(&created_dir, &resolved) {
            drop(created_dir);
            remove_created(created);
            return Err(EngineError::Other(format!("automation path rejected: {} changed while it was being created", shown(path))));
        }
        return Ok(());
    }
    // Unconfined or in the browser. In the browser there is no filesystem
    // at all: return the same explicit error `write_atomic` uses, instead
    // of std's generic unsupported-operation error for nested paths.
    #[cfg(target_arch = "wasm32")]
    {
        let _ = &resolved;
        return Err(io(path)(std::io::Error::new(std::io::ErrorKind::Unsupported, "no file system in the browser")));
    }
    #[cfg(not(target_arch = "wasm32"))]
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
