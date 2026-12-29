//! Styles and variables in a team library's analytics, end to end over loopback: a file that uses
//! them reports how many of its layers do, the library's owner sees them per style and variable
//! with their names and files, and a file that stops using them stops counting. Reports are cleaned
//! and capped, and the usage list keeps its encoding.

use std::time::{Duration, Instant};

use figcraft_collab::message::{
    Access, AssetActions, AssetUsage, ClientMsg, LibraryReply, LibraryReq, MAX_ASSET_USAGE, OpenLibrary, PROTOCOL, ServerMsg, Usage,
};
use figcraft_collab_net::Invite;
use figcraft_doc::NodeId;
use figcraft_engine::Session;
use serde_json::{Value, json};

use crate::store::{MAX_USERS, Store};
use crate::test_util::{Raw, TempDir, config, join, live, publish, pump, session};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn id(v: &Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// `a`'s analytics once `done` holds for them; `b` reports again each time, as a check asked for
/// while the last one still runs is dropped.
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

fn rect(s: &mut Session, x: i32) -> NodeId {
    id(&ex(s, "shape.rectangle", json!({"x": x, "y": 0, "width": 40, "height": 40})))
}

#[test]
fn styles_and_variables_are_counted_per_layer_and_file() {
    let dir = TempDir::new("library-assets");
    let cfg = config(dir.path());
    let mut server = crate::start(&cfg).unwrap();
    let addr = server.addr();
    // Ada's library: a colour style, a colour variable, and a Card that uses the style.
    let mut a = session("Ada");
    let r = rect(&mut a, 0);
    let style = ex(&mut a, "style.create", json!({"type": "paint", "name": "Brand", "from": r}));
    let brand = style["id"].as_str().unwrap().to_string();
    let collection = ex(&mut a, "variable.createCollection", json!({"name": "Tokens"}));
    ex(&mut a, "variable.create", json!({"name": "Accent", "type": "color", "collection": collection["id"], "value": "#0D99FF"}));
    let card = id(&ex(&mut a, "frame.create", json!({"x": 0, "y": 100, "width": 100, "height": 40, "name": "Card"})));
    ex(&mut a, "style.apply", json!({"ids": [card], "style": brand}));
    ex(&mut a, "component.create", json!({"ids": [card]}));
    let p = publish(&mut a, dir.path(), addr);
    ex(&mut a, "library.publishToServer", json!({}));

    // Bo uses the style on two layers and the variable on one, and places a Card: it belongs to
    // the component, so it doesn't count for the style.
    let mut b = session("Bo");
    let lid = ex(&mut b, "library.add", json!({"path": p.view}))["id"].as_str().unwrap().to_string();
    let (one, two, three) = (rect(&mut b, 0), rect(&mut b, 100), rect(&mut b, 200));
    ex(&mut b, "library.applyStyle", json!({"library": lid, "style": "Brand", "ids": [one, two]}));
    ex(&mut b, "library.bindVariable", json!({"library": lid, "variable": "Accent", "ids": [three], "field": "fill"}));
    ex(&mut b, "library.place", json!({"library": lid, "component": "Card", "x": 300, "y": 0}));

    let u = usage_when(&mut a, &mut b, |u| u["styles"][0]["layers"] == 2 && u["variables"][0]["layers"] == 1 && u["instances"] == 1);
    assert_eq!(u["assetsKnown"], true, "{u}");
    let s = &u["styles"][0];
    assert_eq!((s["name"].clone(), s["type"].clone(), s["files"].clone()), (json!("Brand"), json!("paint"), json!(1)), "{u}");
    let v = &u["variables"][0];
    assert_eq!((v["name"].clone(), v["collection"].clone(), v["files"].clone()), (json!("Accent"), json!("Tokens"), json!(1)), "{u}");
    assert_eq!(u["instances"], 1, "components count as before: {u}");

    // Bo takes the style off one layer and the variable off its only one.
    ex(&mut b, "style.detach", json!({"ids": [two], "which": "fill"}));
    ex(&mut b, "variable.bind", json!({"ids": [three], "field": "fill"}));
    let u = usage_when(&mut a, &mut b, |u| u["styles"][0]["layers"] == 1 && u["variables"][0]["layers"] == 0);
    assert_eq!(u["styles"].as_array().unwrap().len(), 1, "{u}");
    server.stop();
}

#[test]
fn published_assets_nobody_uses_are_listed_with_zero() {
    let dir = TempDir::new("library-assets-unused");
    let cfg = config(dir.path());
    let mut server = crate::start(&cfg).unwrap();
    let addr = server.addr();
    let mut a = session("Ada");
    for (x, name) in [(0, "Brand"), (100, "Muted")] {
        let r = rect(&mut a, x);
        ex(&mut a, "style.create", json!({"type": "paint", "name": name, "from": r}));
    }
    for (y, name) in [(100, "Card"), (200, "Chip")] {
        let f = id(&ex(&mut a, "frame.create", json!({"x": 0, "y": y, "width": 100, "height": 40, "name": name})));
        ex(&mut a, "component.create", json!({"ids": [f]}));
    }
    let p = publish(&mut a, dir.path(), addr);
    ex(&mut a, "library.publishToServer", json!({}));

    let mut b = session("Bo");
    let lid = ex(&mut b, "library.add", json!({"path": p.view}))["id"].as_str().unwrap().to_string();
    let one = rect(&mut b, 0);
    ex(&mut b, "library.applyStyle", json!({"library": lid, "style": "Brand", "ids": [one]}));
    ex(&mut b, "library.place", json!({"library": lid, "component": "Card", "x": 300, "y": 0}));

    let u = usage_when(&mut a, &mut b, |u| u["styles"][0]["layers"] == 1 && u["instances"] == 1);
    let row =
        |kind: &str, name: &str| u[kind].as_array().unwrap().iter().find(|r| r["name"] == name).cloned().unwrap_or_else(|| panic!("no {name}: {u}"));
    assert!(row("components", "Card")["instances"].as_u64() > Some(0), "{u}");
    assert!(row("styles", "Brand")["layers"].as_u64() > Some(0), "{u}");
    // The untouched pair is measured: a zero, not unknown.
    assert_eq!((row("components", "Chip")["instances"].clone(), row("components", "Chip")["files"].clone()), (json!(0), json!(0)), "{u}");
    assert_eq!((row("styles", "Muted")["layers"].clone(), row("styles", "Muted")["files"].clone()), (json!(0), json!(0)), "{u}");
    server.stop();
}

#[test]
fn late_usage_reply_keeps_the_newer_inventory_and_style_update() {
    let dir = TempDir::new("library-assets-late");
    let mut server = crate::start(&config(dir.path())).unwrap();
    let mut owner = session("Ada");
    let layer = rect(&mut owner, 0);
    let brand = ex(&mut owner, "style.create", json!({"type": "paint", "name": "Brand", "from": layer}));
    let p = publish(&mut owner, dir.path(), server.addr());
    ex(&mut owner, "library.publishToServer", json!({}));

    let mut reader = Session::new();
    let (wake, ready) = std::sync::mpsc::channel();
    reader.live.install(Box::new(figcraft_collab_net::NetLink::new(std::sync::Arc::new(move || {
        let _ = wake.send(());
    }))));
    let library = ex(&mut reader, "library.add", json!({"path": p.view}))["id"].clone();
    let target = rect(&mut reader, 0);
    ex(&mut reader, "library.applyStyle", json!({"library": library, "style": "Brand", "ids": [target]}));
    ex(&mut owner, "style.create", json!({"type": "paint", "name": "Muted", "from": layer}));
    ex(&mut owner, "library.publishToServer", json!({}));

    assert!(reader.start_background("library.usage", json!({"library": library})).unwrap().is_none());
    // Deliver the usage, detach, asset and two activity reports. Hold the next reply (the inventory).
    for _ in 0..5 {
        ready.recv_timeout(Duration::from_secs(20)).unwrap();
        assert!(reader.live_poll());
    }
    ready.recv_timeout(Duration::from_secs(20)).unwrap();
    ex(&mut owner, "style.update", json!({"style": brand["id"], "name": "Primary"}));
    ex(&mut owner, "library.publishToServer", json!({}));
    assert_eq!(reader.fetch_library(&p.view, true).unwrap().manifest.version, 3);

    assert!(reader.live_poll());
    let (_, usage) = reader.take_background_done().unwrap();
    let usage = usage.unwrap();
    assert!(usage["styles"].as_array().unwrap().iter().any(|row| row["name"] == "Primary"), "{usage}");
    assert_eq!(ex(&mut reader, "library.acceptUpdates", json!({"ids": [library]}))["styles"], 1);
    server.stop();
}

#[test]
fn show_usage_sees_another_editors_new_publication() {
    let dir = TempDir::new("library-assets-refresh");
    let mut server = crate::start(&config(dir.path())).unwrap();
    let mut owner = session("Ada");
    let layer = rect(&mut owner, 0);
    ex(&mut owner, "style.create", json!({"type": "paint", "name": "Brand", "from": layer}));
    let p = publish(&mut owner, dir.path(), server.addr());
    ex(&mut owner, "library.publishToServer", json!({}));
    let before = ex(&mut owner, "library.usage", json!({}));
    assert_eq!(before["styles"].as_array().unwrap().len(), 1);

    let mut editor = join(&p.edit, "Bo");
    pump(&mut [&mut owner, &mut editor], "the second editor to join", |s| live(s[1]));
    ex(&mut editor, "style.create", json!({"type": "paint", "name": "Muted", "from": layer}));
    ex(&mut editor, "library.publishToServer", json!({}));

    let after = ex(&mut owner, "library.usage", json!({}));
    let muted = after["styles"].as_array().unwrap().iter().find(|s| s["name"] == "Muted").unwrap();
    assert_eq!(muted["layers"], 0);
    assert_eq!(muted["files"], 0);
    server.stop();
}

/// Reports from the wire: names cleaned, counts capped and long ids dropped, one count per id; the
/// reports survive the server's restart, and a server's list has only files that use something.
#[test]
fn asset_reports_are_capped_and_kept() {
    let dir = TempDir::new("library-assets-wire");
    let cfg = config(dir.path());
    let mut server = crate::start(&cfg).unwrap();
    let addr = server.addr();
    let mut a = session("Ada");
    let r = rect(&mut a, 0);
    ex(&mut a, "style.create", json!({"type": "paint", "name": "Brand", "from": r}));
    let p = publish(&mut a, dir.path(), addr);
    ex(&mut a, "library.publishToServer", json!({}));
    let view = Invite::parse(&p.view).unwrap();
    let open = |addr| {
        let mut raw = Raw::connect(addr);
        raw.send(&ClientMsg::OpenLibrary(OpenLibrary {
            protocol: PROTOCOL,
            file: view.file.clone(),
            token: view.token.clone(),
            client_version: String::new(),
        }));
        assert_eq!(answer(&mut raw), LibraryReply::Ready { access: Access::View });
        raw
    };
    let mut raw = open(addr);
    let flood = (0..5_000).map(|i| (format!("s{i}"), 1)).collect();
    let noted = |raw: &mut Raw, a| {
        raw.send(&ClientMsg::Library(LibraryReq::ReportAssets(a)));
        assert_eq!(answer(raw), LibraryReply::Noted);
    };
    noted(&mut raw, AssetUsage { file: "Spam".into(), styles: flood, variables: Vec::new() });
    let odd = vec![("x".repeat(65), 7), ("a".into(), 4), ("a".into(), 9), ("b".into(), 0)];
    noted(&mut raw, AssetUsage { file: "\u{7}Shop\n".into(), styles: Vec::new(), variables: odd });
    noted(&mut raw, AssetUsage { file: "Nothing".into(), ..AssetUsage::default() });
    raw.send(&ClientMsg::Library(LibraryReq::Assets));
    let LibraryReply::Assets(files) = answer(&mut raw) else { panic!("no reports") };
    assert_eq!(files.len(), 2, "a file that uses nothing isn't listed: {files:?}");
    assert_eq!(files.iter().find(|f| f.file == "Spam").unwrap().styles.len(), MAX_ASSET_USAGE);
    assert_eq!(files.iter().find(|f| f.file == "Shop").unwrap().variables, [("a".to_string(), 4)]);
    // Older apps ask for the usage list, where nobody reported using the library.
    raw.send(&ClientMsg::Library(LibraryReq::Usage));
    assert_eq!(answer(&mut raw), LibraryReply::Usage(Vec::new()));
    server.stop();

    let mut server = crate::start(&cfg).unwrap();
    let mut raw = open(server.addr());
    raw.send(&ClientMsg::Library(LibraryReq::Assets));
    let LibraryReply::Assets(kept) = answer(&mut raw) else { panic!("no reports") };
    assert_eq!(kept, files);
    server.stop();
}

fn answer(raw: &mut Raw) -> LibraryReply {
    match raw.next() {
        ServerMsg::Library(r) => *r,
        other => panic!("not a library answer: {other:?}"),
    }
}

#[test]
fn inserts_and_detaches_count_per_style_and_variable_in_the_period() {
    let dir = TempDir::new("library-asset-actions");
    let cfg = config(dir.path());
    let mut server = crate::start(&cfg).unwrap();
    let addr = server.addr();
    let mut a = session("Ada");
    let r = rect(&mut a, 0);
    ex(&mut a, "style.create", json!({"type": "paint", "name": "Brand", "from": r.0}));
    let collection = ex(&mut a, "variable.createCollection", json!({"name": "Tokens"}));
    ex(&mut a, "variable.create", json!({"name": "Accent", "type": "color", "collection": collection["id"], "value": "#0D99FF"}));
    let p = publish(&mut a, dir.path(), addr);
    ex(&mut a, "library.publishToServer", json!({}));

    let mut b = session("Bo");
    let lid = ex(&mut b, "library.add", json!({"path": p.view}))["id"].as_str().unwrap().to_string();
    let (one, two) = (rect(&mut b, 0), rect(&mut b, 100));
    ex(&mut b, "library.applyStyle", json!({"library": lid, "style": "Brand", "ids": [one.0, two.0]}));
    ex(&mut b, "style.detach", json!({"ids": [two.0], "which": "fill"}));
    ex(&mut b, "library.bindVariable", json!({"library": lid, "variable": "Accent", "ids": [two.0], "field": "fill"}));

    let u = usage_when(&mut a, &mut b, |u| {
        u["assetActionsKnown"] == true
            && u["styles"][0]["insertions"] == 2
            && u["styles"][0]["detachments"] == 1
            && u["variables"][0]["insertions"] == 1
    });
    assert_eq!(u["assetActionsKnown"], true, "{u}");
    assert_eq!(u["styles"][0]["detachments"], 1, "{u}");
    assert_eq!(u["variables"][0]["detachments"], 0, "{u}");
    assert_eq!(u["insertions"], 0, "components count on their own: {u}");
    // Each style and variable has its own weeks, for a chart of them.
    let brand = &u["styles"][0]["weeks"];
    assert_eq!((brand[0]["insertions"].clone(), brand[0]["detachments"].clone()), (json!(2), json!(1)), "{u}");
    assert_eq!(u["variables"][0]["weeks"][0]["insertions"], 1, "{u}");

    // An undo and a redo count once, and a style no layer uses any more stays listed.
    ex(&mut b, "edit.undo", json!({}));
    ex(&mut b, "edit.redo", json!({}));
    ex(&mut b, "style.detach", json!({"ids": [one.0], "which": "fill"}));
    let u = usage_when(&mut a, &mut b, |u| u["styles"][0]["detachments"] == 2 && u["styles"][0]["layers"] == 0);
    assert_eq!((u["styles"][0]["insertions"].clone(), u["styles"][0]["layers"].clone()), (json!(2), json!(0)), "{u}");
    assert_eq!(u["variables"][0]["insertions"], 1, "{u}");
    server.stop();
}

#[test]
fn evicting_capped_usage_rows_keeps_asset_peaks_so_a_repeat_report_is_not_counted_twice() {
    let dir = TempDir::new("library-asset-peaks-evict");
    let cfg = config(dir.path());
    let mut server = crate::start(&cfg).unwrap();
    let addr = server.addr();
    let mut a = session("Ada");
    let r = rect(&mut a, 0);
    ex(&mut a, "style.create", json!({"type": "paint", "name": "Brand", "from": r.0}));
    let p = publish(&mut a, dir.path(), addr);
    ex(&mut a, "library.publishToServer", json!({}));
    let file = Invite::parse(&p.edit).unwrap().file;
    server.stop();
    drop(server);

    let mut store = Store::open(dir.path(), cfg.store()).unwrap();
    for i in 0..MAX_USERS {
        store.report_usage(&file, Usage { file: format!("Old{i}"), components: Vec::new() }).unwrap();
    }
    let actions = AssetActions { file: "Kept".into(), inserted: vec![("Brand".into(), 2)], detached: Vec::new() };
    store.report_asset_actions(&file, actions.clone()).unwrap();
    // One more usage-only file would evict "Kept" if asset activity did not count for retention.
    store.report_usage(&file, Usage { file: "Extra".into(), components: Vec::new() }).unwrap();
    store.report_asset_actions(&file, actions).unwrap();
    let weeks = store.library_asset_actions(&file).unwrap();
    let brand: Vec<_> = weeks.iter().filter(|w| w.component == "Brand").collect();
    assert_eq!(brand.len(), 1, "{weeks:?}");
    assert_eq!(brand[0].insertions, 2, "lost peaks would grow the same totals again: {weeks:?}");
    assert_eq!(brand[0].detachments, 0, "{weeks:?}");
}
