//! A saved library file link holds the way to the library from the document's folder, never the
//! absolute path, which would carry this computer's folders and the user's name into every copy
//! of the file (#2794). The open document still knows the absolute path.

use serde_json::{Value, json};

use crate::Session;

fn ex(s: &mut Session, cmd: &str, p: Value) -> Value {
    s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
}

fn path_str(p: &std::path::Path) -> String {
    p.to_string_lossy().into_owned()
}

#[test]
fn a_saved_library_link_holds_no_absolute_path() {
    let d = std::env::temp_dir().join(format!("figcraft-relative-link-{}", std::process::id()));
    let (lib, page) = (d.join("lib").join("Library.figcraft"), d.join("pages").join("Page.figcraft"));
    std::fs::create_dir_all(lib.parent().unwrap()).unwrap();
    std::fs::create_dir_all(page.parent().unwrap()).unwrap();
    let mut l = Session::new();
    ex(&mut l, "node.create", json!({"type": "component", "name": "Sidebar", "width": 200, "height": 300}));
    let id = ex(&mut l, "library.publish", json!({}))["id"].as_str().unwrap().to_string();
    ex(&mut l, "file.saveAs", json!({"path": path_str(&lib)}));

    let mut s = Session::new();
    ex(&mut s, "file.saveAs", json!({"path": path_str(&page)}));
    ex(&mut s, "library.add", json!({"path": path_str(&lib)}));
    ex(&mut s, "file.save", json!({}));
    let link = |s: &Session| s.doc().unwrap().libraries.enabled[0].path.clone();
    assert!(std::path::Path::new(&link(&s)).is_absolute(), "the open document keeps the absolute path");

    let (saved, _) = figcraft_format::load_bytes(&std::fs::read(&page).unwrap()).unwrap();
    let saved = &saved.libraries.enabled[0];
    assert_eq!(saved.path, "../lib/Library.figcraft", "only the way from the page's folder");
    assert!(saved.relative.is_empty(), "nothing else holds a path");

    // Opened again, the link finds the library.
    let mut opened = Session::empty();
    ex(&mut opened, "file.open", json!({"path": path_str(&page)}));
    assert!(std::path::Path::new(&link(&opened)).is_absolute());
    let list = ex(&mut opened, "library.list", json!({}));
    let found = list["libraries"].as_array().unwrap().iter().find(|l| l["id"] == id.as_str()).cloned().unwrap_or_default();
    assert!(found.get("error").is_none_or(Value::is_null), "{list}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_server_link_is_saved_as_it_is() {
    let mut doc = Session::new().doc().unwrap().clone();
    let server = "wss://example.test/library/abc".to_string();
    doc.libraries_mut().enabled.push(figcraft_doc::LibraryLink {
        path: server.clone(),
        relative: "../old/Library.figcraft".into(),
        ..Default::default()
    });
    crate::library::relate_links(&mut doc, &path_str(&std::env::temp_dir().join("Page.figcraft")));
    let link = &doc.libraries.enabled[0];
    assert_eq!(link.path, server, "a server link has no folder to be relative to");
    assert!(link.relative.is_empty(), "the old relative copy goes");
}
