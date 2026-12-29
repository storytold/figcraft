//! Plugin web requests (#1883): a plugin reads only the hosts and methods its manifest names, over
//! HTTPS, through the session's network link; importing one needs `confirm: true`, a run makes a
//! few requests at most, and a session confined to automation roots makes none.

use std::sync::{Arc, Mutex};

use figcraft_collab::message::ClientMsg;
use serde_json::{Value, json};

use crate::live::{Event, HostOptions, HttpResponse, LiveLink, Presence, SessionInfo};
use crate::plugins_tests::{b64, lit};
use crate::{EngineError, Session};

const HOST: &str = "catalogue.example.org";

/// The requests a scripted web got: (address, method), and the headers and body of the last.
type Asked = Arc<Mutex<Vec<(String, String)>>>;
type Sent = Arc<Mutex<(Vec<(String, String)>, Vec<u8>)>>;

/// A scripted web: every request it gets, answered with `body` (a request's own body, when it
/// sends one, comes back as it was sent).
struct Link(Asked, Vec<u8>, Sent);

impl LiveLink for Link {
    fn host(&mut self, _: u64, _: HostOptions) -> Result<SessionInfo, String> {
        Err("no".into())
    }
    fn join(&mut self, _: u64, _: &str, _: &str) -> Result<(), String> {
        Err("no".into())
    }
    fn leave(&mut self, _: u64) {}
    fn presence(&mut self, _: u64, _: &Presence) {}
    fn send(&mut self, _: u64, _: ClientMsg) {}
    fn poll(&mut self) -> Vec<(u64, Event)> {
        Vec::new()
    }
    fn http(&mut self, url: &str, method: &str, headers: &[(String, String)], body: &[u8]) -> Result<HttpResponse, String> {
        self.0.lock().unwrap().push((url.into(), method.into()));
        *self.2.lock().unwrap() = (headers.to_vec(), body.to_vec());
        let reply = if body.is_empty() { self.1.clone() } else { body.to_vec() };
        Ok(HttpResponse { status: 200, content_type: "application/json".into(), location: String::new(), body: reply })
    }
}

/// A session online to a web that answers `body`, the requests it got and what the last sent.
fn online_sending(body: &[u8]) -> (Session, Asked, Sent) {
    let (asked, sent) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Default::default())));
    let mut s = Session::new();
    s.live.install(Box::new(Link(asked.clone(), body.to_vec(), sent.clone())));
    (s, asked, sent)
}

/// A session online to a web that answers `body`, and the requests it got.
fn online(body: &[u8]) -> (Session, Asked) {
    let (s, asked, _) = online_sending(body);
    (s, asked)
}

/// A module that makes `requests` (JSON) in order and outputs the reply to the last one.
fn fetcher(requests: &[Value]) -> Vec<u8> {
    let (mut data, mut body, mut at) = (String::new(), String::new(), 0usize);
    for r in requests {
        let r = r.to_string();
        data += &format!("(data (i32.const {at}) \"{}\")\n", lit(&r));
        body += &format!("(drop (call $http (i32.const {at}) (i32.const {})))\n", r.len());
        at += r.len();
    }
    let wat = format!(
        r#"(module
          (import "figcraft" "http_request" (func $http (param i32 i32) (result i32)))
          (import "figcraft" "reply_read" (func $reply_read (param i32 i32) (result i32)))
          (import "figcraft" "set_output" (func $set_output (param i32 i32)))
          (memory (export "memory") 2)
          {data}
          (func (export "figcraft_run") (param $n i32) (result i32)
            {body}
            (call $set_output (i32.const 40000) (call $reply_read (i32.const 40000) (i32.const 20000)))
            (i32.const 0)))"#
    );
    wat::parse_str(&wat).unwrap_or_else(|e| panic!("{e}\n{wat}"))
}

fn manifest(id: &str, network: Option<Value>) -> Value {
    let mut m = json!({"id": id, "name": "Fetcher", "version": "1.0.0", "main": "plugin.wasm", "api": 9, "permissions": {"access": "read"}});
    if let Some(n) = network {
        m["permissions"]["network"] = n;
    }
    m
}

fn import(s: &mut Session, manifest: &Value, requests: &[Value], extra: Value) -> Result<Value, EngineError> {
    let mut p = json!({"manifest": manifest, "wasm": b64(&fetcher(requests))});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    s.execute("plugin.import", &p)
}

/// Install plugin `id` reading `HOST` with GET that makes `requests`, run it, and return its output.
fn run(s: &mut Session, id: &str, requests: &[Value]) -> Value {
    import(s, &manifest(id, Some(json!({"allowedDomains": [HOST]}))), requests, json!({"confirm": true})).unwrap();
    let out = s.execute("plugin.run", &json!({"id": id})).unwrap()["output"].clone();
    // A refusal is the reply's text; a response is its JSON.
    out.as_str().and_then(|t| serde_json::from_str(t).ok()).unwrap_or(out)
}

#[test]
fn a_plugin_reads_its_hosts_and_nothing_else() {
    let (mut s, asked) = online(br#"{"icons":3}"#);
    let url = format!("https://{HOST}/icons.json");
    let out = run(&mut s, "org.test.get", &[json!({"url": url})]);
    assert_eq!(out["status"], 200, "{out}");
    assert_eq!(out["body"], r#"{"icons":3}"#);
    assert_eq!(*asked.lock().unwrap(), vec![(url, "GET".to_string())]);
    // Another scheme, host, port, user info or method is refused before the link is asked.
    for (i, (url, method)) in [
        (format!("http://{HOST}/"), "GET"),
        ("https://other.example.org/".into(), "GET"),
        (format!("https://{HOST}:8443/"), "GET"),
        (format!("https://{HOST}@other.example.org/"), "GET"),
        (format!("https://{HOST}/"), "POST"),
        (format!("https://{HOST}/"), "HEAD"),
    ]
    .into_iter()
    .enumerate()
    {
        let out = run(&mut s, &format!("org.test.bad{i}"), &[json!({"url": url, "method": method})]);
        assert!(out.as_str().is_some_and(|t| t.contains("asked for") || t.contains("https://")), "{url} {method}: {out}");
    }
    assert_eq!(asked.lock().unwrap().len(), 1, "no refused request reached the network");
}

#[test]
fn a_plugin_on_api_12_posts_json_with_its_headers() {
    let (mut s, asked, sent) = online_sending(b"{}");
    let mut m = manifest("org.test.post", Some(json!({"allowedDomains": [HOST], "methods": ["GET", "POST"]})));
    m["api"] = json!(12);
    m["permissions"]["access"] = json!("write");
    let url = format!("https://{HOST}/items");
    let post = json!({"url": url, "method": "post", "headers": {"Content-Type": "application/json"}, "body": r#"{"name":"cat"}"#});
    import(&mut s, &m, &[post], json!({"confirm": true})).unwrap();
    let out = s.execute("plugin.run", &json!({"id": "org.test.post"})).unwrap()["output"].clone();
    let out: Value = out.as_str().and_then(|t| serde_json::from_str(t).ok()).unwrap_or(out);
    assert_eq!(out["status"], 200, "{out}");
    assert_eq!(out["body"], r#"{"name":"cat"}"#, "the reply to what it sent");
    assert_eq!(*asked.lock().unwrap(), vec![(url.clone(), "POST".to_string())]);
    assert_eq!(*sent.lock().unwrap(), (vec![("Content-Type".to_string(), "application/json".to_string())], br#"{"name":"cat"}"#.to_vec()));
    // Bytes go as `bodyBase64` and arrive as they were.
    m["id"] = json!("org.test.bytes");
    import(&mut s, &m, &[json!({"url": url, "method": "POST", "bodyBase64": b64(&[0xff, 0x00])})], json!({"confirm": true})).unwrap();
    s.execute("plugin.run", &json!({"id": "org.test.bytes"})).unwrap();
    assert_eq!(sent.lock().unwrap().1, [0xff, 0x00]);
    // A header it may not set, a body on a read, or headers and a body it can't be read as, is
    // refused before the link is asked.
    for (i, bad) in [
        json!({"url": url, "method": "POST", "headers": {"Cookie": "a=b"}, "body": "x"}),
        json!({"url": url, "method": "GET", "body": "x"}),
        json!({"url": url, "method": "PUT", "body": "x"}),
        json!({"url": url, "method": "POST", "headers": ["X-Key", "k"]}),
        json!({"url": url, "method": "POST", "headers": {"X-Key": 1}}),
        json!({"url": url, "method": "POST", "body": "x", "bodyBase64": "eA=="}),
        json!({"url": url, "method": "POST", "bodyBase64": "not base64!"}),
        json!({"url": url, "method": "POST", "body": {"name": "cat"}}),
    ]
    .into_iter()
    .enumerate()
    {
        let id = format!("org.test.post{i}");
        m["id"] = json!(id);
        import(&mut s, &m, std::slice::from_ref(&bad), json!({"confirm": true})).unwrap();
        let out = s.execute("plugin.run", &json!({"id": id})).unwrap()["output"].clone();
        assert!(out.as_str().is_some_and(|t| serde_json::from_str::<Value>(t).is_err()), "{bad}: {out}");
    }
    assert_eq!(asked.lock().unwrap().len(), 2, "no refused request reached the network");
}

#[test]
fn an_older_plugin_sends_no_body_or_headers() {
    let (mut s, _, sent) = online_sending(b"{}");
    let get = json!({"url": format!("https://{HOST}/"), "headers": {"X-Key": "k"}, "body": "ignored"});
    let out = run(&mut s, "org.test.old", &[get]);
    assert_eq!(out["status"], 200, "{out}");
    assert_eq!(*sent.lock().unwrap(), (Vec::new(), Vec::new()));
}

#[test]
fn a_binary_body_arrives_as_base64() {
    let (mut s, _) = online(&[0xff, 0x00, 0x7f]);
    let out = run(&mut s, "org.test.bin", &[json!({"url": format!("https://{HOST}/a.png")})]);
    assert_eq!(out["bodyBase64"], b64(&[0xff, 0x00, 0x7f]), "{out}");
    assert!(out.get("body").is_none());
}

#[test]
fn a_plugin_without_the_permission_reaches_nothing() {
    let (mut s, asked) = online(b"{}");
    import(&mut s, &manifest("org.test.none", None), &[json!({"url": format!("https://{HOST}/")})], json!({})).unwrap();
    let out = s.execute("plugin.run", &json!({"id": "org.test.none"})).unwrap();
    assert!(out["output"].as_str().unwrap_or_default().contains("permissions.network"), "{out}");
    assert!(asked.lock().unwrap().is_empty());
}

#[test]
fn importing_a_plugin_that_reads_the_web_needs_confirmation() {
    let (mut s, _) = online(b"{}");
    let m = manifest("org.test.ask", Some(json!({"allowedDomains": [HOST], "methods": ["get", "HEAD"]})));
    let e = import(&mut s, &m, &[], json!({})).unwrap_err().to_string();
    assert!(e.contains(HOST) && e.contains("confirm"), "{e}");
    let checked = import(&mut s, &m, &[], json!({"check": true})).unwrap();
    assert_eq!(checked["permissions"]["network"]["methods"], json!(["GET", "HEAD"]), "{checked}");
    assert!(s.prefs.plugins.is_empty(), "neither refusal nor check installs it");
    // Approving what was shown imports only that: other hosts ask again.
    let shown = checked["permissions"]["network"].clone();
    let mut other = shown.clone();
    other["allowedDomains"] = json!(["other.example.org"]);
    assert!(import(&mut s, &m, &[], json!({"confirm": other})).is_err());
    assert!(s.prefs.plugins.is_empty());
    import(&mut s, &m, &[], json!({"confirm": shown})).unwrap();
    assert_eq!(s.prefs.plugins.len(), 1);
}

#[test]
fn a_run_makes_a_few_requests_at_most() {
    let (mut s, asked) = online(b"{}");
    let one = json!({"url": format!("https://{HOST}/")});
    let out = run(&mut s, "org.test.many", &vec![one; 9]);
    assert!(out.as_str().is_some_and(|t| t.contains("web requests per run")), "{out}");
    assert!(asked.lock().unwrap().len() < 9);
}

#[test]
fn a_session_confined_to_automation_roots_reaches_no_host() {
    let dir = std::env::temp_dir().join(format!("figcraft-plugin-net-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let roots = Arc::new(crate::file_access::Roots::new(&[], &[dir.to_string_lossy().into_owned()]).unwrap());
    let (mut s, asked) = online(b"{}");
    let out = crate::file_access::confined(Some(&roots), || run(&mut s, "org.test.confined", &[json!({"url": format!("https://{HOST}/")})]));
    assert!(out.as_str().is_some_and(|t| t.contains(crate::file_access::NETWORK_REFUSED)), "{out}");
    assert!(asked.lock().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}
