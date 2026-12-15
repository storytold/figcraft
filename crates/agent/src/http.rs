//! Blocking HTTP for the provider adapters: rustls, no async runtime (the shape `figcraft-mcp`
//! and `collab-net` already use).
//!
//! Certificates are trusted the way live sessions trust them (`figcraft-collab-net`'s `tls.rs`):
//! Mozilla's public roots (compiled in), the authorities this computer trusts (its certificate
//! store, unless `FIGCRAFT_NO_SYSTEM_ROOTS` is set) and any in the PEM file `FIGCRAFT_CA_FILE`
//! names, so a model server behind a private or company authority works once that authority is
//! installed or named. Certificates are always verified.

use std::ffi::OsStr;
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use rustls::pki_types::CertificateDer;
use serde_json::Value;
use ureq::tls::{Certificate, PemItem, RootCerts, TlsConfig};

/// The variable naming a PEM file of extra certificate authorities to trust (the one live
/// sessions read too).
pub const CA_FILE: &str = "FIGCRAFT_CA_FILE";

/// The variable that, set, leaves the operating system's certificate store out.
pub const NO_SYSTEM_ROOTS: &str = "FIGCRAFT_NO_SYSTEM_ROOTS";

pub struct Http {
    agent: ureq::Agent,
    /// Why the authorities couldn't be set up (an unreadable `FIGCRAFT_CA_FILE`): every request
    /// answers with it instead of quietly trusting less than asked.
    trust_error: Option<String>,
}

/// The authorities to trust: Mozilla's roots, the computer's store when `system` is set, and the
/// certificates in the PEM file `ca_file`, if any.
fn root_certs_from(ca_file: Option<&OsStr>, system: bool) -> Result<Vec<Certificate<'static>>, String> {
    let mut certs: Vec<Certificate<'static>> =
        webpki_root_certs::TLS_SERVER_ROOT_CERTS.iter().map(|c| Certificate::from_der(c.as_ref()).to_owned()).collect();
    if system {
        // An unreadable store adds nothing.
        let found = rustls_native_certs::load_native_certs();
        for e in &found.errors {
            log::warn!("system certificate store: {e}");
        }
        certs.extend(found.certs.iter().map(|c| Certificate::from_der(c.as_ref()).to_owned()));
    }
    if let Some(path) = ca_file {
        let shown = Path::new(path).display().to_string();
        let pem = std::fs::read(path).map_err(|e| format!("can't read {CA_FILE} ({shown}): {e}"))?;
        // ureq hands the certificates to rustls, which quietly skips one it can't use as an
        // authority: only those it can use count (as live sessions count them).
        let mut usable = rustls::RootCertStore::empty();
        let before = certs.len();
        for item in ureq::tls::parse_pem(&pem) {
            if let PemItem::Certificate(c) = item.map_err(|e| format!("can't read the certificates in {CA_FILE} ({shown}): {e}"))?
                && usable.add(CertificateDer::from(c.der())).is_ok()
            {
                certs.push(c);
            }
        }
        if certs.len() == before {
            return Err(format!("{CA_FILE} ({shown}) has no certificate this app can use"));
        }
    }
    Ok(certs)
}

/// The authorities from the environment, read once.
fn root_certs() -> Result<RootCerts, String> {
    static ROOTS: OnceLock<Result<RootCerts, String>> = OnceLock::new();
    ROOTS
        .get_or_init(|| {
            let system = std::env::var_os(NO_SYSTEM_ROOTS).is_none();
            root_certs_from(std::env::var_os(CA_FILE).as_deref(), system).map(|c| RootCerts::new_with_certs(&c))
        })
        .clone()
}

/// A response whose body is still being read (the SSE stream of a model answer).
pub struct Reply {
    pub status: u16,
    pub body: Box<dyn BufRead + Send>,
}

impl Http {
    pub fn new() -> Self {
        // A streamed answer can run for minutes: no whole-request deadline, but a stuck
        // connection is caught by the per-read limit.
        Self::build(None)
    }

    /// For a short question (the model list): the whole request ends within `deadline`.
    pub fn with_deadline(deadline: Duration) -> Self {
        Self::build(Some(deadline))
    }

    fn build(deadline: Option<Duration>) -> Self {
        let (roots, trust_error) = match root_certs() {
            Ok(roots) => (roots, None),
            Err(e) => {
                log::warn!("{e}");
                (RootCerts::WebPki, Some(e))
            }
        };
        let config = ureq::Agent::config_builder()
            .timeout_global(deadline)
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(120)))
            .timeout_per_read(Some(Duration::from_secs(300)))
            // A 4xx carries the provider's message: read it, don't turn it into a bare error.
            .http_status_as_error(false)
            .tls_config(TlsConfig::builder().root_certs(roots).build())
            .build();
        Self { agent: config.new_agent(), trust_error }
    }

    fn trusted(&self) -> Result<(), String> {
        self.trust_error.clone().map_or(Ok(()), Err)
    }

    fn send(&self, request: ureq::RequestBuilder<ureq::typestate::WithBody>, headers: &[(&str, String)], body: &Value) -> Result<Reply, String> {
        self.trusted()?;
        let mut request = request;
        for (name, value) in headers {
            request = request.header(*name, value.clone());
        }
        let response = request.send_json(body).map_err(network)?;
        let status = response.status().as_u16();
        let body = Box::new(BufReader::new(response.into_body().into_reader()));
        Ok(Reply { status, body })
    }

    /// POST JSON and stream the answer back.
    pub fn post(&self, url: &str, headers: &[(&str, String)], body: &Value) -> Result<Reply, String> {
        self.send(self.agent.post(url), headers, body)
    }

    /// GET JSON (model lists), with the response body read whole.
    pub fn get_json(&self, url: &str, headers: &[(&str, String)]) -> Result<Value, String> {
        self.trusted()?;
        let mut request = self.agent.get(url);
        for (name, value) in headers {
            request = request.header(*name, value.clone());
        }
        let response = request.call().map_err(network)?;
        let status = response.status().as_u16();
        let mut body = response.into_body();
        let text = match body.read_to_string() {
            Ok(text) => text,
            // The status stays in front of the error, so a refused key (401, 403) is still known
            // when its body is cut short or isn't text.
            Err(e) if status >= 400 => return Err(format!("{status}: reading the answer failed: {e}")),
            Err(e) => return Err(format!("reading the answer failed: {e}")),
        };
        if status >= 400 {
            return Err(status_message(status, &text));
        }
        serde_json::from_str(&text).map_err(|e| format!("the endpoint sent something that is not JSON: {e}"))
    }
}

impl Default for Http {
    fn default() -> Self {
        Self::new()
    }
}

fn network(e: ureq::Error) -> String {
    // rustls's verdict arrives wrapped (as an I/O error on the handshake), so it is told by its name.
    if format!("{e:?}").contains("UnknownIssuer") {
        return format!(
            "the endpoint's certificate isn't signed by an authority this app trusts (for a private or self-signed certificate, add its authority to this computer's trusted certificates, or set {CA_FILE} to its authority's PEM file)"
        );
    }
    match e {
        ureq::Error::Timeout(t) => format!("the endpoint did not answer in time ({t})"),
        ureq::Error::StatusCode(code) => format!("the endpoint answered {code}"),
        ureq::Error::Io(e) => format!("network error: {e}"),
        other => format!("request failed: {other}"),
    }
}

/// The provider's own error message when it sent one, else the status and the start of the body.
pub fn status_message(status: u16, body: &str) -> String {
    if let Ok(v) = serde_json::from_str::<Value>(body)
        && let Some(m) = v.get("error").and_then(|e| e.get("message")).and_then(Value::as_str)
    {
        return format!("{status}: {m}");
    }
    let head: String = body.chars().take(400).collect();
    format!("{status}: {}", head.trim())
}

/// The whole body of a failed reply, for its message.
pub fn read_error(status: u16, body: Box<dyn BufRead + Send>) -> String {
    use std::io::Read as _;
    let mut text = String::new();
    let _ = body.take(64 * 1024).read_to_string(&mut text);
    status_message(status, &text)
}

#[cfg(test)]
mod trust_tests {
    use super::*;

    /// collab-net's test authority (DER), which signed its `localhost` test certificate.
    const TEST_CA: &[u8] = include_bytes!("../../collab-net/src/testdata/test-ca.der");

    /// The test authority as a PEM file's text.
    fn test_ca_pem() -> String {
        use base64::Engine as _;
        let b64 = base64::engine::general_purpose::STANDARD.encode(TEST_CA);
        let lines: Vec<&str> = b64.as_bytes().chunks(64).map(|c| std::str::from_utf8(c).unwrap()).collect();
        format!("-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n", lines.join("\n"))
    }

    fn temp_file(name: &str, text: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("figcraft-agent-{}-{name}", std::process::id()));
        std::fs::write(&p, text).unwrap();
        p
    }

    #[test]
    fn public_roots_without_anything_else() {
        let certs = root_certs_from(None, false).unwrap();
        assert!(certs.len() > 100, "Mozilla's roots: {}", certs.len());
    }

    #[test]
    fn a_named_authority_is_added() {
        let p = temp_file("ca.pem", &test_ca_pem());
        let base = root_certs_from(None, false).unwrap().len();
        let with = root_certs_from(Some(p.as_os_str()), false);
        std::fs::remove_file(&p).unwrap();
        let with = with.unwrap();
        assert_eq!(with.len(), base + 1);
        assert_eq!(with.last().map(|c| c.der().to_vec()), Some(TEST_CA.to_vec()));
    }

    #[test]
    fn an_unreadable_or_empty_file_is_an_error_naming_the_variable() {
        let missing = std::env::temp_dir().join("figcraft-agent-no-such-ca.pem");
        let e = root_certs_from(Some(missing.as_os_str()), false).expect_err("a missing file is an error");
        assert!(e.contains(CA_FILE), "{e}");
        let p = temp_file("empty.pem", "not a certificate\n");
        let e = root_certs_from(Some(p.as_os_str()), false);
        std::fs::remove_file(&p).unwrap();
        let e = e.expect_err("a file without certificates is an error");
        assert!(e.contains("has no certificate"), "{e}");
    }

    /// A certificate block whose contents aren't a certificate would be skipped when the agent is
    /// built, leaving only the other authorities: the file is refused instead.
    #[test]
    fn a_file_without_a_usable_certificate_is_an_error_naming_the_variable() {
        let p = temp_file("not-x509.pem", "-----BEGIN CERTIFICATE-----\nAQID\n-----END CERTIFICATE-----\n");
        let e = root_certs_from(Some(p.as_os_str()), false);
        std::fs::remove_file(&p).unwrap();
        let e = e.expect_err("a file whose only certificate block isn't a certificate is an error");
        assert!(e.contains(CA_FILE), "{e}");
    }

    /// Windows and macOS always have a certificate store; Linux machines may not, so it is not checked there.
    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn the_computer_store_is_read() {
        let without = root_certs_from(None, false).unwrap().len();
        let with = root_certs_from(None, true).unwrap().len();
        assert!(with > without, "{with} authorities with the store, {without} without");
    }

    /// A private authority's server: refused with Mozilla's roots alone, trusted once the authority is named.
    #[test]
    fn a_private_authority_server_is_trusted_when_named() {
        use std::io::{Read as _, Write as _};
        use std::net::TcpListener;
        use std::sync::Arc;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let cert = rustls::pki_types::CertificateDer::from(include_bytes!("../../collab-net/src/testdata/localhost.der").to_vec());
        let key = rustls::pki_types::PrivateKeyDer::try_from(include_bytes!("../../collab-net/src/testdata/localhost-key.der").to_vec()).unwrap();
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .unwrap();
        let config = Arc::new(config);
        // Two connections: the refused one (the client hangs up during the handshake) and the trusted one.
        std::thread::spawn(move || {
            for stream in listener.incoming().take(2) {
                let conn = rustls::ServerConnection::new(config.clone()).unwrap();
                let mut tls = rustls::StreamOwned::new(conn, stream.unwrap());
                let mut buf = [0u8; 2048];
                let _ = tls.read(&mut buf);
                let body = "{\"data\":[{\"id\":\"house-model\"}]}";
                let _ = write!(
                    tls,
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = tls.flush();
                tls.conn.send_close_notify();
                let _ = tls.flush();
            }
        });
        let url = format!("https://localhost:{port}/v1/models");
        let agent = |roots: Vec<Certificate<'static>>| Http {
            agent: ureq::Agent::config_builder()
                // Straight to the local server, whatever proxy the environment names.
                .proxy(None)
                .tls_config(TlsConfig::builder().root_certs(RootCerts::new_with_certs(&roots)).build())
                .http_status_as_error(false)
                .build()
                .new_agent(),
            trust_error: None,
        };
        let refused = agent(root_certs_from(None, false).unwrap()).get_json(&url, &[]);
        assert!(refused.as_ref().err().is_some_and(|e| e.contains(CA_FILE)), "{refused:?}");
        let p = temp_file("server-ca.pem", &test_ca_pem());
        let named = root_certs_from(Some(p.as_os_str()), false);
        std::fs::remove_file(&p).unwrap();
        let answer = agent(named.unwrap()).get_json(&url, &[]);
        assert_eq!(answer.unwrap()["data"][0]["id"].as_str(), Some("house-model"));
    }
}
