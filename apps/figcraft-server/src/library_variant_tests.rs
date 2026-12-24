//! A component set's usage broken down by variant, end to end over loopback: a file that uses the
//! library reports its instances under each variant, and the library's owner sees the set's total
//! with its variants' counts under it.

use std::time::{Duration, Instant};

use figcraft_collab::message::{LibraryReply, LibraryReq, Usage};
use figcraft_collab_net::hub::Backend;
use figcraft_collab_net::{NetLimits, manage};
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::hardening_tests::archive;
use crate::store::Store;
use crate::test_util::{TempDir, config, join, live, publish, pump, session, snapshot};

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
    // Ada publishes three variants. Bo uses only the first two.
    let mut a = session("Ada");
    let mut parts = Vec::new();
    for x in [0, 100, 200] {
        let f = id(&ex(&mut a, "frame.create", json!({"x": x, "y": 0, "width": 60, "height": 20, "name": "Chip"})));
        parts.push(id(&ex(&mut a, "component.create", json!({"ids": [f]}))));
    }
    let set_id = id(&ex(&mut a, "component.combineVariants", json!({"ids": parts})));
    let p = publish(&mut a, dir.path(), addr);
    ex(&mut a, "library.publishToServer", json!({}));

    // Bo places three Chips and switches one to the second variant: two and one.
    let mut b = session("Bo");
    let lid = ex(&mut b, "library.add", json!({"path": p.view}))["id"].as_str().unwrap().to_string();
    let chips: Vec<NodeId> =
        (0..3).map(|i| id(&ex(&mut b, "library.place", json!({"library": lid, "component": "Chip", "x": i * 100, "y": 0})))).collect();
    let second = |b: &mut Session, c: NodeId| ex(b, "instance.setProperties", json!({"ids": [c], "properties": {"Property 1": "Variant2"}}));
    second(&mut b, chips[0]);
    let u = usage_when(&mut a, &mut b, |u| u["components"][0]["instances"] == 3);
    let set = &u["components"][0];
    assert_eq!((set["name"].clone(), set["instances"].clone(), set["files"].clone()), (json!("Chip"), json!(3), json!(1)), "{u}");
    assert_eq!(u["components"].as_array().map(Vec::len), Some(1), "variants are listed under their set, not beside it: {u}");
    let before = variants(&u);
    assert_eq!(before, [("Property 1=Default".into(), 2), ("Property 1=Variant2".into(), 1), ("Property 1=Variant3".into(), 0)], "{u}");

    // One more switched to the second variant: the counts swap, the set's total stays.
    second(&mut b, chips[1]);
    let u = usage_when(&mut a, &mut b, |u| variants(u).first().is_some_and(|v| v.0 == before[1].0));
    assert_eq!(variants(&u), vec![(before[1].0.clone(), 2), (before[0].0.clone(), 1), before[2].clone()], "{u}");
    assert_eq!(u["components"][0]["instances"], 3, "{u}");
    // Bo still uses the old version after Ada removes the second variant.
    let removed = id(&u["components"][0]["variants"][0]);
    ex(&mut a, "edit.delete", json!({"ids": [removed]}));
    assert_eq!(ex(&mut a, "library.publishToServer", json!({}))["version"], 2);
    let u = ex(&mut a, "library.usage", json!({}));
    assert_eq!(u["components"].as_array().unwrap().len(), 1);
    let set = &u["components"][0];
    assert_eq!(set["instances"], 3);
    assert_eq!(set["variants"][0], json!({"id": removed, "name": null, "instances": 2}));
    assert_eq!(set["unknownVariantInstances"], 0);
    assert_eq!(set["variantsComplete"], true, "every report has variant detail: the counts are exact");

    let legacy = Usage { file: "Legacy".into(), components: vec![(set_id, 3)] };
    let req = LibraryReq::Fetch { have: Some(2), usage: Some(legacy) };
    assert_eq!(manage::library(&p.view, req, &NetLimits::default(), Duration::from_secs(5)).unwrap(), LibraryReply::Unchanged { version: 2 });
    let u = ex(&mut a, "library.usage", json!({}));
    let set = &u["components"][0];
    assert_eq!(set["instances"], 6);
    assert_eq!(set["files"], 2);
    assert_eq!(set["unknownVariantInstances"], 3);
    assert_eq!(set["variantsComplete"], false, "an aggregate-only report leaves the variant counts partial");
    assert_eq!(variants(&u).iter().map(|v| v.1).sum::<u64>(), 3);

    // A colleague publishes an unused variant while Ada has version two cached.
    let mut colleague = join(&p.edit, "Lee");
    pump(&mut [&mut a, &mut colleague], "the other maintainer", |s| live(s[1]) && s[1].doc().unwrap().node(removed).is_none());
    let added = id(&ex(&mut colleague, "component.addVariant", json!({"ids": [set_id], "property": "Property 1", "value": "New"})));
    assert_eq!(ex(&mut colleague, "library.publishToServer", json!({}))["version"], 3);
    let u = ex(&mut a, "library.usage", json!({}));
    assert_eq!(u["components"][0]["instances"], 6);
    assert!(u["components"][0]["variants"].as_array().unwrap().contains(&json!({"id": added, "name": "Property 1=New", "instances": 0})));

    server.stop();
}

#[test]
fn variant_detail_has_its_own_report_budget() {
    let dir = TempDir::new("library-variant-limit");
    let mut store = Store::open(dir.path(), config(dir.path()).store()).unwrap();
    let (file, ..) = store.publish("Library", &snapshot("Library")).unwrap();
    store.publish_library(&file.id, &archive(0, 0)).unwrap();
    let mut components: Vec<_> = (1..=999).map(|i| (NodeId(i), 1)).collect();
    let last = NodeId(1000);
    components.push((last, 3));
    let usage = Usage { file: "At capacity".into(), components };
    let detail = vec![((last, NodeId(1001)), 2), ((last, NodeId(1002)), 1)];
    store.report_usage_with_variants(&file.id, usage.clone(), detail.clone()).unwrap();
    let files = store.library_usage_with_variants(&file.id).unwrap();
    assert_eq!(files[0].0.usage, usage);
    assert_eq!(files[0].1, detail);
    // Exhausting the detail budget still leaves the full set total available.
    let usage = Usage { file: usage.file, components: vec![(last, 1001)] };
    let detail = (1..=1001).map(|i| ((last, NodeId(1000 + i)), 1)).collect();
    store.report_usage_with_variants(&file.id, usage.clone(), detail).unwrap();
    let files = store.library_usage_with_variants(&file.id).unwrap();
    assert_eq!(files[0].0.usage, usage);
    assert_eq!(files[0].1.len(), 1000);
    // When an older client next reports the file, its totals replace the detailed snapshot.
    store.report_usage(&file.id, usage).unwrap();
    assert!(store.library_usage_with_variants(&file.id).unwrap()[0].1.is_empty());
}

#[test]
fn full_variant_usage_reports_survive_restart() {
    let dir = TempDir::new("library-variant-restart");
    let cfg = config(dir.path());
    let mut store = Store::open(dir.path(), cfg.store()).unwrap();
    let (file, ..) = store.publish("Library", &snapshot("Library")).unwrap();
    store.publish_library(&file.id, &archive(0, 0)).unwrap();
    let set = NodeId(1000);
    let mut components: Vec<_> = (1..1000).map(|i| (NodeId(i), 1)).collect();
    components.push((set, 1000));
    let variants: Vec<_> = (1001..=2000).map(|i| ((set, NodeId(i)), 1)).collect();
    for i in 0..150 {
        let usage = Usage { file: format!("File {i}"), components: components.clone() };
        store.report_usage_with_variants(&file.id, usage, variants.clone()).unwrap();
    }
    store.stop(Vec::new());
    drop(store);

    let mut store = Store::open(dir.path(), cfg.store()).unwrap();
    let reports = store.library_usage_with_variants(&file.id).unwrap();
    assert_eq!(reports.len(), 150);
    for (file, detail) in reports {
        assert_eq!(file.usage.components, components);
        assert_eq!(detail, variants);
    }
}
