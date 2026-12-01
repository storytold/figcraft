#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use super::*;
use std::io::Read;
use std::net::Shutdown;
use std::sync::mpsc;
use std::time::Instant;

fn pair() -> (TcpStream, TcpStream) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    client.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
    (client, listener.accept().unwrap().0)
}

fn queue() -> Queue {
    Arc::new(Mutex::new(Vec::new()))
}

fn context() -> CtxSlot {
    Arc::new(Mutex::new(None))
}

fn reply(reader: &mut BufReader<TcpStream>) -> Value {
    let mut line = String::new();
    assert!(reader.read_line(&mut line).unwrap() > 0);
    serde_json::from_str(&line).unwrap()
}

/// Build a `ui.inspect` control request with a throwaway reply channel.
fn request() -> ControlRequest {
    ControlRequest { roots: None, id: json!(0), method: "ui.inspect".into(), params: json!({}), reply: mpsc::channel().0, state: Default::default() }
}

#[test]
fn rejects_an_oversized_unterminated_frame_without_dispatch() {
    let (mut client, server) = pair();
    let pending = queue();
    let q = pending.clone();
    let worker = std::thread::spawn(move || serve(server, q, context(), Duration::from_secs(5)));
    // Generate bytes as they are written; no giant input string and no terminating newline.
    std::io::copy(&mut std::io::repeat(b' ').take((MAX_LINE + 1) as u64), &mut client).unwrap();
    let mut reader = BufReader::new(client);
    assert_eq!(reply(&mut reader), json!({"id": null, "ok": false, "error": "message too large"}));
    assert_eq!(reader.read(&mut [0]).unwrap(), 0);
    worker.join().unwrap().unwrap();
    assert!(pending.lock().unwrap().is_empty());
}

#[test]
fn valid_frames_keep_their_order_ids_and_parameters() {
    let (mut client, server) = pair();
    let pending = queue();
    let q = pending.clone();
    let worker = std::thread::spawn(move || serve(server, q, context(), Duration::from_secs(5)));
    client.write_all(b"\r\n{\"id\":\"test\",\"method\":\"engine.execute\",\"params\":{\"command\":\"shape.rectangle\"}}\r\n").unwrap();
    let mut reader = BufReader::new(client);
    let start = Instant::now();
    let r = loop {
        if let Some(r) = pending.lock().unwrap().pop() {
            break r;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(r.id, "test");
    assert_eq!(r.method, "engine.execute");
    assert_eq!(r.params, json!({"command": "shape.rectangle"}));
    r.reply.send(figcraft_ui_egui::ControlReply { id: r.id, result: Ok(json!({"id": 42})) }).unwrap();
    assert_eq!(reply(&mut reader), json!({"id": "test", "ok": true, "result": {"id": 42}}));
    reader.get_ref().shutdown(Shutdown::Write).unwrap();
    worker.join().unwrap().unwrap();
}

#[test]
fn a_line_that_is_not_json_ends_the_connection_before_anything_after_it_runs() {
    // What a browser sends when a web page posts to the port: the JSON line in its body never runs.
    let (mut client, server) = pair();
    let pending = queue();
    let q = pending.clone();
    let worker = std::thread::spawn(move || serve(server, q, context(), Duration::from_secs(5)));
    let body = "{\"id\":1,\"method\":\"engine.execute\",\"params\":{\"command\":\"file.save\"}}\n";
    let http = format!("POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{body}", body.len());
    client.write_all(http.as_bytes()).unwrap();
    let mut reader = BufReader::new(client);
    assert_eq!(reply(&mut reader)["ok"], false);
    assert_eq!(reader.read(&mut [0]).unwrap(), 0, "the connection is closed");
    worker.join().unwrap().unwrap();
    assert!(pending.lock().unwrap().is_empty(), "nothing was dispatched");
}

#[test]
fn full_queue_rejects_before_dispatch_and_ui_queue_stays_bounded() {
    let (mut client, server) = pair();
    let pending = queue();
    pending.lock().unwrap().extend((0..MAX_QUEUED_REQUESTS).map(|_| request()));
    let mut ui_queue = (0..MAX_QUEUED_REQUESTS - 1).map(|_| request()).collect();
    drain_queue(&pending, &mut ui_queue);
    assert_eq!(ui_queue.len(), MAX_QUEUED_REQUESTS);
    assert_eq!(pending.lock().unwrap().len(), MAX_QUEUED_REQUESTS - 1);
    pending.lock().unwrap().push(request());
    drain_queue(&pending, &mut ui_queue);
    assert_eq!(pending.lock().unwrap().len(), MAX_QUEUED_REQUESTS);
    let q = pending.clone();
    let worker = std::thread::spawn(move || serve(server, q, context(), Duration::from_secs(5)));
    client.write_all(b"{\"id\":1,\"method\":\"engine.execute\"}\n").unwrap();
    let mut reader = BufReader::new(client);
    assert_eq!(reply(&mut reader), json!({"id": 1, "ok": false, "error": "control request queue is full"}));
    assert_eq!(pending.lock().unwrap().len(), MAX_QUEUED_REQUESTS);
    ui_queue.clear();
    drain_queue(&pending, &mut ui_queue);
    assert_eq!(ui_queue.len(), MAX_QUEUED_REQUESTS);
    assert!(pending.lock().unwrap().is_empty());
    reader.get_ref().shutdown(Shutdown::Write).unwrap();
    worker.join().unwrap().unwrap();
}

/// Asserts a commit that writes the file and queues its reply wins the gate: the transport's
/// timeout branch consumes that reply and leaves the state `Replied`.
#[test]
fn a_committed_reply_wins_over_the_transport_timeout() {
    let dir = std::env::temp_dir().join(format!("figcraft-control-commit-{}", std::process::id()));
    let path = dir.join("shot.png");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let gate = RequestGate::new();
    let (tx, rx) = mpsc::channel();
    // The UI's final commit gets the gate first: the file and reply are both committed before the
    // transport's timeout branch can look at the gate.
    let committed = gate.commit(|| {
        std::fs::write(&path, b"png").unwrap();
        tx.send(ControlReply { id: json!(7), result: Ok(json!({"path": path.to_string_lossy()})) }).unwrap();
    });
    assert!(committed.is_some());
    assert!(path.is_file());
    let reply = after_timeout(&rx, &gate).expect("the queued commit is consumed");
    assert_eq!(reply.id, json!(7));
    assert!(reply.result.is_ok());
    assert_eq!(gate.state(), RequestState::Replied, "the timeout must not overwrite a commit");
    assert!(path.is_file(), "a winning commit keeps its file");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Asserts a zero-duration wait reports `Timeout` and cancels the open gate.
#[test]
fn a_timeout_cancels_an_open_request() {
    let gate = RequestGate::new();
    let (_tx, rx) = mpsc::channel::<ControlReply>();
    assert!(matches!(wait_for_reply(&rx, &gate, Duration::ZERO), Err(WaitFailure::Timeout)));
    assert_eq!(gate.state(), RequestState::Cancelled, "nothing may write after the timeout");
}

/// Asserts a closed reply channel reports `Disconnected` and leaves the gate `Open`, not
/// cancelled.
#[test]
fn a_disconnected_reply_channel_is_not_reported_as_a_timeout() {
    let gate = RequestGate::new();
    let (tx, rx) = mpsc::channel::<ControlReply>();
    drop(tx);
    assert!(matches!(wait_for_reply(&rx, &gate, Duration::from_secs(1)), Err(WaitFailure::Disconnected)));
    assert_eq!(gate.state(), RequestState::Open, "a closed app is not a cancel decision");
}

/// #1673: a request the UI already started can't be cancelled any more. Its timeout says it is
/// still running and will take effect, not that the window is hidden; one that finished just as
/// the timeout fired gets its real reply.
#[test]
fn a_started_request_times_out_as_still_running() {
    let gate = RequestGate::new();
    assert!(gate.start(), "an open request starts");
    let (tx, rx) = mpsc::channel::<ControlReply>();
    let Err(failure) = wait_for_reply(&rx, &gate, Duration::ZERO) else { panic!("no reply was sent") };
    assert_eq!(failure, WaitFailure::StillRunning);
    assert_eq!(gate.state(), RequestState::Running, "the timeout doesn't cancel a running request");
    let message = timeout_message(&failure, false, Duration::from_secs(60));
    assert!(message.contains("will take effect") && !message.contains("window"), "{message}");
    tx.send(ControlReply { id: json!(3), result: Ok(json!({"done": true})) }).unwrap();
    assert_eq!(wait_for_reply(&rx, &gate, Duration::ZERO).unwrap().id, json!(3), "a reply that made it is the truth");
}

/// #1673: a request the transport gave up on before the UI started it never starts, and its
/// timeout says it wasn't applied; only requests that need a drawn frame blame the window.
#[test]
fn a_request_cancelled_before_it_started_never_runs() {
    let gate = RequestGate::new();
    let (_tx, rx) = mpsc::channel::<ControlReply>();
    let Err(failure) = wait_for_reply(&rx, &gate, Duration::ZERO) else { panic!("no reply was sent") };
    assert_eq!(failure, WaitFailure::Timeout);
    assert!(!gate.start(), "the UI must not run a cancelled request");
    assert_eq!(gate.state(), RequestState::Cancelled);
    let message = |needs_frame| timeout_message(&failure, needs_frame, Duration::from_secs(60));
    assert!(message(false).contains("not applied"));
    assert!(!message(false).contains("window on screen"));
    assert!(message(true).contains("window on screen"), "screenshots and input still need the window");
}

/// #1696: a request's `timeoutMs` sets its wait, capped; anything but a whole number leaves the
/// default.
#[test]
fn a_request_sets_its_own_timeout_within_the_cap() {
    let default = Duration::from_secs(60);
    let wait = |v: Value| request_timeout(&v, default);
    assert_eq!(wait(json!({"id": 1, "method": "engine.execute"})), default, "older clients keep the default");
    assert_eq!(wait(json!({"timeoutMs": 300_000})), Duration::from_secs(300));
    assert_eq!(wait(json!({"timeoutMs": 500})), Duration::from_millis(500), "a shorter wait too");
    assert_eq!(wait(json!({"timeoutMs": u64::MAX})), MAX_TIMEOUT, "never unbounded");
    for junk in [json!({"timeoutMs": "600000"}), json!({"timeoutMs": -1}), json!({"timeoutMs": 1.5}), json!({"timeoutMs": null})] {
        assert_eq!(wait(junk), default);
    }
}

/// #1696: over a connection, a raised `timeoutMs` outlasts the connection's default.
#[test]
fn a_raised_timeout_outlasts_the_default() {
    let (mut client, server) = pair();
    let pending = queue();
    let q = pending.clone();
    // Written first: the connection's 50 ms is also how long it waits for a line.
    client.write_all(b"{\"id\":1,\"method\":\"ui.inspect\",\"timeoutMs\":5000}\n").unwrap();
    let worker = std::thread::spawn(move || serve(server, q, context(), Duration::from_millis(50)));
    let mut reader = BufReader::new(client);
    let start = Instant::now();
    let r = loop {
        if let Some(r) = pending.lock().unwrap().pop() {
            break r;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    };
    // Well past the connection's 50 ms: the request's own wait still holds.
    std::thread::sleep(Duration::from_millis(200));
    r.reply.send(ControlReply { id: r.id, result: Ok(json!("late")) }).unwrap();
    assert_eq!(reply(&mut reader), json!({"id": 1, "ok": true, "result": "late"}));
    drop(reader);
    worker.join().unwrap().ok();
}

/// #1696: the timeout's message says how long the request waited, not always 60 s.
#[test]
fn a_timeout_names_the_wait_the_request_asked_for() {
    let (mut client, server) = pair();
    let worker = std::thread::spawn(move || serve(server, queue(), context(), Duration::from_secs(5)));
    client.write_all(b"{\"id\":2,\"method\":\"ui.inspect\",\"timeoutMs\":100}\n").unwrap();
    let mut reader = BufReader::new(client);
    let error = reply(&mut reader)["error"].as_str().unwrap().to_string();
    assert!(error.contains("after 1 s") && error.contains("not applied"), "{error}");
    reader.get_ref().shutdown(Shutdown::Write).unwrap();
    worker.join().unwrap().unwrap();
}

#[test]
fn idle_and_partial_frame_connections_expire() {
    for bytes in [b"".as_slice(), b"{\"id\":"] {
        let (mut client, server) = pair();
        let (done, finished) = mpsc::channel();
        let pending = queue();
        let q = pending.clone();
        let worker = std::thread::spawn(move || done.send(serve(server, q, context(), Duration::from_millis(50))));
        client.write_all(bytes).unwrap();
        let err = finished.recv_timeout(Duration::from_secs(5)).unwrap().unwrap_err();
        assert!(matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut));
        assert!(pending.lock().unwrap().is_empty());
        worker.join().unwrap().unwrap();
    }
}

/// A failed accept is followed by a wait before the next one, so a listener that keeps failing
/// does not spin, and the connections around the failures still come through.
#[test]
fn a_failed_accept_waits_before_the_next() {
    let failed = || Err(std::io::Error::other("no file descriptors left"));
    let incoming = vec![failed(), Ok(1), failed(), failed(), Ok(2)];
    let mut waits = 0;
    let connections: Vec<i32> = accepted(incoming.into_iter(), || waits += 1).collect();
    assert_eq!(connections, [1, 2]);
    assert_eq!(waits, 3, "one wait per failed accept");
}

/// With every slot taken, a new client gets the slot of the connection idle longest, never one
/// whose request the UI is running (#1110), and finished slots are reused.
#[test]
fn connection_limit_frees_the_longest_idle_slot_and_reuses_finished_ones() {
    let pending = queue();
    let ctx = context();
    let budget = Arc::new(AtomicUsize::new(0));
    let mut workers = Vec::new();
    let mut clients = Vec::new();
    let spawn = |server, workers: &mut Vec<Worker>| {
        let events = Arc::new(figcraft_engine::events::EventLog::default());
        spawn_connection(
            server,
            Gates { token: &Arc::from("t"), roots: None, waiting: &Waiting::default() },
            pending.clone(),
            ctx.clone(),
            events,
            &budget,
            workers,
            Duration::from_secs(5),
        );
    };
    for _ in 0..MAX_CONNECTIONS {
        let (client, server) = pair();
        spawn(server, &mut workers);
        clients.push(client);
        // Each idle from its own moment.
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(workers.len(), MAX_CONNECTIONS);
    // The oldest connection waits for the UI: it is busy, not idle.
    clients[0].write_all(b"{\"id\":1,\"method\":\"ui.inspect\",\"token\":\"t\"}\n").unwrap();
    let start = Instant::now();
    while pending.lock().unwrap().is_empty() {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    let (mut extra, server) = pair();
    spawn(server, &mut workers);
    assert_eq!(workers.len(), MAX_CONNECTIONS);
    assert_eq!(clients[1].read(&mut [0]).unwrap(), 0, "the connection idle longest was closed");
    extra.write_all(b"invalid\n").unwrap();
    assert_eq!(reply(&mut BufReader::new(extra.try_clone().unwrap()))["ok"], false, "the new client is served");
    assert!(pending.lock().unwrap().len() == 1, "the busy request is still queued");
    pending.lock().unwrap().clear();
    for client in clients.iter().skip(2) {
        client.shutdown(Shutdown::Both).unwrap();
    }
    let _ = clients[0].shutdown(Shutdown::Both);
    // The busy worker waits out its request's 5 s timeout before it sees the shutdown.
    let start = Instant::now();
    while workers.iter().any(|worker| !worker.thread.is_finished()) {
        assert!(start.elapsed() < Duration::from_secs(15));
        std::thread::sleep(Duration::from_millis(5));
    }
    let (mut client, server) = pair();
    spawn(server, &mut workers);
    assert_eq!(workers.len(), 1);
    client.write_all(b"invalid\n").unwrap();
    assert_eq!(reply(&mut BufReader::new(client.try_clone().unwrap()))["ok"], false);
    // The server closes this connection after answering an invalid request, and shutting down
    // a socket whose peer has already closed is ENOTCONN on macOS and the BSDs where Linux
    // returns Ok. Closing the client is what the worker is waiting for, so the result is moot:
    // the other shutdowns in this file run while the peer is still open and stay checked.
    let _ = client.shutdown(Shutdown::Both);
    workers.pop().unwrap().thread.join().unwrap();
}

/// Lines are counted against one budget shared by every connection while they are held (#1111):
/// a line past it is refused before it is read whole, and a line answered gives its bytes back.
#[test]
fn lines_past_the_shared_budget_are_refused_and_given_back_when_done() {
    let frame = b"{\"id\":1,\"method\":\"ui.inspect\"}\n".to_vec();
    let nearly_full = AtomicUsize::new(MAX_IN_FLIGHT - 4);
    let mut line = Vec::new();
    assert!(matches!(read_line(&mut std::io::Cursor::new(frame.clone()), &mut line, &nearly_full).unwrap(), Line::Busy));
    assert_eq!(nearly_full.load(Ordering::SeqCst), MAX_IN_FLIGHT - 4, "nothing kept from the refused line");
    let budget = AtomicUsize::new(0);
    let mut line = Vec::new();
    {
        let Line::Read(_held) = read_line(&mut std::io::Cursor::new(frame.clone()), &mut line, &budget).unwrap() else { panic!("read") };
        assert_eq!(line, frame);
        assert!(budget.load(Ordering::SeqCst) >= frame.len(), "held while it is served");
    }
    assert_eq!(budget.load(Ordering::SeqCst), 0, "given back");
}

#[test]
fn a_client_that_stops_reading_cannot_hold_a_worker() {
    let (mut client, server) = pair();
    let pending = queue();
    let q = pending.clone();
    let (done, finished) = mpsc::channel();
    let worker = std::thread::spawn(move || done.send(serve(server, q, context(), Duration::from_millis(100))));
    client.write_all(b"{\"id\":1,\"method\":\"document.inspect\"}\n").unwrap();
    let start = Instant::now();
    let r = loop {
        if let Some(r) = pending.lock().unwrap().pop() {
            break r;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    };
    r.reply.send(figcraft_ui_egui::ControlReply { id: r.id, result: Ok(json!("x".repeat(8 * 1024 * 1024))) }).unwrap();
    let err = finished.recv_timeout(Duration::from_secs(5)).unwrap().unwrap_err();
    assert!(matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut));
    worker.join().unwrap().unwrap();
}

#[test]
fn events_poll_is_answered_without_the_ui_queue() {
    let (mut client, server) = pair();
    let pending = queue();
    let q = pending.clone();
    let log = Arc::new(figcraft_engine::events::EventLog::default());
    log.push("comment.added", "Doc", None, json!({"commentId": 7}));
    let l = log.clone();
    let worker = std::thread::spawn(move || {
        serve_with_events(server, None, None, None, q, context(), l, &AtomicUsize::new(0), &Mutex::new(None), Duration::from_secs(5))
    });
    client.write_all(b"{\"id\":1,\"method\":\"events.poll\",\"params\":{\"after\":0,\"timeoutMs\":0}}\n").unwrap();
    let mut reader = BufReader::new(client);
    let r = reply(&mut reader);
    assert_eq!(r["id"], 1);
    assert_eq!(r["result"]["events"].as_array().unwrap().len(), 1);
    assert_eq!(r["result"]["events"][0]["kind"], "comment.added");
    assert_eq!(r["result"]["events"][0]["data"]["commentId"], 7);
    assert_eq!(r["result"]["cursor"], 1);
    assert!(pending.lock().unwrap().is_empty());
    reader.get_ref().shutdown(Shutdown::Write).unwrap();
    worker.join().unwrap().unwrap();
}

#[test]
fn a_comment_added_in_the_session_is_pollable() {
    let mut session = figcraft_engine::Session::new();
    let log = session.events.clone();
    let id = session.execute("comment.add", &json!({"x": 10, "y": 20, "text": "Fix the padding"})).unwrap()["id"].clone();
    let r = event_poll(&log, &json!({"after": 0, "timeoutMs": 0})).unwrap();
    assert_eq!(r["events"].as_array().unwrap().len(), 1);
    assert_eq!(r["events"][0]["kind"], "comment.added");
    assert_eq!(r["events"][0]["data"]["commentId"], id);
}

#[test]
fn a_limit_sized_frame_is_accepted_at_eof() {
    let (mut client, server) = pair();
    let pending = queue();
    let q = pending.clone();
    let worker = std::thread::spawn(move || serve(server, q, context(), Duration::from_secs(5)));
    let message = b"{\"id\":1,\"method\":\"ui.inspect\"}";
    client.write_all(message).unwrap();
    std::io::copy(&mut std::io::repeat(b' ').take((MAX_LINE - message.len()) as u64), &mut client).unwrap();
    client.shutdown(Shutdown::Write).unwrap();
    let start = Instant::now();
    let r = loop {
        if let Some(r) = pending.lock().unwrap().pop() {
            break r;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    };
    assert_eq!(r.id, 1);
    assert_eq!(r.method, "ui.inspect");
    r.reply.send(figcraft_ui_egui::ControlReply { id: r.id, result: Ok(json!({})) }).unwrap();
    assert_eq!(reply(&mut BufReader::new(client)), json!({"id": 1, "ok": true, "result": {}}));
    worker.join().unwrap().unwrap();
}

/// Asserts expired requests stop occupying the UI queue cap, a later request is admitted
/// and answered, and a window that finally draws discards its expired command before
/// dispatch.
#[test]
fn timed_out_requests_release_a_full_deferred_ui_queue() {
    use figcraft_ui_egui::{FigApp, NoServices, control, windows};

    let ctx = egui::Context::default();
    ctx.set_embed_viewports(false);
    let mut app = FigApp::new(figcraft_engine::Session::new(), Box::new(NoServices));
    let window = windows::open(&mut app, &ctx, Some(0), None, None).unwrap();
    let pending = queue();
    let mut clients = Vec::new();
    let mut workers = Vec::new();
    for id in 0..MAX_QUEUED_REQUESTS {
        let (mut client, server) = pair();
        let q = pending.clone();
        workers.push(std::thread::spawn(move || serve(server, q, context(), Duration::from_secs(1))));
        writeln!(client, "{}", json!({"id": id, "method": "engine.execute", "params": {"window": window, "command": "file.new"}})).unwrap();
        clients.push(BufReader::new(client));
    }
    let start = Instant::now();
    while pending.lock().unwrap().len() < MAX_QUEUED_REQUESTS {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    drain_queue(&pending, &mut app.control_queue);
    control::drain(&mut app, &ctx);
    assert_eq!(app.control_queue.len(), MAX_QUEUED_REQUESTS, "the other window has not drawn");
    for client in &mut clients {
        assert!(reply(client)["error"].as_str().unwrap().contains("timed out"));
        client.get_ref().shutdown(Shutdown::Write).unwrap();
    }
    assert!(app.control_queue.iter().all(ControlRequest::is_cancelled));
    let expired = app.control_queue.pop().unwrap();
    // Include expired requests in the socket queue, too: admission must reclaim their slots.
    pending.lock().unwrap().extend((0..MAX_QUEUED_REQUESTS).map(|_| {
        let r = request();
        r.state.cancel_if_open();
        r
    }));
    let (mut client, server) = pair();
    let q = pending.clone();
    workers.push(std::thread::spawn(move || serve(server, q, context(), Duration::from_secs(5))));
    client.write_all(b"{\"id\":100,\"method\":\"window.list\",\"params\":{\"window\":0}}\n").unwrap();
    let start = Instant::now();
    while !pending.lock().unwrap().iter().any(|r| r.id == 100) {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(1));
    }
    drain_queue(&pending, &mut app.control_queue);
    assert_eq!(app.control_queue.len(), 1, "expired UI requests no longer occupy the cap");
    control::drain(&mut app, &ctx);
    let mut client = BufReader::new(client);
    assert_eq!(reply(&mut client)["ok"], true);
    client.get_ref().shutdown(Shutdown::Write).unwrap();
    assert!(app.control_queue.is_empty());
    // A window that finally draws must discard its expired command before dispatch, too.
    let documents = app.session.docs.len();
    app.windows.current = window;
    app.control_queue.push(expired);
    control::drain(&mut app, &ctx);
    assert!(app.control_queue.is_empty());
    assert_eq!(app.session.docs.len(), documents);
    for worker in workers {
        worker.join().unwrap().unwrap();
    }
}

#[test]
fn events_poll_rejects_an_unknown_topic_without_the_ui_queue() {
    let (client, server) = pair();
    let pending = queue();
    let q = pending.clone();
    let log = Arc::new(figcraft_engine::events::EventLog::default());
    let l = log.clone();
    let worker = std::thread::spawn(move || {
        serve_with_events(server, None, None, None, q, context(), l, &AtomicUsize::new(0), &Mutex::new(None), Duration::from_secs(5))
    });
    let mut reader = BufReader::new(client);
    reader.get_mut().write_all(b"{\"id\":1,\"method\":\"events.poll\",\"params\":{\"topics\":[\"nope\"],\"timeoutMs\":0}}\n").unwrap();
    let r = reply(&mut reader);
    assert_eq!(r["id"], 1);
    assert_eq!(r["ok"], false);
    assert!(r["error"].as_str().is_some_and(|e| e.contains("unknown topic")), "{r}");
    assert!(pending.lock().unwrap().is_empty());
    reader.get_ref().shutdown(Shutdown::Write).unwrap();
    worker.join().unwrap().unwrap();
}

#[test]
fn events_poll_reports_reset_for_a_cursor_ahead_of_the_log() {
    let (client, server) = pair();
    let log = Arc::new(figcraft_engine::events::EventLog::default());
    log.push("comment.added", "Doc", None, json!({"commentId": 1}));
    let q = queue();
    let l = log.clone();
    let worker = std::thread::spawn(move || {
        serve_with_events(server, None, None, None, q, context(), l, &AtomicUsize::new(0), &Mutex::new(None), Duration::from_secs(5))
    });
    let mut reader = BufReader::new(client);
    reader.get_mut().write_all(b"{\"id\":1,\"method\":\"events.poll\",\"params\":{\"after\":2,\"timeoutMs\":0}}\n").unwrap();
    let r = reply(&mut reader);
    assert_eq!(r["result"]["reset"], true, "{r}");
    assert!(r["result"]["events"].as_array().unwrap().is_empty(), "{r}");
    assert_eq!(r["result"]["cursor"], 1);
    reader.get_ref().shutdown(Shutdown::Write).unwrap();
    worker.join().unwrap().unwrap();
}

/// Serve one connection that must show `token`, send `lines`, and return the replies until the
/// server closes it, with what was queued.
fn with_token(token: &str, lines: &[&str]) -> (Vec<Value>, usize) {
    let (client, server) = pair();
    let q = queue();
    let (q2, token) = (q.clone(), token.to_string());
    let worker = std::thread::spawn(move || serve_with_token(server, &token, q2, context(), Duration::from_millis(200)));
    let mut writer = client.try_clone().unwrap();
    for line in lines {
        // The server may have closed already (that's what some of these test).
        let _ = writeln!(writer, "{line}");
    }
    let mut reader = BufReader::new(client);
    let mut replies = Vec::new();
    let mut line = String::new();
    while reader.read_line(&mut line).unwrap_or(0) > 0 {
        replies.push(serde_json::from_str(&line).unwrap());
        line.clear();
    }
    // A connection let in ends at its idle timeout, which `serve` reports as an error.
    let _ = worker.join().unwrap();
    let queued = q.lock().unwrap().len();
    (replies, queued)
}

// #480: a first request without the token, or with another one, is refused, nothing is queued, and
// the connection ends.
#[test]
fn a_connection_without_its_token_is_refused_before_anything_is_queued() {
    for first in
        [r#"{"id":1,"method":"ui.inspect"}"#, r#"{"id":1,"method":"ui.inspect","token":"other"}"#, r#"{"id":1,"method":"events.poll","token":7}"#]
    {
        let (replies, queued) = with_token("secret-token", &[first]);
        assert_eq!(replies.len(), 1, "{first}: one refusal, then the connection ends: {replies:?}");
        assert_eq!(replies[0]["ok"], json!(false));
        assert_eq!(replies[0]["id"], json!(1));
        assert!(replies[0]["error"].as_str().unwrap().contains("token"), "{replies:?}");
        assert_eq!(queued, 0, "{first}: nothing queued");
    }
}

// Nothing sent after a refused first request runs, even with the token. (Its replies aren't
// checked: closing with a line unread resets the connection on Windows, losing the refusal.)
#[test]
fn nothing_after_a_refused_first_request_runs() {
    let (_, queued) = with_token("secret-token", &[r#"{"id":1,"method":"ui.inspect"}"#, r#"{"id":2,"method":"ui.inspect","token":"secret-token"}"#]);
    assert_eq!(queued, 0);
}

// Blank lines don't hold a connection that hasn't shown its token.
#[test]
fn a_blank_line_before_the_token_ends_the_connection() {
    let (replies, queued) = with_token("secret-token", &["", r#"{"id":2,"method":"ui.inspect","token":"secret-token"}"#]);
    assert!(replies.is_empty(), "{replies:?}");
    assert_eq!(queued, 0);
}

// The right token lets the first request and the ones after it through.
#[test]
fn the_token_lets_the_connection_in() {
    let (replies, _) = with_token("secret-token", &[r#"{"id":1,"method":"ui.inspect","token":"secret-token"}"#, r#"{"id":2,"method":"ui.inspect"}"#]);
    // No window answers here: both were queued and timed out waiting for it, none was refused.
    assert_eq!(replies.len(), 2, "{replies:?}");
    for reply in &replies {
        assert!(reply["error"].as_str().unwrap().contains("before the app started this request"), "{replies:?}");
    }
}

// A connection that never shows its token gives its slot back after the token wait.
#[test]
fn a_silent_connection_ends_at_the_token_wait() {
    let (client, server) = pair();
    let started = Instant::now();
    let worker = std::thread::spawn(move || serve_with_token(server, "secret-token", queue(), context(), Duration::from_secs(60)));
    let _ = worker.join().unwrap();
    assert!(started.elapsed() < Duration::from_secs(30), "ended at the token wait, not the 60 s request timeout");
    // Windows may end a read timeout a timer tick early.
    assert!(started.elapsed() >= TOKEN_WAIT / 2, "waited for the token");
    drop(client);
}

// The server's own connection closes at the token wait too, though no other connection arrives to
// reap its worker: the client sees the end.
#[test]
fn a_silent_client_is_disconnected_at_the_token_wait() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let running = serve_listener(listener, "secret-token".into(), None, queue(), context(), Arc::new(EventLog::default())).unwrap();
    let mut client = TcpStream::connect(std::net::SocketAddr::from(([127, 0, 0, 1], running.port()))).unwrap();
    client.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    let started = Instant::now();
    let read = client.read(&mut [0u8; 16]);
    assert!(matches!(read, Ok(0)) || read.as_ref().is_err_and(|e| e.kind() == std::io::ErrorKind::ConnectionReset), "{read:?}");
    assert!(started.elapsed() < Duration::from_secs(10), "closed at the token wait, not held open");
    running.stop();
}

// Stopping the server closes its listener: nothing connects afterwards.
#[test]
fn a_stopped_server_accepts_nothing() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let running = serve_listener(listener, "secret-token".into(), None, queue(), context(), Arc::new(EventLog::default())).unwrap();
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], running.port()));
    assert!(TcpStream::connect_timeout(&addr, Duration::from_secs(1)).is_ok());
    running.stop();
    // Probing the port again could reach another test's listener that got the same number.
    let until = Instant::now() + Duration::from_secs(5);
    while !running.ended().load(Ordering::SeqCst) {
        assert!(Instant::now() < until, "still accepting after stop");
        std::thread::sleep(Duration::from_millis(5));
    }
}

// A request still queued when the server stops is cancelled: it never runs after the stop (the
// launcher's switch turned off), and the UI drops it.
#[test]
fn stopping_cancels_the_requests_still_queued() {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let q = queue();
    let running = serve_listener(listener, "secret-token".into(), None, q.clone(), context(), Arc::new(EventLog::default())).unwrap();
    let mut client = TcpStream::connect(("127.0.0.1", running.port())).unwrap();
    writeln!(client, r#"{{"id":1,"method":"ui.inspect","token":"secret-token"}}"#).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    while q.lock().unwrap().is_empty() {
        assert!(Instant::now() < until, "the request was never queued");
        std::thread::sleep(Duration::from_millis(5));
    }
    running.stop();
    assert!(q.lock().unwrap()[0].is_cancelled(), "a queued request is cancelled by the stop");
    let mut ui = Vec::new();
    drain_queue(&q, &mut ui);
    assert!(ui.is_empty(), "the UI never sees it");
}

// A connection that queues after the stop closed the registry is refused, and nothing is queued
// (the stop and the queueing take the same lock).
#[test]
fn nothing_is_queued_once_the_server_has_stopped() {
    let (mut client, server) = pair();
    let q = queue();
    let waiting: Waiting = Arc::default();
    waiting.lock().unwrap().closed = true;
    let (q2, w2) = (q.clone(), waiting.clone());
    let worker = std::thread::spawn(move || {
        serve_with_events(
            server,
            None,
            None,
            Some(&w2),
            q2,
            context(),
            Arc::new(EventLog::default()),
            &AtomicUsize::new(0),
            &Mutex::new(None),
            Duration::from_secs(5),
        )
    });
    writeln!(client, r#"{{"id":1,"method":"ui.inspect"}}"#).unwrap();
    let mut reader = BufReader::new(client);
    let refused = reply(&mut reader);
    assert_eq!(refused["ok"], json!(false));
    assert!(refused["error"].as_str().unwrap().contains("stopped"), "{refused}");
    worker.join().unwrap().unwrap();
    assert!(q.lock().unwrap().is_empty(), "nothing queued after the stop");
    assert!(waiting.lock().unwrap().gates.is_empty());
}

// The token wait is one deadline for the whole first line: a client sending a byte at a time,
// never a newline, can't hold its connection open past it.
#[test]
fn a_trickled_first_line_ends_at_the_token_wait() {
    let (client, server) = pair();
    let started = Instant::now();
    let worker = std::thread::spawn(move || serve_with_token(server, "secret-token", queue(), context(), Duration::from_secs(60)));
    let mut writer = client.try_clone().unwrap();
    let trickle = std::thread::spawn(move || {
        for _ in 0..40 {
            if writer.write_all(b"{").is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    });
    let _ = worker.join().unwrap();
    let took = started.elapsed();
    assert!(took < TOKEN_WAIT * 4, "ended near the token wait ({TOKEN_WAIT:?}), not after the trickle: {took:?}");
    drop(client);
    let _ = trickle.join();
}
