//! The upload progress a joined session reports (`Event::Upload`): what its connection was handed
//! and has written, counted while a large change goes out, and nothing once it has.

use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use figcraft_collab::Client;
use figcraft_collab::message::ServerMsg;
use figcraft_engine::live::Event;

use crate::guest::{Guest, GuestConfig};
use crate::inbox::Inbox;
use crate::loopback_tests::{quick, start};

/// An inbox that takes each event as it arrives (its waker drains it), so no report is replaced
/// by a later one before the test sees it.
fn recording() -> (Inbox, Arc<Mutex<Vec<Event>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let slot: Arc<OnceLock<Inbox>> = Arc::default();
    let (to, from) = (seen.clone(), slot.clone());
    let inbox = Inbox::new(Arc::new(move || {
        if let Some(i) = from.get() {
            to.lock().unwrap().extend(i.drain());
        }
    }));
    let _ = slot.set(inbox.clone());
    (inbox, seen)
}

fn wait_for<T>(seen: &Mutex<Vec<Event>>, what: &str, f: impl Fn(&[Event]) -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(t) = f(&seen.lock().unwrap()) {
            return t;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn uploads(events: &[Event]) -> Vec<(u64, u64)> {
    events.iter().filter_map(|e| if let Event::Upload { sent, total } = e { Some((*sent, *total)) } else { None }).collect()
}

#[test]
fn a_large_change_reports_its_bytes_until_it_has_gone() {
    let (mut host, _host_probe, invite) = start();
    let (inbox, seen) = recording();
    let guest = Guest::start(quick(GuestConfig::new(invite, "Ada".into())), inbox).unwrap();
    let welcome = wait_for(&seen, "the welcome", |e| {
        e.iter().find_map(|e| if let Event::Sync(w @ ServerMsg::Welcome { .. }) = e { Some(w.clone()) } else { None })
    });
    let mut client = Client::join(welcome).unwrap();
    let mut doc = client.document().clone();
    // Several of the pieces a counted write sends at once.
    doc.add_page(&"x".repeat(1 << 20));
    guest.send(client.edit(&doc).unwrap().unwrap());
    let reports = wait_for(&seen, "the upload to finish", |e| Some(uploads(e)).filter(|u| u.last() == Some(&(0, 0))));
    assert!(reports.iter().any(|&(sent, total)| total > 1 << 20 && sent > 0 && sent < total), "progress while it went out: {reports:?}");
    assert!(reports.iter().all(|&(sent, total)| sent <= total), "never more sent than handed over: {reports:?}");
    drop(guest);
    host.stop();
}
