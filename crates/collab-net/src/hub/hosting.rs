use std::sync::atomic::AtomicU64;

use rustls::ServerConfig;

use super::ask::{Unanswered, ask};
use super::backend::Backend;
use super::conn::{Shared, accept};
use super::limits::PerAddress;
use super::queue::{Blocks, HubIn, InFlight};
use super::{
    Access, Arc, AtomicBool, AtomicUsize, ClientMsg, Duration, HashMap, Hub, Inbox, Instant, JoinHandle, MAX_NAME, NetLimits, Ordering, Presence,
    Readers, Room, Sender, Server, SocketAddr, TcpListener, channel, io,
};

/// How long the person hosting waits for the hub to keep a new invite, or to act on their answer
/// to someone waiting (it answers between two messages). Past it nothing is done ([`super::ask`]).
const ANSWER_WAIT: Duration = Duration::from_secs(2);

/// The person hosting an app session: in the file's session without a socket.
pub(crate) struct Local {
    pub file: String,
    pub server: Server,
    /// Their client id (they joined `server` already).
    pub id: u32,
    pub inbox: Inbox,
    /// A private session: whoever joins waits to be let in ([`super::lobby`]).
    pub lobby: bool,
}

pub(super) fn spawn(name: &str, f: impl FnOnce() + Send + 'static) -> io::Result<JoinHandle<()>> {
    std::thread::Builder::new().name(name.to_string()).spawn(f)
}

/// A name others may see ([`figcraft_collab::clean_name`]), at most [`MAX_NAME`] characters.
pub(crate) fn clean_name(s: &str) -> String {
    figcraft_collab::clean_name(s, MAX_NAME)
}

/// A running hub: its listener, connections and hub thread. Dropping it stops it.
pub struct Hosting {
    addr: SocketAddr,
    hub: Sender<HubIn>,
    stop: Arc<AtomicBool>,
    open: Arc<AtomicUsize>,
    /// Bytes queued for every connection together, and in flight to the hub.
    queued: Arc<AtomicUsize>,
    in_flight: InFlight,
    blocks: Blocks,
    reading: Arc<AtomicUsize>,
    hub_thread: Option<JoinHandle<()>>,
    accept_thread: Option<JoinHandle<()>>,
    /// For another way in ([`also_on`](Self::also_on)).
    shared: Shared,
    limits: NetLimits,
}

/// Another listener into a running hub ([`Hosting::also_on`]). Dropping it stops listening there;
/// whoever came in through it stays.
pub(crate) struct Door {
    port: u16,
    shut: Arc<AtomicBool>,
    accept_thread: Option<JoinHandle<()>>,
}

impl Door {
    /// The port it listens on.
    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    /// Set it from any thread to stop listening there within moments, without waiting for it.
    pub(crate) fn shut(&self) -> Arc<AtomicBool> {
        self.shut.clone()
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.shut.store(true, Ordering::SeqCst);
        // Only once its thread has ended is the port free.
        if let Some(t) = self.accept_thread.take() {
            let _ = t.join();
        }
    }
}

impl Hosting {
    /// Serve `backend`'s files on `listener`.
    pub fn serve<B: Backend>(listener: TcpListener, backend: B, limits: NetLimits) -> io::Result<Hosting> {
        Self::start(listener, backend, limits, None, None)
    }

    /// Serve on `listener`, with the hosting person in it (`local`), over TLS with `tls` when
    /// given (every connection must speak it).
    pub(crate) fn start<B: Backend>(
        listener: TcpListener,
        backend: B,
        limits: NetLimits,
        local: Option<Local>,
        tls: Option<Arc<ServerConfig>>,
    ) -> io::Result<Hosting> {
        let addr = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let in_flight = InFlight(Arc::default());
        let mut hub = Hub {
            backend,
            rooms: HashMap::new(),
            conns: HashMap::new(),
            local: None,
            outbox: Vec::new(),
            in_flight: in_flight.clone(),
            barred: HashMap::new(),
            lobby: None,
        };
        if let Some(l) = local {
            hub.lobby = l.lobby.then(|| super::lobby::Lobby::new(l.inbox.clone(), limits.keepalive / 3));
            let mut room = Room::new(l.server);
            room.local = Some((l.id, l.inbox));
            hub.rooms.insert(l.file.clone(), room);
            hub.local = Some(l.file);
        }
        let (hub_tx, hub_rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let open = Arc::new(AtomicUsize::new(0));
        let hub_thread = spawn("live-hub", move || hub.run(&hub_rx))?;
        let shared = Shared {
            per_address: PerAddress::default(),
            handshaking: PerAddress::default(),
            queued: Arc::default(),
            in_flight: in_flight.clone(),
            blocks: Blocks::default(),
            reading: Arc::default(),
            readers: Readers::default(),
            tls,
            last: Arc::new(AtomicU64::new(0)),
        };
        let shared_tls = shared.tls.is_some();
        let queued = shared.queued.clone();
        let blocks = shared.blocks.clone();
        let reading = shared.reading.clone();
        let accept_thread = {
            let (hub_tx, stop, open, shared) = (hub_tx.clone(), stop.clone(), open.clone(), shared.clone());
            spawn("live-accept", move || accept(&listener, &hub_tx, &stop, &open, limits, shared))
        };
        let accept_thread = match accept_thread {
            Ok(t) => t,
            Err(e) => {
                let _ = hub_tx.send(HubIn::Stop);
                let _ = hub_thread.join();
                return Err(e);
            }
        };
        log::info!("live session: listening on {addr}{}", if shared_tls { " (TLS)" } else { "" });
        Ok(Hosting {
            addr,
            hub: hub_tx,
            stop,
            open,
            queued,
            in_flight,
            blocks,
            reading,
            hub_thread: Some(hub_thread),
            accept_thread: Some(accept_thread),
            shared,
            limits,
        })
    }

    /// Let people in through `listener` too, under the same limits, until what is given back is
    /// dropped.
    pub(crate) fn also_on(&self, listener: TcpListener) -> io::Result<Door> {
        let at = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let shut = Arc::new(AtomicBool::new(false));
        let (hub, stop, open, limits, shared) = (self.hub.clone(), shut.clone(), self.open.clone(), self.limits, self.shared.clone());
        let accept_thread = spawn("live-door", move || {
            accept(&listener, &hub, &stop, &open, limits, shared);
            log::info!("live session: stopped listening on {at} too");
        })?;
        log::info!("live session: listening on {at} too");
        Ok(Door { port: at.port(), shut, accept_thread: Some(accept_thread) })
    }

    /// Bytes waiting to be sent to clients, all connections together.
    pub fn queued_bytes(&self) -> usize {
        self.queued.load(Ordering::Relaxed)
    }

    /// Blocks of addresses the server keeps counters for (those of open connections, and any
    /// whose last connection just ended, until the next connection prunes them).
    pub fn blocks_remembered(&self) -> usize {
        self.blocks.len()
    }

    /// Bytes being read into messages not whole yet, all connections together.
    pub fn reading_bytes(&self) -> usize {
        self.reading.load(Ordering::Relaxed)
    }

    /// Bytes of messages read and not handled by the hub yet.
    pub fn in_flight_bytes(&self) -> usize {
        self.in_flight.0.load(Ordering::Relaxed)
    }

    /// Where it listens.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Open connections (joined or not).
    pub fn connections(&self) -> usize {
        self.open.load(Ordering::Relaxed)
    }

    /// The hosting person's presence (app sessions).
    pub(crate) fn presence(&self, p: Presence) {
        let _ = self.hub.send(HubIn::Local(p));
    }

    /// A message from the hosting person's sync client (their edits).
    pub(crate) fn send(&self, msg: ClientMsg) {
        let _ = self.hub.send(HubIn::LocalMsg(msg));
    }

    /// The hosting person removes client `id` from their file (app sessions; see
    /// [`HubIn::Remove`]).
    pub(crate) fn remove(&self, id: u32) {
        let _ = self.hub.send(HubIn::Remove(id));
    }

    /// The person hosting a private session made invite `id` ([`HubIn::Invite`]): whether the
    /// lobby kept it (an error when the session is over, or its hub doesn't answer in time: nothing
    /// says the lobby is full then, and it won't keep it later).
    pub(crate) fn invite(&self, id: u32, token: String, access: Access) -> Result<bool, Unanswered> {
        let (kept, answer) = ask();
        self.hub.send(HubIn::Invite { id, token, access, kept }).map_err(|_| Unanswered::Over)?;
        answer.wait(ANSWER_WAIT)
    }

    /// They let in, or turn away, who waits as `request` ([`HubIn::Answer`]).
    /// The hub's word on it: an error when they were to be let in and didn't get in, when they
    /// had stopped waiting before either answer, and when the session is over or its hub doesn't
    /// answer in time (then it does nothing later either: they still wait, to be answered again).
    pub(crate) fn answer(&self, request: u32, admit: bool) -> Result<(), String> {
        let (done, answer) = ask();
        self.hub.send(HubIn::Answer { request, admit, done }).map_err(|_| Unanswered::Over.to_string())?;
        answer.wait(ANSWER_WAIT).unwrap_or_else(|why| Err(why.to_string()))
    }

    /// Cut every connection as a network failure would (no close frame).
    #[cfg(test)]
    pub(crate) fn cut_connections(&self) {
        let _ = self.hub.send(HubIn::Cut);
    }

    /// Keep the hub from doing anything until the sender given back is dropped.
    #[cfg(test)]
    pub(crate) fn hold(&self) -> Sender<()> {
        let (go, held) = channel();
        let _ = self.hub.send(HubIn::Hold(held));
        go
    }

    /// Stop: the backend saves what's open, everyone is told and disconnected, the port is
    /// released.
    pub fn stop(&mut self) {
        if self.stop.swap(true, Ordering::SeqCst) {
            return;
        }
        let _ = self.hub.send(HubIn::Stop);
        if let Some(t) = self.hub_thread.take() {
            let _ = t.join();
        }
        if let Some(t) = self.accept_thread.take() {
            let _ = t.join();
        }
        // Readers end once their writers have closed the sockets.
        let deadline = Instant::now() + Duration::from_secs(2);
        while self.open.load(Ordering::Relaxed) > 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
        log::info!("live session: stopped listening on {}", self.addr);
    }
}

impl Drop for Hosting {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Counts an open connection until dropped.
pub(super) struct Open(pub(super) Arc<AtomicUsize>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hub::{Access, Admission, Closing};

    struct Noop;

    impl Backend for Noop {
        fn admit(&mut self, _file: &str, _token: &str) -> Result<Admission, String> {
            Err("no".into())
        }

        fn open(&mut self, _file: &str) -> Result<Server, String> {
            Err("no".into())
        }

        fn closing(&self) -> Closing {
            Closing::Ended
        }
    }

    /// Stopping a wildcard (`0.0.0.0`) host must return even when another listener already holds
    /// `127.0.0.1` on the same port (allowed on BSD/macOS under `SO_REUSEADDR`), and must not
    /// connect to that loopback listener.
    #[test]
    fn stopping_a_wildcard_host_returns_when_loopback_shares_the_port() {
        let shadow = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = shadow.local_addr().unwrap().port();
        let (wildcard, shadowed) = match TcpListener::bind(("0.0.0.0", port)) {
            Ok(l) => (l, true),
            Err(_) if !cfg!(any(target_os = "freebsd", target_os = "macos")) => (TcpListener::bind("0.0.0.0:0").unwrap(), false),
            Err(e) => panic!("expected BSD dual-bind on 0.0.0.0:{port} alongside 127.0.0.1:{port}: {e}"),
        };
        let mut hosting = Hosting::serve(wildcard, Noop, NetLimits::default()).unwrap();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            hosting.stop();
            let _ = tx.send(());
        });
        assert!(rx.recv_timeout(Duration::from_secs(3)).is_ok(), "Hosting::stop() hung with a loopback listener on port {port}");
        if shadowed {
            shadow.set_nonblocking(true).unwrap();
            assert!(
                shadow.accept().is_err_and(|e| e.kind() == io::ErrorKind::WouldBlock),
                "Hosting::stop() must not poke another listener on 127.0.0.1:{port}"
            );
        }
    }

    /// A second listener lets people into the same hub, and nobody once it is dropped; whoever came
    /// in through it stays.
    #[test]
    fn a_door_lets_people_in_until_it_is_dropped() {
        use std::net::TcpStream;

        let limits = NetLimits { hello_timeout: Duration::from_secs(30), ..NetLimits::default() };
        let mut hosting = Hosting::serve(TcpListener::bind("127.0.0.1:0").unwrap(), Noop, limits).unwrap();
        let door = hosting.also_on(TcpListener::bind("127.0.0.1:0").unwrap()).unwrap();
        let at = ("127.0.0.1", door.port());
        let _through = TcpStream::connect(at).unwrap();
        until("whoever came through the door", || hosting.connections() == 1);
        drop(door);
        assert!(TcpStream::connect(at).is_err(), "nobody listens there any more");
        assert_eq!(hosting.connections(), 1);
        assert!(TcpStream::connect(hosting.addr()).is_ok());
        hosting.stop();
    }

    /// Wait until `f` holds (at most 10 s).
    fn until(what: &str, f: impl Fn() -> bool) {
        let start = Instant::now();
        while !f() {
            assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// A client that connects directly may have only its address's share of connections in their
    /// handshakes: past it, a further connection is closed at once, while most connections are free.
    #[test]
    fn unfinished_handshakes_count_against_their_address() {
        use figcraft_collab::Client;
        use figcraft_collab::message::{self, ServerMsg};
        use std::io::Read;
        use std::net::TcpStream;
        use tungstenite::{Bytes, Message};

        let limits = NetLimits { max_per_address: 2, max_connections: 16, hello_timeout: Duration::from_secs(30), ..NetLimits::default() };
        let mut hosting = Hosting::serve(TcpListener::bind("127.0.0.1:0").unwrap(), Noop, limits).unwrap();
        let addr = hosting.addr();
        // The address's share of connections, none of which ever starts a handshake.
        let mut idle: Vec<TcpStream> = (0..limits.max_per_address).map(|_| TcpStream::connect(addr).unwrap()).collect();
        until("the idle connections", || hosting.connections() == limits.max_per_address);
        assert!(hosting.connections() < limits.max_connections);
        let mut more = TcpStream::connect(addr).unwrap();
        // Far shorter than the hello's deadline: the server closes it instead of waiting for a handshake.
        more.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let read = more.read(&mut [0u8; 1]);
        assert!(
            matches!(read, Ok(0)) || read.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::ConnectionReset),
            "a connection past its address's share was kept open: {read:?}"
        );
        // An idle connection goes and its count with it: the next client finishes its handshake and
        // the backend answers its hello.
        drop(idle.pop());
        until("the closed connection to go", || hosting.connections() < limits.max_per_address);
        let s = TcpStream::connect(addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        let mut ws = tungstenite::client::client(format!("ws://{addr}/"), s).unwrap().0;
        ws.send(Message::Binary(Bytes::from(message::encode(&Client::hello("0123456789abcdef", "t", "x", "")).unwrap()))).unwrap();
        let mut refused = None;
        while let Ok(m) = ws.read() {
            if let Message::Binary(b) = m
                && let Ok(ServerMsg::Refused { reason }) = message::decode(&b, 64 << 20)
            {
                refused = Some(reason);
            }
        }
        assert_eq!(refused.as_deref(), Some("no"), "the backend, not the address's share, answered the hello");
        drop((ws, idle));
        hosting.stop();
    }

    /// A backend that lets every hello into an empty file.
    struct Admits;

    impl Backend for Admits {
        fn admit(&mut self, _file: &str, _token: &str) -> Result<Admission, String> {
            Ok(Admission { access: Access::Edit, link: None })
        }

        fn open(&mut self, _file: &str) -> Result<Server, String> {
            let mut doc = figcraft_doc::Document::new("File");
            doc.repair();
            Ok(Server::new(doc, "", figcraft_collab::Limits::default()))
        }

        fn closing(&self) -> Closing {
            Closing::Ended
        }
    }

    /// A connection stops counting in its address's handshakes once its own handshake is done, not
    /// when it closes: with the address's share of clients joined and still connected, as many new
    /// connections may start their handshakes.
    #[test]
    fn a_finished_handshake_frees_its_place_at_once() {
        use figcraft_collab::Client;
        use figcraft_collab::message::{self, ServerMsg};
        use std::net::TcpStream;
        use tungstenite::{Bytes, Message};

        let limits = NetLimits { max_per_address: 2, max_connections: 16, hello_timeout: Duration::from_secs(30), ..NetLimits::default() };
        let mut hosting = Hosting::serve(TcpListener::bind("127.0.0.1:0").unwrap(), Admits, limits).unwrap();
        let addr = hosting.addr();
        // The address's share of clients, each welcomed (the hub hears a hello only after the
        // handshake) and kept open.
        let joined: Vec<_> = (0..limits.max_per_address)
            .map(|_| {
                let s = TcpStream::connect(addr).unwrap();
                s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
                let mut ws = tungstenite::client::client(format!("ws://{addr}/"), s).unwrap().0;
                ws.send(Message::Binary(Bytes::from(message::encode(&Client::hello("0123456789abcdef", "t", "x", "")).unwrap()))).unwrap();
                loop {
                    if let Message::Binary(b) = ws.read().unwrap()
                        && let Ok(ServerMsg::Welcome { .. }) = message::decode(&b, 64 << 20)
                    {
                        break ws;
                    }
                }
            })
            .collect();
        // As many connections again, none of which starts a handshake: each is let in to wait for
        // one instead of being closed at once.
        let idle: Vec<TcpStream> = (0..limits.max_per_address).map(|_| TcpStream::connect(addr).unwrap()).collect();
        until("the new connections to be let in beside the joined ones", || hosting.connections() == 2 * limits.max_per_address);
        drop((joined, idle));
        hosting.stop();
    }
}
