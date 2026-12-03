//! Workspace mode: a page served beside its own `figcraft-server` that says
//! `<meta name="figcraft-workspace" content="on">` keeps every file on that server. Each document
//! that comes to the front without being on a server already (a new design, a file opened from the
//! computer, one kept from a stopped page) is published there once, as File ▸ Publish to server…
//! does, so it joins the team list and every edit is kept as it happens. Testable without a
//! browser (like [`crate::host_publish`]).

use std::collections::BTreeSet;

use figcraft_engine::live::Live;
use serde_json::{Value, json};

/// The page's server and the documents already decided on.
pub struct Workspace {
    server: String,
    /// Every document seen in front: each is published at most once, so a failed or refused
    /// publish isn't retried and a file you leave isn't put back.
    seen: BTreeSet<u64>,
}

impl Workspace {
    pub fn new(server: String) -> Self {
        Workspace { server, seen: BTreeSet::new() }
    }

    /// After a frame: the `collab.publish` parameters for the document in front (`front`, its
    /// `DocState::uid`), when it is new to the workspace and no session syncs it (`sessions`).
    pub fn step<'a>(&mut self, front: Option<u64>, sessions: impl IntoIterator<Item = &'a Live>) -> Option<Value> {
        let uid = front?;
        if !self.seen.insert(uid) {
            return None;
        }
        let on_server = sessions.into_iter().any(|l| l.doc_uid == Some(uid));
        (!on_server).then(|| json!({ "server": self.server }))
    }
}

#[cfg(test)]
mod tests {
    use figcraft_engine::live::Live;
    use serde_json::json;

    use super::Workspace;

    const SERVER: &str = "wss://team.example/";

    fn syncing(doc: u64) -> Live {
        let mut l = Live::default();
        l.doc_uid = Some(doc);
        l
    }

    #[test]
    fn a_new_document_is_published_once() {
        let mut w = Workspace::new(SERVER.into());
        assert_eq!(w.step(Some(1), &[]), Some(json!({"server": SERVER})));
        assert_eq!(w.step(Some(1), &[]), None, "the publish is under way, or failed: not again");
        assert_eq!(w.step(None, &[]), None, "the home screen");
        assert!(w.step(Some(2), &[]).is_some(), "the next new design");
        assert_eq!(w.step(Some(1), &[]), None, "back to the first");
    }

    #[test]
    fn a_file_on_a_server_already_is_left_alone() {
        let mut w = Workspace::new(SERVER.into());
        let joined = syncing(3);
        assert_eq!(w.step(Some(3), [&joined]), None, "opened from the team list");
        assert_eq!(w.step(Some(3), &[]), None, "and after leaving its session it isn't published as a copy");
        assert!(w.step(Some(4), [&joined]).is_some(), "another session's file doesn't count");
    }
}
