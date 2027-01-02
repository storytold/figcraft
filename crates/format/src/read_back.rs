//! Whether a written file is within what reading takes of one. The writer limits only the document, and
//! the reader leaves out what passes its limits, so a file kept in place of an older one is checked
//! first. The sizes come from the archive's directory: nothing is unpacked.

use std::io::{Read, Seek};

use figcraft_doc::ImageData;

use crate::{
    FormatError, IMAGE_BUDGET, ImageBudget, MAX_BRANCHES, MAX_MEMBER, MAX_UNPACKED, MAX_VERSION_BYTES, MAX_VERSION_INDEX, MAX_VERSIONS,
    document_limit, io_err,
};

/// The most the ZIP a version is kept in after reading adds to its compressed bytes.
const VERSION_ZIP_BYTES: u64 = 256;

/// What reading takes of one file.
#[derive(Clone, Copy)]
struct Limits {
    images: ImageBudget,
    /// Everything unpacked, together.
    total: u64,
    /// The index of a version history, or of the branches.
    index: u64,
    /// The versions' compressed bytes; for the branches together, their unpacked documents too.
    history: u64,
}

const LIMITS: Limits = Limits { images: IMAGE_BUDGET, total: MAX_UNPACKED, index: MAX_VERSION_INDEX, history: MAX_VERSION_BYTES };

/// Why a document isn't written: reading would refuse it.
pub(crate) const TOO_LARGE: &str = "the document is too large for a .figcraft file: it could not be opened again";

/// Whether a save failed because the document is too large to be opened again: until it changes,
/// another try fails too.
pub fn is_too_large(error: &FormatError) -> bool {
    matches!(error, FormatError::Io(why) if why == TOO_LARGE)
}

/// The most a document may unpack to, given its packed size and that of the archive:
/// [`document_limit`], or a smaller one for tests.
pub type DocumentLimit = fn(u64, u64) -> u64;

/// The most a document may unpack to in any archive: what writing one stops at.
pub(crate) fn largest_document(limit: DocumentLimit) -> u64 {
    limit(u64::MAX, u64::MAX)
}

/// Fail unless reading takes the document of the `archive` just written, `len` bytes long: it may
/// only unpack in proportion to its packed size.
pub(crate) fn check_document(archive: impl Read + Seek, len: u64, limit: DocumentLimit) -> Result<(), FormatError> {
    let mut z = zip::ZipArchive::new(archive).map_err(io_err)?;
    let document = z.by_name("document.json").map_err(io_err)?;
    if document.size() > limit(document.compressed_size(), len) {
        return Err(FormatError::Io(TOO_LARGE.to_owned()));
    }
    Ok(())
}

/// Whether [`load_bytes_with_versions`](crate::load_bytes_with_versions) would read all of the
/// archive `bytes`, as [`save_bytes_with_history`](crate::save_bytes_with_history) made it.
pub fn reads_in_full(bytes: &[u8]) -> bool {
    is_within(bytes, LIMITS)
}

/// How many there are of something and what they take.
#[derive(Default)]
struct Sum(usize, u64);

impl Sum {
    fn add(&mut self, bytes: u64) {
        self.0 += 1;
        self.1 = self.1.saturating_add(bytes);
    }
}

fn is_within(bytes: &[u8], limits: Limits) -> bool {
    let no_limits = craft_figcraft_format::ArchiveLimits { max_entries: u64::MAX, max_total_bytes: u64::MAX };
    let Ok(mut archive) = craft_figcraft_format::Archive::open(bytes, no_limits) else { return false };
    let names: Vec<String> = archive.names().map(std::borrow::Cow::into_owned).collect();
    let (mut total, mut images, mut library_images, mut versions, mut branches) =
        (Sum::default(), Sum::default(), Sum::default(), Sum::default(), Sum::default());
    let mut versions_of = std::collections::BTreeMap::<&str, usize>::new();
    for name in &names {
        let (Some(size), Some(packed)) = (archive.declared_size(name), archive.compressed_size(name)) else { return false };
        let limit = match name.split('/').collect::<Vec<_>>()[..] {
            // Never read.
            ["thumbnail.png"] => continue,
            ["document.json"] => document_limit(packed, bytes.len() as u64),
            ["versions" | "branches", "index.json"] | ["branches", _, "versions", "index.json"] => limits.index,
            ["images", key] if ImageData::is_valid_key(key) => {
                images.add(size);
                MAX_MEMBER
            }
            ["images", ..] => return false,
            ["library", "manifest.json"] => craft_figcraft_format::library::MAX_MANIFEST_BYTES,
            ["library", "images", _] => {
                library_images.add(size);
                MAX_MEMBER
            }
            ["versions", _] => {
                versions.add(packed.saturating_add(VERSION_ZIP_BYTES));
                MAX_MEMBER
            }
            ["branches", branch, "versions", _] => {
                *versions_of.entry(branch).or_default() += 1;
                branches.1 = branches.1.saturating_add(packed).saturating_add(VERSION_ZIP_BYTES);
                MAX_MEMBER
            }
            ["branches", _, _] => {
                branches.add(size);
                MAX_MEMBER
            }
            _ => MAX_MEMBER,
        };
        if size > limit {
            return false;
        }
        total.add(size);
    }
    total.1 <= limits.total
        && images.0 <= limits.images.images
        && images.1 <= limits.images.bytes
        && library_images.1 <= craft_figcraft_format::library::MAX_IMAGE_BYTES
        && versions.0 <= MAX_VERSIONS
        && versions.1 <= limits.history
        && versions_of.values().all(|count| *count <= MAX_VERSIONS)
        // Each has a base and a head.
        && branches.0 <= 2 * MAX_BRANCHES
        && branches.1 <= limits.history
}

#[cfg(test)]
#[path = "read_back_tests.rs"]
mod tests;
