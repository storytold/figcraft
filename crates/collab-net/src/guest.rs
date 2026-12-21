//! Joining a session: the client end of the transport, with reconnect.
//!
//! A supervisor thread connects, says hello, then writes (presence throttled to about 30 a
//! second, latest wins; a ping every keep-alive interval) while a reader thread takes in what the
//! host sends.
//! When the connection drops after having been live, it reconnects with growing pauses; a
//! refusal or the host ending the session is final.
//!
//! Publishing ([`Guest::publish`]) first uploads the document to a server over a managing
//! connection, then joins the new file with its edit link on the same thread.

use std::io;
use std::net::TcpStream;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use figcraft_collab::message::{self, ClientMsg, HostInfo, Presence};
use figcraft_doc::Document;
use figcraft_engine::live::{Event, Published, Status};
use tungstenite::Message;
use tungstenite::protocol::frame::coding::CloseCode;
use tungstenite::protocol::{CloseFrame, Role as WsRole, WebSocket};

use crate::inbox::Inbox;
use crate::invite::{Endpoint, Invite};
pub use crate::join::GuestConfig;
use crate::join::{Next, Outcome, Resuming, Seen, Taken, after, closed, hello, resolved, take, too_large, unresolved};
use crate::manage;
use crate::net::{Duplex, NetLimits, Sending, config, shutdown};
use crate::requests;
pub use crate::requests::Publish;
use crate::throttle::{PRESENCE_INTERVAL, Paced, Throttle, earliest};
use figcraft_collab::message::ServerMsg;

/// A joined (or joining) session. Dropping it leaves.
pub struct Guest {
    cmd: Sender<Cmd>,
    thread: Option<JoinHandle<()>>,
}

enum Cmd {
    Fetch(u64, figcraft_assets::AssetRef),
    /// The host was busy reading this original: request it again after [`BUSY_RETRY`].
    Busy(u64, figcraft_assets::AssetRef),
    AssetDone(u64),
    Preview(u64, figcraft_assets::preview::Request),
    PreviewDone(u64),
    #[cfg(test)]
    Hold(Sender<()>, Receiver<()>),
    #[cfg(test)]
    ExpireAssetWait,
    #[cfg(test)]
    ExpirePreviews,
    Presence(Presence),
    /// For the server, in order (document changes).
    Send(ClientMsg),
    Leave,
    /// Try now rather than after the pause under way (reconnecting).
    Retry,
    /// The reader of connection `epoch` got its welcome.
    Welcomed(u64),
    /// Connection `epoch` ended.
    Lost(u64, Outcome),
}

impl Guest {
    #[cfg(test)]
    pub(crate) fn hold_writer(&self) -> io::Result<Sender<()>> {
        let (ready, ack) = channel();
        let (release, gate) = channel();
        self.cmd.send(Cmd::Hold(ready, gate)).map_err(|e| io::Error::other(e.to_string()))?;
        ack.recv_timeout(Duration::from_secs(5)).map_err(io::Error::other)?;
        Ok(release)
    }

    #[cfg(test)]
    pub(crate) fn expire_asset_wait(&self) {
        let _ = self.cmd.send(Cmd::ExpireAssetWait);
    }
    /// Advance unanswered preview requests past their deadline without a 30-second sleep.
    #[cfg(test)]
    pub(crate) fn expire_previews(&self) {
        let _ = self.cmd.send(Cmd::ExpirePreviews);
    }

    /// Start joining (returns at once; progress arrives in `inbox`).
    pub fn start(mut cfg: GuestConfig, inbox: Inbox) -> io::Result<Guest> {
        let (tx, rx) = channel();
        let me = tx.clone();
        let thread = std::thread::Builder::new().name("live-guest".into()).spawn(move || {
            // A join code (or a file of the team list): the server says which file and token, then
            // the join goes on as with a link.
            if let Some(lookup) = cfg.lookup.clone() {
                inbox.push(Event::Status(Status::Connecting));
                let asked =
                    manage::resolve(&cfg.invite, &lookup, &cfg.limits, cfg.connect_timeout).map_err(|e| match e.strip_prefix(manage::REFUSED) {
                        Some(why) => Outcome::Refused(why.to_string()),
                        None => Outcome::Retry(e),
                    });
                if let Err(o) = asked.and_then(|(file, token)| resolved(&mut cfg, file, token)) {
                    if let Next::Stop(Some(e)) = after(unresolved(&cfg, o), &cfg, false, &mut 0, &inbox) {
                        inbox.push(*e);
                    }
                    return;
                }
            }
            supervise(&cfg, &inbox, &rx, &me);
        })?;
        Ok(Guest { cmd: tx, thread: Some(thread) })
    }

    /// Upload `job.doc` to the server as a new file, then join it with its edit link (returns at
    /// once: [`Event::Published`] with the file's links, then the session, arrive in `inbox`).
    /// `cfg` says how to join; its invite is replaced by the new file's.
    pub fn publish(job: Publish, cfg: GuestConfig, inbox: Inbox) -> io::Result<Guest> {
        let (tx, rx) = channel();
        let me = tx.clone();
        let thread = std::thread::Builder::new().name("live-publish".into()).spawn(move || {
            inbox.push(Event::Status(Status::Connecting));
            let (cfg, published, hosting) = match Sending::new(inbox.clone()).count(|| upload(&job, cfg)) {
                Ok(done) => done,
                Err(e) => return inbox.push(Event::Status(Status::Failed { reason: format!("Couldn't publish to the server: {e}") })),
            };
            // Before anyone hears the file is there, so what others join with shows with it. The
            // file's first links stay its owner's (this app joins with one): others get their own,
            // which stopping takes away again.
            let shared = job.share.then(|| {
                let owner = published.owner.as_deref().unwrap_or_default();
                let made =
                    manage::share(&job.server, job.key.as_deref(), &published.file, owner, &[], true, job.expires, &cfg.limits, cfg.connect_timeout);
                made.and_then(|s| s.ok_or_else(|| "the server didn't make the links".to_string()))
            });
            if let Some(h) = hosting {
                inbox.push(Event::Hosting(h));
            }
            inbox.push(Event::Published(published));
            if let Some(shared) = shared {
                inbox.push(Event::Shared(shared));
            }
            // Left while uploading: the file stays on the server, nobody joins it. Anything else
            // that came meanwhile (presence) waits for the session.
            let mut waiting = Vec::new();
            loop {
                match rx.try_recv() {
                    Ok(Cmd::Leave) | Err(TryRecvError::Disconnected) => return,
                    Ok(c) => waiting.push(c),
                    Err(TryRecvError::Empty) => break,
                }
            }
            for c in waiting {
                let _ = me.send(c);
            }
            supervise(&cfg, &inbox, &rx, &me);
        })?;
        Ok(Guest { cmd: tx, thread: Some(thread) })
    }

    /// Your latest presence.
    pub fn presence(&self, p: Presence) {
        let _ = self.cmd.send(Cmd::Presence(p));
    }

    /// A message from the sync client (sent once the connection is welcomed; dropped when it
    /// breaks: the next welcome starts over).
    pub fn send(&self, msg: ClientMsg) {
        let _ = self.cmd.send(Cmd::Send(msg));
    }

    /// Reconnect now, if it is waiting to.
    pub fn retry(&self) {
        let _ = self.cmd.send(Cmd::Retry);
    }

    /// Leave (returns at once: a connection attempt in progress ends on its own).
    pub fn leave(&mut self) {
        let _ = self.cmd.send(Cmd::Leave);
    }

    /// The connection thread has ended.
    pub fn finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for Guest {
    fn drop(&mut self) {
        self.leave();
        if let Some(t) = self.thread.take()
            && t.is_finished()
        {
            let _ = t.join();
        }
    }
}

/// How long leaving keeps sending what was waiting its turn.
const LEAVE_DRAIN: Duration = Duration::from_secs(10);
/// How long to wait before asking a busy host for an original again.
const BUSY_RETRY: Duration = Duration::from_millis(250);

/// A connected socket: reader and writer ends.
struct Conn {
    reader: WebSocket<Duplex>,
    writer: WebSocket<Duplex>,
    sock: TcpStream,
}

/// Keep `doc` on `server` as a new file named `name`, with the server's `key` (or, without one, as
/// anyone may on a server open to the public): its edit link, where it is with its links (and its
/// owner token without a key), and what the server says about its hosting (without a key).
pub(crate) fn upload_file(
    server: &Endpoint,
    key: Option<&str>,
    name: &str,
    doc: &Document,
    limits: &NetLimits,
    timeout: Duration,
) -> Result<(Invite, Published, Option<HostInfo>), String> {
    // With the key, the upload is built once the server's ready answer is known (token
    // properties ride along exactly when it proved it reads them); without one (open hosting)
    // there is no such answer, so the upload strips them.
    let (replies, hosting) = match key {
        Some(key) => (manage::request_capable(server, key, |reads| Ok(vec![requests::upload(name, doc, reads)?]), limits, timeout)?.0, None),
        None => {
            // Open hosting: the upload is built once the hosting answer is known (token
            // properties ride along exactly when the server proved it reads them).
            let (info, replies, _) = manage::hosting_capable(server, "", "", |cap| Ok(vec![requests::upload(name, doc, cap)?]), limits, timeout)?;
            (replies, Some(info))
        }
    };
    let (edit, published) = requests::uploaded(server, replies.into_iter().next())?;
    Ok((edit, published, hosting))
}

/// Upload the document; the join settings for the new file, its links and the server's hosting.
fn upload(job: &Publish, mut cfg: GuestConfig) -> Result<(GuestConfig, Published, Option<HostInfo>), String> {
    let (edit, published, hosting) = upload_file(&job.server, job.key.as_deref(), &job.name, &job.doc, &cfg.limits, cfg.connect_timeout)?;
    cfg.invite = edit;
    Ok((cfg, published, hosting))
}

fn connect(cfg: &GuestConfig) -> Result<Conn, String> {
    let (reader, wr, sock) = crate::net::connect_websocket(&cfg.invite.server, cfg.connect_timeout, &cfg.limits)?;
    let writer = WebSocket::from_raw_socket(wr, WsRole::Client, Some(config(cfg.limits.max_client_message)));
    reader.get_ref().set_read_timeout(Some(cfg.limits.idle_timeout)).map_err(|e| e.to_string())?;
    Ok(Conn { reader, writer, sock })
}

fn supervise(cfg: &GuestConfig, inbox: &Inbox, rx: &Receiver<Cmd>, me: &Sender<Cmd>) {
    let resume: Arc<Resuming> = Arc::new(std::sync::Mutex::new(cfg.resume));
    let mut attempt = 0u32;
    let mut was_live = false;
    let mut pending: Option<Presence> = None;
    let mut epoch = 0u64;
    inbox.push(Event::Status(Status::Connecting));
    loop {
        epoch += 1;
        let outcome = match connect(cfg) {
            Ok(c) => session(c, cfg, inbox, rx, me, epoch, &resume, &mut pending, &mut was_live, &mut attempt),
            Err(e) => Outcome::Retry(e),
        };
        match after(outcome, cfg, was_live, &mut attempt, inbox) {
            Next::Stop(e) => {
                if let Some(e) = e {
                    inbox.push(*e);
                }
                return;
            }
            Next::Reconnect(pause) => {
                let until = Instant::now() + pause;
                loop {
                    match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                        Ok(Cmd::Leave) | Err(RecvTimeoutError::Disconnected) => return,
                        Ok(Cmd::Presence(p)) => pending = Some(p),
                        Ok(Cmd::Fetch(_, asset)) => figcraft_assets::cache::failed(&asset, "the image's session is reconnecting"),
                        Ok(Cmd::Preview(_, request)) => figcraft_assets::preview::failed(&request),
                        // A fresh start: the pauses grow from the beginning again.
                        Ok(Cmd::Retry) => {
                            attempt = 0;
                            break;
                        }

                        // From the old connection's client: the next welcome starts over.
                        Ok(_) => {}
                        Err(RecvTimeoutError::Timeout) => break,
                    }
                }
            }
        }
    }
}

/// One connection: say hello, then write until it ends.
fn session(
    c: Conn,
    cfg: &GuestConfig,
    inbox: &Inbox,
    rx: &Receiver<Cmd>,
    me: &Sender<Cmd>,
    epoch: u64,
    resume: &Arc<Resuming>,
    pending: &mut Option<Presence>,
    was_live: &mut bool,
    attempt: &mut u32,
) -> Outcome {
    let Conn { reader, mut writer, sock } = c;
    let requests: Requests = Arc::default();
    let previews: PreviewRequests = Arc::default();
    let upload = Arc::new(Mutex::new(Upload::default()));
    let sending = Sending::new(inbox.clone());
    let reader = {
        let ctx = ReaderCtx {
            inbox: inbox.clone(),
            tx: me.clone(),
            epoch,
            cfg: cfg.clone(),
            resume: resume.clone(),
            requests: requests.clone(),
            previews: previews.clone(),
            upload: upload.clone(),
        };
        match std::thread::Builder::new().name("live-guest-read".into()).spawn(move || read_loop(reader, &ctx)) {
            Ok(t) => t,
            Err(e) => {
                shutdown(&sock);
                return Outcome::Retry(e.to_string());
            }
        }
    };
    // A ping every keep-alive interval, whatever else is sent: presence gets no answer, and the
    // reader counts only what the host sends.
    let mut last_ping = Instant::now();
    let hello = hello(cfg, resume);
    let mut welcomed = false;
    let mut throttle = Throttle::new(PRESENCE_INTERVAL);
    let mut asset_queue = std::collections::VecDeque::new();
    let mut deferred = None;
    let mut retry_at = None;
    let mut asset_wait = AssetWait::default();
    let scope = session_scope(cfg);
    // Sync messages waiting their turn (a long queue from while offline).
    let mut paced: Paced<ClientMsg> = Paced::new(Instant::now());
    let mut preview_queue = std::collections::VecDeque::new();
    let mut preview_due = Instant::now();
    let mut preview_rate = crate::net::Bucket::new((cfg.limits.rate * 0.5).clamp(1.0, 50.0), (cfg.limits.burst * 0.25).clamp(1.0, 100.0));
    let outcome = if send(&mut writer, &hello, &requests) {
        loop {
            let ping_at = last_ping + cfg.limits.keepalive;
            let preview_wake =
                (!preview_queue.is_empty() && welcomed && previews.lock().unwrap_or_else(std::sync::PoisonError::into_inner).waiting.len() < 8)
                    .then_some(preview_due);

            let edit_at = if deferred.is_some() { retry_at } else { paced.due() };
            let asset_wake = fetch_wake(welcomed, &requests, &asset_queue);
            let preview_expiry = previews.lock().unwrap_or_else(std::sync::PoisonError::into_inner).due();
            let wake = earliest([throttle.due(), Some(ping_at), preview_wake, preview_expiry, edit_at, asset_wake]).unwrap_or(ping_at);
            let mut out = None;
            match rx.recv_timeout(wake.saturating_duration_since(Instant::now())) {
                Ok(Cmd::Fetch(e, asset)) if e == epoch && writer.get_ref().assets => {
                    if figcraft_assets::cache::load(&asset).is_ok() {
                        continue;
                    }
                    queue_fetch(&mut asset_queue, &requests, asset, Instant::now());
                }
                Ok(Cmd::Preview(e, request)) if e == epoch && writer.get_ref().previews => queue_preview(&previews, &mut preview_queue, request),
                Ok(Cmd::PreviewDone(e)) if e == epoch => {}
                Ok(Cmd::Preview(_, request)) => figcraft_assets::preview::failed(&request),
                Ok(Cmd::PreviewDone(_)) => {}
                #[cfg(test)]
                Ok(Cmd::Hold(ready, gate)) => {
                    let _ = ready.send(());
                    let _ = gate.recv_timeout(Duration::from_secs(5));
                }
                #[cfg(test)]
                Ok(Cmd::ExpireAssetWait) => asset_wait.deadline = Some(Instant::now()),
                #[cfg(test)]
                Ok(Cmd::ExpirePreviews) => {
                    let expired = previews.lock().unwrap_or_else(std::sync::PoisonError::into_inner).expire(Instant::now() + PREVIEW_TIMEOUT);
                    expired.iter().for_each(figcraft_assets::preview::failed);
                }
                Ok(Cmd::AssetDone(e)) if e == epoch => {}
                // Still pending in the cache, so a deferred edit keeps waiting (within its deadline).
                Ok(Cmd::Busy(e, asset)) if e == epoch => queue_fetch(&mut asset_queue, &requests, asset, Instant::now() + BUSY_RETRY),
                Ok(Cmd::Busy(_, asset)) => figcraft_assets::cache::failed(&asset, "the image's connection changed"),
                Ok(Cmd::Fetch(_, asset)) => figcraft_assets::cache::failed(&asset, "the image's connection changed or does not support downloads"),
                Ok(Cmd::AssetDone(_)) => {}
                Ok(Cmd::Send(m)) if welcomed => paced.push(m),

                // Made for the previous connection (the sync client sends again what the server
                // didn't get once it has caught up with this connection's welcome).
                Ok(Cmd::Send(_)) => {}
                Ok(Cmd::Presence(p)) if welcomed => out = throttle.offer(p, Instant::now()),
                Ok(Cmd::Presence(p)) => *pending = Some(p),
                Ok(Cmd::Welcomed(e)) if e == epoch => {
                    welcomed = true;
                    *was_live = true;
                    *attempt = 0;
                    out = pending.take().and_then(|p| throttle.offer(p, Instant::now()));
                }
                Ok(Cmd::Lost(e, o)) if e == epoch => break o,
                Ok(Cmd::Leave) | Err(RecvTimeoutError::Disconnected) => {
                    let can_drain = deferred.take().is_none_or(|m| matches!(send_edit(&mut writer, &m, &requests, inbox, &scope), EditSend::Sent));
                    if can_drain {
                        leave_paced(&mut writer, &mut paced, &requests, inbox, &scope);
                    }
                    let _ = writer.close(Some(CloseFrame { code: CloseCode::Normal, reason: "".into() }));
                    break Outcome::Left;
                }
                // From an earlier connection.
                Ok(Cmd::Welcomed(_) | Cmd::Lost(..) | Cmd::Retry) => {}
                Err(RecvTimeoutError::Timeout) => {}
            }
            let now = Instant::now();
            // A host that never answers a preview must not hold its slot: the image falls back to its original.
            let expired = previews.lock().unwrap_or_else(std::sync::PoisonError::into_inner).expire(now);
            expired.iter().for_each(figcraft_assets::preview::failed);
            // Pongs alone cannot keep a missing original (and its edit) waiting forever.
            // Retain the old blocking require's 30-second bound without blocking this loop.
            if asset_wait.expired(now) {
                break Outcome::Retry("the image download timed out".into());
            }
            let mut sent = true;
            let mut uploaded = false;
            while sent {
                let Some(m) = deferred.take().or_else(|| paced.take_due(now)) else { break };
                upload_lock(&upload).sending = true;
                let result = sending.count(|| send_edit(&mut writer, &m, &requests, inbox, &scope));
                uploaded |= matches!(result, EditSend::Sent);
                match result {
                    EditSend::Sent => {
                        retry_at = None;
                        asset_wait.deadline = None;
                    }
                    EditSend::Deferred => {
                        asset_wait.defer(now);
                        // Keep edits ordered, but let the same writer drain the fetch commands
                        // holding admission reservations and continue presence/keepalive work.
                        deferred = Some(m);
                        retry_at = Some(now + Duration::from_millis(10));
                        break;
                    }
                    EditSend::Disconnected => sent = false,
                }
            }
            let mut u = upload_lock(&upload);
            u.sending = false;
            if uploaded {
                u.ended = Some(Instant::now());
            }
            drop(u);
            if !sent {
                break Outcome::Retry("the connection dropped".into());
            }
            if welcomed && !send_previews(&mut writer, &requests, &previews, &mut preview_queue, &mut preview_due, &mut preview_rate) {
                break Outcome::Retry("the connection dropped".into());
            }
            while requests.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len() < 2 && welcomed {
                let Some((asset, _)) = asset_queue.iter().position(|(_, at)| *at <= now).and_then(|i| asset_queue.remove(i)) else { break };
                if figcraft_assets::cache::load(&asset).is_ok() {
                    continue;
                }
                requests.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(asset.clone());
                if !send(&mut writer, &ClientMsg::FetchAsset(asset), &requests) {
                    break;
                }
            }

            if deferred.is_none() && paced.due().is_none() {
                sending.clear();
            }
            let out = out.or_else(|| throttle.take_due(now));
            let ok = out.is_none_or(|p| send(&mut writer, &ClientMsg::Presence(p), &requests));
            let ok = ok
                && (now < last_ping + cfg.limits.keepalive || {
                    last_ping = now;
                    send(&mut writer, &ClientMsg::Ping, &requests)
                });
            if !ok {
                break Outcome::Retry("the connection dropped".into());
            }
        }
    } else {
        Outcome::Retry("the connection dropped".into())
    };
    // What this connection had waiting is gone with it: no progress outlives it.
    sending.clear();
    shutdown(&sock);
    let _ = reader.join();
    for (asset, _) in asset_queue {
        figcraft_assets::cache::failed(&asset, "the image's session disconnected");
    }
    for request in preview_queue {
        figcraft_assets::preview::failed(&request);
    }
    outcome
}

/// Drain one paced preview batch without blocking original fetches or deferred edits.
/// Keep pending preview work distinct and bounded before batching it onto the socket.
fn queue_preview(
    previews: &PreviewRequests,
    queue: &mut std::collections::VecDeque<figcraft_assets::preview::Request>,
    request: figcraft_assets::preview::Request,
) {
    if !previews.lock().unwrap_or_else(std::sync::PoisonError::into_inner).waiting.contains_key(&request) && !queue.contains(&request) {
        if queue.len() < 512 {
            queue.push_back(request);
        } else {
            figcraft_assets::preview::failed(&request);
        }
    }
}

fn send_previews(
    writer: &mut WebSocket<Duplex>,
    originals: &Requests,
    previews: &PreviewRequests,
    queue: &mut std::collections::VecDeque<figcraft_assets::preview::Request>,
    due: &mut Instant,
    rate: &mut crate::net::Bucket,
) -> bool {
    if queue.is_empty() || Instant::now() < *due || previews.lock().unwrap_or_else(std::sync::PoisonError::into_inner).waiting.len() >= 8 {
        return true;
    }
    if !rate.take(Instant::now()) {
        *due = Instant::now() + Duration::from_millis(20);
        return true;
    }
    let slots = 8usize.saturating_sub(previews.lock().unwrap_or_else(std::sync::PoisonError::into_inner).waiting.len());
    let mut batch = Vec::new();
    for _ in 0..slots {
        let Some(request) = queue.pop_front() else { break };
        // Reserve space for every possible late answer. Never discard an outstanding
        // identity: a slow host can still reply after many other requests time out.
        let mut slots = previews.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if slots.late.len() + slots.waiting.len() >= 512 || slots.late.contains(&request) {
            drop(slots);
            figcraft_assets::preview::failed(&request);
            continue;
        }
        slots.waiting.insert(request.clone(), Instant::now());
        batch.push(request);
    }
    if !batch.is_empty() && !send(writer, &ClientMsg::FetchPreviews(batch), originals) {
        return false;
    }
    *due = Instant::now() + Duration::from_millis(5);
    true
}

/// Send what was waiting its turn before leaving, at its pace, for at most [`LEAVE_DRAIN`]: nothing
/// waits for this thread (the app has moved on), and going faster would get the rest refused. What
/// doesn't go is left to the sync client, which says so when you leave.
fn leave_paced(writer: &mut WebSocket<Duplex>, paced: &mut Paced<ClientMsg>, requests: &Requests, inbox: &Inbox, scope: &str) {
    let give_up = Instant::now() + LEAVE_DRAIN;
    loop {
        let now = Instant::now();
        if now >= give_up {
            return;
        }
        if let Some(m) = paced.take_due(now) {
            if !matches!(send_edit(writer, &m, requests, inbox, scope), EditSend::Sent) {
                return;
            }
        } else if let Some(at) = paced.due().filter(|at| *at < give_up) {
            std::thread::sleep(at.saturating_duration_since(now));
        } else {
            return;
        }
    }
}

/// When the next queued original may be requested: none while two are in flight (an answer
/// wakes the writer) or before the welcome; a busy host's retry waits until its time.
fn fetch_wake(welcomed: bool, requests: &Requests, queue: &std::collections::VecDeque<(figcraft_assets::AssetRef, Instant)>) -> Option<Instant> {
    if !welcomed || requests.lock().unwrap_or_else(std::sync::PoisonError::into_inner).len() >= 2 {
        return None;
    }
    queue.iter().map(|(_, at)| *at).min()
}

/// Queue an original to request at `at`, unless it is already asked for or queued.
fn queue_fetch(
    queue: &mut std::collections::VecDeque<(figcraft_assets::AssetRef, Instant)>,
    requests: &Requests,
    asset: figcraft_assets::AssetRef,
    at: Instant,
) {
    if requests.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains(&asset) || queue.iter().any(|(a, _)| a == &asset) {
        return;
    }
    if queue.len() < 512 {
        queue.push_back((asset, at));
    } else {
        figcraft_assets::cache::failed(&asset, "the image queue is full; try again in a moment");
    }
}

type PreviewRequests = Arc<std::sync::Mutex<PreviewSlots>>;

/// How long a sent preview request holds one of the eight slots, matching the preview cache's own wait.
const PREVIEW_TIMEOUT: Duration = Duration::from_secs(30);

/// Preview requests sent on this socket and matched by its reader. One the host never answers
/// frees its slot after [`PREVIEW_TIMEOUT`]; a late answer to it is dropped, not refused.
#[derive(Default)]
struct PreviewSlots {
    waiting: std::collections::BTreeMap<figcraft_assets::preview::Request, Instant>,
    late: std::collections::BTreeSet<figcraft_assets::preview::Request>,
}
impl PreviewSlots {
    fn due(&self) -> Option<Instant> {
        self.waiting.values().min().map(|sent| *sent + PREVIEW_TIMEOUT)
    }
    /// Free the slots of requests unanswered for [`PREVIEW_TIMEOUT`] and return them.
    fn expire(&mut self, now: Instant) -> Vec<figcraft_assets::preview::Request> {
        let expired: Vec<_> = self.waiting.iter().filter(|(_, sent)| now >= **sent + PREVIEW_TIMEOUT).map(|(r, _)| r.clone()).collect();
        for request in &expired {
            self.waiting.remove(request);
            self.late.insert(request.clone());
        }
        expired
    }
    /// `Some(true)` answers a waiting request, `Some(false)` one that expired, `None` was never asked for.
    fn answer(&mut self, request: &figcraft_assets::preview::Request) -> Option<bool> {
        if self.waiting.remove(request).is_some() { Some(true) } else { self.late.remove(request).then_some(false) }
    }
}
/// Original-image requests sent on this socket and matched by its reader.
type Requests = Arc<std::sync::Mutex<std::collections::BTreeSet<figcraft_assets::AssetRef>>>;

/// One deadline for the deferred edit, not a fresh timeout on every retry.
#[derive(Default)]
struct AssetWait {
    deadline: Option<Instant>,
}
impl AssetWait {
    fn defer(&mut self, now: Instant) {
        self.deadline.get_or_insert(now + Duration::from_secs(30));
    }
    fn expired(&self, now: Instant) -> bool {
        self.deadline.is_some_and(|deadline| now >= deadline)
    }
}

enum EditSend {
    Sent,
    Deferred,
    Disconnected,
}

fn send_edit(ws: &mut WebSocket<Duplex>, msg: &ClientMsg, requests: &Requests, inbox: &Inbox, scope: &str) -> EditSend {
    match send_result(ws, msg, requests, Some(scope)) {
        Ok(()) => EditSend::Sent,
        Err(SendError::Deferred) => EditSend::Deferred,
        Err(SendError::Unavailable(reason)) => {
            if let ClientMsg::Changes { batch_id, .. } = msg {
                inbox.push(Event::Sync(ServerMsg::Reject { batch_id: *batch_id, reason, fixes: Vec::new() }));
                EditSend::Sent
            } else {
                EditSend::Disconnected
            }
        }
        Err(SendError::Disconnected) => EditSend::Disconnected,
    }
}

fn send(ws: &mut WebSocket<Duplex>, msg: &ClientMsg, requests: &Requests) -> bool {
    send_result(ws, msg, requests, None).is_ok()
}

enum SendError {
    Deferred,
    Disconnected,
    Unavailable(String),
}

fn session_scope(cfg: &GuestConfig) -> String {
    figcraft_assets::file_scope(&cfg.invite.server.url(), &cfg.invite.file)
}

fn send_result(ws: &mut WebSocket<Duplex>, msg: &ClientMsg, _requests: &Requests, scope: Option<&str>) -> Result<(), SendError> {
    if ws.get_ref().assets
        && let Some(scope) = scope
    {
        crate::assets_wire::remember_uploads(msg, scope).map_err(SendError::Unavailable)?;
    }
    let missing = crate::assets_wire::missing(msg).map_err(SendError::Unavailable)?;
    // Undo can reference originals the viewport never requested. Admission only queues
    // work; never wait here, because this writer must drain those very fetch commands.
    for asset in &missing {
        if !ws.get_ref().assets {
            return Err(SendError::Unavailable("this server cannot supply a deferred image; reconnect with an updated server".into()));
        }
        let asset_error =
            |reason| if figcraft_assets::cache::is_unavailable(asset) { SendError::Unavailable(reason) } else { SendError::Disconnected };
        if !figcraft_assets::cache::try_enqueue(asset).map_err(asset_error)? {
            break;
        }
    }
    if !missing.is_empty() {
        return Err(SendError::Deferred);
    }
    let bytes = crate::assets_wire::client(msg, ws.get_ref().assets).map_err(|reason| {
        if crate::assets_wire::missing(msg).is_ok_and(|assets| !assets.is_empty()) { SendError::Deferred } else { SendError::Unavailable(reason) }
    })?;
    crate::net::queued(bytes.len());
    crate::net::send_binary(ws, &bytes).map_err(|_| SendError::Disconnected)
}

struct ReaderCtx {
    requests: Requests,
    previews: PreviewRequests,
    inbox: Inbox,
    tx: Sender<Cmd>,
    epoch: u64,
    cfg: GuestConfig,
    resume: Arc<Resuming>,
    upload: Arc<Mutex<Upload>>,
}

/// The writer's uploads, which excuse the host's silence: a large change on a slow link keeps the
/// writer busy for longer than the idle timeout, and the host has nothing to say until it is whole
/// (#1382). The write timeout still ends a connection that stops taking it.
#[derive(Default)]
struct Upload {
    sending: bool,
    /// When the last upload ended.
    ended: Option<Instant>,
}

fn upload_lock(u: &Mutex<Upload>) -> std::sync::MutexGuard<'_, Upload> {
    u.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Upload {
    /// Whether the host's silence at this moment is excused: an upload is under way, or one ended
    /// less than `idle` ago (the host may still be taking it in) and this silence hasn't been
    /// excused that way yet (`once`, which hearing from the host clears): a steady stream of
    /// small changes doesn't keep a dead connection open.
    fn excuses(&self, idle: Duration, once: &mut bool) -> bool {
        if self.sending {
            return true;
        }
        let after = !*once && self.ended.is_some_and(|t| t.elapsed() < idle);
        *once |= after;
        after
    }
}

fn read_loop(mut ws: WebSocket<Duplex>, ctx: &ReaderCtx) {
    let inbox = ctx.inbox.clone();
    let cache_waker: Arc<dyn Fn() + Send + Sync> = Arc::new(move || inbox.push(Event::AssetsChanged));
    figcraft_assets::cache::watch(&cache_waker);
    let mut seen = Seen::default();
    let tx = ctx.tx.clone();
    let epoch = ctx.epoch;
    let loader: Arc<figcraft_assets::cache::Loader> = Arc::new(move |asset| tx.send(Cmd::Fetch(epoch, asset)).is_ok());
    let scope = session_scope(&ctx.cfg);
    figcraft_assets::cache::register_scope(&scope, &loader);
    let tx = ctx.tx.clone();
    let epoch = ctx.epoch;
    let preview_loader: Arc<figcraft_assets::preview::Loader> = Arc::new(move |request| tx.send(Cmd::Preview(epoch, request)).is_ok());
    if ws.get_ref().previews {
        figcraft_assets::preview::register(&scope, &preview_loader);
    }

    let mut excused = false;
    let outcome = loop {
        match ws.read().inspect(|_| excused = false) {
            Ok(Message::Binary(b)) => match message::decode_server(&b, ctx.cfg.limits.max_server_message) {
                Ok(mut m) => {
                    if let Err(outcome) = crate::join::unpack_message(&mut m, &ctx.cfg) {
                        break outcome;
                    }
                    if let ServerMsg::Preview { mut request, bytes, error } = m {
                        request.asset.scope = scope.clone();
                        let answer = if ws.get_ref().previews {
                            ctx.previews.lock().unwrap_or_else(std::sync::PoisonError::into_inner).answer(&request)
                        } else {
                            None
                        };
                        match answer {
                            None => break Outcome::Failed("the host sent an unrequested image preview".into()),
                            // Already given up on: the image fell back to its original.
                            Some(false) => continue,
                            Some(true) => {}
                        }
                        let valid = bytes
                            .as_ref()
                            .filter(|b| error.is_none() && b.0.len() <= figcraft_assets::preview::MAX_BYTES)
                            .filter(|b| b.0.starts_with(b"\x89PNG\r\n\x1a\n"))
                            .filter(|b| {
                                figcraft_render::images::dimensions(&b.0)
                                    .is_some_and(|(w, h)| w > 0 && h > 0 && w <= u32::from(request.side) && h <= u32::from(request.side))
                            })
                            // Decode it all: a corrupt preview cached here would stay blank instead of
                            // falling back to the original. Cheap: at most MAX_BYTES and 1024 px a side.
                            .filter(|b| figcraft_render::images::decode(&b.0).is_some());
                        match valid {
                            Some(bytes) => {
                                if let Err(reason) = figcraft_assets::preview::store(&request, bytes.0.clone()) {
                                    break Outcome::Failed(reason);
                                }
                            }
                            None => figcraft_assets::preview::failed(&request),
                        }
                        ctx.inbox.push(Event::AssetsChanged);
                        let _ = ctx.tx.send(Cmd::PreviewDone(ctx.epoch));
                        continue;
                    }

                    if let ServerMsg::Asset { mut asset, bytes, error } = m {
                        asset.scope = scope.clone();
                        if !ws.get_ref().assets || !ctx.requests.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&asset) {
                            break Outcome::Failed("the host sent an unrequested image".into());
                        }
                        match bytes {
                            Some(bytes) if error.is_none() => match figcraft_assets::cache::store(&asset, &bytes.0) {
                                Ok(()) => ctx.inbox.push(Event::AssetsChanged),
                                Err(reason) => {
                                    figcraft_assets::cache::failed(&asset, &reason);
                                    break Outcome::Failed(reason);
                                }
                            },
                            None if error.as_deref() == Some(crate::assets_wire::READ_BUSY) => {
                                let _ = ctx.tx.send(Cmd::Busy(ctx.epoch, asset));
                                continue;
                            }
                            _ => figcraft_assets::cache::unavailable(&asset, error.as_deref().unwrap_or("the host has no bytes for this image")),
                        }
                        let _ = ctx.tx.send(Cmd::AssetDone(ctx.epoch));
                        continue;
                    }
                    if ws.get_ref().assets {
                        if let Err(reason) = crate::assets_wire::scope(&mut m, &scope) {
                            break Outcome::Failed(reason);
                        }
                        let assets = match crate::assets_wire::manifests(&m) {
                            Ok(assets) => assets,
                            Err(reason) => break Outcome::Failed(reason),
                        };
                        if assets.iter().any(|asset| !asset.valid()) || assets.len() > 20_000 {
                            break Outcome::Failed("the host's image manifest exceeds the receiving budget".into());
                        }
                        for asset in assets {
                            figcraft_assets::cache::register(&asset, &loader);
                        }
                    } else if let Err(reason) = crate::assets_wire::validate_legacy(&m) {
                        break Outcome::Failed(reason);
                    }
                    let welcomed = || {
                        let _ = ctx.tx.send(Cmd::Welcomed(ctx.epoch));
                    };
                    match take(m, &ctx.cfg, &ctx.inbox, &mut seen, &ctx.resume, &welcomed) {
                        Taken::Continue | Taken::Welcomed => {}
                        Taken::End(o) => break o,
                    }
                }
                Err(e) => break Outcome::Failed(format!("the host sent a message this version can't read ({e})")),
            },
            Ok(Message::Close(f)) => break f.map_or_else(|| closed(0, ""), |f| closed(f.code.into(), &f.reason)),
            Ok(Message::Text(_)) => break Outcome::Failed("the host sent a text message".into()),
            Ok(_) => {}
            Err(tungstenite::Error::Capacity(_)) => break too_large(&ctx.cfg.limits),
            // Quiet while our own upload is under way, or just after it: keep waiting, the read
            // resumes where it was.
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut)
                    && upload_lock(&ctx.upload).excuses(ctx.cfg.limits.idle_timeout, &mut excused) => {}
            Err(e) => break Outcome::Retry(e.to_string()),
        }
    };
    for asset in std::mem::take(&mut *ctx.requests.lock().unwrap_or_else(std::sync::PoisonError::into_inner)) {
        figcraft_assets::cache::failed(&asset, "the image's session disconnected");
    }
    for request in std::mem::take(&mut ctx.previews.lock().unwrap_or_else(std::sync::PoisonError::into_inner).waiting).into_keys() {
        figcraft_assets::preview::failed(&request);
    }
    let _ = ctx.tx.send(Cmd::Lost(ctx.epoch, outcome));
}

#[cfg(test)]
mod asset_request_tests {
    use super::*;

    #[test]
    fn very_late_preview_answers_remain_recognizable() {
        let mut slots = PreviewSlots::default();
        let now = Instant::now();
        let request = |i: u32| figcraft_assets::preview::Request { asset: figcraft_assets::AssetRef::of(&i.to_le_bytes()), side: 128 };
        for i in 0..80 {
            slots.waiting.insert(request(i), now);
            slots.expire(now + PREVIEW_TIMEOUT);
        }
        for i in 0..80 {
            assert_eq!(slots.answer(&request(i)), Some(false));
        }
        assert_eq!(slots.answer(&request(100)), None);
    }

    #[test]
    fn late_asset_requests_fail_promptly_after_an_epoch_change_and_during_reconnect() {
        let (mut host, _host_probe, invite) = crate::loopback_tests::start();
        let mut probe = crate::loopback_tests::Probe::new();
        let mut cfg = GuestConfig::new(invite, "Late image requester".into());
        cfg.backoff = Duration::from_secs(5);
        let mut guest = Guest::start(cfg, probe.inbox.clone()).unwrap();
        probe.wait("welcome", |events| events.iter().any(|e| matches!(e, Event::Welcome { .. })));

        let check = |epoch, expected: &str| {
            let seed = crate::token::file_id().unwrap();
            let mut asset = figcraft_assets::AssetRef::of(seed.as_bytes());
            asset.scope = asset.sha256.clone();
            let tx = guest.cmd.clone();
            let loader: Arc<figcraft_assets::cache::Loader> = Arc::new(move |asset| tx.send(Cmd::Fetch(epoch, asset)).is_ok());
            figcraft_assets::cache::register(&asset, &loader);
            let start = Instant::now();
            let error = figcraft_assets::cache::require(&asset).unwrap_err();
            assert!(error.contains(expected), "{error}");
            assert!(start.elapsed() < Duration::from_secs(2), "a discarded request waited for the cache timeout");
        };
        // A callback retained from an older reader must release cache waiters.
        check(0, "connection changed");
        guest.cmd.send(Cmd::Lost(1, Outcome::Retry("synthetic disconnect".into()))).unwrap();
        probe.wait("reconnect pause", |events| events.iter().any(|e| matches!(e, Event::Status(Status::Reconnecting { .. }))));
        check(1, "reconnecting");
        guest.leave();
        host.stop();
    }
}

#[cfg(test)]
mod asset_wait_tests {
    use super::*;
    #[test]
    fn retries_preserve_the_first_download_deadline() {
        let at = Instant::now();
        let mut wait = AssetWait::default();
        assert!(!wait.expired(at + Duration::from_secs(90)));
        wait.defer(at);
        wait.defer(at + Duration::from_secs(29));
        assert!(!wait.expired(at + Duration::from_secs(29)));
        assert!(wait.expired(at + Duration::from_secs(30)));
    }
}
