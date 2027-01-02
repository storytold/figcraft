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
/// pages list is undone on that page. A deleted page has no page left: the step belongs to the
/// page it was deleted from, where Undo brings it back, and not to any other.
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

    let three = id_of(&ex(&mut s, "page.add", json!({"name": "Three"})));
    select(&mut s, one);
    ex(&mut s, "page.delete", json!({"id": two}));
    select(&mut s, three);
    let r = ex(&mut s, "edit.undo", json!({}));
    assert_eq!((r["undone"].clone(), id_of(&r["elsewhere"])), (json!(false), one), "not from an unrelated page");
    assert!(!s.doc().unwrap().pages.contains(&two));
    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true, "the deleted page comes back from the page it was deleted from");
    assert!(s.doc().unwrap().pages.contains(&two));
    assert_eq!(s.page().unwrap(), one);
}

fn timeline_of(s: &Session, page: NodeId) -> Option<u32> {
    s.doc().unwrap().timelines.get(&page).map(|t| t.duration_ms)
}

/// A page's motion timeline is that page's setting, not the file's: changed from another page,
/// it is undone on its own page and nowhere else.
#[test]
fn a_page_s_timeline_is_undone_only_on_that_page() {
    let (mut s, one, two) = two_pages();
    select(&mut s, two);
    ex(&mut s, "motion.timeline", json!({"page": one, "duration": 3000}));
    let set = timeline_of(&s, one);
    let r = ex(&mut s, "edit.undo", json!({}));
    assert_eq!((r["undone"].clone(), id_of(&r["elsewhere"])), (json!(false), one), "not from another page");
    assert_eq!(timeline_of(&s, one), set, "the timeline is kept");
    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert_ne!(timeline_of(&s, one), set, "undone on its page");
}

/// A small PNG, `seed` making it distinct, as `image.place` takes it.
fn png(seed: u8) -> String {
    use base64::Engine;
    let img = image::RgbImage::from_fn(4, 4, |x, y| image::Rgb([x as u8 * 60, y as u8 * 60, seed]));
    let mut out = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    base64::engine::general_purpose::STANDARD.encode(out)
}

fn place(s: &mut Session, data: &str) -> NodeId {
    id_of(&ex(s, "image.place", json!({"data": data, "x": 0, "y": 0})))
}

/// The images a document's layers use are all in its image store.
fn images_whole(s: &Session) -> bool {
    let doc = s.doc().unwrap();
    figcraft_doc::used_images(doc).iter().all(|k| doc.images.contains_key(k))
}

/// Placing an image adds it to the file's store as well as a layer to the page: it is still
/// that page's step, not undone from another page.
#[test]
fn a_placed_image_is_undone_only_on_its_page() {
    let (mut s, one, two) = two_pages();
    let img = place(&mut s, &png(1));
    select(&mut s, two);
    let r = ex(&mut s, "edit.undo", json!({}));
    assert_eq!((r["undone"].clone(), id_of(&r["elsewhere"])), (json!(false), one));
    assert!(has(&s, img) && images_whole(&s), "the image stays");
    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert!(!has(&s, img));
}

/// The same image placed on two pages: undoing the first placement out of turn keeps the image
/// the other page's layer still shows, through redo and the file's history too.
#[test]
fn an_image_another_page_still_uses_stays_in_the_file() {
    let (mut s, one, two) = two_pages();
    let data = png(2);
    let first = place(&mut s, &data);
    select(&mut s, two);
    let second = place(&mut s, &data);
    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert!(!has(&s, first) && has(&s, second));
    assert!(images_whole(&s), "Two's layer keeps its image");
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], true);
    assert!(has(&s, first) && has(&s, second) && images_whole(&s));
    ex(&mut s, "edit.undo", json!({}));
    for _ in 0..3 {
        ex(&mut s, "edit.undo", json!({"scope": "file"}));
        assert!(images_whole(&s));
        ex(&mut s, "edit.redo", json!({"scope": "file"}));
        assert!(images_whole(&s));
    }
}

/// The same image on two pages, both placements undone: redoing the second one first brings its
/// image back with it, though placing it again didn't add the image to the file at the time.
#[test]
fn a_layer_redone_out_of_turn_brings_its_image_back() {
    let (mut s, one, two) = two_pages();
    let data = png(3);
    let first = place(&mut s, &data);
    select(&mut s, two);
    let second = place(&mut s, &data);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert!(!has(&s, first) && !has(&s, second) && s.doc().unwrap().images.is_empty());
    select(&mut s, two);
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], true);
    assert!(has(&s, second) && !has(&s, first));
    assert!(images_whole(&s), "Two's layer has its image");
    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], true);
    assert!(has(&s, first) && has(&s, second) && images_whole(&s));
}

/// Deleting the empty page the file opens on moves the opening page, a change of the file too;
/// it is still a page deletion, undone from the page it was deleted from and not from another.
#[test]
fn deleting_the_opening_page_is_undone_only_where_it_was_deleted() {
    let (mut s, one, two) = two_pages();
    let three = id_of(&ex(&mut s, "page.add", json!({"name": "Three"})));
    assert_eq!(s.doc().unwrap().current_page, Some(one), "One opens the file");
    select(&mut s, two);
    ex(&mut s, "page.delete", json!({"id": one}));
    assert_ne!(s.doc().unwrap().current_page, Some(one));
    select(&mut s, three);
    let r = ex(&mut s, "edit.undo", json!({}));
    assert_eq!((r["undone"].clone(), id_of(&r["elsewhere"])), (json!(false), two), "not from an unrelated page");
    assert!(!s.doc().unwrap().pages.contains(&one));
    select(&mut s, two);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert!(s.doc().unwrap().pages.contains(&one));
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

/// In a live session, back on a page straight after editing another, undo takes back the older
/// step of the page shown while the newer edit on the other page stays applied, on the server
/// and for everyone in the session.
#[test]
fn live_undo_reaches_an_older_step_while_a_newer_one_elsewhere_stays() {
    let (mut s, one, two) = two_pages();
    let a = rect(&mut s, 0.0);
    select(&mut s, two);
    let b = rect(&mut s, 0.0);
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 5);
    let p = room.s(0);
    select(p, one);
    ex(p, "node.set", json!({"id": a, "props": {"name": "A edited"}}));
    select(p, two);
    ex(p, "node.set", json!({"id": b, "props": {"name": "B edited"}}));
    select(p, one);
    room.settle();
    assert_eq!(ex(room.s(0), "edit.undo", json!({}))["undone"], true, "One's older step");
    room.settle();
    room.check();
    let names = |d: &figcraft_doc::Document| (d.node(a).unwrap().name.clone(), d.node(b).unwrap().name.clone());
    let want = ("Rectangle".to_string(), "B edited".to_string());
    assert_eq!(names(room.server.document()), want, "the newer edit on Two stays on the server");
    assert_eq!(names(room.s(1).doc().unwrap()), want, "and for the other person");
    assert_eq!(room.s(0).page().unwrap(), one, "the page stays");
}

/// In a live session too, redoing a rename that makes the page shown a divider leaves it for a
/// page that opens.
#[test]
fn live_redo_never_leaves_a_divider_open() {
    let (mut s, one, two) = two_pages();
    select(&mut s, two);
    rect(&mut s, 0.0);
    select(&mut s, one);
    let mut room = Room::new(s.doc().unwrap().clone(), 1, 7);
    let p = room.s(0);
    select(p, one);
    ex(p, "page.rename", json!({"id": one, "name": "-"}));
    assert_eq!(p.page().unwrap(), two, "a divider isn't open");
    room.settle();
    assert_eq!(ex(room.s(0), "edit.undo", json!({}))["undone"], true);
    room.settle();
    let p = room.s(0);
    select(p, one);
    assert_eq!(ex(p, "edit.redo", json!({}))["redone"], true);
    room.settle();
    let p = room.s(0);
    let (doc, page) = (p.doc().unwrap().clone(), p.page().unwrap());
    assert!(doc.is_divider(one));
    assert!(doc.pages.contains(&page) && !doc.is_divider(page), "{page} opens");
}

/// In a live session too, deleting a page belongs to the page it was deleted from: undo on a
/// third page leaves it deleted, undo on that page brings it back for everyone.
#[test]
fn live_page_deletion_is_undone_only_where_it_was_deleted() {
    let (mut s, one, two) = two_pages();
    select(&mut s, two);
    rect(&mut s, 0.0);
    let three = id_of(&ex(&mut s, "page.add", json!({"name": "Three"})));
    select(&mut s, one);
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 9);
    let p = room.s(0);
    select(p, one);
    ex(p, "page.delete", json!({"id": two}));
    select(p, three);
    room.settle();
    let r = ex(room.s(0), "edit.undo", json!({}));
    assert_eq!((r["undone"].clone(), id_of(&r["elsewhere"])), (json!(false), one), "not from an unrelated page");
    room.settle();
    assert!(!room.server.document().pages.contains(&two));
    let p = room.s(0);
    select(p, one);
    assert_eq!(ex(p, "edit.undo", json!({}))["undone"], true);
    room.settle();
    room.check();
    assert!(room.server.document().pages.contains(&two), "back for everyone");
}

/// Deleting the page shown leaves neither the page it changed nor the one it was made on: the
/// step belongs to the page shown right after it, and other pages leave it alone. Deletes `two`
/// while it shows and returns the page shown after it and the unrelated one.
fn delete_the_page_shown(s: &mut Session, one: NodeId, two: NodeId, three: NodeId) -> (NodeId, NodeId) {
    select(s, two);
    ex(s, "page.delete", json!({"id": two}));
    let landed = s.page().unwrap();
    assert!(landed == one || landed == three, "a neighbour shows");
    (landed, if landed == one { three } else { one })
}

#[test]
fn deleting_the_page_shown_is_undone_only_on_the_page_shown_after_it() {
    let (mut s, one, two) = two_pages();
    let three = id_of(&ex(&mut s, "page.add", json!({"name": "Three"})));
    select(&mut s, two);
    rect(&mut s, 0.0);
    s.ds_mut().unwrap().history.undo.clear();
    let (landed, other) = delete_the_page_shown(&mut s, one, two, three);
    select(&mut s, other);
    let r = ex(&mut s, "edit.undo", json!({}));
    assert_eq!((r["undone"].clone(), id_of(&r["elsewhere"])), (json!(false), landed), "not from an unrelated page");
    assert!(!s.doc().unwrap().pages.contains(&two));
    select(&mut s, landed);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert!(s.doc().unwrap().pages.contains(&two));
}

/// The same in a live session: undo on an unrelated page leaves the deleted page deleted for
/// everyone; undo on the page shown after the deletion brings it back.
#[test]
fn live_deleting_the_page_shown_is_undone_only_on_the_page_shown_after_it() {
    let (mut s, one, two) = two_pages();
    select(&mut s, two);
    rect(&mut s, 0.0);
    let three = id_of(&ex(&mut s, "page.add", json!({"name": "Three"})));
    select(&mut s, one);
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 11);
    let (landed, other) = delete_the_page_shown(room.s(0), one, two, three);
    room.settle();
    let p = room.s(0);
    select(p, other);
    let r = ex(p, "edit.undo", json!({}));
    assert_eq!((r["undone"].clone(), id_of(&r["elsewhere"])), (json!(false), landed), "not from an unrelated page");
    room.settle();
    assert!(!room.server.document().pages.contains(&two));
    let p = room.s(0);
    select(p, landed);
    assert_eq!(ex(p, "edit.undo", json!({}))["undone"], true);
    room.settle();
    room.check();
    assert!(room.server.document().pages.contains(&two), "back for everyone");
}

/// In a live session, moving a layer to another page belongs to the page it left too, as in a
/// file of your own: undo there puts it back for everyone.
#[test]
fn live_a_layer_moved_to_another_page_is_undone_from_the_page_it_left() {
    let (mut s, one, two) = two_pages();
    let a = rect(&mut s, 0.0);
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 13);
    let p = room.s(0);
    select(p, one);
    ex(p, "object.moveToPage", json!({"ids": [a], "page": two}));
    room.settle();
    let p = room.s(0);
    select(p, one);
    assert_eq!(ex(p, "edit.undo", json!({}))["undone"], true, "from the page it left");
    room.settle();
    room.check();
    assert_eq!(room.server.document().page_of(a), Some(one), "back for everyone");
}

/// In a live session, a layer moved out of a frame that was deleted next goes back only once the
/// frame is back: undo on the page it went to waits for the deletion's undo on the page it left,
/// then puts it back in the frame for everyone.
#[test]
fn live_a_move_out_of_a_deleted_frame_waits_for_the_frame() {
    let (mut s, one, two) = two_pages();
    let a = rect(&mut s, 0.0);
    ex(&mut s, "object.frameSelection", json!({"ids": [a]}));
    let frame = s.doc().unwrap().node(a).unwrap().parent.unwrap();
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 17);
    let p = room.s(0);
    select(p, one);
    ex(p, "object.moveToPage", json!({"ids": [a], "page": two}));
    ex(p, "edit.delete", json!({"ids": [frame]}));
    room.settle();
    let p = room.s(0);
    select(p, two);
    let r = ex(p, "edit.undo", json!({}));
    assert_eq!(
        (r["undone"].clone(), id_of(&r["elsewhere"]), r["elsewhere"]["after"].clone()),
        (json!(false), one, json!(true)),
        "the deletion first"
    );
    room.settle();
    assert_eq!(room.server.document().page_of(a), Some(two), "the move is kept");
    let p = room.s(0);
    select(p, one);
    assert_eq!(ex(p, "edit.undo", json!({}))["undone"], true, "the frame comes back");
    room.settle();
    let p = room.s(0);
    select(p, two);
    assert_eq!(ex(p, "edit.undo", json!({}))["undone"], true, "then the move");
    room.settle();
    room.check();
    assert_eq!(room.server.document().node(a).unwrap().parent, Some(frame), "back in its frame for everyone");
}

/// Makes a main component on `one` and, on `two`, an instance of it: the instance's step uses
/// the component's, so undo on `one` waits for the instance's undo on `two`. Returns the
/// component and the instance.
fn component_used_on_another_page(s: &mut Session, one: NodeId, two: NodeId) -> (NodeId, NodeId) {
    select(s, one);
    let r = rect(s, 0.0);
    let main = id_of(&ex(s, "component.create", json!({"ids": [r]})));
    select(s, two);
    let inst = id_of(&ex(s, "instance.create", json!({"component": main, "x": 0, "y": 0})));
    select(s, one);
    (main, inst)
}

/// What undo on `page` answers when a later step on `after` has to go first.
fn waits_for(s: &mut Session, after: NodeId) {
    let r = ex(s, "edit.undo", json!({}));
    assert_eq!((r["undone"].clone(), id_of(&r["elsewhere"]), r["elsewhere"]["after"].clone()), (json!(false), after, json!(true)));
}

#[test]
fn a_component_used_on_another_page_waits_for_its_instance() {
    let (mut s, one, two) = two_pages();
    let (main, inst) = component_used_on_another_page(&mut s, one, two);
    waits_for(&mut s, two);
    assert!(has(&s, main) && has(&s, inst), "the instance keeps its main");
    select(&mut s, two);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true, "then the component");
    assert!(!has(&s, main));
}

#[test]
fn live_a_component_used_on_another_page_waits_for_its_instance() {
    let (s, one, two) = two_pages();
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 19);
    let (main, inst) = component_used_on_another_page(room.s(0), one, two);
    room.settle();
    waits_for(room.s(0), two);
    room.settle();
    room.check();
    let doc = room.server.document();
    assert!(doc.contains(main) && doc.contains(inst), "the instance keeps its main for everyone");
}

/// In a live session, a shared style goes back only after the later steps, as in a file of your
/// own: a layer on another page that uses it keeps it.
#[test]
fn live_a_style_used_on_another_page_waits_for_that_page() {
    let (mut s, one, two) = two_pages();
    let on_one = rect(&mut s, 0.0);
    select(&mut s, two);
    let on_two = rect(&mut s, 0.0);
    select(&mut s, one);
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 21);
    let p = room.s(0);
    select(p, one);
    ex(p, "style.create", json!({"type": "paint", "name": "Brand", "from": on_one}));
    select(p, two);
    ex(p, "style.apply", json!({"ids": [on_two], "style": "Brand"}));
    select(p, one);
    room.settle();
    waits_for(room.s(0), two);
    room.settle();
    room.check();
    assert!(room.server.document().styles.iter().any(|st| st.name == "Brand"), "the style stays for everyone");
}

/// Makes a style from a layer on `one`, applies it to a layer on `two` and undoes both (the
/// file's history), leaving `two` shown.
fn style_used_on_another_page_undone(s: &mut Session, one: NodeId, two: NodeId, on_one: NodeId, on_two: NodeId) {
    select(s, one);
    ex(s, "style.create", json!({"type": "paint", "name": "Brand", "from": on_one}));
    select(s, two);
    ex(s, "style.apply", json!({"ids": [on_two], "style": "Brand"}));
    ex(s, "edit.undo", json!({"scope": "file"}));
    ex(s, "edit.undo", json!({"scope": "file"}));
    select(s, two);
}

/// What redo on the page shown answers when an earlier step on `after` has to come back first.
fn redo_waits_for(s: &mut Session, after: NodeId) {
    let r = ex(s, "edit.redo", json!({}));
    assert_eq!((r["redone"].clone(), id_of(&r["elsewhere"]), r["elsewhere"]["after"].clone()), (json!(false), after, json!(true)));
}

/// Redo of a layer that uses a style waits for the style's redo, so the layer never comes back
/// using a style that isn't there.
#[test]
fn a_style_s_use_on_another_page_is_redone_after_the_style() {
    let (mut s, one, two) = two_pages();
    let on_one = rect(&mut s, 0.0);
    select(&mut s, two);
    let on_two = rect(&mut s, 0.0);
    s.ds_mut().unwrap().history.undo.clear();
    style_used_on_another_page_undone(&mut s, one, two, on_one, on_two);
    redo_waits_for(&mut s, one);
    assert!(s.doc().unwrap().styles.iter().all(|st| st.name != "Brand"), "nothing came back");
    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], true, "the style first");
    select(&mut s, two);
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], true, "then its use");
}

/// The same in a live session.
#[test]
fn live_a_style_s_use_on_another_page_is_redone_after_the_style() {
    let (mut s, one, two) = two_pages();
    let on_one = rect(&mut s, 0.0);
    select(&mut s, two);
    let on_two = rect(&mut s, 0.0);
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 23);
    style_used_on_another_page_undone(room.s(0), one, two, on_one, on_two);
    room.settle();
    redo_waits_for(room.s(0), one);
    room.settle();
    room.check();
    assert!(room.server.document().styles.iter().all(|st| st.name != "Brand"), "nothing came back for anyone");
}

/// In a live session too, a page's timeline is undone on that page only.
#[test]
fn live_a_page_s_timeline_is_undone_only_on_that_page() {
    let (s, one, two) = two_pages();
    let mut room = Room::new(s.doc().unwrap().clone(), 2, 15);
    let p = room.s(0);
    select(p, two);
    ex(p, "motion.timeline", json!({"page": one, "duration": 3000}));
    room.settle();
    let set = room.server.document().timelines.get(&one).copied();
    let r = ex(room.s(0), "edit.undo", json!({}));
    assert_eq!((r["undone"].clone(), id_of(&r["elsewhere"])), (json!(false), one), "not from another page");
    room.settle();
    assert_eq!(room.server.document().timelines.get(&one).copied(), set, "the timeline is kept");
    let p = room.s(0);
    select(p, one);
    assert_eq!(ex(p, "edit.undo", json!({}))["undone"], true);
    room.settle();
    room.check();
    assert_ne!(room.server.document().timelines.get(&one).copied(), set, "undone on its page, for everyone");
}

fn md_link_style(s: &Session, d: NodeId, url: &str) -> figcraft_doc::TextStyle {
    let doc = s.doc().unwrap();
    doc.node(d)
        .unwrap()
        .children
        .iter()
        .filter_map(|c| doc.node(*c).and_then(|n| n.kind.text()))
        .find_map(|td| td.runs.iter().find(|r| r.style.link.as_deref() == Some(url)).map(|r| r.style.clone()))
        .unwrap()
}

/// Out-of-order page-scoped undo and redo combine nodes from different snapshots: when a layer on
/// one page disappears or returns, a Markdown document on another page that links to it refreshes
/// its link look (and later snapshots rewritten in the stack do too).
#[test]
fn page_scoped_undo_and_redo_refresh_cross_page_markdown_links() {
    use figcraft_color::Paint;
    use figcraft_doc::{MD_BROKEN, MD_LINK, TextDecoration};

    // 1. Direct out-of-order undo (target disappears) and redo (target returns), plus a later
    //    step on page Two so rewritten stack snapshots are also exercised.
    let (mut s, one, two) = two_pages();
    let target = rect(&mut s, 0.0);
    let url = target.link();
    select(&mut s, two);
    let doc_id = id_of(&ex(&mut s, "node.create", json!({"type": "document", "x": 40, "y": 60, "markdown": format!("See [the box]({url}).")})));
    let on_two = rect(&mut s, 200.0);

    let st = md_link_style(&s, doc_id, &url);
    assert_eq!(st.decoration, TextDecoration::Underline);
    assert_eq!(st.fills, Some(vec![Paint::solid(MD_LINK)]));

    // Undo target creation from page One while page Two's document and later step stay.
    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert!(!has(&s, target) && has(&s, doc_id) && has(&s, on_two));
    let st = md_link_style(&s, doc_id, &url);
    assert_eq!(st.decoration, TextDecoration::Strikethrough, "link must show broken when target disappears on page undo");
    assert_eq!(st.fills, Some(vec![Paint::solid(MD_BROKEN)]));
    assert!(s.execute("document.followLink", &json!({"url": url})).is_err());

    // Undo the later step on page Two (in-order top of stack): the rewritten snapshot must still
    // keep the link broken while target is absent.
    select(&mut s, two);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert!(!has(&s, target) && has(&s, doc_id) && !has(&s, on_two));
    let st = md_link_style(&s, doc_id, &url);
    assert_eq!(st.decoration, TextDecoration::Strikethrough, "rewritten later undo snapshot must keep link broken");
    assert_eq!(st.fills, Some(vec![Paint::solid(MD_BROKEN)]));

    // Out-of-order redo on page One brings target back: link must refresh to live again.
    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], true);
    assert!(has(&s, target) && has(&s, doc_id) && !has(&s, on_two));
    let st = md_link_style(&s, doc_id, &url);
    assert_eq!(st.decoration, TextDecoration::Underline, "link must recover when target returns on out-of-order page redo");
    assert_eq!(st.fills, Some(vec![Paint::solid(MD_LINK)]));
    assert!(s.execute("document.followLink", &json!({"url": url})).is_ok());

    // Redo the later step on page Two: the rewritten redo snapshot must keep the link live.
    select(&mut s, two);
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], true);
    assert!(has(&s, target) && has(&s, doc_id) && has(&s, on_two));
    let st = md_link_style(&s, doc_id, &url);
    assert_eq!(st.decoration, TextDecoration::Underline, "rewritten later redo snapshot must keep link live");
    assert_eq!(st.fills, Some(vec![Paint::solid(MD_LINK)]));

    // 2. Reverse control: target starts deleted (document link created broken), then page-scoped
    //    undo on page One restores target, and redo removes it again.
    let (mut s, one, two) = two_pages();
    let target = rect(&mut s, 0.0);
    let url = target.link();
    ex(&mut s, "edit.delete", json!({"ids": [target]}));
    select(&mut s, two);
    let doc_id = id_of(&ex(&mut s, "node.create", json!({"type": "document", "x": 40, "y": 60, "markdown": format!("See [the box]({url}).")})));
    assert_eq!(md_link_style(&s, doc_id, &url).decoration, TextDecoration::Strikethrough);
    assert!(s.execute("document.followLink", &json!({"url": url})).is_err());

    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert!(has(&s, target) && has(&s, doc_id));
    let st = md_link_style(&s, doc_id, &url);
    assert_eq!(st.decoration, TextDecoration::Underline, "undoing target deletion out-of-order must revive cross-page link");
    assert_eq!(st.fills, Some(vec![Paint::solid(MD_LINK)]));
    assert!(s.execute("document.followLink", &json!({"url": url})).is_ok());

    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], true);
    assert!(!has(&s, target) && has(&s, doc_id));
    let st = md_link_style(&s, doc_id, &url);
    assert_eq!(st.decoration, TextDecoration::Strikethrough, "redoing target deletion must break cross-page link again");
    assert_eq!(st.fills, Some(vec![Paint::solid(MD_BROKEN)]));
    assert!(s.execute("document.followLink", &json!({"url": url})).is_err());

    // 3. Reverse control (in-place Markdown source edit spliced out-of-order): editing an existing
    //    document to add a link updates its text child in place (no node added/removed), so
    //    redoing that edit out-of-order after the target was undone must still mark the link broken.
    let (mut s, one, two) = two_pages();
    let target = rect(&mut s, 0.0);
    let url = target.link();
    select(&mut s, two);
    let doc_id = id_of(&ex(&mut s, "node.create", json!({"type": "document", "x": 40, "y": 60, "markdown": "Plain text"})));
    ex(&mut s, "node.set", json!({"id": doc_id, "props": {"markdown": format!("See [the box]({url}).")}}));
    assert_eq!(md_link_style(&s, doc_id, &url).decoration, TextDecoration::Underline);

    // Undo the in-place link edit on Two, then undo target creation on One.
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert!(!has(&s, target));

    // Redo the in-place link edit on Two out-of-order while target is gone.
    select(&mut s, two);
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], true);
    assert!(!has(&s, target));
    let st = md_link_style(&s, doc_id, &url);
    assert_eq!(st.decoration, TextDecoration::Strikethrough, "in-place Markdown link edit redone without target must show broken");
    assert_eq!(st.fills, Some(vec![Paint::solid(MD_BROKEN)]));

    // Redo target creation on One: the link on Two recovers.
    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], true);
    assert!(has(&s, target));
    let st = md_link_style(&s, doc_id, &url);
    assert_eq!(st.decoration, TextDecoration::Underline, "link must recover once target is redone");
    assert_eq!(st.fills, Some(vec![Paint::solid(MD_LINK)]));
}

#[test]
fn undoing_edits_across_pages_and_live_sessions_clears_dirty_state() {
    // 1. Page-scoped multi-page undo splices later snapshots into a fresh Arc.
    let (mut s, one, two) = two_pages();
    s.ds_mut().unwrap().mark_saved();
    assert!(!s.ds().unwrap().is_dirty());

    let on_one = rect(&mut s, 0.0);
    assert!(s.ds().unwrap().is_dirty());
    select(&mut s, two);
    let on_two = rect(&mut s, 50.0);
    assert!(s.ds().unwrap().is_dirty());

    // Undo Page One first (out of order), then undo Page Two.
    select(&mut s, one);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert!(!has(&s, on_one) && has(&s, on_two));
    assert!(s.ds().unwrap().is_dirty(), "Page Two's edit is still present");

    select(&mut s, two);
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert!(!has(&s, on_one) && !has(&s, on_two));
    assert!(s.ds().unwrap().history.undo.is_empty());
    assert!(!s.ds().unwrap().is_dirty(), "document matches saved baseline after undoing both pages");

    // Redoing dirties again; undoing clears dirty again.
    assert_eq!(ex(&mut s, "edit.redo", json!({}))["redone"], true);
    assert!(s.ds().unwrap().is_dirty());
    assert_eq!(ex(&mut s, "edit.undo", json!({}))["undone"], true);
    assert!(!s.ds().unwrap().is_dirty());

    // 2. Live-session undo rebuilds ds.doc as a fresh Arc from the sync client.
    let (mut base, one, _) = two_pages();
    let box_id = rect(&mut base, 10.0);
    let mut room = Room::new(base.doc().unwrap().clone(), 1, 11);
    let p = room.s(0);
    select(p, one);
    p.ds_mut().unwrap().mark_saved();
    assert!(!p.ds().unwrap().is_dirty());
    ex(p, "node.set", json!({"id": box_id, "props": {"name": "Edited"}}));
    room.settle();
    assert!(room.s(0).ds().unwrap().is_dirty());
    assert_eq!(ex(room.s(0), "edit.undo", json!({}))["undone"], true);
    room.settle();
    assert!(!room.s(0).ds().unwrap().is_dirty(), "live-session undo back to saved contents must clear dirty");
}
