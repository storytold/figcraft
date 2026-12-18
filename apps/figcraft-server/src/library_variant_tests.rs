//! A component set's usage broken down by variant, end to end over loopback: a file that uses the
//! library reports its instances under each variant, and the library's owner sees the set's total
//! with its variants' counts under it.

use std::time::{Duration, Instant};

use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::test_util::{TempDir, config, publish, session};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn id(v: &Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// The set row's variants as (name, instances), the most used first.
fn variants(u: &Value) -> Vec<(String, u64)> {
    let rows = u["components"][0]["variants"].as_array().into_iter().flatten();
    rows.map(|v| (v["name"].as_str().unwrap_or_default().to_string(), v["instances"].as_u64().unwrap_or(0))).collect()
}

/// `a`'s analytics of its file's library once `done` holds for them, asking `b` to report again
/// each time (a check asked for while the last one still runs is dropped).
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

#[test]
fn a_sets_usage_breaks_down_by_variant() {
    let dir = TempDir::new("library-variants");
    let cfg = config(dir.path());
    let mut server = crate::start(&cfg).unwrap();
    let addr = server.addr();
    // Ada's library on the server: a "Chip" set of two variants.
    let mut a = session("Ada");
    let mut parts = Vec::new();
    for x in [0, 100] {
        let f = id(&ex(&mut a, "frame.create", json!({"x": x, "y": 0, "width": 60, "height": 20, "name": "Chip"})));
        parts.push(id(&ex(&mut a, "component.create", json!({"ids": [f]}))));
    }
    ex(&mut a, "component.combineVariants", json!({"ids": parts}));
    let p = publish(&mut a, dir.path(), addr);
    ex(&mut a, "library.publishToServer", json!({}));

    // Bo places three Chips and switches one to the second variant: two and one.
    let mut b = session("Bo");
    let lid = ex(&mut b, "library.add", json!({"path": p.view}))["id"].as_str().unwrap().to_string();
    let chips: Vec<NodeId> =
        (0..3).map(|i| id(&ex(&mut b, "library.place", json!({"library": lid, "component": "Chip", "x": i * 100, "y": 0})))).collect();
    let second = |b: &mut Session, c: NodeId| ex(b, "instance.setProperties", json!({"ids": [c], "properties": {"Property 1": "Variant2"}}));
    second(&mut b, chips[0]);
    let u = usage_when(&mut a, &mut b, |u| variants(u).len() == 2);
    let set = &u["components"][0];
    assert_eq!((set["name"].clone(), set["instances"].clone(), set["files"].clone()), (json!("Chip"), json!(3), json!(1)), "{u}");
    assert_eq!(u["components"].as_array().map(Vec::len), Some(1), "variants are listed under their set, not beside it: {u}");
    let before = variants(&u);
    assert_eq!((before[0].1, before[1].1), (2, 1), "{u}");
    assert_ne!(before[0].0, before[1].0, "{u}");

    // One more switched to the second variant: the counts swap, the set's total stays.
    second(&mut b, chips[1]);
    let u = usage_when(&mut a, &mut b, |u| variants(u).first().is_some_and(|v| v.0 == before[1].0));
    assert_eq!(variants(&u), vec![(before[1].0.clone(), 2), (before[0].0.clone(), 1)], "{u}");
    assert_eq!(u["components"][0]["instances"], 3, "{u}");
    server.stop();
}
