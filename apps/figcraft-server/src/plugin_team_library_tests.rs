//! A plugin enables a team library from a server over loopback (plugin API 11): one whose manifest
//! names the library's link (approved on import) enables it and places a component from it, in
//! one undo step; a library it didn't name, on the same server, is refused and nothing is enabled.

use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::team_tests::ex;
use crate::test_util::{TempDir, config, publish, session};

const ID: &str = "org.test.team-kit";

/// A WAT string literal for `s`.
fn lit(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_graphic() && b != b'"' && b != b'\\' { (b as char).to_string() } else { format!("\\{b:02x}") }).collect()
}

/// A module that makes `calls` in order, failing with the refusal of the first one refused.
fn module(calls: &[(&str, Value)]) -> Vec<u8> {
    let (mut data, mut body, mut at) = (String::new(), String::new(), 0usize);
    for (cmd, params) in calls {
        let p = params.to_string();
        data += &format!("(data (i32.const {at}) \"{}\") (data (i32.const {}) \"{}\")\n", lit(cmd), at + cmd.len(), lit(&p));
        body += &format!(
            "(if (call $call (i32.const {at}) (i32.const {}) (i32.const {}) (i32.const {}))
               (then (call $set_output (i32.const 40000) (call $reply_read (i32.const 40000) (i32.const 20000))) (return (i32.const 1))))\n",
            cmd.len(),
            at + cmd.len(),
            p.len()
        );
        at += cmd.len() + p.len();
    }
    let wat = format!(
        r#"(module
          (import "figcraft" "call" (func $call (param i32 i32 i32 i32) (result i32)))
          (import "figcraft" "reply_read" (func $reply_read (param i32 i32) (result i32)))
          (import "figcraft" "set_output" (func $set_output (param i32 i32)))
          (memory (export "memory") 2)
          {data}
          (func (export "figcraft_run") (param $n i32) (result i32)
            {body}
            (i32.const 0)))"#
    );
    wat::parse_str(&wat).unwrap_or_else(|e| panic!("{e}\n{wat}"))
}

/// Install the team kit from a plugin folder in `dir`: its manifest names `team`, its module makes
/// `calls`. The user approves what the import shows.
fn install(s: &mut Session, dir: &std::path::Path, team: &[&str], calls: &[(&str, Value)]) {
    let folder = dir.join("plugin");
    std::fs::create_dir_all(&folder).unwrap();
    let manifest = json!({"id": ID, "name": "Team kit", "version": "1.0.0", "main": "plugin.wasm", "api": 11,
                          "permissions": {"access": "write", "commands": ["library.place"], "teamLibraries": team}});
    std::fs::write(folder.join("figcraft-plugin.json"), manifest.to_string()).unwrap();
    std::fs::write(folder.join("plugin.wasm"), module(calls)).unwrap();
    let path = folder.to_string_lossy().into_owned();
    let shown = ex(s, "plugin.import", json!({"path": path, "check": true}))["approval"].clone();
    ex(s, "plugin.import", json!({"path": path, "confirm": shown}));
}

/// Ada's file with a component called `name`, kept on the server with its library published there;
/// its view link.
fn library(dir: &std::path::Path, addr: std::net::SocketAddr, name: &str) -> String {
    let mut a = session("Ada");
    let f = ex(&mut a, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 40, "name": name}));
    ex(&mut a, "component.create", json!({"ids": [f["id"]]}));
    let view = publish(&mut a, dir, addr).view;
    ex(&mut a, "library.publishToServer", json!({}));
    view
}

#[test]
fn a_plugin_enables_the_team_library_it_names_and_no_other() {
    let dir = TempDir::new("plugin-team-library");
    let server = crate::start(&config(dir.path())).unwrap();
    let addr = server.addr();
    let buttons = library(dir.path(), addr, "Button");
    let icons = library(dir.path(), addr, "Icon");

    // Named in its manifest: the plugin enables it and places its Button, as one undo step.
    let mut b = session("Bo");
    let lib_id = {
        let mut probe = session("Probe");
        ex(&mut probe, "library.add", json!({"path": buttons}))["id"].as_str().unwrap().to_string()
    };
    install(
        &mut b,
        dir.path(),
        &[&buttons],
        &[("library.add", json!({"path": buttons})), ("library.place", json!({"library": lib_id, "component": "Button", "x": 0, "y": 0}))],
    );
    let out = b.execute("plugin.run", &json!({"id": ID})).unwrap();
    assert!(!out["output"].as_str().unwrap_or_default().contains("could not"), "{out}");
    let enabled: Vec<String> = b.doc().unwrap().libraries.enabled.iter().map(|l| l.id.clone()).collect();
    assert_eq!(enabled, [lib_id]);
    let instances = |s: &Session| s.doc().unwrap().nodes().filter(|n| matches!(n.kind, figcraft_doc::NodeKind::Instance { .. })).count();
    assert_eq!(instances(&b), 1, "the Button was placed");
    ex(&mut b, "edit.undo", json!({}));
    assert!(b.doc().unwrap().libraries.enabled.is_empty() && instances(&b) == 0, "one undo step takes both back");

    // The other library on the same server wasn't named: refused, and nothing is enabled.
    let mut c = session("Cy");
    install(&mut c, &dir.path().join("other"), &[&buttons], &[("library.add", json!({"path": icons}))]);
    let e = c.execute("plugin.run", &json!({"id": ID})).unwrap_err().to_string();
    assert!(e.contains("permissions.teamLibraries"), "{e}");
    assert!(c.doc().unwrap().libraries.enabled.is_empty());
}
