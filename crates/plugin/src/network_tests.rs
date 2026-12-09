//! `permissions.network` (#1883): exact host names and read-only methods, from API 9, and only
//! HTTPS addresses on exactly those hosts pass.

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
        assert_eq!(net.refusal("GET", ok), None, "{ok}");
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
        assert!(net.refusal("GET", bad).is_some(), "{bad}");
    }
    assert!(net.refusal("HEAD", "https://cat.example.org/").is_some(), "a method it didn't ask for");
}
