//! A followed view fits the canvas's size again when it changes (the canvas's first sizing, a
//! resized window), unless you moved the view in the same frame: then following stops (#3087).

use serde_json::json;

use crate::live::Event;
use crate::live_tests::{peer, push, serve, session, viewport};

/// Hosting, and following Ada, whose 600 × 400 view fills the 1200 × 800 canvas at 200%.
fn following() -> crate::Session {
    let (mut s, script) = session();
    s.execute("collab.host", &json!({})).unwrap();
    let page = s.page().unwrap();
    let (_server, _, welcome) = serve(s.doc().unwrap());
    push(&script, vec![welcome, Event::PeerJoined(peer(5, "Ada")), Event::Presence(5, viewport(page, 100.0, 200.0, 600.0, 400.0))]);
    s.live_poll();
    s.execute("collab.follow", &json!({"client": 5})).unwrap();
    assert!((s.ds().unwrap().view.zoom - 2.0).abs() < 1e-9);
    s
}

#[test]
fn a_resize_fits_the_followed_view_again() {
    let mut s = following();
    let v = &mut s.ds_mut().unwrap().view;
    (v.vw, v.vh) = (900.0, 600.0);
    s.live_sync();
    assert_eq!(s.live().follow, Some(5), "a resize isn't a move");
    let v = &s.ds().unwrap().view;
    assert!((v.zoom - 1.5).abs() < 1e-9, "their view fills the new size: {}", v.zoom);
    assert_eq!((v.cx, v.cy), (400.0, 400.0));
    s.live_sync();
    assert_eq!(s.live().follow, Some(5), "and the refit isn't taken for a move either");
}

#[test]
fn a_move_with_a_resize_stops_following() {
    let mut s = following();
    let v = &mut s.ds_mut().unwrap().view;
    (v.vw, v.vh) = (900.0, 600.0);
    v.cx += 50.0;
    s.live_sync();
    assert_eq!(s.live().follow, None);
    assert_eq!(s.ds().unwrap().view.cx, 450.0, "the view stays where you moved it");
}
