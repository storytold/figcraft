//! The attached backend reads the app's replies with a bound (#1113).

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::mpsc;
use std::time::Duration;

use serde_json::json;

use super::{Attached, Backend};

/// A fake app that takes one connection per reply, reads one request on it and answers with the
/// reply. It keeps the connections open until [`finish`] (so an unterminated reply never reaches
/// EOF), then returns how many requests it read.
fn fake_app(replies: Vec<Vec<u8>>) -> (u16, mpsc::Sender<()>, std::thread::JoinHandle<usize>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (done, wait) = mpsc::channel::<()>();
    let app = std::thread::spawn(move || {
        let mut open = Vec::new();
        for reply in &replies {
            let (stream, _) = listener.accept().unwrap();
            let mut out = stream.try_clone().unwrap();
            let mut line = String::new();
            BufReader::new(stream).read_line(&mut line).unwrap();
            out.write_all(reply).unwrap();
            out.flush().unwrap();
            open.push(out);
        }
        wait.recv_timeout(Duration::from_secs(30)).ok();
        open.len()
    });
    (port, done, app)
}

/// Let the fake app close its connections, and check it read `requests` requests.
fn finish(done: mpsc::Sender<()>, app: std::thread::JoinHandle<usize>, requests: usize) {
    drop(done);
    assert_eq!(app.join().unwrap(), requests);
}

fn ok_reply(text: &str) -> Vec<u8> {
    format!("{}\n", json!({"id": 1, "ok": true, "result": text})).into_bytes()
}

/// #1696: a raised timeout goes with every request; without one the line is as it always was.
#[test]
fn a_raised_timeout_is_asked_for_on_each_request() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    // Reads the requests of two calls; `with_timeout`'s dropped connection brings none.
    let app = std::thread::spawn(move || {
        let mut lines = Vec::new();
        while lines.len() < 2 {
            let (stream, _) = listener.accept().unwrap();
            let mut out = stream.try_clone().unwrap();
            let mut line = String::new();
            if BufReader::new(stream).read_line(&mut line).unwrap() > 0 {
                out.write_all(&ok_reply("fine")).unwrap();
                lines.push(serde_json::from_str::<serde_json::Value>(&line).unwrap());
            }
        }
        lines
    });
    Attached::port(port).unwrap().call("engine.commands", json!({})).unwrap();
    let mut long = Attached::port(port).unwrap().with_timeout(Duration::from_secs(300)).unwrap();
    long.call("engine.commands", json!({})).unwrap();
    let lines = app.join().unwrap();
    assert_eq!(lines[0].get("timeoutMs"), None, "{:?}", lines[0]);
    assert_eq!(lines[1]["timeoutMs"], 300_000, "{:?}", lines[1]);
}

/// #3926: a call given a wait asks the app for it and gives up on an app that never answers then.
#[test]
fn a_bounded_call_gives_up_on_an_app_that_never_answers() {
    let (port, done, fake) = fake_app(vec![Vec::new()]);
    let mut app = Attached::port(port).unwrap();
    let wait = Duration::from_millis(200);
    let since = std::time::Instant::now();
    assert!(app.call_within("save.status", json!({}), wait).is_err());
    assert!(since.elapsed() < Duration::from_secs(10), "well before the connection's own 90 s: {:?}", since.elapsed());
    finish(done, fake, 1);
}

/// #3926: a bounded call that must reconnect, to a window whose sign-in stalls, ends at its deadline
/// too, not after the connection's own read timeout.
#[test]
fn a_bounded_call_gives_up_on_a_stalled_sign_in() {
    let (port, done, fake) = fake_app(vec![Vec::new()]);
    let mut app = Attached::unconnected(&format!("127.0.0.1:{port}"));
    app.challenge = Some("token".into());
    let since = std::time::Instant::now();
    let error = app.call_within("save.status", json!({}), Duration::from_millis(200)).unwrap_err();
    assert!(since.elapsed() < Duration::from_secs(10), "well before the connection's own 90 s: {:?}", since.elapsed());
    assert!(error.contains("not reachable"), "{error}");
    finish(done, fake, 1);
}

/// #3926: recovering from a dropped connection reuses the address the attachment resolved, so a
/// stalled lookup cannot outlast the recovery deadline.
#[test]
fn a_reconnect_reuses_the_address_resolved_at_attachment() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut app = Attached::connect(&format!("localhost:{port}")).unwrap();
    // The app drops the attachment's connection, and the name no longer resolves.
    drop(listener.accept().unwrap());
    app.addr = "figcraft-test.invalid:1".into();
    let server = std::thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut out = stream.try_clone().unwrap();
        BufReader::new(stream).read_line(&mut String::new()).unwrap();
        out.write_all(&ok_reply("fine")).unwrap();
    });
    let status = app.call_within("save.status", json!({}), Duration::from_secs(10));
    server.join().unwrap();
    assert_eq!(status.unwrap(), "fine");
}

#[test]
fn both_sign_in_exchanges_share_the_status_deadline() {
    use craft_automation::security::{AUTH_METHOD, ProofRole, generate_nonce, handshake_proof};
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut app = Attached::unconnected(&listener.local_addr().unwrap().to_string());
    app.challenge = Some("token".into());
    let (done, wait) = mpsc::channel::<()>();
    let server = std::thread::spawn(move || {
        let mut stream = BufReader::new(listener.accept().unwrap().0);
        let mut line = String::new();
        stream.read_line(&mut line).unwrap();
        let challenge: serde_json::Value = serde_json::from_str(&line).unwrap();
        let nonce = generate_nonce().unwrap();
        let proof = handshake_proof("token", ProofRole::Server, challenge["params"]["clientNonce"].as_str().unwrap(), &nonce).unwrap();
        std::thread::sleep(Duration::from_millis(700));
        writeln!(stream.get_mut(), "{}", json!({"ok": true, "result": {"serverNonce": nonce, "serverProof": proof}})).unwrap();
        line.clear();
        stream.read_line(&mut line).unwrap();
        let auth: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(auth["method"], AUTH_METHOD);
        wait.recv_timeout(Duration::from_secs(4)).ok();
    });
    let since = std::time::Instant::now();
    let error = app.call_within("save.status", json!({}), Duration::from_secs(1)).unwrap_err();
    let elapsed = since.elapsed();
    drop(done);
    server.join().unwrap();
    assert!(error.contains("not reachable"), "{error}");
    assert!(elapsed < Duration::from_millis(1400), "the delayed challenge left only part of the budget for authentication: {elapsed:?}");
}

#[test]
fn an_oversized_reply_is_refused_and_the_next_call_reconnects() {
    let (port, done, fake) = fake_app(vec![vec![b'x'; 200], ok_reply("fine")]);
    let mut app = Attached::port(port).unwrap();
    app.max_reply = 64;
    let err = app.call("engine.commands", json!({})).unwrap_err();
    assert!(err.contains("reply larger than"), "{err}");
    assert!(err.contains("may have completed"), "{err}");
    assert!(app.conn.is_none());
    assert_eq!(app.call("engine.commands", json!({})).unwrap(), json!("fine"));
    finish(done, fake, 2);
}

#[test]
fn a_reply_at_the_limit_is_read() {
    let reply = ok_reply("at the limit");
    let (port, done, fake) = fake_app(vec![reply.clone()]);
    let mut app = Attached::port(port).unwrap();
    app.max_reply = reply.len() - 1; // the newline doesn't count
    assert_eq!(app.call("engine.commands", json!({})).unwrap(), json!("at the limit"));
    finish(done, fake, 1);
}

#[test]
fn a_reply_that_is_not_utf8_is_an_error() {
    let (port, done, fake) = fake_app(vec![b"{\"ok\": true, \"result\": \"\xff\"}\n".to_vec()]);
    let mut app = Attached::port(port).unwrap();
    let err = app.call("engine.commands", json!({})).unwrap_err();
    assert!(err.contains("failed"), "{err}");
    assert!(app.conn.is_none());
    finish(done, fake, 1);
}
