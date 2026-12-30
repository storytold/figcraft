use std::sync::{Arc, Mutex};

use figcraft_doc::{Document, NodeId};
use serde_json::json;

use crate::Session;
use crate::live::{Access, Event, Role, Status};
use crate::live_tests::{Script, info, push, serve_as, session};
use crate::params::id_of;

const TOKEN: &str = "s3cr3t-view-token";
const LINK: &str = "figcraft://join?host=a:1&file=f&token=s3cr3t-view-token";

fn placed() -> (Session, Arc<Mutex<Script>>, Document, NodeId) {
    let mut source = Session::new();
    source.execute("page.add", &json!({"name": "Notes"})).unwrap();
    source.execute("page.add", &json!({"name": "Components"})).unwrap();
    let frame = source.execute("frame.create", &json!({"x": 100, "y": 200, "width": 80, "height": 40, "name": "Card"})).unwrap();
    let main = source.execute("component.create", &json!({"ids": [frame["id"]]})).unwrap();
    let library = source.execute("library.publish", &json!({})).unwrap();
    let doc = source.doc().unwrap();
    let (mut s, script) = session();
    s.libraries.insert(LINK, Ok(doc.published.clone().unwrap()));
    s.execute("library.add", &json!({"path": LINK})).unwrap();
    let placed = s.execute("library.place", &json!({"library": library["id"], "component": "Card", "x": 0, "y": 0})).unwrap();
    assert_ne!(placed["component"], main["id"], "the imported copy must have a different id");
    (s, script, doc.clone(), id_of(&main["id"]).unwrap())
}

/// The library's file arrives as `doc`, joined with a view link.
fn welcome(s: &mut Session, script: &Arc<Mutex<Script>>, doc: &Document) {
    let (_, id, welcome) = serve_as(doc, Access::View);
    let mut guest = info(Role::Guest, id);
    guest.access = Access::View;
    push(script, vec![Event::Welcome { info: guest, peers: vec![] }, welcome]);
    s.live_poll();
}

#[test]
fn team_library_main_opens_on_its_page_with_view_access() {
    let (mut s, script, doc, main) = placed();
    let page = doc.page_of(main).unwrap();
    assert_ne!(Some(page), doc.first_page());
    let (from, instance) = (s.ds().unwrap().uid, s.ds().unwrap().selection.clone());
    s.journal.clear(); // `library.add` journals the link the user typed; Go to main must add none
    let result = s.execute("component.goToMain", &json!({})).unwrap();
    assert_eq!(result["status"], "connecting");
    assert_eq!(script.lock().unwrap().joined, [LINK]);
    assert!(!format!("{:?}", s.journal).contains(TOKEN), "the library's token stays out of the journal");
    welcome(&mut s, &script, &doc);
    assert_eq!((s.docs.len(), s.active), (2, 1));
    assert_eq!(s.ds().unwrap().page, page);
    assert_eq!(s.ds().unwrap().selection, [main]);
    assert!(s.active_read_only().is_some());
    assert!(s.can_return_to_instance());
    s.execute("component.returnToInstance", &json!({})).unwrap();
    assert_eq!((s.ds().unwrap().uid, &s.ds().unwrap().selection), (from, &instance));
}

#[test]
fn team_library_main_removed_since_is_reported() {
    let (mut s, script, doc, main) = placed();
    let mut newer = doc.clone();
    newer.remove(main).unwrap();
    let instance = s.ds().unwrap().selection[0];
    s.execute("component.goToMain", &json!({})).unwrap();
    welcome(&mut s, &script, &newer);
    assert_eq!((s.docs.len(), s.active), (2, 1));
    assert!(s.ds().unwrap().selection.is_empty());
    assert!(s.message.as_deref().is_some_and(|m| m.contains("isn't in this file any more")));
    assert!(!s.can_return_to_instance());
    assert!(s.docs[0].doc.contains(instance), "the consuming instance stays");
}

#[test]
fn revoked_team_library_main_leaves_the_instance_selected() {
    let (mut s, script, _, _) = placed();
    let before = s.doc().unwrap().clone();
    let selection = s.ds().unwrap().selection.clone();
    s.execute("component.goToMain", &json!({})).unwrap();
    push(&script, vec![Event::Status(Status::Failed { reason: "Link revoked".into() })]);
    s.live_poll();
    assert_eq!(s.message.as_deref(), Some("Link revoked"));
    assert_eq!((s.docs.len(), s.active), (1, 0));
    assert_eq!(s.doc().unwrap(), &before);
    assert_eq!(s.ds().unwrap().selection, selection);
}
