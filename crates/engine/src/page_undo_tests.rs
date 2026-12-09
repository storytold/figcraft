//! Undo and redo of the page shown (#3421): they take back the newest step of that page, on its
//! own when steps of other pages came after it, and never move to another page;
//! `scope: "file"` keeps the file's history, which goes to the step's page.

use figcraft_doc::NodeId;
use serde_json::{Value, json};

use crate::Session;
use crate::collab_live_tests::Room;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn id_of(v: &Value) -> NodeId {
    NodeId(v["id"].as_u64().unwrap())
}

fn rect(s: &mut Session, x: f64) -> NodeId {
    id_of(&ex(s, "shape.rectangle", json!({"x": x, "y": 0, "width": 10, "height": 10})))
}

fn select(s: &mut Session, page: NodeId) {
    ex(s, "page.select", json!({"id": page}));
}

fn has(s: &Session, id: NodeId) -> bool {
    s.doc().unwrap().contains(id)
}

/// A file with pages One (shown) and Two and no undo steps, as when it is opened.
fn two_pages() -> (Session, NodeId, NodeId) {
    let mut s = Session::new();
    let one = s.page().unwrap();
    let two = id_of(&ex(&mut s, "page.add", json!({"name": "Two"})));
    select(&mut s, one);
    s.ds_mut().unwrap().history.undo.clear();
    (s, one, two)
}

/// The reported case: with nothing of its own left, undo stays on the page and leaves the other
/// page's edits alone, saying where the file's next step is.
#[test]
fn undo_stops_at_the_end_of_the_page_s_steps_without_moving() {
    let (mut s, one, two) = two_pages();
    let on_one = rect(&mut s, 0.0);
    select(&mut s, two);
    let on_two = rect(&mut s, 0.0);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert!(!has(&s, on_two), "the page's own step is taken back");
    let r = ex(&mut s, "edit.undo", json!({}));
    assert_eq!(r["undone"], false, "nothing more of this page");
    assert_eq!(id_of(&r["elsewhere"]), one, "the file's next step is on the other page");
    assert_eq!(r["elsewhere"]["after"], false);
    assert_eq!(s.page().unwrap(), two, "and the page shown stays");
    assert!(has(&s, on_one), "the other page's edit is kept");
}

/// A page's older step is taken back even when another page was edited after it, keeping that
/// edit; the file's history then goes on from there without bringing the step back.
#[test]
fn undo_reaches_a_page_s_older_steps_past_other_pages_edits() {
    let (mut s, one, two) = two_pages();
    let first = rect(&mut s, 0.0);
    let second = rect(&mut s, 50.0);
    select(&mut s, two);
    let on_two = rect(&mut s, 0.0);
    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert!(!has(&s, first) && !has(&s, second), "both of this page's steps are taken back, newest first");
    assert!(has(&s, on_two), "the later edit on the other page is kept");
    assert_eq!(s.page().unwrap(), one);

    // The file's history: its next step is the other page's, and undoing it leaves this page's
    // steps undone.
    assert_eq!(ex(&mut s, "edit.undo", json!({"scope": "file"}))["undone"], true);
    assert!(!has(&s, on_two) && !has(&s, first) && !has(&s, second));
    assert_eq!(s.page().unwrap(), two, "the file's history goes to the step's page");
    assert_eq!(ex(&mut s, "edit.redo", json!({"scope": "file"}))["redone"], true);
    assert!(has(&s, on_two) && !has(&s, first), "redone alone");

    // Redo of this page brings its steps back, oldest first, past the other page's.
    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], true);
    assert!(has(&s, first) && !has(&s, second) && has(&s, on_two));
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], true);
    assert!(has(&s, first) && has(&s, second) && has(&s, on_two));
    assert_eq!(s.page().unwrap(), one);
}

/// Redo of a page past the other page's redo steps, and the file's redo after it keeps both.
#[test]
fn redo_brings_back_a_page_s_step_past_other_pages_steps() {
    let (mut s, one, two) = two_pages();
    let on_one = rect(&mut s, 0.0);
    select(&mut s, two);
    let on_two = rect(&mut s, 0.0);
    ex(&mut s, "edit.undo", json!({}));
    select(&mut s, one);
    ex(&mut s, "edit.undo", json!({}));
    assert!(!has(&s, on_one) && !has(&s, on_two));
    select(&mut s, two);
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], true);
    assert!(has(&s, on_two) && !has(&s, on_one), "only this page's step comes back");
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], false);
    assert_eq!(id_of(&ex(&mut s, "edit.redo", json!({}))["elsewhere"]), one);
    assert_eq!(ex(&mut s, "edit.redo", json!({"scope": "file"}))["redone"], true);
    assert!(has(&s, on_two) && has(&s, on_one), "the file's redo keeps the page's redone step");
}

/// A step belongs to the page it changed, not to the one shown: renaming another page from the
/// pages list is undone on that page. Deleting a page leaves no page to go to: that step
/// belongs to every page.
#[test]
fn a_step_belongs_to_the_page_it_changed() {
    let (mut s, one, two) = two_pages();
    let on_one = rect(&mut s, 0.0);
    ex(&mut s, "page.rename", json!({"id": two, "name": "Renamed"}));
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert!(!has(&s, on_one), "undo on this page takes its own step");
    assert_eq!(s.doc().unwrap().node(two).unwrap().name, "Renamed", "not the other page's rename");
    select(&mut s, two);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert_eq!(s.doc().unwrap().node(two).unwrap().name, "Two", "the rename is undone on its page");

    select(&mut s, one);
    ex(&mut s, "page.delete", json!({"id": two}));
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true, "a deleted page comes back from the page shown");
    assert!(s.doc().unwrap().pages.contains(&two));
    assert_eq!(s.page().unwrap(), one);
}

/// A page's step that a later step on another page changed again waits for that one: undo says
/// so and changes nothing.
#[test]
fn a_step_changed_again_on_another_page_waits_for_it() {
    let (mut s, one, two) = two_pages();
    let r = rect(&mut s, 0.0);
    ex(&mut s, "object.moveToPage", json!({"ids": [r], "page": two}));
    select(&mut s, two);
    ex(&mut s, "transform.move", json!({"ids": [r], "dx": 30, "dy": 0}));
    select(&mut s, one);
    let doc = s.doc().unwrap().clone();
    let r = ex(&mut s, "edit.undo", json!({}));
    assert_eq!(r["undone"], false);
    assert_eq!((id_of(&r["elsewhere"]), r["elsewhere"]["after"].clone()), (two, json!(true)), "the later step on Two goes first");
    assert!(*s.doc().unwrap() == doc, "nothing changed");
    select(&mut s, two);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true, "then it can go");
}

/// Adding a page is that page's step: undone there, the page goes and the one it was added from
/// shows.
#[test]
fn an_added_page_is_undone_from_it() {
    let mut s = Session::new();
    let one = s.page().unwrap();
    let two = id_of(&ex(&mut s, "page.add", json!({"name": "Two"})));
    assert_eq!(s.page().unwrap(), two);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert!(!s.doc().unwrap().pages.contains(&two), "the added page is gone");
    assert_eq!(s.page().unwrap(), one);
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], true, "and redone from there");
    assert!(s.doc().unwrap().pages.contains(&two));
}

/// Undo and redo never leave a divider open: redoing a page's rename into a divider while it is
/// shown shows another page.
#[test]
fn a_page_that_becomes_a_divider_is_not_left_open() {
    let (mut s, one, two) = two_pages();
    ex(&mut s, "page.rename", json!({"id": one, "name": "-"}));
    assert_eq!(s.page().unwrap(), two, "a divider isn't open");
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], true);
    let page = s.page().unwrap();
    assert!(s.doc().unwrap().is_divider(one));
    assert!(!s.doc().unwrap().is_divider(page) && s.doc().unwrap().pages.contains(&page), "{page} opens");
}

/// The file's history, as before: undo takes the last step wherever it was made and goes there.
#[test]
fn the_file_scope_undoes_across_pages_and_goes_to_the_step_s_page() {
    let (mut s, one, two) = two_pages();
    let on_one = rect(&mut s, 0.0);
    select(&mut s, two);
    rect(&mut s, 0.0);
    ex(&mut s, "edit.undo", json!({"scope": "file"}));
    assert_eq!(ex(&mut s, "edit.undo", json!({"scope": "file"}))["undone"], true);
    assert!(!has(&s, on_one));
    assert_eq!(s.page().unwrap(), one);
    assert!(s.execute("edit.undo", &json!({"scope": "everything"})).is_err(), "an unknown scope is refused");
}

/// In a live session undo of the page shown takes back your own step on it, past your later
/// edit on another page, which stays (for everyone).
#[test]
fn live_undo_takes_back_the_page_s_step_and_keeps_other_pages() {
    let (mut s, one, two) = two_pages();
    let a = rect(&mut s, 0.0);
    select(&mut s, two);
    let b = rect(&mut s, 0.0);
    let mut room = Room::new(s.doc().unwrap().clone(), 1, 3);
    let p = room.s(0);
    select(p, one);
    ex(p, "node.set", json!({"id": a, "props": {"name": "A edited"}}));
    select(p, two);
    ex(p, "node.set", json!({"id": b, "props": {"name": "B edited"}}));
    room.settle();
    let p = room.s(0);
    let r = ex(p, "edit.undo", json!({}));
    assert_eq!(r["undone"], true, "Two's own step");
    select(p, one);
    assert_eq!(ex(p, "edit.redo", json!({}))["redone"], false, "Two's redo waits on Two");
    assert_eq!(ex(p, "edit.undo", json!({}))["undone"], true);
    room.settle();
    room.check();
    let doc = room.server.document();
    assert_eq!((doc.node(a).unwrap().name.as_str(), doc.node(b).unwrap().name.as_str()), ("Rectangle", "Rectangle"));
    let p = room.s(0);
    assert_eq!(p.page().unwrap(), one, "the page stays");
    select(p, two);
    assert_eq!(ex(p, "edit.redo", json!({}))["redone"], true);
    room.settle();
    room.check();
    let doc = room.server.document();
    assert_eq!((doc.node(a).unwrap().name.as_str(), doc.node(b).unwrap().name.as_str()), ("Rectangle", "B edited"), "only Two's step is redone");
    let r = ex(room.s(0), "edit.redo", json!({}));
    assert_eq!((r["redone"].clone(), id_of(&r["elsewhere"])), (json!(false), one), "nothing more of Two: One's step waits there");
}
