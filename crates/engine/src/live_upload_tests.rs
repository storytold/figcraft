//! Where your changes stand on their way to a server (`collab.peers`' `upload`): saved only once
//! the server confirms them, whatever the connection or a local save says.

use serde_json::{Value, json};

use crate::live::{Event, Published, Role, Status};
use crate::live_tests::{info, push, relay, serve, session};

fn stage(s: &crate::Session) -> Value {
    s.live_summary()["upload"]["stage"].clone()
}

#[test]
fn publishing_goes_from_preparing_to_saved_only_when_the_server_answers() {
    let (mut s, script) = session();
    s.execute("collab.publish", &json!({"server": "ws://127.0.0.1:1/?key=k"})).unwrap();
    push(&script, vec![Event::Status(Status::Connecting)]);
    s.live_poll();
    assert_eq!(stage(&s), "preparing");
    push(&script, vec![Event::Upload { sent: 400, total: 1000 }]);
    s.live_poll();
    assert_eq!(s.live_summary()["upload"], json!({"stage": "uploading", "sent": 400, "total": 1000}));
    // Every byte written isn't the server keeping the file.
    push(&script, vec![Event::Upload { sent: 1000, total: 1000 }]);
    s.live_poll();
    assert_eq!(stage(&s), "waiting");
    assert!(s.live_summary()["confirmedAt"].is_null());
    let published = Published {
        server: "ws://127.0.0.1:1/".into(),
        file: "f".into(),
        name: "Untitled".into(),
        edit: String::new(),
        view: String::new(),
        owner: None,
        expires: None,
    };
    push(&script, vec![Event::Published(published)]);
    s.live_poll();
    assert_eq!(stage(&s), "saved");
    assert!(s.live_summary()["confirmedAt"].is_u64());
}

#[test]
fn a_publish_that_fails_before_the_server_answers_says_so() {
    let (mut s, script) = session();
    s.execute("collab.publish", &json!({"server": "ws://127.0.0.1:1/?key=k"})).unwrap();
    push(&script, vec![Event::Status(Status::Connecting), Event::Upload { sent: 400, total: 1000 }]);
    s.live_poll();
    assert_eq!(stage(&s), "uploading");
    push(&script, vec![Event::Status(Status::Failed { reason: "gone".into() })]);
    s.live_poll();
    assert_eq!(s.live_summary()["upload"], json!({"stage": "failed", "reason": "gone"}));
    assert!(s.live_summary()["confirmedAt"].is_null(), "the server never had the file");
}

#[test]
fn an_edit_waits_for_the_server_and_a_dropped_connection_keeps_it_waiting() {
    let (mut s, script) = session();
    let mut doc = figcraft_doc::Document::new("Team file");
    doc.repair();
    let (mut server, _, welcome) = serve(&doc);
    let Event::Sync(figcraft_collab::message::ServerMsg::Welcome { client_id: me, .. }) = welcome.clone() else { panic!("no welcome") };
    s.execute("collab.join", &json!({"link": "figcraft://join?host=a:1&file=f&token=t"})).unwrap();
    push(&script, vec![Event::Welcome { info: info(Role::Guest, me), peers: vec![] }, welcome]);
    s.live_poll();
    assert_eq!(stage(&s), "saved", "joined with nothing of yours on its way");

    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 10, "height": 10})).unwrap();
    s.live_sync();
    assert_eq!(s.live_summary()["upload"], json!({"stage": "waiting", "changes": 1}));
    let back = relay(&script, &mut server, me);
    push(&script, back);
    s.live_poll();
    assert_eq!(stage(&s), "saved", "the server confirmed it");
    let confirmed = s.live_summary()["confirmedAt"].as_u64();
    assert!(confirmed.is_some());

    s.execute("shape.rectangle", &json!({"x": 20, "y": 0, "width": 10, "height": 10})).unwrap();
    s.live_sync();
    push(&script, vec![Event::Status(Status::Reconnecting { attempt: 1 })]);
    s.live_poll();
    assert_eq!(s.live_summary()["upload"], json!({"stage": "retrying", "attempt": 1, "changes": 1}));
    assert_eq!(s.live_summary()["confirmedAt"].as_u64(), confirmed, "still the last time the server had everything");
    push(&script, vec![Event::Status(Status::Failed { reason: "gone".into() })]);
    s.live_poll();
    assert_eq!(stage(&s), "failed");
    assert_eq!(s.live_summary()["confirmedAt"].as_u64(), confirmed, "a session that stopped still says when the server last had everything");
}

#[test]
fn a_session_this_app_hosts_uploads_nothing() {
    let (mut s, _) = session();
    s.execute("collab.host", &json!({})).unwrap();
    assert!(s.live_summary()["upload"].is_null());
}
