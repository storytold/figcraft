//! Team library helpers: links, what is shown of them, and the archive a server keeps.

use super::*;

#[test]
fn links_archives_and_junk() {
    assert!(is_server_link("figcraft://join?host=h:1&file=f&token=t") && is_server_link(" WS://h:1/?file=f&token=t"));
    assert!(!is_server_link("C:/kits/ui.figcraft") && !is_server_link("/srv/ws://x"));
    assert_eq!(shown_path("figcraft://join?host=h:1&file=f&token=secret&x=1"), "figcraft://join?host=h:1&file=f&token=…&x=1");
    assert_eq!(shown_path("ws://h:1/?file=f&token=secret"), "ws://h:1/?file=f&token=…");
    assert_eq!(shown_path("/kits/token=ui.figcraft"), "/kits/token=ui.figcraft", "files are shown as they are");

    let mut s = Session::new();
    let f = s.execute("frame.create", &serde_json::json!({"x": 0, "y": 0, "width": 10, "height": 10, "name": "Chip"})).unwrap();
    s.execute("component.create", &serde_json::json!({"ids": [f["id"]]})).unwrap();
    s.execute("library.publish", &serde_json::json!({})).unwrap();
    let lib = s.doc().unwrap().published.clone().unwrap();
    let back = read_archive(&archive(&lib).unwrap()).unwrap();
    assert_eq!(back.manifest, lib.manifest);
    assert!(read_archive(b"not a zip").is_err());
    let plain = figcraft_format::save_bytes(&Document::new("x"), None).unwrap();
    assert!(read_archive(&plain).unwrap_err().contains("without a library"));
    // Without the app's networking, a team library is a clear error.
    assert!(
        s.execute("library.add", &serde_json::json!({"path": "ws://127.0.0.1:9/?file=f&token=t"})).unwrap_err().to_string().contains("desktop app")
    );
}

#[test]
fn server_publication_retry_discards_stale_in_flight_reply() {
    struct StubLink {
        fetches: usize,
        allow_send: bool,
    }
    impl crate::live::LiveLink for StubLink {
        fn host(&mut self, _: u64, _: crate::live::HostOptions) -> std::result::Result<crate::live::SessionInfo, String> {
            Err("unused".into())
        }
        fn join(&mut self, _: u64, _: &str, _: &str) -> std::result::Result<(), String> {
            Ok(())
        }
        fn leave(&mut self, _: u64) {}
        fn presence(&mut self, _: u64, _: &crate::live::Presence) {}
        fn send(&mut self, _: u64, _: figcraft_collab::message::ClientMsg) {}
        fn poll(&mut self) -> Vec<(u64, crate::live::Event)> {
            Vec::new()
        }
        fn library_background(&mut self, jobs: Vec<(String, LibraryReq)>) -> bool {
            if !self.allow_send {
                return false;
            }
            self.fetches += jobs.len();
            true
        }
    }

    let make_lib = |name: &str| {
        let mut s = Session::new();
        s.execute("style.create", &serde_json::json!({"type": "paint", "name": name, "value": [{"type": "solid", "color": "#0D99FF"}]})).unwrap();
        s.execute("library.publish", &serde_json::json!({})).unwrap();
        archive(s.doc().unwrap().published.as_ref().unwrap()).unwrap()
    };
    let v1 = make_lib("V1");
    let v2 = make_lib("V2");
    let link = "figcraft://join?host=127.0.0.1:47900&file=f&token=t";

    let mut s = Session::new();
    s.live.install(Box::new(StubLink { fetches: 0, allow_send: true }));

    assert!(matches!(s.server_publication(link, true), ServerPublication::Loading));
    // A second refresh while the first fetch is still in flight marks the first reply stale.
    assert!(matches!(s.server_publication(link, true), ServerPublication::Loading));
    assert_eq!(s.live.library_in_flight.get(link).copied(), Some(2));
    assert_eq!(s.live.library_stale.get(link).copied(), Some(1));

    // A synchronous `take_library` must never consume background staleness or be rejected as stale.
    assert!(s.take_library(link, Ok(LibraryReply::Library { version: 1, archive: v2.clone() })).is_ok());
    assert_eq!(s.live.library_stale.get(link).copied(), Some(1), "synchronous take_library leaves stale count untouched");
    assert_eq!(s.live.library_in_flight.get(link).copied(), Some(2), "synchronous take_library leaves in-flight count untouched");

    // The older background reply arrives via `library_answer` and is discarded.
    s.library_answer(link, Ok(LibraryReply::Library { version: 1, archive: v1.clone() }));
    assert_eq!(s.live.library_in_flight.get(link).copied(), Some(1));
    assert!(s.live.library_stale.is_empty());
    assert!(s.live.library_fetching.contains(link), "still waiting for the fresh background reply");

    // The fresher background reply lands and clears fetching.
    s.library_answer(link, Ok(LibraryReply::Library { version: 1, archive: v2.clone() }));
    assert!(s.live.library_in_flight.is_empty());
    assert!(!s.live.library_fetching.contains(link));
    match s.server_publication(link, false) {
        ServerPublication::Loaded(Some(lib)) => {
            assert!(lib.manifest.styles.iter().any(|st| st.name == "V2"));
        }
        other => panic!("expected fresh V2 library, got {other:?}"),
    }

    // (b) An older in-flight fetch reply arriving after `publish_to_server` invalidation and a
    // subsequent reopen is discarded cleanly while the reopened fetch resolves.
    assert!(matches!(s.server_publication(link, true), ServerPublication::Loading));
    // Simulate `publish_to_server` finishing while that background fetch is still in flight.
    s.invalidate_library_in_flight(link);
    s.live.library_fetching.remove(link);
    s.live.library_notices.retain(|(l, _)| l != link);
    assert_eq!(s.live.library_in_flight.get(link).copied(), Some(1));
    assert_eq!(s.live.library_stale.get(link).copied(), Some(1));

    // Reopening Libraries queues/dispatches a second fetch without double-counting the stale one.
    assert!(matches!(s.server_publication(link, true), ServerPublication::Loading));
    assert_eq!(s.live.library_in_flight.get(link).copied(), Some(2));
    assert_eq!(s.live.library_stale.get(link).copied(), Some(1));

    s.library_answer(link, Ok(LibraryReply::Library { version: 1, archive: v1 }));
    assert!(matches!(s.server_publication(link, false), ServerPublication::Loading), "stale reply before publish must be ignored");
    s.library_answer(link, Ok(LibraryReply::Library { version: 1, archive: v2.clone() }));
    match s.server_publication(link, false) {
        ServerPublication::Loaded(Some(lib)) => assert!(lib.manifest.styles.iter().any(|st| st.name == "V2")),
        other => panic!("expected fresh V2 library after reopen, got {other:?}"),
    }

    // Even after a successful usage inventory, the form needs its own answer. A failed
    // refresh must leave publishing disabled, and an empty reply must clear old defaults.
    for reply in [Err("offline".to_owned()), Ok(LibraryReply::Empty)] {
        assert!(matches!(s.server_publication(link, true), ServerPublication::Loading));
        s.take_library(link, Ok(LibraryReply::Library { version: 1, archive: v2.clone() })).unwrap();
        assert!(matches!(s.server_publication(link, false), ServerPublication::Loading));
        s.library_answer(link, reply.clone());
        match (reply, s.server_publication(link, false)) {
            (Err(_), ServerPublication::Failed(_)) | (Ok(LibraryReply::Empty), ServerPublication::Loaded(None)) => {}
            other => panic!("the form must use its own reply: {other:?}"),
        }
    }
}
