//! The plugin directory: publishing (checked in full, key only), listing and searching, fetching
//! (hash-checked, within a budget), unpublishing and its caps in the store; then end to end over
//! loopback: the app's commands publish a plugin folder, another session browses without the key,
//! installs with confirmation, runs, updates and removes it; a plugin that reads the web is listed
//! with its hosts, installed once they are approved and asks again when an update changes them;
//! the raw protocol refuses wrong keys and stray messages, and sends hosts only to clients that read
//! them; and the server's command line lists and moderates. Ratings: one per rater, replaced by its
//! later one, averaged in listings, refused out of range or for plugins not held, counted in the
//! address's budget, sent only to clients that read them, and cleared by the operator.

use std::net::IpAddr;
use std::path::Path;

use figcraft_collab::message::{
    ClientMsg, OpenPlugins, PLUGIN_HOSTS, PLUGIN_RATINGS, PLUGIN_TEAM_LIBRARIES, PROTOCOL, PluginRating, PluginReply, PluginReq, ServerMsg,
    client_version,
};
use figcraft_collab_net::hub::Backend;
use figcraft_plugin::bundle::{Asset, Bundle, sha256_hex};
use serde_json::json;

use crate::abuse::ADMIN_PER_MINUTE;
use crate::cli::{self, Cli, Command};
use crate::directory::{COUNTED, DirectoryConfig, INDEX, PLUGINS, RATINGS};
use crate::store::{BUSY_ADMIN, Store, StoreConfig};
use crate::test_util::{Raw, TempDir, config, ip, key, session};

pub(crate) fn wasm() -> Vec<u8> {
    wat::parse_str(r#"(module (memory (export "memory") 1) (func (export "figcraft_run") (param i32) (result i32) i32.const 0))"#).unwrap()
}

pub(crate) fn manifest(id: &str, version: &str) -> String {
    json!({"id": id, "name": "Tiny tool", "version": version, "author": "Ada Example", "description": "Does very little.", "main": "tiny.wasm",
           "permissions": {"access": "write", "commands": ["shape.rectangle"]}})
    .to_string()
}

/// A manifest whose plugin reads from `hosts` (plugin API 9).
fn web_manifest(id: &str, version: &str, hosts: &[&str]) -> String {
    json!({"id": id, "name": "Web tool", "version": version, "author": "Ada Example", "main": "tiny.wasm", "api": 9,
           "permissions": {"access": "read", "saveFile": true, "network": {"allowedDomains": hosts}}})
    .to_string()
}

fn web_bundle(id: &str, version: &str, hosts: &[&str]) -> Vec<u8> {
    Bundle { manifest: web_manifest(id, version, hosts), wasm: wasm(), assets: Vec::new() }.encode()
}

fn bundle(id: &str, version: &str) -> Vec<u8> {
    Bundle { manifest: manifest(id, version), wasm: wasm(), assets: vec![Asset { name: "icon.png".into(), data: vec![7; 10] }] }.encode()
}

fn cfg(dir: &Path, f: impl Fn(&mut DirectoryConfig)) -> StoreConfig {
    let mut c = config(dir).store();
    f(&mut c.directory);
    c
}

const ID: &str = "org.example.tiny";

#[test]
fn publish_list_fetch_unpublish_and_restart() {
    let dir = TempDir::new("plugins-store");
    let mut store = Store::open(dir.path(), cfg(dir.path(), |_| {})).unwrap();
    let d = store.directory();
    let first = d.publish(&bundle(ID, "1.0.0")).unwrap();
    assert_eq!((first.name.as_str(), first.author.as_str(), first.access.as_str()), ("Tiny tool", "Ada Example", "write"));
    assert_eq!(first.commands, ["shape.rectangle"]);
    assert_eq!(first.sha256, sha256_hex(&bundle(ID, "1.0.0")));
    assert!(d.publish(&bundle(ID, "1.0.0")).unwrap_err().contains("newer"));
    assert!(d.publish(&bundle(ID, "0.9")).unwrap_err().contains("newer"));
    d.publish(&bundle(ID, "1.10.0")).unwrap();
    d.publish(&bundle("org.example.other", "2.0.0")).unwrap();
    let all = d.list("");
    assert_eq!(all.len(), 2);
    let tiny = all.iter().find(|e| e.id == ID).unwrap();
    assert_eq!((tiny.version.as_str(), tiny.versions.clone()), ("1.10.0", vec!["1.10.0".to_string(), "1.0.0".to_string()]));
    assert_eq!(d.list("ADA EXAMPLE").len(), 2, "search covers the author, in any case");
    assert!(d.list("nothing like it").is_empty());
    let (e, bytes) = d.fetch(ID, None).unwrap();
    assert_eq!((e.version.as_str(), sha256_hex(&bytes)), ("1.10.0", e.sha256.clone()));
    assert_eq!(d.fetch(ID, Some("1.0")).unwrap().0.version, "1.0.0");
    assert!(d.fetch(ID, Some("3.0.0")).is_err() && d.fetch("org.nope", None).is_err());
    // Unpublishing one version deletes its bundle.
    let file = dir.path().join(PLUGINS).join(format!("{}.bin", first.sha256));
    assert!(file.exists());
    assert_eq!(d.unpublish(ID, Some("1.0.0")).unwrap(), ["1.0.0"]);
    assert!(!file.exists());
    assert!(d.unpublish(ID, Some("1.0.0")).is_err());
    drop(store);
    // Kept across a restart; a bundle damaged on disk is never sent, a missing one is skipped.
    let mut store = Store::open(dir.path(), cfg(dir.path(), |_| {})).unwrap();
    assert_eq!(store.directory().entries().len(), 2);
    let latest = store.directory().fetch(ID, None).unwrap().0;
    let path = dir.path().join(PLUGINS).join(format!("{}.bin", latest.sha256));
    let mut damaged = std::fs::read(&path).unwrap();
    let last = damaged.len() - 1;
    damaged[last] ^= 0xFF;
    std::fs::write(&path, &damaged).unwrap();
    assert!(store.directory().fetch(ID, None).unwrap_err().contains("damaged"));
    std::fs::write(&path, b"short").unwrap();
    drop(store);
    let store = Store::open(dir.path(), cfg(dir.path(), |_| {})).unwrap();
    assert!(store.problems().iter().any(|p| p.contains(ID) && p.contains("damaged")), "{:?}", store.problems());
    drop(store);
    // A damaged index lists nothing but deletes nothing.
    std::fs::write(dir.path().join(PLUGINS).join(INDEX), b"{not json").unwrap();
    let store = Store::open(dir.path(), cfg(dir.path(), |_| {})).unwrap();
    assert!(store.problems().iter().any(|p| p.contains(INDEX)));
    let mut store = store;
    assert!(store.directory().publish(&bundle(ID, "9.0.0")).unwrap_err().contains("damaged"), "nothing is written over a damaged index");
    assert_eq!(std::fs::read(dir.path().join(PLUGINS).join(INDEX)).unwrap(), b"{not json");
    assert!(dir.path().join(PLUGINS).join(format!("{}.bin", latest.sha256)).exists());
}

#[test]
fn bad_bundles_caps_and_keys() {
    let dir = TempDir::new("plugins-bad");
    let mut store = Store::open(dir.path(), cfg(dir.path(), |d| d.max_plugin_bytes = 64 << 10)).unwrap();
    let d = store.directory();
    let with = |f: &dyn Fn(&mut Bundle)| {
        let mut b = Bundle::decode(&bundle(ID, "1.0.0"), usize::MAX).unwrap();
        f(&mut b);
        b.encode()
    };
    let wasi = wat::parse_str(r#"(module (import "wasi_snapshot_preview1" "proc_exit" (func (param i32))) (memory (export "memory") 1) (func (export "figcraft_run") (param i32) (result i32) i32.const 0))"#).unwrap();
    for (bytes, why) in [
        (b"PK\x03\x04 a zip".to_vec(), "isn't"),
        (vec![0u8; 70 << 10], "keeps plugins up to"),
        (with(&|b| b.manifest = "{}".into()), "manifest"),
        (with(&|b| b.manifest = manifest(ID, "1.0.0").replace("\"tiny.wasm\"", "\"tiny.wasm\", \"api\": 99")), "API"),
        (with(&|b| b.manifest = manifest(ID, "latest")), "version"),
        (with(&|b| b.wasm = b"not wasm".to_vec()), "WebAssembly"),
        (with(&|b| b.wasm = wasi.clone()), "imports"),
        (with(&|b| b.assets[0].name = "../../server.key".into()), "asset"),
        (with(&|b| b.assets[0].name = "aux.png".into()), "asset"),
        (with(&|b| b.assets[0].data = vec![0; 70 << 10]), "keeps plugins up to"),
    ] {
        let e = d.publish(&bytes).unwrap_err();
        assert!(e.contains(why), "{why}: {e}");
    }
    assert!(d.entries().is_empty());
    // Only with the key.
    assert!(matches!(d.handle(false, PluginReq::Publish { bundle: bundle(ID, "1.0.0") }), PluginReply::Failed { reason } if reason.contains("key")));
    assert!(matches!(d.handle(false, PluginReq::Unpublish { id: ID.into(), version: None }), PluginReply::Failed { .. }));
    assert!(matches!(d.handle(true, PluginReq::Publish { bundle: bundle(ID, "1.0.0") }), PluginReply::Published(_)));
    assert!(matches!(d.handle(false, PluginReq::List { query: "x".repeat(100_000) }), PluginReply::ListWithInstalls(_)));
    // Fetches share a budget: a flood is turned away, not queued.
    let busy = (0..800).filter_map(|_| d.fetch(ID, None).err()).filter(|e| e.contains("busy")).count();
    assert!(busy > 0, "a flood of fetches hits the budget");
    drop(store);
    // Caps: versions kept, bytes kept, off.
    let dir = TempDir::new("plugins-caps");
    let size = bundle(ID, "1.0.0").len() as u64;
    let mut store = Store::open(dir.path(), cfg(dir.path(), |d| d.max_plugins = 2)).unwrap();
    store.directory().publish(&bundle(ID, "1.0.0")).unwrap();
    store.directory().publish(&bundle(ID, "1.0.1")).unwrap();
    assert!(store.directory().publish(&bundle(ID, "1.0.2")).unwrap_err().contains("at most 2"));
    drop(store);
    let dir = TempDir::new("plugins-full");
    let mut store = Store::open(dir.path(), cfg(dir.path(), |d| d.max_total_bytes = size + 10)).unwrap();
    store.directory().publish(&bundle(ID, "1.0.0")).unwrap();
    assert!(store.directory().publish(&bundle(ID, "1.0.1")).unwrap_err().contains("full"));
    drop(store);
    let dir = TempDir::new("plugins-off");
    let mut store = Store::open(dir.path(), cfg(dir.path(), |d| d.max_plugins = 0)).unwrap();
    assert!(
        matches!(store.directory().handle(true, PluginReq::List { query: String::new() }), PluginReply::Failed { reason } if reason.contains("off"))
    );
    assert!(!dir.path().join(PLUGINS).exists());
}

fn ex(s: &mut figcraft_engine::Session, cmd: &str, p: serde_json::Value) -> serde_json::Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

/// A plugin folder: manifest, module in a subfolder, an asset.
fn folder(root: &Path, version: &str) -> std::path::PathBuf {
    let dir = root.join(format!("tiny-{version}"));
    std::fs::create_dir_all(dir.join("assets")).unwrap();
    std::fs::write(dir.join("figcraft-plugin.json"), manifest(ID, version)).unwrap();
    std::fs::write(dir.join("tiny.wasm"), wasm()).unwrap();
    std::fs::write(dir.join("assets").join("icon.png"), [1, 2, 3]).unwrap();
    dir
}

#[test]
fn publish_browse_install_update_and_remove_over_the_network() {
    let dir = TempDir::new("plugins-net");
    let mut server = crate::start(&config(dir.path())).unwrap();
    let addr = server.addr();
    let with_key = format!("ws://{addr}/?key={}", key(dir.path()));
    let plain = format!("ws://{addr}/");
    // The publisher: the server's key.
    let mut publisher = session("Ada");
    let e = publisher.execute("plugin.directory.publish", &json!({"path": folder(dir.path(), "1.0.0"), "server": plain})).unwrap_err().to_string();
    assert!(e.contains("key"), "{e}");
    let r = ex(&mut publisher, "plugin.directory.publish", json!({"path": folder(dir.path(), "1.0.0"), "server": with_key}));
    assert_eq!(r["published"]["version"], "1.0.0");
    let wrong = format!("ws://{addr}/?key=0123456789abcdef0123");
    assert!(
        publisher
            .execute("plugin.directory.publish", &json!({"path": folder(dir.path(), "1.0.1"), "server": wrong}))
            .unwrap_err()
            .to_string()
            .contains("wrong server key")
    );
    // A user: browses without the key, installs only with confirmation, runs it.
    let mut user = session("Bo");
    let listed = ex(&mut user, "plugin.directory.list", json!({"server": plain}));
    let p = &listed["plugins"][0];
    assert_eq!((p["id"].as_str(), p["access"].as_str(), p["installed"].as_str()), (Some(ID), Some("write"), None));
    assert_eq!(p["installs"], 0);
    assert!(user.execute("plugin.directory.install", &json!({"id": ID})).is_err());
    let sha = p["sha256"].as_str().unwrap().to_string();
    let r = ex(&mut user, "plugin.directory.install", json!({"id": ID, "confirm": true, "sha256": sha}));
    assert_eq!((r["version"].as_str(), r["source"].as_str(), r["installs"].as_u64()), (Some("1.0.0"), Some(plain.as_str()), Some(1)));
    ex(&mut user, "plugin.run", json!({"id": ID}));
    // Installed again from the same address the same day: not counted again.
    ex(&mut session("Cy"), "plugin.directory.install", json!({"id": ID, "confirm": true, "server": plain}));
    assert_eq!(ex(&mut user, "plugin.directory.list", json!({}))["plugins"][0]["installs"], 1);
    // An update appears and installs over it; browsing users can't unpublish.
    ex(&mut publisher, "plugin.directory.publish", json!({"path": folder(dir.path(), "1.0.1"), "server": with_key}));
    let listed = ex(&mut user, "plugin.directory.list", json!({}));
    assert_eq!((listed["plugins"][0]["version"].as_str(), listed["plugins"][0]["update"].as_bool()), (Some("1.0.1"), Some(true)));
    let r = ex(&mut user, "plugin.directory.install", json!({"id": ID, "confirm": true}));
    assert_eq!((r["version"].as_str(), r["replaced"].as_bool()), (Some("1.0.1"), Some(true)));
    assert!(user.execute("plugin.directory.unpublish", &json!({"id": ID, "server": plain})).unwrap_err().to_string().contains("key"));
    ex(&mut user, "plugin.remove", json!({"id": ID}));
    let r = ex(&mut publisher, "plugin.directory.unpublish", json!({"id": ID, "server": with_key}));
    assert_eq!(r["removed"], json!(["1.0.0", "1.0.1"]));
    assert!(ex(&mut user, "plugin.directory.list", json!({}))["plugins"].as_array().unwrap().is_empty());
    server.stop();
}

/// A plugin folder whose plugin reads from `hosts`.
fn web_folder(root: &Path, version: &str, hosts: &[&str]) -> std::path::PathBuf {
    let dir = root.join(format!("web-{version}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("figcraft-plugin.json"), web_manifest(WEB, version, hosts)).unwrap();
    std::fs::write(dir.join("tiny.wasm"), wasm()).unwrap();
    dir
}

const WEB: &str = "org.example.web";

const TEAM: &str = "org.example.team-kit";
/// The team-list link of file `f1` on a server (it holds no token), and another server.
const KIT_LINK: &str = "figcraft://join?host=127.0.0.1:7878&file=f1&team=1";
const KIT_SERVER: &str = "127.0.0.1:7879";
/// A share link of the same file with its token, which no directory may hand out.
const KIT_TOKEN: &str = "0123456789abcdef";

/// A manifest whose plugin enables the team libraries `links` (plugin API 11).
fn team_manifest(version: &str, links: &[&str]) -> String {
    json!({"id": TEAM, "name": "Team kit", "version": version, "author": "Ada Example", "main": "tiny.wasm", "api": 11,
           "permissions": {"access": "write", "commands": ["library.place"], "teamLibraries": links}})
    .to_string()
}

fn team_bundle(version: &str, links: &[&str]) -> Vec<u8> {
    Bundle { manifest: team_manifest(version, links), wasm: wasm(), assets: Vec::new() }.encode()
}

/// A plugin folder whose plugin enables the team libraries `links`.
fn team_folder(root: &Path, version: &str, links: &[&str]) -> std::path::PathBuf {
    let dir = root.join(format!("team-{version}"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("figcraft-plugin.json"), team_manifest(version, links)).unwrap();
    std::fs::write(dir.join("tiny.wasm"), wasm()).unwrap();
    dir
}

/// The team libraries an entry lists, as `plugin.directory.list` shows them.
fn kit_libraries() -> serde_json::Value {
    json!([{"server": "ws://127.0.0.1:7878/", "file": "f1"}, {"server": "ws://127.0.0.1:7879/", "file": null}])
}

/// A plugin that enables team libraries (plugin API 11) is kept and listed with the server and file
/// each names (never a link's token); a link that reads two ways refuses it.
#[test]
fn a_plugin_that_enables_team_libraries_is_kept_and_listed_with_them() {
    let dir = TempDir::new("plugins-team-store");
    let mut store = Store::open(dir.path(), cfg(dir.path(), |_| {})).unwrap();
    let d = store.directory();
    let e = d.publish(&team_bundle("1.0.0", &[KIT_LINK, KIT_SERVER, "ws://127.0.0.1:7878/?file=f1"])).unwrap();
    assert_eq!(serde_json::to_value(&e.team_libraries).unwrap(), kit_libraries(), "two links of one file are one library");
    assert!(d.publish(&bundle(ID, "1.0.0")).unwrap().team_libraries.is_empty());
    assert_eq!(serde_json::to_value(&d.list("team").first().unwrap().team_libraries).unwrap(), kit_libraries());
    assert_eq!(serde_json::to_value(&d.fetch(TEAM, None).unwrap().0.team_libraries).unwrap(), kit_libraries());
    for bad in ["figcraft://join?host=127.0.0.1:7878&file=f1&file=f2", "https://example.org/?file=f1", "ws://user@127.0.0.1:7878/?file=f1"] {
        let why = d.publish(&team_bundle("2.0.0", &[bad])).unwrap_err();
        assert!(why.contains("teamLibraries") && why.contains("share link"), "{bad}: {why}");
    }
    // A link that carries a token (or another key) isn't kept: the bundle, served as it is to
    // anyone who can reach the server, would hand it out.
    for leaky in [
        format!("figcraft://join?host=127.0.0.1:7878&file=f1&token={KIT_TOKEN}"),
        format!("ws://127.0.0.1:7878/?file=f1&token={KIT_TOKEN}"),
        format!("ws://127.0.0.1:7878/?file=f1&secret={KIT_TOKEN}"),
    ] {
        let why = d.publish(&team_bundle("2.0.0", &[KIT_SERVER, &leaky])).unwrap_err();
        assert!(why.contains("entry 2 of `permissions.teamLibraries` carries a token"), "{leaky}: {why}");
        assert!(!why.contains(KIT_TOKEN), "the refusal doesn't echo it");
    }
    assert_eq!(d.fetch(TEAM, None).unwrap().0.version, "1.0.0", "nothing was kept");
    // Publishing it the newer way does the same; it still needs the key.
    assert!(matches!(d.handle(true, PluginReq::PublishWithTeamLibraries { bundle: team_bundle("1.1.0", &[KIT_SERVER]) }),
        PluginReply::Published(e) if e.team_libraries.len() == 1));
    assert!(matches!(d.handle(false, PluginReq::PublishWithTeamLibraries { bundle: team_bundle("1.2.0", &[KIT_SERVER]) }),
        PluginReply::Failed { reason } if reason.contains("key")));
    drop(store);
    // Kept across a restart, and nothing kept holds a token.
    for file in std::fs::read_dir(dir.path().join(PLUGINS)).unwrap() {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        assert!(!bytes.windows(KIT_TOKEN.len()).any(|w| w == KIT_TOKEN.as_bytes()));
    }
    assert!(std::fs::read_to_string(dir.path().join(PLUGINS).join(INDEX)).unwrap().contains("teamLibraries"));
    let mut store = Store::open(dir.path(), cfg(dir.path(), |_| {})).unwrap();
    assert_eq!(store.directory().fetch(TEAM, None).unwrap().0.team_libraries.len(), 1);
}

#[test]
fn publish_browse_install_and_update_a_plugin_that_enables_team_libraries_over_the_network() {
    let dir = TempDir::new("plugins-team-net");
    let mut server = crate::start(&config(dir.path())).unwrap();
    let addr = server.addr();
    let with_key = format!("ws://{addr}/?key={}", key(dir.path()));
    let plain = format!("ws://{addr}/");
    let mut publisher = session("Ada");
    let r = ex(
        &mut publisher,
        "plugin.directory.publish",
        json!({"path": team_folder(dir.path(), "1.0.0", &[KIT_LINK, KIT_SERVER]), "server": with_key}),
    );
    assert_eq!(r["published"]["teamLibraries"], kit_libraries());
    // A version naming a link with its token is refused before it is sent.
    let leaky = format!("ws://127.0.0.1:7878/?file=f1&token={KIT_TOKEN}");
    let e = publisher
        .execute("plugin.directory.publish", &json!({"path": team_folder(dir.path(), "1.0.5", &[&leaky]), "server": with_key}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("carries a token") && !e.contains(KIT_TOKEN), "{e}");
    // Browsing lists its libraries; installing needs them approved.
    let mut user = session("Bo");
    let listed = ex(&mut user, "plugin.directory.list", json!({"server": plain}));
    let p = listed["plugins"][0].clone();
    assert_eq!((p["id"].as_str(), p["version"].as_str(), p["teamLibraries"].clone()), (Some(TEAM), Some("1.0.0"), kit_libraries()));
    assert!(user.execute("plugin.directory.install", &json!({"id": TEAM})).unwrap_err().to_string().contains("team libraries"));
    let e = user.execute("plugin.directory.install", &json!({"id": TEAM, "confirm": true})).unwrap_err().to_string();
    assert!(e.contains("`teamLibraries`") && e.contains("ws://127.0.0.1:7878/ file f1"), "the libraries need approving too: {e}");
    let e = user
        .execute(
            "plugin.directory.install",
            &json!({"id": TEAM, "confirm": true, "teamLibraries": [{"server": "ws://127.0.0.1:7878/", "file": "f1"}]}),
        )
        .unwrap_err();
    assert!(e.to_string().contains("other team libraries"), "{e}");
    let r =
        ex(&mut user, "plugin.directory.install", json!({"id": TEAM, "confirm": true, "sha256": p["sha256"], "teamLibraries": p["teamLibraries"]}));
    assert_eq!(r["teamLibraries"], kit_libraries(), "the confirmation names its libraries");
    assert_eq!(r["permissions"]["teamLibraries"], json!([KIT_LINK, KIT_SERVER]));
    // Share links approve them as well.
    ex(&mut user, "plugin.remove", json!({"id": TEAM}));
    ex(&mut user, "plugin.directory.install", json!({"id": TEAM, "confirm": true, "teamLibraries": [KIT_SERVER, "ws://127.0.0.1:7878/?file=f1"]}));
    // An update with the same libraries enables no other ones, and goes in as it is. (It still counts
    // as a change of permissions: an entry can't say whether a plugin of API 8 with write access
    // ships libraries, so the app shows its confirmation.)
    ex(&mut publisher, "plugin.directory.publish", json!({"path": team_folder(dir.path(), "1.0.1", &[KIT_LINK, KIT_SERVER]), "server": with_key}));
    let r = ex(&mut user, "plugin.directory.updates", json!({}));
    assert_eq!(r["updates"][0]["version"].as_str(), Some("1.0.1"), "{r}");
    let same = figcraft_engine::plugin_directory::pending_updates(&user).next().unwrap().entry.clone();
    assert!(!figcraft_engine::plugin_directory::team_libraries_change(&user.prefs.plugins[0].manifest, &same));
    ex(&mut user, "plugin.directory.install", json!({"id": TEAM, "version": "1.0.1", "server": plain, "confirm": true, "samePermissions": true}));
    // An update that adds a library asks again before it installs.
    let added = "ws://127.0.0.1:7880/?file=icons";
    ex(
        &mut publisher,
        "plugin.directory.publish",
        json!({"path": team_folder(dir.path(), "1.1.0", &[KIT_LINK, KIT_SERVER, added]), "server": with_key}),
    );
    let r = ex(&mut user, "plugin.directory.updates", json!({}));
    assert_eq!((r["updates"][0]["version"].as_str(), r["updates"][0]["permissionsChanged"].as_bool()), (Some("1.1.0"), Some(true)), "{r}");
    assert_eq!(r["updates"][0]["teamLibraries"][2], json!({"server": "ws://127.0.0.1:7880/", "file": "icons"}));
    let update = figcraft_engine::plugin_directory::pending_updates(&user).next().unwrap().entry.clone();
    assert!(figcraft_engine::plugin_directory::team_libraries_change(&user.prefs.plugins[0].manifest, &update));
    let e = user.execute("plugin.directory.install", &json!({"id": TEAM, "version": "1.1.0", "server": plain, "confirm": true})).unwrap_err();
    assert!(e.to_string().contains("`teamLibraries`"), "the new library needs approving: {e}");
    let e = user
        .execute("plugin.directory.install", &json!({"id": TEAM, "version": "1.1.0", "server": plain, "confirm": true, "samePermissions": true}))
        .unwrap_err();
    assert!(e.to_string().contains("other permissions"), "{e}");
    let e = user
        .execute(
            "plugin.directory.install",
            &json!({"id": TEAM, "version": "1.1.0", "server": plain, "confirm": true, "teamLibraries": kit_libraries()}),
        )
        .unwrap_err();
    assert!(e.to_string().contains("other team libraries"), "the libraries approved before aren't enough: {e}");
    assert_eq!(user.prefs.plugins[0].manifest.version, "1.0.1");
    let r = ex(
        &mut user,
        "plugin.directory.install",
        json!({"id": TEAM, "version": "1.1.0", "server": plain, "confirm": true, "teamLibraries": update.team_libraries}),
    );
    assert_eq!(r["teamLibraries"].as_array().map(Vec::len), Some(3));
    assert_eq!(user.prefs.plugins[0].manifest.version, "1.1.0");
    server.stop();
}

#[test]
fn a_plugin_that_reads_the_web_is_kept_and_listed_with_its_hosts() {
    let dir = TempDir::new("plugins-web-store");
    let mut store = Store::open(dir.path(), cfg(dir.path(), |_| {})).unwrap();
    let d = store.directory();
    let e = d.publish(&web_bundle(WEB, "1.0.0", &["API.example.org", "cdn.example.org"])).unwrap();
    assert_eq!(e.hosts, ["api.example.org", "cdn.example.org"], "as the checked manifest has them");
    assert_eq!(d.publish(&bundle(ID, "1.0.0")).unwrap().hosts, Vec::<String>::new());
    let listed = d.list("");
    assert_eq!(listed.iter().find(|e| e.id == WEB).unwrap().hosts, ["api.example.org", "cdn.example.org"]);
    assert_eq!(d.fetch(WEB, None).unwrap().0.hosts, ["api.example.org", "cdn.example.org"]);
    // Publishing it the newer way does the same.
    assert!(matches!(d.handle(true, PluginReq::PublishWithHosts { bundle: web_bundle(WEB, "1.1.0", &["api.example.org"]) }),
        PluginReply::Published(e) if e.hosts == ["api.example.org"]));
    assert!(matches!(d.handle(false, PluginReq::PublishWithHosts { bundle: web_bundle(WEB, "1.2.0", &["api.example.org"]) }),
        PluginReply::Failed { reason } if reason.contains("key")));
    drop(store);
    // Kept across a restart.
    let mut store = Store::open(dir.path(), cfg(dir.path(), |_| {})).unwrap();
    assert_eq!(store.directory().fetch(WEB, None).unwrap().0.hosts, ["api.example.org"]);
}

#[test]
fn publish_browse_install_and_update_a_plugin_that_reads_the_web_over_the_network() {
    let dir = TempDir::new("plugins-web-net");
    let mut server = crate::start(&config(dir.path())).unwrap();
    let addr = server.addr();
    let with_key = format!("ws://{addr}/?key={}", key(dir.path()));
    let plain = format!("ws://{addr}/");
    let mut publisher = session("Ada");
    let r =
        ex(&mut publisher, "plugin.directory.publish", json!({"path": web_folder(dir.path(), "1.0.0", &["api.example.org"]), "server": with_key}));
    assert_eq!(r["published"]["hosts"], json!(["api.example.org"]));
    // Browsing shows the hosts; installing needs them approved.
    let mut user = session("Bo");
    let listed = ex(&mut user, "plugin.directory.list", json!({"server": plain}));
    let p = &listed["plugins"][0];
    assert_eq!((p["id"].as_str(), p["hosts"].clone()), (Some(WEB), json!(["api.example.org"])));
    assert!(user.execute("plugin.directory.install", &json!({"id": WEB})).is_err());
    let e = user.execute("plugin.directory.install", &json!({"id": WEB, "confirm": true})).unwrap_err();
    assert!(e.to_string().contains("`hosts`"), "the hosts need approving too: {e}");
    let e = user.execute("plugin.directory.install", &json!({"id": WEB, "confirm": true, "hosts": ["other.example.org"]})).unwrap_err();
    assert!(e.to_string().contains("other hosts"), "{e}");
    let r = ex(&mut user, "plugin.directory.install", json!({"id": WEB, "confirm": true, "sha256": p["sha256"], "hosts": p["hosts"]}));
    assert_eq!(r["permissions"]["network"]["allowedDomains"], json!(["api.example.org"]));
    // An update with the same hosts goes in without asking again.
    ex(&mut publisher, "plugin.directory.publish", json!({"path": web_folder(dir.path(), "1.0.1", &["api.example.org"]), "server": with_key}));
    let r = ex(&mut user, "plugin.directory.updates", json!({}));
    assert_eq!((r["updates"][0]["version"].as_str(), r["updates"][0]["permissionsChanged"].as_bool()), (Some("1.0.1"), Some(false)), "{r}");
    ex(&mut user, "plugin.directory.install", json!({"id": WEB, "version": "1.0.1", "server": plain, "confirm": true, "samePermissions": true}));
    // An update with a new host asks again before it installs.
    ex(
        &mut publisher,
        "plugin.directory.publish",
        json!({"path": web_folder(dir.path(), "1.1.0", &["api.example.org", "cdn.example.org"]), "server": with_key}),
    );
    let r = ex(&mut user, "plugin.directory.updates", json!({}));
    assert_eq!((r["updates"][0]["version"].as_str(), r["updates"][0]["permissionsChanged"].as_bool()), (Some("1.1.0"), Some(true)), "{r}");
    assert_eq!(r["updates"][0]["hosts"], json!(["api.example.org", "cdn.example.org"]));
    let e = user.execute("plugin.directory.install", &json!({"id": WEB, "version": "1.1.0", "server": plain, "confirm": true})).unwrap_err();
    assert!(e.to_string().contains("`hosts`"), "the new host needs approving: {e}");
    let e = user
        .execute("plugin.directory.install", &json!({"id": WEB, "version": "1.1.0", "server": plain, "confirm": true, "samePermissions": true}))
        .unwrap_err();
    assert!(e.to_string().contains("other permissions"), "{e}");
    assert_eq!(user.prefs.plugins[0].manifest.version, "1.0.1");
    let hosts = figcraft_engine::plugin_directory::pending_updates(&user).next().unwrap().entry.hosts.clone();
    assert_eq!(hosts, ["api.example.org", "cdn.example.org"]);
    let r = ex(&mut user, "plugin.directory.install", json!({"id": WEB, "version": "1.1.0", "server": plain, "confirm": true, "hosts": hosts}));
    assert_eq!(r["permissions"]["network"]["allowedDomains"], json!(["api.example.org", "cdn.example.org"]));
    server.stop();
}

/// The directory's next answer on a raw connection.
fn answer(raw: &mut Raw) -> PluginReply {
    match raw.next() {
        ServerMsg::Plugins(r) => *r,
        other => panic!("not a directory answer: {other:?}"),
    }
}

/// Opening a directory connection without the key, as a client announcing `client_version`.
fn open(client_version: &str) -> ClientMsg {
    ClientMsg::OpenPlugins(OpenPlugins { protocol: PROTOCOL, key: String::new(), client_version: client_version.into() })
}

/// A raw connection to the directory at `addr` as a client announcing `client_version`, its
/// opening answer, and the answer to listing every plugin.
fn browse_raw(addr: std::net::SocketAddr, client_version: &str) -> (Raw, PluginReply, PluginReply) {
    let mut raw = Raw::connect(addr);
    raw.send(&open(client_version));
    let ready = answer(&mut raw);
    raw.send(&ClientMsg::Plugins(PluginReq::List { query: String::new() }));
    let listed = answer(&mut raw);
    (raw, ready, listed)
}

#[test]
fn hosts_go_only_to_clients_that_read_them() {
    let dir = TempDir::new("plugins-web-raw");
    Store::open(dir.path(), config(dir.path()).store()).unwrap().directory().publish(&web_bundle(WEB, "1.0.0", &["api.example.org"])).unwrap();
    let mut server = crate::start(&config(dir.path())).unwrap();
    let addr = server.addr();
    // An older client: the older answers, whose entries carry no hosts.
    let (mut raw, ready, listed) = browse_raw(addr, "0.19.0");
    assert_eq!(ready, PluginReply::Ready { publisher: false });
    assert!(matches!(listed, PluginReply::List(l) if l.len() == 1 && l[0].hosts.is_empty()));
    raw.send(&ClientMsg::Plugins(PluginReq::Fetch { id: WEB.into(), version: None }));
    assert!(matches!(answer(&mut raw), PluginReply::Bundle { entry, .. } if entry.hosts.is_empty()));
    // A client that reads them.
    let (mut raw, ready, listed) = browse_raw(addr, &format!("0.20.0 {PLUGIN_HOSTS}"));
    assert_eq!(ready, PluginReply::ReadyWithHosts { publisher: false });
    assert!(matches!(listed, PluginReply::ListWithHosts(l) if l[0].hosts == ["api.example.org"]));
    raw.send(&ClientMsg::Plugins(PluginReq::Fetch { id: WEB.into(), version: None }));
    assert!(matches!(answer(&mut raw), PluginReply::BundleWithHosts { entry, .. } if entry.hosts == ["api.example.org"]));
    server.stop();
}

#[test]
fn team_libraries_go_only_to_clients_that_read_them() {
    let dir = TempDir::new("plugins-team-raw");
    Store::open(dir.path(), config(dir.path()).store()).unwrap().directory().publish(&team_bundle("1.0.0", &[KIT_LINK])).unwrap();
    let mut server = crate::start(&config(dir.path())).unwrap();
    let addr = server.addr();
    // A client that reads hosts only: the entries carry no team libraries (and it refuses the plugin).
    let (_, ready, listed) = browse_raw(addr, &format!("0.20.0 {PLUGIN_HOSTS}"));
    assert_eq!(ready, PluginReply::ReadyWithHosts { publisher: false });
    assert!(matches!(listed, PluginReply::ListWithHosts(l) if l.len() == 1 && l[0].team_libraries.is_empty()));
    // A client that reads them.
    let (mut raw, ready, listed) = browse_raw(addr, &format!("0.21.0 {PLUGIN_HOSTS} {PLUGIN_TEAM_LIBRARIES}"));
    assert_eq!(ready, PluginReply::ReadyWithTeamLibraries { publisher: false });
    assert!(matches!(listed, PluginReply::ListWithTeamLibraries(l) if l[0].team_libraries[0].file.as_deref() == Some("f1")));
    raw.send(&ClientMsg::Plugins(PluginReq::Fetch { id: TEAM.into(), version: None }));
    assert!(matches!(answer(&mut raw), PluginReply::BundleWithTeamLibraries { entry, .. } if entry.team_libraries.len() == 1));
    server.stop();
}

#[test]
fn the_raw_protocol_refuses_wrong_keys_and_stray_messages() {
    let dir = TempDir::new("plugins-raw");
    let mut server = crate::start(&config(dir.path())).unwrap();
    let addr = server.addr();
    let open = |key: &str| ClientMsg::OpenPlugins(OpenPlugins { protocol: PROTOCOL, key: key.into(), client_version: String::new() });
    let answer = |raw: &mut Raw| match raw.next() {
        ServerMsg::Plugins(r) => *r,
        other => panic!("not a directory answer: {other:?}"),
    };
    let mut raw = Raw::connect(addr);
    raw.send(&open("not the key"));
    assert!(matches!(raw.next(), ServerMsg::Refused { reason } if reason.contains("wrong server key")));
    let mut raw = Raw::connect(addr);
    raw.send(&ClientMsg::OpenPlugins(OpenPlugins { protocol: PROTOCOL + 1, key: String::new(), client_version: String::new() }));
    assert!(matches!(raw.next(), ServerMsg::Refused { reason } if reason.contains("protocol")));
    let mut raw = Raw::connect(addr);
    raw.send(&open(""));
    assert_eq!(answer(&mut raw), PluginReply::Ready { publisher: false });
    raw.send(&ClientMsg::Plugins(PluginReq::Publish { bundle: bundle(ID, "1.0.0") }));
    assert!(matches!(answer(&mut raw), PluginReply::Failed { reason } if reason.contains("key")));
    raw.send(&ClientMsg::Plugins(PluginReq::Fetch { id: "../../server.key".into(), version: Some("..".into()) }));
    assert!(matches!(answer(&mut raw), PluginReply::Failed { .. }));
    raw.send(&ClientMsg::Ping);
    assert_eq!(raw.next(), ServerMsg::Pong);
    raw.send(&ClientMsg::Admin(figcraft_collab::message::Admin::Files));
    assert!(matches!(raw.next(), ServerMsg::Refused { reason } if reason.contains("plugin directory")));
    let mut raw = Raw::connect(addr);
    raw.send(&open(&key(dir.path())));
    assert_eq!(answer(&mut raw), PluginReply::Ready { publisher: true });
    raw.send(&ClientMsg::Plugins(PluginReq::Publish { bundle: bundle(ID, "1.0.0") }));
    assert!(matches!(answer(&mut raw), PluginReply::Published(e) if e.id == ID));
    server.stop();
}

#[test]
fn the_command_line_lists_and_moderates() {
    let dir = TempDir::new("plugins-cli");
    let run = |command: Command| cli::run(&Cli { config: config(dir.path()), command });
    assert!(run(Command::Plugins).unwrap().contains("No plugins yet"));
    Store::open(dir.path(), config(dir.path()).store()).unwrap().directory().publish(&bundle(ID, "1.0.0")).unwrap();
    let table = run(Command::Plugins).unwrap();
    assert!(table.contains(ID) && table.contains("Ada Example") && table.contains("write"), "{table}");
    assert!(table.contains("INSTALLS") && table.contains("write   0 "), "{table}");
    // Through the running server too.
    let mut server = crate::start(&config(dir.path())).unwrap();
    assert!(run(Command::Plugins).unwrap().contains(ID));
    assert!(run(Command::RemovePlugin { id: ID.into(), version: Some("2.0.0".into()) }).is_err());
    assert!(run(Command::RemovePlugin { id: ID.into(), version: None }).unwrap().contains("Unpublished"));
    server.stop();
    assert!(run(Command::Plugins).unwrap().contains("No plugins yet"));
    let parsed = cli::parse(&["plugins".to_string(), "remove".into(), ID.into(), "--version".into(), "1.0.0".into()]).unwrap();
    assert_eq!(parsed.command, Command::RemovePlugin { id: ID.into(), version: Some("1.0.0".into()) });
    assert_eq!(cli::parse(&["--version".to_string()]).unwrap().command, Command::Version);
}

#[test]
fn installs_count_once_a_day_per_address_and_are_kept() {
    let dir = TempDir::new("plugins-installs");
    let mut store = Store::open(dir.path(), cfg(dir.path(), |_| {})).unwrap();
    let d = store.directory();
    assert_eq!(d.publish(&bundle(ID, "1.0.0")).unwrap().installs, Some(0));
    let (a, b): (IpAddr, IpAddr) = ("203.0.113.1".parse().unwrap(), "198.51.100.7".parse().unwrap());
    const TODAY: u64 = 20_000;
    // Two clients: two installs; the same address again that day: none. What the count will be
    // once a download completes is known before it does.
    assert_eq!(d.installs_after(a, ID, TODAY), Some(1));
    assert_eq!(d.installs_after(a, "org.example.nope", TODAY), None);
    assert_eq!(d.count_install(a, ID, TODAY), Some(1));
    assert_eq!(d.installs_after(a, ID, TODAY), Some(1), "a repeat download won't count");
    assert_eq!(d.count_install(b, ID, TODAY), Some(2));
    assert_eq!(d.count_install(a, ID, TODAY), Some(2), "a repeat download the same day doesn't count");
    // An IPv6 subscriber's block is one address.
    assert_eq!(d.count_install("2001:db8:1:2::5".parse().unwrap(), ID, TODAY), Some(3));
    assert_eq!(d.count_install("2001:db8:1:2::6".parse().unwrap(), ID, TODAY), Some(3));
    // The next day it counts again; unknown plugins count nothing.
    assert_eq!(d.count_install(a, ID, TODAY + 1), Some(4));
    assert_eq!(d.count_install(a, "org.example.nope", TODAY + 1), None);
    // Listings and fetches carry the plugin's count; a new version carries it on, and every
    // version's downloads add to it.
    assert_eq!(d.list("")[0].installs, Some(4));
    assert_eq!(d.publish(&bundle(ID, "1.1.0")).unwrap().installs, Some(4));
    assert_eq!(d.count_install(b, ID, TODAY + 1), Some(5));
    assert_eq!(d.fetch(ID, Some("1.0.0")).unwrap().0.installs, Some(5));
    assert_eq!(d.list("")[0].installs, Some(5));
    assert_eq!(d.unpublish(ID, Some("1.1.0")).unwrap(), ["1.1.0"]);
    assert_eq!(d.list("")[0].installs, Some(5), "unpublishing a version keeps the plugin's count");
}

#[test]
fn install_counts_and_who_counted_today_outlast_a_restart() {
    let dir = TempDir::new("plugins-installs-restart");
    let mut store = Store::open(dir.path(), cfg(dir.path(), |_| {})).unwrap();
    let d = store.directory();
    d.publish(&bundle(ID, "1.0.0")).unwrap();
    let (a, b): (IpAddr, IpAddr) = ("203.0.113.1".parse().unwrap(), "198.51.100.7".parse().unwrap());
    const TODAY: u64 = 20_000;
    assert_eq!(d.count_install(a, ID, TODAY), Some(1));
    assert_eq!(d.count_install(b, ID, TODAY), Some(2));
    drop(store);
    // Kept across a restart, and so is who counted today: a repeat download after it still
    // doesn't count, while a new address and the next day do.
    let counted = std::fs::read(dir.path().join(PLUGINS).join(COUNTED)).unwrap();
    assert!(!counted.windows(11).any(|w| w == b"203.0.113.1"), "no address is written down");
    let mut store = Store::open(dir.path(), cfg(dir.path(), |_| {})).unwrap();
    assert_eq!(store.directory().list("")[0].installs, Some(2));
    assert_eq!(store.directory().count_install(a, ID, TODAY), Some(2), "a restart doesn't make it count again");
    assert_eq!(store.directory().count_install(b, ID, TODAY), Some(2));
    assert_eq!(store.directory().count_install("192.0.2.9".parse().unwrap(), ID, TODAY), Some(3));
    drop(store);
    let mut store = Store::open(dir.path(), cfg(dir.path(), |_| {})).unwrap();
    assert_eq!(store.directory().count_install(a, ID, TODAY + 1), Some(4), "the next day starts over");
    assert_eq!(store.directory().count_install(a, ID, TODAY + 1), Some(4));
    drop(store);
    // A damaged list of who counted today forgets them, nothing else.
    std::fs::write(dir.path().join(PLUGINS).join(COUNTED), b"junk").unwrap();
    let mut store = Store::open(dir.path(), cfg(dir.path(), |_| {})).unwrap();
    assert!(store.problems().is_empty(), "{:?}", store.problems());
    assert_eq!(store.directory().count_install(a, ID, TODAY + 1), Some(5));
    drop(store);
    // An index from before the counts reads as none yet.
    let index = dir.path().join(PLUGINS).join(INDEX);
    let mut old: serde_json::Value = serde_json::from_slice(&std::fs::read(&index).unwrap()).unwrap();
    for e in old.as_array_mut().unwrap() {
        e.as_object_mut().unwrap().remove("installs");
    }
    std::fs::write(&index, serde_json::to_vec(&old).unwrap()).unwrap();
    let mut store = Store::open(dir.path(), cfg(dir.path(), |_| {})).unwrap();
    assert!(store.problems().is_empty(), "{:?}", store.problems());
    assert_eq!(store.directory().list("")[0].installs, Some(0));
    assert_eq!(store.directory().count_install(a, ID, TODAY + 2), Some(1));
}

/// The first plugin's count in a counted listing.
fn listed_installs(raw: &mut Raw) -> Option<u64> {
    raw.send(&ClientMsg::Plugins(PluginReq::List { query: String::new() }));
    let ServerMsg::Plugins(reply) = raw.next() else { panic!("not a directory answer") };
    let PluginReply::ListWithInstalls(l) = *reply else { panic!("not a counted listing") };
    l.first().map(|(_, _, n)| *n)
}

/// Only a download the client says has arrived in full counts: not one it hangs up on, not one it
/// claims without having been sent it, and each one once.
#[test]
fn only_downloads_that_arrive_in_full_count() {
    let dir = TempDir::new("plugins-installs-cut");
    Store::open(dir.path(), config(dir.path()).store()).unwrap().directory().publish(&bundle(ID, "1.0.0")).unwrap();
    let mut server = crate::start(&config(dir.path())).unwrap();
    let addr = server.addr();
    let open = open(&client_version());
    let received = || ClientMsg::Plugins(PluginReq::Received { id: ID.into() });
    let fetch = || ClientMsg::Plugins(PluginReq::Fetch { id: ID.into(), version: None });
    let noted = |raw: &mut Raw| assert_eq!(raw.next(), ServerMsg::Plugins(Box::new(PluginReply::Noted { installs: None })));
    // Cut off: the client goes without saying it has the bundle.
    let mut raw = Raw::connect(addr);
    raw.send(&open);
    raw.next();
    raw.send(&fetch());
    drop(raw);
    // Claimed without a bundle sent, or for another plugin than the one sent: nothing.
    let mut raw = Raw::connect(addr);
    raw.send(&open);
    raw.next();
    raw.send(&received());
    noted(&mut raw);
    raw.send(&fetch());
    assert!(matches!(raw.next(), ServerMsg::Plugins(r) if matches!(*r, PluginReply::BundleWithInstalls { .. })));
    raw.send(&ClientMsg::Plugins(PluginReq::Received { id: "org.example.other".into() }));
    noted(&mut raw);
    assert_eq!(listed_installs(&mut raw), Some(0), "neither a cut-off download nor a false claim counts");
    // Arrived in full (and written out): it counts, once, and the answer gives the count.
    raw.send(&fetch());
    raw.next();
    raw.send(&received());
    assert_eq!(raw.next(), ServerMsg::Plugins(Box::new(PluginReply::Noted { installs: Some(1) })));
    raw.send(&received());
    noted(&mut raw);
    assert_eq!(listed_installs(&mut raw), Some(1));
    server.stop();
}

/// The listing's count once it is `want`, asked for up to thirty seconds (a download from an app
/// that doesn't confirm it counts when the server's writer has sent it, a moment after the answer:
/// a moment that can grow long on a loaded or instrumented test run).
fn listed_installs_by(raw: &mut Raw, want: Option<u64>) -> Option<u64> {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let n = listed_installs(raw);
        if n == want || std::time::Instant::now() > until {
            return n;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// An app from before the counts can't say it has a bundle: its download counts once the server
/// has written it all out, its answers stay as it reads them.
#[test]
fn downloads_by_older_apps_count_once_written() {
    let dir = TempDir::new("plugins-installs-legacy");
    Store::open(dir.path(), config(dir.path()).store()).unwrap().directory().publish(&bundle(ID, "1.0.0")).unwrap();
    let mut server = crate::start(&config(dir.path())).unwrap();
    let addr = server.addr();
    let mut old = Raw::connect(addr);
    old.send(&open("0.19.0"));
    old.next();
    old.send(&ClientMsg::Plugins(PluginReq::Fetch { id: ID.into(), version: None }));
    assert!(matches!(old.next(), ServerMsg::Plugins(r) if matches!(&*r, PluginReply::Bundle { entry, .. } if entry.installs.is_none())));
    let mut new = Raw::connect(addr);
    new.send(&open(&client_version()));
    new.next();
    assert_eq!(listed_installs_by(&mut new, Some(1)), Some(1), "an older app's completed download counts");
    // The same address again that day, through an app that reads hosts only: not again.
    let mut hosts_only = Raw::connect(addr);
    hosts_only.send(&open(&format!("0.20.0 {PLUGIN_HOSTS}")));
    hosts_only.next();
    hosts_only.send(&ClientMsg::Plugins(PluginReq::Fetch { id: ID.into(), version: None }));
    hosts_only.next();
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(listed_installs(&mut new), Some(1));
    server.stop();
}

#[test]
fn downloads_count_as_installs_and_only_newer_clients_see_the_counts() {
    let dir = TempDir::new("plugins-installs-raw");
    Store::open(dir.path(), config(dir.path()).store()).unwrap().directory().publish(&bundle(ID, "1.0.0")).unwrap();
    let mut server = crate::start(&config(dir.path())).unwrap();
    let addr = server.addr();
    let answer = |raw: &mut Raw| match raw.next() {
        ServerMsg::Plugins(r) => *r,
        other => panic!("not a directory answer: {other:?}"),
    };
    let mut raw = Raw::connect(addr);
    raw.send(&open(&client_version()));
    assert_eq!(answer(&mut raw), PluginReply::ReadyWithRatings { publisher: false });
    raw.send(&ClientMsg::Plugins(PluginReq::List { query: String::new() }));
    assert!(matches!(answer(&mut raw), PluginReply::ListWithInstalls(l) if l[0].2 == 0));
    // The download counts once the client says it arrived, and the entry sent with it says what
    // the count is then; a second one the same day doesn't.
    for _ in 0..2 {
        raw.send(&ClientMsg::Plugins(PluginReq::Fetch { id: ID.into(), version: None }));
        assert!(matches!(answer(&mut raw), PluginReply::BundleWithInstalls { installs: 1, .. }));
        raw.send(&ClientMsg::Plugins(PluginReq::Received { id: ID.into() }));
        assert_eq!(answer(&mut raw), PluginReply::Noted { installs: Some(1) });
        assert_eq!(listed_installs(&mut raw), Some(1));
    }
    // Clients from before the counts get the answers they read, without them (their downloads
    // from this address don't count again today).
    for version in [format!("0.20.0 {PLUGIN_HOSTS}"), "0.19.0".to_string()] {
        let mut raw = Raw::connect(addr);
        raw.send(&open(&version));
        answer(&mut raw);
        raw.send(&ClientMsg::Plugins(PluginReq::List { query: String::new() }));
        assert!(matches!(answer(&mut raw), PluginReply::ListWithHosts(l) | PluginReply::List(l) if l[0].installs.is_none()), "{version}");
        raw.send(&ClientMsg::Plugins(PluginReq::Fetch { id: ID.into(), version: None }));
        assert!(
            matches!(answer(&mut raw), PluginReply::BundleWithHosts { entry, .. } | PluginReply::Bundle { entry, .. } if entry.installs.is_none())
        );
    }
    server.stop();
    let mut store = Store::open(dir.path(), config(dir.path()).store()).unwrap();
    assert_eq!(store.directory().list("")[0].installs, Some(1), "every download came from one address");
}

const RATER_A: &str = "0123456789abcdef0123456789abcdef";
const RATER_B: &str = "fedcba9876543210fedcba9876543210";

fn rated(count: u64, stars: u64) -> Option<PluginRating> {
    Some(PluginRating { count, stars })
}

#[test]
fn ratings_replace_average_refuse_and_survive_a_restart() {
    let dir = TempDir::new("plugins-ratings");
    {
        let mut store = Store::open(dir.path(), cfg(dir.path(), |_| {})).unwrap();
        let d = store.directory();
        d.publish(&bundle(ID, "1.0.0")).unwrap();
        assert_eq!(d.list("")[0].rating, rated(0, 0), "listed unrated");
        assert_eq!(d.rate(ID, RATER_A, 5).unwrap(), PluginRating { count: 1, stars: 5 });
        assert_eq!(d.rate(ID, RATER_B, 2).unwrap(), PluginRating { count: 2, stars: 7 });
        // A later rating from the same rater replaces its earlier one.
        let r = d.rate(ID, RATER_A, 3).unwrap();
        assert_eq!((r, r.average()), (PluginRating { count: 2, stars: 5 }, Some(2.5)));
        assert_eq!(d.list("")[0].rating, rated(2, 5));
        // Refused, with a reason, and nothing changes.
        for stars in [0, 6, 255] {
            assert!(d.rate(ID, RATER_A, stars).unwrap_err().contains("1 to 5"), "{stars}");
        }
        assert!(d.rate("org.example.nope", RATER_A, 4).unwrap_err().contains("no such plugin"));
        for rater in ["short", "not/a/rater/id/at/all/really", ""] {
            assert!(d.rate(ID, rater, 4).is_err(), "{rater:?}");
        }
        assert_eq!(d.rating_of(ID), PluginRating { count: 2, stars: 5 });
        // Over the protocol the listing carries them beside each entry.
        let PluginReply::ListWithInstalls(list) = d.handle(false, PluginReq::List { query: String::new() }) else { panic!("not a rated listing") };
        assert_eq!(list[0].1, PluginRating { count: 2, stars: 5 });
        let refused = d.handle(false, PluginReq::Rate { id: ID.into(), rater: RATER_A.into(), stars: 9 });
        assert!(matches!(refused, PluginReply::Failed { reason } if reason.contains("1 to 5")));
    }
    // Kept across a restart, without the rater ids themselves.
    let kept = std::fs::read_to_string(dir.path().join(PLUGINS).join(RATINGS)).unwrap();
    assert!(!kept.contains(RATER_A) && !kept.contains(RATER_B), "{kept}");
    let mut store = Store::open(dir.path(), cfg(dir.path(), |_| {})).unwrap();
    let d = store.directory();
    assert_eq!(d.rating_of(ID), PluginRating { count: 2, stars: 5 });
    // Unpublishing one version keeps them; the last one forgets them.
    d.publish(&bundle(ID, "1.1.0")).unwrap();
    d.unpublish(ID, Some("1.0.0")).unwrap();
    assert_eq!(d.rating_of(ID).count, 2);
    d.unpublish(ID, None).unwrap();
    d.publish(&bundle(ID, "2.0.0")).unwrap();
    assert_eq!(d.rating_of(ID), PluginRating::default(), "published again, it starts unrated");
}

#[test]
fn the_operator_clears_a_plugins_ratings() {
    let dir = TempDir::new("plugins-ratings-clear");
    let run = |command: Command| cli::run(&Cli { config: config(dir.path()), command });
    {
        let mut store = Store::open(dir.path(), config(dir.path()).store()).unwrap();
        let d = store.directory();
        d.publish(&bundle(ID, "1.0.0")).unwrap();
        d.publish(&bundle("org.example.other", "1.0.0")).unwrap();
        d.rate(ID, RATER_A, 1).unwrap();
        d.rate(ID, RATER_B, 2).unwrap();
        d.rate("org.example.other", RATER_A, 5).unwrap();
        // Only with the key.
        let refused = d.handle(false, PluginReq::ClearRatings { id: ID.into() });
        assert!(matches!(refused, PluginReply::Failed { reason } if reason.contains("key")));
    }
    let table = run(Command::Plugins).unwrap();
    assert!(table.contains("RATING") && table.contains("1.5 (2)") && table.contains("5.0 (1)"), "{table}");
    assert_eq!(run(Command::ClearRatings { id: ID.into() }).unwrap(), format!("Cleared 2 ratings of {ID}.\n"));
    assert!(run(Command::ClearRatings { id: "org.example.nope".into() }).unwrap_err().contains("no such plugin"));
    // Through the running server too.
    let mut server = crate::start(&config(dir.path())).unwrap();
    assert_eq!(run(Command::ClearRatings { id: ID.into() }).unwrap(), format!("Cleared 0 ratings of {ID}.\n"));
    assert_eq!(run(Command::ClearRatings { id: "org.example.other".into() }).unwrap(), "Cleared 1 rating of org.example.other.\n");
    server.stop();
    let mut store = Store::open(dir.path(), config(dir.path()).store()).unwrap();
    assert_eq!(
        (store.directory().rating_of(ID), store.directory().rating_of("org.example.other")),
        (PluginRating::default(), PluginRating::default())
    );
    let parsed = cli::parse(&["plugins".to_string(), "clear-ratings".into(), ID.into()]).unwrap();
    assert_eq!(parsed.command, Command::ClearRatings { id: ID.into() });
}

#[test]
fn rating_requests_count_in_the_address_budget() {
    let dir = TempDir::new("plugins-ratings-budget");
    let mut store = Store::open(dir.path(), config(dir.path()).store()).unwrap();
    store.directory().publish(&bundle(ID, "1.0.0")).unwrap();
    store.frozen = Some(std::time::Instant::now());
    let rate =
        |store: &mut Store, from: &str| Backend::plugins(store, ip(from), false, PluginReq::Rate { id: ID.into(), rater: RATER_A.into(), stars: 4 });
    let done = (0..100).filter(|_| matches!(rate(&mut store, "198.51.100.7"), PluginReply::Rated(_))).count();
    assert_eq!(done, ADMIN_PER_MINUTE as usize, "a minute's worth, then wait");
    assert_eq!(rate(&mut store, "198.51.100.7"), PluginReply::Failed { reason: BUSY_ADMIN.into() });
    // Browsing costs nothing, and another address has its own budget.
    assert!(matches!(
        Backend::plugins(&mut store, ip("198.51.100.7"), false, PluginReq::List { query: String::new() }),
        PluginReply::ListWithInstalls(_)
    ));
    assert!(matches!(rate(&mut store, "198.51.100.8"), PluginReply::Rated(PluginRating { count: 1, stars: 4 })));
}

#[test]
fn ratings_go_only_to_clients_that_read_them() {
    let dir = TempDir::new("plugins-ratings-raw");
    {
        let mut store = Store::open(dir.path(), config(dir.path()).store()).unwrap();
        store.directory().publish(&bundle(ID, "1.0.0")).unwrap();
        store.directory().rate(ID, RATER_A, 4).unwrap();
    }
    let mut server = crate::start(&config(dir.path())).unwrap();
    let addr = server.addr();
    let answer = |raw: &mut Raw| match raw.next() {
        ServerMsg::Plugins(r) => *r,
        other => panic!("not a directory answer: {other:?}"),
    };
    let open =
        |client_version: &str| ClientMsg::OpenPlugins(OpenPlugins { protocol: PROTOCOL, key: String::new(), client_version: client_version.into() });
    // A client from before ratings: its answers as before.
    let mut raw = Raw::connect(addr);
    raw.send(&open(&format!("0.20.0 {PLUGIN_HOSTS}")));
    assert_eq!(answer(&mut raw), PluginReply::ReadyWithHosts { publisher: false });
    raw.send(&ClientMsg::Plugins(PluginReq::List { query: String::new() }));
    assert!(matches!(answer(&mut raw), PluginReply::ListWithHosts(l) if l.len() == 1 && l[0].rating.is_none()));
    let mut raw = Raw::connect(addr);
    raw.send(&open(&format!("0.21.0 {PLUGIN_HOSTS} {PLUGIN_TEAM_LIBRARIES}")));
    assert_eq!(answer(&mut raw), PluginReply::ReadyWithTeamLibraries { publisher: false });
    raw.send(&ClientMsg::Plugins(PluginReq::List { query: String::new() }));
    assert!(matches!(answer(&mut raw), PluginReply::ListWithTeamLibraries(l) if l.len() == 1 && l[0].rating.is_none()));
    // One that reads them.
    let mut raw = Raw::connect(addr);
    raw.send(&open(&format!("0.21.0 {PLUGIN_HOSTS} {PLUGIN_TEAM_LIBRARIES} {PLUGIN_RATINGS}")));
    assert_eq!(answer(&mut raw), PluginReply::ReadyWithRatings { publisher: false });
    raw.send(&ClientMsg::Plugins(PluginReq::List { query: String::new() }));
    assert!(matches!(answer(&mut raw), PluginReply::ListWithRatings(l) if l[0].1 == PluginRating { count: 1, stars: 4 }));
    raw.send(&ClientMsg::Plugins(PluginReq::Rate { id: ID.into(), rater: RATER_B.into(), stars: 1 }));
    assert_eq!(answer(&mut raw), PluginReply::Rated(PluginRating { count: 2, stars: 5 }));
    raw.send(&ClientMsg::Plugins(PluginReq::Rate { id: "org.example.nope".into(), rater: RATER_B.into(), stars: 1 }));
    assert!(matches!(answer(&mut raw), PluginReply::Failed { reason } if reason.contains("no such plugin")));
    raw.send(&ClientMsg::Plugins(PluginReq::ClearRatings { id: ID.into() }));
    assert!(matches!(answer(&mut raw), PluginReply::Failed { reason } if reason.contains("key")));
    server.stop();
}

#[test]
fn people_rate_installed_plugins_over_the_network() {
    let dir = TempDir::new("plugins-ratings-net");
    let mut server = crate::start(&config(dir.path())).unwrap();
    let addr = server.addr();
    let plain = format!("ws://{addr}/");
    let mut publisher = session("Ada");
    ex(
        &mut publisher,
        "plugin.directory.publish",
        json!({"path": folder(dir.path(), "1.0.0"), "server": format!("ws://{addr}/?key={}", key(dir.path()))}),
    );
    let (mut bo, mut cy) = (session("Bo"), session("Cy"));
    for user in [&mut bo, &mut cy] {
        let listed = ex(user, "plugin.directory.list", json!({"server": plain}));
        assert_eq!((listed["ratings"].clone(), listed["plugins"][0]["rating"].clone()), (json!(true), json!({"average": null, "count": 0})));
        ex(user, "plugin.directory.install", json!({"id": ID, "confirm": true}));
    }
    let r = ex(&mut bo, "plugin.directory.rate", json!({"plugin": ID, "stars": 5}));
    assert_eq!(r["rating"], json!({"average": 5.0, "count": 1}));
    let r = ex(&mut cy, "plugin.directory.rate", json!({"plugin": ID, "stars": 2}));
    assert_eq!(r["rating"], json!({"average": 3.5, "count": 2}));
    // Bo changes their mind: still two ratings.
    let r = ex(&mut bo, "plugin.directory.rate", json!({"plugin": ID, "stars": 4}));
    assert_eq!(r["rating"], json!({"average": 3.0, "count": 2}));
    let listed = ex(&mut cy, "plugin.directory.list", json!({}));
    assert_eq!(listed["plugins"][0]["rating"], json!({"average": 3.0, "count": 2}));
    let e = cy.execute("plugin.directory.rate", &json!({"plugin": ID, "stars": 0})).unwrap_err().to_string();
    assert!(e.contains("1 to 5"), "{e}");
    server.stop();
}

#[test]
fn index_entry_with_a_bad_hash_is_skipped_without_probing_its_path() {
    let dir = TempDir::new("plugins-bad-sha");
    let mut store = Store::open(dir.path(), cfg(dir.path(), |_| {})).unwrap();
    store.directory().publish(&bundle(ID, "1.0.0")).unwrap();
    drop(store);
    let index = dir.path().join(PLUGINS).join(INDEX);
    let mut all: serde_json::Value = serde_json::from_slice(&std::fs::read(&index).unwrap()).unwrap();
    all[0]["sha256"] = json!("bad\u{0}/hash");
    std::fs::write(&index, serde_json::to_vec(&all).unwrap()).unwrap();
    let (store, warnings) = crate::test_log::capture(|| Store::open(dir.path(), cfg(dir.path(), |_| {})).unwrap());
    assert!(store.problems().iter().any(|p| p.contains(ID) && p.contains("damaged")), "{:?}", store.problems());
    assert!(warnings.iter().all(|w| !w.contains("can't read the size")), "{warnings:?}");
}
