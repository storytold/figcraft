//! Read a selected node's source SVG at the same REST version as its image-paint settings.
//! Only filters still present at that version can be matched to the clipboard's original art.
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use figcraft_color::ImageFilters;
use serde_json::Value;

use super::{API, INDEX_LIMIT, RecoveryBudget, Transfer, client, get};
use crate::cmd::edit::{
    design_images::{is_synthetic_file_key, valid_file_key, valid_node_id},
    source_renditions::cache_name,
};

use crate::cmd::edit::source_renditions::ExportedImagePaint;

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

// Request the version-pinned leaf's own SVG. A selected frame can contain other
// images, including images with no adjustment settings.
type Placement<'a> = (&'a str, ExportedImagePaint);

fn collect_leaves<'a>(root: &'a Value, wanted: &BTreeSet<String>, placements: &mut BTreeMap<String, Vec<Placement<'a>>>) {
    let mut queue = vec![root];
    while let Some(node) = queue.pop() {
        if node["visible"] == false {
            continue;
        }
        if let Some(paint) = ExportedImagePaint::from_leaf(node)
            && let Some(id) = node["id"].as_str().filter(|id| valid_node_id(id))
            && wanted.contains(paint.key())
            && (placements.len() < super::MAX_COUNT || placements.contains_key(paint.key()))
        {
            let options = placements.entry(paint.key().to_owned()).or_default();
            if options.len() < 2 && options.iter().all(|(other, _)| *other != id) {
                options.push((id, paint));
            }
        }
        queue.extend(node["children"].as_array().into_iter().flatten());
    }
}

/// Call the matcher once per downloaded SVG, alongside the version-verified settings it can
/// supply. The configured token goes only to the fixed Figma REST origin. Asset URLs stay local.
pub fn fetch_appearances(
    file: &str,
    ids: &[String],
    token: &str,
    wanted: &[(String, ImageFilters)],
    budget: &mut RecoveryBudget,
    consume: impl FnMut(Vec<u8>, &ExportedImagePaint) -> bool,
) {
    let agent = client();
    resolve(file, ids, token, wanted, budget, |url, t, cap, timeout| get(&agent, url, t, cap, timeout), consume);
}

fn resolve(
    file: &str,
    ids: &[String],
    token: &str,
    wanted: &[(String, ImageFilters)],
    budget: &mut RecoveryBudget,
    mut request: impl FnMut(&str, Option<&str>, usize, Duration) -> Transfer,
    mut consume: impl FnMut(Vec<u8>, &ExportedImagePaint) -> bool,
) {
    if token.is_empty()
        || !valid_file_key(file)
        || is_synthetic_file_key(file)
        || ids.is_empty()
        || ids.len() > 4
        || !ids.iter().all(|id| valid_node_id(id))
        || wanted.is_empty()
    {
        return;
    }
    let wanted_keys = wanted.iter().filter_map(|(r, f)| cache_name(r, *f)).collect();
    let selection = ids.join(",");
    let Ok(metadata) = budget.request(INDEX_LIMIT, 12, |cap, time| request(&format!("{API}/{file}/nodes?ids={selection}"), Some(token), cap, time))
    else {
        return;
    };
    let Ok(meta) = serde_json::from_slice::<Value>(&metadata) else { return };
    let Some(version) = meta["version"].as_str().filter(|v| valid_file_key(v)) else { return };
    let mut verified = BTreeMap::new();
    for id in ids {
        let node = &meta["nodes"][id]["document"];
        if node["id"] == id.as_str() {
            collect_leaves(node, &wanted_keys, &mut verified);
        }
    }
    // Request one placement per adjustment. A second placement is useful if the first
    // cannot be exported or the matcher cannot verify its pixels.
    for attempt in 0..2 {
        let candidates: Vec<_> = verified.values().filter_map(|v| v.get(attempt)).collect();
        if candidates.is_empty() || budget.exhausted() {
            break;
        }
        let ids = candidates.iter().map(|(id, _)| *id).collect::<Vec<_>>().join(",");
        let url = format!("https://api.figma.com/v1/images/{file}?ids={ids}&format=svg&version={version}");
        let Ok(manifest) = budget.request(INDEX_LIMIT, 15, |cap, time| request(&url, Some(token), cap, time)) else { continue };
        let Ok(index) = serde_json::from_slice::<Value>(&manifest) else { continue };
        let mut recovered = Vec::new();
        for (id, paint) in candidates {
            if budget.exhausted() {
                break;
            }
            let Some(url) = index["images"][*id].as_str().filter(|s| s.len() <= 16384 && valid_storage(s)) else { continue };
            if let Ok(svg) = budget.request(figcraft_svg::svg_input_byte_limit(), 25, |cap, time| request(url, None, cap, time))
                && consume(svg, paint)
            {
                recovered.push(paint.key().to_owned());
            }
        }
        for key in recovered {
            verified.remove(&key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::DEADLINE;
    use super::*;
    use crate::cmd::edit::design_images::MAX_TOTAL;
    use serde_json::json;
    const REF: &str = "1111111111111111111111111111111111111111";
    const STORAGE: &str = "https://figma-alpha-api.s3.us-west-2.amazonaws.com/images/synthetic.svg";

    fn run(current: f32, destination: &str, wanted: ImageFilters, allowance: usize) -> (Vec<(String, bool)>, Vec<String>) {
        let mut budget = RecoveryBudget::new(allowance);
        let mut requests = Vec::new();
        let mut accepted = Vec::new();
        resolve(
            "source",
            &["7:14".into()],
            "configured-token",
            &[(REF.into(), wanted)],
            &mut budget,
            |url, token, limit, timeout| {
                assert!(timeout <= DEADLINE && limit <= MAX_TOTAL);
                requests.push((url.to_owned(), token == Some("configured-token")));
                if url.starts_with("https://api.figma.com/v1/files/") {
                    Ok(serde_json::to_vec(&json!({"version":"42","nodes":{"7:14":{"document":{"id":"7:14","children":[{"id":"7:15","type":"RECTANGLE","fills":[{"type":"IMAGE","imageRef":REF,"filters":{"contrast":current}}]}]}}}})).unwrap())
                } else if url.starts_with("https://api.figma.com/v1/images/") {
                    Ok(serde_json::to_vec(&json!({"images":{"7:15":destination}})).unwrap())
                } else {
                    Ok(b"<svg/>".to_vec())
                }
            },
            |data, keys| {
                assert_eq!(data, b"<svg/>");
                accepted.push(keys.key().to_owned());
                true
            },
        );
        assert!(budget.remaining < allowance);
        (requests, accepted)
    }

    #[test]
    fn synthetic_figcraft_file_keys_never_request_source_appearances() {
        let key = format!("figcraft{}", figcraft_doc::NodeGuid::fresh());
        let mut budget = RecoveryBudget::new(MAX_TOTAL);
        resolve(
            &key,
            &["1:1".into()],
            "token",
            &[(REF.into(), ImageFilters { contrast: 0.15, ..Default::default() })],
            &mut budget,
            |_, _, _, _| panic!("synthetic key issued a request"),
            |_, _| panic!("synthetic key consumed an appearance"),
        );
        assert_eq!(budget.remaining, MAX_TOTAL);
    }

    #[test]
    fn source_appearances_use_only_the_remaining_transfer_allowance() {
        let filters = ImageFilters { contrast: 0.15, ..Default::default() };
        let (calls, accepted) = run(0.5, STORAGE, filters, 1);
        assert_eq!(calls.len(), 1);
        assert!(accepted.is_empty());
    }

    #[test]
    fn selected_frame_with_a_hidden_adjusted_leaf_never_requests_its_visible_siblings_svg() {
        let wanted = ImageFilters { exposure: 0.25, ..Default::default() };
        let node = json!({"type":"FRAME","id":"2:1","children":[
            {"type":"FRAME","visible":false,"children":[{"id":"2:2","type":"RECTANGLE","fills":[{"type":"IMAGE","imageRef":REF,"filters":{"exposure":0.25}}]}]},
            {"id":"2:3","type":"RECTANGLE","fills":[{"type":"IMAGE","imageRef":REF}]}]});
        let mut leaves = BTreeMap::new();
        collect_leaves(&node, &BTreeSet::from([cache_name(REF, wanted).unwrap()]), &mut leaves);
        assert!(leaves.is_empty());
    }

    #[test]
    fn unmatched_leaf_retries_another_placement_of_its_verified_paint() {
        let mut budget = RecoveryBudget::new(MAX_TOTAL);
        let leaf = |id| json!({"id":id,"type":"RECTANGLE","fills":[{"type":"IMAGE","imageRef":REF,"filters":{"contrast":0.5}}]});
        let mut downloads = 0;
        let mut matches = 0;
        resolve(
            "Source",
            &["1:1".into()],
            "token",
            &[(REF.into(), ImageFilters { contrast: 0.15, ..Default::default() })],
            &mut budget,
            |url, _, _, _| {
                if url.contains("/nodes?") {
                    return Ok(serde_json::to_vec(
                        &json!({"version":"1","nodes":{"1:1":{"document":{"id":"1:1","children":[leaf("1:2"),leaf("1:3")]}}}}),
                    )
                    .unwrap());
                }
                if url.contains("&format=svg") {
                    return Ok(serde_json::to_vec(&json!({"images":{"1:2":STORAGE,"1:3":STORAGE}})).unwrap());
                }
                downloads += 1;
                Ok(vec![downloads])
            },
            |svg, _| {
                matches += 1;
                svg == [2]
            },
        );
        assert_eq!((downloads, matches), (2, 2));
    }

    #[test]
    fn selection_render_is_revision_pinned_and_storage_has_no_credential() {
        let filters = ImageFilters { contrast: 0.15, ..Default::default() };
        let (calls, accepted) = run(0.5, STORAGE, filters, MAX_TOTAL);
        assert_eq!(
            calls,
            [
                ("https://api.figma.com/v1/files/source/nodes?ids=7:14".into(), true),
                ("https://api.figma.com/v1/images/source?ids=7:15&format=svg&version=42".into(), true),
                (STORAGE.into(), false),
            ]
        );
        assert_eq!(accepted, [cache_name(REF, filters).unwrap()]);
    }

    #[test]
    fn changed_source_settings_and_untrusted_delivery_are_skipped() {
        let wanted = ImageFilters { contrast: 0.15, ..Default::default() };
        let (calls, accepted) = run(0.4, STORAGE, wanted, MAX_TOTAL);
        assert_eq!(calls.len(), 1);
        assert!(accepted.is_empty());
        let (calls, accepted) = run(0.5, "https://example.invalid/image.svg", wanted, MAX_TOTAL);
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
