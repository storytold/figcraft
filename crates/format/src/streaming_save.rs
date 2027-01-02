//! Streaming atomic `.figcraft` file writer with pass-through lazy image copying (#1313).
//!
//! Writes the archive straight to a uniquely named sibling staging file through a buffered
//! `craft_zip::Writer<BufWriter<File>>`, streaming each lazy image member chunk-by-chunk from its
//! backing store instead of holding the full archive or all images in memory. On completion, the
//! staging file is closed and atomically renamed into place (releasing any matching backing
//! store's read handle across the rename so in-place saves succeed on Windows too).

#![cfg(not(target_arch = "wasm32"))]

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use figcraft_doc::{Document, ImageData, ImageLoader};

use crate::{Branch, DocumentLimit, FormatError, Version, document_limit, io_err, read_back, version_store};

static STREAM_STAGING: AtomicU64 = AtomicU64::new(0);

/// The image written under each key for `(doc, versions, branches, published)`: the first one
/// in the order [`save_file_with_history`] writes them.
pub fn collect_live_images(doc: &Document, versions: &[Version], branches: &[Branch]) -> BTreeMap<String, ImageData> {
    let mut keys = BTreeMap::new();
    let branch_images = branches.iter().flat_map(|b| [&b.base.images, &b.head.images].into_iter().chain(b.versions.iter().map(Version::images)));
    for (hash, img) in std::iter::once(&doc.images).chain(versions.iter().map(Version::images)).chain(branch_images).flatten() {
        keys.entry(hash.clone()).or_insert_with(|| img.clone());
    }
    if let Some(lib) = &doc.published {
        for (hash, img) in &lib.doc.images {
            if ImageData::is_valid_key(hash) {
                keys.entry(hash.clone()).or_insert_with(|| img.clone());
            }
        }
    }
    keys
}

/// Find any distinct lazy image loaders referenced by `(doc, versions, branches)` plus `extra`
/// whose backing file is the same file as `dest`.
fn matching_backing_stores(
    dest: &Path,
    doc: &Document,
    versions: &[Version],
    branches: &[Branch],
    extra: &[Arc<dyn ImageLoader>],
) -> Vec<Arc<dyn ImageLoader>> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut consider = |loader: &Arc<dyn ImageLoader>| {
        if !seen.insert(loader.store_id()) {
            return;
        }
        if let Some(src) = loader.source_path()
            && is_same_dest(src, dest)
        {
            out.push(Arc::clone(loader));
        }
    };
    let branch_images = branches.iter().flat_map(|b| [&b.base.images, &b.head.images].into_iter().chain(b.versions.iter().map(Version::images)));
    for (_, img) in std::iter::once(&doc.images).chain(versions.iter().map(Version::images)).chain(branch_images).flatten() {
        if let Some(loader) = img.loader() {
            consider(loader);
        }
    }
    if let Some(lib) = &doc.published {
        for img in lib.doc.images.values() {
            if let Some(loader) = img.loader() {
                consider(loader);
            }
        }
    }
    for loader in extra {
        consider(loader);
    }
    out
}

fn is_same_dest(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => false,
    }
}

/// Create an exclusive uniquely named sibling staging file in the same directory as `path`
/// using a short independent name so long destination filenames never exceed `NAME_MAX`.
fn create_staging(path: &Path) -> std::io::Result<(PathBuf, File)> {
    let dir = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    for _ in 0..8 {
        let name = format!(".figcraft-tmp-{}-{}", std::process::id(), STREAM_STAGING.fetch_add(1, Ordering::Relaxed));
        let tmp = dir.join(name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(file) => {
                if let Ok(old) = std::fs::metadata(path) {
                    let _ = file.set_permissions(old.permissions());
                }
                return Ok((tmp, file));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free staging name next to the file"))
}

/// Write a `.figcraft` archive with history and branches directly to `path` via a sibling
/// staging file and atomic rename, streaming image members without buffering the archive in
/// memory. `before_replace` runs once the archive is written, right before it replaces `path`: an
/// error leaves `path` alone, and what it returns (a lock) is held until `path` was replaced.
/// Returns the final archive size in bytes.
pub fn save_file_with_history<Held>(
    doc: &Document,
    path: &Path,
    thumbnail_png: Option<&[u8]>,
    versions: &[Version],
    branches: &[Branch],
    extra_stores: &[Arc<dyn ImageLoader>],
    before_replace: impl FnOnce() -> Result<Held, FormatError>,
) -> Result<u64, FormatError> {
    save_file_within(Contents { doc, thumbnail_png, versions, branches }, path, extra_stores, before_replace, document_limit)
}

/// What a file is written with.
pub(crate) struct Contents<'a> {
    pub(crate) doc: &'a Document,
    pub(crate) thumbnail_png: Option<&'a [u8]>,
    pub(crate) versions: &'a [Version],
    pub(crate) branches: &'a [Branch],
}

/// [`save_file_with_history`] for a reader that takes documents up to `limit`.
pub(crate) fn save_file_within<Held>(
    Contents { doc, thumbnail_png, versions, branches }: Contents<'_>,
    path: &Path,
    extra_stores: &[Arc<dyn ImageLoader>],
    before_replace: impl FnOnce() -> Result<Held, FormatError>,
    limit: DocumentLimit,
) -> Result<u64, FormatError> {
    let (tmp, file) = create_staging(path).map_err(|e| FormatError::Io(format!("{}: {e}", path.display())))?;
    let write_result = (|| -> Result<u64, FormatError> {
        let mut z = zip::ZipWriter::new(BufWriter::with_capacity(256 * 1024, file));
        version_store::write_archive(&mut z, doc, thumbnail_png, versions, branches, None, limit)?;
        let mut buf = z.finish().map_err(io_err)?;
        buf.flush().map_err(io_err)?;
        let file = buf.into_inner().map_err(|e| io_err(e.into_error()))?;
        let len = file.metadata().map_err(io_err)?.len();
        drop(file);
        read_back::check_document(std::io::BufReader::new(File::open(&tmp).map_err(io_err)?), len, limit)?;
        Ok(len)
    })()
    .and_then(|len| before_replace().map(|held| (len, held)));

    let (written_bytes, _held) = match write_result {
        Ok(written) => written,
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
    };

    // If saving over a file currently backing one or more ZipImageStores, coordinate the rename
    // through the backing store so its open read handle is dropped before rename (Windows safety)
    // and reopened on the new archive afterwards.
    let stores = matching_backing_stores(path, doc, versions, branches, extra_stores);
    if let Some((primary, others)) = stores.split_first() {
        #[cfg(windows)]
        for other in others {
            other.release_backing_handle();
        }
        let swapped = primary.replace_backing_file(&tmp, path);
        #[cfg(windows)]
        for other in others {
            other.reopen_backing_file(path);
        }
        #[cfg(not(windows))]
        if swapped.is_ok() {
            for other in others {
                other.reopen_backing_file(path);
            }
        }
        if let Err(e) = swapped {
            let _ = std::fs::remove_file(&tmp);
            return Err(FormatError::Io(format!("{}: {e}", path.display())));
        }
    } else if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(FormatError::Io(format!("{}: {e}", path.display())));
    }
    Ok(written_bytes)
}
