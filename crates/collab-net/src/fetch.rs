//! Reading a web page or picture for a board's link card ([`NetRequest::Web`]): `http` and
//! `https` only, a few seconds at most, a few redirects, and at most [`MAX_WEB_BYTES`] of body
//! (after decompression). Nothing is sent but the request itself: no cookies, no credentials.
//!
//! [`NetRequest::Web`]: figcraft_engine::live::NetRequest::Web

use std::io::Read;
use std::time::Duration;

use figcraft_engine::live::{MAX_WEB_BYTES, WebPage};
use ureq::ResponseExt;

/// Read `url` (see the module docs).
pub(crate) fn web(url: &str) -> Result<WebPage, String> {
    let scheme = url.split_once("://").map(|(s, _)| s.to_ascii_lowercase());
    if !matches!(scheme.as_deref(), Some("http" | "https")) {
        return Err("only http and https addresses have previews".into());
    }
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    let agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(Duration::from_secs(5)))
        .timeout_global(Some(Duration::from_secs(10)))
        .max_redirects(5)
        .user_agent(concat!("FigCraft/", env!("CARGO_PKG_VERSION"), " (link preview)"))
        .build()
        .new_agent();
    let mut resp = agent.get(url).call().map_err(|e| format!("couldn't reach {}: {e}", host(url)))?;
    let content_type = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or_default().to_string();
    let final_url = resp.get_uri().to_string();
    // The cap is on the decoded body: a small compressed answer can't grow past it.
    let mut body = Vec::new();
    resp.body_mut().with_config().reader().take(MAX_WEB_BYTES as u64).read_to_end(&mut body).map_err(|e| e.to_string())?;
    Ok(WebPage { url: final_url, content_type, body })
}

/// The host of `url`, for a message (never its path or query, which can carry tokens).
fn host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    authority.rsplit_once('@').map_or(authority, |(_, host)| host)
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_web_addresses_are_read_and_messages_name_only_the_host() {
        assert!(super::web("file:///etc/passwd").is_err());
        assert!(super::web("ftp://example.com/").is_err());
        assert_eq!(super::host("https://user:secret@example.com:8080/a?token=x"), "example.com:8080");
    }
}
