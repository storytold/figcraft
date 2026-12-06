//! Variable modes in a team library's analytics, end to end over loopback: a file that chooses a
//! library collection's mode on its layers reports it, the library's owner sees each mode with its
//! collection, layers, files and the times it was chosen and set back to automatic in the period,
//! and a layer set back stops counting. Usage kept by a server from before modes still loads.

use std::time::{Duration, Instant};

use figcraft_collab::message::{Access, ClientMsg, LibraryReply, LibraryReq, ModeReport, OpenLibrary, PROTOCOL, ServerMsg};
use figcraft_collab_net::Invite;
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::store::FILES;
use crate::test_util::{Raw, TempDir, config, publish, session};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

/// `a`'s analytics once `done` holds for them; `b` reports again each time.
fn usage_when(a: &mut Session, b: &mut Session, done: impl Fn(&Value) -> bool) -> Value {
    let start = Instant::now();
    loop {
        b.refresh_server_libraries();
        let u = ex(a, "library.usage", json!({}));
        if done(&u) {
            return u;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "the reports never arrived: {u}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn frame(s: &mut Session, x: i32) -> NodeId {
    NodeId(ex(s, "frame.create", json!({"x": x, "y": 0, "width": 40, "height": 40}))["id"].as_u64().unwrap())
}

/// The row of mode `name` in a `library.usage` answer.
fn mode<'a>(u: &'a Value, name: &str) -> &'a Value {
    u["modes"].as_array().and_then(|m| m.iter().find(|r| r["name"] == name)).unwrap_or(&Value::Null)
}

#[test]
fn modes_are_counted_per_layer_and_file_and_over_time() {
    let dir = TempDir::new("library-modes");
    let cfg = config(dir.path());
    let mut server = crate::start(&cfg).unwrap();
    let addr = server.addr();
    // Ada's library: a Theme collection with Light and Dark.
    let mut a = session("Ada");
    let theme = ex(&mut a, "variable.createCollection", json!({"name": "Theme", "modes": ["Light", "Dark"]}));
    ex(&mut a, "variable.create", json!({"name": "Surface", "type": "color", "collection": theme["id"], "value": "#FFFFFF"}));
    let p = publish(&mut a, dir.path(), addr);
    ex(&mut a, "library.publishToServer", json!({}));

    // Bo chooses Dark on two frames.
    let mut b = session("Bo");
    let lid = ex(&mut b, "library.add", json!({"path": p.view}))["id"].as_str().unwrap().to_string();
    let (one, two) = (frame(&mut b, 0), frame(&mut b, 100));
    let local = ex(&mut b, "library.setVariableMode", json!({"library": lid, "collection": "Theme", "mode": "Dark", "ids": [one.0, two.0]}));
    let u = usage_when(&mut a, &mut b, |u| mode(u, "Dark")["layers"] == 2);
    assert_eq!(u["modesKnown"], true, "{u}");
    let dark = mode(&u, "Dark");
    assert_eq!((dark["collection"].clone(), dark["files"].clone(), dark["insertions"].clone()), (json!("Theme"), json!(1), json!(2)), "{u}");
    assert_eq!(u["modeWeeks"][0]["insertions"], 2, "the week's history: {u}");
    assert!(mode(&u, "Light").is_null(), "a mode nobody chose isn't listed: {u}");

    // Bo sets one back to automatic: it no longer counts, and the period has the detach.
    ex(&mut b, "variable.setMode", json!({"ids": [two.0], "collection": local["collection"], "mode": null}));
    let u = usage_when(&mut a, &mut b, |u| mode(u, "Dark")["layers"] == 1);
    assert_eq!((mode(&u, "Dark")["insertions"].clone(), mode(&u, "Dark")["detachments"].clone()), (json!(2), json!(1)), "{u}");
    assert_eq!(u["variables"].as_array().map_or(0, Vec::len), 0, "modes aren't variables: {u}");
    server.stop();
}

fn answer(raw: &mut Raw) -> LibraryReply {
    match raw.next() {
        ServerMsg::Library(r) => *r,
        other => panic!("not a library answer: {other:?}"),
    }
}

/// A server's usage written before modes were counted loads as it was, with no modes, and mode
/// reports from the wire are cleaned: long ids dropped, one count per mode, kept over a restart.
#[test]
fn usage_from_before_modes_loads_and_mode_reports_are_kept() {
    let dir = TempDir::new("library-modes-wire");
    let cfg = config(dir.path());
    let mut server = crate::start(&cfg).unwrap();
    let addr = server.addr();
    let mut a = session("Ada");
    ex(&mut a, "variable.createCollection", json!({"name": "Theme"}));
    let p = publish(&mut a, dir.path(), addr);
    ex(&mut a, "library.publishToServer", json!({}));
    server.stop();

    let view = Invite::parse(&p.view).unwrap();
    let old = r#"[{"usage":{"file":"Old","components":[[7,2]]},"updated":3,"styles":[["S:1",4]]}]"#;
    std::fs::write(dir.path().join(FILES).join(&view.file).join(crate::disk::USAGE), old).unwrap();
    let open = |addr| {
        let mut raw = Raw::connect(addr);
        let (file, token) = (view.file.clone(), view.token.clone());
        raw.send(&ClientMsg::OpenLibrary(OpenLibrary { protocol: PROTOCOL, file, token, client_version: String::new() }));
        assert_eq!(answer(&mut raw), LibraryReply::Ready { access: Access::View });
        raw
    };
    let mut server = crate::start(&cfg).unwrap();
    let mut raw = open(server.addr());
    raw.send(&ClientMsg::Library(LibraryReq::Usage));
    let LibraryReply::Usage(files) = answer(&mut raw) else { panic!("no usage") };
    assert_eq!(files.iter().map(|f| f.usage.file.as_str()).collect::<Vec<_>>(), ["Old"], "the old report loads");
    raw.send(&ClientMsg::Library(LibraryReq::Modes));
    let LibraryReply::Modes(m) = answer(&mut raw) else { panic!("no modes") };
    assert!(m.files.is_empty() && m.weeks.is_empty(), "nothing counted before modes: {m:?}");

    let key = |c: &str, m: &str| (c.to_string(), m.to_string());
    let layers = vec![(key("C", "1"), 3), (key("C", "1"), 5), (key(&"x".repeat(65), "1"), 2), (key("C", "2"), 0)];
    let report = ModeReport { file: "Shop".into(), layers, inserted: vec![(key("C", "1"), 4)], detached: Vec::new() };
    raw.send(&ClientMsg::Library(LibraryReq::ReportModes(report)));
    assert_eq!(answer(&mut raw), LibraryReply::Noted);
    raw.send(&ClientMsg::Library(LibraryReq::Modes));
    let LibraryReply::Modes(m) = answer(&mut raw) else { panic!("no modes") };
    assert_eq!(m.files.len(), 1, "{m:?}");
    assert_eq!(m.files[0].modes, [(key("C", "1"), 3)], "one count per mode, long ids and zeros dropped");
    assert_eq!(m.weeks.iter().map(|w| w.insertions).sum::<u32>(), 4, "{m:?}");
    server.stop();

    let mut server = crate::start(&cfg).unwrap();
    let mut raw = open(server.addr());
    raw.send(&ClientMsg::Library(LibraryReq::Modes));
    assert_eq!(answer(&mut raw), LibraryReply::Modes(m), "kept over a restart");
    server.stop();
}
