//! A client's handling of the host's messages: sequence numbers and batch ids come from the host,
//! so they are treated as hostile input (they must never overflow).

use figcraft_doc::{NodeGuid, NodeId, NodeKind};

use crate::change::{Change, Json, Prop};
use crate::message::{Accepted, BranchReq, BranchVersionReq, ClientMsg, Hello, ServerMsg, SharedVersion};
use crate::sim_tests::base;
use crate::{Client, Limits, NoRecompute, Outgoing, Server};

fn hello() -> Hello {
    let ClientMsg::Hello(h) = Client::hello("f", "tok", "Ada", "#FF8800") else { panic!("not a hello") };
    h
}

/// A welcome whose sequence numbers are what a lying host would send.
fn hostile_welcome(seq: u64, last_batch: u64) -> ServerMsg {
    let mut s = Server::new(base(), "tok", Limits::default());
    let (_, out) = s.join(hello()).unwrap();
    let mut welcome = out
        .into_iter()
        .find_map(|o| match o {
            Outgoing::To(_, m) => Some(m),
            _ => None,
        })
        .unwrap();
    let ServerMsg::Welcome { seq: seq0, processed, .. } = &mut welcome else { panic!("no welcome") };
    *seq0 = seq;
    processed.last_batch = last_batch;
    welcome
}

/// Until the server says it reads layer tokens, every change-carrying outgoing message has the
/// token properties stripped — document batches and branch/branch-version sends alike (the
/// latter bypass `flush` entirely, so they go through the same `outgoing` conversion); after
/// the announcement they ride along.
#[test]
fn outgoing_strips_tokens_until_the_server_says_it_reads_them() {
    let mut c = Client::join(hostile_welcome(0, 0)).unwrap();
    let create = Change::Create {
        id: NodeId(7),
        kind: Json::of(&NodeKind::Rectangle).unwrap(),
        parent: None,
        position: "a0".into(),
        props: vec![(Prop::Guid, Json::of(&NodeGuid::fresh()).unwrap())],
    };
    let has_guid =
        |changes: &[Change]| changes.iter().any(|ch| matches!(ch, Change::Create { props, .. } if props.iter().any(|(p, _)| *p == Prop::Guid)));

    let edit = ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![create.clone()] }));
    let stripped = c.outgoing(edit);
    let ClientMsg::Branch(req) = &stripped else { panic!("branch edit") };
    let BranchReq::Edit { changes, .. } = &**req else { panic!("branch edit") };
    assert!(!has_guid(changes), "branch edit stripped before the announcement: {changes:?}");
    assert!(matches!(&changes[0], Change::Create { .. }), "the creation itself still goes: {changes:?}");

    let save = ClientMsg::BranchVersion(Box::new(BranchVersionReq::Save {
        branch: "b1".into(),
        base_rev: 0,
        version: SharedVersion { id: "v1".into(), name: "V".into(), description: String::new(), time: 1, auto: false, diff: vec![create.clone()] },
    }));
    let stripped = c.outgoing(save);
    let ClientMsg::BranchVersion(req) = &stripped else { panic!("version save") };
    let BranchVersionReq::Save { version, .. } = &**req else { panic!("version save") };
    assert!(!has_guid(&version.diff), "version diff stripped before the announcement");

    c.note_server_reads_guid();
    let edit = ClientMsg::Branch(Box::new(BranchReq::Edit { id: "b1".into(), changes: vec![create.clone()] }));
    let kept = c.outgoing(edit);
    let ClientMsg::Branch(req) = &kept else { panic!("branch edit") };
    let BranchReq::Edit { changes, .. } = &**req else { panic!("branch edit") };
    assert!(has_guid(changes), "tokens ride along after the announcement: {changes:?}");
}

#[test]
fn hostile_sequence_numbers_do_not_overflow_the_client() {
    let mut c = Client::join(hostile_welcome(u64::MAX, u64::MAX)).unwrap();
    // This client's own first batch must not overflow its batch counter.
    let mut d = c.document().clone();
    let page = d.first_page().unwrap();
    d.create(page, NodeKind::Rectangle, "R", 0.0, 0.0, 10.0, 10.0).unwrap();
    assert!(c.edit(&d).unwrap().is_some(), "the edit is batched");
    // A batch the host claims follows `u64::MAX` can't exist: refuse it, don't overflow.
    let acc = Accepted { seq: 0, author: c.id().wrapping_add(1), batch_id: 0, changes: Vec::new() };
    assert!(c.receive(ServerMsg::Changes(acc), &NoRecompute).is_err());
}
