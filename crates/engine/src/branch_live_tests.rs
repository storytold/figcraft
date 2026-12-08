//! Branches of a file in a live session: the branch stays with its author and makes ids in their
//! own client space; merging is one synced edit (and one step of the author's undo history) that
//! everyone receives; peers' edits on main while the branch is open merge against the branch's own
//! base, and conflicts with them resolve as offline; update from main takes them in; a view link
//! still refuses merging; a branch made outside the session that adds layers is refused instead
//! of being sent for the server to refuse. Plus a fuzz test with random real commands.

use figcraft_collab::sim::Rng;
use figcraft_doc::ids::space_of;
use figcraft_doc::{Document, NodeId};
use serde_json::{Map, Value, json};

use crate::Session;
use crate::branch_tests::{base_with_lists, random_edit};
use crate::collab_live_tests::{Room, frame_and_rect};
use crate::collab_tests::base;
use crate::live::{Access, Event, Role, VIEW_ONLY};
use crate::live_tests::{info, push, relay, serve_as, session};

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

#[test]
fn a_view_link_still_refuses_merging() {
    let (mut s, script) = session();
    s.execute("collab.join", &json!({"link": "figcraft://join?host=a:1&file=f&token=t"})).unwrap();
    let mut doc = Document::new("Shared");
    let page = doc.first_page().unwrap();
    let card = doc.create(page, figcraft_doc::NodeKind::Rectangle, "Card", 0.0, 0.0, 10.0, 10.0).unwrap();
    let (_server, id, welcome) = serve_as(&doc, Access::View);
    let mut you = info(Role::Guest, id);
    you.access = Access::View;
    push(&script, vec![Event::Welcome { info: you, peers: vec![] }, welcome]);
    s.live_poll();
    assert_eq!(s.active_read_only(), Some(VIEW_ONLY));
    // The branch is yours to edit; merging it would edit the file you may only view.
    ok(&mut s, "branch.create", json!({}));
    ok(&mut s, "node.set", json!({"id": card, "props": {"name": "Mine"}}));
    ok(&mut s, "branch.updateFromMain", json!({}));
    match s.execute("branch.merge", &json!({})) {
        Err(crate::EngineError::Disabled(_, why)) => assert_eq!(why, VIEW_ONLY),
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert!(script.lock().unwrap().msgs.is_empty(), "nothing was sent");
}

#[test]
fn a_branch_made_outside_the_session_merges_edits_but_not_new_layers() {
    let (mut s, script) = session();
    let r = NodeId(ok(&mut s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 50, "height": 50}))["id"].as_u64().unwrap());
    let edits = ok(&mut s, "branch.create", json!({"name": "Edits"}))["id"].as_str().unwrap().to_string();
    ok(&mut s, "node.set", json!({"id": r, "props": {"name": "Edited before the session"}}));
    ok(&mut s, "doc.switch", json!({"index": 0}));
    let adds = ok(&mut s, "branch.create", json!({"name": "Adds"}))["id"].as_str().unwrap().to_string();
    ok(&mut s, "shape.ellipse", json!({"x": 90, "y": 0, "width": 20, "height": 20}));
    ok(&mut s, "doc.switch", json!({"index": 0}));
    s.execute("collab.host", &json!({})).unwrap();
    let (mut server, id, welcome) = serve_as(s.doc().unwrap(), Access::Edit);
    push(&script, vec![welcome]);
    s.live_poll();
    assert!(s.live().syncing());
    // Its new layer is in another id space: refused here rather than by the server.
    match s.execute("branch.merge", &json!({"id": adds})) {
        Err(crate::EngineError::Disabled(_, why)) => assert!(why.contains("outside this live session"), "{why}"),
        other => panic!("expected a refusal, got {other:?}"),
    }
    assert_eq!(s.doc().unwrap().node_count(), server.document().node_count(), "nothing merged");
    // Edits of layers everyone has go through.
    ok(&mut s, "branch.merge", json!({"id": edits}));
    let answers = relay(&script, &mut server, id);
    push(&script, answers);
    s.live_poll();
    assert_eq!(server.document().node(r).unwrap().name, "Edited before the session");
    assert!(*s.doc().unwrap() == *server.document());
}

/// The live fuzz test: three people edit with random real commands (export settings and guides
/// included) while one of them works on a branch; every conflict resolved for a random side, the
/// merge goes through the server as it is and everyone converges on it.
#[test]
fn random_edits_on_a_branch_merge_into_a_live_session() {
    let (mut created, mut conflicted) = (0, 0);
    for seed in 0..8 {
        let mut room = Room::new(base_with_lists(), 3, seed);
        let mut rng = Rng::new(seed + 50);
        let id = ok(room.s(0), "branch.create", json!({}))["id"].as_str().unwrap().to_string();
        for _ in 0..30 {
            let i = rng.below(3);
            let (cmd, params) = random_edit(room.s(i).doc().unwrap(), &mut rng, true);
            let _ = room.s(i).execute(cmd, &params);
            if rng.chance(0.3) {
                room.settle();
            }
        }
        room.settle();
        let keys = conflict_keys(room.s(0), &id);
        conflicted += usize::from(!keys.is_empty());
        let picks: Map<String, Value> = keys.into_iter().map(|k| (k, json!(if rng.chance(0.5) { "branch" } else { "main" }))).collect();
        let before = room.server.document().clone();
        ok(room.s(0), "branch.merge", json!({"id": id, "resolutions": picks}));
        let merged = room.s(0).doc().unwrap().clone();
        assert!(merged.validate().is_empty(), "seed {seed}: {:?}", merged.validate());
        created += usize::from(merged.ids().any(|n| !before.contains(n)));
        room.settle();
        room.check();
        assert!(*room.server.document() == merged, "seed {seed}: the server took the merge as it is");
    }
    assert!(created >= 3 && conflicted >= 2, "{created} merges added layers, {conflicted} had conflicts");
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
    assert_eq!(ok(room.s(1), "branch.merge", json!({"id": id}))["merged"], true);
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
    assert_eq!(ok(room.s(0), "branch.merge", json!({"id": id}))["merged"], true);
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
    assert_eq!(ok(room.s(0), "branch.merge", json!({"id": id}))["merged"], true);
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
