//! Normal desktop paste can fill missing source-rendered appearances from the selected nodes
//! when the user has configured Figma read access. This runs exclusively on the paste worker.
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use figcraft_color::ImageFilters;
use figcraft_doc::Document;
use figcraft_engine::cmd::edit::{DesignClipboardMetadata, design_images, source_renditions};
use serde_json::{Map, Value};

fn row_key(row: &Value) -> Option<String> {
    let filters: ImageFilters = serde_json::from_value(row["filters"].clone()).ok()?;
    source_renditions::cache_name(row["imageRef"].as_str()?, filters)
}

pub(super) fn complete(
    dir: &Path,
    source: &DesignClipboardMetadata,
    token: &str,
    doc: &mut Document,
    originals: &Map<String, Value>,
    cached: &mut Value,
    budget: &mut design_images::RecoveryBudget,
) {
    if budget.exhausted() || source.selected_nodes.is_empty() {
        return;
    }
    let mut available = remaining_pixels(cached);
    if available == 0 {
        return;
    }
    let present: BTreeSet<_> = cached.as_array().into_iter().flatten().filter_map(row_key).collect();
    let uncached = |r: &str, f| source_renditions::cache_name(r, f).is_some_and(|key| !present.contains(&key));
    // Only unpack originals with an outstanding adjustment. Reuse the imported
    // nodes and restore pixels under the references the matcher will look up.
    let needed: BTreeSet<_> = source_renditions::requested(doc).into_iter().filter(|(r, f)| uncached(r, *f)).map(|(r, _)| r).collect();
    if needed.is_empty() {
        return;
    }
    for reference in &needed {
        let Some(bytes) = originals.get(reference).and_then(Value::as_str).and_then(|s| STANDARD.decode(s).ok()) else { continue };
        if figcraft_format::fig::image_reference(&bytes) == *reference
            && let Ok((hash, _, _)) = figcraft_format::add_image(doc, bytes)
            && let Some(image) = doc.images.get(&hash).cloned()
        {
            doc.images.insert(reference.clone(), image);
        }
    }
    let mut wanted = source_renditions::matchable(doc);
    wanted.retain(|(r, f)| uncached(r, *f));
    let missing: BTreeSet<_> = wanted.iter().filter_map(|(r, f)| source_renditions::cache_name(r, *f)).collect();
    if missing.is_empty() {
        return;
    }
    let mut discovered = BTreeMap::<String, Option<Value>>::new();
    let mut remaining = design_images::MAX_TOTAL.div_ceil(3) * 4
        - cached
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r["data"].as_str())
            .map(str::len)
            .sum::<usize>()
            .min(design_images::MAX_TOTAL.div_ceil(3) * 4);
    let left = design_images::MAX_COUNT.saturating_sub(present.len());
    let mut matcher = source_renditions::SourceMatcher::new(doc);
    design_images::fetch_appearances(&source.file, &source.selected_nodes, token, &wanted, budget, |svg, verified| {
        let Ok(matched) = matcher.match_rows(&svg, Some(verified)) else { return false };
        for row in matched.rows {
            let Some(key) = row_key(&row).filter(|k| verified.key() == k && missing.contains(k)) else { continue };
            if let Some(prior) = discovered.get_mut(&key) {
                if prior.as_ref().is_some_and(|r| r != &row) {
                    *prior = None;
                }
                continue;
            }
            let Some(size) = row["data"].as_str().map(str::len) else { continue };
            if discovered.len() < left && size <= remaining && reserve_pixels(&row, &mut available) {
                remaining -= size;
                discovered.insert(key, Some(row));
            }
        }
        discovered.get(verified.key()).is_some_and(Option::is_some)
    });
    let mut new: Vec<_> = discovered.into_values().flatten().collect();
    if new.is_empty() {
        return;
    }
    super::appearances::save(dir, &new);
    if let Some(rows) = cached.as_array_mut() { rows.append(&mut new) } else { *cached = Value::Array(new) }
}

fn pixels(row: &Value) -> Option<u64> {
    // The first 24 bytes contain the complete PNG dimensions.
    let prefix = STANDARD.decode(row["data"].as_str()?.get(..32)?).ok()?;
    design_images::rendition_pixels(&prefix).filter(|n| *n > 0)
}

fn remaining_pixels(cached: &Value) -> u64 {
    cached.as_array().into_iter().flatten().try_fold(design_images::MAX_RENDITION_PIXELS, |left, row| left.checked_sub(pixels(row)?)).unwrap_or(0)
}

fn reserve_pixels(row: &Value, available: &mut u64) -> bool {
    let Some(count) = pixels(row).filter(|n| n <= available) else { return false };
    *available -= count;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn oversize_matches_do_not_claim_success_or_block_smaller_retries() {
        let row = |width: u32, height: u32| {
            let mut header = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
            header.extend(width.to_be_bytes());
            header.extend(height.to_be_bytes());
            json!({"data": STANDARD.encode(header)})
        };
        assert_eq!(remaining_pixels(&json!([row(12000, 8000)])), 0);
        let mut available = remaining_pixels(&json!([row(12000, 7999)]));
        assert!(!reserve_pixels(&row(12001, 1), &mut available));
        assert!(reserve_pixels(&row(120, 100), &mut available));
        assert_eq!(available, 0);
    }
}
