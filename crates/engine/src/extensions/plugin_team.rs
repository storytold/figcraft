//! Team libraries a plugin may enable (`permissions.teamLibraries`, plugin API 11): each entry of
//! its manifest is a share link of a library's file on a `figcraft-server`, or the server's address
//! alone (any library there). A plugin's `library.add` with a share link passes only when the link
//! reaches one of those servers (and, for a link entry, that file). Links are read strictly, by the
//! rules the collaboration link connects with ([`figcraft_collab::address`]): anything they could
//! read two ways (escapes, a key given twice, user info, a fragment) is refused.

pub(crate) use figcraft_collab::address::{TeamLibrary as Target, team_library as read};

use crate::plugins::Manifest;

/// What plugin `m`'s manifest names in `permissions.teamLibraries`, read (entries that don't read
/// are left out: [`check_manifest`] refuses them), without duplicates, sorted.
pub(crate) fn targets(m: &Manifest) -> Vec<Target> {
    let mut out: Vec<Target> = m.permissions.team_libraries.iter().filter_map(|l| read(l).ok()).collect();
    out.sort();
    out.dedup();
    out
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
