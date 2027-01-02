//! A text layer edited on both sides of a branch, through commands: edits of different parts of
//! the text merge, edits of the same characters are one conflict resolved for a side.

use figcraft_doc::NodeId;
use serde_json::{Value, json};

use crate::Session;
use crate::collab_tests::base;

fn ok(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

/// A text layer holding "Hello brave world" in the base file and a branch of it made and shown:
/// (session, branch id, the text layer).
fn branched() -> (Session, String, NodeId) {
    let mut s = Session::with_document(base());
    let t = NodeId(ok(&mut s, "text.create", json!({"text": "Hello brave world", "x": 0, "y": 0}))["id"].as_u64().unwrap());
    let b = ok(&mut s, "branch.create", json!({"name": "Copy edit"}));
    (s, b["id"].as_str().unwrap().to_string(), t)
}

fn characters(s: &Session, t: NodeId) -> String {
    s.doc().unwrap().node(t).unwrap().kind.text().unwrap().characters.clone()
}

/// Set the text on the branch (tab 1) to `branch` and on main to `main`, ending on main.
fn edit_both(s: &mut Session, t: NodeId, branch: &str, main: &str) {
    ok(s, "text.set", json!({"id": t, "characters": branch}));
    ok(s, "doc.switch", json!({"index": 0}));
    ok(s, "text.set", json!({"id": t, "characters": main}));
}

#[test]
fn text_edited_in_different_places_on_both_sides_merges() {
    let (mut s, id, t) = branched();
    edit_both(&mut s, t, "Hi brave world", "Hello brave world!");
    let review = ok(&mut s, "branch.review", json!({"id": id}));
    assert_eq!(review["conflicts"], json!([]), "{review}");
    ok(&mut s, "branch.merge", json!({"id": id}));
    assert_eq!(characters(&s, t), "Hi brave world!");
    // One undo step takes the merge back to main's text.
    ok(&mut s, "edit.undo", json!({}));
    assert_eq!(characters(&s, t), "Hello brave world!");
}

#[test]
fn text_edited_in_the_same_place_is_one_conflict() {
    for (pick, want) in [("branch", "Hello bold world"), ("main", "Hello calm world")] {
        let (mut s, id, t) = branched();
        edit_both(&mut s, t, "Hello bold world", "Hello calm world");
        let review = ok(&mut s, "branch.review", json!({"id": id}));
        let conflicts = review["conflicts"].as_array().unwrap();
        assert_eq!(conflicts.len(), 1, "{review}");
        let key = conflicts[0]["key"].as_str().unwrap().to_string();
        assert!(s.execute("branch.merge", &json!({"id": id})).is_err(), "nothing merges until it is resolved");
        ok(&mut s, "branch.merge", json!({"id": id, "resolutions": {&key: pick}}));
        assert_eq!(characters(&s, t), want, "{pick} wins");
    }
}
