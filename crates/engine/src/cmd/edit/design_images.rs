//! Raster sidecars for copied design layers. Keys name source-file images. The document
//! importer assigns its own content hashes and preserves each paint's position, mode and filters.
use std::collections::BTreeMap;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::Value;

pub const MAX_COUNT: usize = 128;
pub const MAX_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_TOTAL: usize = 96 * 1024 * 1024;

pub fn valid_file_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 128 && key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub fn valid_node_id(id: &str) -> bool {
    let number = |n: &str| !n.is_empty() && n.len() <= 10 && n.bytes().all(|b| b.is_ascii_digit()) && n.parse::<u32>().is_ok();
    id != "0:0" && id.split_once(':').is_some_and(|(a, b)| number(a) && number(b))
}

pub fn valid_reference(key: &str) -> bool {
    key.len() == 40 && key.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

/// Pixel allowance for a batch of clipboard raster images.
pub const MAX_RENDITION_PIXELS: u64 = 96_000_000;

/// Bounds a set of previously verified still PNGs without decoding it a second time.
pub fn rendition_pixels(bytes: &[u8]) -> Option<u64> {
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") || bytes.get(12..16)? != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes(bytes.get(16..20)?.try_into().ok()?);
    let height = u32::from_be_bytes(bytes.get(20..24)?.try_into().ok()?);
    Some(u64::from(width) * u64::from(height))
}

/// Charge dimensions before invoking the full decoder, even if the body later proves unreadable.
pub fn validate_raster(bytes: &[u8], pixels: &mut u64) -> Result<(), &'static str> {
    const INVALID: &str = "image data contains an unreadable or oversized image";
    if bytes.len() > MAX_BYTES {
        return Err(INVALID);
    }
    let count = figcraft_format::raster_decode_pixels(bytes).map_err(|_| INVALID)?;
    if count == 0 || count > 64_000_000 {
        return Err(INVALID);
    }
    *pixels = pixels.checked_sub(count).ok_or("image data exceeds the paste decoded pixel limit")?;
    let mut scratch = figcraft_doc::Document::new("Image");
    let (hash, w, h) = figcraft_format::add_image(&mut scratch, bytes.to_vec()).map_err(|_| INVALID)?;
    if w != 0
        && h != 0
        && u64::from(w) * u64::from(h) <= count
        && figcraft_render::images::get(&hash, scratch.images.get(&hash), &Default::default(), scratch.color_profile).is_some()
    {
        Ok(())
    } else {
        Err(INVALID)
    }
}

pub(super) fn supplied(input: Option<&Value>) -> Result<BTreeMap<String, Vec<u8>>, &'static str> {
    supplied_with_pixels(input, MAX_RENDITION_PIXELS)
}

fn supplied_with_pixels(input: Option<&Value>, mut pixels: u64) -> Result<BTreeMap<String, Vec<u8>>, &'static str> {
    let mut images = BTreeMap::new();
    let Some(input) = input else { return Ok(images) };
    let map = input.as_object().filter(|m| m.len() <= MAX_COUNT).ok_or("imageData must map at most 128 image references to base64")?;
    let mut remaining = MAX_TOTAL;
    for (key, data) in map {
        if !valid_reference(key) {
            return Err("imageData contains an invalid image reference");
        }
        let limit = remaining.min(MAX_BYTES);
        let data = data.as_str().filter(|s| s.len() <= limit.div_ceil(3) * 4).ok_or("imageData exceeds the paste byte limit")?;
        let bytes = STANDARD.decode(data).map_err(|_| "imageData must contain base64 raster images")?;
        if bytes.len() > limit {
            return Err("imageData contains an unreadable or oversized image");
        }
        validate_raster(&bytes, &mut pixels)?;
        remaining -= bytes.len();
        images.insert(key.clone(), bytes);
    }
    Ok(images)
}

#[cfg(not(target_arch = "wasm32"))]
mod remote;
#[cfg(not(target_arch = "wasm32"))]
pub use remote::{RecoveryBudget, SIGNED_ACCESS_DENIED, fetch, fetch_appearances, fetch_signed};

mod renditions;
pub use renditions::apply_renditions;
pub(super) use renditions::renditions;
#[cfg(test)]
mod rendition_tests;
