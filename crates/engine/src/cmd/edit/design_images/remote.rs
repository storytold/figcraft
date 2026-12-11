//! Figma's public GET image fills API, https://developers.figma.com/docs/rest-api/file-endpoints/#get-image-fills
//! and its OpenAPI GetImageFillsResponse schema. Only the first, fixed API origin receives the token.
use std::time::{Duration, Instant};

use super::{MAX_BYTES, MAX_COUNT, MAX_TOTAL, readable, valid_file_key, valid_reference};
use serde::Deserialize;
use std::collections::BTreeMap;

mod appearances;
pub use appearances::fetch_appearances;

const API: &str = "https://api.figma.com/v1/files";
const INDEX_LIMIT: usize = 8 * 1024 * 1024;
const DEADLINE: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
struct Index {
    meta: Metadata,
}
#[derive(Deserialize)]
struct Metadata {
    images: BTreeMap<String, Option<String>>,
}

fn get(agent: &ureq::Agent, url: &str, token: Option<&str>, limit: usize, timeout: Duration) -> Result<Vec<u8>, &'static str> {
    // ureq trace diagnostics can print full request targets and wire bytes. Never issue
    // a credentialed or signed request while either diagnostic is enabled.
    if log::log_enabled!(target: "ureq::util", log::Level::Trace) || log::log_enabled!(target: "ureq_proto::util", log::Level::Trace) {
        return Err("Turn off HTTP trace logging to download private clipboard images.");
    }
    let uri: ureq::http::Uri = url.parse().map_err(|_| "The image service supplied an invalid address.")?;
    if uri.scheme_str() != Some("https") || uri.authority().is_none_or(|a| a.as_str().contains('@')) {
        return Err("The image service supplied an invalid address.");
    }
    // Reject redirects. In particular, a redirect of the manifest request must never forward
    // its custom X-Figma-Token header to a storage host. Storage URLs need no credentials.
    let mut req = agent.get(uri).config().timeout_global(Some(timeout)).build();
    if let Some(token) = token {
        let mut value = ureq::http::HeaderValue::from_str(token).map_err(|_| "The access token contains invalid characters.")?;
        value.set_sensitive(true);
        req = req.header("X-Figma-Token", value);
    }
    let mut response = req.call().map_err(|e| match e {
        ureq::Error::StatusCode(401 | 403) if token.is_some() => "Access denied. Check the token's file_content:read permission and file access.",
        ureq::Error::StatusCode(404) => "The source file or image could not be found.",
        ureq::Error::StatusCode(429) => "The image service has reached its rate limit. Try pasting again later.",
        _ => "The source image service could not be reached.",
    })?;
    if !response.status().is_success() {
        return Err("The image service refused the request or returned a redirect.");
    }
    use std::io::Read as _;
    let mut bytes = Vec::new();
    response
        .body_mut()
        .with_config()
        .limit(limit as u64 + 1)
        .reader()
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "The image download was incomplete or exceeded its size limit.")?;
    if bytes.len() > limit {
        return Err("The image download exceeded its size limit.");
    }
    Ok(bytes)
}

/// Download at most one manifest, then only missing references from this paste. A partial result
/// is usable. Errors never contain tokens, source keys, signed URLs, or remote response bodies.
pub fn fetch(file: &str, refs: &[String], token: &str, budget: usize) -> (BTreeMap<String, Vec<u8>>, Option<&'static str>) {
    let agent = client();
    resolve(file, refs, token, budget, |url, token, limit, timeout| get(&agent, url, token, limit, timeout))
}

fn resolve(
    file: &str,
    refs: &[String],
    token: &str,
    budget: usize,
    mut request: impl FnMut(&str, Option<&str>, usize, Duration) -> Result<Vec<u8>, &'static str>,
) -> (BTreeMap<String, Vec<u8>>, Option<&'static str>) {
    let found = BTreeMap::new();
    if !valid_file_key(file) || refs.iter().any(|r| !valid_reference(r)) {
        return (found, Some("The copied layers have no usable source file or image reference."));
    }
    if refs.is_empty() {
        return (found, None);
    }
    let start = Instant::now();
    let timeout = Duration::from_secs(15);
    let response = request(&format!("{API}/{file}/images"), Some(token), INDEX_LIMIT, timeout);
    let index = match response.and_then(|v| serde_json::from_slice::<Index>(&v).map_err(|_| "The image service returned an unreadable image list.")) {
        Ok(index) => index,
        Err(e) => return (found, Some(e)),
    };
    let mut remaining = budget.min(MAX_TOTAL);
    download(refs, &mut remaining, start, false, |key| index.meta.images.get(key).and_then(Option::as_deref), |u, n, t| request(u, None, n, t))
}

fn client() -> ureq::Agent {
    ureq::Agent::config_builder().https_only(true).max_redirects(0).build().into()
}

fn trusted_clipboard_url(url: &str) -> bool {
    url.parse::<ureq::http::Uri>().is_ok_and(|uri| {
        uri.scheme_str() == Some("https") && uri.authority().is_some_and(|a| a.as_str().eq_ignore_ascii_case("s3-alpha-sig.figma.com"))
    })
}

/// Use the expiring URLs supplied with a real layer copy. Nothing on the clipboard may choose
/// another host. Each reference must match its downloaded bytes, even on this allowed host.
pub fn fetch_signed(urls: &BTreeMap<String, String>, refs: &[String], budget: &mut usize) -> (BTreeMap<String, Vec<u8>>, Option<&'static str>) {
    let agent = client();
    let supplied: Vec<_> = refs.iter().filter(|r| urls.contains_key(*r)).cloned().collect();
    download(&supplied, budget, Instant::now(), true, |key| urls.get(key).map(String::as_str), |url, n, t| get(&agent, url, None, n, t))
}

fn download<'a>(
    refs: &[String],
    remaining: &mut usize,
    start: Instant,
    signed: bool,
    url_for: impl Fn(&str) -> Option<&'a str>,
    mut request: impl FnMut(&str, usize, Duration) -> Result<Vec<u8>, &'static str>,
) -> (BTreeMap<String, Vec<u8>>, Option<&'static str>) {
    let mut found = BTreeMap::new();
    *remaining = (*remaining).min(MAX_TOTAL);
    let mut problem = (refs.len() > MAX_COUNT).then_some("The paste reached its image count limit.");
    for key in refs.iter().take(MAX_COUNT) {
        let time = DEADLINE.saturating_sub(start.elapsed());
        if *remaining == 0 || time.is_zero() {
            problem = Some("The paste reached its download limit.");
            break;
        }
        let Some(url) = url_for(key) else {
            problem.get_or_insert("Some image references were missing from the source file.");
            continue;
        };
        let limit = (*remaining).min(MAX_BYTES);
        if signed && (!valid_reference(key) || !trusted_clipboard_url(url)) {
            problem.get_or_insert("The clipboard image link has an unsupported address.");
            continue;
        }
        let result = request(url, limit, time.min(Duration::from_secs(15)));
        // Invalid pixels still consumed their bytes. A failed transfer may have consumed its
        // entire allowance before the reader detected truncation or a too-large response.
        *remaining = remaining.saturating_sub(result.as_ref().map_or(limit, Vec::len));
        match result {
            Ok(bytes) if !figcraft_format::fig::image_reference(&bytes).eq_ignore_ascii_case(key) => {
                problem.get_or_insert("The downloaded image did not match its clipboard reference.");
            }
            Ok(bytes) if bytes.len() <= limit && readable(&bytes) => {
                found.insert(key.clone(), bytes);
            }
            Ok(_) => {
                problem.get_or_insert("A source image was unreadable or too large.");
            }
            Err(e) => {
                problem.get_or_insert(e);
            }
        }
    }
    (found, problem)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn raster() -> Vec<u8> {
        // Original test pixels encoded in memory.
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(2, 3, image::Rgba([12, 34, 56, 255]))
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    #[test]
    fn signed_links_only_read_the_named_original_from_the_expected_host() {
        let bytes = raster();
        let key = figcraft_format::fig::image_reference(&bytes);
        let changed = "3".repeat(40);
        let bad_host = "4".repeat(40);
        let links = BTreeMap::from([
            (key.clone(), "https://s3-alpha-sig.figma.com/a"),
            (changed.clone(), "https://s3-alpha-sig.figma.com/b"),
            (bad_host.clone(), "https://s3-alpha-sig.figma.com.evil.example/a"),
            ("5".repeat(40), "https://s3-alpha-sig.figma.com/unused"),
        ]);
        let mut used = Vec::new();
        let mut remaining = MAX_TOTAL;
        let (images, warning) = download(
            &[key.clone(), changed, bad_host],
            &mut remaining,
            Instant::now(),
            true,
            |k| links.get(k).copied(),
            |url, _, _| {
                used.push(url.to_string());
                Ok(bytes.clone())
            },
        );
        assert_eq!(remaining, MAX_TOTAL - bytes.len() * 2);
        assert_eq!(images, BTreeMap::from([(key, bytes)]));
        assert!(warning.is_some());
        assert_eq!(used, ["https://s3-alpha-sig.figma.com/a", "https://s3-alpha-sig.figma.com/b"]);
        for url in ["http://s3-alpha-sig.figma.com/a", "https://s3-alpha-sig.figma.com:445/a", "https://s3-alpha-sig.figma.com@localhost/a"] {
            assert!(!trusted_clipboard_url(url));
        }
    }

    #[test]
    fn only_the_file_manifest_receives_the_token_and_a_partial_result_remains_usable() {
        let bytes = raster();
        let key = figcraft_format::fig::image_reference(&bytes);
        let absent = "1".repeat(40);
        let mut requests = Vec::new();
        let (images, note) = resolve("ExampleKey", &[absent, key.clone()], "example-token", MAX_TOTAL, |url, token, limit, _| {
            requests.push((url.to_string(), token.map(str::to_owned)));
            if token.is_some() {
                Ok(serde_json::to_vec(
                    &json!({"meta":{"images":{(&key): "https://storage.example/file", ("2".repeat(40)): "https://storage.example/unused"}}}),
                )
                .unwrap())
            } else {
                assert!(limit <= MAX_BYTES);
                Ok(bytes.clone())
            }
        });
        assert_eq!(images, BTreeMap::from([(key, bytes)]));
        assert!(note.is_some());
        assert_eq!(
            requests,
            [
                ("https://api.figma.com/v1/files/ExampleKey/images".to_string(), Some("example-token".to_string())),
                ("https://storage.example/file".to_string(), None),
            ]
        );
    }
}
