//! `team_publish` against a real server: with it, anyone who reaches the server publishes from the
//! app with its plain address (no key), and the file is on the team list for everyone at once, even
//! after a restart, never expiring; its publisher manages it with an owner token. Without it such a
//! publish is refused as before. Files published with the key and never shared stay off the list.

use figcraft_collab::message::Access;
use figcraft_collab_net::hub::Backend;
use figcraft_engine::live::Status;
use serde_json::json;

use crate::config::Config;
use crate::store::{KEY_ONLY, Store};
use crate::team_tests::{ex, listed, team, team_link};
use crate::test_util::{TempDir, config, join, live, publish, pump, session, snapshot};

fn workspace(dir: &std::path::Path) -> Config {
    Config { open_publish: false, team_publish: true, ..team(dir, "edit") }
}

/// Ada publishes a new file to `server` from the app, with its address and no key.
fn publish_plain(addr: std::net::SocketAddr, name: &str) -> figcraft_engine::Session {
    let mut a = session("Ada");
    ex(&mut a, "file.rename", json!({"name": name}));
    ex(&mut a, "shape.rectangle", json!({"x": 10, "y": 10, "width": 40, "height": 30}));
    ex(&mut a, "collab.publish", json!({"server": format!("ws://{addr}/")}));
    a
}

#[test]
fn team_publish_needs_an_editable_team_list_on_a_private_server() {
    let dir = TempDir::new("team-publish-check");
    assert!(workspace(dir.path()).check().is_ok());
    for bad in [
        Config { team_publish: true, ..config(dir.path()) },
        Config { team_publish: true, open_publish: false, ..team(dir.path(), "view") },
        Config { team_publish: true, ..team(dir.path(), "edit") },
    ] {
        assert!(bad.check().is_err(), "refused: {bad:?}");
    }
}

#[test]
fn without_team_publish_a_plain_publish_is_refused() {
    let dir = TempDir::new("team-publish-off");
    let server = crate::start(&Config { team_files: "edit".into(), ..config(dir.path()) }).unwrap();
    let mut a = publish_plain(server.addr(), "Homepage");
    pump(&mut [&mut a], "the refusal", |s| matches!(&s[0].live().status, Status::Failed { reason } if reason.contains(KEY_ONLY)));
    assert!(listed(server.addr()).1.is_empty());
}

#[test]
fn a_file_published_without_the_key_is_on_the_team_list_and_others_edit_it() {
    let dir = TempDir::new("team-publish");
    {
        let server = crate::start(&workspace(dir.path())).unwrap();
        let addr = server.addr();
        let mut a = publish_plain(addr, "Homepage");
        pump(&mut [&mut a], "the publish", |s| live(s[0]) && s[0].live().published.is_some());
        let published = a.live().published.clone().unwrap();
        assert!(published.owner.is_some() && published.expires.is_none(), "its publisher manages it, and it never expires");
        // Published with the key and never shared: still not on the list.
        let mut c = session("Cy");
        publish(&mut c, dir.path(), addr);
        let files = listed(addr).1;
        let ids: Vec<(&str, &str, Access)> = files.iter().map(|f| (f.file.id.as_str(), f.file.name.as_str(), f.access)).collect();
        assert_eq!(ids, vec![(published.file.as_str(), "Homepage", Access::Edit)]);
        // Bob opens it from the list and edits; Ada sees the change.
        let token = team_link(addr, &published.file).unwrap();
        let mut b = join(&format!("ws://{addr}/?file={}&token={token}", published.file), "Bob");
        pump(&mut [&mut a, &mut b], "Bob in", |s| live(s[1]) && s[0].live().peers.len() == 1);
        let before = a.doc().map_or(0, |d| d.node_count());
        ex(&mut b, "shape.ellipse", json!({"x": 80, "y": 10, "width": 30, "height": 30}));
        pump(&mut [&mut a, &mut b], "Bob's ellipse at Ada's", |s| s[0].doc().map_or(0, |d| d.node_count()) > before);
    }
    // The file stays on the list after a restart.
    let again = crate::start(&workspace(dir.path())).unwrap();
    assert_eq!(listed(again.addr()).1.iter().map(|f| f.file.name.as_str()).collect::<Vec<_>>(), ["Homepage"]);
}

#[test]
fn files_published_for_the_team_never_expire_and_the_server_says_so() {
    let dir = TempDir::new("team-publish-idle");
    let mut store = Store::open(dir.path(), workspace(dir.path()).store()).unwrap();
    let (file, ..) = store.publish_team("Homepage", &snapshot("Homepage")).unwrap();
    store.age(&file.id, 400 * 86_400);
    assert!(store.sweep().is_empty(), "a year unopened, still kept");
    let info = store.hosting(&file.id).unwrap();
    assert!(info.open && info.idle_secs == 0 && info.expires.is_none(), "apps publish here without the key: {info:?}");
}
