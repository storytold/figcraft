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

use crate::{Branch, FormatError, Version, io_err, version_store};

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

/// A short-lived sibling lock shared by native archive writers. Acquiring it
/// before the final check keeps another FigCraft save from replacing the same
/// destination between that check and the rename.
struct ReplacementLock(PathBuf);

impl ReplacementLock {
    fn acquire(dest: &Path) -> Result<Self, FormatError> {
        let name = dest.file_name().ok_or_else(|| FormatError::Io(format!("{} has no filename", dest.display())))?;
        // Case-equivalent names on Windows and macOS must contend for the
        // same lock. Hashing keeps even the longest filenames within NAME_MAX.
        let name = name.to_string_lossy().to_lowercase();
        let hash = name.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
        let lock = dest.with_file_name(format!(".figcraft-save-{hash:016x}.lock"));
        // Ordinary saves serialize. Bound the wait so a stale lock left by
        // an interrupted process cannot hang a save indefinitely.
        let started = std::time::Instant::now();
        loop {
            match std::fs::OpenOptions::new().write(true).create_new(true).open(&lock) {
                Ok(_) => return Ok(Self(lock)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && started.elapsed() < std::time::Duration::from_secs(2) => {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    return Err(FormatError::Io(format!("save lock {} already exists for {}", lock.display(), dest.display())));
                }
                Err(e) => return Err(io_err(e)),
            }
        }
    }
}

impl Drop for ReplacementLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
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
    save_file_with_staged_check(doc, path, thumbnail_png, versions, branches, extra_stores, |_| before_replace())
}

/// Like [`save_file_with_history`], with access to the completed staging
/// archive so a caller can verify it before the atomic replacement.
pub fn save_file_with_staged_check<Held>(
    doc: &Document,
    path: &Path,
    thumbnail_png: Option<&[u8]>,
    versions: &[Version],
    branches: &[Branch],
    extra_stores: &[Arc<dyn ImageLoader>],
    before_replace: impl FnOnce(&Path) -> Result<Held, FormatError>,
) -> Result<u64, FormatError> {
    let (tmp, file) = create_staging(path).map_err(|e| FormatError::Io(format!("{}: {e}", path.display())))?;
    let write_result = (|| -> Result<u64, FormatError> {
        let mut z = zip::ZipWriter::new(BufWriter::with_capacity(256 * 1024, file));
        version_store::write_archive(&mut z, doc, thumbnail_png, versions, branches, None)?;
        let mut buf = z.finish().map_err(io_err)?;
        buf.flush().map_err(io_err)?;
        let file = buf.into_inner().map_err(|e| io_err(e.into_error()))?;
        let len = file.metadata().map_err(io_err)?.len();
        drop(file);
        Ok(len)
    })()
    .and_then(|len| {
        let lock = ReplacementLock::acquire(path)?;
        let held = before_replace(&tmp)?;
        Ok((len, lock, held))
    });

    let (written_bytes, _lock, _held) = match write_result {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_competing_save_cannot_replace_the_file_after_the_final_check() {
        let dir = std::env::temp_dir().join(format!("figcraft-save-contention-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("design.figcraft");
        let original = Document::new("Original");
        let merge = Document::new("Merged");
        let competitor = Document::new("Other writer");
        crate::save_file(&original, &path, None).unwrap();
        save_file_with_staged_check(&merge, &path, None, &[], &[], &[], |_| {
            assert!(crate::save_file(&competitor, &path, None).unwrap_err().to_string().contains("save lock"));
            assert_eq!(crate::load_file_with_versions(&path).unwrap().doc.name, "Original");
            Ok(())
        })
        .unwrap();
        assert_eq!(crate::load_file_with_versions(&path).unwrap().doc.name, "Merged");
        crate::save_file(&competitor, &path, None).unwrap();
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }
}
