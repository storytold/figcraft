//! Workspace mode: a page served beside its own `figcraft-server` that says
//! `<meta name="figcraft-workspace" content="on">` keeps every file on that server. Each open
//! standalone document not already on a server (new, opened from the computer or
//! kept from a stopped page, in front or not) is published there once, as File ▸ Publish to
//! server… does, so it joins the team list and every edit is kept as it happens. Testable without a
//! browser (like [`crate::host_publish`]).

use std::collections::BTreeSet;

use figcraft_engine::{Session, live::Live};
use serde_json::{Value, json};

/// The page's server and the documents already decided on.
pub struct Workspace {
    server: String,
    /// Every document decided on: each is published at most once, so a failed or refused publish
    /// isn't retried and a file you leave isn't put back.
    seen: BTreeSet<u64>,
}

impl Workspace {
    pub fn new(server: String) -> Self {
        Workspace { server, seen: BTreeSet::new() }
    }

    /// A branch tab has a fresh UID each time it opens, but its parent already
    /// carries the branch. Publishing the tab would create a separate team file.
    pub fn next_publish(&mut self, session: &Session) -> Option<(u64, Value)> {
        let files = session.docs.iter().filter(|d| d.branch_of.is_none()).map(|d| d.uid);
        self.step(files, session.live.iter())
    }

    /// After a frame: the next open document (`docs`, their `DocState::uid`s) new to the workspace
    /// that no session syncs (`sessions`), and the `collab.publish` parameters for it. One a frame.
    fn step<'a>(&mut self, docs: impl IntoIterator<Item = u64>, sessions: impl IntoIterator<Item = &'a Live>) -> Option<(u64, Value)> {
        let synced: BTreeSet<u64> = sessions.into_iter().filter_map(|l| l.doc_uid).collect();
        let uid = docs.into_iter().find(|&uid| self.seen.insert(uid) && !synced.contains(&uid))?;
        Some((uid, json!({ "server": self.server })))
    }
}

#[cfg(test)]
mod tests {
    use figcraft_engine::{Session, live::Live};
    use serde_json::json;

    use super::Workspace;

    const SERVER: &str = "wss://team.example/";

    fn syncing(doc: u64) -> Live {
        let mut l = Live::default();
        l.doc_uid = Some(doc);
        l
    }

    fn published(uid: u64) -> Option<(u64, serde_json::Value)> {
        Some((uid, json!({"server": SERVER})))
    }

    #[test]
    fn opening_and_reopening_a_branch_never_publishes_a_copy() {
        let mut w = Workspace::new(SERVER.into());
        let mut s = Session::new();
        assert_eq!(w.next_publish(&s), published(s.docs[s.active].uid));

        let branch = s.execute("branch.create", &json!({"name": "Explore"})).unwrap();
        assert_eq!(w.next_publish(&s), None);
        s.execute("file.close", &json!({"index": branch["index"], "force": true})).unwrap();
        s.execute("branch.open", &json!({"id": branch["id"]})).unwrap();
        assert_eq!(w.next_publish(&s), None);

        s.execute("file.new", &json!({"name": "Explore"})).unwrap();
        assert_eq!(w.next_publish(&s), published(s.docs[s.active].uid));
    }

    #[test]
    fn a_new_document_is_published_once() {
        let mut w = Workspace::new(SERVER.into());
        assert_eq!(w.step([1], &[]), published(1));
        assert_eq!(w.step([1], &[]), None, "the publish is under way, or failed: not again");
        assert_eq!(w.step([], &[]), None, "the home screen");
        assert_eq!(w.step([1, 2], &[]), published(2), "the next new design");
        assert_eq!(w.step([2, 1], &[]), None, "back to the first");
    }

    #[test]
    fn every_recovered_document_is_published_not_only_the_one_in_front() {
        let mut w = Workspace::new(SERVER.into());
        let open = [5, 6, 7];
        let mut done: Vec<u64> = std::iter::from_fn(|| w.step(open, &[]).map(|(uid, _)| uid)).collect();
        done.sort();
        assert_eq!(done, open);
    }

    #[test]
    fn a_file_on_a_server_already_is_left_alone() {
        let mut w = Workspace::new(SERVER.into());
        let joined = syncing(3);
        assert_eq!(w.step([3], [&joined]), None, "opened from the team list");
        assert_eq!(w.step([3], &[]), None, "and after leaving its session it isn't published as a copy");
        assert_eq!(w.step([3, 4], [&joined]), published(4), "another session's file doesn't count");
    }
}
