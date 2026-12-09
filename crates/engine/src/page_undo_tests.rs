//! Undo and redo of the page shown (#3421): they take back only steps made on that page and never
//! move to another; `scope: "file"` keeps the file-wide history that goes to the step's page.

use figcraft_doc::NodeId;
use serde_json::{Value, json};

use crate::Session;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn id_of(v: &Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

fn rect(s: &mut Session) -> NodeId {
    id_of(&ex(s, "shape.rectangle", json!({"x": 0, "y": 0, "width": 10, "height": 10})))
}

/// A file with pages One and Two, one rectangle drawn on One, then one on Two (shown).
fn two_pages() -> (Session, NodeId, NodeId, NodeId, NodeId) {
    let mut s = Session::new();
    let one = s.page().unwrap();
    let two = id_of(&ex(&mut s, "page.add", json!({"name": "Two"})));
    ex(&mut s, "page.select", json!({"id": one}));
    let on_one = rect(&mut s);
    ex(&mut s, "page.select", json!({"id": two}));
    let on_two = rect(&mut s);
    (s, one, two, on_one, on_two)
}

/// Undo on a page whose own steps are all taken back stays there and leaves the other page's
/// edits alone, saying where the file's next step was made; on that page, undo takes it back.
#[test]
fn undo_stops_at_the_end_of_the_page_s_steps_without_moving() {
    let (mut s, one, two, on_one, on_two) = two_pages();
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert!(!s.doc().unwrap().contains(on_two), "the step made on this page is taken back");
    assert_eq!(s.page().unwrap(), two);

    let r = ex(&mut s, "edit.undo", json!({}));
    assert_eq!(r["undone"], false, "nothing more was made on this page");
    assert_eq!(id_of(&r["elsewhere"]), one, "the file's next step is on the other page");
    assert_eq!(s.page().unwrap(), two, "and the page shown stays");
    assert!(s.doc().unwrap().contains(on_one), "the other page's edit is kept");

    ex(&mut s, "page.select", json!({"id": one}));
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true, "on its own page the step is taken back");
    assert!(!s.doc().unwrap().contains(on_one));
    assert_eq!(s.page().unwrap(), one);
}

/// Redo works the same way: a step taken back on another page is redone only there.
#[test]
fn redo_takes_back_only_steps_made_on_the_page_shown() {
    let (mut s, one, two, _, on_two) = two_pages();
    ex(&mut s, "edit.undo", json!({}));
    ex(&mut s, "page.select", json!({"id": one}));
    let r = ex(&mut s, "edit.redo", json!({}));
    assert_eq!(r["redone"], false);
    assert_eq!(id_of(&r["elsewhere"]), two);
    assert!(!s.doc().unwrap().contains(on_two), "not redone from the other page");
    assert_eq!(s.page().unwrap(), one);
    ex(&mut s, "page.select", json!({"id": two}));
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], true);
    assert!(s.doc().unwrap().contains(on_two));
}

/// A step that moved to another page belongs to both: adding a page is undone from the new page,
/// and the page it took away leaves the one the step began on shown.
#[test]
fn a_step_that_moved_pages_is_undone_from_either() {
    let mut s = Session::new();
    let one = s.page().unwrap();
    let two = id_of(&ex(&mut s, "page.add", json!({"name": "Two"})));
    assert_eq!(s.page().unwrap(), two);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert!(!s.doc().unwrap().pages.contains(&two), "the added page is gone");
    assert_eq!(s.page().unwrap(), one, "so the page it was added from is shown");
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], true, "and redone from there");
    assert!(s.doc().unwrap().pages.contains(&two));
}

/// The file's history, as before: undo takes the last step wherever it was made and goes there.
#[test]
fn the_file_scope_undoes_across_pages_and_goes_to_the_step_s_page() {
    let (mut s, one, _, on_one, _) = two_pages();
    ex(&mut s, "edit.undo", json!({"scope": "file"}));
    assert_eq!(ex(&mut s, "edit.undo", json!({"scope": "file"}))["undone"], true);
    assert!(!s.doc().unwrap().contains(on_one));
    assert_eq!(s.page().unwrap(), one);
    assert!(s.execute("edit.undo", &json!({"scope": "everything"})).is_err(), "an unknown scope is refused");
}
