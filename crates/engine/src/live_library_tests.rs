//! A file with a published library put on a server: the server's copy leaves the library out,
//! but the tab keeps it through the welcome, edits, undo and redo, so saving the tab to its file
//! keeps the library in the file (it was removed from it, and files using it lost their links).

use serde_json::json;

use crate::live::{Access, Event, Published, Role};
use crate::live_tests::{info, push, relay, serve_as, session};

#[test]
fn a_file_put_on_a_server_keeps_its_published_library_when_saved() {
    let (mut s, script) = session();
    s.execute("style.create", &json!({"type": "paint", "name": "Brand", "value": "#ff0000"})).unwrap();
    s.execute("library.publish", &json!({})).unwrap();
    let library = s.doc().unwrap().published.clone().expect("the file's library");
    let dir = std::env::temp_dir().join(format!("figcraft-live-library-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("system.figcraft");
    s.execute("file.saveAs", &json!({"path": path})).unwrap();

    s.execute("collab.publish", &json!({"server": "ws://127.0.0.1:47900/?key=k"})).unwrap();
    let doc = s.doc().unwrap().clone();
    let (mut server, id, welcome) = serve_as(&doc, Access::Edit);
    assert!(server.document().published.is_none(), "the server's copy leaves the library out");
    let published = Published {
        server: "127.0.0.1:47900".into(),
        file: "f".into(),
        name: doc.name.clone(),
        edit: "e".into(),
        view: "v".into(),
        owner: None,
        expires: None,
    };
    push(&script, vec![Event::Published(published), Event::Welcome { info: info(Role::Guest, id), peers: vec![] }, welcome]);
    s.live_poll();
    assert!(s.live().syncing());
    let kept = |s: &crate::Session| s.doc().unwrap().published.as_ref().map(|l| l.manifest.id.clone());
    assert_eq!(kept(&s), Some(library.manifest.id.clone()), "the file arriving from the server keeps the tab's library");

    s.execute("shape.rectangle", &json!({"x": 0, "y": 0, "width": 20, "height": 20})).unwrap();
    let answers = relay(&script, &mut server, id);
    push(&script, answers);
    s.live_poll();
    assert_eq!(kept(&s), Some(library.manifest.id.clone()), "and so does an edit the server confirmed");
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(kept(&s), Some(library.manifest.id.clone()), "and undo");

    s.execute("file.save", &json!({})).unwrap();
    let saved = figcraft_format::read_library(std::fs::File::open(&path).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(saved.map(|l| l.manifest.id.clone()), Some(library.manifest.id.clone()), "the saved file still holds its library");
}
