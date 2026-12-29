//! `permissions.network` (#1883): exact host names and read-only methods from API 9, methods that
//! send data from API 12, and only HTTPS addresses on exactly those hosts pass, with bounded
//! bodies and headers.

use serde_json::{Value, json};

use crate::Manifest;

fn manifest(api: u32, network: Value) -> Result<Manifest, String> {
    Manifest::from_value(&json!({"id": "org.example.cat", "name": "Cat", "main": "cat.wasm", "api": api, "permissions": {"network": network}}))
}

#[test]
fn exact_hosts_and_read_only_methods_from_api_9() {
    let m = manifest(9, json!({"allowedDomains": [" Catalogue.Example.org "]})).unwrap();
    let net = m.permissions.network.unwrap();
    assert_eq!(net.allowed_domains, ["catalogue.example.org"]);
    assert_eq!(net.methods, ["GET"], "GET when none is given");
    assert!(manifest(8, json!({"allowedDomains": ["example.org"]})).unwrap_err().contains("API 9"));
    for bad in [
        json!({"allowedDomains": []}),
        json!({"allowedDomains": ["*.example.org"]}),
        json!({"allowedDomains": ["example.org:8443"]}),
        json!({"allowedDomains": ["https://example.org"]}),
        json!({"allowedDomains": ["example.org/path"]}),
        json!({"allowedDomains": ["localhost"]}),
        json!({"allowedDomains": ["10.0.0.5"]}),
        json!({"allowedDomains": ["-bad.example.org"]}),
        json!({"allowedDomains": ["example.org", "EXAMPLE.org"]}),
        json!({"allowedDomains": ["example.org"], "methods": ["POST"]}),
        json!({"allowedDomains": ["example.org"], "methods": ["GET", "get"]}),
        json!({"allowedDomains": (0..17).map(|i| format!("h{i}.example.org")).collect::<Vec<_>>()}),
    ] {
        assert!(manifest(9, bad.clone()).is_err(), "{bad}");
    }
}

#[test]
fn only_https_to_the_exact_hosts_and_methods_pass() {
    let net = manifest(9, json!({"allowedDomains": ["cat.example.org"], "methods": ["GET"]})).unwrap().permissions.network.unwrap();
    for ok in ["https://cat.example.org", "HTTPS://CAT.example.org/a?b=c#d", "https://cat.example.org?x=1"] {
        assert_eq!(net.refusal("GET", ok, &[], b""), None, "{ok}");
    }
    for bad in [
        "http://cat.example.org/",
        "https://evil.example.org/?cat.example.org",
        "https://cat.example.org.evil.org/",
        "https://cat.example.org:444/",
        r"https://cat.example.org@evil.org/",
        "https://user@cat.example.org/",
        r"https://cat.example.org\@evil.org/",
        "https://cat.example.org/ x",
        "ftp://cat.example.org/",
        "https://",
    ] {
        assert!(net.refusal("GET", bad, &[], b"").is_some(), "{bad}");
    }
    assert!(net.refusal("HEAD", "https://cat.example.org/", &[], b"").is_some(), "a method it didn't ask for");
}

fn sender(api: u32, access: &str, methods: Value) -> Result<Manifest, String> {
    Manifest::from_value(&json!({"id": "org.example.cat", "name": "Cat", "main": "cat.wasm", "api": api,
        "permissions": {"access": access, "network": {"allowedDomains": ["cat.example.org"], "methods": methods}}}))
}

#[test]
fn methods_that_send_data_need_api_12_and_write_access() {
    let net = sender(12, "write", json!(["get", "post", "PUT", "Patch", "DELETE"])).unwrap().permissions.network.unwrap();
    assert_eq!(net.methods, ["GET", "POST", "PUT", "PATCH", "DELETE"]);
    assert!(net.sends());
    assert!(!sender(12, "write", json!(["GET", "HEAD"])).unwrap().permissions.network.unwrap().sends());
    assert!(!sender(12, "read", json!(["GET", "HEAD"])).unwrap().permissions.network.unwrap().sends());
    for m in ["POST", "PUT", "PATCH", "DELETE"] {
        assert!(sender(11, "write", json!([m])).unwrap_err().contains("API 12"), "{m} before API 12");
        assert!(sender(12, "read", json!([m])).unwrap_err().contains("write"), "{m} from a read-only plugin");
    }
    for bad in [json!(["OPTIONS"]), json!(["CONNECT"]), json!(["TRACE"]), json!(["POST", "post "])] {
        assert!(sender(12, "write", bad.clone()).is_err(), "{bad}");
    }
}

#[test]
fn bodies_and_headers_are_bounded() {
    use crate::manifest::{MAX_REQUEST_BODY, MAX_REQUEST_HEADERS};
    let net = sender(12, "write", json!(["GET", "POST", "DELETE"])).unwrap().permissions.network.unwrap();
    let url = "https://cat.example.org/items";
    let h = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
    let json_type = h(&[("Content-Type", "application/json"), ("X-Api-Key", "k\tey")]);
    assert_eq!(net.refusal("POST", url, &json_type, br#"{"a":1}"#), None);
    assert_eq!(net.refusal("DELETE", url, &[], b""), None);
    assert_eq!(net.refusal("GET", url, &json_type, b""), None, "a read may carry headers");
    // Methods: only those asked for; a read has no body.
    assert!(net.refusal("PUT", url, &[], b"x").is_some());
    assert!(net.refusal("GET", url, &[], b"x").is_some());
    // The body's size.
    assert_eq!(net.refusal("POST", url, &[], &vec![b'a'; MAX_REQUEST_BODY]), None);
    assert!(net.refusal("POST", url, &[], &vec![b'a'; MAX_REQUEST_BODY + 1]).is_some());
    // The headers: how many, their names and values.
    let many: Vec<(String, String)> = (0..=MAX_REQUEST_HEADERS).map(|i| (format!("X-{i}"), "v".into())).collect();
    assert_eq!(net.refusal("POST", url, &many[1..], b""), None);
    assert!(net.refusal("POST", url, &many, b"").is_some());
    let (long_name, long_value) = ("x".repeat(65), "x".repeat(1025));
    for (name, value) in [
        ("Host", "evil.example.org"),
        ("cookie", "a=b"),
        ("Authorization", "Bearer x"),
        ("Content-Length", "1"),
        ("Connection", "close"),
        ("Transfer-Encoding", "chunked"),
        ("Proxy-Authorization", "x"),
        ("proxy-connection", "x"),
        ("Sec-Fetch-Site", "x"),
        ("", "x"),
        ("X Key", "x"),
        ("X:Key", "x"),
        ("X-Key", "a\r\nHost: evil.example.org"),
        ("X-Key", "a\nb"),
        (long_name.as_str(), "x"),
        ("X-Key", long_value.as_str()),
    ] {
        assert!(net.refusal("POST", url, &h(&[(name, value)]), b"").is_some(), "{name}: {value:?}");
    }
    assert!(net.refusal("POST", url, &h(&[("X-Key", "a"), ("x-key", "b")]), b"").is_some(), "a header twice");
    // The address checks still apply.
    assert!(net.refusal("POST", "http://cat.example.org/", &[], b"x").is_some());
    assert!(net.refusal("POST", "https://cat.example.org:8443/", &[], b"x").is_some());
}
