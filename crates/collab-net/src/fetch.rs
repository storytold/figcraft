//! Reading a web page or picture for a board's link card ([`NetRequest::Web`]): `http` and
//! `https` only, a few seconds at most, a few redirects, and at most [`MAX_WEB_BYTES`] of body
//! (after decompression). Nothing is sent but the request itself: no cookies, no credentials.
//! A plugin's request ([`NetRequest::Http`]) is the same, but `https` only and with no redirects
//! followed (the plugin gets the redirect and may ask for its target, which is checked again).
//!
//! [`NetRequest::Web`]: figcraft_engine::live::NetRequest::Web
//! [`NetRequest::Http`]: figcraft_engine::live::NetRequest::Http

use std::io::Read;
use std::time::Duration;

use figcraft_engine::live::{HttpResponse, MAX_WEB_BYTES, WebPage};
use ureq::ResponseExt;

/// Read `url` (see the module docs).
pub(crate) fn web(url: &str) -> Result<WebPage, String> {
    let scheme = url.split_once("://").map(|(s, _)| s.to_ascii_lowercase());
    if !matches!(scheme.as_deref(), Some("http" | "https")) {
        return Err("only http and https addresses have previews".into());
    }
    let agent = agent(ureq::Agent::config_builder().max_redirects(5).user_agent(concat!("FigCraft/", env!("CARGO_PKG_VERSION"), " (link preview)")));
    let mut resp = agent.get(url).call().map_err(|e| format!("couldn't reach {}: {e}", host(url)))?;
    let final_url = resp.get_uri().to_string();
    let content_type = header(&resp, "content-type");
    let mut body = Vec::new();
    resp.body_mut().with_config().reader().take(MAX_WEB_BYTES as u64).read_to_end(&mut body).map_err(|e| e.to_string())?;
    Ok(WebPage { url: final_url, content_type, body })
}

/// A plugin's `GET` or `HEAD` request to `url` (see the module docs); the engine has checked both
/// against the plugin's manifest. A body over [`MAX_WEB_BYTES`] fails rather than arriving cut.
pub(crate) fn http(url: &str, method: &str) -> Result<HttpResponse, String> {
    let agent = agent(ureq::Agent::config_builder().https_only(true).max_redirects(0).http_status_as_error(false).user_agent(concat!(
        "FigCraft/",
        env!("CARGO_PKG_VERSION"),
        " (plugin)"
    )));
    let call = match method {
        "GET" => agent.get(url).call(),
        "HEAD" => agent.head(url).call(),
        _ => return Err(format!("plugins can't send {method} requests")),
    };
    let mut resp = call.map_err(|e| format!("couldn't reach {}: {e}", host(url)))?;
    let (status, content_type, location) = (resp.status().as_u16(), header(&resp, "content-type"), header(&resp, "location"));
    let mut body = Vec::new();
    // A HEAD answer has no body, though its headers may say it's compressed.
    if method != "HEAD" {
        resp.body_mut().with_config().reader().take(MAX_WEB_BYTES as u64 + 1).read_to_end(&mut body).map_err(|e| e.to_string())?;
    }
    if body.len() > MAX_WEB_BYTES {
        return Err(format!("the response from {} is larger than {} MB", host(url), MAX_WEB_BYTES >> 20));
    }
    Ok(HttpResponse { status, content_type, location, body })
}

/// An agent from `config` that trusts the platform's certificates and waits a few seconds at most.
/// The body cap is on the decoded body: a small compressed answer can't grow past it.
fn agent(config: ureq::config::ConfigBuilder<ureq::typestate::AgentScope>) -> ureq::Agent {
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    config.tls_config(tls).timeout_connect(Some(Duration::from_secs(5))).timeout_global(Some(Duration::from_secs(10))).build().new_agent()
}

/// Header `name` of `resp` as text (empty when missing or not text).
fn header(resp: &ureq::http::Response<ureq::Body>, name: &str) -> String {
    resp.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_string()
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
        assert!(super::http("http://example.com/", "GET").is_err(), "plugins get https only");
        assert_eq!(super::host("https://user:secret@example.com:8080/a?token=x"), "example.com:8080");
    }
}
