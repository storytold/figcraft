//! A plugin enables a team library (plugin API 11): `library.add` with a share link passes only for
//! a library its manifest's `permissions.teamLibraries` names (or any on a server it names), once
//! the user approved them on import; a session that reaches no server says why, and nothing
//! undeclared is asked of any server. Enabling one from a real server: figcraft-server's
//! `plugin_team_library_tests`.

use std::sync::{Arc, Mutex};

use figcraft_collab::message::{ClientMsg, LibraryReply, LibraryReq};
use serde_json::{Value, json};

use crate::Session;
use crate::live::{Event, HostOptions, LiveLink, Presence, SessionInfo};
use crate::plugins_tests::{OnRefusal, b64, run_err, script};

const ID: &str = "org.test.team";
const SERVER: &str = "127.0.0.1:7878";

fn link(file: &str) -> String {
    format!("figcraft://join?host={SERVER}&file={file}&token=0123456789abcdef")
}

/// A network link that records the team library links it is asked about and reaches none.
struct Link(Arc<Mutex<Vec<String>>>);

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
    fn library(&mut self, link: &str, _: LibraryReq) -> Result<LibraryReply, String> {
        self.0.lock().unwrap().push(link.into());
        Err(format!("{link} can't be reached"))
    }
}

fn manifest(team: &[&str]) -> Value {
    json!({"id": ID, "name": "Team kit", "version": "1.0.0", "main": "plugin.wasm", "api": 11,
           "permissions": {"access": "write", "commands": ["library.place"], "teamLibraries": team}})
}

fn import(s: &mut Session, manifest: &Value, adds: &str, extra: Value) -> crate::Result<Value> {
    let wasm = script(&[("library.add", json!({"path": adds}))], OnRefusal::Fail, "");
    let mut p = json!({"manifest": manifest, "wasm": b64(&wasm)});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("plugin.import", &p)
}

/// A session online through [`Link`], with the team kit installed (approved) adding `adds`.
fn online(team: &[&str], adds: &str) -> (Session, Arc<Mutex<Vec<String>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let mut s = Session::new();
    s.live.install(Box::new(Link(asked.clone())));
    import(&mut s, &manifest(team), adds, json!({"confirm": true})).unwrap();
    (s, asked)
}

#[test]
fn importing_a_plugin_with_team_libraries_needs_approval_again_when_they_change() {
    let mut s = Session::new();
    let m = manifest(&[&link("lib1")]);
    let e = import(&mut s, &m, "", json!({})).unwrap_err().to_string();
    assert!(e.contains("team libraries") && e.contains(SERVER) && e.contains("confirm"), "{e}");
    assert!(!e.contains("0123456789abcdef"), "the token isn't shown: {e}");
    let checked = import(&mut s, &m, "", json!({"check": true})).unwrap();
    assert!(s.prefs.plugins.is_empty(), "neither refusal nor check installs it");
    let shown = checked["approval"].clone();
    assert!(shown["teamLibraries"].is_array(), "{checked}");
    // An update naming another library isn't covered by what was approved.
    let changed = manifest(&[&link("lib1"), SERVER]);
    assert!(import(&mut s, &changed, "", json!({"confirm": shown})).is_err());
    assert!(s.prefs.plugins.is_empty());
    import(&mut s, &m, "", json!({"confirm": shown})).unwrap();
    assert_eq!(s.prefs.plugins.len(), 1);
    // An entry that names no server can't be installed.
    let e = import(&mut s, &manifest(&["https://example.org/lib"]), "", json!({"confirm": true})).unwrap_err().to_string();
    assert!(e.contains("permissions.teamLibraries"), "{e}");
}

#[test]
fn a_plugin_asks_its_server_only_for_the_libraries_it_names() {
    // Declared: the server is asked (it can't be reached here), and the plugin gets a message
    // without the link's token.
    let (mut s, asked) = online(&[&link("lib1")], &link("lib1"));
    let e = run_err(&mut s, ID);
    assert!(e.contains("could not be enabled") && !e.contains("0123456789abcdef"), "{e}");
    assert_eq!(*asked.lock().unwrap(), [link("lib1")]);

    // Another file, another server, a path or a server address alone: refused before anything is asked.
    for adds in [link("lib2"), link("lib1").replace("7878", "7879"), "Kit.figcraft".into(), format!("ws://{SERVER}/")] {
        let (mut s, asked) = online(&[&link("lib1")], &adds);
        let e = run_err(&mut s, ID);
        assert!(e.contains("permissions.teamLibraries") || e.contains("permissions.libraries") || e.contains("share link"), "{adds}: {e}");
        assert!(asked.lock().unwrap().is_empty(), "{adds}");
        assert!(s.doc().unwrap().libraries.enabled.is_empty());
    }

    // A server alone admits any of its files.
    let (mut s, asked) = online(&[SERVER], &link("lib2"));
    assert!(run_err(&mut s, ID).contains("could not be enabled"));
    assert_eq!(asked.lock().unwrap().len(), 1);

    // Without the permission, `library.add` stays closed to plugins.
    let mut s = Session::new();
    let mut m = manifest(&[]);
    m["permissions"].as_object_mut().unwrap().remove("teamLibraries");
    import(&mut s, &m, &link("lib1"), json!({})).unwrap();
    assert!(run_err(&mut s, ID).contains("isn't available to plugins"));
}

#[test]
fn sessions_that_reach_no_server_say_why() {
    // No network link (the CLI, the browser build without a server).
    let mut s = Session::new();
    import(&mut s, &manifest(&[SERVER]), &link("lib1"), json!({"confirm": true})).unwrap();
    assert!(run_err(&mut s, ID).contains(crate::live::NO_TEAM_LIBRARIES));

    // Confined to automation roots.
    let dir = std::env::temp_dir().join(format!("figcraft-plugin-team-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let roots = Arc::new(crate::file_access::Roots::new(&[], &[dir.to_string_lossy().into_owned()]).unwrap());
    let (mut s, asked) = online(&[SERVER], &link("lib1"));
    let e = crate::file_access::confined(Some(&roots), || run_err(&mut s, ID));
    assert!(e.contains(crate::file_access::NETWORK_REFUSED), "{e}");
    assert!(asked.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
