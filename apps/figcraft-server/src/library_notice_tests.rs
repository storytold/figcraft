//! Library update notices: when a team library is published again, everyone in a file on the
//! server that enables it hears so over their live session at once, and their app fetches the new
//! version without waiting for its next check. Clients that don't read the notice (older apps) are
//! sent nothing new and keep finding updates by checking.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use figcraft_collab::message::{self, ClientMsg, Detached, Hello, LibraryReq, PROTOCOL, ServerMsg};
use figcraft_collab_net::{Invite, NetLink};
use figcraft_engine::Session;
use figcraft_engine::live::{LiveLink, Published};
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

/// Ada's design system on the server at `addr`, with its library at version 1: her session, its
/// Button component's id and the file's links.
fn design_system(dir: &std::path::Path, addr: std::net::SocketAddr) -> (Session, Value, Published) {
    let mut a = session("Ada");
    let f = ex(&mut a, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 40, "name": "Button"}));
    let button = ex(&mut a, "component.create", json!({"ids": [f["id"]]}))["id"].clone();
    let lib = publish(&mut a, dir, addr);
    assert_eq!(ex(&mut a, "library.publishToServer", json!({}))["version"], 1);
    (a, button, lib)
}

/// The version of the team library behind `link` that `s` has fetched.
fn version(s: &Session, link: &str) -> Option<u64> {
    s.libraries.cached(link).and_then(|l| l.ok()).map(|l| l.manifest.version)
}

#[test]
fn a_published_library_is_announced_to_the_files_that_enable_it() {
    let dir = TempDir::new("library-notice");
    let server = crate::start(&config(dir.path())).unwrap();
    let addr = server.addr();
    // Ada's design system, on the server with its library.
    let (mut a, button, lib) = design_system(dir.path(), addr);

    // Bo works in a file on the same server that enables it; the server has his edit.
    let mut b = session("Bo");
    ex(&mut b, "frame.create", json!({"x": 0, "y": 0, "width": 10, "height": 10, "name": "Page"}));
    let file = publish(&mut b, dir.path(), addr);
    let lid = ex(&mut b, "library.add", json!({"path": lib.view}))["id"].as_str().unwrap().to_string();
    ex(&mut b, "library.place", json!({"library": lid, "component": "Button", "x": 0, "y": 0}));
    pump(&mut [&mut b], "the library enabled on the server", |s| {
        s[0].live().client().is_some_and(|c| c.pending() == 0 && c.confirmed().document().libraries.enabled.iter().any(|l| l.id == lid))
    });
    assert_eq!(version(&b, &lib.view), Some(1));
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
    pump(&mut [&mut b], "the new version, fetched on the notice", |s| version(s[0], &lib.view) == Some(2));
    assert_eq!(ex(&mut b, "library.updates", json!({}))["count"], 1, "the update shows");

    assert_eq!(notices(&mut reads), [(lid, 2)], "the notice names the library as the document does");
    assert!(notices(&mut older).is_empty(), "a client that doesn't read notices gets none");
    assert!(notices(&mut unrelated).is_empty(), "a file that doesn't enable the library hears nothing");
}

/// What a connected app gets from a server that sends no notices: Bo is live in a file on one
/// server and uses a library published on another. The server he is connected to never hears of
/// the publish, as a server from before notices never tells of one: his session goes on, nothing
/// tells his app of the new version, and the regular check, as the Assets panel makes now and
/// then, still finds it.
#[test]
fn without_a_notice_the_regular_check_finds_the_update() {
    let lib_dir = TempDir::new("library-no-notice-lib");
    let lib_server = crate::start(&config(lib_dir.path())).unwrap();
    let (mut a, button, lib) = design_system(lib_dir.path(), lib_server.addr());
    // Bo works live in a file on a server of his own, connected all along.
    let dir = TempDir::new("library-no-notice");
    let server = crate::start(&config(dir.path())).unwrap();
    let mut b = session("Bo");
    ex(&mut b, "frame.create", json!({"x": 0, "y": 0, "width": 10, "height": 10, "name": "Page"}));
    publish(&mut b, dir.path(), server.addr());
    let lid = ex(&mut b, "library.add", json!({"path": lib.view}))["id"].as_str().unwrap().to_string();
    ex(&mut b, "library.place", json!({"library": lid, "component": "Button", "x": 0, "y": 0}));
    pump(&mut [&mut b], "the library enabled in the live file", |s| {
        s[0].live().client().is_some_and(|c| c.pending() == 0 && c.confirmed().document().libraries.enabled.iter().any(|l| l.id == lid))
    });

    ex(&mut a, "node.set", json!({"id": button, "props": {"fill": "#00ff00"}}));
    assert_eq!(ex(&mut a, "library.publishToServer", json!({}))["version"], 2);
    for _ in 0..20 {
        b.live_poll();
        b.live_sync();
    }
    assert!(b.live().syncing(), "still connected");
    assert_eq!(version(&b, &lib.view), Some(1), "nothing arrives by itself");
    b.refresh_server_libraries();
    pump(&mut [&mut b], "the new version, found by the check", |s| version(s[0], &lib.view) == Some(2));
    assert_eq!(ex(&mut b, "library.updates", json!({}))["count"], 1, "the update shows");
}

/// A background check whose last request is a report (its answer is never handed to the app)
/// still wakes the app once it is done, with the way clear for the next: a fetch that a notice
/// queued behind the check goes out on that frame instead of waiting for some other repaint.
#[test]
fn a_background_check_wakes_the_app_once_it_is_done() {
    let dir = TempDir::new("library-check-wake");
    let server = crate::start(&config(dir.path())).unwrap();
    let (_a, _, lib) = design_system(dir.path(), server.addr());
    let wakes = Arc::new(AtomicUsize::new(0));
    let w = wakes.clone();
    let mut net = NetLink::new(Arc::new(move || {
        w.fetch_add(1, Ordering::SeqCst);
    }));
    let report = || vec![(lib.view.clone(), LibraryReq::ReportDetached(Detached::default()))];
    assert!(net.library_background(report()));
    let start = Instant::now();
    while wakes.load(Ordering::SeqCst) == 0 {
        assert!(start.elapsed() < Duration::from_secs(20), "the app was never woken after the check");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(net.library_background(report()), "once woken, the next check goes out");
}
