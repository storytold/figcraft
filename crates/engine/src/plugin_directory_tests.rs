//! Installing from and publishing to a plugin directory, against a scripted directory (the real
//! server, over the network, is tested in `figcraft-server`): nothing is fetched without
//! `confirm: true`, a download that doesn't match its SHA-256 or its entry is never installed,
//! installed plugins run in the sandbox, update and are removed with their folder, and publishing
//! sends a plugin folder as a checked bundle.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use figcraft_collab::message::{ClientMsg, NO_PLUGIN_HOSTS, NO_PLUGIN_SIGNATURES, PluginEntry, PluginReply, PluginReq};
use figcraft_plugin::bundle::{Asset, Bundle, sha256_hex};
use figcraft_plugin::signing::{self, PublisherKey, fingerprint};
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
            PluginReq::List { .. } => PluginReply::List(d.plugins.iter().map(|(e, _)| e.clone()).collect()),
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
            PluginReq::PublishSigned { .. } if d.old => PluginReply::Failed { reason: NO_PLUGIN_SIGNATURES.into() },
            PluginReq::Publish { bundle } | PluginReq::PublishWithHosts { bundle } => {
                let b = Bundle::decode(&bundle, usize::MAX).map_err(|e| e.to_string())?;
                let m = b.check()?;
                let mut e = entry(&m.id, &m.version, &bundle);
                e.hosts = m.permissions.network.map(|n| n.allowed_domains).unwrap_or_default();
                d.plugins.push((e.clone(), bundle));
                PluginReply::Published(e)
            }
            PluginReq::PublishSigned { bundle, publisher, signature } => {
                let m = Bundle::decode(&bundle, usize::MAX)?.check()?;
                signing::verify(&publisher, &sha256_hex(&bundle), &signature)?;
                let e = PluginEntry { publisher, signature, ..entry(&m.id, &m.version, &bundle) };
                d.plugins.push((e.clone(), bundle));
                PluginReply::Published(e)
            }
            PluginReq::Unpublish { id, .. } => {
                d.plugins.retain(|(e, _)| e.id != id);
                PluginReply::Removed(vec!["all".into()])
            }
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
    assert!(s.prefs.plugins.is_empty(), "nothing was installed");
}

/// A plugin folder whose plugin reads from `hosts`.
fn web_folder(tag: &str, version: &str, hosts: &[&str]) -> PathBuf {
    let dir = temp(tag);
    std::fs::write(dir.join("tiny.wasm"), wasm()).unwrap();
    let text = json!({"id": ID, "name": "Tiny", "version": version, "main": "tiny.wasm", "api": 9,
                      "permissions": {"access": "read", "saveFile": true, "network": {"allowedDomains": hosts}}});
    std::fs::write(dir.join("figcraft-plugin.json"), text.to_string()).unwrap();
    dir
}

fn publish_web(s: &mut Session, tag: &str, version: &str, hosts: &[&str]) -> Value {
    let dir = web_folder(tag, version, hosts);
    let r = s.execute("plugin.directory.publish", &json!({"path": dir.to_string_lossy(), "server": "ws://127.0.0.1:9/?key=k"}));
    let _ = std::fs::remove_dir_all(&dir);
    r.unwrap()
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

const SERVER: &str = "ws://127.0.0.1:9/";

/// Offer version `version` of plugin `id`, signed by `key`.
fn offer_signed(d: &Arc<Mutex<Dir>>, id: &str, version: &str, key: &PublisherKey) {
    let b = bundle(id, version);
    let e = PluginEntry { publisher: key.public_hex(), signature: key.sign(&sha256_hex(&b)), ..entry(id, version, &b) };
    d.lock().unwrap().plugins.push((e, b));
}

/// Take every version but `keep` off the directory.
fn only(d: &Arc<Mutex<Dir>>, keep: &str) {
    d.lock().unwrap().plugins.retain(|(e, _)| e.version == keep);
}

fn install(s: &mut Session, version: &str, more: Value) -> Result<Value, EngineError> {
    let mut p = json!({"id": ID, "version": version, "server": SERVER, "confirm": true});
    p.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap_or_default());
    s.execute("plugin.directory.install", &p)
}

#[test]
fn a_signed_plugin_installs_only_when_its_signature_verifies() {
    let (mut s, d) = session();
    let (ada, eve) = (PublisherKey::from_seed([1; 32]), PublisherKey::from_seed([2; 32]));
    // Signed by another key than the one listed.
    let b = bundle(ID, "1.0.0");
    let forged = PluginEntry { publisher: ada.public_hex(), signature: eve.sign(&sha256_hex(&b)), ..entry(ID, "1.0.0", &b) };
    d.lock().unwrap().plugins.push((forged, b.clone()));
    let e = install(&mut s, "1.0.0", json!({})).unwrap_err().to_string();
    assert!(e.contains("signature doesn't verify"), "{e}");
    // A bundle changed after it was signed, listed with the changed bundle's SHA-256.
    let tampered =
        Bundle { manifest: manifest(ID, "1.0.0"), wasm: wasm(), assets: vec![Asset { name: "LICENSE".into(), data: b"GPL".to_vec() }] }.encode();
    let e2 = PluginEntry { publisher: ada.public_hex(), signature: ada.sign(&sha256_hex(&b)), ..entry(ID, "1.0.0", &tampered) };
    d.lock().unwrap().plugins.push((e2, tampered));
    let e = install(&mut s, "1.0.0", json!({})).unwrap_err().to_string();
    assert!(e.contains("signature doesn't verify"), "{e}");
    // A key without a signature.
    let half = PluginEntry { publisher: ada.public_hex(), ..entry(ID, "1.0.0", &b) };
    d.lock().unwrap().plugins.push((half, b));
    assert!(install(&mut s, "1.0.0", json!({})).unwrap_err().to_string().contains("incomplete"));
    assert!(s.prefs.plugins.is_empty(), "nothing got installed");
    // Properly signed, but not by the key the confirmation showed.
    offer_signed(&d, ID, "1.0.0", &ada);
    let e = install(&mut s, "1.0.0", json!({"publisher": eve.public_hex()})).unwrap_err().to_string();
    assert!(e.contains("publisher key that was shown"), "{e}");
    assert!(install(&mut s, "1.0.0", json!({"publisher": ""})).is_err(), "it was shown as unsigned");
    let r = install(&mut s, "1.0.0", json!({"publisher": ada.public_hex()})).unwrap();
    assert_eq!(r["publisher"].as_str(), Some(fingerprint(&ada.public_hex()).as_str()));
    assert_eq!(s.prefs.plugins[0].publisher.as_deref(), Some(ada.public_hex().as_str()));
    let listed = s.execute("plugin.directory.list", &json!({"server": SERVER})).unwrap();
    assert_eq!(listed["plugins"][0]["fingerprint"].as_str(), Some(fingerprint(&ada.public_hex()).as_str()));
    let plugins = s.execute("plugin.list", &json!({})).unwrap();
    assert_eq!(plugins["plugins"][0]["publisher"], listed["plugins"][0]["fingerprint"]);
}

#[test]
fn updates_must_come_from_the_installed_versions_publisher_key() {
    let (mut s, d) = session();
    let (ada, eve) = (PublisherKey::from_seed([1; 32]), PublisherKey::from_seed([2; 32]));
    offer_signed(&d, ID, "1.0.0", &ada);
    install(&mut s, "1.0.0", json!({})).unwrap();
    // Another key: offered, but refused, with both keys named.
    offer_signed(&d, ID, "1.1.0", &eve);
    let r = s.execute("plugin.directory.updates", &json!({})).unwrap();
    let why = r["updates"][0]["refused"].as_str().unwrap_or_default().to_string();
    assert!(
        why.contains("another publisher key") && why.contains(&fingerprint(&eve.public_hex())) && why.contains(&fingerprint(&ada.public_hex())),
        "{r}"
    );
    let e = install(&mut s, "1.1.0", json!({"samePermissions": true})).unwrap_err().to_string();
    assert!(e.contains("another publisher key"), "{e}");
    assert!(install(&mut s, "1.1.0", json!({})).is_err(), "nor after a confirmation");
    let listed = s.execute("plugin.directory.list", &json!({"server": SERVER})).unwrap();
    assert!(listed["plugins"].as_array().unwrap().iter().any(|p| p["version"] == "1.1.0" && p["refused"].is_string()));
    // Unsigned: refused too.
    only(&d, "1.0.0");
    offer(&d, ID, "1.2.0");
    let r = s.execute("plugin.directory.updates", &json!({})).unwrap();
    assert!(r["updates"][0]["refused"].as_str().is_some_and(|w| w.contains("isn't signed")), "{r}");
    assert!(install(&mut s, "1.2.0", json!({})).unwrap_err().to_string().contains("isn't signed"));
    assert_eq!((s.prefs.plugins[0].manifest.version.as_str(), s.prefs.plugins[0].publisher.as_deref()), ("1.0.0", Some(ada.public_hex().as_str())));
    // The same key: offered and installed.
    only(&d, "1.0.0");
    offer_signed(&d, ID, "1.3.0", &ada);
    let r = s.execute("plugin.directory.updates", &json!({})).unwrap();
    assert_eq!(r["updates"][0]["refused"], Value::Null, "{r}");
    install(&mut s, "1.3.0", json!({"samePermissions": true})).unwrap();
    assert_eq!(s.prefs.plugins[0].manifest.version, "1.3.0");
    // A plugin installed unsigned takes a signed update, and keeps its key from then on.
    let (mut s, d) = session();
    offer(&d, ID, "1.0.0");
    install(&mut s, "1.0.0", json!({})).unwrap();
    offer_signed(&d, ID, "1.1.0", &eve);
    install(&mut s, "1.1.0", json!({})).unwrap();
    assert_eq!(s.prefs.plugins[0].publisher.as_deref(), Some(eve.public_hex().as_str()));
    // Removing it first lets the user take another publisher's version.
    only(&d, "1.1.0");
    offer_signed(&d, ID, "2.0.0", &ada);
    assert!(install(&mut s, "2.0.0", json!({})).is_err());
    s.execute("plugin.remove", &json!({"id": ID})).unwrap();
    install(&mut s, "2.0.0", json!({})).unwrap();
    assert_eq!(s.prefs.plugins[0].publisher.as_deref(), Some(ada.public_hex().as_str()));
}

#[test]
fn publishing_with_a_key_file_signs_the_bundle() {
    let (mut s, d) = session();
    let dir = temp("signed-publish");
    std::fs::write(dir.join("tiny.wasm"), wasm()).unwrap();
    std::fs::write(dir.join("figcraft-plugin.json"), manifest(ID, "1.0.0")).unwrap();
    let key = PublisherKey::from_seed([5; 32]);
    let key_file = dir.join("publisher.key");
    std::fs::write(&key_file, key.to_file()).unwrap();
    let publish = |s: &mut Session, sign_key: &std::path::Path| {
        s.execute(
            "plugin.directory.publish",
            &json!({"path": dir.to_string_lossy(), "server": "ws://127.0.0.1:9/?key=k", "signKey": sign_key.to_string_lossy()}),
        )
    };
    let r = publish(&mut s, &key_file).unwrap();
    assert_eq!(r["fingerprint"].as_str(), Some(fingerprint(&key.public_hex()).as_str()));
    assert_eq!(r["published"]["publisher"].as_str(), Some(key.public_hex().as_str()));
    let Some((_, PluginReq::PublishSigned { bundle, publisher, signature })) = d.lock().unwrap().requests.last().cloned() else {
        panic!("not a signed publish")
    };
    assert_eq!(publisher, key.public_hex());
    assert!(signing::verify(&publisher, &sha256_hex(&bundle), &signature).is_ok(), "over the bundle sent");
    // A file that isn't a key, or no file, sends nothing.
    let sent = d.lock().unwrap().requests.len();
    std::fs::write(dir.join("bad.key"), "not a key").unwrap();
    assert!(publish(&mut s, &dir.join("bad.key")).unwrap_err().to_string().contains("publisher key file"));
    assert!(publish(&mut s, &dir.join("missing.key")).is_err());
    assert_eq!(d.lock().unwrap().requests.len(), sent);
    // The key kept in the plugin's assets folder, under any name, would go out with it: refused,
    // nothing sent. Another publisher's key there is just a file.
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("assets").join("notes.txt"), key.to_file()).unwrap();
    let e = publish(&mut s, &key_file).unwrap_err().to_string();
    assert!(e.contains("assets/notes.txt") && e.contains("publisher key"), "{e}");
    assert_eq!(d.lock().unwrap().requests.len(), sent);
    std::fs::write(dir.join("assets").join("notes.txt"), PublisherKey::from_seed([6; 32]).to_file()).unwrap();
    std::fs::write(dir.join("figcraft-plugin.json"), manifest(ID, "1.0.1")).unwrap();
    publish(&mut s, &key_file).unwrap();
    std::fs::remove_dir_all(dir.join("assets")).unwrap();
    // An older directory couldn't keep the signature: it isn't published there signed.
    d.lock().unwrap().old = true;
    let e = publish(&mut s, &key_file).unwrap_err().to_string();
    assert!(e.contains("can't keep publisher signatures"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}
