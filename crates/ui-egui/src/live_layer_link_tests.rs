//! A join link that ends with `&node=<layer id>` opens the shared file on that layer: its page,
//! selected and zoomed to; a layer that isn't there leaves the file as it opened (#3087).

use figcraft_doc::NodeId;
use serde_json::json;

use crate::live_tests::{Harness, text_center};

const LINK: &str = "figcraft://join?host=127.0.0.1:47900&file=f&token=t";

/// A tall layer far off on a second page (its height decides the zoom, so the toolbar matters); the
/// file opens back on the first.
fn layer_on_second_page(h: &mut Harness) -> (NodeId, NodeId) {
    let s = &mut h.app.session;
    let first = s.page().unwrap();
    let page = NodeId(s.execute("page.add", &json!({})).unwrap()["id"].as_u64().unwrap());
    let v = s.execute("shape.rectangle", &json!({"x": 5000, "y": 4000, "width": 30, "height": 400})).unwrap();
    let layer = NodeId(v["id"].as_u64().unwrap());
    s.execute("page.select", &json!({"id": first.0})).unwrap();
    s.execute("select.set", &json!({"ids": []})).unwrap();
    (page, layer)
}

/// Join with `link` from the Join dialog (or from the home screen's field) until the file is in its tab.
fn join(h: &mut Harness, link: &str, from_home: bool) {
    if from_home {
        h.app.ui.home = true;
        h.app.ui.live.code = link.into();
    } else {
        crate::live::open_invite(&mut h.app, link);
    }
    let shapes = h.frames(3);
    h.click(text_center(&shapes, "Join"));
    h.welcome();
    h.sync();
    h.frames(2);
}

#[test]
fn a_link_with_a_layer_opens_on_it() {
    for from_home in [false, true] {
        let (mut h, _) = Harness::new();
        let (page, layer) = layer_on_second_page(&mut h);
        join(&mut h, &format!("{LINK}&node={}", layer.0), from_home);
        let ds = h.app.session.ds().unwrap();
        assert_eq!(h.app.session.docs.len(), 2, "the joined file has its tab");
        assert_eq!(ds.page, page, "on the layer's page (from home: {from_home})");
        assert_eq!(ds.selection, vec![layer]);
        let bounds = ds.doc.world_bounds(layer).unwrap();
        assert!(bounds.contains(figcraft_geom::Point::new(ds.view.cx, ds.view.cy)), "zoomed to it (from home: {from_home})");
        assert!(ds.view.zoom > 1.0, "a small layer is zoomed in on");
        let bottom = ds.view.vh / 2.0 + (bounds.y1 - ds.view.cy) * ds.view.zoom;
        assert!(ds.view.bottom_inset > 0.0 && bottom <= ds.view.vh - ds.view.bottom_inset, "above the toolbar (from home: {from_home})");
        assert!(h.app.ui.last_error.is_none(), "{:?}", h.app.ui.last_error);
    }
}

#[test]
fn a_layer_that_isnt_there_opens_the_file_as_usual() {
    for node in ["999999", "abc", ""] {
        let (mut h, _) = Harness::new();
        let first = h.app.session.page().unwrap();
        join(&mut h, &format!("{LINK}&node={node}"), false);
        let ds = h.app.session.ds().unwrap();
        assert_eq!(h.app.session.docs.len(), 2, "joined with `&node={node}`");
        assert_eq!(ds.page, first);
        assert!(ds.selection.is_empty());
        assert!(h.app.ui.last_error.is_none(), "no error for `&node={node}`: {:?}", h.app.ui.last_error);
    }
}

#[test]
fn a_spotlight_on_when_the_file_arrives_wins_over_the_layer() {
    use figcraft_engine::live::{Event as LiveEvent, Presence, Signal};
    let (mut h, _) = Harness::new();
    let (_, layer) = layer_on_second_page(&mut h);
    let first = h.page();
    h.app.ui.home = true;
    h.app.ui.live.code = format!("{LINK}&node={}", layer.0);
    let shapes = h.frames(3);
    h.click(text_center(&shapes, "Join"));
    h.welcome();
    // Hana spotlights the first page as the file arrives; the canvas then gets its size.
    h.send(vec![
        LiveEvent::Signal(1, Signal::spotlight(true)),
        LiveEvent::Presence(1, Presence { viewport: Some((first, 100.0, 100.0, 600.0, 400.0)), ..Presence::default() }),
    ]);
    h.sync();
    h.frames(2);
    assert_eq!(h.app.session.live().follow, Some(1), "still following the spotlight");
    let ds = h.app.session.ds().unwrap();
    assert_eq!(ds.page, first, "on the spotlighter's page");
    assert!((ds.view.cx - 400.0).abs() < 1.0 && (ds.view.cy - 300.0).abs() < 1.0, "on their view: {:?}", (ds.view.cx, ds.view.cy));
    // Fitted to the canvas's real size, not the size a new tab starts with: all of their view shows.
    assert!(ds.view.vw / ds.view.zoom >= 600.0 - 1.0 && ds.view.vh / ds.view.zoom >= 400.0 - 1.0, "all of their view: {:?}", ds.view);
    assert!(ds.view.vw / ds.view.zoom <= 600.0 + 1.0 || ds.view.vh / ds.view.zoom <= 400.0 + 1.0, "and no more than fits: {:?}", ds.view);
}
