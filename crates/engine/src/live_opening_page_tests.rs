//! The page a file joined from a session opens on: the one set with `page.setOpening`, else the
//! first page that isn't a divider, never just the page it was saved or published on. A link's
//! `&node=` and a spotlight still decide over it, and nobody already in the file is moved.

use figcraft_doc::{Document, NodeId, NodeKind};
use serde_json::{Value, json};

use crate::Session;
use crate::collab_live_tests::Room;
use crate::collab_tests::base;
use crate::live::{Access, Event, Peer, Presence, Role, Signal};
use crate::live_tests::{info, push, serve_as, session};

const LINK: &str = "figcraft://join?host=a:1&file=f&token=t";

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn id_of(v: &Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

/// A file of three pages, the third with a layer on it, being viewed on the third:
/// (session, pages, layer).
fn three_pages() -> (Session, [NodeId; 3], NodeId) {
    let mut s = Session::new();
    let one = s.page().unwrap();
    let two = id_of(&ex(&mut s, "page.add", json!({"name": "Two"})));
    let three = id_of(&ex(&mut s, "page.add", json!({"name": "Three"})));
    let layer = id_of(&ex(&mut s, "shape.rectangle", json!({"x": 5000, "y": 4000, "width": 40, "height": 30})));
    assert_eq!(s.page().unwrap(), three);
    (s, [one, two, three], layer)
}

/// The document a real save writes (the serializer, as publishing a saved file sends it).
fn saved(s: &Session) -> Document {
    let bytes = crate::cmd::file::file_bytes(s.ds().unwrap()).unwrap();
    figcraft_format::load_bytes(&bytes).unwrap().0
}

/// Join `doc` from a server with `link`: the joiner's session, the file in a tab of its own.
fn joined(doc: &Document, link: &str) -> Session {
    let (mut s, script) = session();
    let tabs = s.docs.len();
    s.execute("collab.join", &json!({"link": link})).unwrap();
    let (_server, id, welcome) = serve_as(doc, Access::Edit);
    push(&script, vec![Event::Welcome { info: info(Role::Guest, id), peers: vec![] }, welcome]);
    s.live_poll();
    assert!(s.live().syncing());
    assert_eq!(s.docs.len(), tabs + 1, "the joined file has a tab of its own");
    s
}

#[test]
fn a_file_saved_on_its_third_page_opens_on_the_first_for_a_joiner() {
    let (s, [one, _, three], _) = three_pages();
    let doc = saved(&s);
    assert_eq!(doc.current_page, Some(three), "the save stamped the page being viewed");
    let j = joined(&doc, LINK);
    assert_eq!(j.page().unwrap(), one, "a joiner lands on the first page");
    // Opening the saved file itself still opens where it was saved.
    assert_eq!(Session::with_document(doc).page().unwrap(), three);
}

#[test]
fn a_file_whose_opening_page_was_set_opens_on_it_for_a_joiner() {
    let (mut s, [one, _, three], _) = three_pages();
    ex(&mut s, "page.setOpening", json!({"id": three}));
    ex(&mut s, "page.select", json!({"id": one}));
    let doc = saved(&s);
    let j = joined(&doc, LINK);
    assert_eq!(j.page().unwrap(), three, "the opening page that was set");
    // Undone, the choice is gone and joiners land on the first page again.
    ex(&mut s, "edit.undo", json!({}));
    ex(&mut s, "page.select", json!({"id": three}));
    assert_eq!(joined(&saved(&s), LINK).page().unwrap(), one);
}

#[test]
fn a_link_s_layer_still_decides_the_page() {
    let (mut s, [one, two, three], layer) = three_pages();
    ex(&mut s, "page.setOpening", json!({"id": two}));
    let doc = saved(&s);
    let j = joined(&doc, &format!("{LINK}&node={}", layer.0));
    assert_eq!(j.page().unwrap(), three, "the named layer's page");
    assert_eq!(j.ds().unwrap().selection, vec![layer]);
    let j = joined(&doc, &format!("{LINK}&node={}", one.0));
    assert_eq!(j.page().unwrap(), one, "a named page");
}

#[test]
fn dividers_at_the_front_are_passed_over() {
    let mut doc = Document::new("Shared");
    let first = doc.first_page().unwrap();
    let real = doc.add_page("Real");
    doc.pages.retain(|p| *p != real);
    doc.pages.insert(1, real);
    doc.node_mut(first).unwrap().name = "---".into();
    assert!(doc.is_divider(first));
    doc.current_page = Some(first);
    assert_eq!(joined(&doc, LINK).page().unwrap(), real, "the first page that isn't a divider");
    // An opening flag on a page that became a divider since doesn't open the divider.
    if let NodeKind::Page { opening, .. } = &mut doc.node_mut(first).unwrap().kind {
        *opening = true;
    }
    assert_eq!(joined(&doc, LINK).page().unwrap(), real);
}

/// In a running session: the opening page synced to the server is where the next joiner lands,
/// and nobody already in the file moves.
#[test]
fn a_synced_opening_page_is_where_the_next_joiner_lands() {
    let mut room = Room::new(base(), 2, 11);
    let first = room.server.document().first_open_page().unwrap();
    let cover = id_of(&ex(room.s(0), "page.add", json!({"name": "Cover"})));
    room.settle();
    assert_eq!(room.server.document().current_page, Some(first));
    assert_eq!(room.s(1).page().unwrap(), first);
    ex(room.s(0), "page.setOpening", json!({"id": cover}));
    room.settle();
    room.check();
    assert_eq!(room.s(1).page().unwrap(), first, "nobody's own page moves");
    assert_eq!(joined(&room.server.document().clone(), LINK).page().unwrap(), cover);
}

/// Two people choosing different opening pages at once can leave both pages flagged; a joiner
/// lands on the choice the session took last (the synced `current_page`), not on whichever
/// flagged page comes first.
#[test]
fn concurrent_opening_page_choices_open_on_the_one_the_session_took_last() {
    let mut both_flagged = 0;
    for seed in 1..=12 {
        let mut room = Room::new(base(), 2, seed);
        let a = id_of(&ex(room.s(0), "page.add", json!({"name": "A"})));
        let b = id_of(&ex(room.s(0), "page.add", json!({"name": "B"})));
        room.settle();
        ex(room.s(0), "page.setOpening", json!({"id": a}));
        ex(room.s(1), "page.setOpening", json!({"id": b}));
        room.settle();
        room.check();
        let doc = room.server.document().clone();
        let last = doc.current_page.unwrap();
        assert!(last == a || last == b, "seed {seed}: one of the two choices");
        let flagged = |p: NodeId| matches!(doc.node(p).map(|n| &n.kind), Some(NodeKind::Page { opening: true, .. }));
        if flagged(a) && flagged(b) {
            both_flagged += 1;
        }
        assert_eq!(joined(&doc, LINK).page().unwrap(), last, "seed {seed}: the last choice");
    }
    assert!(both_flagged > 0, "the race leaves both pages flagged");
}

/// One person chooses the page the file already opens on as published (so its `current_page`
/// doesn't change), the other another page, at once: in either order the choice that reaches the
/// server last is where a joiner lands, and a save by either of them reopens on it. Also when the
/// choice is made inside a group of commands (`command.batch`, whose edits sync when it ends),
/// one that first chooses the other page and then comes back to the published one.
#[test]
fn choosing_the_published_page_against_another_wins_when_it_arrives_last() {
    let orders = [(1usize, "the published page last"), (0, "the other page last")];
    for (grouped, (last, order)) in [false, true].into_iter().flat_map(|g| orders.map(|o| (g, o))) {
        let label = format!("{order}{}", if grouped { ", in a group" } else { "" });
        let mut room = Room::new(base(), 2, 3);
        let published = room.server.document().current_page.unwrap();
        let other = id_of(&ex(room.s(0), "page.add", json!({"name": "Other"})));
        room.settle();
        assert_eq!(room.server.document().current_page, Some(published), "{label}: unchanged by page.add");
        ex(room.s(0), "page.setOpening", json!({"id": other}));
        if grouped {
            let commands = json!([
                {"command": "page.setOpening", "params": {"id": other}},
                {"command": "page.setOpening", "params": {"id": published}},
            ]);
            ex(room.s(1), "command.batch", json!({"label": "Choose", "commands": commands}));
        } else {
            ex(room.s(1), "page.setOpening", json!({"id": published}));
        }
        room.send_up(1 - last);
        room.send_up(last);
        room.settle();
        room.check();
        let want = if last == 1 { published } else { other };
        let doc = room.server.document().clone();
        let flagged = |p: NodeId| matches!(doc.node(p).map(|n| &n.kind), Some(NodeKind::Page { opening: true, .. }));
        assert!(flagged(published) && flagged(other), "{label}: the race leaves both flagged");
        assert_eq!(joined(&doc, LINK).page().unwrap(), want, "{label}: a joiner lands on the last choice");
        for i in 0..2 {
            assert_eq!(Session::with_document(saved(room.s(i))).page().unwrap(), want, "{label}: person {i}'s save reopens on it");
        }
        // The last choice undone, in one step, gives back the one before it: its flag and the
        // current page it had set.
        let earlier = if last == 1 { other } else { published };
        let depth = room.s(last).undo_depth().0;
        assert_eq!(room.s(last).execute("edit.undo", &json!({})).unwrap()["undone"], true);
        assert_eq!(room.s(last).undo_depth().0 + 1, depth, "{label}: one step");
        room.settle();
        room.check();
        let doc = room.server.document().clone();
        let flagged = |p: NodeId| matches!(doc.node(p).map(|n| &n.kind), Some(NodeKind::Page { opening: true, .. }));
        assert_eq!(doc.current_page, Some(earlier), "{label}: undo restores the current page before it");
        assert!(flagged(earlier) && !flagged(want), "{label}: and the earlier choice alone");
        assert_eq!(joined(&doc, LINK).page().unwrap(), earlier, "{label}: a joiner lands on it");
    }
}

/// A group of commands that chooses the published page and then fails is rolled back: nothing of
/// it reaches the server, the current page included.
#[test]
fn a_failed_group_choosing_the_published_page_changes_nothing_on_the_server() {
    let mut room = Room::new(base(), 2, 5);
    let published = room.server.document().current_page.unwrap();
    ex(room.s(0), "page.add", json!({"name": "Other"}));
    room.settle();
    let before = room.server.document().clone();
    let commands = json!([
        {"command": "page.setOpening", "params": {"id": published}},
        {"command": "node.set", "params": {"id": 987_654_321u64, "props": {"name": "not there"}}},
    ]);
    assert!(room.s(1).execute("command.batch", &json!({"label": "Choose", "commands": commands})).is_err());
    room.settle();
    room.check();
    assert_eq!(*room.server.document(), before, "the server's file is as it was");
    assert_eq!(room.server.document().current_page, Some(published));
    assert_eq!(room.s(1).doc().unwrap().current_page, Some(published), "and so is the person's");
}

/// Choosing the published page goes to the server as one batch with the flag: when the server
/// refuses that batch nothing of it stays, and undoing an accepted one gives back the file as it was.
#[test]
fn choosing_the_published_page_is_refused_or_undone_as_a_whole() {
    let mut room = Room::new(base(), 2, 9);
    let published = room.server.document().current_page.unwrap();
    let (frame, rect) = crate::collab_live_tests::frame_and_rect(room.server.document());
    let before = room.server.document().clone();
    // Person 1 deletes the frame; person 0, before hearing of it, chooses the opening page and
    // renames a layer inside the frame in one group: the server refuses the whole group.
    ex(room.s(1), "edit.delete", json!({"ids": [frame]}));
    room.send_up(1);
    let commands = json!([
        {"command": "page.setOpening", "params": {"id": published}},
        {"command": "node.set", "params": {"id": rect, "props": {"name": "Too late"}}},
    ]);
    ex(room.s(0), "command.batch", json!({"label": "Choose", "commands": commands}));
    room.settle();
    room.check();
    let doc = room.server.document().clone();
    let flagged = |d: &Document, p: NodeId| matches!(d.node(p).map(|n| &n.kind), Some(NodeKind::Page { opening: true, .. }));
    assert!(!flagged(&doc, published), "the refused choice left no flag");
    assert_eq!(doc.current_page, before.current_page, "nor a current page of its own");
    assert!(!doc.contains(frame), "the other person's edit stands");
    // Accepted this time; undone, the file is as it was.
    let before = room.server.document().clone();
    ex(room.s(0), "page.setOpening", json!({"id": published}));
    room.settle();
    assert!(flagged(room.server.document(), published));
    assert_eq!(room.s(0).execute("edit.undo", &json!({})).unwrap()["undone"], true);
    room.settle();
    room.check();
    assert_eq!(*room.server.document(), before, "undo gives back the file as it was");
}

#[test]
fn a_spotlight_still_takes_a_joiner_to_the_presenter_s_page() {
    let (mut s, [_, two, three], _) = three_pages();
    ex(&mut s, "page.setOpening", json!({"id": three}));
    let doc = saved(&s);
    let (mut j, script) = session();
    j.execute("collab.join", &json!({"link": LINK})).unwrap();
    let (_server, id, welcome) = serve_as(&doc, Access::Edit);
    let hana = Peer { client_id: id + 1, name: "Hana".into(), color: "#9747FF".into() };
    push(&script, vec![Event::Welcome { info: info(Role::Guest, id), peers: vec![hana] }, welcome, Event::Signal(id, Signal::ready())]);
    j.live_poll();
    assert_eq!(j.page().unwrap(), three, "on the opening page first");
    let viewport = Some((two, 0.0, 0.0, 600.0, 400.0));
    push(&script, vec![Event::Signal(id + 1, Signal::spotlight(true)), Event::Presence(id + 1, Presence { viewport, ..Default::default() })]);
    j.live_poll();
    j.live_sync();
    assert_eq!(j.live().follow, Some(id + 1));
    assert_eq!(j.page().unwrap(), two, "the spotlighter's page");
}
