//! The native `.figcraft` format.
//!
//! A zip archive holding `document.json` (the [`Document`] as JSON, with a `format`/`version`
//! header; layer fields at their default values are left out and read back as those defaults,
//! mirrored instance layers are written as deltas against their `source`, and repeated vector
//! networks are hoisted into a top-level `vectors` table),
//! `images/<sha256>` for every image the document (or a saved version) uses, an optional
//! `thumbnail.png` and an optional version history: `versions/index.json` (`{"versions": [{id,
//! name, description, time, images}]}`, oldest first) plus one `versions/<id>.json` snapshot per
//! version (a `document.json` of its own). Branches are kept the same way: `branches/index.json`
//! (`{"branches": [{id, name, time, client, state, baseImages, headImages}]}`) plus
//! `branches/<id>/base.json` and `branches/<id>/head.json`; a branch's own version history is
//! kept like the file's, under `branches/<id>/versions/`. A published file also holds its
//! library (see [`library`]). A copy that keeps its images beside it lists them in
//! `recovery/images.json` (see [`images_beside`]). Readers that don't know about versions, branches or libraries
//! ignore those entries. Plain
//! JSON (the `document.json` alone) also opens. Reading is lenient: structural problems are
//! repaired (see [`Document::repair`]) and reported, damaged versions and libraries are skipped.
//!
//! [`rest`] imports the public REST API file JSON; [`fig`] imports `.fig` files (best effort).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

#[cfg_attr(target_arch = "wasm32", path = "audio_web.rs")]
pub mod audio;
pub mod dtcg;
pub mod fig;
#[cfg(not(target_arch = "wasm32"))]
pub mod image_store;
#[cfg(not(target_arch = "wasm32"))]
pub mod images_beside;
pub mod jpeg;
pub mod library;
mod movie;
#[cfg_attr(target_arch = "wasm32", path = "penpot_web.rs")]
pub mod penpot;
pub mod raw;
mod read_back;
pub mod rest;
#[cfg_attr(target_arch = "wasm32", path = "sketch_web.rs")]
pub mod sketch;
mod sketch_api;
#[cfg(not(target_arch = "wasm32"))]
mod streaming_save;
pub mod thumbnail;
mod version_store;
#[cfg_attr(target_arch = "wasm32", path = "video_web.rs")]
pub mod video;
pub mod xd;

pub use density::{pixel_density, placed_size};
#[cfg(not(target_arch = "wasm32"))]
pub use image_store::{DEFAULT_ENCODED_CACHE_BYTES, ZipImageStore};
#[cfg(not(target_arch = "wasm32"))]
pub use images_beside::{IMAGES_BESIDE, ImagesBeside, join_images_beside, save_bytes_images_beside, save_bytes_images_beside_within};
pub use library::{is_valid_library_id, read_library, read_library_within};
pub use read_back::{DocumentLimit, is_too_large, reads_in_full};
#[cfg(not(target_arch = "wasm32"))]
pub use streaming_save::{collect_live_images, save_file_with_history};
pub use version_store::known_size;

mod compact;
mod density;

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
#[cfg(not(target_arch = "wasm32"))]
use std::io::{Read, Seek, SeekFrom};
use std::sync::Arc;

use figcraft_doc::{Document, ImageData, PublishedLibrary};
use serde::{Deserialize, Serialize, Serializer};
use serde_json::Value;
#[cfg(test)]
use serde_json::json;
use sha2::Digest;

pub use craft_figcraft_format::{
    BRANCH_INDEX, BranchEntry as NativeBranchEntry, BranchIndex as NativeBranchIndex, BranchState as NativeBranchState, DOCUMENT_RATIO, EXTENSION,
    FORMAT, FormatError, IMAGE_BUDGET, ImageBudget, MAX_BRANCHES, MAX_DOCUMENT, MAX_MEMBER, MAX_UNPACKED, MAX_VERSION_BYTES, MAX_VERSION_DESCRIPTION,
    MAX_VERSION_INDEX, MAX_VERSION_NAME, MAX_VERSIONS, ReadBudget, VERSION, VersionEntry as NativeVersionEntry, VersionIndex as NativeVersionIndex,
    clip, document_limit, is_valid_version_id,
};
#[cfg(test)]
const JSON_LEVEL: i64 = 3;
/// The export warning for colour calculations that resolve to nothing (an operand missing, or more
/// than 32 variables to read), shared by the Penpot and `.fig` exports.
pub(crate) const CALCULATIONS_LEFT_OUT: &str = "colour calculations that don't resolve were left out";

/// One entry of a file's version history: a named snapshot of the document.
#[derive(Clone, Debug)]
pub struct Version {
    /// Unique within the file; ASCII letters, digits, `-` and `_` (see [`is_valid_version_id`]).
    pub id: String,
    pub name: String,
    pub description: String,
    /// When it was saved (Unix seconds).
    pub time: u64,
    /// Saved automatically (a checkpoint) rather than by the user.
    pub auto: bool,
    pub(crate) snapshot: Snapshot,
}

#[derive(Clone, Debug)]
pub(crate) enum Snapshot {
    /// Saved in this session (or already read).
    Doc(Arc<Document>),
    /// As read from a file: kept compressed so it stays compact in RAM and passes through into
    /// saved archives without recompression, inflating on first use.
    Stored(version_store::StoredVersion),
}

impl Version {
    /// A version of `doc`. The name and description are clipped to their maximum lengths.
    pub fn new(id: impl Into<String>, name: &str, description: &str, time: u64, doc: Arc<Document>) -> Self {
        Self {
            id: id.into(),
            name: clip(name, MAX_VERSION_NAME),
            description: clip(description, MAX_VERSION_DESCRIPTION),
            time,
            auto: false,
            snapshot: Snapshot::Doc(doc),
        }
    }

    /// The snapshot (with its images). Versions read from a file are inflated and parsed here, so
    /// a damaged one fails now rather than when the file opens.
    pub fn document(&self) -> Result<Arc<Document>, FormatError> {
        match &self.snapshot {
            Snapshot::Doc(d) => Ok(d.clone()),
            Snapshot::Stored(stored) => {
                let json = stored.decompress()?;
                let text = std::str::from_utf8(&json).map_err(|e| FormatError::Corrupt(e.to_string()))?;
                let (mut doc, _) = from_json(text)?;
                doc.images = stored.images.clone();
                restore_image_dimensions(text, &mut doc.images)?;
                Ok(Arc::new(doc))
            }
        }
    }

    /// The images the snapshot uses, by hash.
    pub fn images(&self) -> &BTreeMap<String, ImageData> {
        match &self.snapshot {
            Snapshot::Doc(d) => &d.images,
            Snapshot::Stored(stored) => &stored.images,
        }
    }
}

/// Where a branch is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum BranchState {
    Active,
    /// Merged into the main file (and archived).
    Merged,
    /// Archived without merging.
    Archived,
}

/// A branch of the file: a copy of the document to work on separately, and the main document as
/// it was when the branch was made or last updated from it (its base).
#[derive(Clone, Debug)]
pub struct Branch {
    /// Unique among the file's branches; a valid version id ([`is_valid_version_id`]).
    pub id: String,
    pub name: String,
    /// When it was made (Unix seconds).
    pub time: u64,
    /// The client id space the branch makes ids in ([`Document::set_client_id`]), so they never
    /// clash with ids made on the main file or on other branches.
    pub client: u32,
    pub state: BranchState,
    pub base: Arc<Document>,
    pub head: Arc<Document>,
    /// The branch's own version history, oldest first.
    pub versions: Vec<Version>,
}

/// A file as read: the document, the repairs made (and versions skipped), and its version
/// history, oldest first.
#[derive(Debug)]
pub struct Loaded {
    pub doc: Document,
    pub issues: Vec<String>,
    pub versions: Vec<Version>,
    pub branches: Vec<Branch>,
    pub images_past_budget: usize,
    pub left_out: LeftOut,
    /// The reader found no page colours (`.sketch` and `.xd` imports): the pages have the default
    /// one, which an interface may replace with its theme's.
    pub uncoloured_pages: bool,
}

/// How much of a file's content reading it left out: saving what was read over the file loses it.
/// `issues` says so in words, among the repairs, which lose nothing unless they remove layers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeftOut {
    /// Layers a repair removed from the document: ones no page reaches, such as a child whose
    /// `parent` names another layer than the one listing it, with what is inside them.
    pub layers: usize,
    /// Images, those past the budget and those only the published library uses too.
    pub images: usize,
    /// Versions of the file (a history whose index can't be read counts as one).
    pub versions: usize,
    /// Branches (all of them count as one when their index can't be read) and versions of branches.
    pub branches: usize,
    /// The published library.
    pub library: usize,
}

impl From<Document> for Loaded {
    fn from(doc: Document) -> Self {
        Self {
            doc,
            issues: Vec::new(),
            versions: Vec::new(),
            branches: Vec::new(),
            images_past_budget: 0,
            left_out: LeftOut::default(),
            uncoloured_pages: false,
        }
    }
}

/// File extension for an encoded image, using the same signature detection as import.
pub fn image_extension(bytes: &[u8]) -> Option<&'static str> {
    let format = craft_image_codecs::detect(bytes)?;
    // Keep the extension used by existing handoff files.
    if format == craft_image_codecs::Format::Tiff {
        return Some("tiff");
    }
    format.extensions().first().copied()
}

/// Content hash used as an image's key.
pub fn image_hash(bytes: &[u8]) -> String {
    let d = sha2::Sha256::digest(bytes);
    d.iter().map(|b| format!("{b:02x}")).collect()
}

/// Whether decoding image `bytes` keeps their pixels as stored. FigCraft draws a JPEG, PNG or
/// TIFF as stored, whatever its EXIF orientation says; a HEIF or AVIF image's rotation, mirror and
/// crop are part of the picture (the container's `irot`, `imir` and `clap`, which its EXIF only
/// mirrors), so it decodes as a viewer shows it. Every decode of a document's images and
/// [`add_image`]'s size go by this, so the size a layer gets and the pixels drawn in it agree.
pub fn keeps_stored_orientation(bytes: &[u8]) -> bool {
    !matches!(craft_image_codecs::detect(bytes), Some(craft_image_codecs::Format::Heif | craft_image_codecs::Format::Avif))
}

/// Pixel dimensions of encoded image `bytes` as they decode: as stored (without the EXIF
/// orientation swap), a HEIF or AVIF as shown ([`keeps_stored_orientation`]), a video its picture.
fn stored_dimensions(bytes: &[u8]) -> Result<(u32, u32), String> {
    if let Some(size) = video::size(bytes) {
        return Ok(size);
    }
    // The browser build has no HEIF or AVIF reader: `add_image` refuses them there first (`desktop_image_format`).
    #[cfg(not(target_arch = "wasm32"))]
    match craft_image_codecs::detect(bytes) {
        Some(craft_image_codecs::Format::Heif) => return craft_heif::probe(bytes).map(|info| (info.width, info.height)).map_err(|e| e.to_string()),
        Some(craft_image_codecs::Format::Avif) => return craft_image_codecs::probe_size(bytes).map_err(|e| e.to_string()),
        _ => {}
    }
    match craft_image_codecs::probe_stored_size(bytes, &craft_image_codecs::Limits::default()) {
        Ok(dims) => Ok(dims),
        Err(craft_image_codecs::CodecError::Unsupported { .. }) => craft_image_codecs::probe_allocation_size(bytes).map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    }
}

/// Register encoded image bytes with the document; returns the hash and pixel size. A camera raw
/// file is developed first and the document keeps the developed picture (see [`raw`]).
pub fn add_image(doc: &mut Document, bytes: Vec<u8>) -> Result<(String, u32, u32), FormatError> {
    let (bytes, w, h) = prepare_image(bytes)?;
    let hash = image_hash(&bytes);
    doc.images.insert(hash.clone(), ImageData::new(Arc::new(bytes), w, h));
    Ok((hash, w, h))
}

/// Encoded image `bytes` as [`add_image`] keeps them (a camera raw file developed), with their
/// pixel size, without registering them: what a preview of an image still to place shows.
pub fn prepare_image(bytes: Vec<u8>) -> Result<(Vec<u8>, u32, u32), FormatError> {
    let bytes = developed_if_raw(bytes)?;
    if let Some(format) = desktop_image_format(&bytes) {
        return Err(FormatError::Corrupt(format!("{} images require the desktop app; convert to PNG, JPEG or WebP for the browser", format.name())));
    }
    #[cfg(target_arch = "wasm32")]
    if video::looks_like_movie(&bytes) {
        return Err(FormatError::Corrupt(video::UNAVAILABLE.to_string()));
    }
    // A WebM is never an image, and is read once: its size, or why its video can't be decoded,
    // as a HEIF variant says why.
    #[cfg(not(target_arch = "wasm32"))]
    let webm = video::webm_size(&bytes);
    #[cfg(target_arch = "wasm32")]
    let webm: Option<Result<(u32, u32), String>> = None;
    let (w, h) = match webm {
        Some(size) => size.map_err(FormatError::Corrupt)?,
        None => stored_dimensions(&bytes).map_err(|e| FormatError::Corrupt(format!("unsupported image: {e}")))?,
    };
    Ok((bytes, w, h))
}

/// Less-common codecs omitted from the browser package; desktop keeps the full codec set.
fn desktop_image_format(bytes: &[u8]) -> Option<craft_image_codecs::Format> {
    use craft_image_codecs::Format;
    if !cfg!(target_arch = "wasm32") {
        return None;
    }
    craft_image_codecs::detect(bytes).filter(|format| {
        matches!(
            format,
            Format::Dds
                | Format::Dicom
                | Format::Dpx
                | Format::Cineon
                | Format::OpenExr
                | Format::Fits
                | Format::Iff
                | Format::Jp2
                | Format::JpegLs
                | Format::Pnm
                | Format::Tga
                | Format::Tiff
                | Format::Xpm
                | Format::Heif
                | Format::Avif
        )
    })
}

/// `bytes`, or the picture developed from them when they are a camera raw file. Camera makers
/// write raw files in TIFF containers, so a TIFF the raw reader claims but can't develop stays the
/// TIFF it is when it reads as one.
fn developed_if_raw(bytes: Vec<u8>) -> Result<Vec<u8>, FormatError> {
    if !raw::is_camera_raw(&bytes) {
        return Ok(bytes);
    }
    if !raw::SUPPORTED {
        return Err(raw::unavailable());
    }
    match raw::develop(&bytes) {
        Ok(developed) => Ok(developed.bytes),
        Err(_) if stored_dimensions(&bytes).is_ok() => Ok(bytes),
        Err(e) => Err(e),
    }
}

/// Image bytes with their pixel size (0×0 when they can't be decoded).
pub(crate) fn image_data(data: Vec<u8>) -> ImageData {
    let (w, h) = stored_dimensions(&data).unwrap_or((0, 0));
    ImageData::new(Arc::new(data), w, h)
}

/// The image hashes a `document.json` lists in its `imageIndex` (`None` without one).
type ImageIndex = Option<BTreeSet<String>>;

/// Retain native metadata for codecs this build cannot probe. Decoders still enforce their
/// own allocation limits; these dimensions never authorize decoding or allocation.
fn restore_image_dimensions(text: &str, images: &mut BTreeMap<String, ImageData>) -> Result<(), FormatError> {
    let header = craft_figcraft_format::read_header(text).map_err(|e| FormatError::Corrupt(e.to_string()))?;
    for (hash, (width, height)) in header.image_dimensions {
        if let Some(image) = images.get_mut(&hash).filter(|image| image.width == 0 && image.height == 0) {
            image.width = width;
            image.height = height;
        }
    }
    Ok(())
}

pub(crate) fn native_image_index(doc: &Document) -> Vec<craft_figcraft_format::ImageIndexEntry> {
    doc.images
        .iter()
        .map(|(hash, image)| craft_figcraft_format::ImageIndexEntry { hash: hash.clone(), width: image.width, height: image.height })
        .collect()
}

/// A serializer adapter that writes `0` in place of every NaN or infinite float. JSON has no such
/// numbers (`serde_json` writes `null`, which the reader rejects), so one bad value must not stop
/// Save, autosave or recovery copies of the whole document. Everything else passes through.
struct Finite<S>(S);

/// Serializes a value through a [`Finite`] adapter around the serializer it is written with.
pub(crate) struct FiniteValue<'a, T: ?Sized>(pub(crate) &'a T);

impl<T: ?Sized + Serialize> Serialize for FiniteValue<'_, T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(Finite(s))
    }
}

macro_rules! finite_pass {
    ($($name:ident($ty:ty)),* $(,)?) => {
        $(fn $name(self, v: $ty) -> Result<S::Ok, S::Error> { self.0.$name(v) })*
    };
}

impl<S: Serializer> Serializer for Finite<S> {
    type Ok = S::Ok;
    type Error = S::Error;
    type SerializeSeq = Finite<S::SerializeSeq>;
    type SerializeTuple = Finite<S::SerializeTuple>;
    type SerializeTupleStruct = Finite<S::SerializeTupleStruct>;
    type SerializeTupleVariant = Finite<S::SerializeTupleVariant>;
    type SerializeMap = Finite<S::SerializeMap>;
    type SerializeStruct = Finite<S::SerializeStruct>;
    type SerializeStructVariant = Finite<S::SerializeStructVariant>;

    finite_pass!(
        serialize_bool(bool),
        serialize_i8(i8),
        serialize_i16(i16),
        serialize_i32(i32),
        serialize_i64(i64),
        serialize_u8(u8),
        serialize_u16(u16),
        serialize_u32(u32),
        serialize_u64(u64),
        serialize_i128(i128),
        serialize_u128(u128),
        serialize_char(char),
        serialize_str(&str),
        serialize_bytes(&[u8])
    );

    fn serialize_f32(self, v: f32) -> Result<S::Ok, S::Error> {
        self.0.serialize_f32(if v.is_finite() { v } else { 0.0 })
    }
    fn serialize_f64(self, v: f64) -> Result<S::Ok, S::Error> {
        self.0.serialize_f64(if v.is_finite() { v } else { 0.0 })
    }
    fn serialize_none(self) -> Result<S::Ok, S::Error> {
        self.0.serialize_none()
    }
    fn serialize_some<T: ?Sized + Serialize>(self, v: &T) -> Result<S::Ok, S::Error> {
        self.0.serialize_some(&FiniteValue(v))
    }
    fn serialize_unit(self) -> Result<S::Ok, S::Error> {
        self.0.serialize_unit()
    }
    fn serialize_unit_struct(self, name: &'static str) -> Result<S::Ok, S::Error> {
        self.0.serialize_unit_struct(name)
    }
    fn serialize_unit_variant(self, name: &'static str, idx: u32, variant: &'static str) -> Result<S::Ok, S::Error> {
        self.0.serialize_unit_variant(name, idx, variant)
    }
    fn serialize_newtype_struct<T: ?Sized + Serialize>(self, name: &'static str, v: &T) -> Result<S::Ok, S::Error> {
        self.0.serialize_newtype_struct(name, &FiniteValue(v))
    }
    fn serialize_newtype_variant<T: ?Sized + Serialize>(self, name: &'static str, idx: u32, variant: &'static str, v: &T) -> Result<S::Ok, S::Error> {
        self.0.serialize_newtype_variant(name, idx, variant, &FiniteValue(v))
    }
    fn serialize_seq(self, len: Option<usize>) -> Result<Self::SerializeSeq, S::Error> {
        self.0.serialize_seq(len).map(Finite)
    }
    fn serialize_tuple(self, len: usize) -> Result<Self::SerializeTuple, S::Error> {
        self.0.serialize_tuple(len).map(Finite)
    }
    fn serialize_tuple_struct(self, name: &'static str, len: usize) -> Result<Self::SerializeTupleStruct, S::Error> {
        self.0.serialize_tuple_struct(name, len).map(Finite)
    }
    fn serialize_tuple_variant(
        self,
        name: &'static str,
        idx: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeTupleVariant, S::Error> {
        self.0.serialize_tuple_variant(name, idx, variant, len).map(Finite)
    }
    fn serialize_map(self, len: Option<usize>) -> Result<Self::SerializeMap, S::Error> {
        self.0.serialize_map(len).map(Finite)
    }
    fn serialize_struct(self, name: &'static str, len: usize) -> Result<Self::SerializeStruct, S::Error> {
        self.0.serialize_struct(name, len).map(Finite)
    }
    fn serialize_struct_variant(
        self,
        name: &'static str,
        idx: u32,
        variant: &'static str,
        len: usize,
    ) -> Result<Self::SerializeStructVariant, S::Error> {
        self.0.serialize_struct_variant(name, idx, variant, len).map(Finite)
    }
    fn is_human_readable(&self) -> bool {
        self.0.is_human_readable()
    }
}

macro_rules! finite_elements {
    ($($trait:ident::$method:ident),* $(,)?) => {
        $(impl<S: serde::ser::$trait> serde::ser::$trait for Finite<S> {
            type Ok = S::Ok;
            type Error = S::Error;
            fn $method<T: ?Sized + Serialize>(&mut self, v: &T) -> Result<(), S::Error> {
                self.0.$method(&FiniteValue(v))
            }
            fn end(self) -> Result<S::Ok, S::Error> {
                self.0.end()
            }
        })*
    };
}

finite_elements!(
    SerializeSeq::serialize_element,
    SerializeTuple::serialize_element,
    SerializeTupleStruct::serialize_field,
    SerializeTupleVariant::serialize_field
);

impl<S: serde::ser::SerializeMap> serde::ser::SerializeMap for Finite<S> {
    type Ok = S::Ok;
    type Error = S::Error;
    fn serialize_key<T: ?Sized + Serialize>(&mut self, k: &T) -> Result<(), S::Error> {
        self.0.serialize_key(&FiniteValue(k))
    }
    fn serialize_value<T: ?Sized + Serialize>(&mut self, v: &T) -> Result<(), S::Error> {
        self.0.serialize_value(&FiniteValue(v))
    }
    fn end(self) -> Result<S::Ok, S::Error> {
        self.0.end()
    }
}

impl<S: serde::ser::SerializeStruct> serde::ser::SerializeStruct for Finite<S> {
    type Ok = S::Ok;
    type Error = S::Error;
    fn serialize_field<T: ?Sized + Serialize>(&mut self, key: &'static str, v: &T) -> Result<(), S::Error> {
        self.0.serialize_field(key, &FiniteValue(v))
    }
    fn skip_field(&mut self, key: &'static str) -> Result<(), S::Error> {
        self.0.skip_field(key)
    }
    fn end(self) -> Result<S::Ok, S::Error> {
        self.0.end()
    }
}

impl<S: serde::ser::SerializeStructVariant> serde::ser::SerializeStructVariant for Finite<S> {
    type Ok = S::Ok;
    type Error = S::Error;
    fn serialize_field<T: ?Sized + Serialize>(&mut self, key: &'static str, v: &T) -> Result<(), S::Error> {
        self.0.serialize_field(key, &FiniteValue(v))
    }
    fn skip_field(&mut self, key: &'static str) -> Result<(), S::Error> {
        self.0.skip_field(key)
    }
    fn end(self) -> Result<S::Ok, S::Error> {
        self.0.end()
    }
}

/// Serialize the document (without images) to the JSON value stored in `document.json`.
/// NaN and infinite numbers are written as `0`.
pub fn to_json(doc: &Document) -> Result<Value, FormatError> {
    {
        let compact = compact::CompactDocument::new(doc);
        let mut bytes = Vec::new();
        craft_figcraft_format::write_document_json(&FiniteValue(&compact), &native_image_index(doc), &mut bytes).map_err(io_err)?;
        serde_json::from_slice(&bytes).map_err(io_err)
    }
}

/// Write the document (without images) as `document.json` content to `w`.
/// NaN and infinite numbers are written as `0`.
pub fn write_json(doc: &Document, w: impl Write) -> Result<(), FormatError> {
    let compact = compact::CompactDocument::new(doc);
    craft_figcraft_format::write_document_json(&FiniteValue(&compact), &native_image_index(doc), w).map_err(io_err)
}

/// Parse `document.json` content.
pub fn from_json(text: &str) -> Result<(Document, Vec<String>), FormatError> {
    parse_json(text).map(|(doc, issues, _)| (doc, issues))
}

/// Parse `document.json` content; also returns its [`ImageIndex`]. The header is checked first
/// (a newer file is refused before its document is read), then the document is deserialized
/// straight from the text.
fn parse_json(text: &str) -> Result<(Document, Vec<String>, ImageIndex), FormatError> {
    parse_json_counting(text).map(|(doc, issues, images, _)| (doc, issues, images))
}

/// [`parse_json`], also counting the layers its repair removed.
fn parse_json_counting(text: &str) -> Result<(Document, Vec<String>, ImageIndex, usize), FormatError> {
    let (mut doc, header) = compact::parse_compact_document(text)?;
    let images = header.images.map(|hashes| hashes.into_iter().collect());
    let mut issues = doc.validate();
    let before = doc.node_count();
    if !issues.is_empty() {
        doc.repair();
    }
    let removed = before.saturating_sub(doc.node_count());
    // Reported, not repaired: the code stays as written for whoever fixes it.
    issues.extend(doc.shader_issues());
    Ok((doc, issues, images, removed))
}

pub(crate) fn io_err(e: impl std::fmt::Display) -> FormatError {
    FormatError::Io(e.to_string())
}

/// JSON compression for legacy Penpot test fixtures.
#[cfg(test)]
pub(crate) fn json_options() -> zip::write::SimpleFileOptions {
    zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).compression_level(Some(JSON_LEVEL))
}

/// `files` (name, bytes; a `/` in a name makes a folder) as one zip archive: several exports
/// delivered as a single download (#969).
pub fn zip_files<'a>(files: impl IntoIterator<Item = (&'a str, &'a [u8])>) -> Result<Vec<u8>, FormatError> {
    craft_figcraft_format::write_archive(files.into_iter().map(|(name, bytes)| craft_figcraft_format::Member {
        name,
        bytes,
        compression: craft_figcraft_format::Compression::Deflated,
    }))
    .map_err(io_err)
}

/// Write a `.figcraft` archive to bytes.
pub fn save_bytes(doc: &Document, thumbnail_png: Option<&[u8]>) -> Result<Vec<u8>, FormatError> {
    save_bytes_with_versions(doc, thumbnail_png, &[])
}

/// Write a `.figcraft` archive with a version history (oldest first) to bytes.
pub fn save_bytes_with_versions(doc: &Document, thumbnail_png: Option<&[u8]>, versions: &[Version]) -> Result<Vec<u8>, FormatError> {
    save_bytes_with_history(doc, thumbnail_png, versions, &[])
}

/// Write a `.figcraft` archive with a version history (oldest first) and branches to bytes.
pub fn save_bytes_with_history(
    doc: &Document,
    thumbnail_png: Option<&[u8]>,
    versions: &[Version],
    branches: &[Branch],
) -> Result<Vec<u8>, FormatError> {
    save_bytes_within(doc, thumbnail_png, versions, branches, document_limit)
}

/// [`save_bytes_with_history`] for a reader that takes documents up to `limit`.
pub(crate) fn save_bytes_within(
    doc: &Document,
    thumbnail_png: Option<&[u8]>,
    versions: &[Version],
    branches: &[Branch],
    limit: DocumentLimit,
) -> Result<Vec<u8>, FormatError> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    version_store::write_archive(&mut z, doc, thumbnail_png, versions, branches, None, limit)?;
    let bytes = z.finish().map_err(io_err)?.into_inner();
    read_back::check_document(std::io::Cursor::new(&bytes), bytes.len() as u64, limit)?;
    Ok(bytes)
}

/// Read a `.figcraft` archive (or bare JSON) from bytes. Returns the document and any repairs made.
pub fn load_bytes(bytes: &[u8]) -> Result<(Document, Vec<String>), FormatError> {
    load_bytes_with_versions(bytes).map(|l| (l.doc, l.issues))
}

/// Read a member from a foreign ZIP archive, refusing entries larger than `limit`.
#[cfg(test)]
pub(crate) fn read_member<R: Read + std::io::Seek>(z: &mut zip::ZipArchive<R>, name: &str, limit: u64) -> Result<Vec<u8>, FormatError> {
    let f = z.by_name(name).map_err(|e| FormatError::Corrupt(format!("{name}: {e}")))?;
    if f.size() > limit {
        return Err(FormatError::Corrupt(format!("{name} is too large")));
    }
    let mut data = Vec::new();
    f.take(limit.saturating_add(1)).read_to_end(&mut data).map_err(|e| FormatError::Corrupt(format!("{name}: {e}")))?;
    if data.len() as u64 > limit {
        return Err(FormatError::Corrupt(format!("{name} is too large")));
    }
    Ok(data)
}

/// The remaining archive-wide expansion budget while the app maps native records.
pub(crate) type Unpacked = ReadBudget;

/// Read a `.figcraft` archive (or bare JSON) with its version history.
pub fn load_bytes_with_versions(bytes: &[u8]) -> Result<Loaded, FormatError> {
    load_within(bytes, IMAGE_BUDGET)
}

/// [`load_bytes_with_versions`] reading at most `budget` of images.
pub(crate) fn load_within(bytes: &[u8], budget: ImageBudget) -> Result<Loaded, FormatError> {
    load_limited(bytes, budget, MAX_UNPACKED)
}

/// [`load_within`] unpacking at most `total` bytes from the archive, every area together.
pub(crate) fn load_limited(bytes: &[u8], budget: ImageBudget, total: u64) -> Result<Loaded, FormatError> {
    let trimmed = bytes.iter().position(|b| !b.is_ascii_whitespace()).and_then(|i| bytes.get(i));
    if trimmed == Some(&b'{') {
        let text = std::str::from_utf8(bytes).map_err(|e| FormatError::Corrupt(e.to_string()))?;
        let (doc, issues, _, removed) = parse_json_counting(text)?;
        return Ok(Loaded { issues, left_out: LeftOut { layers: removed, ..LeftOut::default() }, ..Loaded::from(doc) });
    }
    let mut z =
        craft_figcraft_format::Archive::open(bytes, craft_figcraft_format::ArchiveLimits { max_entries: u64::MAX, max_total_bytes: u64::MAX })
            .map_err(|e| FormatError::Corrupt(e.to_string()))?;
    // The raw zip handle only raw-copies version snapshots: skip parsing the central directory a
    // second time when the archive has no history (as the file-based path does).
    let has_history = z.contains("versions/index.json") || z.contains(BRANCH_INDEX);
    let mut raw = if has_history { zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok() } else { None };
    load_archive(&mut z, raw.as_mut(), budget, total, bytes.len() as u64)
}

fn load_archive<R: std::io::Read + std::io::Seek>(
    z: &mut impl craft_figcraft_format::NativeArchive,
    mut raw: Option<&mut zip::ZipArchive<R>>,
    budget: ImageBudget,
    total: u64,
    archive_len: u64,
) -> Result<Loaded, FormatError> {
    let packed = z.compressed_size("document.json").unwrap_or(0);
    let limit = document_limit(packed, archive_len);
    let mut unpacked = Unpacked::new(total);
    let text = String::from_utf8(unpacked.read(z, "document.json", limit)?).map_err(|e| FormatError::Corrupt(e.to_string()))?;
    let (mut doc, mut issues, own_images, removed) = parse_json_counting(&text)?;
    let ImagesRead { images, unread, past_budget } = read_images(z, own_images.as_ref(), budget, &mut unpacked);
    let mut left_out = LeftOut {
        layers: removed,
        images: report_lost_images(&mut issues, &unread, &past_budget, own_images.as_ref(), &images),
        ..LeftOut::default()
    };
    let images_past_budget = past_budget.len();
    doc.published = library_read(library::read(z, &images, &mut unpacked), &mut issues, &mut left_out);
    let mut budget = MAX_VERSION_BYTES;
    let (mut lost_versions, mut lost_branches) = (Vec::new(), Vec::new());
    let versions = read_versions(z, raw.as_deref_mut(), "versions", &images, &mut lost_versions, &mut budget, &mut unpacked);
    let branches = read_branches(z, raw, &images, &mut lost_branches, &mut unpacked);
    (left_out.versions, left_out.branches) = (lost_versions.len(), lost_branches.len());
    issues.extend(lost_versions.into_iter().chain(lost_branches));
    // Images only the version history or branches use stay with them.
    let branch_images =
        branches.iter().flat_map(|b| b.base.images.keys().chain(b.head.images.keys()).chain(b.versions.iter().flat_map(|v| v.images().keys())));
    let history_only: BTreeSet<&String> = versions
        .iter()
        .flat_map(|v| v.images().keys())
        .chain(branch_images)
        .filter(|h| own_images.as_ref().is_some_and(|o| !o.contains(*h)))
        .collect();
    doc.images = images.into_iter().filter(|(h, _)| !history_only.contains(h)).collect();
    restore_image_dimensions(&text, &mut doc.images)?;
    Ok(Loaded { doc, issues, versions, branches, images_past_budget, left_out, uncoloured_pages: false })
}

/// The archive's `images/` members by hash, within `budget`, and the ones that couldn't be read
/// with why. The document's own images (`own`) are read first, so a file past the budget loses
/// the images only its history uses before its own.
fn read_images(
    z: &mut impl craft_figcraft_format::NativeArchive,
    own: Option<&BTreeSet<String>>,
    budget: ImageBudget,
    unpacked: &mut Unpacked,
) -> ImagesRead {
    let mut hashes: Vec<String> =
        z.names().into_iter().filter_map(|n| n.strip_prefix("images/").map(str::to_owned)).filter(|h| !h.is_empty()).collect();
    hashes.sort_by_key(|h| !own.is_some_and(|o| o.contains(h)));
    let mut images = BTreeMap::new();
    let mut unread = Vec::new();
    // Member names that can't be real image keys (`../x`, `a/b`) are never read, so never written back.
    hashes.retain(|h| {
        let ok = ImageData::is_valid_key(h);
        if !ok {
            unread.push((h.clone(), FormatError::Corrupt("its name isn't a valid image hash".to_string())));
        }
        ok
    });
    let mut left = budget.bytes;
    let mut past_budget = BTreeSet::new();
    for (i, hash) in hashes.into_iter().enumerate() {
        let name = format!("images/{hash}");
        if i >= budget.images {
            past_budget.insert(hash.clone());
            unread.push((hash, FormatError::Corrupt(format!("the file has more than {} images", budget.images))));
            continue;
        }
        if z.declared_size(&name).is_some_and(|size| size > left) {
            let mb = budget.bytes / (1024 * 1024);
            past_budget.insert(hash.clone());
            unread.push((hash, FormatError::Corrupt(format!("the file's images together pass {mb} MB"))));
            continue;
        }
        // Past the file's total, an image is left out as one past the images' own budget: it stays
        // in the file, which can't then be saved over without losing it (#1313).
        if unpacked.exceeds_remaining(z, &name) {
            past_budget.insert(hash.clone());
            unread.push((hash, FormatError::Corrupt(unpacked.exhausted_message())));
            continue;
        }
        match unpacked.read(z, &name, left.min(MAX_MEMBER)) {
            Ok(data) => {
                left = left.saturating_sub(data.len() as u64);
                images.insert(hash, image_data(data));
            }
            Err(e) => unread.push((hash, e)),
        }
    }
    ImagesRead { images, unread, past_budget }
}

struct ImagesRead {
    images: BTreeMap<String, ImageData>,
    unread: Vec<(String, FormatError)>,
    past_budget: BTreeSet<String>,
}

/// Most lost images reported one by one (the rest as a count).
const MAX_IMAGE_ISSUES: usize = 20;

/// The library `read` came to, with what it lacks reported.
fn library_read(
    read: Result<Option<(PublishedLibrary, usize)>, FormatError>,
    issues: &mut Vec<String>,
    left_out: &mut LeftOut,
) -> Option<Arc<PublishedLibrary>> {
    match read {
        Ok(read) => {
            let (library, images) = read?;
            if images > 0 {
                issues.push(format!("images only the published library uses couldn't be read ({images}): saving this file again drops them"));
                left_out.images += images;
            }
            Some(Arc::new(library))
        }
        Err(e) => {
            issues.push(format!("the published library was skipped: {e}"));
            left_out.library += 1;
            None
        }
    }
}

/// Report the images that couldn't be read. Returns how many those are.
fn report_lost_images(
    issues: &mut Vec<String>,
    unread: &[(String, FormatError)],
    past_budget: &BTreeSet<String>,
    listed: Option<&BTreeSet<String>>,
    images: &BTreeMap<String, ImageData>,
) -> usize {
    let mut lost: Vec<String> = unread
        .iter()
        .map(|(hash, e)| {
            let why = match e {
                FormatError::Corrupt(m) | FormatError::Io(m) => m.clone(),
                FormatError::Newer(v) => format!("format version {v}"),
            };
            if past_budget.contains(hash) {
                format!("image {hash} couldn't be read ({why}): it is left out and stays in the file, which can't be saved over without losing it")
            } else {
                format!("image {hash} couldn't be read ({why}): it is left out, and saving this file again drops it")
            }
        })
        .collect();
    let unread_hashes: BTreeSet<&str> = unread.iter().map(|(h, _)| h.as_str()).collect();
    for hash in listed.into_iter().flatten() {
        if !images.contains_key(hash) && !unread_hashes.contains(hash.as_str()) {
            lost.push(format!("image {hash} is used by the file but its data is missing: it is left out, and saving this file again drops it"));
        }
    }
    let count = lost.len();
    let more = count.saturating_sub(MAX_IMAGE_ISSUES);
    lost.truncate(MAX_IMAGE_ISSUES);
    issues.extend(lost);
    if more > 0 {
        issues.push(format!("{more} more images couldn't be loaded"));
    }
    if cfg!(target_arch = "wasm32") {
        let desktop_formats: BTreeSet<_> =
            images.values().filter_map(|image| image.bytes().and_then(|bytes| desktop_image_format(&bytes))).map(|format| format.name()).collect();
        for format in desktop_formats {
            issues.push(format!("{format} images require the desktop app to display; their original data is preserved when saving"));
        }
    }
    count
}

/// The version history kept under `dir` in an archive (none when it has no index), keeping at
/// most `budget` compressed bytes of snapshots. Damaged entries are skipped and reported in
/// `lost`, one by one; nothing here fails the load.
fn read_versions<R: std::io::Read + std::io::Seek>(
    z: &mut impl craft_figcraft_format::NativeArchive,
    mut raw: Option<&mut zip::ZipArchive<R>>,
    dir: &str,
    images: &BTreeMap<String, ImageData>,
    lost: &mut Vec<String>,
    budget: &mut u64,
    unpacked: &mut Unpacked,
) -> Vec<Version> {
    let index_name = format!("{dir}/index.json");
    if !z.contains(&index_name) {
        return Vec::new();
    }
    let index = match unpacked
        .read(z, &index_name, MAX_VERSION_INDEX)
        .and_then(|b| craft_figcraft_format::read_version_index(&b).map_err(|e| FormatError::Corrupt(e.to_string())))
    {
        Ok(v) => v,
        Err(e) => {
            lost.push(format!("the version history was skipped: {e}"));
            return Vec::new();
        }
    };
    let mut out: Vec<Version> = Vec::new();
    for e in index.versions {
        if out.len() >= MAX_VERSIONS {
            lost.push(format!("only the first {MAX_VERSIONS} versions were kept"));
            break;
        }
        let id = e.id.as_str();
        if !is_valid_version_id(id) || out.iter().any(|v| v.id == id) {
            lost.push("a version with an invalid id was skipped".into());
            continue;
        }
        let member_name = format!("{dir}/{id}.json");
        // `budget` bounds what history keeps in RAM, and a loaded version stays compressed, so it
        // counts compressed bytes. Counting the inflated JSON (as before compressed storage)
        // skipped the newest snapshots of large files on open, and the next save then deleted
        // them for good. Each member is still inflated once here, within MAX_MEMBER and the
        // archive-wide `unpacked` limit, so a damaged version fails now.
        let packed = z.compressed_size(&member_name).unwrap_or(0);
        if packed > *budget {
            lost.push(format!("version `{id}` was skipped: the version history is over {MAX_VERSION_BYTES} bytes"));
            continue;
        }
        let json = match unpacked.read(z, &member_name, MAX_MEMBER) {
            Ok(j) => j,
            Err(err) => {
                lost.push(format!("version `{id}` was skipped: {err}"));
                continue;
            }
        };
        let version_images: BTreeMap<String, ImageData> = e.images.iter().filter_map(|h| images.get(h).map(|i| (h.clone(), i.clone()))).collect();
        // Keep the verified version compressed in RAM (raw-copied from the source archive when
        // available so we neither retain uncompressed JSON nor re-deflate on save).
        let stored = match raw.as_deref_mut().and_then(|r| version_store::StoredVersion::from_raw_zip(r, &member_name, version_images.clone())) {
            Some(s) => s,
            None => match version_store::StoredVersion::from_json_bytes(&json, version_images) {
                Ok(s) => s,
                Err(err) => {
                    lost.push(format!("version `{id}` was skipped: {err}"));
                    continue;
                }
            },
        };
        drop(json);
        // What stays in RAM is the stored archive (its ZIP headers, or a re-deflate in the
        // fallback, can exceed the member's size checked above): admit it only within budget.
        let kept = stored.compressed_len();
        if kept > *budget {
            lost.push(format!("version `{id}` was skipped: the version history is over {MAX_VERSION_BYTES} bytes"));
            continue;
        }
        *budget -= kept;
        out.push(Version {
            id: id.to_string(),
            name: clip(&e.name, MAX_VERSION_NAME),
            description: clip(&e.description, MAX_VERSION_DESCRIPTION),
            time: e.time,
            auto: e.auto,
            snapshot: Snapshot::Stored(stored),
        });
    }
    out
}

/// The branches of an archive (none when it has no index), parsed. Damaged entries are skipped and
/// reported in `lost`, one by one; nothing here fails the load.
fn read_branches<R: std::io::Read + std::io::Seek>(
    z: &mut impl craft_figcraft_format::NativeArchive,
    mut raw: Option<&mut zip::ZipArchive<R>>,
    images: &BTreeMap<String, ImageData>,
    lost: &mut Vec<String>,
    unpacked: &mut Unpacked,
) -> Vec<Branch> {
    if !z.contains(BRANCH_INDEX) {
        return Vec::new();
    }
    let index = match unpacked
        .read(z, BRANCH_INDEX, MAX_VERSION_INDEX)
        .and_then(|b| craft_figcraft_format::read_branch_index(&b).map_err(|e| FormatError::Corrupt(e.to_string())))
    {
        Ok(v) => v,
        Err(e) => {
            lost.push(format!("the branches were skipped: {e}"));
            return Vec::new();
        }
    };
    let mut out: Vec<Branch> = Vec::new();
    let mut budget = MAX_VERSION_BYTES;
    for e in index.branches {
        if out.len() >= MAX_BRANCHES {
            lost.push(format!("only the first {MAX_BRANCHES} branches were kept"));
            break;
        }
        let id = e.id.as_str();
        if !is_valid_version_id(id) || out.iter().any(|b| b.id == id) {
            lost.push("a branch with an invalid id was skipped".into());
            continue;
        }
        let mut snapshot = |part: &str, hashes: &[String]| -> Result<Arc<Document>, FormatError> {
            let json = unpacked.read(z, &format!("branches/{id}/{part}.json"), budget.min(MAX_MEMBER))?;
            budget = budget.saturating_sub(json.len() as u64);
            let text = std::str::from_utf8(&json).map_err(|e| FormatError::Corrupt(e.to_string()))?;
            let (mut doc, _) = from_json(text)?;
            doc.images = hashes.iter().filter_map(|h| images.get(h).map(|i| (h.clone(), i.clone()))).collect();
            restore_image_dimensions(text, &mut doc.images)?;
            Ok(Arc::new(doc))
        };
        let (base, head) = match (snapshot("base", &e.base_images), snapshot("head", &e.head_images)) {
            (Ok(b), Ok(h)) => (b, h),
            (Err(err), _) | (_, Err(err)) => {
                lost.push(format!("branch `{id}` was skipped: {err}"));
                continue;
            }
        };
        out.push(Branch {
            id: id.to_string(),
            name: clip(&e.name, MAX_VERSION_NAME),
            time: e.time,
            client: e.client,
            state: match e.state {
                NativeBranchState::Active => BranchState::Active,
                NativeBranchState::Merged => BranchState::Merged,
                NativeBranchState::Archived => BranchState::Archived,
            },
            versions: read_versions(z, raw.as_deref_mut(), &format!("branches/{id}/versions"), images, lost, &mut budget, unpacked),
            base,
            head,
        });
    }
    out
}

/// Save atomically: stream to a sibling staging file next to `path`, then rename over it.
#[cfg(not(target_arch = "wasm32"))]
pub fn save_file(doc: &Document, path: &std::path::Path, thumbnail_png: Option<&[u8]>) -> Result<(), FormatError> {
    save_file_with_history(doc, path, thumbnail_png, &[], &[], &[], || Ok(()))?;
    Ok(())
}

/// Write `bytes` to `path` through a staging file and one atomic rename, so a reader of `path`
/// sees either the previous file or the complete new one, never a partial write. The staging file
/// is a uniquely named sibling (`<path>.tmp-figcraft-<process id>-<counter>`) created exclusively
/// (`create_new`) and written through its own handle: a file or symlink that already exists at a
/// staging name is never truncated or followed, and separate writers (also of separate processes)
/// never share a staging file. On failure only the staging file this call created is removed, and
/// `path` is replaced only on success. The rename replaces an existing destination on every
/// platform (`std::fs::rename` uses `MoveFileEx` with `MOVEFILE_REPLACE_EXISTING` on Windows).
/// (No `sync_all` yet: nothing around here promises durability across a power cut.)
#[cfg(not(target_arch = "wasm32"))]
pub fn write_file_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

    static STAGING: AtomicU64 = AtomicU64::new(0);
    // Three tries at a fresh name: the counter is unique within this process, so only a leftover
    // of a dead process that now shares our process id can collide, and the next counter won't.
    for _ in 0..3 {
        let mut name = path.as_os_str().to_os_string();
        name.push(format!(".tmp-figcraft-{}-{}", std::process::id(), STAGING.fetch_add(1, Relaxed)));
        let tmp = std::path::PathBuf::from(name);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(mut file) => {
                // The replacement keeps the destination's permissions from the start, so a private
                // file's content is never readable under default ones (the open handle still writes).
                if let Ok(old) = std::fs::metadata(path) {
                    let _ = file.set_permissions(old.permissions());
                }
                if let Err(e) = file.write_all(bytes) {
                    let _ = std::fs::remove_file(&tmp);
                    return Err(e);
                }
                return match std::fs::rename(&tmp, path) {
                    Ok(()) => Ok(()),
                    // Leave nothing behind when the file can't take its place.
                    Err(e) => {
                        let _ = std::fs::remove_file(&tmp);
                        Err(e)
                    }
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "no free staging name next to the file"))
}

/// Extract `(hash -> (width, height))` from the `imageIndex` array in `document.json` without
/// deserializing the rest of the document.
#[cfg(not(target_arch = "wasm32"))]
fn read_image_index_dims(text: &str) -> BTreeMap<String, (u32, u32)> {
    #[derive(Deserialize)]
    struct Entry {
        #[serde(default)]
        hash: String,
        #[serde(default)]
        width: u32,
        #[serde(default)]
        height: u32,
    }
    struct MapVisitor;
    impl<'de> serde::de::Visitor<'de> for MapVisitor {
        type Value = BTreeMap<String, (u32, u32)>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("a FigCraft document object")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(self, mut m: A) -> Result<Self::Value, A::Error> {
            let mut dims = BTreeMap::new();
            while let Some(k) = m.next_key::<String>()? {
                if k == "imageIndex" {
                    if let Ok(entries) = m.next_value::<Vec<Entry>>() {
                        for e in entries {
                            if !e.hash.is_empty() {
                                dims.insert(e.hash, (e.width, e.height));
                            }
                        }
                    }
                } else {
                    m.next_value::<serde::de::IgnoredAny>()?;
                }
            }
            Ok(dims)
        }
    }
    struct OnlyDims(BTreeMap<String, (u32, u32)>);
    impl<'de> Deserialize<'de> for OnlyDims {
        fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
            d.deserialize_map(MapVisitor).map(Self)
        }
    }
    serde_json::from_str::<OnlyDims>(text).map(|d| d.0).unwrap_or_default()
}

/// Lightweight `NativeArchive` adapter around an owned `craft_zip::SeekableArchive<File>` so the
/// metadata pass can share the same open file handle that is then handed to [`ZipImageStore`].
#[cfg(not(target_arch = "wasm32"))]
struct LocalZipArchive(craft_zip::SeekableArchive<std::fs::File>);

#[cfg(not(target_arch = "wasm32"))]
impl craft_figcraft_format::NativeArchive for LocalZipArchive {
    fn contains(&self, name: &str) -> bool {
        self.0.contains(name)
    }
    fn names(&self) -> Vec<String> {
        self.0.names().map(std::borrow::Cow::into_owned).collect()
    }
    fn declared_size(&mut self, name: &str) -> Option<u64> {
        self.0.declared_size(name)
    }
    fn compressed_size(&mut self, name: &str) -> Option<u64> {
        self.0.compressed_size(name)
    }
    fn read_member(&mut self, name: &str, max_bytes: u64) -> Result<Option<Vec<u8>>, craft_zip::Error> {
        self.0.read(name, max_bytes)
    }
}

/// Whether `file` is a native `.figcraft` ZIP archive (contains `document.json` and is not a
/// `.fig` or `.sketch` ZIP). Rewinds `file` to the start before returning.
#[cfg(not(target_arch = "wasm32"))]
pub fn is_native_archive_file(file: &mut std::fs::File) -> Result<bool, FormatError> {
    file.seek(SeekFrom::Start(0)).map_err(io_err)?;
    let mut magic = [0u8; 4];
    let n = file.read(&mut magic).map_err(io_err)?;
    file.seek(SeekFrom::Start(0)).map_err(io_err)?;
    if n < 4 || &magic != b"PK\x03\x04" {
        return Ok(false);
    }
    let is_native = match craft_zip::SeekableArchive::open(&mut *file, image_store::SEEKABLE_ARCHIVE_LIMITS) {
        Ok(archive) => archive.contains("document.json") && !archive.contains("canvas.fig") && !archive.contains("meta.json"),
        Err(_) => false,
    };
    file.seek(SeekFrom::Start(0)).map_err(io_err)?;
    Ok(is_native)
}

/// Read a `.figcraft` file from disk, indexing all `images/` members lazily through a bounded
/// encoded-byte LRU cache so archives with >4 GiB of images open without dropping images or
/// loading them all into memory (#1313).
#[cfg(not(target_arch = "wasm32"))]
pub fn load_file_with_versions(path: &std::path::Path) -> Result<Loaded, FormatError> {
    let file = std::fs::File::open(path).map_err(|e| FormatError::Io(format!("{}: {e}", path.display())))?;
    let archive_len = file.metadata().map_err(|e| FormatError::Io(format!("{}: {e}", path.display())))?.len();
    load_file_from(path, file, archive_len, DEFAULT_ENCODED_CACHE_BYTES)
}

/// [`load_file_with_versions`] from an already-opened file handle with a custom encoded-byte
/// LRU cache budget.
#[cfg(not(target_arch = "wasm32"))]
pub fn load_file_from(path: &std::path::Path, mut file: std::fs::File, archive_len: u64, cache_bytes: u64) -> Result<Loaded, FormatError> {
    file.seek(SeekFrom::Start(0)).map_err(|e| FormatError::Io(format!("{}: {e}", path.display())))?;
    let mut first = None;
    let mut chunk = [0u8; 8192];
    loop {
        let count = file.read(&mut chunk).map_err(|e| FormatError::Io(format!("{}: {e}", path.display())))?;
        if count == 0 {
            break;
        }
        if let Some(byte) = chunk[..count].iter().copied().find(|byte| !byte.is_ascii_whitespace()) {
            first = Some(byte);
            break;
        }
    }
    file.seek(SeekFrom::Start(0)).map_err(|e| FormatError::Io(format!("{}: {e}", path.display())))?;
    if first == Some(b'{') {
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes).map_err(|e| FormatError::Io(format!("{}: {e}", path.display())))?;
        return load_bytes_with_versions(&bytes);
    }
    // The raw version copy reads a duplicate of this handle, never `path` again: reopening by
    // name could reach a different file if one is renamed over `path` meanwhile. The duplicate
    // shares the cursor, which is safe because both readers seek to an absolute offset before
    // each member and never read members interleaved.
    let raw_file = file.try_clone().ok();
    let archive = craft_zip::SeekableArchive::open(file, image_store::SEEKABLE_ARCHIVE_LIMITS).map_err(|e| FormatError::Corrupt(e.to_string()))?;
    let z = LocalZipArchive(archive);
    load_archive_lazy(path, z, raw_file, MAX_UNPACKED, archive_len, cache_bytes)
}

#[cfg(not(target_arch = "wasm32"))]
fn verify_zip_member_bounded(
    archive: &mut craft_zip::SeekableArchive<std::fs::File>,
    name: &str,
    max_bytes: u64,
    buf: &mut [u8],
) -> Result<u64, FormatError> {
    let Some(mut entry) = archive.open_entry(name, max_bytes).map_err(|e| FormatError::Corrupt(e.to_string()))? else {
        return Err(FormatError::Corrupt(format!("{name} is missing")));
    };
    let mut total: u64 = 0;
    loop {
        let n = entry.read(buf).map_err(|e| FormatError::Corrupt(e.to_string()))?;
        if n == 0 {
            break;
        }
        total = total.saturating_add(n as u64);
        if total > max_bytes {
            return Err(FormatError::Corrupt(format!("{name} is too large")));
        }
    }
    Ok(total)
}

#[cfg(not(target_arch = "wasm32"))]
fn load_archive_lazy(
    path: &std::path::Path,
    mut z: LocalZipArchive,
    raw_file: Option<std::fs::File>,
    total: u64,
    archive_len: u64,
    cache_bytes: u64,
) -> Result<Loaded, FormatError> {
    use craft_figcraft_format::NativeArchive as _;

    let packed = z.compressed_size("document.json").unwrap_or(0);
    let limit = document_limit(packed, archive_len);
    let mut unpacked = Unpacked::new(total);
    let text = String::from_utf8(unpacked.read(&mut z, "document.json", limit)?).map_err(|e| FormatError::Corrupt(e.to_string()))?;
    let (mut doc, mut issues, own_images, removed) = parse_json_counting(&text)?;
    let index_dims = read_image_index_dims(&text);

    // Stream-verify each image member's ZIP integrity and actual unpacked size using one reusable
    // 64 KiB scratch buffer (zero image bytes retained in RAM), so damaged members are caught and
    // reported on open just like the eager loader.
    // (hash, unpacked size, verified on open). Verification shares the eager loader's archive-wide
    // expansion limit; members past it open unverified and are bounded per read when used.
    let mut member_entries: Vec<(String, u64, bool)> = Vec::new();
    let mut verify_left = total.saturating_sub(text.len() as u64);
    let mut unread: Vec<(String, FormatError)> = Vec::new();
    let mut hashes: Vec<String> =
        z.names().into_iter().filter_map(|n| n.strip_prefix("images/").map(str::to_owned)).filter(|h| !h.is_empty()).collect();
    hashes.sort_by_key(|h| !own_images.as_ref().is_some_and(|o| o.contains(h)));
    let mut past_budget: BTreeSet<String> = BTreeSet::new();
    let mut verify_buf = vec![0u8; 64 * 1024];
    for hash in hashes {
        if !ImageData::is_valid_key(&hash) {
            unread.push((hash, FormatError::Corrupt("its name isn't a valid image hash".to_string())));
            continue;
        }
        if member_entries.len() >= IMAGE_BUDGET.images {
            past_budget.insert(hash.clone());
            unread.push((hash, FormatError::Corrupt(format!("the file has more than {} images", IMAGE_BUDGET.images))));
            continue;
        }
        let name = format!("images/{hash}");
        let declared = z.declared_size(&name).unwrap_or(0);
        if declared > MAX_MEMBER {
            unread.push((hash, FormatError::Corrupt(format!("{name} is too large"))));
            continue;
        }
        if declared > verify_left {
            member_entries.push((hash, declared, false));
            continue;
        }
        match verify_zip_member_bounded(&mut z.0, &name, MAX_MEMBER, &mut verify_buf) {
            Ok(actual_len) => {
                verify_left = verify_left.saturating_sub(actual_len);
                member_entries.push((hash, actual_len, true));
            }
            Err(e) => unread.push((hash, e)),
        }
    }

    // Read library, version history, and branches while the archive is still in `z`.
    let placeholder_keys: BTreeMap<String, ImageData> =
        member_entries.iter().map(|(h, _, _)| (h.clone(), ImageData::new(Arc::new(Vec::new()), 0, 0))).collect();
    let mut left_out = LeftOut { layers: removed, ..LeftOut::default() };
    doc.published = library_read(library::read(&mut z, &placeholder_keys, &mut unpacked), &mut issues, &mut left_out);

    let mut ver_budget = MAX_VERSION_BYTES;
    let has_history = z.contains("versions/index.json") || z.contains(BRANCH_INDEX);
    let mut raw = if has_history { raw_file.and_then(|f| zip::ZipArchive::new(f).ok()) } else { None };
    let (mut lost_versions, mut lost_branches) = (Vec::new(), Vec::new());
    let mut versions = read_versions(&mut z, raw.as_mut(), "versions", &placeholder_keys, &mut lost_versions, &mut ver_budget, &mut unpacked);
    let mut branches = read_branches(&mut z, raw.as_mut(), &placeholder_keys, &mut lost_branches, &mut unpacked);
    (left_out.versions, left_out.branches) = (lost_versions.len(), lost_branches.len());
    issues.extend(lost_versions.into_iter().chain(lost_branches));
    // Drop the temporary raw-copy handle before handing `z.0` to ZipImageStore so Windows never
    // holds a second open handle to `path` across in-place renames.
    drop(raw);

    // Hand the already-open ZipArchive<File> straight to ZipImageStore (zero double open, no TOCTOU).
    let store: Arc<dyn figcraft_doc::ImageLoader> = ZipImageStore::new(path.to_path_buf(), z.0, cache_bytes);

    let mut images: BTreeMap<String, ImageData> = BTreeMap::new();
    for (hash, declared, verified) in member_entries {
        let (w, h) = match index_dims.get(&hash).copied() {
            Some((w, h)) if w > 0 && h > 0 => (w, h),
            _ if verified => store.load(&hash).and_then(|b| stored_dimensions(&b).ok()).unwrap_or((0, 0)),
            _ => (0, 0),
        };
        images.insert(hash.clone(), ImageData::lazy(hash, declared, w, h, Arc::clone(&store)));
    }
    let images_past_budget = past_budget.len();
    left_out.images += report_lost_images(&mut issues, &unread, &past_budget, own_images.as_ref(), &images);

    // Replace placeholder image entries in versions and branches with the real lazy ImageData handles.
    let rebind_map = |map: &mut BTreeMap<String, ImageData>| {
        for (h, slot) in map.iter_mut() {
            if let Some(real) = images.get(h) {
                let (prev_w, prev_h) = (slot.width, slot.height);
                *slot = real.clone();
                if slot.width == 0 && slot.height == 0 {
                    slot.width = prev_w;
                    slot.height = prev_h;
                }
            }
        }
    };
    for v in &mut versions {
        if let Snapshot::Stored(stored) = &mut v.snapshot {
            rebind_map(&mut stored.images);
        }
    }
    for b in &mut branches {
        rebind_map(&mut Arc::make_mut(&mut b.base).images);
        rebind_map(&mut Arc::make_mut(&mut b.head).images);
        for v in &mut b.versions {
            if let Snapshot::Stored(stored) = &mut v.snapshot {
                rebind_map(&mut stored.images);
            }
        }
    }

    let branch_images =
        branches.iter().flat_map(|b| b.base.images.keys().chain(b.head.images.keys()).chain(b.versions.iter().flat_map(|v| v.images().keys())));
    let history_only: BTreeSet<&String> = versions
        .iter()
        .flat_map(|v| v.images().keys())
        .chain(branch_images)
        .filter(|h| own_images.as_ref().is_some_and(|o| !o.contains(*h)))
        .collect();
    doc.images = images.into_iter().filter(|(h, _)| !history_only.contains(h)).collect();
    restore_image_dimensions(&text, &mut doc.images)?;
    Ok(Loaded { doc, issues, versions, branches, images_past_budget, left_out, uncoloured_pages: false })
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load_file(path: &std::path::Path) -> Result<(Document, Vec<String>), FormatError> {
    load_file_with_versions(path).map(|l| (l.doc, l.issues))
}

#[cfg(test)]
mod branch_tests;
#[cfg(test)]
mod compact_tests;
#[cfg(test)]
mod dtcg_tests;
#[cfg(test)]
mod guides_tests;
#[cfg(test)]
mod image_budget_tests;
#[cfg(test)]
mod image_tests;
#[cfg(test)]
mod images_beside_tests;
#[cfg(test)]
mod jpeg_tests;
#[cfg(test)]
mod large_tests;
#[cfg(test)]
mod lazy_image_tests;
#[cfg(test)]
mod raw_gate_tests;
#[cfg(test)]
mod staging_tests;
#[cfg(test)]
mod streaming_tests;
#[cfg(test)]
mod thumbnail_tests;
#[cfg(test)]
mod unpacked_total_tests;
#[cfg(test)]
mod version_tests;
#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "video_web.rs"]
mod video_web_stub;

#[cfg(test)]
mod tests {
    use super::*;
    use figcraft_doc::NodeKind;

    fn png() -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(3, 2, image::Rgba([255, 0, 0, 255]));
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    #[test]
    fn roundtrip_with_images() {
        let mut d = Document::new("My file");
        let p = d.first_page().unwrap();
        d.create(p, NodeKind::Rectangle, "R", 1.0, 2.0, 3.0, 4.0).unwrap();
        let (hash, w, h) = add_image(&mut d, png()).unwrap();
        assert_eq!((w, h), (3, 2));
        let bytes = save_bytes(&d, None).unwrap();
        let (back, issues) = load_bytes(&bytes).unwrap();
        assert!(issues.is_empty());
        assert_eq!(back.name, "My file");
        assert_eq!(back.node_count(), d.node_count());
        assert!(back.images.contains_key(&hash));
        // Bare JSON opens too.
        let json = serde_json::to_vec(&to_json(&d).unwrap()).unwrap();
        assert!(load_bytes(&json).is_ok());
    }

    #[test]
    fn native_roundtrip_preserves_dimensions_when_the_codec_cannot_be_probed() {
        // Original opaque fixture models an image whose codec is unavailable in this build.
        let mut doc = Document::new("Unavailable codec");
        let hash = "ab".repeat(32);
        let original = ImageData::new(Arc::new(b"original opaque image fixture".to_vec()), 731, 419);
        doc.images.insert(hash.clone(), original.clone());
        let (reopened, _) = load_bytes(&save_bytes(&doc, None).unwrap()).unwrap();
        let (saved_again, _) = load_bytes(&save_bytes(&reopened, None).unwrap()).unwrap();
        let actual = &saved_again.images[&hash];
        assert_eq!(actual.bytes(), original.bytes());
        assert_eq!((actual.width, actual.height), (original.width, original.height));
        let versions = [Version::new("v1", "Original", "", 1, Arc::new(doc))];
        let current = Document::new("Current");
        let loaded = load_bytes_with_versions(&save_bytes_with_versions(&current, None, &versions).unwrap()).unwrap();
        let snapshot = loaded.versions[0].document().unwrap();
        let historical = &snapshot.images[&hash];
        assert_eq!(historical.bytes(), original.bytes());
        assert_eq!((historical.width, historical.height), (original.width, original.height));
    }

    #[test]
    fn non_finite_numbers_are_saved_as_zero() {
        let mut d = Document::new("NaN");
        let p = d.first_page().unwrap();
        let r = d.create(p, NodeKind::Rectangle, "R", 1.0, 2.0, 3.0, 4.0).unwrap();
        assert!(save_bytes(&d, None).is_ok());
        d.get_mut(r).unwrap().width = f64::NAN;
        d.get_mut(r).unwrap().opacity = f32::INFINITY;
        // Saving never fails; non-finite numbers are written as 0 and the file reopens.
        let bytes = save_bytes(&d, None).unwrap();
        let (back, _) = load_bytes(&bytes).unwrap();
        assert_eq!(back.node_count(), d.node_count());
        let n = back.get(r).unwrap();
        assert_eq!(n.width, 0.0);
        assert_eq!(n.opacity, 0.0);
        assert_eq!(n.height, 4.0);
        let mut out = Vec::new();
        write_json(&d, &mut out).unwrap();
        let (back, _) = from_json(std::str::from_utf8(&out).unwrap()).unwrap();
        let n = back.get(r).unwrap();
        assert_eq!(n.width, 0.0);
        assert_eq!(n.opacity, 0.0);
        assert_eq!(n.height, 4.0);
        let v = to_json(&d).unwrap();
        let (back, _) = from_json(&v.to_string()).unwrap();
        let n = back.get(r).unwrap();
        assert_eq!(n.width, 0.0);
        assert_eq!(n.opacity, 0.0);
        assert_eq!(n.height, 4.0);
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(load_bytes(b"not a zip").is_err());
        assert!(load_bytes(b"{\"nope\":1}").is_err());
        assert!(matches!(load_bytes(b"{\"version\":999}"), Err(FormatError::Newer(999))));
        assert!(add_image(&mut Document::new("x"), b"zzz".to_vec()).is_err());
    }

    #[test]
    fn shader_code_that_cant_be_drawn_is_reported_on_open_and_kept() {
        use figcraft_doc::{Effect, EffectKind, Shader, ShaderPattern};
        let mut d = Document::new("shaders");
        let p = d.first_page().unwrap();
        let long = vec!["x"; 300].join(" + ");
        let mut layers = Vec::new();
        for (name, source) in [("Typo", "sin(x"), ("Long", long.as_str()), ("Fine", "fract(x)")] {
            let r = d.create(p, NodeKind::Rectangle, name, 0.0, 0.0, 10.0, 10.0).unwrap();
            let s = Shader { pattern: ShaderPattern::Code, source: source.into(), ..Shader::default() };
            d.get_mut(r).unwrap().effects = vec![Effect { kind: EffectKind::Shader(s), visible: true }];
            layers.push(r);
        }
        let (back, issues) = load_bytes(&save_bytes(&d, None).unwrap()).unwrap();
        assert_eq!(issues.len(), 2, "{issues:?}");
        assert!(issues.iter().any(|i| i.contains("“Typo”") && i.contains("character 5")), "{issues:?}");
        assert!(issues.iter().any(|i| i.contains("“Long”") && i.contains("steps for every pixel")), "{issues:?}");
        // The code is kept as written.
        let sources: Vec<&str> = layers
            .iter()
            .filter_map(|r| back.node(*r))
            .flat_map(|n| &n.effects)
            .filter_map(|e| if let EffectKind::Shader(s) = &e.kind { Some(s.source.as_str()) } else { None })
            .collect();
        assert!(sources.contains(&"sin(x") && sources.contains(&long.as_str()), "{sources:?}");
    }
}
