//! Installing from and publishing to a plugin directory, against a scripted directory (the real
//! server, over the network, is tested in `figcraft-server`): nothing is fetched without
//! `confirm: true`, a download that doesn't match its SHA-256 or its entry is never installed,
//! installed plugins run in the sandbox, update and are removed with their folder, and publishing
//! sends a plugin folder as a checked bundle.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use figcraft_collab::address::team_library;
use figcraft_collab::message::{
    ClientMsg, NO_PLUGIN_HOSTS, NO_PLUGIN_RATINGS, NO_PLUGIN_TEAM_LIBRARIES, PluginEntry, PluginRating, PluginReply, PluginReq,
};
use figcraft_plugin::bundle::{Asset, Bundle, sha256_hex};
use serde_json::{Value, json};

use crate::live::{Event, HostOptions, LiveLink, Presence, SessionInfo};
use crate::{EngineError, Session};

/// A scripted directory: its bundles by entry, the requests it got, and damage to apply.
#[derive(Default)]
struct Dir {
    plugins: Vec<(PluginEntry, Vec<u8>)>,
    requests: Vec<(String, PluginReq)>,
    /// Flip a byte of every bundle sent.
    tamper: bool,
    /// Send this id's bundle whatever was asked for.
    swap: Option<String>,
    /// An older server, whose entries carry no hosts: a plugin that reads the web isn't sent to it.
    old: bool,
    /// The stars of each rater, by plugin id (`None`: a server that keeps no ratings, to which the
    /// client answers a rating itself).
    ratings: Option<BTreeMap<String, BTreeMap<String, u8>>>,
}

/// Plugin `id`'s ratings in the scripted directory.
fn rating(r: &BTreeMap<String, BTreeMap<String, u8>>, id: &str) -> PluginRating {
    let stars: Vec<u64> = r.get(id).map(|s| s.values().map(|&v| u64::from(v)).collect()).unwrap_or_default();
    PluginRating { count: stars.len() as u64, stars: stars.iter().sum() }
}

struct Link(Arc<Mutex<Dir>>);

impl LiveLink for Link {
    fn host(&mut self, _: u64, _: HostOptions) -> Result<SessionInfo, String> {
        Err("no".into())
    }
    fn join(&mut self, _: u64, _: &str, _: &str) -> Result<(), String> {
        Err("no".into())
    }
    fn leave(&mut self, _: u64) {}
    fn presence(&mut self, _: u64, _: &Presence) {}
    fn send(&mut self, _: u64, _: ClientMsg) {}
    fn poll(&mut self) -> Vec<(u64, Event)> {
        Vec::new()
    }
    fn plugins(&mut self, server: &str, req: PluginReq) -> Result<PluginReply, String> {
        let mut d = self.0.lock().unwrap();
        d.requests.push((server.to_string(), req.clone()));
        Ok(match req {
            PluginReq::List { .. } => {
                let entries = d.plugins.iter().map(|(e, _)| e.clone());
                match &d.ratings {
                    None => PluginReply::List(entries.collect()),
                    Some(r) => PluginReply::ListWithRatings(entries.map(|e| (e.clone(), rating(r, &e.id))).collect()),
                }
            }
            PluginReq::Fetch { id, version } => {
                let want = d.swap.clone().unwrap_or(id);
                match d.plugins.iter().rev().find(|(e, _)| e.id == want && version.as_ref().is_none_or(|v| *v == e.version)) {
                    Some((entry, bytes)) => {
                        let mut bundle = bytes.clone();
                        if d.tamper {
                            let last = bundle.len() - 1;
                            bundle[last] ^= 1;
                        }
                        PluginReply::Bundle { entry: entry.clone(), bundle }
                    }
                    None => PluginReply::Failed { reason: "no such plugin".into() },
                }
            }
            PluginReq::PublishWithHosts { .. } if d.old => PluginReply::Failed { reason: NO_PLUGIN_HOSTS.into() },
            PluginReq::PublishWithTeamLibraries { .. } if d.old => PluginReply::Failed { reason: NO_PLUGIN_TEAM_LIBRARIES.into() },
            PluginReq::Publish { bundle } | PluginReq::PublishWithHosts { bundle } | PluginReq::PublishWithTeamLibraries { bundle } => {
                let b = Bundle::decode(&bundle, usize::MAX).map_err(|e| e.to_string())?;
                let m = b.check()?;
                let mut e = entry(&m.id, &m.version, &bundle);
                e.access = if m.permissions.access == figcraft_plugin::manifest::Access::Write { "write" } else { "read" }.into();
                e.team_libraries = m.permissions.team_libraries.iter().filter_map(|l| team_library(l).ok()).collect();
                e.hosts = m.permissions.network.map(|n| n.allowed_domains).unwrap_or_default();
                d.plugins.push((e.clone(), bundle));
                PluginReply::Published(e)
            }
            PluginReq::Unpublish { id, .. } => {
                d.plugins.retain(|(e, _)| e.id != id);
                PluginReply::Removed(vec!["all".into()])
            }
            PluginReq::Rate { .. } | PluginReq::ClearRatings { .. } if d.ratings.is_none() => {
                PluginReply::Failed { reason: NO_PLUGIN_RATINGS.into() }
            }
            PluginReq::Rate { ref id, .. } if !d.plugins.iter().any(|(e, _)| e.id == *id) => {
                PluginReply::Failed { reason: "the directory has no such plugin (it may have been unpublished)".into() }
            }
            PluginReq::Rate { id, rater, stars } => {
                let r = d.ratings.as_mut().unwrap();
                r.entry(id.clone()).or_default().insert(rater, stars);
                PluginReply::Rated(rating(r, &id))
            }
            PluginReq::ClearRatings { id } => PluginReply::RatingsCleared(d.ratings.as_mut().unwrap().remove(&id).map_or(0, |r| r.len() as u64)),
            PluginReq::Received { .. } => PluginReply::Noted { installs: None },
        })
    }
}

/// A module that does nothing and succeeds.
fn wasm() -> Vec<u8> {
    wat::parse_str(r#"(module (memory (export "memory") 1) (func (export "figcraft_run") (param i32) (result i32) i32.const 0))"#).unwrap()
}

fn manifest(id: &str, version: &str) -> String {
    json!({"id": id, "name": "Tiny", "version": version, "author": "Ada", "main": "tiny.wasm", "permissions": {"access": "read"}}).to_string()
}

fn bundle(id: &str, version: &str) -> Vec<u8> {
    Bundle { manifest: manifest(id, version), wasm: wasm(), assets: vec![Asset { name: "LICENSE".into(), data: b"MIT".to_vec() }] }.encode()
}

fn entry(id: &str, version: &str, bytes: &[u8]) -> PluginEntry {
    PluginEntry {
        id: id.into(),
        name: "Tiny".into(),
        version: version.into(),
        author: "Ada".into(),
        access: "read".into(),
        bytes: bytes.len() as u64,
        sha256: sha256_hex(bytes),
        ..PluginEntry::default()
    }
}

fn offer(d: &Arc<Mutex<Dir>>, id: &str, version: &str) {
    let b = bundle(id, version);
    d.lock().unwrap().plugins.push((entry(id, version, &b), b));
}

fn session() -> (Session, Arc<Mutex<Dir>>) {
    let mut s = Session::new();
    let d = Arc::new(Mutex::new(Dir::default()));
    s.live.install(Box::new(Link(d.clone())));
    (s, d)
}

fn fetches(d: &Arc<Mutex<Dir>>) -> usize {
    d.lock().unwrap().requests.iter().filter(|(_, r)| matches!(r, PluginReq::Fetch { .. })).count()
}

fn temp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("figcraft-plugdir-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const ID: &str = "org.example.tiny";

#[test]
fn listing_remembers_the_server_without_its_key() {
    let (mut s, d) = session();
    offer(&d, ID, "1.0.0");
    let r = s.execute("plugin.directory.list", &json!({"server": "ws://127.0.0.1:9/?key=secret"})).unwrap();
    assert_eq!(r["server"], "ws://127.0.0.1:9/");
    assert_eq!(r["plugins"][0]["id"], ID);
    assert_eq!(r["plugins"][0]["installed"], Value::Null);
    assert_eq!(s.prefs.plugin_directory.as_deref(), Some("ws://127.0.0.1:9/"));
    assert!(!serde_json::to_string(&s.prefs).unwrap().contains("secret"), "the key is never kept");
    // The server browsed last is the default.
    s.execute("plugin.directory.list", &json!({})).unwrap();
    assert_eq!(d.lock().unwrap().requests.last().unwrap().0, "ws://127.0.0.1:9/");
    // Without a link (the browser, a bare session) it's a clear error.
    let e = Session::new().execute("plugin.directory.list", &json!({"server": "ws://127.0.0.1:9/"})).unwrap_err().to_string();
    assert!(e.contains("desktop app"), "{e}");
}

#[test]
fn installing_needs_confirm_and_a_matching_download() {
    let (mut s, d) = session();
    offer(&d, ID, "1.0.0");
    s.execute("plugin.directory.list", &json!({"server": "ws://127.0.0.1:9/"})).unwrap();
    for confirm in [json!(null), json!(false), json!("true"), json!(1)] {
        let e = s.execute("plugin.directory.install", &json!({"id": ID, "confirm": confirm})).unwrap_err();
        assert!(matches!(e, EngineError::BadParams { .. }) && e.to_string().contains("confirm"), "{e}");
    }
    assert_eq!(fetches(&d), 0, "nothing is downloaded before the user confirms");
    // A damaged download, or one that isn't what was shown, is never installed.
    d.lock().unwrap().tamper = true;
    let e = s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true})).unwrap_err().to_string();
    assert!(e.contains("SHA-256"), "{e}");
    d.lock().unwrap().tamper = false;
    let e = s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true, "sha256": "00ff"})).unwrap_err().to_string();
    assert!(e.contains("shown"), "{e}");
    offer(&d, "org.example.other", "1.0.0");
    d.lock().unwrap().swap = Some("org.example.other".into());
    let e = s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true})).unwrap_err().to_string();
    assert!(e.contains("another plugin"), "{e}");
    d.lock().unwrap().swap = None;
    // A bundle whose manifest disagrees with its entry.
    let b = bundle("org.example.liar", "9.9.9");
    d.lock().unwrap().plugins.push((entry(ID, "2.0.0", &b), b));
    let e = s.execute("plugin.directory.install", &json!({"id": ID, "version": "2.0.0", "confirm": true})).unwrap_err().to_string();
    assert!(e.contains("doesn't match"), "{e}");
    assert!(s.prefs.plugins.is_empty(), "nothing got installed");
    // The real thing: installed for the session (no install folder), and it runs.
    let r = s.execute("plugin.directory.install", &json!({"id": ID, "version": "1.0.0", "confirm": true})).unwrap();
    assert_eq!((r["version"].as_str(), r["path"].as_str(), r["replaced"].as_bool()), (Some("1.0.0"), None, Some(false)));
    assert_eq!(s.prefs.plugins[0].source.as_deref(), Some("ws://127.0.0.1:9/"));
    s.execute("plugin.run", &json!({"id": ID})).unwrap();
    let listed = s.execute("plugin.directory.list", &json!({})).unwrap();
    let mine = listed["plugins"].as_array().unwrap().iter().find(|p| p["version"] == "1.0.0").unwrap().clone();
    assert_eq!((mine["installed"].as_str(), mine["update"].as_bool()), (Some("1.0.0"), Some(false)));
}

#[test]
fn installed_plugins_live_in_their_folder_update_and_go() {
    let (mut s, d) = session();
    let root = temp("install");
    s.plugins.install_dir = Some(root.clone());
    offer(&d, ID, "1.0.0");
    let r = s.execute("plugin.directory.install", &json!({"id": ID, "server": "ws://127.0.0.1:9/", "confirm": true})).unwrap();
    let manifest = PathBuf::from(r["path"].as_str().unwrap());
    let folder = manifest.parent().unwrap().to_path_buf();
    assert_eq!(folder.parent().unwrap(), root.as_path());
    assert!(!folder.file_name().unwrap().to_string_lossy().contains("example"), "the folder is named by a hash, not the id");
    assert_eq!(std::fs::read(folder.join("module.wasm")).unwrap(), wasm());
    assert_eq!(std::fs::read(folder.join("assets").join("LICENSE")).unwrap(), b"MIT");
    assert!(std::fs::read_to_string(&manifest).unwrap().contains("module.wasm"));
    s.execute("plugin.run", &json!({"id": ID})).unwrap();
    // A newer version is an update; the same folder holds it.
    offer(&d, ID, "1.1.0");
    let listed = s.execute("plugin.directory.list", &json!({"server": "ws://127.0.0.1:9/"})).unwrap();
    assert!(listed["plugins"].as_array().unwrap().iter().any(|p| p["version"] == "1.1.0" && p["update"] == true));
    let r = s.execute("plugin.directory.install", &json!({"id": ID, "version": "1.1.0", "confirm": true})).unwrap();
    assert_eq!((r["replaced"].as_bool(), r["path"].as_str()), (Some(true), manifest.to_str()));
    assert_eq!(s.prefs.plugins.len(), 1);
    assert_eq!(s.prefs.plugins[0].manifest.version, "1.1.0");
    s.execute("plugin.run", &json!({"id": ID})).unwrap();
    // Removing deletes its folder (and only its folder).
    s.execute("plugin.remove", &json!({"id": ID})).unwrap();
    assert!(!folder.exists() && root.exists());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn update_check_asks_only_the_plugins_directories_and_keeps_permissions_as_approved() {
    let (mut s, d) = session();
    // Nothing installed from a directory: no server is contacted.
    let r = s.execute("plugin.directory.updates", &json!({})).unwrap();
    assert!(r["checked"].as_array().unwrap().is_empty() && d.lock().unwrap().requests.is_empty());
    offer(&d, ID, "1.0.0");
    s.execute("plugin.directory.install", &json!({"id": ID, "server": "ws://127.0.0.1:9/", "confirm": true})).unwrap();
    // The directory browsed later is another server: it isn't checked.
    s.prefs.plugin_directory = Some("ws://127.0.0.1:10/".into());
    let r = s.execute("plugin.directory.updates", &json!({})).unwrap();
    assert!(r["updates"].as_array().unwrap().is_empty(), "nothing newer yet: {r}");
    offer(&d, ID, "1.1.0");
    let before = d.lock().unwrap().requests.len();
    let r = s.execute("plugin.directory.updates", &json!({})).unwrap();
    assert_eq!(r["checked"], json!(["ws://127.0.0.1:9/"]));
    assert!(d.lock().unwrap().requests[before..].iter().all(|(server, _)| server == "ws://127.0.0.1:9/"));
    assert_eq!((r["updates"][0]["version"].as_str(), r["updates"][0]["permissionsChanged"].as_bool()), (Some("1.1.0"), Some(false)));
    // The same permissions: updated from the plugin's own directory without asking again, and no
    // longer pending.
    let found = crate::plugin_directory::pending_updates(&s).next().unwrap().clone();
    let install =
        json!({"id": ID, "version": "1.1.0", "server": found.server, "sha256": found.entry.sha256, "confirm": true, "samePermissions": true});
    let before = d.lock().unwrap().requests.len();
    let u = s.execute("plugin.directory.install", &install).unwrap();
    assert_eq!(u["replaced"].as_bool(), Some(true));
    let fetched_from: Vec<String> =
        d.lock().unwrap().requests[before..].iter().filter(|(_, r)| matches!(r, PluginReq::Fetch { .. })).map(|(server, _)| server.clone()).collect();
    assert_eq!(fetched_from, ["ws://127.0.0.1:9/"]);
    assert_eq!(s.prefs.plugins[0].source.as_deref(), Some("ws://127.0.0.1:9/"));
    assert_eq!(crate::plugin_directory::pending_updates(&s).count(), 0);
    // A newer version that asks to edit the document needs the user to see that first.
    let b = Bundle {
        manifest: json!({"id": ID, "name": "Tiny", "version": "2.0.0", "main": "tiny.wasm", "permissions": {"access": "write"}}).to_string(),
        wasm: wasm(),
        assets: Vec::new(),
    }
    .encode();
    d.lock().unwrap().plugins.push((PluginEntry { access: "write".into(), ..entry(ID, "2.0.0", &b) }, b));
    let r = s.execute("plugin.directory.updates", &json!({})).unwrap();
    assert_eq!(r["updates"][0]["permissionsChanged"].as_bool(), Some(true), "{r}");
    let server = "ws://127.0.0.1:9/";
    let e = s
        .execute("plugin.directory.install", &json!({"id": ID, "version": "2.0.0", "server": server, "confirm": true, "samePermissions": true}))
        .unwrap_err();
    assert!(e.to_string().contains("other permissions"), "{e}");
    assert_eq!(s.prefs.plugins[0].manifest.version, "1.1.0", "not updated behind the user's back");
    // A plugin removed while its update downloads isn't put back by the update.
    offer(&d, ID, "2.1.0");
    s.execute("plugin.remove", &json!({"id": ID})).unwrap();
    let e = s
        .execute("plugin.directory.install", &json!({"id": ID, "version": "2.1.0", "server": server, "confirm": true, "samePermissions": true}))
        .unwrap_err();
    assert!(e.to_string().contains("isn't installed"), "{e}");
    assert!(s.prefs.plugins.is_empty(), "the removed plugin stays removed");
    // Installed again (1.1.0) for the last check.
    s.execute("plugin.directory.install", &json!({"id": ID, "version": "1.1.0", "server": server, "confirm": true})).unwrap();
    d.lock().unwrap().plugins.retain(|(e, _)| e.version != "2.1.0");
    // A server that can't be reached is reported, and what it offered is kept.
    s.live = Default::default();
    let r = s.execute("plugin.directory.updates", &json!({})).unwrap();
    assert_eq!(r["failed"].as_array().map(Vec::len), Some(1));
    assert_eq!(r["updates"][0]["version"].as_str(), Some("2.0.0"));
}

#[test]
fn publishing_sends_a_checked_folder() {
    let (mut s, d) = session();
    let dir = temp("publish");
    std::fs::create_dir_all(dir.join("build")).unwrap();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("build").join("tiny.wasm"), wasm()).unwrap();
    let text = json!({"id": ID, "name": "Tiny", "version": "1.0.0", "main": "build/tiny.wasm"}).to_string();
    std::fs::write(dir.join("figcraft-plugin.json"), &text).unwrap();
    std::fs::write(dir.join("assets").join("icon.png"), [1, 2, 3]).unwrap();
    let e = s.execute("plugin.directory.publish", &json!({"path": dir.to_string_lossy()})).unwrap_err().to_string();
    assert!(e.contains("server"), "{e}");
    let r = s.execute("plugin.directory.publish", &json!({"path": dir.to_string_lossy(), "server": "ws://127.0.0.1:9/?key=k"})).unwrap();
    assert_eq!((r["published"]["version"].as_str(), r["server"].as_str()), (Some("1.0.0"), Some("ws://127.0.0.1:9/")));
    let sent = d.lock().unwrap().plugins.last().unwrap().1.clone();
    let b = Bundle::decode(&sent, usize::MAX).unwrap();
    assert_eq!((b.manifest.as_str(), b.wasm.clone()), (text.as_str(), wasm()));
    assert_eq!(b.assets, vec![Asset { name: "icon.png".into(), data: vec![1, 2, 3] }]);
    // Refused before anything is sent: a hidden asset, a version a directory can't compare.
    let count = d.lock().unwrap().requests.len();
    std::fs::write(dir.join("assets").join(".secret"), b"x").unwrap();
    assert!(
        s.execute("plugin.directory.publish", &json!({"path": dir.to_string_lossy(), "server": "ws://h:1/"}))
            .unwrap_err()
            .to_string()
            .contains("asset")
    );
    std::fs::remove_file(dir.join("assets").join(".secret")).unwrap();
    std::fs::write(dir.join("figcraft-plugin.json"), text.replace("1.0.0", "next")).unwrap();
    assert!(
        s.execute("plugin.directory.publish", &json!({"path": dir.to_string_lossy(), "server": "ws://h:1/"}))
            .unwrap_err()
            .to_string()
            .contains("version")
    );
    assert_eq!(d.lock().unwrap().requests.len(), count);
    // Unpublishing names it.
    let r = s.execute("plugin.directory.unpublish", &json!({"id": ID, "server": "ws://127.0.0.1:9/?key=k"})).unwrap();
    assert_eq!(r["id"], ID);
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn publishing_refuses_a_linked_asset_instead_of_bundling_what_it_points_at() {
    let (mut s, d) = session();
    let dir = temp("publish-link");
    std::fs::create_dir_all(dir.join("build")).unwrap();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("build").join("tiny.wasm"), wasm()).unwrap();
    std::fs::write(dir.join("figcraft-plugin.json"), json!({"id": ID, "name": "Tiny", "version": "1.0.0", "main": "build/tiny.wasm"}).to_string())
        .unwrap();
    // A private file outside the plugin folder, reached through a link in its assets.
    let secret = temp("publish-link-secret").join("token.txt");
    std::fs::write(&secret, b"per-user-secret").unwrap();
    std::os::unix::fs::symlink(&secret, dir.join("assets").join("notes.txt")).unwrap();
    let e = s.execute("plugin.directory.publish", &json!({"path": dir.to_string_lossy(), "server": "ws://h:1/"})).unwrap_err().to_string();
    assert!(e.contains("link"), "{e}");
    assert!(d.lock().unwrap().plugins.is_empty(), "nothing was sent");
    // The whole assets folder as a link is refused the same way.
    std::fs::remove_file(dir.join("assets").join("notes.txt")).unwrap();
    std::fs::remove_dir(dir.join("assets")).unwrap();
    std::os::unix::fs::symlink(secret.parent().unwrap(), dir.join("assets")).unwrap();
    let e = s.execute("plugin.directory.publish", &json!({"path": dir.to_string_lossy(), "server": "ws://h:1/"})).unwrap_err().to_string();
    assert!(e.contains("link"), "{e}");
}

#[test]
fn a_bundle_asking_for_more_than_the_directory_showed_is_not_installed() {
    let (mut s, d) = session();
    // Shown as read-only with one command; the bundle's manifest asks to write, any command.
    let text =
        json!({"id": ID, "name": "Tiny", "version": "1.0.0", "author": "Ada", "main": "tiny.wasm", "permissions": {"access": "write"}}).to_string();
    let b = Bundle { manifest: text, wasm: wasm(), assets: vec![] }.encode();
    let mut e = entry(ID, "1.0.0", &b);
    e.commands = vec!["node.get".into()];
    d.lock().unwrap().plugins.push((e, b));
    s.execute("plugin.directory.list", &json!({"server": "ws://127.0.0.1:9/"})).unwrap();
    let err = s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true})).unwrap_err().to_string();
    assert!(err.contains("write"), "{err}");
    assert!(s.prefs.plugins.is_empty(), "nothing was installed");
    // Read-only as shown, but more commands than shown.
    let text = json!({"id": ID, "name": "Tiny", "version": "1.0.1", "author": "Ada", "main": "tiny.wasm", "permissions": {"access": "read", "commands": ["node.get", "node.set"]}}).to_string();
    let b = Bundle { manifest: text, wasm: wasm(), assets: vec![] }.encode();
    let mut e = entry(ID, "1.0.1", &b);
    e.commands = vec!["node.get".into()];
    d.lock().unwrap().plugins.clear();
    d.lock().unwrap().plugins.push((e, b));
    s.execute("plugin.directory.list", &json!({"server": "ws://127.0.0.1:9/"})).unwrap();
    let err = s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true})).unwrap_err().to_string();
    assert!(err.contains("commands"), "{err}");
    // Network access (#1883) from a directory whose entry shows no hosts (an older server's).
    let text = json!({"id": ID, "name": "Tiny", "version": "1.0.2", "author": "Ada", "main": "tiny.wasm", "api": 9, "permissions": {"access": "read", "network": {"allowedDomains": ["example.org"]}}}).to_string();
    let b = Bundle { manifest: text, wasm: wasm(), assets: vec![] }.encode();
    d.lock().unwrap().plugins = vec![(entry(ID, "1.0.2", &b), b)];
    s.execute("plugin.directory.list", &json!({"server": "ws://127.0.0.1:9/"})).unwrap();
    let err = s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true})).unwrap_err().to_string();
    assert!(err.contains("network access, which a plugin directory can't show yet"), "{err}");
    // Or shows other hosts than the manifest asks for.
    d.lock().unwrap().plugins[0].0.hosts = vec!["example.com".into()];
    s.execute("plugin.directory.list", &json!({"server": "ws://127.0.0.1:9/"})).unwrap();
    let err = s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true})).unwrap_err().to_string();
    assert!(err.contains("other hosts"), "{err}");
    // Sending data (API 12): an entry can't show its methods, even with its hosts.
    let text = json!({"id": ID, "name": "Tiny", "version": "1.0.3", "author": "Ada", "main": "tiny.wasm", "api": 12, "permissions": {"access": "write", "network": {"allowedDomains": ["example.org"], "methods": ["POST"]}}}).to_string();
    let b = Bundle { manifest: text, wasm: wasm(), assets: vec![] }.encode();
    let mut e = entry(ID, "1.0.3", &b);
    (e.access, e.hosts) = ("write".into(), vec!["example.org".into()]);
    d.lock().unwrap().plugins = vec![(e, b)];
    s.execute("plugin.directory.list", &json!({"server": "ws://127.0.0.1:9/"})).unwrap();
    let err = s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true, "hosts": ["example.org"]})).unwrap_err().to_string();
    assert!(err.contains("sends data"), "{err}");
    assert!(s.prefs.plugins.is_empty(), "nothing was installed");
}

/// A plugin that sends data (API 12) isn't published: an entry lists hosts, not methods.
#[test]
fn a_plugin_that_sends_data_isnt_published() {
    let (mut s, d) = session();
    let dir = folder_with(
        "send",
        &json!({"id": ID, "name": "Tiny", "version": "1.0.0", "main": "tiny.wasm", "api": 12,
                "permissions": {"access": "write", "network": {"allowedDomains": ["api.example.org"], "methods": ["GET", "POST"]}}}),
    );
    let e = publish_folder(&mut s, dir).unwrap_err().to_string();
    assert!(e.contains("sends data"), "{e}");
    assert!(d.lock().unwrap().requests.is_empty(), "nothing was sent");
}

/// A plugin folder whose plugin reads from `hosts`.
fn web_folder(tag: &str, version: &str, hosts: &[&str]) -> PathBuf {
    folder_with(
        tag,
        &json!({"id": ID, "name": "Tiny", "version": version, "main": "tiny.wasm", "api": 9,
                "permissions": {"access": "read", "saveFile": true, "network": {"allowedDomains": hosts}}}),
    )
}

/// A plugin folder holding `manifest` and the module it names.
fn folder_with(tag: &str, manifest: &Value) -> PathBuf {
    let dir = temp(tag);
    std::fs::write(dir.join("tiny.wasm"), wasm()).unwrap();
    std::fs::write(dir.join("figcraft-plugin.json"), manifest.to_string()).unwrap();
    dir
}

/// Publish plugin folder `dir` to the scripted directory with its key, then delete the folder.
fn publish_folder(s: &mut Session, dir: PathBuf) -> crate::Result<Value> {
    let r = s.execute("plugin.directory.publish", &json!({"path": dir.to_string_lossy(), "server": "ws://127.0.0.1:9/?key=k"}));
    let _ = std::fs::remove_dir_all(&dir);
    r
}

fn publish_web(s: &mut Session, tag: &str, version: &str, hosts: &[&str]) -> Value {
    publish_folder(s, web_folder(tag, version, hosts)).unwrap()
}

#[test]
fn a_plugin_that_reads_the_web_is_listed_with_its_hosts_and_installs_once_they_are_approved() {
    let (mut s, d) = session();
    let server = "ws://127.0.0.1:9/";
    // Published with its hosts.
    let r = publish_web(&mut s, "web-1", "1.0.0", &["api.example.org"]);
    assert_eq!(r["published"]["hosts"], json!(["api.example.org"]));
    assert!(matches!(d.lock().unwrap().requests.last(), Some((_, PluginReq::PublishWithHosts { .. }))));
    // Browsing shows them.
    let listed = s.execute("plugin.directory.list", &json!({"server": server})).unwrap();
    assert_eq!(listed["plugins"][0]["hosts"], json!(["api.example.org"]));
    // Installed with the hosts shown approved; a manifest reading from others than shown is refused.
    let err = s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true, "hosts": ["other.example"]})).unwrap_err().to_string();
    assert!(err.contains("other hosts"), "{err}");
    // `confirm` alone doesn't approve the hosts.
    let err = s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true})).unwrap_err().to_string();
    assert!(err.contains("`hosts`") && err.contains("api.example.org"), "{err}");
    assert!(s.prefs.plugins.is_empty());
    let r = s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true, "hosts": ["api.example.org"]})).unwrap();
    assert_eq!(r["permissions"]["network"]["allowedDomains"], json!(["api.example.org"]));
    assert_eq!(s.prefs.plugins[0].manifest.permissions.network.as_ref().unwrap().allowed_domains, ["api.example.org"]);
    // An update that reads from the same hosts installs without asking again.
    publish_web(&mut s, "web-2", "1.0.1", &["api.example.org"]);
    let r = s.execute("plugin.directory.updates", &json!({})).unwrap();
    assert_eq!(r["updates"][0]["permissionsChanged"], json!(false), "{r}");
    s.execute("plugin.directory.install", &json!({"id": ID, "version": "1.0.1", "server": server, "confirm": true, "samePermissions": true}))
        .unwrap();
    // One that adds a host asks again before it installs.
    publish_web(&mut s, "web-3", "1.1.0", &["api.example.org", "cdn.example.org"]);
    let r = s.execute("plugin.directory.updates", &json!({})).unwrap();
    assert_eq!(r["updates"][0]["permissionsChanged"], json!(true), "{r}");
    assert_eq!(r["updates"][0]["hosts"], json!(["api.example.org", "cdn.example.org"]), "the update check shows the new hosts");
    let e = s
        .execute("plugin.directory.install", &json!({"id": ID, "version": "1.1.0", "server": server, "confirm": true, "samePermissions": true}))
        .unwrap_err();
    assert!(e.to_string().contains("other permissions"), "{e}");
    // Nor does `confirm` alone, or the hosts approved before.
    let e = s.execute("plugin.directory.install", &json!({"id": ID, "version": "1.1.0", "server": server, "confirm": true})).unwrap_err();
    assert!(e.to_string().contains("`hosts`"), "{e}");
    let e = s
        .execute("plugin.directory.install", &json!({"id": ID, "version": "1.1.0", "server": server, "confirm": true, "hosts": ["api.example.org"]}))
        .unwrap_err();
    assert!(e.to_string().contains("other hosts"), "{e}");
    assert_eq!(s.prefs.plugins[0].manifest.version, "1.0.1", "not updated behind the user's back");
    let hosts = crate::plugin_directory::pending_updates(&s).next().unwrap().entry.hosts.clone();
    assert_eq!(hosts, ["api.example.org", "cdn.example.org"]);
    s.execute("plugin.directory.install", &json!({"id": ID, "version": "1.1.0", "server": server, "confirm": true, "hosts": hosts})).unwrap();
    assert_eq!(s.prefs.plugins[0].manifest.version, "1.1.0");
    // One that changes a host asks again too.
    publish_web(&mut s, "web-4", "1.2.0", &["api.example.org", "img.example.org"]);
    let r = s.execute("plugin.directory.updates", &json!({})).unwrap();
    assert_eq!(r["updates"][0]["permissionsChanged"], json!(true), "{r}");
}

/// Publish a plugin that enables the team libraries `links` (plugin API 11).
fn publish_team(s: &mut Session, tag: &str, version: &str, links: &[&str]) -> crate::Result<Value> {
    let manifest = json!({"id": ID, "name": "Tiny", "version": version, "main": "tiny.wasm", "api": 11,
                          "permissions": {"access": "write", "teamLibraries": links}});
    publish_folder(s, folder_with(tag, &manifest))
}

/// The team-list link of file `f1` (it holds no token).
const KIT: &str = "figcraft://join?host=127.0.0.1:7878&file=f1&team=1";

/// A link's token would reach everyone who can fetch the bundle from the directory: publishing
/// refuses it before anything is sent.
#[test]
fn publishing_refuses_a_team_library_link_that_carries_a_token() {
    let (mut s, d) = session();
    for leaky in ["figcraft://join?host=127.0.0.1:7878&file=f1&token=0123456789abcdef", "ws://127.0.0.1:7878/?file=f1&token=0123456789abcdef"] {
        let e = publish_team(&mut s, "team-token", "1.0.0", &[KIT, leaky]).unwrap_err().to_string();
        assert!(e.contains("entry 2 of `permissions.teamLibraries` carries a token") && !e.contains("0123456789abcdef"), "{e}");
    }
    assert!(d.lock().unwrap().requests.is_empty(), "nothing was sent");
}

#[test]
fn a_plugin_that_enables_team_libraries_is_listed_with_them_and_installs_once_they_are_approved() {
    let (mut s, d) = session();
    let server = "ws://127.0.0.1:9/";
    let r = publish_team(&mut s, "team-1", "1.0.0", &[KIT]).unwrap();
    assert_eq!(r["published"]["teamLibraries"], json!([{"server": "ws://127.0.0.1:7878/", "file": "f1"}]));
    assert!(matches!(d.lock().unwrap().requests.last(), Some((_, PluginReq::PublishWithTeamLibraries { .. }))));
    let listed = s.execute("plugin.directory.list", &json!({"server": server})).unwrap();
    let shown = listed["plugins"][0]["teamLibraries"].clone();
    assert_eq!(shown, json!([{"server": "ws://127.0.0.1:7878/", "file": "f1"}]));
    // `confirm` alone doesn't approve them, nor do others, nor a list that can't be read.
    let err = s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true})).unwrap_err().to_string();
    assert!(err.contains("`teamLibraries`") && err.contains("ws://127.0.0.1:7878/ file f1"), "{err}");
    for other in [json!(["127.0.0.1:7878"]), json!([{"server": "ws://127.0.0.1:7878/", "file": "f2"}]), json!("f1"), json!([{"file": "f1"}])] {
        let err = s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true, "teamLibraries": other})).unwrap_err().to_string();
        assert!(err.contains("other team libraries"), "{other}: {err}");
    }
    assert!(s.prefs.plugins.is_empty());
    let r = s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true, "teamLibraries": shown})).unwrap();
    assert_eq!(r["teamLibraries"], shown);
    assert_eq!(s.prefs.plugins[0].manifest.permissions.team_libraries, [KIT]);
    // An update that adds one asks again, and shows what it adds.
    publish_team(&mut s, "team-2", "1.1.0", &[KIT, "127.0.0.1:7879"]).unwrap();
    let r = s.execute("plugin.directory.updates", &json!({})).unwrap();
    assert_eq!(r["updates"][0]["permissionsChanged"], json!(true), "{r}");
    assert_eq!(r["updates"][0]["teamLibraries"][1], json!({"server": "ws://127.0.0.1:7879/", "file": null}));
    let u = crate::plugin_directory::pending_updates(&s).next().unwrap().entry.clone();
    assert!(crate::plugin_directory::team_libraries_change(&s.prefs.plugins[0].manifest, &u));
    let e = s.execute("plugin.directory.install", &json!({"id": ID, "version": "1.1.0", "server": server, "confirm": true})).unwrap_err();
    assert!(e.to_string().contains("`teamLibraries`"), "{e}");
    assert_eq!(s.prefs.plugins[0].manifest.version, "1.0.0", "not updated behind the user's back");
    s.execute(
        "plugin.directory.install",
        &json!({"id": ID, "version": "1.1.0", "server": server, "confirm": true, "teamLibraries": u.team_libraries}),
    )
    .unwrap();
    assert_eq!(s.prefs.plugins[0].manifest.version, "1.1.0");
}

#[test]
fn a_bundle_enabling_other_team_libraries_than_shown_is_not_installed() {
    let (mut s, d) = session();
    let server = "ws://127.0.0.1:9/";
    publish_team(&mut s, "team-other", "1.0.0", &[KIT]).unwrap();
    // An older server's entry shows none.
    d.lock().unwrap().plugins[0].0.team_libraries.clear();
    s.execute("plugin.directory.list", &json!({"server": server})).unwrap();
    let err = s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true, "teamLibraries": [KIT]})).unwrap_err().to_string();
    assert!(err.contains("can't show"), "{err}");
    // Another server's entry shows another file.
    let other = team_library("ws://127.0.0.1:7878/?file=f2").unwrap();
    d.lock().unwrap().plugins[0].0.team_libraries = vec![other.clone()];
    s.execute("plugin.directory.list", &json!({"server": server})).unwrap();
    let err = s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true, "teamLibraries": [other]})).unwrap_err().to_string();
    assert!(err.contains("other team libraries than the directory showed"), "{err}");
    assert!(s.prefs.plugins.is_empty(), "nothing was installed");
}

#[test]
fn an_older_directory_neither_publishes_nor_installs_a_plugin_that_enables_team_libraries() {
    let (mut s, d) = session();
    d.lock().unwrap().old = true;
    let e = publish_team(&mut s, "team-old", "1.0.0", &[KIT]).unwrap_err();
    assert!(e.to_string().contains("it enables team libraries, which this server's plugin directory can't show"), "{e}");
    assert!(d.lock().unwrap().plugins.is_empty(), "nothing was kept");
}

#[test]
fn an_older_directory_neither_publishes_nor_installs_a_plugin_that_reads_the_web() {
    let (mut s, d) = session();
    d.lock().unwrap().old = true;
    let dir = web_folder("web-old", "1.0.0", &["api.example.org"]);
    let e = s.execute("plugin.directory.publish", &json!({"path": dir.to_string_lossy(), "server": "ws://127.0.0.1:9/?key=k"})).unwrap_err();
    assert!(
        e.to_string().contains("it asks for network access, which a plugin directory can't show yet: import it from its manifest instead"),
        "{e}"
    );
    assert!(d.lock().unwrap().plugins.is_empty(), "nothing was kept");
    // A plugin without network access still publishes there.
    let plain = temp("web-old-plain");
    std::fs::write(plain.join("tiny.wasm"), wasm()).unwrap();
    std::fs::write(plain.join("figcraft-plugin.json"), manifest(ID, "1.0.0")).unwrap();
    s.execute("plugin.directory.publish", &json!({"path": plain.to_string_lossy(), "server": "ws://127.0.0.1:9/?key=k"})).unwrap();
    assert!(matches!(d.lock().unwrap().requests.last(), Some((_, PluginReq::Publish { .. }))));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&plain);
}

#[test]
fn rating_an_installed_plugin_replaces_this_apps_earlier_rating() {
    let (mut s, d) = session();
    d.lock().unwrap().ratings = Some(BTreeMap::new());
    offer(&d, ID, "1.0.0");
    let listed = s.execute("plugin.directory.list", &json!({"server": "ws://127.0.0.1:9/"})).unwrap();
    assert_eq!(listed["ratings"], json!(true));
    assert_eq!(listed["plugins"][0]["rating"], json!({"average": null, "count": 0}), "unrated");
    s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true})).unwrap();
    assert!(s.prefs.plugin_rater.is_none(), "no rater id before the first rating");
    let r = s.execute("plugin.directory.rate", &json!({"plugin": ID, "stars": 4})).unwrap();
    assert_eq!(r["rating"], json!({"average": 4.0, "count": 1}));
    assert_eq!((r["stars"].as_u64(), r["server"].as_str()), (Some(4), Some("ws://127.0.0.1:9/")));
    let rater = s.prefs.plugin_rater.clone().expect("the rater id is kept with the preferences");
    assert!(s.prefs_unsaved, "and saved at once");
    // A later rating from this app replaces the earlier one.
    let r = s.execute("plugin.directory.rate", &json!({"plugin": ID, "stars": 2})).unwrap();
    assert_eq!(r["rating"], json!({"average": 2.0, "count": 1}));
    assert_eq!(s.prefs.plugin_rater.as_ref(), Some(&rater), "the same rater id");
    // Another app's rating is averaged in.
    d.lock().unwrap().ratings.as_mut().unwrap().get_mut(ID).unwrap().insert("someone-else-entirely".into(), 5);
    let listed = s.execute("plugin.directory.list", &json!({})).unwrap();
    assert_eq!(listed["plugins"][0]["rating"], json!({"average": 3.5, "count": 2}));
    let r = s.execute("plugin.directory.rate", &json!({"plugin": ID, "stars": 3})).unwrap();
    assert_eq!(r["rating"], json!({"average": 4.0, "count": 2}));
    assert_eq!(s.plugins.directory.as_ref().unwrap().entries[0].rating, Some(PluginRating { count: 2, stars: 8 }), "the listing shows it");
    let sent: Vec<(String, u8)> = d
        .lock()
        .unwrap()
        .requests
        .iter()
        .filter_map(|(_, r)| match r {
            PluginReq::Rate { rater, stars, .. } => Some((rater.clone(), *stars)),
            _ => None,
        })
        .collect();
    assert_eq!(sent, [(rater.clone(), 4), (rater.clone(), 2), (rater, 3)]);
    // Two apps rate as two raters.
    assert_ne!(crate::plugin_directory::new_rater(), crate::plugin_directory::new_rater());
}

#[test]
fn ratings_out_of_range_for_plugins_not_installed_or_not_held_are_refused() {
    let (mut s, d) = session();
    d.lock().unwrap().ratings = Some(BTreeMap::new());
    offer(&d, ID, "1.0.0");
    s.execute("plugin.directory.install", &json!({"id": ID, "server": "ws://127.0.0.1:9/", "confirm": true})).unwrap();
    for stars in [json!(0), json!(6), json!(3.5), json!("4"), json!(null), json!(-1)] {
        let e = s.execute("plugin.directory.rate", &json!({"plugin": ID, "stars": stars})).unwrap_err();
        assert!(matches!(e, EngineError::BadParams { .. }) && e.to_string().contains("1 to 5"), "{stars}: {e}");
    }
    let e = s.execute("plugin.directory.rate", &json!({"stars": 3})).unwrap_err();
    assert!(e.to_string().contains("`plugin`"), "{e}");
    let e = s.execute("plugin.directory.rate", &json!({"plugin": "org.example.never", "stars": 3})).unwrap_err();
    assert!(e.to_string().contains("org.example.never"), "a plugin that isn't installed: {e}");
    assert!(!d.lock().unwrap().requests.iter().any(|(_, r)| matches!(r, PluginReq::Rate { .. })), "nothing refused here is sent");
    // The directory no longer holds it.
    d.lock().unwrap().plugins.clear();
    let e = s.execute("plugin.directory.rate", &json!({"plugin": ID, "stars": 3})).unwrap_err();
    assert!(e.to_string().contains("no such plugin"), "{e}");
}

#[test]
fn an_older_directory_lists_without_ratings_and_says_they_arent_available() {
    let (mut s, d) = session();
    offer(&d, ID, "1.0.0");
    let listed = s.execute("plugin.directory.list", &json!({"server": "ws://127.0.0.1:9/"})).unwrap();
    assert_eq!(listed["plugins"][0]["id"], ID, "the listing still works");
    assert_eq!((listed["ratings"].clone(), listed["plugins"][0]["rating"].clone()), (json!(false), Value::Null));
    assert!(!s.plugins.directory.as_ref().unwrap().ratings());
    s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true})).unwrap();
    let e = s.execute("plugin.directory.rate", &json!({"plugin": ID, "stars": 5})).unwrap_err();
    assert!(e.to_string().contains("doesn't keep ratings"), "{e}");
}

/// The raters `d` was sent.
fn raters(d: &Arc<Mutex<Dir>>) -> Vec<String> {
    d.lock()
        .unwrap()
        .requests
        .iter()
        .filter_map(|(_, r)| match r {
            PluginReq::Rate { rater, .. } => Some(rater.clone()),
            _ => None,
        })
        .collect()
}

/// The desktop app's windows share one installation's rater id through the store it sets: two
/// windows rate as the same rater, a window holding a stale id of its own takes the kept one, and
/// without a working store a session keeps its own.
#[test]
fn windows_sharing_a_rater_store_rate_as_one_rater() {
    use crate::plugin_directory::{RaterStore, SharedRater};
    let kept: Arc<Mutex<Option<String>>> = Arc::default();
    let disk = kept.clone();
    let store: RaterStore = Arc::new(move |mine: &str| Some(disk.lock().unwrap().get_or_insert_with(|| mine.to_string()).clone()));
    let window = |store: Option<RaterStore>| {
        let (mut s, d) = session();
        d.lock().unwrap().ratings = Some(BTreeMap::new());
        offer(&d, ID, "1.0.0");
        s.plugins.rater_store = SharedRater(store);
        s.execute("plugin.directory.install", &json!({"id": ID, "server": "ws://127.0.0.1:9/", "confirm": true})).unwrap();
        (s, d)
    };
    let ((mut a, da), (mut b, db)) = (window(Some(store.clone())), window(Some(store.clone())));
    // B started with a stale id of its own (a copy of the preferences from before).
    b.prefs.plugin_rater = Some("0123456789abcdef0123456789abcdef".into());
    a.execute("plugin.directory.rate", &json!({"plugin": ID, "stars": 4})).unwrap();
    b.execute("plugin.directory.rate", &json!({"plugin": ID, "stars": 2})).unwrap();
    let id = kept.lock().unwrap().clone().expect("the first rating keeps the installation's id");
    assert_eq!((raters(&da), raters(&db)), (vec![id.clone()], vec![id.clone()]), "both windows rate as one rater");
    assert_eq!((a.prefs.plugin_rater.as_ref(), b.prefs.plugin_rater.as_ref()), (Some(&id), Some(&id)), "and keep it");
    // A store that can't keep it: the session rates as its own.
    let (mut c, dc) = window(Some(Arc::new(|_: &str| None)));
    c.execute("plugin.directory.rate", &json!({"plugin": ID, "stars": 5})).unwrap();
    assert_eq!(raters(&dc), [c.prefs.plugin_rater.clone().unwrap()]);
}

/// Whether a directory keeps ratings comes from its answer, not from what it lists: an empty
/// listing, or a search that matches nothing, says it too.
#[test]
fn an_empty_listing_still_says_whether_the_server_keeps_ratings() {
    for (keeps, want) in [(false, json!(false)), (true, json!(true))] {
        let (mut s, d) = session();
        if keeps {
            d.lock().unwrap().ratings = Some(BTreeMap::new());
        }
        let listed = s.execute("plugin.directory.list", &json!({"server": "ws://127.0.0.1:9/"})).unwrap();
        assert_eq!((listed["plugins"].as_array().unwrap().len(), listed["ratings"].clone()), (0, want.clone()), "keeps ratings: {keeps}");
        assert_eq!(s.plugins.directory.as_ref().unwrap().ratings(), keeps);
    }
}

#[test]
fn a_folder_of_assets_that_together_pass_the_bundle_limit_is_refused_before_the_second_is_read() {
    let (mut s, _d) = session();
    let dir = temp("publish-limit");
    std::fs::create_dir_all(dir.join("build")).unwrap();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("build").join("tiny.wasm"), wasm()).unwrap();
    let text = json!({"id": ID, "name": "Tiny", "version": "1.0.0", "main": "build/tiny.wasm"}).to_string();
    std::fs::write(dir.join("figcraft-plugin.json"), text).unwrap();
    // Each file is within the limit on its own (sparse: nothing is stored for the zeros).
    let each = (crate::plugin_directory::MAX_BUNDLE / 2 + (1 << 20)) as u64;
    for name in ["a.bin", "b.bin"] {
        std::fs::File::create(dir.join("assets").join(name)).unwrap().set_len(each).unwrap();
    }
    let e = s.execute("plugin.directory.publish", &json!({"path": dir.to_string_lossy(), "server": "ws://h:1/"})).unwrap_err().to_string();
    assert!(e.contains("b.bin") && e.contains("in all"), "{e}");
}

/// The allowance is the encoded bundle's size, reserved up front: a folder whose bundle is exactly
/// the limit publishes, its empty last asset included; one byte more is refused where that byte's
/// file is read, before anything is sent.
#[test]
fn a_bundle_of_exactly_the_limit_publishes_and_one_byte_more_is_refused_before_it_is_sent() {
    let (mut s, d) = session();
    let dir = temp("publish-exact");
    std::fs::create_dir_all(dir.join("build")).unwrap();
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("build").join("tiny.wasm"), wasm()).unwrap();
    let text = json!({"id": ID, "name": "Tiny", "version": "1.0.0", "main": "build/tiny.wasm"}).to_string();
    std::fs::write(dir.join("figcraft-plugin.json"), &text).unwrap();
    // What `Bundle::encode` writes around the manifest, the module and the two assets' bytes.
    let overhead = figcraft_plugin::bundle::MAGIC.len() + 12 + text.len() + wasm().len() + 2 * (8 + "a.bin".len());
    let exact = crate::plugin_directory::MAX_BUNDLE - overhead;
    std::fs::File::create(dir.join("assets").join("a.bin")).unwrap().set_len(exact as u64).unwrap();
    std::fs::write(dir.join("assets").join("b.bin"), b"").unwrap();
    let r = s.execute("plugin.directory.publish", &json!({"path": dir.to_string_lossy(), "server": "ws://127.0.0.1:9/?key=k"})).unwrap();
    assert_eq!(r["published"]["version"].as_str(), Some("1.0.0"));
    let sent = d.lock().unwrap().plugins.last().unwrap().1.clone();
    assert_eq!(sent.len(), crate::plugin_directory::MAX_BUNDLE, "the bundle fills the limit exactly");
    let b = Bundle::decode(&sent, usize::MAX).unwrap();
    assert_eq!(b.assets.iter().map(|a| (a.name.as_str(), a.data.len())).collect::<Vec<_>>(), [("a.bin", exact), ("b.bin", 0)]);
    // One byte more: refused at `a.bin`, and the directory hears nothing of it.
    let before = d.lock().unwrap().requests.len();
    std::fs::File::create(dir.join("assets").join("a.bin")).unwrap().set_len(exact as u64 + 1).unwrap();
    let e = s
        .execute("plugin.directory.publish", &json!({"path": dir.to_string_lossy(), "server": "ws://127.0.0.1:9/?key=k"}))
        .unwrap_err()
        .to_string();
    let _ = std::fs::remove_dir_all(&dir);
    assert!(e.contains("a.bin") && e.contains("in all"), "{e}");
    assert_eq!(d.lock().unwrap().requests.len(), before, "nothing was sent");
}

/// A directory that counts installs shows its counts in the listing and the install's result; an
/// older one, which doesn't, still lists and installs, its counts null.
#[test]
fn install_counts_are_shown_where_the_directory_gives_them() {
    let (mut s, d) = session();
    offer(&d, ID, "1.0.0");
    let b = bundle("org.example.counted", "1.0.0");
    d.lock().unwrap().plugins.push((PluginEntry { installs: Some(41), ..entry("org.example.counted", "1.0.0", &b) }, b));
    let r = s.execute("plugin.directory.list", &json!({"server": "ws://127.0.0.1:9/"})).unwrap();
    let by_id = |id: &str| r["plugins"].as_array().unwrap().iter().find(|p| p["id"] == id).unwrap().clone();
    assert_eq!(by_id("org.example.counted")["installs"], 41);
    assert_eq!(by_id(ID)["installs"], Value::Null, "an older server's entry has no count");
    // The download comes with the count this install makes: the listing Browse shows takes it.
    d.lock().unwrap().plugins[1].0.installs = Some(42);
    let r = s.execute("plugin.directory.install", &json!({"id": "org.example.counted", "confirm": true})).unwrap();
    assert_eq!(r["installs"], 42);
    let cached = |s: &Session, id: &str| s.plugins.directory.as_ref().unwrap().entries.iter().find(|e| e.id == id).unwrap().installs;
    assert_eq!(cached(&s, "org.example.counted"), Some(42));
    let r = s.execute("plugin.directory.install", &json!({"id": ID, "confirm": true})).unwrap();
    assert_eq!((r["installed"].as_str(), &r["installs"]), (Some(ID), &Value::Null));
    assert_eq!(cached(&s, ID), None);
    // An install from another directory leaves the one listed as it was.
    d.lock().unwrap().plugins[1].0.installs = Some(99);
    s.execute("plugin.directory.install", &json!({"id": "org.example.counted", "confirm": true, "server": "ws://127.0.0.2:9/"})).unwrap();
    assert_eq!(cached(&s, "org.example.counted"), Some(42));
}
