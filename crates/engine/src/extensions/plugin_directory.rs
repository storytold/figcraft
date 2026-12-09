//! Plugins from a server's plugin directory (`figcraft-server`): listing it, installing and updating
//! plugins from it, checking the directories installed plugins came from for newer versions, and
//! publishing and unpublishing them with the server's key. See `docs/plugins.md` and
//! `docs/server.md`.
//!
//! Everything a server sends is untrusted. An install needs the user's say-so (`confirm: true`,
//! which the app passes only from its confirmation step; nothing here opens a dialog), and the
//! download must match the SHA-256 the directory lists before anything else is read: then the
//! bundle is decoded within a size cap, its manifest and module are checked like an imported
//! plugin's (the module compiled, never run) and it runs in the same sandbox with its manifest's
//! permissions. Nothing here reaches the network except these commands (the UI runs them without
//! waiting: [`crate::background`]).

use std::cmp::Ordering;

pub use figcraft_collab::message::PluginEntry;
use figcraft_collab::message::{NO_PLUGIN_HOSTS, NO_PLUGIN_SIGNATURES, PluginReply, PluginReq};
pub use figcraft_plugin::bundle;
pub use figcraft_plugin::bundle::newer as newer_version;
use figcraft_plugin::bundle::{Asset, Bundle, MAX_ASSETS, check_asset_name, compare_versions, newer, sha256_hex};
pub use figcraft_plugin::signing;
use serde_json::{Value, json};

use crate::cmd::CommandSpec;
use crate::live::{NetReply, NetRequest};
use crate::params::{get, string};
use crate::plugins::{InstalledPlugin, MANIFEST_FILE, Manifest, installed, register};
use crate::{EngineError, Result, Session, bad, spec};

/// Why there's no plugin directory here (the browser build, sessions without the network).
pub const NO_DIRECTORY: &str = "plugin directories on a server need the desktop app, figcraft-cli or the MCP server";
/// Why a plugin that asks for network access isn't published to or installed from a directory on
/// an older server, whose entries can't carry the hosts it reads from the web (see
/// `figcraft_collab::message::PLUGIN_HOSTS`).
const NO_NETWORK: &str = "it asks for network access, which a plugin directory can't show yet: import it from its manifest instead";
/// Why a signed plugin isn't published to a directory on an older server, which would list it
/// unsigned (see `figcraft_collab::message::PLUGIN_SIGNATURES`).
const NO_SIGNATURES: &str = "this server's plugin directory can't keep publisher signatures yet: update figcraft-server, or publish it unsigned";
/// Why a plugin that asks for team libraries isn't published to or installed from a directory.
// shortcut: an entry can't carry the team libraries, so the install confirmation couldn't show
// them; allow such plugins once directory entries carry them, as they carry hosts.
const NO_TEAM_LIBRARIES: &str = "it asks for team libraries, which a plugin directory can't show yet: import it from its manifest instead";
/// Largest bundle downloaded or published (a server's own cap is at most this).
pub const MAX_BUNDLE: usize = 32 << 20;
/// The module's file name in an installed plugin's folder, and the folder its assets go in.
const MODULE: &str = "module.wasm";
pub(crate) const ASSETS: &str = "assets";

/// A directory as it was listed last.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listing {
    /// Its address (`ws://host:port/`, without a key).
    pub server: String,
    pub entries: Vec<PluginEntry>,
}

/// A newer version of an installed plugin, found by `plugin.directory.updates` in the directory the
/// plugin was installed from.
#[derive(Clone, Debug, PartialEq)]
pub struct Update {
    /// The directory (`ws://host:port/`): the installed plugin's `source`.
    pub server: String,
    pub entry: PluginEntry,
    /// The newer version asks for other permissions than the installed one (or may: see
    /// [`permissions_change`]), so updating it needs the user's confirmation again.
    pub permissions_changed: bool,
    /// Why it can't be installed over the installed version ([`publisher_change`]): it is signed
    /// by another publisher key, or unsigned where the installed version is signed.
    pub refused: Option<String>,
}

/// Why a version from publisher key `offered` (hex; `None`: unsigned) can't replace an installed
/// version signed by `installed`, if it can't: an update must come from the same key. A plugin
/// installed unsigned takes any.
pub fn publisher_change(installed: Option<&str>, offered: Option<&str>) -> Option<String> {
    use figcraft_plugin::signing::{fingerprint, same_key};
    let have = installed?;
    match offered {
        Some(key) if same_key(have, key) => None,
        Some(key) => Some(format!(
            "it is signed by another publisher key ({}) than the installed version ({}); remove the plugin first if you trust the new publisher",
            fingerprint(key),
            fingerprint(have)
        )),
        None => Some(format!(
            "it isn't signed, but the installed version is signed by publisher key {}; remove the plugin first if you trust it unsigned",
            fingerprint(have)
        )),
    }
}

/// The publisher key directory entry `e` lists (hex), or `None` when it is unsigned.
pub fn entry_publisher(e: &PluginEntry) -> Option<&str> {
    Some(e.publisher.as_str()).filter(|k| !k.trim().is_empty())
}

/// The publisher key installed plugin `id` was signed with, if it is installed signed.
fn installed_publisher<'a>(s: &'a Session, id: &str) -> Option<&'a str> {
    s.prefs.plugins.iter().find(|p| p.manifest.id == id).and_then(|p| p.publisher.as_deref())
}

/// Why directory entry `e` can't replace the installed version of its plugin, if it can't
/// ([`publisher_change`]; `None` too when the plugin isn't installed).
pub fn install_refusal(s: &Session, e: &PluginEntry) -> Option<String> {
    installed_version(s, &e.id)?;
    publisher_change(installed_publisher(s, &e.id), entry_publisher(e))
}

/// Whether the permissions directory entry `e` shows (and the install confirmation lists) differ
/// from those of installed plugin `m`: its access, the commands it may call, a widget, the hosts it
/// reads from the web, and what an entry can only say a plugin of its API may ask for (saving
/// files, enabling its libraries), which counts as a change unless the installed plugin already
/// has it. An installed plugin with team libraries, which no entry shows, always counts as changed.
pub fn permissions_change(m: &Manifest, e: &PluginEntry) -> bool {
    use figcraft_plugin::manifest::Access;
    let write = e.access.trim().eq_ignore_ascii_case("write");
    let sorted = |list: &[String]| {
        let mut list = list.to_vec();
        list.sort();
        list
    };
    (m.permissions.access == Access::Write) != write
        || sorted(&m.permissions.commands) != sorted(&e.commands)
        || m.widget != e.widget
        || (e.api >= 4 && !m.permissions.save_file)
        || (e.api >= 8 && write && m.permissions.libraries.is_empty())
        || !same_hosts(m, e)
        || !m.permissions.team_libraries.is_empty()
}

/// Whether the hosts directory entry `e` shows are those manifest `m` asks to read from the web
/// (any order, any case: a manifest's are lower-cased when it is checked).
fn same_hosts(m: &Manifest, e: &PluginEntry) -> bool {
    let asked = m.permissions.network.as_ref().map(|n| n.allowed_domains.as_slice()).unwrap_or_default();
    let mut shown: Vec<String> = e.hosts.iter().map(|h| h.trim().to_ascii_lowercase()).collect();
    let mut asked = asked.to_vec();
    shown.sort();
    asked.sort();
    shown == asked
}

/// The updates found last that are still newer than what's installed from their directory.
pub fn pending_updates(s: &Session) -> impl Iterator<Item = &Update> {
    s.plugins.updates.iter().filter(|u| {
        s.prefs
            .plugins
            .iter()
            .any(|p| p.manifest.id == u.entry.id && p.source.as_deref() == Some(u.server.as_str()) && newer(&u.entry.version, &p.manifest.version))
    })
}

/// A server address without its query (the key), as it's shown and remembered.
pub fn address(server: &str) -> String {
    server.trim().split('?').next().unwrap_or_default().to_string()
}

/// The installed version of plugin `id`, if it is installed.
pub fn installed_version<'a>(s: &'a Session, id: &str) -> Option<&'a str> {
    s.prefs.plugins.iter().find(|p| p.manifest.id == id).map(|p| p.manifest.version.as_str())
}

/// Entry `e` with whether it's installed (its version) and whether that's older.
fn describe(s: &Session, e: &PluginEntry) -> Value {
    let mut v = serde_json::to_value(e).unwrap_or_else(|_| json!({"id": e.id}));
    let have = installed_version(s, &e.id);
    v["installed"] = json!(have);
    v["update"] = json!(have.is_some_and(|h| newer(&e.version, h)));
    v["fingerprint"] = json!(entry_publisher(e).map(figcraft_plugin::signing::fingerprint));
    v["refused"] = json!(install_refusal(s, e));
    v
}

/// `server`, or the directory browsed last.
fn server(s: &Session, cmd: &str, p: &Value) -> Result<String> {
    string(p, "server")
        .filter(|v| !v.trim().is_empty())
        .or_else(|| s.prefs.plugin_directory.clone())
        .ok_or_else(|| bad(cmd, "`server` required: the server's address, like ws://host:47900/"))
}

/// One request to the directory at `server`; a refusal is an error.
fn request(s: &mut Session, server: &str, req: PluginReq) -> Result<PluginReply> {
    match s.net(NetRequest::Plugins { server: server.to_string(), req })?.0 {
        NetReply::Plugins(Ok(PluginReply::Failed { reason }) | Err(reason)) => Err(EngineError::Other(reason)),
        NetReply::Plugins(Ok(r)) => Ok(r.plain()),
        _ => Err(EngineError::Other("the server answered something else".into())),
    }
}

/// Look for newer versions of the installed plugins in the directories they came from (only those:
/// no other server is contacted). A directory that can't be reached is reported, not an error, and
/// what it offered before is kept.
fn updates(s: &mut Session, _: &Value) -> Result<Value> {
    let mut servers: Vec<String> = Vec::new();
    for p in &s.prefs.plugins {
        if let Some(src) = p.source.as_ref().filter(|src| !servers.contains(src)) {
            servers.push(src.clone());
        }
    }
    let mut found: Vec<Update> = Vec::new();
    let mut failed = Vec::new();
    for server in &servers {
        let why = match request(s, server, PluginReq::List { query: String::new() }) {
            Ok(PluginReply::List(entries)) => {
                for p in s.prefs.plugins.iter().filter(|p| p.source.as_ref() == Some(server)) {
                    if let Some(e) = entries.iter().find(|e| e.id == p.manifest.id && newer(&e.version, &p.manifest.version)) {
                        found.push(Update {
                            server: server.clone(),
                            entry: e.clone(),
                            permissions_changed: permissions_change(&p.manifest, e),
                            refused: publisher_change(p.publisher.as_deref(), entry_publisher(e)),
                        });
                    }
                }
                continue;
            }
            Ok(_) => "the server answered something else".to_string(),
            Err(EngineError::Waiting) => return Err(EngineError::Waiting),
            Err(e) => e.to_string(),
        };
        failed.push(json!({"server": server, "reason": why}));
        found.extend(s.plugins.updates.iter().filter(|u| u.server == *server).cloned());
    }
    s.plugins.updates = found;
    let updates: Vec<Value> = pending_updates(s)
        .map(|u| {
            json!({
                "id": u.entry.id,
                "name": u.entry.name,
                "installed": installed_version(s, &u.entry.id),
                "version": u.entry.version,
                "server": u.server,
                "hosts": u.entry.hosts,
                "permissionsChanged": u.permissions_changed,
                "fingerprint": entry_publisher(&u.entry).map(figcraft_plugin::signing::fingerprint),
                "refused": u.refused,
            })
        })
        .collect();
    Ok(json!({"checked": servers, "failed": failed, "updates": updates}))
}

fn unexpected(cmd: &str) -> EngineError {
    EngineError::Other(format!("{cmd}: the server answered something else"))
}

fn list(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "plugin.directory.list";
    let server = server(s, cmd, p)?;
    let query = string(p, "query").unwrap_or_default();
    let PluginReply::List(entries) = request(s, &server, PluginReq::List { query })? else { return Err(unexpected(cmd)) };
    let server = address(&server);
    let plugins: Vec<Value> = entries.iter().map(|e| describe(s, e)).collect();
    s.prefs.plugin_directory = Some(server.clone());
    s.plugins.directory = Some(Listing { server: server.clone(), entries });
    Ok(json!({"server": server, "plugins": plugins}))
}

/// Download, check and install a plugin (see the module docs).
fn install(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "plugin.directory.install";
    let id = string(p, "id").ok_or_else(|| bad(cmd, "`id` required (see plugin.directory.list)"))?;
    if get(p, "confirm") != Some(&Value::Bool(true)) {
        return Err(bad(
            cmd,
            "installing a plugin runs its code on this machine: check the permissions it asks for and the hosts it reads from the web (plugin.directory.list) and pass `confirm: true`",
        ));
    }
    let server = server(s, cmd, p)?;
    let version = string(p, "version");
    let PluginReply::Bundle { entry, bundle: bytes } = request(s, &server, PluginReq::Fetch { id: id.clone(), version: version.clone() })? else {
        return Err(unexpected(cmd));
    };
    let fail = |why: &str| EngineError::Other(format!("{id} wasn't installed: {why}"));
    if entry.id != id || version.as_deref().is_some_and(|v| compare_versions(&entry.version, v) != Some(Ordering::Equal)) {
        return Err(fail("the server sent another plugin than the one asked for"));
    }
    if bytes.len() > MAX_BUNDLE {
        return Err(fail("the download is too large"));
    }
    let sha = sha256_hex(&bytes);
    if sha != entry.sha256 {
        return Err(fail("the download doesn't match the SHA-256 the directory lists"));
    }
    if string(p, "sha256").is_some_and(|want| !want.trim().eq_ignore_ascii_case(&sha)) {
        return Err(fail("the download isn't the version that was shown (its SHA-256 differs)"));
    }
    // The publisher's signature, when the entry carries one: by the key it lists, over this
    // download's SHA-256. One that doesn't verify, or half of one, is refused.
    let publisher = match (entry_publisher(&entry), entry.signature.trim().is_empty()) {
        (None, true) => None,
        (Some(key), false) => {
            signing::verify(key, &sha, &entry.signature).map_err(|e| fail(&e))?;
            Some(key.trim().to_ascii_lowercase())
        }
        _ => return Err(fail("its publisher signature is incomplete")),
    };
    // The publisher key the confirmation showed (empty: it showed the plugin as unsigned).
    if string(p, "publisher").is_some_and(|shown| !signing::same_key(&shown, publisher.as_deref().unwrap_or_default())) {
        return Err(fail("it isn't signed by the publisher key that was shown: review it and install it again"));
    }
    if let Some(why) = publisher_change(installed_publisher(s, &id), publisher.as_deref()) {
        return Err(fail(&why));
    }
    let bundle = Bundle::decode(&bytes, MAX_BUNDLE).map_err(|e| fail(&e))?;
    let mut manifest = bundle.check().map_err(|e| fail(&e))?;
    if manifest.id != entry.id || manifest.version != entry.version {
        return Err(fail("its manifest doesn't match the directory's entry"));
    }
    // What was shown and approved is the entry's access and commands: a bundle whose manifest
    // asks for more is refused, since the manifest is what the plugin then runs under.
    if manifest.permissions.access == figcraft_plugin::manifest::Access::Write && !entry.access.trim().eq_ignore_ascii_case("write") {
        return Err(fail("its manifest asks to write the document, but the directory showed it as read-only"));
    }
    if !entry.commands.is_empty()
        && (manifest.permissions.commands.is_empty() || manifest.permissions.commands.iter().any(|c| !entry.commands.contains(c)))
    {
        return Err(fail("its manifest asks for commands the directory didn't show"));
    }
    if !manifest.permissions.team_libraries.is_empty() {
        return Err(fail(NO_TEAM_LIBRARIES));
    }
    // Its hosts: shown with the entry (an older server's carry none) and approved by the caller,
    // who passes the hosts it showed (`hosts`), as an import's `permissions.network`. Only an
    // update whose permissions stay as installed (`samePermissions`, checked below) needs none.
    if manifest.permissions.network.is_some() && entry.hosts.is_empty() {
        return Err(fail(NO_NETWORK));
    }
    if !same_hosts(&manifest, &entry) {
        return Err(fail("its manifest asks to read from other hosts than the directory showed"));
    }
    let same_permissions = get(p, "samePermissions") == Some(&Value::Bool(true));
    match get(p, "hosts") {
        Some(shown) => {
            let shown: Vec<String> = shown.as_array().map(|a| a.iter().filter_map(|h| h.as_str().map(str::to_string)).collect()).unwrap_or_default();
            if !same_hosts(&manifest, &PluginEntry { hosts: shown, ..PluginEntry::default() }) {
                return Err(fail("it reads from other hosts than the ones shown: review them and install it again"));
            }
        }
        None if manifest.permissions.network.is_some() && !same_permissions => {
            return Err(fail(&format!(
                "it asks to read from the web ({}): show the user these hosts and pass them as `hosts` to approve them",
                entry.hosts.join(", ")
            )));
        }
        None => {}
    }
    let source = address(&server);
    // An update accepted without showing the permissions again: only of a plugin still installed
    // from this directory (one removed meanwhile isn't put back), and only while its permissions
    // stay as they are; otherwise the next try asks first.
    if same_permissions {
        let Some(have) = s.prefs.plugins.iter().find(|ip| ip.manifest.id == manifest.id && ip.source.as_deref() == Some(source.as_str())) else {
            return Err(fail("it isn't installed from this directory any more"));
        };
        if have.manifest.permissions != manifest.permissions || have.manifest.widget != manifest.widget {
            for u in s.plugins.updates.iter_mut().filter(|u| u.entry.id == manifest.id) {
                u.permissions_changed = true;
            }
            return Err(fail("its new version asks for other permissions: review them and update it again"));
        }
    }
    let path = save(s, &mut manifest, &bundle).map_err(|e| fail(&e))?;
    let out = json!({
        "installed": manifest.id,
        "name": manifest.name,
        "version": manifest.version,
        "permissions": manifest.permissions,
        "sha256": sha,
        "path": path,
        "source": source,
        "publisher": publisher.as_deref().map(signing::fingerprint),
    });
    let replaced = register(s, InstalledPlugin { manifest, path, source: Some(source), publisher }, bundle.wasm);
    let mut out = out;
    out["replaced"] = json!(replaced);
    Ok(out)
}

/// Keep an installed plugin's files in its own folder under the install folder (named by the hash
/// of its id, so no id reaches the file system), its module renamed; the manifest's path. Without
/// an install folder (the browser, the CLI and tests) the plugin lasts for the session.
// The install folder is the app's own (set by the desktop app, never by a command), so automation
// roots don't apply to it.
#[allow(clippy::disallowed_methods)]
fn save(s: &Session, m: &mut Manifest, b: &Bundle) -> std::result::Result<Option<String>, String> {
    let Some(root) = s.plugins.install_dir.clone() else { return Ok(None) };
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::fs;
        let hash = sha256_hex(m.id.as_bytes());
        let folder = root.join(hash.get(..32).unwrap_or(&hash));
        let partial = folder.with_extension("partial");
        let _ = fs::remove_dir_all(&partial);
        m.main = MODULE.into();
        let write = || -> std::io::Result<()> {
            fs::create_dir_all(&partial)?;
            fs::write(partial.join(MODULE), &b.wasm)?;
            if !b.assets.is_empty() {
                fs::create_dir_all(partial.join(ASSETS))?;
                for a in &b.assets {
                    // Checked plain names (`Bundle::check`): never a path.
                    fs::write(partial.join(ASSETS).join(&a.name), &a.data)?;
                }
            }
            fs::write(partial.join(MANIFEST_FILE), serde_json::to_vec_pretty(&*m).map_err(std::io::Error::other)?)
        };
        let done = write().and_then(|()| {
            if folder.exists() {
                fs::remove_dir_all(&folder)?;
            }
            fs::rename(&partial, &folder)
        });
        if let Err(e) = done {
            let _ = fs::remove_dir_all(&partial);
            return Err(format!("couldn't write it to {}: {e}", root.display()));
        }
        Ok(Some(folder.join(MANIFEST_FILE).to_string_lossy().into_owned()))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (root, m, b);
        Ok(None)
    }
}

/// Delete the folder of a plugin installed from a directory (only one inside the install folder).
#[allow(clippy::disallowed_methods)]
pub(crate) fn delete_installed(s: &Session, p: &InstalledPlugin) {
    #[cfg(not(target_arch = "wasm32"))]
    if let (Some(_), Some(path), Some(root)) = (&p.source, &p.path, &s.plugins.install_dir)
        && let Some(folder) = std::path::Path::new(path).parent()
        && folder.parent() == Some(root.as_path())
        && let Err(e) = std::fs::remove_dir_all(folder)
    {
        log::warn!("plugins: couldn't delete {}: {e}", folder.display());
    }
    #[cfg(target_arch = "wasm32")]
    let _ = (s, p);
}

/// The bundle of the plugin folder (or manifest) at `path`: its manifest as written, its module and
/// the files in its `assets` folder.
#[cfg(not(target_arch = "wasm32"))]
fn bundle_from_disk(cmd: &str, path: &str) -> Result<Bundle> {
    use crate::plugins::{module_file, read_file};
    let mut file = std::path::PathBuf::from(crate::library::absolute_path(path.trim()));
    if crate::file_access::is_dir(&file) {
        file.push(MANIFEST_FILE);
    }
    let text =
        String::from_utf8(read_file(&file, figcraft_plugin::manifest::MAX_MANIFEST_BYTES)?).map_err(|_| bad(cmd, "the manifest isn't UTF-8 text"))?;
    let m = Manifest::parse(&text).map_err(|e| bad(cmd, e))?;
    let wasm = module_file(&file, &m)?;
    let mut assets = Vec::new();
    let dir = file.parent().map(|d| d.join(ASSETS));
    // Links are not followed: a folder handed to the publisher could otherwise put any file the
    // publisher can read (a key, a token) in the bundle the directory then serves to everyone.
    let linked = |p: &std::path::Path| crate::file_access::link_metadata(p).is_ok_and(|m| m.is_symlink());
    if dir.as_ref().is_some_and(|d| linked(d)) {
        return Err(bad(cmd, format!("the {ASSETS} folder is a link: only files inside the plugin's folder are published")));
    }
    if let Some(entries) = dir.as_ref().and_then(|d| crate::file_access::read_dir(d).ok()) {
        let mut names: Vec<(String, std::path::PathBuf)> = Vec::new();
        for p in entries {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if linked(&p) {
                return Err(bad(cmd, format!("{ASSETS}/{name} is a link: only files inside the plugin's folder are published")));
            }
            if crate::file_access::link_metadata(&p).is_ok_and(|m| m.is_file()) {
                names.push((name, p));
            }
        }
        names.sort();
        if names.len() > MAX_ASSETS {
            return Err(bad(cmd, format!("a plugin's assets folder holds at most {MAX_ASSETS} files")));
        }
        for (name, path) in names {
            check_asset_name(&name).map_err(|e| bad(cmd, e))?;
            assets.push(Asset { name, data: read_file(&path, MAX_BUNDLE)? });
        }
    }
    Ok(Bundle { manifest: text, wasm, assets })
}

#[cfg(target_arch = "wasm32")]
fn bundle_from_disk(cmd: &str, _path: &str) -> Result<Bundle> {
    Err(bad(cmd, "there are no files in the browser: publish an installed plugin with `plugin`"))
}

/// Publish a plugin folder (or an installed plugin) as a new version (needs the server's key).
fn publish(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "plugin.directory.publish";
    let server = string(p, "server").ok_or_else(|| bad(cmd, "`server` required: ws://host:port/?key=… (`figcraft-server key` prints it)"))?;
    let bundle = match (string(p, "path"), string(p, "plugin")) {
        (Some(path), _) => bundle_from_disk(cmd, &path)?,
        (None, Some(id)) => {
            let ip = installed(s, cmd, &id)?.clone();
            match &ip.path {
                Some(path) => bundle_from_disk(cmd, path)?,
                None => {
                    let wasm = crate::plugins::module_of(s, &ip)?;
                    let manifest = serde_json::to_string(&ip.manifest).map_err(|e| EngineError::Other(e.to_string()))?;
                    Bundle { manifest, wasm: wasm.to_vec(), assets: Vec::new() }
                }
            }
        }
        (None, None) => return Err(bad(cmd, "pass `path` (a plugin folder or its figcraft-plugin.json) or `plugin` (an installed plugin's id)")),
    };
    // Checked here too, for a clear message before anything is sent.
    let permissions = bundle.check().map_err(|e| bad(cmd, e))?.permissions;
    if !permissions.team_libraries.is_empty() {
        return Err(bad(cmd, NO_TEAM_LIBRARIES));
    }
    let network = permissions.network.is_some();
    let key = string(p, "signKey").map(|path| sign_key(cmd, &path)).transpose()?;
    // The secret key must never travel with the plugin (a key file kept in its assets folder, under
    // any name): everyone who downloads it could then sign as the publisher.
    if let Some(key) = &key
        && let Some(a) = bundle.assets.iter().find(|a| key.secret_in(&a.data))
    {
        return Err(bad(
            cmd,
            format!("{ASSETS}/{} holds the publisher key used to sign it: keep the key outside the plugin's folder and publish again", a.name),
        ));
    }
    let bytes = bundle.encode();
    if bytes.len() > MAX_BUNDLE {
        return Err(bad(cmd, format!("the plugin is larger than {} MiB", MAX_BUNDLE >> 20)));
    }
    // A signed plugin goes only to a directory that keeps its signature (and lists hosts), one that
    // reads from the web only to a directory that lists its hosts.
    let req = match &key {
        Some(key) => {
            let signature = key.sign(&sha256_hex(&bytes));
            PluginReq::PublishSigned { bundle: bytes, publisher: key.public_hex(), signature }
        }
        None if network => PluginReq::PublishWithHosts { bundle: bytes },
        None => PluginReq::Publish { bundle: bytes },
    };
    let reply = match request(s, &server, req) {
        Err(EngineError::Other(why)) if why == NO_PLUGIN_HOSTS => return Err(bad(cmd, NO_NETWORK)),
        Err(EngineError::Other(why)) if why == NO_PLUGIN_SIGNATURES => return Err(bad(cmd, NO_SIGNATURES)),
        other => other?,
    };
    let PluginReply::Published(entry) = reply else { return Err(unexpected(cmd)) };
    let fingerprint = entry_publisher(&entry).map(signing::fingerprint);
    Ok(json!({"published": entry, "fingerprint": fingerprint, "server": address(&server)}))
}

/// The publisher key in the key file at `path` (`figcraft-cli plugin keygen` makes one).
#[cfg(not(target_arch = "wasm32"))]
fn sign_key(cmd: &str, path: &str) -> Result<signing::PublisherKey> {
    let file = std::path::PathBuf::from(crate::library::absolute_path(path.trim()));
    let text = crate::plugins::read_file(&file, signing::MAX_KEY_FILE)?;
    let text = String::from_utf8(text).map_err(|_| bad(cmd, "that isn't a FigCraft publisher key file"))?;
    signing::PublisherKey::from_file(&text).map_err(|e| bad(cmd, e))
}

#[cfg(target_arch = "wasm32")]
fn sign_key(cmd: &str, _path: &str) -> Result<signing::PublisherKey> {
    Err(bad(cmd, "there are no files in the browser: sign plugins with figcraft-cli"))
}

fn unpublish(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "plugin.directory.unpublish";
    let id = string(p, "id").ok_or_else(|| bad(cmd, "`id` required"))?;
    let server = string(p, "server").ok_or_else(|| bad(cmd, "`server` required: ws://host:port/?key=…"))?;
    let PluginReply::Removed(versions) = request(s, &server, PluginReq::Unpublish { id: id.clone(), version: string(p, "version") })? else {
        return Err(unexpected(cmd));
    };
    Ok(json!({"id": id, "removed": versions}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![
        spec!(
            "plugin.directory.list",
            "Browse plugin directory",
            "{server? (ws://host:port/; default: the one browsed last), query?} → {server, plugins: [{id, name, version, description, author, api, access, commands, widget, bytes, sha256, published, versions, hosts (it reads from the web), publisher, signature (hex; empty when unsigned), fingerprint (the publisher key's; null when unsigned), installed, update, refused (why it can't replace the installed version: another publisher key)}]}",
            false,
            list
        ),
        spec!(
            "plugin.directory.install",
            "Install plugin from directory",
            "{id, version? (default: the latest), confirm: true (required: installing runs the plugin's code), server?, sha256? (the one shown), hosts (required when it reads from the web: the hosts shown, which approves them; refused if it reads from others), samePermissions? (true: update only if its permissions stay as installed), publisher? (the publisher key shown; empty: shown as unsigned)} downloads, checks the SHA-256 and the publisher signature and installs or updates it (refused when the installed version is signed by another key, or the update is unsigned) → {installed, name, version, permissions, sha256, path, source, publisher (fingerprint; null when unsigned), replaced}",
            false,
            install
        ),
        spec!(
            "plugin.directory.updates",
            "Check for plugin updates",
            "{} looks for newer versions of the installed plugins in the directories they came from → {checked: [servers], failed: [{server, reason}], updates: [{id, name, installed, version, server, hosts, permissionsChanged, fingerprint, refused (why it can't be installed: another publisher key, or unsigned)}]}",
            false,
            updates
        ),
        spec!(
            "plugin.directory.publish",
            "Publish plugin to directory",
            "{path (a plugin folder or its figcraft-plugin.json) | plugin (an installed plugin's id), server (ws://host:port/?key=…), signKey? (a publisher key file from figcraft-cli plugin keygen: signs the bundle)} → {published: entry, fingerprint (null when unsigned), server}",
            false,
            publish
        ),
        spec!(
            "plugin.directory.unpublish",
            "Unpublish plugin from directory",
            "{id, version? (default: every version), server (ws://host:port/?key=…)} → {id, removed: [versions]}",
            false,
            unpublish
        ),
    ]
}
