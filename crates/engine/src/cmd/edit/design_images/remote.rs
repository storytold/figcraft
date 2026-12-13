//! Figma's public GET image fills API, https://developers.figma.com/docs/rest-api/file-endpoints/#get-image-fills
//! and its OpenAPI GetImageFillsResponse schema. Only the first, fixed API origin receives the token.
use std::time::{Duration, Instant};

use super::{MAX_BYTES, MAX_COUNT, MAX_RENDITION_PIXELS, MAX_TOTAL, valid_file_key, valid_reference, validate_raster};
use serde::Deserialize;
use std::collections::BTreeMap;

mod appearances;
pub use appearances::fetch_appearances;

/// An expired signed URL may still be recovered through a fresh manifest.
pub const SIGNED_ACCESS_DENIED: &str = "The source image link has expired or was denied.";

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

#[derive(Debug)]
struct TransferError {
    message: &'static str,
    received: usize,
}

impl From<&'static str> for TransferError {
    fn from(message: &'static str) -> Self {
        Self { message, received: 0 }
    }
}

type Transfer = Result<Vec<u8>, TransferError>;

fn read_body(reader: impl std::io::Read, limit: usize) -> Transfer {
    use std::io::Read as _;
    let mut bytes = Vec::new();
    if reader.take(limit as u64 + 1).read_to_end(&mut bytes).is_err() {
        return Err(TransferError { message: "The image download was incomplete or exceeded its size limit.", received: bytes.len() });
    }
    if bytes.len() > limit {
        return Err(TransferError { message: "The image download exceeded its size limit.", received: bytes.len() });
    }
    Ok(bytes)
}

/// All recovery requests spend the same paste allowance. HTTP errors before a body cost no
/// image bytes; an interrupted body spends its actual prefix, including an oversize sentinel.
fn budgeted(remaining: &mut usize, cap: usize, request: impl FnOnce(usize) -> Transfer) -> Result<Vec<u8>, &'static str> {
    let limit = cap.min(*remaining).min(MAX_TOTAL);
    if limit == 0 {
        return Err("The paste reached its download limit.");
    }
    let result = request(limit);
    *remaining = remaining.saturating_sub(result.as_ref().map_or_else(|e| e.received, Vec::len));
    match result {
        Ok(bytes) if bytes.len() > limit => Err("The image download exceeded its size limit."),
        Ok(bytes) => Ok(bytes),
        Err(e) => Err(e.message),
    }
}

/// Transfer bytes and wall-clock time available to all recovery stages of one paste.
pub struct RecoveryBudget {
    remaining: usize,
    started: Instant,
    original_pixels: u64,
}

impl RecoveryBudget {
    pub fn new(remaining: usize) -> Self {
        Self { remaining: remaining.min(MAX_TOTAL), started: Instant::now(), original_pixels: MAX_RENDITION_PIXELS }
    }

    /// Cached originals and network originals contribute to the same paste payload.
    pub fn accept_cached_original(&mut self, bytes: &[u8]) -> Result<(), &'static str> {
        let left = self.remaining.checked_sub(bytes.len()).ok_or("The paste reached its image byte limit.")?;
        validate_raster(bytes, &mut self.original_pixels)?;
        self.remaining = left;
        Ok(())
    }

    pub fn exhausted(&self) -> bool {
        self.remaining == 0 || self.started.elapsed() >= DEADLINE
    }

    fn request(&mut self, cap: usize, seconds: u64, send: impl FnOnce(usize, Duration) -> Transfer) -> Result<Vec<u8>, &'static str> {
        let timeout = DEADLINE.saturating_sub(self.started.elapsed()).min(Duration::from_secs(seconds));
        if timeout.is_zero() {
            return Err("The paste reached its download limit.");
        }
        budgeted(&mut self.remaining, cap, |cap| send(cap, timeout))
    }
}

fn get(agent: &ureq::Agent, url: &str, token: Option<&str>, limit: usize, timeout: Duration) -> Transfer {
    // ureq trace diagnostics can print full request targets and wire bytes. Never issue
    // a credentialed or signed request while either diagnostic is enabled.
    if log::log_enabled!(target: "ureq::util", log::Level::Trace) || log::log_enabled!(target: "ureq_proto::util", log::Level::Trace) {
        return Err("Turn off HTTP trace logging to download private clipboard images.".into());
    }
    let uri: ureq::http::Uri = url.parse().map_err(|_| "The image service supplied an invalid address.")?;
    if uri.scheme_str() != Some("https") || uri.authority().is_none_or(|a| a.as_str().contains('@')) {
        return Err("The image service supplied an invalid address.".into());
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
        ureq::Error::StatusCode(401 | 403) => SIGNED_ACCESS_DENIED,
        ureq::Error::StatusCode(404) => "The source file or image could not be found.",
        ureq::Error::StatusCode(429) => "The image service has reached its rate limit. Try pasting again later.",
        _ => "The source image service could not be reached.",
    })?;
    if !response.status().is_success() {
        return Err("The image service refused the request or returned a redirect.".into());
    }
    read_body(response.body_mut().with_config().limit(limit as u64 + 1).reader(), limit)
}

/// Download at most one manifest, then only missing references from this paste. A partial result
/// is usable. Errors never contain tokens, source keys, signed URLs, or remote response bodies.
pub fn fetch(file: &str, refs: &[String], token: &str, budget: &mut RecoveryBudget) -> (BTreeMap<String, Vec<u8>>, Option<&'static str>) {
    let agent = client();
    resolve(file, refs, token, budget, |url, token, limit, timeout| get(&agent, url, token, limit, timeout))
}

fn resolve(
    file: &str,
    refs: &[String],
    token: &str,
    budget: &mut RecoveryBudget,
    mut request: impl FnMut(&str, Option<&str>, usize, Duration) -> Transfer,
) -> (BTreeMap<String, Vec<u8>>, Option<&'static str>) {
    let found = BTreeMap::new();
    if !valid_file_key(file) || refs.iter().any(|r| !valid_reference(r)) {
        return (found, Some("The copied layers have no usable source file or image reference."));
    }
    if refs.is_empty() {
        return (found, None);
    }
    let response = budget.request(INDEX_LIMIT, 15, |limit, timeout| request(&format!("{API}/{file}/images"), Some(token), limit, timeout));
    let index = match response.and_then(|v| serde_json::from_slice::<Index>(&v).map_err(|_| "The image service returned an unreadable image list.")) {
        Ok(index) => index,
        Err(e) => return (found, Some(e)),
    };
    download(refs, budget, false, |key| index.meta.images.get(key).and_then(Option::as_deref), |u, n, t| request(u, None, n, t))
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
pub fn fetch_signed(
    urls: &BTreeMap<String, String>,
    refs: &[String],
    budget: &mut RecoveryBudget,
) -> (BTreeMap<String, Vec<u8>>, Option<&'static str>) {
    let agent = client();
    let supplied: Vec<_> = refs.iter().filter(|r| urls.contains_key(*r)).cloned().collect();
    download(&supplied, budget, true, |key| urls.get(key).map(String::as_str), |url, n, t| get(&agent, url, None, n, t))
}

fn download<'a>(
    refs: &[String],
    budget: &mut RecoveryBudget,
    signed: bool,
    url_for: impl Fn(&str) -> Option<&'a str>,
    mut request: impl FnMut(&str, usize, Duration) -> Transfer,
) -> (BTreeMap<String, Vec<u8>>, Option<&'static str>) {
    let mut found = BTreeMap::new();
    let mut problem = (refs.len() > MAX_COUNT).then_some("The paste reached its image count limit.");
    for key in refs.iter().take(MAX_COUNT) {
        if budget.exhausted() {
            problem = Some("The paste reached its download limit.");
            break;
        }
        let Some(url) = url_for(key) else {
            problem.get_or_insert("Some image references were missing from the source file.");
            continue;
        };
        if signed && (!valid_reference(key) || !trusted_clipboard_url(url)) {
            problem.get_or_insert("The clipboard image link has an unsupported address.");
            continue;
        }
        let result = budget.request(MAX_BYTES, 15, |cap, timeout| request(url, cap, timeout));
        match result {
            Ok(bytes) if !figcraft_format::fig::image_reference(&bytes).eq_ignore_ascii_case(key) => {
                problem.get_or_insert("The downloaded image did not match its clipboard reference.");
            }
            Ok(bytes) => match validate_raster(&bytes, &mut budget.original_pixels) {
                Ok(()) => {
                    found.insert(key.clone(), bytes);
                }
                Err(why) => {
                    problem.get_or_insert(why);
                }
            },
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
    fn cached_and_downloaded_originals_share_the_pixel_allowance() {
        let bytes = raster();
        let key = figcraft_format::fig::image_reference(&bytes);
        for (pixels, accepted) in [(11, false), (12, true)] {
            let mut budget = RecoveryBudget::new(2 * bytes.len());
            budget.original_pixels = pixels;
            budget.accept_cached_original(&bytes).unwrap();
            let (found, problem) =
                download(std::slice::from_ref(&key), &mut budget, true, |_| Some("https://s3-alpha-sig.figma.com/a"), |_, _, _| Ok(bytes.clone()));
            assert_eq!(found.contains_key(&key), accepted);
            assert_eq!(problem.is_none(), accepted);
            assert!(budget.exhausted());
        }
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
        let mut remaining = RecoveryBudget::new(MAX_TOTAL);
        let (images, warning) = download(
            &[key.clone(), changed, bad_host],
            &mut remaining,
            true,
            |k| links.get(k).copied(),
            |url, _, _| {
                used.push(url.to_string());
                Ok(bytes.clone())
            },
        );
        assert_eq!(remaining.remaining, MAX_TOTAL - bytes.len() * 2);
        assert_eq!(images, BTreeMap::from([(key, bytes)]));
        assert!(warning.is_some());
        assert_eq!(used, ["https://s3-alpha-sig.figma.com/a", "https://s3-alpha-sig.figma.com/b"]);
        for url in ["http://s3-alpha-sig.figma.com/a", "https://s3-alpha-sig.figma.com:445/a", "https://s3-alpha-sig.figma.com@localhost/a"] {
            assert!(!trusted_clipboard_url(url));
        }
    }

    #[test]
    fn elapsed_deadline_skips_later_stages_with_bytes_remaining() {
        let mut budget = RecoveryBudget { remaining: MAX_TOTAL, started: Instant::now() - DEADLINE, original_pixels: MAX_RENDITION_PIXELS };
        let (images, issue) = resolve("source", &["a".repeat(40)], "token", &mut budget, |_, _, _, _| panic!("expired budget issued a request"));
        assert!(images.is_empty() && issue.is_some());
        assert_eq!(budget.remaining, MAX_TOTAL);
    }

    #[test]
    fn expired_links_leave_room_for_authenticated_recovery() {
        let bytes = raster();
        let key = figcraft_format::fig::image_reference(&bytes);
        let refs = vec![key.clone(), "2".repeat(40), "3".repeat(40)];
        let mut budget = RecoveryBudget::new(MAX_TOTAL);
        let mut attempted = 0;
        let (images, _) = download(
            &refs,
            &mut budget,
            true,
            |_| Some("https://s3-alpha-sig.figma.com/expired"),
            |_, _, _| {
                attempted += 1;
                Err("expired link".into())
            },
        );
        assert_eq!(attempted, 3);
        assert!(images.is_empty());
        assert_eq!(budget.remaining, MAX_TOTAL);
        let manifest = serde_json::to_vec(&json!({"meta":{"images":{(&key): "https://storage.example/valid"}}})).unwrap();
        let (found, _) =
            resolve("Source", &refs, "token", &mut budget, |_, token, _, _| Ok(if token.is_some() { manifest.clone() } else { bytes.clone() }));
        assert_eq!(found.get(&key), Some(&bytes));
        assert_eq!(budget.remaining, MAX_TOTAL - manifest.len() - bytes.len());
    }

    #[test]
    fn exact_partial_and_oversized_bodies_spend_the_bytes_read() {
        use std::io::{Error, Read};
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(Error::other("interrupted body"))
            }
        }
        let mut budget = 10;
        assert!(budgeted(&mut budget, 4, |limit| read_body((&b"ab"[..]).chain(Broken), limit)).is_err());
        assert_eq!(budget, 8);
        assert!(budgeted(&mut budget, 3, |limit| read_body(&b"oversize"[..], limit)).is_err());
        assert_eq!(budget, 4);
        assert_eq!(budgeted(&mut budget, 10, |limit| read_body(&b"fits"[..], limit)).unwrap(), b"fits");
        assert_eq!(budget, 0);
        assert!(budgeted(&mut budget, 10, |_| panic!("exhausted budget issued a request")).is_err());
    }

    #[test]
    fn only_the_file_manifest_receives_the_token_and_a_partial_result_remains_usable() {
        let bytes = raster();
        let key = figcraft_format::fig::image_reference(&bytes);
        let absent = "1".repeat(40);
        let mut requests = Vec::new();
        let mut budget = RecoveryBudget::new(MAX_TOTAL);
        let (images, note) = resolve("ExampleKey", &[absent, key.clone()], "example-token", &mut budget, |url, token, limit, _| {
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
