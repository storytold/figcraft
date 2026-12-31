use super::ask::Question;
use super::door::Way;
use super::limits::ip_blocks;
use super::{
    Access, Arc, AtomicUsize, Bytes, ClientMsg, CloseCode, HashMap, IpAddr, Mutex, Ordering, PoisonError, Presence, SyncSender, TcpStream,
    TrySendError,
};

/// A message for one connection's writer: bytes (with what they count against, released when
/// they are sent or dropped), or the close.
pub(crate) enum Out {
    Bytes(Bytes, Option<Charge>),
    /// Tell the hub ([`HubIn::Written`]) once everything queued before it has been written out
    /// and flushed; dropped with the queue, unsent, when a write fails or the connection ends.
    Written(Written),
    Close(CloseCode, String),
}

/// What a connection's writer tells the hub once the messages queued before it are written out.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Written {
    /// The bundle of plugin `id` went out in full on connection `conn`, to address `ip`
    /// ([`ip_key`](super::ip_key)); `confirms`: its client also says when it has it
    /// (`PluginReq::Received`).
    Plugin { conn: u64, ip: IpAddr, id: String, confirms: bool },
}

/// One message's bytes held for one or more connections (a broadcast shares one buffer), counted
/// once against a shared counter (the server's, or a block's) until the last copy is sent or
/// dropped.
pub(super) struct Held {
    n: usize,
    counter: Arc<AtomicUsize>,
}

impl Held {
    fn new(n: usize, counter: &Arc<AtomicUsize>) -> Arc<Held> {
        counter.fetch_add(n, Ordering::Relaxed);
        Arc::new(Held { n, counter: counter.clone() })
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.counter.fetch_sub(self.n, Ordering::Relaxed);
    }
}

/// What one message counts against, made by its first recipient and shared by the others: the
/// server's budget once, and each recipient block's once (twenty people behind one office's
/// address cost their block one copy of a broadcast, not twenty).
#[derive(Default)]
pub(crate) struct Charges {
    pub(super) all: Option<Arc<Held>>,
    pub(super) blocks: Vec<(usize, Arc<Held>)>,
    /// Count it against blocks at all: a welcome isn't (it is bounded by the file's size and each
    /// connection's cap, and a whole office joining at once must fit).
    pub(crate) skip_blocks: bool,
}

/// Bytes waiting in a connection's queue, counted against its cap until dropped (and, through
/// [`Held`], once against the server's budget and once against its block's).
pub(super) struct Charge {
    n: usize,
    mine: Arc<AtomicUsize>,
    waiting: Arc<AtomicUsize>,
    _all: Arc<Held>,
    _block: Option<Arc<Held>>,
}

impl Drop for Charge {
    fn drop(&mut self) {
        self.mine.fetch_sub(self.n, Ordering::Relaxed);
        self.waiting.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Why a message couldn't be queued.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Push {
    /// The connection's or its block's queue is full: it can't keep up.
    Full,
    /// The server's budget for queued bytes is used up.
    Everyone,
    /// The connection is gone.
    Gone,
}

/// One connection's way out: its writer's queue, capped in messages and in bytes (its own, its
/// block of addresses', and the server's for everyone), so a client that doesn't read can't make
/// the server hold more than that for it.
#[derive(Clone)]
pub(crate) struct Line {
    pub(crate) tx: SyncSender<Out>,
    pub(crate) queued: Arc<AtomicUsize>,
    /// Messages waiting in the queue.
    pub(crate) waiting: Arc<AtomicUsize>,
    /// With this many waiting, presence is left out (see [`Line::takes_presence`]).
    pub(crate) max_presence: usize,
    pub(crate) block: Arc<AtomicUsize>,
    pub(crate) all: Arc<AtomicUsize>,
    pub(crate) max: usize,
    pub(crate) max_block: usize,
    pub(crate) max_all: usize,
}

impl Line {
    /// Whether presence goes in the queue now. A client still taking in a long message (the welcome
    /// of a large file on a slow link) would otherwise have its queue filled by everyone's cursors
    /// and be dropped, again on every try. Presence is latest-wins, so what's left out is made up
    /// for by the next update, and this keeps room for what can't be: other people's edits. A client
    /// that reads nothing at all still ends at the write timeout.
    pub(crate) fn takes_presence(&self) -> bool {
        self.waiting.load(Ordering::Relaxed) < self.max_presence
    }

    /// Queue `b`. One message always fits an empty queue (a welcome as large as the largest file
    /// gets out). `charges` is what the message counts against, shared by its recipients;
    /// `over_budget` lets it past the server's budget (the hub just dropped the biggest consumer
    /// to make room).
    pub(crate) fn push(&self, b: &Bytes, charges: &mut Charges, over_budget: bool) -> Result<(), Push> {
        let n = b.len();
        let mine = self.queued.load(Ordering::Relaxed);
        if mine > 0 && mine.saturating_add(n) > self.max {
            return Err(Push::Full);
        }
        let key = Arc::as_ptr(&self.block) as usize;
        let block = if charges.skip_blocks {
            None
        } else if let Some((_, h)) = charges.blocks.iter().find(|(k, _)| *k == key) {
            Some(h.clone())
        } else {
            let used = self.block.load(Ordering::Relaxed);
            if used > 0 && used.saturating_add(n) > self.max_block {
                return Err(Push::Full);
            }
            let h = Held::new(n, &self.block);
            charges.blocks.push((key, h.clone()));
            Some(h)
        };
        let all = match &charges.all {
            Some(h) => h.clone(),
            None => {
                if !over_budget && self.all.load(Ordering::Relaxed).saturating_add(n) > self.max_all {
                    return Err(Push::Everyone);
                }
                charges.all.insert(Held::new(n, &self.all)).clone()
            }
        };
        self.queued.fetch_add(n, Ordering::Relaxed);
        self.waiting.fetch_add(1, Ordering::Relaxed);
        let charge = Charge { n, mine: self.queued.clone(), waiting: self.waiting.clone(), _all: all, _block: block };
        self.tx.try_send(Out::Bytes(b.clone(), Some(charge))).map_err(|e| match e {
            TrySendError::Full(_) => Push::Full,
            TrySendError::Disconnected(_) => Push::Gone,
        })
    }
}

/// What one block of addresses (an IPv4 address, an IPv6 /48: [`wide_block`]) has queued and is
/// having read, shared by its connections.
#[derive(Clone, Default)]
pub(crate) struct BlockUse {
    pub(super) queued: Arc<AtomicUsize>,
    pub(super) reading: Arc<AtomicUsize>,
}

/// The blocks with open connections; a block leaves when its last connection ends.
#[derive(Clone, Default)]
pub(crate) struct Blocks(pub(crate) Arc<Mutex<HashMap<IpAddr, BlockUse>>>);

impl Blocks {
    /// Block `key`'s counters; blocks nobody uses any more (only the table holds their counters,
    /// whose connections' queues and readers are all gone) are forgotten first, so the table
    /// never holds more than the blocks of open connections.
    pub(crate) fn get(&self, key: IpAddr) -> BlockUse {
        let mut t = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        t.retain(|_, u| Arc::strong_count(&u.queued) > 1 || Arc::strong_count(&u.reading) > 1);
        t.entry(key).or_default().clone()
    }

    /// Blocks remembered.
    pub(crate) fn len(&self) -> usize {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).len()
    }
}

/// The widest block an address counts in for the server's shared budgets: an IPv4 address, or an
/// IPv6 address's /48.
pub fn wide_block(key: IpAddr) -> IpAddr {
    ip_blocks(key).last().map_or(key, |(b, _)| b.0)
}

/// Messages handed to the hub thread and not handled yet, in bytes: past the budget a reader
/// drops its connection instead of piling more on a busy hub.
#[derive(Clone)]
pub(crate) struct InFlight(pub(crate) Arc<AtomicUsize>);

impl InFlight {
    pub(super) fn take(&self, n: usize, max: usize) -> bool {
        if self.0.fetch_add(n, Ordering::Relaxed).saturating_add(n) > max {
            self.0.fetch_sub(n, Ordering::Relaxed);
            return false;
        }
        true
    }

    pub(super) fn give(&self, n: usize) {
        self.0.fetch_sub(n, Ordering::Relaxed);
    }
}

pub(super) enum HubIn {
    /// A connection's first message (`Hello`, `Manage`, `OpenLibrary`, `OpenPlugins`,
    /// `OpenHosting` or `Resolve`) and its client's address ([`ip_key`]).
    Open {
        conn: u64,
        ip: IpAddr,
        first: ClientMsg,
        out: Line,
        sock: TcpStream,
        /// Its size (in flight until handled).
        bytes: usize,
        /// Told when the hub takes the connection in (dropped unsent when it doesn't).
        admitted: SyncSender<()>,
        /// Its TLS session's code ([`crate::tls::session_code`]).
        code: Option<String>,
        /// The way it came in ([`super::door`]).
        way: Way,
    },
    Msg {
        conn: u64,
        msg: ClientMsg,
        bytes: usize,
    },
    Gone {
        conn: u64,
    },
    Local(Presence),
    LocalMsg(ClientMsg),
    /// The person hosting removes client `id` from their file (app sessions).
    Remove(u32),
    /// The person hosting a private session made invite `id`.
    Invite {
        id: u32,
        token: String,
        access: Access,
        /// Told whether the lobby kept it (it keeps only so many).
        kept: Question<bool>,
    },
    /// The person hosting a private session lets in, or turns away, who waits as `request`.
    Answer {
        request: u32,
        admit: bool,
        /// Told what came of it: why they didn't get in, when they were to be let in and didn't.
        done: Question<Result<(), String>>,
    },
    /// A [`Door`](super::Door) was shut.
    DoorShut,
    /// A connection's writer wrote out what was queued before an [`Out::Written`].
    Written(Written),
    /// Cut every connection without a word (tests: a network failure).
    #[cfg(test)]
    Cut,
    /// Do nothing until the other end is dropped (tests: a hub that is busy).
    #[cfg(test)]
    Hold(std::sync::mpsc::Receiver<()>),
    Stop,
}
