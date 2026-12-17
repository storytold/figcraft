//! A main component cut from a file that publishes it and pasted into another file keeps which
//! library asset it was, through save and reopen, so that file's publish review names the library
//! and component it came from; a new main of the same name is an ordinary addition.

use serde_json::{Value, json};

use crate::Session;
use crate::components::tests::{ex, idv};
use crate::params::id_of;
use figcraft_doc::NodeId;

/// A library file publishing "Card" (index 0) and an empty file (index 1): the session, the
/// library's id and the Card's id.
fn library_and_destination() -> (Session, String, NodeId) {
    let mut s = Session::new();
    let card = idv(&ex(&mut s, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 40, "name": "Card"})));
    let main = idv(&ex(&mut s, "component.create", json!({"ids": [card.0]})));
    let lid = ex(&mut s, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut s, "file.new", json!({"name": "Destination"}));
    assert_eq!(s.active, 1);
    (s, lid, main)
}

/// Paste onto the page (not into a pasted main left selected).
fn paste(s: &mut Session) -> NodeId {
    let page = s.ds().unwrap().page;
    id_of(&ex(s, "edit.paste", json!({"parent": page.0}))["ids"][0]).unwrap()
}

/// The publish review's row for component `id`.
fn review(s: &mut Session, id: NodeId) -> Value {
    let rows = ex(s, "library.list", json!({"assets": true}))["publishable"]["components"].clone();
    rows.as_array().unwrap().iter().find(|r| id_of(&r["id"]) == Some(id)).cloned().unwrap_or_else(|| panic!("no row for {id:?} in {rows}"))
}

#[test]
fn a_cut_published_main_names_its_library_in_the_destination_review() {
    let (mut s, lid, main) = library_and_destination();
    let library_name = s.docs[0].doc.published.as_ref().unwrap().manifest.name.clone();
    s.active = 0;
    ex(&mut s, "edit.cut", json!({"ids": [main.0]}));
    s.active = 1;
    let moved = paste(&mut s);
    let again = paste(&mut s);
    let f = idv(&ex(&mut s, "frame.create", json!({"x": 300, "y": 0, "width": 100, "height": 40, "name": "Card"})));
    let fresh = idv(&ex(&mut s, "component.create", json!({"ids": [f.0]})));

    let path = std::env::temp_dir().join(format!("figcraft-moved-main-{}.figcraft", std::process::id()));
    ex(&mut s, "file.saveAs", json!({"path": path.to_string_lossy()}));
    let mut t = Session::empty();
    ex(&mut t, "file.open", json!({"path": path.to_string_lossy()}));
    let _ = std::fs::remove_file(&path);

    let row = review(&mut t, moved);
    assert_eq!(row["movedFrom"], json!({"library": lid, "libraryName": library_name, "component": main.0, "name": "Card"}), "{row}");
    assert!(review(&mut t, fresh).get("movedFrom").is_none(), "a new main of the same name is an addition");
    assert!(review(&mut t, again).get("movedFrom").is_none(), "one cut moves the main once; a second paste is a copy");
}

#[test]
fn a_cut_undone_before_the_paste_moves_nothing() {
    let (mut s, _, main) = library_and_destination();
    s.active = 0;
    ex(&mut s, "edit.cut", json!({"ids": [main.0]}));
    ex(&mut s, "edit.undo", json!({}));
    s.active = 1;
    let copy = paste(&mut s);
    assert!(review(&mut s, copy).get("movedFrom").is_none(), "the main is still in its library");
}
