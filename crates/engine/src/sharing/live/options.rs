//! What the networking needs to start a session: where and how the open file is hosted
//! ([`HostOptions`]), or put on a server ([`PublishOptions`]).

use super::{Arc, Document, IpAddr};
#[cfg(doc)]
use super::{Event, LiveLink, SessionInfo};

/// Which network interface a hosted session listens on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bind {
    /// This machine only (127.0.0.1): the default.
    Local,
    /// The machine's address on the local network (only when the user chooses to share there).
    Lan,
    /// A given interface address (e.g. a VPN's).
    Addr(IpAddr),
}

/// What [`LiveLink::host`] needs to start a session for the open file.
#[derive(Clone, Debug)]
pub struct HostOptions {
    /// `None`: the default port, or any free one when it's taken.
    pub port: Option<u16>,
    pub bind: Bind,
    /// Your name (empty: the host picks one).
    pub name: String,
    /// The shared file (the session's authoritative copy starts from it).
    pub doc: Arc<Document>,
    /// Shared with a join code (`collab.share`): the session's secret is short enough to type.
    pub short: bool,
    /// Also make a second secret whose holders only look: they see every change, and the session
    /// refuses theirs ([`SessionInfo::view`]).
    pub view: bool,
    /// Also make a secret whose holders look and comment: they see every change, add, reply to,
    /// react to and resolve comment threads, and the session refuses their other changes
    /// ([`SessionInfo::comment`]).
    pub comment: bool,
    /// A private session: nobody gets in but with an invite of their own ([`LiveLink::invite`]),
    /// and once let in ([`LiveLink::answer`]).
    pub private: bool,
}

/// What [`LiveLink::publish`] needs to put the open file on a server.
#[derive(Clone, Debug)]
pub struct PublishOptions {
    /// The server's address (`ws://host:port/`, `wss://host/path/`), which may carry its key
    /// (`?key=…`).
    pub server: String,
    /// The server's key, when the address doesn't carry it. Without one the file is published
    /// as anyone may, on a server open to the public (with an owner token).
    pub key: Option<String>,
    /// The file's name on the server.
    pub name: String,
    /// Your name in the session (empty: the server picks one).
    pub me: String,
    pub doc: Arc<Document>,
    /// Share the file once it is there: links and join codes for others ([`Event::Shared`];
    /// `collab.share`).
    pub share: bool,
    /// When the links for others stop opening (seconds since 1970, UTC; `None`: never).
    pub expires: Option<u64>,
}
