//! Read a selected node's source SVG at the same REST version as its image-paint settings.
//! Only filters still present at that version can be matched to the clipboard's original art.
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use figcraft_color::ImageFilters;
use serde_json::Value;

use super::{API, DEADLINE, INDEX_LIMIT, client, get};
use crate::cmd::edit::{
    design_images::{MAX_TOTAL, valid_file_key, valid_node_id, valid_reference},
    source_renditions::cache_name,
};

type Settings = BTreeMap<String, BTreeSet<String>>;

fn valid_storage(url: &str) -> bool {
    let Ok(uri) = url.parse::<ureq::http::Uri>() else { return false };
    if uri.scheme_str() != Some("https") {
        return false;
    }
    match uri.authority().map(|a| a.as_str()) {
        Some(
            "s3-alpha-sig.figma.com"
            | "figma-alpha-api.s3.us-west-2.amazonaws.com"
            | "figma-alpha-api.s3.amazonaws.com"
            | "figma-alpha-api.s3-us-west-2.amazonaws.com",
        ) => true,
        Some("s3.us-west-2.amazonaws.com" | "s3-us-west-2.amazonaws.com") => uri.path().starts_with("/figma-alpha-api/"),
        _ => false,
    }
}

fn settings(root: &Value) -> Settings {
    let mut found = Settings::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        for paint in ["fills", "strokes"].into_iter().flat_map(|name| n[name].as_array().into_iter().flatten()) {
            let Some(reference) = paint["imageRef"].as_str().filter(|r| valid_reference(r)) else { continue };
            if paint["type"] != "IMAGE" {
                continue;
            }
            let Some(filters) = paint.get("filters").and_then(|v| serde_json::from_value::<ImageFilters>(v.clone()).ok()) else { continue };
            // The REST response uses the normalized slider. Clipboard cache keys use binary contrast and source tint.
            let filters = ImageFilters { contrast: 0.3 * filters.contrast, ..filters };
            if let Some(key) = cache_name(reference, filters) {
                found.entry(reference.to_owned()).or_default().insert(key);
            }
        }
        stack.extend(n["children"].as_array().into_iter().flatten());
    }
    found
}

/// Call the matcher once per downloaded SVG, alongside the version-verified settings it can
/// supply. The configured token goes only to the fixed Figma REST origin. Asset URLs stay local.
pub fn fetch_appearances(
    file: &str,
    ids: &[String],
    token: &str,
    wanted: &[(String, ImageFilters)],
    consume: impl FnMut(Vec<u8>, &BTreeSet<String>),
) {
    let agent = client();
    resolve(file, ids, token, wanted, |url, t, cap, timeout| get(&agent, url, t, cap, timeout), consume);
}

fn resolve(
    file: &str,
    ids: &[String],
    token: &str,
    wanted: &[(String, ImageFilters)],
    mut request: impl FnMut(&str, Option<&str>, usize, Duration) -> Result<Vec<u8>, &'static str>,
    mut consume: impl FnMut(Vec<u8>, &BTreeSet<String>),
) {
    if token.is_empty() || !valid_file_key(file) || ids.is_empty() || ids.len() > 4 || !ids.iter().all(|id| valid_node_id(id)) || wanted.is_empty() {
        return;
    }
    let start = Instant::now();
    let mut wanted_keys = Settings::new();
    for (r, f) in wanted {
        if let Some(k) = cache_name(r, *f) {
            wanted_keys.entry(r.clone()).or_default().insert(k);
        }
    }
    let selection = ids.join(",");
    let Ok(metadata) = request(&format!("{API}/{file}/nodes?ids={selection}"), Some(token), INDEX_LIMIT, Duration::from_secs(12)) else { return };
    let Ok(meta) = serde_json::from_slice::<Value>(&metadata) else { return };
    let Some(version) = meta["version"].as_str().filter(|v| valid_file_key(v)) else { return };
    let mut verified = BTreeMap::new();
    for id in ids {
        let n = &meta["nodes"][id]["document"];
        if n["id"] != id.as_str() {
            continue;
        }
        let permitted: BTreeSet<_> = settings(n)
            .into_iter()
            .filter(|(r, current)| wanted_keys.get(r).is_some_and(|w| current.is_subset(w)))
            .flat_map(|(_, keys)| keys)
            .collect();
        if !permitted.is_empty() {
            verified.insert(id, permitted);
        }
    }
    if verified.is_empty() {
        return;
    }
    let ids = verified.keys().map(|id| id.as_str()).collect::<Vec<_>>().join(",");
    let url = format!("https://api.figma.com/v1/images/{file}?ids={ids}&format=svg&version={version}");
    let Ok(manifest) = request(&url, Some(token), INDEX_LIMIT, Duration::from_secs(15)) else { return };
    let Ok(index) = serde_json::from_slice::<Value>(&manifest) else { return };
    let mut remaining = MAX_TOTAL.min(figcraft_svg::svg_input_byte_limit());
    for (id, keys) in verified {
        let Some(url) = index["images"][id].as_str().filter(|s| s.len() <= 16384 && valid_storage(s)) else { continue };
        let Some(time) = DEADLINE.checked_sub(start.elapsed()).filter(|d| !d.is_zero()) else { break };
        if remaining == 0 {
            break;
        }
        if let Ok(svg) = request(url, None, remaining, time.min(Duration::from_secs(25)))
            && svg.len() <= remaining
        {
            remaining -= svg.len();
            consume(svg, &keys);
        } else {
            break; // A failed transfer may have consumed its entire allowance.
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const REF: &str = "1111111111111111111111111111111111111111";
    const STORAGE: &str = "https://figma-alpha-api.s3.us-west-2.amazonaws.com/images/synthetic.svg";

    fn run(current: f32, destination: &str, wanted: ImageFilters) -> (Vec<(String, bool)>, Vec<String>) {
        let mut requests = Vec::new();
        let mut accepted = Vec::new();
        resolve(
            "source",
            &["7:14".into()],
            "configured-token",
            &[(REF.into(), wanted)],
            |url, token, limit, timeout| {
                assert!(timeout <= DEADLINE && limit <= MAX_TOTAL);
                requests.push((url.to_owned(), token == Some("configured-token")));
                if url.starts_with("https://api.figma.com/v1/files/") {
                    Ok(serde_json::to_vec(&json!({"version":"42","nodes":{"7:14":{"document":{"id":"7:14","children":[{"fills":[{"type":"IMAGE","imageRef":REF,"filters":{"contrast":current}}]}]}}}})).unwrap())
                } else if url.starts_with("https://api.figma.com/v1/images/") {
                    Ok(serde_json::to_vec(&json!({"images":{"7:14":destination}})).unwrap())
                } else {
                    Ok(b"<svg/>".to_vec())
                }
            },
            |data, keys| {
                assert_eq!(data, b"<svg/>");
                accepted.extend(keys.iter().cloned());
            },
        );
        (requests, accepted)
    }

    #[test]
    fn selection_render_is_revision_pinned_and_storage_has_no_credential() {
        let filters = ImageFilters { contrast: 0.15, ..Default::default() };
        let (calls, accepted) = run(0.5, STORAGE, filters);
        assert_eq!(
            calls,
            [
                ("https://api.figma.com/v1/files/source/nodes?ids=7:14".into(), true),
                ("https://api.figma.com/v1/images/source?ids=7:14&format=svg&version=42".into(), true),
                (STORAGE.into(), false),
            ]
        );
        assert_eq!(accepted, [cache_name(REF, filters).unwrap()]);
    }

    #[test]
    fn changed_source_settings_and_untrusted_delivery_are_skipped() {
        let wanted = ImageFilters { contrast: 0.15, ..Default::default() };
        let (calls, accepted) = run(0.4, STORAGE, wanted);
        assert_eq!(calls.len(), 1);
        assert!(accepted.is_empty());
        let (calls, accepted) = run(0.5, "https://example.invalid/image.svg", wanted);
        assert_eq!(calls.len(), 2);
        assert!(accepted.is_empty());
        for url in [
            "https://figma-alpha-api.s3.amazonaws.com@elsewhere.invalid/images/a",
            "http://s3-alpha-sig.figma.com/a",
            "https://s3.us-west-2.amazonaws.com/some-other-bucket/a",
        ] {
            assert!(!valid_storage(url));
        }
    }
}
