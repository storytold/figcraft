//! The Publish to server dialog a hosting page asks for (`figcraft:publish` in the browser build):
//! addressed to the page's server, named as asked, and still published only when the user presses
//! Publish.

use figcraft_engine::live::Status;

use crate::live::open_publish_to;
use crate::live_tests::{Harness, text_center};

const SERVER: &str = "ws://127.0.0.1:47900/?key=KeyKeyKeyKeyKeyKeyKey0";

#[test]
fn the_dialog_is_addressed_and_named_as_asked_and_waits_for_the_user() {
    let (mut h, _) = Harness::new();
    open_publish_to(&mut h.app, SERVER.into(), "Team poster");
    let shapes = h.frames(2);
    let form = h.app.ui.live.publish.as_ref().expect("the dialog opens");
    assert_eq!((form.server.as_str(), form.name.as_str()), (SERVER, "Team poster"));
    assert!(!h.app.session.live().status.active(), "nothing is published before the user presses Publish");
    h.click(text_center(&shapes, "Publish"));
    h.frames(2);
    assert!(h.app.ui.live.publish.is_none(), "it closes once publishing starts");
    assert_eq!(h.app.session.live().status, Status::Connecting);
    assert_eq!(h.app.session.live().server, SERVER, "to the server the page named");
}

#[test]
fn a_blank_name_keeps_the_files_own() {
    let (mut h, _) = Harness::new();
    let own = h.app.session.doc().unwrap().name.clone();
    open_publish_to(&mut h.app, SERVER.into(), "  ");
    assert_eq!(h.app.ui.live.publish.as_ref().map(|f| f.name.clone()), Some(own));
}
