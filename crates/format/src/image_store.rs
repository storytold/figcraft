//! On-demand image store backed by a seekable `.figcraft` ZIP archive with a bounded
//! encoded-byte LRU cache (#1313).
//!
//! Opening a large `.figcraft` file indexes its `images/<key>` entries without loading encoded
//! bytes into memory. Encoded bytes are read lazily when an image is drawn, exported, or edited,
//! verified against content hashes when `ImageData::claims_content_hash(key)` holds, and kept in
//! a bounded LRU cache so memory stays flat even on multi-gigabyte archives.
//!
//! During streaming pass-through save (`stream_to`), lazy members are copied chunk-by-chunk
//! straight from the source archive without polluting the LRU cache. When saving over the same
//! file, `replace_backing_file` holds the store mutex, drops the open file handle before rename
//! (required on Windows), and reopens the new archive before releasing the lock.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use figcraft_doc::{ImageData, ImageLoader};
use sha2::Digest;

use crate::MAX_MEMBER;

/// Default byte budget of the per-file encoded image LRU cache (256 MiB).
pub const DEFAULT_ENCODED_CACHE_BYTES: u64 = 256 * 1024 * 1024;

/// Maximum number of encoded image entries held simultaneously in one store's LRU cache.
const MAX_ENCODED_CACHE_ENTRIES: usize = 4096;

/// Chunk size used when streaming an image member directly to a writer.
const STREAM_CHUNK_BYTES: usize = 64 * 1024;

static NEXT_STORE_ID: AtomicU64 = AtomicU64::new(1);

/// Bounded LRU cache of encoded image bytes.
#[derive(Default)]
pub(crate) struct EncodedLru {
    entries: HashMap<String, (Arc<Vec<u8>>, u64)>,
    bytes: u64,
    max_bytes: u64,
    tick: u64,
}

impl EncodedLru {
    pub(crate) fn new(max_bytes: u64) -> Self {
        Self { entries: HashMap::new(), bytes: 0, max_bytes, tick: 0 }
    }

    pub(crate) fn get(&mut self, key: &str) -> Option<Arc<Vec<u8>>> {
        self.tick = self.tick.saturating_add(1);
        let tick = self.tick;
        self.entries.get_mut(key).map(|(data, used)| {
            *used = tick;
            Arc::clone(data)
        })
    }

    pub(crate) fn insert(&mut self, key: String, data: Arc<Vec<u8>>) {
        let size = data.len() as u64;
        self.remove(&key);
        if size > self.max_bytes {
            return;
        }
        while !self.entries.is_empty() && (self.bytes.saturating_add(size) > self.max_bytes || self.entries.len() >= MAX_ENCODED_CACHE_ENTRIES) {
            let Some(oldest) = self.entries.iter().min_by_key(|(_, (_, used))| *used).map(|(k, _)| k.clone()) else {
                break;
            };
            self.remove(&oldest);
        }
        self.tick = self.tick.saturating_add(1);
        self.entries.insert(key, (data, self.tick));
        self.bytes = self.bytes.saturating_add(size);
    }

    fn remove(&mut self, key: &str) {
        if let Some((data, _)) = self.entries.remove(key) {
            self.bytes = self.bytes.saturating_sub(data.len() as u64);
        }
    }

    fn retain_content_addressed(&mut self) {
        self.entries.retain(|k, _| ImageData::claims_content_hash(k));
        self.bytes = self.entries.values().map(|(d, _)| d.len() as u64).sum();
    }

    #[cfg(test)]
    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Maximum entries indexed from a native `.figcraft` seekable ZIP archive.
const MAX_SEEKABLE_ENTRIES: u64 = 65_536;

/// Maximum trailing central-directory metadata bytes indexed when opening a `.figcraft` archive.
const MAX_SEEKABLE_METADATA_BYTES: u64 = 64 * 1024 * 1024;

/// Limits used for long-lived seekable `.figcraft` archives (per-member reads still enforce `MAX_MEMBER`;
/// cumulative total is unbounded so repeated on-demand loads after LRU eviction never trip a session cap).
pub(crate) const SEEKABLE_ARCHIVE_LIMITS: craft_zip::SeekableLimits =
    craft_zip::SeekableLimits { max_entries: MAX_SEEKABLE_ENTRIES, max_metadata_bytes: MAX_SEEKABLE_METADATA_BYTES, max_total_bytes: u64::MAX };

struct StoreInner {
    archive: Option<craft_zip::SeekableArchive<File>>,
    lru: EncodedLru,
    verified: HashSet<String>,
    max_member: u64,
    #[cfg(test)]
    disk_reads: u64,
}

impl StoreInner {
    fn open_archive(path: &Path) -> std::io::Result<craft_zip::SeekableArchive<File>> {
        let file = File::open(path)?;
        craft_zip::SeekableArchive::open(file, SEEKABLE_ARCHIVE_LIMITS)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))
    }

    fn ensure_archive(&mut self, path: &Path) -> std::io::Result<&mut craft_zip::SeekableArchive<File>> {
        if self.archive.is_none() {
            self.archive = Some(Self::open_archive(path)?);
        }
        self.archive.as_mut().ok_or_else(|| std::io::Error::other("image archive unavailable"))
    }

    fn find_member_name(archive: &craft_zip::SeekableArchive<File>, key: &str) -> Option<String> {
        let primary = format!("images/{key}");
        if archive.contains(&primary) {
            return Some(primary);
        }
        let fallback = format!("library/images/{key}");
        archive.contains(&fallback).then_some(fallback)
    }

    fn read_member_bounded(&mut self, path: &Path, key: &str) -> std::io::Result<Option<Vec<u8>>> {
        if !ImageData::is_valid_key(key) {
            return Ok(None);
        }
        let max_member = self.max_member;
        let archive = self.ensure_archive(path)?;
        let Some(name) = Self::find_member_name(archive, key) else {
            return Ok(None);
        };
        let Some(mut reader) =
            archive.open_entry(&name, max_member).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?
        else {
            return Ok(None);
        };
        let mut bytes = Vec::with_capacity(usize::try_from(reader.declared_size().min(16 * 1024 * 1024)).unwrap_or(0));
        reader.read_to_end(&mut bytes)?;
        drop(reader);
        if bytes.len() as u64 > max_member {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("image {key} exceeds member limit")));
        }
        if ImageData::claims_content_hash(key) && crate::image_hash(&bytes) != key {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("image {key} failed content-hash check")));
        }
        #[cfg(test)]
        {
            self.disk_reads = self.disk_reads.saturating_add(1);
        }
        Ok(Some(bytes))
    }

    fn stream_member_bounded(&mut self, path: &Path, key: &str, out: &mut dyn Write) -> std::io::Result<bool> {
        if !ImageData::is_valid_key(key) {
            return Ok(false);
        }
        if let Some(cached) = self.lru.get(key) {
            out.write_all(&cached)?;
            return Ok(true);
        }
        let max_member = self.max_member;
        let verify_hash = ImageData::claims_content_hash(key);
        let mut hasher = verify_hash.then(sha2::Sha256::new);
        {
            let archive = self.ensure_archive(path)?;
            let Some(name) = Self::find_member_name(archive, key) else {
                return Ok(false);
            };
            let Some(mut reader) =
                archive.open_entry(&name, max_member).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?
            else {
                return Ok(false);
            };
            let mut total: u64 = 0;
            let mut buf = [0u8; STREAM_CHUNK_BYTES];
            loop {
                let n = reader.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                total = total.saturating_add(n as u64);
                if total > max_member {
                    return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("image {key} exceeds member limit")));
                }
                if let Some(h) = hasher.as_mut() {
                    h.update(&buf[..n]);
                }
                out.write_all(&buf[..n])?;
            }
        }
        if let Some(h) = hasher {
            let digest: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
            if digest != key {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, format!("image {key} failed content-hash check")));
            }
        }
        #[cfg(test)]
        {
            self.disk_reads = self.disk_reads.saturating_add(1);
        }
        Ok(true)
    }
}

/// Check for a replacement while waiting on readers, without running a caller's
/// callback under the image lock. The engine already checked the full file stamp.
#[derive(PartialEq, Eq)]
pub(super) struct ArchiveStamp {
    len: u64,
    modified: Option<std::time::SystemTime>,
    #[cfg(unix)]
    identity: (u64, u64),
    #[cfg(not(unix))]
    created: Option<std::time::SystemTime>,
}

impl ArchiveStamp {
    pub(super) fn read(path: &Path) -> std::io::Result<Option<Self>> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt as _;

        let metadata = match std::fs::metadata(path) {
            Ok(metadata) => metadata,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        Ok(Some(Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            identity: (metadata.dev(), metadata.ino()),
            #[cfg(not(unix))]
            created: metadata.created().ok(),
        }))
    }

    pub(super) fn check(path: &Path, before: Option<Self>) -> std::io::Result<()> {
        if Self::read(path)? != before {
            return Err(std::io::Error::other("the file changed on disk while waiting for its images. Check the file before saving again."));
        }
        Ok(())
    }
}

/// Seekable `.figcraft` archive store for on-demand image loading and streaming save pass-through.
pub struct ZipImageStore {
    id: u64,
    path: PathBuf,
    inner: Mutex<StoreInner>,
}

impl std::fmt::Debug for ZipImageStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ZipImageStore").field("id", &self.id).field("path", &self.path).finish()
    }
}

impl ZipImageStore {
    /// Wrap an already-opened seekable `.figcraft` ZIP archive with a bounded encoded LRU cache.
    pub fn new(path: PathBuf, archive: craft_zip::SeekableArchive<File>, cache_bytes: u64) -> Arc<Self> {
        Arc::new(Self {
            id: NEXT_STORE_ID.fetch_add(1, Ordering::Relaxed),
            path,
            inner: Mutex::new(StoreInner {
                archive: Some(archive),
                lru: EncodedLru::new(cache_bytes),
                verified: HashSet::new(),
                max_member: MAX_MEMBER,
                #[cfg(test)]
                disk_reads: 0,
            }),
        })
    }

    #[cfg(test)]
    pub(crate) fn cached_bytes(&self) -> u64 {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).lru.bytes()
    }

    #[cfg(test)]
    pub(crate) fn cached_entries(&self) -> usize {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).lru.len()
    }

    #[cfg(test)]
    pub(crate) fn disk_reads(&self) -> u64 {
        self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).disk_reads
    }
}

impl ImageLoader for ZipImageStore {
    fn store_id(&self) -> u64 {
        self.id
    }

    fn load(&self, key: &str) -> Option<Arc<Vec<u8>>> {
        let mut inner = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(hit) = inner.lru.get(key) {
            return Some(hit);
        }
        let bytes = inner.read_member_bounded(&self.path, key).ok()??;
        let arc = Arc::new(bytes);
        inner.verified.insert(key.to_string());
        inner.lru.insert(key.to_string(), Arc::clone(&arc));
        Some(arc)
    }

    fn available(&self, key: &str) -> bool {
        let verified = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).verified.contains(key);
        verified || self.load(key).is_some()
    }

    fn stream_to(&self, key: &str, out: &mut dyn Write) -> std::io::Result<bool> {
        let mut inner = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.stream_member_bounded(&self.path, key, out)
    }

    fn source_path(&self) -> Option<&Path> {
        Some(&self.path)
    }

    fn replace_backing_file(&self, staging: &Path, dest: &Path) -> std::io::Result<()> {
        let before = ArchiveStamp::read(dest)?;
        let mut inner = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        ArchiveStamp::check(dest, before)?;
        inner.verified.clear();
        // On Windows an open read handle blocks replacing `dest`, so release it before rename.
        // On Unix keep the original open inode handle intact until `rename` succeeds so a failed
        // overwrite (even after external deletion/replacement of `self.path`) still allows Save As.
        #[cfg(windows)]
        {
            inner.archive = None;
        }
        match std::fs::rename(staging, dest) {
            Ok(()) => {
                inner.lru.retain_content_addressed();
                inner.archive = StoreInner::open_archive(dest).ok();
                Ok(())
            }
            Err(e) => {
                let _ = std::fs::remove_file(staging);
                #[cfg(windows)]
                {
                    inner.archive = StoreInner::open_archive(&self.path).ok();
                }
                Err(e)
            }
        }
    }

    fn release_backing_handle(&self) {
        let mut inner = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.verified.clear();
        inner.archive = None;
    }

    fn reopen_backing_file(&self, path: &Path) {
        let mut inner = self.inner.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.verified.clear();
        inner.archive = StoreInner::open_archive(path).ok();
    }
}

#[test]
fn disk_conflict_save_callback_can_read_the_image_being_replaced() {
    let path = std::env::temp_dir().join(format!("figcraft-save-read-image-{}.figcraft", std::process::id()));
    let mut doc = figcraft_doc::Document::new("Image");
    let bytes = Arc::new(vec![1, 2, 3]);
    let key = crate::image_hash(&bytes);
    doc.images.insert(key.clone(), ImageData::new(bytes.clone(), 1, 1));
    crate::save_file(&doc, &path, None).unwrap();

    let store = ZipImageStore::new(path.clone(), StoreInner::open_archive(&path).unwrap(), 0);
    let image = ImageData::lazy(key.clone(), bytes.len() as u64, 1, 1, store.clone());
    doc.images.insert(key, image.clone());
    let mut read = None;
    let result = crate::save_file_with_history(&doc, &path, None, &[], &[], &[], || {
        // Fail without waiting if the callback would have to lock its own store twice.
        if store.inner.try_lock().is_err() {
            return Err(crate::FormatError::Io("the save callback holds the image store lock".into()));
        }
        read = image.bytes();
        Ok(())
    });
    drop((doc, image, store));
    let _ = std::fs::remove_file(path);
    result.unwrap();
    assert_eq!(read, Some(bytes));
}
