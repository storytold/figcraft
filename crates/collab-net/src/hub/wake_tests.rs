//! The backend's own work comes due without anyone connecting: a server lets go of a file
//! everyone left on time, even when nobody connects afterwards (#3408).

use std::net::TcpListener;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use figcraft_collab::Server;

use super::{Admission, Backend, Closing, Hosting};
use crate::net::NetLimits;

/// A backend with something to do once, a little after it starts.
struct Timed {
    at: Option<Instant>,
    woken: Sender<Instant>,
}

impl Backend for Timed {
    fn admit(&mut self, _file: &str, _token: &str) -> Result<Admission, String> {
        Err("no".into())
    }

    fn open(&mut self, _file: &str) -> Result<Server, String> {
        Err("no".into())
    }

    fn wake_at(&self) -> Option<Instant> {
        self.at
    }

    fn wake(&mut self) -> Vec<String> {
        self.at = None;
        let _ = self.woken.send(Instant::now());
        Vec::new()
    }

    fn closing(&self) -> Closing {
        Closing::Ended
    }
}

#[test]
fn the_backend_is_woken_when_its_time_comes_with_nobody_connecting() {
    let (woken, rx) = channel();
    let at = Instant::now() + Duration::from_millis(100);
    let backend = Timed { at: Some(at), woken };
    let mut hosting = Hosting::serve(TcpListener::bind("127.0.0.1:0").unwrap(), backend, NetLimits::default()).unwrap();
    let when = rx.recv_timeout(Duration::from_secs(10));
    // Once: nothing more is due.
    let again = rx.recv_timeout(Duration::from_millis(300));
    hosting.stop();
    let when = when.expect("the backend was never woken");
    assert!(when >= at, "woken before its time");
    assert!(again.is_err(), "woken again with nothing due");
}
