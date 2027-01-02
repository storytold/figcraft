//! Team libraries: a file's published library kept on a `figcraft-server` under that file, and
//! used by other files through one of its share links (a view link is enough to read it).
//!
//! A library on a server is the same published library a library file holds (manifest and
//! snapshot, with per-asset versions), carried as a small `.figcraft` archive holding only it. Its
//! link takes the place of a library file's path in [`LibraryLink::path`], so everything else
//! (the Assets panel, placing components, updates with overrides kept) works as for library files.
//! The engine never opens a socket: requests go through the app's [`LiveLink`](crate::live::LiveLink).
//! A command that needs a library it hasn't fetched yet waits for the server (the UI runs such
//! commands without waiting: [`crate::background`]); the Assets panel refreshes in the background
//! ([`Session::refresh_server_libraries`]) and keeps the last library fetched while the server
//! can't be reached.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::sync::Arc;

use figcraft_collab::message::{AssetActions, AssetUsage, Detached, LibraryReply, LibraryReq, MAX_ASSET_USAGE, Usage};
use figcraft_doc::{DetachCount, Document, ImportedRecord, NodeId, NodeKind, PublishedLibrary};

use crate::live::{NetReply, NetRequest};
use crate::{EngineError, Result, Session};

/// What a server library that hasn't been fetched yet says.
pub const NOT_FETCHED: &str = "the library hasn't been fetched from its server yet";
/// What a server file without a library says.
pub const NO_LIBRARY: &str = "that file has no library on the server yet: publish it there first (Libraries ▸ Publish to server)";
/// Most components one usage report lists.
pub const MAX_USAGE: usize = 10_000;
/// Most team libraries remembered as yours ([`Prefs::team_libraries`](crate::Prefs)): adding or
/// checking another forgets the one used longest ago.
pub const MAX_TEAM_LIBRARIES: usize = 500;

/// Where a server file's own library fetch stands ([`Session::server_publication`]).
#[derive(Clone, Debug)]
pub enum ServerPublication {
    /// A fetch is on its way (or queued behind another background library check).
    Loading,
    /// The server answered: `Some(lib)` when published, `None` when not published there yet.
    Loaded(Option<Arc<PublishedLibrary>>),
    /// The fetch failed before an answer was cached.
    Failed(String),
}

/// How [`Prefs::team_libraries`](crate::Prefs) keeps a link: its SHA-256, so the preferences hold
/// no token.
fn link_key(link: &str) -> String {
    figcraft_format::image_hash(link.trim().as_bytes())
}

/// Whether a library's path is a share link of a file on a server (else it is a library file).
pub fn is_server_link(path: &str) -> bool {
    let p = path.trim_start().to_ascii_lowercase();
    ["figcraft://", "ws://", "wss://"].iter().any(|s| p.starts_with(s))
}

/// A library path to show: a server link without its token.
pub fn shown_path(path: &str) -> String {
    if !is_server_link(path) {
        return path.to_string();
    }
    let Some(at) = path.find("token=") else { return path.to_string() };
    let end = path.get(at..).and_then(|rest| rest.find('&')).map_or(path.len(), |e| at + e);
    format!("{}token=…{}", path.get(..at).unwrap_or_default(), path.get(end..).unwrap_or_default())
}

/// `lib` as the archive a server keeps: a `.figcraft` file holding only the library.
pub fn archive(lib: &PublishedLibrary) -> Result<Vec<u8>> {
    let mut holder = Document::new(lib.manifest.name.clone());
    holder.published = Some(Arc::new(lib.clone()));
    figcraft_format::save_bytes(&holder, None).map_err(|e| EngineError::Other(format!("couldn't pack the library: {e}")))
}

/// The library in an archive from a server (untrusted: read with the library file's limits).
pub fn read_archive(bytes: &[u8]) -> std::result::Result<PublishedLibrary, String> {
    match figcraft_format::read_library(Cursor::new(bytes)) {
        Ok(Some(lib)) => Ok(crate::library::settled(lib)),
        Ok(None) => Err("the server sent a file without a library".into()),
        Err(e) => Err(format!("the server sent a library that can't be read ({e})")),
    }
}

/// How `doc` uses library `library`: its instances of each of the library's components (outside
/// the library copies themselves), as the server's usage report.
// shortcut: files are told apart by their names (a file has no id of its own) and a file that
// removes the library stays in the reports; send a file id and a removal once files have ids.
pub fn usage(doc: &Document, library: &str) -> Usage {
    let store = doc.library_store();
    let mut counts = std::collections::BTreeMap::<NodeId, u32>::new();
    let records: std::collections::BTreeMap<NodeId, NodeId> =
        doc.libraries.components.iter().filter(|r| r.library == library).map(|r| (r.root, r.key)).collect();
    if !records.is_empty() {
        // One component's asset root is looked up once, however many instances use it.
        let mut roots = std::collections::BTreeMap::<NodeId, Option<NodeId>>::new();
        for n in doc.nodes() {
            if let NodeKind::Instance { component, .. } = &n.kind
                && store.is_none_or(|st| doc.page_of(n.id) != Some(st))
                && let Some(key) =
                    roots.entry(*component).or_insert_with(|| crate::library::asset_root(doc, *component)).and_then(|r| records.get(&r))
            {
                let c = counts.entry(*key).or_default();
                *c = c.saturating_add(1);
            }
        }
    }
    Usage { file: doc.name.clone(), components: counts.into_iter().take(MAX_USAGE).collect() }
}

/// What starts the key of a library's variable mode in its style and variable reports.
const MODE_KEY: &str = "mode:";

/// The key a library's variable mode is reported under, among its variables: [`MODE_KEY`] and a
/// digest of its collection's id and its own in the library (variable ids start otherwise:
/// `VariableID:` or a library copy's `<library>:`), so a server keeps and adds up its counts as a
/// variable's, and long ids still fit a server's limit on them. [`is_mode_key`] tells it apart; the library's snapshot names it.
pub fn mode_key(collection: &str, mode: &str) -> String {
    let digest = figcraft_format::image_hash(format!("{collection}\n{mode}").as_bytes());
    format!("{MODE_KEY}{}", digest.get(..24).unwrap_or(&digest))
}

/// Whether a reported key is a variable mode's ([`mode_key`]), not a variable's.
pub fn is_mode_key(key: &str) -> bool {
    key.starts_with(MODE_KEY)
}

/// How many layers of `doc` use each of `library`'s styles and variables, and set each of its
/// variable modes (under [`mode_key`], with the variables), the most used first (an instance, a
/// layer inside one or the library copies belongs to its component, which is what's counted; the
/// modes an instance sets itself are its own); `None` when it has none of them, so a file that
/// stops using them still reports that.
pub fn asset_usage(doc: &Document, library: &str) -> Option<AssetUsage> {
    let keys = |records: &[ImportedRecord]| -> BTreeMap<String, String> {
        records.iter().filter(|r| r.library == library).map(|r| (r.local.clone(), r.key.clone())).collect()
    };
    let (style_keys, variable_keys) = (keys(&doc.libraries.styles), keys(&doc.libraries.variables));
    let has_collections = doc.libraries.collections.iter().any(|r| r.library == library);
    if style_keys.is_empty() && variable_keys.is_empty() && !has_collections {
        return None;
    }
    let store = doc.library_store();
    let (mut styles, mut variables) = (BTreeMap::<String, u32>::new(), BTreeMap::<String, u32>::new());
    let own = doc.nodes().filter(|n| store.is_none_or(|st| doc.page_of(n.id) != Some(st)) && !crate::components::inside_instance(doc, n.id));
    for n in own {
        for (r, m) in crate::library::library_modes(doc, n).filter(|(r, _)| r.library == library) {
            *variables.entry(mode_key(&r.key, m)).or_default() += 1;
        }
        if matches!(n.kind, NodeKind::Instance { .. }) {
            continue;
        }
        let used = crate::library::style_links(n).filter_map(|s| style_keys.get(s)).collect::<BTreeSet<_>>();
        for k in used {
            *styles.entry(k.clone()).or_default() += 1;
        }
        let used = n.bound_variables().filter_map(|v| variable_keys.get(v)).collect::<BTreeSet<_>>();
        for k in used {
            *variables.entry(k.clone()).or_default() += 1;
        }
    }
    Some(AssetUsage { file: doc.name.clone(), styles: most_used(styles), variables: most_used(variables) })
}

/// How many times `doc` has inserted and detached `library`'s styles and variables, its totals;
/// `None` when it has done neither. Every count the document keeps is included (up to
/// [`figcraft_doc::MAX_DETACH_COUNTS`]); the wire message is capped at [`MAX_ASSET_USAGE`], so
/// [`asset_action_reports`] splits them into batches an older server still accepts.
pub fn asset_actions(doc: &Document, library: &str) -> Option<AssetActions> {
    let counts: Vec<_> = doc.libraries.asset_counts.iter().filter(|c| c.library == library).collect();
    let totals = |n: fn(&figcraft_doc::AssetCount) -> u32| counts.iter().filter(|c| n(c) > 0).map(|c| (c.key.clone(), n(c))).collect();
    (!counts.is_empty()).then(|| AssetActions { file: doc.name.clone(), inserted: totals(|c| c.inserted), detached: totals(|c| c.detached) })
}

/// Reports for the server, each with at most [`MAX_ASSET_USAGE`] inserted and detached counts.
pub fn asset_action_reports(doc: &Document, library: &str) -> Vec<AssetActions> {
    let Some(full) = asset_actions(doc, library) else { return Vec::new() };
    chunk_asset_actions(full)
}

fn chunk_asset_actions(actions: AssetActions) -> Vec<AssetActions> {
    let AssetActions { file, inserted, detached } = actions;
    if inserted.is_empty() && detached.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut i = 0;
    let mut d = 0;
    loop {
        let ins: Vec<_> = inserted.get(i..).unwrap_or(&[]).iter().take(MAX_ASSET_USAGE).cloned().collect();
        let det: Vec<_> = detached.get(d..).unwrap_or(&[]).iter().take(MAX_ASSET_USAGE).cloned().collect();
        if ins.is_empty() && det.is_empty() {
            break;
        }
        i += ins.len();
        d += det.len();
        out.push(AssetActions { file: file.clone(), inserted: ins, detached: det });
    }
    out
}

/// `counts`, the most used first, at most [`MAX_ASSET_USAGE`].
fn most_used(counts: BTreeMap<String, u32>) -> Vec<(String, u32)> {
    let mut list: Vec<(String, u32)> = counts.into_iter().collect();
    list.sort_by_key(|c| std::cmp::Reverse(c.1));
    list.truncate(MAX_ASSET_USAGE);
    list
}

/// How many instances of `library`'s components `doc` has detached, as its server keeps them;
/// `None` when it has detached none.
pub fn detached(doc: &Document, library: &str) -> Option<Detached> {
    report(doc, &doc.libraries.detached, library)
}

/// How many instances of `library`'s components `doc` has inserted (placed, pasted or
/// duplicated), reported like [`detached`]; `None` when it has inserted none.
pub fn inserted(doc: &Document, library: &str) -> Option<Detached> {
    report(doc, &doc.libraries.inserted, library)
}

/// `doc`'s totals in `counts` for `library`'s components, as a report; `None` when all are 0.
fn report(doc: &Document, counts: &[DetachCount], library: &str) -> Option<Detached> {
    let components: Vec<(NodeId, u32)> =
        counts.iter().filter(|d| d.library == library && d.count > 0).map(|d| (d.key, d.count)).take(MAX_USAGE).collect();
    (!components.is_empty()).then(|| Detached { file: doc.name.clone(), components })
}

/// A reply that doesn't answer the request.
fn unexpected(r: &LibraryReply) -> EngineError {
    EngineError::Other(format!("the server answered {r:?}"))
}

impl Session {
    /// The share link of the active document's live session when the document is a server file
    /// you may edit (where `library.publishToServer` publishes by default).
    pub fn server_link(&self) -> Option<String> {
        let uid = self.ds().ok()?.uid;
        let live = Some(self.live_of(uid)).filter(|l| l.syncing() && l.doc_uid == Some(uid))?;
        live.info.as_ref().filter(|i| i.role == crate::live::Role::Guest && i.access == crate::live::Access::Edit).map(|i| i.link.clone())
    }

    /// One request about the team library behind share link `link` (a refusal is an error), with
    /// the request answered when a command running in the background got its answer earlier
    /// ([`crate::background`]). Callers outside the background wait for the server (at most the
    /// connect timeout when it can't be reached).
    pub(crate) fn library_exchange(&mut self, link: &str, req: LibraryReq) -> Result<(LibraryReply, Option<LibraryReq>)> {
        let (reply, sent) = self.net(NetRequest::Library { link: link.to_string(), req })?;
        let sent = match sent {
            Some(NetRequest::Library { req, .. }) => Some(req),
            _ => None,
        };
        match reply {
            NetReply::Library(Ok(LibraryReply::Failed { reason }) | Err(reason)) => Err(EngineError::Other(reason)),
            NetReply::Library(Ok(r)) => Ok((r, sent)),
            _ => Err(EngineError::Other("the server answered something else".into())),
        }
    }

    /// [`library_exchange`](Self::library_exchange) without the request.
    pub(crate) fn library_request(&mut self, link: &str, req: LibraryReq) -> Result<LibraryReply> {
        self.library_exchange(link, req).map(|(r, _)| r)
    }

    /// The published library at `path`: a library file (read again when it changed), or a server
    /// library link (fetched once; then the background refresh keeps it current).
    pub fn load_library(&mut self, path: &str) -> Result<Arc<PublishedLibrary>> {
        self.fetch_library(path, false)
    }

    /// [`load_library`](Self::load_library); with `fresh`, a team library's server is asked for a
    /// newer version first (`library.updates`, `library.list`). Fetches report how the active
    /// document uses the library.
    pub fn fetch_library(&mut self, path: &str, fresh: bool) -> Result<Arc<PublishedLibrary>> {
        if crate::library_builtin::is_builtin_link(path) {
            return crate::library_builtin::load(path);
        }
        if !is_server_link(path) {
            // A library link is stored in the document, so opening someone else's file would
            // otherwise reach whatever path it names. Only a path on this computer is followed: a
            // network share would make opening a document contact that server, and on Windows
            // send the credentials of whoever opened it.
            if !craft_docpath::is_local(path) {
                return Err(EngineError::Other(format!("{path}: a library is opened only from this computer")));
            }
            return self.libraries.load(path);
        }
        let have = match self.libraries.cached(path) {
            Some(Ok(lib)) if !fresh => return Ok(lib.clone()),
            Some(Ok(lib)) => Some(lib.manifest.version),
            _ => None,
        };
        // Confined to automation roots, the server isn't asked (#1095). That is no offline
        // failure: the last version fetched doesn't stand in for an answer, so `library.updates`
        // and `library.list` say the check was refused instead of reporting no updates.
        if let Some(why) = crate::file_access::network_refused() {
            return Err(EngineError::Other(why));
        }
        let usage = self.doc().ok().map(|d| {
            let id = d.libraries.enabled.iter().find(|l| l.path == path).map(|l| l.id.clone()).unwrap_or_default();
            usage(d, &id)
        });
        let reply = match self.net(NetRequest::Library { link: path.to_string(), req: LibraryReq::Fetch { have, usage } }) {
            Ok((NetReply::Library(r), _)) => r,
            Ok(_) => Err("the server answered something else".into()),
            Err(EngineError::Waiting) => return Err(EngineError::Waiting),
            Err(e) => Err(e.to_string()),
        };
        self.take_library(path, reply).map_err(EngineError::Other)
    }

    /// Whether team library `link` is one you added or checked here ([`Prefs::team_libraries`](crate::Prefs)):
    /// only those are checked for updates by themselves.
    pub fn library_allowed(&self, link: &str) -> bool {
        self.prefs.team_libraries.contains(&link_key(link))
    }

    /// Remember team library `link` as one you use (the app saves the preferences at once).
    pub(crate) fn allow_library(&mut self, link: &str) {
        let key = link_key(link);
        let list = &mut self.prefs.team_libraries;
        if list.first() != Some(&key) {
            list.retain(|k| *k != key);
            list.insert(0, key);
            list.truncate(MAX_TEAM_LIBRARIES);
            self.live.unsaved = true;
        }
    }

    /// Ask the servers of the active document's team libraries for newer versions, in the
    /// background, reporting how the document uses each (the Assets panel calls it now and then).
    /// Only libraries you added or checked here are asked: opening a file that names another
    /// server contacts nothing until you check it (`library.check`, #1097).
    pub fn refresh_server_libraries(&mut self) {
        self.refresh_libraries(None);
    }

    /// [`Self::refresh_server_libraries`], asking only the libraries behind links `only` when given
    /// (a plugin's check asks no other library).
    pub(crate) fn refresh_libraries(&mut self, only: Option<&[String]>) {
        let Ok(doc) = self.doc() else { return };
        let jobs: Vec<(String, LibraryReq)> = doc
            .libraries
            .enabled
            .iter()
            .filter(|l| is_server_link(&l.path) && self.library_allowed(&l.path) && only.is_none_or(|o| o.contains(&l.path)))
            .flat_map(|l| {
                let have = match self.libraries.cached(&l.path) {
                    Some(Ok(lib)) => Some(lib.manifest.version),
                    _ => None,
                };
                // Then the detaches and insertions, when there are any (a server from before them
                // refuses the request, and nothing comes of it).
                let reports = [
                    detached(doc, &l.id).map(LibraryReq::ReportDetached),
                    inserted(doc, &l.id).map(LibraryReq::ReportInserted),
                    asset_usage(doc, &l.id).map(LibraryReq::ReportAssets),
                ];
                let asset_reports = asset_action_reports(doc, &l.id).into_iter().map(LibraryReq::ReportAssetActions);
                let fetch = LibraryReq::Fetch { have, usage: Some(usage(doc, &l.id)) };
                std::iter::once(fetch).chain(reports.into_iter().flatten()).chain(asset_reports).map(|req| (l.path.clone(), req))
            })
            .collect();
        // Confined to automation roots, nothing reaches a server (#1095).
        if jobs.is_empty() || crate::file_access::network_refused().is_some() {
            return;
        }
        if let Some(net) = self.live.link()
            && net.library_background(jobs.clone())
        {
            self.record_library_in_flight(&jobs);
        }
    }

    /// The server of live session `session` says the team library its document enables as
    /// `library` (its id) was published at `version`: when that is newer than the one fetched, it
    /// is fetched now in the background, as the Assets panel's next check would ("Library updates
    /// available" follows), instead of waiting for that check. Like the checks, only libraries you
    /// added or checked are asked (#1097). Servers from before the notice never send it: the checks
    /// still find their updates.
    pub(crate) fn library_published(&mut self, session: crate::live::SessionId, library: &str, version: u64) {
        let Some(uid) = self.live.get(session).and_then(|l| l.doc_uid) else { return };
        let Some(doc) = self.docs.iter().find(|d| d.uid == uid).map(|d| d.doc.clone()) else { return };
        let newer = |path: &str| match self.libraries.cached(path) {
            Some(Ok(lib)) => lib.manifest.version < version,
            _ => true,
        };
        let mut jobs: Vec<(String, LibraryReq)> = doc
            .libraries
            .enabled
            .iter()
            .filter(|l| l.id == library && is_server_link(&l.path) && self.library_allowed(&l.path) && newer(&l.path))
            .map(|l| {
                let have = match self.libraries.cached(&l.path) {
                    Some(Ok(lib)) => Some(lib.manifest.version),
                    _ => None,
                };
                (l.path.clone(), LibraryReq::Fetch { have, usage: Some(usage(&doc, &l.id)) })
            })
            .collect();
        if let Some(own) = self
            .live
            .get(session)
            .filter(|l| l.syncing())
            .and_then(|l| l.info.as_ref())
            .filter(|i| i.role == crate::live::Role::Guest && i.access == crate::live::Access::Edit)
            .map(|i| i.link.clone())
            .filter(|link| self.libraries.cached(link).is_some() && newer(link) && !jobs.iter().any(|(l, _)| l == link))
        {
            let have = match self.libraries.cached(&own) {
                Some(Ok(lib)) => Some(lib.manifest.version),
                _ => None,
            };
            jobs.push((own, LibraryReq::Fetch { have, usage: None }));
        }
        // Confined to automation roots, nothing reaches a server (#1095).
        if jobs.is_empty() || crate::file_access::network_refused().is_some() {
            return;
        }
        let waiting = &mut self.live.library_notices;
        waiting.retain(|(link, _)| !jobs.iter().any(|(l, _)| l == link));
        waiting.extend(jobs);
        self.library_notices_due();
    }

    /// Count dispatched non-report background requests per link so staleness tracks real replies.
    fn record_library_in_flight(&mut self, jobs: &[(String, LibraryReq)]) {
        for (link, req) in jobs {
            if !matches!(
                req,
                LibraryReq::ReportDetached(_) | LibraryReq::ReportInserted(_) | LibraryReq::ReportAssets(_) | LibraryReq::ReportAssetActions(_)
            ) {
                let count = self.live.library_in_flight.entry(link.clone()).or_default();
                *count = count.saturating_add(1);
            }
        }
    }

    /// Mark all currently dispatched background replies for `link` as stale so they are discarded
    /// when they arrive.
    pub(crate) fn invalidate_library_in_flight(&mut self, link: &str) {
        let count = self.live.library_in_flight.get(link).copied().unwrap_or(0);
        if count > 0 {
            self.live.library_stale.insert(link.to_string(), count);
        } else {
            self.live.library_stale.remove(link);
        }
    }

    /// Send the fetches notices asked for, unless an earlier check is still out (then they wait
    /// for the next call: [`live_poll`](Self::live_poll) makes one every frame).
    pub(crate) fn library_notices_due(&mut self) {
        if self.live.library_notices.is_empty() {
            return;
        }
        let jobs = self.live.library_notices.clone();
        let sent = match self.live.link() {
            Some(net) => {
                let ok = net.library_background(jobs.clone());
                if ok {
                    self.record_library_in_flight(&jobs);
                }
                ok
            }
            None => true,
        };
        if sent {
            self.live.library_notices.clear();
        }
    }

    /// A background library request was answered: a newer library replaces the one shown ("Library
    /// updates available" follows).
    pub(crate) fn library_answer(&mut self, link: &str, reply: std::result::Result<LibraryReply, String>) {
        if let Some(n) = self.live.library_in_flight.get_mut(link) {
            if *n > 1 {
                *n -= 1;
            } else {
                self.live.library_in_flight.remove(link);
            }
        }
        if let Some(stale) = self.live.library_stale.get_mut(link) {
            if *stale > 1 {
                *stale -= 1;
            } else {
                self.live.library_stale.remove(link);
            }
            return;
        }
        // Neither the link (it may carry a token) nor the error text (it may repeat the link) is logged.
        if self.take_library(link, reply).is_err() {
            log::info!("team library: background request failed");
        }
        let pending_in_flight = self.live.library_in_flight.get(link).copied().unwrap_or(0);
        let pending_stale = self.live.library_stale.get(link).copied().unwrap_or(0);
        let queued = self.live.library_notices.iter().any(|(l, _)| l == link);
        if pending_in_flight <= pending_stale && !queued {
            self.live.library_fetching.remove(link);
        }
    }

    /// A successful upload or a rejected stale selection supplies the latest publication.
    pub(crate) fn cache_server_publication(&mut self, link: &str, current: Option<PublishedLibrary>) {
        self.invalidate_library_in_flight(link);
        self.live.library_fetching.remove(link);
        self.live.library_notices.retain(|(l, _)| l != link);
        match current {
            Some(lib) => self.libraries.insert(link, Ok(Arc::new(lib))),
            None => self.libraries.insert_not_published(link),
        }
    }

    /// Current cached state of server file `link`'s own published library, starting a background
    /// fetch when not yet cached (or again when `retry` is `true`).
    pub fn server_publication(&mut self, link: &str, retry: bool) -> ServerPublication {
        if retry {
            self.libraries.remove(link);
            self.live.library_notices.retain(|(l, _)| l != link);
            self.invalidate_library_in_flight(link);
        } else {
            // Show usage can populate the shared cache independently of this refresh.
            if self.live.library_fetching.contains(link) {
                return ServerPublication::Loading;
            }
            if self.libraries.is_not_published(link) {
                return ServerPublication::Loaded(None);
            }
            match self.libraries.cached(link) {
                Some(Ok(lib)) => return ServerPublication::Loaded(Some(lib.clone())),
                Some(Err(err)) => return ServerPublication::Failed(err.to_string()),
                None => {}
            }
        }
        if let Some(why) = crate::file_access::network_refused() {
            self.live.library_fetching.remove(link);
            self.live.library_notices.retain(|(l, _)| l != link);
            self.invalidate_library_in_flight(link);
            self.libraries.insert(link, Err(why.clone()));
            return ServerPublication::Failed(why);
        }
        if !self.live.available() {
            let why = crate::live::NO_TEAM_LIBRARIES.to_string();
            self.live.library_fetching.remove(link);
            self.live.library_notices.retain(|(l, _)| l != link);
            self.invalidate_library_in_flight(link);
            self.libraries.insert(link, Err(why.clone()));
            return ServerPublication::Failed(why);
        }
        self.live.library_fetching.insert(link.to_string());
        let waiting = &mut self.live.library_notices;
        waiting.retain(|(l, _)| l != link);
        waiting.push((link.to_string(), LibraryReq::Fetch { have: None, usage: None }));
        self.library_notices_due();
        ServerPublication::Loading
    }

    /// Take the answer to a fetch of the team library behind `link` into the cache. While the
    /// server can't be reached (or refuses) the last library fetched stays in use.
    pub(crate) fn take_library(
        &mut self,
        link: &str,
        reply: std::result::Result<LibraryReply, String>,
    ) -> std::result::Result<Arc<PublishedLibrary>, String> {
        let kept = match self.libraries.cached(link) {
            Some(Ok(lib)) => Some(lib.clone()),
            _ => None,
        };
        let is_empty = matches!(&reply, Ok(LibraryReply::Empty));
        let result = match reply {
            Ok(LibraryReply::Library { archive, .. }) => read_archive(&archive).map(Arc::new),
            Ok(LibraryReply::Unchanged { .. }) => kept.clone().ok_or_else(|| NOT_FETCHED.to_string()),
            Ok(LibraryReply::Empty) => Err(NO_LIBRARY.into()),
            Ok(LibraryReply::Failed { reason }) | Err(reason) => Err(reason),
            Ok(other) => Err(unexpected(&other).to_string()),
        };
        match (result, kept) {
            // An independent refresh may have completed while this fetch was in flight.
            (Ok(reply), Some(lib)) if reply.manifest.id == lib.manifest.id && reply.manifest.version < lib.manifest.version => Ok(lib),
            // A usage inventory fetched during the form's refresh cannot stand in for
            // an empty or failed answer to the form's unconditional fetch.
            (Err(e), Some(lib)) if !self.live.library_fetching.contains(link) => {
                log::info!("team library {}: {e}; the last version fetched stays in use", shown_path(link));
                Ok(lib)
            }
            (Err(e), _) if is_empty => {
                self.libraries.insert_not_published(link);
                Err(e)
            }
            (result, _) => {
                self.libraries.insert(link, result.clone());
                result
            }
        }
    }
}

#[cfg(test)]
mod tests;
