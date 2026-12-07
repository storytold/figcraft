//! Library update notices: when a team library is published again, everyone in a file on the
//! server that enables it hears so over their live session at once, and their app fetches the new
//! version without waiting for its next check. Clients that don't read the notice (older apps) are
//! sent nothing new and keep finding updates by checking.

use figcraft_collab::message::{self, ClientMsg, Hello, PROTOCOL, ServerMsg};
use figcraft_collab_net::Invite;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::test_util::{Raw, TempDir, config, publish, pump, session};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    match s.execute(cmd, &p) {
        Ok(v) => v,
        Err(e) => panic!("{cmd} {p}: {e}"),
    }
}

/// A bare client in the file behind `link`, announcing `client_version`, past its welcome.
fn joined(addr: std::net::SocketAddr, link: &str, client_version: String) -> Raw {
    let inv = Invite::parse(link).unwrap();
    let mut raw = Raw::connect(addr);
    let hello =
        Hello { protocol: PROTOCOL, file: inv.file, token: inv.token, name: "Raw".into(), color: String::new(), client_version, resume: None };
    raw.send(&ClientMsg::Hello(hello));
    assert!(matches!(raw.next(), ServerMsg::Welcome { .. }));
    raw
}

/// What `raw` is told up to the answer to a ping: the library notices among it.
fn notices(raw: &mut Raw) -> Vec<(String, u64)> {
    raw.send(&ClientMsg::Ping);
    let mut out = Vec::new();
    loop {
        match raw.next() {
            ServerMsg::Pong => return out,
            ServerMsg::LibraryPublished { library, version } => out.push((library, version)),
            _ => {}
        }
    }
}

#[test]
fn a_published_library_is_announced_to_the_files_that_enable_it() {
    let dir = TempDir::new("library-notice");
    let server = crate::start(&config(dir.path())).unwrap();
    let addr = server.addr();
    // Ada's design system, on the server with its library.
    let mut a = session("Ada");
    let f = ex(&mut a, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 40, "name": "Button"}));
    let button = ex(&mut a, "component.create", json!({"ids": [f["id"]]}))["id"].clone();
    let lib = publish(&mut a, dir.path(), addr);
    assert_eq!(ex(&mut a, "library.publishToServer", json!({}))["version"], 1);

    // Bo works in a file on the same server that enables it; the server has his edit.
    let mut b = session("Bo");
    ex(&mut b, "frame.create", json!({"x": 0, "y": 0, "width": 10, "height": 10, "name": "Page"}));
    let file = publish(&mut b, dir.path(), addr);
    let lid = ex(&mut b, "library.add", json!({"path": lib.view}))["id"].as_str().unwrap().to_string();
    ex(&mut b, "library.place", json!({"library": lid, "component": "Button", "x": 0, "y": 0}));
    pump(&mut [&mut b], "the library enabled on the server", |s| {
        s[0].live().client().is_some_and(|c| c.pending() == 0 && c.confirmed().document().libraries.enabled.iter().any(|l| l.id == lid))
    });
    let version = |s: &Session| s.libraries.cached(&lib.view).and_then(|l| l.ok()).map(|l| l.manifest.version);
    assert_eq!(version(&b), Some(1));
    // Two more people in Bo's file: one with an app that reads notices, one with an older app.
    let mut reads = joined(addr, &file.edit, message::client_version());
    let mut older = joined(addr, &file.edit, "0.1.0 signals hosting".into());
    // Someone in a file that doesn't enable the library.
    let mut other = session("Cy");
    let elsewhere = publish(&mut other, dir.path(), addr);
    let mut unrelated = joined(addr, &elsewhere.edit, message::client_version());

    // Ada publishes again: Bo's app fetches the new version by itself (nothing here checks for
    // updates the way the Assets panel does now and then).
    ex(&mut a, "node.set", json!({"id": button, "props": {"fill": "#00ff00"}}));
    assert_eq!(ex(&mut a, "library.publishToServer", json!({}))["version"], 2);
    pump(&mut [&mut b], "the new version, fetched on the notice", |s| version(s[0]) == Some(2));
    assert_eq!(ex(&mut b, "library.updates", json!({}))["count"], 1, "the update shows");

    assert_eq!(notices(&mut reads), [(lid, 2)], "the notice names the library as the document does");
    assert!(notices(&mut older).is_empty(), "a client that doesn't read notices gets none");
    assert!(notices(&mut unrelated).is_empty(), "a file that doesn't enable the library hears nothing");
}
