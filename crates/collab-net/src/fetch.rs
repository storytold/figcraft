//! Reading a web page or picture for a board's link card ([`NetRequest::Web`]): `http` and
//! `https` only, a few seconds at most, a few redirects, and at most [`MAX_WEB_BYTES`] of body
//! (after decompression). Nothing is sent but the request itself: no cookies, no credentials
//! (a plugin's headers and body are its own, checked by the engine first).
//! A plugin's request ([`NetRequest::Http`]) is the same, but `https` only and with no redirects
//! followed (the plugin gets the redirect and may ask for its target, which is checked again),
//! no proxy, and only to public addresses: a host that resolves to this machine or the local
//! network is refused when it connects, so a rebinding name can't reach either.
//!
//! [`NetRequest::Web`]: figcraft_engine::live::NetRequest::Web
//! [`NetRequest::Http`]: figcraft_engine::live::NetRequest::Http

use std::io::Read;
use std::net::IpAddr;
use std::time::Duration;

use figcraft_engine::live::{HttpResponse, MAX_WEB_BYTES, WebPage};
use ureq::ResponseExt;

/// Read `url` (see the module docs).
pub(crate) fn web(url: &str) -> Result<WebPage, String> {
    let scheme = url.split_once("://").map(|(s, _)| s.to_ascii_lowercase());
    if !matches!(scheme.as_deref(), Some("http" | "https")) {
        return Err("only http and https addresses have previews".into());
    }
    let agent = config(ureq::Agent::config_builder().max_redirects(5).user_agent(concat!("FigCraft/", env!("CARGO_PKG_VERSION"), " (link preview)")))
        .new_agent();
    let mut resp = agent.get(url).call().map_err(|e| format!("couldn't reach {}: {e}", host(url)))?;
    let final_url = resp.get_uri().to_string();
    let content_type = header(&resp, "content-type");
    let mut body = Vec::new();
    resp.body_mut().with_config().reader().take(MAX_WEB_BYTES as u64).read_to_end(&mut body).map_err(|e| e.to_string())?;
    Ok(WebPage { url: final_url, content_type, body })
}

/// A plugin's `method` request to `url` with its own `headers` and `body` (see the module docs); the
/// engine has checked them all against the plugin's manifest. A response body over
/// [`MAX_WEB_BYTES`] fails rather than arriving cut.
pub(crate) fn http(url: &str, method: &str, headers: &[(String, String)], body: &[u8]) -> Result<HttpResponse, String> {
    let config = config(ureq::Agent::config_builder().https_only(true).max_redirects(0).http_status_as_error(false).proxy(None).user_agent(concat!(
        "FigCraft/",
        env!("CARGO_PKG_VERSION"),
        " (plugin)"
    )));
    let agent = ureq::Agent::with_parts(config, ureq::unversioned::transport::DefaultConnector::new(), PublicOnly::default());
    let call = match method {
        "GET" => with_headers(agent.get(url), headers).call(),
        "HEAD" => with_headers(agent.head(url), headers).call(),
        "DELETE" if body.is_empty() => with_headers(agent.delete(url), headers).call(),
        "DELETE" => with_headers(agent.delete(url), headers).force_send_body().send(body),
        "POST" => with_headers(agent.post(url), headers).send(body),
        "PUT" => with_headers(agent.put(url), headers).send(body),
        "PATCH" => with_headers(agent.patch(url), headers).send(body),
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

/// `request` with a plugin's own `headers` added.
fn with_headers<B>(request: ureq::RequestBuilder<B>, headers: &[(String, String)]) -> ureq::RequestBuilder<B> {
    headers.iter().fold(request, |r, (name, value)| r.header(name, value))
}

/// `config` trusting the platform's certificates and waiting a few seconds at most. The body cap is
/// on the decoded body: a small compressed answer can't grow past it.
fn config(config: ureq::config::ConfigBuilder<ureq::typestate::AgentScope>) -> ureq::config::Config {
    let tls = ureq::tls::TlsConfig::builder().root_certs(ureq::tls::RootCerts::PlatformVerifier).build();
    config.tls_config(tls).timeout_connect(Some(Duration::from_secs(5))).timeout_global(Some(Duration::from_secs(10))).build()
}

/// Resolves as usual but keeps only public addresses (see the module docs).
#[derive(Debug, Default)]
struct PublicOnly(ureq::unversioned::resolver::DefaultResolver);

impl ureq::unversioned::resolver::Resolver for PublicOnly {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        config: &ureq::config::Config,
        timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let mut addrs = self.empty();
        for a in self.0.resolve(uri, config, timeout)?.iter().filter(|a| public(a.ip())) {
            let _ = addrs.try_push(*a);
        }
        if addrs.is_empty() {
            return Err(ureq::Error::BadUri("it resolves only to this computer or the local network".into()));
        }
        Ok(addrs)
    }
}

/// Whether `ip` is on the internet: not this computer, the local network, a link-local, shared,
/// documentation or unspecified address.
pub(crate) fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, ..] = v4.octets();
            !(v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_documentation()
                || a == 0
                || (a == 100 && (64..128).contains(&b)))
        }
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => public(IpAddr::V4(v4)),
            None => {
                let first = v6.segments()[0];
                !(v6.is_loopback() || v6.is_unspecified() || (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80)
            }
        },
    }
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
        assert!(super::http("http://example.com/", "GET", &[], b"").is_err(), "plugins get https only");
        assert_eq!(super::host("https://user:secret@example.com:8080/a?token=x"), "example.com:8080");
    }

    #[test]
    fn plugins_reach_only_public_addresses() {
        for local in [
            "127.0.0.1",
            "10.0.0.5",
            "172.16.1.1",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "0.0.0.0",
            "::1",
            "fd00::1",
            "fe80::1",
            "::ffff:192.168.1.1",
        ] {
            assert!(!super::public(local.parse().unwrap()), "{local}");
        }
        for public in ["93.184.215.14", "2606:2800:21f:cb07:6820:80da:af6b:8b2c"] {
            assert!(super::public(public.parse().unwrap()), "{public}");
        }
    }

    /// A request that sends data, with or without a body, still reaches no address on this
    /// computer, and an unknown method is refused before anything is sent.
    #[test]
    fn requests_that_send_data_reach_no_local_address() {
        let headers = [("Content-Type".to_string(), "application/json".to_string())];
        for (method, body) in [("POST", &b"{}"[..]), ("PUT", b"{}"), ("PATCH", b"{}"), ("DELETE", b""), ("DELETE", b"{}"), ("GET", b"")] {
            let e = super::http("https://127.0.0.1/items", method, &headers, body).unwrap_err();
            assert!(e.contains("local network"), "{method}: {e}");
        }
        assert!(super::http("https://127.0.0.1/", "TRACE", &[], b"").unwrap_err().contains("TRACE"));
    }
}
