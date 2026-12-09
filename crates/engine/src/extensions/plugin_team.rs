//! Team libraries a plugin may enable (`permissions.teamLibraries`, plugin API 11): each entry of
//! its manifest is a share link of a library's file on a `figcraft-server`, or the server's address
//! alone (any library there). A plugin's `library.add` with a share link passes only when the link
//! reaches one of those servers (and, for a link entry, that file). Links are read strictly, by the
//! rules the collaboration link connects with ([`figcraft_collab::address`]): anything they could
//! read two ways (escapes, a key given twice, user info, a fragment) is refused.

use figcraft_collab::address::{Address, MAX_LINK, safe_path, valid_host};

use crate::plugins::Manifest;

/// What a team library link or server address names: the server (its WebSocket URL, with a
/// certificate pin when it has one) and, for a link, the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    server: String,
    file: Option<String>,
}

const NOT_A_LINK: &str =
    "isn't a team library's share link (figcraft://join?…&file=…, ws://host:port/?file=…) or a server address (host:port, ws://…, wss://…)";

/// Read `entry`: a share link (`figcraft://join?host=…|server=…&file=…`, `ws(s)://…?file=…`, a
/// team-list link) or a server address alone (`host:port`, `ws(s)://host[:port][/path]`).
pub(crate) fn read(entry: &str) -> Result<Target, &'static str> {
    let entry = entry.trim();
    if entry.is_empty() || entry.len() > MAX_LINK || !entry.bytes().all(|b| b.is_ascii_graphic()) || entry.contains(['%', '#', '@', '\\']) {
        return Err(NOT_A_LINK);
    }
    let Some((scheme, rest)) = entry.split_once("://") else {
        // A server's `host:port` alone.
        return if valid_host(entry) { Ok(Target { server: format!("ws://{}/", lower_host(entry)), file: None }) } else { Err(NOT_A_LINK) };
    };
    let (server, pairs) = if scheme.eq_ignore_ascii_case("figcraft") {
        let (path, query) = rest.split_once('?').ok_or(NOT_A_LINK)?;
        if !path.trim_end_matches('/').eq_ignore_ascii_case("join") {
            return Err(NOT_A_LINK);
        }
        let pairs = pairs(query)?;
        let server = match (value(&pairs, "server"), value(&pairs, "host")) {
            (Some(url), None) if !url.contains('?') => endpoint(&Address::split(url).map_err(|_| NOT_A_LINK)?)?,
            (None, Some(host)) if valid_host(host) => format!("ws://{}/", lower_host(host)),
            _ => return Err(NOT_A_LINK),
        };
        (server, pairs)
    } else {
        let a = Address::split(entry).map_err(|_| NOT_A_LINK)?;
        (endpoint(&a)?, pairs(a.query)?)
    };
    if value(&pairs, "code").is_some() || value(&pairs, "key").is_some() {
        return Err(NOT_A_LINK);
    }
    // A pinned certificate is part of which server is trusted.
    let server = match value(&pairs, "cert") {
        Some(cert) if server.starts_with("wss://") && cert.len() == 43 && id_chars(cert) => format!("{server}?cert={cert}"),
        Some(_) => return Err(NOT_A_LINK),
        None => server,
    };
    let file = match value(&pairs, "file") {
        Some(f) if (1..=64).contains(&f.len()) && id_chars(f) => Some(f.to_string()),
        Some(_) => return Err(NOT_A_LINK),
        None if pairs.iter().all(|(k, _)| *k == "cert") => None,
        None => return Err(NOT_A_LINK),
    };
    Ok(Target { server, file })
}

/// `ws(s)://host:port/path/` of an address (the host's name in lower case); a path with `.` or
/// `..` segments isn't one.
fn endpoint(a: &Address) -> Result<String, &'static str> {
    if !safe_path(a.path) {
        return Err(NOT_A_LINK);
    }
    let path = if a.path.ends_with('/') { a.path.to_string() } else { format!("{}/", a.path) };
    Ok(format!("{}://{}{path}", if a.secure { "wss" } else { "ws" }, lower_host(&a.host)))
}

fn lower_host(host: &str) -> String {
    host.to_ascii_lowercase()
}

fn id_chars(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// A query's `key=value` pairs; a key given twice is refused, so no reader takes the other one.
fn pairs(query: &str) -> Result<Vec<(&str, &str)>, &'static str> {
    let mut out: Vec<(&str, &str)> = Vec::new();
    for pair in query.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if out.iter().any(|(seen, _)| *seen == k) {
            return Err(NOT_A_LINK);
        }
        out.push((k, v));
    }
    Ok(out)
}

fn value<'a>(pairs: &[(&str, &'a str)], key: &str) -> Option<&'a str> {
    pairs.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

/// Why plugin `m`'s manifest can't be installed for its team libraries, if it can't: an entry that
/// reads as no link or server.
pub(crate) fn check_manifest(m: &Manifest) -> Result<(), String> {
    for l in &m.permissions.team_libraries {
        read(l).map_err(|why| format!("`{}` in `permissions.teamLibraries` {why}", crate::library_server::shown_path(l)))?;
    }
    Ok(())
}

/// Why plugin `m` may not enable the team library behind share link `link`, if it may not: the
/// link must name a file on a server its manifest's `permissions.teamLibraries` names (that file,
/// for a link entry).
pub(crate) fn refusal(m: &Manifest, link: &str) -> Option<String> {
    let asked = match read(link) {
        Ok(t) if t.file.is_some() => t,
        _ => return Some(format!("that isn't a share link of a library's file: {} can enable a team library only by its link", m.name)),
    };
    let declared = m.permissions.team_libraries.iter().filter_map(|l| read(l).ok());
    if declared.into_iter().any(|d| d.server == asked.server && d.file.as_ref().is_none_or(|f| Some(f) == asked.file.as_ref())) {
        return None;
    }
    Some(format!("that library isn't one {} asked permission to enable (`permissions.teamLibraries`)", m.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(server: &str, file: Option<&str>) -> Target {
        Target { server: server.into(), file: file.map(str::to_string) }
    }

    #[test]
    fn links_and_servers_read_as_the_server_and_file_they_reach() {
        let lib = Some("f1");
        for (entry, want) in [
            ("figcraft://join?host=127.0.0.1:7878&file=f1&token=0123456789abcdef", target("ws://127.0.0.1:7878/", lib)),
            ("figcraft://join?host=Design.Example.org:7878&file=f1&team=1", target("ws://design.example.org:7878/", lib)),
            ("figcraft://join?server=wss://design.example.org/figcraft&file=f1&team=1", target("wss://design.example.org:443/figcraft/", lib)),
            ("ws://127.0.0.1:7878/?file=f1&token=0123456789abcdef", target("ws://127.0.0.1:7878/", lib)),
            ("WSS://design.example.org/?file=f1", target("wss://design.example.org:443/", lib)),
            ("127.0.0.1:7878", target("ws://127.0.0.1:7878/", None)),
            ("ws://127.0.0.1:7878", target("ws://127.0.0.1:7878/", None)),
            ("wss://design.example.org/figcraft/", target("wss://design.example.org:443/figcraft/", None)),
        ] {
            assert_eq!(read(entry), Ok(want), "{entry}");
        }
        let pin = "A".repeat(43);
        assert_ne!(read(&format!("wss://h.example.org/?cert={pin}")), read("wss://h.example.org/"), "a pin is another trust");
    }

    #[test]
    fn anything_read_two_ways_is_refused() {
        for bad in [
            "",
            "design.example.org",
            "https://design.example.org/?file=f1",
            "file:///C:/kits/ui.figcraft",
            "figcraft://join?host=127.0.0.1:7878&host=10.0.0.1:7878&file=f1",
            "figcraft://join?host=127.0.0.1:7878&file=f1&file=f2",
            "figcraft://join?host=127.0.0.1%3A7878&file=f1",
            "figcraft://join?host=127.0.0.1:7878&server=ws://10.0.0.1:7878&file=f1",
            "figcraft://join?server=ws://10.0.0.1:7878/?host=x&file=f1",
            "figcraft://join?host=127.0.0.1:7878&code=ABCDEFGH",
            "figcraft://open?host=127.0.0.1:7878&file=f1",
            "ws://user@127.0.0.1:7878/?file=f1",
            "ws://127.0.0.1:7878/#?file=f1",
            "ws://127.0.0.1:7878/?key=k",
            "ws://127.0.0.1:7878/?token=t",
            "ws://127.0.0.1:7878/?file=../x",
            "ws://127.0.0.1:7878/../?file=f1",
            "ws://127.0.0.1:7878/?cert=AAAA&file=f1",
            "ws://127.0.0.1:7878/ ?file=f1",
        ] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_plugin_enables_only_the_files_and_servers_it_names() {
        let m = |entries: &[&str]| {
            Manifest::from_value(&serde_json::json!({"id": "org.test.team", "name": "Team", "main": "p.wasm", "api": 11,
                "permissions": {"access": "write", "teamLibraries": entries}}))
            .unwrap()
        };
        let link = "figcraft://join?host=127.0.0.1:7878&file=f1&token=0123456789abcdef";
        let one = m(&["figcraft://join?host=127.0.0.1:7878&file=f1&team=1"]);
        assert_eq!(refusal(&one, link), None, "the same file by another of its links");
        assert_eq!(refusal(&one, "ws://127.0.0.1:7878/?file=f1&token=0123456789abcdef"), None);
        assert!(refusal(&one, "figcraft://join?host=127.0.0.1:7878&file=f2&team=1").is_some(), "another file");
        assert!(refusal(&one, "figcraft://join?host=127.0.0.1:7879&file=f1&team=1").is_some(), "another server");
        assert!(refusal(&one, "127.0.0.1:7878").is_some(), "a server isn't a library");
        let server = m(&["127.0.0.1:7878"]);
        assert_eq!(refusal(&server, "figcraft://join?host=127.0.0.1:7878&file=f2&team=1"), None, "any file there");
        assert!(refusal(&server, "wss://127.0.0.1:7878/?file=f2").is_some(), "TLS is another endpoint");
        assert!(check_manifest(&m(&["not-a-link"])).is_err() && check_manifest(&m(&["https://example.org"])).is_err());
        assert!(check_manifest(&one).is_ok() && check_manifest(&server).is_ok());
    }
}
