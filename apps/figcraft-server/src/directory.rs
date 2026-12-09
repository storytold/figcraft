//! The plugin directory: plugin bundles (`figcraft_plugin::bundle`) published to the server with
//! its key, listed, searched and fetched by anyone who can reach it, and unpublished with the key
//! (there are no accounts: whoever has the key is the publisher, and the operator moderates).
//!
//! ```text
//! <data>/plugins/index.json      every version kept: manifest fields, size, SHA-256, when
//! <data>/plugins/<sha256>.bin    a bundle, named by the SHA-256 of its bytes
//! <data>/plugins/counted.bin     who counted as an install today, as salted hashes
//! ```
//!
//! A bundle is checked in full before it is kept (it decodes within the size cap, its manifest
//! parses and asks for a plugin API this build runs, its version is newer than the one kept, its
//! module compiles and imports only what the sandbox provides, its asset names are plain) and is
//! never run here. Bundles are named by their hash, so no name a publisher picks reaches the file
//! system, and a fetch reads the file back and checks its hash before sending it. Caps: bundle
//! size, versions kept and bytes kept; fetches share a budget of bytes per second, so a crowd of
//! downloads can't queue more than a bounded amount of data.
//!
//! Installs are counted per plugin, all its versions together: a bundle written out in full to an
//! address counts once, and again from that address only the next day (UTC), so refreshing or
//! reinstalling doesn't inflate it, a restart included. Every version's entry in `index.json`
//! holds its plugin's count (an index from before the counts reads as none yet). Who counted today
//! is kept in `counted.bin`, at most [`MAX_COUNTED`] of them: no address, only the first 16 bytes
//! of SHA-256 over a salt drawn each day, the address ([`ip_key`]) and the plugin id; the day
//! after, it starts over with a new salt.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::Write as _;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::Instant;

use figcraft_collab::message::{PluginEntry, PluginReply, PluginReq};
use figcraft_collab_net::hub::ip_key;
use figcraft_collab_net::net::Bucket;
use figcraft_plugin::bundle::{Bundle, compare_versions, parse_version, sha256_hex};
use figcraft_plugin::manifest::Access;

use crate::disk;
use crate::store::now;

pub const PLUGINS: &str = "plugins";
pub const INDEX: &str = "index.json";
pub const COUNTED: &str = "counted.bin";
/// `counted.bin` starts with these, the day (u64, little-endian) and the day's salt; a 16-byte key
/// follows for each address and plugin counted that day.
const COUNTED_MAGIC: &[u8; 8] = b"FCINST01";
const COUNTED_HEADER: usize = 8 + 8 + 16;
/// Largest `index.json` read, longest search, and most bytes of entries one listing carries.
const MAX_INDEX_FILE: u64 = 64 << 20;
const MAX_QUERY: usize = 200;
const MAX_LISTING: usize = 32 << 20;
/// What fetches may send, in MiB per second on average (each costs at least one).
const SERVE_MIB_PER_SEC: f64 = 32.0;
/// …and at once: eight times what one block of addresses may download at once, so no block can
/// take it all (see `abuse`).
const SERVE_BURST_MIB: f64 = 512.0;
const MIB: f64 = (1 << 20) as f64;
/// Most address and plugin pairs counted in one day: past it, downloads that day count no more
/// installs, so a flood of addresses costs bounded memory and can't inflate the counts further.
pub const MAX_COUNTED: usize = 100_000;
/// Seconds in a day, for the day (since 1970, UTC) [`Directory::count_install`] counts in.
pub const DAY: u64 = 86_400;

/// What the directory enforces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirectoryConfig {
    /// Most versions kept (all plugins together); 0 turns the directory off.
    pub max_plugins: usize,
    /// Largest bundle.
    pub max_plugin_bytes: u64,
    /// Most bytes of bundles kept.
    pub max_total_bytes: u64,
}

/// The plugins a server keeps.
pub struct Directory {
    dir: PathBuf,
    cfg: DirectoryConfig,
    entries: Vec<PluginEntry>,
    served: Bucket,
    /// `index.json` couldn't be read: nothing is written over it until the operator fixes it.
    broken: bool,
    /// Who counted as an install of which plugin on day `counted_day` ([`Directory::key`]), as
    /// `counted.bin` keeps them.
    counted: HashSet<[u8; 16]>,
    counted_day: u64,
    salt: [u8; 16],
}

/// The day, salt and keys `counted.bin` at `path` holds (none when it is missing or damaged; a
/// key cut short by a crash is left out).
fn read_counted(path: &Path) -> Option<(u64, [u8; 16], HashSet<[u8; 16]>)> {
    let bytes = disk::read_capped(path, (COUNTED_HEADER + 16 * MAX_COUNTED) as u64).ok()?;
    let (head, keys) = bytes.split_at_checked(COUNTED_HEADER)?;
    if &head[..8] != COUNTED_MAGIC {
        return None;
    }
    let day = u64::from_le_bytes(head[8..16].try_into().ok()?);
    let salt: [u8; 16] = head[16..].try_into().ok()?;
    Some((day, salt, keys.chunks_exact(16).filter_map(|k| k.try_into().ok()).collect()))
}

/// A plugin id as manifests have them (letters, digits, `.`, `-`, `_`; 1–128).
fn valid_id(s: &str) -> bool {
    (1..=128).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

fn valid_sha(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Newest first.
fn by_version(a: &PluginEntry, b: &PluginEntry) -> Ordering {
    compare_versions(&b.version, &a.version).unwrap_or(Ordering::Equal)
}

impl Directory {
    /// The directory under `root` (made when the first plugin is published). Entries whose bundle
    /// is missing or the wrong size are left out and reported, never deleted.
    pub fn open(root: &Path, cfg: DirectoryConfig) -> (Directory, Vec<String>) {
        let dir = root.join(PLUGINS);
        let burst = (2 * cfg.max_plugin_bytes) as f64 / MIB;
        let mut d = Directory {
            dir,
            cfg,
            entries: Vec::new(),
            served: Bucket::new(SERVE_MIB_PER_SEC, burst.max(SERVE_BURST_MIB)),
            broken: false,
            counted: HashSet::new(),
            counted_day: 0,
            salt: [0; 16],
        };
        if let Some((day, salt, keys)) = read_counted(&d.dir.join(COUNTED)) {
            (d.counted_day, d.salt, d.counted) = (day, salt, keys);
        }
        let mut problems = Vec::new();
        let index = d.dir.join(INDEX);
        let _ = fs::remove_file(disk::temp_of(&index));
        let _ = fs::remove_file(disk::temp_of(&d.dir.join(COUNTED)));
        if !index.exists() {
            return (d, problems);
        }
        let all: Vec<PluginEntry> =
            match disk::read_capped(&index, MAX_INDEX_FILE).and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string())) {
                Ok(all) => all,
                Err(e) => {
                    problems.push(format!("plugin directory: {INDEX} can't be read ({e}); no plugins are listed or published until it is fixed"));
                    d.broken = true;
                    return (d, problems);
                }
            };
        for e in all {
            let size = fs::metadata(d.file(&e.sha256)).map(|m| m.len()).ok();
            if !valid_id(&e.id) || parse_version(&e.version).is_none() || !valid_sha(&e.sha256) || size != Some(e.bytes) {
                problems.push(format!(
                    "plugin directory: skipped {} {}: its bundle is missing or damaged",
                    e.id.escape_debug(),
                    e.version.escape_debug()
                ));
                continue;
            }
            d.entries.push(e);
        }
        // Every version carries its plugin's count (none yet in an index from before the counts).
        let ids: Vec<String> = d.entries.iter().map(|e| e.id.clone()).collect();
        for id in ids {
            let n = d.installs(&id);
            d.entries.iter_mut().filter(|e| e.id == id).for_each(|e| e.installs = Some(n));
        }
        (d, problems)
    }

    /// How many times plugin `id` was installed (0 when it's unknown).
    pub fn installs(&self, id: &str) -> u64 {
        self.entries.iter().filter(|e| e.id == id).filter_map(|e| e.installs).max().unwrap_or(0)
    }

    /// Who downloaded plugin `id` today, as `counted.bin` keeps it: the first 16 bytes of SHA-256
    /// over the day's salt, the address's [`ip_key`] and the id.
    fn key(&self, who: IpAddr, id: &str) -> [u8; 16] {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(self.salt);
        h.update(ip_key(who).to_string().as_bytes());
        h.update([0]);
        h.update(id.as_bytes());
        let mut key = [0; 16];
        key.copy_from_slice(&h.finalize()[..16]);
        key
    }

    /// Whether a download of plugin `id` by `who` on `day` would count as an install.
    fn counts(&self, who: IpAddr, id: &str, day: u64) -> bool {
        day != self.counted_day || (self.counted.len() < MAX_COUNTED && !self.counted.contains(&self.key(who, id)))
    }

    /// What plugin `id`'s count will be once `who` has downloaded it on `day` (see
    /// [`count_install`](Self::count_install)), or `None` when the directory has no such plugin.
    pub fn installs_after(&self, who: IpAddr, id: &str, day: u64) -> Option<u64> {
        let n = self.entries.iter().any(|e| e.id == id).then(|| self.installs(id))?;
        Some(if self.counts(who, id, day) { n + 1 } else { n })
    }

    /// Start counting day `day`: a new salt, and nobody counted yet (on disk too).
    fn new_day(&mut self, day: u64) -> Result<(), String> {
        let (a, b) = (figcraft_collab_net::token::random()?, figcraft_collab_net::token::random()?);
        let mut salt = [0; 16];
        salt[..8].copy_from_slice(&a.to_le_bytes());
        salt[8..].copy_from_slice(&b.to_le_bytes());
        let mut head = COUNTED_MAGIC.to_vec();
        head.extend_from_slice(&day.to_le_bytes());
        head.extend_from_slice(&salt);
        fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        disk::write_atomic_private(&self.dir.join(COUNTED), &head).map_err(|e| e.to_string())?;
        (self.counted_day, self.salt) = (day, salt);
        self.counted.clear();
        Ok(())
    }

    /// Count a completed download of plugin `id`'s bundle by `who` on `day` (days since 1970,
    /// UTC) as an install, unless that address (its [`ip_key`]) already counted for it that day,
    /// before a restart too; the plugin's count after it, or `None` when the directory has no
    /// such plugin. A count that can't be written to disk stays in memory and is written with the
    /// next change; who counted is kept first, so a failure never counts anyone twice.
    pub fn count_install(&mut self, who: IpAddr, id: &str, day: u64) -> Option<u64> {
        if !self.entries.iter().any(|e| e.id == id) {
            return None;
        }
        let n = self.installs(id);
        if !self.counts(who, id, day) {
            return Some(n);
        }
        if day != self.counted_day
            && let Err(e) = self.new_day(day)
        {
            log::warn!("plugin directory: couldn't start counting installs for the day: {e}");
            return Some(n);
        }
        let key = self.key(who, id);
        let kept = fs::OpenOptions::new().append(true).open(self.dir.join(COUNTED)).and_then(|mut f| f.write_all(&key));
        if let Err(e) = kept {
            log::warn!("plugin directory: couldn't keep who counted as an install of {id}: {e}");
            return Some(n);
        }
        self.counted.insert(key);
        self.entries.iter_mut().filter(|e| e.id == id).for_each(|e| e.installs = Some(n + 1));
        if let Err(e) = self.save() {
            log::warn!("plugin directory: couldn't keep the install count of {id}: {e}");
        }
        Some(n + 1)
    }

    fn file(&self, sha: &str) -> PathBuf {
        self.dir.join(format!("{sha}.bin"))
    }

    /// Every version kept.
    pub fn entries(&self) -> &[PluginEntry] {
        &self.entries
    }

    /// Bytes of bundles kept (a bundle published under two versions counts once).
    fn total_bytes(&self) -> u64 {
        let files: BTreeMap<&str, u64> = self.entries.iter().map(|e| (e.sha256.as_str(), e.bytes)).collect();
        files.values().sum()
    }

    /// Answer one request; `publisher`: the connection has the server's key.
    pub fn handle(&mut self, publisher: bool, req: PluginReq) -> PluginReply {
        let failed = |reason: String| PluginReply::Failed { reason };
        if self.cfg.max_plugins == 0 {
            return failed("this server's plugin directory is turned off".into());
        }
        let needs_key = || failed("publishing and unpublishing plugins needs the server's key (ws://host:port/?key=…)".into());
        match req {
            PluginReq::List { query } => PluginReply::List(self.list(&query)),
            PluginReq::Fetch { id, version } => match self.fetch(&id, version.as_deref()) {
                Ok((entry, bundle)) => PluginReply::Bundle { entry, bundle },
                Err(e) => failed(e),
            },
            PluginReq::Publish { .. } | PluginReq::PublishWithHosts { .. } | PluginReq::Unpublish { .. } if !publisher => needs_key(),
            PluginReq::Publish { bundle } | PluginReq::PublishWithHosts { bundle } => {
                self.publish(&bundle).map_or_else(failed, PluginReply::Published)
            }
            PluginReq::Unpublish { id, version } => self.unpublish(&id, version.as_deref()).map_or_else(failed, PluginReply::Removed),
            // The hub counts it against the bundle it sent (`Backend::plugin_sent`).
            PluginReq::Received { .. } => PluginReply::Noted { installs: None },
        }
    }

    /// The latest version of each plugin matching `query` (any case, in its id, name, description
    /// or author), by name, with the versions kept.
    pub fn list(&self, query: &str) -> Vec<PluginEntry> {
        let q: String = query.trim().chars().take(MAX_QUERY).collect::<String>().to_lowercase();
        let mut by_id: BTreeMap<&str, Vec<&PluginEntry>> = BTreeMap::new();
        for e in &self.entries {
            by_id.entry(e.id.as_str()).or_default().push(e);
        }
        let mut out: Vec<PluginEntry> = by_id
            .into_values()
            .filter_map(|mut versions| {
                versions.sort_by(|a, b| by_version(a, b));
                let mut latest = (*versions.first()?).clone();
                latest.versions = versions.iter().map(|v| v.version.clone()).collect();
                Some(latest)
            })
            .filter(|e| q.is_empty() || [&e.id, &e.name, &e.description, &e.author].iter().any(|f| f.to_lowercase().contains(&q)))
            .collect();
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
        // A listing stays well within a message.
        let mut size = 0;
        out.retain(|e| {
            size += 256 + e.name.len() + e.description.len() + e.author.len() + e.commands.iter().chain(&e.hosts).map(|c| c.len() + 8).sum::<usize>();
            size <= MAX_LISTING
        });
        out
    }

    /// The size of version `version` (or the latest) of plugin `id`'s bundle, without reading it.
    pub fn size_of(&self, id: &str, version: Option<&str>) -> Option<u64> {
        self.entries
            .iter()
            .filter(|e| e.id == id && version.is_none_or(|v| compare_versions(&e.version, v) == Some(Ordering::Equal)))
            .min_by(|a, b| by_version(a, b))
            .map(|e| e.bytes)
    }

    /// Version `version` (or the latest) of plugin `id`, and its bundle, read back and checked
    /// against its hash.
    pub fn fetch(&mut self, id: &str, version: Option<&str>) -> Result<(PluginEntry, Vec<u8>), String> {
        let entry = self
            .entries
            .iter()
            .filter(|e| e.id == id && version.is_none_or(|v| compare_versions(&e.version, v) == Some(Ordering::Equal)))
            .min_by(|a, b| by_version(a, b))
            .cloned()
            .ok_or_else(|| match version {
                Some(v) => format!("the directory has no version {} of that plugin", v.chars().take(32).collect::<String>()),
                None => "the directory has no such plugin (it may have been unpublished)".to_string(),
            })?;
        if !self.served.take_n(Instant::now(), 1.0 + entry.bytes as f64 / MIB) {
            return Err("the server is busy sending plugins: try again in a moment".into());
        }
        let bytes = disk::read_capped(&self.file(&entry.sha256), self.cfg.max_plugin_bytes.max(entry.bytes))?;
        if sha256_hex(&bytes) != entry.sha256 {
            log::error!("plugin directory: the bundle of {} {} is damaged on disk; not sending it", entry.id, entry.version);
            return Err("that plugin's bundle is damaged on the server; tell the server's owner".into());
        }
        Ok((entry, bytes))
    }

    /// Keep a bundle as a new version of its plugin, after checking all of it.
    // shortcut: the bundle is checked (its module compiled) on the hub thread, like team libraries;
    // move it to a worker if large plugins make other sessions wait noticeably.
    pub fn publish(&mut self, bytes: &[u8]) -> Result<PluginEntry, String> {
        let max = self.cfg.max_plugin_bytes;
        if bytes.len() as u64 > max {
            return Err(format!("the plugin is {} KiB; this server keeps plugins up to {} KiB", bytes.len() >> 10, max >> 10));
        }
        let bundle = Bundle::decode(bytes, usize::try_from(max).unwrap_or(usize::MAX))?;
        let m = bundle.check()?;
        // An entry can't show the team libraries a plugin may enable, so the app couldn't ask
        // before installing one: such plugins are imported from their manifest instead.
        if !m.permissions.team_libraries.is_empty() {
            return Err("it asks for team libraries, which a plugin directory can't show yet: import it from its manifest instead".into());
        }
        if let Some(latest) = self.entries.iter().filter(|e| e.id == m.id).min_by(|a, b| by_version(a, b))
            && compare_versions(&m.version, &latest.version) != Some(Ordering::Greater)
        {
            return Err(format!("version {} of {} is on the server already: publish a newer version", latest.version, m.id));
        }
        if self.entries.len() >= self.cfg.max_plugins {
            return Err(format!("the directory keeps at most {} plugin versions: unpublish some first", self.cfg.max_plugins));
        }
        let sha = sha256_hex(bytes);
        let known = self.entries.iter().any(|e| e.sha256 == sha);
        if !known && self.total_bytes() + bytes.len() as u64 > self.cfg.max_total_bytes {
            return Err(format!("the directory is full ({} MiB): unpublish some plugins first", self.cfg.max_total_bytes >> 20));
        }
        let entry = PluginEntry {
            id: m.id.clone(),
            name: m.name.clone(),
            version: m.version.clone(),
            description: m.description.clone(),
            author: m.author.clone(),
            api: m.api,
            access: match m.permissions.access {
                Access::Read => "read".into(),
                Access::Write => "write".into(),
            },
            commands: m.permissions.commands.clone(),
            widget: m.widget,
            bytes: bytes.len() as u64,
            sha256: sha.clone(),
            published: now(),
            versions: Vec::new(),
            hosts: m.permissions.network.as_ref().map(|n| n.allowed_domains.clone()).unwrap_or_default(),
            // A new version carries on its plugin's count.
            installs: Some(self.installs(&m.id)),
        };
        fs::create_dir_all(&self.dir).map_err(|e| format!("couldn't keep the plugin: {e}"))?;
        let file = self.file(&sha);
        if !known {
            disk::write_atomic(&file, bytes).map_err(|e| format!("couldn't keep the plugin: {e}"))?;
        }
        self.entries.push(entry.clone());
        if let Err(e) = self.save() {
            self.entries.pop();
            return Err(format!("couldn't keep the plugin: {e}"));
        }
        log::info!("plugin directory: published {} {} ({} bytes)", entry.id, entry.version, entry.bytes);
        Ok(entry)
    }

    /// Remove version `version` (or every version) of plugin `id`; the versions removed.
    pub fn unpublish(&mut self, id: &str, version: Option<&str>) -> Result<Vec<String>, String> {
        let gone = |e: &PluginEntry| e.id == id && version.is_none_or(|v| compare_versions(&e.version, v) == Some(Ordering::Equal));
        let (removed, kept): (Vec<PluginEntry>, Vec<PluginEntry>) = self.entries.iter().cloned().partition(gone);
        if removed.is_empty() {
            return Err("the directory has no such plugin or version".into());
        }
        let before = std::mem::replace(&mut self.entries, kept);
        if let Err(e) = self.save() {
            self.entries = before;
            return Err(format!("couldn't unpublish: {e}"));
        }
        for r in &removed {
            if !self.entries.iter().any(|e| e.sha256 == r.sha256)
                && let Err(e) = fs::remove_file(self.file(&r.sha256))
            {
                log::warn!("plugin directory: couldn't delete the bundle of {} {}: {e}", r.id, r.version);
            }
        }
        let versions: Vec<String> = removed.into_iter().map(|e| e.version).collect();
        log::info!("plugin directory: unpublished {id} {}", versions.join(", "));
        Ok(versions)
    }

    fn save(&self) -> Result<(), String> {
        if self.broken {
            return Err(format!("the directory's {INDEX} is damaged; tell the server's owner"));
        }
        let text = serde_json::to_vec_pretty(&self.entries).map_err(|e| e.to_string())?;
        disk::write_atomic(&self.dir.join(INDEX), &text).map_err(|e| e.to_string())
    }
}
