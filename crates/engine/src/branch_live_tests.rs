//! Branches of a file in a live session: the branch stays with its author and makes ids in their
//! own client space; merging is one synced edit (and one step of the author's undo history) that
//! everyone receives; peers' edits on main while the branch is open merge against the branch's own
//! base, and conflicts with them resolve as offline; update from main takes them in; a view link
//! and a comment link still refuse merging; a branch made outside the session that adds layers,
//! styles, variables or comments merges under new ids in the merging person's own space. Plus a
//! fuzz test with random real commands, on branches made in and outside the session.

use std::sync::{Arc, Mutex};

use figcraft_collab::sim::Rng;
use figcraft_doc::ids::{COLLECTION_ID_PREFIX, STYLE_ID_PREFIX, VARIABLE_ID_PREFIX, id_number, id_space, space_of};
use figcraft_doc::{Document, NodeGuid, NodeId};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::branch_tests::{base_with_lists, random_edit};
use crate::collab_live_tests::{Room, frame_and_rect};
use crate::collab_tests::base;
use crate::live::{Access, COMMENT_ONLY, Event, Role, VIEW_ONLY};
use crate::live_tests::{Script, info, push, relay, serve_as, session};

fn ok(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn me(s: &Session) -> u32 {
    s.live().client().unwrap().id()
}

fn version_names(s: &mut Session) -> Vec<String> {
    ok(s, "version.list", json!({})).as_array().unwrap().iter().map(|v| v["name"].as_str().unwrap().to_string()).collect()
}

/// The conflict keys of branch `id`'s review.
fn conflict_keys(s: &mut Session, id: &str) -> Vec<String> {
    let review = ok(s, "branch.review", json!({"id": id}));
    review["conflicts"].as_array().unwrap().iter().map(|c| c["key"].as_str().unwrap().to_string()).collect()
}

#[test]
fn a_branch_merges_into_the_session_as_one_synced_edit() {
    let mut room = Room::new(base(), 2, 7);
    let (f, r) = frame_and_rect(room.server.document());
    let you = me(room.s(0));
    let id = ok(room.s(0), "branch.create", json!({"name": "Explore"}))["id"].as_str().unwrap().to_string();
    // On the branch tab: a recolour, a new layer and a new style.
    ok(room.s(0), "fill.set", json!({"ids": [r], "color": "#FF0000"}));
    let made = NodeId(ok(room.s(0), "shape.rectangle", json!({"x": 900, "y": 900, "width": 10, "height": 10}))["id"].as_u64().unwrap());
    assert_eq!(space_of(made.0), you, "the branch makes ids in your own client space");
    ok(room.s(0), "style.create", json!({"type": "paint", "name": "Brand", "from": r}));
    room.settle();
    assert!(!room.server.document().contains(made), "the branch stays with its author");
    // Someone else edits the main file meanwhile.
    ok(room.s(1), "node.set", json!({"id": f, "props": {"name": "Renamed by a peer"}}));
    room.settle();
    assert_eq!(conflict_keys(room.s(0), &id), Vec::<String>::new());
    assert_eq!(ok(room.s(0), "branch.merge", json!({"id": id}))["merged"], true);
    room.settle();
    room.check();
    let doc = room.server.document();
    assert!(doc.contains(made), "everyone has the merge");
    assert_eq!(doc.node(f).unwrap().name, "Renamed by a peer", "the peer's edit stays");
    assert!(doc.styles.iter().any(|st| st.name == "Brand"));
    assert_ne!(doc.node(r).unwrap().fills, base().node(r).unwrap().fills);
    // The merge is one step of the author's own undo history.
    ok(room.s(0), "edit.undo", json!({}));
    room.settle();
    room.check();
    assert!(!room.server.document().contains(made));
    assert_eq!(room.server.document().node(f).unwrap().name, "Renamed by a peer");
}

#[test]
fn conflicts_with_peers_resolve_as_offline() {
    let mut room = Room::new(base(), 2, 3);
    let (f, r) = frame_and_rect(room.server.document());
    let r2 = room.server.document().node(f).unwrap().children[1];
    let id = ok(room.s(0), "branch.create", json!({}))["id"].as_str().unwrap().to_string();
    ok(room.s(0), "node.set", json!({"id": r, "props": {"name": "Kept on the branch"}}));
    ok(room.s(0), "node.set", json!({"id": r2, "props": {"opacity": 0.5}}));
    // A peer deletes the layer the branch edited and sets the same property another way.
    ok(room.s(1), "edit.delete", json!({"ids": [r]}));
    ok(room.s(1), "node.set", json!({"id": r2, "props": {"opacity": 0.2}}));
    room.settle();
    let keys = conflict_keys(room.s(0), &id);
    let mut want = vec![format!("{r}/layer"), format!("{r2}/opacity")];
    want.sort();
    let mut got = keys.clone();
    got.sort();
    assert_eq!(got, want);
    assert!(room.s(0).execute("branch.merge", &json!({"id": id})).is_err(), "conflicts first");
    // The branch's edits win the deletion, main wins the opacity.
    let picks: Map<String, Value> = keys.iter().map(|k| (k.clone(), json!(if k.ends_with("/layer") { "branch" } else { "main" }))).collect();
    ok(room.s(0), "branch.merge", json!({"id": id, "resolutions": picks}));
    room.settle();
    room.check();
    let doc = room.server.document();
    assert_eq!(doc.node(r).map(|n| n.name.as_str()), Some("Kept on the branch"), "the deleted layer is back, with the branch's edit");
    assert_eq!(doc.node(r2).unwrap().opacity, 0.2);
}

#[test]
fn update_from_main_takes_in_peers_edits_and_shows_in_the_branch_history() {
    let mut room = Room::new(base(), 2, 5);
    let (f, r) = frame_and_rect(room.server.document());
    let id = ok(room.s(0), "branch.create", json!({}))["id"].as_str().unwrap().to_string();
    ok(room.s(0), "node.set", json!({"id": r, "props": {"name": "Branch"}}));
    ok(room.s(1), "node.set", json!({"id": f, "props": {"name": "Peer 1"}}));
    room.settle();
    assert_eq!(ok(room.s(0), "branch.updateFromMain", json!({}))["updated"], true);
    assert_eq!(room.s(0).doc().unwrap().node(f).unwrap().name, "Peer 1", "the branch tab has the peer's edit");
    assert_eq!(version_names(room.s(0)), ["Branch created", "Updated from main"]);
    // The new base is main as it was then: a later peer edit is main's change, not a conflict.
    ok(room.s(1), "node.set", json!({"id": f, "props": {"name": "Peer 2"}}));
    room.settle();
    assert_eq!(conflict_keys(room.s(0), &id), Vec::<String>::new());
    ok(room.s(0), "branch.merge", json!({}));
    room.settle();
    room.check();
    let doc = room.server.document();
    assert_eq!((doc.node(f).unwrap().name.as_str(), doc.node(r).unwrap().name.as_str()), ("Peer 2", "Branch"));
}

/// Layers main deleted before the branch was made and restored after (branch never held them,
/// so no branch tombstone knows their tokens): updating the branch from main brings them in
/// with their source tokens — the explicit zero stays zero and the minted token is exact — in
/// the author's branch, on the server's copy a peer opens, and not derived anywhere on the way.
#[test]
fn update_from_main_keeps_tokens_of_layers_the_branch_never_held() {
    let mut initial = base();
    let (f, zero_layer) = frame_and_rect(&initial);
    let minted_layer = initial.node(f).unwrap().children[1];
    initial.node_mut(zero_layer).unwrap().guid = NodeGuid::ZERO;
    let minted = initial.node(minted_layer).unwrap().guid;
    assert!(!minted.is_zero(), "two known tokens to track");
    let mut room = Room::new(initial, 2, 37);
    room.settle();
    ok(room.s(0), "edit.delete", json!({"ids": [zero_layer, minted_layer]}));
    room.settle();
    let main0 = room.s(0).active;
    let id = ok(room.s(0), "branch.create", json!({}))["id"].as_str().unwrap().to_string();
    ok(room.s(0), "doc.switch", json!({"index": main0}));
    // Main restores both layers; the branch (made without them) updates from main.
    assert_eq!(ok(room.s(0), "edit.undo", json!({}))["undone"], true);
    room.settle();
    assert_eq!(room.server.document().node(zero_layer).unwrap().guid, NodeGuid::ZERO, "main restored the zero");
    assert_eq!(room.server.document().node(minted_layer).unwrap().guid, minted, "main restored the minted token");
    assert_eq!(ok(room.s(0), "branch.updateFromMain", json!({"id": id}))["updated"], true);
    room.settle();
    room.check();
    ok(room.s(0), "branch.open", json!({"id": id}));
    assert_eq!(room.s(0).doc().unwrap().node(zero_layer).unwrap().guid, NodeGuid::ZERO, "the author's branch head kept the explicit zero");
    assert_eq!(room.s(0).doc().unwrap().node(minted_layer).unwrap().guid, minted, "and the minted token");
    ok(room.s(1), "branch.open", json!({"id": id}));
    assert_eq!(room.s(1).doc().unwrap().node(zero_layer).unwrap().guid, NodeGuid::ZERO, "the server's branch copy kept the zero");
    assert_eq!(room.s(1).doc().unwrap().node(minted_layer).unwrap().guid, minted, "and the minted token");
}

#[test]
fn view_and_comment_links_still_refuse_merging() {
    for (access, reason) in [(Access::View, VIEW_ONLY), (Access::Comment, COMMENT_ONLY)] {
        let (mut s, script) = session();
        s.execute("collab.join", &json!({"link": "figcraft://join?host=a:1&file=f&token=t"})).unwrap();
        let mut doc = Document::new("Shared");
        let page = doc.first_page().unwrap();
        let card = doc.create(page, figcraft_doc::NodeKind::Rectangle, "Card", 0.0, 0.0, 10.0, 10.0).unwrap();
        let (_server, id, welcome) = serve_as(&doc, access);
        let mut you = info(Role::Guest, id);
        you.access = access;
        push(&script, vec![Event::Welcome { info: you, peers: vec![] }, welcome]);
        s.live_poll();
        assert_eq!(s.active_read_only(), Some(reason));
        // The branch is yours to edit; merging it would edit the file you may only view or
        // comment on.
        ok(&mut s, "branch.create", json!({}));
        ok(&mut s, "node.set", json!({"id": card, "props": {"name": "Mine"}}));
        ok(&mut s, "branch.updateFromMain", json!({}));
        match s.execute("branch.merge", &json!({})) {
            Err(crate::EngineError::Disabled(_, why)) => assert_eq!(why, reason),
            other => panic!("expected a refusal, got {other:?}"),
        }
        assert!(script.lock().unwrap().msgs.is_empty(), "nothing was sent");
    }
}

#[test]
fn a_branch_made_outside_the_session_merges_its_edits_and_new_layers() {
    let (mut s, script) = session();
    let r = NodeId(ok(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 50, "height": 50}))["id"].as_u64().unwrap());
    let edits = ok(&mut s, "branch.create", json!({"name": "Edits"}))["id"].as_str().unwrap().to_string();
    ok(&mut s, "node.set", json!({"id": r, "props": {"name": "Edited before the session"}}));
    ok(&mut s, "doc.switch", json!({"index": 0}));
    let adds = ok(&mut s, "branch.create", json!({"name": "Adds"}))["id"].as_str().unwrap().to_string();
    let offline = NodeId(ok(&mut s, "shape.ellipse", json!({"x": 90, "y": 0, "width": 20, "height": 20}))["id"].as_u64().unwrap());
    ok(&mut s, "doc.switch", json!({"index": 0}));
    s.execute("collab.host", &json!({})).unwrap();
    let (mut server, id, welcome) = serve_as(s.doc().unwrap(), Access::Edit);
    push(&script, vec![welcome]);
    s.live_poll();
    assert!(s.live().syncing());
    assert_ne!(space_of(offline.0), me(&s), "the branch made its layer in another id space");
    // Edits of layers everyone has go through, and so does the new layer: under an id in your
    // own space, which the server takes.
    ok(&mut s, "branch.merge", json!({"id": edits}));
    ok(&mut s, "branch.merge", json!({"id": adds}));
    let answers = relay(&script, &mut server, id);
    push(&script, answers);
    s.live_poll();
    let doc = server.document();
    assert_eq!(doc.node(r).unwrap().name, "Edited before the session");
    assert!(!doc.contains(offline));
    let ellipse = doc.nodes().find(|n| matches!(n.kind, figcraft_doc::NodeKind::Ellipse { .. })).expect("the ellipse merged");
    assert_eq!(space_of(ellipse.id.0), me(&s));
    assert!(*s.doc().unwrap() == *doc);
}

/// A branch of `main` made outside any session: a frame with a pinned comment and a prototype
/// link to it, a component and an instance of it, a new variable collection with a variable bound
/// to a new layer, and a style from that layer.
fn offline_branch_that_adds_everything(main: &Document) -> figcraft_format::Branch {
    let (mut o, uid) = offline_branch_session(main);
    ok(&mut o, "doc.switch", json!({"index": 0}));
    crate::branches::current(&o, uid).remove(0)
}

/// [`offline_branch_that_adds_everything`] in a session of its own, its tab shown: (the session,
/// the main file's tab uid).
fn offline_branch_session(main: &Document) -> (Session, u64) {
    let mut o = Session::with_document(main.clone());
    let uid = o.ds().unwrap().uid;
    ok(&mut o, "branch.create", json!({"name": "Made offline"}));
    let frame = ok(&mut o, "frame.create", json!({"x": 900, "y": 0, "width": 200, "height": 160, "name": "Offline screen"}))["id"].clone();
    let card =
        ok(&mut o, "shape.rectangle", json!({"x": 920, "y": 20, "width": 60, "height": 40, "parent": frame, "name": "Offline card"}))["id"].clone();
    ok(&mut o, "variable.createCollection", json!({"name": "Offline brand"}));
    ok(&mut o, "variable.create", json!({"collection": "Offline brand", "name": "accent", "type": "color", "value": "#AA3355"}));
    ok(&mut o, "style.create", json!({"type": "paint", "name": "Offline accent", "from": card}));
    let swatch =
        ok(&mut o, "shape.rectangle", json!({"x": 1000, "y": 20, "width": 40, "height": 40, "parent": frame, "name": "Offline swatch"}))["id"]
            .clone();
    ok(&mut o, "variable.bind", json!({"ids": [swatch], "field": "fill", "variable": "accent"}));
    let tile = ok(&mut o, "frame.create", json!({"x": 900, "y": 300, "width": 80, "height": 80, "name": "Offline tile"}))["id"].clone();
    let comp = ok(&mut o, "component.create", json!({"ids": [tile]}))["id"].clone();
    ok(&mut o, "instance.create", json!({"component": comp, "x": 1100, "y": 300}));
    let link = ok(&mut o, "shape.rectangle", json!({"x": 1100, "y": 0, "width": 40, "height": 40, "name": "Offline link"}))["id"].clone();
    ok(&mut o, "proto.interaction.add", json!({"id": link, "dest": frame}));
    ok(&mut o, "comment.add", json!({"x": 950, "y": 100, "text": "Made offline", "anchor": frame}));
    (o, uid)
}

#[test]
fn an_offline_branch_that_adds_layers_styles_variables_and_comments_merges_into_a_session() {
    let mut room = Room::new(base(), 3, 13);
    room.settle();
    // Person 1 brings a branch made while the file was outside the session.
    let branch = offline_branch_that_adds_everything(room.s(1).doc().unwrap());
    let (id, theirs) = (branch.id.clone(), branch.client);
    room.s(1).ds_mut().unwrap().branches_mut().push(branch);
    let you = me(room.s(1));
    assert_ne!(theirs, you, "the branch's ids are in another space");
    // Someone edits main meanwhile.
    let (f, _) = frame_and_rect(room.server.document());
    ok(room.s(2), "node.set", json!({"id": f, "props": {"name": "Renamed by a peer"}}));
    room.settle();
    let before = room.server.document().clone();
    assert_eq!(ok(room.s(1), "branch.merge", json!({"id": id}))["merged"], true);
    room.settle();
    room.check();
    let doc = room.server.document().clone();
    let named = |name: &str| doc.nodes().find(|n| n.name == name).unwrap_or_else(|| panic!("{name} merged"));
    let (screen, card, link, tile) = (named("Offline screen"), named("Offline card"), named("Offline link"), named("Offline tile"));
    for n in doc.nodes().filter(|n| !before.contains(n.id)) {
        assert_eq!(space_of(n.id.0), you, "{} has an id in the merging person's space", n.name);
    }
    // Parents, the instance's main, the binding, the style, the prototype link and the comment
    // follow the new ids.
    assert_eq!(card.parent, Some(screen.id));
    assert!(doc.nodes().any(|n| matches!(&n.kind, figcraft_doc::NodeKind::Instance { component, .. } if *component == tile.id)));
    let var = doc.variables.variables.iter().find(|v| v.name == "accent").expect("the variable merged");
    let coll = doc.variables.collections.iter().find(|c| c.name == "Offline brand").expect("the collection merged");
    assert_eq!(id_space(&var.id, VARIABLE_ID_PREFIX), you);
    assert_eq!(id_space(&coll.id, COLLECTION_ID_PREFIX), you);
    assert_eq!(var.collection, coll.id);
    assert!(coll.modes.iter().all(|m| m.id.starts_with(&format!("{}/", coll.id))), "{:?}", coll.modes);
    assert!(var.values.keys().all(|m| coll.modes.iter().any(|cm| cm.id == *m)), "the values follow the collection's modes");
    let swatch = serde_json::to_string(named("Offline swatch")).unwrap();
    assert!(swatch.contains(&format!("\"{}\"", var.id)), "the binding follows: {swatch}");
    let style = doc.styles.iter().find(|st| st.name == "Offline accent").expect("the style merged");
    assert_eq!(id_space(&style.id, STYLE_ID_PREFIX), you);
    assert_eq!(card.styles.fill.as_deref(), Some(style.id.as_str()), "the style link follows");
    let actions = serde_json::to_string(&link.interactions).unwrap();
    assert!(actions.contains(&screen.id.0.to_string()), "{actions}");
    let comment = doc.comments.iter().find(|c| c.first.text == "Made offline").expect("the comment merged");
    assert_eq!(space_of(comment.id), you);
    assert_eq!(comment.anchor, Some(screen.id));
    assert_eq!(doc.node(f).unwrap().name, "Renamed by a peer", "the peer's edit stays");
    assert!(doc.validate().is_empty(), "{:?}", doc.validate());
    // One step of the author's undo history takes it back, for everyone.
    ok(room.s(1), "edit.undo", json!({}));
    room.settle();
    room.check();
    let undone = room.server.document();
    assert!(!undone.contains(screen.id) && !undone.contains(card.id));
    assert!(undone.styles.iter().all(|st| st.name != "Offline accent"));
    assert!(undone.variables.variables.iter().all(|v| v.name != "accent"));
    assert!(undone.comments.iter().all(|c| c.first.text != "Made offline"));
    assert_eq!(undone.node(f).unwrap().name, "Renamed by a peer");
}

/// A branch of `main` made outside any session, with its tab shown: (the session, main's tab uid).
fn offline_session(main: &Document) -> (Session, u64) {
    let mut o = Session::with_document(main.clone());
    let uid = o.ds().unwrap().uid;
    ok(&mut o, "branch.create", json!({"name": "Made offline"}));
    (o, uid)
}

/// Bring the branch of `o`'s file to person `i`'s copy of the session file → its id.
fn bring(room: &mut Room, i: usize, o: &Session, uid: u64) -> String {
    let branch = crate::branches::current(o, uid).remove(0);
    let id = branch.id.clone();
    room.s(i).ds_mut().unwrap().branches_mut().push(branch);
    id
}

#[test]
fn renaming_an_offline_branchs_ids_leaves_names_text_comments_variables_and_plugin_data_alone() {
    let mut room = Room::new(base(), 2, 17);
    room.settle();
    let (mut o, uid) = offline_session(room.s(1).doc().unwrap());
    let frame = NodeId(ok(&mut o, "frame.create", json!({"x": 900, "y": 0, "width": 100, "height": 100, "name": "Offline"}))["id"].as_u64().unwrap());
    ok(&mut o, "style.create", json!({"type": "paint", "name": "Tone", "from": frame}));
    let style = o.doc().unwrap().styles.iter().find(|st| st.name == "Tone").unwrap().id.clone();
    // Content that reads like the ids about to be renamed.
    let said = format!("{} {style}", frame.0);
    ok(&mut o, "shape.rectangle", json!({"x": 900, "y": 200, "width": 10, "height": 10, "name": frame.0.to_string()}));
    let named = NodeId(ok(&mut o, "shape.rectangle", json!({"x": 920, "y": 200, "width": 10, "height": 10, "name": style}))["id"].as_u64().unwrap());
    ok(&mut o, "text.create", json!({"text": said, "x": 900, "y": 300}));
    ok(&mut o, "comment.add", json!({"x": 950, "y": 50, "text": said, "anchor": frame}));
    ok(&mut o, "variable.createCollection", json!({"name": "Words"}));
    ok(&mut o, "variable.create", json!({"collection": "Words", "name": "said", "type": "string", "value": said}));
    o.doc_mut().unwrap().node_mut(named).unwrap().plugin_data.insert("ids".into(), said.clone());
    ok(&mut o, "doc.switch", json!({"index": 0}));
    let id = bring(&mut room, 1, &o, uid);
    ok(room.s(1), "branch.merge", json!({"id": id}));
    room.settle();
    room.check();
    let doc = room.server.document();
    let screen = doc.nodes().find(|n| n.name == "Offline").unwrap();
    assert_ne!(screen.id, frame, "the frame has a new id");
    assert!(doc.styles.iter().all(|st| st.id != style), "the style has a new id");
    assert!(doc.nodes().any(|n| n.name == frame.0.to_string()), "a name like a layer id stays");
    let like_style = doc.nodes().find(|n| n.name == style).expect("a name like a style id stays");
    assert_eq!(like_style.plugin_data.get("ids"), Some(&said), "plugin data stays");
    let text = doc.nodes().find(|n| matches!(n.kind, figcraft_doc::NodeKind::Text(_)) && !base().contains(n.id)).unwrap();
    assert!(serde_json::to_string(&text.kind).unwrap().contains(&said), "text stays");
    let comment = doc.comments.iter().find(|c| c.anchor == Some(screen.id)).expect("the comment's pin follows");
    assert_eq!(comment.first.text, said, "the comment's text stays");
    let var = doc.variables.variables.iter().find(|v| v.name == "said").unwrap();
    assert!(var.values.values().all(|v| *v == figcraft_doc::VariableValue::String(said.clone())), "{:?}", var.values);
}

#[test]
fn an_offline_branch_in_the_merging_persons_own_space_takes_ids_above_the_window() {
    // Merged as it is, or first updated from main in the session (which takes its base from the
    // session) and edited further; with the layer main made under the same id deleted, or kept.
    for (update, keep) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut room = Room::new(base(), 2, 19);
        room.settle();
        let you = me(room.s(0));
        // You make a layer on main (and delete it): its id was used in the session.
        let gone = NodeId(
            ok(room.s(0), "shape.rectangle", json!({"x": 700, "y": 700, "width": 10, "height": 10, "name": "On main"}))["id"].as_u64().unwrap(),
        );
        if !keep {
            ok(room.s(0), "edit.delete", json!({"ids": [gone]}));
        }
        room.settle();
        // A branch made outside the session from the file as it was, in the same id space as
        // yours: its first layer and style take the very numbers main used.
        let (mut o, uid) = offline_session(&base());
        let made =
            NodeId(ok(&mut o, "shape.ellipse", json!({"x": 800, "y": 0, "width": 20, "height": 20, "name": "Same space"}))["id"].as_u64().unwrap());
        ok(&mut o, "style.create", json!({"type": "paint", "name": "Same space", "from": made}));
        assert_eq!(space_of(made.0), you, "the branch made its ids in your space");
        assert_eq!(made, gone, "and the same id main deleted");
        // A version of the branch as it was made, with those ids.
        ok(&mut o, "file.saveVersion", json!({"name": "As made offline"}));
        ok(&mut o, "doc.switch", json!({"index": 0}));
        let id = bring(&mut room, 0, &o, uid);
        let floor = gone.0 + (1 << 24);
        if update {
            assert_eq!(ok(room.s(0), "branch.updateFromMain", json!({"id": id}))["updated"], true, "update {update}");
            ok(room.s(0), "branch.open", json!({"id": id}));
            let doc = room.s(0).doc().unwrap().clone();
            let renamed = doc.nodes().find(|n| n.name == "Same space").unwrap().id;
            assert!(renamed.0 >= floor, "updating gave it an id above the window: {renamed}");
            let later = NodeId(
                ok(room.s(0), "shape.rectangle", json!({"x": 0, "y": 800, "width": 10, "height": 10, "name": "Later"}))["id"].as_u64().unwrap(),
            );
            assert!(space_of(later.0) == you && later.0 >= floor, "the branch goes on above the window: {later}");
            // Restoring the version saved before the update brings back what the branch added
            // as additions, never under the id main used (and may still have).
            let versions = ok(room.s(0), "version.list", json!({}));
            let saved = versions.as_array().unwrap().iter().find(|v| v["name"] == "As made offline").unwrap()["id"].clone();
            ok(room.s(0), "version.restore", json!({"id": saved}));
            let restored = room.s(0).doc().unwrap().nodes().find(|n| n.name == "Same space").unwrap().id;
            assert!(restored != gone && restored.0 >= floor, "keep {keep}: the restored layer is above the window: {restored}");
            let after = NodeId(ok(room.s(0), "shape.rectangle", json!({"x": 0, "y": 850, "width": 10, "height": 10}))["id"].as_u64().unwrap());
            assert!(after.0 > restored.0, "keep {keep}: the restored branch goes on above it: {after}");
            // The version keeps its design as saved, from before main's layer: review shows the
            // branch without that layer (as with anything else the update brought in) and the
            // restored layer as one of its own, never as an edit of main's.
            assert!(!room.s(0).doc().unwrap().contains(gone), "keep {keep}: the version is as saved");
            let review = ok(room.s(0), "branch.review", json!({"id": id}));
            let layers = review["branch"]["layers"].as_array().unwrap();
            let change = |n: NodeId| layers.iter().find(|l| l["id"] == json!(n.0)).map(|l| l["change"].as_str().unwrap().to_string());
            assert_eq!(change(gone).as_deref(), keep.then_some("removed"), "keep {keep}: {layers:?}");
            assert_eq!(change(restored).as_deref(), Some("added"), "keep {keep}: {layers:?}");
        }
        let before = room.server.document().clone();
        ok(room.s(0), "branch.merge", json!({"id": id}));
        room.settle();
        room.check();
        let doc = room.server.document().clone();
        let ellipse = doc.nodes().find(|n| n.name == "Same space").unwrap();
        assert_ne!(ellipse.id, gone);
        assert!(ellipse.id.0 >= floor, "update {update}: {} is above the window", ellipse.id);
        // Main's own layer under that id is never taken for the branch's: it stays as it was
        // (unless the restored version, from before it, removed it on the branch).
        let on_main = doc.node(gone);
        assert_eq!(on_main.is_some(), keep && !update, "update {update} keep {keep}");
        if let Some(n) = on_main {
            assert_eq!(n, before.node(gone).unwrap(), "update {update}: main's layer stays as it was");
            assert_eq!(n.name, "On main");
        }
        let style = doc.styles.iter().find(|st| st.name == "Same space").unwrap();
        assert!(id_number(&style.id, STYLE_ID_PREFIX).is_some_and(|n| n >= floor), "update {update}: {}", style.id);
        for n in doc.ids().filter(|n| !before.contains(*n)) {
            assert_eq!(space_of(n.0), you);
            assert!(n.0 >= floor, "update {update}: {n} is above the window");
        }
        // A later branch made in the session starts above what the merge brought in, even once
        // the merge is undone.
        ok(room.s(0), "edit.undo", json!({}));
        room.settle();
        ok(room.s(0), "branch.create", json!({}));
        let next = NodeId(ok(room.s(0), "shape.rectangle", json!({"x": 0, "y": 900, "width": 10, "height": 10}))["id"].as_u64().unwrap());
        assert!(next.0 > ellipse.id.0, "update {update} keep {keep}: {next} is above {}", ellipse.id);
    }
}

#[test]
fn updating_an_offline_branch_leaves_its_saved_versions_designs_as_they_were() {
    let mut room = Room::new(base(), 2, 41);
    room.settle();
    let (_, r) = frame_and_rect(&base());
    let (mut o, uid) = offline_session(&base());
    ok(&mut o, "shape.ellipse", json!({"x": 900, "y": 0, "width": 20, "height": 20, "name": "Added"}));
    ok(&mut o, "file.saveVersion", json!({"name": "Before main changed"}));
    ok(&mut o, "doc.switch", json!({"index": 0}));
    let id = bring(&mut room, 0, &o, uid);
    // Main recolours a layer the version has, then the branch is updated from main.
    ok(room.s(0), "fill.set", json!({"ids": [r], "color": "#FF0000"}));
    room.settle();
    ok(room.s(0), "branch.updateFromMain", json!({"id": id}));
    ok(room.s(0), "branch.open", json!({"id": id}));
    // Independently built documents mint their own tokens; what is compared is the design.
    let expected = base().node(r).cloned().unwrap();
    let as_in_base = |n: &figcraft_doc::Node| {
        let mut n = n.clone();
        n.guid = expected.guid;
        n
    };
    assert_ne!(Some(&as_in_base(room.s(0).doc().unwrap().node(r).unwrap())), Some(&expected), "the branch has main's colour");
    let versions = ok(room.s(0), "version.list", json!({}));
    let saved = versions.as_array().unwrap().iter().find(|v| v["name"] == "Before main changed").unwrap()["id"].clone();
    ok(room.s(0), "version.restore", json!({"id": saved}));
    assert_eq!(Some(&as_in_base(room.s(0).doc().unwrap().node(r).unwrap())), Some(&expected), "the version keeps the colour it was saved with");
}

#[test]
fn a_layer_keeps_one_id_and_its_comment_across_an_offline_branchs_versions() {
    let mut room = Room::new(base(), 2, 37);
    room.settle();
    let (mut o, uid) = offline_session(&base());
    let card = NodeId(ok(&mut o, "shape.rectangle", json!({"x": 900, "y": 0, "width": 40, "height": 40, "name": "Card"}))["id"].as_u64().unwrap());
    ok(&mut o, "file.saveVersion", json!({"name": "With the card"}));
    ok(&mut o, "comment.add", json!({"x": 910, "y": 10, "text": "On the card", "anchor": card}));
    ok(&mut o, "doc.switch", json!({"index": 0}));
    let id = bring(&mut room, 0, &o, uid);
    ok(room.s(0), "branch.updateFromMain", json!({"id": id}));
    ok(room.s(0), "branch.open", json!({"id": id}));
    let card = room.s(0).doc().unwrap().nodes().find(|n| n.name == "Card").unwrap().id;
    let pinned = |s: &mut Session| s.doc().unwrap().comments.iter().find(|c| c.first.text == "On the card").and_then(|c| c.anchor);
    assert_eq!(pinned(room.s(0)), Some(card));
    // The version has the card under the id the branch gave it: its comment stays on it.
    let versions = ok(room.s(0), "version.list", json!({}));
    let saved = versions.as_array().unwrap().iter().find(|v| v["name"] == "With the card").unwrap()["id"].clone();
    ok(room.s(0), "version.restore", json!({"id": saved}));
    let doc = room.s(0).doc().unwrap();
    assert_eq!(doc.nodes().filter(|n| n.name == "Card").map(|n| n.id).collect::<Vec<_>>(), [card], "one card, under one id");
    assert_eq!(pinned(room.s(0)), Some(card), "the comment stays on the card");
    ok(room.s(0), "branch.merge", json!({"id": id}));
    room.settle();
    room.check();
    let doc = room.server.document();
    let merged = doc.nodes().find(|n| n.name == "Card").unwrap().id;
    assert_eq!(doc.comments.iter().find(|c| c.first.text == "On the card").and_then(|c| c.anchor), Some(merged), "and merges on it");
}

#[test]
fn a_pattern_fill_on_a_text_range_follows_its_source_layers_new_id() {
    let mut room = Room::new(base(), 2, 31);
    room.settle();
    let (mut o, uid) = offline_session(&base());
    let tile = NodeId(ok(&mut o, "shape.ellipse", json!({"x": 900, "y": 0, "width": 20, "height": 20, "name": "Tile"}))["id"].as_u64().unwrap());
    let text = NodeId(ok(&mut o, "text.create", json!({"text": "Tiled words", "x": 900, "y": 100}))["id"].as_u64().unwrap());
    // The first five characters filled with a pattern of the new layer.
    if let figcraft_doc::NodeKind::Text(t) = &mut o.doc_mut().unwrap().node_mut(text).unwrap().kind {
        let mut style = t.style.clone();
        style.fills = Some(vec![figcraft_color::Paint::pattern(tile.0)]);
        t.runs = vec![figcraft_doc::StyleRun { start: 0, end: 5, style }];
    }
    ok(&mut o, "doc.switch", json!({"index": 0}));
    let id = bring(&mut room, 1, &o, uid);
    ok(room.s(1), "branch.merge", json!({"id": id}));
    room.settle();
    room.check();
    let doc = room.server.document();
    let merged = doc.nodes().find(|n| n.name == "Tile").unwrap().id;
    assert_ne!(merged, tile, "the source layer has a new id");
    let t = doc
        .nodes()
        .find_map(|n| match &n.kind {
            figcraft_doc::NodeKind::Text(t) if t.characters == "Tiled words" => Some(t),
            _ => None,
        })
        .unwrap();
    let sources: Vec<u64> = t
        .runs
        .iter()
        .flat_map(|r| r.style.fills.iter().flatten())
        .filter_map(|p| if let figcraft_color::PaintKind::Pattern(pt) = &p.kind { Some(pt.source) } else { None })
        .collect();
    assert_eq!(sources, [merged.0], "the range's pattern tiles the merged layer");
}

#[test]
fn a_pattern_paint_style_follows_its_source_layers_new_id() {
    let mut room = Room::new(base(), 2, 29);
    room.settle();
    let (mut o, uid) = offline_session(&base());
    let tile = NodeId(ok(&mut o, "shape.ellipse", json!({"x": 900, "y": 0, "width": 20, "height": 20, "name": "Tile"}))["id"].as_u64().unwrap());
    let swatch =
        NodeId(ok(&mut o, "shape.rectangle", json!({"x": 950, "y": 0, "width": 40, "height": 40, "name": "Swatch"}))["id"].as_u64().unwrap());
    o.doc_mut().unwrap().node_mut(swatch).unwrap().fills = vec![figcraft_color::Paint::pattern(tile.0)];
    ok(&mut o, "style.create", json!({"type": "paint", "name": "Tiles", "from": swatch}));
    ok(&mut o, "doc.switch", json!({"index": 0}));
    let id = bring(&mut room, 1, &o, uid);
    ok(room.s(1), "branch.merge", json!({"id": id}));
    room.settle();
    room.check();
    let doc = room.server.document();
    let merged = doc.nodes().find(|n| n.name == "Tile").unwrap().id;
    assert_ne!(merged, tile, "the source layer has a new id");
    let style = doc.styles.iter().find(|st| st.name == "Tiles").unwrap();
    let figcraft_doc::StyleKind::Paint { paints } = &style.kind else { panic!("a paint style") };
    let sources: Vec<u64> =
        paints.iter().filter_map(|p| if let figcraft_color::PaintKind::Pattern(pt) = &p.kind { Some(pt.source) } else { None }).collect();
    assert_eq!(sources, [merged.0], "the style's pattern tiles the merged layer");
}

#[test]
fn review_shows_the_conflicts_merging_or_updating_an_offline_branch_goes_by() {
    // The review's conflicts are what Merge asks for, and what Update from main asks for.
    for cmd in ["branch.merge", "branch.updateFromMain"] {
        let mut room = Room::new(base(), 2, 23);
        room.settle();
        let (_, r) = frame_and_rect(room.server.document());
        // Person 0 makes a frame on main and links the rectangle to it.
        let theirs = ok(room.s(0), "frame.create", json!({"x": 900, "y": 0, "width": 100, "height": 100}))["id"].clone();
        ok(room.s(0), "proto.interaction.add", json!({"id": r, "dest": theirs}));
        room.settle();
        // A branch made outside the session in person 0's id space does the same: the same frame
        // id, the same link, until it is given its frame a new id.
        let (mut o, uid) = offline_session(&base());
        let mine = ok(&mut o, "frame.create", json!({"x": 900, "y": 0, "width": 100, "height": 100}))["id"].clone();
        assert_eq!(mine, theirs);
        ok(&mut o, "proto.interaction.add", json!({"id": r, "dest": mine}));
        ok(&mut o, "doc.switch", json!({"index": 0}));
        let id = bring(&mut room, 1, &o, uid);
        let keys = conflict_keys(room.s(1), &id);
        assert!(!keys.is_empty(), "the review shows the link as a conflict");
        match room.s(1).execute(cmd, &json!({"id": id})) {
            Err(crate::EngineError::Disabled(_, why)) => {
                for k in &keys {
                    assert!(why.contains(k.as_str()), "{cmd}: {why} names {k}");
                }
            }
            other => panic!("expected {cmd} to ask for the same conflicts, got {other:?}"),
        }
        let picks: Map<String, Value> = keys.iter().map(|k| (k.clone(), json!("branch"))).collect();
        ok(room.s(1), cmd, json!({"id": id, "resolutions": picks}));
        if cmd == "branch.updateFromMain" {
            // The branch has main's frame and its own, under a new id, and links to its own.
            let s = room.s(1);
            let main_uid = s.docs[crate::branches::file_tab(s)].uid;
            let head = crate::branches::current(s, main_uid).into_iter().find(|b| b.id == id).unwrap().head;
            let frames: Vec<NodeId> =
                head.nodes().filter(|n| !base().contains(n.id) && matches!(n.kind, figcraft_doc::NodeKind::Frame)).map(|n| n.id).collect();
            assert_eq!(frames.len(), 2, "both frames are on the branch");
            let own = frames.iter().find(|f| f.0 != theirs.as_u64().unwrap()).unwrap();
            assert!(serde_json::to_string(&head.node(r).unwrap().interactions).unwrap().contains(&own.0.to_string()));
            assert_eq!(conflict_keys(room.s(1), &id), Vec::<String>::new());
            ok(room.s(1), "branch.merge", json!({"id": id}));
        }
        room.settle();
        room.check();
        let doc = room.server.document();
        let frames: Vec<NodeId> =
            doc.nodes().filter(|n| !base().contains(n.id) && matches!(n.kind, figcraft_doc::NodeKind::Frame)).map(|n| n.id).collect();
        assert_eq!(frames.len(), 2, "{cmd}: both frames are there");
        let link = serde_json::to_string(&doc.node(r).unwrap().interactions).unwrap();
        let new_frame = frames.iter().find(|f| f.0 != theirs.as_u64().unwrap()).unwrap();
        assert!(link.contains(&new_frame.0.to_string()), "{cmd}: the branch's link goes to its own frame: {link}");
    }
}

/// The live fuzz test: three people edit with random real commands (export settings and guides
/// included) while one of them works on a branch, made in the session or (every other seed) made
/// outside it with new layers, styles, variables and comments of its own; every conflict resolved
/// for a random side, the merge goes through the server as it is and everyone converges on it.
#[test]
fn random_edits_on_a_branch_merge_into_a_live_session() {
    let (mut created, mut conflicted, mut offline_merges) = (0, 0, 0);
    for seed in 0..12 {
        let mut room = Room::new(base_with_lists(), 3, seed);
        let mut rng = Rng::new(seed + 50);
        // A branch made outside the session is brought by a random person: its id space may be
        // theirs or another's.
        let offline = seed % 2 == 1;
        let who = if offline { rng.below(3) } else { 0 };
        let mut away = offline.then(|| offline_branch_session(room.s(who).doc().unwrap()));
        let id = match &away {
            Some((o, uid)) => crate::branches::current(o, *uid)[0].id.clone(),
            None => ok(room.s(0), "branch.create", json!({}))["id"].as_str().unwrap().to_string(),
        };
        for _ in 0..30 {
            let i = rng.below(3);
            // The branch's author edits the branch: on its own tab, in the session or outside it.
            let s = match &mut away {
                Some((o, _)) if i == who => o,
                _ => room.s(i),
            };
            let (cmd, params) = random_edit(s.doc().unwrap(), &mut rng, true);
            let _ = s.execute(cmd, &params);
            if rng.chance(0.3) {
                room.settle();
            }
        }
        room.settle();
        if let Some((o, uid)) = &away {
            let branch = crate::branches::current(o, *uid).remove(0);
            room.s(who).ds_mut().unwrap().branches_mut().push(branch);
        }
        let keys = conflict_keys(room.s(who), &id);
        conflicted += usize::from(!keys.is_empty());
        let picks: Map<String, Value> = keys.into_iter().map(|k| (k, json!(if rng.chance(0.5) { "branch" } else { "main" }))).collect();
        let before = room.server.document().clone();
        let s = room.s(who);
        let main_uid = s.docs[crate::branches::file_tab(s)].uid;
        let branch_base = crate::branches::current(s, main_uid).into_iter().find(|b| b.id == id).unwrap().base;
        if let Err(e) = room.s(who).execute("branch.merge", &json!({"id": id, "resolutions": picks})) {
            panic!("seed {seed}: {e}");
        }
        let merged = room.s(who).doc().unwrap().clone();
        assert!(merged.validate().is_empty(), "seed {seed}: {:?}", merged.validate());
        created += usize::from(merged.ids().any(|n| !before.contains(n)));
        offline_merges += usize::from(offline);
        room.settle();
        room.check();
        assert!(*room.server.document() == merged, "seed {seed}: the server took the merge as it is");
        // What the branch made (not what it brought back from its base) is in the merging
        // person's space.
        let you = me(room.s(who));
        // (Outside the session, what it brings back from its base too.)
        let in_base = |n: NodeId| !offline && branch_base.contains(n);
        for n in merged.ids().filter(|n| !before.contains(*n) && !in_base(*n)) {
            assert_eq!(space_of(n.0), you, "seed {seed}: layer {n} is in the merging person's space");
        }
        let had = |d: &Document, st: &str| d.styles.iter().any(|x| x.id == st);
        for st in merged.styles.iter().filter(|st| !had(&before, &st.id) && !had(&branch_base, &st.id)) {
            assert!([0, you].contains(&id_space(&st.id, STYLE_ID_PREFIX)), "seed {seed}: style {}", st.id);
        }
        let new_var = |id: &str| before.variables.get_by_id(id).is_none() && branch_base.variables.get_by_id(id).is_none();
        for v in merged.variables.variables.iter().filter(|v| new_var(&v.id)) {
            assert!([0, you].contains(&id_space(&v.id, VARIABLE_ID_PREFIX)), "seed {seed}: variable {}", v.id);
        }
        let commented = |d: &Document, n: u64| d.comments.iter().any(|c| c.id == n);
        for c in merged.comments.iter().filter(|c| !commented(&before, c.id) && !commented(&branch_base, c.id)) {
            assert!([0, you].contains(&space_of(c.id)), "seed {seed}: comment {}", c.id);
        }
    }
    assert!(
        created >= 5 && conflicted >= 2 && offline_merges == 6,
        "{created} merges added layers, {conflicted} had conflicts, {offline_merges} offline"
    );
}

/// No branch command panics on junk parameters in a live session, from the main file's tab or
/// the branch's, and the session stays in sync.
#[test]
fn branch_commands_survive_junk_params_in_a_live_session() {
    let junk = [
        json!({}),
        json!(null),
        json!([1, 2]),
        json!({"id": 5, "name": 1e308, "resolutions": [1]}),
        json!({"id": "nope", "resolutions": {"1/layer": "both", "doc/name": 7}}),
        json!({"name": "\u{0}".repeat(500), "resolutions": {"x": "branch"}}),
    ];
    let mut room = Room::new(base(), 2, 11);
    ok(room.s(0), "branch.create", json!({}));
    let ids: Vec<&str> = crate::branches::specs().iter().map(|s| s.id).collect();
    for tab in [0, 1] {
        for id in &ids {
            for j in &junk {
                let s = room.s(0);
                if s.docs.len() > tab {
                    s.execute("doc.switch", &json!({"index": tab})).unwrap();
                }
                if let Err(crate::EngineError::Internal { cmd, msg }) = s.execute(id, j) {
                    panic!("{cmd} panicked on {j}: {msg}");
                }
                room.settle();
            }
        }
    }
    room.check();
}

#[test]
fn a_shared_branch_syncs_and_another_peer_can_review_and_merge_it() {
    let mut room = Room::new(base(), 2, 19);
    room.settle();
    let (main0, main1) = (room.s(0).active, room.s(1).active);
    let (f, r) = frame_and_rect(room.server.document());
    // Person 0 creates a branch, edits a layer, adds a new layer and a style.
    let id = ok(room.s(0), "branch.create", json!({"name": "New Header"}))["id"].as_str().unwrap().to_string();
    ok(room.s(0), "fill.set", json!({"ids": [r], "color": "#00AA55"}));
    let made = NodeId(ok(room.s(0), "shape.rectangle", json!({"x": 400, "y": 200, "width": 60, "height": 30}))["id"].as_u64().unwrap());
    ok(room.s(0), "style.create", json!({"type": "paint", "name": "Accent", "from": r}));
    room.settle();
    // Main is untouched, while Person 1 sees the shared branch in their list.
    assert!(!room.server.document().contains(made));
    let branches = ok(room.s(1), "branch.list", json!({}));
    let list = branches.as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["id"], id);
    assert_eq!(list[0]["name"], "New Header");
    assert_eq!(list[0]["state"], "active");
    // Person 1 opens Person 0's branch and sees the new layer and style.
    ok(room.s(1), "branch.open", json!({"id": id}));
    assert!(room.s(1).doc().unwrap().contains(made));
    assert!(room.s(1).doc().unwrap().styles.iter().any(|st| st.name == "Accent"));
    // Person 1 also edits main concurrently (non-conflicting rename on frame).
    ok(room.s(1), "doc.switch", json!({"index": main1}));
    ok(room.s(1), "node.set", json!({"id": f, "props": {"name": "Main Frame"}}));
    room.settle();
    // Person 1 reviews and merges Person 0's branch into main.
    assert_eq!(conflict_keys(room.s(1), &id), Vec::<String>::new());
    assert_eq!(ok(room.s(1), "branch.merge", json!({"id": id}))["pending"], true);
    room.settle();
    // Switch Person 0 back to main so room.check() compares main tabs.
    ok(room.s(0), "doc.switch", json!({"index": main0}));
    room.check();
    let doc = room.server.document();
    assert!(doc.contains(made), "Person 0's layer from the branch is now on main");
    assert_eq!(doc.node(f).unwrap().name, "Main Frame");
    assert!(doc.styles.iter().any(|st| st.name == "Accent"));
    // Both peers see the branch marked merged.
    assert_eq!(ok(room.s(0), "branch.list", json!({}))[0]["state"], "merged");
    assert_eq!(ok(room.s(1), "branch.list", json!({}))[0]["state"], "merged");
}

#[test]
fn shared_branch_update_from_main_and_archive_sync_to_peers() {
    let mut room = Room::new(base(), 2, 23);
    room.settle();
    let main0 = room.s(0).active;
    let (f, _) = frame_and_rect(room.server.document());
    let a = ok(room.s(0), "branch.create", json!({"name": "Keep"}))["id"].as_str().unwrap().to_string();
    ok(room.s(0), "doc.switch", json!({"index": main0}));
    let b = ok(room.s(0), "branch.create", json!({"name": "Drop"}))["id"].as_str().unwrap().to_string();
    room.settle();
    // Person 1 edits main and archives branch B.
    ok(room.s(1), "node.set", json!({"id": f, "props": {"name": "Updated Main"}}));
    ok(room.s(1), "branch.archive", json!({"id": b}));
    room.settle();
    // Person 0 sees branch B archived, and updates branch A from main.
    let list0 = ok(room.s(0), "branch.list", json!({}));
    assert_eq!(list0.as_array().unwrap().iter().find(|x| x["id"] == b).unwrap()["state"], "archived");
    assert_eq!(ok(room.s(0), "branch.updateFromMain", json!({"id": a}))["updated"], true);
    room.settle();
    // Person 1 opens branch A and sees main's update in it.
    ok(room.s(1), "branch.open", json!({"id": a}));
    assert_eq!(room.s(1).doc().unwrap().node(f).unwrap().name, "Updated Main");
}

#[test]
fn remote_merge_closes_peers_open_branch_tab_and_switches_to_main() {
    let mut room = Room::new(base(), 2, 29);
    room.settle();
    let main1 = room.s(1).active;
    let tabs_before = room.s(1).docs.len();
    let (_, r) = frame_and_rect(room.server.document());
    let id = ok(room.s(0), "branch.create", json!({"name": "Card Polish"}))["id"].as_str().unwrap().to_string();
    ok(room.s(0), "node.set", json!({"id": r, "props": {"name": "Polished"}}));
    room.settle();
    // Person 1 opens Person 0's branch tab so it is their active tab.
    ok(room.s(1), "branch.open", json!({"id": id}));
    assert_eq!(room.s(1).docs.len(), tabs_before + 1);
    assert_ne!(room.s(1).active, main1);
    // Person 0 merges the branch into main.
    assert_eq!(ok(room.s(0), "branch.merge", json!({"id": id}))["pending"], true);
    room.settle();
    // Person 1's open branch tab closed and switched back to main with the merged change.
    assert_eq!(room.s(1).docs.len(), tabs_before);
    assert_eq!(room.s(1).active, main1);
    assert_eq!(room.s(1).doc().unwrap().node(r).unwrap().name, "Polished");
    assert!(room.s(1).message.as_deref().is_some_and(|m| m.contains("merged branch")));
    room.check();
}

#[test]
fn concurrent_conflicting_renames_on_a_shared_branch_converge_to_server_order() {
    let mut room = Room::new(base(), 2, 31);
    room.settle();
    let (_, r) = frame_and_rect(room.server.document());
    let id = ok(room.s(0), "branch.create", json!({"name": "Race"}))["id"].as_str().unwrap().to_string();
    room.settle();
    ok(room.s(1), "branch.open", json!({"id": id}));
    // Both peers rename the same layer on the shared branch before any messages are delivered.
    ok(room.s(0), "node.set", json!({"id": r, "props": {"name": "AdaName"}}));
    ok(room.s(1), "node.set", json!({"id": r, "props": {"name": "BoName"}}));
    room.settle();
    // Both peers must converge to the exact same final name (no stale local divergence).
    let n0 = room.s(0).doc().unwrap().node(r).unwrap().name.clone();
    let n1 = room.s(1).doc().unwrap().node(r).unwrap().name.clone();
    assert_eq!(n0, n1);
    assert!(n0 == "AdaName" || n0 == "BoName", "unexpected name {n0}");
}

#[test]
fn rejected_merge_batch_leaves_shared_branch_active() {
    let limits = figcraft_collab::Limits { max_changes: 2, ..figcraft_collab::Limits::default() };
    let mut room = Room::new_with_limits(base(), 2, 37, limits);
    room.settle();
    let (main0, _) = (room.s(0).active, room.s(1).active);
    let (_, r) = frame_and_rect(room.server.document());
    let id = ok(room.s(0), "branch.create", json!({"name": "BigMerge"}))["id"].as_str().unwrap().to_string();
    room.settle();
    // Each individual edit fits within max_changes = 2, so the branch accepts them one by one.
    ok(room.s(0), "node.set", json!({"id": r, "props": {"name": "Changed"}}));
    room.settle();
    ok(room.s(0), "fill.set", json!({"ids": [r], "color": "#FF00AA"}));
    room.settle();
    let added = NodeId(ok(room.s(0), "shape.rectangle", json!({"x": 50, "y": 50, "width": 40, "height": 40}))["id"].as_u64().unwrap());
    room.settle();
    // Merging all three edits into main in one batch exceeds max_changes = 2, so the server rejects it.
    assert_eq!(ok(room.s(0), "branch.merge", json!({"id": id}))["pending"], true);
    room.settle();
    // Because the main merge batch was rejected, main does NOT have `added`, and BOTH peers still
    // see the branch as active (not prematurely marked merged).
    assert!(!room.server.document().contains(added));
    ok(room.s(0), "doc.switch", json!({"index": main0}));
    assert_eq!(ok(room.s(0), "branch.list", json!({}))[0]["state"], "active");
    assert_eq!(ok(room.s(1), "branch.list", json!({}))[0]["state"], "active");
}

#[test]
fn refused_branch_create_clears_shared_flag_and_surfaces_reason() {
    let mut room = Room::new(base(), 2, 41);
    room.settle();
    let main0 = room.s(0).active;
    // Fill up to MAX_SHARED_BRANCHES on the server.
    for i in 0..figcraft_collab::message::MAX_SHARED_BRANCHES {
        ok(room.s(0), "doc.switch", json!({"index": main0}));
        ok(room.s(0), "branch.create", json!({"name": format!("B{i}")}));
        room.settle();
    }
    ok(room.s(0), "doc.switch", json!({"index": main0}));
    let main_uid = room.s(0).docs[main0].uid;
    // One more branch exceeds the server cap (64): server rejects it with an explicit notice.
    let extra = ok(room.s(0), "branch.create", json!({"name": "OverCap"}))["id"].as_str().unwrap().to_string();
    room.settle();
    assert!(!room.s(0).live_branch_shared(main_uid, &extra), "refused branch must not stay marked shared");
    assert!(room.s(0).message.as_deref().is_some_and(|m| m.contains("wasn't synced")));
}

#[test]
fn shared_branch_preserves_and_syncs_edits_made_while_disconnected() {
    let mut room = Room::new(base(), 2, 43);
    room.settle();
    let (_, r) = frame_and_rect(room.server.document());
    let id = ok(room.s(0), "branch.create", json!({"name": "OfflineWork"}))["id"].as_str().unwrap().to_string();
    room.settle();
    ok(room.s(1), "branch.open", json!({"id": id}));
    // Disconnect Person 0 (simulating a transient network drop).
    room.disconnect(0);
    // Person 0 edits the shared branch while disconnected; Person 1 adds another shape online.
    ok(room.s(0), "node.set", json!({"id": r, "props": {"name": "EditedOffline"}}));
    let online_shape = NodeId(ok(room.s(1), "shape.rectangle", json!({"x": 300, "y": 50, "width": 30, "height": 30}))["id"].as_u64().unwrap());
    room.settle();
    // Reconnect Person 0: offline branch edit must survive and sync to Person 1 alongside online_shape.
    room.reconnect(0);
    room.settle();
    assert_eq!(room.s(0).doc().unwrap().node(r).unwrap().name, "EditedOffline");
    assert!(room.s(0).doc().unwrap().contains(online_shape));
    assert_eq!(room.s(1).doc().unwrap().node(r).unwrap().name, "EditedOffline");
    assert!(room.s(1).doc().unwrap().contains(online_shape));
}

/// Whether `s` has a tab holding branch changes that couldn't sync.
fn has_unsynced_copy(s: &Session) -> bool {
    s.docs.iter().any(|d| d.doc.name.contains("couldn't sync"))
}

#[test]
fn an_edit_queued_on_a_branch_closed_while_away_opens_beside_it() {
    let mut room = Room::new(base(), 2, 45);
    room.settle();
    let (_, r) = frame_and_rect(room.server.document());
    let id = ok(room.s(0), "branch.create", json!({"name": "Closing"}))["id"].as_str().unwrap().to_string();
    room.settle();
    room.disconnect(0);
    ok(room.s(0), "node.set", json!({"id": r, "props": {"name": "Queued"}}));
    ok(room.s(1), "branch.archive", json!({"id": id}));
    room.settle();
    let rev = room.server.state().unwrap().branches[0].rev;
    room.reconnect(0);
    room.settle();
    assert_eq!(room.server.state().unwrap().branches[0].rev, rev, "a closed branch takes no edit");
    let copy = room.s(0).docs.iter().find(|d| d.doc.name.contains("couldn't sync")).expect("the queued edit is kept beside");
    assert_eq!(copy.doc.node(r).unwrap().name, "Queued");
    assert!(room.s(0).message.as_deref().is_some_and(|m| m.contains("closed")));
}

#[test]
fn a_creation_the_server_took_before_its_echo_was_lost_opens_no_copy() {
    let mut room = Room::new(base(), 1, 46);
    room.settle();
    ok(room.s(0), "branch.create", json!({"name": "Echo"}));
    room.settle();
    let made = NodeId(ok(room.s(0), "shape.rectangle", json!({"x": 300, "y": 50, "width": 30, "height": 30}))["id"].as_u64().unwrap());
    let rev = room.server.state().unwrap().branches[0].rev;
    room.send_up(0);
    assert!(room.server.state().unwrap().branches[0].rev > rev, "the server took the creation");
    // Its echo is lost with the connection.
    room.disconnect(0);
    room.reconnect(0);
    room.settle();
    assert!(!has_unsynced_copy(room.s(0)));
    assert!(!room.s(0).message.as_deref().is_some_and(|m| m.contains("couldn't")));
    assert!(room.s(0).doc().unwrap().contains(made));
}

#[test]
fn a_deletion_lost_with_the_connection_and_undone_meanwhile_leaves_the_layer() {
    let mut room = Room::new(base(), 2, 48);
    room.settle();
    let (_, r) = frame_and_rect(room.server.document());
    let id = ok(room.s(0), "branch.create", json!({"name": "Undo"}))["id"].as_str().unwrap().to_string();
    room.settle();
    // The deletion goes out, and is lost with the connection; it is undone before the reconnect.
    ok(room.s(0), "edit.delete", json!({"ids": [r]}));
    room.s(0).live_sync();
    room.disconnect(0);
    room.settle();
    ok(room.s(0), "edit.undo", json!({}));
    room.settle();
    room.reconnect(0);
    room.settle();
    assert!(room.s(0).doc().unwrap().contains(r), "the tab has the layer back");
    ok(room.s(1), "branch.open", json!({"id": id}));
    assert!(room.s(1).doc().unwrap().contains(r), "and so does the branch everyone gets");
    assert!(!has_unsynced_copy(room.s(0)));
}

#[test]
fn a_branch_archived_while_its_tab_showed_a_version_closes_with_the_last_edit_on_reconnect() {
    let mut room = Room::new(base(), 2, 49);
    room.settle();
    let (_, r) = frame_and_rect(room.server.document());
    let id = ok(room.s(0), "branch.create", json!({"name": "Archived away"}))["id"].as_str().unwrap().to_string();
    room.settle();
    let s = room.s(0);
    let main = s.docs[crate::branches::file_tab(s)].uid;
    ok(room.s(0), "version.preview", json!({"index": 0}));
    room.disconnect(0);
    ok(room.s(1), "branch.open", json!({"id": id}));
    ok(room.s(1), "node.set", json!({"id": r, "props": {"name": "Peer's last edit"}}));
    room.settle();
    ok(room.s(1), "branch.archive", json!({"id": id}));
    room.settle();
    room.reconnect(0);
    room.settle();
    let s = room.s(0);
    assert!(s.docs.iter().all(|d| d.branch_of.is_none()), "the branch's tab closed");
    assert!(!has_unsynced_copy(s), "it had nothing unsent");
    assert_eq!(s.docs[s.active].uid, main);
    let path = temp_file("archived-while-previewing");
    ok(s, "file.saveAs", json!({"path": path}));
    let reopened = reopen(&path);
    let b = reopened.ds().unwrap().branches.iter().find(|b| b.id == id).unwrap().clone();
    assert_eq!(b.state, figcraft_format::BranchState::Archived);
    assert_eq!(b.head.node(r).unwrap().name, "Peer's last edit");
}

#[test]
fn an_edit_on_a_reopened_archived_branch_is_kept_through_a_reconnect() {
    let mut room = Room::new(base(), 1, 50);
    room.settle();
    let (_, r) = frame_and_rect(room.server.document());
    let id = ok(room.s(0), "branch.create", json!({"name": "Reopened"}))["id"].as_str().unwrap().to_string();
    room.settle();
    ok(room.s(0), "branch.archive", json!({"id": id}));
    room.settle();
    ok(room.s(0), "branch.open", json!({"id": id}));
    ok(room.s(0), "node.set", json!({"id": r, "props": {"name": "Edited after reopening"}}));
    room.disconnect(0);
    room.reconnect(0);
    room.settle();
    let s = room.s(0);
    assert_eq!(s.doc().unwrap().node(r).unwrap().name, "Edited after reopening", "the reopened tab keeps the edit");
    let main = crate::branches::file_tab(s);
    ok(s, "doc.switch", json!({"index": main}));
    let path = temp_file("reopened-archived");
    ok(s, "file.saveAs", json!({"path": path}));
    let reopened = reopen(&path);
    let b = reopened.ds().unwrap().branches.iter().find(|b| b.id == id).unwrap().clone();
    assert_eq!(b.state, figcraft_format::BranchState::Archived);
    assert_eq!(b.head.node(r).unwrap().name, "Edited after reopening");
}

/// The names in branch `id`'s history as `s` has it (its tab's when open).
fn branch_history(s: &Session, id: &str) -> Vec<String> {
    let main = s.docs[crate::branches::file_tab(s)].uid;
    let b = crate::branches::current(s, main).into_iter().find(|b| b.id == id).unwrap();
    b.versions.iter().map(|v| v.name.clone()).collect()
}

#[test]
fn a_shared_branch_history_reaches_everyone_and_survives_a_server_restart() {
    let mut room = Room::new(base(), 2, 47);
    room.settle();
    let (_, r) = frame_and_rect(room.server.document());
    let id = ok(room.s(0), "branch.create", json!({"name": "History"}))["id"].as_str().unwrap().to_string();
    ok(room.s(0), "node.set", json!({"id": r, "props": {"name": "First pass"}}));
    ok(room.s(0), "file.saveVersion", json!({"name": "First pass", "description": "Renamed the card"}));
    room.settle();
    // Bo has Ada's versions of the branch, with what they hold, before opening it.
    assert_eq!(branch_history(room.s(1), &id), ["Branch created", "First pass"]);
    let bo = room.s(1);
    let main = bo.docs[crate::branches::file_tab(bo)].uid;
    let theirs = crate::branches::current(bo, main).into_iter().find(|b| b.id == id).unwrap();
    assert_eq!(theirs.versions[1].document().unwrap().node(r).unwrap().name, "First pass");
    assert_ne!(theirs.versions[0].document().unwrap().node(r).unwrap().name, "First pass");
    // On the branch tab Bo renames one, deletes the other and saves one of his own.
    ok(room.s(1), "branch.open", json!({"id": id}));
    assert_eq!(version_names(room.s(1)), ["Branch created", "First pass"]);
    ok(room.s(1), "version.rename", json!({"index": 1, "name": "Reviewed"}));
    ok(room.s(1), "version.delete", json!({"index": 0}));
    ok(room.s(1), "file.saveVersion", json!({"name": "Bo's take"}));
    room.settle();
    let want = ["Reviewed", "Bo's take"];
    assert_eq!(version_names(room.s(0)), want, "Ada's branch tab has Bo's changes");
    // The server keeps the history with the branch.
    room.restart();
    room.settle();
    assert_eq!(version_names(room.s(0)), want);
    assert_eq!(version_names(room.s(1)), want);
    let state = room.server.state().unwrap();
    let kept = &state.branch_versions.iter().find(|h| h.branch == id).unwrap().versions;
    assert_eq!(kept.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), want);
    assert_eq!(kept[0].description, "Renamed the card");
}

#[test]
fn branch_versions_saved_while_disconnected_reach_everyone_on_reconnect() {
    let mut room = Room::new(base(), 2, 53);
    room.settle();
    let id = ok(room.s(0), "branch.create", json!({"name": "Away"}))["id"].as_str().unwrap().to_string();
    room.settle();
    ok(room.s(1), "branch.open", json!({"id": id}));
    room.disconnect(0);
    ok(room.s(0), "file.saveVersion", json!({"name": "Saved offline"}));
    ok(room.s(1), "file.saveVersion", json!({"name": "Saved online"}));
    room.settle();
    assert_eq!(version_names(room.s(1)), ["Branch created", "Saved online"]);
    room.reconnect(0);
    room.settle();
    let want = ["Branch created", "Saved online", "Saved offline"];
    assert_eq!(version_names(room.s(0)), want);
    assert_eq!(version_names(room.s(1)), want);
}

/// Branch `id`'s versions as `s` has them (its tab's when open).
fn branch_versions(s: &Session, id: &str) -> Vec<figcraft_format::Version> {
    let main = s.docs[crate::branches::file_tab(s)].uid;
    crate::branches::current(s, main).into_iter().find(|b| b.id == id).unwrap().versions
}

#[test]
fn versions_saved_at_once_end_in_the_same_order_everywhere() {
    for seed in 0..6 {
        let mut room = Room::new(base(), 2, 59 + seed);
        room.settle();
        let id = ok(room.s(0), "branch.create", json!({"name": "Race"}))["id"].as_str().unwrap().to_string();
        room.settle();
        ok(room.s(1), "branch.open", json!({"id": id}));
        // Both save before either hears of the other's.
        ok(room.s(0), "file.saveVersion", json!({"name": "Ada's"}));
        ok(room.s(1), "file.saveVersion", json!({"name": "Bo's"}));
        room.settle();
        let (a, b) = (version_names(room.s(0)), version_names(room.s(1)));
        assert_eq!(a, b, "seed {seed}");
        assert_eq!(a.len(), 3, "seed {seed}");
        let state = room.server.state().unwrap();
        let kept: Vec<&str> = state.branch_versions[0].versions.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(a, kept, "seed {seed}: the server's order");
    }
}

/// The version an update-from-main saves automatically holds the branch's layers with their
/// exact tokens: main deleted a legacy zero-token layer and a minted one, the branch kept
/// both through the conflicts, and the saved version (diffed from the new base, which has
/// neither) carries the zero explicitly instead of letting the server derive a fresh token
/// for the saved copy.
#[test]
fn an_update_from_main_version_keeps_the_tokens_of_layers_main_deleted() {
    let mut initial = base();
    let (f, zero_layer) = frame_and_rect(&initial);
    let minted_layer = initial.node(f).unwrap().children[1];
    initial.node_mut(zero_layer).unwrap().guid = NodeGuid::ZERO;
    let minted = initial.node(minted_layer).unwrap().guid;
    assert!(!minted.is_zero(), "a known minted token to track");
    let mut room = Room::new(initial, 2, 71);
    room.settle();
    let main0 = room.s(0).active;
    let id = ok(room.s(0), "branch.create", json!({"name": "Keep"}))["id"].as_str().unwrap().to_string();
    ok(room.s(0), "node.set", json!({"id": zero_layer, "props": {"name": "Kept zero"}}));
    ok(room.s(0), "node.set", json!({"id": minted_layer, "props": {"name": "Kept minted"}}));
    room.settle();
    ok(room.s(1), "edit.delete", json!({"ids": [zero_layer, minted_layer]}));
    room.settle();
    let resolutions: Map<String, Value> = [zero_layer, minted_layer].iter().map(|l| (format!("{l}/layer"), json!("branch"))).collect();
    assert_eq!(ok(room.s(0), "branch.updateFromMain", json!({"id": id, "resolutions": resolutions}))["updated"], true);
    room.settle();
    assert_eq!(room.s(0).doc().unwrap().node(zero_layer).unwrap().guid, NodeGuid::ZERO, "the live branch kept the zero");
    assert_eq!(room.s(0).doc().unwrap().node(minted_layer).unwrap().guid, minted);
    ok(room.s(0), "doc.switch", json!({"index": main0}));
    room.settle();
    room.check();
    for who in [0, 1] {
        let v = branch_versions(room.s(who), &id)
            .into_iter()
            .find(|v| v.name == "Updated from main")
            .unwrap_or_else(|| panic!("person {who} holds the update's version"));
        let doc = v.document().unwrap();
        assert_eq!(doc.node(zero_layer).unwrap().guid, NodeGuid::ZERO, "person {who}'s saved version kept the explicit zero");
        assert_eq!(doc.node(minted_layer).unwrap().guid, minted, "person {who}'s saved version kept the minted token");
    }
    // The server's own kept copy agrees (its diff from the branch base applied).
    let state = room.server.state().unwrap();
    let kept = state.branch_versions.iter().find(|h| h.branch == id).unwrap().versions.iter().find(|v| v.name == "Updated from main").unwrap();
    let mut rep = room.server.replica().clone();
    rep.apply(&state.branches[0].base_diff, figcraft_collab::Mode::Lenient).unwrap();
    rep.apply(&kept.diff, figcraft_collab::Mode::Lenient).unwrap();
    assert_eq!(rep.document().node(zero_layer).unwrap().guid, NodeGuid::ZERO, "server's saved version kept the zero");
    assert_eq!(rep.document().node(minted_layer).unwrap().guid, minted, "and the minted token");
}

#[test]
fn a_version_saved_while_a_peer_updates_the_branch_from_main_keeps_what_it_held() {
    let mut room = Room::new(base(), 2, 61);
    room.settle();
    let (f, _) = frame_and_rect(room.server.document());
    let id = ok(room.s(0), "branch.create", json!({"name": "Crossing"}))["id"].as_str().unwrap().to_string();
    room.settle();
    let main1 = room.s(1).active;
    ok(room.s(1), "node.set", json!({"id": f, "props": {"name": "Renamed on main"}}));
    room.settle();
    // Bo updates the branch from main and the server takes it before Ada's save, made from the
    // base she had (without main's rename).
    ok(room.s(1), "doc.switch", json!({"index": main1}));
    ok(room.s(1), "branch.updateFromMain", json!({"id": id}));
    room.send_up(1);
    ok(room.s(0), "file.saveVersion", json!({"name": "Before the update"}));
    room.settle();
    let held = |s: &Session| {
        let v = branch_versions(s, &id).into_iter().find(|v| v.name == "Before the update").unwrap();
        v.document().unwrap().node(f).unwrap().name.clone()
    };
    let (a, b) = (held(room.s(0)), held(room.s(1)));
    assert_eq!(a, b, "everyone holds the same version");
    assert_ne!(a, "Renamed on main", "the version is what Ada saved");
    assert_eq!(version_names(room.s(0)), branch_history(room.s(1), &id));
}

#[test]
fn a_history_too_large_for_one_message_comes_back_whole_after_a_reconnect() {
    let limits = figcraft_collab::Limits { max_message_bytes: 6_000, ..figcraft_collab::Limits::default() };
    let mut room = Room::new_with_limits(base(), 2, 67, limits);
    room.settle();
    let (f, _) = frame_and_rect(room.server.document());
    ok(room.s(0), "node.set", json!({"id": f, "props": {"name": "x".repeat(2_500)}}));
    room.settle();
    let id = ok(room.s(0), "branch.create", json!({"name": "Grows"}))["id"].as_str().unwrap().to_string();
    for name in ["One", "Two", "Three"] {
        ok(room.s(0), "file.saveVersion", json!({"name": name}));
    }
    room.settle();
    // Main's short name, taken into the branch's base, makes every version's diff from the base
    // carry the long one: the history no longer fits in one message.
    let main0 = crate::branches::file_tab(room.s(0));
    ok(room.s(0), "doc.switch", json!({"index": main0}));
    ok(room.s(0), "node.set", json!({"id": f, "props": {"name": "Short"}}));
    room.settle();
    assert_eq!(ok(room.s(0), "branch.updateFromMain", json!({"id": id}))["updated"], true);
    room.settle();
    let want = ["Branch created", "One", "Two", "Three", "Updated from main"];
    assert_eq!(branch_history(room.s(1), &id), want);
    room.disconnect(1);
    room.reconnect(1);
    room.settle();
    assert_eq!(branch_history(room.s(1), &id), want, "nothing the server keeps goes missing");
    assert_eq!(branch_history(room.s(0), &id), want);
}

/// The ids in branch `id`'s history as `s` has it.
fn branch_ids(s: &Session, id: &str) -> Vec<String> {
    branch_versions(s, id).into_iter().map(|v| v.id).collect()
}

/// Ada's branch with one version holding a long layer name (its diff from the base is large),
/// while the branch itself is back to the short name.
fn branch_with_a_large_version(room: &mut Room) -> String {
    let (f, _) = frame_and_rect(room.server.document());
    let id = ok(room.s(0), "branch.create", json!({"name": "Large"}))["id"].as_str().unwrap().to_string();
    ok(room.s(0), "node.set", json!({"id": f, "props": {"name": "x".repeat(2_500)}}));
    ok(room.s(0), "file.saveVersion", json!({"name": "Big"}));
    ok(room.s(0), "node.set", json!({"id": f, "props": {"name": "Short"}}));
    room.settle();
    id
}

#[test]
fn a_rename_that_would_outgrow_a_message_is_refused_and_the_version_survives_a_reconnect() {
    let limits = figcraft_collab::Limits { max_message_bytes: 4_000, ..figcraft_collab::Limits::default() };
    let mut room = Room::new_with_limits(base(), 2, 71, limits);
    room.settle();
    let id = branch_with_a_large_version(&mut room);
    let want = branch_ids(room.s(0), &id);
    assert_eq!(branch_ids(room.s(1), &id), want);
    ok(room.s(0), "version.rename", json!({"index": 1, "name": "Big", "description": "d".repeat(2_000)}));
    room.settle();
    assert!(room.s(0).message.as_deref().is_some_and(|m| m.contains("size limit")), "{:?}", room.s(0).message);
    for i in [1, 0] {
        room.disconnect(i);
        room.reconnect(i);
        room.settle();
    }
    assert_eq!(branch_ids(room.s(0), &id), want, "nothing the server keeps goes missing");
    assert_eq!(branch_ids(room.s(1), &id), want);
}

#[test]
fn versions_too_large_for_a_lowered_limit_stay_with_everyone_after_a_restart() {
    let mut room = Room::new(base(), 2, 73);
    room.settle();
    let id = branch_with_a_large_version(&mut room);
    ok(room.s(0), "file.saveVersion", json!({"name": "Small"}));
    room.settle();
    let want = branch_ids(room.s(0), &id);
    assert_eq!(want.len(), 3);
    assert_eq!(branch_ids(room.s(1), &id), want);
    let names = branch_history(room.s(0), &id);
    // The operator lowers the limit below the large version's size.
    room.limits.max_message_bytes = 2_000;
    room.restart();
    room.settle();
    assert_eq!(branch_ids(room.s(0), &id), want);
    assert_eq!(branch_ids(room.s(1), &id), want);
    assert_eq!(branch_history(room.s(0), &id), names, "each keeps its own name for a version sent by name only");
    assert_eq!(branch_history(room.s(1), &id), names);
    let kept = room.server.state().unwrap();
    assert_eq!(kept.branch_versions[0].versions.len(), 3, "the server didn't lose it either");
}

#[test]
fn reviewer_decisions_reach_the_branch_owner() {
    let mut room = Room::new(base(), 2, 23);
    room.settle();
    let id = ok(room.s(0), "branch.create", json!({"name":"Review"}))["id"].clone();
    room.settle();
    // The room routes document and branch messages. Enable its negotiated rename signal too.
    room.s(1).live_mut().unwrap().signals = true;
    ok(room.s(1), "pref.userName", json!({"name":"Lee"}));
    room.settle();
    let (frame, _) = frame_and_rect(room.server.document());
    ok(room.s(0), "node.set", json!({"id":frame, "props":{"name":"Reviewed design"}}));
    ok(room.s(0), "branch.requestReview", json!({"reviewer":"Lee","note":"Please inspect spacing"}));
    // The connection drops with the invitation still in the sender's queue.
    room.disconnect(0);
    room.settle();
    room.reconnect(0);
    room.settle();
    assert!(room.s(1).message.as_deref().is_some_and(|m| m.contains("asked to review")));
    assert_eq!(ok(room.s(1), "branch.review", json!({"id":id}))["reviewers"]["Lee"]["note"], "Please inspect spacing");
    room.s(1).agent = Some("Assistant".into());
    ok(room.s(1), "branch.requestChanges", json!({"id":id,"note":"Check spacing"}));
    room.send_up(1);
    // The server has the decision, but its event is still on the way to the owner.
    let seq = room.server.seq();
    assert_eq!(ok(room.s(0), "branch.merge", json!({"id":id}))["pending"], true);
    room.settle();
    assert_eq!(room.server.seq(), seq);
    assert_ne!(room.server.document().node(frame).unwrap().name, "Reviewed design");
    assert_eq!(ok(room.s(0), "branch.list", json!({}))[0]["state"], "active");
    room.restart();
    room.settle();
    let review = ok(room.s(0), "branch.review", json!({"id":id}));
    assert_eq!(review["reviewers"]["Lee"], json!({"decision":"changesRequested","note":"Check spacing"}));
    ok(room.s(0), "branch.merge", json!({"id":id,"confirmChangesRequested":true}));
    room.settle();
    assert_eq!(room.server.document().node(frame).unwrap().name, "Reviewed design");
    assert_eq!(ok(room.s(1), "branch.list", json!({}))[0]["state"], "merged");
}

#[test]
fn a_peers_branch_edit_made_during_a_reconnect_reaches_main_after_a_version_preview() {
    let mut room = Room::new(base(), 2, 91);
    room.settle();
    let (frame, rect) = frame_and_rect(room.server.document());
    let id = ok(room.s(0), "branch.create", json!({"name":"Preview"}))["id"].clone();
    room.settle();
    // The branch's tab shows one of its versions while its connection drops.
    ok(room.s(0), "version.preview", json!({"index":0}));
    room.disconnect(0);
    ok(room.s(1), "node.set", json!({"id":frame,"props":{"name":"Main edit"}}));
    ok(room.s(1), "branch.open", json!({"id":id}));
    ok(room.s(1), "node.set", json!({"id":rect,"props":{"name":"Peer edit"}}));
    room.settle();
    room.reconnect(0);
    room.settle();
    for cmd in ["branch.merge", "branch.updateFromMain"] {
        let err = room.s(0).execute(cmd, &json!({"id":id})).unwrap_err().to_string();
        assert!(err.contains("behind"), "{cmd}: {err}");
    }
    ok(room.s(0), "version.exitPreview", json!({}));
    room.settle();
    assert_eq!(room.s(0).ds().unwrap().doc.node(rect).unwrap().name, "Peer edit", "the tab took the branch as it is now");
    ok(room.s(0), "branch.updateFromMain", json!({"id":id}));
    room.settle();
    let peer = room.s(1).ds().unwrap();
    assert_eq!(peer.doc.node(rect).unwrap().name, "Peer edit", "updating from main kept the peer's edit");
    assert_eq!(peer.doc.node(frame).unwrap().name, "Main edit");
    ok(room.s(0), "branch.merge", json!({"id":id}));
    room.settle();
    assert_eq!(room.server.document().node(rect).unwrap().name, "Peer edit");
}

#[test]
fn a_creation_that_waited_for_a_version_preview_leaves_the_branch_mergeable_after_a_reconnect() {
    let mut room = Room::new(base(), 2, 93);
    room.settle();
    let (_, rect) = frame_and_rect(room.server.document());
    // The branch's own tab shows its first version before the server confirms the branch: the
    // confirmation waits for it.
    let id = ok(room.s(0), "branch.create", json!({"name":"Preview"}))["id"].clone();
    ok(room.s(0), "version.preview", json!({"index":0}));
    room.settle();
    // A peer changes the branch while the connection is down: only the list on reconnect has it.
    room.disconnect(0);
    ok(room.s(1), "branch.open", json!({"id":id}));
    ok(room.s(1), "node.set", json!({"id":rect,"props":{"name":"Peer edit"}}));
    room.settle();
    room.reconnect(0);
    room.settle();
    ok(room.s(0), "version.exitPreview", json!({}));
    room.settle();
    assert_eq!(room.s(0).ds().unwrap().doc.node(rect).unwrap().name, "Peer edit", "the tab took the branch as it is now");
    ok(room.s(0), "branch.merge", json!({"id":id}));
    room.settle();
    assert_eq!(room.server.document().node(rect).unwrap().name, "Peer edit");
    assert_eq!(ok(room.s(1), "branch.list", json!({}))[0]["state"], "merged", "the server took the merge as current");
}

#[test]
fn a_review_that_waited_for_a_version_preview_leaves_the_branch_mergeable_after_a_reconnect() {
    let mut room = Room::new(base(), 2, 92);
    room.settle();
    let id = ok(room.s(0), "branch.create", json!({"name":"Preview"}))["id"].clone();
    room.settle();
    ok(room.s(0), "version.preview", json!({"index":0}));
    // A review reaches the busy tab's owner and waits there; another lands during a reconnect.
    ok(room.s(1), "branch.requestReview", json!({"id":id,"reviewer":"Lee"}));
    room.settle();
    room.disconnect(0);
    ok(room.s(1), "branch.requestReview", json!({"id":id,"reviewer":"Kim"}));
    room.settle();
    room.reconnect(0);
    room.settle();
    ok(room.s(0), "version.exitPreview", json!({}));
    room.settle();
    let review = ok(room.s(0), "branch.review", json!({"id":id}));
    assert!(review["reviewers"]["Lee"].is_object() && review["reviewers"]["Kim"].is_object(), "{review}");
    ok(room.s(0), "branch.merge", json!({"id":id}));
    room.settle();
    assert_eq!(ok(room.s(1), "branch.list", json!({}))[0]["state"], "merged", "the server took the merge as current");
}

#[test]
fn a_request_that_waited_for_a_preview_doesnt_undo_the_decision_on_a_branch_closed_while_away() {
    use figcraft_collab::{BranchReq, BranchStatus, Client, ClientMsg, Outgoing};
    use figcraft_doc::branch_review::{BranchReview, Decision};
    let (mut s, script, mut server, me) = reviewing_guest(&base());
    let main = s.docs[s.active].uid;
    let id = ok(&mut s, "branch.create", json!({}))["id"].as_str().unwrap().to_owned();
    exchange(&mut s, &script, &mut server, me);
    let mut join = |name: &str| {
        let ClientMsg::Hello(h) = Client::hello("f", "", name, "") else { panic!() };
        server.join(h).unwrap()
    };
    let ((kim, _), (lee, _)) = (join("Kim"), join("Lee"));
    let for_me = |out: Vec<Outgoing>, me: u32| -> Vec<Event> {
        out.into_iter()
            .filter_map(|o| match o {
                Outgoing::To(to, m) if to == me => Some(Event::Sync(m)),
                Outgoing::All(m) => Some(Event::Sync(m)),
                Outgoing::Others(from, m) if from != me => Some(Event::Sync(m)),
                _ => None,
            })
            .collect()
    };
    let review = |reviewer: &str, decision, note: &str| {
        let review = BranchReview { decision, note: note.into() };
        ClientMsg::Branch(Box::new(BranchReq::Review { id: id.clone(), reviewer: reviewer.into(), review }))
    };
    // Kim's request for Lee reaches the branch's tab while it shows a version, and waits there.
    ok(&mut s, "version.preview", json!({"index":0}));
    push(&script, for_me(server.receive(kim, review("Lee", Decision::Requested, "")), me));
    poll(&mut s);
    // The connection drops; Lee approves and Kim archives the branch meanwhile.
    push(&script, vec![Event::Status(crate::live::Status::Reconnecting { attempt: 1 })]);
    poll(&mut s);
    server.leave(me);
    server.receive(lee, review("Lee", Decision::Approved, "Ship it"));
    server.receive(kim, ClientMsg::Branch(Box::new(BranchReq::SetState { id: id.clone(), status: BranchStatus::Archived })));
    // Back: the branch list and its reviews arrive together.
    let ClientMsg::Hello(mut h) = Client::hello("f", "", "Me", "") else { panic!() };
    h.resume = s.live_of(main).client().map(Client::resume);
    let (back, out) = server.join(h).unwrap();
    let mut incoming = vec![Event::Welcome { info: info(Role::Guest, back), peers: vec![] }];
    incoming.extend(for_me(out, back));
    push(&script, incoming);
    poll(&mut s);
    exchange(&mut s, &script, &mut server, back);
    let approved = json!({"decision":"approved","note":"Ship it"});
    assert_eq!(ok(&mut s, "branch.review", json!({"id":id}))["reviewers"]["Lee"], approved);
    let index = s.docs.iter().position(|d| d.uid == main).unwrap();
    ok(&mut s, "doc.switch", json!({"index":index}));
    let path = temp_file("closed-after-a-waiting-request");
    ok(&mut s, "file.saveAs", json!({"path":path}));
    let reopened = reopen(&path);
    let b = reopened.ds().unwrap().branches.iter().find(|b| b.id == id).unwrap().clone();
    let lee = &b.reviewers["Lee"];
    assert_eq!((lee.decision, lee.note.as_str()), (figcraft_doc::branch_review::Decision::Approved, "Ship it"));
}

#[test]
fn branch_review_drafts_survive_archive_in_flight_and_on_reconnect() {
    for reconnect in [false, true] {
        let mut room = Room::new(base(), 2, 43);
        room.settle();
        let id = ok(room.s(0), "branch.create", json!({"name":"Draft"}))["id"].clone();
        room.settle();
        for name in ["Lee", "Kim"] {
            ok(room.s(1), "branch.requestReview", json!({"id":id,"reviewer":name,"note":format!("Note for {name}")}));
        }
        if reconnect {
            room.disconnect(1);
        }
        ok(room.s(0), "branch.archive", json!({"id":id}));
        room.send_up(0);
        room.settle();
        if reconnect {
            room.reconnect(1);
            room.settle();
        }
        let drafts = ok(room.s(1), "branch.reviewDrafts", json!({"id":id}));
        assert_eq!(drafts.as_array().unwrap().len(), 2);
        assert_eq!(drafts[0][1]["note"], "Note for Lee");
        assert_eq!(drafts[1][1]["note"], "Note for Kim");
        ok(room.s(1), "branch.dismissReviewDrafts", json!({"id":id}));
        assert_eq!(ok(room.s(1), "branch.reviewDrafts", json!({"id":id})), json!([]));
    }
}

#[test]
fn branch_merge_checkpoint_keeps_only_the_accepted_design() {
    for (reconnect, max_log_batches) in [(false, 100), (true, 100), (true, 0)] {
        let limits = figcraft_collab::Limits { max_changes: 1, max_log_batches, ..Default::default() };
        let mut room = Room::new_with_limits(base(), 2, 55, limits);
        room.settle();
        let (_, r) = frame_and_rect(room.server.document());
        let id = ok(room.s(0), "branch.create", json!({"name":"Check"}))["id"].clone();
        room.settle();
        ok(room.s(0), "node.set", json!({"id":r,"props":{"name":"Landed"}}));
        room.settle();
        let result = ok(room.s(0), "branch.merge", json!({"id":id}));
        assert_eq!(result["merged"], false);
        assert_eq!(result["pending"], true);
        ok(room.s(0), "node.set", json!({"id":r,"props":{"name":"Refused","opacity":0.5}}));
        room.send_up(0);
        if reconnect {
            room.disconnect(0);
            room.reconnect(0);
        }
        room.settle();
        let versions = &room.s(0).ds().unwrap().versions;
        let saved: Vec<_> = versions.iter().filter(|v| v.name == "Merged “Check”").collect();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].document().unwrap().node(r).unwrap().name, "Landed");
        assert_eq!(room.server.document().node(r).unwrap().name, "Landed");
    }
}

#[test]
fn shared_branch_merge_rechecks_the_head_after_a_peer_edit() {
    let mut room = Room::new(base(), 2, 73);
    room.settle();
    let (_, rect) = frame_and_rect(room.server.document());
    let id = ok(room.s(0), "branch.create", json!({}))["id"].clone();
    room.settle();
    ok(room.s(0), "node.set", json!({"id":rect,"props":{"name":"Original proposal"}}));
    assert!(room.s(0).execute("branch.merge", &json!({"id":id})).is_err(), "own branch edits await confirmation");
    room.settle();
    ok(room.s(1), "branch.open", json!({"id":id}));
    ok(room.s(1), "node.set", json!({"id":rect,"props":{"name":"Peer change"}}));
    assert_eq!(ok(room.s(0), "branch.merge", json!({"id":id}))["pending"], true);
    room.send_up(1);
    room.send_up(0);
    room.settle();
    assert_eq!(ok(room.s(0), "branch.list", json!({}))[0]["state"], "active");
    assert_ne!(room.server.document().node(rect).unwrap().name, "Original proposal");
    ok(room.s(0), "branch.merge", json!({"id":id}));
    room.settle();
    assert_eq!(room.server.document().node(rect).unwrap().name, "Peer change");
}

#[test]
fn a_shared_branch_on_a_server_from_before_reviews_merges_as_it_did() {
    use figcraft_collab::{Client, ClientMsg, Outgoing};
    let (mut s, script) = session();
    let doc = base();
    let (frame, rect) = frame_and_rect(&doc);
    ok(&mut s, "collab.join", json!({"link":"figcraft://join?host=a:1&file=f&token=t"}));
    // The server takes this client as a build from before reviews: what a server from before them
    // sends it (shared branches, nothing about reviews) and takes from it (merges in two steps).
    let mut server = figcraft_collab::Server::new(doc.clone(), "", Default::default());
    let ClientMsg::Hello(mut h) = Client::hello("f", "", "Me", "") else { panic!() };
    h.client_version = h.client_version.split_whitespace().filter(|w| *w != figcraft_collab::message::BRANCH_REVIEWS).collect::<Vec<_>>().join(" ");
    let (peer, outs) = server.join_as(h, Access::Edit).unwrap();
    let mut incoming = vec![Event::Welcome { info: info(Role::Guest, peer), peers: vec![] }];
    incoming.extend(outs.into_iter().filter_map(|o| match o {
        Outgoing::To(to, m) if to == peer => Some(Event::Sync(m)),
        _ => None,
    }));
    push(&script, incoming);
    poll(&mut s);
    let main = s.active;
    let id = ok(&mut s, "branch.create", json!({}))["id"].clone();
    ok(&mut s, "node.set", json!({"id":rect,"props":{"name":"Branch only"}}));
    exchange(&mut s, &script, &mut server, peer);
    // Reviews need a server that keeps them, and say so.
    let refused = s.execute("branch.requestReview", &json!({"id":id,"reviewer":"Pat"})).unwrap_err().to_string();
    assert!(refused.contains("review support"), "{refused}");
    ok(&mut s, "doc.switch", json!({"index":main}));
    ok(&mut s, "node.set", json!({"id":frame,"props":{"name":"Main edit"}}));
    let merged = ok(&mut s, "branch.merge", json!({"id":id}));
    assert_eq!(merged["merged"], true);
    // The main batch, then the branch's state once that is accepted.
    exchange(&mut s, &script, &mut server, peer);
    exchange(&mut s, &script, &mut server, peer);
    assert_eq!(server.document().node(rect).unwrap().name, "Branch only");
    assert_eq!(server.document().node(frame).unwrap().name, "Main edit");
    assert_eq!(server.state().unwrap().branches[0].status, figcraft_collab::BranchStatus::Merged);
    assert_eq!(ok(&mut s, "branch.list", json!({}))[0]["state"], "merged");
}

#[test]
fn terminal_branch_session_failure_keeps_each_unacknowledged_review() {
    use figcraft_collab::{BranchEvent, ServerMsg};
    let (mut s, script) = session();
    ok(&mut s, "collab.join", json!({"link":"figcraft://join?host=a:1&file=f&token=t"}));
    let (mut server, peer, welcome) = serve_as(&base(), Access::Edit);
    push(
        &script,
        vec![
            Event::Welcome { info: info(Role::Guest, peer), peers: vec![] },
            welcome,
            Event::Sync(ServerMsg::Branch(Box::new(BranchEvent::ReviewsReady))),
            Event::Sync(ServerMsg::Branches(vec![])),
        ],
    );
    poll(&mut s);
    let id = ok(&mut s, "branch.create", json!({}))["id"].clone();
    push(&script, relay(&script, &mut server, peer));
    poll(&mut s);
    for name in ["Pat", "Lee"] {
        ok(&mut s, "branch.requestReview", json!({"id":id,"reviewer":name,"note":format!("For {name}")}));
    }
    push(&script, vec![Event::Status(crate::live::Status::Failed { reason: "Connection ended".into() })]);
    poll(&mut s);
    let drafts = ok(&mut s, "branch.reviewDrafts", json!({"id":id}));
    assert_eq!(drafts.as_array().unwrap().len(), 2);
    assert_eq!(drafts[0][1]["note"], "For Pat");
    assert_eq!(drafts[1][1]["note"], "For Lee");
}

/// A guest of a server with branch reviews, joined with `doc`.
fn reviewing_guest(doc: &Document) -> (Session, Arc<Mutex<Script>>, figcraft_collab::Server, u32) {
    use figcraft_collab::{BranchEvent, ServerMsg};
    let (mut s, script) = session();
    ok(&mut s, "collab.join", json!({"link":"figcraft://join?host=a:1&file=f&token=t"}));
    let (server, peer, welcome) = serve_as(doc, Access::Edit);
    push(
        &script,
        vec![
            Event::Welcome { info: info(Role::Guest, peer), peers: vec![] },
            welcome,
            Event::Sync(ServerMsg::Branch(Box::new(BranchEvent::ReviewsReady))),
            Event::Sync(ServerMsg::Branches(vec![])),
        ],
    );
    poll(&mut s);
    (s, script, server, peer)
}

/// Take in everything that arrived, as the headless server does: a pass that runs out of time
/// (a slow build) leaves batches for the next one. Whether anything changed.
fn poll(s: &mut Session) -> bool {
    let mut changed = s.live_poll();
    while s.live_backlog() {
        changed |= s.live_poll();
    }
    changed
}

/// What the session sent reaches the server, and its answers come back.
fn exchange(s: &mut Session, script: &Arc<Mutex<Script>>, server: &mut figcraft_collab::Server, peer: u32) {
    s.live_sync();
    push(script, relay(script, server, peer));
    poll(s);
}

/// The session ended for good with whatever it still had to send lost.
fn lose_session(s: &mut Session, script: &Arc<Mutex<Script>>, server: &mut figcraft_collab::Server, peer: u32) {
    s.live_sync();
    script.lock().unwrap().msgs.clear();
    push(script, vec![Event::Status(crate::live::Status::Failed { reason: "gone".into() })]);
    poll(s);
    server.leave(peer);
}

/// `collab.reconnect`, and the server takes the session back: its new peer id.
fn rejoin(s: &mut Session, script: &Arc<Mutex<Script>>, server: &mut figcraft_collab::Server) -> u32 {
    use figcraft_collab::{Client, ClientMsg, Outgoing};
    ok(s, "collab.reconnect", json!({}));
    let ClientMsg::Hello(mut h) = Client::hello("f", "", "Me", "") else { panic!() };
    h.resume = script.lock().unwrap().resumed;
    let (peer, events) = server.join(h).unwrap();
    let mut incoming = vec![Event::Welcome { info: info(Role::Guest, peer), peers: vec![] }];
    incoming.extend(events.into_iter().filter_map(|o| match o {
        Outgoing::To(to, m) if to == peer => Some(Event::Sync(m)),
        _ => None,
    }));
    push(script, incoming);
    poll(s);
    exchange(s, script, server, peer);
    peer
}

#[test]
fn decisions_that_arrive_with_the_end_of_the_session_still_count() {
    // With nothing in the way, and with a version shown over the design the answer is for; the
    // session ended by the server, or its connection failed for good.
    let cases = [(true, false), (true, true), (false, false), (false, true)];
    for ((merge, busy), failed) in cases.into_iter().flat_map(|c| [(c, false), (c, true)]) {
        let doc = base();
        let (_, rect) = frame_and_rect(&doc);
        let (mut s, script, mut server, peer) = reviewing_guest(&doc);
        let main = s.docs[s.active].uid;
        let id = ok(&mut s, "branch.create", json!({}))["id"].clone();
        exchange(&mut s, &script, &mut server, peer);
        ok(&mut s, "node.set", json!({"id":rect,"props":{"name":"Proposal"}}));
        exchange(&mut s, &script, &mut server, peer);
        if merge {
            assert_eq!(ok(&mut s, "branch.merge", json!({"id":id}))["pending"], true);
        } else {
            ok(&mut s, "branch.requestReview", json!({"id":id,"reviewer":"Pat","note":"Spacing"}));
        }
        if busy {
            if merge {
                let index = s.docs.iter().position(|d| d.uid == main).unwrap();
                ok(&mut s, "doc.switch", json!({"index":index}));
            }
            ok(&mut s, "version.preview", json!({"index":0}));
        }
        // The server's answer and the end of the session arrive together.
        s.live_sync();
        let mut events = relay(&script, &mut server, peer);
        events.push(if failed {
            Event::Status(crate::live::Status::Failed { reason: "Connection ended".into() })
        } else {
            Event::Ended { reason: "The server stopped".into() }
        });
        push(&script, events);
        poll(&mut s);
        if merge {
            let m = s.docs.iter().find(|d| d.uid == main).unwrap();
            assert_eq!(m.doc.node(rect).unwrap().name, "Proposal", "the accepted merge stays (busy {busy}, failed {failed})");
            assert_eq!(server.document().node(rect).unwrap().name, "Proposal");
            assert!(m.branches.iter().any(|b| b.id == id && b.state == figcraft_format::BranchState::Merged), "the merge was decided");
        } else {
            assert_eq!(
                ok(&mut s, "branch.reviewDrafts", json!({"id":id})),
                json!([]),
                "an accepted review is no draft (busy {busy}, failed {failed})"
            );
            assert_eq!(ok(&mut s, "branch.review", json!({"id":id}))["reviewers"]["Pat"]["note"], "Spacing");
        }
    }
}

#[test]
fn a_review_list_waiting_behind_a_branch_preview_confirms_a_note_at_the_end_of_the_session() {
    use figcraft_collab::{BranchEvent, ServerMsg};
    use figcraft_doc::branch_review::{BranchReview, Decision};
    let (mut s, script, mut server, peer) = reviewing_guest(&base());
    let id = ok(&mut s, "branch.create", json!({}))["id"].as_str().unwrap().to_owned();
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "branch.requestReview", json!({"id":id,"reviewer":"Pat","note":"Spacing"}));
    // Its acknowledgement is lost; the branch's tab shows a version when the server's list of the
    // branch's reviews (as after a reconnect) arrives with the end of the session.
    s.live_sync();
    script.lock().unwrap().msgs.clear();
    ok(&mut s, "version.preview", json!({"index":0}));
    let review = BranchReview { decision: Decision::Requested, note: "Spacing".into() };
    let list = BranchEvent::Reviews { id: id.clone(), reviewers: [("Pat".to_owned(), review)].into() };
    push(&script, vec![Event::Sync(ServerMsg::Branch(Box::new(list))), Event::Ended { reason: "The server stopped".into() }]);
    poll(&mut s);
    assert_eq!(ok(&mut s, "branch.reviewDrafts", json!({"id":id})), json!([]), "the server's list has the note");
    assert_eq!(ok(&mut s, "branch.review", json!({"id":id}))["reviewers"]["Pat"]["note"], "Spacing");
}

#[test]
fn a_branch_closed_behind_a_branch_preview_is_closed_at_the_end_of_the_session() {
    use figcraft_collab::{BranchEvent, BranchStatus, BranchVersionEvent, Change, Json, Prop, ServerMsg, SharedVersion};
    let doc = base();
    let (_, rect) = frame_and_rect(&doc);
    let (mut s, script, mut server, peer) = reviewing_guest(&doc);
    let main = s.docs[s.active].uid;
    let id = ok(&mut s, "branch.create", json!({}))["id"].as_str().unwrap().to_owned();
    exchange(&mut s, &script, &mut server, peer);
    // A copy of the file is saved here.
    let index = s.docs.iter().position(|d| d.uid == main).unwrap();
    ok(&mut s, "doc.switch", json!({"index":index}));
    let path = temp_file("closed-behind-preview");
    ok(&mut s, "file.saveAs", json!({"path":path}));
    ok(&mut s, "branch.open", json!({"id":id}));
    // The branch's tab shows a version when someone edits the branch, saves a version of it and
    // archives it, and the session ends.
    ok(&mut s, "version.preview", json!({"index":0}));
    let someone = peer + 1;
    let changes = vec![Change::Set { id: rect, prop: Prop::Name, value: Json::of(&"Last edit").unwrap() }];
    let edited = BranchEvent::Edited { id: id.clone(), author: someone, rev: 8, changes };
    let version = SharedVersion { id: "theirs".into(), name: "Kept".into(), description: String::new(), time: 1, auto: false, diff: Vec::new() };
    let saved = BranchVersionEvent::Saved { branch: id.clone(), author: someone, version };
    let archived = BranchEvent::State { id: id.clone(), author: someone, status: BranchStatus::Archived, rev: 9 };
    push(
        &script,
        vec![
            Event::Sync(ServerMsg::Branch(Box::new(edited))),
            Event::Sync(ServerMsg::BranchVersion(Box::new(saved))),
            Event::Sync(ServerMsg::Branch(Box::new(archived))),
            Event::Ended { reason: "The server stopped".into() },
        ],
    );
    poll(&mut s);
    let m = s.docs.iter().find(|d| d.uid == main).unwrap();
    let b = m.branches.iter().find(|b| b.id == id).unwrap();
    assert_eq!(b.state, figcraft_format::BranchState::Archived, "the server had closed it");
    assert_eq!(b.head.node(rect).unwrap().name, "Last edit", "with the edit made before");
    assert!(b.versions.iter().any(|v| v.name == "Kept"), "and the version saved before");
    // What the session brought is the file's to save.
    assert!(m.is_dirty(), "the saved copy doesn't have it yet");
    let index = s.docs.iter().position(|d| d.uid == main).unwrap();
    ok(&mut s, "doc.switch", json!({"index":index}));
    ok(&mut s, "file.save", json!({}));
    let reopened = reopen(&path);
    let b = reopened.ds().unwrap().branches.iter().find(|b| b.id == id).unwrap().clone();
    assert_eq!(b.state, figcraft_format::BranchState::Archived);
    assert_eq!(b.head.node(rect).unwrap().name, "Last edit");
    assert!(b.versions.iter().any(|v| v.name == "Kept"));
}

#[test]
fn rejoining_after_a_lost_merge_keeps_later_edits_but_not_the_merge() {
    let doc = base();
    let (frame, rect) = frame_and_rect(&doc);
    let (mut s, script, mut server, peer) = reviewing_guest(&doc);
    let main = s.active;
    let id = ok(&mut s, "branch.create", json!({}))["id"].clone();
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "node.set", json!({"id":rect,"props":{"name":"Proposal"}}));
    exchange(&mut s, &script, &mut server, peer);
    assert_eq!(ok(&mut s, "branch.merge", json!({"id":id}))["pending"], true);
    ok(&mut s, "doc.switch", json!({"index":main}));
    ok(&mut s, "node.set", json!({"id":frame,"props":{"name":"After merge"}}));
    // Neither the merge nor the later edit reaches the server, and the session can't go on.
    lose_session(&mut s, &script, &mut server, peer);
    rejoin(&mut s, &script, &mut server);
    let doc = server.document();
    assert_eq!(doc.node(frame).unwrap().name, "After merge");
    assert_ne!(doc.node(rect).unwrap().name, "Proposal", "the undecided merge isn't replayed as an edit");
    assert_eq!(server.state().unwrap().branches[0].status, figcraft_collab::BranchStatus::Active);
}

#[test]
fn a_session_that_fails_for_good_settles_the_merge_and_rejoining_brings_back_what_the_server_took() {
    // The merge never reached the server, or it did and only its answer was lost.
    for reached in [false, true] {
        let doc = base();
        let (frame, rect) = frame_and_rect(&doc);
        let (mut s, script, mut server, peer) = reviewing_guest(&doc);
        let main = s.active;
        let id = ok(&mut s, "branch.create", json!({}))["id"].clone();
        exchange(&mut s, &script, &mut server, peer);
        ok(&mut s, "node.set", json!({"id":rect,"props":{"name":"Proposal"}}));
        exchange(&mut s, &script, &mut server, peer);
        assert_eq!(ok(&mut s, "branch.merge", json!({"id":id}))["pending"], true);
        ok(&mut s, "doc.switch", json!({"index":main}));
        ok(&mut s, "node.set", json!({"id":frame,"props":{"name":"After merge"}}));
        if reached {
            s.live_sync();
            let _ = relay(&script, &mut server, peer);
        }
        lose_session(&mut s, &script, &mut server, peer);
        // Nothing can decide it now: the design goes back to what it was without it, and the
        // branch can be worked on.
        let ds = s.ds().unwrap();
        assert_ne!(ds.doc.node(rect).unwrap().name, "Proposal", "reached {reached}");
        assert_eq!(ds.doc.node(frame).unwrap().name, "After merge");
        assert!(ds.pending_merge.is_none());
        rejoin(&mut s, &script, &mut server);
        let ds = s.ds().unwrap();
        assert_eq!(ds.doc.node(rect).unwrap().name == "Proposal", reached, "the server's version decides");
        assert_eq!(server.document().node(rect).unwrap().name == "Proposal", reached, "nothing takes the merge back or resends it");
        assert_eq!(server.document().node(frame).unwrap().name, "After merge");
    }
}

#[test]
fn a_lost_session_refuses_shared_merges_and_reviews_until_it_rejoins() {
    let doc = base();
    let (_, rect) = frame_and_rect(&doc);
    let (mut s, script, mut server, peer) = reviewing_guest(&doc);
    let main = s.active;
    let id = ok(&mut s, "branch.create", json!({}))["id"].clone();
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "node.set", json!({"id":rect,"props":{"name":"Proposal"}}));
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "doc.switch", json!({"index":main}));
    lose_session(&mut s, &script, &mut server, peer);
    assert!(s.execute("branch.merge", &json!({"id":id})).is_err(), "the server decides shared merges");
    assert!(s.execute("branch.requestReview", &json!({"id":id,"reviewer":"Pat","note":"Spacing"})).is_err());
    assert!(ok(&mut s, "branch.list", json!({}))[0]["state"] == "active");
    let peer = rejoin(&mut s, &script, &mut server);
    assert_ne!(server.document().node(rect).unwrap().name, "Proposal");
    assert_eq!(server.state().unwrap().branches[0].status, figcraft_collab::BranchStatus::Active);
    assert!(ok(&mut s, "branch.review", json!({"id":id}))["reviewers"].as_object().is_none_or(Map::is_empty));
    // Back in the session, the merge goes to the server.
    assert_eq!(ok(&mut s, "branch.merge", json!({"id":id}))["pending"], true);
    exchange(&mut s, &script, &mut server, peer);
    assert_eq!(server.document().node(rect).unwrap().name, "Proposal");
}

/// A guest whose merge of a branch renaming the rectangle to "Proposal" and adding a page waits for
/// the server, on the main tab: (session, script, server, peer, branch id, frame, rectangle).
fn merge_waiting() -> (Session, Arc<Mutex<Script>>, figcraft_collab::Server, u32, Value, NodeId, NodeId) {
    let doc = base();
    let (frame, rect) = frame_and_rect(&doc);
    let (mut s, script, mut server, peer) = reviewing_guest(&doc);
    let main = s.active;
    let id = ok(&mut s, "branch.create", json!({}))["id"].clone();
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "node.set", json!({"id":rect,"props":{"name":"Proposal"}}));
    ok(&mut s, "page.add", json!({"name":"Proposed page"}));
    exchange(&mut s, &script, &mut server, peer);
    assert_eq!(ok(&mut s, "branch.merge", json!({"id":id}))["pending"], true);
    ok(&mut s, "doc.switch", json!({"index":main}));
    (s, script, server, peer, id, frame, rect)
}

#[test]
fn edits_on_top_of_a_merge_the_server_refuses_go_on_without_it_or_beside_the_file() {
    use figcraft_collab::{BranchReq, Client, ClientMsg};
    use figcraft_doc::branch_review::{BranchReview, Decision};
    let (mut s, script, mut server, peer, id, frame, _) = merge_waiting();
    let name_of = |s: &Session, page: NodeId| s.ds().unwrap().doc.node(page).map(|n| n.name.clone());
    let added = |s: &Session| s.ds().unwrap().doc.pages.iter().copied().find(|p| name_of(s, *p).is_some_and(|n| n.starts_with("Proposed page")));
    // Before the server decides: an edit to the page the merge brings, and one to main's own frame.
    let page = added(&s).expect("the merge brings the page");
    ok(&mut s, "node.set", json!({"id":page,"props":{"name":"Proposed page, edited"}}));
    ok(&mut s, "node.set", json!({"id":frame,"props":{"name":"Independent edit"}}));
    s.live_sync();
    let changes = |script: &Arc<Mutex<Script>>| script.lock().unwrap().msgs.iter().filter(|m| matches!(m, ClientMsg::Changes { .. })).count();
    assert_eq!(changes(&script), 0, "they wait for the merge's decision");
    // Someone asks for changes before the merge reaches the server: it is refused.
    let ClientMsg::Hello(h) = Client::hello("f", "", "Lee", "") else { panic!() };
    let (lee, _) = server.join(h).unwrap();
    let id = id.as_str().unwrap().to_owned();
    for decision in [Decision::Requested, Decision::ChangesRequested] {
        let review = BranchReview { decision, note: String::new() };
        server.receive(lee, ClientMsg::Branch(Box::new(BranchReq::Review { id: id.clone(), reviewer: "Lee".into(), review })));
    }
    exchange(&mut s, &script, &mut server, peer);
    exchange(&mut s, &script, &mut server, peer);
    let on_server = |page: &str| server.document().pages.iter().any(|p| server.document().node(*p).is_some_and(|n| n.name.starts_with(page)));
    assert!(!on_server("Proposed page"), "the merge isn't in the file");
    assert_eq!(server.document().node(frame).unwrap().name, "Independent edit", "what didn't build on it went");
    assert!(added(&s).is_none(), "the file is as the server has it");
    let beside = s.docs.iter().find(|d| d.doc.name.ends_with("(with the refused merge)")).expect("a copy beside the file");
    assert!(
        beside.doc.pages.iter().any(|p| beside.doc.node(*p).is_some_and(|n| n.name == "Proposed page, edited")),
        "the edit that built on the merge is kept"
    );
    assert!(s.message.as_deref().is_some_and(|m| m.contains("with the refused merge")));
}

#[test]
fn a_frame_deleted_once_a_refused_merge_emptied_it_stays_on_main_with_its_layers() {
    use figcraft_collab::{BranchReq, Client, ClientMsg};
    use figcraft_doc::branch_review::{BranchReview, Decision};
    let doc = base();
    let (frame, rect) = frame_and_rect(&doc);
    let (mut s, script, mut server, peer) = reviewing_guest(&doc);
    let main = s.active;
    let id = ok(&mut s, "branch.create", json!({}))["id"].as_str().unwrap().to_owned();
    exchange(&mut s, &script, &mut server, peer);
    // The branch moves the rectangle out of the frame; after the merge, the empty frame goes.
    let page = s.ds().unwrap().doc.first_page().unwrap();
    ok(&mut s, "node.reparent", json!({"ids":[rect],"parent":page}));
    exchange(&mut s, &script, &mut server, peer);
    assert_eq!(ok(&mut s, "branch.merge", json!({"id":id}))["pending"], true);
    ok(&mut s, "doc.switch", json!({"index":main}));
    ok(&mut s, "edit.delete", json!({"ids":[frame]}));
    // Someone asks for changes before the merge reaches the server: it is refused.
    let ClientMsg::Hello(h) = Client::hello("f", "", "Lee", "") else { panic!() };
    let (lee, _) = server.join(h).unwrap();
    for decision in [Decision::Requested, Decision::ChangesRequested] {
        let review = BranchReview { decision, note: String::new() };
        server.receive(lee, ClientMsg::Branch(Box::new(BranchReq::Review { id: id.clone(), reviewer: "Lee".into(), review })));
    }
    exchange(&mut s, &script, &mut server, peer);
    exchange(&mut s, &script, &mut server, peer);
    assert_eq!(server.document().node(rect).map(|n| n.parent), Some(Some(frame)), "nobody deleted the rectangle");
    assert_eq!(s.ds().unwrap().doc.node(rect).map(|n| n.parent), Some(Some(frame)), "the file is as the server has it");
    let beside = s.docs.iter().find(|d| d.doc.name.ends_with("(with the refused merge)")).expect("a copy beside the file");
    assert!(beside.doc.node(frame).is_none() && beside.doc.node(rect).is_some(), "the deletion is kept there");
}

#[test]
fn an_edit_someone_made_first_settles_and_leaves_the_branch_mergeable() {
    // Whichever reaches the server second changes nothing; over these orders, both do.
    for seed in 97..103 {
        let mut room = Room::new(base(), 2, seed);
        room.settle();
        let (_, rect) = frame_and_rect(room.server.document());
        let id = ok(room.s(0), "branch.create", json!({}))["id"].clone();
        room.settle();
        ok(room.s(1), "branch.open", json!({"id":id}));
        // Both make the same change at once.
        for i in 0..2 {
            ok(room.s(i), "node.set", json!({"id":rect,"props":{"name":"Same"}}));
        }
        room.settle();
        let merged = room.s(1).execute("branch.merge", &json!({"id":id}));
        assert!(merged.is_ok(), "seed {seed}: {merged:?}");
        room.settle();
        assert_eq!(room.server.document().node(rect).unwrap().name, "Same");
    }
}

#[test]
fn an_acknowledgement_from_before_a_reconnect_settles_nothing_sent_after_it() {
    use figcraft_collab::{BranchReq, Change, Client, ClientMsg, Json, Outgoing, Prop};
    let doc = base();
    let (frame, rect) = frame_and_rect(&doc);
    let (mut s, script, mut server, peer) = reviewing_guest(&doc);
    let id = ok(&mut s, "branch.create", json!({}))["id"].as_str().unwrap().to_owned();
    exchange(&mut s, &script, &mut server, peer);
    // Someone makes the same rename first; the answers to both wait for a gesture here.
    let ClientMsg::Hello(h) = Client::hello("f", "", "Lee", "") else { panic!() };
    let (lee, _) = server.join(h).unwrap();
    ok(&mut s, "node.set", json!({"id":rect,"props":{"name":"Same"}}));
    s.live_sync();
    let theirs = vec![Change::Set { id: rect, prop: Prop::Name, value: Json::of(&"Same").unwrap() }];
    let mut events: Vec<Event> = server
        .receive(lee, ClientMsg::Branch(Box::new(BranchReq::Edit { id: id.clone(), changes: theirs })))
        .into_iter()
        .filter_map(|o| match o {
            Outgoing::All(m) => Some(Event::Sync(m)),
            Outgoing::To(to, m) if to == peer => Some(Event::Sync(m)),
            Outgoing::Others(from, m) if from == lee => Some(Event::Sync(m)),
            _ => None,
        })
        .collect();
    s.begin_interaction("Rename").unwrap();
    events.extend(relay(&script, &mut server, peer));
    push(&script, events);
    poll(&mut s);
    // The connection drops and comes back before the gesture ends, which then makes an edit.
    push(&script, vec![Event::Status(crate::live::Status::Reconnecting { attempt: 1 })]);
    poll(&mut s);
    server.leave(peer);
    let ClientMsg::Hello(mut h) = Client::hello("f", "", "Me", "") else { panic!() };
    h.resume = s.live_of(s.docs[crate::branches::file_tab(&s)].uid).client().map(Client::resume);
    let (peer, out) = server.join(h).unwrap();
    let mut incoming = vec![Event::Welcome { info: info(Role::Guest, peer), peers: vec![] }];
    incoming.extend(out.into_iter().filter_map(|o| match o {
        Outgoing::To(to, m) if to == peer => Some(Event::Sync(m)),
        _ => None,
    }));
    push(&script, incoming);
    poll(&mut s);
    s.preview(|d, _| {
        d.node_mut(frame).unwrap().name = "Gesture".into();
        Ok(())
    })
    .unwrap();
    s.commit_interaction().unwrap();
    s.live_sync();
    poll(&mut s);
    assert_eq!(s.ds().unwrap().doc.node(frame).unwrap().name, "Gesture", "the answer from before isn't this edit's");
    assert!(s.execute("branch.merge", &json!({"id":id})).is_err_and(|e| e.to_string().contains("confirm")), "the edit isn't confirmed yet");
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "branch.merge", json!({"id":id}));
}

#[test]
fn a_queued_branch_edit_that_no_longer_goes_on_after_a_reconnect_keeps_its_design_beside_it() {
    let mut room = Room::new(base(), 2, 99);
    room.settle();
    let (frame, _) = frame_and_rect(room.server.document());
    let id = ok(room.s(0), "branch.create", json!({}))["id"].clone();
    let other: NodeId =
        serde_json::from_value(ok(room.s(0), "node.create", json!({"type":"frame","x":400,"y":0,"width":100,"height":100}))["id"].clone()).unwrap();
    room.settle();
    // The frame goes into the other frame here, and the connection drops before that reaches the
    // server; someone puts the other frame into this one meanwhile.
    ok(room.s(0), "node.reparent", json!({"ids":[frame],"parent":other}));
    room.disconnect(0);
    ok(room.s(1), "branch.open", json!({"id":id}));
    ok(room.s(1), "node.reparent", json!({"ids":[other],"parent":frame}));
    room.settle();
    room.reconnect(0);
    room.settle();
    let s = room.s(0);
    assert_eq!(s.ds().unwrap().doc.node(other).unwrap().parent, Some(frame), "the tab shows the branch as the server has it");
    let beside = s.docs.iter().find(|d| d.doc.node(frame).is_some_and(|n| n.parent == Some(other))).expect("the design as it was here, beside it");
    assert!(beside.branch_of.is_none(), "a copy of its own");
    assert!(s.message.as_deref().is_some_and(|m| m.contains(&beside.doc.name)), "{:?}", s.message);
}

#[test]
fn a_busy_branch_tab_that_cannot_take_the_servers_change_keeps_its_own_design_beside_it() {
    let mut room = Room::new(base(), 2, 95);
    room.settle();
    let (frame, _) = frame_and_rect(room.server.document());
    let id = ok(room.s(0), "branch.create", json!({}))["id"].clone();
    let other: NodeId =
        serde_json::from_value(ok(room.s(0), "node.create", json!({"type":"frame","x":400,"y":0,"width":100,"height":100}))["id"].clone()).unwrap();
    room.settle();
    // Mid-gesture, the frame goes into the other frame here while the connection drops; someone
    // puts the other frame into this one meanwhile. Each is fine alone; together they would make
    // a loop.
    room.s(0).begin_interaction("Move").unwrap();
    room.s(0).preview(|d, _| Ok(d.reparent(frame, other, None)?)).unwrap();
    room.disconnect(0);
    ok(room.s(1), "branch.open", json!({"id":id}));
    ok(room.s(1), "node.reparent", json!({"ids":[other],"parent":frame}));
    room.settle();
    room.reconnect(0);
    room.settle();
    room.s(0).commit_interaction().unwrap();
    room.settle();
    let s = room.s(0);
    assert_eq!(s.ds().unwrap().doc.node(other).unwrap().parent, Some(frame), "the tab shows the branch as the server has it");
    let beside = s.docs.iter().find(|d| d.doc.node(frame).is_some_and(|n| n.parent == Some(other))).expect("the design as it was here, beside it");
    assert!(beside.branch_of.is_none(), "a copy of its own");
    assert!(s.message.as_deref().is_some_and(|m| m.contains(&beside.doc.name)), "{:?}", s.message);
}

/// The rectangle's name in the file at `path`, opened anew (and then deleted).
fn saved_name(path: &std::path::Path, rect: NodeId) -> String {
    reopen(path).doc().unwrap().node(rect).unwrap().name.clone()
}

#[test]
fn leaving_during_a_version_preview_keeps_the_undecided_merge_out() {
    let (mut s, _script, _server, _peer, _, _, rect) = merge_waiting();
    assert!(!s.ds().unwrap().versions.is_empty(), "the file before the merge is in its history");
    ok(&mut s, "version.preview", json!({"index":0}));
    ok(&mut s, "collab.leave", json!({}));
    poll(&mut s);
    ok(&mut s, "version.exitPreview", json!({}));
    assert_ne!(s.ds().unwrap().doc.node(rect).unwrap().name, "Proposal");
    let path = temp_file("left-in-preview");
    ok(&mut s, "file.saveAs", json!({"path":path}));
    assert_ne!(saved_name(&path, rect), "Proposal");
}

#[test]
fn a_failed_command_right_after_leaving_keeps_the_undecided_merge_out() {
    let (mut s, _script, _server, _peer, _, _, rect) = merge_waiting();
    ok(&mut s, "collab.leave", json!({}));
    assert!(s.execute("branch.merge", &json!({"id":"missing"})).is_err());
    assert_ne!(s.ds().unwrap().doc.node(rect).unwrap().name, "Proposal");
    let path = temp_file("failed-after-leaving");
    ok(&mut s, "file.saveAs", json!({"path":path}));
    assert_ne!(saved_name(&path, rect), "Proposal");
}

#[test]
fn leaving_on_a_page_the_undecided_merge_added_opens_a_page_still_there() {
    let (mut s, ..) = merge_waiting();
    let last = s.ds().unwrap().doc.pages.len() - 1;
    ok(&mut s, "page.select", json!({"index":last}));
    ok(&mut s, "collab.leave", json!({}));
    poll(&mut s);
    let ds = s.ds().unwrap();
    assert!(ds.doc.pages.len() <= last, "the merge's page is gone");
    assert!(ds.doc.pages.contains(&ds.page));
}

/// A file path of the system's temporary folder for test `name`.
fn temp_file(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("figcraft-{name}-{}.figcraft", std::process::id()))
}

/// The file at `path` opened anew (and then deleted).
fn reopen(path: &std::path::Path) -> Session {
    let mut s = Session::new();
    ok(&mut s, "file.open", json!({"path":path}));
    let _ = std::fs::remove_file(path);
    s
}

#[test]
fn a_save_while_a_merge_waits_keeps_the_merge_out_of_the_file() {
    let (mut s, script, mut server, peer, _, frame, rect) = merge_waiting();
    ok(&mut s, "node.set", json!({"id":frame,"props":{"name":"After merge"}}));
    let path = temp_file("pending-merge");
    ok(&mut s, "file.saveAs", json!({"path":path}));
    assert_eq!(s.ds().unwrap().doc.node(rect).unwrap().name, "Proposal", "the tab still shows the merge");
    assert!(s.ds().unwrap().is_dirty(), "the merge isn't saved yet");
    lose_session(&mut s, &script, &mut server, peer);
    let mut reopened = reopen(&path);
    let saved = reopened.doc().unwrap();
    assert_ne!(saved.node(rect).unwrap().name, "Proposal");
    assert_eq!(saved.node(frame).unwrap().name, "After merge", "edits made since are saved");
    assert_eq!(ok(&mut reopened, "branch.list", json!({}))[0]["state"], "active");
}

#[test]
fn an_edit_on_top_of_a_waiting_merge_is_never_saved_without_it() {
    let (mut s, script, mut server, peer, _, _, rect) = merge_waiting();
    ok(&mut s, "node.set", json!({"id":rect,"props":{"name":"Final"}}));
    let path = temp_file("edit-on-merge");
    let err = s.execute("file.saveAs", &json!({"path":path})).unwrap_err().to_string();
    assert!(err.contains("server decides"), "{err}");
    assert!(!path.exists());
    assert!(s.execute("file.saveAs", &json!({"data":true})).is_err(), "nor downloaded");
    // Once the server takes the merge, the file saves with the later edit.
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "file.saveAs", json!({"path":path}));
    assert_eq!(reopen(&path).doc().unwrap().node(rect).unwrap().name, "Final");
}

#[test]
fn a_style_of_a_waiting_merge_used_on_main_waits_for_the_decision_or_goes_with_the_copy() {
    let doc = base();
    let (frame, rect) = frame_and_rect(&doc);
    let (mut s, script, mut server, peer) = reviewing_guest(&doc);
    let main = s.active;
    let id = ok(&mut s, "branch.create", json!({}))["id"].clone();
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "style.create", json!({"type":"paint","name":"Brand","from":rect}));
    exchange(&mut s, &script, &mut server, peer);
    assert_eq!(ok(&mut s, "branch.merge", json!({"id":id}))["pending"], true);
    ok(&mut s, "doc.switch", json!({"index":main}));
    // Main's frame takes the style the merge brings while the server decides.
    ok(&mut s, "style.apply", json!({"ids":[frame],"style":"Brand"}));
    let path = temp_file("style-of-merge");
    let err = s.execute("file.saveAs", &json!({"path":path})).unwrap_err().to_string();
    assert!(err.contains("server decides"), "a save would link to a style the file doesn't have: {err}");
    assert!(!path.exists());
    // A recovery copy keeps the edit with the style, marked as carrying some of the merge.
    let (copy, _, _, carries) = crate::branches::recovery_copy_marked(&s, s.ds().unwrap());
    let link = copy.node(frame).unwrap().styles.fill.clone().expect("the frame links to the style");
    assert!(carries && copy.styles.iter().any(|st| st.id == link));
    // The session ends undecided: the edit can't do without the merge, so it is kept beside the
    // file with the style it links to.
    ok(&mut s, "collab.leave", json!({}));
    poll(&mut s);
    let beside = s.docs.iter().find(|d| d.doc.name.ends_with("(with the undecided merge)")).expect("a copy beside the file");
    let link = beside.doc.node(frame).unwrap().styles.fill.clone().expect("the frame links to the style");
    assert!(beside.doc.styles.iter().any(|st| st.id == link), "and the copy has it");
    let m = s.docs.iter().find(|d| d.doc.node(frame).is_some() && d.pending_merge.is_none() && !d.doc.name.ends_with(")")).unwrap();
    let links = m.doc.node(frame).unwrap().styles.fill.clone();
    assert!(links.is_none_or(|l| m.doc.styles.iter().any(|st| st.id == l)), "the file links to no style it lacks");
}

#[test]
fn a_style_of_a_refused_merge_used_on_main_stays_off_main_and_goes_with_the_copy() {
    use figcraft_collab::{BranchReq, Client, ClientMsg};
    use figcraft_doc::branch_review::{BranchReview, Decision};
    let doc = base();
    let (frame, rect) = frame_and_rect(&doc);
    let (mut s, script, mut server, peer) = reviewing_guest(&doc);
    let main = s.active;
    let id = ok(&mut s, "branch.create", json!({}))["id"].as_str().unwrap().to_owned();
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "style.create", json!({"type":"paint","name":"Brand","from":rect}));
    exchange(&mut s, &script, &mut server, peer);
    assert_eq!(ok(&mut s, "branch.merge", json!({"id":id}))["pending"], true);
    ok(&mut s, "doc.switch", json!({"index":main}));
    // Main's frame takes the style the merge brings while the server decides; then it refuses.
    ok(&mut s, "style.apply", json!({"ids":[frame],"style":"Brand"}));
    let ClientMsg::Hello(h) = Client::hello("f", "", "Lee", "") else { panic!() };
    let (lee, _) = server.join(h).unwrap();
    for decision in [Decision::Requested, Decision::ChangesRequested] {
        let review = BranchReview { decision, note: String::new() };
        server.receive(lee, ClientMsg::Branch(Box::new(BranchReq::Review { id: id.clone(), reviewer: "Lee".into(), review })));
    }
    exchange(&mut s, &script, &mut server, peer);
    exchange(&mut s, &script, &mut server, peer);
    let linked = |d: &figcraft_doc::Document| d.node(frame).unwrap().styles.fill.clone();
    assert!(server.document().styles.is_empty() && linked(server.document()).is_none(), "main on the server links to nothing");
    let m = s.docs.iter().find(|d| d.doc.node(frame).is_some() && !d.doc.name.ends_with(")")).unwrap();
    assert!(m.doc.styles.is_empty() && linked(&m.doc).is_none(), "the file is as the server has it");
    let beside = s.docs.iter().find(|d| d.doc.name.ends_with("(with the refused merge)")).expect("a copy beside the file");
    let link = linked(&beside.doc).expect("the copy keeps the link");
    assert!(beside.doc.styles.iter().any(|st| st.id == link), "and the style it links to");
}

#[test]
fn a_copy_of_a_waiting_merges_image_layer_saves_with_its_image() {
    use base64::Engine as _;
    let doc = base();
    let (mut s, script, mut server, peer) = reviewing_guest(&doc);
    let main = s.active;
    let id = ok(&mut s, "branch.create", json!({}))["id"].clone();
    exchange(&mut s, &script, &mut server, peer);
    let image = image::RgbaImage::from_fn(20, 10, |x, y| image::Rgba([x as u8, y as u8, 120, 255]));
    let mut bytes = std::io::Cursor::new(Vec::new());
    image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
    let data = base64::engine::general_purpose::STANDARD.encode(bytes.into_inner());
    let placed = ok(&mut s, "file.import", json!({"files":[{"data":data,"name":"photo.png"}],"x":0,"y":300}));
    let layer = crate::params::id_of(&placed["ids"][0]).unwrap();
    exchange(&mut s, &script, &mut server, peer);
    assert_eq!(ok(&mut s, "branch.merge", json!({"id":id}))["pending"], true);
    ok(&mut s, "doc.switch", json!({"index":main}));
    // A copy of the layer the merge brings, made while the server decides: it is the file's own.
    let copy = crate::params::id_of(&ok(&mut s, "edit.duplicate", json!({"ids":[layer]}))["ids"][0]).unwrap();
    let path = temp_file("copy-of-merged-image");
    ok(&mut s, "file.saveAs", json!({"path":path}));
    let reopened = reopen(&path);
    let doc = reopened.doc().unwrap();
    let used = figcraft_doc::used_images(doc);
    assert!(doc.node(copy).is_some() && !used.is_empty(), "the copy is saved with its fill");
    assert!(used.iter().all(|hash| doc.images.contains_key(hash)), "and the image it shows");
}

#[test]
fn a_refused_merge_leaves_no_version_of_it_in_the_file() {
    use figcraft_collab::{ClientMsg, Outgoing};
    let (mut s, script, mut server, peer, _, _, rect) = merge_waiting();
    assert!(s.execute("file.saveVersion", &json!({"name":"During"})).is_err());
    assert_eq!(ok(&mut s, "version.autosave", json!({}))["saved"], false);
    // The server refuses the merge (its file is full, say).
    s.live_sync();
    let msgs = std::mem::take(&mut script.lock().unwrap().msgs);
    let batch = msgs.iter().find_map(|m| if let ClientMsg::Merge { batch_id, .. } = m { Some(*batch_id) } else { None }).unwrap();
    let out = server.refuse_batch(peer, batch, "File capacity reached".into(), vec![]);
    push(&script, out.into_iter().filter_map(|o| if let Outgoing::To(_, m) = o { Some(Event::Sync(m)) } else { None }).collect());
    poll(&mut s);
    assert_ne!(s.ds().unwrap().doc.node(rect).unwrap().name, "Proposal");
    ok(&mut s, "file.saveVersion", json!({"name":"After"}));
    let path = temp_file("refused-merge-versions");
    ok(&mut s, "file.saveAs", json!({"path":path}));
    let reopened = reopen(&path);
    let ds = reopened.ds().unwrap();
    assert!(!ds.versions.is_empty());
    for v in &ds.versions {
        assert_ne!(v.document().unwrap().node(rect).unwrap().name, "Proposal", "version {}", v.name);
    }
}

#[test]
fn leaving_before_the_merge_is_decided_lets_the_branch_merge_locally() {
    let (mut s, _script, _server, _peer, id, frame, rect) = merge_waiting();
    ok(&mut s, "node.set", json!({"id":frame,"props":{"name":"After merge"}}));
    ok(&mut s, "collab.leave", json!({}));
    poll(&mut s);
    let shown = &s.ds().unwrap().doc;
    assert_ne!(shown.node(rect).unwrap().name, "Proposal", "back without the undecided merge");
    assert_eq!(shown.node(frame).unwrap().name, "After merge", "keeping the edits made since");
    ok(&mut s, "branch.merge", json!({"id":id}));
    let path = temp_file("left-then-merged");
    ok(&mut s, "file.saveAs", json!({"path":path}));
    assert!(!s.ds().unwrap().is_dirty());
    let mut reopened = reopen(&path);
    let doc = reopened.doc().unwrap();
    assert_eq!((doc.node(rect).unwrap().name.as_str(), doc.node(frame).unwrap().name.as_str()), ("Proposal", "After merge"));
    assert_eq!(ok(&mut reopened, "branch.list", json!({}))[0]["state"], "merged");
}

#[test]
fn a_download_while_a_merge_waits_leaves_the_merge_unsaved() {
    let (mut s, _script, _server, _peer, _, _, rect) = merge_waiting();
    let download = ok(&mut s, "file.saveAs", json!({"data":true}))["download"].clone();
    ok(&mut s, "file.markSaved", json!({"download": download}));
    assert!(s.ds().unwrap().is_dirty(), "the download doesn't hold the merge");
    // Delivery acknowledged after an edit that needs the merge: still only what was downloaded.
    let download = ok(&mut s, "file.saveAs", json!({"data":true}))["download"].clone();
    ok(&mut s, "node.set", json!({"id":rect,"props":{"name":"Final"}}));
    ok(&mut s, "file.markSaved", json!({"download": download}));
    assert!(s.ds().unwrap().is_dirty());
}

#[test]
fn a_download_acknowledged_after_the_merge_is_accepted_leaves_the_merge_unsaved() {
    let (mut s, script, mut server, peer, _, frame, rect) = merge_waiting();
    let download = ok(&mut s, "file.saveAs", json!({"data":true}))["download"].clone();
    exchange(&mut s, &script, &mut server, peer);
    assert_eq!(s.ds().unwrap().doc.node(rect).unwrap().name, "Proposal", "accepted");
    ok(&mut s, "node.set", json!({"id":frame,"props":{"name":"Later"}}));
    ok(&mut s, "file.markSaved", json!({"download": download}));
    let ds = s.ds().unwrap();
    assert!(ds.is_dirty(), "the download held neither the merge nor the later edit");
    assert_ne!(ds.saved_doc.node(rect).unwrap().name, "Proposal");
}

#[test]
fn a_session_ending_during_a_gesture_leaves_no_way_back_to_the_merge() {
    let (mut s, script, _server, _peer, _, frame, rect) = merge_waiting();
    s.begin_interaction("Move").unwrap();
    let props = serde_json::Map::from_iter([("x".to_string(), json!(40.0))]);
    s.preview(|d, _| crate::cmd::props::apply("node.set", d, frame, &props)).unwrap();
    push(&script, vec![Event::Status(crate::live::Status::Off)]);
    poll(&mut s);
    s.cancel_interaction().unwrap();
    assert_ne!(s.ds().unwrap().doc.node(rect).unwrap().name, "Proposal");
    let path = temp_file("ended-in-gesture");
    ok(&mut s, "file.saveAs", json!({"path":path}));
    assert_ne!(saved_name(&path, rect), "Proposal");
}

#[test]
fn the_merging_branchs_own_review_compares_with_main_without_the_undecided_merge() {
    let (mut s, script, mut server, peer, id, _, _) = merge_waiting();
    let review = ok(&mut s, "branch.review", json!({"id":id}));
    assert_eq!(review["main"]["layers"], json!([]), "what the merge brings isn't main's yet: {review}");
    assert_ne!(review["branch"]["layers"], json!([]), "it is still the branch's to bring");
    // Accepted, the branch is merged and main has it.
    exchange(&mut s, &script, &mut server, peer);
    let review = ok(&mut s, "branch.review", json!({"id":id}));
    assert_ne!(review["main"]["layers"], json!([]));
}

#[test]
fn another_branchs_review_leaves_out_a_merge_the_server_hasnt_decided() {
    let doc = base();
    let (_, rect) = frame_and_rect(&doc);
    let (mut s, script, mut server, peer) = reviewing_guest(&doc);
    let main = s.active;
    let merged = ok(&mut s, "branch.create", json!({"name":"Merged"}))["id"].clone();
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "node.set", json!({"id":rect,"props":{"name":"Proposal"}}));
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "doc.switch", json!({"index":main}));
    let other = ok(&mut s, "branch.create", json!({"name":"Other"}))["id"].clone();
    exchange(&mut s, &script, &mut server, peer);
    assert_eq!(ok(&mut s, "branch.merge", json!({"id":merged}))["pending"], true);
    let review = ok(&mut s, "branch.review", json!({"id":other}));
    assert_eq!(review["main"]["layers"], json!([]), "the undecided merge isn't a change on main: {review}");
    // Accepted, it is.
    exchange(&mut s, &script, &mut server, peer);
    let review = ok(&mut s, "branch.review", json!({"id":other}));
    assert_ne!(review["main"]["layers"], json!([]));
}

#[test]
fn a_group_that_leaves_polls_and_fails_keeps_the_undecided_merge_out() {
    let (mut s, _script, _server, _peer, _, _, rect) = merge_waiting();
    let failed = s.grouped("Leave and fail", |s| {
        s.execute("collab.leave", &json!({}))?;
        poll(s);
        Err::<(), _>(crate::EngineError::Other("failed".into()))
    });
    assert!(failed.is_err());
    let path = temp_file("group-left");
    ok(&mut s, "file.saveAs", json!({"path":path}));
    assert_ne!(saved_name(&path, rect), "Proposal", "the merge the server never decided isn't saved");
}

#[test]
fn a_file_with_an_undecided_merge_is_not_shared_anew() {
    let (mut s, ..) = merge_waiting();
    for (cmd, p) in [("collab.host", json!({})), ("collab.publish", json!({"server":"127.0.0.1:1"}))] {
        let err = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(err.contains("decide a branch merge"), "{cmd}: {err}");
    }
}

#[test]
fn a_recovery_copy_keeps_the_undecided_merge_out() {
    let (mut s, _script, _server, _peer, _, frame, rect) = merge_waiting();
    // Edits made since stay; the merge doesn't.
    ok(&mut s, "node.set", json!({"id":frame,"props":{"name":"After merge"}}));
    let (doc, _, _, holds) = crate::branches::recovery_copy_marked(&s, s.ds().unwrap());
    assert_ne!(doc.node(rect).unwrap().name, "Proposal");
    assert_eq!(doc.node(frame).unwrap().name, "After merge");
    assert!(!holds, "none of the merge is in it");
    // An edit to what the merge changed keeps its value; the rest of the merge stays out. The
    // copy says it carries some of the merge.
    ok(&mut s, "node.set", json!({"id":rect,"props":{"name":"Proposal, edited"}}));
    let (doc, versions, _, holds) = crate::branches::recovery_copy_marked(&s, s.ds().unwrap());
    assert!(holds);
    assert_eq!(doc.node(rect).unwrap().name, "Proposal, edited");
    assert_eq!(doc.node(frame).unwrap().name, "After merge");
    assert!(page_names(&doc).iter().all(|n| n != "Proposed page"), "{:?}", page_names(&doc));
    assert_eq!(versions.len(), s.ds().unwrap().versions.len(), "nothing goes into the history");
}

#[test]
fn a_file_renamed_while_a_merge_waits_keeps_its_name_in_saves_and_recovery_copies() {
    let (mut s, ..) = merge_waiting();
    ok(&mut s, "file.rename", json!({"name":"Renamed while waiting"}));
    let (doc, _, _) = crate::branches::recovery_copy(&s, s.ds().unwrap());
    assert_eq!(doc.name, "Renamed while waiting");
    assert_eq!(s.ds().unwrap().saved_design().unwrap().name, "Renamed while waiting", "what a save writes");
}

#[test]
fn a_hugging_frame_fits_its_children_once_the_undecided_merge_is_taken_out() {
    let (mut s, script, mut server, peer) = reviewing_guest(&base());
    let main = s.active;
    let rect =
        |s: &mut Session, x: i32| crate::params::id_of(&ok(s, "shape.rectangle", json!({"x":x,"y":400,"width":40,"height":40}))["id"]).unwrap();
    let (a, b) = (rect(&mut s, 0), rect(&mut s, 50));
    let f = crate::params::id_of(&ok(&mut s, "layout.add", json!({"ids":[a, b]}))["ids"][0]).unwrap();
    ok(&mut s, "node.set", json!({"id":f,"props":{"sizingH":"hug"}}));
    exchange(&mut s, &script, &mut server, peer);
    let id = ok(&mut s, "branch.create", json!({}))["id"].clone();
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "node.set", json!({"id":a,"props":{"width":100}}));
    exchange(&mut s, &script, &mut server, peer);
    assert_eq!(ok(&mut s, "branch.merge", json!({"id":id}))["pending"], true);
    ok(&mut s, "doc.switch", json!({"index":main}));
    ok(&mut s, "node.set", json!({"id":b,"props":{"width":70}}));
    // What isn't the children's (spacing, padding) stays as it was before either change.
    let rest = |doc: &Document| doc.node(f).unwrap().width - doc.node(a).unwrap().width - doc.node(b).unwrap().width;
    let before = rest(&s.ds().unwrap().doc);
    let (doc, _, _) = crate::branches::recovery_copy(&s, s.ds().unwrap());
    assert_eq!((doc.node(a).unwrap().width, doc.node(b).unwrap().width), (40.0, 70.0));
    assert!((rest(&doc) - before).abs() < 0.01, "the copy's frame hugs its children");
    let path = temp_file("hug-while-waiting");
    ok(&mut s, "file.saveAs", json!({"path":path}));
    let reopened = reopen(&path);
    let doc = reopened.doc().unwrap();
    assert_eq!(doc.node(b).unwrap().width, 70.0);
    assert!((rest(doc) - before).abs() < 0.01, "the saved frame hugs its children");
}

/// A frame holding another, and the session: the inner frame moves out on a branch whose merge
/// waits for the server; then the outer one moves into it on main, which can't stand without
/// the merge.
fn nested_move_waiting() -> (Session, NodeId, NodeId, NodeId) {
    let (mut s, script, mut server, peer) = reviewing_guest(&base());
    let main = s.active;
    let page = s.ds().unwrap().page;
    let frame = |s: &mut Session, p: Value| crate::params::id_of(&ok(s, "node.create", p)["id"]).unwrap();
    let outer = frame(&mut s, json!({"type":"frame","x":0,"y":400,"width":200,"height":200}));
    let inner = frame(&mut s, json!({"type":"frame","parent":outer,"x":10,"y":10,"width":50,"height":50}));
    exchange(&mut s, &script, &mut server, peer);
    let id = ok(&mut s, "branch.create", json!({}))["id"].clone();
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "node.reparent", json!({"ids":[inner],"parent":page}));
    exchange(&mut s, &script, &mut server, peer);
    assert_eq!(ok(&mut s, "branch.merge", json!({"id":id}))["pending"], true);
    ok(&mut s, "doc.switch", json!({"index":main}));
    ok(&mut s, "node.reparent", json!({"ids":[outer],"parent":inner}));
    (s, page, outer, inner)
}

#[test]
fn a_recovery_copy_that_needs_the_undecided_merge_says_so() {
    let (s, page, outer, inner) = nested_move_waiting();
    let (doc, _, _, holds) = crate::branches::recovery_copy_marked(&s, s.ds().unwrap());
    assert!(holds);
    let parent = |n: NodeId| doc.node(n).unwrap().parent;
    assert_eq!((parent(inner), parent(outer)), (Some(page), Some(inner)), "both moves are kept");
}

#[test]
fn a_rollback_after_leaving_counts_as_a_change() {
    let (mut s, _script, _server, _peer, _, _, rect) = merge_waiting();
    ok(&mut s, "collab.leave", json!({}));
    s.message = None;
    // No event arrives after leaving: the poll rolls the merge back all the same.
    assert!(poll(&mut s), "the rollback is shown");
    assert!(s.message.as_deref().is_some_and(|m| m.contains("before the server decided")), "{:?}", s.message);
    assert_ne!(s.ds().unwrap().doc.node(rect).unwrap().name, "Proposal");
}

fn page_names(doc: &Document) -> Vec<String> {
    doc.pages.iter().filter_map(|p| doc.node(*p)).map(|p| p.name.clone()).collect()
}

#[test]
fn a_recovery_copy_keeps_a_layer_drawn_on_what_the_undecided_merge_added() {
    let (mut s, ..) = merge_waiting();
    let page = s.doc().unwrap().pages.iter().copied().find(|p| s.doc().unwrap().node(*p).unwrap().name == "Proposed page").unwrap();
    ok(&mut s, "page.select", json!({"id":page}));
    let drawn = crate::params::id_of(&ok(&mut s, "shape.rectangle", json!({"x":0,"y":0,"width":10,"height":10}))["id"]).unwrap();
    let (doc, _, _, holds) = crate::branches::recovery_copy_marked(&s, s.ds().unwrap());
    assert!(doc.contains(drawn) && doc.contains(page), "the layer comes back with the page it is on");
    assert!(holds, "the page is the merge's");
}

#[test]
fn a_recovery_copy_with_an_edited_layer_of_the_undecided_merge_says_so() {
    let (mut s, ..) = merge_waiting();
    let page = s.doc().unwrap().pages.iter().copied().find(|p| s.doc().unwrap().node(*p).unwrap().name == "Proposed page").unwrap();
    // The branch's own page, renamed while the merge waits: the copy has it back, edited.
    ok(&mut s, "node.set", json!({"id":page,"props":{"name":"Proposed page, renamed"}}));
    let (doc, _, _, holds) = crate::branches::recovery_copy_marked(&s, s.ds().unwrap());
    assert_eq!(doc.node(page).map(|p| p.name.as_str()), Some("Proposed page, renamed"));
    assert!(holds, "the page is the merge's");
}

#[test]
fn a_recovery_copy_keeps_an_edit_to_the_undecided_merge_when_the_history_is_full() {
    let doc = base();
    let (_, rect) = frame_and_rect(&doc);
    let (mut s, script, mut server, peer) = reviewing_guest(&doc);
    let main = s.active;
    for i in 0..figcraft_format::MAX_VERSIONS {
        ok(&mut s, "file.saveVersion", json!({"name": format!("v{i}")}));
    }
    let id = ok(&mut s, "branch.create", json!({}))["id"].clone();
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "node.set", json!({"id":rect,"props":{"name":"Proposal"}}));
    exchange(&mut s, &script, &mut server, peer);
    assert_eq!(ok(&mut s, "branch.merge", json!({"id":id}))["pending"], true);
    ok(&mut s, "doc.switch", json!({"index":main}));
    ok(&mut s, "node.set", json!({"id":rect,"props":{"name":"Proposal, edited"}}));
    let (doc, versions, _) = crate::branches::recovery_copy(&s, s.ds().unwrap());
    assert_eq!(doc.node(rect).unwrap().name, "Proposal, edited");
    assert_eq!(versions.len(), figcraft_format::MAX_VERSIONS);
}

#[test]
fn a_group_that_polls_a_refused_merge_and_fails_keeps_it_out() {
    use figcraft_collab::{ClientMsg, ServerMsg};
    let (mut s, script, _server, _peer, _, _, rect) = merge_waiting();
    s.live_sync();
    let batch_id = script.lock().unwrap().msgs.iter().find_map(|m| if let ClientMsg::Merge { batch_id, .. } = m { Some(*batch_id) } else { None });
    let refusal = ServerMsg::Reject { batch_id: batch_id.expect("the merge went out"), reason: "changes have been requested".into(), fixes: vec![] };
    push(&script, vec![Event::Sync(refusal)]);
    let failed = s.grouped("Poll and fail", |s| {
        poll(s);
        Err::<(), _>(crate::EngineError::Other("failed".into()))
    });
    assert!(failed.is_err());
    poll(&mut s);
    assert_ne!(s.ds().unwrap().doc.node(rect).unwrap().name, "Proposal", "the refused merge is undone");
    let path = temp_file("group-refused");
    ok(&mut s, "file.saveAs", json!({"path":path}));
    assert_ne!(saved_name(&path, rect), "Proposal", "the refused merge isn't saved");
}

#[test]
fn a_batch_that_leaves_and_fails_keeps_the_undecided_merge_out() {
    let (mut s, _script, _server, _peer, id, _, rect) = merge_waiting();
    let batch = |merge: Value| json!({"commands": [{"command": "collab.leave"}, {"command": "branch.merge", "params": {"id": merge}}]});
    let err = s.execute("command.batch", &batch(id)).unwrap_err().to_string();
    assert!(err.contains("after the batch"), "{err}");
    assert!(s.execute("command.batch", &batch(json!("missing"))).is_err());
    let path = temp_file("batch-left");
    ok(&mut s, "file.saveAs", json!({"path":path}));
    assert_ne!(s.ds().unwrap().doc.node(rect).unwrap().name, "Proposal");
    assert_ne!(saved_name(&path, rect), "Proposal");
}

#[test]
fn leaving_keeps_unacknowledged_review_notes_as_drafts() {
    let (mut s, script, mut server, peer) = reviewing_guest(&base());
    let main = s.active;
    let id = ok(&mut s, "branch.create", json!({}))["id"].clone();
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "branch.requestReview", json!({"id":id,"reviewer":"Pat","note":"Check the spacing"}));
    ok(&mut s, "doc.switch", json!({"index":main}));
    ok(&mut s, "collab.leave", json!({}));
    let drafts = ok(&mut s, "branch.reviewDrafts", json!({"id":id}));
    assert_eq!(drafts[0][1]["note"], "Check the spacing");
}

#[test]
fn unacknowledged_review_notes_are_there_when_the_closed_file_opens_again() {
    let (mut s, script, mut server, peer) = reviewing_guest(&base());
    let main = s.active;
    let id = ok(&mut s, "branch.create", json!({}))["id"].clone();
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "doc.switch", json!({"index":main}));
    let path = temp_file("closed-with-drafts");
    ok(&mut s, "file.saveAs", json!({"path":path}));
    ok(&mut s, "branch.requestReview", json!({"id":id,"reviewer":"Pat","note":"Check the spacing"}));
    assert!(!s.ds().unwrap().is_dirty(), "closing doesn't ask");
    ok(&mut s, "file.close", json!({}));
    // The session of a closed tab ends.
    s.live_sync();
    ok(&mut s, "file.open", json!({"path":path}));
    let _ = std::fs::remove_file(&path);
    let drafts = ok(&mut s, "branch.reviewDrafts", json!({"id":id}));
    assert_eq!(drafts[0][1]["note"], "Check the spacing");
    ok(&mut s, "branch.dismissReviewDrafts", json!({"id":id}));
    assert_eq!(ok(&mut s, "branch.reviewDrafts", json!({"id":id})), json!([]));
}

#[test]
fn review_notes_move_with_a_file_saved_somewhere_else() {
    let (mut s, script, mut server, peer) = reviewing_guest(&base());
    let main = s.active;
    let id = ok(&mut s, "branch.create", json!({}))["id"].clone();
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "doc.switch", json!({"index":main}));
    let (first, moved) = (temp_file("drafts-first"), temp_file("drafts-moved"));
    ok(&mut s, "file.saveAs", json!({"path":first}));
    ok(&mut s, "branch.requestReview", json!({"id":id,"reviewer":"Pat","note":"Check the spacing"}));
    // Refused, it is kept as a draft of the file where it is saved then; the file is saved
    // elsewhere since.
    let refused = figcraft_collab::BranchEvent::ReviewRejected { id: id.as_str().unwrap().into(), reason: "try again".into() };
    push(&script, vec![Event::Sync(figcraft_collab::ServerMsg::Branch(Box::new(refused)))]);
    poll(&mut s);
    ok(&mut s, "file.saveAs", json!({"path":moved}));
    ok(&mut s, "file.close", json!({"force":true}));
    ok(&mut s, "file.open", json!({"path":moved}));
    let _ = (std::fs::remove_file(&first), std::fs::remove_file(&moved));
    let drafts = ok(&mut s, "branch.reviewDrafts", json!({"id":id}));
    assert_eq!(drafts[0][1]["note"], "Check the spacing");
}

#[test]
fn a_review_refused_as_the_session_ends_says_why() {
    let (mut s, script, mut server, peer) = reviewing_guest(&base());
    let id = ok(&mut s, "branch.create", json!({}))["id"].clone();
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "branch.requestReview", json!({"id":id,"reviewer":"Pat","note":"Check the spacing"}));
    let refused = figcraft_collab::BranchEvent::ReviewRejected { id: id.as_str().unwrap().into(), reason: "the reviewer list is full".into() };
    push(&script, vec![Event::Sync(figcraft_collab::ServerMsg::Branch(Box::new(refused))), Event::Ended { reason: "The server stopped".into() }]);
    poll(&mut s);
    let said = s.message.clone().unwrap_or_default();
    assert!(said.contains("The server stopped") && said.contains("the reviewer list is full"), "{said}");
    assert_eq!(ok(&mut s, "branch.reviewDrafts", json!({"id":id}))[0][1]["note"], "Check the spacing");
}

#[test]
fn a_peers_review_decision_is_unsaved_work_in_a_local_file() {
    use figcraft_collab::{BranchEvent, ServerMsg};
    use figcraft_doc::branch_review::{BranchReview, Decision};
    let (mut s, script, mut server, peer) = reviewing_guest(&base());
    let main = s.active;
    let id = ok(&mut s, "branch.create", json!({}))["id"].as_str().unwrap().to_owned();
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "branch.requestReview", json!({"id":id,"reviewer":"Pat"}));
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "doc.switch", json!({"index":main}));
    let path = std::env::temp_dir().join(format!("figcraft-peer-review-{}.figcraft", std::process::id()));
    ok(&mut s, "file.saveAs", json!({"path":path}));
    assert!(!s.ds().unwrap().is_dirty());
    let review = BranchReview { decision: Decision::Approved, note: "Looks right".into() };
    let event = BranchEvent::Reviewed { id: id.clone(), rev: 9, author: peer + 1, reviewer: "Pat".into(), review };
    push(&script, vec![Event::Sync(ServerMsg::Branch(Box::new(event)))]);
    poll(&mut s);
    assert!(s.ds().unwrap().is_dirty(), "closing asks to save the decision");
    ok(&mut s, "file.save", json!({}));
    let mut reopened = Session::new();
    ok(&mut reopened, "file.open", json!({"path":path}));
    let review = ok(&mut reopened, "branch.review", json!({"id":id}));
    let _ = std::fs::remove_file(&path);
    assert_eq!(review["reviewers"]["Pat"]["note"], "Looks right");
}

#[test]
fn a_request_made_while_you_were_away_is_announced_once() {
    use figcraft_collab::{BranchEvent, ServerMsg};
    use figcraft_doc::branch_review::{BranchReview, Decision};
    let (mut s, script, mut server, peer) = reviewing_guest(&base());
    let main = s.active;
    let id = ok(&mut s, "branch.create", json!({}))["id"].as_str().unwrap().to_owned();
    exchange(&mut s, &script, &mut server, peer);
    let you = s.branch_reviewer_name(s.docs[main].uid);
    let request = BranchReview { decision: Decision::Requested, note: "Please look".into() };
    let list =
        || Event::Sync(ServerMsg::Branch(Box::new(BranchEvent::Reviews { id: id.clone(), reviewers: [(you.clone(), request.clone())].into() })));
    s.message = None;
    push(&script, vec![list()]);
    poll(&mut s);
    assert!(s.message.take().is_some_and(|m| m.contains("asked to review")));
    // The same list again (another reconnect): nothing new to say.
    push(&script, vec![list()]);
    poll(&mut s);
    assert_eq!(s.message, None);
}

#[test]
fn a_request_left_on_a_closed_branch_is_kept_but_not_announced() {
    use figcraft_collab::{BranchEvent, ServerMsg};
    use figcraft_doc::branch_review::{BranchReview, Decision};
    let (mut s, script, mut server, peer) = reviewing_guest(&base());
    let main = s.active;
    let id = ok(&mut s, "branch.create", json!({}))["id"].as_str().unwrap().to_owned();
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "branch.archive", json!({"id":id}));
    exchange(&mut s, &script, &mut server, peer);
    // Joining again, the branch's reviews still hold an unanswered request for you.
    let you = s.branch_reviewer_name(s.docs[main].uid);
    let request = BranchReview { decision: Decision::Requested, note: "Please look".into() };
    let list = BranchEvent::Reviews { id: id.clone(), reviewers: [(you.clone(), request)].into() };
    s.message = None;
    push(&script, vec![Event::Sync(ServerMsg::Branch(Box::new(list)))]);
    poll(&mut s);
    assert!(!s.message.as_deref().is_some_and(|m| m.contains("asked to review")), "{:?}", s.message);
    assert_eq!(ok(&mut s, "branch.review", json!({"id":id}))["reviewers"][&you]["note"], "Please look", "the request stays on record");
}

#[test]
fn requests_for_several_branches_in_one_reconnect_are_all_said() {
    use figcraft_collab::{BranchEvent, ServerMsg};
    use figcraft_doc::branch_review::{BranchReview, Decision};
    let (mut s, script, mut server, peer) = reviewing_guest(&base());
    let main = s.active;
    let mut branches = Vec::new();
    for name in ["Header", "Footer"] {
        ok(&mut s, "doc.switch", json!({"index":main}));
        branches.push(ok(&mut s, "branch.create", json!({"name":name}))["id"].as_str().unwrap().to_owned());
        exchange(&mut s, &script, &mut server, peer);
    }
    let you = s.branch_reviewer_name(s.docs[main].uid);
    let request = BranchReview { decision: Decision::Requested, note: "Please look".into() };
    let lists = || -> Vec<Event> {
        let list = |id: &String| BranchEvent::Reviews { id: id.clone(), reviewers: [(you.clone(), request.clone())].into() };
        branches.iter().map(|id| Event::Sync(ServerMsg::Branch(Box::new(list(id))))).collect()
    };
    s.message = None;
    // Someone joining after the lists, in the same poll, is said as well and hides neither.
    let mut batch = lists();
    batch.push(Event::PeerJoined(crate::live_tests::peer(77, "Ada")));
    push(&script, batch);
    poll(&mut s);
    let said = s.message.take().unwrap_or_default();
    assert!(said.contains("Header") && said.contains("Footer"), "both are said: {said}");
    assert!(said.contains("Ada joined"), "the join is still said: {said}");
    // The same lists again (another reconnect): nothing new to say.
    push(&script, lists());
    poll(&mut s);
    assert_eq!(s.message, None);
}

#[test]
fn a_peers_review_decision_makes_an_earlier_recovery_copy_due_again() {
    use figcraft_collab::{BranchEvent, ServerMsg};
    use figcraft_doc::branch_review::{BranchReview, Decision};
    let (mut s, script, mut server, peer) = reviewing_guest(&base());
    let main = s.active;
    let id = ok(&mut s, "branch.create", json!({}))["id"].as_str().unwrap().to_owned();
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "branch.requestReview", json!({"id":id,"reviewer":"Pat"}));
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "doc.switch", json!({"index":main}));
    let copied = crate::branches::stamp(&s, s.ds().unwrap());
    let review = BranchReview { decision: Decision::ChangesRequested, note: "Tighten the spacing".into() };
    let event = BranchEvent::Reviewed { id: id.clone(), rev: 9, author: peer + 1, reviewer: "Pat".into(), review };
    push(&script, vec![Event::Sync(ServerMsg::Branch(Box::new(event)))]);
    poll(&mut s);
    assert!(crate::branches::needs_copy(&s, s.ds().unwrap()));
    assert_ne!(crate::branches::stamp(&s, s.ds().unwrap()), copied, "the copy written before is out of date");
    let (_, _, branches) = crate::branches::recovery_copy(&s, s.ds().unwrap());
    let pat = &branches.iter().find(|b| b.id == id).unwrap().reviewers["Pat"];
    assert_eq!((pat.decision, pat.note.as_str()), (Decision::ChangesRequested, "Tighten the spacing"));
}

#[test]
fn branches_wait_for_main_until_the_server_decides_its_merge() {
    let doc = base();
    let (_, rect) = frame_and_rect(&doc);
    let (mut s, script, mut server, peer) = reviewing_guest(&doc);
    let main = s.active;
    let other = ok(&mut s, "branch.create", json!({"name":"Other"}))["id"].clone();
    ok(&mut s, "doc.switch", json!({"index":main}));
    let id = ok(&mut s, "branch.create", json!({}))["id"].clone();
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "node.set", json!({"id":rect,"props":{"name":"Proposal"}}));
    exchange(&mut s, &script, &mut server, peer);
    assert_eq!(ok(&mut s, "branch.merge", json!({"id":id}))["pending"], true);
    ok(&mut s, "doc.switch", json!({"index":main}));
    // Main shows the merge, but the server may still refuse it: nothing takes it from main yet.
    for (cmd, p) in [("branch.updateFromMain", json!({"id":other})), ("branch.create", json!({})), ("branch.merge", json!({"id":other}))] {
        let err = s.execute(cmd, &p).unwrap_err().to_string();
        assert!(err.contains("decide"), "{cmd}: {err}");
    }
    let base_of = |s: &Session| s.ds().unwrap().branches.iter().find(|b| json!(b.id) == other).unwrap().base.node(rect).unwrap().name.clone();
    assert_ne!(base_of(&s), "Proposal");
    exchange(&mut s, &script, &mut server, peer);
    ok(&mut s, "doc.switch", json!({"index":main}));
    ok(&mut s, "branch.updateFromMain", json!({"id":other}));
    assert_eq!(base_of(&s), "Proposal", "once accepted, the merge is main's");
}

#[test]
fn undo_after_a_batch_that_left_and_edited_keeps_the_undecided_merge_out() {
    let (mut s, _script, _server, _peer, _, frame, rect) = merge_waiting();
    let edit = json!({"command": "node.set", "params": {"id": frame, "props": {"name": "Edited"}}});
    ok(&mut s, "command.batch", json!({"commands": [{"command": "collab.leave"}, edit]}));
    ok(&mut s, "edit.undo", json!({}));
    let ds = s.ds().unwrap();
    assert_ne!(ds.doc.node(rect).unwrap().name, "Proposal");
    assert_ne!(ds.doc.node(frame).unwrap().name, "Edited", "the batch's edit can still be undone");
    ok(&mut s, "edit.redo", json!({}));
    let ds = s.ds().unwrap();
    assert_ne!(ds.doc.node(rect).unwrap().name, "Proposal");
    assert_eq!(ds.doc.node(frame).unwrap().name, "Edited", "and redone");
    ok(&mut s, "edit.undo", json!({}));
    let path = temp_file("batch-left-undone");
    ok(&mut s, "file.saveAs", json!({"path":path}));
    assert_ne!(saved_name(&path, rect), "Proposal");
}
