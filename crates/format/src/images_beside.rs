//! `.figcraft` archives whose images are kept beside them, for copies written again and again
//! (the desktop app's recovery copies, #3180).
//!
//! [`save_bytes_images_beside`] writes the archive without the images whose keys are content
//! hashes ([`ImageData::claims_content_hash`]) and lists their member names in
//! [`IMAGES_BESIDE`] (`{"images": ["images/<sha256>", "library/images/<sha256>"]}`). The writer
//! keeps those images elsewhere, once each, however often the archive is written again.
//! [`join_images_beside`] puts them back: the result is the archive the plain save writes, and
//! opens like any other. An image that isn't found, or whose bytes don't match its hash, is left
//! out (the file reports it missing when it opens). Images past what a file may hold
//! ([`IMAGE_BUDGET`]) are not put back: the join fails instead, and the copy stays as it is.
//!
//! The list is an entry of its own: a reader that doesn't know it opens the archive without the
//! images it lists.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Seek, Write};

use figcraft_doc::{Document, ImageData};
use serde::{Deserialize, Serialize};
use zip::{ZipArchive, ZipWriter};

use crate::{Branch, FormatError, IMAGE_BUDGET, ImageBudget, MAX_VERSION_INDEX, Version, io_err, version_store};

/// The entry listing the members kept beside the archive.
pub const IMAGES_BESIDE: &str = "recovery/images.json";

#[derive(Serialize, Deserialize)]
struct List {
    images: Vec<String>,
}

/// An archive written without its content-addressed images, and those images.
pub struct ImagesBeside {
    /// The archive: every member but the images kept beside it, which [`IMAGES_BESIDE`] lists.
    pub archive: Vec<u8>,
    /// The images kept beside it, by key (their content hash).
    pub images: BTreeMap<String, ImageData>,
}

/// [`save_bytes_with_history`](crate::save_bytes_with_history) (without a thumbnail) with the
/// images keyed by content hash kept out of the archive. A document without such images gets
/// the plain archive, with no list.
pub fn save_bytes_images_beside(doc: &Document, versions: &[Version], branches: &[Branch]) -> Result<ImagesBeside, FormatError> {
    save_mode(doc, versions, branches, false)
}

/// Private recovery retains remote descriptors while local originals stay beside the copy.
pub fn save_recovery_bytes_images_beside(doc: &Document, versions: &[Version], branches: &[Branch]) -> Result<ImagesBeside, FormatError> {
    save_mode(doc, versions, branches, true)
}

fn save_mode(doc: &Document, versions: &[Version], branches: &[Branch], recovery: bool) -> Result<ImagesBeside, FormatError> {
    let mut kept = BTreeMap::new();
    let mut z = ZipWriter::new(std::io::Cursor::new(Vec::new()));
    if recovery {
        version_store::write_recovery_archive_beside(&mut z, doc, versions, branches, &mut kept)?;
    } else {
        version_store::write_archive(&mut z, doc, None, versions, branches, Some(&mut kept))?;
    }
    if !kept.is_empty() {
        let list = serde_json::to_vec(&List { images: kept.keys().cloned().collect() }).map_err(io_err)?;
        version_store::write_deflated_bytes(&mut z, IMAGES_BESIDE, &list)?;
    }
    let archive = z.finish().map_err(io_err)?.into_inner();
    let images = kept.into_iter().filter_map(|(name, img)| Some((image_member_key(&name)?.to_string(), img))).collect();
    Ok(ImagesBeside { archive, images })
}

/// Write `copy` to `out` with the images it lists put back, each read with `image(hash)`.
/// Returns the hashes of the listed images that were left out because `image` doesn't have them
/// or their bytes don't hash to their key; `None`, writing nothing, when `copy` has no list (it
/// holds its images itself). List entries that don't name an image member are skipped.
///
/// The images put back stay within [`IMAGE_BUDGET`], what a file may hold that opens: past it,
/// this fails, and what was written to `out` is to be thrown away.
pub fn join_images_beside<R: Read + Seek, W: Write + Seek>(
    copy: R,
    image: impl FnMut(&str) -> Option<Vec<u8>>,
    out: W,
) -> Result<Option<Vec<String>>, FormatError> {
    join_within(copy, image, out, IMAGE_BUDGET)
}

/// [`join_images_beside`] putting back at most `budget` of images.
pub(crate) fn join_within<R: Read + Seek, W: Write + Seek>(
    copy: R,
    mut image: impl FnMut(&str) -> Option<Vec<u8>>,
    out: W,
    budget: ImageBudget,
) -> Result<Option<Vec<String>>, FormatError> {
    let mut source = ZipArchive::new(copy).map_err(|e| FormatError::Corrupt(e.to_string()))?;
    let list = match source.by_name(IMAGES_BESIDE) {
        Ok(entry) => {
            let mut bytes = Vec::new();
            entry.take(MAX_VERSION_INDEX.saturating_add(1)).read_to_end(&mut bytes).map_err(|e| FormatError::Corrupt(e.to_string()))?;
            if bytes.len() as u64 > MAX_VERSION_INDEX {
                return Err(FormatError::Corrupt(format!("{IMAGES_BESIDE} is too large")));
            }
            serde_json::from_slice::<List>(&bytes).map_err(|e| FormatError::Corrupt(format!("{IMAGES_BESIDE}: {e}")))?
        }
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(e) => return Err(FormatError::Corrupt(e.to_string())),
    };
    let mut z = ZipWriter::new(out);
    let mut names = BTreeSet::new();
    for i in 0..source.len() {
        let entry = source.by_index_raw(i).map_err(|e| FormatError::Corrupt(e.to_string()))?;
        let name = entry.name().map_err(|e| FormatError::Corrupt(e.to_string()))?.into_owned();
        if name == IMAGES_BESIDE {
            continue;
        }
        names.insert(name);
        z.raw_copy_file(entry).map_err(io_err)?;
    }
    let mut left_out = Vec::new();
    let (mut count, mut total) = (0usize, 0u64);
    for name in list.images {
        let Some(hash) = image_member_key(&name) else { continue };
        if names.contains(&name) {
            continue;
        }
        let Some(bytes) = image(hash).filter(|b| crate::image_hash(b) == hash) else {
            left_out.push(hash.to_string());
            continue;
        };
        count += 1;
        total = total.saturating_add(bytes.len() as u64);
        if count > budget.images {
            return Err(FormatError::Corrupt(format!("the copy lists more than {} images", budget.images)));
        }
        if total > budget.bytes {
            return Err(FormatError::Corrupt(format!("the copy's images together pass {} MB", budget.bytes / (1024 * 1024))));
        }
        version_store::write_stored_bytes(&mut z, &name, &bytes)?;
        names.insert(name);
    }
    let mut out = z.finish().map_err(io_err)?;
    out.flush().map_err(io_err)?;
    Ok(Some(left_out))
}

/// The content hash an image member `name` is kept under (`None` for any other member).
fn image_member_key(name: &str) -> Option<&str> {
    let hash = name.strip_prefix("images/").or_else(|| name.strip_prefix(craft_figcraft_format::library::IMAGES_PREFIX))?;
    ImageData::claims_content_hash(hash).then_some(hash)
}
