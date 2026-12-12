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

pub(crate) fn gif_attachment(size: usize) -> Value {
    use base64::Engine as _;
    // A complete single-pixel GIF padded with valid GIF comment data.
    let mut gif = b"GIF89a".to_vec();
    gif.extend_from_slice(&[1, 0, 1, 0, 0x80, 0, 0, 40, 0, 0, 0, 0, 0, 0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 1, 0, 0x21, 0xfe]);
    while gif.len() < size {
        gif.extend_from_slice(&[255; 256]);
    }
    gif.extend_from_slice(&[0, 0x3b]);
    json!({"data": base64::engine::general_purpose::STANDARD.encode(gif), "name": "large.gif"})
}

fn guest(limit: u64) -> (crate::Session, std::sync::Arc<std::sync::Mutex<crate::live_tests::Script>>, figcraft_collab::Server, u32) {
    let (mut s, script) = session();
    let mut doc = figcraft_doc::Document::new("Team file");
    doc.repair();
    let (server, me, welcome) = serve(&doc);
    s.execute("collab.join", &json!({"link": "figcraft://join?host=a:1&file=f&token=t"})).unwrap();
    // The limit comes ahead of the welcome, and may arrive in an earlier poll.
    push(&script, vec![Event::Sync(figcraft_collab::ServerMsg::UploadLimit(limit))]);
    s.live_poll();
    push(&script, vec![Event::Welcome { info: info(Role::Guest, me), peers: vec![] }, welcome]);
    s.live_poll();
    (s, script, server, me)
}

#[test]
fn desktop_guest_syncs_the_same_comment_attachment_that_exceeds_the_public_limit() {
    let attachment = gif_attachment(13 << 20);
    let (mut desktop, link, mut room, id) = guest(64 << 20);
    desktop.execute("comment.add", &json!({"x": 0,"y": 0,"attachments": [attachment]})).unwrap();
    desktop.live_sync();
    push(&link, relay(&link, &mut room, id));
    desktop.live_poll();
    let key = &room.document().comments[0].first.attachments[0].image;
    assert!(room.document().images[key].byte_len() >= 13 << 20);
    assert_eq!(stage(&desktop), "saved");

    let (mut s, script, mut server, me) = guest(17 << 20);
    let error = s.execute("comment.add", &json!({"x": 0, "y": 0, "attachments": [attachment]})).unwrap_err();
    assert!(error.to_string().contains("17 MiB live upload limit"), "{error}");
    assert!(s.doc().unwrap().comments.is_empty() && s.doc().unwrap().images.is_empty());
    s.live_sync();
    assert!(!script.lock().unwrap().msgs.iter().any(|m| matches!(m, figcraft_collab::ClientMsg::Changes { .. })));
    s.execute("comment.add", &json!({"x": 0, "y": 0, "text": "Still connected"})).unwrap();
    s.live_sync();
    push(&script, relay(&script, &mut server, me));
    s.live_poll();
    assert_eq!(stage(&s), "saved");
    assert_eq!(server.document().comments[0].first.text, "Still connected");
}

#[test]
fn grouped_comment_checks_the_final_reply_before_sending_any_changes() {
    let (mut s, script, mut server, me) = guest(1 << 20);
    let error = s
        .execute(
            "command.batch",
            &json!({"commands":[
                {"command":"comment.add","params":{"x":0,"y":0,"attachments":[gif_attachment(700 << 10)]}},
                {"command":"comment.reply","params":{"id":{"$step":0},"text":"x".repeat(160 << 10)}}
            ]}),
        )
        .unwrap_err();
    assert!(error.to_string().contains("1 MiB live upload limit"), "{error}");
    assert!(s.doc().unwrap().comments.is_empty() && s.doc().unwrap().images.is_empty());
    s.live_sync();
    assert!(!script.lock().unwrap().msgs.iter().any(|m| matches!(m, figcraft_collab::ClientMsg::Changes { .. })));
    s.execute("comment.add", &json!({"x":0,"y":0,"text":"Still here"})).unwrap();
    s.live_sync();
    push(&script, relay(&script, &mut server, me));
    s.live_poll();
    assert_eq!(server.document().comments[0].first.text, "Still here");
    assert_eq!(stage(&s), "saved");
}
