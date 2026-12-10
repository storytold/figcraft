//! A team library added by its file's team-list link: the app asks the server for the file's link
//! each time, so the document using the library keeps the link as given, with no token in it.

use std::time::Duration;

use figcraft_collab_net::{Endpoint, NetLimits, manage};
use serde_json::json;

use crate::team_tests::{ex, team, team_link};
use crate::test_util::{TempDir, key, publish, session};

#[test]
fn a_team_list_link_adds_the_files_library_and_the_document_keeps_no_token() {
    let dir = TempDir::new("team-library");
    let server = crate::start(&team(dir.path(), "view")).unwrap();
    let addr = server.addr();
    // Ada publishes her design system with the server's key (only such a file holds a library on
    // a public server), and it is shared, so it is on the team list.
    let mut a = session("Ada");
    let f = ex(&mut a, "frame.create", json!({"x": 0, "y": 0, "width": 100, "height": 40, "name": "Button"}));
    ex(&mut a, "component.create", json!({"ids": [f["id"]]}));
    let file = publish(&mut a, dir.path(), addr).file;
    let server_at = Endpoint::plain(addr.to_string());
    manage::share(&server_at, Some(&key(dir.path())), &file, "", &[], true, None, &NetLimits::default(), Duration::from_secs(5)).unwrap();
    ex(&mut a, "library.publishToServer", json!({}));

    let link = format!("figcraft://join?host={addr}&file={file}&team=1");
    let mut b = session("Bob");
    let lid = ex(&mut b, "library.add", json!({"path": link}))["id"].as_str().unwrap().to_string();
    let placed = ex(&mut b, "library.place", json!({"library": lid, "component": "Button", "x": 0, "y": 0}));
    assert!(placed["id"].is_u64(), "{placed}");
    let token = team_link(addr, &file).unwrap();
    let paths: Vec<String> = b.doc().unwrap().libraries.enabled.iter().map(|l| l.path.clone()).collect();
    assert_eq!(paths, [link]);
    assert!(!paths[0].contains(&token));
    // A file that isn't on the list adds nothing.
    let other = format!("figcraft://join?host={addr}&file=0123456789abcdef&team=1");
    assert!(b.execute("library.add", &json!({"path": other})).is_err());
}
