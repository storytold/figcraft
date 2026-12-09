//! Compact compressed storage and pass-through ZIP writing for `.figcraft` version snapshots.
//!
//! Historical `versions/*.json` entries are immutable once saved, yet inflating them into RAM and
//! re-deflating them on every save multiplies both memory and save latency by the number of stored
//! snapshots. Keeping each loaded version as a minimal single-entry ZIP copied raw from the source
//! archive preserves its compressed bytes verbatim across saves and crash-recovery writes, while
//! inflating on demand only when a user opens that version.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufWriter, Cursor, Read, Seek, Write};
use std::sync::{Arc, OnceLock};

use figcraft_doc::{Document, ImageData, PublishedLibrary};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

use crate::{
    BRANCH_INDEX, Branch, BranchState, FiniteValue, FormatError, MAX_MEMBER, NativeBranchEntry, NativeBranchIndex, NativeBranchState,
    NativeVersionEntry, NativeVersionIndex, Snapshot, Version, io_err, is_valid_version_id, library, native_image_index,
};

/// Fast Deflate level for freshly serialized JSON members: ~2.5-3x faster than level 3 on large
/// JSON documents while staying standard ZIP Deflate and nearly identical in archive size.
pub(crate) const JSON_DEFLATE_LEVEL: i64 = 1;

const SINGLE_ENTRY_NAME: &str = "v.json";

/// A historical version snapshot kept in compressed form (a single-entry ZIP archive) so it stays
/// compact in RAM and passes through into saved archives without decompression or recompression.
#[derive(Clone, Debug)]
pub(crate) struct StoredVersion {
    archive: Arc<Vec<u8>>,
    pub(crate) images: BTreeMap<String, ImageData>,
    features_cached: Arc<OnceLock<(bool, bool)>>,
}

impl StoredVersion {
    /// Copy an already-compressed member verbatim from `source` without decompressing or
    /// recompressing it. Returns `None` if the member is absent or cannot be raw-copied.
    pub(crate) fn from_raw_zip<R: Read + Seek>(source: &mut ZipArchive<R>, name: &str, images: BTreeMap<String, ImageData>) -> Option<Self> {
        let entry = source.by_name_raw(name.as_bytes()).ok()?;
        let mut cursor = Cursor::new(Vec::with_capacity(usize::try_from(entry.compressed_size()).unwrap_or(0).saturating_add(128)));
        {
            let mut writer = ZipWriter::new(&mut cursor);
            writer.raw_copy_file_rename(entry, SINGLE_ENTRY_NAME).ok()?;
            writer.finish().ok()?;
        }
        Some(Self { archive: Arc::new(cursor.into_inner()), images, features_cached: Arc::new(OnceLock::new()) })
    }

    /// Compress raw JSON bytes once into a single-entry archive (used when the source archive does
    /// not expose raw ZIP entries).
    pub(crate) fn from_json_bytes(json: &[u8], images: BTreeMap<String, ImageData>) -> Result<Self, FormatError> {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut cursor);
            let opts = deflate_options(json.len() as u64 >= u64::from(u32::MAX) / 2);
            writer.start_file(SINGLE_ENTRY_NAME, opts).map_err(io_err)?;
            writer.write_all(json).map_err(io_err)?;
            writer.finish().map_err(io_err)?;
        }
        let features_cached = Arc::new(OnceLock::new());
        let _ = features_cached.set(inspect_json(json));
        Ok(Self { archive: Arc::new(cursor.into_inner()), images, features_cached })
    }

    /// Whether the stored snapshot uses compact-only mirror or vector-table entries.
    pub(crate) fn uses_compact(&self) -> bool {
        self.features().0
    }

    fn features(&self) -> (bool, bool) {
        *self.features_cached.get_or_init(|| self.decompress().map_or((false, true), |raw| inspect_json(&raw)))
    }

    fn has_remote_metadata(&self) -> bool {
        self.features().1
    }

    /// Bytes this snapshot holds in RAM: its compressed single-entry archive.
    pub(crate) fn compressed_len(&self) -> u64 {
        self.archive.len() as u64
    }

    /// Decompress the snapshot JSON on demand when inspecting or restoring a historical version.
    pub(crate) fn decompress(&self) -> Result<Vec<u8>, FormatError> {
        let mut archive = ZipArchive::new(Cursor::new(self.archive.as_slice())).map_err(|e| FormatError::Corrupt(e.to_string()))?;
        let entry = archive.by_index(0).map_err(|e| FormatError::Corrupt(e.to_string()))?;
        let declared = entry.size();
        if declared > MAX_MEMBER {
            return Err(FormatError::Corrupt("version snapshot is too large".to_string()));
        }
        let mut out = Vec::with_capacity(usize::try_from(declared.min(16 * 1024 * 1024)).unwrap_or(0));
        let mut bounded = entry.take(MAX_MEMBER.saturating_add(1));
        bounded.read_to_end(&mut out).map_err(|e| FormatError::Corrupt(e.to_string()))?;
        if out.len() as u64 > MAX_MEMBER {
            return Err(FormatError::Corrupt("version snapshot is too large".to_string()));
        }
        Ok(out)
    }

    /// Copy the pre-compressed member verbatim into `writer` under `name` (zero recompression).
    pub(crate) fn write_raw_into<W: Write + Seek>(&self, writer: &mut ZipWriter<W>, name: &str) -> Result<(), FormatError> {
        let mut archive = ZipArchive::new(Cursor::new(self.archive.as_slice())).map_err(io_err)?;
        let entry = archive.by_index_raw(0).map_err(io_err)?;
        writer.raw_copy_file_rename(entry, name).map_err(io_err)
    }
}

fn inspect_json(raw: &[u8]) -> (bool, bool) {
    let remote = std::str::from_utf8(raw).ok().is_none_or(|text| crate::remote_document::legacy(text).map_or(true, |index| !index.0.is_empty()));
    (crate::compact::json_uses_compact(raw), remote)
}

pub(crate) fn deflate_options(large_file: bool) -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .compression_level(Some(JSON_DEFLATE_LEVEL))
        .last_modified_time(DateTime::default())
        .large_file(large_file)
}

pub(crate) fn stored_options(large_file: bool) -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(CompressionMethod::Stored).last_modified_time(DateTime::default()).large_file(large_file)
}

/// Replaces the opening `{` of a serialized JSON object with `,` so it merges directly after
/// pre-written header fields in a single streaming pass without `#[serde(flatten)]`'s heap AST.
struct MergeObject<W: Write> {
    inner: W,
    started: bool,
}

impl<W: Write> MergeObject<W> {
    fn new(inner: W) -> Self {
        Self { inner, started: false }
    }
}

impl<W: Write> Write for MergeObject<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if !self.started {
            if buf[0] != b'{' {
                return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "document JSON did not start with `{`"));
            }
            self.started = true;
            self.inner.write_all(b",")?;
            if buf.len() > 1 {
                self.inner.write_all(&buf[1..])?;
            }
            return Ok(buf.len());
        }
        self.inner.write_all(buf)?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn write_serialized_json_entry<W: Write + Seek, T: serde::Serialize>(
    writer: &mut ZipWriter<W>,
    name: &str,
    doc: &Document,
    payload: &T,
) -> Result<(), FormatError> {
    writer.start_file(name, deflate_options(true)).map_err(io_err)?;
    let mut buf = BufWriter::with_capacity(256 * 1024, writer);
    let images = native_image_index(doc);
    write!(buf, r#"{{"format":"{}","version":{},"imageIndex":"#, crate::FORMAT, crate::VERSION).map_err(io_err)?;
    serde_json::to_writer(&mut buf, &images).map_err(io_err)?;
    let mut body = MergeObject::new(&mut buf);
    serde_json::to_writer(&mut body, &FiniteValue(payload)).map_err(io_err)?;
    buf.flush().map_err(io_err)?;
    Ok(())
}

pub(crate) fn write_json_entry<W: Write + Seek>(
    writer: &mut ZipWriter<W>,
    name: &str,
    doc: &Document,
    allow_compact: bool,
) -> Result<(), FormatError> {
    if allow_compact {
        let compact = crate::compact::CompactDocument::new(doc);
        write_serialized_json_entry(writer, name, doc, &compact)
    } else {
        write_serialized_json_entry(writer, name, doc, doc)
    }
}

pub(crate) fn write_deflated_bytes<W: Write + Seek>(writer: &mut ZipWriter<W>, name: &str, bytes: &[u8]) -> Result<(), FormatError> {
    let large = bytes.len() as u64 >= u64::from(u32::MAX) / 2;
    writer.start_file(name, deflate_options(large)).map_err(io_err)?;
    writer.write_all(bytes).map_err(io_err)
}

pub(crate) fn write_stored_bytes<W: Write + Seek>(writer: &mut ZipWriter<W>, name: &str, bytes: &[u8]) -> Result<(), FormatError> {
    let large = bytes.len() as u64 >= u64::from(u32::MAX) / 2;
    writer.start_file(name, stored_options(large)).map_err(io_err)?;
    writer.write_all(bytes).map_err(io_err)
}

pub(crate) fn write_image_stream<W: Write + Seek>(writer: &mut ZipWriter<W>, name: &str, img: &ImageData) -> Result<(), FormatError> {
    writer.start_file(name, stored_options(true)).map_err(io_err)?;
    match img.stream_to(writer).map_err(io_err)? {
        true => Ok(()),
        false => Err(FormatError::Io(format!("{name}: image data unavailable in backing archive"))),
    }
}

pub(crate) fn write_versions<W: Write + Seek>(
    writer: &mut ZipWriter<W>,
    dir: &str,
    versions: &[Version],
    allow_compact: bool,
) -> Result<(), FormatError> {
    if versions.is_empty() {
        return Ok(());
    }
    let mut ids = BTreeSet::new();
    let mut index = Vec::with_capacity(versions.len());
    for v in versions {
        if !is_valid_version_id(&v.id) || !ids.insert(v.id.as_str()) {
            return Err(FormatError::Io(format!("invalid or duplicate version id `{}`", v.id)));
        }
        let name = format!("{dir}/{}.json", v.id);
        match &v.snapshot {
            Snapshot::Doc(d) => write_json_entry(writer, &name, d, allow_compact)?,
            Snapshot::Stored(stored) => {
                if stored.has_remote_metadata() {
                    // A legacy recovery field may use escaped keys: inspect typed JSON, not a byte substring.
                    let raw = stored.decompress()?;
                    let text = std::str::from_utf8(&raw).map_err(io_err)?;
                    let (mut d, _, _) = crate::parse_json_mode(text, true)?;
                    d.images = stored.images.clone();
                    crate::restore_image_dimensions(text, &mut d.images)?;
                    write_json_entry(writer, &name, &d, allow_compact)?;
                } else if !allow_compact
                    && stored.uses_compact()
                    && let Ok(raw) = stored.decompress()
                    && let Ok(text) = std::str::from_utf8(&raw)
                    && let Ok((mut d, _)) = crate::from_json(text)
                {
                    d.images = stored.images.clone();
                    crate::restore_image_dimensions(text, &mut d.images)?;
                    write_json_entry(writer, &name, &d, false)?;
                } else {
                    stored.write_raw_into(writer, &name)?;
                }
            }
        }
        index.push(NativeVersionEntry {
            id: v.id.clone(),
            name: v.name.clone(),
            description: v.description.clone(),
            time: v.time,
            auto: v.auto,
            images: v.images().keys().cloned().collect(),
        });
    }
    let index_bytes = craft_figcraft_format::write_version_index(&NativeVersionIndex { versions: index }).map_err(io_err)?;
    write_deflated_bytes(writer, &format!("{dir}/index.json"), &index_bytes)
}

/// Every member of a `.figcraft` archive except the ZIP trailer, in the one order both the
/// in-memory and the streaming file save use: document, each image once (whether the document,
/// a version or a branch uses it), thumbnail, versions, branches, published library.
///
/// With `beside`, the images whose keys are content hashes are not written: each goes into
/// `beside` under its member name, to be kept outside the archive (see [`crate::images_beside`]).
pub(crate) fn write_archive<W: Write + Seek>(
    z: &mut ZipWriter<W>,
    doc: &Document,
    thumbnail_png: Option<&[u8]>,
    versions: &[Version],
    branches: &[Branch],
    beside: Option<&mut BTreeMap<String, ImageData>>,
) -> Result<(), FormatError> {
    write_archive_mode(z, doc, thumbnail_png, versions, branches, beside, false)
}

pub(crate) fn write_recovery_archive<W: Write + Seek>(
    z: &mut ZipWriter<W>,
    doc: &Document,
    versions: &[Version],
    branches: &[Branch],
) -> Result<(), FormatError> {
    write_archive_mode(z, doc, None, versions, branches, None, true)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn write_recovery_archive_beside<W: Write + Seek>(
    z: &mut ZipWriter<W>,
    doc: &Document,
    versions: &[Version],
    branches: &[Branch],
    beside: &mut BTreeMap<String, ImageData>,
) -> Result<(), FormatError> {
    write_archive_mode(z, doc, None, versions, branches, Some(beside), true)
}

fn write_archive_mode<W: Write + Seek>(
    z: &mut ZipWriter<W>,
    doc: &Document,
    thumbnail_png: Option<&[u8]>,
    versions: &[Version],
    branches: &[Branch],
    mut beside: Option<&mut BTreeMap<String, ImageData>>,
    recovery: bool,
) -> Result<(), FormatError> {
    let compact = crate::compact::CompactDocument::new(doc);
    let allow_compact = compact.is_compact();
    write_serialized_json_entry(z, "document.json", doc, &compact)?;
    let mut written = BTreeSet::new();
    let branch_images = branches.iter().flat_map(|b| [&b.base.images, &b.head.images].into_iter().chain(b.versions.iter().map(Version::images)));
    for (hash, img) in std::iter::once(&doc.images).chain(versions.iter().map(Version::images)).chain(branch_images).flatten() {
        // A deferred root must not suppress a resident historical copy of the same key.
        if recovery && img.remote_reference().is_some() {
            continue;
        }
        if written.insert(hash.clone()) {
            write_image_or_keep(z, format!("images/{hash}"), hash, img, beside.as_deref_mut())?;
        }
    }
    if recovery {
        let branch_images = branches.iter().flat_map(|b| [&b.base.images, &b.head.images].into_iter().chain(b.versions.iter().map(Version::images)));
        let images = std::iter::once(&doc.images).chain(versions.iter().map(Version::images)).chain(branch_images).flatten();
        let catalog = crate::remote_document::Catalog::collect(images)?;
        let bytes = serde_json::to_vec(&catalog).map_err(io_err)?;
        if bytes.len() as u64 > crate::remote_document::MAX_BYTES {
            return Err(FormatError::Io("recovery image index is too large".into()));
        }
        if !catalog.0.is_empty() {
            write_deflated_bytes(z, crate::remote_document::MEMBER, &bytes)?;
        }
    }
    if let Some(t) = thumbnail_png {
        write_stored_bytes(z, "thumbnail.png", t)?;
    }
    write_versions(z, "versions", versions, allow_compact)?;
    if !branches.is_empty() {
        let mut ids = BTreeSet::new();
        let mut index = Vec::with_capacity(branches.len());
        for b in branches {
            if !is_valid_version_id(&b.id) || !ids.insert(b.id.as_str()) {
                return Err(FormatError::Io(format!("invalid or duplicate branch id `{}`", b.id)));
            }
            write_json_entry(z, &format!("branches/{}/base.json", b.id), &b.base, allow_compact)?;
            write_json_entry(z, &format!("branches/{}/head.json", b.id), &b.head, allow_compact)?;
            write_versions(z, &format!("branches/{}/versions", b.id), &b.versions, allow_compact)?;
            let images = |d: &Document| d.images.keys().cloned().collect::<Vec<String>>();
            index.push(NativeBranchEntry {
                id: b.id.clone(),
                name: b.name.clone(),
                time: b.time,
                client: b.client,
                state: match b.state {
                    BranchState::Active => NativeBranchState::Active,
                    BranchState::Merged => NativeBranchState::Merged,
                    BranchState::Archived => NativeBranchState::Archived,
                },
                base_images: images(&b.base),
                head_images: images(&b.head),
            });
        }
        let branch_bytes = craft_figcraft_format::write_branch_index(&NativeBranchIndex { branches: index }).map_err(io_err)?;
        write_deflated_bytes(z, BRANCH_INDEX, &branch_bytes)?;
    }
    if let Some(lib) = &doc.published {
        write_library(z, lib, &written, beside)?;
    }
    Ok(())
}

/// Write image `img` (key `hash`) as member `name`, or keep it in `beside` when given and the
/// key is a content hash.
fn write_image_or_keep<W: Write + Seek>(
    z: &mut ZipWriter<W>,
    name: String,
    hash: &str,
    img: &ImageData,
    beside: Option<&mut BTreeMap<String, ImageData>>,
) -> Result<(), FormatError> {
    match beside {
        Some(kept) if ImageData::claims_content_hash(hash) => {
            kept.insert(name, img.clone());
            Ok(())
        }
        _ => write_image_stream(z, &name, img),
    }
}

pub(crate) fn write_library<W: Write + Seek>(
    writer: &mut ZipWriter<W>,
    lib: &PublishedLibrary,
    written: &BTreeSet<String>,
    mut beside: Option<&mut BTreeMap<String, ImageData>>,
) -> Result<(), FormatError> {
    let manifest_bytes = craft_figcraft_format::library::write_manifest(&library::to_native_manifest(&lib.manifest)).map_err(io_err)?;
    write_deflated_bytes(writer, craft_figcraft_format::library::MANIFEST, &manifest_bytes)?;
    write_json_entry(writer, craft_figcraft_format::library::DOCUMENT, &lib.doc, false)?;
    for (hash, img) in &lib.doc.images {
        if written.contains(hash) || !ImageData::is_valid_key(hash) {
            continue;
        }
        let member = format!("{}{hash}", craft_figcraft_format::library::IMAGES_PREFIX);
        write_image_or_keep(writer, member, hash, img, beside.as_deref_mut())?;
    }
    Ok(())
}
