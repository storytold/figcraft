//! A team library's insertions and detachments week by week (library analytics over time): files'
//! apps report their totals, the server counts what grew since in the current week (an undo and a
//! redo count once, a detach total from before weeks were kept starts from that report), keeps a
//! year of weeks across restarts, and the library's owner sees them per component and in all.

use std::time::{Duration, Instant};

use figcraft_collab::message::{Access, Detached, LibraryReply, LibraryReq, WeekActions};
use figcraft_collab_net::hub::Backend;
use figcraft_collab_net::{NetLimits, manage};
use figcraft_doc::{NodeId, NodeKind};
use figcraft_engine::{PointerEvent, PointerKind, Session, ToolId};
use serde_json::{Value, json};

use crate::hardening_tests::archive;
use crate::store::{FILES, Store};
use crate::test_util::{TempDir, config, ip, publish, session, snapshot};

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn id(v: &Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// `a`'s analytics of its file's library once `done` holds for them.
fn usage_when(a: &mut Session, p: Value, done: impl Fn(&Value) -> bool) -> Value {
    let start = Instant::now();
    loop {
        let u = ex(a, "library.usage", p.clone());
        if done(&u) {
            return u;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "the reports never arrived: {u}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn placing_pasting_and_duplicating_count_as_insertions_this_week() {
    let dir = TempDir::new("library-actions");
    let cfg = config(dir.path());
    let mut server = crate::start(&cfg).unwrap();
    let addr = server.addr();
    let mut a = session("Ada");
    let f = id(&ex(&mut a, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 40, "name": "Button"})));
    ex(&mut a, "component.create", json!({"ids": [f]}));
    let p = publish(&mut a, dir.path(), addr);
    ex(&mut a, "library.publishToServer", json!({}));

    // Bo places a Button, duplicates it, copies and pastes it inside a frame, and detaches one.
    let mut b = session("Bo");
    let lid = ex(&mut b, "library.add", json!({"path": p.view}))["id"].as_str().unwrap().to_string();
    let one = id(&ex(&mut b, "library.place", json!({"library": lid, "component": "Button", "x": 0, "y": 0})));
    let two = ex(&mut b, "edit.duplicate", json!({"ids": [one], "map": true}))["ids"][0].clone();
    let frame = id(&ex(&mut b, "frame.create", json!({"x": 400, "y": 0, "width": 300, "height": 300})));
    ex(&mut b, "edit.copy", json!({"ids": [one]}));
    ex(&mut b, "select.set", json!({"ids": [frame]}));
    ex(&mut b, "edit.paste", json!({}));
    ex(&mut b, "component.detach", json!({"ids": [two]}));
    let counted: Vec<u32> = b.doc().unwrap().libraries.inserted.iter().map(|c| c.count).collect();
    assert_eq!(counted, [3], "placed, duplicated and pasted");
    b.refresh_server_libraries();
    let u = usage_when(&mut a, json!({}), |u| u["insertions"] == 3 && u["detachments"] == 1);
    assert_eq!((u["actionsKnown"].clone(), u["days"].clone()), (json!(true), json!(30)), "{u}");
    let c = &u["components"][0];
    assert_eq!((c["name"].clone(), c["insertions"].clone(), c["detachments"].clone()), (json!("Button"), json!(3), json!(1)), "{u}");
    let weeks = u["weeks"].as_array().unwrap();
    assert_eq!(weeks.len(), 1, "{u}");
    assert_eq!((weeks[0]["insertions"].clone(), weeks[0]["detachments"].clone()), (json!(3), json!(1)));
    let monday = weeks[0]["week"].as_u64().unwrap();
    assert_eq!((monday / 86_400 + 3) % 7, 0, "weeks start on a Monday");
    // The component has the same week of its own, and the period's weeks end with it.
    assert_eq!(c["weeks"], u["weeks"], "{u}");
    let period: Vec<u64> = u["periodWeeks"].as_array().unwrap().iter().filter_map(Value::as_u64).collect();
    assert_eq!(period.last(), Some(&monday), "{u}");
    assert!(period.len() >= 5 && period.windows(2).all(|w| w[1] == w[0] + 7 * 86_400), "30 days overlap five or six weeks: {u}");
    // A shorter period still holds the current week; reporting again counts nothing twice.
    b.refresh_server_libraries();
    let u = usage_when(&mut a, json!({"days": 1}), |u| u["days"] == 1);
    assert_eq!(u["insertions"], 3, "{u}");
    server.stop();
}

/// Swapping an instance to a library component and adding one to an instance's empty slot each
/// insert that component once; the component holding the slot and a swap to the same component
/// count nothing.
#[test]
fn swapping_and_filling_a_slot_count_as_insertions() {
    check_slot_insertions(|b, holder, button, _, _| {
        ex(b, "instance.slotInsert", json!({"id": holder, "slot": "Content", "component": button}));
    });
}

#[test]
fn swapping_slot_content_counts_only_the_independent_instance() {
    check_slot_insertions(|b, holder, button, _, _| {
        let inner = id(&ex(b, "frame.create", json!({"width": 10, "height": 10})));
        let inner = id(&ex(b, "component.create", json!({"ids": [inner]})));
        let outer = id(&ex(b, "frame.create", json!({"width": 20, "height": 20})));
        ex(b, "instance.create", json!({"component": inner, "parent": outer, "x": 0, "y": 0}));
        let outer = id(&ex(b, "component.create", json!({"ids": [outer]})));
        let content = id(&ex(b, "instance.slotInsert", json!({"id": holder, "slot": "Content", "component": outer})));
        let nested = b.doc().unwrap().node(content).unwrap().children[0];
        let baseline = b.doc().unwrap().libraries.inserted.clone();
        ex(b, "instance.swap", json!({"ids": [nested], "component": button}));
        assert_eq!(b.doc().unwrap().libraries.inserted, baseline);
        ex(b, "instance.swap", json!({"ids": [content], "component": button}));
    });
}

#[test]
fn swapping_and_placing_into_an_empty_slot_count_as_insertions() {
    check_slot_insertions(|b, holder, _, lid, _| {
        let doc = b.doc().unwrap();
        let slot = doc.node(holder).unwrap().children[0];
        let at = doc.world_bounds(slot).unwrap().center();
        let placed = ex(b, "library.place", json!({"library": lid, "component": "Button", "x": at.x, "y": at.y}));
        assert_eq!(placed["parent"], json!(slot));
    });
}

#[test]
fn swapping_and_pasting_into_an_empty_slot_count_as_insertions() {
    check_slot_insertions(|b, holder, button, _, _| {
        let doc = b.doc().unwrap();
        let slot = doc.node(holder).unwrap().children[0];
        let copied = doc.nodes().find(|n| matches!(n.kind, NodeKind::Instance { component, .. } if component == button)).unwrap().id;
        ex(b, "edit.copy", json!({"ids": [copied]}));
        ex(b, "select.set", json!({"ids": [slot]}));
        let pasted = ex(b, "edit.paste", json!({}));
        let pasted = pasted["ids"][0].as_u64().map(NodeId);
        assert_eq!(pasted.and_then(|p| b.doc().unwrap().node(p)?.parent), Some(slot));
    });
}

#[test]
fn swapping_and_creating_in_an_empty_slot_count_as_insertions() {
    check_slot_insertions(|b, holder, button, _, _| {
        let slot = b.doc().unwrap().node(holder).unwrap().children[0];
        ex(b, "instance.create", json!({"component": button, "parent": slot, "x": 0, "y": 0}));
    });
}

fn drag(b: &mut Session, id: NodeId, x: f64, y: f64, alt: bool) {
    let from = b.doc().unwrap().world_bounds(id).unwrap().center();
    b.set_selection(vec![id]);
    for (kind, x, y) in [
        (PointerKind::Down, from.x, from.y),
        (PointerKind::Move, (from.x + x) / 2.0, (from.y + y) / 2.0),
        (PointerKind::Move, x, y),
        (PointerKind::Up, x, y),
    ] {
        let mut ev = PointerEvent::at(kind, x, y, 1.0);
        ev.alt = alt;
        b.pointer(&ev).unwrap();
    }
}

#[test]
fn layers_reparent_into_a_slot_counts_once() {
    check_slot_insertions(|b, holder, _, _, button| {
        let slot = b.doc().unwrap().node(holder).unwrap().children[0];
        ex(b, "layers.reparent", json!({"ids": [button], "parent": slot}));
        let sibling = id(&ex(b, "shape.rectangle", json!({"parent": slot, "width": 20, "height": 20})));
        ex(b, "layers.reparent", json!({"ids": [button], "parent": slot, "index": 1}));
        assert_eq!(b.doc().unwrap().node(slot).unwrap().children, [sibling, button]);
    });
}

#[test]
fn dragging_a_frame_into_a_slot_counts_its_component() {
    check_slot_insertions(|b, holder, _, _, button| {
        let frame = id(&ex(b, "frame.create", json!({"x": 0, "y": 300, "width": 80, "height": 40})));
        ex(b, "layers.reparent", json!({"ids": [button], "parent": frame}));
        let slot = b.doc().unwrap().node(holder).unwrap().children[0];
        let at = b.doc().unwrap().world_bounds(slot).unwrap().center();
        b.set_tool(ToolId::Move);
        drag(b, frame, at.x, at.y, false);
        assert_eq!(b.doc().unwrap().node(slot).unwrap().children, [frame]);
        assert_eq!(b.doc().unwrap().node(frame).unwrap().children, [button]);
    });
}

#[test]
fn swapping_and_dragging_into_an_empty_slot_count_as_insertions() {
    for duplicate in [false, true] {
        check_slot_insertions(|b, holder, _, _, button| {
            let slot = b.doc().unwrap().node(holder).unwrap().children[0];
            b.set_tool(ToolId::Move);
            let at = b.doc().unwrap().world_bounds(slot).unwrap().center();
            drag(b, button, at.x, at.y, duplicate);
            let children = &b.doc().unwrap().node(slot).unwrap().children;
            assert_eq!(children.len(), 1);
            let dropped = children[0];
            assert_eq!(dropped != button, duplicate);
            let sibling = id(&ex(b, "shape.rectangle", json!({"parent": slot, "width": 20, "height": 20})));
            let r = b.doc().unwrap().world_bounds(sibling).unwrap();
            drag(b, dropped, r.x1 - 1.0, r.center().y, false);
            assert_eq!(b.doc().unwrap().node(slot).unwrap().children, [sibling, dropped]);
        });
    }
}

fn check_slot_insertions(fill_slot: impl FnOnce(&mut Session, NodeId, NodeId, &str, NodeId)) {
    let dir = TempDir::new("library-swap-actions");
    let cfg = config(dir.path());
    let mut server = crate::start(&cfg).unwrap();
    let addr = server.addr();
    let mut a = session("Ada");
    let f = id(&ex(&mut a, "frame.create", json!({"x": 0, "y": 0, "width": 40, "height": 20, "name": "Button"})));
    ex(&mut a, "component.create", json!({"ids": [f]}));
    let h = id(&ex(&mut a, "frame.create", json!({"x": 0, "y": 100, "width": 200, "height": 100, "name": "Holder"})));
    let content = id(&ex(&mut a, "frame.create", json!({"x": 10, "y": 10, "width": 100, "height": 50, "parent": h, "name": "Content"})));
    ex(&mut a, "node.set", json!({"id": content, "props": {"layout": "horizontal", "sizingH": "fixed", "sizingV": "fixed"}}));
    ex(&mut a, "component.create", json!({"ids": [h]}));
    ex(&mut a, "component.makeSlot", json!({"id": content}));
    let p = publish(&mut a, dir.path(), addr);
    ex(&mut a, "library.publishToServer", json!({}));

    // Bo places a Holder and a Button: one insertion each.
    let mut b = session("Bo");
    let lid = ex(&mut b, "library.add", json!({"path": p.view}))["id"].as_str().unwrap().to_string();
    let holder = id(&ex(&mut b, "library.place", json!({"library": lid, "component": "Holder", "x": 300, "y": 0})));
    let button = id(&ex(&mut b, "library.place", json!({"library": lid, "component": "Button", "x": 0, "y": 0})));
    let Some(NodeKind::Instance { component: button_main, .. }) = b.doc().unwrap().node(button).map(|n| n.kind.clone()) else {
        panic!("not an instance")
    };
    let of = |u: &Value, name: &str| {
        let c = u["components"].as_array().unwrap().iter().find(|c| c["name"] == name).cloned();
        c.map_or(json!(0), |c| c["insertions"].clone())
    };
    b.refresh_server_libraries();
    let u = usage_when(&mut a, json!({}), |u| u["insertions"] == 2);
    assert_eq!((of(&u, "Button"), of(&u, "Holder")), (json!(1), json!(1)), "{u}");

    // A local instance swapped to the Button (and again, to the same one), then the Button added
    // to the Holder's empty slot.
    let g = id(&ex(&mut b, "frame.create", json!({"x": 0, "y": 200, "width": 10, "height": 10, "name": "Mine"})));
    let mine = id(&ex(&mut b, "component.create", json!({"ids": [g]})));
    let local = id(&ex(&mut b, "instance.create", json!({"component": mine, "x": 0, "y": 200})));
    for _ in 0..2 {
        ex(&mut b, "instance.swap", json!({"ids": [local], "component": button_main}));
    }
    fill_slot(&mut b, holder, button_main, &lid, button);
    let report = figcraft_engine::library_server::inserted(b.doc().unwrap(), &lid).unwrap();
    for _ in 0..2 {
        let reply = manage::library(&p.view, LibraryReq::ReportInserted(report.clone()), &NetLimits::default(), Duration::from_secs(5)).unwrap();
        assert_eq!(reply, LibraryReply::Noted);
        let u = ex(&mut a, "library.usage", json!({}));
        assert_eq!((u["insertions"].clone(), of(&u, "Button"), of(&u, "Holder")), (json!(4), json!(3), json!(1)), "{u}");
    }
    server.stop();
}

#[test]
fn only_what_grows_past_a_files_highest_totals_counts_and_weeks_are_kept() {
    let dir = TempDir::new("library-actions-store");
    let mut store = Store::open(dir.path(), config(dir.path()).store()).unwrap();
    let (file, ..) = store.publish("Library", &snapshot("Library")).unwrap();
    store.publish_library(&file.id, &archive(0, 0)).unwrap();
    // A detach report from before weeks were kept: 2 detached.
    let old = json!([{"usage": {"file": "Shop", "components": []}, "detached": [[7, 2]], "detached_updated": 1_700_000_000}]);
    std::fs::write(dir.path().join(FILES).join(&file.id).join(crate::disk::USAGE), serde_json::to_vec(&old).unwrap()).unwrap();
    drop(store);
    let mut store = Store::open(dir.path(), config(dir.path()).store()).unwrap();
    let report = |store: &mut Store, req: fn(Detached) -> LibraryReq, n: u32| {
        let r = store.library(ip("198.51.100.1"), &file.id, Access::View, req(Detached { file: "Shop".into(), components: vec![(NodeId(7), n)] }));
        assert_eq!(r, LibraryReply::Noted);
    };
    // Inserted 5, then an undo (4) and a redo (5): 5 in all; then one more: 6.
    for n in [5, 4, 5, 6] {
        report(&mut store, LibraryReq::ReportInserted, n);
    }
    // Detached 3: one more than the old report.
    report(&mut store, LibraryReq::ReportDetached, 3);
    let weeks = store.library_actions(&file.id).unwrap();
    let only = |w: &[WeekActions]| w.iter().map(|w| (w.component, w.insertions, w.detachments)).collect::<Vec<_>>();
    assert_eq!(only(&weeks), [(NodeId(7), 6, 1)]);
    assert_eq!(store.library_detached(&file.id).unwrap()[0].detached.components, [(NodeId(7), 3)], "the detach total shown");
    // Kept across a restart.
    Backend::stop(&mut store, Vec::new());
    drop(store);
    let mut store = Store::open(dir.path(), config(dir.path()).store()).unwrap();
    assert_eq!(store.library_actions(&file.id).unwrap(), weeks);
    // A damaged weeks file starts over instead of failing.
    std::fs::write(dir.path().join(FILES).join(&file.id).join(crate::disk::ACTIONS), b"{not json").unwrap();
    drop(store);
    let mut store = Store::open(dir.path(), config(dir.path()).store()).unwrap();
    assert!(store.library_actions(&file.id).unwrap().is_empty());
}
