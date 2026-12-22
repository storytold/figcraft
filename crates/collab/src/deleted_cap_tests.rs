//! A session remembers at most [`MAX_DELETED`] deleted node ids for undo (#1121): a long session
//! deleting layer after layer, or a saved state listing more, keeps the highest ids and forgets the
//! lowest.

use std::collections::BTreeSet;

use figcraft_doc::{Document, Node, NodeGuid, NodeId, NodeKind};

use crate::change::Change;
use crate::message::ClientMsg;
use crate::server::MAX_DELETED;
use crate::{Client, Limits, Outgoing, Server};

fn filled() -> BTreeSet<NodeId> {
    (1..=MAX_DELETED as u64 + 10).map(NodeId).collect()
}

#[test]
fn a_restored_state_keeps_the_highest_deleted_ids() {
    let mut d = Document::new("Shared");
    d.repair();
    let mut state = Server::new(d, "tok", Limits::default()).state().unwrap();
    state.deleted = filled();
    let kept = Server::restore(state, "tok", Limits::default()).unwrap().state().unwrap().deleted;
    assert_eq!(kept.len(), MAX_DELETED);
    assert_eq!(kept.first(), Some(&NodeId(11)), "the lowest went first");
}

#[test]
fn deleting_past_the_cap_forgets_the_lowest() {
    let mut d = Document::new("Shared");
    let page = d.first_page().unwrap();
    // From an earlier session's id space, above every id in `filled`.
    let frame = NodeId((7 << 32) | 1);
    d.insert(Node::new(frame, NodeKind::Frame, "Frame", 100.0, 100.0), page, None).unwrap();
    let mut state = Server::new(d, "tok", Limits::default()).state().unwrap();
    state.deleted = filled();
    let mut s = Server::restore(state, "tok", Limits::default()).unwrap();
    let ClientMsg::Hello(hello) = Client::hello("f", "tok", "Ada", "#FF8800") else { panic!("not a hello") };
    let (id, out) = s.join(hello).unwrap();
    let Some(Outgoing::To(_, welcome)) = out.into_iter().next() else { panic!("no welcome") };
    let mut c = Client::join(welcome).unwrap();
    let mut edited = c.document().clone();
    edited.remove(frame).unwrap();
    let msg = c.edit(&edited).unwrap().expect("a change");
    s.receive(id, msg);
    let deleted = s.state().unwrap().deleted;
    assert_eq!(deleted.len(), MAX_DELETED);
    assert!(deleted.contains(&frame), "the newly deleted frame is remembered");
    assert!(!deleted.contains(&NodeId(11)));
}

/// A batch that deletes a layer and recreates it (replacement token) reports the deletion to
/// the tombstone capture, but the layer is live in the validated result: it must not count
/// against the cap and evict a genuinely deleted layer another editor may undo. A
/// delete-create-delete batch ends absent, so its tombstone (final token) is kept.
#[test]
fn a_recreated_layer_does_not_count_against_the_deleted_cap() {
    let mut d = Document::new("Shared");
    let page = d.first_page().unwrap();
    let frame = NodeId((7 << 32) | 1);
    d.insert(Node::new(frame, NodeKind::Frame, "Frame", 100.0, 100.0), page, None).unwrap();
    let mut state = Server::new(d, "tok", Limits::default()).state().unwrap();
    state.deleted = filled();
    state.deleted_guids.insert(NodeId(11), NodeGuid(77));
    let mut s = Server::restore(state, "tok", Limits::default()).unwrap();
    assert_eq!(s.state().unwrap().deleted.len(), MAX_DELETED, "the cap is full before the batch");
    let ClientMsg::Hello(hello) = Client::hello("f", "tok", "Ada", "#FF8800") else { panic!("not a hello") };
    let (id, _) = s.join(hello).unwrap();
    let create_with = |s: &Server, guid: NodeGuid| {
        let mut node = s.replica().document().node(frame).unwrap().clone();
        node.guid = guid;
        let key = s.replica().key(frame).to_string();
        crate::replica::create_change(&node, &key).unwrap()
    };
    let replacement = NodeGuid(88);
    let out = s.receive(
        id,
        ClientMsg::Changes { base_seq: s.seq(), batch_id: 41, changes: vec![Change::Delete { id: frame }, create_with(&s, replacement)] },
    );
    assert!(out.iter().all(|o| !matches!(o, Outgoing::To(_, crate::message::ServerMsg::Reject { .. }))), "accepted: {out:?}");
    assert_eq!(s.document().node(frame).unwrap().guid, replacement, "the layer lives with its replacement token");
    let st = s.state().unwrap();
    assert_eq!(st.deleted.len(), MAX_DELETED, "the live layer did not push the set past the cap");
    assert!(st.deleted.contains(&NodeId(11)), "the oldest genuinely deleted layer was not evicted");
    assert_eq!(st.deleted_guids.get(&NodeId(11)), Some(&NodeGuid(77)), "its token survives too");
    assert!(!st.deleted.contains(&frame) && !st.deleted_guids.contains_key(&frame), "no tombstone for a live layer");
    // Delete-create-delete ends absent: the tombstone stays, with the final delete's token.
    let final_guid = NodeGuid(99);
    let second = create_with(&s, final_guid);
    s.receive(
        id,
        ClientMsg::Changes { base_seq: s.seq(), batch_id: 42, changes: vec![Change::Delete { id: frame }, second, Change::Delete { id: frame }] },
    );
    let st = s.state().unwrap();
    assert_eq!(st.deleted_guids.get(&frame), Some(&final_guid), "delete-create-delete tombstones with the last token");
}
