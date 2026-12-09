//! Variable modes in a team library's analytics, end to end over loopback: a file that sets a
//! library collection's modes reports how many of its layers set each one and how often it set
//! them, and the library's owner sees them per mode, named with their collection, apart from the
//! variables.

use std::time::{Duration, Instant};

use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::test_util::{TempDir, config, publish, session};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn frame(s: &mut Session, x: i32) -> NodeId {
    NodeId(ex(s, "frame.create", json!({"x": x, "y": 0, "width": 40, "height": 40}))["id"].as_u64().unwrap())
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

/// The `modes` row named `name`.
fn mode<'a>(u: &'a Value, name: &str) -> &'a Value {
    u["modes"].as_array().and_then(|m| m.iter().find(|r| r["name"] == name)).unwrap_or(&Value::Null)
}

#[test]
fn modes_are_counted_per_layer_file_and_insertion() {
    let dir = TempDir::new("library-modes");
    let cfg = config(dir.path());
    let mut server = crate::start(&cfg).unwrap();
    let addr = server.addr();
    // Ada's library: a Theme collection with Light and Dark and a colour variable in it.
    let mut a = session("Ada");
    let theme = ex(&mut a, "variable.createCollection", json!({"name": "Theme"}));
    ex(&mut a, "variable.renameMode", json!({"collection": theme["id"], "mode": "Mode 1", "name": "Light"}));
    ex(&mut a, "variable.addMode", json!({"collection": theme["id"], "name": "Dark"}));
    ex(&mut a, "variable.create", json!({"name": "Surface", "type": "color", "collection": theme["id"], "value": "#FFFFFF"}));
    let p = publish(&mut a, dir.path(), addr);
    ex(&mut a, "library.publishToServer", json!({}));

    // Bo sets Dark on two frames and Light on one, and binds the variable on a fourth.
    let mut b = session("Bo");
    let lid = ex(&mut b, "library.add", json!({"path": p.view}))["id"].as_str().unwrap().to_string();
    let (one, two, three, four) = (frame(&mut b, 0), frame(&mut b, 100), frame(&mut b, 200), frame(&mut b, 300));
    let set = |b: &mut Session, mode: &str, ids: &[NodeId]| {
        let ids: Vec<u64> = ids.iter().map(|i| i.0).collect();
        ex(b, "library.setVariableMode", json!({"library": lid, "collection": "Theme", "mode": mode, "ids": ids}));
    };
    set(&mut b, "Dark", &[one, two]);
    set(&mut b, "Light", &[three]);
    ex(&mut b, "library.bindVariable", json!({"library": lid, "variable": "Surface", "ids": [four.0], "field": "fill"}));

    let u = usage_when(&mut a, &mut b, |u| mode(u, "Dark")["layers"] == 2 && mode(u, "Dark")["insertions"] == 2 && u["variables"][0]["layers"] == 1);
    let dark = mode(&u, "Dark");
    assert_eq!((dark["collection"].clone(), dark["files"].clone()), (json!("Theme"), json!(1)), "{u}");
    assert!(dark.get("detachments").is_none(), "a mode is never detached: {u}");
    assert_eq!((mode(&u, "Light")["layers"].clone(), mode(&u, "Light")["insertions"].clone()), (json!(1), json!(1)), "{u}");
    assert_eq!(u["variables"].as_array().map(Vec::len), Some(1), "modes aren't listed as variables: {u}");
    assert_eq!(u["modes"].as_array().map(Vec::len), Some(2), "{u}");

    // Bo puts one Dark frame back on Auto: one layer fewer, the insertions stay.
    let theme = b.doc().unwrap().libraries.collections[0].local.clone();
    ex(&mut b, "variable.setMode", json!({"ids": [two.0], "collection": theme, "mode": null}));
    let u = usage_when(&mut a, &mut b, |u| mode(u, "Dark")["layers"] == 1);
    assert_eq!(mode(&u, "Dark")["insertions"], 2, "{u}");
    server.stop();
}
