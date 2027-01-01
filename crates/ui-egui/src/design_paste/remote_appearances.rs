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
    if budget.exhausted() || source.selected_nodes.is_empty() || design_images::is_synthetic_file_key(&source.file) {
        return;
    }
    let mut wanted = source_renditions::requested(doc);
    let present: BTreeSet<_> = cached.as_array().into_iter().flatten().filter_map(row_key).collect();
    wanted.retain(|(r, f)| source_renditions::cache_name(r, *f).is_some_and(|key| !present.contains(&key)));
    let missing: BTreeSet<_> = wanted.iter().filter_map(|(r, f)| source_renditions::cache_name(r, *f)).collect();
    if missing.is_empty() {
        return;
    }
    // Reuse the already imported nodes, making their exact original pixels available to the
    // matcher under the paint references assigned during its missing-image preflight.
    for (reference, data) in originals {
        let Some(bytes) = data.as_str().and_then(|s| STANDARD.decode(s).ok()) else { continue };
        if figcraft_format::fig::image_reference(&bytes) == *reference
            && let Ok((hash, _, _)) = figcraft_format::add_image(doc, bytes)
            && let Some(image) = doc.images.get(&hash).cloned()
        {
            doc.images.insert(reference.clone(), image);
        }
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
            if discovered.len() < left && size <= remaining {
                remaining -= size;
                discovered.insert(key, Some(row));
            }
        }
        discovered.get(verified.key()).is_some_and(Option::is_some)
    });
    let pixels = |r: &Value| {
        // The first 24 bytes contain the complete PNG dimensions.
        let prefix = STANDARD.decode(r["data"].as_str()?.get(..32)?).ok()?;
        design_images::rendition_pixels(&prefix)
    };
    let used: u64 = cached.as_array().into_iter().flatten().filter_map(pixels).sum();
    let mut available = design_images::MAX_RENDITION_PIXELS.saturating_sub(used);
    let mut new: Vec<_> = discovered
        .into_values()
        .flatten()
        .filter(|r| {
            let Some(count) = pixels(r).filter(|count| *count <= available) else { return false };
            available -= count;
            true
        })
        .collect();
    if new.is_empty() {
        return;
    }
    super::appearances::save(dir, &new);
    if let Some(rows) = cached.as_array_mut() { rows.append(&mut new) } else { *cached = Value::Array(new) }
}
